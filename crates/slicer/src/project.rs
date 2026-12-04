//! The project model: what Bambu Studio's Prepare tab edits.
//!
//! A [`Project`] holds plates, objects (with volumes and instances), filament
//! slots, the selected printer / process presets and config overrides. It is
//! plain data (`Clone` is cheap: meshes are shared through `Arc`), so the UI
//! can keep undo/redo snapshots by cloning.
//!
//! Coordinates: millimetres, Z up. Instance transforms are **plate-local**
//! (bed coordinates of the plate the instance is on, origin at the bed's
//! printable-area origin), so `(128, 128)` is the centre of an A1 plate
//! regardless of the plate index. When writing a 3MF the plate origin is added
//! back exactly like `PartPlateList` lays plates out in the official app.

use crate::config::{Config, ConfigValue};
use crate::options::registry;
use bambu_core::glam::{DMat3, DMat4, DQuat, DVec2, DVec3, EulerRot, Vec3};
use bambu_core::{Aabb, Mesh};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Errors from project operations.
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize, Deserialize)]
pub enum ProjectError {
    /// No object with that id.
    #[error("object {0} not found")]
    ObjectNotFound(u64),
    /// No volume with that id.
    #[error("volume {0} not found")]
    VolumeNotFound(u64),
    /// No instance with that id.
    #[error("instance {0} not found")]
    InstanceNotFound(u64),
    /// Plate index out of range.
    #[error("plate {0} does not exist")]
    PlateNotFound(usize),
    /// Filament slot out of range.
    #[error("filament slot {0} does not exist (1-based)")]
    FilamentNotFound(u32),
    /// Invalid argument.
    #[error("{0}")]
    Invalid(String),
}

/// Stable id of an object, volume or instance within a project.
pub type Id = u64;

/// The role of a volume (Bambu 3MF `subtype`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VolumeRole {
    /// A printable part (`normal_part`).
    #[default]
    Part,
    /// Negative volume, subtracted (`negative_part`).
    NegativeVolume,
    /// Modifier changing settings inside it (`modifier_part`).
    Modifier,
    /// Support blocker (`support_blocker`).
    SupportBlocker,
    /// Support enforcer (`support_enforcer`).
    SupportEnforcer,
}

impl VolumeRole {
    /// The 3MF `subtype` string.
    pub fn as_3mf(self) -> &'static str {
        match self {
            VolumeRole::Part => "normal_part",
            VolumeRole::NegativeVolume => "negative_part",
            VolumeRole::Modifier => "modifier_part",
            VolumeRole::SupportBlocker => "support_blocker",
            VolumeRole::SupportEnforcer => "support_enforcer",
        }
    }
    /// Parse a 3MF `subtype` string (unknown → part).
    pub fn from_3mf(s: &str) -> Self {
        match s {
            "negative_part" | "negative_volume" => VolumeRole::NegativeVolume,
            "modifier_part" | "modifier" | "parameter_modifier" => VolumeRole::Modifier,
            "support_blocker" => VolumeRole::SupportBlocker,
            "support_enforcer" => VolumeRole::SupportEnforcer,
            _ => VolumeRole::Part,
        }
    }
}

/// Text / emboss parameters of a text volume (as stored in Bambu 3MF `text_info`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TextInfo {
    /// The text.
    pub text: String,
    /// Font name.
    pub font_name: String,
    /// Font size (mm).
    pub font_size: f64,
    /// Extrusion depth (mm).
    pub thickness: f64,
    /// Embedded depth (mm).
    pub embeded_depth: f64,
    /// Rotation (degrees).
    pub rotate_angle: f64,
    /// Character gap.
    pub text_gap: f64,
    /// Bold.
    pub bold: bool,
    /// Italic.
    pub italic: bool,
    /// Other attributes as read from the file.
    pub extra: BTreeMap<String, String>,
}

/// Where a volume came from (for "reload from disk" and 3MF metadata).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VolumeSource {
    /// Original file.
    pub input_file: String,
    /// Object index in that file.
    pub object_idx: i32,
    /// Volume index in that file.
    pub volume_idx: i32,
    /// Offset that was removed when centring the mesh.
    pub mesh_offset: [f64; 3],
}

/// Simple mesh statistics (shown to agents instead of the raw mesh).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MeshStats {
    /// Triangle count.
    pub triangles: usize,
    /// Vertex count.
    pub vertices: usize,
    /// Volume in mm³ (object space, unscaled).
    pub volume_mm3: f64,
    /// Object-space bounding box.
    pub bbox: Aabb,
}

/// One volume (part, modifier, ...) of an object.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelVolume {
    /// Id.
    pub id: Id,
    /// Name.
    pub name: String,
    /// Role.
    pub role: VolumeRole,
    /// The mesh in volume space (shared between clones).
    #[serde(skip)]
    pub mesh: Arc<Mesh>,
    /// Mesh statistics.
    pub stats: MeshStats,
    /// Volume → object transform.
    pub matrix: DMat4,
    /// Per-volume config overrides (per-part settings for parts, the modifier settings for modifiers).
    pub config: Config,
    /// Filament slot (1-based); `None` = inherit the object's.
    pub filament: Option<u32>,
    /// Text parameters for text volumes.
    pub text: Option<TextInfo>,
    /// Source information.
    pub source: VolumeSource,
}

/// One placed copy of an object.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelInstance {
    /// Id.
    pub id: Id,
    /// Object → plate-local transform.
    pub matrix: DMat4,
    /// Plate index (0-based).
    pub plate: usize,
    /// Printable flag.
    pub printable: bool,
}

/// A layer-height range with its own settings ("Height range modifier").
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerRange {
    /// Lower Z (mm).
    pub min_z: f64,
    /// Upper Z (mm).
    pub max_z: f64,
    /// Settings for the range (e.g. `layer_height`).
    pub config: Config,
}

/// An object: volumes + instances + overrides.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelObject {
    /// Id.
    pub id: Id,
    /// Name.
    pub name: String,
    /// Volumes.
    pub volumes: Vec<ModelVolume>,
    /// Instances.
    pub instances: Vec<ModelInstance>,
    /// Per-object config overrides (process options; `extruder` excluded — see `filament`).
    pub config: Config,
    /// Filament slot (1-based) for the object.
    pub filament: u32,
    /// Height range modifiers.
    pub layer_ranges: Vec<LayerRange>,
    /// Module name (Bambu assemblies), if any.
    pub module_name: Option<String>,
}

/// A filament slot of the project (the "Project Filaments" list).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FilamentSlot {
    /// Filament preset name.
    pub preset: String,
    /// Colour `#RRGGBB`.
    pub colour: String,
    /// Filament type (`PLA`, `PETG`...), from the preset.
    pub filament_type: String,
    /// Per-slot overrides on top of the preset (unsaved edits).
    pub overrides: Config,
}

/// One build plate.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Plate {
    /// Plate name (empty = default).
    pub name: String,
    /// Locked plates are skipped by arrange.
    pub locked: bool,
    /// Bed type for this plate (`None` = project's `curr_bed_type`).
    pub bed_type: Option<String>,
    /// Print sequence for this plate (`None` = process setting).
    pub print_sequence: Option<String>,
    /// Spiral (vase) mode override.
    pub spiral_mode: Option<bool>,
    /// First-layer filament order (1-based slots), if set.
    pub first_layer_print_sequence: Option<Vec<u32>>,
    /// Filament map mode for multi-extruder printers (`Auto For Flush`...).
    pub filament_map_mode: Option<String>,
    /// Filament → extruder map (1-based), multi-extruder printers.
    pub filament_maps: Option<Vec<u32>>,
}

impl Default for Plate {
    fn default() -> Self {
        Plate {
            name: String::new(),
            locked: false,
            bed_type: None,
            print_sequence: None,
            spiral_mode: None,
            first_layer_print_sequence: None,
            filament_map_mode: None,
            filament_maps: None,
        }
    }
}

/// Bed geometry used for plate layout and placement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BedShape {
    /// Printable area polygon (`printable_area`).
    pub polygon: Vec<[f64; 2]>,
    /// Printable height.
    pub height: f64,
    /// Excluded areas (`bed_exclude_area`).
    pub exclude: Vec<[f64; 2]>,
}

impl Default for BedShape {
    fn default() -> Self {
        BedShape { polygon: vec![[0.0, 0.0], [256.0, 0.0], [256.0, 256.0], [0.0, 256.0]], height: 256.0, exclude: vec![] }
    }
}

impl BedShape {
    /// From a printer config (`printable_area`, `printable_height`, `bed_exclude_area`).
    pub fn from_config(c: &Config) -> Self {
        let pts = |k: &str| -> Vec<[f64; 2]> {
            c.vec(k)
                .iter()
                .filter_map(|s| crate::options::parse_point(s, 2).ok())
                .map(|v| [v[0], v[1]])
                .collect()
        };
        let polygon = pts("printable_area");
        BedShape {
            polygon: if polygon.len() >= 3 { polygon } else { BedShape::default().polygon },
            height: c.f64("printable_height").unwrap_or(256.0),
            exclude: pts("bed_exclude_area").into_iter().filter(|p| p[0] != 0.0 || p[1] != 0.0).collect(),
        }
    }
    /// Bounding box min/max in XY.
    pub fn bounds(&self) -> (DVec2, DVec2) {
        let mut min = DVec2::splat(f64::MAX);
        let mut max = DVec2::splat(f64::MIN);
        for p in &self.polygon {
            min = min.min(DVec2::from(*p));
            max = max.max(DVec2::from(*p));
        }
        (min, max)
    }
    /// Plate width (X) and depth (Y).
    pub fn size(&self) -> DVec2 {
        let (a, b) = self.bounds();
        b - a
    }
    /// Centre of the printable area.
    pub fn center(&self) -> DVec2 {
        let (a, b) = self.bounds();
        (a + b) * 0.5
    }
}

/// `compute_colum_count` from PartPlate.hpp.
pub fn plate_columns(count: usize) -> usize {
    let value = (count as f32).sqrt();
    let r = value.round();
    if value > r { r as usize + 1 } else { r as usize }
}

/// Origin of plate `index` in world (3MF) coordinates for `count` plates,
/// as `PartPlateList::compute_shape_position` does (gap = 1/5 of the size).
pub fn plate_origin(index: usize, count: usize, bed: &BedShape) -> DVec3 {
    let cols = plate_columns(count.max(1)).max(1);
    let size = bed.size();
    let (row, col) = (index / cols, index % cols);
    DVec3::new(col as f64 * size.x * 1.2, -(row as f64) * size.y * 1.2, 0.0)
}

/// The whole project.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    /// Project name.
    pub name: String,
    /// Plates (at least one).
    pub plates: Vec<Plate>,
    /// Objects.
    pub objects: Vec<ModelObject>,
    /// Filament slots (slot `n` is `filaments[n-1]`).
    pub filaments: Vec<FilamentSlot>,
    /// Selected printer preset.
    pub printer: String,
    /// Selected process preset.
    pub process: String,
    /// Unsaved edits on the printer preset.
    pub printer_overrides: Config,
    /// Unsaved edits on the process preset.
    pub process_overrides: Config,
    /// Project-level options (`curr_bed_type`, `flush_volumes_matrix`, ...).
    pub project_config: Config,
    /// Bed shape of the selected printer (kept in sync by the caller / `set_printer`).
    pub bed: BedShape,
    /// 3MF metadata (Title, Designer, ...).
    pub metadata: BTreeMap<String, String>,
    next_id: Id,
}

/// Summary of an object for listings.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ObjectInfo {
    /// Object id.
    pub id: Id,
    /// Name.
    pub name: String,
    /// Number of volumes by role.
    pub parts: usize,
    /// Modifiers / negative volumes / blockers / enforcers.
    pub other_volumes: usize,
    /// Instance ids with plates.
    pub instances: Vec<(Id, usize)>,
    /// Triangles over all volumes.
    pub triangles: usize,
    /// Printable volume (mm³) of one instance.
    pub volume_mm3: f64,
    /// Size (mm) of the first instance's bounding box.
    pub size: [f64; 3],
    /// Bounding box of the first instance, plate-local.
    pub bbox: Aabb,
    /// Filament slot.
    pub filament: u32,
    /// Overridden option keys.
    pub overrides: Vec<String>,
}

fn mesh_stats(m: &Mesh) -> MeshStats {
    MeshStats { triangles: m.indices.len(), vertices: m.positions.len(), volume_mm3: m.volume(), bbox: m.aabb() }
}

fn aabb_of(points: impl Iterator<Item = DVec3>) -> Aabb {
    Aabb::from_points(points.map(|p| p.as_vec3()))
}

impl Default for Project {
    fn default() -> Self {
        Project {
            name: "Untitled".into(),
            plates: vec![Plate::default()],
            objects: vec![],
            filaments: vec![],
            printer: String::new(),
            process: String::new(),
            printer_overrides: Config::new(),
            process_overrides: Config::new(),
            project_config: Config::new(),
            bed: BedShape::default(),
            metadata: BTreeMap::new(),
            next_id: 1,
        }
    }
}

impl Project {
    /// An empty project with one plate.
    pub fn new() -> Self {
        Self::default()
    }

    /// A new project for a printer with its default process and filament (as
    /// the official app picks them) and the model's default bed type.
    pub fn for_printer(bundle: &crate::presets::PresetBundle, printer: &str) -> Result<Self, crate::presets::PresetError> {
        let mut p = Project::new();
        p.set_printer(bundle, printer)?;
        Ok(p)
    }

    /// Select a printer preset: updates the bed shape, picks the default (or
    /// keeps a compatible) process, makes filament slots compatible, and sets
    /// the bed type to the model's default if the current one is unsupported.
    pub fn set_printer(&mut self, bundle: &crate::presets::PresetBundle, printer: &str) -> Result<(), crate::presets::PresetError> {
        use crate::presets::PresetKind;
        let pr = bundle.require(PresetKind::Machine, printer)?;
        self.printer = printer.to_string();
        self.printer_overrides = Config::new();
        let mut cfg = pr.config.clone();
        cfg.apply(&self.printer_overrides);
        self.bed = BedShape::from_config(&cfg);
        let procs = bundle.compatible_processes(printer);
        if !procs.iter().any(|p| p.name == self.process) {
            self.process = bundle.default_process(printer).map(|p| p.name.clone()).unwrap_or_default();
            self.process_overrides = Config::new();
        }
        let defaults = bundle.default_filaments(printer);
        if self.filaments.is_empty() {
            for f in defaults.iter().take(1) {
                self.filaments.push(FilamentSlot {
                    preset: f.name.clone(),
                    colour: f.filament_colour().unwrap_or("#00AE42").to_string(),
                    filament_type: f.filament_type().unwrap_or("").to_string(),
                    overrides: Config::new(),
                });
            }
        } else {
            let compat = bundle.compatible_filaments(printer, Some(&self.process));
            for slot in &mut self.filaments {
                if !compat.iter().any(|f| f.name == slot.preset) {
                    // Like the app: pick the same alias for the new printer, else the default.
                    let alias = bundle.get(PresetKind::Filament, &slot.preset).map(|p| p.alias.clone());
                    let repl = compat
                        .iter()
                        .find(|f| Some(&f.alias) == alias.as_ref() && f.is_system())
                        .or(defaults.first())
                        .map(|f| (f.name.clone(), f.filament_type().unwrap_or("").to_string()));
                    if let Some((n, t)) = repl {
                        slot.preset = n;
                        slot.filament_type = t;
                        slot.overrides = Config::new();
                    }
                }
            }
        }
        if let Some(model) = bundle.model_of(printer) {
            let cur = self.project_config.str("curr_bed_type").map(String::from);
            let unsupported = cur.as_ref().is_none_or(|c| model.not_support_bed_type.contains(c));
            if unsupported {
                if let Some(b) = &model.default_bed_type {
                    self.project_config.set("curr_bed_type", b.as_str());
                }
            }
        }
        Ok(())
    }

    fn alloc(&mut self) -> Id {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Ensure ids are unique after deserializing or building a project by hand.
    pub fn reassign_ids(&mut self) {
        let mut n = 1;
        for o in &mut self.objects {
            o.id = n;
            n += 1;
            for v in &mut o.volumes {
                v.id = n;
                n += 1;
            }
            for i in &mut o.instances {
                i.id = n;
                n += 1;
            }
        }
        self.next_id = n;
    }

    // ----------------------------------------------------------- lookups

    /// Object by id.
    pub fn object(&self, id: Id) -> Result<&ModelObject, ProjectError> {
        self.objects.iter().find(|o| o.id == id).ok_or(ProjectError::ObjectNotFound(id))
    }
    /// Mutable object by id.
    pub fn object_mut(&mut self, id: Id) -> Result<&mut ModelObject, ProjectError> {
        self.objects.iter_mut().find(|o| o.id == id).ok_or(ProjectError::ObjectNotFound(id))
    }
    /// Object index by id.
    pub fn object_index(&self, id: Id) -> Result<usize, ProjectError> {
        self.objects.iter().position(|o| o.id == id).ok_or(ProjectError::ObjectNotFound(id))
    }
    /// Find (object index, instance index) of an instance id.
    pub fn find_instance(&self, inst: Id) -> Result<(usize, usize), ProjectError> {
        for (oi, o) in self.objects.iter().enumerate() {
            if let Some(ii) = o.instances.iter().position(|i| i.id == inst) {
                return Ok((oi, ii));
            }
        }
        Err(ProjectError::InstanceNotFound(inst))
    }
    /// Find (object index, volume index) of a volume id.
    pub fn find_volume(&self, vol: Id) -> Result<(usize, usize), ProjectError> {
        for (oi, o) in self.objects.iter().enumerate() {
            if let Some(vi) = o.volumes.iter().position(|v| v.id == vol) {
                return Ok((oi, vi));
            }
        }
        Err(ProjectError::VolumeNotFound(vol))
    }

    /// Instances on a plate as (object index, instance index).
    pub fn instances_on_plate(&self, plate: usize) -> Vec<(usize, usize)> {
        let mut out = vec![];
        for (oi, o) in self.objects.iter().enumerate() {
            for (ii, i) in o.instances.iter().enumerate() {
                if i.plate == plate {
                    out.push((oi, ii));
                }
            }
        }
        out
    }

    /// Object summaries.
    pub fn object_infos(&self) -> Vec<ObjectInfo> {
        self.objects.iter().map(|o| self.object_info_of(o)).collect()
    }

    fn object_info_of(&self, o: &ModelObject) -> ObjectInfo {
        let bbox = o.instances.first().map(|i| o.instance_bbox(&i.matrix)).unwrap_or_default();
        let s = if bbox.is_empty() { Vec3::ZERO } else { bbox.size() };
        let scale = o.instances.first().map(|i| i.matrix.determinant().abs()).unwrap_or(1.0);
        ObjectInfo {
            id: o.id,
            name: o.name.clone(),
            parts: o.volumes.iter().filter(|v| v.role == VolumeRole::Part).count(),
            other_volumes: o.volumes.iter().filter(|v| v.role != VolumeRole::Part).count(),
            instances: o.instances.iter().map(|i| (i.id, i.plate)).collect(),
            triangles: o.volumes.iter().map(|v| v.mesh.indices.len()).sum(),
            volume_mm3: o
                .volumes
                .iter()
                .filter(|v| v.role == VolumeRole::Part)
                .map(|v| v.stats.volume_mm3 * v.matrix.determinant().abs())
                .sum::<f64>()
                * scale,
            size: [s.x as f64, s.y as f64, s.z as f64],
            bbox,
            filament: o.filament,
            overrides: o.config.0.keys().cloned().collect(),
        }
    }

    // --------------------------------------------------------- objects

    /// Add an object made of one part. The mesh is centred (its source offset
    /// is kept in the volume matrix like the app does) and the instance is
    /// placed at the centre of `plate`, resting on the bed. Returns the object id.
    pub fn add_object(&mut self, name: &str, mesh: Mesh, plate: usize) -> Result<Id, ProjectError> {
        self.add_object_from_parts(name, vec![(name.to_string(), mesh, VolumeRole::Part)], plate)
    }

    /// Add an object from several volumes (meshes in a shared coordinate
    /// system). Placed like [`add_object`](Self::add_object).
    pub fn add_object_from_parts(&mut self, name: &str, parts: Vec<(String, Mesh, VolumeRole)>, plate: usize) -> Result<Id, ProjectError> {
        if plate >= self.plates.len() {
            return Err(ProjectError::PlateNotFound(plate));
        }
        if parts.is_empty() || parts.iter().all(|p| p.1.indices.is_empty()) {
            return Err(ProjectError::Invalid("mesh is empty".into()));
        }
        let oid = self.alloc();
        let mut volumes = vec![];
        for (vname, mesh, role) in parts {
            let vid = self.alloc();
            volumes.push(make_volume(vid, &vname, mesh, role, DMat4::IDENTITY, name));
        }
        let iid = self.alloc();
        let mut obj = ModelObject {
            id: oid,
            name: name.to_string(),
            volumes,
            instances: vec![ModelInstance { id: iid, matrix: DMat4::IDENTITY, plate, printable: true }],
            config: Config::new(),
            filament: 1,
            layer_ranges: vec![],
            module_name: None,
        };
        obj.center_around_origin();
        // Place at plate centre on the bed.
        let c = self.bed.center();
        obj.instances[0].matrix = DMat4::from_translation(DVec3::new(c.x, c.y, 0.0));
        let bb = obj.instance_bbox(&obj.instances[0].matrix);
        obj.instances[0].matrix = DMat4::from_translation(DVec3::new(0.0, 0.0, -(bb.min[2] as f64))) * obj.instances[0].matrix;
        self.objects.push(obj);
        Ok(oid)
    }

    /// Insert a fully built object (e.g. from a 3MF import); ids are reassigned.
    pub fn insert_object(&mut self, mut obj: ModelObject) -> Id {
        obj.id = self.alloc();
        for v in &mut obj.volumes {
            v.id = self.alloc();
        }
        for i in &mut obj.instances {
            i.id = self.alloc();
            if i.plate >= self.plates.len() {
                i.plate = self.plates.len() - 1;
            }
        }
        let id = obj.id;
        self.objects.push(obj);
        id
    }

    /// Remove an object.
    pub fn remove_object(&mut self, id: Id) -> Result<ModelObject, ProjectError> {
        let i = self.object_index(id)?;
        Ok(self.objects.remove(i))
    }

    /// Remove one instance (removes the object if it was the last one).
    pub fn remove_instance(&mut self, inst: Id) -> Result<(), ProjectError> {
        let (oi, ii) = self.find_instance(inst)?;
        if self.objects[oi].instances.len() == 1 {
            self.objects.remove(oi);
        } else {
            self.objects[oi].instances.remove(ii);
        }
        Ok(())
    }

    /// Remove everything.
    pub fn clear_objects(&mut self) {
        self.objects.clear();
    }

    /// Clone an object `count` times as new objects ("Clone" in the app),
    /// each offset to the right of the previous; call [`crate::arrange`] after
    /// to place them like the app. Returns the new object ids.
    pub fn clone_object(&mut self, id: Id, count: usize) -> Result<Vec<Id>, ProjectError> {
        let src = self.object(id)?.clone();
        let size = self.object_info_of(&src).size;
        let mut out = vec![];
        for n in 1..=count {
            let mut o = src.clone();
            for i in &mut o.instances {
                i.matrix = DMat4::from_translation(DVec3::new((size[0] + 5.0) * n as f64, 0.0, 0.0)) * i.matrix;
            }
            out.push(self.insert_object(o));
        }
        Ok(out)
    }

    /// Add `count` instances of an object ("+" in the app). Returns instance ids.
    pub fn add_instances(&mut self, id: Id, count: usize) -> Result<Vec<Id>, ProjectError> {
        let oi = self.object_index(id)?;
        let size = self.object_info_of(&self.objects[oi]).size;
        let last = self.objects[oi].instances.last().cloned().ok_or(ProjectError::Invalid("object has no instance".into()))?;
        let mut out = vec![];
        for n in 1..=count {
            let iid = self.alloc();
            let mut inst = last.clone();
            inst.id = iid;
            inst.matrix = DMat4::from_translation(DVec3::new((size[0] + 5.0) * n as f64, 0.0, 0.0)) * last.matrix;
            self.objects[oi].instances.push(inst);
            out.push(iid);
        }
        Ok(out)
    }

    /// Rename an object.
    pub fn rename_object(&mut self, id: Id, name: &str) -> Result<(), ProjectError> {
        self.object_mut(id)?.name = name.to_string();
        Ok(())
    }

    /// Instances targeted by an object id (all its instances) or an instance id.
    fn target_instances(&self, id: Id) -> Result<Vec<(usize, usize)>, ProjectError> {
        if let Ok(oi) = self.object_index(id) {
            return Ok((0..self.objects[oi].instances.len()).map(|ii| (oi, ii)).collect());
        }
        Ok(vec![self.find_instance(id)?])
    }

    // ------------------------------------------------------- transforms

    /// Translate an object (all instances) or one instance by `delta` mm.
    pub fn translate(&mut self, id: Id, delta: [f64; 3]) -> Result<(), ProjectError> {
        for (oi, ii) in self.target_instances(id)? {
            let m = &mut self.objects[oi].instances[ii].matrix;
            *m = DMat4::from_translation(DVec3::from(delta)) * *m;
        }
        Ok(())
    }

    /// Move an object / instance so its bounding-box centre is at `xy`
    /// (plate-local) and, if `z` is given, its bottom at `z`.
    pub fn set_position(&mut self, id: Id, xy: [f64; 2], z: Option<f64>) -> Result<(), ProjectError> {
        for (oi, ii) in self.target_instances(id)? {
            let o = &self.objects[oi];
            let bb = o.instance_bbox(&o.instances[ii].matrix);
            let c = bb.center().as_dvec3();
            let dz = z.map(|z| z - bb.min[2] as f64).unwrap_or(0.0);
            let d = DVec3::new(xy[0] - c.x, xy[1] - c.y, dz);
            let m = &mut self.objects[oi].instances[ii].matrix;
            *m = DMat4::from_translation(d) * *m;
        }
        Ok(())
    }

    /// Rotate by Euler angles in degrees (applied X, then Y, then Z, world
    /// axes) around the instance's bounding-box centre, then drop to the bed.
    pub fn rotate(&mut self, id: Id, degrees: [f64; 3]) -> Result<(), ProjectError> {
        let q = DQuat::from_euler(EulerRot::ZYX, degrees[2].to_radians(), degrees[1].to_radians(), degrees[0].to_radians());
        self.apply_linear(id, DMat4::from_quat(q), true)
    }

    /// Scale by per-axis factors (1.0 = unchanged) around the bounding-box
    /// centre, then drop to the bed.
    pub fn scale(&mut self, id: Id, factors: [f64; 3]) -> Result<(), ProjectError> {
        if factors.iter().any(|f| *f <= 0.0 || !f.is_finite()) {
            return Err(ProjectError::Invalid("scale factors must be positive".into()));
        }
        // Scale in the instance's own axes (like the app's object scale).
        for (oi, ii) in self.target_instances(id)? {
            let o = &mut self.objects[oi];
            let m = o.instances[ii].matrix;
            let before = o.instance_bbox(&m).center().as_dvec3();
            let nm = m * DMat4::from_scale(DVec3::from(factors));
            let after = o.instance_bbox(&nm).center().as_dvec3();
            o.instances[ii].matrix = DMat4::from_translation(before - after) * nm;
        }
        self.drop_to_bed(id)
    }

    /// Scale so the object's size becomes `size` mm on the given axes (None
    /// keeps the axis; with `uniform`, the first given axis sets a uniform factor).
    pub fn set_size(&mut self, id: Id, size: [Option<f64>; 3], uniform: bool) -> Result<(), ProjectError> {
        let (oi, ii) = self.target_instances(id)?[0];
        let o = &self.objects[oi];
        let cur = o.instance_bbox(&o.instances[ii].matrix).size().as_dvec3();
        let mut f = [1.0; 3];
        for a in 0..3 {
            if let Some(s) = size[a] {
                f[a] = s / cur[a].max(1e-9);
            }
        }
        if uniform {
            let k = (0..3).find(|a| size[*a].is_some()).map(|a| f[a]).unwrap_or(1.0);
            f = [k; 3];
        }
        self.scale(id, f)
    }

    /// Mirror along an axis (0 = X, 1 = Y, 2 = Z) around the bounding-box centre.
    pub fn mirror(&mut self, id: Id, axis: usize) -> Result<(), ProjectError> {
        if axis > 2 {
            return Err(ProjectError::Invalid("axis must be 0, 1 or 2".into()));
        }
        let mut s = DVec3::ONE;
        s[axis] = -1.0;
        self.apply_linear(id, DMat4::from_scale(s), true)
    }

    /// Lay on face: rotate so `normal` (in world / plate space, as picked on
    /// screen) points straight down, then drop to the bed.
    pub fn lay_on_face(&mut self, id: Id, normal: [f64; 3]) -> Result<(), ProjectError> {
        let n = DVec3::from(normal).normalize_or_zero();
        if n == DVec3::ZERO {
            return Err(ProjectError::Invalid("normal is zero".into()));
        }
        let q = DQuat::from_rotation_arc(n, DVec3::NEG_Z);
        self.apply_linear(id, DMat4::from_quat(q), true)
    }

    /// Lay the object on its largest flat face (the app's "lay on face"
    /// candidate with the biggest area among convex-hull-like facets).
    pub fn lay_on_largest_face(&mut self, id: Id) -> Result<(), ProjectError> {
        let (oi, ii) = self.target_instances(id)?[0];
        let n = largest_face_normal(&self.objects[oi], &self.objects[oi].instances[ii].matrix)
            .ok_or_else(|| ProjectError::Invalid("no face found".into()))?;
        self.lay_on_face(id, n.to_array())
    }

    fn apply_linear(&mut self, id: Id, lin: DMat4, drop: bool) -> Result<(), ProjectError> {
        for (oi, ii) in self.target_instances(id)? {
            let o = &mut self.objects[oi];
            let m = o.instances[ii].matrix;
            let c = o.instance_bbox(&m).center().as_dvec3();
            o.instances[ii].matrix = DMat4::from_translation(c) * lin * DMat4::from_translation(-c) * m;
        }
        if drop { self.drop_to_bed(id) } else { Ok(()) }
    }

    /// Set an instance matrix directly (plate-local).
    pub fn set_instance_matrix(&mut self, inst: Id, matrix: DMat4) -> Result<(), ProjectError> {
        let (oi, ii) = self.find_instance(inst)?;
        self.objects[oi].instances[ii].matrix = matrix;
        Ok(())
    }

    /// Drop to bed: move so the lowest point of the printable parts is at Z = 0.
    pub fn drop_to_bed(&mut self, id: Id) -> Result<(), ProjectError> {
        for (oi, ii) in self.target_instances(id)? {
            let o = &mut self.objects[oi];
            let bb = o.instance_bbox(&o.instances[ii].matrix);
            if !bb.is_empty() {
                let m = &mut o.instances[ii].matrix;
                *m = DMat4::from_translation(DVec3::new(0.0, 0.0, -(bb.min[2] as f64))) * *m;
            }
        }
        Ok(())
    }

    /// Centre an object / instance on its plate (XY), keeping Z.
    pub fn center_on_plate(&mut self, id: Id) -> Result<(), ProjectError> {
        let c = self.bed.center();
        self.set_position(id, [c.x, c.y], None)
    }

    /// Reset an instance's rotation/scale (keeps position), then drop to bed.
    pub fn reset_transform(&mut self, id: Id) -> Result<(), ProjectError> {
        for (oi, ii) in self.target_instances(id)? {
            let o = &mut self.objects[oi];
            let c = o.instance_bbox(&o.instances[ii].matrix).center().as_dvec3();
            o.instances[ii].matrix = DMat4::IDENTITY;
            let c2 = o.instance_bbox(&DMat4::IDENTITY).center().as_dvec3();
            o.instances[ii].matrix = DMat4::from_translation(c - c2);
        }
        self.drop_to_bed(id)
    }

    // --------------------------------------------------------- split / merge

    /// Split an object's parts into connected pieces as separate objects.
    /// Returns the new object ids (the original is removed).
    pub fn split_to_objects(&mut self, id: Id) -> Result<Vec<Id>, ProjectError> {
        let oi = self.object_index(id)?;
        let src = self.objects[oi].clone();
        let mut pieces = vec![];
        for v in src.volumes.iter().filter(|v| v.role == VolumeRole::Part) {
            for m in split_mesh(&v.mesh) {
                pieces.push((v, m));
            }
        }
        if pieces.len() <= 1 {
            return Err(ProjectError::Invalid("the object has only one piece".into()));
        }
        self.objects.remove(oi);
        let mut ids = vec![];
        for (n, (v, mesh)) in pieces.into_iter().enumerate() {
            // Bake the volume matrix into the piece and keep the instance transform.
            let baked = transform_mesh(&mesh, &v.matrix);
            let oid = self.alloc();
            let vid = self.alloc();
            let mut o = ModelObject {
                id: oid,
                name: format!("{}_{}", src.name, n + 1),
                volumes: vec![make_volume(vid, &format!("{}_{}", v.name, n + 1), baked, VolumeRole::Part, DMat4::IDENTITY, &v.source.input_file)],
                instances: vec![],
                config: src.config.clone(),
                filament: v.filament.unwrap_or(src.filament),
                layer_ranges: src.layer_ranges.clone(),
                module_name: None,
            };
            let shift = o.center_around_origin();
            for inst in &src.instances {
                let iid = self.alloc();
                o.instances.push(ModelInstance { id: iid, matrix: inst.matrix * DMat4::from_translation(shift), plate: inst.plate, printable: inst.printable });
            }
            self.objects.push(o);
            ids.push(oid);
        }
        Ok(ids)
    }

    /// Split an object's parts into connected pieces as separate parts of the
    /// same object. Returns the new volume ids.
    pub fn split_to_parts(&mut self, id: Id) -> Result<Vec<Id>, ProjectError> {
        let oi = self.object_index(id)?;
        let mut new_vols = vec![];
        let old = std::mem::take(&mut self.objects[oi].volumes);
        let mut ids = vec![];
        for v in old {
            if v.role != VolumeRole::Part {
                new_vols.push(v);
                continue;
            }
            let pieces = split_mesh(&v.mesh);
            if pieces.len() <= 1 {
                new_vols.push(v);
                continue;
            }
            for (n, m) in pieces.into_iter().enumerate() {
                let vid = self.alloc();
                // Keep the piece in the same volume space; recentre with matrix compensation.
                let c = m.aabb().center().as_dvec3();
                let centred = transform_mesh(&m, &DMat4::from_translation(-c));
                let mut nv = make_volume(vid, &format!("{}_{}", v.name, n + 1), centred, VolumeRole::Part, v.matrix * DMat4::from_translation(c), &v.source.input_file);
                nv.config = v.config.clone();
                nv.filament = v.filament;
                ids.push(vid);
                new_vols.push(nv);
            }
        }
        self.objects[oi].volumes = new_vols;
        if ids.is_empty() {
            return Err(ProjectError::Invalid("the object has only one piece".into()));
        }
        Ok(ids)
    }

    /// Merge several objects into one object with multiple parts (keeps the
    /// first object's first instance placement). Returns the merged object id.
    pub fn merge_objects(&mut self, ids: &[Id]) -> Result<Id, ProjectError> {
        if ids.len() < 2 {
            return Err(ProjectError::Invalid("need at least two objects".into()));
        }
        let objs: Vec<ModelObject> = ids.iter().map(|i| self.object(*i).cloned()).collect::<Result<_, _>>()?;
        let base_inst = objs[0].instances[0].clone();
        let inv = base_inst.matrix.inverse();
        let mut volumes = vec![];
        for o in &objs {
            let im = o.instances[0].matrix;
            for v in &o.volumes {
                let mut nv = v.clone();
                nv.matrix = inv * im * v.matrix;
                if nv.filament.is_none() && o.filament != objs[0].filament {
                    nv.filament = Some(o.filament);
                }
                volumes.push(nv);
            }
        }
        for i in ids {
            self.remove_object(*i)?;
        }
        let mut merged = ModelObject {
            id: 0,
            name: objs[0].name.clone(),
            volumes,
            instances: vec![base_inst],
            config: objs[0].config.clone(),
            filament: objs[0].filament,
            layer_ranges: vec![],
            module_name: None,
        };
        let shift = merged.center_around_origin();
        merged.instances[0].matrix *= DMat4::from_translation(shift);
        Ok(self.insert_object(merged))
    }

    /// Add a volume (modifier, negative volume, blocker, enforcer or part) to
    /// an object. `matrix` is volume → object space. Returns the volume id.
    pub fn add_volume(&mut self, object: Id, name: &str, mesh: Mesh, role: VolumeRole, matrix: DMat4) -> Result<Id, ProjectError> {
        let vid = self.alloc();
        let o = self.object_mut(object)?;
        o.volumes.push(make_volume(vid, name, mesh, role, matrix, ""));
        Ok(vid)
    }

    /// Remove a volume (the last printable part can't be removed).
    pub fn remove_volume(&mut self, vol: Id) -> Result<(), ProjectError> {
        let (oi, vi) = self.find_volume(vol)?;
        let o = &mut self.objects[oi];
        if o.volumes[vi].role == VolumeRole::Part && o.volumes.iter().filter(|v| v.role == VolumeRole::Part).count() == 1 {
            return Err(ProjectError::Invalid("can't remove the last part of an object".into()));
        }
        o.volumes.remove(vi);
        Ok(())
    }

    /// Change a volume's role.
    pub fn set_volume_role(&mut self, vol: Id, role: VolumeRole) -> Result<(), ProjectError> {
        let (oi, vi) = self.find_volume(vol)?;
        self.objects[oi].volumes[vi].role = role;
        Ok(())
    }

    // --------------------------------------------------------- filaments

    /// Assign a filament slot (1-based) to an object, or to a volume when `id`
    /// is a volume id.
    pub fn assign_filament(&mut self, id: Id, slot: u32) -> Result<(), ProjectError> {
        if slot == 0 || slot as usize > self.filaments.len().max(1) {
            return Err(ProjectError::FilamentNotFound(slot));
        }
        if let Ok(o) = self.object_mut(id) {
            o.filament = slot;
            for v in &mut o.volumes {
                v.filament = None;
            }
            return Ok(());
        }
        let (oi, vi) = self.find_volume(id)?;
        self.objects[oi].volumes[vi].filament = Some(slot);
        Ok(())
    }

    /// Add a filament slot; returns its 1-based index.
    pub fn add_filament(&mut self, bundle: &crate::presets::PresetBundle, preset: &str, colour: Option<&str>) -> Result<u32, crate::presets::PresetError> {
        let p = bundle.require(crate::presets::PresetKind::Filament, preset)?;
        self.filaments.push(FilamentSlot {
            preset: preset.to_string(),
            colour: colour.map(String::from).or_else(|| p.filament_colour().map(String::from)).unwrap_or_else(|| "#00AE42".into()),
            filament_type: p.filament_type().unwrap_or("").to_string(),
            overrides: Config::new(),
        });
        Ok(self.filaments.len() as u32)
    }

    /// Change a slot's preset (and optionally colour).
    pub fn set_filament(&mut self, bundle: &crate::presets::PresetBundle, slot: u32, preset: &str, colour: Option<&str>) -> Result<(), ProjectError> {
        let p = bundle
            .get(crate::presets::PresetKind::Filament, preset)
            .ok_or_else(|| ProjectError::Invalid(format!("filament preset '{preset}' not found")))?;
        let s = self.filaments.get_mut(slot.wrapping_sub(1) as usize).ok_or(ProjectError::FilamentNotFound(slot))?;
        s.preset = preset.to_string();
        s.filament_type = p.filament_type().unwrap_or("").to_string();
        s.overrides = Config::new();
        if let Some(c) = colour {
            s.colour = c.to_string();
        }
        Ok(())
    }

    /// Set a slot's colour (`#RRGGBB`).
    pub fn set_filament_colour(&mut self, slot: u32, colour: &str) -> Result<(), ProjectError> {
        if !(colour.len() == 7 && colour.starts_with('#') && colour[1..].chars().all(|c| c.is_ascii_hexdigit())) {
            return Err(ProjectError::Invalid(format!("'{colour}' is not a #RRGGBB colour")));
        }
        let s = self.filaments.get_mut(slot.wrapping_sub(1) as usize).ok_or(ProjectError::FilamentNotFound(slot))?;
        s.colour = colour.to_uppercase();
        Ok(())
    }

    /// Remove a slot; objects/volumes using it (or later ones) are remapped
    /// like the app does (to slot 1 / shifted down).
    pub fn remove_filament(&mut self, slot: u32) -> Result<(), ProjectError> {
        if slot == 0 || slot as usize > self.filaments.len() {
            return Err(ProjectError::FilamentNotFound(slot));
        }
        if self.filaments.len() == 1 {
            return Err(ProjectError::Invalid("can't remove the last filament".into()));
        }
        self.filaments.remove(slot as usize - 1);
        let remap = |s: u32| if s == slot { 1 } else if s > slot { s - 1 } else { s };
        for o in &mut self.objects {
            o.filament = remap(o.filament);
            for v in &mut o.volumes {
                v.filament = v.filament.map(remap);
            }
        }
        Ok(())
    }

    // --------------------------------------------------------- overrides

    /// Set a per-object (or per-volume, when `id` is a volume id) option
    /// override. The key must be a per-object option; the value is validated.
    pub fn set_object_option(&mut self, id: Id, key: &str, value: ConfigValue) -> Result<(), ProjectError> {
        let def = registry().get(key).ok_or_else(|| ProjectError::Invalid(format!("unknown option '{key}'")))?;
        if !def.per_object {
            return Err(ProjectError::Invalid(format!("'{key}' can't be set per object")));
        }
        // Per-object values are scalars of the print config.
        def.validate(&value).map_err(|e| ProjectError::Invalid(e.to_string()))?;
        if let Ok(o) = self.object_mut(id) {
            o.config.set(key, value);
            return Ok(());
        }
        let (oi, vi) = self.find_volume(id)?;
        self.objects[oi].volumes[vi].config.set(key, value);
        Ok(())
    }

    /// Remove a per-object / per-volume override (`key = None` removes all).
    pub fn reset_object_option(&mut self, id: Id, key: Option<&str>) -> Result<(), ProjectError> {
        let cfg = if let Ok(o) = self.object_mut(id) {
            &mut o.config
        } else {
            let (oi, vi) = self.find_volume(id)?;
            &mut self.objects[oi].volumes[vi].config
        };
        match key {
            Some(k) => {
                cfg.remove(k);
            }
            None => *cfg = Config::new(),
        }
        Ok(())
    }

    /// Set a project-level / process / printer override (`target` =
    /// `project`, `process`, `printer`, or `filament:<slot>`).
    pub fn set_option(&mut self, target: &str, key: &str, value: ConfigValue) -> Result<(), ProjectError> {
        if let Some(def) = registry().get(key) {
            def.validate(&value).map_err(|e| ProjectError::Invalid(e.to_string()))?;
        } else {
            return Err(ProjectError::Invalid(format!("unknown option '{key}'")));
        }
        let cfg = match target {
            "project" => &mut self.project_config,
            "process" => &mut self.process_overrides,
            "printer" => &mut self.printer_overrides,
            t if t.starts_with("filament:") => {
                let slot: u32 = t[9..].parse().map_err(|_| ProjectError::Invalid(format!("bad target '{t}'")))?;
                &mut self.filaments.get_mut(slot.wrapping_sub(1) as usize).ok_or(ProjectError::FilamentNotFound(slot))?.overrides
            }
            t => return Err(ProjectError::Invalid(format!("bad target '{t}'"))),
        };
        cfg.set(key, value);
        Ok(())
    }

    /// Add a height-range modifier to an object.
    pub fn add_layer_range(&mut self, id: Id, min_z: f64, max_z: f64, config: Config) -> Result<(), ProjectError> {
        if max_z <= min_z {
            return Err(ProjectError::Invalid("max_z must be above min_z".into()));
        }
        self.object_mut(id)?.layer_ranges.push(LayerRange { min_z, max_z, config });
        Ok(())
    }

    // --------------------------------------------------------- plates

    /// Add an empty plate; returns its index.
    pub fn add_plate(&mut self) -> usize {
        self.plates.push(Plate::default());
        self.plates.len() - 1
    }

    /// Remove a plate. Its instances are deleted (as in the app); later plates
    /// shift down. The last plate can't be removed.
    pub fn remove_plate(&mut self, plate: usize) -> Result<(), ProjectError> {
        if plate >= self.plates.len() {
            return Err(ProjectError::PlateNotFound(plate));
        }
        if self.plates.len() == 1 {
            return Err(ProjectError::Invalid("can't remove the last plate".into()));
        }
        self.plates.remove(plate);
        for o in &mut self.objects {
            o.instances.retain(|i| i.plate != plate);
            for i in &mut o.instances {
                if i.plate > plate {
                    i.plate -= 1;
                }
            }
        }
        self.objects.retain(|o| !o.instances.is_empty());
        Ok(())
    }

    /// Move an object (all instances) or one instance to another plate,
    /// keeping its plate-local position.
    pub fn move_to_plate(&mut self, id: Id, plate: usize) -> Result<(), ProjectError> {
        if plate >= self.plates.len() {
            return Err(ProjectError::PlateNotFound(plate));
        }
        for (oi, ii) in self.target_instances(id)? {
            self.objects[oi].instances[ii].plate = plate;
        }
        Ok(())
    }

    /// Plate index → world origin for 3MF export.
    pub fn plate_origin(&self, plate: usize) -> DVec3 {
        plate_origin(plate, self.plates.len(), &self.bed)
    }

    /// The effective bed type of a plate.
    pub fn plate_bed_type(&self, plate: usize) -> String {
        self.plates
            .get(plate)
            .and_then(|p| p.bed_type.clone())
            .or_else(|| self.project_config.str("curr_bed_type").map(String::from))
            .unwrap_or_else(|| "Textured PEI Plate".into())
    }

    // --------------------------------------------------------- info

    /// Bounding box of all instances on a plate (plate-local).
    pub fn plate_bbox(&self, plate: usize) -> Aabb {
        let mut bb = Aabb::default();
        for (oi, ii) in self.instances_on_plate(plate) {
            let o = &self.objects[oi];
            bb = bb.union(&o.instance_bbox(&o.instances[ii].matrix));
        }
        bb
    }

    /// Problems the Prepare view would flag before slicing: objects off the
    /// plate / above max height / in excluded areas, empty plates.
    pub fn check_placement(&self) -> Vec<PlacementIssue> {
        let (bmin, bmax) = self.bed.bounds();
        let mut out = vec![];
        for o in &self.objects {
            for i in &o.instances {
                let bb = o.instance_bbox(&i.matrix);
                let eps = 1e-3;
                if (bb.min[0] as f64) < bmin.x - eps || (bb.min[1] as f64) < bmin.y - eps || (bb.max[0] as f64) > bmax.x + eps || (bb.max[1] as f64) > bmax.y + eps {
                    out.push(PlacementIssue { object: o.id, instance: i.id, plate: i.plate, kind: "outside_plate".into() });
                }
                if (bb.max[2] as f64) > self.bed.height + eps {
                    out.push(PlacementIssue { object: o.id, instance: i.id, plate: i.plate, kind: "too_tall".into() });
                }
                if (bb.min[2] as f64) < -0.01 {
                    out.push(PlacementIssue { object: o.id, instance: i.id, plate: i.plate, kind: "below_bed".into() });
                }
                if self.bed.exclude.len() >= 3 {
                    let (emin, emax) = poly_bounds(&self.bed.exclude);
                    if (bb.min[0] as f64) < emax.x && (bb.max[0] as f64) > emin.x && (bb.min[1] as f64) < emax.y && (bb.max[1] as f64) > emin.y {
                        out.push(PlacementIssue { object: o.id, instance: i.id, plate: i.plate, kind: "in_excluded_area".into() });
                    }
                }
            }
        }
        out
    }
}

/// A placement problem found by [`Project::check_placement`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlacementIssue {
    /// Object id.
    pub object: Id,
    /// Instance id.
    pub instance: Id,
    /// Plate index.
    pub plate: usize,
    /// `outside_plate`, `too_tall`, `below_bed`, `in_excluded_area`.
    pub kind: String,
}

fn poly_bounds(p: &[[f64; 2]]) -> (DVec2, DVec2) {
    let mut a = DVec2::splat(f64::MAX);
    let mut b = DVec2::splat(f64::MIN);
    for q in p {
        a = a.min(DVec2::from(*q));
        b = b.max(DVec2::from(*q));
    }
    (a, b)
}

impl ModelObject {
    /// Bounding box (plate-local) of the printable parts for an instance matrix.
    pub fn instance_bbox(&self, inst: &DMat4) -> Aabb {
        let mut bb = Aabb::default();
        for v in self.volumes.iter().filter(|v| v.role == VolumeRole::Part) {
            let m = *inst * v.matrix;
            bb = bb.union(&aabb_of(v.mesh.positions.iter().map(|p| m.transform_point3(Vec3::from(*p).as_dvec3()))));
        }
        bb
    }

    /// World-space (plate-local) vertices of the printable parts of an instance.
    pub fn instance_points(&self, inst: &DMat4) -> Vec<DVec3> {
        let mut out = vec![];
        for v in self.volumes.iter().filter(|v| v.role == VolumeRole::Part) {
            let m = *inst * v.matrix;
            out.extend(v.mesh.positions.iter().map(|p| m.transform_point3(Vec3::from(*p).as_dvec3())));
        }
        out
    }

    /// `ModelObject::center_around_origin`: shift volumes so the parts'
    /// bounding box is centred on the object origin. Returns the shift that
    /// instances must apply (`inst * T(shift)`) to stay in place.
    pub fn center_around_origin(&mut self) -> DVec3 {
        let bb = self.instance_bbox(&DMat4::IDENTITY);
        if bb.is_empty() {
            return DVec3::ZERO;
        }
        let c = bb.center().as_dvec3();
        for v in &mut self.volumes {
            v.matrix = DMat4::from_translation(-c) * v.matrix;
        }
        c
    }

    /// The filament slot used by a volume.
    pub fn volume_filament(&self, v: &ModelVolume) -> u32 {
        v.filament.unwrap_or(self.filament)
    }
}

fn make_volume(id: Id, name: &str, mesh: Mesh, role: VolumeRole, matrix: DMat4, source: &str) -> ModelVolume {
    // Centre the mesh in volume space, keeping the offset in the matrix
    // (source_offset in the 3MF, as the app does on import).
    let bb = mesh.aabb();
    let c = if bb.is_empty() { DVec3::ZERO } else { bb.center().as_dvec3() };
    let mesh = if c.length() > 1e-9 { transform_mesh(&mesh, &DMat4::from_translation(-c)) } else { mesh };
    ModelVolume {
        id,
        name: name.to_string(),
        role,
        stats: mesh_stats(&mesh),
        mesh: Arc::new(mesh),
        matrix: matrix * DMat4::from_translation(c),
        config: Config::new(),
        filament: None,
        text: None,
        source: VolumeSource { input_file: source.to_string(), object_idx: 0, volume_idx: 0, mesh_offset: c.to_array() },
    }
}

/// Build a volume from a mesh already in volume space (no recentring).
pub fn volume_from_parts(id: Id, name: &str, mesh: Arc<Mesh>, role: VolumeRole, matrix: DMat4) -> ModelVolume {
    ModelVolume {
        id,
        name: name.to_string(),
        role,
        stats: mesh_stats(&mesh),
        mesh,
        matrix,
        config: Config::new(),
        filament: None,
        text: None,
        source: VolumeSource::default(),
    }
}

/// Apply a matrix to a mesh's vertices (flips winding for mirroring matrices).
pub fn transform_mesh(m: &Mesh, t: &DMat4) -> Mesh {
    let positions = m.positions.iter().map(|p| t.transform_point3(Vec3::from(*p).as_dvec3()).as_vec3().to_array()).collect();
    let flip = DMat3::from_mat4(*t).determinant() < 0.0;
    let indices = if flip { m.indices.iter().map(|t| [t[0], t[2], t[1]]).collect() } else { m.indices.clone() };
    Mesh { positions, indices }
}

/// Split a mesh into connected components (triangles sharing a vertex
/// position), like `its_split`.
pub fn split_mesh(m: &Mesh) -> Vec<Mesh> {
    let n = m.positions.len();
    // Weld identical positions first.
    let mut canon: Vec<u32> = (0..n as u32).collect();
    {
        let mut map: std::collections::HashMap<[u32; 3], u32> = std::collections::HashMap::new();
        for (i, p) in m.positions.iter().enumerate() {
            let k = [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()];
            canon[i] = *map.entry(k).or_insert(i as u32);
        }
    }
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    for t in &m.indices {
        let a = find(&mut parent, canon[t[0] as usize]);
        for &v in &t[1..] {
            let b = find(&mut parent, canon[v as usize]);
            if a != b {
                parent[b as usize] = a;
            }
        }
    }
    let mut groups: BTreeMap<u32, Vec<[u32; 3]>> = BTreeMap::new();
    for t in &m.indices {
        let r = find(&mut parent, canon[t[0] as usize]);
        groups.entry(r).or_default().push(*t);
    }
    groups
        .into_values()
        .map(|tris| {
            let mut remap: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
            let mut positions = vec![];
            let indices = tris
                .iter()
                .map(|t| {
                    t.map(|v| {
                        *remap.entry(v).or_insert_with(|| {
                            positions.push(m.positions[v as usize]);
                            positions.len() as u32 - 1
                        })
                    })
                })
                .collect();
            Mesh { positions, indices }
        })
        .collect()
}

/// Normal (world space) of the largest planar region of an instance: groups
/// triangles by normal direction and returns the group with the most area
/// that lies on the convex side (its plane has all points on one side).
fn largest_face_normal(o: &ModelObject, inst: &DMat4) -> Option<DVec3> {
    let mut groups: Vec<(DVec3, f64, f64)> = vec![]; // normal, area, plane d
    let pts = o.instance_points(inst);
    for v in o.volumes.iter().filter(|v| v.role == VolumeRole::Part) {
        let m = *inst * v.matrix;
        let sign = if DMat3::from_mat4(m).determinant() < 0.0 { -1.0 } else { 1.0 };
        for t in &v.mesh.indices {
            let p: Vec<DVec3> = t.iter().map(|i| m.transform_point3(Vec3::from(v.mesh.positions[*i as usize]).as_dvec3())).collect();
            let c = (p[1] - p[0]).cross(p[2] - p[0]);
            let area = c.length() * 0.5;
            if area < 1e-9 {
                continue;
            }
            let n = sign * c / (2.0 * area);
            let d = n.dot(p[0]);
            if let Some(g) = groups.iter_mut().find(|g| g.0.dot(n) > 0.9999 && (g.2 - d).abs() < 0.01) {
                g.1 += area;
            } else {
                groups.push((n, area, d));
            }
        }
    }
    groups.sort_by(|a, b| b.1.total_cmp(&a.1));
    groups.into_iter().find(|(n, _, d)| pts.iter().all(|p| n.dot(*p) <= d + 0.05)).map(|g| g.0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A closed axis-aligned box mesh from `min` to `max`.
    pub fn cube(min: [f32; 3], max: [f32; 3]) -> Mesh {
        let [x0, y0, z0] = min;
        let [x1, y1, z1] = max;
        let positions = vec![
            [x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0],
            [x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1],
        ];
        let indices = vec![
            [0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4],
            [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7],
        ];
        Mesh { positions, indices }
    }

    #[test]
    fn add_and_place() {
        let mut p = Project::new();
        let id = p.add_object("cube", cube([10.0, 10.0, 5.0], [30.0, 20.0, 15.0]), 0).unwrap();
        let info = &p.object_infos()[0];
        assert_eq!(info.id, id);
        assert!((info.size[0] - 20.0).abs() < 1e-4 && (info.size[2] - 10.0).abs() < 1e-4);
        let bb = info.bbox;
        assert!((bb.center().x - 128.0).abs() < 1e-3 && (bb.center().y - 128.0).abs() < 1e-3);
        assert!(bb.min[2].abs() < 1e-4);
        assert!((info.volume_mm3 - 2000.0).abs() < 1e-2);
        // source offset kept in the volume matrix
        let v = &p.objects[0].volumes[0];
        assert!((v.source.mesh_offset[0] - 20.0).abs() < 1e-9);
    }

    #[test]
    fn transforms() {
        let mut p = Project::new();
        let id = p.add_object("cube", cube([0.0; 3], [20.0, 10.0, 5.0]), 0).unwrap();
        p.rotate(id, [0.0, 0.0, 90.0]).unwrap();
        let s = p.object_infos()[0].size;
        assert!((s[0] - 10.0).abs() < 1e-3 && (s[1] - 20.0).abs() < 1e-3);
        p.rotate(id, [90.0, 0.0, 0.0]).unwrap();
        let bb = p.object_infos()[0].bbox;
        assert!(bb.min[2].abs() < 1e-3, "dropped to bed");
        p.scale(id, [2.0, 2.0, 2.0]).unwrap();
        let info = &p.object_infos()[0];
        assert!((info.volume_mm3 - 8000.0).abs() < 0.1);
        p.mirror(id, 0).unwrap();
        assert!((p.object_infos()[0].volume_mm3 - 8000.0).abs() < 0.1);
        p.translate(id, [5.0, 0.0, 0.0]).unwrap();
        p.center_on_plate(id).unwrap();
        let bb = p.object_infos()[0].bbox;
        assert!((bb.center().x - 128.0).abs() < 1e-3);
        p.lay_on_face(id, [1.0, 0.0, 0.0]).unwrap();
        assert!(p.object_infos()[0].bbox.min[2].abs() < 1e-3);
        p.set_size(id, [Some(10.0), None, None], true).unwrap();
        assert!((p.object_infos()[0].size[0] - 10.0).abs() < 1e-3);
        p.lay_on_largest_face(id).unwrap();
    }

    #[test]
    fn split_merge_clone() {
        let mut m = cube([0.0; 3], [10.0; 3]);
        let other = cube([20.0, 0.0, 0.0], [30.0, 10.0, 10.0]);
        let off = m.positions.len() as u32;
        m.positions.extend(other.positions);
        m.indices.extend(other.indices.iter().map(|t| t.map(|v| v + off)));
        let mut p = Project::new();
        let id = p.add_object("two", m, 0).unwrap();
        let parts = p.split_to_parts(id).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(p.object(id).unwrap().volumes.len(), 2);
        let before = p.object_infos()[0].bbox;
        let objs = p.split_to_objects(id).unwrap();
        assert_eq!(objs.len(), 2);
        let union = p.object_infos().iter().fold(Aabb::default(), |a, o| a.union(&o.bbox));
        assert!((union.min[0] - before.min[0]).abs() < 1e-3 && (union.max[0] - before.max[0]).abs() < 1e-3);
        let merged = p.merge_objects(&objs).unwrap();
        assert_eq!(p.objects.len(), 1);
        assert_eq!(p.object(merged).unwrap().volumes.len(), 2);
        let clones = p.clone_object(merged, 3).unwrap();
        assert_eq!(clones.len(), 3);
        assert_eq!(p.objects.len(), 4);
        let inst = p.add_instances(merged, 2).unwrap();
        assert_eq!(inst.len(), 2);
        p.remove_instance(inst[0]).unwrap();
        assert_eq!(p.object(merged).unwrap().instances.len(), 2);
    }

    #[test]
    fn plates_and_options() {
        let mut p = Project::new();
        let id = p.add_object("c", cube([0.0; 3], [10.0; 3]), 0).unwrap();
        let pl = p.add_plate();
        p.move_to_plate(id, pl).unwrap();
        assert_eq!(p.instances_on_plate(1).len(), 1);
        assert_eq!(plate_columns(1), 1);
        assert_eq!(plate_columns(2), 2);
        assert_eq!(plate_columns(3), 2);
        assert_eq!(plate_columns(5), 3);
        let o = plate_origin(1, 2, &p.bed);
        assert!((o.x - 256.0 * 1.2).abs() < 1e-9 && o.y == 0.0);
        let o = plate_origin(2, 3, &p.bed);
        assert!(o.x == 0.0 && (o.y + 256.0 * 1.2).abs() < 1e-9);
        p.set_object_option(id, "sparse_infill_density", "30%".into()).unwrap();
        assert!(p.set_object_option(id, "nozzle_diameter", ConfigValue::Vector(vec!["0.4".into()])).is_err());
        assert!(p.set_object_option(id, "wall_loops", "x".into()).is_err());
        p.remove_plate(0).unwrap();
        assert_eq!(p.objects[0].instances[0].plate, 0);
        assert!(p.check_placement().is_empty());
        p.translate(id, [300.0, 0.0, 0.0]).unwrap();
        assert_eq!(p.check_placement()[0].kind, "outside_plate");
    }
}
