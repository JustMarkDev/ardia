use ardia_engine_ipc::EngineLaunch;
use ardia_engine_ipc::engine::run_reference_engine;

pub const ENGINE_CHILD_TEST: &str = "reference_engine_child";
const ENGINE_CHILD_ROLE: &str = "ARDIA_ENGINE_IPC_TEST_ENGINE_CHILD";

pub fn engine_launch() -> EngineLaunch {
    let exe = std::env::current_exe();
    assert!(
        exe.is_ok(),
        "the test binary cannot find itself: {:?}",
        exe.as_ref().err()
    );
    let mut launch = EngineLaunch::new(exe.unwrap_or_default());
    launch.args = [
        "--exact",
        ENGINE_CHILD_TEST,
        "--nocapture",
        "--test-threads=1",
        "--quiet",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    launch.envs.push((ENGINE_CHILD_ROLE.into(), "1".into()));
    launch
}

pub fn serve_when_launched_as_the_engine() {
    if std::env::var_os(ENGINE_CHILD_ROLE).is_none() {
        return;
    }
    let code = match run_reference_engine() {
        Ok(_) => 0,
        Err(error) => {
            eprintln!("reference engine child: {error}");
            2
        }
    };
    std::process::exit(code);
}
