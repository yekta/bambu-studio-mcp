//! STL (ASCII + binary) and OBJ mesh import/export.

use super::IoError;
use bambu_core::Mesh;
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::Path;

/// Merge vertices with bit-identical positions (STL stores triangle soups).
fn weld(tris: Vec<[[f32; 3]; 3]>) -> Mesh {
    let mut map: HashMap<[u32; 3], u32> = HashMap::with_capacity(tris.len());
    let mut positions = Vec::with_capacity(tris.len() / 2 + 3);
    let mut indices = Vec::with_capacity(tris.len());
    for t in tris {
        let mut idx = [0u32; 3];
        for (k, p) in t.iter().enumerate() {
            // Normalise -0.0 to 0.0 so both weld together.
            let p = [p[0] + 0.0, p[1] + 0.0, p[2] + 0.0];
            let key = [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()];
            idx[k] = *map.entry(key).or_insert_with(|| {
                positions.push(p);
                positions.len() as u32 - 1
            });
        }
        // Drop degenerate triangles (repeated vertices), as the app's repair does.
        if idx[0] != idx[1] && idx[1] != idx[2] && idx[0] != idx[2] {
            indices.push(idx);
        }
    }
    Mesh { positions, indices }
}

/// Read an STL file (binary or ASCII).
pub fn read_stl(path: &Path) -> Result<Mesh, IoError> {
    let data = std::fs::read(path).map_err(|e| IoError::io(path, e))?;
    parse_stl(&data).map_err(|m| IoError::Format { path: path.to_path_buf(), message: m })
}

/// Parse STL bytes (binary or ASCII).
pub fn parse_stl(data: &[u8]) -> Result<Mesh, String> {
    let is_binary = if data.len() >= 84 {
        let n = u32::from_le_bytes([data[80], data[81], data[82], data[83]]) as usize;
        data.len() == 84 + n * 50 || !data[..data.len().min(512)].trim_ascii_start().starts_with(b"solid")
    } else {
        false
    };
    if is_binary {
        let n = u32::from_le_bytes([data[80], data[81], data[82], data[83]]) as usize;
        if data.len() < 84 + n * 50 {
            return Err(format!("binary STL truncated: {} triangles declared", n));
        }
        let mut tris = Vec::with_capacity(n);
        for i in 0..n {
            let base = 84 + i * 50 + 12;
            let f = |o: usize| f32::from_le_bytes(data[base + o..base + o + 4].try_into().unwrap());
            tris.push([[f(0), f(4), f(8)], [f(12), f(16), f(20)], [f(24), f(28), f(32)]]);
        }
        Ok(weld(tris))
    } else {
        let text = String::from_utf8_lossy(data);
        let mut tris = Vec::new();
        let mut cur: Vec<[f32; 3]> = Vec::with_capacity(3);
        for line in text.lines() {
            let mut it = line.split_whitespace();
            if it.next() == Some("vertex") {
                let v: Vec<f32> = it.take(3).filter_map(|s| s.parse().ok()).collect();
                if v.len() != 3 {
                    return Err(format!("bad vertex line: {line}"));
                }
                cur.push([v[0], v[1], v[2]]);
                if cur.len() == 3 {
                    tris.push([cur[0], cur[1], cur[2]]);
                    cur.clear();
                }
            }
        }
        if tris.is_empty() {
            return Err("no triangles found".into());
        }
        Ok(weld(tris))
    }
}

/// Write a binary STL.
pub fn write_stl(path: &Path, mesh: &Mesh) -> Result<(), IoError> {
    let mut out = Vec::with_capacity(84 + mesh.indices.len() * 50);
    let mut header = [0u8; 80];
    let h = b"Bambu Agent Studio";
    header[..h.len()].copy_from_slice(h);
    out.extend_from_slice(&header);
    out.extend_from_slice(&(mesh.indices.len() as u32).to_le_bytes());
    let normals = mesh.face_normals();
    for (t, n) in mesh.indices.iter().zip(normals) {
        for c in n {
            out.extend_from_slice(&c.to_le_bytes());
        }
        for &v in t {
            for c in mesh.positions[v as usize] {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        out.extend_from_slice(&[0, 0]);
    }
    std::fs::write(path, out).map_err(|e| IoError::io(path, e))
}

/// Read a Wavefront OBJ (triangulating polygons as fans; groups/objects are
/// merged into one mesh, use [`read_obj_objects`] to keep them apart).
pub fn read_obj(path: &Path) -> Result<Mesh, IoError> {
    let objs = read_obj_objects(path)?;
    let mut m = Mesh::default();
    for (_, o) in objs {
        let off = m.positions.len() as u32;
        m.positions.extend(o.positions);
        m.indices.extend(o.indices.iter().map(|t| t.map(|v| v + off)));
    }
    Ok(m)
}

/// Read a Wavefront OBJ as named objects (`o` statements; one unnamed object
/// if there are none).
pub fn read_obj_objects(path: &Path) -> Result<Vec<(String, Mesh)>, IoError> {
    let f = std::fs::File::open(path).map_err(|e| IoError::io(path, e))?;
    let r = std::io::BufReader::new(f);
    let mut verts: Vec<[f32; 3]> = vec![];
    let mut objects: Vec<(String, Vec<[u32; 3]>)> = vec![];
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    for line in r.lines() {
        let line = line.map_err(|e| IoError::io(path, e))?;
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => {
                let v: Vec<f32> = it.take(3).filter_map(|s| s.parse().ok()).collect();
                if v.len() == 3 {
                    verts.push([v[0], v[1], v[2]]);
                }
            }
            Some("o") => objects.push((it.collect::<Vec<_>>().join(" "), vec![])),
            Some("f") => {
                let idx: Vec<u32> = it
                    .filter_map(|s| s.split('/').next()?.parse::<i64>().ok())
                    .map(|i| if i < 0 { (verts.len() as i64 + i) as u32 } else { (i - 1) as u32 })
                    .collect();
                if objects.is_empty() {
                    objects.push((stem.clone(), vec![]));
                }
                let tris = &mut objects.last_mut().unwrap().1;
                for k in 1..idx.len().saturating_sub(1) {
                    tris.push([idx[0], idx[k], idx[k + 1]]);
                }
            }
            _ => {}
        }
    }
    let mut out = vec![];
    for (name, tris) in objects {
        if tris.is_empty() {
            continue;
        }
        if tris.iter().flatten().any(|&v| v as usize >= verts.len()) {
            return Err(IoError::Format { path: path.to_path_buf(), message: "face index out of range".into() });
        }
        // Compact vertices per object.
        let mut map: HashMap<u32, u32> = HashMap::new();
        let mut positions = vec![];
        let indices = tris
            .iter()
            .map(|t| {
                t.map(|v| {
                    *map.entry(v).or_insert_with(|| {
                        positions.push(verts[v as usize]);
                        positions.len() as u32 - 1
                    })
                })
            })
            .collect();
        out.push((if name.is_empty() { stem.clone() } else { name }, Mesh { positions, indices }));
    }
    if out.is_empty() {
        return Err(IoError::Format { path: path.to_path_buf(), message: "no faces found".into() });
    }
    Ok(out)
}

/// Write a Wavefront OBJ.
pub fn write_obj(path: &Path, mesh: &Mesh) -> Result<(), IoError> {
    let f = std::fs::File::create(path).map_err(|e| IoError::io(path, e))?;
    let mut w = std::io::BufWriter::new(f);
    let res = (|| -> std::io::Result<()> {
        writeln!(w, "# Bambu Agent Studio")?;
        for p in &mesh.positions {
            writeln!(w, "v {} {} {}", p[0], p[1], p[2])?;
        }
        for t in &mesh.indices {
            writeln!(w, "f {} {} {}", t[0] + 1, t[1] + 1, t[2] + 1)?;
        }
        w.flush()
    })();
    res.map_err(|e| IoError::io(path, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::tests::cube;

    #[test]
    fn stl_roundtrip() {
        let dir = std::env::temp_dir().join(format!("bambu-slicer-test-stl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let m = cube([0.0; 3], [10.0, 20.0, 30.0]);
        let p = dir.join("c.stl");
        write_stl(&p, &m).unwrap();
        let back = read_stl(&p).unwrap();
        assert_eq!(back.indices.len(), 12);
        assert_eq!(back.positions.len(), 8);
        assert!((back.volume() - 6000.0).abs() < 1e-3);
        // ASCII
        let mut s = String::from("solid t\n");
        for t in &m.indices {
            s += "facet normal 0 0 0\nouter loop\n";
            for v in t {
                let p = m.positions[*v as usize];
                s += &format!("vertex {} {} {}\n", p[0], p[1], p[2]);
            }
            s += "endloop\nendfacet\n";
        }
        s += "endsolid t\n";
        let a = parse_stl(s.as_bytes()).unwrap();
        assert!((a.volume() - 6000.0).abs() < 1e-3);
        let o = dir.join("c.obj");
        write_obj(&o, &m).unwrap();
        let ob = read_obj(&o).unwrap();
        assert!((ob.volume() - 6000.0).abs() < 1e-3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn benchy() {
        let p = bambu_core::paths::bambu_studio_resources().join("model/3DBenchy.stl");
        if !p.exists() {
            return;
        }
        let m = read_stl(&p).unwrap();
        assert_eq!(m.indices.len(), 225154);
        let s = m.aabb().size();
        assert!((s.z - 48.0).abs() < 0.01);
    }
}
