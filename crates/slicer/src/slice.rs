//! Slicing through the official Bambu Studio CLI.
//!
//! The project is written as a Bambu project 3MF (with the merged
//! `project_settings.config`), the selected presets plus overrides are
//! flattened into the full JSON configs the CLI accepts, and the CLI runs
//! headless:
//!
//! ```text
//! BambuStudio --slice <plate|0> --outputdir <dir> --export-3mf <name>.gcode.3mf \
//!   --load-settings "machine.json;process.json" --load-filaments "f1.json;..." \
//!   --pipe <fifo> project.3mf
//! ```
//!
//! Progress comes from the `--pipe` FIFO (JSON lines). Results are read from
//! the CLI's `result.json`, the `.gcode.3mf`'s `Metadata/slice_info.config`
//! and each plate's G-code header. The `.gcode.3mf` is what "Send to printer"
//! uploads; `printer_model_id` (left empty by the CLI because the installed app
//! has no `machine_full` profiles) is filled in from the printer model.

use crate::presets::{PresetBundle, PresetKind};
use crate::project::Project;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Slicing errors.
#[derive(Debug, thiserror::Error)]
pub enum SliceError {
    /// Preset problem.
    #[error(transparent)]
    Preset(#[from] crate::presets::PresetError),
    /// Writing inputs / reading outputs failed.
    #[error(transparent)]
    Io(#[from] crate::io::IoError),
    /// Nothing to slice.
    #[error("{0}")]
    Invalid(String),
    /// The CLI could not be started.
    #[error("could not run the slicing engine {path}: {source}")]
    Spawn {
        /// Executable.
        path: PathBuf,
        /// Error.
        source: std::io::Error,
    },
    /// The CLI reported an error.
    #[error("slicing failed ({code}): {message}")]
    Cli {
        /// CLI return code.
        code: i32,
        /// Error string from result.json / stderr.
        message: String,
        /// Last lines of the CLI output.
        log_tail: Vec<String>,
    },
    /// Cancelled by the caller.
    #[error("slicing cancelled")]
    Cancelled,
}

/// A progress update from the CLI (`--pipe`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SliceProgress {
    /// Plate being sliced (1-based, 0 before the first plate).
    pub plate_index: u32,
    /// Number of plates being sliced.
    pub plate_count: u32,
    /// Percent of the current plate.
    pub plate_percent: f32,
    /// Overall percent.
    pub total_percent: f32,
    /// Stage message ("Generating infill", ...).
    pub message: String,
    /// True if `message` is a slicing warning.
    pub warning: bool,
}

/// Options for [`slice_with`].
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SliceOptions {
    /// Plate to slice (0-based); `None` = all plates.
    pub plate: Option<usize>,
    /// Output directory (default: a new dir under `bambu_core::paths::work_dir()`).
    pub output_dir: Option<PathBuf>,
    /// Base name of outputs (default: the project name).
    pub name: Option<String>,
    /// Extra CLI arguments.
    pub extra_args: Vec<String>,
}

/// Filament usage of one slot on one plate.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct FilamentUsage {
    /// Filament slot (1-based).
    pub slot: u32,
    /// Filament type (`PLA`...).
    pub filament_type: String,
    /// Colour `#RRGGBB`.
    pub colour: String,
    /// Length used (m).
    pub used_m: f64,
    /// Weight used (g).
    pub used_g: f64,
    /// Cost (`used_g / 1000 * filament_cost`).
    pub cost: f64,
}

/// A warning/error attached to a sliced plate.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct SliceWarning {
    /// Message id/text (e.g. `not_support_traditional_timelapse`).
    pub message: String,
    /// Level (1 = info … 3 = serious).
    pub level: i32,
    /// Bambu error code, if any.
    pub error_code: Option<String>,
}

/// Results for one plate.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PlateResult {
    /// Plate index (0-based).
    pub plate: usize,
    /// Estimated total time (s), as the Preview's "Total time".
    pub total_time_s: f64,
    /// Time of the machine start G-code ("Prepare time", s).
    pub prepare_time_s: f64,
    /// Total minus prepare (s): model printing time including timelapse moves.
    pub print_time_s: f64,
    /// Time per feature type (s), as in the Preview legend.
    pub feature_times_s: BTreeMap<String, f64>,
    /// Filament used per slot.
    pub filaments: Vec<FilamentUsage>,
    /// Total filament weight (g).
    pub total_weight_g: f64,
    /// Total filament length (m).
    pub total_length_m: f64,
    /// Total cost.
    pub cost: f64,
    /// Number of layers.
    pub layer_count: u32,
    /// Highest layer Z (mm).
    pub max_z: f64,
    /// Filament changes.
    pub filament_changes: u32,
    /// Objects partly outside the plate.
    pub outside: bool,
    /// Supports generated.
    pub support_used: bool,
    /// Warnings.
    pub warnings: Vec<SliceWarning>,
    /// The plate's G-code (extracted next to the .gcode.3mf).
    pub gcode: Option<PathBuf>,
    /// Thumbnails extracted from the .gcode.3mf (`plate`, `small`, `no_light`, `top`, `pick`).
    pub thumbnails: BTreeMap<String, PathBuf>,
}

/// Results of a slicing run.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SliceResult {
    /// Per plate results.
    pub plates: Vec<PlateResult>,
    /// The sliced project (`.gcode.3mf`) — what is sent to the printer.
    pub gcode_3mf: PathBuf,
    /// Output directory.
    pub output_dir: PathBuf,
    /// The project 3MF given to the CLI.
    pub input_3mf: PathBuf,
    /// Wall time of the run (s).
    pub elapsed_s: f64,
    /// Warnings collected from progress messages.
    pub warnings: Vec<String>,
    /// Raw `result.json` of the CLI.
    pub cli_result: serde_json::Value,
}

/// Slice a project (all plates, or one 0-based `plate`) and wait for the
/// result. `progress` receives CLI progress; set `cancel` to abort.
pub fn slice(
    project: &Project,
    bundle: &PresetBundle,
    plate: Option<usize>,
    progress: &mut dyn FnMut(&SliceProgress),
    cancel: &AtomicBool,
) -> Result<SliceResult, SliceError> {
    slice_with(project, bundle, &SliceOptions { plate, ..Default::default() }, progress, cancel)
}

/// Write the CLI inputs: project 3MF + flattened presets. Returns
/// (3mf, settings files, filament files).
pub fn write_inputs(project: &Project, bundle: &PresetBundle, dir: &Path) -> Result<(PathBuf, Vec<PathBuf>, Vec<PathBuf>), SliceError> {
    std::fs::create_dir_all(dir).map_err(|e| crate::io::IoError::io(dir, e))?;
    let write_json = |name: &str, v: &serde_json::Value| -> Result<PathBuf, SliceError> {
        let p = dir.join(name);
        std::fs::write(&p, serde_json::to_string_pretty(v).unwrap()).map_err(|e| crate::io::IoError::io(&p, e))?;
        Ok(p)
    };
    let machine = write_json("machine.json", &bundle.flatten_with(PresetKind::Machine, &project.printer, &project.printer_overrides)?)?;
    let process = write_json("process.json", &bundle.flatten_with(PresetKind::Process, &project.process, &project.process_overrides)?)?;
    let mut fils = vec![];
    for (i, s) in project.filaments.iter().enumerate() {
        let mut ov = s.overrides.clone();
        ov.set("filament_colour", vec![s.colour.as_str()]);
        fils.push(write_json(&format!("filament_{}.json", i + 1), &bundle.flatten_with(PresetKind::Filament, &s.preset, &ov)?)?);
    }
    let input = dir.join("project.3mf");
    crate::io::save_project(project, bundle, &input)?;
    Ok((input, vec![machine, process], fils))
}

/// Slice with options. See [`slice`].
pub fn slice_with(
    project: &Project,
    bundle: &PresetBundle,
    opts: &SliceOptions,
    progress: &mut dyn FnMut(&SliceProgress),
    cancel: &AtomicBool,
) -> Result<SliceResult, SliceError> {
    let started = Instant::now();
    if project.objects.is_empty() {
        return Err(SliceError::Invalid("there are no objects to slice".into()));
    }
    if let Some(p) = opts.plate {
        if p >= project.plates.len() {
            return Err(SliceError::Invalid(format!("plate {p} does not exist")));
        }
        if project.instances_on_plate(p).is_empty() {
            return Err(SliceError::Invalid(format!("plate {} is empty", p + 1)));
        }
    }
    if project.filaments.is_empty() {
        return Err(SliceError::Invalid("the project has no filament".into()));
    }
    if opts.plate.is_none() {
        // The CLI refuses to slice all plates when one is empty.
        let empty: Vec<String> = (0..project.plates.len()).filter(|&p| project.instances_on_plate(p).is_empty()).map(|p| (p + 1).to_string()).collect();
        if !empty.is_empty() {
            return Err(SliceError::Invalid(format!("plate(s) {} are empty; remove them or slice a single plate", empty.join(", "))));
        }
    }
    let issues = project.check_placement();
    if let Some(i) = issues.iter().find(|i| opts.plate.is_none_or(|p| p == i.plate)) {
        return Err(SliceError::Invalid(format!("object {} on plate {}: {}", i.object, i.plate + 1, i.kind.replace('_', " "))));
    }
    let out_dir = opts.output_dir.clone().unwrap_or_else(|| bambu_core::paths::work_dir().join(format!("slice-{}", uuid::Uuid::new_v4())));
    let in_dir = out_dir.join("input");
    let (input, settings, fils) = write_inputs(project, bundle, &in_dir)?;
    let name: String = opts
        .name
        .clone()
        .unwrap_or_else(|| if project.name.is_empty() { "project".into() } else { project.name.clone() })
        .chars()
        .map(|c| if "/\\:;\"".contains(c) { '_' } else { c })
        .collect();
    let out_name = format!("{name}.gcode.3mf");
    let _ = std::fs::remove_file(out_dir.join("result.json"));
    // `--pipe` progress is only compiled into the Linux CLI; on macOS progress
    // comes from the status-callback lines of the debug log (level 4).
    let use_pipe = cfg!(target_os = "linux");
    let fifo = in_dir.join("progress.fifo");
    let have_fifo = use_pipe && std::process::Command::new("mkfifo").arg(&fifo).status().map(|s| s.success()).unwrap_or(false);
    let join = |v: &[PathBuf]| v.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>().join(";");
    let exe = bambu_core::paths::bambu_studio_exe();
    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("--debug").arg(if have_fifo { "2" } else { "4" });
    cmd.arg("--slice").arg(opts.plate.map(|p| p + 1).unwrap_or(0).to_string());
    cmd.arg("--outputdir").arg(&out_dir);
    cmd.arg("--export-3mf").arg(&out_name);
    cmd.arg("--load-settings").arg(join(&settings));
    cmd.arg("--load-filaments").arg(join(&fils));
    if have_fifo {
        cmd.arg("--pipe").arg(&fifo);
    }
    cmd.args(&opts.extra_args);
    cmd.arg(&input);
    cmd.current_dir(&out_dir);
    cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    // Open the FIFO for reading (non-blocking) before the CLI opens it for writing.
    let mut fifo_reader = if have_fifo { open_fifo(&fifo) } else { None };
    let mut child = cmd.spawn().map_err(|source| SliceError::Spawn { path: exe.clone(), source })?;
    let log_lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let (line_tx, line_rx) = std::sync::mpsc::channel::<String>();
    let mut log_threads = vec![];
    for stream in [child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>), child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>)]
        .into_iter()
        .flatten()
    {
        let lines = log_lines.clone();
        let tx = line_tx.clone();
        log_threads.push(std::thread::spawn(move || {
            for l in std::io::BufReader::new(stream).lines().map_while(Result::ok) {
                if l.contains("percent=") || l.contains("Slicing plate") || l.contains("slicing plate") {
                    let _ = tx.send(l.clone());
                }
                let mut v = lines.lock().unwrap();
                v.push(l);
                if v.len() > 400 {
                    v.drain(..200);
                }
            }
        }));
    }
    let mut pending = Vec::<u8>::new();
    let mut log_plate = (0u32, opts.plate.map(|_| 1).unwrap_or(project.plates.len()) as u32, 0f32);
    let mut warnings = vec![];
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            if opts.output_dir.is_none() {
                let _ = std::fs::remove_dir_all(&out_dir);
            }
            return Err(SliceError::Cancelled);
        }
        if let Some(f) = fifo_reader.as_mut() {
            let mut buf = [0u8; 4096];
            while let Ok(n) = f.read(&mut buf) {
                if n == 0 {
                    break;
                }
                pending.extend_from_slice(&buf[..n]);
            }
            while let Some(pos) = pending.iter().position(|&c| c == b'\n') {
                let line: Vec<u8> = pending.drain(..=pos).collect();
                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&line) {
                    let p = SliceProgress {
                        plate_index: v["plate_index"].as_u64().unwrap_or(0) as u32,
                        plate_count: v["plate_count"].as_u64().unwrap_or(0) as u32,
                        plate_percent: v["plate_percent"].as_f64().unwrap_or(0.0) as f32,
                        total_percent: v["total_percent"].as_f64().unwrap_or(0.0) as f32,
                        warning: v.get("warning").is_some(),
                        message: v.get("warning").or(v.get("message")).and_then(|m| m.as_str()).unwrap_or("").to_string(),
                    };
                    if p.warning && !p.message.is_empty() && !warnings.contains(&p.message) {
                        warnings.push(p.message.clone());
                    }
                    progress(&p);
                }
            }
        }
        while let Ok(l) = line_rx.try_recv() {
            if let Some(p) = parse_status_line(&l, &mut log_plate) {
                if p.warning && !p.message.is_empty() && !warnings.contains(&p.message) {
                    warnings.push(p.message.clone());
                }
                progress(&p);
            }
        }
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(SliceError::Spawn { path: exe, source: e }),
        }
    };
    for t in log_threads {
        let _ = t.join();
    }
    let _ = std::fs::remove_file(&fifo);
    let log_tail: Vec<String> = {
        let v = log_lines.lock().unwrap();
        v.iter().rev().take(30).rev().cloned().collect()
    };
    let cli_result: serde_json::Value = std::fs::read(out_dir.join("result.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(serde_json::Value::Null);
    let code = cli_result["return_code"].as_i64().map(|c| c as i32).unwrap_or_else(|| status.code().unwrap_or(-1));
    let gcode_3mf = out_dir.join(&out_name);
    if code != 0 || !status.success() || !gcode_3mf.exists() {
        let message = cli_result["error_string"]
            .as_str()
            .map(String::from)
            .or_else(|| log_tail.iter().rev().find(|l| l.contains("error") || l.contains("failed")).cloned())
            .unwrap_or_else(|| format!("exit status {status}"));
        return Err(SliceError::Cli { code, message, log_tail });
    }
    progress(&SliceProgress { total_percent: 100.0, message: "Done".into(), ..Default::default() });
    let model_id = bundle.model_of(&project.printer).and_then(|m| m.model_id.clone()).unwrap_or_default();
    fix_printer_model_id(&gcode_3mf, &model_id)?;
    let mut plates = read_results(&gcode_3mf, &out_dir, &cli_result)?;
    // Costs and slot info from the project.
    for pr in &mut plates {
        for f in &mut pr.filaments {
            if let Some(s) = project.filaments.get(f.slot as usize - 1) {
                f.colour = s.colour.clone();
                if f.filament_type.is_empty() {
                    f.filament_type = s.filament_type.clone();
                }
                let price = crate::settings::effective_filament(project, bundle, f.slot).ok().and_then(|c| c.f64("filament_cost")).unwrap_or(0.0);
                f.cost = f.used_g / 1000.0 * price;
            }
        }
        pr.cost = pr.filaments.iter().map(|f| f.cost).sum();
    }
    Ok(SliceResult {
        plates,
        gcode_3mf,
        output_dir: out_dir,
        input_3mf: input,
        elapsed_s: started.elapsed().as_secs_f64(),
        warnings,
        cli_result,
    })
}

/// Parse a CLI status-callback log line
/// (`percent=10, warning_step=-1, message=Generating perimeters, ...`).
/// `state` = (current plate, plate count, last percent); a drop of the
/// percent marks the next plate.
fn parse_status_line(l: &str, state: &mut (u32, u32, f32)) -> Option<SliceProgress> {
    let i = l.find("percent=")?;
    let rest = &l[i + 8..];
    let pct: f32 = rest.split(',').next()?.trim().parse().ok()?;
    let warning = rest.split("warning_step=").nth(1).and_then(|w| w.split(',').next()).and_then(|w| w.trim().parse::<i32>().ok()).is_some_and(|w| w >= 0);
    let message = rest.split("message=").nth(1).map(|m| m.split(", message_type=").next().unwrap_or(m).trim().to_string()).unwrap_or_default();
    if state.0 == 0 {
        state.0 = 1;
    } else if pct >= 0.0 && pct + 30.0 < state.2 && state.0 < state.1 {
        state.0 += 1;
    }
    if pct >= 0.0 {
        state.2 = pct;
    }
    let (cur, count) = (state.0.max(1), state.1.max(1));
    let total = if pct < 0.0 { 0.0 } else { ((cur - 1) as f32 * 100.0 + pct.min(100.0)) / count as f32 };
    Some(SliceProgress { plate_index: cur, plate_count: count, plate_percent: pct.max(0.0), total_percent: total.min(99.0), message, warning })
}

fn open_fifo(path: &Path) -> Option<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    const O_NONBLOCK: i32 = 0x0004; // macOS / BSD
    std::fs::OpenOptions::new().read(true).custom_flags(O_NONBLOCK).open(path).ok()
}

fn xml_attr(tag: &str, name: &str) -> Option<String> {
    let key = format!(" {name}=\"");
    let i = tag.find(&key)? + key.len();
    let j = tag[i..].find('"')? + i;
    Some(tag[i..j].replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
}

/// Parse a `.gcode.3mf` written by the CLI into per-plate results, extracting
/// G-code and thumbnails into `out_dir`. `cli_result` (the CLI's
/// `result.json`, may be `Null`) supplies the per-feature times.
pub fn read_results(gcode_3mf: &Path, out_dir: &Path, cli_result: &serde_json::Value) -> Result<Vec<PlateResult>, SliceError> {
    let ioe = |e: std::io::Error| SliceError::Io(crate::io::IoError::io(gcode_3mf, e));
    let f = std::fs::File::open(gcode_3mf).map_err(ioe)?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| SliceError::Io(crate::io::IoError::format(gcode_3mf, e.to_string())))?;
    let mut read = |name: &str| -> Option<Vec<u8>> {
        let mut e = zip.by_name(name).ok()?;
        let mut v = vec![];
        e.read_to_end(&mut v).ok()?;
        Some(v)
    };
    let info = read("Metadata/slice_info.config").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let mut plates = vec![];
    for block in info.split("<plate>").skip(1) {
        let block = block.split("</plate>").next().unwrap_or("");
        let mut meta = BTreeMap::new();
        let mut pr = PlateResult::default();
        for tag in block.split('<').skip(1) {
            if tag.starts_with("metadata ") {
                if let (Some(k), Some(v)) = (xml_attr(tag, "key"), xml_attr(tag, "value")) {
                    meta.insert(k, v);
                }
            } else if tag.starts_with("filament ") {
                let g = |n| xml_attr(tag, n).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
                pr.filaments.push(FilamentUsage {
                    slot: xml_attr(tag, "id").and_then(|v| v.parse().ok()).unwrap_or(1),
                    filament_type: xml_attr(tag, "type").unwrap_or_default(),
                    colour: xml_attr(tag, "color").unwrap_or_default(),
                    used_m: g("used_m"),
                    used_g: g("used_g"),
                    cost: 0.0,
                });
            } else if tag.starts_with("warning ") {
                pr.warnings.push(SliceWarning {
                    message: xml_attr(tag, "msg").unwrap_or_default(),
                    level: xml_attr(tag, "level").and_then(|v| v.parse().ok()).unwrap_or(0),
                    error_code: xml_attr(tag, "error_code"),
                });
            }
        }
        let idx: usize = meta.get("index").and_then(|v| v.parse().ok()).unwrap_or(plates.len() + 1);
        pr.plate = idx.saturating_sub(1);
        pr.total_time_s = meta.get("prediction").and_then(|v| v.parse().ok()).unwrap_or(0.0);
        pr.total_weight_g = meta.get("weight").and_then(|v| v.parse().ok()).unwrap_or(0.0);
        pr.outside = meta.get("outside").is_some_and(|v| v == "true");
        pr.support_used = meta.get("support_used").is_some_and(|v| v == "true");
        pr.total_length_m = pr.filaments.iter().map(|f| f.used_m).sum();
        // result.json details for this plate.
        if let Some(rp) = cli_result["sliced_plates"].as_array().and_then(|a| a.iter().find(|p| p["id"].as_u64() == Some(idx as u64))) {
            if let Some(t) = rp["total_predication"].as_f64() {
                pr.total_time_s = t;
            }
            if let Some(ft) = rp["feature_type_times"].as_object() {
                pr.feature_times_s = ft.iter().filter_map(|(k, v)| Some((k.clone(), v.as_f64()?))).collect();
            }
            pr.filament_changes = rp["filament_change_times"].as_u64().unwrap_or(0) as u32;
            if let Some(w) = rp["warning_message"].as_str().filter(|w| !w.is_empty()) {
                pr.warnings.push(SliceWarning { message: w.to_string(), level: 2, error_code: None });
            }
        }
        // G-code header + extraction.
        let gname = format!("Metadata/plate_{idx}.gcode");
        if let Some(g) = read(&gname) {
            let head_end = g.windows(18).position(|w| w == b"; HEADER_BLOCK_END").unwrap_or(g.len().min(4096));
            let head = String::from_utf8_lossy(&g[..head_end]);
            for line in head.lines() {
                if let Some(v) = line.strip_prefix("; total layer number: ") {
                    pr.layer_count = v.trim().parse().unwrap_or(0);
                } else if let Some(v) = line.strip_prefix("; max_z_height: ") {
                    pr.max_z = v.trim().parse().unwrap_or(0.0);
                } else if let Some(rest) = line.strip_prefix("; model printing time: ") {
                    let mut parts = rest.split("; total estimated time: ");
                    let model = parts.next().map(parse_dhms).unwrap_or(0.0);
                    let total = parts.next().map(parse_dhms).unwrap_or(0.0);
                    // Header times are rounded to seconds; keep the precise total.
                    if pr.total_time_s == 0.0 {
                        pr.total_time_s = total;
                    }
                    pr.prepare_time_s = (total - model).max(0.0);
                    pr.print_time_s = (pr.total_time_s - pr.prepare_time_s).max(0.0);
                }
            }
            let gpath = out_dir.join(format!("plate_{idx}.gcode"));
            std::fs::write(&gpath, &g).map_err(ioe)?;
            pr.gcode = Some(gpath);
        }
        for (key, file) in [
            ("plate", format!("plate_{idx}.png")),
            ("small", format!("plate_{idx}_small.png")),
            ("no_light", format!("plate_no_light_{idx}.png")),
            ("top", format!("top_{idx}.png")),
            ("pick", format!("pick_{idx}.png")),
        ] {
            if let Some(b) = read(&format!("Metadata/{file}")) {
                let p = out_dir.join(&file);
                std::fs::write(&p, b).map_err(ioe)?;
                pr.thumbnails.insert(key.into(), p);
            }
        }
        plates.push(pr);
    }
    if plates.is_empty() {
        return Err(SliceError::Invalid("the sliced file has no plates".into()));
    }
    Ok(plates)
}

/// Parse "1d 2h 3m 4s" style durations.
pub fn parse_dhms(s: &str) -> f64 {
    let mut total = 0.0;
    for tok in s.split_whitespace() {
        let (num, unit) = tok.split_at(tok.find(|c: char| c.is_alphabetic()).unwrap_or(tok.len()));
        let n: f64 = num.parse().unwrap_or(0.0);
        total += n * match unit.trim_end_matches(';') {
            "d" => 86400.0,
            "h" => 3600.0,
            "m" => 60.0,
            "s" => 1.0,
            _ => 0.0,
        };
    }
    total
}

/// Rewrite `Metadata/slice_info.config` with `printer_model_id` set (the
/// official GUI always fills it; the printer uses it to check the file).
pub fn fix_printer_model_id(gcode_3mf: &Path, model_id: &str) -> Result<(), SliceError> {
    if model_id.is_empty() {
        return Ok(());
    }
    let ioe = |e: std::io::Error| SliceError::Io(crate::io::IoError::io(gcode_3mf, e));
    let ze = |e: zip::result::ZipError| SliceError::Io(crate::io::IoError::format(gcode_3mf, e.to_string()));
    let src = std::fs::File::open(gcode_3mf).map_err(ioe)?;
    let mut zin = zip::ZipArchive::new(src).map_err(ze)?;
    let info = {
        let Ok(mut e) = zin.by_name("Metadata/slice_info.config") else { return Ok(()) };
        let mut s = String::new();
        e.read_to_string(&mut s).map_err(ioe)?;
        s
    };
    let fixed = info.replace("key=\"printer_model_id\" value=\"\"", &format!("key=\"printer_model_id\" value=\"{model_id}\""));
    if fixed == info {
        return Ok(());
    }
    let tmp = gcode_3mf.with_extension("tmp");
    {
        let out = std::fs::File::create(&tmp).map_err(ioe)?;
        let mut zout = zip::ZipWriter::new(out);
        for i in 0..zin.len() {
            let e = zin.by_index_raw(i).map_err(ze)?;
            if e.name() == "Metadata/slice_info.config" {
                drop(e);
                zout.start_file("Metadata/slice_info.config", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated))
                    .map_err(ze)?;
                zout.write_all(fixed.as_bytes()).map_err(ioe)?;
            } else {
                zout.raw_copy_file(e).map_err(ze)?;
            }
        }
        zout.finish().map_err(ze)?;
    }
    std::fs::rename(&tmp, gcode_3mf).map_err(ioe)?;
    Ok(())
}

/// Copy a plate's G-code out of a slice result ("Export G-code").
pub fn export_gcode(result: &SliceResult, plate: usize, dest: &Path) -> Result<(), SliceError> {
    let p = result
        .plates
        .iter()
        .find(|p| p.plate == plate)
        .and_then(|p| p.gcode.clone())
        .ok_or_else(|| SliceError::Invalid(format!("plate {} was not sliced", plate + 1)))?;
    std::fs::copy(&p, dest).map_err(|e| SliceError::Io(crate::io::IoError::io(dest, e)))?;
    Ok(())
}

/// Copy the sliced project ("Export plate sliced file", what "Send to
/// printer" uploads).
pub fn export_gcode_3mf(result: &SliceResult, dest: &Path) -> Result<(), SliceError> {
    std::fs::copy(&result.gcode_3mf, dest).map_err(|e| SliceError::Io(crate::io::IoError::io(dest, e)))?;
    Ok(())
}

/// An event from a background [`SliceJob`].
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum SliceEvent {
    /// Progress update.
    Progress(SliceProgress),
    /// Finished successfully.
    Finished(SliceResult),
    /// Failed or cancelled (message).
    Failed {
        /// Error text.
        error: String,
    },
}

/// A slicing run on a background thread: poll/await `events`, `cancel()`
/// to abort, `wait()` for the result.
pub struct SliceJob {
    /// Progress and completion events (async-capable channel).
    pub events: async_channel::Receiver<SliceEvent>,
    cancel: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<Result<SliceResult, SliceError>>>,
}

impl SliceJob {
    /// Start slicing a snapshot of `project` in the background.
    pub fn start(project: Project, bundle: Arc<PresetBundle>, opts: SliceOptions) -> SliceJob {
        let (tx, rx) = async_channel::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        let handle = std::thread::spawn(move || {
            let tx2 = tx.clone();
            let r = slice_with(&project, &bundle, &opts, &mut |p| {
                let _ = tx2.try_send(SliceEvent::Progress(p.clone()));
            }, &c2);
            let _ = tx.try_send(match &r {
                Ok(res) => SliceEvent::Finished(res.clone()),
                Err(e) => SliceEvent::Failed { error: e.to_string() },
            });
            r
        });
        SliceJob { events: rx, cancel, handle: Some(handle) }
    }
    /// Request cancellation (the CLI process is killed).
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    /// True once the job has finished.
    pub fn is_finished(&self) -> bool {
        self.handle.as_ref().is_none_or(|h| h.is_finished())
    }
    /// Block until done and return the result.
    pub fn wait(mut self) -> Result<SliceResult, SliceError> {
        self.handle.take().expect("not waited yet").join().unwrap_or(Err(SliceError::Invalid("slicing thread panicked".into())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_lines() {
        let mut pl = (0, 2, 0.0);
        let p = parse_status_line("[info] [BambuStudio.cpp:500 default_status_callback] percent=40, warning_step=-1, message=Generating perimeters, message_type=0", &mut pl).unwrap();
        assert_eq!(p.plate_percent, 40.0);
        assert_eq!(p.message, "Generating perimeters");
        assert!(!p.warning);
        assert_eq!(p.total_percent, 20.0);
        let p = parse_status_line("percent=5, warning_step=-1, message=Slicing, message_type=0", &mut pl).unwrap();
        assert_eq!((p.plate_index, p.total_percent), (2, 52.5));
    }

    #[test]
    fn dhms() {
        assert_eq!(parse_dhms("49m 42s"), 2982.0);
        assert_eq!(parse_dhms("1h 2m 3s"), 3723.0);
        assert_eq!(parse_dhms("1d 0h 0m 1s"), 86401.0);
    }

    fn bundle() -> Option<PresetBundle> {
        let dir = bambu_core::paths::bambu_studio_resources().join("profiles");
        (dir.join("BBL.json").exists() && bambu_core::paths::bambu_studio_exe().exists()).then(|| {
            PresetBundle::load(&crate::presets::LoadOptions { profiles_dir: dir, vendors: vec!["BBL".into()], official_user_dirs: vec![], user_dir: None }).unwrap()
        })
    }

    /// Ground truth from the official GUI: 3DBenchy, A1 0.4, Textured PEI,
    /// 0.20mm Standard @BBL A1, Bambu PLA Basic @BBL A1: 3.87 m, 11.74 g,
    /// cost 0.19, total 49m4s, 240 layers, 48.00 mm.
    #[test]
    fn benchy_matches_official_gui() {
        let Some(b) = bundle() else { return };
        let stl = bambu_core::paths::bambu_studio_resources().join("model/3DBenchy.stl");
        let mut p = Project::for_printer(&b, "Bambu Lab A1 0.4 nozzle").unwrap();
        p.name = "benchy".into();
        crate::io::import_into(&mut p, &stl, 0).unwrap();
        let dir = std::env::temp_dir().join(format!("bambu-slicer-test-slice-{}", std::process::id()));
        let mut last = 0.0f32;
        let mut events = 0;
        let r = slice_with(&p, &b, &SliceOptions { output_dir: Some(dir.clone()), ..Default::default() }, &mut |pr| {
            last = pr.total_percent;
            events += 1;
        }, &AtomicBool::new(false))
        .unwrap();
        assert_eq!(last, 100.0);
        assert!(events > 5, "progress events: {events}");
        let pl = &r.plates[0];
        eprintln!("{}", serde_json::to_string_pretty(pl).unwrap());
        assert_eq!(pl.layer_count, 240);
        assert!((pl.max_z - 48.0).abs() < 1e-6);
        assert!((pl.filaments[0].used_m - 3.87).abs() < 0.005);
        assert!((pl.filaments[0].used_g - 11.74).abs() < 0.005);
        assert!((pl.cost - 0.19).abs() < 0.005);
        assert_eq!(pl.total_time_s.round() as i64, 49 * 60 + 4, "total time");
        assert!(pl.thumbnails.contains_key("plate"));
        let info = {
            let mut z = zip::ZipArchive::new(std::fs::File::open(&r.gcode_3mf).unwrap()).unwrap();
            let mut s = String::new();
            z.by_name("Metadata/slice_info.config").unwrap().read_to_string(&mut s).unwrap();
            s
        };
        assert!(info.contains("key=\"printer_model_id\" value=\"N2S\""));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn benchy_a1_mini_two_plates() {
        let Some(b) = bundle() else { return };
        let stl = bambu_core::paths::bambu_studio_resources().join("model/3DBenchy.stl");
        let printer = b.printer_for("Bambu Lab A1 mini", 0.4).unwrap().name.clone();
        let mut p = Project::for_printer(&b, &printer).unwrap();
        assert_eq!(p.process, "0.20mm Standard @BBL A1M");
        p.name = "mini".into();
        let id = crate::io::import_into(&mut p, &stl, 0).unwrap()[0];
        let pl = p.add_plate();
        let id2 = p.clone_object(id, 1).unwrap()[0];
        p.move_to_plate(id2, pl).unwrap();
        p.scale(id2, [0.5, 0.5, 0.5]).unwrap();
        for plate in 0..2 {
            crate::arrange::arrange(&mut p, &crate::arrange::ArrangeOptions { plate: Some(plate), ..Default::default() }).unwrap();
        }
        assert!(p.check_placement().is_empty());
        let dir = std::env::temp_dir().join(format!("bambu-slicer-test-slice-mini-{}", std::process::id()));
        let r = slice_with(&p, &b, &SliceOptions { output_dir: Some(dir.clone()), ..Default::default() }, &mut |_| {}, &AtomicBool::new(false)).unwrap();
        assert_eq!(r.plates.len(), 2);
        assert_eq!(r.plates[0].layer_count, 240);
        assert_eq!(r.plates[1].layer_count, 120);
        assert!(r.plates[1].total_weight_g < r.plates[0].total_weight_g / 4.0);
        let model_id = b.model("Bambu Lab A1 mini").unwrap().model_id.clone().unwrap();
        let mut z = zip::ZipArchive::new(std::fs::File::open(&r.gcode_3mf).unwrap()).unwrap();
        let mut s = String::new();
        z.by_name("Metadata/slice_info.config").unwrap().read_to_string(&mut s).unwrap();
        assert!(s.contains(&format!("key=\"printer_model_id\" value=\"{model_id}\"")));
        // Cancellation stops the CLI.
        let cancel = AtomicBool::new(true);
        assert!(matches!(slice(&p, &b, Some(0), &mut |_| {}, &cancel), Err(SliceError::Cancelled)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
