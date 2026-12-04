mod cli;
mod mcp;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || (args.len() == 1 && (args[0] == "app" || args[0] == "open")) {
        std::process::exit(cli::run(vec!["app".into(), "open".into()]));
    }
    if args[0] == "mcp" {
        let headless = args.iter().any(|a| a == "--headless");
        if let Err(e) = mcp::serve(headless) {
            eprintln!("mcp: {e:#}");
            std::process::exit(1);
        }
        return;
    }
    std::process::exit(cli::run(args));
}
