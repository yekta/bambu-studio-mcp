//! Surface painting (support / seam / color / fuzzy skin), variable layer height and height range
//! modifiers: run in the app (AgentToolsPaint.cpp). Agents can't drag a brush, so painting is
//! semantic: a region (box, sphere, z range, overhang angle, facing direction or everything) is
//! painted onto the same data the app's painting tools write.
use crate::registry::{Field, Mode, Op, in_app, opt, req};
use serde_json::json;

fn app_op(group: &'static str, verb: &'static str, summary: &'static str, description: &'static str, fields: Vec<Field>, mutates: bool) -> Op {
    Op { group, verb, summary, description, fields, mutates, destructive: false, mode: Mode::App, run: in_app }
}

fn id() -> Field {
    req("id", json!({"type": "integer", "minimum": 0}), "Object id from project_objects.")
}

fn part() -> Field {
    opt("part", json!({"type": "integer", "minimum": 0}), "Only this printable part of the object (index in project_objects' parts); default every printable part.")
}

fn xyz_array() -> serde_json::Value {
    json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3})
}

fn region_schema() -> serde_json::Value {
    json!({
        "oneOf": [
            {"type": "string", "enum": ["all"]},
            {
                "type": "object",
                "properties": {
                    "all": {"type": "boolean", "description": "The whole surface."},
                    "box": {"type": "object", "properties": {"min": xyz_array(), "max": xyz_array()}, "required": ["min", "max"], "description": "Axis-aligned box in plate mm."},
                    "sphere": {"type": "object", "properties": {"center": xyz_array(), "radius": {"type": "number", "exclusiveMinimum": 0}}, "required": ["center", "radius"], "description": "Ball in plate mm."},
                    "z_range": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2, "description": "[lo, hi] mm above the plate."},
                    "overhang_deg": {"type": "number", "exclusiveMinimum": 0, "maximum": 90, "description": "Downward-facing facets whose slope is below N degrees from horizontal (normal within N° of straight down): the support painting tool's 'paint by angle' / support_threshold_angle rule. Faces lying on the plate are skipped."},
                    "normal": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "Facets facing this direction (plate axes: +x right, +y back, +z up), within max_angle_deg."},
                    "max_angle_deg": {"type": "number", "minimum": 0, "maximum": 180, "description": "Cone half-angle for normal (default 30)."}
                },
                "additionalProperties": false
            }
        ]
    })
}

pub fn ops() -> Vec<Op> {
    vec![
        // ---------------------------------------------------------------- painting
        app_op(
            "object",
            "paint",
            "Paint supports, seams, colors or fuzzy skin onto a region of an object's surface",
            "The same paint the Support painting, Seam painting, Color painting and Fuzzy skin tools put on the model, applied to a region instead of brush strokes. kind: support_enforce (force support under that surface) / support_block (no support there) / seam_enforce (put the wall seam there) / seam_block (keep the seam away) / color (print that surface with filament `slot`, the multi-color painting) / fuzzy_skin (rough textured walls there). \
region (coordinates in plate mm, as bbox_min / bbox_max in project_objects; several keys = their intersection): \"all\"; {box:{min:[x,y,z],max:[x,y,z]}}; {sphere:{center:[x,y,z],radius}}; {z_range:[lo,hi]}; {overhang_deg:N} (overhangs, as the support tool's paint-by-angle with threshold N); {normal:[x,y,z], max_angle_deg?} (facets facing a direction: [0,0,1] = top surfaces, [0,1,0] = back side, a good place for a seam). \
Box, sphere and z_range edges are refined down to resolution_mm like a fine brush; overhang and normal pick whole facets. erase=true removes that paint layer (support, seam, color or fuzzy skin) inside the region instead. Painting adds to what is already there and is one undo step. \
Returns changed, facets touched per part, and paint: the object's painted area (mm²) and leaf facet counts per kind (color per slot) next to its surface_mm2. Slice to see the effect: support under enforced areas, filament grams per slot for color, the seam position in the G-code. Notes: painted supports (enforce and block) only act with enable_support on (settings_set); support_type normal(manual) / tree(manual) puts support only where enforced, the auto types add it to all overhangs except blocked ones; fuzzy skin needs fuzzy_skin other than disabled_fuzzy; color needs at least two filament slots (filament_add).",
            vec![
                id(),
                req("kind", json!({"type": "string", "enum": ["support_enforce", "support_block", "seam_enforce", "seam_block", "color", "fuzzy_skin"]}), "What to paint."),
                req("region", region_schema(), "Where: \"all\", {box}, {sphere}, {z_range}, {overhang_deg}, {normal, max_angle_deg}; keys combine as an intersection."),
                opt("slot", json!({"type": "integer", "minimum": 1}), "Filament slot (1-based, filament_list) for kind=color."),
                opt("erase", json!({"type": "boolean"}), "Remove this kind's paint layer in the region instead of painting (default false)."),
                part(),
                opt("resolution_mm", json!({"type": "number", "minimum": 0.05, "maximum": 10}), "Smallest triangle edge when refining region edges (default 0.4 mm)."),
            ],
            true,
        ),
        app_op(
            "object",
            "paint_clear",
            "Remove painting from an object (all kinds, or one: support, seam, color, fuzzy_skin)",
            "Like the object list's Remove support / color / fuzzy skin painting. kind support_enforce/support_block clear the whole support layer (both), likewise for seam. One undo step. Returns the remaining paint summary.",
            vec![
                id(),
                opt("kind", json!({"type": "string", "enum": ["all", "support", "seam", "color", "fuzzy_skin", "support_enforce", "support_block", "seam_enforce", "seam_block"]}), "Which paint (default all)."),
                part(),
            ],
            true,
        ),
        app_op(
            "object",
            "paint_info",
            "How much of an object is painted, per kind (support, seam, color slots, fuzzy skin)",
            "Returns paint: surface_mm2 and, per kind, area_mm2 and leaf facet count; color lists slots.",
            vec![id()],
            false,
        ),
        // ---------------------------------------------------------------- variable layer height
        app_op(
            "layer",
            "height_adaptive",
            "Variable layer height: adapt layer heights to the shape (thin layers on curves, thick on walls)",
            "The Variable layer height tool's Adaptive button. quality is its slider, 0..1: lower = finer layers and smoother curved surfaces, higher = faster print (default 0.5). Layer heights stay within the printer's min/max layer height. Replaces the object's profile; one undo step. Returns the profile summary: layer_count (object layers as slicing will make them), min/max/mean layer height, allowed_range, and profile [[z, height]] points. Slice to see time and layers.",
            vec![id(), opt("quality", json!({"type": "number", "minimum": 0, "maximum": 1}), "0 = finest .. 1 = fastest (default 0.5).")],
            true,
        ),
        app_op(
            "layer",
            "height_smooth",
            "Variable layer height: smooth the object's layer height profile",
            "The Variable layer height tool's Smooth button: evens out abrupt changes. radius 1..10 (default 5) is how many layers it averages over; keep_min keeps the thinnest layers. Returns the profile summary as layer_height_adaptive.",
            vec![id(), opt("radius", json!({"type": "integer", "minimum": 1, "maximum": 10}), "Smoothing radius in layers (default 5)."), opt("keep_min", json!({"type": "boolean"}), "Keep minimum layer heights (default false).")],
            true,
        ),
        app_op(
            "layer",
            "height_reset",
            "Variable layer height: back to the uniform layer height of the settings",
            "The Variable layer height tool's Reset button. Height range modifiers (object_add_height_range) still apply. Returns the profile summary.",
            vec![id()],
            true,
        ),
        app_op(
            "layer",
            "height_info",
            "An object's layer heights: variable profile, layer count, min/max height, height ranges",
            "Read only. Same summary as layer_height_adaptive plus the object's height_ranges.",
            vec![id()],
            false,
        ),
        // ---------------------------------------------------------------- height range modifiers
        app_op(
            "object",
            "add_height_range",
            "Different settings for a band of heights of an object (Height range modifier), e.g. finer layers or more walls between two Zs",
            "The object list's Height range modifier. z_from/z_to are mm above the plate. values: layer_height and per-part process settings (wall_loops, sparse_infill_density, sparse_infill_pattern, speeds, ...) as in settings_set, plus extruder (the band's filament slot, 0 = the object's). The range gets the object's layer height by default. Ranges can't overlap; giving exactly an existing range's z_from/z_to updates its settings. One undo step. Returns the range and all of the object's height_ranges.",
            vec![
                id(),
                req("z_from", json!({"type": "number", "minimum": 0}), "Bottom of the band, mm above the plate."),
                req("z_to", json!({"type": "number", "exclusiveMinimum": 0}), "Top of the band, mm."),
                opt("values", json!({"type": "object"}), "{key: value}: layer_height, extruder and per-part process settings for the band."),
            ],
            true,
        ),
        app_op(
            "object",
            "remove_height_range",
            "Remove a height range modifier (or all of them) from an object",
            "Give the range's z_from and z_to (from object_height_ranges), or all=true. Returns the remaining height_ranges.",
            vec![
                id(),
                opt("z_from", json!({"type": "number"}), "The range's bottom (mm)."),
                opt("z_to", json!({"type": "number"}), "The range's top (mm)."),
                opt("all", json!({"type": "boolean"}), "Remove every height range of the object."),
            ],
            true,
        ),
        app_op("object", "height_ranges", "List an object's height range modifiers and their settings", "Each: z_from, z_to (mm), filament (0 = the object's), values.", vec![id()], false),
    ]
}
