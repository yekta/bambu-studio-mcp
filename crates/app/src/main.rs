mod cli;
mod gui;
mod mcp;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let gui_only = args.is_empty() || (args.len() == 1 && (args[0] == "app" || args[0] == "gui"));
    if gui_only {
        return gui::run();
    }
    match args.first().map(String::as_str) {
        Some("mcp") => {
            let headless = args.iter().any(|a| a == "--headless");
            if let Err(e) = mcp::serve(headless) {
                eprintln!("mcp: {e:#}");
                std::process::exit(1);
            }
        }
        _ => std::process::exit(cli::run(args)),
    }
}

