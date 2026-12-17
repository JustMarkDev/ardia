use std::io::{Read, Write};
use std::path::Path;

pub struct Launch<'a> {
    pub program: &'a Path,
    pub args: &'a [String],
    pub cwd: Option<&'a Path>,
    pub env: &'a [(String, String)],
    pub pty: Option<(u16, u16)>,
}

pub struct Tree;

impl Tree {
    pub fn terminate(&self) {}
    pub fn kill(&self) {}
    pub fn wait(&self) -> (Option<i32>, Option<i32>) {
        (None, None)
    }
    pub fn exited(&self) -> bool {
        true
    }
    pub fn resize(&self, _cols: u16, _rows: u16) -> Result<(), String> {
        Err("subprocesses aren't supported on this platform".into())
    }
}

#[derive(Clone, Default)]
pub struct StdinWaker;

impl StdinWaker {
    pub fn wake(&self) {}
}

pub struct Spawned {
    pub pid: u32,
    pub stdin: Option<Box<dyn Write + Send>>,
    pub stdin_closed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub stdin_waker: StdinWaker,
    pub stdout: Box<dyn Read + Send>,
    pub stderr: Option<Box<dyn Read + Send>>,
    pub tree: Tree,
}

pub fn spawn(_launch: &Launch<'_>) -> Result<Spawned, String> {
    Err("subprocesses aren't supported on this platform".into())
}

pub fn login_path() -> Option<String> {
    std::env::var("PATH").ok()
}

pub fn is_executable(_path: &Path) -> bool {
    false
}

pub const PATH_SEPARATOR: char = ':';

pub fn extensions(_command: &str) -> Vec<String> {
    vec![String::new()]
}
