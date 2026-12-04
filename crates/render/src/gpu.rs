//! GPU plumbing: the shared device, uniform/vertex structs, pipelines, textures.

use crate::assets::Image;
use bytemuck::{Pod, Zeroable};
use std::sync::OnceLock;

/// Errors from the renderer.
#[derive(Debug, thiserror::Error, Clone)]
pub enum RenderError {
    /// No GPU adapter.
    #[error("no GPU adapter: {0}")]
    NoAdapter(String),
    /// Device creation failed.
    #[error("GPU device: {0}")]
    Device(String),
    /// Reading back a frame failed.
    #[error("readback: {0}")]
    Readback(String),
    /// Bad arguments.
    #[error("{0}")]
    Invalid(String),
    /// The worker thread is gone.
    #[error("render worker stopped")]
    Stopped,
}

/// Depth format of every pass.
pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Mask format of the selection silhouette.
pub const MASK: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Size of one dynamic uniform slot.
pub const DRAW_SLOT: u64 = 256;

pub(crate) struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

/// The process's GPU device, made once (every renderer shares it).
pub(crate) fn shared_gpu() -> Result<&'static Gpu, RenderError> {
    static GPU: OnceLock<Result<Gpu, RenderError>> = OnceLock::new();
    GPU.get_or_init(|| {
        pollster::block_on(async {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    compatible_surface: None,
                    force_fallback_adapter: false,
                })
                .await
                .map_err(|e| RenderError::NoAdapter(e.to_string()))?;
            let mut limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
            limits.max_storage_buffer_binding_size = adapter.limits().max_storage_buffer_binding_size;
            limits.max_buffer_size = adapter.limits().max_buffer_size;
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some("bambu-render"),
                    required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
                    required_limits: limits,
                    experimental_features: wgpu::ExperimentalFeatures::disabled(),
                    memory_hints: wgpu::MemoryHints::Performance,
                    trace: wgpu::Trace::Off,
                })
                .await
                .map_err(|e| RenderError::Device(e.to_string()))?;
            log::info!("bambu-render: {:?} ({:?})", adapter.get_info().name, adapter.get_info().backend);
            Ok(Gpu { adapter, device, queue })
        })
    })
    .as_ref()
    .map_err(|e| e.clone())
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct GlobalsU {
    pub view: [[f32; 4]; 4],
    pub proj: [[f32; 4]; 4],
    pub view_proj: [[f32; 4]; 4],
    pub eye: [f32; 4],
    pub viewport: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub(crate) struct ObjU {
    pub model: [[f32; 4]; 4],
    pub color: [f32; 4],
    pub pv_min: [f32; 4],
    pub pv_max: [f32; 4],
    pub params: [f32; 4],
    pub ids: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct DrawU {
    pub offset: [f32; 4],
    pub color: [f32; 4],
    pub rect: [f32; 4],
    pub misc: [f32; 4],
    pub vis: [u32; 4],
    pub flags: [u32; 4],
}

impl Default for DrawU {
    fn default() -> Self {
        Self {
            offset: [0.0; 4],
            color: [0.0, 0.0, 0.0, -1.0],
            rect: [0.0; 4],
            misc: [0.0, 1.0, 1.0, 0.0],
            vis: [0, u32::MAX, 0, 0],
            flags: [0; 4],
        }
    }
}

/// A screen-space line segment or dot (instance data).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub(crate) struct LineInst {
    pub p0: [f32; 3],
    pub p1: [f32; 3],
    pub color: [u8; 4],
    pub width: f32,
    pub id: u32,
}

/// One extrusion segment (instance data of the toolpath prism).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub(crate) struct PathInst {
    pub p0: [f32; 3],
    pub p1: [f32; 3],
    pub prev: [f32; 3],
    pub wh: [f32; 2],
    pub mv: u32,
    pub info: u32,
}

pub(crate) fn rgba8(c: [f32; 4]) -> [u8; 4] {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}

/// The official toolpath prism's triangles (`initialize_triangular_prism`); vertex
/// ids 0-3 are the start section, 4-7 the end, 8-9 the joint with the previous segment.
pub(crate) const PRISM_INDICES: [u16; 48] = [
    0, 2, 1, 0, 3, 2, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7, 4, 5, 6, 4, 6, 7, 0, 3, 8, 8, 3, 2, 0,
    9, 1, 1, 9, 2,
];

pub(crate) struct Layouts {
    pub globals: wgpu::BindGroupLayout,
    pub objs: wgpu::BindGroupLayout,
    pub draw: wgpu::BindGroupLayout,
    pub tex: wgpu::BindGroupLayout,
    pub pipeline: wgpu::PipelineLayout,
}

impl Layouts {
    pub fn new(device: &wgpu::Device) -> Self {
        let vf = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let entry = |ty| wgpu::BindGroupLayoutEntry { binding: 0, visibility: vf, ty, count: None };
        let globals = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[entry(wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None })],
        });
        let objs = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("objects"),
            entries: &[entry(wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None })],
        });
        let draw = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("draw"),
            entries: &[entry(wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<DrawU>() as u64),
            })],
        });
        let tex = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bambu"),
            bind_group_layouts: &[Some(&globals), Some(&objs), Some(&draw), Some(&tex)],
            immediate_size: 0,
        });
        Self { globals, objs, draw, tex, pipeline }
    }
}

pub(crate) struct Pipelines {
    pub mesh_opaque: wgpu::RenderPipeline,
    pub mesh_blend: wgpu::RenderPipeline,
    pub flat: wgpu::RenderPipeline,
    pub line: wgpu::RenderPipeline,
    pub dot: wgpu::RenderPipeline,
    pub quad: wgpu::RenderPipeline,
    pub path: wgpu::RenderPipeline,
    pub mesh_mask: wgpu::RenderPipeline,
    pub blur: wgpu::RenderPipeline,
    pub composite: wgpu::RenderPipeline,
    pub mesh_pick: wgpu::RenderPipeline,
    pub flat_pick: wgpu::RenderPipeline,
    pub quad_pick: wgpu::RenderPipeline,
}

const MESH_VB: [wgpu::VertexBufferLayout<'static>; 1] = [wgpu::VertexBufferLayout {
    array_stride: 12,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![0 => Float32x3],
}];

const LINE_VB: [wgpu::VertexBufferLayout<'static>; 1] = [wgpu::VertexBufferLayout {
    array_stride: std::mem::size_of::<LineInst>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4, 3 => Float32, 4 => Uint32],
}];

const PATH_VB: [wgpu::VertexBufferLayout<'static>; 2] = [
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<PathInst>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Float32x2, 4 => Uint32, 5 => Uint32],
    },
    wgpu::VertexBufferLayout { array_stride: 4, step_mode: wgpu::VertexStepMode::Instance, attributes: &wgpu::vertex_attr_array![6 => Unorm8x4] },
];

struct P<'a> {
    label: &'a str,
    vs: &'a str,
    fs: &'a str,
    buffers: &'a [wgpu::VertexBufferLayout<'a>],
    targets: &'a [Option<wgpu::ColorTargetState>],
    depth: Option<(bool, wgpu::CompareFunction)>,
    samples: u32,
    bias: bool,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device, layouts: &Layouts, format: wgpu::TextureFormat, msaa: u32) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bambu-render"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/main.wgsl").into()),
        });
        let make = |p: P| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(p.label),
                layout: Some(&layouts.pipeline),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some(p.vs), buffers: p.buffers, compilation_options: Default::default() },
                fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some(p.fs), targets: p.targets, compilation_options: Default::default() }),
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
                depth_stencil: p.depth.map(|(write, cmp)| wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(write),
                    depth_compare: Some(cmp),
                    stencil: Default::default(),
                    bias: if p.bias { wgpu::DepthBiasState { constant: -2, slope_scale: -1.0, clamp: 0.0 } } else { Default::default() },
                }),
                multisample: wgpu::MultisampleState { count: p.samples, mask: !0, alpha_to_coverage_enabled: false },
                multiview_mask: None,
                cache: None,
            })
        };
        let opaque = [Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })];
        let blend = [Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })];
        let premul = [Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })];
        let mask = [Some(wgpu::ColorTargetState { format: MASK, blend: None, write_mask: wgpu::ColorWrites::ALL })];
        let pick = [
            Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::R32Uint, blend: None, write_mask: wgpu::ColorWrites::ALL }),
            Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba32Float, blend: None, write_mask: wgpu::ColorWrites::ALL }),
            Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba16Float, blend: None, write_mask: wgpu::ColorWrites::ALL }),
        ];
        use wgpu::CompareFunction::{Less, LessEqual};
        let main = |label, vs, fs, buffers, targets, depth, bias| P { label, vs, fs, buffers, targets, depth, samples: msaa, bias };
        Self {
            mesh_opaque: make(main("mesh", "vs_mesh", "fs_mesh", &MESH_VB, &opaque, Some((true, Less)), false)),
            mesh_blend: make(main("mesh-blend", "vs_mesh", "fs_mesh", &MESH_VB, &blend, Some((false, LessEqual)), false)),
            flat: make(main("flat", "vs_flat", "fs_flat", &MESH_VB, &blend, Some((false, LessEqual)), false)),
            line: make(main("line", "vs_line", "fs_line", &LINE_VB, &blend, Some((false, LessEqual)), true)),
            dot: make(main("dot", "vs_dot", "fs_dot", &LINE_VB, &blend, Some((true, LessEqual)), true)),
            quad: make(main("quad", "vs_quad", "fs_quad", &[], &premul, Some((false, LessEqual)), false)),
            path: make(main("path", "vs_path", "fs_path", &PATH_VB, &opaque, Some((true, Less)), false)),
            mesh_mask: make(main("mask", "vs_mesh", "fs_mesh_mask", &MESH_VB, &mask, Some((true, Less)), false)),
            blur: make(P { label: "blur", vs: "vs_fullscreen", fs: "fs_blur", buffers: &[], targets: &mask, depth: None, samples: 1, bias: false }),
            composite: make(P { label: "composite", vs: "vs_fullscreen", fs: "fs_composite", buffers: &[], targets: &blend, depth: None, samples: 1, bias: false }),
            mesh_pick: make(P { label: "mesh-pick", vs: "vs_mesh", fs: "fs_mesh_pick", buffers: &MESH_VB, targets: &pick, depth: Some((true, Less)), samples: 1, bias: false }),
            flat_pick: make(P { label: "flat-pick", vs: "vs_flat", fs: "fs_flat_pick", buffers: &MESH_VB, targets: &pick, depth: Some((true, LessEqual)), samples: 1, bias: false }),
            quad_pick: make(P { label: "quad-pick", vs: "vs_quad", fs: "fs_quad_pick", buffers: &[], targets: &pick, depth: Some((true, LessEqual)), samples: 1, bias: false }),
        }
    }
}

/// A sampled texture with its bind group.
#[derive(Clone)]
pub(crate) struct Tex {
    pub bind: wgpu::BindGroup,
    pub aspect: f32,
}

/// Upload an image as a premultiplied-alpha texture with a CPU-built mip chain
/// (premultiplied so that filtering never darkens edges; the quad pipeline blends premultiplied).
pub(crate) fn upload_texture(device: &wgpu::Device, queue: &wgpu::Queue, layouts: &Layouts, sampler: &wgpu::Sampler, img: &Image) -> Tex {
    let mut base = img.rgba.clone();
    for p in base.chunks_exact_mut(4) {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
    let mut levels = vec![(img.width, img.height, base)];
    while {
        let (w, h, _) = levels.last().unwrap();
        *w > 1 || *h > 1
    } {
        let (w, h, src) = levels.last().unwrap();
        let (nw, nh) = ((*w / 2).max(1), (*h / 2).max(1));
        let mut dst = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                let mut acc = [0u32; 4];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let sx = (2 * x + dx).min(w - 1);
                    let sy = (2 * y + dy).min(h - 1);
                    let i = ((sy * w + sx) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += src[i + c] as u32;
                    }
                }
                let o = ((y * nw + x) * 4) as usize;
                for c in 0..4 {
                    dst[o + c] = ((acc[c] + 2) / 4) as u8;
                }
            }
        }
        levels.push((nw, nh, dst));
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("image"),
        size: wgpu::Extent3d { width: img.width, height: img.height, depth_or_array_layers: 1 },
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (mip, (w, h, data)) in levels.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: mip as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(*h) },
            wgpu::Extent3d { width: *w, height: *h, depth_or_array_layers: 1 },
        );
    }
    let view = texture.create_view(&Default::default());
    Tex { bind: tex_bind(device, layouts, &view, sampler), aspect: img.aspect() }
}

pub(crate) fn tex_bind(device: &wgpu::Device, layouts: &Layouts, view: &wgpu::TextureView, sampler: &wgpu::Sampler) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("texture"),
        layout: &layouts.tex,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
        ],
    })
}

/// Size-dependent render targets.
pub(crate) struct Targets {
    pub width: u32,
    pub height: u32,
    pub msaa_color: Option<wgpu::TextureView>,
    pub color: wgpu::Texture,
    pub color_view: wgpu::TextureView,
    pub depth: wgpu::TextureView,
    pub mask_msaa: Option<wgpu::TextureView>,
    pub mask_depth: wgpu::TextureView,
    pub mask_bind: wgpu::BindGroup,
    pub mask_view: wgpu::TextureView,
    pub blur_view: wgpu::TextureView,
    pub blur_bind: wgpu::BindGroup,
    pub readback: wgpu::Buffer,
    pub padded_row: u32,
}

pub(crate) fn texture(device: &wgpu::Device, label: &str, w: u32, h: u32, format: wgpu::TextureFormat, samples: u32, usage: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

impl Targets {
    pub fn new(device: &wgpu::Device, layouts: &Layouts, sampler: &wgpu::Sampler, format: wgpu::TextureFormat, w: u32, h: u32, msaa: u32) -> Self {
        use wgpu::TextureUsages as U;
        let ms = |label, fmt| (msaa > 1).then(|| texture(device, label, w, h, fmt, msaa, U::RENDER_ATTACHMENT).create_view(&Default::default()));
        let color = texture(device, "color", w, h, format, 1, U::RENDER_ATTACHMENT | U::COPY_SRC | U::TEXTURE_BINDING);
        let color_view = color.create_view(&Default::default());
        let depth = texture(device, "depth", w, h, DEPTH, msaa, U::RENDER_ATTACHMENT).create_view(&Default::default());
        let mask = texture(device, "mask", w, h, MASK, 1, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING).create_view(&Default::default());
        let blur = texture(device, "blur", w, h, MASK, 1, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING).create_view(&Default::default());
        let mask_depth = texture(device, "mask-depth", w, h, DEPTH, msaa, U::RENDER_ATTACHMENT).create_view(&Default::default());
        let padded_row = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (padded_row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self {
            width: w,
            height: h,
            msaa_color: ms("msaa-color", format),
            mask_msaa: ms("msaa-mask", MASK),
            mask_bind: tex_bind(device, layouts, &mask, sampler),
            blur_bind: tex_bind(device, layouts, &blur, sampler),
            color,
            color_view,
            depth,
            mask_depth,
            mask_view: mask,
            blur_view: blur,
            readback,
            padded_row,
        }
    }
}
