# Agent tools contract (C++ app side)

The forked Bambu Studio (`BambuStudio/`, branch `agent-control`) runs an **AgentServer**
(`src/slic3r/GUI/AgentServer.{hpp,cpp}`) on 127.0.0.1. The Rust `bambu` binary (CLI + MCP)
is the front door: it documents and validates each tool, then calls the app with the same
tool name and the same JSON args. This file is the contract between the two.

Handlers live in `src/slic3r/GUI/AgentTools{App,Project,Device}.cpp`. They run on the GUI
thread (`AgentThread::Gui`) unless they wait (slicing, network), then `AgentThread::Worker`
with `AgentServer::run_on_gui` for the parts that touch the UI/model. Errors:
`throw AgentError(code, message, param, hint)`. Every handler must do exactly what the
corresponding UI action does (call the same Plater/Tab/MainFrame/DeviceManager functions),
so the window shows the change and undo/redo works. Replies are compact JSON with real
values (mm, seconds, grams, °C), never UI strings that need parsing.

Conventions: objects are addressed by `id` = index in `Model::objects` (0-based) as listed
by `project_objects` (also return `name`); plates by `plate` = 0-based index; filament
`slot` = 1-based. Destructive or printer-changing tools require `"confirm": true`
(`a.require_confirm(...)`).

## App (AgentToolsApp.cpp, lead)
| tool | args | returns |
|---|---|---|
| app_info | – | version, pid, window_number, tab, logged_in, user, project name/path, unsaved_changes, tools |
| ui_tab | tab: home/prepare/preview/device/project/calibration | tab |
| ui_raise | – | ok |

## Project / Prepare / Preview (AgentToolsProject.cpp)
| tool | args | returns |
|---|---|---|
| project_new | confirm? (if unsaved changes) | ok |
| project_open | path, confirm? | project summary (as project_objects) |
| project_save | path? (Save as when given) | path |
| project_import | paths: [..] (stl, 3mf, step, obj, amf, svg) | the new objects |
| project_export | format: 3mf / generic_3mf / stl / stls, path, plate? | path(s) |
| project_objects | – | plates [{index, name, bed_type, locked, objects}], objects [{id, name, plate, position[x,y,z], rotation_deg[x,y,z], scale[x,y,z], size_mm[x,y,z], filament, parts, printable, outside_plate, triangles}], selection, filaments |
| object_select | ids: [..] or all: true or none: true | selection |
| object_delete | ids or all, confirm (for all) | remaining count |
| object_transform | id, position {x?,y?,z?} (plate coords, mm), move {dx,dy,dz}, rotation_deg {x,y,z} (absolute), rotate_deg {x,y,z} (relative), scale_percent (uniform) or scale {x,y,z}, size_mm {x?,y?,z?} (uniform unless uniform=false) | the object |
| object_clone | id, count | new ids |
| object_rename | id, name | object |
| object_mirror | id, axis: x/y/z | object |
| object_split | id, to: objects/parts | new ids |
| object_add_shape | shape: cube/cylinder/sphere/cone/disc/torus/... (Add Primitive menu), size_mm? | id |
| object_set_filament | id, slot, part? | object |
| object_settings_set | id, values {key: value} (per-object overrides, same validation as settings_set) | overrides |
| object_settings_reset | id, keys? | overrides |
| object_move_to_plate | id, plate | object |
| object_lay_on_face | id (auto: largest flat face, like "Lay on face" Auto) | object |
| plate_arrange | plate? (index; default all), spacing_mm?, allow_rotation? | positions |
| plate_orient | ids? (default selection or all) | rotations |
| plate_add / plate_delete {plate, confirm} / plate_select {plate} | | plates |
| plate_settings | plate, name?, bed_type?, print_sequence? (by layer / by object), locked? | plate |
| preset_list | kind printer/filament/process, compatible_only? | presets (selected marked) |
| preset_select | kind, name, slot? | selected presets |
| preset_save | kind, name, slot? | name |
| filament_list / filament_add {preset?, color?} / filament_set {slot, preset?, color?} / filament_remove {slot} | | slots |
| settings_get | tab process/filament/printer, keys?, slot? | {key: value} incl. `modified` |
| settings_set | values {key: value}, tab?, slot? | set values (validated with the app's ConfigDef) |
| settings_reset | keys?, tab? | ok |
| slice_plate | plate? (index or "all"; default current), wait? (default true, up to timeout_s 600) | per plate: print_time_s (model, total, prepare), filament [{slot, length_m, weight_g, cost}], layers, warnings, errors |
| slice_result | plate? | as slice_plate, plus sliced: bool |
| export_gcode | path, plate? | path |
| export_sliced_3mf | path, plate? or all | path (what Print sends) |
| view_camera | view: iso/top/bottom/front/rear/left/right, fit? | ok |
| view_render | plate?, view?, width?, height? | PNG image of the canvas / plate thumbnail |
| project_undo / project_redo | | ok |

## Device / account (AgentToolsDevice.cpp)
| tool | args | returns |
|---|---|---|
| account_status | – | logged_in, user_id, user_name, region, plugin_version |
| account_login | – | opens the official login window for the user (agents can't type passwords); returns status |
| account_logout | confirm | ok |
| printer_list | – | [{id (serial), name, model, online, connection: cloud/lan, access_code_known, state, progress, remaining_min, task, selected}] |
| printer_select | id | ok (the Device tab's printer) |
| printer_status | id | full state: stage, progress, layer, remaining, task, temps (nozzle(s)/bed/chamber, targets), fans, speed level, light, AMS units & trays (type, color, remain, humidity), external spool, active tray, HMS errors with text, print error, sd card, wifi, nozzle, firmware |
| printer_control | id, action pause/resume/stop, confirm | ok |
| printer_set | id, nozzle_temp?, bed_temp?, chamber_temp?, speed: silent/standard/sport/ludicrous, light: on/off, part_fan_pct?, aux_fan_pct?, chamber_fan_pct?, confirm | ok |
| printer_gcode | id, gcode, confirm | ok |
| printer_move | id, home: true or axis x/y/z/e + distance_mm, confirm | ok |
| printer_ams | id, action load/unload, ams, slot, confirm | ok |
| printer_files | id | SD card files |
| printer_camera | id | JPEG frame |
| print_send | id (printer), plate? (default current), use_ams?, ams_mapping? [tray per slot], bed_leveling?, flow_calibration?, vibration_calibration?, timelapse?, layer_inspect?, confirm | job status; mirrors SelectMachineDialog's checks (printer idle, filament/AMS match, plate type) and reports mismatches as errors with hints |
| print_job_status | – | upload/print job progress |

## Names are final
The tool names above are exactly the Rust registry names (`bambu ops list`). The Rust side
validates args against its schema before calling the app; the app should still validate.
