use ratatui::style::{Color, Modifier, Style};

pub const ACCENT: Style = Style::new().fg(Color::Cyan);
pub const STRONG_ACCENT: Style = ACCENT.add_modifier(Modifier::BOLD);
pub const QUIET: Style = Style::new().add_modifier(Modifier::DIM);
pub const DIRECTORY: Style = Style::new().fg(Color::LightBlue);

pub const CURSOR: Style = CURSOR_WITHOUT_KEYS
    .bg(Color::Indexed(24))
    .add_modifier(Modifier::BOLD);
pub const CURSOR_WITHOUT_KEYS: Style = Style::new()
    .bg(Color::Indexed(238))
    .fg(Color::Indexed(255))
    .remove_modifier(Modifier::DIM);

pub const FRESH: Style = Style::new().fg(Color::Green);
pub const RECENT: Style = Style::new().fg(Color::Yellow);
pub const OLD: Style = Style::new().fg(Color::Red);

pub const TRASH: Style = Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD);
pub const ERASE: Style = Style::new().fg(Color::Red).add_modifier(Modifier::BOLD);
