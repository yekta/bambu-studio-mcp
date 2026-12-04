//! G-code preview data: a plain list of moves (filled by any G-code parser,
//! e.g. bambu-slicer's) and Bambu Studio's colour schemes.
//!
//! A move goes from the previous move's position to its own `position`.
//! Extrusions draw as lit boxes (the official diamond-section prisms), travels
//! and wipes as lines, retractions/seams/tool changes as dots.

use bambu_core::Aabb;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Move types, numbered like the official `EMoveType`.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MoveType {
    /// No movement.
    Noop = 0,
    /// Retraction (dot).
    Retract,
    /// Unretraction (dot).
    Unretract,
    /// Seam (dot).
    Seam,
    /// Tool (filament) change (dot).
    ToolChange,
    /// Colour change (dot).
    ColorChange,
    /// Pause (dot).
    PausePrint,
    /// Custom G-code (dot).
    CustomGCode,
    /// Travel (line).
    Travel,
    /// Wipe (yellow line).
    Wipe,
    /// Extrusion (box).
    #[default]
    Extrude,
}

/// Extrusion roles (features), numbered like the official `ExtrusionRole`.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ExtrusionRole {
    /// Unknown.
    #[default]
    None = 0,
    /// Inner wall.
    Perimeter,
    /// Outer wall.
    ExternalPerimeter,
    /// Overhang wall.
    OverhangPerimeter,
    /// Sparse infill.
    InternalInfill,
    /// Internal solid infill.
    SolidInfill,
    /// Floating vertical shell.
    FloatingVerticalShell,
    /// Top surface.
    TopSolidInfill,
    /// Bottom surface.
    BottomSurface,
    /// Ironing.
    Ironing,
    /// Bridge.
    BridgeInfill,
    /// Gap infill.
    GapFill,
    /// Skirt.
    Skirt,
    /// Brim.
    Brim,
    /// Support.
    SupportMaterial,
    /// Support interface.
    SupportMaterialInterface,
    /// Support transition.
    SupportTransition,
    /// Support ironing.
    SupportIroning,
    /// Prime tower.
    WipeTower,
    /// Custom.
    Custom,
    /// Flush.
    Flush,
}

impl ExtrusionRole {
    /// All roles in order.
    pub const ALL: [ExtrusionRole; 21] = [
        Self::None, Self::Perimeter, Self::ExternalPerimeter, Self::OverhangPerimeter, Self::InternalInfill,
        Self::SolidInfill, Self::FloatingVerticalShell, Self::TopSolidInfill, Self::BottomSurface, Self::Ironing,
        Self::BridgeInfill, Self::GapFill, Self::Skirt, Self::Brim, Self::SupportMaterial,
        Self::SupportMaterialInterface, Self::SupportTransition, Self::SupportIroning, Self::WipeTower, Self::Custom,
        Self::Flush,
    ];

    /// The role from its official number.
    pub fn from_u8(v: u8) -> Self {
        Self::ALL.get(v as usize).copied().unwrap_or(Self::None)
    }

    /// The label the official legend shows.
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Undefined",
            Self::Perimeter => "Inner wall",
            Self::ExternalPerimeter => "Outer wall",
            Self::OverhangPerimeter => "Overhang wall",
            Self::InternalInfill => "Sparse infill",
            Self::SolidInfill => "Internal solid infill",
            Self::FloatingVerticalShell => "Floating vertical shell",
            Self::TopSolidInfill => "Top surface",
            Self::BottomSurface => "Bottom surface",
            Self::Ironing => "Ironing",
            Self::BridgeInfill => "Bridge",
            Self::GapFill => "Gap infill",
            Self::Skirt => "Skirt",
            Self::Brim => "Brim",
            Self::SupportMaterial => "Support",
            Self::SupportMaterialInterface => "Support interface",
            Self::SupportTransition => "Support transition",
            Self::SupportIroning => "Support ironing",
            Self::WipeTower => "Prime tower",
            Self::Custom => "Custom",
            Self::Flush => "Flush",
        }
    }

    /// The official feature colour (`Extrusion_Role_Colors`).
    pub fn color(self) -> [f32; 4] {
        EXTRUSION_ROLE_COLORS[self as usize]
    }
}

/// `BaseRenderer::Extrusion_Role_Colors`.
pub const EXTRUSION_ROLE_COLORS: [[f32; 4]; 21] = [
    [0.90, 0.70, 0.70, 1.0],
    [1.00, 0.90, 0.30, 1.0],
    [1.00, 0.49, 0.22, 1.0],
    [0.12, 0.12, 1.00, 1.0],
    [0.69, 0.19, 0.16, 1.0],
    [0.59, 0.33, 0.80, 1.0],
    [0.90, 0.70, 0.70, 1.0],
    [0.94, 0.25, 0.25, 1.0],
    [0.40, 0.36, 0.78, 1.0],
    [1.00, 0.55, 0.41, 1.0],
    [0.30, 0.50, 0.73, 1.0],
    [1.00, 1.00, 1.00, 1.0],
    [0.00, 0.53, 0.43, 1.0],
    [0.00, 0.23, 0.43, 1.0],
    [0.00, 1.00, 0.00, 1.0],
    [0.00, 0.50, 0.00, 1.0],
    [0.00, 0.25, 0.00, 1.0],
    [0.60, 1.00, 0.60, 1.0],
    [0.70, 0.89, 0.67, 1.0],
    [0.37, 0.82, 0.58, 1.0],
    [0.85, 0.65, 0.95, 1.0],
];

/// `Options_Colors`: retractions, unretractions, seams, tool changes, colour changes, pauses, custom G-code.
pub const OPTIONS_COLORS: [[f32; 4]; 7] = [
    [0.803, 0.135, 0.839, 1.0],
    [0.287, 0.679, 0.810, 1.0],
    [0.900, 0.900, 0.900, 1.0],
    [0.758, 0.744, 0.389, 1.0],
    [0.856, 0.582, 0.546, 1.0],
    [0.322, 0.942, 0.512, 1.0],
    [0.886, 0.825, 0.262, 1.0],
];

/// `Travel_Colors`: move, extrude (z up), retract.
pub const TRAVEL_COLORS: [[f32; 4]; 3] = [[0.219, 0.282, 0.609, 1.0], [0.112, 0.422, 0.103, 1.0], [0.505, 0.064, 0.028, 1.0]];
/// `Wipe_Color`.
pub const WIPE_COLOR: [f32; 4] = [1.0, 1.0, 0.0, 1.0];
/// `Neutral_Color`: layers below the top one in "top layer only" mode.
pub const NEUTRAL_COLOR: [f32; 4] = [0.25, 0.25, 0.25, 1.0];

/// `Range_Colors` for the gradient schemes (low → high).
pub const RANGE_COLORS: [[u8; 3]; 10] = [
    [0xFF, 0x00, 0xFF],
    [0xFF, 0x55, 0xA9],
    [0xFE, 0x87, 0x78],
    [0xFF, 0xB8, 0x47],
    [0xFF, 0xD9, 0x25],
    [0xFF, 0xFF, 0x00],
    [0xD8, 0xFF, 0x00],
    [0xAD, 0xFF, 0x04],
    [0x76, 0xFF, 0x01],
    [0x00, 0xFF, 0x00],
];

/// One G-code move.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolpathMove {
    /// Move type.
    pub kind: MoveType,
    /// Feature (extrusions).
    pub role: ExtrusionRole,
    /// End position (mm, plate-local; the start is the previous move's end).
    pub position: [f32; 3],
    /// Extrusion width (mm).
    pub width: f32,
    /// Layer height (mm).
    pub height: f32,
    /// Speed (mm/s).
    pub feedrate: f32,
    /// Fan speed (%).
    pub fan_speed: f32,
    /// Nozzle temperature (°C).
    pub temperature: f32,
    /// Volumetric flow (mm³/s).
    pub volumetric_rate: f32,
    /// Time of the layer this move is in (s).
    pub layer_time: f32,
    /// Filament (1-based slot index into `Toolpaths::filament_colors` minus one; 0 = first).
    pub filament: u8,
    /// Extruder (nozzle) index.
    pub extruder: u8,
    /// Extruded length (negative = retraction) — picks the travel colour.
    pub delta_extruder: f32,
    /// Layer index (0-based). Filled by [`Toolpaths::new`] when all zero.
    pub layer: u32,
}

/// A whole G-code preview.
#[derive(Clone, Debug, Default)]
pub struct Toolpaths {
    /// Identity for GPU caching; change it when the moves change.
    pub id: u64,
    /// The moves in G-code order.
    pub moves: Vec<ToolpathMove>,
    /// Filament colours (RGBA 0..1), indexed by `ToolpathMove::filament`.
    pub filament_colors: Vec<[f32; 4]>,
    /// For each layer: [first move, last move] (inclusive).
    pub layers: Vec<[u32; 2]>,
    /// Z of each layer.
    pub layer_z: Vec<f32>,
    bounds: Aabb,
}

impl Toolpaths {
    /// Build from moves. When every move's `layer` is 0, layers are assigned
    /// from the extrusion heights (a new layer starts when an extrusion goes up).
    pub fn new(id: u64, mut moves: Vec<ToolpathMove>, filament_colors: Vec<[f32; 4]>) -> Self {
        if moves.iter().all(|m| m.layer == 0) {
            let mut layer = 0u32;
            let mut z = f32::NEG_INFINITY;
            let mut started = false;
            for m in &mut moves {
                if m.kind == MoveType::Extrude && m.width > 0.0 {
                    if m.position[2] > z + 1e-4 {
                        if started {
                            layer += 1;
                        }
                        z = m.position[2];
                        started = true;
                    }
                }
                m.layer = layer;
            }
        }
        let n_layers = moves.last().map(|m| m.layer as usize + 1).unwrap_or(0);
        let mut layers = vec![[u32::MAX, 0u32]; n_layers];
        let mut layer_z = vec![0f32; n_layers];
        let mut bounds = Aabb::default();
        for (i, m) in moves.iter().enumerate() {
            let l = &mut layers[m.layer as usize];
            l[0] = l[0].min(i as u32);
            l[1] = l[1].max(i as u32);
            if m.kind == MoveType::Extrude {
                layer_z[m.layer as usize] = layer_z[m.layer as usize].max(m.position[2]);
                bounds = bounds.union(&Aabb::from_points([glam::Vec3::from(m.position)]));
            }
        }
        for (i, l) in layers.iter_mut().enumerate() {
            if l[0] == u32::MAX {
                *l = if i > 0 { [l[1], l[1]] } else { [0, 0] };
            }
        }
        Self { id, moves, filament_colors, layers, layer_z, bounds }
    }

    /// Bounding box of the extrusions.
    pub fn bounds(&self) -> Aabb {
        self.bounds
    }

    /// Number of layers.
    pub fn layer_count(&self) -> u32 {
        self.layers.len() as u32
    }

    /// The value a gradient scheme colours by (None for non-gradient schemes).
    pub fn value(&self, m: &ToolpathMove, scheme: ColorScheme) -> Option<f32> {
        Some(match scheme {
            ColorScheme::Height => m.height,
            ColorScheme::Width => m.width,
            ColorScheme::Speed => m.feedrate,
            ColorScheme::FanSpeed => m.fan_speed,
            ColorScheme::Temperature => m.temperature,
            ColorScheme::VolumetricRate => m.volumetric_rate,
            ColorScheme::LayerTime | ColorScheme::LayerTimeLog => m.layer_time,
            _ => return None,
        })
    }

    /// Min/max of a gradient scheme's value over the extrusions.
    pub fn range(&self, scheme: ColorScheme) -> Option<(f32, f32)> {
        let mut r: Option<(f32, f32)> = None;
        for m in self.moves.iter().filter(|m| m.kind == MoveType::Extrude) {
            let v = self.value(m, scheme)?;
            r = Some(r.map_or((v, v), |(a, b)| (a.min(v), b.max(v))));
        }
        r
    }

    /// The colour of an extrusion move in a scheme (`range` from [`Self::range`]).
    pub fn extrusion_color(&self, m: &ToolpathMove, scheme: ColorScheme, range: Option<(f32, f32)>) -> [f32; 4] {
        match scheme {
            ColorScheme::FeatureType => m.role.color(),
            ColorScheme::Filament => self.filament_colors.get(m.filament as usize).copied().unwrap_or([0.5, 0.5, 0.5, 1.0]),
            ColorScheme::Extruder => {
                const EXTRUDER_COLORS: [[f32; 4]; 4] = [[0.0, 0.682, 0.259, 1.0], [0.18, 0.49, 0.89, 1.0], [0.95, 0.6, 0.1, 1.0], [0.8, 0.2, 0.6, 1.0]];
                EXTRUDER_COLORS[m.extruder as usize % 4]
            }
            _ => {
                let v = self.value(m, scheme).unwrap_or(0.0);
                let (lo, hi) = range.unwrap_or((v, v));
                range_color(v, lo, hi, scheme == ColorScheme::LayerTimeLog)
            }
        }
    }
}

/// Colour of `v` in [lo, hi] along `RANGE_COLORS` (official `Range::get_color_at`).
pub fn range_color(v: f32, lo: f32, hi: f32, log: bool) -> [f32; 4] {
    let n = RANGE_COLORS.len();
    let c = |i: usize| {
        let c = RANGE_COLORS[i.min(n - 1)];
        [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 1.0]
    };
    let (v, lo, hi) = if log { (v.max(1e-3).ln(), lo.max(1e-3).ln(), hi.max(1e-3).ln()) } else { (v, lo, hi) };
    if v >= hi {
        return c(n - 1);
    }
    if v <= lo || hi <= lo {
        return c(0);
    }
    let step = (hi - lo) / n as f32;
    let t = (v - lo) / step;
    let i = (t as usize).min(n - 1);
    let f = (t - i as f32).clamp(0.0, 1.0);
    let (a, b) = (c(i), c(i + 1));
    [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f, 1.0]
}

/// Preview colour schemes (the official "Color Scheme" combo).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ColorScheme {
    /// Line type (feature) colours.
    FeatureType,
    /// Layer height gradient.
    Height,
    /// Line width gradient.
    Width,
    /// Speed gradient.
    Speed,
    /// Fan speed gradient.
    FanSpeed,
    /// Temperature gradient.
    Temperature,
    /// Volumetric flow gradient.
    VolumetricRate,
    /// Layer time gradient.
    LayerTime,
    /// Layer time gradient, logarithmic.
    LayerTimeLog,
    /// Filament colours (the default after slicing).
    #[default]
    Filament,
    /// Extruder (nozzle).
    Extruder,
}

/// What part of a [`Toolpaths`] to show and how (the sliders and legend toggles).
#[derive(Clone, Debug)]
pub struct ToolpathView {
    /// The data.
    pub data: Arc<Toolpaths>,
    /// Colour scheme.
    pub scheme: ColorScheme,
    /// Fixed gradient range (else the data's min/max).
    pub range: Option<(f32, f32)>,
    /// Visible layers [first, last] inclusive (the vertical slider).
    pub layers: [u32; 2],
    /// Last visible move inside the top layer (the horizontal slider); `None` = all.
    pub sequential_end: Option<u32>,
    /// First visible move inside the top layer; `None` = layer start.
    pub sequential_start: Option<u32>,
    /// Lower layers in neutral grey.
    pub top_layer_only: bool,
    /// Show travel moves.
    pub show_travel: bool,
    /// Show wipe moves.
    pub show_wipe: bool,
    /// Show retraction dots.
    pub show_retractions: bool,
    /// Show unretraction dots.
    pub show_unretractions: bool,
    /// Show seam dots.
    pub show_seams: bool,
    /// Show tool change dots.
    pub show_tool_changes: bool,
    /// Draw the hotend marker at the last visible move.
    pub show_tool_marker: bool,
    /// Bit `r` hides extrusion role `r`.
    pub hidden_roles: u32,
    /// World offset (the plate origin).
    pub offset: [f32; 3],
}

impl ToolpathView {
    /// Everything visible with the official defaults (seams on, travel off).
    pub fn new(data: Arc<Toolpaths>) -> Self {
        let last = data.layer_count().saturating_sub(1);
        Self {
            data,
            scheme: ColorScheme::Filament,
            range: None,
            layers: [0, last],
            sequential_end: None,
            sequential_start: None,
            top_layer_only: false,
            show_travel: false,
            show_wipe: false,
            show_retractions: false,
            show_unretractions: false,
            show_seams: true,
            show_tool_changes: false,
            show_tool_marker: true,
            hidden_roles: 0,
            offset: [0.0; 3],
        }
    }

    /// The visible move ranges: lower layers [a, b) and the top layer's [c, d].
    pub fn visible_moves(&self) -> ([u32; 2], [u32; 2]) {
        let d = &self.data;
        if d.layers.is_empty() {
            return ([0, 0], [1, 0]);
        }
        let last = d.layers.len() as u32 - 1;
        let l0 = self.layers[0].min(last);
        let l1 = self.layers[1].clamp(l0, last);
        let a = d.layers[l0 as usize][0];
        let top = d.layers[l1 as usize];
        let c = self.sequential_start.map_or(top[0], |s| s.clamp(top[0], top[1]));
        let e = self.sequential_end.map_or(top[1], |s| s.clamp(top[0], top[1]));
        ([a, top[0]], [c, e])
    }

    /// Position of the tool at the last visible move (plate-local).
    pub fn tool_position(&self) -> Option<[f32; 3]> {
        let (_, top) = self.visible_moves();
        self.data.moves.get(top[1] as usize).map(|m| m.position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_are_assigned_from_heights() {
        let mk = |z: f32, kind| ToolpathMove { kind, position: [0.0, 0.0, z], width: 0.4, height: 0.2, ..Default::default() };
        let tp = Toolpaths::new(
            1,
            vec![mk(0.2, MoveType::Travel), mk(0.2, MoveType::Extrude), mk(0.2, MoveType::Extrude), mk(0.4, MoveType::Travel), mk(0.4, MoveType::Extrude)],
            vec![],
        );
        assert_eq!(tp.layers, vec![[0, 3], [4, 4]]);
        let mut v = ToolpathView::new(Arc::new(tp));
        assert_eq!(v.visible_moves(), ([0, 4], [4, 4]));
        v.layers = [0, 0];
        v.sequential_end = Some(1);
        assert_eq!(v.visible_moves(), ([0, 0], [0, 1]));
    }

    #[test]
    fn gradient_ends() {
        assert_eq!(range_color(0.0, 0.0, 10.0, false), [1.0, 0.0, 1.0, 1.0]);
        assert_eq!(range_color(10.0, 0.0, 10.0, false), [0.0, 1.0, 0.0, 1.0]);
    }
}
