//! Load presets for the A1 0.4, import a model, arrange, slice with the
//! official CLI and print the results as JSON.
//!
//! cargo run -p bambu-slicer --example slice -- <model.stl|model.3mf> [printer preset]

use bambu_slicer::{arrange, io, presets::PresetBundle, project::Project, slice};
use std::sync::atomic::AtomicBool;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let model = args.next().ok_or("usage: slice <model.stl|model.3mf> [printer preset]")?;
    let printer = args.next().unwrap_or_else(|| "Bambu Lab A1 0.4 nozzle".into());
    let bundle = PresetBundle::load_default()?;
    let mut project = Project::for_printer(&bundle, &printer)?;
    project.name = std::path::Path::new(&model).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    io::import_into(&mut project, model.as_ref(), 0)?;
    arrange::arrange(&mut project, &arrange::ArrangeOptions::default())?;
    let result = slice::slice(
        &project,
        &bundle,
        None,
        &mut |p| eprintln!("[{:>5.1}%] {}", p.total_percent, p.message),
        &AtomicBool::new(false),
    )?;
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "printer": project.printer,
            "process": project.process,
            "filaments": project.filaments,
            "objects": project.object_infos(),
            "result": result,
        }))?
    );
    Ok(())
}
