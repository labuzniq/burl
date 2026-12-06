use std::time::{Duration, SystemTime};

use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Clear, Paragraph, Widget, Wrap},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::{
    app::{App, Key, Removal, Selected, View},
    directory::{BigRow, Shown},
    model::{Kind, Located},
    remove::{How, shown_name},
};

const SMALLEST: (u16, u16) = (60, 15);

type Hint = (&'static [Key], &'static str, &'static str);

const KEYS: &[Hint] = &[
    (&[Key::Up, Key::Down], "↑↓", "move"),
    (&[Key::Char(' ')], "space", "measure"),
    (&[Key::Right], "→", "go in"),
    (&[Key::Left], "←", "go out"),
    (&[Key::Tab], "tab", "other pane"),
    (&[Key::Char('b')], "b", "biggest files"),
    (&[Key::Char('t')], "t", "trash"),
    (&[Key::Char('e')], "e", "erase"),
    (&[Key::Char('q')], "q", "quit"),
];
const TRASH_KEYS: &[Hint] = &[
    (&[Key::Char('y')], "y", "move to the Trash"),
    (&[Key::Escape], "esc", "keep it"),
];
const ERASE_KEYS: &[Hint] = &[
    (&[Key::Enter], "enter", "erase for good"),
    (&[Key::Escape], "esc", "keep it"),
];

const VALUE: usize = 8;
const MARK: usize = 2;
const AGE: usize = 4;
const READABLE_NAME: usize = 10;
const WITH_BARS: usize = 64;

pub fn draw(frame: &mut Frame, app: &App, now: SystemTime) {
    let area = frame.area();
    let buffer = frame.buffer_mut();
    if area.width < SMALLEST.0 || area.height < SMALLEST.1 {
        let (width, height) = SMALLEST;
        let text = format!(
            "The window is too small. burl needs {width}x{height}, and this is {}x{}.",
            area.width, area.height
        );
        let text = Paragraph::new(text).wrap(Wrap { trim: true });
        return text.render(area, buffer);
    }
    let keys = match app.removal {
        Removal::AskingTrash(_) => TRASH_KEYS,
        Removal::AskingErase { .. } => ERASE_KEYS,
        Removal::Idle | Removal::Running(..) => KEYS,
    };
    let footer_height = key_lines(keys, area.width, |_| true).len() as u16;
    let notice = notice(app, area.width, area.height - footer_height, now);
    let [panes, notice_area, footer] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(notice.len() as u16),
        Constraint::Length(footer_height),
    ])
    .areas(area);
    let [sidebar, line, main] = Layout::horizontal([
        Constraint::Length(area.width / 4 - 1),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(panes);

    draw_sidebar(buffer, sidebar, app, now);
    for y in line.rows() {
        buffer.set_span(y.x, y.y, &"│".dim(), 1);
    }
    match &app.selected {
        Some(selected) => draw_main(buffer, main, app, selected, now),
        None => message(buffer, main, "Press Space to show what is in a directory."),
    }
    Clear.render(notice_area, buffer);
    Paragraph::new(notice).render(notice_area, buffer);
    let keys = key_lines(keys, area.width, |keys| {
        keys.iter().any(|key| app.works(*key))
    });
    Paragraph::new(keys).render(footer, buffer);
}

fn notice(app: &App, width: u16, height: u16, now: SystemTime) -> Vec<Line<'static>> {
    let text = match (&app.removal, &app.message) {
        (Removal::AskingTrash(entry), _) => {
            let title = "Move this to the Trash?";
            return question(app, title, entry, None, (width, height), now);
        }
        (Removal::AskingErase { entry, typed }, _) => {
            let title = "Erase this for good? It does not go to the Trash.";
            return question(app, title, entry, Some(typed), (width, height), now);
        }
        (_, Some(message)) => message.clone(),
        (Removal::Running(how, entry), None) => {
            let name = shown_name(entry.path.file_name().unwrap_or_default());
            match how {
                How::Trash => format!("Moving {name} to the Trash."),
                How::Erase => format!("Erasing {name}. If you quit, it stops part way."),
            }
        }
        (Removal::Idle, None) => app.note().unwrap_or_default().to_owned(),
    };
    let lines = wrap(&text, width - 2).into_iter().take(height.into());
    lines.map(|line| Line::from(format!(" {line}"))).collect()
}

fn question(
    app: &App,
    title: &'static str,
    entry: &Located,
    typed: Option<&String>,
    (width, height): (u16, u16),
    now: SystemTime,
) -> Vec<Line<'static>> {
    let width = usize::from(width);
    let size = label(app.shown(&entry.path), now).compact();
    let mut below_path = vec![Line::from(format!(" Size: {size}"))];
    if let Some(typed) = typed {
        let name = shown_name(entry.path.file_name().unwrap_or_default());
        let [before, after] = [" Type ", ", then press Enter."];
        let name = shorten(&name, width - before.width() - after.width());
        below_path.push(Line::from(vec![before.into(), name.bold(), after.into()]));

        let typed = shown_name(typed.as_ref());
        let mut ends = typed
            .grapheme_indices(true)
            .map(|(start, _)| &typed[start..]);
        let end = ends
            .find(|end| end.width() + 4 <= width)
            .unwrap_or_default();
        let end = end.to_owned();
        below_path.push(Line::from(vec![" > ".into(), end.into(), " ".reversed()]));
    }

    let mut lines = vec![
        Line::from("─".repeat(width)).dim(),
        Line::from(format!(" {title}")).bold(),
    ];
    let room = usize::from(height) - lines.len() - below_path.len();
    let path = shown_name(entry.path.as_os_str());
    let mut path_lines = cut(&path, width - 2);
    if path_lines.len() > room {
        path_lines = cut(&shorten(&path, room * (width - 3)), width - 2);
    }
    lines.extend(path_lines.iter().map(|line| Line::from(format!(" {line}"))));
    lines.extend(below_path);
    lines
}

fn key_lines(keys: &[Hint], width: u16, works: impl Fn(&[Key]) -> bool) -> Vec<Line<'static>> {
    let mut lines = vec![Line::default()];
    for (keys, sign, does) in keys {
        if !works(keys) {
            continue;
        }
        let hint = [format!(" {sign}").bold(), format!(" {does} ").dim()];
        let hint_width: usize = hint.iter().map(Span::width).sum();
        if lines[lines.len() - 1].width() + hint_width > width.into() {
            lines.push(Line::default());
        }
        let last = lines.len() - 1;
        lines[last].spans.extend(hint);
    }
    lines
}

fn draw_sidebar(buffer: &mut Buffer, area: Rect, app: &App, now: SystemTime) {
    let lines = app.sidebar.lines();
    let cursor = lines
        .iter()
        .position(|line| line.path == app.sidebar.cursor);
    let cursor = cursor.unwrap_or(0);
    let selected = app.selected.as_ref().map(|s| &s.directory.path);
    let has_keys = !app.selected.as_ref().is_some_and(|s| s.has_keys);
    let width = usize::from(area.width);

    let step = if width < 24 { 1 } else { 2 };
    let indent = |depth: usize| depth.saturating_sub(1) * step;
    let deepest = width - 1 - READABLE_NAME;
    let hidden_indent = indent(lines[cursor].depth).saturating_sub((width / 3).min(deepest - step));

    let visible = scrolled(lines.len(), cursor, area.height);
    for ((index, line), row) in lines.iter().enumerate().skip(visible).zip(area.rows()) {
        let indent = indent(line.depth)
            .saturating_sub(hidden_indent)
            .min(deepest);
        let is_selected = selected == Some(&line.path);
        let gutter = match (index == cursor, is_selected) {
            (true, _) => "›",
            (false, true) => "•",
            (false, false) => " ",
        };
        let name = shown_name(line.path.file_name().unwrap_or(line.path.as_os_str()));
        let measuring = app.measuring().filter(|d| d.path == line.path);
        let label = match (measuring, app.memory.get(&line.path), line.kind) {
            (Some(directory), _, _) => label(directory.total, now),
            (_, Some(remembered), _) => label(Shown::Ended(remembered), now),
            _ if line.no_access => label(Shown::NoAccess, now),
            (_, _, Some(kind)) => kind_label(kind).unwrap_or_default(),
            _ => Label::default(),
        };
        let label = app.removing(&line.path).map_or(label, removing_label);
        let mut size = label.compact();
        if !size.is_empty() {
            size.push(' ');
        }

        let room = width - 1 - indent;
        let mut name_room = room.saturating_sub(size.width() + 1);
        if size.is_empty() || name_room < name.width().min(READABLE_NAME) {
            size.clear();
            name_room = room;
        }
        let name = fill(&shorten(&name, name_room), room - size.width());
        let name_style = if is_selected {
            Style::new().bold()
        } else {
            Style::new()
        };
        let line = Line::from(vec![
            gutter.into(),
            " ".repeat(indent).into(),
            Span::styled(name, name_style),
            Span::styled(size, label.style()),
        ]);
        buffer.set_line(row.x, row.y, &line, row.width);
        if index == cursor && has_keys {
            buffer.set_style(row, Modifier::REVERSED);
        }
    }
}

fn draw_main(buffer: &mut Buffer, area: Rect, app: &App, selected: &Selected, now: SystemTime) {
    let directory = &selected.directory;
    let [header, caption, body] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(area);

    let path = shown_name(directory.path.as_os_str());
    let total = label(directory.total, now);
    let total = app.removing(&directory.path).map_or(total, removing_label);
    let line = row_line(area.width, " ", path.bold(), None, &total);
    buffer.set_line(header.x, header.y, &line, header.width);

    let mut notes = Vec::new();
    if selected.view == View::Biggest {
        notes.push("Biggest files".to_owned());
    }
    match directory.total.size().map_or(0, |size| size.unread_dirs) {
        0 => {}
        1 => notes.push("1 directory unreadable".to_owned()),
        unread => notes.push(format!("{unread} directories unreadable")),
    }
    if app.measuring_selected() {
        notes.push("measuring".to_owned());
    }
    while notes.join(" · ").width() >= caption.width.into() {
        notes.pop();
    }
    let notes = format!(" {}", notes.join(" · "));
    buffer.set_span(caption.x, caption.y, &notes.dim(), caption.width);

    if let Some(text) = instead_of_rows(app, selected) {
        return message(buffer, area, text);
    }
    let cursor = selected.cursor().unwrap_or(0);
    let from = scrolled(selected.len(), cursor, body.height);
    let largest = content(app, selected, 0, now).map_or(0, |(_, bytes, _)| bytes);
    for (index, row) in (from..).zip(body.rows()) {
        let Some((name, bytes, label)) = content(app, selected, index, now) else {
            break;
        };
        let gutter = if index == cursor { "›" } else { " " };
        let share = bytes as f64 / largest.max(1) as f64;
        let line = row_line(row.width, gutter, name.into(), Some(share), &label);
        buffer.set_line(row.x, row.y, &line, row.width);
        if index == cursor && selected.has_keys {
            buffer.set_style(row, Modifier::REVERSED);
        }
    }
}

fn content(
    app: &App,
    selected: &Selected,
    index: usize,
    now: SystemTime,
) -> Option<(String, u64, Label)> {
    let directory = &selected.directory;
    let (path, name, bytes, label) = match selected.view {
        View::Inside => {
            let row = directory.rows.as_ref()?.get(index)?;
            let mut name = shown_name(&row.entry.name);
            if row.entry.kind != Kind::File {
                name.push('/');
            }
            let label = kind_label(&row.entry.kind).unwrap_or_else(|| label(row.shown, now));
            let path = directory.path.join(&row.entry.name);
            (path, name, row.shown.bytes(), label)
        }
        View::Biggest => {
            let BigRow { file, shown } = directory.biggest.get(index)?;
            let below = file.path.strip_prefix(&directory.path);
            let name = shown_name(below.unwrap_or(&file.path).as_os_str());
            let label = label(*shown, now);
            (file.path.clone(), name, file.bytes, label)
        }
    };
    let label = app.removing(&path).map_or(label, removing_label);
    Some((name, bytes, label))
}

fn instead_of_rows(app: &App, selected: &Selected) -> Option<&'static str> {
    let directory = &selected.directory;
    match (&directory.rows, selected.view) {
        _ if directory.total == Shown::NoAccess => Some("This directory cannot be read."),
        (None, _) => Some("Opening the directory."),
        _ if selected.len() > 0 => None,
        (_, View::Inside) => Some("This directory is empty."),
        (_, View::Biggest) if app.measuring_selected() => Some("Looking for files."),
        (_, View::Biggest) => Some("There are no files below this directory."),
    }
}

fn row_line<'a>(
    width: u16,
    gutter: &'a str,
    name: Span<'a>,
    share: Option<f64>,
    label: &Label,
) -> Line<'a> {
    let width = usize::from(width);
    let value = shorten(&label.value, width / 2);
    let value = format!("{value:>VALUE$}");
    let bar = match share {
        Some(share) if width >= WITH_BARS => {
            let room = (width / 6).min(20);
            let halves = (share * (room * 2) as f64).round() as usize;
            let bar = "━".repeat(halves / 2) + ["", "╸"][halves % 2];
            fill(&bar, (room + VALUE + 1).saturating_sub(value.width()))
        }
        _ => String::new(),
    };
    let room = width - 2 - bar.width() - value.width() - MARK - AGE;
    let name = Span::styled(fill(&shorten(&name.content, room), room), name.style);
    let end = fill(label.mark, MARK) + &fill(&label.age, AGE);
    Line::from(vec![
        gutter.into(),
        name,
        " ".into(),
        bar.blue(),
        Span::styled(value + &end, label.style()),
    ])
}

fn message(buffer: &mut Buffer, area: Rect, text: &str) {
    let [_, text_area] = Layout::vertical([Constraint::Length(2), Constraint::Fill(1)]).areas(area);
    let [_, text_area] =
        Layout::horizontal([Constraint::Length(1), Constraint::Fill(1)]).areas(text_area);
    Paragraph::new(text)
        .wrap(Wrap { trim: true })
        .render(text_area, buffer);
}

fn scrolled(len: usize, cursor: usize, height: u16) -> usize {
    let height = usize::from(height);
    cursor
        .saturating_sub(height / 2)
        .min(len.saturating_sub(height))
}

#[derive(Default)]
struct Label {
    value: String,
    mark: &'static str,
    age: String,
    dim: bool,
}

impl Label {
    fn bytes(bytes: u64) -> Label {
        Label {
            value: decimal(bytes),
            ..Label::default()
        }
    }

    fn compact(&self) -> String {
        let gap = if self.age.is_empty() { 0 } else { MARK };
        let mark = fill(self.mark, gap);
        format!("{}{mark}{}", self.value, self.age)
    }

    fn style(&self) -> Style {
        if self.dim {
            Style::new().dim()
        } else {
            Style::new()
        }
    }
}

fn removing_label(how: How) -> Label {
    let value = match how {
        How::Trash => "moving",
        How::Erase => "erasing",
    };
    Label {
        value: value.to_owned(),
        mark: "…",
        dim: true,
        ..Label::default()
    }
}

fn kind_label(kind: &Kind) -> Option<Label> {
    let value = match kind {
        Kind::File | Kind::Dir => return None,
        Kind::OtherDisk => "other disk".to_owned(),
        Kind::SameAs(path) => format!("same as {}", shown_name(path.as_os_str())),
    };
    Some(Label {
        value,
        ..Label::default()
    })
}

fn label(shown: Shown, now: SystemTime) -> Label {
    match shown {
        Shown::Nothing => Label {
            mark: "…",
            dim: true,
            ..Label::default()
        },
        Shown::Counting(size) => Label {
            mark: if size.unread_dirs > 0 { "+…" } else { "…" },
            dim: true,
            ..Label::bytes(size.bytes)
        },
        Shown::Ended(remembered) => {
            let age = match now.duration_since(remembered.at) {
                Ok(past) => age(past),
                Err(error) if age(error.duration()).is_empty() => String::new(),
                Err(_) => "?".to_owned(),
            };
            Label {
                mark: if remembered.size.unread_dirs > 0 {
                    "+"
                } else {
                    ""
                },
                dim: !age.is_empty(),
                age,
                ..Label::bytes(remembered.size.bytes)
            }
        }
        Shown::NoAccess => Label {
            value: "no access".to_owned(),
            ..Label::default()
        },
    }
}

fn age(past: Duration) -> String {
    let seconds = past.as_secs();
    let minutes = seconds / 60;
    let (hours, days) = (minutes / 60, minutes / 60 / 24);
    match () {
        () if seconds <= 60 => String::new(),
        () if hours == 0 => format!("{minutes}m"),
        () if days == 0 => format!("{hours}h"),
        () if days < 365 => format!("{days}d"),
        () => format!("{}y", days / 365),
    }
}

fn decimal(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.0;
    for unit in ["KB", "MB", "GB", "TB"] {
        if value < 999.95 {
            return format!("{value:.1} {unit}");
        }
        value /= 1000.0;
    }
    format!("{value:.1} PB")
}

fn shorten(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    let room = width.saturating_sub(1);
    let graphemes: Vec<&str> = text.graphemes(true).collect();
    let fitting = |parts: &mut dyn Iterator<Item = &&str>, room: usize| {
        let mut used = 0;
        parts
            .take_while(|part| {
                used += part.width();
                used <= room
            })
            .count()
    };
    let head = fitting(&mut graphemes.iter(), room / 2);
    let tail = fitting(&mut graphemes.iter().rev(), room - room / 2);
    let tail = &graphemes[graphemes.len() - tail..];
    format!("{}…{}", graphemes[..head].concat(), tail.concat())
}

fn wrap(text: &str, width: u16) -> Vec<String> {
    let width = width.into();
    let mut lines: Vec<String> = Vec::new();
    for word in text.split(' ') {
        match lines.last_mut() {
            Some(line) if line.width() + 1 + word.width() <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.extend(cut(word, width)),
        }
    }
    lines
}

fn cut(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for grapheme in text.graphemes(true) {
        if lines[lines.len() - 1].width() + grapheme.width() > width {
            lines.push(String::new());
        }
        let last = lines.len() - 1;
        lines[last].push_str(grapheme);
    }
    lines
}

fn fill(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(text.width())))
}
