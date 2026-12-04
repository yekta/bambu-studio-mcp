# bambu-slicer

The library behind Bambu Studio's Prepare workflow, used headless by the CLI/MCP:
presets, option metadata and settings layout, the project model, model/project
I/O, arranging, and slicing through the installed official app's CLI.
All result types are `serde::Serialize`.

Run the example: `cargo run -p bambu-slicer --example slice -- model.stl [printer preset]`
(A1 0.4 by default: import → arrange → slice → JSON on stdout).

## Modules

| module | what |
|---|---|
| `presets` | `PresetBundle::load_default()` / `load(&LoadOptions)`: vendor profiles (`BBL`; others optional) with `inherits` + `include` resolved like `PresetBundle::load_vendor_configs_from_json`, official user presets (read-only) and our own (`app_data()/presets/{machine,process,filament}`), merged per extruder variant like `update_diff_values_to_child_config`. `get/require/list`, `printer_for(model, nozzle)`, `model(name)` (nozzle variants, bed model/texture, cover image, default bed type, model id), `compatible_processes`, `compatible_filaments`, `default_process`, `default_filaments` (A1 0.4 → "0.20mm Standard @BBL A1" + "Bambu PLA Basic @BBL A1"), `diff_to_parent`, `save_user_preset` / `delete_user_preset` / `rename_user_preset` (official file format: only differences to the system parent, plus `.info`), `flatten` / `flatten_with` (full config JSON as the CLI's `--load-settings` expects). |
| `condition` | `evaluate(expr, &[&Config])` for `compatible_printers_condition` / `compatible_prints_condition` (BBL profiles use none; other vendors may). |
| `options` | `registry()` (665 options generated from `PrintConfig.cpp`: type, label, full_label, category, tooltip, sidetext, min/max, enum values+labels, default, mode, preset type, per-object flag), `OptionDef::validate/parse/serialize/from_json`, `Registry::search` (label phrase > key > tooltip, simple mode first), `layout()` (Process/Filament/Printer tabs → pages → groups → lines, from `Tab.cpp`; per-object setting categories from `GUI_Factories.cpp`). Generators and how to rerun them: `crates/slicer/tools/README.md`. |
| `config` | `Config` / `ConfigValue`: options in the profile JSON string form. |
| `project` | `Project` (plates, objects → volumes (part/negative/modifier/blocker/enforcer, `Arc<Mesh>`, matrix, overrides, filament, text) + instances (plate-local matrix, plate), filament slots, printer/process + overrides, project config, bed shape). Operations: add/remove/clone/add_instances, translate/set_position/rotate/scale/set_size/mirror/lay_on_face/lay_on_largest_face/drop_to_bed/center_on_plate/reset_transform, split_to_objects/split_to_parts/merge_objects, add/remove volume, assign_filament, add/set/remove filament, set_object_option (validated, per-object keys only), set_option (project/process/printer/filament:N), layer ranges, add/remove plate, move_to_plate, check_placement, object_infos. `Clone` is cheap → undo/redo snapshots. |
| `arrange` | `arrange(&mut Project, &ArrangeOptions{spacing, allow_rotation, plate, allow_new_plates})`. |
| `settings` | `effective_process/printer/filament`, `full_config` (the merged `project_settings.config`, port of `full_fff_config`), `apply_project_config`. |
| `io` | import/export, see below. |
| `slice` | slicing through the official CLI, see below. |

## io

```rust
pub fn import(path: &Path) -> Result<Vec<ModelObject>, IoError>;                     // .stl .obj .3mf
pub fn import_into(project: &mut Project, path: &Path, plate: usize) -> Result<Vec<Id>, IoError>;
pub fn load_project(path: &Path, bundle: &PresetBundle) -> Result<Project, IoError>;   // .3mf (Bambu or plain), .stl, .obj
pub fn save_project(project: &Project, bundle: &PresetBundle, path: &Path) -> Result<(), IoError>;
pub fn export_stl(project: &Project, path: &Path, mode: StlExport, plate: Option<usize>) -> Result<Vec<PathBuf>, IoError>;
pub fn read_3mf(path: &Path) -> Result<ThreeMf, IoError>;
pub fn write_3mf(project: &Project, path: &Path, opts: &Write3mfOptions) -> Result<(), IoError>;
pub fn read_stl / parse_stl / write_stl / read_obj / read_obj_objects / write_obj;
pub fn engine_version() -> String;           // installed app version, e.g. "02.09.02.62"
```

Saved projects use Bambu's layout (`3D/Objects/object_N.model` components,
`Metadata/model_settings.config` with parts/plates/per-object settings,
`project_settings.config`, `layer_config_ranges.xml`) and are stamped
`Application = BambuStudio-<engine version>`: the official loader only reads
plates and per-object settings from files stamped that way.

## slice

```rust
pub fn slice(project: &Project, bundle: &PresetBundle, plate: Option<usize>,
             progress: &mut dyn FnMut(&SliceProgress), cancel: &AtomicBool) -> Result<SliceResult, SliceError>;
pub fn slice_with(project: &Project, bundle: &PresetBundle, opts: &SliceOptions,
                  progress: &mut dyn FnMut(&SliceProgress), cancel: &AtomicBool) -> Result<SliceResult, SliceError>;
impl SliceJob { pub fn start(project: Project, bundle: Arc<PresetBundle>, opts: SliceOptions) -> SliceJob;
                pub events: async_channel::Receiver<SliceEvent>; pub fn cancel(&self); pub fn is_finished(&self) -> bool;
                pub fn wait(self) -> Result<SliceResult, SliceError>; }
pub fn export_gcode(result: &SliceResult, plate: usize, dest: &Path) -> Result<(), SliceError>;
pub fn export_gcode_3mf(result: &SliceResult, dest: &Path) -> Result<(), SliceError>;
pub fn write_inputs(...); pub fn read_results(...); pub fn fix_printer_model_id(...);
```

How it runs: the project is saved as a Bambu project 3MF, the printer/process/filament
presets (+ overrides) are flattened to full JSON files, and
`BambuStudio --slice <plate|0> --outputdir D --export-3mf name.gcode.3mf --load-settings "machine.json;process.json" --load-filaments "f1.json;…" project.3mf`
runs. `SliceResult.plates[i]`: total / prepare / print time, per-feature times (from the
CLI's `result.json`), filament per slot (m, g, cost), weight, layer count, max Z,
filament changes, outside/support flags, warnings, extracted G-code and thumbnails.
`SliceResult.gcode_3mf` is the file "Send to printer" uploads.

### Verified against the official app

3DBenchy (bundled `model/3DBenchy.stl`), A1 0.4, Textured PEI, 0.20mm Standard @BBL A1,
Bambu PLA Basic @BBL A1, centred: our pipeline gives **3.87 m, 11.74 g, cost 0.19,
total 2944.45 s = 49m4s, prepare 375 s = 6m15s, 240 layers, 48.00 mm**, identical to the
official GUI (test `slice::tests::benchy_matches_official_gui`). A1 mini: two plates
(Benchy + half-scale Benchy) slice in one run (`benchy_a1_mini_two_plates`).

## Differences from the official app / known gaps

- **Timelapse time** isn't split out: `print_time_s` = model printing + timelapse
  (the GUI shows "6m15s + 6m21s" and "36m27s"; we report 375 s and 2569 s).
- **printer_model_id**: the installed CLI leaves it empty in `slice_info.config` (it
  looks for `profiles/BBL/machine_full/`, which only the cloud slicer has); we fill it
  in from the printer model (`N2S` for A1).
- **Progress**: the CLI's `--pipe` is compiled only on Linux; on macOS progress is
  parsed from the CLI's status log (`--debug 4`).
- **STEP**: the CLI can't read STEP (GUI only); `io::import` returns `IoError::Unsupported`.
- **Arrange** is a rectangle shelf packer centred on the plate, not libnest2d polygon
  nesting; excluded bed areas are ignored. **Auto-orient** isn't implemented.
- **Multi-extruder printers** (H2D…): `full_config` doesn't apply
  `update_values_to_printer_extruders`; flush volumes for multi-colour use a default
  matrix (the GUI computes them from colours). The CLI still gets complete presets.
- Slicing all plates fails if one is empty (CLI behaviour); we report that up front.
- No G-code preview parser in this crate (dropped after the plan change).
