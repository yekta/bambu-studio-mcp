//! 3MF reading (plain 3MF and Bambu project 3MF) and writing (Bambu project
//! layout, readable by the official app and CLI).

use super::IoError;
use crate::config::{Config, ConfigValue};
use crate::project::{
    LayerRange, ModelInstance, ModelObject, ModelVolume, Plate, Project, TextInfo, VolumeRole, VolumeSource,
    volume_from_parts,
};
use bambu_core::Mesh;
use bambu_core::glam::{DMat4, DVec3, DVec4};
use quick_xml::events::{BytesStart, Event};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

/// Everything read from a 3MF.
#[derive(Clone, Debug, Default)]
pub struct ThreeMf {
    /// Objects (ids are 0; insert them with `Project::insert_object`).
    /// Instance matrices are plate-local when plates were read, world otherwise.
    pub objects: Vec<ModelObject>,
    /// Plates (Bambu projects); empty for plain 3MF.
    pub plates: Vec<Plate>,
    /// `Metadata/project_settings.config` (Bambu projects).
    pub project_config: Option<Config>,
    /// `<metadata>` of the root model.
    pub metadata: BTreeMap<String, String>,
    /// Written by Bambu Studio (Application = `BambuStudio-…`).
    pub is_bambu: bool,
    /// Plate index of each instance was assigned from `model_settings.config`.
    pub has_plates: bool,
    /// G-code files contained (`Metadata/plate_N.gcode`), by plate index.
    pub gcode_plates: Vec<usize>,
}

#[allow(deprecated)]
fn attr_value(a: &quick_xml::events::attributes::Attribute) -> String {
    a.unescape_value().map(|v| v.into_owned()).unwrap_or_default()
}

fn attr(e: &BytesStart, name: &str) -> Option<String> {
    for a in e.attributes().flatten() {
        let k: &str = a.key.as_ref();
        let local = match k.find(':') {
            Some(p) if !name.contains(':') => &k[p + 1..],
            _ => k,
        };
        if local == name || k == name {
            return Some(attr_value(&a));
        }
    }
    None
}

fn local_name(e: &BytesStart) -> String {
    let n = e.name();
    let n: &str = n.as_ref();
    n.rsplit(':').next().unwrap_or("").to_string()
}

/// Parse a 3MF transform "m00 m01 m02 m10 m11 m12 m20 m21 m22 m30 m31 m32".
pub fn parse_3mf_transform(s: &str) -> Option<DMat4> {
    let v: Vec<f64> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if v.len() != 12 {
        return None;
    }
    Some(DMat4::from_cols(
        DVec4::new(v[0], v[1], v[2], 0.0),
        DVec4::new(v[3], v[4], v[5], 0.0),
        DVec4::new(v[6], v[7], v[8], 0.0),
        DVec4::new(v[9], v[10], v[11], 1.0),
    ))
}

/// Format a matrix as a 3MF transform attribute.
pub fn format_3mf_transform(m: &DMat4) -> String {
    let c = m.to_cols_array();
    let idx = [0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14];
    idx.iter().map(|&i| fmt_num(c[i])).collect::<Vec<_>>().join(" ")
}

/// Parse the row-major 4x4 `matrix` metadata of model_settings.config.
fn parse_row_major(s: &str) -> Option<DMat4> {
    let v: Vec<f64> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if v.len() != 16 {
        return None;
    }
    Some(DMat4::from_cols_array(&v.try_into().ok()?).transpose())
}

fn format_row_major(m: &DMat4) -> String {
    m.transpose().to_cols_array().iter().map(|v| fmt_num(*v)).collect::<Vec<_>>().join(" ")
}

fn fmt_num(v: f64) -> String {
    let v = if v.abs() < 1e-12 { 0.0 } else { v };
    let s = format!("{v}");
    s
}

fn fmt_f32(v: f32) -> String {
    let v = if v == 0.0 { 0.0 } else { v };
    format!("{v}")
}

struct RawObject {
    id: String,
    name: Option<String>,
    mesh: Option<Mesh>,
    /// (path or "", object id, transform)
    components: Vec<(String, String, DMat4)>,
}

/// Parse one `.model` XML document. Returns objects, build items and metadata.
fn parse_model(xml: &[u8], unit_scale: &mut f64) -> Result<(Vec<RawObject>, Vec<(String, DMat4, bool)>, BTreeMap<String, String>), String> {
    let mut r = quick_xml::Reader::from_reader(xml);
    r.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut objects = vec![];
    let mut items = vec![];
    let mut meta = BTreeMap::new();
    let mut cur: Option<RawObject> = None;
    let mut mesh: Option<Mesh> = None;
    let mut meta_name: Option<String> = None;
    let mut meta_text = String::new();
    loop {
        let ev = r.read_event_into(&mut buf).map_err(|e| e.to_string())?;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let empty = matches!(ev, Event::Empty(_));
                match local_name(e).as_str() {
                    "model" => {
                        *unit_scale = match attr(e, "unit").as_deref() {
                            Some("micron") => 0.001,
                            Some("centimeter") => 10.0,
                            Some("inch") => 25.4,
                            Some("foot") => 304.8,
                            Some("meter") => 1000.0,
                            _ => 1.0,
                        };
                    }
                    "object" => {
                        cur = Some(RawObject { id: attr(e, "id").unwrap_or_default(), name: attr(e, "name"), mesh: None, components: vec![] });
                    }
                    "mesh" => mesh = Some(Mesh::default()),
                    "vertex" => {
                        if let Some(m) = mesh.as_mut() {
                            let g = |n| attr(e, n).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
                            m.positions.push([g("x"), g("y"), g("z")]);
                        }
                    }
                    "triangle" => {
                        if let Some(m) = mesh.as_mut() {
                            let g = |n| attr(e, n).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                            m.indices.push([g("v1"), g("v2"), g("v3")]);
                        }
                    }
                    "component" => {
                        if let Some(o) = cur.as_mut() {
                            let t = attr(e, "transform").and_then(|t| parse_3mf_transform(&t)).unwrap_or(DMat4::IDENTITY);
                            o.components.push((attr(e, "p:path").or_else(|| attr(e, "path")).unwrap_or_default(), attr(e, "objectid").unwrap_or_default(), t));
                        }
                    }
                    "item" => {
                        let t = attr(e, "transform").and_then(|t| parse_3mf_transform(&t)).unwrap_or(DMat4::IDENTITY);
                        let printable = attr(e, "printable").map(|p| p != "0").unwrap_or(true);
                        items.push((attr(e, "objectid").unwrap_or_default(), t, printable));
                    }
                    "metadata" if cur.is_none() && !empty => {
                        meta_name = attr(e, "name");
                        meta_text.clear();
                    }
                    _ => {}
                }
            }
            Event::Text(t) => {
                if meta_name.is_some() {
                    meta_text.push_str(&t);
                }
            }
            Event::GeneralRef(rf) => {
                if meta_name.is_some() {
                    let n = rf.to_string();
                    meta_text.push_str(match n.as_str() {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        _ => "",
                    });
                    if let Ok(Some(c)) = rf.resolve_char_ref() {
                        meta_text.push(c);
                    }
                }
            }
            Event::End(e) => {
                let n = e.name();
                let n: &str = n.as_ref();
                let n = n.rsplit(':').next().unwrap_or("").to_string();
                match n.as_str() {
                    "mesh" => {
                        if let (Some(o), Some(m)) = (cur.as_mut(), mesh.take()) {
                            o.mesh = Some(m);
                        }
                    }
                    "object" => {
                        if let Some(o) = cur.take() {
                            objects.push(o);
                        }
                    }
                    "metadata" => {
                        if let Some(k) = meta_name.take() {
                            meta.insert(k, meta_text.clone());
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok((objects, items, meta))
}

#[derive(Default, Debug)]
struct SettingsPart {
    id: String,
    subtype: String,
    meta: Vec<(String, String)>,
    text: Option<TextInfo>,
}
#[derive(Default, Debug)]
struct SettingsObject {
    id: String,
    meta: Vec<(String, String)>,
    parts: Vec<SettingsPart>,
}
#[derive(Default, Debug)]
struct SettingsPlate {
    meta: Vec<(String, String)>,
    instances: Vec<(String, usize)>,
}

fn parse_model_settings(xml: &[u8]) -> Result<(Vec<SettingsObject>, Vec<SettingsPlate>), String> {
    let mut r = quick_xml::Reader::from_reader(xml);
    r.config_mut().trim_text(true);
    let mut buf = vec![];
    let mut objs = vec![];
    let mut plates = vec![];
    let mut cur_obj: Option<SettingsObject> = None;
    let mut cur_part: Option<SettingsPart> = None;
    let mut cur_plate: Option<SettingsPlate> = None;
    let mut inst: Option<(String, usize)> = None;
    loop {
        let ev = r.read_event_into(&mut buf).map_err(|e| e.to_string())?;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let empty = matches!(ev, Event::Empty(_));
                match local_name(e).as_str() {
                    "object" => {
                        let o = SettingsObject { id: attr(e, "id").unwrap_or_default(), ..Default::default() };
                        if empty {
                            objs.push(o);
                        } else {
                            cur_obj = Some(o);
                        }
                    }
                    "part" | "volume" => {
                        let p = SettingsPart { id: attr(e, "id").unwrap_or_default(), subtype: attr(e, "subtype").unwrap_or_default(), ..Default::default() };
                        if empty {
                            if let Some(o) = cur_obj.as_mut() {
                                o.parts.push(p);
                            }
                        } else {
                            cur_part = Some(p);
                        }
                    }
                    "plate" => cur_plate = Some(SettingsPlate::default()),
                    "model_instance" => inst = Some((String::new(), 0)),
                    "text_info" => {
                        if let Some(p) = cur_part.as_mut() {
                            let mut t = TextInfo::default();
                            for a in e.attributes().flatten() {
                                let k: &str = a.key.as_ref();
                                let k = k.to_string();
                                let v = attr_value(&a);
                                let f = v.parse::<f64>().unwrap_or(0.0);
                                match k.as_str() {
                                    "text" => t.text = v,
                                    "font_name" => t.font_name = v,
                                    "font_size" => t.font_size = f,
                                    "thickness" => t.thickness = f,
                                    "embeded_depth" => t.embeded_depth = f,
                                    "rotate_angle" => t.rotate_angle = f,
                                    "text_gap" => t.text_gap = f,
                                    "bold" => t.bold = v == "1" || v == "true",
                                    "italic" => t.italic = v == "1" || v == "true",
                                    _ => {
                                        t.extra.insert(k, v);
                                    }
                                }
                            }
                            p.text = Some(t);
                        }
                    }
                    "metadata" => {
                        let k = attr(e, "key");
                        let v = attr(e, "value").unwrap_or_default();
                        if let Some(k) = k {
                            if let Some(i) = inst.as_mut() {
                                match k.as_str() {
                                    "object_id" => i.0 = v,
                                    "instance_id" => i.1 = v.parse().unwrap_or(0),
                                    _ => {}
                                }
                            } else if let Some(p) = cur_part.as_mut() {
                                p.meta.push((k, v));
                            } else if let Some(p) = cur_plate.as_mut() {
                                p.meta.push((k, v));
                            } else if let Some(o) = cur_obj.as_mut() {
                                o.meta.push((k, v));
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::End(e) => {
                let n = e.name();
                let n: &str = n.as_ref();
                match n {
                    "part" | "volume" => {
                        if let (Some(o), Some(p)) = (cur_obj.as_mut(), cur_part.take()) {
                            o.parts.push(p);
                        }
                    }
                    "object" => {
                        if let Some(o) = cur_obj.take() {
                            objs.push(o);
                        }
                    }
                    "model_instance" => {
                        if let (Some(p), Some(i)) = (cur_plate.as_mut(), inst.take()) {
                            p.instances.push(i);
                        }
                    }
                    "plate" => {
                        if let Some(p) = cur_plate.take() {
                            plates.push(p);
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok((objs, plates))
}

fn parse_layer_ranges(xml: &[u8]) -> HashMap<String, Vec<LayerRange>> {
    let mut out: HashMap<String, Vec<LayerRange>> = HashMap::new();
    let mut r = quick_xml::Reader::from_reader(xml);
    r.config_mut().trim_text(true);
    let mut buf = vec![];
    let mut obj = String::new();
    let mut range: Option<LayerRange> = None;
    let mut opt: Option<(String, String)> = None;
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => match local_name(e).as_str() {
                "object" => obj = attr(e, "id").unwrap_or_default(),
                "range" => {
                    range = Some(LayerRange {
                        min_z: attr(e, "min_z").and_then(|v| v.parse().ok()).unwrap_or(0.0),
                        max_z: attr(e, "max_z").and_then(|v| v.parse().ok()).unwrap_or(0.0),
                        config: Config::new(),
                    })
                }
                "option" if matches!(ev, Event::Start(_)) => opt = Some((attr(e, "opt_key").unwrap_or_default(), String::new())),
                _ => {}
            },
            Event::Text(t) => {
                if let Some(o) = opt.as_mut() {
                    o.1.push_str(&xml_unescape(&t));
                }
            }
            Event::GeneralRef(rf) => {
                if let Some(o) = opt.as_mut() {
                    let n = rf.to_string();
                    o.1.push_str(&xml_unescape(&format!("&{n};")));
                }
            }
            Event::End(e) => match AsRef::<str>::as_ref(&e.name()) {
                "option" => {
                    if let (Some((k, v)), Some(rg)) = (opt.take(), range.as_mut()) {
                        let val = ini_to_value(&k, &v);
                        rg.config.set(k, val);
                    }
                }
                "range" => {
                    if let Some(rg) = range.take() {
                        out.entry(obj.clone()).or_default().push(rg);
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            '\n' => o.push_str("&#10;"),
            '\r' => o.push_str("&#13;"),
            c => o.push(c),
        }
    }
    o
}

/// Convert a model_settings metadata value (INI form) into a config value,
/// using the option type (vectors are comma/semicolon separated).
fn ini_to_value(key: &str, v: &str) -> ConfigValue {
    match crate::options::registry().get(key) {
        Some(d) if d.ty.is_vector() => {
            let sep = if matches!(d.ty, crate::options::OptionType::Strings) { ';' } else { ',' };
            ConfigValue::Vector(v.split(sep).map(|s| s.trim_matches('"').to_string()).collect())
        }
        _ => ConfigValue::Scalar(v.to_string()),
    }
}

fn read_zip_entry<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, name: &str) -> Option<Vec<u8>> {
    let idx = (0..zip.len()).find(|&i| zip.by_index(i).map(|f| f.name().trim_start_matches('/').eq_ignore_ascii_case(name.trim_start_matches('/'))).unwrap_or(false))?;
    let mut f = zip.by_index(idx).ok()?;
    let mut v = Vec::with_capacity(f.size() as usize);
    f.read_to_end(&mut v).ok()?;
    Some(v)
}

/// Read a 3MF file.
pub fn read_3mf(path: &Path) -> Result<ThreeMf, IoError> {
    let f = std::fs::File::open(path).map_err(|e| IoError::io(path, e))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| IoError::format(path, e.to_string()))?;
    let fmt = |m: String| IoError::format(path, m);
    let root_name = {
        let rels = read_zip_entry(&mut zip, "_rels/.rels").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        rels.split("Target=\"")
            .skip(1)
            .filter_map(|s| s.split('"').next())
            .find(|t| t.ends_with(".model"))
            .map(|s| s.trim_start_matches('/').to_string())
            .unwrap_or_else(|| "3D/3dmodel.model".into())
    };
    let root = read_zip_entry(&mut zip, &root_name).ok_or_else(|| fmt(format!("{root_name} missing")))?;
    let mut scale = 1.0;
    let (root_objs, items, metadata) = parse_model(&root, &mut scale).map_err(fmt)?;
    let mut out = ThreeMf { metadata, ..Default::default() };
    out.is_bambu = out.metadata.get("Application").is_some_and(|a| a.starts_with("BambuStudio-"));
    // Objects by (path, id).
    let mut objects: HashMap<(String, String), RawObject> = HashMap::new();
    let mut needed_paths: Vec<String> = vec![];
    for o in root_objs {
        for c in &o.components {
            if !c.0.is_empty() && !needed_paths.contains(&c.0) {
                needed_paths.push(c.0.clone());
            }
        }
        objects.insert((String::new(), o.id.clone()), o);
    }
    let mut sub_scale = scale;
    for p in needed_paths {
        if let Some(bytes) = read_zip_entry(&mut zip, &p) {
            let (objs, _, _) = parse_model(&bytes, &mut sub_scale).map_err(fmt)?;
            for o in objs {
                objects.insert((p.clone(), o.id.clone()), o);
            }
        }
    }
    let settings = read_zip_entry(&mut zip, "Metadata/model_settings.config").map(|b| parse_model_settings(&b)).transpose().map_err(fmt)?;
    let (s_objs, s_plates) = settings.unwrap_or_default();
    let ranges = read_zip_entry(&mut zip, "Metadata/layer_config_ranges.xml").map(|b| parse_layer_ranges(&b)).unwrap_or_default();
    if let Some(pc) = read_zip_entry(&mut zip, "Metadata/project_settings.config") {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&pc) {
            out.project_config = Some(Config::from_json_value(&v));
        }
    }
    for i in 0..zip.len() {
        if let Ok(f) = zip.by_index(i) {
            let n = f.name().to_string();
            if let Some(num) = n.strip_prefix("Metadata/plate_").and_then(|s| s.strip_suffix(".gcode")) {
                if let Ok(k) = num.parse::<usize>() {
                    out.gcode_plates.push(k.saturating_sub(1));
                }
            }
        }
    }
    out.gcode_plates.sort();

    // Build objects in build-item order (first appearance).
    let mut order: Vec<String> = vec![];
    for (oid, _, _) in &items {
        if !order.contains(oid) {
            order.push(oid.clone());
        }
    }
    let s_by_id: HashMap<&str, &SettingsObject> = s_objs.iter().map(|o| (o.id.as_str(), o)).collect();
    let scale_m = DMat4::from_scale(DVec3::splat(scale));
    let mut by_res_id: HashMap<String, usize> = HashMap::new();
    for oid in &order {
        let Some(raw) = objects.get(&(String::new(), oid.clone())) else { continue };
        let so = s_by_id.get(oid.as_str());
        let mut volumes = vec![];
        // Leaf meshes: either the object itself or its components (one level, Bambu/Prusa style;
        // nested components are flattened).
        let mut leaves: Vec<(String, DMat4, &RawObject)> = vec![];
        fn collect<'a>(objects: &'a HashMap<(String, String), RawObject>, o: &'a RawObject, path: &str, t: DMat4, out: &mut Vec<(String, DMat4, &'a RawObject)>, depth: usize) {
            if o.mesh.is_some() {
                out.push((o.id.clone(), t, o));
            }
            if depth > 8 {
                return;
            }
            for (p, id, ct) in &o.components {
                let p2 = if p.is_empty() { path.to_string() } else { p.trim_start_matches('/').to_string() };
                let key = (if p.is_empty() { path.to_string() } else { format!("/{p2}") }, id.clone());
                let found = objects.get(&key).or_else(|| objects.get(&(p.clone(), id.clone()))).or_else(|| objects.get(&(String::new(), id.clone())));
                if let Some(c) = found {
                    collect(objects, c, &key.0, t * *ct, out, depth + 1);
                }
            }
        }
        collect(&objects, raw, "", DMat4::IDENTITY, &mut leaves, 0);
        for (k, (leaf_id, comp_t, leaf)) in leaves.iter().enumerate() {
            let sp = so.and_then(|so| so.parts.iter().find(|p| p.id == *leaf_id).or(so.parts.get(k)));
            let meta = |key: &str| sp.and_then(|p| p.meta.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()));
            let comp_t = scale_m * *comp_t;
            let matrix = meta("matrix").and_then(|m| parse_row_major(&m)).filter(|_| out.is_bambu).unwrap_or(comp_t);
            let mut mesh = leaf.mesh.clone().unwrap_or_default();
            // Vertices are stored in component space; express them in volume space.
            let fix = matrix.inverse() * comp_t;
            if !fix.abs_diff_eq(DMat4::IDENTITY, 1e-9) {
                mesh = crate::project::transform_mesh(&mesh, &fix);
            }
            let name = meta("name").or_else(|| leaf.name.clone()).or_else(|| raw.name.clone()).unwrap_or_else(|| format!("part {}", k + 1));
            let role = sp.map(|p| VolumeRole::from_3mf(&p.subtype)).unwrap_or_default();
            let mut v: ModelVolume = volume_from_parts(0, &name, Arc::new(mesh), role, matrix);
            let mut cfg = Config::new();
            if let Some(sp) = sp {
                for (k, val) in &sp.meta {
                    match k.as_str() {
                        "name" | "matrix" | "source_object_id" | "source_volume_id" | "source_offset_x" | "source_offset_y" | "source_offset_z" | "source_file" | "mesh_shared" => {}
                        "extruder" => v.filament = val.parse::<u32>().ok().filter(|e| *e > 0),
                        _ => cfg.set(k.clone(), ini_to_value(k, val)),
                    }
                }
                v.text = sp.text.clone();
                v.source = VolumeSource {
                    input_file: meta("source_file").unwrap_or_default(),
                    object_idx: meta("source_object_id").and_then(|s| s.parse().ok()).unwrap_or(0),
                    volume_idx: meta("source_volume_id").and_then(|s| s.parse().ok()).unwrap_or(0),
                    mesh_offset: [
                        meta("source_offset_x").and_then(|s| s.parse().ok()).unwrap_or(0.0),
                        meta("source_offset_y").and_then(|s| s.parse().ok()).unwrap_or(0.0),
                        meta("source_offset_z").and_then(|s| s.parse().ok()).unwrap_or(0.0),
                    ],
                };
            }
            v.config = cfg;
            volumes.push(v);
        }
        if volumes.is_empty() {
            continue;
        }
        let mut ocfg = Config::new();
        let mut name = raw.name.clone().unwrap_or_else(|| format!("Object {}", out.objects.len() + 1));
        let mut filament = 1;
        let mut module_name = None;
        if let Some(so) = so {
            for (k, v) in &so.meta {
                match k.as_str() {
                    "name" => name = v.clone(),
                    "module" => module_name = Some(v.clone()),
                    "extruder" => filament = v.parse::<u32>().ok().filter(|e| *e > 0).unwrap_or(1),
                    "face_count" => {}
                    _ => ocfg.set(k.clone(), ini_to_value(k, v)),
                }
            }
        }
        let instances = items
            .iter()
            .filter(|(id, _, _)| id == oid)
            .map(|(_, t, printable)| ModelInstance { id: 0, matrix: *t, plate: 0, printable: *printable })
            .collect();
        by_res_id.insert(oid.clone(), out.objects.len());
        out.objects.push(ModelObject {
            id: 0,
            name,
            volumes,
            instances,
            config: ocfg,
            filament,
            layer_ranges: ranges.get(oid).cloned().unwrap_or_default(),
            module_name,
        });
    }
    // Plates.
    if !s_plates.is_empty() {
        out.has_plates = true;
        let mut plates: Vec<(usize, Plate, &SettingsPlate)> = vec![];
        for sp in &s_plates {
            let mut p = Plate::default();
            let mut idx = plates.len();
            for (k, v) in &sp.meta {
                match k.as_str() {
                    "plater_id" => idx = v.parse::<usize>().unwrap_or(1).saturating_sub(1),
                    "plater_name" => p.name = v.clone(),
                    "locked" => p.locked = v == "true" || v == "1",
                    "bed_type" if v != "Default Plate" && !v.is_empty() => p.bed_type = Some(v.clone()),
                    "print_sequence" if v != "by default" && !v.is_empty() => p.print_sequence = Some(v.clone()),
                    "spiral_mode" => p.spiral_mode = Some(v == "1" || v == "true"),
                    "first_layer_print_sequence" => p.first_layer_print_sequence = Some(v.split_whitespace().filter_map(|x| x.parse().ok()).collect()),
                    "filament_map_mode" => p.filament_map_mode = Some(v.clone()),
                    "filament_maps" => p.filament_maps = Some(v.split_whitespace().filter_map(|x| x.parse().ok()).collect()),
                    _ => {}
                }
            }
            plates.push((idx, p, sp));
        }
        plates.sort_by_key(|p| p.0);
        for (pi, (_, p, sp)) in plates.iter().enumerate() {
            out.plates.push(p.clone());
            for (oid, ii) in &sp.instances {
                if let Some(&oi) = by_res_id.get(oid) {
                    if let Some(inst) = out.objects[oi].instances.get_mut(*ii) {
                        inst.plate = pi;
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Options for writing a 3MF.
#[derive(Clone, Debug, Default)]
pub struct Write3mfOptions {
    /// Full project config to store as `Metadata/project_settings.config`
    /// (None: omit, i.e. a plain geometry 3MF with Bambu metadata).
    pub project_config: Option<serde_json::Value>,
    /// Only write this plate's instances (others are omitted).
    pub only_plate: Option<usize>,
    /// Application version to stamp (`BambuStudio-<version>`); the official
    /// app/CLI only reads plates and per-object settings from files stamped so.
    pub app_version: String,
    /// Extra files to add (zip path → bytes), e.g. thumbnails.
    pub extra_files: Vec<(String, Vec<u8>)>,
}

/// Write a project as a Bambu project 3MF (instances are written in world
/// coordinates using the plate layout of the app).
pub fn write_3mf(project: &Project, path: &Path, opts: &Write3mfOptions) -> Result<(), IoError> {
    let file = std::fs::File::create(path).map_err(|e| IoError::io(path, e))?;
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let deflate = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let zerr = |e: zip::result::ZipError| IoError::format(path, e.to_string());
    let ioerr = |e: std::io::Error| IoError::io(path, e);
    let put = |zip: &mut zip::ZipWriter<_>, name: &str, data: &[u8]| -> Result<(), IoError> {
        zip.start_file(name, deflate).map_err(zerr)?;
        zip.write_all(data).map_err(ioerr)
    };
    put(
        &mut zip,
        "[Content_Types].xml",
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
 <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
 <Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/>
 <Default Extension="png" ContentType="image/png"/>
 <Default Extension="gcode" ContentType="text/x.gcode"/>
</Types>"#,
    )?;
    put(
        &mut zip,
        "_rels/.rels",
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
 <Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>
</Relationships>"#,
    )?;
    let ns = r#"xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:BambuStudio="http://schemas.bambulab.com/package/2021" xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06" requiredextensions="p""#;
    let include = |inst: &ModelInstance| opts.only_plate.is_none_or(|p| p == inst.plate);
    let objects: Vec<&ModelObject> = project.objects.iter().filter(|o| o.instances.iter().any(include)).collect();
    // Assign resource ids: per object, its volumes first, then the top object.
    let mut next = 1u32;
    let mut ids: Vec<(u32, Vec<u32>)> = vec![];
    for o in &objects {
        let vids: Vec<u32> = o.volumes.iter().map(|_| {
            next += 1;
            next - 1
        }).collect();
        ids.push((next, vids));
        next += 1;
    }
    let date = chrono::Local::now().format("%Y-%m-%d").to_string();
    let mut root = String::new();
    root += "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
    root += &format!("<model unit=\"millimeter\" xml:lang=\"en-US\" {ns}>\n");
    let mut meta = project.metadata.clone();
    meta.insert("Application".into(), format!("BambuStudio-{}", opts.app_version));
    meta.insert("BambuStudio:3mfVersion".into(), "1".into());
    meta.entry("CreationDate".into()).or_insert(date.clone());
    meta.insert("ModificationDate".into(), date);
    meta.entry("Title".into()).or_insert(project.name.clone());
    for k in ["Copyright", "Description", "Designer", "DesignerCover", "DesignerUserId", "License", "Origin", "ProfileCover", "ProfileDescription", "ProfileTitle"] {
        meta.entry(k.into()).or_default();
    }
    for (k, v) in &meta {
        root += &format!(" <metadata name=\"{}\">{}</metadata>\n", xml_escape(k), xml_escape(v));
    }
    root += " <resources>\n";
    let mut rels = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n");
    for (k, o) in objects.iter().enumerate() {
        let (top, vids) = &ids[k];
        let file = format!("3D/Objects/object_{}.model", k + 1);
        rels += &format!(" <Relationship Target=\"/{file}\" Id=\"rel-{}\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/>\n", k + 1);
        // Sub-model with the meshes.
        let mut sub = String::with_capacity(o.volumes.iter().map(|v| v.mesh.positions.len() * 64 + v.mesh.indices.len() * 48).sum::<usize>() + 1024);
        sub += "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
        sub += &format!("<model unit=\"millimeter\" xml:lang=\"en-US\" {ns}>\n <metadata name=\"BambuStudio:3mfVersion\">1</metadata>\n <resources>\n");
        for (v, vid) in o.volumes.iter().zip(vids) {
            sub += &format!("  <object id=\"{vid}\" p:UUID=\"{}\" type=\"model\">\n   <mesh>\n    <vertices>\n", uuid::Uuid::new_v4());
            for p in &v.mesh.positions {
                sub += &format!("     <vertex x=\"{}\" y=\"{}\" z=\"{}\"/>\n", fmt_f32(p[0]), fmt_f32(p[1]), fmt_f32(p[2]));
            }
            sub += "    </vertices>\n    <triangles>\n";
            for t in &v.mesh.indices {
                sub += &format!("     <triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>\n", t[0], t[1], t[2]);
            }
            sub += "    </triangles>\n   </mesh>\n  </object>\n";
        }
        sub += " </resources>\n <build/>\n</model>\n";
        put(&mut zip, &file, sub.as_bytes())?;
        root += &format!("  <object id=\"{top}\" p:UUID=\"{}\" type=\"model\">\n   <components>\n", uuid::Uuid::new_v4());
        for (v, vid) in o.volumes.iter().zip(vids) {
            root += &format!(
                "    <component p:path=\"/{file}\" objectid=\"{vid}\" p:UUID=\"{}\" transform=\"{}\"/>\n",
                uuid::Uuid::new_v4(),
                format_3mf_transform(&v.matrix)
            );
        }
        root += "   </components>\n  </object>\n";
    }
    rels += "</Relationships>\n";
    root += " </resources>\n";
    root += &format!(" <build p:UUID=\"{}\">\n", uuid::Uuid::new_v4());
    for (k, o) in objects.iter().enumerate() {
        for inst in o.instances.iter().filter(|i| include(i)) {
            let world = DMat4::from_translation(project.plate_origin(inst.plate)) * inst.matrix;
            root += &format!(
                "  <item objectid=\"{}\" p:UUID=\"{}\" transform=\"{}\" printable=\"{}\"/>\n",
                ids[k].0,
                uuid::Uuid::new_v4(),
                format_3mf_transform(&world),
                if inst.printable { 1 } else { 0 }
            );
        }
    }
    root += " </build>\n</model>\n";
    put(&mut zip, "3D/3dmodel.model", root.as_bytes())?;
    put(&mut zip, "3D/_rels/3dmodel.model.rels", rels.as_bytes())?;

    // model_settings.config
    let mut ms = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config>\n");
    let reg = crate::options::registry();
    let ini = |k: &str, v: &ConfigValue| -> String {
        let strings = reg.get(k).map(|d| matches!(d.ty, crate::options::OptionType::Strings)).unwrap_or(false);
        xml_escape(&v.to_ini_string(strings))
    };
    for (k, o) in objects.iter().enumerate() {
        let (top, vids) = &ids[k];
        ms += &format!("  <object id=\"{top}\">\n");
        ms += &format!("    <metadata key=\"name\" value=\"{}\"/>\n", xml_escape(&o.name));
        if let Some(m) = &o.module_name {
            ms += &format!("    <metadata key=\"module\" value=\"{}\"/>\n", xml_escape(m));
        }
        let mut ocfg = o.config.clone();
        ocfg.set("extruder", o.filament.to_string());
        for (key, v) in ocfg.iter() {
            ms += &format!("    <metadata key=\"{}\" value=\"{}\"/>\n", xml_escape(key), ini(key, v));
        }
        ms += &format!("    <metadata face_count=\"{}\"/>\n", o.volumes.iter().map(|v| v.mesh.indices.len()).sum::<usize>());
        for (v, vid) in o.volumes.iter().zip(vids) {
            ms += &format!("    <part id=\"{vid}\" subtype=\"{}\">\n", v.role.as_3mf());
            ms += &format!("      <metadata key=\"name\" value=\"{}\"/>\n", xml_escape(&v.name));
            ms += &format!("      <metadata key=\"matrix\" value=\"{}\"/>\n", format_row_major(&v.matrix));
            if !v.source.input_file.is_empty() {
                ms += &format!("      <metadata key=\"source_file\" value=\"{}\"/>\n", xml_escape(&v.source.input_file));
                ms += &format!("      <metadata key=\"source_object_id\" value=\"{}\"/>\n", v.source.object_idx);
                ms += &format!("      <metadata key=\"source_volume_id\" value=\"{}\"/>\n", v.source.volume_idx);
                for (a, n) in ["x", "y", "z"].iter().enumerate() {
                    ms += &format!("      <metadata key=\"source_offset_{n}\" value=\"{}\"/>\n", fmt_num(v.source.mesh_offset[a]));
                }
            }
            let mut vcfg = v.config.clone();
            if let Some(f) = v.filament {
                vcfg.set("extruder", f.to_string());
            }
            for (key, val) in vcfg.iter() {
                ms += &format!("      <metadata key=\"{}\" value=\"{}\"/>\n", xml_escape(key), ini(key, val));
            }
            if let Some(t) = &v.text {
                let mut a = format!(
                    "text=\"{}\" font_name=\"{}\" font_size=\"{}\" thickness=\"{}\" embeded_depth=\"{}\" rotate_angle=\"{}\" text_gap=\"{}\" bold=\"{}\" italic=\"{}\"",
                    xml_escape(&t.text),
                    xml_escape(&t.font_name),
                    t.font_size,
                    t.thickness,
                    t.embeded_depth,
                    t.rotate_angle,
                    t.text_gap,
                    t.bold as i32,
                    t.italic as i32
                );
                for (k2, v2) in &t.extra {
                    a += &format!(" {}=\"{}\"", k2, xml_escape(v2));
                }
                ms += &format!("      <text_info {a}/>\n");
            }
            ms += &format!(
                "      <mesh_stat face_count=\"{}\" edges_fixed=\"0\" degenerate_facets=\"0\" facets_removed=\"0\" facets_reversed=\"0\" backwards_edges=\"0\"/>\n",
                v.mesh.indices.len()
            );
            ms += "    </part>\n";
        }
        ms += "  </object>\n";
    }
    for (pi, p) in project.plates.iter().enumerate() {
        if opts.only_plate.is_some_and(|op| op != pi) {
            continue;
        }
        ms += "  <plate>\n";
        ms += &format!("    <metadata key=\"plater_id\" value=\"{}\"/>\n", pi + 1);
        ms += &format!("    <metadata key=\"plater_name\" value=\"{}\"/>\n", xml_escape(&p.name));
        ms += &format!("    <metadata key=\"locked\" value=\"{}\"/>\n", p.locked);
        if let Some(b) = &p.bed_type {
            ms += &format!("    <metadata key=\"bed_type\" value=\"{}\"/>\n", xml_escape(b));
        }
        if let Some(s) = &p.print_sequence {
            ms += &format!("    <metadata key=\"print_sequence\" value=\"{}\"/>\n", xml_escape(s));
        }
        if let Some(s) = &p.first_layer_print_sequence {
            ms += &format!("    <metadata key=\"first_layer_print_sequence\" value=\"{}\"/>\n", s.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" "));
        }
        if let Some(s) = p.spiral_mode {
            ms += &format!("    <metadata key=\"spiral_mode\" value=\"{}\"/>\n", s as i32);
        }
        if let Some(m) = &p.filament_map_mode {
            ms += &format!("    <metadata key=\"filament_map_mode\" value=\"{}\"/>\n", xml_escape(m));
            if let Some(maps) = &p.filament_maps {
                ms += &format!("    <metadata key=\"filament_maps\" value=\"{}\"/>\n", maps.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" "));
            }
        }
        for (k, o) in objects.iter().enumerate() {
            for (ii, inst) in o.instances.iter().enumerate() {
                if inst.plate == pi {
                    ms += "    <model_instance>\n";
                    ms += &format!("      <metadata key=\"object_id\" value=\"{}\"/>\n", ids[k].0);
                    ms += &format!("      <metadata key=\"instance_id\" value=\"{ii}\"/>\n");
                    ms += &format!("      <metadata key=\"identify_id\" value=\"{}\"/>\n", inst.id & 0x00FF_FFFF);
                    ms += "    </model_instance>\n";
                }
            }
        }
        ms += "  </plate>\n";
    }
    ms += "  <assemble>\n  </assemble>\n</config>\n";
    put(&mut zip, "Metadata/model_settings.config", ms.as_bytes())?;

    // Layer ranges.
    if objects.iter().any(|o| !o.layer_ranges.is_empty()) {
        let mut lr = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<objects>\n");
        for (k, o) in objects.iter().enumerate() {
            if o.layer_ranges.is_empty() {
                continue;
            }
            lr += &format!(" <object id=\"{}\">\n", ids[k].0);
            for r in &o.layer_ranges {
                lr += &format!("  <range min_z=\"{}\" max_z=\"{}\">\n", fmt_num(r.min_z), fmt_num(r.max_z));
                for (key, v) in r.config.iter() {
                    lr += &format!("   <option opt_key=\"{}\">{}</option>\n", xml_escape(key), ini(key, v));
                }
                lr += "  </range>\n";
            }
            lr += " </object>\n";
        }
        lr += "</objects>\n";
        put(&mut zip, "Metadata/layer_config_ranges.xml", lr.as_bytes())?;
    }
    if let Some(pc) = &opts.project_config {
        let s = serde_json::to_string_pretty(pc).unwrap();
        put(&mut zip, "Metadata/project_settings.config", s.as_bytes())?;
    }
    let slice_info = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config>\n  <header>\n    <header_item key=\"X-BBL-Client-Type\" value=\"slicer\"/>\n    <header_item key=\"X-BBL-Client-Version\" value=\"{}\"/>\n  </header>\n</config>\n",
        opts.app_version
    );
    put(&mut zip, "Metadata/slice_info.config", slice_info.as_bytes())?;
    for (name, data) in &opts.extra_files {
        put(&mut zip, name, data)?;
    }
    zip.finish().map_err(zerr)?;
    Ok(())
}

/// Convert read 3MF data into project pieces: plates (if any) and objects.
pub(crate) fn apply_plates(project: &mut Project, t: &ThreeMf) {
    if !t.plates.is_empty() {
        project.plates = t.plates.clone();
    }
}
