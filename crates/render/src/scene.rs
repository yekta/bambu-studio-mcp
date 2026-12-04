//! What the renderer draws: plates, objects, selection, G-code preview.
//!
//! A [`Scene`] is plain data, cheap to clone (meshes and toolpaths are behind
//! `Arc`s and carry a stable id so the GPU copies are cached across frames).

use crate::bed::BedSpec;
use crate::toolpaths::ToolpathView;
use bambu_core::{Aabb, Mesh};
use glam::Mat4;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Light (Bambu Studio's default) or dark UI theme; the canvas colours follow it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    /// `dark_color_mode=1` in BambuStudio.conf.
    #[default]
    Dark,
    /// The light theme.
    Light,
}

/// A mesh shared with the renderer. `id` must change whenever the geometry
/// changes; the renderer uploads each id once and keeps it on the GPU.
#[derive(Clone, Debug)]
pub struct MeshRef {
    /// Stable identity of this geometry (e.g. a hash or a counter).
    pub id: u64,
    /// The triangles (object space, millimetres).
    pub mesh: Arc<Mesh>,
}

impl MeshRef {
    /// Wrap a mesh with an id.
    pub fn new(id: u64, mesh: Arc<Mesh>) -> Self {
        Self { id, mesh }
    }
}

/// What kind of volume an object part is; non-model parts draw transparent in
/// Bambu Studio's fixed colours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VolumeKind {
    /// A printable part, drawn opaque in its filament colour.
    #[default]
    Model,
    /// A modifier (transparent yellow).
    Modifier,
    /// A negative volume (transparent grey).
    NegativeVolume,
    /// A support enforcer (transparent blue).
    SupportEnforcer,
    /// A support blocker (transparent red).
    SupportBlocker,
}

/// Interaction state of one object volume.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectState {
    /// Under the mouse: drawn with a faint outline.
    pub hovered: bool,
    /// Selected: white silhouette outline and the white wash, as in the official app.
    pub selected: bool,
    /// Marked non-printable: drawn as translucent black.
    pub unprintable: bool,
    /// Disabled (greyed out, e.g. while a gizmo works on another object).
    pub disabled: bool,
}

/// One volume of one object instance on the canvas.
#[derive(Clone, Debug)]
pub struct SceneObject {
    /// The geometry.
    pub mesh: MeshRef,
    /// Object space → world (mm).
    pub transform: Mat4,
    /// Linear RGBA 0..1 (Bambu draws colours as-is, without sRGB conversion);
    /// normally the assigned filament's colour.
    pub color: [f32; 4],
    /// Model part or modifier etc.
    pub kind: VolumeKind,
    /// Hover/selection state.
    pub state: ObjectState,
    /// The print volume this object should be inside (world space). Fragments
    /// outside it are darkened, like the official "outside the plate" look.
    /// `None` disables the check.
    pub print_volume: Option<Aabb>,
    /// Ids returned by picking.
    pub object_id: u32,
    /// Instance index within the object.
    pub instance_id: u32,
    /// Volume index within the object.
    pub volume_id: u32,
    /// Plate this instance belongs to (-1 none).
    pub plate_index: i32,
    /// Whether picking can hit it.
    pub pickable: bool,
}

impl SceneObject {
    /// A model part with default state.
    pub fn new(mesh: MeshRef, transform: Mat4, color: [f32; 4]) -> Self {
        Self {
            mesh,
            transform,
            color,
            kind: VolumeKind::Model,
            state: ObjectState::default(),
            print_volume: None,
            object_id: 0,
            instance_id: 0,
            volume_id: 0,
            plate_index: 0,
            pickable: true,
        }
    }

    /// World-space bounding box.
    pub fn world_aabb(&self) -> Aabb {
        let local = self.mesh.mesh.aabb();
        transform_aabb(&local, &self.transform)
    }
}

/// Transform an AABB by a matrix (the box of the 8 transformed corners).
pub fn transform_aabb(b: &Aabb, m: &Mat4) -> Aabb {
    if b.is_empty() {
        return *b;
    }
    let mut out = Aabb::default();
    for i in 0..8 {
        let p = glam::Vec3::new(
            if i & 1 == 0 { b.min[0] } else { b.max[0] },
            if i & 2 == 0 { b.min[1] } else { b.max[1] },
            if i & 4 == 0 { b.min[2] } else { b.max[2] },
        );
        out = out.union(&Aabb::from_points([m.transform_point3(p)]));
    }
    out
}

/// Icons drawn at a plate's right edge (top to bottom), plus the name edit icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PlateIcon {
    /// Remove plate.
    Delete,
    /// Auto orient objects on the plate.
    Orient,
    /// Arrange objects on the plate.
    Arrange,
    /// Lock / unlock the plate.
    Lock,
    /// Plate settings (bed type, sequence...).
    Settings,
    /// Edit filament grouping (multi-nozzle printers only).
    FilamentMap,
    /// Edit the plate name (above the plate's top-left corner).
    EditName,
}

impl PlateIcon {
    /// The right-edge icons in their official order.
    pub const RIGHT_COLUMN: [PlateIcon; 6] = [
        PlateIcon::Delete,
        PlateIcon::Orient,
        PlateIcon::Arrange,
        PlateIcon::Lock,
        PlateIcon::Settings,
        PlateIcon::FilamentMap,
    ];
}

/// One build plate on the canvas.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Plate {
    /// 0-based index (the label shows index + 1 as "01", "02"...).
    pub index: u32,
    /// World XY of the plate's bed origin (see [`plate_origins`]).
    pub origin: [f32; 2],
    /// Plate name shown above it (empty: only the edit icon).
    pub name: String,
    /// The current plate: drawn with the bed model, logo and bed-type textures.
    pub current: bool,
    /// Icon under the mouse (drawn with its hover image).
    pub hovered_icon: Option<PlateIcon>,
    /// The whole plate is hovered (unused by the official look; reserved).
    pub hovered: bool,
    /// Locked plate (lock icon state).
    pub locked: bool,
    /// The plate has its own settings (settings icon state).
    pub has_settings: bool,
    /// Only one plate exists (delete icon drawn disabled).
    pub delete_disabled: bool,
    /// Show the filament-map icon (multi-nozzle printers).
    pub show_filament_map: bool,
}

impl Plate {
    /// A plate at `origin`.
    pub fn new(index: u32, origin: [f32; 2], current: bool) -> Self {
        Self {
            index,
            origin,
            name: String::new(),
            current,
            hovered_icon: None,
            hovered: false,
            locked: false,
            has_settings: false,
            delete_disabled: false,
            show_filament_map: false,
        }
    }
}

/// Bambu Studio's plate gap: plates are laid out on a grid with a stride of 1.2 × the bed size.
pub const PLATE_GAP: f32 = 1.0 / 5.0;

/// Columns of the plate grid for `count` plates (`compute_colum_count`).
pub fn plate_columns(count: usize) -> usize {
    let v = (count.max(1) as f32).sqrt();
    let r = v.round();
    if v > r { r as usize + 1 } else { r as usize }
}

/// World XY origins of `count` plates of a `width` × `depth` bed, laid out as
/// Bambu Studio does (rows grow towards -Y).
pub fn plate_origins(count: usize, width: f32, depth: f32) -> Vec<[f32; 2]> {
    let cols = plate_columns(count);
    (0..count)
        .map(|i| {
            let (row, col) = (i / cols, i % cols);
            [col as f32 * width * (1.0 + PLATE_GAP), -(row as f32) * depth * (1.0 + PLATE_GAP)]
        })
        .collect()
}

/// Everything the canvas shows.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    /// Colours (dark or light).
    pub theme: Theme,
    /// The printer's bed. `None`: no plates drawn.
    pub bed: Option<Arc<BedSpec>>,
    /// The plates (at most one `current`).
    pub plates: Vec<Plate>,
    /// Object volumes.
    pub objects: Vec<SceneObject>,
    /// Box of the selection: drawn as white corner brackets.
    pub selection_box: Option<Aabb>,
    /// Draw triangle edges over the objects.
    pub wireframe: bool,
    /// Draw the X/Y/Z axes at the current plate's origin.
    pub show_axes: bool,
    /// Draw the plate grid.
    pub show_grid: bool,
    /// Draw the plate icons, names and numbers.
    pub show_plate_labels: bool,
    /// Red background, as when an object is outside the printable area.
    pub error_background: bool,
    /// Transparent background (thumbnails).
    pub transparent_background: bool,
    /// G-code preview.
    pub toolpaths: Option<ToolpathView>,
    /// Lighting model for objects: the thumbnail look (two lights + emission 0.1) instead of the canvas look.
    pub thumbnail_lighting: bool,
}

impl Scene {
    /// An empty scene with the plate drawing switched on.
    pub fn new(theme: Theme) -> Self {
        Self { theme, show_axes: true, show_grid: true, show_plate_labels: true, ..Default::default() }
    }

    /// The current plate, else the first.
    pub fn current_plate(&self) -> Option<&Plate> {
        self.plates.iter().find(|p| p.current).or_else(|| self.plates.first())
    }

    /// World bounding box of every object.
    pub fn objects_aabb(&self) -> Aabb {
        self.objects.iter().fold(Aabb::default(), |a, o| a.union(&o.world_aabb()))
    }

    /// World bounding box of the selected objects.
    pub fn selection_aabb(&self) -> Aabb {
        self.objects.iter().filter(|o| o.state.selected).fold(Aabb::default(), |a, o| a.union(&o.world_aabb()))
    }

    /// World box of one plate's printable volume.
    pub fn plate_volume(&self, plate: &Plate) -> Option<Aabb> {
        let bed = self.bed.as_ref()?;
        let b = bed.printable_box();
        Some(Aabb {
            min: [b.min[0] + plate.origin[0], b.min[1] + plate.origin[1], 0.0],
            max: [b.max[0] + plate.origin[0], b.max[1] + plate.origin[1], bed.printable_height],
        })
    }

    /// World box of all plates (z = 0).
    pub fn plates_aabb(&self) -> Aabb {
        self.plates.iter().filter_map(|p| self.plate_volume(p)).fold(Aabb::default(), |a, b| {
            a.union(&Aabb { min: b.min, max: [b.max[0], b.max[1], 0.0] })
        })
    }

    /// Everything that can be on screen (for the camera's near/far planes).
    pub fn scene_aabb(&self) -> Aabb {
        let mut b = self.objects_aabb();
        for p in &self.plates {
            if let Some(v) = self.plate_volume(p) {
                b = b.union(&v);
            }
        }
        if let Some(t) = &self.toolpaths {
            b = b.union(&t.data.bounds());
        }
        b
    }
}
