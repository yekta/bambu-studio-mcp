//! Plate thumbnails like the official app's `plate_N.png`: the plate's objects
//! only, iso view, transparent background, the thumbnail lighting.

use crate::camera::{Camera, Projection, StandardView};
use crate::scene::Scene;
use bambu_core::Aabb;
use std::sync::Arc;

/// The scene and camera of plate `plate_index`'s thumbnail (`width` × `height` pixels).
pub fn plate_thumbnail(scene: &Scene, plate_index: i32, width: u32, height: u32) -> (Arc<Scene>, Camera) {
    let mut s = Scene::new(scene.theme);
    s.objects = scene
        .objects
        .iter()
        .filter(|o| o.plate_index == plate_index)
        .cloned()
        .map(|mut o| {
            o.state = Default::default();
            o.print_volume = None;
            o
        })
        .collect();
    s.transparent_background = true;
    s.thumbnail_lighting = true;
    s.show_axes = false;
    (Arc::new(s.clone()), thumbnail_camera(&s.objects_aabb(), width, height))
}

/// The official thumbnail camera: iso view zoomed to the objects' box grown by 10% (XY) and 20% (Z).
pub fn thumbnail_camera(objects: &Aabb, width: u32, height: u32) -> Camera {
    let mut b = *objects;
    if b.is_empty() {
        b = Aabb { min: [0.0; 3], max: [1.0; 3] };
    }
    b.min[2] = b.min[2].min(0.0);
    let s = b.size();
    b.min[0] -= s.x * 0.1;
    b.max[0] += s.x * 0.1;
    b.min[1] -= s.y * 0.1;
    b.max[1] += s.y * 0.1;
    b.min[2] -= s.z * 0.2;
    b.max[2] += s.z * 0.2;
    let mut c = Camera { projection: Projection::Perspective, viewport: [width as f64, height as f64], scene_box: Some(b), ..Default::default() };
    c.select_view(StandardView::Iso);
    c.zoom_to_box(&b, crate::camera::ZOOM_TO_BOX_MARGIN);
    c
}
