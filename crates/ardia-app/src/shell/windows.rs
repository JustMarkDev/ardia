use crate::shell::{App, Shell, ShellBackend, WINDOWS_APP_ID, WINDOWS_APP_NAME};

impl ShellBackend for Shell {
    const QUIT_WORDS: (&str, &str) = ("Exit", "exit");

    fn install_identity(cx: &mut App) {
        cx.set_app_identity(WINDOWS_APP_ID, WINDOWS_APP_NAME);
    }
}
