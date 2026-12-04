# Bambu Studio Agent

The official **Bambu Studio** (forked from Bambu Lab's open source, same version and look as
the app you know), where **everything the app does is also a tool** that AI agents can call
through an **MCP server** and a **CLI**: sign in to your Bambu account, import and arrange
models, choose printers, filaments and settings, slice, send prints to your printers over the
internet (or LAN), and watch and control the printers.

```
BambuStudio/        the fork (C++, branch agent-control): the app + its AgentServer
crates/ops          the tool registry: every tool's description, schema and validation
crates/app          `bambu`: the CLI and the MCP server (`bambu mcp`)
crates/net          Bambu cloud / MQTT / FTPS / camera client (printers without the app)
crates/slicer       presets, settings metadata, headless slicing through the engine
docs/AGENT_TOOLS.md the tool contract between `bambu` and the app
```

## Use it with an agent

```sh
claude mcp add bambu -- ~/Projects/bambu-agent-studio/target/release/bambu mcp   # Claude Code
codex mcp add bambu -- ~/Projects/bambu-agent-studio/target/release/bambu mcp    # Codex
```

or in any MCP client's config: `{"mcpServers": {"bambu": {"command": "/path/to/bambu", "args": ["mcp"]}}}`.

Then ask: *"Print the Benchy in ~/Downloads on my A1 in black PLA, 0.16 mm layers."* The agent
reads the server's instructions, opens the app (you see everything it does), slices, checks
the AMS and asks you before it starts the print.

## Command line

Every tool is also a command; output is JSON.

```sh
bambu app status
bambu printer list
bambu printer status --id 0300AAAAAAAAAAA
bambu project import --paths '["~/Downloads/benchy.stl"]'
bambu preset select --kind process --name "0.16mm Optimal @BBL A1"
bambu settings set --values '{"sparse_infill_density": "25%", "enable_support": true}'
bambu slice plate
bambu print send --id 0300AAAAAAAAAAA --dry-run
bambu ops list                 # every tool by group
bambu printer set --help       # one tool's fields
```

## How it works

The app runs an AgentServer on 127.0.0.1 (a random port and token in
`~/Library/Application Support/BambuAgentStudio/live.json`). Each request runs the same code
the UI runs, on the UI thread, so the window shows every change and undo works. `bambu`
validates and documents every call, opens the app when a tool needs it, and reaches printers
directly through the Bambu cloud (or LAN) when the app is closed.

## Build

```sh
cd BambuStudio && ./BuildMac.sh -d -x -t 13.3   # dependencies, once
cd .. && scripts/build-app.sh                    # the app
cargo build --release                            # bambu
```

License: AGPL-3.0 (as Bambu Studio).
