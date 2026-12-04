//! The offscreen renderer: draws a [`Scene`] from a [`Camera`] into RGBA/BGRA
//! frames, and answers pick queries from a lazily drawn id buffer.

use crate::assets::{self, Image};
use crate::bed::{BedSpec, GROUND_Z};
use crate::camera::{Camera, CameraMatrices};
use crate::gpu::*;
use crate::scene::{PlateIcon, Scene, Theme, VolumeKind};
use crate::toolpaths::{ColorScheme, MoveType, ToolpathView, Toolpaths, OPTIONS_COLORS, TRAVEL_COLORS, WIPE_COLOR};
use bambu_core::{Aabb, Mesh};
use glam::{DVec3, Mat4, Vec3};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use wgpu::util::DeviceExt;

/// Pixel layout of a [`Frame`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum PixelFormat {
    /// R, G, B, A bytes.
    #[default]
    Rgba8,
    /// B, G, R, A bytes (what GPUI's `RenderImage` takes).
    Bgra8,
}

/// Timings and counts of one frame.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct FrameStats {
    /// GPU time of all passes (timestamp queries), when the device supports them.
    pub gpu_ms: Option<f64>,
    /// CPU time to build and encode the frame.
    pub encode_ms: f64,
    /// Wall time from the call to the pixels in memory (includes GPU and readback).
    pub total_ms: f64,
    /// Triangles drawn for objects and the bed.
    pub triangles: u64,
    /// Toolpath segments in the visible range.
    pub segments: u64,
}

/// A rendered frame (tightly packed rows, top row first, straight alpha).
#[derive(Clone, Debug)]
pub struct Frame {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Byte order of `pixels`.
    pub format: PixelFormat,
    /// `width * height * 4` bytes.
    pub pixels: Vec<u8>,
    /// How long it took.
    pub stats: FrameStats,
}

impl Frame {
    /// The pixels as RGBA (swizzled from BGRA if needed).
    pub fn to_rgba(&self) -> Vec<u8> {
        let mut v = self.pixels.clone();
        if self.format == PixelFormat::Bgra8 {
            for p in v.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
        }
        v
    }

    /// Encode as PNG.
    pub fn to_png(&self) -> Result<Vec<u8>, RenderError> {
        let mut out = vec![];
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(&self.to_rgba(), self.width, self.height, image::ExtendedColorType::Rgba8)
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        Ok(out)
    }
}

use image::ImageEncoder;

/// What a pick hit.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum PickKind {
    /// An object volume.
    Object,
    /// A plate's surface.
    Plate,
    /// One of a plate's icons.
    PlateIcon(PlateIcon),
}

/// The result of a pick.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PickHit {
    /// What was hit.
    pub kind: PickKind,
    /// Index into `Scene::objects` (objects only).
    pub scene_index: Option<usize>,
    /// Object id (objects only).
    pub object_id: Option<u32>,
    /// Instance id (objects only).
    pub instance_id: Option<u32>,
    /// Volume id (objects only).
    pub volume_id: Option<u32>,
    /// Plate index: the object's plate, or the plate hit.
    pub plate_index: Option<i32>,
    /// World position of the hit (mm).
    pub world_pos: [f64; 3],
    /// World normal of the surface hit.
    pub normal: [f32; 3],
}

const PICK_PLATE: u32 = 0x4000_0000;

struct GpuMesh {
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    index_count: u32,
    triangles: u64,
    aabb: Aabb,
    last_used: u64,
    edges: Option<(wgpu::Buffer, u32)>,
    mesh: Arc<Mesh>,
}

struct BedGpu {
    key: String,
    model: Option<(u64, [f32; 3], Aabb)>,
    plate_tris: (wgpu::Buffer, u32),
    exclude_tris: Option<(wgpu::Buffer, u32)>,
    grid_thin: (wgpu::Buffer, u32),
    grid_bold: (wgpu::Buffer, u32),
    logo: Option<(Tex, [f32; 4])>,
    parts: Vec<(Tex, [f32; 4])>,
}

struct PathChunk {
    inst: wgpu::Buffer,
    colors: wgpu::Buffer,
    moves: Vec<u32>,
}

struct ToolpathGpu {
    id: u64,
    data: Arc<Toolpaths>,
    chunks: Vec<PathChunk>,
    travel: Option<(wgpu::Buffer, u32)>,
    wipe: Option<(wgpu::Buffer, u32)>,
    dots: Vec<(MoveType, wgpu::Buffer, u32)>,
    color_key: Option<(ColorScheme, Option<(u32, u32)>)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pipe {
    MeshOpaque,
    MeshBlend,
    Line,
    Dot,
}

enum Cmd {
    Mesh { pipe: Pipe, mesh: u64, obj: u32 },
    Flat { vb: wgpu::Buffer, count: u32, slot: u32 },
    Lines { pipe: Pipe, vb: wgpu::Buffer, range: std::ops::Range<u32>, slot: u32 },
    Quad { tex: wgpu::BindGroup, slot: u32 },
    Path { inst: wgpu::Buffer, colors: wgpu::Buffer, range: std::ops::Range<u32>, slot: u32 },
}

/// Built-in mesh ids.
const ARROW_MESH: u64 = u64::MAX - 1;
const MARKER_MESH: u64 = u64::MAX - 2;
const BED_MESH_BASE: u64 = 0xF000_0000_0000_0000;

struct Palette {
    background: [f32; 4],
    bed_model: [f32; 4],
    grid_current: [f32; 4],
    grid_other: [f32; 4],
    plate_other: [f32; 4],
}

fn palette(theme: Theme) -> Palette {
    match theme {
        Theme::Dark => Palette {
            background: [0.329, 0.329, 0.353, 1.0],
            bed_model: [0.255, 0.255, 0.283, 1.0],
            grid_current: [0.298, 0.298, 0.3333, 1.0],
            grid_other: [0.431, 0.431, 0.463, 1.0],
            plate_other: [0.384, 0.384, 0.412, 1.0],
        },
        Theme::Light => Palette {
            background: [0.906, 0.906, 0.906, 1.0],
            bed_model: [0.3255, 0.337, 0.337, 1.0],
            grid_current: [0.5294, 0.5451, 0.5333, 1.0],
            grid_other: [0.89, 0.89, 0.89, 1.0],
            plate_other: [0.82, 0.82, 0.82, 1.0],
        },
    }
}
const ERROR_BACKGROUND: [f32; 4] = [0.753, 0.192, 0.039, 1.0];
const LINE_BOTTOM: [f32; 4] = [0.8, 0.8, 0.8, 0.4];
const EXCLUDE_CURRENT: [f32; 4] = [0.765, 0.7686, 0.7686, 1.0];
const EXCLUDE_OTHER: [f32; 4] = [0.9, 0.9, 0.9, 1.0];
/// Plate number / name colour (`PlateTextureForeground`).
const PLATE_TEXT: [u8; 3] = [0x00, 0xae, 0x42];

/// Colour of a volume as the official `set_render_color` + `adjust_color_for_rendering`.
fn volume_color(o: &crate::scene::SceneObject) -> [f32; 4] {
    if o.state.unprintable {
        return [0.0, 0.0, 0.0, 0.5];
    }
    if o.state.disabled {
        return [0.25, 0.25, 0.25, 1.0];
    }
    match o.kind {
        VolumeKind::Modifier => [1.0, 1.0, 0.0, 0.6],
        VolumeKind::NegativeVolume => [0.3, 0.3, 0.3, 0.4],
        VolumeKind::SupportEnforcer => [0.3, 0.3, 1.0, 0.4],
        VolumeKind::SupportBlocker => [1.0, 0.3, 0.3, 0.4],
        VolumeKind::Model => {
            let c = o.color;
            if c[3] < 0.1 {
                [1.0, 1.0, 1.0, 0.3]
            } else if c[0] < 0.2 && c[1] < 0.2 && c[2] < 0.2 {
                [0.2, 0.2, 0.2, c[3]]
            } else {
                c
            }
        }
    }
}

fn icon_file(icon: PlateIcon, plate: &crate::scene::Plate, dark: bool) -> String {
    let hover = plate.hovered_icon == Some(icon);
    let base = match icon {
        PlateIcon::Delete if plate.delete_disabled => "plate_close_ban",
        PlateIcon::Delete => "plate_close",
        PlateIcon::Orient => "plate_orient",
        PlateIcon::Arrange => "plate_arrange",
        PlateIcon::Lock if plate.locked => "plate_locked",
        PlateIcon::Lock => "plate_unlocked",
        PlateIcon::Settings if plate.has_settings => "plate_settings_changed",
        PlateIcon::Settings => "plate_settings",
        PlateIcon::FilamentMap => "plate_set_filament_map",
        PlateIcon::EditName => "plate_name_edit",
    };
    let hover = hover && !(icon == PlateIcon::Delete && plate.delete_disabled);
    format!("{base}{}{}.svg", if hover { "_hover" } else { "" }, if dark { "_dark" } else { "" })
}

fn icon_code(icon: PlateIcon) -> u32 {
    match icon {
        PlateIcon::EditName => 15,
        other => 1 + PlateIcon::RIGHT_COLUMN.iter().position(|i| *i == other).unwrap_or(0) as u32,
    }
}

fn mat(m: Mat4) -> [[f32; 4]; 4] {
    m.to_cols_array_2d()
}

/// Options for a [`Renderer`].
#[derive(Clone, Copy, Debug)]
pub struct RendererOptions {
    /// Byte order of the frames.
    pub format: PixelFormat,
    /// MSAA samples (1 or 4).
    pub msaa: u32,
}

impl Default for RendererOptions {
    fn default() -> Self {
        Self { format: PixelFormat::Rgba8, msaa: 4 }
    }
}

struct PickTargets {
    width: u32,
    height: u32,
    id: wgpu::Texture,
    pos: wgpu::Texture,
    normal: wgpu::Texture,
    depth: wgpu::TextureView,
}

struct LastFrame {
    scene: Arc<Scene>,
    camera: Camera,
    width: u32,
    height: u32,
    scale: f32,
    pick_valid: bool,
}

/// The offscreen renderer. Not `Sync`: use it from one thread (see [`crate::RenderWorker`]).
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: PixelFormat,
    msaa: u32,
    layouts: Layouts,
    pipes: Pipelines,
    sampler: wgpu::Sampler,
    globals: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    objs_buf: wgpu::Buffer,
    objs_cap: u64,
    objs_bind: wgpu::BindGroup,
    draw_buf: wgpu::Buffer,
    draw_cap: u64,
    draw_bind: wgpu::BindGroup,
    white: Tex,
    prism_ib: wgpu::Buffer,
    meshes: HashMap<u64, GpuMesh>,
    beds: Vec<BedGpu>,
    images: HashMap<String, Option<Tex>>,
    numbers: HashMap<u32, Tex>,
    names: HashMap<String, Tex>,
    toolpaths: Option<ToolpathGpu>,
    targets: Option<Targets>,
    pick_targets: Option<PickTargets>,
    last: Option<LastFrame>,
    frame_no: u64,
    timestamps: Option<(wgpu::QuerySet, wgpu::Buffer, wgpu::Buffer)>,
}

impl Renderer {
    /// A renderer on the shared GPU with default options (RGBA frames, 4× MSAA).
    pub fn new() -> Result<Self, RenderError> {
        Self::with_options(RendererOptions::default())
    }

    /// A renderer with explicit options.
    pub fn with_options(opt: RendererOptions) -> Result<Self, RenderError> {
        let gpu = shared_gpu()?;
        let device = gpu.device.clone();
        let queue = gpu.queue.clone();
        let format = match opt.format {
            PixelFormat::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
            PixelFormat::Bgra8 => wgpu::TextureFormat::Bgra8Unorm,
        };
        let msaa = if opt.msaa >= 4 { 4 } else { 1 };
        let layouts = Layouts::new(&device);
        let pipes = Pipelines::new(&device, &layouts, format, msaa);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<GlobalsU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &layouts.globals,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() }],
        });
        let (objs_buf, objs_bind) = Self::make_objs(&device, &layouts, 64);
        let (draw_buf, draw_bind) = Self::make_draw(&device, &layouts, 256);
        let white = upload_texture(&device, &queue, &layouts, &sampler, &Image { width: 1, height: 1, rgba: vec![255; 4] });
        let prism_ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("prism"),
            contents: bytemuck::cast_slice(&PRISM_INDICES),
            usage: wgpu::BufferUsages::INDEX,
        });
        let timestamps = device.features().contains(wgpu::Features::TIMESTAMP_QUERY).then(|| {
            let qs = device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("ts"), ty: wgpu::QueryType::Timestamp, count: 2 });
            let resolve = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ts-resolve"),
                size: 16,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let read = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ts-read"),
                size: 16,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            (qs, resolve, read)
        });
        let mut r = Self {
            device,
            queue,
            format: opt.format,
            msaa,
            layouts,
            pipes,
            sampler,
            globals,
            globals_bind,
            objs_buf,
            objs_cap: 64,
            objs_bind,
            draw_buf,
            draw_cap: 256,
            draw_bind,
            white,
            prism_ib,
            meshes: HashMap::new(),
            beds: vec![],
            images: HashMap::new(),
            numbers: HashMap::new(),
            names: HashMap::new(),
            toolpaths: None,
            targets: None,
            pick_targets: None,
            last: None,
            frame_no: 0,
            timestamps,
        };
        let arrow = Arc::new(assets::arrow_mesh(16, 1.25, 5.0, 0.5, 1.0));
        r.upload_mesh(ARROW_MESH, arrow);
        Ok(r)
    }

    /// The GPU's name.
    pub fn adapter_name() -> Option<String> {
        shared_gpu().ok().map(|g| format!("{} ({:?})", g.adapter.get_info().name, g.adapter.get_info().backend))
    }

    fn make_objs(device: &wgpu::Device, layouts: &Layouts, cap: u64) -> (wgpu::Buffer, wgpu::BindGroup) {
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("objects"),
            size: cap * std::mem::size_of::<ObjU>() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("objects"),
            layout: &layouts.objs,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() }],
        });
        (buf, bind)
    }

    fn make_draw(device: &wgpu::Device, layouts: &Layouts, cap: u64) -> (wgpu::Buffer, wgpu::BindGroup) {
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("draws"),
            size: cap * DRAW_SLOT,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("draws"),
            layout: &layouts.draw,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &buf, offset: 0, size: wgpu::BufferSize::new(std::mem::size_of::<DrawU>() as u64) }),
            }],
        });
        (buf, bind)
    }

    fn upload_mesh(&mut self, id: u64, mesh: Arc<Mesh>) {
        let idx: &[u32] = bytemuck::cast_slice(&mesh.indices);
        let vbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh-v"),
            contents: bytemuck::cast_slice(if mesh.positions.is_empty() { &[[0f32; 3]][..] } else { &mesh.positions }),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let ibuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh-i"),
            contents: bytemuck::cast_slice(if idx.is_empty() { &[0u32, 0, 0][..] } else { idx }),
            usage: wgpu::BufferUsages::INDEX,
        });
        let m = GpuMesh {
            vbuf,
            ibuf,
            index_count: idx.len() as u32,
            triangles: mesh.indices.len() as u64,
            aabb: mesh.aabb(),
            last_used: self.frame_no,
            edges: None,
            mesh,
        };
        self.meshes.insert(id, m);
    }

    fn ensure_mesh(&mut self, id: u64, mesh: &Arc<Mesh>) {
        match self.meshes.get_mut(&id) {
            Some(m) => m.last_used = self.frame_no,
            None => self.upload_mesh(id, mesh.clone()),
        }
    }

    /// Number of meshes held on the GPU.
    pub fn cached_meshes(&self) -> usize {
        self.meshes.len()
    }

    fn image(&mut self, path: &std::path::Path, max_px: u32) -> Option<Tex> {
        let key = format!("{}@{max_px}", path.display());
        if let Some(t) = self.images.get(&key) {
            return t.clone();
        }
        let t = match assets::load_image(path, max_px) {
            Ok(img) => Some(upload_texture(&self.device, &self.queue, &self.layouts, &self.sampler, &img)),
            Err(e) => {
                log::warn!("texture: {e}");
                None
            }
        };
        self.images.insert(key, t.clone());
        t
    }

    fn number_tex(&mut self, index: u32) -> Option<Tex> {
        if let Some(t) = self.numbers.get(&index) {
            return Some(t.clone());
        }
        let label = format!("{:02}", index + 1);
        let img = assets::rasterize_text(&label, PLATE_TEXT, 64.0).ok()?;
        // Fill the square quad's width, centred vertically (the official texture is about square).
        let side = img.width.max(img.height);
        let mut sq = Image { width: side, height: side, rgba: vec![0; (side * side * 4) as usize] };
        let (ox, oy) = ((side - img.width) / 2, (side - img.height) / 2);
        for y in 0..img.height {
            let src = &img.rgba[(y * img.width * 4) as usize..((y + 1) * img.width * 4) as usize];
            let o = (((y + oy) * side + ox) * 4) as usize;
            sq.rgba[o..o + src.len()].copy_from_slice(src);
        }
        for p in sq.rgba.chunks_exact_mut(4).filter(|p| p[3] == 0) {
            p[..3].copy_from_slice(&PLATE_TEXT);
        }
        let t = upload_texture(&self.device, &self.queue, &self.layouts, &self.sampler, &sq);
        self.numbers.insert(index, t.clone());
        Some(t)
    }

    fn name_tex(&mut self, name: &str) -> Option<Tex> {
        if let Some(t) = self.names.get(name) {
            return Some(t.clone());
        }
        let mut img = assets::rasterize_text(name, PLATE_TEXT, 64.0).ok()?;
        for p in img.rgba.chunks_exact_mut(4).filter(|p| p[3] == 0) {
            p[..3].copy_from_slice(&PLATE_TEXT);
        }
        let t = upload_texture(&self.device, &self.queue, &self.layouts, &self.sampler, &img);
        self.names.insert(name.to_string(), t.clone());
        Some(t)
    }

    fn line_buffer(&self, lines: &[LineInst]) -> wgpu::Buffer {
        let dummy = [LineInst { p0: [0.0; 3], p1: [0.0; 3], color: [0; 4], width: 0.0, id: 0 }];
        self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("lines"),
            contents: bytemuck::cast_slice(if lines.is_empty() { &dummy[..] } else { lines }),
            usage: wgpu::BufferUsages::VERTEX,
        })
    }

    fn tri_buffer(&self, pts: &[[f32; 2]], z: f32) -> (wgpu::Buffer, u32) {
        let v: Vec<[f32; 3]> = crate::bed::triangulate(pts).into_iter().map(|p| [p[0], p[1], z]).collect();
        let v = if v.is_empty() { vec![[0.0; 3]; 3] } else { v };
        let b = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("tris"),
            contents: bytemuck::cast_slice(&v),
            usage: wgpu::BufferUsages::VERTEX,
        });
        (b, v.len() as u32)
    }

    fn bed_gpu(&mut self, bed: &BedSpec) -> usize {
        let key = bed.cache_key();
        if let Some(i) = self.beds.iter().position(|b| b.key == key) {
            return i;
        }
        let mk_lines = |segs: &[[[f32; 2]; 2]], w: f32| -> Vec<LineInst> {
            segs.iter().map(|s| LineInst { p0: [s[0][0], s[0][1], GROUND_Z], p1: [s[1][0], s[1][1], GROUND_Z], color: [255; 4], width: w, id: 0 }).collect()
        };
        let (thin, bold) = bed.grid_lines();
        let thin_l = mk_lines(&thin, 1.0);
        let bold_l = mk_lines(&bold, 2.0);
        let grid_thin = (self.line_buffer(&thin_l), thin_l.len() as u32);
        let grid_bold = (self.line_buffer(&bold_l), bold_l.len() as u32);
        let plate_tris = self.tri_buffer(&bed.plate_polygon(), GROUND_Z);
        let ex = bed.exclude_polygon();
        let exclude_tris = (ex.len() >= 3).then(|| self.tri_buffer(&ex, GROUND_Z));
        let model = bed.model.as_ref().and_then(|p| {
            let mesh = assets::cached_stl(p)?;
            let id = BED_MESH_BASE | (fxhash(&p.to_string_lossy()) & 0x0FFF_FFFF_FFFF_FFFF);
            let pb = bed.printable_box();
            let name = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            let offset = if name.contains("bbl-3dp-") {
                [pb.center().x - pb.max[0] / 2.0, pb.center().y - pb.max[1] / 2.0, -0.41 + GROUND_Z]
            } else {
                [pb.center().x, pb.center().y, -0.03]
            };
            let mb = mesh.aabb();
            let bbox = Aabb {
                min: [mb.min[0] + offset[0], mb.min[1] + offset[1], mb.min[2] + offset[2]],
                max: [mb.max[0] + offset[0], mb.max[1] + offset[1], mb.max[2] + offset[2]],
            };
            self.upload_mesh(id, mesh);
            Some((id, offset, bbox))
        });
        let logo = match (&bed.texture, &model) {
            (Some(t), Some((_, _, bb))) => self.image(t, 2048).map(|tex| (tex, [bb.min[0], bb.min[1], bb.max[0], bb.max[1]])),
            _ => None,
        };
        let parts = bed
            .bed_type_parts()
            .into_iter()
            .filter_map(|p| {
                let px = if p.rect[2] > p.rect[3] { 2048 } else { 2048 };
                self.image(&p.file, px).map(|t| (t, [p.rect[0], p.rect[1], p.rect[0] + p.rect[2], p.rect[1] + p.rect[3]]))
            })
            .collect();
        self.beds.push(BedGpu { key, model, plate_tris, exclude_tris, grid_thin, grid_bold, logo, parts });
        self.beds.len() - 1
    }

    fn toolpath_gpu(&mut self, view: &ToolpathView) {
        let data = &view.data;
        if self.toolpaths.as_ref().is_some_and(|t| t.id == data.id && Arc::ptr_eq(&t.data, data)) {
            return;
        }
        let t0 = Instant::now();
        const CHUNK: usize = 1 << 20;
        let mut chunks = vec![];
        let (mut inst, mut moves) = (Vec::with_capacity(CHUNK.min(data.moves.len())), Vec::with_capacity(CHUNK.min(data.moves.len())));
        let (mut travel, mut wipe) = (vec![], vec![]);
        let mut dots: Vec<(MoveType, Vec<LineInst>)> = vec![];
        let flush = |inst: &mut Vec<PathInst>, moves: &mut Vec<u32>, chunks: &mut Vec<PathChunk>, device: &wgpu::Device| {
            if inst.is_empty() {
                return;
            }
            let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("path-inst"),
                contents: bytemuck::cast_slice(inst),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let cb = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("path-color"),
                size: inst.len() as u64 * 4,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            chunks.push(PathChunk { inst: ib, colors: cb, moves: std::mem::take(moves) });
            inst.clear();
        };
        let m = &data.moves;
        for i in 1..m.len() {
            let (a, b) = (&m[i - 1], &m[i]);
            match b.kind {
                MoveType::Extrude if b.width > 0.0 && b.height > 0.0 => {
                    let has_prev = i >= 2 && a.kind == MoveType::Extrude;
                    let prev = if has_prev { m[i - 2].position } else { a.position };
                    inst.push(PathInst { p0: a.position, p1: b.position, prev, wh: [b.width, b.height], mv: i as u32, info: b.role as u32 | (has_prev as u32) << 8 });
                    moves.push(i as u32);
                    if inst.len() == CHUNK {
                        flush(&mut inst, &mut moves, &mut chunks, &self.device);
                    }
                }
                MoveType::Travel => {
                    let flag = if b.delta_extruder < 0.0 { 0 } else if b.delta_extruder > 0.0 { 1 } else { 2 };
                    let c = [TRAVEL_COLORS[2], TRAVEL_COLORS[1], TRAVEL_COLORS[0]][flag];
                    travel.push(LineInst { p0: a.position, p1: b.position, color: rgba8(c), width: 1.0, id: i as u32 });
                }
                MoveType::Wipe => wipe.push(LineInst { p0: a.position, p1: b.position, color: rgba8(WIPE_COLOR), width: 1.0, id: i as u32 }),
                MoveType::Retract | MoveType::Unretract | MoveType::Seam | MoveType::ToolChange | MoveType::ColorChange | MoveType::PausePrint | MoveType::CustomGCode => {
                    let c = OPTIONS_COLORS[b.kind as usize - 1];
                    let d = LineInst { p0: b.position, p1: b.position, color: rgba8(c), width: 7.0, id: i as u32 };
                    match dots.iter_mut().find(|(k, _)| *k == b.kind) {
                        Some((_, v)) => v.push(d),
                        None => dots.push((b.kind, vec![d])),
                    }
                }
                _ => {}
            }
        }
        flush(&mut inst, &mut moves, &mut chunks, &self.device);
        let lb = |v: &Vec<LineInst>| (!v.is_empty()).then(|| (self.line_buffer(v), v.len() as u32));
        let gpu = ToolpathGpu {
            id: data.id,
            data: data.clone(),
            travel: lb(&travel),
            wipe: lb(&wipe),
            dots: dots.iter().map(|(k, v)| (*k, self.line_buffer(v), v.len() as u32)).collect(),
            chunks,
            color_key: None,
        };
        log::debug!("toolpaths: {} segments uploaded in {:.1} ms", gpu.chunks.iter().map(|c| c.moves.len()).sum::<usize>(), t0.elapsed().as_secs_f64() * 1e3);
        self.toolpaths = Some(gpu);
    }

    fn recolor_toolpaths(&mut self, view: &ToolpathView) {
        let Some(tp) = self.toolpaths.as_mut() else { return };
        let key = (view.scheme, view.range.map(|(a, b)| (a.to_bits(), b.to_bits())));
        if tp.color_key == Some(key) {
            return;
        }
        let data = &tp.data;
        let range = view.range.or_else(|| data.range(view.scheme));
        let mut buf = vec![];
        for c in &tp.chunks {
            buf.clear();
            buf.extend(c.moves.iter().map(|&i| u32::from_le_bytes(rgba8(data.extrusion_color(&data.moves[i as usize], view.scheme, range)))));
            self.queue.write_buffer(&c.colors, 0, bytemuck::cast_slice(&buf));
        }
        tp.color_key = Some(key);
    }

    fn ensure_targets(&mut self, w: u32, h: u32) {
        if self.targets.as_ref().is_some_and(|t| t.width == w && t.height == h) {
            return;
        }
        let fmt = match self.format {
            PixelFormat::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
            PixelFormat::Bgra8 => wgpu::TextureFormat::Bgra8Unorm,
        };
        self.targets = Some(Targets::new(&self.device, &self.layouts, &self.sampler, fmt, w, h, self.msaa));
    }

    fn globals_for(&self, m: &CameraMatrices, w: u32, h: u32, scale: f32, ortho: bool) -> GlobalsU {
        GlobalsU {
            view: mat(m.view.as_mat4()),
            proj: mat(m.proj.as_mat4()),
            view_proj: mat(m.view_proj.as_mat4()),
            eye: [m.eye.x as f32, m.eye.y as f32, m.eye.z as f32, 1.0],
            viewport: [w as f32, h as f32, scale, if ortho { 1.0 } else { 0.0 }],
        }
    }

    /// The camera adjusted to the frame: viewport in logical pixels, a scene box when unset.
    fn frame_camera(camera: &Camera, scene: &Scene, w: u32, h: u32, scale: f32) -> Camera {
        let mut c = *camera;
        c.set_viewport(w as f64 / scale as f64, h as f64 / scale as f64);
        if c.scene_box.is_none() {
            let b = scene.scene_aabb();
            c.scene_box = (!b.is_empty()).then_some(b);
        }
        c
    }

    /// Objects buffer contents: the scene's volumes, then built-ins (bed model, axes, tool marker).
    #[allow(clippy::type_complexity)]
    fn build_objects(&mut self, scene: &Scene, cam: &Camera, bed_idx: Option<usize>) -> (Vec<ObjU>, Vec<(u64, usize)>, Option<(u64, usize)>, Vec<(u64, usize)>, Option<(u64, usize)>) {
        let mut objs = Vec::with_capacity(scene.objects.len() + 5);
        let mut scene_meshes = Vec::with_capacity(scene.objects.len());
        let thumb = scene.thumbnail_lighting;
        for (i, o) in scene.objects.iter().enumerate() {
            self.ensure_mesh(o.mesh.id, &o.mesh.mesh);
            let (pv_min, pv_max) = match o.print_volume {
                Some(b) => ([b.min[0], b.min[1], b.min[2], 1.0], [b.max[0], b.max[1], b.max[2], 0.0]),
                None => ([0.0; 4], [0.0; 4]),
            };
            objs.push(ObjU {
                model: mat(o.transform),
                color: volume_color(o),
                pv_min,
                pv_max,
                params: [if thumb { 1.0 } else { 0.0 }, if thumb { 0.1 } else { 0.0 }, 0.0, 0.0],
                ids: [i as u32 + 1, o.state.selected as u32 | (o.state.hovered as u32) << 1, 0, 0],
            });
            scene_meshes.push((o.mesh.id, objs.len() - 1));
        }
        let pal = palette(scene.theme);
        let plate = scene.current_plate().cloned();
        let mut bed_model = None;
        let mut axes = vec![];
        if let (Some(bi), Some(plate)) = (bed_idx, plate.as_ref()) {
            let (o0, o1) = (plate.origin[0], plate.origin[1]);
            if let Some((id, off, _)) = self.beds[bi].model {
                if cam.is_looking_downward() {
                    self.meshes.get_mut(&id).map(|m| m.last_used = self.frame_no);
                    objs.push(ObjU {
                        model: mat(Mat4::from_translation(Vec3::new(off[0] + o0, off[1] + o1, off[2]))),
                        color: pal.bed_model,
                        params: [2.0, 0.0, 0.0, 0.0],
                        ..Default::default()
                    });
                    bed_model = Some((id, objs.len() - 1));
                }
            }
            if scene.show_axes {
                let bed = scene.bed.as_ref().unwrap();
                let pb = bed.printable_box();
                let stem = 0.1 * pb.size().max_element();
                let base = Mat4::from_translation(Vec3::new(o0, o1, GROUND_Z)) * Mat4::from_scale(Vec3::ONE);
                let stretch = |r: Mat4| base * r * Mat4::from_cols_array(&[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
                for (rot, color) in [
                    (Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2), [1.0, 0.0, 0.0, 1.0]),
                    (Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2), [0.0, 1.0, 0.0, 1.0]),
                    (Mat4::IDENTITY, [0.0, 0.0, 1.0, 1.0]),
                ] {
                    // The arrow mesh has a 1 mm stem: stretch it to the official stem length (0.1 × bed size).
                    let _ = stretch;
                    let m = base * rot;
                    objs.push(ObjU { model: mat(m), color, params: [1.0, 0.0, 0.0, 0.0], ..Default::default() });
                    let id = self.arrow_for(stem);
                    axes.push((id, objs.len() - 1));
                }
            }
        }
        let mut marker = None;
        if let Some(view) = scene.toolpaths.as_ref().filter(|v| v.show_tool_marker) {
            if let Some(p) = view.tool_position() {
                if let Some(mesh) = self.marker_mesh() {
                    let h = mesh.aabb().size().z;
                    let pos = Vec3::from(p) + Vec3::from(view.offset);
                    let m = Mat4::from_translation(pos) * Mat4::from_translation(Vec3::new(0.0, 0.0, h)) * Mat4::from_rotation_x(std::f32::consts::PI);
                    objs.push(ObjU { model: mat(m), color: [1.0, 1.0, 1.0, 0.5], params: [1.0, 0.0, 0.0, 0.0], ..Default::default() });
                    marker = Some((MARKER_MESH, objs.len() - 1));
                }
            }
        }
        (objs, scene_meshes, bed_model, axes, marker)
    }

    fn arrow_for(&mut self, stem: f32) -> u64 {
        let id = ARROW_MESH - 16 - (stem * 10.0).round() as u64;
        if !self.meshes.contains_key(&id) {
            self.upload_mesh(id, Arc::new(assets::arrow_mesh(16, 1.25, 5.0, 0.5, stem)));
        }
        self.meshes.get_mut(&id).unwrap().last_used = self.frame_no;
        id
    }

    fn marker_mesh(&mut self) -> Option<Arc<Mesh>> {
        if let Some(m) = self.meshes.get_mut(&MARKER_MESH) {
            m.last_used = self.frame_no;
            return Some(m.mesh.clone());
        }
        let p = bambu_core::paths::bambu_studio_resources().join("profiles/BBL/bbl-3dp-hotend.stl");
        let mesh = assets::cached_stl(&p).unwrap_or_else(|| Arc::new(assets::arrow_mesh(16, 1.5, 3.0, 0.8, 3.0)));
        self.upload_mesh(MARKER_MESH, mesh.clone());
        Some(mesh)
    }

    fn upload_objs(&mut self, objs: &[ObjU]) {
        let n = objs.len().max(1) as u64;
        if n > self.objs_cap {
            let cap = n.next_power_of_two();
            let (b, g) = Self::make_objs(&self.device, &self.layouts, cap);
            self.objs_buf = b;
            self.objs_bind = g;
            self.objs_cap = cap;
        }
        if !objs.is_empty() {
            self.queue.write_buffer(&self.objs_buf, 0, bytemuck::cast_slice(objs));
        }
    }

    fn upload_draws(&mut self, draws: &[DrawU]) {
        let n = draws.len().max(1) as u64;
        if n > self.draw_cap {
            let cap = n.next_power_of_two();
            let (b, g) = Self::make_draw(&self.device, &self.layouts, cap);
            self.draw_buf = b;
            self.draw_bind = g;
            self.draw_cap = cap;
        }
        let mut bytes = vec![0u8; (draws.len() as u64 * DRAW_SLOT) as usize];
        for (i, d) in draws.iter().enumerate() {
            let o = i * DRAW_SLOT as usize;
            bytes[o..o + std::mem::size_of::<DrawU>()].copy_from_slice(bytemuck::bytes_of(d));
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.draw_buf, 0, &bytes);
        }
    }

    /// Plate drawings as commands (main pass) or pick commands.
    fn plate_cmds(&mut self, scene: &Scene, cam: &Camera, bi: usize, draws: &mut Vec<DrawU>, cmds: &mut Vec<Cmd>, pick: bool) {
        let Some(bed) = scene.bed.clone() else { return };
        let pal = palette(scene.theme);
        let dark = scene.theme == Theme::Dark;
        let bottom = !cam.is_looking_downward();
        let mut slot = |d: DrawU, draws: &mut Vec<DrawU>| {
            draws.push(d);
            draws.len() as u32 - 1
        };
        let mut order: Vec<&crate::scene::Plate> = scene.plates.iter().filter(|p| !p.current).collect();
        order.extend(scene.plates.iter().filter(|p| p.current));
        let cur_idx = scene.current_plate().map(|p| p.index);
        let (plate_tris, exclude, thin, bold) = {
            let b = &self.beds[bi];
            (b.plate_tris.clone(), b.exclude_tris.clone(), b.grid_thin.clone(), b.grid_bold.clone())
        };
        for p in &order {
            let current = Some(p.index) == cur_idx;
            let off = [p.origin[0], p.origin[1], 0.0, 0.0];
            if pick {
                let s = slot(DrawU { offset: off, flags: [0, PICK_PLATE | p.index << 8, 0, 0], ..Default::default() }, draws);
                cmds.push(Cmd::Flat { vb: plate_tris.0.clone(), count: plate_tris.1, slot: s });
                continue;
            }
            if !bottom {
                if !current {
                    let s = slot(DrawU { offset: off, color: pal.plate_other, ..Default::default() }, draws);
                    cmds.push(Cmd::Flat { vb: plate_tris.0.clone(), count: plate_tris.1, slot: s });
                }
                if let Some((vb, n)) = &exclude {
                    let s = slot(DrawU { offset: off, color: if current { EXCLUDE_CURRENT } else { EXCLUDE_OTHER }, ..Default::default() }, draws);
                    cmds.push(Cmd::Flat { vb: vb.clone(), count: *n, slot: s });
                }
            }
            if scene.show_grid {
                let color = if bottom { LINE_BOTTOM } else if current { pal.grid_current } else { pal.grid_other };
                for (vb, n) in [&thin, &bold] {
                    let s = slot(DrawU { offset: off, color, ..Default::default() }, draws);
                    cmds.push(Cmd::Lines { pipe: Pipe::Line, vb: vb.clone(), range: 0..*n, slot: s });
                }
            }
        }
        // Textures: logo and bed-type labels on the current plate, icons and labels on all.
        let alpha = if bottom { 0.25 } else { 1.0 };
        for p in &order {
            let current = Some(p.index) == cur_idx;
            let off = [p.origin[0], p.origin[1], 0.0, 0.0];
            let mut quad = |tex: &Tex, rect: [f32; 4], z: f32, id: u32, draws: &mut Vec<DrawU>, cmds: &mut Vec<Cmd>| {
                let s = slot(DrawU { offset: off, rect, misc: [z, alpha, 1.0, 1.0], flags: [0, id, 0, 0], ..Default::default() }, draws);
                cmds.push(Cmd::Quad { tex: tex.bind.clone(), slot: s });
            };
            if current && !bottom && !pick {
                let b = &self.beds[bi];
                let (logo, parts) = (b.logo.clone(), b.parts.clone());
                if let Some((t, r)) = logo {
                    quad(&t, r, GROUND_Z + 0.01, 0, draws, cmds);
                }
                for (t, r) in parts {
                    quad(&t, r, GROUND_Z + 0.02, 0, draws, cmds);
                }
            }
            if !scene.show_plate_labels || !bed.bbl {
                continue;
            }
            let plate_id = PICK_PLATE | p.index << 8;
            let mut icons: Vec<PlateIcon> = PlateIcon::RIGHT_COLUMN[..5].to_vec();
            if p.show_filament_map {
                icons.push(PlateIcon::FilamentMap);
            }
            for (k, icon) in icons.iter().enumerate() {
                if let Some(f) = bed.image(&icon_file(*icon, p, dark)) {
                    if let Some(t) = self.image(&f, 128) {
                        quad(&t, bed.icon_rect(k), GROUND_Z, plate_id | icon_code(*icon), draws, cmds);
                    }
                }
            }
            let mut name_w = 0.0;
            if !p.name.is_empty() {
                if let Some(t) = self.name_tex(&p.name) {
                    let r = bed.name_rect(t.aspect);
                    name_w = r[2] - r[0] + 1.0;
                    if !pick {
                        quad(&t, r, GROUND_Z, 0, draws, cmds);
                    }
                }
            }
            if let Some(f) = bed.image(&icon_file(PlateIcon::EditName, p, dark)) {
                if let Some(t) = self.image(&f, 128) {
                    quad(&t, bed.name_edit_icon_rect(name_w), GROUND_Z, plate_id | icon_code(PlateIcon::EditName), draws, cmds);
                }
            }
            if !pick {
                if let Some(t) = self.number_tex(p.index) {
                    quad(&t, bed.number_rect(), GROUND_Z, 0, draws, cmds);
                }
            }
        }
    }

    /// Render a frame of `width` × `height` pixels at HiDPI `scale` (pixels per logical point).
    pub fn render(&mut self, scene: &Arc<Scene>, camera: &Camera, width: u32, height: u32, scale: f32) -> Result<Frame, RenderError> {
        let t_start = Instant::now();
        if width == 0 || height == 0 {
            return Err(RenderError::Invalid("empty frame".into()));
        }
        let max = self.device.limits().max_texture_dimension_2d;
        if width > max || height > max {
            return Err(RenderError::Invalid(format!("frame larger than {max}")));
        }
        self.frame_no += 1;
        let scale = scale.max(0.1);
        let cam = Self::frame_camera(camera, scene, width, height, scale);
        let m = cam.matrices();
        self.ensure_targets(width, height);
        let g = self.globals_for(&m, width, height, scale, cam.projection == crate::camera::Projection::Orthographic);
        self.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));

        let bed_idx = scene.bed.as_ref().filter(|_| !scene.plates.is_empty()).map(|b| self.bed_gpu(b));
        let (objs, scene_meshes, bed_model, axes, marker) = self.build_objects(scene, &cam, bed_idx);
        self.upload_objs(&objs);

        let mut draws: Vec<DrawU> = vec![DrawU::default()];
        let mut opaque = vec![];
        let mut blended: Vec<(f64, Cmd)> = vec![];
        let mut triangles = 0u64;
        let eye = m.eye;
        for (i, o) in scene.objects.iter().enumerate() {
            let (id, oi) = scene_meshes[i];
            let mesh = &self.meshes[&id];
            triangles += mesh.triangles;
            let c = objs[oi].color;
            if c[3] < 0.999 {
                let center = crate::scene::transform_aabb(&mesh.aabb, &o.transform).center().as_dvec3();
                blended.push(((center - eye).length(), Cmd::Mesh { pipe: Pipe::MeshBlend, mesh: id, obj: oi as u32 }));
            } else {
                opaque.push(Cmd::Mesh { pipe: Pipe::MeshOpaque, mesh: id, obj: oi as u32 });
            }
        }
        if let Some((id, oi)) = bed_model {
            triangles += self.meshes[&id].triangles;
            opaque.push(Cmd::Mesh { pipe: Pipe::MeshOpaque, mesh: id, obj: oi as u32 });
        }
        for (id, oi) in &axes {
            opaque.push(Cmd::Mesh { pipe: Pipe::MeshOpaque, mesh: *id, obj: *oi as u32 });
        }
        if let Some((id, oi)) = marker {
            blended.push((0.0, Cmd::Mesh { pipe: Pipe::MeshBlend, mesh: id, obj: oi as u32 }));
        }

        // Toolpaths.
        let mut segments = 0u64;
        let mut path_cmds = vec![];
        let mut path_lines = vec![];
        if let Some(view) = &scene.toolpaths {
            self.toolpath_gpu(view);
            self.recolor_toolpaths(view);
            let (lo, top) = view.visible_moves();
            let off = [view.offset[0], view.offset[1], view.offset[2], 0.0];
            let d = DrawU { offset: off, vis: [lo[0], lo[1], top[0], top[1]], flags: [view.top_layer_only as u32, 0, view.hidden_roles, 0], ..Default::default() };
            draws.push(d);
            let slot = draws.len() as u32 - 1;
            let tp = self.toolpaths.as_ref().unwrap();
            let (first, last) = (lo[0].min(top[0]), top[1]);
            for c in &tp.chunks {
                let a = c.moves.partition_point(|&mv| mv < first) as u32;
                let b = c.moves.partition_point(|&mv| mv <= last) as u32;
                if b > a {
                    segments += (b - a) as u64;
                    path_cmds.push(Cmd::Path { inst: c.inst.clone(), colors: c.colors.clone(), range: a..b, slot });
                }
            }
            let mut add_lines = |buf: &Option<(wgpu::Buffer, u32)>, on: bool, pipe: Pipe| {
                if let (Some((vb, n)), true) = (buf, on) {
                    path_lines.push(Cmd::Lines { pipe, vb: vb.clone(), range: 0..*n, slot });
                }
            };
            add_lines(&tp.travel, view.show_travel, Pipe::Line);
            add_lines(&tp.wipe, view.show_wipe, Pipe::Line);
            for (k, vb, n) in &tp.dots {
                let on = match k {
                    MoveType::Retract => view.show_retractions,
                    MoveType::Unretract => view.show_unretractions,
                    MoveType::Seam => view.show_seams,
                    MoveType::ToolChange => view.show_tool_changes,
                    _ => false,
                };
                if on {
                    path_lines.push(Cmd::Lines { pipe: Pipe::Dot, vb: vb.clone(), range: 0..*n, slot });
                }
            }
        }

        let mut plate = vec![];
        if let Some(bi) = bed_idx {
            self.plate_cmds(scene, &cam, bi, &mut draws, &mut plate, false);
        }

        // Selection box corners (white, 2 px) and wireframe.
        let mut overlay_lines: Vec<LineInst> = vec![];
        if let Some(b) = scene.selection_box.filter(|b| !b.is_empty()) {
            overlay_lines.extend(corner_lines(&b, [255; 4], 2.0));
        }
        let mut wire = vec![];
        if scene.wireframe {
            for (i, o) in scene.objects.iter().enumerate() {
                let id = scene_meshes[i].0;
                let gm = self.meshes.get_mut(&id).unwrap();
                if gm.edges.is_none() {
                    let lines = edge_lines(&gm.mesh);
                    let buf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("edges"),
                        contents: bytemuck::cast_slice(if lines.is_empty() { &[[0u8; 36]][..] } else { bytemuck::cast_slice::<LineInst, [u8; 36]>(&lines) }),
                        usage: wgpu::BufferUsages::VERTEX,
                    });
                    self.meshes.get_mut(&id).unwrap().edges = Some((buf, lines.len() as u32));
                }
                let (vb, n) = self.meshes[&id].edges.clone().unwrap();
                draws.push(DrawU { color: [0.1, 0.1, 0.1, 1.0], ..Default::default() });
                let _ = o;
                wire.push((vb, n, draws.len() as u32 - 1, i));
            }
        }
        // Wireframe lines are in object space: bake the transform into per-object copies is costly,
        // so the line shader's offset is used only for translation; rotated objects get their edges
        // transformed on the CPU here.
        let mut wire_cmds = vec![];
        for (vb, n, slot, i) in wire {
            let o = &scene.objects[i];
            let t = o.transform;
            if t.x_axis.truncate() == Vec3::X && t.y_axis.truncate() == Vec3::Y && t.z_axis.truncate() == Vec3::Z {
                draws[slot as usize].offset = [t.w_axis.x, t.w_axis.y, t.w_axis.z, 0.0];
                wire_cmds.push(Cmd::Lines { pipe: Pipe::Line, vb, range: 0..n, slot });
            } else {
                let lines: Vec<LineInst> = edge_lines(&o.mesh.mesh)
                    .into_iter()
                    .map(|mut l| {
                        l.p0 = t.transform_point3(Vec3::from(l.p0)).to_array();
                        l.p1 = t.transform_point3(Vec3::from(l.p1)).to_array();
                        l
                    })
                    .collect();
                let vb = self.line_buffer(&lines);
                wire_cmds.push(Cmd::Lines { pipe: Pipe::Line, vb, range: 0..lines.len() as u32, slot });
            }
        }
        let overlay_vb = (!overlay_lines.is_empty()).then(|| self.line_buffer(&overlay_lines));
        self.upload_draws(&draws);

        blended.sort_by(|a, b| b.0.total_cmp(&a.0));
        let has_mask = scene.objects.iter().any(|o| o.state.selected || o.state.hovered);
        let bg = if scene.transparent_background {
            [0.0; 4]
        } else if scene.error_background {
            ERROR_BACKGROUND
        } else {
            palette(scene.theme).background
        };

        let t_encode = Instant::now();
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let t = self.targets.as_ref().unwrap();
        let ts = self.timestamps.as_ref();
        let n_passes = 1 + if has_mask { 3 } else { 0 };
        let mut pass_i = 0;
        let mut tsw = |i: &mut usize| {
            let first = *i == 0;
            let last = *i == n_passes - 1;
            *i += 1;
            ts.filter(|_| first || last).map(|(qs, _, _)| wgpu::RenderPassTimestampWrites {
                query_set: qs,
                beginning_of_pass_write_index: first.then_some(0),
                end_of_pass_write_index: last.then_some(1),
            })
        };

        if has_mask {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("silhouette"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: t.mask_msaa.as_ref().unwrap_or(&t.mask_view),
                    depth_slice: None,
                    resolve_target: t.mask_msaa.as_ref().map(|_| &t.mask_view),
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.mask_depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: tsw(&mut pass_i),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.bind_common(&mut pass);
            pass.set_pipeline(&self.pipes.mesh_mask);
            for (i, o) in scene.objects.iter().enumerate() {
                if o.state.selected || o.state.hovered {
                    let (id, oi) = scene_meshes[i];
                    let gm = &self.meshes[&id];
                    pass.set_vertex_buffer(0, gm.vbuf.slice(..));
                    pass.set_index_buffer(gm.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..gm.index_count, 0, oi as u32..oi as u32 + 1);
                }
            }
            drop(pass);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("blur"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.blur_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: tsw(&mut pass_i),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.bind_common(&mut pass);
            pass.set_bind_group(3, &t.mask_bind, &[]);
            pass.set_pipeline(&self.pipes.blur);
            pass.draw(0..3, 0..1);
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: t.msaa_color.as_ref().unwrap_or(&t.color_view),
                    depth_slice: None,
                    resolve_target: t.msaa_color.as_ref().map(|_| &t.color_view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: bg[0] as f64, g: bg[1] as f64, b: bg[2] as f64, a: bg[3] as f64 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: tsw(&mut pass_i),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.bind_common(&mut pass);
            self.encode(&mut pass, &opaque);
            self.encode(&mut pass, &path_cmds);
            self.encode(&mut pass, &plate);
            self.encode(&mut pass, &path_lines);
            let blended: Vec<Cmd> = blended.into_iter().map(|(_, c)| c).collect();
            self.encode(&mut pass, &blended);
            if let Some(vb) = &overlay_vb {
                self.encode(&mut pass, &[Cmd::Lines { pipe: Pipe::Line, vb: vb.clone(), range: 0..overlay_lines.len() as u32, slot: 0 }]);
            }
            self.encode(&mut pass, &wire_cmds);
        }
        if has_mask {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: tsw(&mut pass_i),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.bind_common(&mut pass);
            pass.set_bind_group(3, &t.blur_bind, &[]);
            pass.set_pipeline(&self.pipes.composite);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &t.color, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &t.readback, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(t.padded_row), rows_per_image: Some(height) } },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        if let Some((qs, resolve, read)) = ts {
            encoder.resolve_query_set(qs, 0..2, resolve, 0);
            encoder.copy_buffer_to_buffer(resolve, 0, read, 0, 16);
        }
        let encode_ms = t_encode.elapsed().as_secs_f64() * 1e3;
        self.queue.submit(Some(encoder.finish()));
        let pixels = self.read_frame(width, height)?;
        let gpu_ms = self.read_timestamps();

        self.last = Some(LastFrame { scene: scene.clone(), camera: cam, width, height, scale, pick_valid: false });
        self.evict();
        Ok(Frame {
            width,
            height,
            format: self.format,
            pixels,
            stats: FrameStats { gpu_ms, encode_ms, total_ms: t_start.elapsed().as_secs_f64() * 1e3, triangles, segments },
        })
    }

    fn bind_common(&self, pass: &mut wgpu::RenderPass) {
        pass.set_bind_group(0, &self.globals_bind, &[]);
        pass.set_bind_group(1, &self.objs_bind, &[]);
        pass.set_bind_group(2, &self.draw_bind, &[0]);
        pass.set_bind_group(3, &self.white.bind, &[]);
    }

    fn encode(&self, pass: &mut wgpu::RenderPass, cmds: &[Cmd]) {
        self.encode_with(pass, cmds, false)
    }

    fn encode_with(&self, pass: &mut wgpu::RenderPass, cmds: &[Cmd], pick: bool) {
        for c in cmds {
            match c {
                Cmd::Mesh { pipe, mesh, obj } => {
                    let gm = &self.meshes[mesh];
                    pass.set_pipeline(if pick {
                        &self.pipes.mesh_pick
                    } else if *pipe == Pipe::MeshBlend {
                        &self.pipes.mesh_blend
                    } else {
                        &self.pipes.mesh_opaque
                    });
                    pass.set_vertex_buffer(0, gm.vbuf.slice(..));
                    pass.set_index_buffer(gm.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..gm.index_count, 0, *obj..*obj + 1);
                }
                Cmd::Flat { vb, count, slot } => {
                    pass.set_pipeline(if pick { &self.pipes.flat_pick } else { &self.pipes.flat });
                    pass.set_bind_group(2, &self.draw_bind, &[(*slot as u64 * DRAW_SLOT) as u32]);
                    pass.set_vertex_buffer(0, vb.slice(..));
                    pass.draw(0..*count, 0..1);
                }
                Cmd::Lines { pipe, vb, range, slot } => {
                    pass.set_pipeline(if *pipe == Pipe::Dot { &self.pipes.dot } else { &self.pipes.line });
                    pass.set_bind_group(2, &self.draw_bind, &[(*slot as u64 * DRAW_SLOT) as u32]);
                    pass.set_vertex_buffer(0, vb.slice(..));
                    pass.draw(0..6, range.clone());
                }
                Cmd::Quad { tex, slot } => {
                    pass.set_pipeline(if pick { &self.pipes.quad_pick } else { &self.pipes.quad });
                    pass.set_bind_group(2, &self.draw_bind, &[(*slot as u64 * DRAW_SLOT) as u32]);
                    pass.set_bind_group(3, tex, &[]);
                    pass.draw(0..6, 0..1);
                    pass.set_bind_group(3, &self.white.bind, &[]);
                }
                Cmd::Path { inst, colors, range, slot } => {
                    pass.set_pipeline(&self.pipes.path);
                    pass.set_bind_group(2, &self.draw_bind, &[(*slot as u64 * DRAW_SLOT) as u32]);
                    pass.set_vertex_buffer(0, inst.slice(..));
                    pass.set_vertex_buffer(1, colors.slice(..));
                    pass.set_index_buffer(self.prism_ib.slice(..), wgpu::IndexFormat::Uint16);
                    pass.draw_indexed(0..PRISM_INDICES.len() as u32, 0, range.clone());
                }
            }
        }
    }

    fn read_frame(&self, width: u32, height: u32) -> Result<Vec<u8>, RenderError> {
        let t = self.targets.as_ref().unwrap();
        let slice = t.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| RenderError::Readback(e.to_string()))?;
        rx.recv().map_err(|e| RenderError::Readback(e.to_string()))?.map_err(|e| RenderError::Readback(e.to_string()))?;
        let data = slice.get_mapped_range();
        let row = (width * 4) as usize;
        let mut out = vec![0u8; row * height as usize];
        for y in 0..height as usize {
            let s = y * t.padded_row as usize;
            out[y * row..(y + 1) * row].copy_from_slice(&data[s..s + row]);
        }
        drop(data);
        t.readback.unmap();
        Ok(out)
    }

    fn read_timestamps(&self) -> Option<f64> {
        let (_, _, read) = self.timestamps.as_ref()?;
        let slice = read.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        rx.recv().ok()?.ok()?;
        let v: [u64; 2] = {
            let d = slice.get_mapped_range();
            bytemuck::pod_read_unaligned(&d[..16])
        };
        read.unmap();
        let period = self.queue.get_timestamp_period() as f64;
        (v[1] > v[0]).then(|| (v[1] - v[0]) as f64 * period / 1e6)
    }

    fn evict(&mut self) {
        let now = self.frame_no;
        self.meshes.retain(|id, m| *id >= BED_MESH_BASE || now.saturating_sub(m.last_used) < 600);
        if self.beds.len() > 4 {
            self.beds.remove(0);
        }
    }

    /// Drop every cached GPU mesh (e.g. when a project closes).
    pub fn clear_cache(&mut self) {
        self.meshes.retain(|id, _| *id >= BED_MESH_BASE);
        self.toolpaths = None;
    }

    // ------------------------------------------------------------ picking

    fn ensure_pick(&mut self) -> Result<(), RenderError> {
        let Some(last) = self.last.as_ref() else { return Err(RenderError::Invalid("nothing rendered yet".into())) };
        if last.pick_valid {
            return Ok(());
        }
        let (scene, cam, w, h, scale) = (last.scene.clone(), last.camera, last.width, last.height, last.scale);
        if !self.pick_targets.as_ref().is_some_and(|p| p.width == w && p.height == h) {
            use wgpu::TextureUsages as U;
            let u = U::RENDER_ATTACHMENT | U::COPY_SRC;
            self.pick_targets = Some(PickTargets {
                width: w,
                height: h,
                id: texture(&self.device, "pick-id", w, h, wgpu::TextureFormat::R32Uint, 1, u),
                pos: texture(&self.device, "pick-pos", w, h, wgpu::TextureFormat::Rgba32Float, 1, u),
                normal: texture(&self.device, "pick-normal", w, h, wgpu::TextureFormat::Rgba16Float, 1, u),
                depth: texture(&self.device, "pick-depth", w, h, DEPTH, 1, U::RENDER_ATTACHMENT).create_view(&Default::default()),
            });
        }
        let m = cam.matrices();
        let g = self.globals_for(&m, w, h, scale, cam.projection == crate::camera::Projection::Orthographic);
        self.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));
        let bed_idx = scene.bed.as_ref().filter(|_| !scene.plates.is_empty()).map(|b| self.bed_gpu(b));
        let (objs, scene_meshes, ..) = self.build_objects(&scene, &cam, bed_idx);
        self.upload_objs(&objs);
        let mut draws = vec![DrawU::default()];
        let mut cmds = vec![];
        for (i, o) in scene.objects.iter().enumerate() {
            if o.pickable {
                let (id, oi) = scene_meshes[i];
                cmds.push(Cmd::Mesh { pipe: Pipe::MeshOpaque, mesh: id, obj: oi as u32 });
            }
        }
        if let Some(bi) = bed_idx {
            self.plate_cmds(&scene, &cam, bi, &mut draws, &mut cmds, true);
        }
        self.upload_draws(&draws);
        let p = self.pick_targets.as_ref().unwrap();
        let views = [&p.id, &p.pos, &p.normal].map(|t| t.create_view(&Default::default()));
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let att = |v| Some(wgpu::RenderPassColorAttachment {
                view: v,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("pick"),
                color_attachments: &[att(&views[0]), att(&views[1]), att(&views[2])],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &p.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.bind_common(&mut pass);
            self.encode_with(&mut pass, &cmds, true);
        }
        self.queue.submit(Some(encoder.finish()));
        if let Some(l) = self.last.as_mut() {
            l.pick_valid = true;
        }
        Ok(())
    }

    /// Read a rectangle of the pick targets: (ids, positions, normals), row-major.
    fn read_pick_rect(&self, x0: u32, y0: u32, w: u32, h: u32, with_geom: bool) -> Result<(Vec<u32>, Vec<[f32; 4]>, Vec<[u16; 4]>), RenderError> {
        let p = self.pick_targets.as_ref().unwrap();
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut bufs = vec![];
        let targets: Vec<(&wgpu::Texture, u32)> = if with_geom { vec![(&p.id, 4), (&p.pos, 16), (&p.normal, 8)] } else { vec![(&p.id, 4)] };
        for (tex, bpp) in &targets {
            let row = (w * bpp).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("pick-read"),
                size: (row * h) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d { x: x0, y: y0, z: 0 }, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) } },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
            bufs.push((buf, row, *bpp));
        }
        self.queue.submit(Some(encoder.finish()));
        for (b, ..) in &bufs {
            b.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        }
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| RenderError::Readback(e.to_string()))?;
        let read = |i: usize| -> Vec<u8> {
            let (b, row, bpp) = &bufs[i];
            let d = b.slice(..).get_mapped_range();
            let mut out = Vec::with_capacity((w * h * bpp) as usize);
            for y in 0..h {
                let s = (y * row) as usize;
                out.extend_from_slice(&d[s..s + (w * bpp) as usize]);
            }
            drop(d);
            b.unmap();
            out
        };
        let ids: Vec<u32> = bytemuck::pod_collect_to_vec(&read(0));
        if !with_geom {
            return Ok((ids, vec![], vec![]));
        }
        let pos: Vec<[f32; 4]> = bytemuck::pod_collect_to_vec(&read(1));
        let nrm: Vec<[u16; 4]> = bytemuck::pod_collect_to_vec(&read(2));
        Ok((ids, pos, nrm))
    }

    fn hit_from(&self, id: u32, pos: [f32; 4], nrm: [u16; 4]) -> Option<PickHit> {
        let scene = &self.last.as_ref()?.scene;
        let normal = [half(nrm[0]), half(nrm[1]), half(nrm[2])];
        let world_pos = [pos[0] as f64, pos[1] as f64, pos[2] as f64];
        if id == 0 {
            return None;
        }
        if id & PICK_PLATE != 0 {
            let plate = (id & !PICK_PLATE) >> 8;
            let code = id & 0xff;
            let kind = match code {
                0 => PickKind::Plate,
                15 => PickKind::PlateIcon(PlateIcon::EditName),
                c => PickKind::PlateIcon(*PlateIcon::RIGHT_COLUMN.get(c as usize - 1)?),
            };
            return Some(PickHit { kind, scene_index: None, object_id: None, instance_id: None, volume_id: None, plate_index: Some(plate as i32), world_pos, normal });
        }
        let i = id as usize - 1;
        let o = scene.objects.get(i)?;
        Some(PickHit {
            kind: PickKind::Object,
            scene_index: Some(i),
            object_id: Some(o.object_id),
            instance_id: Some(o.instance_id),
            volume_id: Some(o.volume_id),
            plate_index: Some(o.plate_index),
            world_pos,
            normal,
        })
    }

    fn to_px(&self, x: f64, y: f64) -> Option<(u32, u32)> {
        let l = self.last.as_ref()?;
        let (px, py) = ((x * l.scale as f64).floor(), (y * l.scale as f64).floor());
        (px >= 0.0 && py >= 0.0 && px < l.width as f64 && py < l.height as f64).then_some((px as u32, py as u32))
    }

    /// What is under logical point (x, y) of the last rendered frame.
    pub fn pick(&mut self, x: f64, y: f64) -> Result<Option<PickHit>, RenderError> {
        self.ensure_pick()?;
        let Some((px, py)) = self.to_px(x, y) else { return Ok(None) };
        let (ids, pos, nrm) = self.read_pick_rect(px, py, 1, 1, true)?;
        Ok(self.hit_from(ids[0], pos[0], nrm[0]))
    }

    /// Every object volume visible inside a logical rectangle (box selection), once each.
    pub fn pick_rect(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) -> Result<Vec<PickHit>, RenderError> {
        self.ensure_pick()?;
        let l = self.last.as_ref().unwrap();
        let s = l.scale as f64;
        let clamp = |v: f64, max: u32| (v * s).clamp(0.0, max as f64) as u32;
        let (ax, bx) = (clamp(x0.min(x1), l.width), clamp(x0.max(x1), l.width));
        let (ay, by) = (clamp(y0.min(y1), l.height), clamp(y0.max(y1), l.height));
        if bx <= ax || by <= ay {
            return Ok(vec![]);
        }
        let (ids, _, _) = self.read_pick_rect(ax, ay, bx - ax, by - ay, false)?;
        let mut seen = std::collections::BTreeSet::new();
        for id in ids {
            if id != 0 && id & PICK_PLATE == 0 {
                seen.insert(id);
            }
        }
        Ok(seen.into_iter().filter_map(|id| self.hit_from(id, [0.0; 4], [0; 4])).collect())
    }

    /// Render and encode as PNG (thumbnails, the MCP's render_image).
    pub fn render_png(&mut self, scene: &Arc<Scene>, camera: &Camera, width: u32, height: u32) -> Result<Vec<u8>, RenderError> {
        self.render(scene, camera, width, height, 1.0)?.to_png()
    }

    /// The world point under a logical pixel of the last frame (object or plate), if any.
    pub fn depth_point(&mut self, x: f64, y: f64) -> Result<Option<DVec3>, RenderError> {
        Ok(self.pick(x, y)?.map(|h| DVec3::from(h.world_pos)))
    }
}

fn half(bits: u16) -> f32 {
    let s = ((bits >> 15) & 1) as u32;
    let e = ((bits >> 10) & 0x1f) as i32;
    let m = (bits & 0x3ff) as u32;
    let v = if e == 0 { (m as f32) * 2f32.powi(-24) } else if e == 31 { f32::INFINITY } else { (1.0 + m as f32 / 1024.0) * 2f32.powi(e - 15) };
    if s == 1 { -v } else { v }
}

fn fxhash(s: &str) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// The official selection box: three short strokes (20% of each side) at every corner.
pub(crate) fn corner_lines(b: &Aabb, color: [u8; 4], width: f32) -> Vec<LineInst> {
    let (mn, mx) = (Vec3::from(b.min), Vec3::from(b.max));
    let size = (mx - mn) * 0.2;
    let mut v = vec![];
    for i in 0..8 {
        let c = Vec3::new(if i & 1 == 0 { mn.x } else { mx.x }, if i & 2 == 0 { mn.y } else { mx.y }, if i & 4 == 0 { mn.z } else { mx.z });
        let dir = Vec3::new(if i & 1 == 0 { 1.0 } else { -1.0 }, if i & 2 == 0 { 1.0 } else { -1.0 }, if i & 4 == 0 { 1.0 } else { -1.0 });
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            let e = c + axis * dir * size;
            v.push(LineInst { p0: c.to_array(), p1: e.to_array(), color, width, id: 0 });
        }
    }
    v
}

/// Unique edges of a mesh as 1 px dark lines.
fn edge_lines(m: &Mesh) -> Vec<LineInst> {
    let mut set = std::collections::HashSet::with_capacity(m.indices.len() * 2);
    let mut v = vec![];
    for t in &m.indices {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let k = if a < b { (a, b) } else { (b, a) };
            if set.insert(k) {
                v.push(LineInst { p0: m.positions[a as usize], p1: m.positions[b as usize], color: [25, 25, 25, 255], width: 1.0, id: 0 });
            }
        }
    }
    v
}
