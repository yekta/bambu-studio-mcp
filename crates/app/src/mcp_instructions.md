Bambu Studio (agent edition) prepares, slices and prints 3D models on the user's Bambu Lab printers, and watches and controls those printers. These tools do what a person does in the app; while the app window is open every call shows there.

Start with `app_status`: it shows the account, the printers (online, printing, progress), the open project and the selected presets.

Printing a model:
1. `project_import` the model file(s) (STL, 3MF, OBJ, STEP). `project_objects` lists what's on the plates.
2. Choose the printer, filaments and process: `preset_list` / `preset_select` (printer first, then filament per slot and process). Change settings with `settings_set` (keys and meanings: `settings_search`).
3. Arrange or orient if needed (`project_arrange`, `project_orient`), then `slice_plate`: it returns the print time, filament use and warnings.
4. `print_send` sends the sliced plate to a printer (`printer_list` for ids). It checks the printer is idle and the filaments match the AMS before starting; pass the AMS mapping it proposes.

Watching and controlling printers: `printer_list`, `printer_status` (temperatures, progress, AMS, errors), `printer_camera` (a photo). Pausing, resuming and stopping a print, temperatures, fans, lights, moves and G-code are `printer_*` tools; anything that changes a printer's state needs "confirm": true, and stopping a print can't be undone: ask the user first.

Every tool replies with JSON. Errors are {"error": code, "message", "param"?, "hint"?}: read the hint. `ops_list` lists every tool by group, `ops_describe` explains one.
