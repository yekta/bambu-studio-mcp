# bambu-slicer data generators

Python 3 scripts (stdlib only) that pull machine-readable metadata out of the
official Bambu Studio C++ source (AGPL, version `02.09.02.62`, checked out at
`reference/BambuStudio`). Their output under `crates/slicer/data/` is committed.
The scripts are deterministic: running them again on the same inputs gives
byte-identical output.

| Script | Output | Main sources |
|---|---|---|
| `gen_options.py` | `data/options.json` | `libslic3r/PrintConfig.cpp`, `PrintConfig.hpp`, `Config.hpp`, `CommonDefs.hpp`, `Preset.cpp` |
| `gen_layout.py` | `data/layout.json` | `slic3r/GUI/Tab.cpp`, `slic3r/GUI/GUI_Factories.cpp` (+ `data/options.json`) |
| `cpp_mini.py` | (library) | Comment stripping, `#if` evaluation, a C++ tokenizer and a parser for a small subset of C++ |

## Regenerating

Run these from the repository root:

```sh
# 1. Export the app's own defaults (ground truth for option defaults).
#    Use a fresh scratch directory: the app also writes result.json there.
mkdir -p /tmp/bambu-optgen && cd /tmp/bambu-optgen && \
  /Applications/BambuStudio.app/Contents/MacOS/BambuStudio --export-settings /tmp/bambu-optgen/defaults.json; cd -

# 2. Options
python3 -I crates/slicer/tools/gen_options.py --src reference/BambuStudio \
    --cli-defaults /tmp/bambu-optgen/defaults.json --out crates/slicer/data/options.json

# 3. Tab layout and per-object setting categories (reads options.json to validate keys)
python3 -I crates/slicer/tools/gen_layout.py --src reference/BambuStudio \
    --options crates/slicer/data/options.json --out crates/slicer/data/layout.json

rm -rf /tmp/bambu-optgen
```

`--cli-defaults` is optional. Without it, the defaults come only from the
parsed source. With it, the script prints every parsed-vs-app difference on
stderr, writes the app's value, and lists the affected keys in `unparsed`.

## gen_options.py

### What it parses

* **Option definitions.** It interprets the bodies of `PrintConfigDef::init_common_params`
  and `PrintConfigDef::init_fff_params` statement by statement. These forms are handled:
  * `def = this->add(...)` and `add_nullable(...)`, followed by property assignments.
  * Assignment chains (`def->label = def->full_label = ...`) and alias variables
    (`auto def_top_fill_pattern = def = this->add(...)`, later `def->enum_values = def_top_fill_pattern->enum_values`).
  * `append(...)`, `push_back` and `emplace_back`.
  * `L()`/`_L()`, adjacent string literals across lines, and C escape sequences.
  * Local constants such as `max_temp` and `min_print_temp`.
  * `boost::format(...) % x`.
  * The machine-limits `for (const AxisDefault &axis : axes)` loop, by evaluating the struct initializer.
  * The two filament override loops over `filament_extruder_override_keys` and
    `filament_overhang_override_keys`. Each copies properties and defaults from the extruder
    option, including the `if`/`switch` logic in the loop body.

  Calling `add()` again on an existing key reuses that definition, as `ConfigDef::add` does,
  so later properties override earlier ones (`preset_names` is an example).
* **Preprocessing.** Comments are stripped. `#if 0` / `#if 1` / `#ifdef HAS_PRESSURE_EQUALIZER`
  (not defined) and similar conditions are evaluated before parsing.
* **Enums.** Enum declarations come from `PrintConfig.hpp`, `Config.hpp` and `CommonDefs.hpp`.
  The `s_keys_map_*` maps come from `PrintConfig.cpp`. Together they turn defaults such as
  `ConfigOptionEnum<SeamPosition>(spAligned)` or `ConfigOptionEnumsGeneric{(int)X}` into the
  key strings used in profile JSON.
* **Default serialization** follows the `ConfigOption*::serialize/vserialize` rules:
  * Doubles use `ostream <<` formatting (`%g`, precision 6).
  * Percents get a `%` suffix. Float-or-percent values get `%` only when the percent flag is set.
  * Bools become `"1"`/`"0"`.
  * Nullable nil values become `"nil"`.
  * Points become `"XxY"` in vectors and `"X,Y"` for a scalar `coPoint`.
  * Enums map back to their key string. `ConfigOptionEnum<T>` takes the last key in map order;
    the generic enum types take the first.
* **Preset lists** come from `Preset.cpp`: `s_Preset_print_options`, `s_Preset_filament_options`,
  and `printer_options()` (= `s_Preset_printer_options` + `s_Preset_machine_limits_options` +
  `extruder_option_keys`).
* **Extruder and filament keys** come from `PrintConfigDef::init_extruder_option_keys` and
  `init_filament_option_keys`.
* **Per-object keys** are the members of `PrintObjectConfig` and `PrintRegionConfig` in `PrintConfig.hpp`.

### Output notes

* `options` is sorted by key.
* Text fields (`label`, `full_label`, `tooltip`, `sidetext`, `category`, `gui_flags`) are `null`
  when unset or empty. The app treats an empty string as unset. When `full_label` is `null`,
  the app falls back to `label`.
* `min`, `max` and `max_literal` are `null` when not set explicitly. The C++ defaults are
  `-DBL_MAX`, `DBL_MAX` and `1`.
* `height` is `null` when unset (the C++ default is -1). `mode` defaults to `simple`, which is
  `comSimple`, the `ConfigOptionDef` default.
* Fields added beyond the base schema:
  * `enum_type`: the C++ enum behind `enum_keys_map`.
  * `ratio_over` and `aliases`, when set.
  * `preset_types`, only for keys that appear in more than one preset list (`inherits`,
    `compatible_printers`, `compatible_printers_condition`, `min_temperature_when_ec`).
    For these keys, `preset_type` is the first match in print, filament, printer order.
* `preset_keys.printer` is de-duplicated, keeping the first occurrence. The raw C++
  concatenation repeats `extruder_type`, `long_retractions_when_cut`,
  `retraction_distances_when_cut` and `z_hop_types`.
* `unparsed` lists anything the interpreter could not evaluate (currently nothing), duplicate
  `add()` calls, and the results of the CLI comparison.

### Known limitations

* `init_sla_params` (SLA-only options) and the CLI-only ConfigDefs (`CLIActionsConfigDef` etc.)
  are skipped on purpose.
* The interpreter covers only the C++ subset that these functions use. A new construct is
  reported in `unparsed` with its line number and does not abort the run.
* Two defaults differ from the app's export, and the export wins: `inherits_group` and
  `different_settings_to_system`. Their `ConfigDef` default is `[]`, but `--export-settings`
  writes the value that `PresetBundle::full_config()` builds, one entry per selected preset.
* 55 options are not in the export, either because they belong to presets or physical printers
  rather than `FullPrintConfig`, or because they are filament override keys. For these, the
  parsed default is used. The other 608 of the 610 keys in both sets match the app byte for byte.
