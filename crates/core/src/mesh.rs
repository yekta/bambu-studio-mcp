use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

/// An indexed triangle mesh in millimetres (object space).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<[u32; 3]>,
}

impl Mesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len()
    }

    pub fn aabb(&self) -> Aabb {
        Aabb::from_points(self.positions.iter().map(|p| Vec3::from(*p)))
    }

    pub fn transformed_aabb(&self, m: &Mat4) -> Aabb {
        Aabb::from_points(self.positions.iter().map(|p| m.transform_point3(Vec3::from(*p))))
    }

    /// Signed volume in mm^3 (positive for outward-facing triangles).
    pub fn volume(&self) -> f64 {
        let mut v = 0.0f64;
        for t in &self.indices {
            let a = Vec3::from(self.positions[t[0] as usize]).as_dvec3();
            let b = Vec3::from(self.positions[t[1] as usize]).as_dvec3();
            let c = Vec3::from(self.positions[t[2] as usize]).as_dvec3();
            v += a.dot(b.cross(c)) / 6.0;
        }
        v
    }

    /// Per-face normals, one per triangle.
    pub fn face_normals(&self) -> Vec<[f32; 3]> {
        self.indices
            .iter()
            .map(|t| {
                let a = Vec3::from(self.positions[t[0] as usize]);
                let b = Vec3::from(self.positions[t[1] as usize]);
                let c = Vec3::from(self.positions[t[2] as usize]);
                (b - a).cross(c - a).normalize_or_zero().to_array()
            })
            .collect()
    }
}

/// Axis aligned bounding box.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Default for Aabb {
    fn default() -> Self {
        Self { min: [f32::MAX; 3], max: [f32::MIN; 3] }
    }
}

impl Aabb {
    pub fn from_points(points: impl IntoIterator<Item = Vec3>) -> Self {
        let mut min = Vec3::splat(f32::MAX);
        let mut max = Vec3::splat(f32::MIN);
        for p in points {
            min = min.min(p);
            max = max.max(p);
        }
        Self { min: min.to_array(), max: max.to_array() }
    }
    pub fn is_empty(&self) -> bool {
        self.min[0] > self.max[0]
    }
    pub fn size(&self) -> Vec3 {
        Vec3::from(self.max) - Vec3::from(self.min)
    }
    pub fn center(&self) -> Vec3 {
        (Vec3::from(self.max) + Vec3::from(self.min)) * 0.5
    }
    pub fn union(&self, o: &Aabb) -> Aabb {
        Aabb {
            min: Vec3::from(self.min).min(Vec3::from(o.min)).to_array(),
            max: Vec3::from(self.max).max(Vec3::from(o.max)).to_array(),
        }
    }
}
