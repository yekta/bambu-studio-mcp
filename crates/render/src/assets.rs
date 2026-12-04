//! CPU-side assets: SVG and text rasterization (resvg), STL loading.

use bambu_core::Mesh;
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// A straight-alpha RGBA8 image.
#[derive(Clone, Debug)]
pub struct Image {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Straight (non-premultiplied) RGBA8 rows.
    pub rgba: Vec<u8>,
}

impl Image {
    /// Width / height.
    pub fn aspect(&self) -> f32 {
        self.width as f32 / self.height.max(1) as f32
    }
}

fn options() -> &'static resvg::usvg::Options<'static> {
    static OPT: OnceLock<resvg::usvg::Options<'static>> = OnceLock::new();
    OPT.get_or_init(|| {
        let mut o = resvg::usvg::Options::default();
        let db = o.fontdb_mut();
        // Bambu Studio's UI font first, then the system's.
        let fonts = bambu_core::paths::bambu_studio_resources().join("fonts");
        for f in ["HarmonyOS_Sans_SC_Bold.ttf", "HarmonyOS_Sans_SC_Regular.ttf"] {
            let _ = db.load_font_file(fonts.join(f));
        }
        db.load_system_fonts();
        o
    })
}

fn pixmap_to_image(p: resvg::tiny_skia::Pixmap) -> Image {
    let (width, height) = (p.width(), p.height());
    let mut rgba = p.take();
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Image { width, height, rgba }
}

/// Rasterize an SVG file so that its longer side is `max_px` pixels.
pub fn rasterize_svg(path: &Path, max_px: u32) -> Result<Image, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    rasterize_svg_data(&data, max_px).map_err(|e| format!("{}: {e}", path.display()))
}

/// Rasterize SVG bytes so that the longer side is `max_px` pixels.
pub fn rasterize_svg_data(data: &[u8], max_px: u32) -> Result<Image, String> {
    let tree = resvg::usvg::Tree::from_data(data, options()).map_err(|e| e.to_string())?;
    let size = tree.size();
    let s = max_px as f32 / size.width().max(size.height());
    let (w, h) = (((size.width() * s).round() as u32).max(1), ((size.height() * s).round() as u32).max(1));
    let mut pm = resvg::tiny_skia::Pixmap::new(w, h).ok_or("bad size")?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(s, s), &mut pm.as_mut());
    Ok(pixmap_to_image(pm))
}

/// Load a raster image (PNG/JPEG) or an SVG (longer side `max_px`).
pub fn load_image(path: &Path, max_px: u32) -> Result<Image, String> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
        return rasterize_svg(path, max_px);
    }
    let img = image::open(path).map_err(|e| format!("{}: {e}", path.display()))?.to_rgba8();
    Ok(Image { width: img.width(), height: img.height(), rgba: img.into_raw() })
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Rasterize a line of bold text (Bambu's HarmonyOS Sans) in `color` (RGB),
/// `px` pixels tall, cropped to the text's box (plus a pixel of padding).
pub fn rasterize_text(text: &str, color: [u8; 3], px: f32) -> Result<Image, String> {
    let fill = format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2]);
    let width = px * (text.chars().count() as f32 + 2.0);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><text x="{x}" y="{y}" font-family="HarmonyOS Sans SC, Helvetica, Arial, sans-serif" font-weight="bold" font-size="{px}" fill="{fill}">{t}</text></svg>"#,
        w = width,
        h = px * 2.0,
        x = px * 0.5,
        y = px * 1.4,
        t = escape(text)
    );
    let tree = resvg::usvg::Tree::from_str(&svg, options()).map_err(|e| e.to_string())?;
    let bb = tree.root().abs_bounding_box();
    if bb.width() <= 0.0 || bb.height() <= 0.0 {
        return Err("empty text".into());
    }
    let pad = 1.0;
    let (w, h) = ((bb.width() + 2.0 * pad).ceil() as u32, (bb.height() + 2.0 * pad).ceil() as u32);
    let mut pm = resvg::tiny_skia::Pixmap::new(w, h).ok_or("bad size")?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_translate(pad - bb.x(), pad - bb.y()), &mut pm.as_mut());
    Ok(pixmap_to_image(pm))
}

/// Read an STL file (binary or ASCII) into a mesh, merging identical vertices.
pub fn load_stl(path: &Path) -> Result<Mesh, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_stl(&data).map_err(|e| format!("{}: {e}", path.display()))
}

/// Parse STL bytes (binary or ASCII).
pub fn parse_stl(data: &[u8]) -> Result<Mesh, String> {
    let mut tris: Vec<[[f32; 3]; 3]> = vec![];
    let binary_len = (data.len() >= 84).then(|| 84 + 50 * u32::from_le_bytes(data[80..84].try_into().unwrap()) as usize);
    if binary_len == Some(data.len()) {
        let n = (data.len() - 84) / 50;
        tris.reserve(n);
        for i in 0..n {
            let o = 84 + 50 * i + 12;
            let f = |k: usize| f32::from_le_bytes(data[o + 4 * k..o + 4 * k + 4].try_into().unwrap());
            tris.push([[f(0), f(1), f(2)], [f(3), f(4), f(5)], [f(6), f(7), f(8)]]);
        }
    } else {
        let text = std::str::from_utf8(data).map_err(|_| "not an STL file")?;
        let mut cur = vec![];
        for line in text.lines() {
            let mut it = line.split_whitespace();
            if it.next() == Some("vertex") {
                let v: Vec<f32> = it.filter_map(|s| s.parse().ok()).collect();
                if v.len() == 3 {
                    cur.push([v[0], v[1], v[2]]);
                }
                if cur.len() == 3 {
                    tris.push([cur[0], cur[1], cur[2]]);
                    cur.clear();
                }
            }
        }
    }
    if tris.is_empty() {
        return Err("no triangles".into());
    }
    let mut map = std::collections::HashMap::with_capacity(tris.len() * 2);
    let mut mesh = Mesh::default();
    mesh.indices.reserve(tris.len());
    for t in &tris {
        let mut idx = [0u32; 3];
        for (k, v) in t.iter().enumerate() {
            let key = [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()];
            idx[k] = *map.entry(key).or_insert_with(|| {
                mesh.positions.push(*v);
                (mesh.positions.len() - 1) as u32
            });
        }
        mesh.indices.push(idx);
    }
    Ok(mesh)
}

/// Cache of loaded STL bed models, by path.
pub fn cached_stl(path: &Path) -> Option<Arc<Mesh>> {
    static CACHE: OnceLock<parking_lot::Mutex<std::collections::HashMap<std::path::PathBuf, Arc<Mesh>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(m) = cache.lock().get(path) {
        return Some(m.clone());
    }
    let m = Arc::new(load_stl(path).map_err(|e| log::warn!("bed model: {e}")).ok()?);
    cache.lock().insert(path.to_path_buf(), m.clone());
    Some(m)
}

/// A stylized arrow along +Z (the official `stilized_arrow`): a cylinder stem and a cone tip.
pub fn arrow_mesh(resolution: usize, tip_radius: f32, tip_length: f32, stem_radius: f32, stem_length: f32) -> Mesh {
    let mut m = Mesh::default();
    let ring = |m: &mut Mesh, r: f32, z: f32| -> u32 {
        let base = m.positions.len() as u32;
        for i in 0..resolution {
            let a = std::f32::consts::TAU * i as f32 / resolution as f32;
            m.positions.push([r * a.cos(), r * a.sin(), z]);
        }
        base
    };
    let n = resolution as u32;
    let center = |m: &mut Mesh, z: f32| -> u32 {
        m.positions.push([0.0, 0.0, z]);
        m.positions.len() as u32 - 1
    };
    let b0 = ring(&mut m, stem_radius, 0.0);
    let b1 = ring(&mut m, stem_radius, stem_length);
    let t0 = ring(&mut m, tip_radius, stem_length);
    let bottom = center(&mut m, 0.0);
    let tip = center(&mut m, stem_length + tip_length);
    let tip_base = center(&mut m, stem_length);
    for i in 0..n {
        let j = (i + 1) % n;
        m.indices.push([bottom, b0 + j, b0 + i]);
        m.indices.push([b0 + i, b0 + j, b1 + j]);
        m.indices.push([b0 + i, b1 + j, b1 + i]);
        m.indices.push([tip_base, t0 + j, t0 + i]);
        m.indices.push([t0 + i, t0 + j, tip]);
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_svg_rasterize() {
        let img = rasterize_text("01", [0, 0xae, 0x42], 48.0).unwrap();
        assert!(img.width > 20 && img.height > 20, "{}x{}", img.width, img.height);
        assert!(img.rgba.chunks(4).any(|p| p[3] == 255 && p[1] == 0xae));
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20"><rect width="10" height="20" fill="red"/></svg>"#;
        let i = rasterize_svg_data(svg, 64).unwrap();
        assert_eq!((i.width, i.height), (32, 64));
    }

    #[test]
    fn stl_roundtrip() {
        let mut data = vec![0u8; 80];
        data.extend(1u32.to_le_bytes());
        for v in [0f32, 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 0.] {
            data.extend(v.to_le_bytes());
        }
        data.extend([0, 0]);
        let m = parse_stl(&data).unwrap();
        assert_eq!(m.indices.len(), 1);
        assert_eq!(m.positions.len(), 3);
    }
}
