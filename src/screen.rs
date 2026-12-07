use std::{iter, time::SystemTime};

use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Constraint, Layout, Margin, Rect},
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, Padding, Paragraph, Widget, Wrap},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::{
    app::{Answer, App, Content, Key, Question, Removal, Selected},
    directory::{BigRow, Shown},
    model::Kind,
    remove::{How, shown_name},
    style,
};

const SMALLEST: (u16, u16) = (60, 15);

#[derive(Clone, Copy)]
struct Hint {
    keys: &'static [Key],
    sign: &'static str,
    does: &'static str,
}

const fn hint(keys: &'static [Key], sign: &'static str, does: &'static str) -> Hint {
    Hint { keys, sign, does }
}

const KEYS: &[(Hint, &str)] = &[
    (
        hint(&[Key::Up, Key::Down], "↑↓", "move"),
        "Move the cursor one row.",
    ),
    (
        hint(&[Key::Char(' ')], "space", "measure"),
        "Measure the directory and show what is in it.",
    ),
    (hint(&[Key::Right], "→", "go in"), "Go into the directory."),
    (
        hint(&[Key::Left], "←", "go out"),
        "Go out to the directory above.",
    ),
    (
        hint(&[Key::Tab], "tab", "other pane"),
        "Move between Navigation and View.",
    ),
    (
        hint(&[Key::Char('b')], "b", "biggest files"),
        "Switch to the biggest files below, and back.",
    ),
    (
        hint(&[Key::Char('t')], "t", "trash"),
        "Move the entry to the Trash, after a question.",
    ),
    (
        hint(&[Key::Char('e')], "e", "erase"),
        "Erase it for good, after you type its name.",
    ),
    (
        hint(&[Key::Char('a')], "a", "administrator"),
        "Measure again with administrator rights.",
    ),
    (
        hint(&[Key::Char('h')], "h", "help"),
        "Open this help, and close it.",
    ),
    (hint(&[Key::Char('q')], "q", "quit"), "Quit."),
];
const HELP_KEYS: &[Hint] = &[
    hint(&[Key::Char('h'), Key::Escape], "h esc", "close help"),
    hint(&[Key::Char('q')], "q", "quit"),
];
const TRASH_KEYS: &[Hint] = &[
    hint(&[Key::Char('y')], "y", "move to the Trash"),
    hint(&[Key::Escape], "esc", "keep it"),
];
const ERASE_KEYS: &[Hint] = &[
    hint(&[Key::Enter], "enter", "erase for good"),
    hint(&[Key::Escape], "esc", "keep it"),
];

const AGES: &[(Freshness, &str, &str)] = &[
    (
        Freshness::Fresh,
        "0-1m",
        "Green: measured up to 1 minute ago.",
    ),
    (
        Freshness::Recent,
        "1-10m",
        "Yellow: measured up to 10 minutes ago.",
    ),
    (
        Freshness::Old,
        "10m+",
        "Red: measured more than 10 minutes ago.",
    ),
];
const MARKS: &[(&str, &str)] = &[
    ("…", "The size is not finished."),
    ("+", "Some directories inside could not be read."),
    ("?", "The size has a date in the future."),
];

const VALUE: usize = 8;
const MARK: usize = 2;
const DOT: u16 = 1;
const VIEW_GUTTER: u16 = 3;
const NAVIGATION_GUTTER: usize = 2;
const NAVIGATION_STEP: usize = 2;
const READABLE_NAME: usize = 10;
const WITH_BARS: usize = 50;

/// Draws a frame, and says whether the window is large enough for it.
///
/// A question is drawn in full, or not at all.
pub fn draw(frame: &mut Frame, app: &App, now: SystemTime) -> bool {
    let area = frame.area();
    let buffer = frame.buffer_mut();
    let width = area.width.max(SMALLEST.0);
    let (mut hints, question) = match &app.removal {
        Removal::Asking(asked) => {
            let hints = match asked.answer {
                Answer::Yes => TRASH_KEYS,
                Answer::Name(_) => ERASE_KEYS,
            };
            (hints.to_vec(), Some(question(app, asked, width, now)))
        }
        Removal::Idle | Removal::Running(..) => {
            (KEYS.iter().map(|(hint, _)| *hint).collect(), None)
        }
    };
    let has_legend = question.is_none();
    let reserved = help_bar(&hints, has_legend, width).len() as u16;
    let help = app.help_is_open.then(help);
    let help_height = help.as_ref().map_or(0, |lines| lines.len() as u16 + 2);
    let question_height = question.as_ref().map_or(0, Vec::len) as u16;
    let height = SMALLEST.1.max(question_height.max(help_height) + reserved);
    if area.width < width || area.height < height {
        let [purpose, way_out] = match (question, help) {
            (Some(_), _) => [" to show the question", " Esc keeps the entry."],
            (None, Some(_)) => [" to show the help", " Esc goes back."],
            (None, None) => ["", ""],
        };
        let text = format!(
            "The window is too small{purpose}. burl needs {width}x{height}, and this is {}x{}.{way_out}",
            area.width, area.height
        );
        let text = Paragraph::new(text).wrap(Wrap { trim: true });
        text.render(area, buffer);
        return false;
    }
    let mut notice = question.unwrap_or_else(|| notice(app, width, area.height - reserved));
    if notice.len() > usize::from(area.height - reserved - help_height) {
        notice.clear();
    }
    let [panes, notice_area, help_bar_area] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(notice.len() as u16),
        Constraint::Length(reserved),
    ])
    .areas(area);
    let [navigation, split_bar, _, view] = Layout::horizontal([
        Constraint::Percentage(45),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(panes);

    draw_navigation(buffer, navigation, app, now);
    for y in split_bar.rows() {
        buffer.set_string(y.x, y.y, "│", style::QUIET);
    }
    match &app.selected {
        Some(selected) => draw_view(buffer, view, app, selected, now),
        None => message(buffer, view, "Press Space to show what is in a directory."),
    }
    Clear.render(notice_area, buffer);
    Paragraph::new(notice).render(notice_area, buffer);
    if let Some(lines) = help {
        draw_help(buffer, panes, lines);
        hints = HELP_KEYS.to_vec();
    }
    hints.retain(|hint| hint.keys.iter().any(|key| app.works(*key, now)));
    let lines = help_bar(&hints, has_legend, width);
    let rows = help_bar_area.rows().rev();
    for (line, row) in lines.iter().rev().zip(rows) {
        buffer.set_line(row.x, row.y, line, row.width);
    }
    true
}

fn help() -> Vec<Line<'static>> {
    let row = |sign: Span<'static>, text: &'static str| {
        let gap = " ".repeat("space  ".len() - sign.width());
        Line::from(vec![sign, gap.into(), text.into()])
    };
    let mut lines = Vec::new();
    for (hint, text) in KEYS {
        lines.push(row(Span::styled(hint.sign, style::STRONG_ACCENT), text));
    }
    lines.push(Line::default());
    lines.extend(AGES.iter().map(|(age, _, text)| row(age.dot(), text)));
    lines.extend(MARKS.iter().map(|(mark, text)| row((*mark).into(), text)));
    lines
}

fn draw_help(buffer: &mut Buffer, area: Rect, lines: Vec<Line>) {
    let widest = lines.iter().map(Line::width).max().unwrap_or(0) as u16;
    let window = area.centered(
        Constraint::Length(widest + 4),
        Constraint::Length(lines.len() as u16 + 2),
    );
    Clear.render(window.outer(Margin::new(1, 0)), buffer);
    let block = Block::bordered()
        .border_style(style::ACCENT)
        .title(Span::styled(" Help ", style::STRONG_ACCENT))
        .padding(Padding::horizontal(1));
    Paragraph::new(lines).block(block).render(window, buffer);
}

fn notice(app: &App, width: u16, height: u16) -> Vec<Line<'static>> {
    let text = match (&app.removal, &app.message) {
        (_, Some(message)) => message.clone(),
        (Removal::Running(how, entry), None) => {
            let name = shown_name(entry.path.file_name().unwrap_or_default());
            match how {
                How::Trash => format!("Moving {name} to the Trash."),
                How::Erase => format!("Erasing {name}. If you quit, it stops part way."),
            }
        }
        (Removal::Idle | Removal::Asking(_), None) => app.note().unwrap_or_default().to_owned(),
    };
    let lines = wrap(&text, width - 2).into_iter().take(height.into());
    lines.map(|line| Line::from(format!(" {line}"))).collect()
}

fn question(app: &App, asked: &Question, width: u16, now: SystemTime) -> Vec<Line<'static>> {
    let width = usize::from(width);
    let (title, title_style) = match asked.answer {
        Answer::Yes => ("Move this to the Trash?", style::TRASH),
        Answer::Name(_) => (
            "Erase this for good? It does not go to the Trash.",
            style::ERASE,
        ),
    };
    let mut lines = vec![
        Line::styled("─".repeat(width), style::QUIET),
        Line::styled(format!(" {title}"), title_style),
    ];
    let path = cut(&shown_name(asked.entry.path.as_os_str()), width - 2);
    lines.extend(path.iter().map(|line| Line::from(format!(" {line}"))));
    let shown = app.shown(&asked.entry.path);
    let Label { value, mark, .. } = label(shown, now);
    let age = match shown {
        Shown::Ended(remembered) => age(remembered.at, now),
        _ => String::new(),
    };
    let mark = fill(mark, MARK);
    lines.push(Line::from(format!(" Size: {value}{mark}{age}")));

    if let Answer::Name(typed) = &asked.answer {
        let name = shown_name(asked.entry.path.file_name().unwrap_or_default());
        let [before, after] = [" Type ", ", then press Enter."];
        let name = shorten(&name, width - before.width() - after.width());
        lines.push(Line::from(vec![before.into(), name.bold(), after.into()]));

        let typed = shown_name(typed.as_ref());
        let mut used = 4;
        let end = typed.graphemes(true).rev().take_while(|grapheme| {
            used += grapheme.width();
            used <= width
        });
        let end: usize = end.map(str::len).sum();
        let end = typed[typed.len() - end..].to_owned();
        lines.push(Line::from(vec![" > ".into(), end.into(), " ".reversed()]));
    }
    lines
}

fn help_bar(hints: &[Hint], has_legend: bool, width: u16) -> Vec<Line<'static>> {
    let hints = hints.iter().map(|Hint { sign, does, .. }| {
        let sign = Span::styled(format!(" {sign}"), style::STRONG_ACCENT);
        vec![sign, format!(" {does} ").into()]
    });
    let legend = has_legend.then(|| {
        let mut legend = vec![" measured".into()];
        for (age, short, _) in AGES {
            legend.extend([" ".into(), age.dot(), format!(" {short} ").into()]);
        }
        legend.push("ago ".into());
        legend
    });
    let mut lines = vec![Line::default()];
    for part in hints.chain(legend) {
        let part_width: usize = part.iter().map(Span::width).sum();
        if lines[lines.len() - 1].width() + part_width > width.into() {
            lines.push(Line::default());
        }
        let last = lines.len() - 1;
        lines[last].spans.extend(part);
    }
    lines
}

fn header_caption_body(area: Rect) -> [Rect; 3] {
    Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(area)
}

fn highlight(buffer: &mut Buffer, row: Rect, has_keys: bool) {
    let before_dot = Rect {
        width: row.width - DOT,
        ..row
    };
    let style = if has_keys {
        style::CURSOR
    } else {
        style::CURSOR_WITHOUT_KEYS
    };
    buffer.set_style(before_dot, style);
}

fn draw_navigation(buffer: &mut Buffer, area: Rect, app: &App, now: SystemTime) {
    let lines = app.navigation.lines();
    let cursor = lines
        .iter()
        .position(|line| line.path == app.navigation.cursor);
    let cursor = cursor.unwrap_or(0);
    let selected = app.selected.as_ref().map(|s| &s.directory.path);
    let has_keys = !app.selected.as_ref().is_some_and(|s| s.has_keys);
    let rows_area = Rect {
        width: area.width - 1,
        ..area
    };
    let width = usize::from(rows_area.width);

    let room = width - NAVIGATION_GUTTER - usize::from(DOT);
    let indent = |depth: usize| depth.saturating_sub(1) * NAVIGATION_STEP;
    let hidden_indent = indent(lines[cursor].depth).saturating_sub(width / 3);

    let [root, _, below] = header_caption_body(rows_area);
    let from = 1 + scrolled(lines.len() - 1, cursor.saturating_sub(1), below.height);
    let indexes = iter::once(0).chain(from..lines.len());
    for (index, row) in indexes.zip(iter::once(root).chain(below.rows())) {
        let line = &lines[index];
        let indent = indent(line.depth)
            .saturating_sub(hidden_indent)
            .min(room - READABLE_NAME);
        let is_selected = selected == Some(&line.path);
        let gutter = match (index == cursor, is_selected) {
            (true, _) => "› ",
            (false, true) => "◆ ",
            (false, false) => "  ",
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
        let mut label = app.removing(&line.path).map_or(label, removing_label);

        let room = room - indent;
        let mut size = label.size(width / 2);
        let mut name_room = room.saturating_sub(size.width() + 1);
        if size.trim().is_empty() || name_room < name.width().min(READABLE_NAME) {
            label = Label::default();
            size.clear();
            name_room = room;
        }
        let name = fill(&shorten(&name, name_room), room - size.width());
        let name_style = if is_selected {
            style::STRONG_ACCENT
        } else {
            Style::new()
        };
        let line = Line::from(vec![
            Span::styled(gutter, name_style),
            " ".repeat(indent).into(),
            Span::styled(name, name_style),
            Span::styled(size, label.style()),
            label.dot(),
        ]);
        buffer.set_line(row.x, row.y, &line, row.width);
        if index == cursor {
            highlight(buffer, row, has_keys);
        }
    }
}

fn draw_view(buffer: &mut Buffer, area: Rect, app: &App, selected: &Selected, now: SystemTime) {
    let directory = &selected.directory;
    let [header, caption, body] = header_caption_body(area);

    let path = shown_name(directory.path.as_os_str());
    let total = label(directory.total, now);
    let total = app.removing(&directory.path).map_or(total, removing_label);
    let path = Span::styled(path, style::STRONG_ACCENT);
    let line = row_line(area.width, "   ", path, None, &total);
    buffer.set_line(header.x, header.y, &line, header.width);

    let mut notes = Vec::new();
    if selected.content == Content::Biggest {
        notes.push("Biggest files".to_owned());
    }
    if app.measuring_as_administrator() {
        notes.push("measuring as administrator".to_owned());
    } else if app.measuring_selected() {
        notes.push("measuring".to_owned());
    }
    match directory.total.size().map_or(0, |size| size.unread_dirs) {
        0 => {}
        1 => notes.push("1 directory unreadable".to_owned()),
        unread => notes.push(format!("{unread} directories unreadable")),
    }
    let caption = beside_gutter(caption);
    while notes.join(" · ").width() > caption.width.into() {
        notes.pop();
    }
    buffer.set_string(caption.x, caption.y, notes.join(" · "), style::QUIET);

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
        let gutter = if index == cursor { " › " } else { "   " };
        let share = bytes as f64 / largest.max(1) as f64;
        let line = row_line(row.width, gutter, name, Some(share), &label);
        buffer.set_line(row.x, row.y, &line, row.width);
        if index == cursor {
            highlight(buffer, row, selected.has_keys);
        }
    }
}

fn content(
    app: &App,
    selected: &Selected,
    index: usize,
    now: SystemTime,
) -> Option<(Span<'static>, u64, Label)> {
    let directory = &selected.directory;
    let (path, name, bytes, label) = match selected.content {
        Content::Inside => {
            let row = directory.rows.as_ref()?.get(index)?;
            let name = shown_name(&row.entry.name);
            let name = match row.entry.kind {
                Kind::File => name.into(),
                _ => Span::styled(name + "/", style::DIRECTORY),
            };
            let label = kind_label(&row.entry.kind).unwrap_or_else(|| label(row.shown, now));
            let path = directory.path.join(&row.entry.name);
            (path, name, row.shown.bytes(), label)
        }
        Content::Biggest => {
            let BigRow { file, shown } = directory.biggest.get(index)?;
            let below = file.path.strip_prefix(&directory.path);
            let name = shown_name(below.unwrap_or(&file.path).as_os_str());
            let label = label(*shown, now);
            (file.path.clone(), name.into(), file.bytes, label)
        }
    };
    let label = app.removing(&path).map_or(label, removing_label);
    Some((name, bytes, label))
}

fn instead_of_rows(app: &App, selected: &Selected) -> Option<&'static str> {
    let directory = &selected.directory;
    match (&directory.rows, selected.content) {
        _ if directory.total == Shown::NoAccess => Some("This directory cannot be read."),
        (None, _) => Some("Opening the directory."),
        _ if selected.len() > 0 => None,
        (_, Content::Inside) => Some("This directory is empty."),
        (_, Content::Biggest) if app.measuring_selected() => Some("Looking for files."),
        (_, Content::Biggest) => Some("There are no files below this directory."),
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
    let size = label.size(width / 2);
    let bar = match share {
        Some(share) if width >= WITH_BARS => {
            let room = (width / 6).min(20);
            let halves = (share * (room * 2) as f64).round() as usize;
            let bar = "━".repeat(halves / 2) + ["", "╸"][halves % 2];
            fill(&bar, (room + 1 + VALUE + MARK).saturating_sub(size.width()))
        }
        _ => String::new(),
    };
    let around_name = gutter.width() + 1 + bar.width() + size.width() + usize::from(DOT);
    let room = width - around_name;
    let name = Span::styled(fill(&shorten(&name.content, room), room), name.style);
    Line::from(vec![
        gutter.into(),
        name,
        " ".into(),
        Span::styled(bar, style::ACCENT),
        Span::styled(size, label.style()),
        label.dot(),
    ])
}

fn beside_gutter(area: Rect) -> Rect {
    Rect {
        x: area.x + VIEW_GUTTER,
        width: area.width - VIEW_GUTTER,
        ..area
    }
}

fn message(buffer: &mut Buffer, area: Rect, text: &str) {
    let [_, _, body] = header_caption_body(area);
    Paragraph::new(text)
        .wrap(Wrap { trim: true })
        .render(beside_gutter(body), buffer);
}

fn scrolled(len: usize, cursor: usize, height: u16) -> usize {
    let height = usize::from(height);
    cursor
        .saturating_sub(height / 2)
        .min(len.saturating_sub(height))
}

#[derive(Clone, Copy)]
enum Freshness {
    Fresh,
    Recent,
    Old,
    FromTheFuture,
}

impl Freshness {
    fn of(at: SystemTime, now: SystemTime) -> Freshness {
        match now.duration_since(at) {
            Ok(past) if past.as_secs() <= 60 => Freshness::Fresh,
            Ok(past) if past.as_secs() <= 10 * 60 => Freshness::Recent,
            Ok(_) => Freshness::Old,
            Err(ahead) if ahead.duration().as_secs() <= 60 => Freshness::Fresh,
            Err(_) => Freshness::FromTheFuture,
        }
    }

    fn dot(self) -> Span<'static> {
        match self {
            Freshness::Fresh => Span::styled("•", style::FRESH),
            Freshness::Recent => Span::styled("•", style::RECENT),
            Freshness::Old => Span::styled("•", style::OLD),
            Freshness::FromTheFuture => "?".into(),
        }
    }
}

#[derive(Default)]
struct Label {
    value: String,
    mark: &'static str,
    freshness: Option<Freshness>,
    dim: bool,
}

impl Label {
    fn bytes(bytes: u64) -> Label {
        Label {
            value: decimal(bytes),
            ..Label::default()
        }
    }

    fn size(&self, widest_value: usize) -> String {
        let value = shorten(&self.value, widest_value);
        format!("{value:>VALUE$}{}", fill(self.mark, MARK))
    }

    fn dot(&self) -> Span<'static> {
        self.freshness.map_or(" ".into(), Freshness::dot)
    }

    fn style(&self) -> Style {
        if self.dim { style::QUIET } else { Style::new() }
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
        Shown::Ended(remembered) => Label {
            mark: if remembered.size.unread_dirs > 0 {
                "+"
            } else {
                ""
            },
            freshness: Some(Freshness::of(remembered.at, now)),
            ..Label::bytes(remembered.size.bytes)
        },
        Shown::NoAccess => Label {
            value: "no access".to_owned(),
            ..Label::default()
        },
    }
}

fn age(at: SystemTime, now: SystemTime) -> String {
    let minutes = now.duration_since(at).unwrap_or_default().as_secs() / 60;
    let (hours, days) = (minutes / 60, minutes / 60 / 24);
    match Freshness::of(at, now) {
        Freshness::Fresh => String::new(),
        Freshness::FromTheFuture => "?".to_owned(),
        Freshness::Recent | Freshness::Old => match () {
            () if hours == 0 => format!("{minutes}m"),
            () if days == 0 => format!("{hours}h"),
            () if days < 365 => format!("{days}d"),
            () => format!("{}y", days / 365),
        },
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
