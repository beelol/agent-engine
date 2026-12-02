//! `agent-supervisor <run-dir>`: supervises the child `<run-dir>/launch.json` describes, with no
//! hooks. An app that needs hooks calls `agent_supervisor::run_with` from its own binary.

fn main() {
    let Some(dir) = std::env::args_os().nth(1) else {
        eprintln!("usage: agent-supervisor <run-dir>");
        std::process::exit(2);
    };
    if let Err(error) = agent_supervisor::run(dir.into()) {
        eprintln!("agent-supervisor: {error:#}");
        std::process::exit(1);
    }
}
