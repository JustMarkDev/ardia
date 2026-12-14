use super::*;

const INTERNAL: u8 = 1;
const AUTOMATION: u8 = 2;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct WindowFlags(u8);

impl WindowFlags {
    pub(super) fn internal(self) -> bool {
        self.0 & INTERNAL != 0
    }

    pub(super) fn automation(self) -> bool {
        self.0 & AUTOMATION != 0
    }

    fn set(&mut self, bit: u8, on: bool) {
        if on {
            self.0 |= bit;
        } else {
            self.0 &= !bit;
        }
    }
}

impl<T: DesktopTransport> DesktopEngine<T> {
    pub(super) fn set_window_flag(
        &self,
        window: EngineWindowId,
        command: WindowCommand,
    ) -> EngineResult<()> {
        let (bit, on) = match command {
            WindowCommand::SetInternal { on } => (INTERNAL, on),
            WindowCommand::SetAutomation { on } => (AUTOMATION, on),
            other => return self.window_op_command(window, other),
        };
        let hidden = self.shared.state.lock().window(window)?.hidden;
        if !hidden || self.transport.speaks_v2() {
            let answer = self.window_op_command(window, command);
            if hidden && bit == AUTOMATION {
                unsupported_or(answer, ())?;
            } else {
                answer?;
            }
        }
        self.shared
            .state
            .lock()
            .windows
            .get_mut(&window)
            .ok_or(EngineError::UnknownWindow(window))?
            .flags
            .set(bit, on);
        Ok(())
    }
}
