//! The printer bed: shape, model, textures and the plate geometry derived
//! from them, as in Bambu Studio's `Bed3D` / `PartPlate(List)`.
//!
//! All coordinates here are plate-local millimetres (the plate's printable
//! area starts at its origin); the renderer offsets them by each plate's origin.

use bambu_core::Aabb;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Z of the plate's flat drawings (grid, icons) — slightly below 0 like the official `GROUND_Z`.
pub const GROUND_Z: f32 = -0.04;
/// Size of a plate icon (mm).
pub const ICON_SIZE: f32 = 16.0;
const ICON_GAP_TOP: f32 = 3.0;
const ICON_GAP_Y: f32 = 5.0;
const ICON_GAP_LEFT: f32 = 3.0;
const TEXT_OFFSET_X2: f32 = 1.0;
const TEXT_OFFSET_Y: f32 = 1.0;
const NAME_EDIT_ICON_SIZE: f32 = 12.0;
const NAME_EDIT_ICON_GAP_LEFT: f32 = 3.0;
const PLATENAME_OFFSET_Y: f32 = 10.0;
const PLATE_NAME_HEIGHT: f32 = 20.0;

/// Bed (build plate) types; each has its own label textures on the plate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BedType {
    /// Cool Plate.
    CoolPlate,
    /// Engineering Plate.
    EngineeringPlate,
    /// High Temp (smooth PEI) Plate.
    HighTempPlate,
    /// Textured PEI Plate.
    #[default]
    TexturedPei,
    /// Cool Plate (SuperTack).
    SuperTack,
    /// 3D Effect Plate.
    Effect3d,
}

impl BedType {
    /// Parse a config value ("Textured PEI Plate", "Cool Plate", ...).
    pub fn from_name(s: &str) -> Option<Self> {
        let l = s.to_ascii_lowercase();
        Some(if l.contains("supertack") || l.contains("super tack") {
            Self::SuperTack
        } else if l.contains("textured") {
            Self::TexturedPei
        } else if l.contains("engineering") {
            Self::EngineeringPlate
        } else if l.contains("high temp") || l.contains("smooth") || l == "pei" {
            Self::HighTempPlate
        } else if l.contains("3d effect") || l.contains("effect") {
            Self::Effect3d
        } else if l.contains("cool") {
            Self::CoolPlate
        } else {
            return None;
        })
    }

    /// The texture file infix (`bbl_bed_<infix>_left.svg`).
    pub fn texture_infix(self) -> &'static str {
        match self {
            Self::CoolPlate => "pc",
            Self::EngineeringPlate => "ep",
            Self::HighTempPlate => "pei",
            Self::TexturedPei => "pte",
            Self::SuperTack => "st",
            Self::Effect3d => "3de",
        }
    }
}

/// A rectangle on the plate (plate-local mm) showing an image.
#[derive(Clone, Debug, PartialEq)]
pub struct TexturePart {
    /// Min x, min y, width, height (mm).
    pub rect: [f32; 4],
    /// SVG/PNG file.
    pub file: PathBuf,
}

/// Everything about a printer's bed the renderer needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BedSpec {
    /// Printable area polygon (plate-local mm), e.g. the A1's 256 × 256 square.
    pub printable_area: Vec<[f32; 2]>,
    /// Non-printable area polygon (e.g. the X1's purge corner), empty if none.
    pub exclude_area: Vec<[f32; 2]>,
    /// Printable height (mm).
    pub printable_height: f32,
    /// Bed model (STL), drawn under the current plate.
    pub model: Option<PathBuf>,
    /// Bed texture (SVG logo) drawn over the bed model's box.
    pub texture: Option<PathBuf>,
    /// Plate type (the label textures).
    pub bed_type: BedType,
    /// Draw Bambu's bed-type labels (Bambu Lab printers).
    pub bbl: bool,
    /// The official app's resources dir (images/ with the plate icons and labels).
    pub resources: Option<PathBuf>,
    /// Space between the bed and the right icon column (mm).
    pub right_icon_offset: f32,
}

impl BedSpec {
    /// A plain rectangular bed without model or textures.
    pub fn rect(width: f32, depth: f32, height: f32) -> Self {
        Self {
            printable_area: vec![[0.0, 0.0], [width, 0.0], [width, depth], [0.0, depth]],
            exclude_area: vec![],
            printable_height: height,
            model: None,
            texture: None,
            bed_type: BedType::TexturedPei,
            bbl: false,
            resources: None,
            right_icon_offset: ICON_GAP_LEFT,
        }
    }

    /// The bed of a Bambu Lab printer model ("Bambu Lab A1", "Bambu Lab X1 Carbon", ...),
    /// read from the installed official app's profiles (`bambu_core::paths`).
    pub fn bambu(model_name: &str) -> Result<Self, String> {
        Self::bambu_in(&bambu_core::paths::bambu_studio_resources(), model_name, None)
    }

    /// As [`Self::bambu`] with an explicit resources dir and bed type.
    pub fn bambu_in(resources: &Path, model_name: &str, bed_type: Option<BedType>) -> Result<Self, String> {
        let dir = resources.join("profiles/BBL/machine");
        let model_json = read_json(&dir.join(format!("{model_name}.json")))?;
        let s = |k: &str| model_json.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let model = s("bed_model").map(|f| resources.join("profiles/BBL").join(f)).filter(|p| p.exists());
        // The official app ignores a Bambu printer's `bed_texture` (Plater::set_bed_shape clears it
        // for BBL vendor presets); only custom printers show their texture.
        let texture = None;
        let default_bed = s("default_bed_type").and_then(|b| BedType::from_name(&b));
        let nozzle = resolve_inherited(&dir, &format!("{model_name} 0.4 nozzle"))?;
        let points = |k: &str| -> Vec<[f32; 2]> {
            nozzle
                .get(k)
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|p| p.as_str()).filter_map(parse_point).collect())
                .unwrap_or_default()
        };
        let printable_area = points("printable_area");
        if printable_area.len() < 3 {
            return Err(format!("{model_name}: no printable_area"));
        }
        let height = nozzle
            .get("printable_height")
            .and_then(|v| v.as_str().map(|s| s.parse().ok()).unwrap_or(v.as_f64()))
            .unwrap_or(250.0) as f32;
        Ok(Self {
            printable_area,
            exclude_area: points("bed_exclude_area"),
            printable_height: height,
            model,
            texture,
            bed_type: bed_type.or(default_bed).unwrap_or_default(),
            bbl: true,
            resources: Some(resources.to_path_buf()),
            right_icon_offset: ICON_GAP_LEFT,
        })
    }

    /// The printable area's bounding box (z from 0 to the printable height).
    pub fn printable_box(&self) -> Aabb {
        let mut b = Aabb::from_points(self.printable_area.iter().map(|p| glam::Vec3::new(p[0], p[1], 0.0)));
        b.max[2] = self.printable_height;
        b
    }

    /// A key identifying the GPU assets made from this spec.
    pub fn cache_key(&self) -> String {
        format!("{:?}|{:?}|{:?}|{:?}|{:?}|{}", self.printable_area, self.exclude_area, self.model, self.texture, self.bed_type, self.bbl)
    }

    /// An image in the official resources' images/ dir.
    pub fn image(&self, name: &str) -> Option<PathBuf> {
        self.resources.as_ref().map(|r| r.join("images").join(name)).filter(|p| p.exists())
    }

    /// The plate background polygon: the printable area with the official rounded corners.
    pub fn plate_polygon(&self) -> Vec<[f32; 2]> {
        let shape = &self.printable_area;
        if shape.len() != 4 {
            return shape.clone();
        }
        let mut out = vec![];
        for (i, p) in shape.iter().enumerate() {
            match i {
                0 => arc(&mut out, [p[0] + 8.0, p[1] + 8.0], 8.0, 1.0, 1.5),
                1 => out.push(*p),
                2 | 3 => {
                    let rx = (p[0] as i32 % 10) as f32;
                    let ry = (p[1] as i32 % 10) as f32;
                    let r = rx.min(ry).max(5.0);
                    if i == 2 {
                        arc(&mut out, [p[0] - r, p[1] - r], r, 0.0, 0.5);
                    } else {
                        arc(&mut out, [p[0] + r, p[1] - r], r, 0.5, 1.0);
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The non-printable area polygon with the official rounded corners (empty if none).
    pub fn exclude_polygon(&self) -> Vec<[f32; 2]> {
        let e = &self.exclude_area;
        if e.len() != 4 {
            return e.clone();
        }
        let mut out = vec![];
        for (i, p) in e.iter().enumerate() {
            match i {
                0 => arc(&mut out, [p[0] + 8.0, p[1] + 8.0], 8.0, 1.0, 1.5),
                2 => arc(&mut out, [p[0] - 3.0, p[1] - 3.0], 3.0, 0.0, 0.5),
                _ => out.push(*p),
            }
        }
        out
    }

    /// Grid lines every 10 mm clipped to the plate polygon: (thin, bold every 50 mm).
    /// The polygon's contour is part of the thin set, as in the official app.
    pub fn grid_lines(&self) -> (Vec<[[f32; 2]; 2]>, Vec<[[f32; 2]; 2]>) {
        let poly = self.plate_polygon();
        let (mut thin, mut bold) = (vec![], vec![]);
        let b = Aabb::from_points(poly.iter().map(|p| glam::Vec3::new(p[0], p[1], 0.0)));
        let eps = 0.01;
        for (axis, (lo, hi)) in [(0usize, (b.min[0], b.max[0])), (1, (b.min[1], b.max[1]))] {
            let mut v = lo;
            let mut count = 0;
            while v <= hi + 1e-3 {
                let probe = v.clamp(lo + eps, hi - eps);
                for (a, c) in clip_axis_line(&poly, axis, probe) {
                    let seg = if axis == 0 { [[v, a], [v, c]] } else { [[a, v], [c, v]] };
                    if count % 5 == 0 {
                        bold.push(seg);
                    } else {
                        thin.push(seg);
                    }
                }
                v += 10.0;
                count += 1;
            }
        }
        for i in 0..poly.len() {
            thin.push([poly[i], poly[(i + 1) % poly.len()]]);
        }
        (thin, bold)
    }

    /// The bed-type label textures (single-nozzle layout) for the current plate.
    pub fn bed_type_parts(&self) -> Vec<TexturePart> {
        if !self.bbl {
            return vec![];
        }
        let infix = self.bed_type.texture_infix();
        let mut v = vec![];
        if let Some(f) = self.image(&format!("bbl_bed_{infix}_left.svg")) {
            v.push(TexturePart { rect: [10.0, 52.0, 8.393, 192.0], file: f });
        }
        if let Some(f) = self.image(&format!("bbl_bed_{infix}_bottom.svg")) {
            v.push(TexturePart { rect: [74.0, -10.0, 148.0, 12.0], file: f });
        }
        v
    }

    fn shape_point(&self, i: usize) -> [f32; 2] {
        let b = self.printable_box();
        match i {
            0 => [b.min[0], b.min[1]],
            1 => [b.max[0], b.min[1]],
            2 => [b.max[0], b.max[1]],
            _ => [b.min[0], b.max[1]],
        }
    }

    /// Rectangle (x0, y0, x1, y1) of the `index`-th right-column icon.
    pub fn icon_rect(&self, index: usize) -> [f32; 4] {
        let p = self.shape_point(2);
        let x0 = p[0] + self.right_icon_offset;
        let top = p[1] - index as f32 * (ICON_SIZE + ICON_GAP_Y) - ICON_GAP_TOP;
        [x0, top - ICON_SIZE, x0 + ICON_SIZE, top]
    }

    /// Rectangle of the plate number ("01") right of the front-right corner.
    pub fn number_rect(&self) -> [f32; 4] {
        let p = self.shape_point(1);
        let x = p[0] + self.right_icon_offset;
        [x + TEXT_OFFSET_X2, p[1] + TEXT_OFFSET_Y, x + ICON_SIZE - TEXT_OFFSET_X2, p[1] + ICON_SIZE - TEXT_OFFSET_Y]
    }

    /// Rectangle of the plate name edit icon above the back-left corner, after a name `name_w` mm wide.
    pub fn name_edit_icon_rect(&self, name_w: f32) -> [f32; 4] {
        let p = self.shape_point(3);
        let top = p[1] + PLATENAME_OFFSET_Y + NAME_EDIT_ICON_SIZE;
        let x0 = if name_w > 0.0 { p[0] + NAME_EDIT_ICON_GAP_LEFT + name_w } else { p[0] + NAME_EDIT_ICON_GAP_LEFT + 1.0 };
        [x0, top - NAME_EDIT_ICON_SIZE, x0 + NAME_EDIT_ICON_SIZE, top]
    }

    /// Rectangle of the plate name text (`aspect` = texture width / height).
    pub fn name_rect(&self, aspect: f32) -> [f32; 4] {
        let p = self.shape_point(3);
        let factor = (self.printable_box().size().y / 200.0).max(0.1);
        let w = (factor * 16.0 * aspect).floor();
        let top = p[1] + PLATENAME_OFFSET_Y + PLATE_NAME_HEIGHT;
        [p[0] + NAME_EDIT_ICON_GAP_LEFT + 1.0, top - PLATE_NAME_HEIGHT, p[0] + NAME_EDIT_ICON_GAP_LEFT + w - 1.0, top]
    }
}

fn arc(out: &mut Vec<[f32; 2]>, c: [f32; 2], r: f32, a0_pi: f32, a1_pi: f32) {
    let n = 8;
    for j in 0..n {
        let a = std::f32::consts::PI * (a0_pi + (a1_pi - a0_pi) * j as f32 / (n - 1) as f32);
        out.push([c[0] + a.cos() * r, c[1] + a.sin() * r]);
    }
}

/// Intervals where the line `coord[axis] == v` is inside the polygon (even-odd).
fn clip_axis_line(poly: &[[f32; 2]], axis: usize, v: f32) -> Vec<(f32, f32)> {
    let other = 1 - axis;
    let mut hits = vec![];
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        if (a[axis] <= v) != (b[axis] <= v) {
            let t = (v - a[axis]) / (b[axis] - a[axis]);
            hits.push(a[other] + t * (b[other] - a[other]));
        }
    }
    hits.sort_by(|a, b| a.total_cmp(b));
    hits.chunks_exact(2).map(|c| (c[0], c[1])).collect()
}

/// Triangulate a simple polygon (ear clipping), as a triangle list.
pub fn triangulate(poly: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let n = poly.len();
    if n < 3 {
        return vec![];
    }
    let area: f32 = (0..n).map(|i| {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        a[0] * b[1] - b[0] * a[1]
    }).sum();
    let mut idx: Vec<usize> = if area > 0.0 { (0..n).collect() } else { (0..n).rev().collect() };
    let mut out = vec![];
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut guard = 0;
    while idx.len() > 3 && guard < 10 * n * n {
        guard += 1;
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let (ia, ib, ic) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
            let (a, b, c) = (poly[ia], poly[ib], poly[ic]);
            if cross(a, b, c) <= 1e-9 {
                continue;
            }
            let inside = idx.iter().any(|&j| {
                j != ia && j != ib && j != ic && {
                    let p = poly[j];
                    cross(a, b, p) >= 0.0 && cross(b, c, p) >= 0.0 && cross(c, a, p) >= 0.0
                }
            });
            if inside {
                continue;
            }
            out.extend([a, b, c]);
            idx.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }
    if idx.len() == 3 {
        out.extend([poly[idx[0]], poly[idx[1]], poly[idx[2]]]);
    }
    out
}

fn parse_point(s: &str) -> Option<[f32; 2]> {
    let (a, b) = s.split_once('x')?;
    Some([a.trim().parse().ok()?, b.trim().parse().ok()?])
}

fn read_json(p: &Path) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    match serde_json::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))? {
        serde_json::Value::Object(m) => Ok(m),
        _ => Err(format!("{}: not an object", p.display())),
    }
}

/// A machine preset with its `inherits` chain merged (child keys win).
fn resolve_inherited(dir: &Path, name: &str) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let mut merged = serde_json::Map::new();
    let mut next = Some(name.to_string());
    let mut depth = 0;
    while let Some(n) = next.take() {
        let m = read_json(&dir.join(format!("{n}.json")))?;
        for (k, v) in &m {
            merged.entry(k.clone()).or_insert_with(|| v.clone());
        }
        next = m.get("inherits").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(str::to_string);
        depth += 1;
        if depth > 16 {
            break;
        }
    }
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_plate_and_grid() {
        let b = BedSpec::rect(256.0, 256.0, 256.0);
        let poly = b.plate_polygon();
        assert_eq!(poly.len(), 8 + 1 + 8 + 8);
        let tris = triangulate(&poly);
        assert_eq!(tris.len() % 3, 0);
        let area: f32 = tris.chunks(3).map(|t| 0.5 * ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]))).sum();
        assert!((area - 256.0 * 256.0).abs() < 200.0, "{area}");
        let (thin, bold) = b.grid_lines();
        // 26 lines per axis; every 5th is bold (6 per axis).
        assert_eq!(bold.len(), 12);
        assert_eq!(thin.len(), 40 + poly.len());
    }

    #[test]
    fn a1_from_installed_profiles() {
        let res = bambu_core::paths::bambu_studio_resources();
        if !res.exists() {
            return;
        }
        let b = BedSpec::bambu("Bambu Lab A1").unwrap();
        assert_eq!(b.printable_box().size().x, 256.0);
        assert!(b.model.is_some() && b.texture.is_none());
        assert_eq!(b.bed_type, BedType::TexturedPei);
        assert_eq!(b.bed_type_parts().len(), 2);
    }
}
