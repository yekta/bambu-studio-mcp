# Status — agent control of Bambu printers

## What works right now (verified live through the `bambu` CLI and MCP)
The fork of Bambu Studio runs a control server; the `bambu` binary is the CLI and MCP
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
- **MCP:** `bambu mcp` serves ~66 tools with agent-facing descriptions, schemas, validation and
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

The verdict on route 1 decides the shape of the final `bambu print send` cloud flow.

## Hard line held
The plugin is never patched or impersonated (its anti-tamper rejects that anyway, and forging
Bambu's signed-app identity is out). Cloud dispatch goes through either a clean native
reimplementation from the user's own credentials, or Bambu's own signed software.
