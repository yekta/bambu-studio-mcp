# Bambu Agent Studio — architecture

A native Rust/GPUI re-implementation of **Bambu Studio** (the Bambu Lab slicer and printer
manager) that looks and works like it, where **every function is also exposed through a CLI
and an MCP server** so AI agents can drive Bambu printers.

- Reference source of the official app (AGPL, tag `v02.09.02.62`, same version as the one
  installed in `/Applications/BambuStudio.app`): `reference/BambuStudio/` (not committed).
- The installed official app is used as the **slicing engine** (its executable has a full
  headless CLI: `BambuStudio --help`) and as a source of read-only **resources** (system
  profiles, icons, bed models/textures): `bambu_core::paths`.
- The official app's data dir `~/Library/Application Support/BambuStudio/` has the user's
  presets (`user/<uid>/`), cached system presets (`system/`), the LAN access codes it knows
  (`BambuStudio.conf` → `access_code`, keyed by printer serial) and logs (`log/`).

## Crates

| crate | owner | contents |
|---|---|---|
| `crates/core` (`bambu-core`) | lead | tiny shared types: `Mesh`, `Aabb`, `paths`. Ask the lead before changing. |
| `crates/net` (`bambu-net`) | agent "net" | Bambu cloud HTTP API (login incl. email code / 2FA, user profile, bound devices, print tasks/history, cloud print upload), MQTT (cloud + LAN) with a typed, merged `PrinterState`, all printer commands, FTPS (LAN SD card), camera (LAN JPEG stream port 6000 for A1/P1, RTSPS 322 for X1/H2), SSDP discovery, token storage. |
| `crates/slicer` (`bambu-slicer`) | agent "slicer" | system/user preset loading + inheritance resolution + compatibility filtering, option metadata (labels, tooltips, types, enums, ranges, categories, the Tab page/group/line layout) extracted from the reference C++ source, project model (plates, objects, instances, per-object settings, filament slots), mesh import (STL, OBJ, 3MF incl. Bambu project 3MF; STEP via the official CLI), 3MF export, slicing via the official CLI, slice results (time, filament usage per slot, warnings), G-code / gcode.3mf parsing for preview. |
| `crates/render` (`bambu-render`) | agent "render" | offscreen wgpu renderer producing RGBA frames that the app shows as a GPUI `RenderImage`: build plate (bed model + texture per printer, plate grid/logo, plate number), objects with Bambu Studio's look (shading, selection outline/colour, hover, filament colours), picking, orbit/pan/zoom camera with standard views, G-code toolpath preview (by feature type / speed / height / width / filament / layer range). |
| `crates/ops` (`bambu-ops`) | lead | the **operation registry** and the `Session` state; every UI command is an op (group, verb, description, JSON schema, handler). CLI, MCP and the live bridge are generated from it. |
| `crates/app` (`bambu-studio` binary) | lead | the GPUI app (Bambu Studio's look: Home, Prepare, Preview, Device, Project tabs; sidebar with printer / plate / filaments / process; 3D canvas with toolbars; dialogs), the CLI (`bambu-studio <group> <verb> ...`), the MCP server (`bambu-studio mcp`), and the live bridge. |

Dependency direction: `core` ← `net`, `slicer`, `render` ← `ops` ← `app`. `net`, `slicer`,
`render` never depend on each other or on GPUI. Only `app` depends on GPUI.

## Rules for everyone working in this repo

- Work only in your own crate directory (plus your own docs file `docs/<crate>.md`). If you
  need something in `bambu-core` or another crate, write it in your crate or ask the lead.
- Use your own cargo target dir to avoid blocking others: `export CARGO_TARGET_DIR=target-<crate>`
  (e.g. `target-net`). The lead uses `target/`.
- Add dependencies in your crate's `Cargo.toml` (prefer `xxx.workspace = true` when the
  workspace already declares it; otherwise add a normal version there).
- Commit your own paths only: `git add crates/<crate> docs/<crate>.md && git commit -m "..."`.
  If `index.lock` exists, wait a few seconds and retry. Never `git add -A`, never rewrite history.
- Public API: plain, synchronous-or-async Rust with `serde::Serialize` result types, so the
  ops layer can return them as JSON to agents. Document every public item in a sentence.
- **Printer safety.** One printer may be printing at any time. Never send anything that
  changes a printer's state (print start/stop/pause/resume, G-code, temperatures, fans,
  lights, motion, AMS load/unload, calibration, file deletion) unless the lead explicitly
  asks for that exact command. Read-only traffic (subscribe, `pushall`, `get_version`,
  listing files, camera frames) is fine.
- Secrets (tokens, access codes, passwords) never go into git, logs, docs or tests. Store
  them only under `bambu_core::paths::app_data()` with 0600 permissions.

## Session and live mode (lead)

`bambu-ops::Session` holds everything the app shows: account, printers (+ their live state),
the open project (plates, objects, selection), selected presets, slice results, the current
tab. The GUI renders from it and calls ops to change it. The CLI/MCP run the same ops:

- with the app open, they go to the app over a localhost port (discovery file in
  `app_data()/live.json` with port + random token): the user sees every change happen;
- without it, they run in-process on a headless `Session`.

## Disk hygiene (the user asked for this explicitly)

- Debug builds only, unless you're measuring performance; then `cargo clean --release` afterwards.
- Keep your `target-<crate>` dir under ~5 GB; when you finish your task, run
  `CARGO_TARGET_DIR=target-<crate> cargo clean`.
- Scratch files (captures, sliced outputs, renders) go to `bambu_core::paths::work_dir()` or
  `/tmp/bambu-*`, and you delete them when done. Never leave copies of large reference trees around.
