# Status — agent control of Bambu printers

## What works right now (verified live through the `bambu-studio` CLI and MCP)
The fork of Bambu Studio runs a control server; the `bambu-studio` binary is the CLI and MCP
server that drives it. Verified end-to-end tonight:

- **App control:** `app_status`, `ui_tab`, `ui_screenshot`, opens on demand, logged into the
  Bambu account, network plugin loaded.
- **Prepare / slice (full):** import STL/3MF/STEP/OBJ, object transforms, clone, mirror, split,
  primitives, per-object settings, plates, **arrange**, orient, presets (printer/filament/process),
  every config setting by meaning (`settings_search` → key, choices, range, explanation, value),
  **slice** (correct: Benchy 11.74 g/object, 240 layers), export G-code / sliced 3MF / STL / project 3MF, render.
- **Printer monitoring over the cloud:** `printer_list`, `printer_status` (temps, progress, AMS,
  HMS errors), live state.
- **Printer control over the cloud (signed commands, work from the fork):** pause / resume / stop,
  temperatures, fans, speed level, light.
- **MCP:** `bambu-studio mcp` serves ~66 tools with agent-facing descriptions, schemas, validation and
  hint-bearing errors. `initialize` ships concise usage instructions.

So an agent can already do everything up to, and including monitoring/controlling a running print —
**except starting a cloud print**, which is the one wall below.

## The cloud-dispatch wall
Bambu's closed network plugin checks the host app's code signature and refuses, from any
non-Bambu-signed app:
- **Cloud print dispatch** → plugin error **−26 BAMBU_NETWORK_SIGNED_ERROR** ("Your software is not
  signed…"). Verified live: a cloud `print_send` from the fork failed at the plugin, nothing reached
  the printer.
- **Cloud camera** → 403 / −104 (same cause).

Everything else over the cloud (login, status, signed control commands) is **not** gated and works.

## Getting cloud dispatch — in progress
Two routes, pursued in parallel:
1. **Native reimplementation** (bambu-net): construct the cloud upload + `/v1/user-service/my/task`
   dispatch and sign it from the user's **own** account token + device credentials — no Bambu binary.
   Feasibility hinges on whether that request's signature can be reproduced without Bambu's private
   signing key. Under live investigation (capturing the genuine app's real dispatch to compare).
2. **Relay through Bambu's own signed software** (the sanctioned path, what Bambu Connect does for
   OrcaSlicer): our tooling slices and exports the ready file; the genuine signed Bambu Studio —
   already installed and logged in on this machine — performs the cloud dispatch. No patching.

The verdict on route 1 decides the shape of the final `bambu-studio print send` cloud flow.

## Hard line held
The plugin is never patched or impersonated (its anti-tamper rejects that anyway, and forging
Bambu's signed-app identity is out). Cloud dispatch goes through either a clean native
reimplementation from the user's own credentials, or Bambu's own signed software.

## CLOUD DISPATCH — PROVEN WORKING (via the signed-app relay), 2026-12-04 04:52
A full cloud print was dispatched and verified end to end:
1. Our fork (driven by the `bambu-studio` CLI) sliced a 12 mm cube for the A1 mini and exported the
   printer-ready `.gcode.3mf`.
2. The genuine signed Bambu Studio opened it and dispatched it **over the Bambu cloud** —
   "Sending print job through cloud service" completed with **no signature error** (the thing that
   blocks our fork does not block the signed app).
3. The idle test printer received the job and entered calibration (layer 0).
4. Cancelled during calibration — nothing extruded, plate clean (printer went to FAILED/idle).

So **cloud printing by an agent works today**: our CLI/MCP does all the prep and slicing; the one
step Bambu forces through their signed software (the final dispatch) runs in the genuine Bambu
Studio that's already installed and logged in. The `print_cloud` tool slices + exports + opens the
signed app ready to send; the final Send (verify the printer, click Send) is the Bambu-gated step —
done by the user or by an agent with vision/computer-use (demonstrated).

## Bottom line
- Agents fully control prepare, slice, settings, status, and cloud monitoring + pause/stop/temps —
  directly, via CLI/MCP. No LAN.
- Cloud *print dispatch* works through the signed app relay (proven on a real printer). Bambu
  deliberately requires their signed component for that one step; we use the user's own installed,
  signed, logged-in Bambu Studio for it — nothing patched or forged.

## Update (2026-12-04 12:55): one-call cloud print and print control, both verified live
- `print_cloud {printer, confirm}`: slices + exports in our app, opens the file in the signed
  Bambu Studio, presses Print plate, OCRs the Send dialog and requires an EXACT match of the
  printer name line and the model line (one printer's name can be a prefix of another's),
  presses Send, watches the upload, confirms the job on the printer, closes the signed app.
  Verified: A1 mini job started in ~30 s.
- `printer_control {id, action: pause|resume|stop, confirm}`: tries our app first. CORRECTION:
  Bambu refuses print-job commands (pause/resume/stop) from unsigned apps too (plugin −2);
  simple controls (light, temps, fans) do work from our app. When refused, the tool relays
  through the signed app: Device tab → OCR must show exactly the printer and its job → presses
  the control by accessibility → answers the stop confirmation inside the verified dialog →
  confirms the new state on the printer. Verified: stop in ~20 s, printer reported FAILED.
- Bugs found and fixed during the tests: dialogs live on window layer 8 (helper now lists
  them); substring printer match (now exact); the confirmation's Yes/No aren't exposed to
  accessibility, so an area lookup picked a main-window button behind it (now clicks inside
  the verified dialog).
- These two relays move the real mouse briefly and bring the signed app to the front.
