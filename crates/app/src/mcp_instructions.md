Bambu Studio (agent edition) is the official Bambu Lab slicer with every function available as a tool: prepare and slice models, then send them to the user's Bambu printers through their Bambu account (over the internet) and watch and control those printers. The tools act in the app's window, which opens by itself when needed, so the user sees what you do.

Start with `app_status` (account, app state) and `printer_list` (printers, online, what they're doing).

Printing something:
1. `project_import` the model files (STL, 3MF, STEP, OBJ). `project_objects` lists the objects with their ids, sizes, plates and problems (outside_plate...).
2. Printer, plate and materials: `preset_select` kind=printer with the target printer's model ("Bambu Lab A1"), `plate_settings` bed_type to match the plate on that printer, and the filament per slot (`filament_list`, `preset_select` kind=filament slot=N, or `filament_set`). `printer_status` shows what's loaded in the AMS, so pick matching filament presets and colours.
3. Quality: `preset_select` kind=process (e.g. "0.20mm Standard @BBL A1"); change single settings with `settings_set` (find keys with `settings_search`, e.g. "infill density", "supports", "brim", "wall loops").
4. Place: `object_transform` (mm, degrees), `object_clone`, `arrange`, `orient`; check with `view_render`.
5. `slice`: print time, grams per filament, warnings. Fix errors before printing.
6. Tell the user the printer, model, time and filament, then `print_cloud` with `printer` (the id) and "confirm": true. Bambu only takes cloud prints from its own signed app, so this runs through the official Bambu Studio installed on the Mac (about 30 s; it comes to the front briefly) and returns status "printing" once the printer has the job. Follow up with `printer_status`.

Printers: `printer_status` (temperatures, progress, layer, remaining time, AMS trays, errors with their meaning), `printer_camera` (a photo from Bambu's own camera, which Bambu usually refuses to this app: if the user has other cameras through another MCP, use those). Pause/resume/stop (`printer_control`; it also goes through the signed app and takes 15-20 s, so start it early for a deadline), temperatures, fans, speed and light (`printer_set`), moves, G-code and AMS load/unload change the printer's state: they need "confirm": true and the user's OK; stopping a print can't be undone.

The account: `account_status`. If not signed in, `account_login` opens the sign-in window for the user (you can't type their password) and you poll `account_status`.

Conventions: objects by `id` (from project_objects), plates by 0-based `plate`, filaments by 1-based `slot`, printers by `id` (serial, from printer_list). Lengths in mm, angles in degrees, temperatures in °C, times in seconds. Errors are {"error": code, "message", "param"?, "hint"?}: the hint says what to change. `ops_list` lists every tool by group; `ops_describe` explains one; `ui_screenshot` shows the window as the user sees it.
