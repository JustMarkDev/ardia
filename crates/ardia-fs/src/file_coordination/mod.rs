use std::time::Duration;

pub const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Writing {
    Deleting,
    Moving,
    Replacing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoordinationError {
    TimedOut,
    Failed(String),
}

impl std::fmt::Display for CoordinationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CoordinationError::TimedOut => f.write_str("the file didn’t answer in time"),
            CoordinationError::Failed(problem) => f.write_str(problem),
        }
    }
}

#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod platform;

pub use platform::{moving, read, write};

#[cfg(test)]
mod tests {
    use super::{Writing, moving, read, write};

    #[test]
    fn each_coordinated_access_runs_its_body_inside_and_returns_its_value() {
        let dir = std::env::temp_dir().join(format!("ardia-coordination-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("one.txt");
        let moved = dir.join("two.txt");
        let wrote = write(&file, Writing::Replacing, || {
            std::fs::write(&file, "hello").is_ok()
        });
        assert_eq!(wrote, Ok(true));
        assert_eq!(
            read(&file, || std::fs::read_to_string(&file).unwrap()),
            Ok("hello".to_owned())
        );
        assert_eq!(
            moving(&file, &moved, || std::fs::rename(&file, &moved).is_ok()),
            Ok(true)
        );
        assert_eq!(read(&dir.join("missing"), || 7), Ok(7));
        assert_eq!(
            write(&moved, Writing::Deleting, || std::fs::remove_file(&moved)
                .is_ok()),
            Ok(true)
        );
        assert!(!moved.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
