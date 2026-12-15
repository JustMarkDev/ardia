#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaCommand {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    SeekBy(f64),
    SeekTo(f64),
    SetVolume(f64),
    SetRate(f64),
}

impl MediaCommand {
    pub fn wire(self) -> (&'static str, f64) {
        match self {
            MediaCommand::Play => ("play", 0.0),
            MediaCommand::Pause => ("pause", 0.0),
            MediaCommand::Toggle => ("toggle", 0.0),
            MediaCommand::Next => ("next", 0.0),
            MediaCommand::Previous => ("previous", 0.0),
            MediaCommand::SeekBy(seconds) => ("seekBy", seconds),
            MediaCommand::SeekTo(seconds) => ("seekTo", seconds),
            MediaCommand::SetVolume(level) => ("volume", level),
            MediaCommand::SetRate(rate) => ("rate", rate),
        }
    }

    pub fn starts_playback(self) -> bool {
        matches!(self, MediaCommand::Play | MediaCommand::Toggle)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaAction {
    Toggle,
    Back,
    Ahead,
    SeekTo(f64),
    SetVolume(f64),
    SetRate(f64),
}
