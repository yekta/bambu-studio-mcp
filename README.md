# bambu-studio-mcp

Bambu Studio (the official app, forked) where **everything the app does is a tool** that AI agents
call through an **MCP server** or a **CLI**: import and edit models, presets and settings, slicing,
printing to Bambu printers over the Bambu cloud, watching and controlling them.

Agents never click the UI: each tool calls the same internal function the app's button calls, so
the window updates as if a person did it and undo works.

```
BambuStudio/          the fork (git-ignored; recreate with scripts/setup-fork.sh)
patches/bambu-studio  our changes to Bambu Studio v02.09.02.62 (control server + ~100 tools)
crates/ops            the tool registry: descriptions, JSON schemas, validation, safety guards
crates/app            `bambu-studio`: the CLI and the MCP server (`bambu-studio mcp`)
crates/net            native Bambu cloud client (account, devices, tasks, status)
crates/slicer         presets, settings metadata, headless slicing through the engine
tools/bambu-gui.swift helper for the signed-app relay (windows, clicks, on-device OCR, accessibility)
docs/                 AGENT_TOOLS.md (tool contract), STATUS.md (what works, verified), net.md (protocol)
```

## Use it with an agent

```sh
claude mcp add bambu-studio -- ~/Projects/bambu-agent-studio/target/release/bambu-studio mcp
```

The server lists every tool with agent-facing descriptions and ships short usage instructions.
Start with `app_status`, `printer_list`, then e.g. `project_import` → `preset_select` → `slice` →
`print_cloud`.

## How it works

- The fork runs an **AgentServer** on 127.0.0.1 (port + token in
  `~/Library/Application Support/BambuAgentStudio/live.json`). Each call runs on the app's UI
  thread through the same code as the UI. Dialogs a tool triggers are answered and reported
  (`dialogs` in the reply); `app_status` lists any popup and `ui_dismiss` closes it.
- `bambu-studio` validates every call against its schema, opens the app when needed, and forwards.
- **Bambu only accepts some things from its own signed app**: cloud print dispatch and print
  control (pause/resume/stop). `print_cloud` and `printer_control` relay those through the signed
  Bambu Studio installed on the machine (logged in to the same account): they open it, read the
  dialog / Device page with on-device OCR and require an exact match of the printer, then press the
  button. Everything else runs in the fork.
- **Protected printers**: `~/Library/Application Support/BambuAgentStudio/protected_printers.json`
  lists printers no state-changing tool may touch. Both `bambu-studio` and the app refuse such calls, and
  printer commands must always name their printer.

## Build

```sh
scripts/setup-fork.sh --build                      # fork + deps (long, once) + app
swiftc -O tools/bambu-gui.swift -o tools/bambu-gui # the relay helper
cargo build --release                              # bambu-studio
```

Needs the official Bambu Studio installed in /Applications (signed relay; slicing resources).

License: AGPL-3.0-or-later (as Bambu Studio), see [LICENSE](LICENSE).
