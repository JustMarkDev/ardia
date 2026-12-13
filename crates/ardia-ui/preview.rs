use anyhow::{Context, Result, bail};
use ardia_state::windows::WindowKind;
use ardia_ui::onboarding::{Step, flow::Source};
use ardia_ui::{MockUiHost, OnboardingRecord, OpenWindowTarget, UiHost};

#[derive(Debug, PartialEq)]
enum Preview {
    Browser,
    Settings,
    Onboarding(Option<OnboardingRecord>),
}

fn preview(args: &[String]) -> Result<Preview> {
    let (step, source) = match args {
        [name] if name == "browser" => return Ok(Preview::Browser),
        [name] if name == "settings" => return Ok(Preview::Settings),
        [] => ("source", None),
        [step] => (step.as_str(), None),
        [step, source] => (step.as_str(), Some(source)),
        _ => bail!("expected browser, settings or an onboarding step and optional source"),
    };
    match Step::from_key(step) {
        Some(Step::Intro) if source.is_none() => return Ok(Preview::Onboarding(None)),
        Some(Step::Intro | Step::Plugins) | None => bail!("unsupported onboarding step {step}"),
        Some(_) => {}
    }
    if let Some(source) = source
        && Source::from_key(source).is_none()
    {
        bail!("unknown browser {source}");
    }
    Ok(Preview::Onboarding(Some(OnboardingRecord {
        step: Some(step.to_owned()),
        source: source.cloned(),
        ..Default::default()
    })))
}

fn open(preview: Preview, cx: &mut gpui::App) -> Result<()> {
    ardia_ui::bind_global_keybindings(cx);
    let host = MockUiHost::fresh();
    let window_id = host
        .open_window(WindowKind::Main, None)
        .context("opening the in-memory browser")?;
    match preview {
        Preview::Browser => ardia_ui::open_browser_window(
            host,
            OpenWindowTarget {
                window_id,
                ..Default::default()
            },
            cx,
        ),
        Preview::Settings => ardia_ui::open_settings_window(host, cx),
        Preview::Onboarding(record) => {
            if let Some(record) = record {
                host.save_onboarding(record);
            }
            ardia_ui::open_onboarding_window(host, cx)
        }
    }?;
    Ok(())
}

fn main() -> Result<()> {
    let preview = preview(&std::env::args().skip(1).collect::<Vec<_>>())?;
    #[cfg(target_os = "macos")]
    ardia_engine::macos::platform::install_background_guard_if_requested()?;
    gpui_platform::application()
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx| {
            if let Err(error) = open(preview, cx) {
                eprintln!("ui-preview: {error:#}");
                std::process::exit(1);
            }
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_uses_the_same_onboarding_record_as_the_view() {
        let Preview::Onboarding(Some(record)) =
            preview(&["layout".into(), "fresh".into()]).unwrap()
        else {
            panic!("expected an onboarding record");
        };
        let host = MockUiHost::fresh();
        host.save_onboarding(record);
        let saved = host.onboarding_record().unwrap();
        assert_eq!(saved.step.as_deref(), Some("layout"));
        assert_eq!(saved.source.as_deref(), Some("fresh"));
        assert!(!saved.completed);
    }

    #[test]
    fn unknown_inputs_do_not_silently_show_a_different_preview() {
        assert!(preview(&["unknown".into()]).is_err());
        assert!(preview(&["layout".into(), "unknown".into()]).is_err());
        assert!(preview(&["plugins".into()]).is_err());
    }
}
