use crate::common::*;
use ardia_shell::{ConsoleLevel, MountSpec};
use gpui::TestAppContext;

const NOISY: &str = r#"
import { div } from "ardia/ui";
console.log("loaded", 1);
console.warn({ careful: true });
console.error("broke");
export default function Noisy() { return div().child("noisy"); }
"#;

#[gpui::test]
fn console_lines_and_render_timings_reach_the_runtime_diagnostics(app: &mut TestAppContext) {
    let runtime = spawn(config(&[("noisy.js", NOISY)]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("noisy.js"));
    assert_eq!(view_texts(&view, &mut cx), vec!["noisy"]);
    let lines = runtime.diagnostics().console();
    let seen: Vec<(ConsoleLevel, &str)> = lines
        .iter()
        .map(|line| (line.level, line.message.as_str()))
        .collect();
    assert_eq!(
        seen,
        vec![
            (ConsoleLevel::Log, "loaded 1"),
            (ConsoleLevel::Warn, "{\"careful\":true}"),
            (ConsoleLevel::Error, "broke"),
        ]
    );
    assert!(lines.iter().all(|line| line.at_ms > 0));
    cx.run_until_parked();
    let renders = runtime.diagnostics().renders();
    let (name, timing) = renders
        .iter()
        .find(|(name, _)| name == "noisy.js")
        .expect("the view's materialization is timed");
    assert_eq!(name, "noisy.js");
    assert!(timing.renders >= 1);
    assert!(timing.peak_ms >= timing.last_ms);
    assert!(timing.average_ms.is_finite() && timing.average_ms >= 0.0);
}

#[gpui::test]
fn each_runtime_keeps_its_own_console(app: &mut TestAppContext) {
    let quiet = r#"
import { div } from "ardia/ui";
export default function Quiet() { return div().child("quiet"); }
"#;
    let loud = spawn(config(&[("noisy.js", NOISY)]));
    let silent = spawn(config(&[("quiet.js", quiet)]));
    let _loud = open(app, &loud, MountSpec::new("noisy.js"));
    let _silent = open(app, &silent, MountSpec::new("quiet.js"));
    assert_eq!(loud.diagnostics().console().len(), 3);
    assert!(silent.diagnostics().console().is_empty());
}
