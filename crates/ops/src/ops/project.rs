//! Project, objects, plates, slicing, export and the 3D view: run in the app.
use crate::registry::{Field, Mode, Op, in_app, opt, req};
use serde_json::json;

fn app_op(group: &'static str, verb: &'static str, summary: &'static str, description: &'static str, fields: Vec<Field>, mutates: bool, destructive: bool) -> Op {
    Op { group, verb, summary, description, fields, mutates, destructive, mode: Mode::App, run: in_app }
}

fn id() -> Field {
    req("id", json!({"type": "integer", "minimum": 0}), "Object id from project_objects.")
}

fn xyz(desc: &'static str) -> serde_json::Value {
    let _ = desc;
    json!({"type": "object", "properties": {"x": {"type": "number"}, "y": {"type": "number"}, "z": {"type": "number"}}})
}

pub fn ops() -> Vec<Op> {
    vec![
        // ---------------------------------------------------------------- project
        app_op("project", "new", "Start a new empty project (File › New Project)", "Unsaved changes are lost: pass confirm=true when app_status shows unsaved_changes.", vec![opt("confirm", json!({"type": "boolean"}), "Discard unsaved changes."), opt("discard_preset_changes", json!({"type": "boolean"}), "Also drop unsaved preset/setting edits (default: keep them).")], true, false),
        app_op("project", "open", "Open a .3mf project with its plates, objects and settings", "Replaces the current project (confirm=true if it has unsaved changes). For adding models to the current plate use project_import.", vec![req("path", json!({"type": "string"}), "Path to a .3mf (~ allowed)."), opt("confirm", json!({"type": "boolean"}), "Discard unsaved changes.")], true, false),
        app_op("project", "save", "Save the project (.3mf with plates, objects and settings)", "Without `path`, saves to the project's file (fails if it has none yet: give a path, like Save As).", vec![opt("path", json!({"type": "string"}), "Save As this .3mf path."), opt("overwrite", json!({"type": "boolean"}), "Replace an existing file (default false: refuses).")], true, false),
        app_op(
            "project",
            "import",
            "Add model files to the plate (STL, 3MF, STEP, OBJ, AMF, SVG)",
            "Like dragging files onto the plate: each file becomes one object (a multi-part 3MF keeps its parts), placed on the current plate. Returns the new objects with their ids, sizes and plates. A Bambu project 3MF with settings is better opened with project_open.",
            vec![req("paths", json!({"type": "array", "items": {"type": "string"}}), "Model file paths (~ allowed).")],
            true,
            false,
        ),
        app_op("project", "export", "Export models: a 3MF project, a generic 3MF, one STL or one STL per object", "", vec![req("format", json!({"type": "string", "enum": ["3mf", "generic_3mf", "stl", "stls"]}), "What to write."), req("path", json!({"type": "string"}), "File path (a folder for stls)."), opt("plate", json!({"type": "integer"}), "Only this plate (0-based)."), opt("overwrite", json!({"type": "boolean"}), "Replace an existing file (default false: refuses).")], false, false),
        app_op(
            "project",
            "objects",
            "List the plates and the objects on them (ids, positions, sizes, filaments, problems)",
            "Each object: id (use it in the object_* tools), name, plate, position [x,y,z] in plate mm (x,y = bounding-box centre, z = bottom), rotation_deg, scale, size_mm, filament slot, parts, printable, outside_plate (true when it overhangs the plate edge: arrange or move it), triangles. Also the selection and the filament slots.",
            vec![],
            false,
            false,
        ),
        app_op("undo", "", "Undo the last change (Ctrl+Z)", "", vec![], true, false),
        app_op("redo", "", "Redo (Ctrl+Shift+Z)", "", vec![], true, false),
        // ---------------------------------------------------------------- objects
        app_op("object", "select", "Select objects (what the canvas highlights)", "", vec![opt("ids", json!({"type": "array", "items": {"type": "integer"}}), "Object ids."), opt("all", json!({"type": "boolean"}), "Select everything."), opt("none", json!({"type": "boolean"}), "Clear the selection."), opt("id", json!({"type": "integer"}), "One object id.")], true, false),
        app_op("object", "delete", "Delete objects", "Deleting all objects (all=true) needs confirm=true.", vec![opt("ids", json!({"type": "array", "items": {"type": "integer"}}), "Object ids."), opt("all", json!({"type": "boolean"}), "Delete every object."), opt("confirm", json!({"type": "boolean"}), "Required with all."), opt("id", json!({"type": "integer"}), "One object id.")], true, true),
        app_op(
            "object",
            "transform",
            "Move, rotate or scale an object (the Move / Rotate / Scale gizmos and the Object manipulation panel)",
            "Units: mm and degrees, plate coordinates (origin at the plate's front-left corner; the A1 plate is 256x256, the A1 mini 180x180). position sets the bounding-box centre x,y (and bottom z); move adds an offset; rotation_deg sets absolute rotation, rotate_deg rotates by; scale_percent scales uniformly (100 = original), scale sets per-axis factors, size_mm sets the size (uniform unless uniform=false). The object is dropped onto the bed after rotating, as in the app. Returns the object's new placement.",
            vec![
                id(),
                opt("position", xyz("mm"), "{x, y, z?}: where to put it (mm, plate coordinates)."),
                opt("move", xyz("mm"), "{x?, y?, z?}: offset in mm."),
                opt("rotation_deg", xyz("deg"), "{x?, y?, z?}: absolute rotation."),
                opt("rotate_deg", xyz("deg"), "{x?, y?, z?}: rotate by."),
                opt("scale_percent", json!({"type": "number"}), "Uniform scale, 100 = original size."),
                opt("scale", xyz(""), "{x?, y?, z?}: scale factors (1 = original)."),
                opt("size_mm", xyz("mm"), "{x?, y?, z?}: target size in mm."),
                opt("uniform", json!({"type": "boolean"}), "Keep proportions when sizing (default true)."),
            ],
            true,
            false,
        ),
        app_op("object", "clone", "Make copies of an object (Clone, Ctrl+K)", "The copies are placed next to it; arrange afterwards to tidy up.", vec![id(), req("count", json!({"type": "integer", "minimum": 1}), "How many copies.")], true, false),
        app_op("object", "rename", "Rename an object", "", vec![id(), req("name", json!({"type": "string"}), "New name.")], true, false),
        app_op("object", "mirror", "Mirror an object along an axis", "", vec![id(), req("axis", json!({"type": "string", "enum": ["x", "y", "z"]}), "Axis.")], true, false),
        app_op("object", "split", "Split an object into separate objects or into parts", "Works on models whose shells don't touch.", vec![id(), req("to", json!({"type": "string", "enum": ["objects", "parts"]}), "Separate objects or parts of one object.")], true, false),
        app_op("object", "add_shape", "Add a primitive shape (Add Primitive menu): cube, cylinder, sphere, cone, disc, torus…", "", vec![req("shape", json!({"type": "string", "enum": ["cube", "cylinder", "sphere", "cone", "disc", "torus", "hexagonal_prism", "rounded_rectangle", "teardrop", "bambu_cube", "3dbenchy"]}), "Primitive to add."), opt("size_mm", json!({"type": ["number", "object"]}), "Largest dimension (number) or {x,y,z}."), opt("uniform", json!({"type": "boolean"}), "Keep proportions when sizing (default true).")], true, false),
        app_op(
            "object",
            "add_part",
            "Add a modifier, negative part, support blocker/enforcer or extra part inside an object",
            "Same as the object list's right-click Add Modifier / Add Negative Part / Add Support Blocker / Add Support Enforcer. A modifier is an invisible volume whose own settings apply to the region it covers: add one, then give it settings with object_settings_set {id, part, values} (e.g. sparse_infill_density \"80%\" just there). A negative part subtracts its shape. Support blockers/enforcers stop or force supports where they sit. The part appears at the object's front-left corner; size_mm sets its size (a number = largest dimension, or {x,y,z}), offset_mm moves it relative to there. Returns the new part's index (see parts in project_objects).",
            vec![
                id(),
                opt("kind", json!({"type": "string", "enum": ["modifier", "negative_part", "support_blocker", "support_enforcer", "part"]}), "What to add (default modifier)."),
                opt("shape", json!({"type": "string", "enum": ["cube", "cylinder", "sphere", "slab", "cone", "hexagonal_prism"]}), "Shape (default cube)."),
                opt("size_mm", json!({"type": ["number", "object"]}), "Largest dimension (number) or {x,y,z} in mm."),
                opt("offset_mm", xyz("mm"), "{x?,y?,z?}: move it from where it was placed, in mm."),
            ],
            true,
            false,
        ),
        app_op("object", "remove_part", "Remove a part, modifier, negative part or support blocker/enforcer from an object", "", vec![id(), req("part", json!({"type": "integer", "minimum": 0}), "Part index (parts in project_objects).")], true, false),
        app_op("object", "set_filament", "Print an object (or one of its parts) with a filament slot", "Slots come from filament_list (1-based); add slots with filament_add.", vec![id(), req("slot", json!({"type": "integer", "minimum": 1}), "Filament slot."), opt("part", json!({"type": "integer"}), "Part index within the object.")], true, false),
        app_op(
            "object",
            "settings_set",
            "Per-object settings (the object list's \"Add settings\"): e.g. more walls or infill for one object",
            "values maps option keys to values, as settings_set; only per-object options are allowed (settings_search shows per_object).",
            vec![id(), req("values", json!({"type": "object"}), "{key: value}."), opt("part", json!({"type": "integer", "minimum": 0}), "Give the settings to one part/modifier of the object instead of the whole object.")],
            true,
            false,
        ),
        app_op("object", "settings_reset", "Remove per-object setting overrides", "", vec![id(), opt("keys", json!({"type": "array", "items": {"type": "string"}}), "Keys (default all).")], true, false),
        app_op("object", "move_to_plate", "Move an object to another plate", "", vec![id(), req("plate", json!({"type": "integer", "minimum": 0}), "Plate index (0-based).")], true, false),
        app_op("object", "lay_on_face", "Lay an object flat on its largest flat face (Lay on face, auto)", "", vec![id()], true, false),
        // ---------------------------------------------------------------- plates
        app_op("arrange", "", "Arrange objects on the plates (A / Shift+A)", "Packs the objects without overlaps, like the toolbar's Arrange. Without `plate`, arranges all plates (objects that don't fit go to new plates).", vec![opt("plate", json!({"type": "integer"}), "Only this plate."), opt("spacing_mm", json!({"type": "number"}), "Gap between objects."), opt("allow_rotation", json!({"type": "boolean"}), "Rotate around Z to fit more."), opt("timeout_s", json!({"type": "integer"}), "Max wait in seconds.")], true, false),
        app_op("orient", "", "Auto-orient objects for printing (fewest overhangs, best bed contact)", "", vec![opt("ids", json!({"type": "array", "items": {"type": "integer"}}), "Objects (default: selection, else all)."), opt("plate", json!({"type": "integer"}), "Orient every object on this plate."), opt("timeout_s", json!({"type": "integer"}), "Max wait in seconds.")], true, false),
        app_op("plate", "add", "Add an empty plate", "", vec![], true, false),
        app_op("plate", "delete", "Delete a plate and its objects", "", vec![req("plate", json!({"type": "integer"}), "Plate index."), opt("confirm", json!({"type": "boolean"}), "Required when it has objects.")], true, true),
        app_op("plate", "select", "Make a plate the current one (what slice and print use by default)", "", vec![req("plate", json!({"type": "integer"}), "Plate index.")], true, false),
        app_op(
            "plate",
            "settings",
            "A plate's name, plate type, print sequence and lock (the plate's settings icon)",
            "bed_type must match the physical plate on the printer: Textured PEI Plate, Cool Plate, Engineering Plate, High Temp Plate, Supertack Plate (as the printer supports). Without other args returns the current settings.",
            vec![req("plate", json!({"type": "integer"}), "Plate index."), opt("name", json!({"type": "string"}), "Name."), opt("bed_type", json!({"type": "string", "enum": ["cool_plate", "engineering_plate", "high_temp_plate", "textured_pei_plate", "supertack_plate"]}), "Plate type (must match the physical plate)."), opt("print_sequence", json!({"type": "string", "enum": ["by_layer", "by_object"]}), "Print sequence."), opt("locked", json!({"type": "boolean"}), "Lock (arrange skips it).")],
            true,
            false,
        ),
        // ---------------------------------------------------------------- presets
        app_op("preset", "save", "Save the current edits of a preset as a user preset (synced to the Bambu cloud when signed in)", "", vec![req("kind", json!({"type": "string", "enum": ["printer", "filament", "process"]}), "Which."), req("name", json!({"type": "string"}), "New preset name."), opt("slot", json!({"type": "integer"}), "Filament slot for kind=filament.")], true, false),
        // ---------------------------------------------------------------- slicing
        app_op(
            "slice",
            "",
            "Slice a plate (or all) and wait for the result: print time, filament use, warnings",
            "Like the Slice plate button. Returns per plate: print_time_s (with prepare time), filament per slot (length_m, weight_g, cost), layers, and the app's warnings/errors (e.g. objects off the plate, filament/temperature conflicts). Errors mean it can't be printed as is.",
            vec![opt("plate", json!({"type": ["integer", "string"]}), "Plate index (0-based) or \"all\"; default the current plate."), opt("wait", json!({"type": "boolean"}), "Wait for the result (default true)."), opt("timeout_s", json!({"type": "integer"}), "Max wait (default 600).")],
            true,
            false,
        ),
        app_op("slice", "result", "The last slicing result of a plate (or tell it isn't sliced)", "", vec![opt("plate", json!({"type": "integer"}), "Plate index.")], false, false),
        // ---------------------------------------------------------------- export
        app_op("export", "gcode", "Export the sliced plate's G-code", "Slice first (slice).", vec![req("path", json!({"type": "string"}), "Output .gcode path."), opt("plate", json!({"type": "integer"}), "Plate index."), opt("overwrite", json!({"type": "boolean"}), "Replace an existing file (default false: refuses)."), opt("timeout_s", json!({"type": "integer"}), "Max wait in seconds.")], false, false),
        app_op("export", "sliced_3mf", "Export the sliced plate(s) as .gcode.3mf (what a printer receives)", "", vec![req("path", json!({"type": "string"}), "Output .gcode.3mf path."), opt("plate", json!({"type": ["integer", "string"]}), "Plate index or \"all\"."), opt("overwrite", json!({"type": "boolean"}), "Replace an existing file (default false: refuses).")], false, false),
        // ---------------------------------------------------------------- view
        app_op("view", "camera", "Point the 3D view: iso, top, bottom, front, rear, left, right", "", vec![req("view", json!({"type": "string", "enum": ["iso", "top", "bottom", "front", "rear", "left", "right"]}), "View."), opt("fit", json!({"type": "boolean"}), "Zoom to fit the objects.")], true, false),
        app_op("view", "render", "A picture of a plate (PNG): check placement and orientation", "Renders the plate's objects like the plate thumbnail. ui_screenshot shows the whole window instead.", vec![opt("plate", json!({"type": "integer"}), "Plate index (default current)."), opt("view", json!({"type": "string"}), "iso (default), top, front, ..."), opt("width", json!({"type": "integer"}), "Pixels (default 768)."), opt("height", json!({"type": "integer"}), "Pixels (default 768).")], false, false),
    ]
}
