//! Arrange: pack instances on plates, centred like the official arrange.
//!
//! A footprint-rectangle shelf packer (not the official libnest2d polygon
//! nesting): items are sorted by depth, packed in rows with `spacing` mm gaps,
//! and the packed cluster is centred on the plate (as the official arrange
//! centres its result). With `allow_rotation`, items are turned 90° so their
//! long side runs along X. Items that don't fit go to the next unlocked plate
//! (new plates are added when `allow_new_plates`). The bed's excluded area is
//! not considered (none on A1 / A1 mini).

use crate::project::{Id, Project, ProjectError};
use bambu_core::glam::{DMat4, DQuat, DVec2, DVec3};
use serde::{Deserialize, Serialize};

/// Arrange settings.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArrangeOptions {
    /// Gap between objects (mm). The app's default is 6 mm for FFF (0 = auto → 6).
    pub spacing: f64,
    /// Try rotating items by 90° around Z.
    pub allow_rotation: bool,
    /// Only arrange this plate (0-based); `None` = all unlocked plates.
    pub plate: Option<usize>,
    /// Create plates for items that don't fit.
    pub allow_new_plates: bool,
}

impl Default for ArrangeOptions {
    fn default() -> Self {
        ArrangeOptions { spacing: 6.0, allow_rotation: false, plate: None, allow_new_plates: true }
    }
}

/// Arrange the project's instances. Returns the ids of instances that could
/// not be placed (left where they were).
pub fn arrange(project: &mut Project, opts: &ArrangeOptions) -> Result<Vec<Id>, ProjectError> {
    if let Some(p) = opts.plate {
        if p >= project.plates.len() {
            return Err(ProjectError::PlateNotFound(p));
        }
    }
    let spacing = if opts.spacing <= 0.0 { 6.0 } else { opts.spacing };
    let plates: Vec<usize> = match opts.plate {
        Some(p) => vec![p],
        None => (0..project.plates.len()).filter(|&p| !project.plates[p].locked).collect(),
    };
    if plates.is_empty() {
        return Ok(vec![]);
    }
    let (bmin, bmax) = project.bed.bounds();
    let bed = bmax - bmin;
    // Items: (object idx, instance idx, footprint size, rotate).
    let mut items = vec![];
    for (oi, o) in project.objects.iter().enumerate() {
        for (ii, i) in o.instances.iter().enumerate() {
            if plates.contains(&i.plate) {
                let bb = o.instance_bbox(&i.matrix);
                if !bb.is_empty() {
                    let s = bb.size();
                    let mut size = DVec2::new(s.x as f64, s.y as f64);
                    // With rotation allowed, lay long sides along X (fewer, fuller shelves),
                    // unless that no longer fits the bed.
                    let rot = opts.allow_rotation && size.y > size.x && size.y <= bed.x && size.x <= bed.y;
                    if rot {
                        size = DVec2::new(size.y, size.x);
                    }
                    items.push((oi, ii, size, rot));
                }
            }
        }
    }
    // Tallest (Y) first for shelf packing, then widest.
    items.sort_by(|a, b| b.2.y.total_cmp(&a.2.y).then(b.2.x.total_cmp(&a.2.x)));
    let mut failed = vec![];
    // Shelf packing per plate: (plate, items placed with their offsets in the cluster).
    let mut target = plates.clone();
    let mut layouts: Vec<Vec<(usize, usize, DVec2, bool, DVec2)>> = vec![vec![]; target.len()];
    // Per-plate shelf state: (cursor x, shelf y, shelf height, cluster extent).
    let mut state: Vec<(f64, f64, f64)> = vec![(0.0, 0.0, 0.0); target.len()];
    for (oi, ii, size, rot) in items {
        if size.x > bed.x + 1e-9 || size.y > bed.y + 1e-9 {
            failed.push(project.objects[oi].instances[ii].id);
            continue;
        }
        let mut k = 0;
        loop {
            if k >= target.len() {
                if opts.allow_new_plates && opts.plate.is_none() {
                    target.push(project.add_plate());
                    layouts.push(vec![]);
                    state.push((0.0, 0.0, 0.0));
                } else {
                    failed.push(project.objects[oi].instances[ii].id);
                    break;
                }
            }
            let (x, y, h) = state[k];
            let gap = |v: f64| if v > 0.0 { spacing } else { 0.0 };
            // Same shelf?
            if x + gap(x) + size.x <= bed.x + 1e-9 && y + size.y <= bed.y + 1e-9 {
                let px = x + gap(x);
                layouts[k].push((oi, ii, size, rot, DVec2::new(px, y)));
                state[k] = (px + size.x, y, h.max(size.y));
                break;
            }
            // New shelf.
            let ny = y + h + gap(h);
            if h > 0.0 && ny + size.y <= bed.y + 1e-9 {
                layouts[k].push((oi, ii, size, rot, DVec2::new(0.0, ny)));
                state[k] = (size.x, ny, size.y);
                break;
            }
            k += 1;
        }
    }
    let center = project.bed.center();
    for (k, layout) in layouts.iter().enumerate() {
        if layout.is_empty() {
            continue;
        }
        // Centre the cluster on the plate.
        let mut lo = DVec2::splat(f64::MAX);
        let mut hi = DVec2::splat(f64::MIN);
        for (_, _, size, _, at) in layout {
            lo = lo.min(*at);
            hi = hi.max(*at + *size);
        }
        let shift = center - (lo + hi) * 0.5;
        for &(oi, ii, size, rot, at) in layout {
            let c = at + size * 0.5 + shift;
            let o = &mut project.objects[oi];
            let mut m = o.instances[ii].matrix;
            if rot {
                let bc = o.instance_bbox(&m).center().as_dvec3();
                m = DMat4::from_translation(bc) * DMat4::from_quat(DQuat::from_rotation_z(std::f64::consts::FRAC_PI_2)) * DMat4::from_translation(-bc) * m;
            }
            let bb = o.instance_bbox(&m);
            let bc = bb.center().as_dvec3();
            m = DMat4::from_translation(DVec3::new(c.x - bc.x, c.y - bc.y, -(bb.min[2] as f64))) * m;
            o.instances[ii].matrix = m;
            o.instances[ii].plate = target[k];
        }
    }
    // Drop trailing plates that ended up empty (only ones we may have added).
    let keep = plates.iter().max().map(|m| m + 1).unwrap_or(1);
    while project.plates.len() > keep && project.instances_on_plate(project.plates.len() - 1).is_empty() {
        project.plates.pop();
    }
    Ok(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::tests::cube;

    #[test]
    fn packs_and_overflows() {
        let mut p = Project::new();
        let a = p.add_object("a", cube([0.0; 3], [50.0, 50.0, 10.0]), 0).unwrap();
        arrange(&mut p, &ArrangeOptions::default()).unwrap();
        let bb = p.object(a).unwrap().instance_bbox(&p.object(a).unwrap().instances[0].matrix);
        assert!((bb.center().x - 128.0).abs() < 1e-3 && (bb.center().y - 128.0).abs() < 1e-3);
        p.add_instances(a, 11).unwrap();
        let failed = arrange(&mut p, &ArrangeOptions::default()).unwrap();
        assert!(failed.is_empty());
        assert!(p.check_placement().is_empty(), "{:?}", p.check_placement());
        // 16 fit on a 256 plate with 6 mm gaps (4x4 of 56) → 12 stay on one plate.
        assert_eq!(p.plates.len(), 1);
        p.add_instances(a, 8).unwrap();
        arrange(&mut p, &ArrangeOptions::default()).unwrap();
        assert_eq!(p.plates.len(), 2);
        assert!(p.check_placement().is_empty());
        // No overlaps on each plate.
        for pl in 0..p.plates.len() {
            let boxes: Vec<_> = p.instances_on_plate(pl).iter().map(|&(oi, ii)| p.objects[oi].instance_bbox(&p.objects[oi].instances[ii].matrix)).collect();
            for i in 0..boxes.len() {
                for j in i + 1..boxes.len() {
                    let (x, y) = (&boxes[i], &boxes[j]);
                    let overlap = x.min[0] < y.max[0] && x.max[0] > y.min[0] && x.min[1] < y.max[1] && x.max[1] > y.min[1];
                    assert!(!overlap);
                }
            }
        }
        let big = p.add_object("big", cube([0.0; 3], [300.0, 10.0, 10.0]), 0).unwrap();
        let failed = arrange(&mut p, &ArrangeOptions::default()).unwrap();
        assert_eq!(failed, vec![p.object(big).unwrap().instances[0].id]);
    }
}
