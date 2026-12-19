use std::time::{Duration, Instant};

use crate::import_readers::dia_tabs::{
    BUNDLE_ID, Consent, DIDNT_OPEN, DiaApp, DiaError, DiaTabsResult, NOT_INSTALLED, ScriptWindow,
    read, script_error,
};

pub struct SystemDia {
    launched: bool,
    timeout: Duration,
}

impl Default for SystemDia {
    fn default() -> Self {
        SystemDia {
            launched: false,
            timeout: Duration::from_secs(10),
        }
    }
}

const WINDOWS_SCRIPT: &str = r#"
const dia = Application("company.thebrowser.dia");
JSON.stringify(dia.windows().map((w, wi) => ({
  id: String(w.id()), name: String(w.name() || ""), index: w.index() || wi + 1,
  profiles: w.profiles().map((p, pi) => ({
    name: String(p.name() || ""), index: p.index() || pi + 1,
    tabs: p.tabs().map((t) => ({ id: String(t.id()), title: String(t.title() || ""), url: t.url() || null,
      isPinned: !!t.isPinned(), isFocused: !!t.isFocused() }))
  }))
})));
"#;

const SCRIPT_OUTPUT_BYTES: u64 = 32 * 1024 * 1024;
const SCRIPT_ERROR_BYTES: u64 = 64 * 1024;

fn drain<R: std::io::Read + Send + 'static>(
    pipe: Option<R>,
    limit: u64,
) -> Option<std::thread::JoinHandle<Vec<u8>>> {
    let mut pipe = pipe?;
    std::thread::Builder::new()
        .name("ardia-import-osascript".into())
        .spawn(move || {
            use std::io::Read;
            let mut kept = Vec::new();
            let _ = (&mut pipe).take(limit + 1).read_to_end(&mut kept);
            let _ = std::io::copy(&mut pipe, &mut std::io::sink());
            kept
        })
        .ok()
}

fn osascript(script: &str, timeout: Duration) -> Result<String, DiaError> {
    use std::process::{Command, Stdio};
    let mut child = Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-e", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| DiaError::Unreadable(format!("Dia couldn't list its tabs ({e})")))?;
    let stdout = drain(child.stdout.take(), SCRIPT_OUTPUT_BYTES);
    let stderr = drain(child.stderr.take(), SCRIPT_ERROR_BYTES);
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(DiaError::Unreadable(format!(
                    "Dia didn't answer within {} seconds",
                    timeout.as_secs()
                )));
            }
        }
    };
    let out = stdout.and_then(|t| t.join().ok()).unwrap_or_default();
    let err = stderr.and_then(|t| t.join().ok()).unwrap_or_default();
    if out.len() as u64 > SCRIPT_OUTPUT_BYTES {
        return Err(DiaError::Unreadable(
            "Dia listed more tabs than Ardia can read".into(),
        ));
    }
    if status.success() {
        return Ok(String::from_utf8_lossy(&out).into_owned());
    }
    Err(script_error(&String::from_utf8_lossy(&err)))
}

fn running_now() -> bool {
    osascript(
        &format!("Application(\"{BUNDLE_ID}\").running()"),
        Duration::from_secs(5),
    )
    .is_ok_and(|out| out.trim() == "true")
}

impl DiaApp for SystemDia {
    fn is_running(&self) -> bool {
        running_now()
    }

    fn launch_hidden(&mut self) -> Result<(), DiaError> {
        if crate::app_icons::browser_app_path("dia").is_none() {
            return Err(DiaError::NotFound(NOT_INSTALLED.into()));
        }
        let opened = std::process::Command::new("/usr/bin/open")
            .args(["-g", "-j", "-b", BUNDLE_ID])
            .status()
            .is_ok_and(|s| s.success());
        if !opened {
            return Err(DiaError::NotRunning(DIDNT_OPEN.into()));
        }
        self.launched = true;
        Ok(())
    }

    fn consent(&self) -> Consent {
        if !running_now() {
            return if crate::app_icons::browser_app_path("dia").is_some() {
                Consent::NotRunning
            } else {
                Consent::NotInstalled
            };
        }
        Consent::Granted
    }

    fn quit_if_launched(&mut self) {
        if std::mem::take(&mut self.launched) {
            let _ = osascript(
                &format!("Application(\"{BUNDLE_ID}\").quit()"),
                Duration::from_secs(5),
            );
        }
    }

    fn windows(&self) -> Result<Vec<ScriptWindow>, DiaError> {
        for _ in 0..3 {
            let out = osascript(WINDOWS_SCRIPT, self.timeout)?;
            if let Ok(windows) = serde_json::from_str::<Vec<ScriptWindow>>(out.trim()) {
                return Ok(windows);
            }
        }
        Err(DiaError::Unreadable(
            "Dia's tabs kept changing while they were read. Try again.".into(),
        ))
    }
}

pub fn read_from_dia() -> Result<DiaTabsResult, DiaError> {
    read(
        &mut SystemDia::default(),
        Duration::from_secs(20),
        Duration::from_millis(500),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_answer_bigger_than_the_pipe_is_read_while_it_runs() {
        let out = osascript("'a'.repeat(300000)", Duration::from_secs(8)).unwrap();
        assert_eq!(out.trim().len(), 300_000);
    }
}
