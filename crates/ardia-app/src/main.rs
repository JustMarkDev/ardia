#[cfg(debug_assertions)]
#[global_allocator]
static ALLOCATIONS: ardia_profile::strict::CountingAlloc = ardia_profile::strict::CountingAlloc;

fn main() {
    ardia_app::enter_pty_if_requested();
    let code = ardia_app::run(std::env::args_os());
    ardia_app::logging::flush();
    std::process::exit(code);
}
