use std::{fs::File, io::ErrorKind};

const PROTECTED: &str = "/Library/Application Support/com.apple.TCC/TCC.db";

pub fn granted() -> bool {
    !matches!(File::open(PROTECTED), Err(error) if error.kind() == ErrorKind::PermissionDenied)
}

pub fn steps(term_program: Option<&str>) -> String {
    let app = match term_program {
        Some("Apple_Terminal") => "Terminal",
        Some("iTerm.app") => "iTerm",
        Some("ghostty") => "Ghostty",
        Some("WezTerm") => "WezTerm",
        Some("WarpTerminal") => "Warp",
        Some("Hyper") => "Hyper",
        Some("Tabby") => "Tabby",
        Some("rio") => "Rio",
        _ => "your terminal app",
    };
    format!(
        "burl needs Full Disk Access to measure every directory.

1. Open System Settings.
2. Go to Privacy & Security, then Full Disk Access.
3. Turn on the switch for {app}.
   If it is not in the list, click + and choose it.
4. Quit {app} and open it again.
5. Run burl again.
"
    )
}

#[cfg(test)]
mod tests {
    use super::steps;

    #[test]
    fn steps_name_the_terminal_app_when_it_is_known() {
        let text = steps(Some("iTerm.app"));
        assert!(text.contains("switch for iTerm."));
        assert!(text.contains("Quit iTerm and"));
    }

    #[test]
    fn steps_stay_true_when_the_terminal_app_is_unknown() {
        for term_program in [None, Some("tmux"), Some("vscode")] {
            assert!(steps(term_program).contains("Quit your terminal app and"));
        }
    }
}
