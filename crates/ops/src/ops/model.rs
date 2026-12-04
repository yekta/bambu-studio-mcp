//! Agent tools: model editing in the app (Prepare tab gizmos): Cut, Mesh boolean, Text, Simplify,
//! Measure, Brim ears, SVG import, Assemble. Each op forwards to the app's tool of the same name
//! (Mode::App), which runs the same code as the gizmo, so the window updates and Undo works.
//! Coordinates are plate mm: origin at the plate's front-left corner, x right, y back, z up from the bed.
use crate::registry::{Field, Mode, Op, in_app, opt, req};
use serde_json::json;

fn app_op(group: &'static str, verb: &'static str, summary: &'static str, description: &'static str, fields: Vec<Field>, mutates: bool, destructive: bool) -> Op {
    Op { group, verb, summary, description, fields, mutates, destructive, mode: Mode::App, run: in_app }
}

fn id() -> Field {
    req("id", json!({"type": "integer", "minimum": 0}), "Object id from project_objects.")
}

fn point() -> serde_json::Value {
    json!({"oneOf": [
        {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
        {"type": "object", "properties": {"x": {"type": "number"}, "y": {"type": "number"}, "z": {"type": "number"}}}
    ]})
}

fn face() -> serde_json::Value {
    json!({"type": "string", "enum": ["top", "bottom", "front", "back", "left", "right"]})
}

fn feature() -> serde_json::Value {
    json!({
        "type": "object",
        "required": ["id"],
        "properties": {
            "id": {"type": "integer", "minimum": 0, "description": "Object id."},
            "face": {"type": "string", "enum": ["top", "bottom", "front", "back", "left", "right", "largest"], "description": "The outermost flat face on that side (front = -y), or the largest flat face."},
            "point": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "[x,y,z] plate mm on or near the surface: the feature there."},
            "feature": {"type": "string", "enum": ["auto", "face", "edge", "vertex", "circle"], "description": "With point: what to pick (default auto = what the Measure tool would highlight there)."}
        }
    })
}

pub fn ops() -> Vec<Op> {
    vec![
        // ---------------------------------------------------------------- cut
        app_op(
            "object",
            "cut",
            "Cut an object with a plane (the Cut tool): horizontal at a height or any plane, with optional plug/dowel connectors",
            "Same as the Cut gizmo's Perform cut. plane {z} cuts horizontally at that height above the bed (mm); {point, normal} cuts by any plane (plate mm; the normal points to the \"upper\" side). keep both (default), upper or lower. place_on_cut lays a piece on its cut face (the tool's default: upper only; true = both pieces, so each prints flat on its cut). flip_upper/flip_lower turn a piece upside down instead. cut_to_parts keeps both pieces as parts of one object. connectors adds alignment connectors on the cut face before cutting, as the tool's Connectors mode: plug (a peg on one piece, a hole in the other) or dowel (holes in both, plus a separate pin object); count of them spread over the section automatically, or exact points; size_mm is the diameter (tool default 2.5) and depth_mm the depth (tool default 3); tolerances add clearance (size 0, depth 10 %). With connectors both pieces are always kept. Returns the resulting objects (ids, sizes, positions) — the cut object is replaced, so ids shift: the pieces are the last ids. Undo restores the original.",
            vec![
                id(),
                req(
                    "plane",
                    json!({"type": "object", "properties": {
                        "z": {"type": "number", "description": "Horizontal cut height above the bed (mm)."},
                        "point": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "A point of the plane [x,y,z], plate mm."},
                        "normal": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "Plane normal (default [0,0,1]); points to the upper piece."}
                    }}),
                    "{z: height} or {point: [x,y,z], normal: [x,y,z]}.",
                ),
                opt("keep", json!({"type": "string", "enum": ["both", "upper", "lower"]}), "Pieces to keep (default both)."),
                opt("place_on_cut", json!({"oneOf": [{"type": "boolean"}, {"type": "string", "enum": ["upper", "lower", "both", "none"]}]}), "Lay pieces on their cut face (default upper; true = both)."),
                opt("flip_upper", json!({"type": "boolean"}), "Turn the upper piece upside down (instead of placing it on the cut)."),
                opt("flip_lower", json!({"type": "boolean"}), "Turn the lower piece upside down."),
                opt("cut_to_parts", json!({"type": "boolean"}), "Keep the pieces as parts of one object (no connectors)."),
                opt(
                    "connectors",
                    json!({"type": "object", "properties": {
                        "type": {"type": "string", "enum": ["plug", "dowel"]},
                        "count": {"type": "integer", "minimum": 1, "maximum": 50, "description": "How many, spread over the cut section (default 1)."},
                        "points": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}, "description": "Exact positions [x,y,z] plate mm (projected onto the plane) instead of count."},
                        "size_mm": {"type": "number", "description": "Diameter (default 2.5)."},
                        "depth_mm": {"type": "number", "description": "Depth (default 3)."},
                        "shape": {"type": "string", "enum": ["circle", "square", "hexagon", "triangle"]},
                        "style": {"type": "string", "enum": ["prism", "frustum"]},
                        "size_tolerance": {"type": "number", "description": "0..1 (default 0)."},
                        "depth_tolerance": {"type": "number", "description": "0..1 (default 0.1)."}
                    }}),
                    "Add connectors: {type, count | points, size_mm, depth_mm, shape?, style?}.",
                ),
            ],
            true,
            false,
        ),
        // ---------------------------------------------------------------- boolean
        app_op(
            "object",
            "boolean",
            "Union, subtract or intersect two objects or two parts (the Mesh boolean tool)",
            "Same computation as the Mesh boolean gizmo. Two objects: id is A, with is B; the result is a new object \"<A name>_Boolean\" placed where A was, and A and B are deleted unless keep_original. Two parts of one object: part (A) and with_part (B) — the result replaces A in that object and B is removed (keep_original keeps them and puts the result in a new object). difference = A minus B; intersection = the common volume. Only printable parts take part (not modifiers/negative parts); both must be closed meshes and, for difference/intersection, overlap. Painting is not carried over. Returns the result object, triangle counts and volume_mm3. Ids shift when objects are deleted: use the returned object's id.",
            vec![
                id(),
                req("op", json!({"type": "string", "enum": ["union", "difference", "intersection"]}), "Operation (difference = id minus with)."),
                opt("with", json!({"type": "integer", "minimum": 0}), "The other object (B)."),
                opt("part", json!({"type": "integer", "minimum": 0}), "Part A of object id (with with_part, for two parts of one object)."),
                opt("with_part", json!({"type": "integer", "minimum": 0}), "Part B of object id."),
                opt("keep_original", json!({"type": "boolean"}), "Keep the inputs (default false)."),
            ],
            true,
            false,
        ),
        // ---------------------------------------------------------------- text
        app_op(
            "object",
            "add_text",
            "Add 3D text (the Text tool): as a new object, or embossed/engraved on an object's surface",
            "Uses the Text tool's own text volumes, so the text stays editable (object_edit_text, or the Text tool in the app). Without id: a new text object at the plate centre (or at position x,y), lying flat. With id: the text goes on the object's surface, centred where it meets face (top/bottom/front/back/left/right, default front; front = the side facing -y) or at position [x,y,z] (the nearest surface point; normal optional), upright and following a curved surface (follow_surface false = flat). type: emboss (default, raised from the surface, depth_mm out), engrave (cut into the surface, depth_mm deep), modifier (a region for other settings), part (= emboss). size_mm is the font size (default 10; capitals come out about 0.7 of it), depth_mm the extrusion (default 2), font a font family installed on this Mac (default Helvetica; an unknown name returns similar names). Returns the text part (object id, part index, text bbox and size in mm) and the object.",
            vec![
                req("text", json!({"type": "string"}), "The text (\\n for new lines)."),
                opt("id", json!({"type": "integer", "minimum": 0}), "Object to put the text on (default: a new text object)."),
                opt("face", face(), "Side of the object to put it on (default front)."),
                opt("position", point(), "Where: [x,y,z] plate mm (on an object: nearest surface point; new object: x,y of its centre)."),
                opt("normal", point(), "Direction the text faces at position (default: away from the object's centre)."),
                opt("type", json!({"type": "string", "enum": ["emboss", "engrave", "part", "modifier"]}), "Raised (default), cut in, part, or modifier."),
                opt("font", json!({"type": "string"}), "Font family name (default Helvetica)."),
                opt("size_mm", json!({"type": "number", "exclusiveMinimum": 0}), "Font size in mm (default 10; capitals ≈ 0.7 × this)."),
                opt("depth_mm", json!({"type": "number", "exclusiveMinimum": 0}), "Emboss height / engrave depth in mm (default 2)."),
                opt("rotation_deg", json!({"type": "number"}), "Rotate the text around its facing direction."),
                opt("char_gap_mm", json!({"type": "number"}), "Extra gap between letters."),
                opt("embedded_mm", json!({"type": "number"}), "Sink the letters into the surface by this much (better adhesion on curves)."),
                opt("follow_surface", json!({"oneOf": [{"type": "boolean"}, {"type": "string", "enum": ["curve", "flat", "horizontal", "per_char"]}]}), "Wrap along a curved surface (default true)."),
            ],
            true,
            false,
        ),
        app_op(
            "object",
            "edit_text",
            "Change a text made with the Text tool: its words, font, size, depth, type or rotation",
            "Regenerates the text in place like editing it in the Text tool (\"Modify Text\" in Undo). part is the text's part index (object_add_text returns it; optional when the object has one text). Fields you leave out keep their current value. type switches emboss/engrave/modifier.",
            vec![
                id(),
                opt("part", json!({"type": "integer", "minimum": 0}), "Text part index (default: the object's only text)."),
                opt("text", json!({"type": "string"}), "New text."),
                opt("font", json!({"type": "string"}), "Font family name."),
                opt("size_mm", json!({"type": "number", "exclusiveMinimum": 0}), "Font size in mm."),
                opt("depth_mm", json!({"type": "number", "exclusiveMinimum": 0}), "Emboss height / engrave depth in mm."),
                opt("type", json!({"type": "string", "enum": ["emboss", "engrave", "part", "modifier"]}), "Raised, cut in, part or modifier."),
                opt("rotation_deg", json!({"type": "number"}), "Rotation around the text's facing direction."),
                opt("char_gap_mm", json!({"type": "number"}), "Extra gap between letters."),
                opt("embedded_mm", json!({"type": "number"}), "Sink into the surface by this much."),
            ],
            true,
            false,
        ),
        // ---------------------------------------------------------------- simplify
        app_op(
            "object",
            "simplify",
            "Reduce an object's triangle count (the Simplify tool)",
            "Same decimation as the Simplify gizmo (quadric edge collapse). target {triangles: N} (whole object; split over its parts), {ratio: 0..1} (fraction of triangles to keep) or {quality: extra_high|high|medium|low|extra_low} (the dialog's detail levels: the maximum allowed error, the count follows). Painting (colors, supports, seam, fuzzy skin) is carried over unless keep_painting=false. part limits it to one part. Returns triangles_before / triangles_after and the object. Big meshes slice faster simplified; check the shape with view_render afterwards.",
            vec![
                id(),
                req(
                    "target",
                    json!({"type": "object", "properties": {
                        "triangles": {"type": "integer", "minimum": 4},
                        "ratio": {"type": "number", "exclusiveMinimum": 0, "exclusiveMaximum": 1},
                        "quality": {"type": "string", "enum": ["extra_high", "high", "medium", "low", "extra_low"]}
                    }}),
                    "{triangles: N} | {ratio: 0..1} | {quality: ...}.",
                ),
                opt("part", json!({"type": "integer", "minimum": 0}), "Only this part."),
                opt("keep_painting", json!({"type": "boolean"}), "Carry painting over (default true)."),
            ],
            true,
            false,
        ),
        // ---------------------------------------------------------------- measure
        app_op(
            "object",
            "measure",
            "Measure objects: size, volume, surface area, distance between objects, distance/angle between faces, edges, holes",
            "Read-only; uses the Measure tool's feature detection. With id: the object's bounding box (size_mm, bbox_min/max, center), volume_mm3, surface_area_mm2, triangles. Add to: the distance between the two objects' nearest surface points (min_distance with the points, center_distance, bbox_gap per axis). With features a and b ({id, face: top|bottom|front|back|left|right|largest} or {id, point: [x,y,z], feature: auto|face|edge|vertex|circle}): the distance between them (distance = closest points; distance_infinite = between the infinite plane/line, e.g. wall thickness between parallel faces), distance_xyz, and angle_deg. Each picked feature is described (face normal/center/area, edge ends/length, circle center/diameter). Units: mm, mm², mm³, degrees; points in plate coordinates.",
            vec![
                opt("id", json!({"type": "integer", "minimum": 0}), "Object to measure."),
                opt("to", json!({"type": "integer", "minimum": 0}), "Second object: distance between them."),
                opt("a", feature(), "First feature {id, face} or {id, point, feature?}."),
                opt("b", feature(), "Second feature."),
            ],
            false,
            false,
        ),
        // ---------------------------------------------------------------- brim ears
        app_op(
            "object",
            "brim_ears",
            "Add brim ears (small round brim pads) at an object's sharp corners (the Brim ears tool's Auto-generate), or at given points",
            "Same as the Brim ears gizmo: without points, finds the convex corners sharper than max_angle_deg (default 125) on the first layer, like its Auto-generate button; points [[x,y], ...] (plate mm, on the object's outline) places ears there. diameter_mm defaults to the tool's (16 × first-layer line width). Ears are added to the existing ones (replace=true starts over). Ears only print with the object's brim_type = painted, which the tool sets (set_brim_type=false to leave it). Returns the ears (x, y, diameter) and their count. Slice to see them in the preview.",
            vec![
                id(),
                opt("points", json!({"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 3}}), "Ear centres [[x,y], ...] plate mm (default: auto at corners)."),
                opt("diameter_mm", json!({"type": "number", "exclusiveMinimum": 0}), "Ear diameter."),
                opt("max_angle_deg", json!({"type": "number", "minimum": 0, "maximum": 180}), "Corners sharper than this get an ear (default 125)."),
                opt("detection_length_mm", json!({"type": "number", "minimum": 0}), "Outline simplification before corner detection (default 1)."),
                opt("replace", json!({"type": "boolean"}), "Remove the existing ears first."),
                opt("set_brim_type", json!({"type": "boolean"}), "Set the object's brim_type to painted (default true)."),
            ],
            true,
            false,
        ),
        app_op("object", "brim_ears_clear", "Remove all brim ears of an object", "Like selecting all ears in the Brim ears tool and deleting them. The object's brim_type stays as it is.", vec![id()], true, false),
        // ---------------------------------------------------------------- svg
        app_op(
            "project",
            "import_svg",
            "Import an SVG drawing as a 3D object (extruded shapes), with depth and size",
            "Same as File › Import SVG with nothing selected: the SVG's filled shapes and strokes become one embossed object (editable in the app's SVG tool). depth_mm is the extrusion height (the tool's default 10); size_mm sets the larger of width/height, keeping proportions and the depth (default: the SVG's own size, 1 unit = 1 mm); position puts its centre at [x,y] plate mm (default plate centre). Returns the object and its depth.",
            vec![
                req("path", json!({"type": "string"}), "Path to the .svg (~ allowed)."),
                opt("depth_mm", json!({"type": "number", "exclusiveMinimum": 0}), "Extrusion height (default 10)."),
                opt("size_mm", json!({"type": "number", "exclusiveMinimum": 0}), "Larger side in mm."),
                opt("position", point(), "[x,y] (or [x,y,z]) plate mm for its centre."),
            ],
            true,
            false,
        ),
        // ---------------------------------------------------------------- assemble
        app_op(
            "object",
            "assemble",
            "Combine several objects into one multi-part object (the object list's Assemble)",
            "The objects become parts of one new object and keep their positions (each part can keep its own filament and settings). The inputs are removed, so ids shift: use the returned object's id. Undo with undo. To fuse them into one mesh instead, use object_boolean union.",
            vec![req("ids", json!({"type": "array", "items": {"type": "integer", "minimum": 0}, "minItems": 2}), "Objects to combine.")],
            true,
            false,
        ),
    ]
}
