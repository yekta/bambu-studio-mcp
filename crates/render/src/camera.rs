//! The 3D canvas camera, a port of Bambu Studio's `Camera` (Camera.cpp).
//!
//! As in the official app the eye sits at a fixed `distance` (1000 mm) from
//! the `target` and `zoom` is the number of logical pixels per millimetre on the
//! plane through the target: zooming narrows the field of view instead of
//! moving the eye. All screen coordinates here are logical pixels (points),
//! origin top-left, matching the app's input events; the render scale only
//! changes the frame resolution.

use bambu_core::Aabb;
use glam::{DMat3, DMat4, DQuat, DVec3, DVec4, Mat4};
use serde::{Deserialize, Serialize};

/// Perspective (the default) or orthographic projection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Projection {
    /// Perspective projection.
    #[default]
    Perspective,
    /// Orthographic projection.
    Orthographic,
}

/// The standard views, numbered like the official keyboard shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StandardView {
    /// Key 0: the default "plate" view (from the front, 45° above).
    Default,
    /// Key 1: from above.
    Top,
    /// Key 2: from below.
    Bottom,
    /// Key 3: from the front (-Y).
    Front,
    /// Key 4: from the rear (+Y).
    Rear,
    /// Key 5: from the left (-X).
    Left,
    /// Key 6: from the right (+X).
    Right,
    /// Key 7: isometric from the front-left corner.
    Iso,
}

impl StandardView {
    /// The view for a digit key as in Bambu Studio ('0'..'7').
    pub fn from_key(c: char) -> Option<Self> {
        Some(match c {
            '0' => Self::Default,
            '1' => Self::Top,
            '2' => Self::Bottom,
            '3' => Self::Front,
            '4' => Self::Rear,
            '5' => Self::Left,
            '6' => Self::Right,
            '7' => Self::Iso,
            _ => return None,
        })
    }

    /// Parse "top", "front", "iso", "plate"/"default", ...
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "default" | "plate" | "topfront" | "0" => Self::Default,
            "top" | "1" => Self::Top,
            "bottom" | "2" => Self::Bottom,
            "front" | "3" => Self::Front,
            "rear" | "back" | "4" => Self::Rear,
            "left" | "5" => Self::Left,
            "right" | "6" => Self::Right,
            "iso" | "7" => Self::Iso,
            _ => return None,
        })
    }
}

/// Default eye distance from the target (mm).
pub const DEFAULT_DISTANCE: f64 = 1000.0;
/// Margin of zoom-to-box (selection, objects).
pub const ZOOM_TO_BOX_MARGIN: f64 = 1.025;
/// Margin of the startup "zoom to bed" view.
pub const ZOOM_TO_BED_MARGIN: f64 = 2.0;
/// Margin of zoom-to-plate.
pub const ZOOM_TO_PLATE_MARGIN: f64 = 1.25;
/// Largest zoom (px/mm).
pub const MAX_ZOOM: f64 = 250.0;
/// One wheel notch changes the zoom by this fraction.
pub const ZOOM_UNIT: f64 = 0.1;
/// Orbit speed (the official "medium" rotate sensitivity).
pub const ROTATE_DEG_PER_PX: f64 = 0.4;
const FRUSTUM_MIN_Z_RANGE: f64 = 50.0;
const FRUSTUM_MIN_NEAR_Z: f64 = 100.0;
const FRUSTUM_Z_MARGIN: f64 = 10.0;

/// The canvas camera.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    /// Perspective or orthographic.
    pub projection: Projection,
    /// The point looked at (world, mm).
    pub target: DVec3,
    /// World → eye rotation.
    pub rotation: DQuat,
    /// Eye distance from the target (mm).
    pub distance: f64,
    /// Logical pixels per mm on the plane through the target.
    pub zoom: f64,
    /// Viewport size in logical pixels.
    pub viewport: [f64; 2],
    /// Bounds of everything visible (near/far planes, zoom limits); set it when the scene changes.
    pub scene_box: Option<Aabb>,
    /// Elevation in degrees (90 = looking straight down), kept for the orbit limits.
    pub zenith: f64,
}

impl Default for Camera {
    fn default() -> Self {
        let mut c = Self {
            projection: Projection::Perspective,
            target: DVec3::ZERO,
            rotation: DQuat::IDENTITY,
            distance: DEFAULT_DISTANCE,
            zoom: 1.0,
            viewport: [1280.0, 800.0],
            scene_box: None,
            zenith: 90.0,
        };
        c.select_view(StandardView::Default);
        c
    }
}

/// The matrices a frame was drawn with (wgpu clip space, depth 0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraMatrices {
    /// World → eye.
    pub view: DMat4,
    /// Eye → clip.
    pub proj: DMat4,
    /// World → clip.
    pub view_proj: DMat4,
    /// Eye position (world).
    pub eye: DVec3,
    /// Near plane distance.
    pub near: f64,
    /// Far plane distance.
    pub far: f64,
    /// Viewport size in logical pixels.
    pub viewport: [f64; 2],
}

impl CameraMatrices {
    /// `view_proj` as f32.
    pub fn view_proj_f32(&self) -> Mat4 {
        self.view_proj.as_mat4()
    }

    /// Project a world point to logical pixels (x, y) and depth (0 near .. 1 far).
    /// `None` when behind the eye.
    pub fn project(&self, p: DVec3) -> Option<(f64, f64, f64)> {
        let c = self.view_proj * DVec4::new(p.x, p.y, p.z, 1.0);
        if c.w <= 1e-9 {
            return None;
        }
        let n = c.truncate() / c.w;
        Some(((n.x + 1.0) * 0.5 * self.viewport[0], (1.0 - n.y) * 0.5 * self.viewport[1], n.z))
    }

    /// The world point at logical pixel (x, y) and NDC depth (0..1).
    pub fn unproject(&self, x: f64, y: f64, depth: f64) -> DVec3 {
        let ndc = DVec4::new(2.0 * x / self.viewport[0] - 1.0, 1.0 - 2.0 * y / self.viewport[1], depth, 1.0);
        let w = self.view_proj.inverse() * ndc;
        w.truncate() / w.w
    }

    /// The ray (origin, unit direction) through logical pixel (x, y).
    pub fn ray(&self, x: f64, y: f64) -> (DVec3, DVec3) {
        let a = self.unproject(x, y, 0.0);
        let b = self.unproject(x, y, 1.0);
        (a, (b - a).normalize())
    }
}

impl Camera {
    /// Eye → world rotation.
    fn inv_rot(&self) -> DQuat {
        self.rotation.conjugate()
    }

    /// Unit vector pointing right on screen (world).
    pub fn dir_right(&self) -> DVec3 {
        self.inv_rot() * DVec3::X
    }

    /// Unit vector pointing up on screen (world).
    pub fn dir_up(&self) -> DVec3 {
        self.inv_rot() * DVec3::Y
    }

    /// Unit view direction (world).
    pub fn dir_forward(&self) -> DVec3 {
        -(self.inv_rot() * DVec3::Z)
    }

    /// Eye position (world), before any near-plane adjustment.
    pub fn position(&self) -> DVec3 {
        self.target - self.distance * self.dir_forward()
    }

    /// Whether the camera looks down onto the bed (else the bed is seen from below).
    pub fn is_looking_downward(&self) -> bool {
        self.dir_forward().dot(DVec3::Z) < 0.0
    }

    /// Set the viewport size (logical pixels).
    pub fn set_viewport(&mut self, width: f64, height: f64) {
        self.viewport = [width.max(1.0), height.max(1.0)];
    }

    /// Orient the camera at `position` looking at `target` with `up`.
    pub fn look_at(&mut self, position: DVec3, target: DVec3, up: DVec3) {
        let unit_z = (position - target).normalize();
        let unit_x = up.cross(unit_z).normalize();
        let unit_y = unit_z.cross(unit_x).normalize();
        self.target = target;
        self.distance = (position - target).length();
        // Columns are the eye axes in world space: eye → world; its transpose is world → eye.
        self.rotation = DQuat::from_mat3(&DMat3::from_cols(unit_x, unit_y, unit_z).transpose()).normalize();
        self.update_zenith();
    }

    /// Switch to a standard view, keeping target and distance.
    pub fn select_view(&mut self, view: StandardView) {
        let (t, d) = (self.target, self.distance);
        match view {
            StandardView::Default => {
                self.look_at(t - 0.707 * d * DVec3::Y + 0.707 * d * DVec3::Z, t, DVec3::Y + DVec3::Z)
            }
            StandardView::Top => self.look_at(t + d * DVec3::Z, t, DVec3::Y),
            StandardView::Bottom => self.look_at(t - d * DVec3::Z, t, -DVec3::Y),
            StandardView::Front => self.look_at(t - d * DVec3::Y, t, DVec3::Z),
            StandardView::Rear => self.look_at(t + d * DVec3::Y, t, DVec3::Z),
            StandardView::Left => self.look_at(t - d * DVec3::X, t, DVec3::Z),
            StandardView::Right => self.look_at(t + d * DVec3::X, t, DVec3::Z),
            StandardView::Iso => {
                self.rotation = (DQuat::from_axis_angle(DVec3::X, (-45f64).to_radians())
                    * DQuat::from_axis_angle(DVec3::Z, 45f64.to_radians()))
                .normalize();
                self.update_zenith();
            }
        }
    }

    fn update_zenith(&mut self) {
        let c = (-self.dir_forward().dot(DVec3::Z)).clamp(-1.0, 1.0);
        self.zenith = (0.5 * std::f64::consts::PI - c.acos()).to_degrees();
    }

    /// Turntable rotation as the official `rotate_on_sphere_with_target`:
    /// `d_azimuth` around world Z, `d_zenith` around the screen's right axis,
    /// pivoting around `pivot` (default: the target).
    pub fn rotate_on_sphere(&mut self, d_azimuth: f64, mut d_zenith: f64, apply_limits: bool, pivot: Option<DVec3>) {
        let pivot = pivot.unwrap_or(self.target);
        self.zenith += d_zenith.to_degrees();
        if apply_limits {
            if self.zenith > 90.0 {
                d_zenith -= (self.zenith - 90.0).to_radians();
                self.zenith = 90.0;
            } else if self.zenith < -90.0 {
                d_zenith -= (self.zenith + 90.0).to_radians();
                self.zenith = -90.0;
            }
        }
        let eye = self.position();
        let q = self.rotation * (pivot - eye); // pivot in eye space, preserved
        let rot_z = DQuat::from_axis_angle(DVec3::Z, d_azimuth);
        let axis = rot_z.conjugate() * self.dir_right();
        let new_rot = (self.rotation * rot_z * DQuat::from_axis_angle(axis.normalize(), d_zenith)).normalize();
        let new_eye = pivot - new_rot.conjugate() * q;
        self.rotation = new_rot;
        self.target = new_eye + self.distance * self.dir_forward();
    }

    /// Orbit for a left-button drag of (dx, dy) logical pixels around `pivot`
    /// (the official app pivots on the selection's centre, else the current plate's centre).
    pub fn orbit_drag(&mut self, dx: f64, dy: f64, pivot: Option<DVec3>) {
        let r = ROTATE_DEG_PER_PX.to_radians();
        self.rotate_on_sphere(dx * r, dy * r, true, pivot);
    }

    /// Pan for a right/middle-button drag: the point under `from` follows the cursor to `to`
    /// (on the plane through the target facing the camera).
    pub fn pan_drag(&mut self, from: (f64, f64), to: (f64, f64)) {
        let m = self.matrices();
        let (Some(a), Some(b)) = (self.on_target_plane(&m, from), self.on_target_plane(&m, to)) else { return };
        self.set_target(self.target + a - b);
    }

    /// Pan by a screen delta in logical pixels (content moves with the delta).
    pub fn pan_pixels(&mut self, dx: f64, dy: f64) {
        let t = self.target - self.dir_right() * dx / self.zoom + self.dir_up() * dy / self.zoom;
        self.set_target(t);
    }

    fn on_target_plane(&self, m: &CameraMatrices, p: (f64, f64)) -> Option<DVec3> {
        let (o, d) = m.ray(p.0, p.1);
        let n = self.dir_forward();
        let den = d.dot(n);
        if den.abs() < 1e-12 {
            return None;
        }
        let t = (self.target - o).dot(n) / den;
        Some(o + d * t)
    }

    /// Move the target, kept within 3× the scene box like the official app.
    pub fn set_target(&mut self, t: DVec3) {
        self.target = match self.scene_box.filter(|b| !b.is_empty()) {
            Some(b) => {
                let c = DVec3::from(b.center().as_dvec3());
                let h = DVec3::from(b.size().as_dvec3()) * 1.5;
                t.clamp(c - h, c + h)
            }
            None => t,
        };
    }

    /// Smallest allowed zoom: a fifth of the zoom that fits the scene box.
    pub fn min_zoom(&self) -> f64 {
        self.scene_box.filter(|b| !b.is_empty()).map(|b| 0.2 * self.zoom_factor_for_box(&b, ZOOM_TO_BOX_MARGIN)).unwrap_or(0.0)
    }

    /// Set the zoom within the official limits.
    pub fn set_zoom(&mut self, zoom: f64) {
        let z = zoom.max(self.min_zoom()).min(MAX_ZOOM);
        if z.is_finite() && z > 0.0 {
            self.zoom = z;
        }
    }

    /// Wheel zoom by `notches` (positive zooms in), about the screen centre or,
    /// with `cursor`, keeping the point under the cursor in place.
    pub fn wheel_zoom(&mut self, notches: f64, cursor: Option<(f64, f64)>) {
        let target_zoom = self.zoom / (1.0 - notches.clamp(-4.0, 4.0) * ZOOM_UNIT);
        let old = self.zoom;
        match cursor.and_then(|c| self.on_target_plane(&self.matrices(), c)) {
            Some(anchor) => {
                let disp = anchor - self.target;
                self.set_zoom(target_zoom);
                self.target += disp * (1.0 - old / self.zoom);
            }
            None => self.set_zoom(target_zoom),
        }
    }

    /// The zoom that fits `b` in the viewport with `margin` (official `calc_zoom_to_bounding_box_factor`).
    pub fn zoom_factor_for_box(&self, b: &Aabb, margin: f64) -> f64 {
        let size = b.size();
        if size.max_element() <= 0.0 && size.min_element() <= 0.0 && size.length() == 0.0 {
            return -1.0;
        }
        let (right, up, fwd) = (self.dir_right(), self.dir_up(), self.dir_forward());
        let c = b.center().as_dvec3();
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for i in 0..8 {
            let v = DVec3::new(
                if i & 1 == 0 { b.min[0] } else { b.max[0] } as f64,
                if i & 2 == 0 { b.min[1] } else { b.max[1] } as f64,
                if i & 4 == 0 { b.min[2] } else { b.max[2] } as f64,
            );
            let p = v - c;
            let on = p - p.dot(fwd) * fwd;
            let (x, y) = (on.dot(right), on.dot(up));
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        let (dx, dy) = ((max_x - min_x) * margin, (max_y - min_y) * margin);
        if dx <= 0.0 && dy <= 0.0 {
            return -1.0;
        }
        let fx = if dx > 0.0 { self.viewport[0] / dx } else { f64::MAX };
        let fy = if dy > 0.0 { self.viewport[1] / dy } else { f64::MAX };
        fx.min(fy)
    }

    /// Centre on `b` and zoom to fit it (official `zoom_to_box`).
    pub fn zoom_to_box(&mut self, b: &Aabb, margin: f64) {
        if b.is_empty() {
            return;
        }
        let z = self.zoom_factor_for_box(b, margin);
        if z > 0.0 {
            self.zoom = z.min(MAX_ZOOM);
            self.target = b.center().as_dvec3();
        }
    }

    /// The startup view of a plate: default orientation, zoomed to the bed (margin 2.0).
    pub fn zoom_to_bed(&mut self, plate_volume: &Aabb) {
        let b = Aabb { min: [plate_volume.min[0], plate_volume.min[1], 0.0], max: [plate_volume.max[0], plate_volume.max[1], 0.0] };
        self.zoom_to_box(&b, ZOOM_TO_BED_MARGIN);
    }

    /// Zoom to a plate (official "zoom to plate", margin 1.25).
    pub fn zoom_to_plate(&mut self, plate_volume: &Aabb) {
        let b = Aabb { min: [plate_volume.min[0], plate_volume.min[1], 0.0], max: [plate_volume.max[0], plate_volume.max[1], 0.0] };
        self.zoom_to_box(&b, ZOOM_TO_PLATE_MARGIN);
    }

    /// A camera with the official default view of a plate in a viewport.
    pub fn for_plate(plate_volume: &Aabb, viewport: [f64; 2]) -> Self {
        let mut c = Self { viewport, ..Default::default() };
        c.target = plate_volume.center().as_dvec3();
        c.select_view(StandardView::Default);
        c.zoom_to_bed(plate_volume);
        c
    }

    /// Near/far for a box seen from the current orientation, and the eye distance actually used
    /// (moved back when the near plane would come closer than 100 mm, like the official app).
    fn frustum(&self, b: Option<Aabb>) -> (f64, f64, f64) {
        let mut distance = self.distance;
        let Some(b) = b.filter(|b| !b.is_empty()) else {
            return (distance * 0.1, distance * 10.0, distance);
        };
        let eye = self.target - distance * self.dir_forward();
        let (mut zmin, mut zmax) = (f64::MAX, f64::MIN);
        for i in 0..8 {
            let v = DVec3::new(
                if i & 1 == 0 { b.min[0] } else { b.max[0] } as f64,
                if i & 2 == 0 { b.min[1] } else { b.max[1] } as f64,
                if i & 4 == 0 { b.min[2] } else { b.max[2] } as f64,
            );
            let z = (self.rotation * (v - eye)).z;
            zmin = zmin.min(z);
            zmax = zmax.max(z);
        }
        let mut near = -zmax - FRUSTUM_Z_MARGIN;
        let mut far = -zmin + FRUSTUM_Z_MARGIN;
        if far - near < FRUSTUM_MIN_Z_RANGE {
            let mid = 0.5 * (near + far);
            near = mid - 0.5 * FRUSTUM_MIN_Z_RANGE;
            far = mid + 0.5 * FRUSTUM_MIN_Z_RANGE;
        }
        if near < FRUSTUM_MIN_NEAR_Z {
            let delta = FRUSTUM_MIN_NEAR_Z - near;
            distance += delta;
            near += delta;
            far += delta;
        }
        (near, far, distance)
    }

    /// The view and projection for the current viewport.
    pub fn matrices(&self) -> CameraMatrices {
        let (near, far, distance) = self.frustum(self.scene_box);
        let eye = self.target - distance * self.dir_forward();
        let view = DMat4::from_quat(self.rotation) * DMat4::from_translation(-eye);
        let inv_zoom = 1.0 / self.zoom.max(1e-9);
        let mut w = 0.5 * self.viewport[0] * inv_zoom;
        let mut h = 0.5 * self.viewport[1] * inv_zoom;
        let proj = match self.projection {
            Projection::Orthographic => DMat4::orthographic_rh(-w, w, -h, h, near, far),
            Projection::Perspective => {
                let scale = near / distance;
                w *= scale;
                h *= scale;
                DMat4::perspective_rh(2.0 * (h / near).atan(), w / h, near, far)
            }
        };
        CameraMatrices { view, proj, view_proj: proj * view, eye, near, far, viewport: self.viewport }
    }

    /// Vertical field of view in degrees (0 for orthographic).
    pub fn fov_deg(&self) -> f64 {
        match self.projection {
            Projection::Orthographic => 0.0,
            Projection::Perspective => 2.0 * (0.5 * self.viewport[1] / self.zoom / self.frustum(self.scene_box).2).atan().to_degrees(),
        }
    }

    /// Ray through a logical pixel.
    pub fn ray(&self, x: f64, y: f64) -> (DVec3, DVec3) {
        self.matrices().ray(x, y)
    }

    /// Project a world point to logical pixels and depth.
    pub fn project(&self, p: DVec3) -> Option<(f64, f64, f64)> {
        self.matrices().project(p)
    }

    /// Where the ray through a logical pixel meets the horizontal plane z = `z`
    /// (dragging objects on the bed).
    pub fn pixel_to_plane_z(&self, x: f64, y: f64, z: f64) -> Option<DVec3> {
        let (o, d) = self.ray(x, y);
        if d.z.abs() < 1e-12 {
            return None;
        }
        let t = (z - o.z) / d.z;
        (t > 0.0).then(|| o + d * t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_view_looks_from_front_above() {
        let c = Camera::default();
        let f = c.dir_forward();
        assert!((f - DVec3::new(0.0, 0.707, -0.707).normalize()).length() < 1e-3, "{f:?}");
        assert!((c.zenith - 45.0).abs() < 0.1);
    }

    #[test]
    fn iso_direction_matches_official() {
        let mut c = Camera::default();
        c.select_view(StandardView::Iso);
        let back = -c.dir_forward();
        assert!((back - DVec3::new(-0.5, -0.5, 2f64.sqrt() / 2.0)).length() < 1e-6, "{back:?}");
    }

    #[test]
    fn project_unproject_roundtrip_and_ray() {
        let b = Aabb { min: [0.0, 0.0, 0.0], max: [256.0, 256.0, 256.0] };
        let mut c = Camera::for_plate(&b, [800.0, 600.0]);
        c.scene_box = Some(b);
        let m = c.matrices();
        let p = DVec3::new(100.0, 50.0, 10.0);
        let (x, y, z) = m.project(p).unwrap();
        let q = m.unproject(x, y, z);
        assert!((p - q).length() < 1e-6);
        let hit = c.pixel_to_plane_z(x, y, 10.0).unwrap();
        assert!((hit - p).length() < 1e-6, "{hit:?}");
        // The plate centre is at the screen centre.
        let (cx, cy, _) = m.project(DVec3::new(128.0, 128.0, 0.0)).unwrap();
        assert!((cx - 400.0).abs() < 1e-6 && (cy - 300.0).abs() < 1e-6);
    }

    #[test]
    fn orbit_keeps_pivot_on_screen() {
        let mut c = Camera::default();
        c.target = DVec3::new(128.0, 128.0, 0.0);
        let pivot = DVec3::new(50.0, 60.0, 10.0);
        let before = c.project(pivot).unwrap();
        c.orbit_drag(30.0, 15.0, Some(pivot));
        let after = c.project(pivot).unwrap();
        assert!((before.0 - after.0).abs() < 1e-6 && (before.1 - after.1).abs() < 1e-6);
    }

    #[test]
    fn wheel_zoom_keeps_cursor_point() {
        let mut c = Camera::default();
        c.zoom = 2.0;
        let cur = (100.0, 120.0);
        let m = c.matrices();
        let a = c.on_target_plane(&m, cur).unwrap();
        c.wheel_zoom(1.0, Some(cur));
        let (x, y, _) = c.project(a).unwrap();
        assert!((x - cur.0).abs() < 1e-6 && (y - cur.1).abs() < 1e-6);
        assert!(c.zoom > 2.0);
    }
}
