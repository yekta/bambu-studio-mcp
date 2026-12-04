//! bambu-slicer: the library behind Bambu Studio's Prepare/Preview workflow.
//!
//! * [`presets`]: system + user presets resolved like the official
//!   `PresetBundle` (inheritance, includes, compatibility, defaults, user preset
//!   CRUD, diffs).
//! * [`options`]: metadata for every config option and the settings-tab layout,
//!   generated from the official source.
//! * [`config`]: config values in the profile string form.
//! * [`project`]: the project model (plates, objects, volumes, instances,
//!   filament slots, overrides) and its editing operations.
//! * [`io`]: STL / OBJ / 3MF (plain + Bambu project) import and export.
//! * [`slice`]: slicing through the official CLI, with progress, results and
//!   the printer-ready `.gcode.3mf`.
//! * [`arrange`]: packing instances on plates.
//! * [`settings`]: effective and merged (project) configs.
//!
//! See `docs/slicer.md` for an overview and the differences from the
//! official app.

pub mod arrange;
pub mod condition;
pub mod config;
pub mod io;
pub mod options;
pub mod presets;
pub mod project;
pub mod settings;
pub mod slice;

pub use config::{Config, ConfigValue};
pub use presets::{Preset, PresetBundle, PresetKind, PresetSource, PrinterModel};
