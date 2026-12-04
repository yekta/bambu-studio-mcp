//! Import and export: STL (ASCII/binary), OBJ, 3MF (plain and Bambu project),
//! project save/load, STL export.
//!
//! STEP: the official CLI of this version cannot read STEP files ("Input file
//! must have .stl, .obj, .amf, .gltf, .glb, .fbx extension"); only its GUI
//! can. [`import`] returns [`IoError::Unsupported`] for `.step`/`.stp`.

mod mesh_formats;
pub mod threemf;

pub use mesh_formats::{parse_stl, read_obj, read_obj_objects, read_stl, write_obj, write_stl};
pub use threemf::{ThreeMf, Write3mfOptions, read_3mf, write_3mf};

use crate::presets::PresetBundle;
use crate::project::{Id, ModelInstance, ModelObject, Project, VolumeRole};
use bambu_core::Mesh;
use bambu_core::glam::DMat4;
use std::path::{Path, PathBuf};

/// Import/export errors.
#[derive(Debug, thiserror::Error)]
pub enum IoError {
    /// File system error.
    #[error("{path}: {source}")]
    Io {
        /// Path.
        path: PathBuf,
        /// Error.
        source: std::io::Error,
    },
    /// Malformed file.
    #[error("{path}: {message}")]
    Format {
        /// Path.
        path: PathBuf,
        /// What's wrong.
        message: String,
    },
    /// Unsupported format.
    #[error("{0}")]
    Unsupported(String),
    /// Preset problem while loading/saving a project.
    #[error(transparent)]
    Preset(#[from] crate::presets::PresetError),
    /// Project problem.
    #[error(transparent)]
    Project(#[from] crate::project::ProjectError),
}

impl IoError {
    pub(crate) fn io(path: &Path, e: std::io::Error) -> Self {
        IoError::Io { path: path.to_path_buf(), source: e }
    }
    pub(crate) fn format(path: &Path, m: impl Into<String>) -> Self {
        IoError::Format { path: path.to_path_buf(), message: m.into() }
    }
}

/// The version of the installed official app (`CFBundleShortVersionString`),
/// e.g. `02.09.02.62`; used to stamp 3MF files.
pub fn engine_version() -> String {
    let plist = bambu_core::paths::bambu_studio_app().join("Contents/Info.plist");
    if let Ok(s) = std::fs::read_to_string(plist) {
        if let Some(i) = s.find("<key>CFBundleShortVersionString</key>") {
            if let Some(v) = s[i..].split("<string>").nth(1).and_then(|x| x.split("</string>").next()) {
                if !v.is_empty() {
                    return v.to_string();
                }
            }
        }
    }
    crate::options::registry().source_version.clone()
}

fn ext(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn object_from_mesh(name: &str, mesh: Mesh, source: &str) -> ModelObject {
    let mut p = Project::new();
    // Reuse the project's volume construction (mesh centring, source offset).
    let id = p.add_object(name, mesh, 0).expect("non-empty mesh");
    let mut o = p.remove_object(id).unwrap();
    for v in &mut o.volumes {
        v.source.input_file = source.to_string();
    }
    // Instance at the original position (identity → volume matrix keeps the offset).
    o.instances = vec![ModelInstance { id: 0, matrix: DMat4::IDENTITY, plate: 0, printable: true }];
    let shift = o.center_around_origin();
    o.instances[0].matrix = DMat4::from_translation(shift);
    o
}

/// Read a model file into objects (not yet in a project; ids are 0).
///
/// * STL / OBJ: one object per file (OBJ: one per `o` group), instance at the
///   file's coordinates.
/// * 3MF: its objects with volumes, per-object settings and instances
///   (plate-local transforms for Bambu projects).
pub fn import(path: &Path) -> Result<Vec<ModelObject>, IoError> {
    let stem = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "object".into());
    let src = stem.clone();
    match ext(path).as_str() {
        "stl" => {
            let m = read_stl(path)?;
            if m.indices.is_empty() {
                return Err(IoError::format(path, "no triangles"));
            }
            Ok(vec![object_from_mesh(&stem, m, &src)])
        }
        "obj" => {
            let objs = read_obj_objects(path)?;
            if objs.len() == 1 {
                return Ok(vec![object_from_mesh(&stem, objs.into_iter().next().unwrap().1, &src)]);
            }
            Ok(objs.into_iter().map(|(n, m)| object_from_mesh(&n, m, &src)).collect())
        }
        "3mf" => {
            let t = read_3mf(path)?;
            let mut objs = t.objects;
            plate_local(&mut objs, t.project_config.as_ref(), t.plates.len());
            Ok(objs)
        }
        "step" | "stp" => Err(IoError::Unsupported(
            "STEP import is not available headlessly: the official Bambu Studio CLI only reads STL/OBJ/AMF/3MF. Convert the STEP to STL or 3MF first (e.g. in Bambu Studio or your CAD app).".into(),
        )),
        e => Err(IoError::Unsupported(format!("unsupported file type '.{e}' (supported: .stl, .obj, .3mf)"))),
    }
}

/// Convert world (multi-plate) instance matrices of a Bambu 3MF into plate-local ones.
fn plate_local(objs: &mut [ModelObject], cfg: Option<&crate::config::Config>, nplates: usize) {
    if nplates <= 1 {
        return;
    }
    let bed = cfg.map(crate::project::BedShape::from_config).unwrap_or_default();
    for o in objs {
        for i in &mut o.instances {
            let origin = crate::project::plate_origin(i.plate, nplates, &bed);
            i.matrix = DMat4::from_translation(-origin) * i.matrix;
        }
    }
}

/// Import a file into a project like "Import STL/3MF" in Prepare: mesh files
/// are centred on `plate` and dropped to the bed (each next object is placed
/// to the right; call [`crate::arrange::arrange`] afterwards for a tidy
/// layout); 3MF objects keep their positions. Returns the new object ids.
pub fn import_into(project: &mut Project, path: &Path, plate: usize) -> Result<Vec<Id>, IoError> {
    if plate >= project.plates.len() {
        return Err(crate::project::ProjectError::PlateNotFound(plate).into());
    }
    let is_3mf = ext(path) == "3mf";
    let objs = import(path)?;
    let mut ids = vec![];
    for mut o in objs {
        if !is_3mf {
            for i in &mut o.instances {
                i.plate = plate;
            }
        } else {
            for i in &mut o.instances {
                i.plate = plate.max(i.plate.min(project.plates.len() - 1));
            }
        }
        let id = project.insert_object(o);
        if !is_3mf {
            project.center_on_plate(id)?;
            project.drop_to_bed(id)?;
        } else {
            project.drop_to_bed(id).ok();
        }
        ids.push(id);
    }
    Ok(ids)
}

/// Open a project file. Bambu project 3MFs restore plates, objects, per-object
/// settings, presets (selected by name, falling back to the system parent;
/// differing values kept as overrides) and filament colours. Plain 3MF, STL
/// and OBJ files open as a new project for the printer last used in the
/// official app (or A1 0.4) with the objects centred.
pub fn load_project(path: &Path, bundle: &PresetBundle) -> Result<Project, IoError> {
    let mut project = Project::new();
    project.name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if ext(path) == "3mf" {
        let t = read_3mf(path)?;
        if let Some(cfg) = &t.project_config {
            let warnings = crate::settings::apply_project_config(&mut project, bundle, cfg);
            for w in warnings {
                log::warn!("{}: {w}", path.display());
            }
        }
        if project.printer.is_empty() {
            set_default_printer(&mut project, bundle)?;
        }
        threemf::apply_plates(&mut project, &t);
        let mut objs = t.objects;
        plate_local(&mut objs, t.project_config.as_ref(), t.plates.len());
        for o in objs {
            project.insert_object(o);
        }
        project.metadata = t.metadata.into_iter().filter(|(k, _)| !matches!(k.as_str(), "Application" | "BambuStudio:3mfVersion")).collect();
        if let Some(title) = project.metadata.get("Title").filter(|t| !t.is_empty()) {
            project.name = title.clone();
        }
        if !t.has_plates {
            for o in project.objects.iter().map(|o| o.id).collect::<Vec<_>>() {
                project.drop_to_bed(o).ok();
            }
        }
    } else {
        set_default_printer(&mut project, bundle)?;
        import_into(&mut project, path, 0)?;
    }
    if project.filaments.is_empty() {
        let printer = project.printer.clone();
        project.set_printer(bundle, &printer)?;
    }
    Ok(project)
}

fn set_default_printer(project: &mut Project, bundle: &PresetBundle) -> Result<(), IoError> {
    let last = last_official_printer().filter(|n| bundle.get(crate::presets::PresetKind::Machine, n).is_some());
    let name = last
        .or_else(|| bundle.printer_for("Bambu Lab A1", 0.4).map(|p| p.name.clone()))
        .or_else(|| bundle.list(crate::presets::PresetKind::Machine).first().map(|p| p.name.clone()))
        .ok_or_else(|| IoError::Unsupported("no printer presets loaded".into()))?;
    project.set_printer(bundle, &name)?;
    Ok(())
}

/// The printer preset last selected in the official app (`BambuStudio.conf`).
pub fn last_official_printer() -> Option<String> {
    let s = std::fs::read_to_string(bambu_core::paths::bambu_studio_data().join("BambuStudio.conf")).ok()?;
    let json = s.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>().join("\n");
    let v: serde_json::Value = serde_json::from_str(&json).ok()?;
    v["presets"]["machine"].as_str().map(String::from)
}

/// Save a project as a Bambu project 3MF (objects, plates, per-object
/// settings, filament colours and the full `project_settings.config`), which
/// the official app opens as a project.
pub fn save_project(project: &Project, bundle: &PresetBundle, path: &Path) -> Result<(), IoError> {
    let version = engine_version();
    let pc = crate::settings::project_settings_json(project, bundle, &version)?;
    write_3mf(project, path, &Write3mfOptions { project_config: Some(pc), only_plate: None, app_version: version, extra_files: vec![] })
}

/// How to export STL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StlExport {
    /// All printable parts of all instances merged into one STL (plate-local
    /// coordinates; like "Export plate as STL" when a plate is given).
    Merged,
    /// One STL per object (first instance), written into the directory `path`.
    PerObject,
}

/// Export STL. `plate` limits the export to one plate. Returns the files written.
pub fn export_stl(project: &Project, path: &Path, mode: StlExport, plate: Option<usize>) -> Result<Vec<PathBuf>, IoError> {
    let mesh_of = |o: &ModelObject, m: &DMat4| -> Mesh {
        let mut out = Mesh::default();
        for v in o.volumes.iter().filter(|v| v.role == VolumeRole::Part) {
            let t = crate::project::transform_mesh(&v.mesh, &(*m * v.matrix));
            let off = out.positions.len() as u32;
            out.positions.extend(t.positions);
            out.indices.extend(t.indices.iter().map(|tr| tr.map(|i| i + off)));
        }
        out
    };
    match mode {
        StlExport::Merged => {
            let mut all = Mesh::default();
            for o in &project.objects {
                for i in o.instances.iter().filter(|i| plate.is_none_or(|p| p == i.plate)) {
                    let m = mesh_of(o, &i.matrix);
                    let off = all.positions.len() as u32;
                    all.positions.extend(m.positions);
                    all.indices.extend(m.indices.iter().map(|t| t.map(|x| x + off)));
                }
            }
            if all.indices.is_empty() {
                return Err(IoError::Unsupported("nothing to export".into()));
            }
            write_stl(path, &all)?;
            Ok(vec![path.to_path_buf()])
        }
        StlExport::PerObject => {
            std::fs::create_dir_all(path).map_err(|e| IoError::io(path, e))?;
            let mut out = vec![];
            let mut used = std::collections::HashSet::new();
            for o in &project.objects {
                let Some(i) = o.instances.iter().find(|i| plate.is_none_or(|p| p == i.plate)) else { continue };
                let base: String = o.name.trim_end_matches(".stl").trim_end_matches(".STL").chars().map(|c| if "/\\:".contains(c) { '_' } else { c }).collect();
                let mut name = format!("{base}.stl");
                let mut k = 2;
                while !used.insert(name.clone()) {
                    name = format!("{base}_{k}.stl");
                    k += 1;
                }
                let f = path.join(name);
                write_stl(&f, &mesh_of(o, &i.matrix))?;
                out.push(f);
            }
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::{LoadOptions, PresetBundle};

    fn bundle() -> Option<PresetBundle> {
        let dir = bambu_core::paths::bambu_studio_resources().join("profiles");
        dir.join("BBL.json").exists().then(|| {
            PresetBundle::load(&LoadOptions { profiles_dir: dir, vendors: vec!["BBL".into()], official_user_dirs: vec![], user_dir: None }).unwrap()
        })
    }

    #[test]
    fn project_roundtrip() {
        let Some(b) = bundle() else { return };
        let dir = std::env::temp_dir().join(format!("bambu-slicer-test-io-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Project::for_printer(&b, "Bambu Lab A1 mini 0.4 nozzle").unwrap();
        let a = p.add_object("a", crate::project::tests::cube([0.0; 3], [20.0, 10.0, 5.0]), 0).unwrap();
        p.set_object_option(a, "sparse_infill_density", "35%".into()).unwrap();
        p.add_volume(a, "mod", crate::project::tests::cube([0.0; 3], [5.0; 3]), VolumeRole::Modifier, DMat4::IDENTITY).unwrap();
        let pl = p.add_plate();
        let c = p.add_object("b", crate::project::tests::cube([0.0; 3], [10.0; 3]), pl).unwrap();
        p.rotate(c, [0.0, 0.0, 30.0]).unwrap();
        p.add_filament(&b, "Bambu PETG HF @BBL A1M", Some("#FF0000")).unwrap();
        p.assign_filament(c, 2).unwrap();
        p.process_overrides.set("wall_loops", "4");
        p.plates[1].bed_type = Some("Cool Plate".into());
        p.add_layer_range(a, 1.0, 3.0, [("layer_height".to_string(), crate::ConfigValue::from("0.1"))].into_iter().collect()).unwrap();
        let f = dir.join("p.3mf");
        save_project(&p, &b, &f).unwrap();
        let q = load_project(&f, &b).unwrap();
        assert_eq!(q.printer, p.printer);
        assert_eq!(q.process, p.process);
        assert_eq!(q.process_overrides.str("wall_loops"), Some("4"));
        assert_eq!(q.filaments.len(), 2);
        assert_eq!(q.filaments[1].colour, "#FF0000");
        assert_eq!(q.plates.len(), 2);
        assert_eq!(q.plates[1].bed_type.as_deref(), Some("Cool Plate"));
        assert_eq!(q.objects.len(), 2);
        let qa = &q.objects[0];
        assert_eq!(qa.config.str("sparse_infill_density"), Some("35%"));
        assert_eq!(qa.volumes.len(), 2);
        assert_eq!(qa.volumes[1].role, VolumeRole::Modifier);
        assert_eq!(qa.layer_ranges.len(), 1);
        assert_eq!(qa.layer_ranges[0].config.str("layer_height"), Some("0.1"));
        assert_eq!(q.objects[1].filament, 2);
        assert_eq!(q.objects[1].instances[0].plate, 1);
        for (o1, o2) in p.objects.iter().zip(&q.objects) {
            let (b1, b2) = (o1.instance_bbox(&o1.instances[0].matrix), o2.instance_bbox(&o2.instances[0].matrix));
            for k in 0..3 {
                assert!((b1.min[k] - b2.min[k]).abs() < 1e-3 && (b1.max[k] - b2.max[k]).abs() < 1e-3, "{b1:?} vs {b2:?}");
            }
        }
        // STL export
        let files = export_stl(&q, &dir.join("stls"), StlExport::PerObject, None).unwrap();
        assert_eq!(files.len(), 2);
        export_stl(&q, &dir.join("all.stl"), StlExport::Merged, Some(0)).unwrap();
        let m = read_stl(&dir.join("all.stl")).unwrap();
        assert!((m.volume() - 1000.0).abs() < 0.1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn read_official_3mf() {
        // A project 3MF written by the official CLI (calibration file shipped with the app).
        let f = bambu_core::paths::bambu_studio_resources().join("calib/pressure_advance/pa_pattern.3mf");
        if !f.exists() {
            return;
        }
        let t = read_3mf(&f).unwrap();
        assert!(!t.objects.is_empty());
        assert!(t.objects.iter().all(|o| o.volumes.iter().all(|v| !v.mesh.indices.is_empty())));
    }
}
