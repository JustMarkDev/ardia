use super::{Command, CommandSpec};
use crate::shortcuts::Platform;

pub const VIDEO_TOUR_URL: Option<&str> = None;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Everywhere,
    MacOnly(&'static str),
    NotOnLinux(&'static str),
    Nowhere(&'static str),
}

impl Availability {
    pub(super) const fn of(command: Command) -> Self {
        use Command::*;
        match command {
            Hide | HideOthers | ShowAll => Self::MacOnly("Hiding apps works only on macOS"),
            TogglePageEngine => Self::MacOnly("Opening pages in WebKit works only on macOS"),
            ToggleJavaScriptFromAppleEvents => Self::MacOnly("Apple Events exist only on macOS"),
            Capture | CaptureVisiblePage => {
                Self::MacOnly("Capturing what a page shows works only on macOS for now")
            }
            Cast => Self::MacOnly("Casting works only on macOS for now"),
            Share => Self::NotOnLinux("Linux has no share dialog that every desktop supports"),
            VideoTour if VIDEO_TOUR_URL.is_none() => Self::Nowhere("There's no video tour yet"),
            _ => Self::Everywhere,
        }
    }

    pub const fn refusal_on(self, platform: Platform) -> Option<&'static str> {
        match self {
            Availability::Everywhere => None,
            Availability::MacOnly(_) if platform.is_mac() => None,
            Availability::NotOnLinux(_) if !matches!(platform, Platform::Linux) => None,
            Availability::MacOnly(reason)
            | Availability::NotOnLinux(reason)
            | Availability::Nowhere(reason) => Some(reason),
        }
    }
}

impl CommandSpec {
    pub const fn offered_on(&self, platform: Platform) -> bool {
        self.availability.refusal_on(platform).is_none()
    }
}

impl Command {
    pub fn refusal_on(self, platform: Platform) -> Option<&'static str> {
        self.spec().availability.refusal_on(platform)
    }

    pub fn refusal(self) -> Option<&'static str> {
        self.refusal_on(Platform::current())
    }
}

pub fn refusal_of(id: &str) -> Option<String> {
    let reason = Command::parse_id(id)?.0.refusal()?;
    Some(format!("{id} can't run here: {reason}"))
}

pub fn offers_video_tour() -> bool {
    Command::VideoTour.refusal().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::COMMANDS;

    #[test]
    fn each_platform_refuses_exactly_the_commands_it_cannot_run() {
        use Command::*;
        let mac_only = [
            Capture,
            CaptureVisiblePage,
            ToggleJavaScriptFromAppleEvents,
            Cast,
            TogglePageEngine,
            Hide,
            HideOthers,
            ShowAll,
        ];
        for platform in Platform::ALL {
            let refused: Vec<Command> = Command::ALL
                .iter()
                .copied()
                .filter(|command| command.refusal_on(platform).is_some())
                .collect();
            let mut expected: Vec<Command> = Command::ALL
                .iter()
                .copied()
                .filter(|command| !platform.is_mac() && mac_only.contains(command))
                .chain((platform == Platform::Linux).then_some(Share))
                .chain(VIDEO_TOUR_URL.is_none().then_some(VideoTour))
                .collect();
            expected.sort_by_key(|command| *command as usize);
            assert_eq!(refused, expected, "{platform:?}");
            for spec in COMMANDS {
                assert_eq!(
                    spec.offered_on(platform),
                    spec.command.refusal_on(platform).is_none()
                );
            }
        }
    }

    #[test]
    fn the_video_tour_address_is_a_web_page() {
        assert!(VIDEO_TOUR_URL.is_none_or(|url| url.starts_with("https://")));
    }
}
