mod ast_guard;
mod cgu_graph;
mod cli;
mod freshness;
mod func_graph;
mod macho;
mod patcher;
mod socket;
mod stubs;
mod tty;
mod watch;
mod wire;
mod wrapper;

use std::process::ExitCode;

pub(super) fn run() -> ExitCode {
    cli::run(std::env::args_os().skip(1).collect())
}
