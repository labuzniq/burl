use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use burl::{
    app::{App, Effect, Input, Key, WalkId},
    memory::Memory,
    model::{BigFile, Entry, FileId, Kind, Measure, Remembered, Report, RowId, Size},
    view,
};
use ratatui::{Terminal, backend::TestBackend, buffer::Buffer, style::Modifier};

const SPACE: Key = Key::Char(' ');
const GB: u64 = 1_000_000_000;

struct Burl {
    app: App,
    now: SystemTime,
    walk: WalkId,
}

impl Burl {
    fn with_memory(memory: Memory) -> Burl {
        let now = start();
        let (app, effects) = App::new(memory, "/Users/ann".into(), now);
        assert_eq!(effects, [list("/")]);
        let walk = WalkId(0);
        let mut burl = Burl { app, now, walk };
        burl.listed("/", &["Library", "Users", "opt"]);
        burl
    }

    fn new() -> Burl {
        Burl::with_memory(Memory::default())
    }

    fn selected(path: &str, entries: Vec<(Entry, Option<Measure>)>) -> Burl {
        let mut burl = Burl::new();
        let names: Vec<&str> = path.split('/').filter(|name| !name.is_empty()).collect();
        let mut above = PathBuf::from("/");
        for name in names {
            while !burl.sidebar_cursor().ends_with(name) {
                burl.press(Key::Down);
            }
            above.push(name);
            if above != Path::new(path) {
                burl.press(Key::Right);
                burl.listed(above.to_str().unwrap(), &["ann", "ben"]);
            }
        }
        assert_eq!(burl.press(SPACE).last(), Some(&burl.start_of(path)));
        burl.report(Report::Listed(entries));
        burl
    }

    fn in_main(path: &str, entries: Vec<(Entry, Option<Measure>)>) -> Burl {
        let mut burl = Burl::selected(path, entries);
        burl.press(Key::Tab);
        burl
    }

    fn handle(&mut self, input: Input) -> Vec<Effect> {
        let effects = self.app.handle(input, self.now);
        for effect in &effects {
            if let Effect::StartWalk(id, _) = effect {
                self.walk = *id;
            }
        }
        effects
    }

    fn press(&mut self, key: Key) -> Vec<Effect> {
        self.handle(Input::Key(key))
    }

    fn wait(&mut self, milliseconds: u64) -> Vec<Effect> {
        self.now += Duration::from_millis(milliseconds);
        self.handle(Input::Tick)
    }

    fn listed(&mut self, path: &str, names: &[&str]) -> Vec<Effect> {
        let entries = names.iter().map(|name| entry(name, Kind::Dir)).collect();
        self.handle(Input::Directories(path.into(), Ok(entries)))
    }

    fn report(&mut self, report: Report) -> Vec<Effect> {
        self.handle(Input::Walk(self.walk, report))
    }

    fn start_of(&self, path: &str) -> Effect {
        Effect::StartWalk(self.walk, path.into())
    }

    fn buffer(&self, width: u16, height: u16) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| view::draw(frame, &self.app, self.now))
            .unwrap();
        terminal.backend().buffer().clone()
    }

    fn screen(&self) -> Vec<String> {
        lines(&self.buffer(100, 20))
    }

    fn sidebar(&self) -> Vec<String> {
        let lines = self.screen().into_iter().take(18);
        let lines = lines.map(|line| line.split('│').next().unwrap().trim_end().to_owned());
        lines.filter(|line| !line.is_empty()).collect()
    }

    fn tree(&self) -> Vec<String> {
        let without_size = |line: String| {
            let name = line.trim_start_matches([' ', '›', '•']);
            let end = name.find("  ").unwrap_or(name.len());
            line[..line.len() - name.len() + end].to_owned()
        };
        self.sidebar().into_iter().map(without_size).collect()
    }

    fn main(&self) -> Vec<String> {
        let lines = self.screen().into_iter().take(18);
        let lines = lines.map(|line| line.split('│').nth(1).unwrap().trim_end().to_owned());
        lines.collect()
    }

    fn rows(&self) -> Vec<String> {
        let rows = self.main().into_iter().skip(2);
        let words = |row: String| {
            let row = row.replace(['━', '╸'], " ");
            row.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        rows.map(words).filter(|row| !row.is_empty()).collect()
    }

    fn sidebar_cursor(&self) -> String {
        let cursor = self
            .sidebar()
            .into_iter()
            .find(|line| line.starts_with('›'));
        let cursor = cursor.unwrap();
        cursor[3..].trim().split("  ").next().unwrap().to_owned()
    }

    fn main_cursor(&self) -> String {
        let row = self.rows().into_iter().find(|row| row.starts_with('›'));
        row.unwrap()[3..].split(' ').next().unwrap().to_owned()
    }

    fn footer(&self) -> String {
        self.screen()[19].trim().to_owned()
    }

    fn has(&self, text: &str) -> bool {
        self.screen().join("\n").contains(text)
    }

    fn is_dim(&self, text: &str) -> bool {
        let buffer = self.buffer(100, 20);
        for (y, line) in lines(&buffer).iter().enumerate() {
            let main = line.chars().position(|c| c == '│').unwrap_or(0);
            let chars: Vec<char> = line.chars().collect();
            let text: Vec<char> = text.chars().collect();
            let found = chars[main..].windows(text.len()).position(|w| w == text);
            if let Some(x) = found {
                let cell = &buffer[((main + x) as u16, y as u16)];
                return cell.modifier.contains(Modifier::DIM);
            }
        }
        panic!("{text} is not on the screen");
    }
}

fn lines(buffer: &Buffer) -> Vec<String> {
    let width = buffer.area.width as usize;
    let rows = buffer.content.chunks(width);
    rows.map(|row| row.iter().map(|cell| cell.symbol()).collect())
        .collect()
}

fn start() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_000_000_000)
}

fn list(path: &str) -> Effect {
    Effect::ListDirectories(path.into())
}

fn entry(name: &str, kind: Kind) -> Entry {
    let id = FileId {
        volume: 1,
        inode: 1,
        created: 1,
    };
    let name = name.into();
    Entry { name, id, kind }
}

fn size(bytes: u64) -> Size {
    Size {
        bytes,
        unread_dirs: 0,
    }
}

fn dir(name: &str) -> (Entry, Option<Measure>) {
    (entry(name, Kind::Dir), None)
}

fn file(name: &str, bytes: u64) -> (Entry, Option<Measure>) {
    let measure = Measure::Final(size(bytes));
    (entry(name, Kind::File), Some(measure))
}

fn counting(bytes: u64) -> Measure {
    Measure::Counting(size(bytes))
}

fn done(bytes: u64) -> Measure {
    Measure::Final(size(bytes))
}

fn progress(rows: &[(u32, Measure)], total: Measure) -> Report {
    Report::Progress {
        rows: rows.iter().map(|(id, size)| (RowId(*id), *size)).collect(),
        total,
        biggest: None,
        finished_below: vec![],
        other_disks: vec![],
    }
}

fn biggest(files: &[(&str, u64)], total: Measure) -> Report {
    let file = |(path, bytes): &(&str, u64)| BigFile {
        path: path.into(),
        id: entry("", Kind::File).id,
        bytes: *bytes,
    };
    Report::Progress {
        rows: vec![],
        total,
        biggest: Some(files.iter().map(file).collect()),
        finished_below: vec![],
        other_disks: vec![],
    }
}

fn remember(entries: &[(&str, u64, Duration)]) -> Memory {
    let mut memory = Memory::default();
    for (path, bytes, age) in entries {
        let at = start() - *age;
        let size = size(*bytes);
        memory.record(path.into(), Remembered { size, at });
    }
    memory
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[test]
fn it_starts_on_the_root_with_nothing_selected() {
    let burl = Burl::new();
    assert_eq!(burl.sidebar(), ["›/", " Library", " Users", " opt"]);
    assert!(burl.has("Press Space to show what is in a directory."));
    assert_eq!(burl.footer(), "↑↓ move  space measure  → go in  q quit");
}

#[test]
fn keys_of_the_main_window_do_nothing_while_nothing_is_selected() {
    let mut burl = Burl::new();
    let before = burl.screen();
    for key in [Key::Tab, Key::Char('b'), Key::Left, Key::Up, Key::Char('x')] {
        assert_eq!(burl.press(key), []);
    }
    assert_eq!(burl.screen(), before);
}

#[test]
fn up_and_down_move_the_sidebar_cursor_and_stop_at_the_ends() {
    let mut burl = Burl::new();
    burl.press(Key::Down);
    assert_eq!(burl.sidebar_cursor(), "Library");
    for _ in 0..5 {
        burl.press(Key::Down);
    }
    assert_eq!(burl.sidebar_cursor(), "opt");
    burl.press(Key::Up);
    assert_eq!(burl.sidebar_cursor(), "Users");
}

#[test]
fn right_and_left_go_in_and_out_in_the_sidebar() {
    let mut burl = Burl::new();
    burl.press(Key::Down);
    burl.press(Key::Down);
    assert_eq!(burl.press(Key::Right), [list("/Users")]);
    burl.listed("/Users", &["ann", "ben"]);
    let inside = [" /", " Library", " Users", "›  ann", "   ben", " opt"];
    assert_eq!(burl.sidebar(), inside);

    assert_eq!(burl.press(Key::Left), []);
    assert_eq!(burl.sidebar(), [" /", " Library", "›Users", " opt"]);
    burl.press(Key::Left);
    assert_eq!(burl.sidebar(), ["›/", " Library", " Users", " opt"]);
    assert_eq!(burl.press(Key::Left), []);
    burl.press(Key::Right);
    assert_eq!(burl.sidebar_cursor(), "Library");
}

#[test]
fn going_in_where_there_are_no_directories_keeps_the_cursor() {
    let mut burl = Burl::new();
    burl.press(Key::Down);
    burl.press(Key::Right);
    burl.listed("/Library", &[]);
    assert_eq!(burl.sidebar_cursor(), "Library");
    assert!(!burl.footer().contains("go in"));
}

#[test]
fn a_directory_that_cannot_be_listed_says_so_in_the_sidebar() {
    let mut burl = Burl::new();
    burl.press(Key::Down);
    burl.press(Key::Right);
    let denied = Err(io::ErrorKind::PermissionDenied.into());
    burl.handle(Input::Directories("/Library".into(), denied));
    assert_eq!(burl.tree()[1], "›Library");
    assert!(burl.sidebar()[1].ends_with("no access"));
}

#[test]
fn a_slow_listing_does_not_block_the_keys_or_pull_the_cursor_back() {
    let mut burl = Burl::new();
    burl.press(Key::Down);
    assert_eq!(burl.press(Key::Right), [list("/Library")]);
    burl.press(Key::Down);
    assert_eq!(burl.sidebar_cursor(), "Users");
    burl.press(SPACE);
    burl.listed("/Library", &["Fonts"]);
    assert_eq!(burl.sidebar_cursor(), "Users");
    assert!(burl.has("Fonts"));
}

#[test]
fn a_listing_of_a_directory_that_was_left_is_dropped() {
    let mut burl = Burl::new();
    burl.press(Key::Down);
    burl.press(Key::Right);
    burl.press(Key::Left);
    burl.listed("/Library", &["Fonts"]);
    assert!(!burl.has("Fonts"));
}

#[test]
fn space_selects_the_directory_and_measures_it() {
    let mut burl = Burl::new();
    burl.press(Key::Down);
    let effects = burl.press(SPACE);
    assert_eq!(effects, [burl.start_of("/Library")]);
    assert!(burl.has("Opening the directory."));

    burl.report(Report::Listed(vec![dir("Fonts"), file("a.txt", 4_100)]));
    assert_eq!(burl.rows(), ["›a.txt 4.1 KB", "Fonts/ …"]);
    burl.report(progress(&[(0, counting(2 * GB))], counting(2 * GB)));
    assert_eq!(burl.rows(), ["›Fonts/ 2.0 GB…", "a.txt 4.1 KB"]);
}

#[test]
fn space_on_the_selected_directory_measures_it_again_once_the_walk_has_ended() {
    let mut burl = Burl::selected("/Library", vec![dir("Fonts"), dir("Audio")]);
    assert_eq!(burl.press(SPACE), []);
    assert!(!burl.footer().contains("measure"));

    let rows = [(0, done(GB)), (1, done(2 * GB))];
    let effects = burl.report(progress(&rows, done(3 * GB)));
    assert_eq!(effects, [Effect::SaveMemory]);
    assert!(burl.footer().contains("measure"));

    let effects = burl.press(SPACE);
    assert_eq!(effects, [burl.start_of("/Library")]);
    let before = ["›Audio/ 2.0 GB", "Fonts/ 1.0 GB"];
    assert_eq!(burl.rows(), before);
    burl.report(Report::Listed(vec![dir("Audio"), dir("Fonts")]));
    assert_eq!(burl.rows(), before);
    burl.report(progress(&[(0, done(GB / 2))], counting(GB)));
    assert_eq!(burl.rows(), ["›Fonts/ 1.0 GB", "Audio/ 500.0 MB"]);
}

#[test]
fn selecting_another_directory_stops_the_walk_of_the_one_before() {
    let mut burl = Burl::selected("/Library", vec![]);
    burl.press(Key::Down);
    let effects = burl.press(SPACE);
    assert_eq!(effects, [Effect::StopWalk, burl.start_of("/Users")]);
}

#[test]
fn tab_moves_the_keys_to_the_other_pane_and_back() {
    let mut burl = Burl::selected("/Library", vec![file("a", 2000), file("b", 1000)]);
    burl.press(Key::Tab);
    burl.press(Key::Down);
    assert_eq!(burl.main_cursor(), "b");
    assert_eq!(burl.sidebar_cursor(), "Library");
    burl.press(Key::Tab);
    burl.press(Key::Down);
    assert_eq!(burl.main_cursor(), "b");
    assert_eq!(burl.sidebar_cursor(), "Users");
}

#[test]
fn up_and_down_stop_at_the_ends_of_the_main_window() {
    let mut burl = Burl::in_main("/Library", vec![file("a", 2000), file("b", 1000)]);
    burl.press(Key::Up);
    assert_eq!(burl.main_cursor(), "a");
    burl.press(Key::Down);
    burl.press(Key::Down);
    assert_eq!(burl.main_cursor(), "b");
    burl.press(Key::Up);
    assert_eq!(burl.main_cursor(), "a");
}

#[test]
fn going_in_from_the_main_window_moves_the_sidebar() {
    for key in [Key::Right, SPACE] {
        let mut burl = Burl::in_main("/Users", vec![dir("ann"), dir("ben")]);
        burl.press(Key::Down);
        let effects = burl.press(key);
        let start = burl.start_of("/Users/ben");
        assert_eq!(effects, [list("/Users"), Effect::StopWalk, start]);
        assert_eq!(burl.main()[0].trim_end_matches([' ', '…']), " /Users/ben");
        assert_eq!(burl.sidebar_cursor(), "ben");

        burl.listed("/Users", &["ann", "ben", "cat"]);
        assert_eq!(burl.sidebar_cursor(), "ben");
        assert_eq!(burl.tree()[3..6], ["   ann", "›  ben", "   cat"]);
        burl.report(Report::Listed(vec![file("x", 1), file("y", 2)]));
        assert_eq!(burl.main_cursor(), "y");
    }
}

#[test]
fn a_second_way_to_a_directory_leads_to_that_directory_from_the_main_window() {
    for key in [Key::Right, SPACE] {
        let twin = (entry("twin", Kind::SameAs("/Users/ann".into())), None);
        let mut burl = Burl::in_main("/Library", vec![twin]);
        let effects = burl.press(key);
        let start = burl.start_of("/Users/ann");
        assert_eq!(effects, [list("/Users"), Effect::StopWalk, start]);
        assert!(burl.main()[0].starts_with(" /Users/ann "));
        burl.listed("/Users", &["ann", "ben"]);
        assert_eq!(burl.tree()[2..5], [" Users", "›  ann", "   ben"]);
    }
}

#[test]
fn a_second_way_to_a_directory_leads_to_that_directory_from_the_sidebar() {
    let on_twin = || {
        let mut burl = Burl::new();
        let twin = entry("twin", Kind::SameAs("/Users/ann".into()));
        burl.press(Key::Down);
        burl.press(Key::Right);
        burl.handle(Input::Directories("/Library".into(), Ok(vec![twin])));
        let effects = burl.wait(150);
        assert_eq!(effects, [burl.start_of("/Users/ann")]);
        assert_eq!(burl.tree()[2], "›  twin");
        burl
    };

    let mut burl = on_twin();
    assert_eq!(burl.press(SPACE), [list("/Users")]);
    burl.listed("/Users", &["ann", "ben"]);
    assert_eq!(burl.sidebar_cursor(), "ann");
    assert!(burl.main()[0].starts_with(" /Users/ann "));

    let mut burl = on_twin();
    let effects = burl.press(Key::Right);
    assert_eq!(effects, [list("/Users"), list("/Users/ann")]);
    burl.listed("/Users", &["ann", "ben"]);
    burl.listed("/Users/ann", &["code"]);
    assert_eq!(burl.tree()[3..6], [" Users", "   ann", "›    code"]);
}

#[test]
fn going_out_of_the_main_window_lands_on_the_directory_that_was_left() {
    let mut burl = Burl::in_main("/Users/ann", vec![]);
    let effects = burl.press(Key::Left);
    assert_eq!(effects, [Effect::StopWalk, burl.start_of("/Users")]);
    burl.report(Report::Listed(vec![
        file("big", GB),
        dir("ann"),
        dir("ben"),
    ]));
    assert_eq!(burl.main_cursor(), "ann/");
    assert_eq!(burl.tree(), [" /", " Library", "›Users", " opt"]);

    burl.press(Key::Left);
    burl.report(Report::Listed(vec![dir("Library"), dir("Users")]));
    assert_eq!(burl.main_cursor(), "Users/");
    assert_eq!(burl.press(Key::Left), []);
    assert!(!burl.footer().contains("go out"));
}

#[test]
fn space_and_right_do_nothing_on_a_file() {
    let mut burl = Burl::in_main("/Users", vec![file("a", 1000)]);
    assert_eq!(burl.press(SPACE), []);
    assert_eq!(burl.press(Key::Right), []);
    assert_eq!(
        burl.footer(),
        "← go out  tab other pane  b biggest files  q quit"
    );
}

#[test]
fn b_switches_to_the_biggest_files_and_back_in_both_panes() {
    let mut burl = Burl::selected("/Users", vec![dir("ann")]);
    burl.press(Key::Char('b'));
    assert!(burl.has("Biggest files"));
    assert!(burl.has("Looking for files."));
    let files = [("/Users/ann/a.mov", 3 * GB), ("/Users/ann/b.mov", GB)];
    burl.report(biggest(&files, counting(4 * GB)));
    assert_eq!(burl.rows(), ["›ann/a.mov 3.0 GB", "ann/b.mov 1.0 GB"]);

    burl.press(Key::Tab);
    burl.press(Key::Down);
    let files = [files[0], ("/Users/new.mov", 2 * GB), files[1]];
    burl.report(biggest(&files, counting(6 * GB)));
    assert_eq!(burl.main_cursor(), "ann/b.mov");
    assert_eq!(burl.press(Key::Right), []);
    burl.report(biggest(&files[..2], counting(6 * GB)));
    assert_eq!(burl.main_cursor(), "new.mov");

    burl.press(Key::Char('b'));
    assert_eq!(burl.rows(), ["›ann/ …"]);
}

#[test]
fn q_and_control_c_stop_the_walk_save_and_quit() {
    for key in [Key::Char('q'), Key::Interrupt] {
        let mut burl = Burl::new();
        assert_eq!(burl.press(key), [Effect::SaveMemory, Effect::Quit]);
        let mut burl = Burl::in_main("/Users", vec![]);
        let stop = [Effect::StopWalk, Effect::SaveMemory, Effect::Quit];
        assert_eq!(burl.press(key), stop);
    }
}

#[test]
fn a_walk_ahead_starts_after_a_rest_and_stops_when_the_cursor_moves_on() {
    let mut burl = Burl::new();
    burl.press(Key::Down);
    assert_eq!(burl.wait(149), []);
    let effects = burl.wait(1);
    assert_eq!(effects, [burl.start_of("/Library")]);
    assert_eq!(burl.wait(1000), []);
    assert_eq!(burl.press(Key::Down), [Effect::StopWalk]);
    let effects = burl.wait(150);
    assert_eq!(effects, [burl.start_of("/Users")]);

    burl.report(Report::Listed(vec![]));
    burl.report(progress(&[], done(2 * GB)));
    assert_eq!(burl.wait(1000), []);
    assert!(burl.sidebar()[2].ends_with("2.0 GB"));
}

#[test]
fn the_root_is_measured_ahead_when_the_person_does_nothing() {
    let mut burl = Burl::new();
    assert_eq!(
        burl.app.rest_left(burl.now),
        Some(Duration::from_millis(150))
    );
    let effects = burl.wait(150);
    assert_eq!(effects, [burl.start_of("/")]);
    assert_eq!(burl.app.rest_left(burl.now), None);
}

#[test]
fn space_keeps_the_walk_that_already_runs_ahead() {
    let mut burl = Burl::new();
    burl.press(Key::Down);
    burl.wait(150);
    burl.report(Report::Listed(vec![dir("Fonts")]));
    burl.report(progress(&[(0, counting(GB))], counting(GB)));
    assert!(burl.has("Press Space"));
    assert_eq!(burl.press(SPACE), []);
    assert_eq!(burl.rows(), ["›Fonts/ 1.0 GB…"]);
    burl.report(progress(&[(0, done(2 * GB))], done(2 * GB)));
    assert_eq!(burl.rows(), ["›Fonts/ 2.0 GB"]);
}

#[test]
fn a_walk_ahead_waits_until_the_selected_one_has_ended() {
    let mut burl = Burl::selected("/Library", vec![]);
    burl.press(Key::Down);
    assert_eq!(burl.wait(10_000), []);
    let effects = burl.report(progress(&[], done(GB)));
    assert_eq!(effects, [Effect::SaveMemory, burl.start_of("/Users")]);
}

#[test]
fn the_selected_directory_is_not_measured_ahead() {
    let mut burl = Burl::selected("/Library", vec![]);
    burl.press(Key::Down);
    burl.press(Key::Up);
    burl.report(progress(&[], done(GB)));
    assert_eq!(burl.wait(10_000), []);
}

#[test]
fn reports_of_a_stopped_walk_are_ignored() {
    let mut burl = Burl::selected("/Library", vec![dir("Fonts")]);
    let stopped = burl.walk;
    burl.press(Key::Down);
    burl.press(SPACE);
    burl.report(Report::Listed(vec![dir("ann")]));
    burl.handle(Input::Walk(
        stopped,
        progress(&[(0, done(9 * GB))], done(9 * GB)),
    ));
    burl.handle(Input::Walk(stopped, Report::Listed(vec![dir("Fonts")])));
    assert_eq!(burl.rows(), ["›ann/ …"]);
    assert!(!burl.has("9.0 GB"));
}

#[test]
fn reports_of_a_stopped_walk_ahead_are_ignored() {
    let mut burl = Burl::new();
    burl.press(Key::Down);
    burl.wait(150);
    let stopped = burl.walk;
    burl.press(Key::Down);
    burl.wait(150);
    burl.handle(Input::Walk(stopped, progress(&[], done(9 * GB))));
    assert!(!burl.has("9.0 GB"));
    burl.report(progress(&[], done(GB)));
    assert!(burl.sidebar()[2].ends_with("1.0 GB"));
}

#[test]
fn the_cursor_stays_on_the_first_row_until_the_person_moves_it() {
    let mut burl = Burl::in_main("/Users", vec![dir("ann"), dir("ben"), dir("cat")]);
    burl.report(progress(&[(1, counting(GB))], counting(GB)));
    assert_eq!(burl.main_cursor(), "ben/");
    burl.report(progress(&[(2, counting(2 * GB))], counting(3 * GB)));
    assert_eq!(burl.main_cursor(), "cat/");

    burl.press(Key::Down);
    assert_eq!(burl.main_cursor(), "ben/");
    burl.report(progress(&[(0, counting(5 * GB))], counting(8 * GB)));
    assert_eq!(burl.rows()[2], "›ben/ 1.0 GB…");
    burl.report(progress(&[(1, counting(9 * GB))], counting(16 * GB)));
    assert_eq!(burl.rows()[0], "›ben/ 9.0 GB…");
}

#[test]
fn a_remembered_size_stays_until_the_walk_has_a_final_one() {
    let memory = [
        ("/Library", 6 * GB, 3 * DAY),
        ("/Library/Fonts", 5 * GB, 3 * DAY),
    ];
    let mut burl = Burl::with_memory(remember(&memory));
    assert!(burl.sidebar()[1].ends_with("6.0 GB  3d"));
    burl.press(Key::Down);
    burl.press(SPACE);
    assert!(burl.main()[0].ends_with("6.0 GB  3d"));
    burl.report(Report::Listed(vec![dir("Audio"), dir("Fonts")]));
    assert_eq!(burl.rows(), ["›Fonts/ 5.0 GB 3d", "Audio/ …"]);
    let rows = [(0, counting(GB)), (1, counting(GB))];
    burl.report(progress(&rows, counting(2 * GB)));
    assert_eq!(burl.rows(), ["›Fonts/ 5.0 GB 3d", "Audio/ 1.0 GB…"]);
    assert!(burl.main()[0].ends_with("6.0 GB  3d"));

    burl.report(progress(&[(1, done(4 * GB))], counting(5 * GB)));
    assert_eq!(burl.rows()[0], "›Fonts/ 4.0 GB");
    burl.report(progress(&[(0, done(GB))], done(5 * GB)));
    assert!(burl.main()[0].ends_with("5.0 GB"));
    assert!(burl.sidebar()[1].ends_with("5.0 GB"));
}

#[test]
fn directories_deep_below_a_walk_are_remembered() {
    let mut burl = Burl::selected("/Users", vec![dir("ann")]);
    burl.report(Report::Progress {
        rows: vec![],
        total: counting(GB),
        biggest: None,
        finished_below: vec![("/Users/ann/code".into(), size(GB))],
        other_disks: vec![],
    });
    burl.press(Key::Tab);
    burl.press(Key::Right);
    burl.report(Report::Listed(vec![dir("code"), dir("new")]));
    assert_eq!(burl.rows(), ["›code/ 1.0 GB", "new/ …"]);
}

#[test]
fn a_walk_keeps_the_remembered_sizes_of_other_disks() {
    let memory = [
        ("/Volumes/Stick", 6 * GB, DAY),
        ("/Volumes/Stick/films", 5 * GB, DAY),
        ("/Volumes/Gone", 4 * GB, DAY),
    ];
    let mut burl = Burl::with_memory(remember(&memory));
    burl.press(SPACE);
    burl.report(Report::Listed(vec![dir("Volumes")]));
    let mut found = progress(&[], counting(0));
    if let Report::Progress { other_disks, .. } = &mut found {
        other_disks.push("/Volumes/Stick".into());
    }
    burl.report(found);
    burl.report(progress(&[(0, done(0))], done(0)));
    burl.press(Key::Tab);
    burl.press(Key::Right);
    burl.report(Report::Listed(vec![
        (entry("Stick", Kind::OtherDisk), None),
        dir("Gone"),
    ]));
    assert_eq!(burl.rows(), ["›Gone/ …", "Stick/ other disk"]);
    burl.press(Key::Down);
    burl.press(Key::Right);
    assert!(burl.main()[0].ends_with("6.0 GB  1d"));
    burl.report(Report::Listed(vec![dir("films")]));
    assert_eq!(burl.rows(), ["›films/ 5.0 GB 1d"]);
}

#[test]
fn every_mark_is_told_by_its_text() {
    let mut memory = Memory::default();
    let incomplete = Size {
        bytes: 2 * GB,
        unread_dirs: 3,
    };
    let ages = [
        ("minute", 60),
        ("minutes", 61 * 59),
        ("hours", 23 * 60 * 60),
        ("years", 800 * 24 * 60 * 60),
    ];
    for (name, seconds) in ages {
        let at = start() - Duration::from_secs(seconds);
        let path = Path::new("/Library").join(name);
        let size = incomplete;
        memory.record(path, Remembered { size, at });
    }
    let mut burl = Burl::with_memory(memory);
    burl.press(Key::Down);
    burl.press(SPACE);
    burl.report(Report::Listed(vec![
        dir("final"),
        dir("unfinished"),
        dir("incomplete"),
        dir("partial"),
        (entry("locked", Kind::Dir), Some(Measure::NoAccess)),
        (entry("stick", Kind::OtherDisk), None),
        (entry("twin", Kind::SameAs("/Users".into())), None),
        dir("minute"),
        dir("minutes"),
        dir("hours"),
        dir("years"),
    ]));
    let rows = [
        (0, done(41_200_000_000)),
        (1, counting(12_300_000_000)),
        (2, Measure::Final(incomplete)),
        (3, Measure::Counting(incomplete)),
    ];
    burl.report(progress(&rows, Measure::Counting(incomplete)));
    let mut shown = burl.rows();
    shown.sort();
    let mut expected = [
        "›final/ 41.2 GB",
        "unfinished/ 12.3 GB…",
        "incomplete/ 2.0 GB+",
        "partial/ 2.0 GB+…",
        "locked/ no access",
        "stick/ other disk",
        "twin/ same as /Users",
        "minute/ 2.0 GB+",
        "minutes/ 2.0 GB+ 59m",
        "hours/ 2.0 GB+ 23h",
        "years/ 2.0 GB+ 2y",
    ];
    expected.sort();
    assert_eq!(shown, expected);
    assert!(burl.has("3 directories unreadable"));
    assert!(!burl.is_dim("41.2 GB"));
    assert!(burl.is_dim("12.3 GB…"));
    assert!(burl.is_dim("2.0 GB+ 59m"));
}

#[test]
fn sizes_line_up_on_the_right() {
    let mut burl = Burl::selected("/Users", vec![dir("ann"), dir("ben"), file("夏の海", 5)]);
    burl.report(progress(
        &[(0, counting(GB)), (1, done(999 * GB))],
        counting(GB),
    ));
    let buffer = burl.buffer(100, 20);
    let ends: Vec<_> = (2..5)
        .map(|y| (0..100).rfind(|x| buffer[(*x, y)].symbol() == "B"))
        .collect();
    assert_eq!(ends[0], ends[1]);
    assert_eq!(ends[1], ends[2]);
}

#[test]
fn a_size_that_has_been_on_the_screen_for_more_than_a_minute_shows_its_age() {
    let mut burl = Burl::selected("/Users", vec![dir("ann")]);
    burl.report(progress(&[(0, done(GB))], done(GB)));
    burl.wait(60_000);
    assert_eq!(burl.rows(), ["›ann/ 1.0 GB"]);
    burl.wait(60_000);
    assert_eq!(burl.rows(), ["›ann/ 1.0 GB 2m"]);
}

#[test]
fn a_size_from_the_future_does_not_look_final() {
    let mut memory = Memory::default();
    for (path, ahead) in [
        ("/Library", 60),
        ("/Users", 61),
        ("/opt", 400 * 24 * 60 * 60),
    ] {
        let at = start() + Duration::from_secs(ahead);
        memory.record(path.into(), Remembered { size: size(GB), at });
    }
    let mut burl = Burl::with_memory(memory);
    let sidebar = burl.sidebar();
    assert!(sidebar[1].ends_with(" 1.0 GB"), "{sidebar:?}");
    assert!(sidebar[2].ends_with(" 1.0 GB  ?"), "{sidebar:?}");
    assert!(sidebar[3].ends_with(" 1.0 GB  ?"), "{sidebar:?}");
    for _ in 0..3 {
        burl.press(Key::Down);
    }
    burl.press(SPACE);
    assert!(burl.main()[0].ends_with("1.0 GB  ?"));
    assert!(burl.is_dim("1.0 GB  ?"));
}

#[test]
fn a_big_file_shows_its_age_since_it_was_found() {
    let mut burl = Burl::in_main("/Users", vec![dir("ann")]);
    burl.press(Key::Char('b'));
    burl.report(biggest(&[("/Users/ann/film", GB)], counting(GB)));
    burl.wait(3 * 60_000);
    let found = [("/Users/ann/new", 2 * GB), ("/Users/ann/film", GB)];
    burl.report(biggest(&found, done(3 * GB)));
    assert_eq!(burl.rows(), ["›ann/new 2.0 GB", "ann/film 1.0 GB 3m"]);
    burl.wait(2 * 60_000);
    assert_eq!(burl.rows(), ["›ann/new 2.0 GB 2m", "ann/film 1.0 GB 5m"]);
    assert!(burl.is_dim("2.0 GB"));
}

#[test]
fn an_empty_directory_says_so() {
    let mut burl = Burl::in_main("/Users", vec![]);
    burl.report(progress(&[], done(0)));
    assert!(burl.has("This directory is empty."));
    for key in [Key::Up, Key::Down, Key::Right, SPACE] {
        assert_eq!(burl.press(key), []);
    }
    burl.press(Key::Char('b'));
    assert!(burl.has("There are no files below this directory."));
}

#[test]
fn a_directory_that_cannot_be_read_says_so() {
    let mut burl = Burl::new();
    burl.press(Key::Down);
    burl.press(SPACE);
    let effects = burl.report(progress(&[], Measure::NoAccess));
    assert_eq!(effects, [Effect::SaveMemory]);
    assert!(burl.main()[0].trim_end().ends_with("no access"));
    assert!(burl.has("This directory cannot be read."));

    burl.press(Key::Down);
    burl.wait(150);
    burl.report(progress(&[], Measure::NoAccess));
    assert!(burl.sidebar()[2].ends_with("no access"));
}

#[test]
fn a_directory_that_turns_out_unreadable_loses_its_remembered_size() {
    let memory = [
        ("/Library", 3 * GB, DAY),
        ("/Library/Fonts", 2 * GB, DAY),
        ("/Users", 5 * GB, DAY),
        ("/Users/ann", 4 * GB, DAY),
        ("/opt", 6 * GB, DAY),
    ];
    let mut burl = Burl::with_memory(remember(&memory));
    burl.press(Key::Down);
    burl.press(SPACE);
    burl.report(progress(&[], Measure::NoAccess));
    assert!(burl.sidebar()[1].ends_with("no access"));
    burl.press(SPACE);
    burl.report(Report::Listed(vec![dir("Fonts")]));
    burl.report(progress(&[], counting(0)));
    assert_eq!(burl.rows(), ["›Fonts/ …"]);

    burl.press(Key::Down);
    burl.press(Key::Right);
    let gone = Err(io::ErrorKind::NotFound.into());
    burl.handle(Input::Directories("/Users".into(), gone));
    assert!(burl.sidebar()[2].ends_with("no access"));

    burl.press(Key::Up);
    burl.press(Key::Up);
    burl.press(SPACE);
    burl.report(Report::Listed(vec![
        dir("Library"),
        dir("Users"),
        dir("opt"),
    ]));
    burl.report(progress(&[(2, Measure::NoAccess)], counting(0)));
    assert!(!burl.sidebar()[3].contains("6.0 GB"));
}

#[test]
fn control_characters_in_a_name_never_reach_the_terminal() {
    let mut burl = Burl::selected(
        "/Users",
        vec![file("a\u{1b}[31m\r\n\u{202e}b", 5), dir("c\u{9b}d")],
    );
    burl.report(biggest(&[("/Users/x\u{7}/y", 5)], counting(5)));
    burl.listed("/", &["Us\u{1b}ers", "Users"]);
    for _ in 0..2 {
        for cell in &burl.buffer(100, 20).content {
            let bad = |c: char| c.is_control() || c == '\u{202e}';
            assert!(!cell.symbol().contains(bad), "{:?}", cell.symbol());
        }
        burl.press(Key::Char('b'));
    }
    assert!(burl.has("a?[31m???b"));
}

#[test]
fn every_row_of_a_deep_sidebar_shows_a_readable_name() {
    let below: Vec<String> = (10..40).map(|i| format!("folder {i}!")).collect();
    let mut burl = Burl::new();
    burl.press(Key::Down);
    let mut path = PathBuf::from("/Library");
    for name in &below {
        burl.press(Key::Right);
        burl.listed(path.to_str().unwrap(), &[name]);
        path.push(name);
    }
    let mut names = vec!["/", "Library"];
    names.extend(below.iter().map(String::as_str));
    names.extend(["Users", "opt"]);
    for cursor in (1..names.len() - 2).rev() {
        for (width, height) in [(60, 15), (99, 30), (120, 35), (200, 50)] {
            let screen = lines(&burl.buffer(width, height));
            let sidebar = screen.iter().filter_map(|line| line.split_once('│'));
            let rows: Vec<&str> = sidebar.map(|(row, _)| row.trim_end()).collect();
            let name = |row: &&str| row.trim_start_matches(['›', ' ']).to_owned();
            let shown: Vec<String> = rows.iter().map(name).filter(|n| !n.is_empty()).collect();
            let place = rows.iter().position(|row| row.starts_with('›')).unwrap();
            let first = cursor - place;
            assert_eq!(shown, names[first..][..shown.len()], "{width}x{height}");

            let indent = |row: &str| row.chars().count() - name(&row).chars().count();
            if cursor + 1 < names.len() - 2 && place + 1 < shown.len() {
                assert!(indent(rows[place]) < indent(rows[place + 1]));
            }
        }
        burl.press(Key::Up);
    }
}

#[test]
fn long_names_are_shortened_in_the_middle() {
    let name = format!("begin {} end.mov", "夏".repeat(80));
    let burl = Burl::selected("/Users", vec![file(&name, GB)]);
    for (width, height) in [(60, 15), (61, 15), (100, 20), (101, 20), (300, 50)] {
        let row = &lines(&burl.buffer(width, height))[2];
        assert!(row.contains("begin "), "{row}");
        assert!(row.contains(" end.mov"), "{row}");
        assert!(row.contains("1.0 GB"), "{row}");
    }
}

#[test]
fn a_small_window_works_and_a_smaller_one_says_so() {
    let mut burl = Burl::in_main(
        "/Users/ann",
        (0..40).map(|i| file(&format!("f{i}"), 40 - i)).collect(),
    );
    for _ in 0..30 {
        burl.press(Key::Down);
    }
    let small = lines(&burl.buffer(60, 15)).join("\n");
    assert!(small.contains("›f30"));
    assert!(small.contains("q quit"));
    for (width, height) in [(59, 15), (60, 14), (20, 5), (1, 1)] {
        let text = lines(&burl.buffer(width, height)).join("");
        assert!(width < 20 || text.contains("window is too"), "{text}");
    }
}

#[test]
fn a_note_on_a_well_known_folder_follows_the_cursor_in_both_panes() {
    let note = "Packages that JavaScript code uses. In a project, installing its dependencies brings them back.";
    let mut burl = Burl::in_main("/Users/ann", vec![dir("node_modules"), dir("src")]);
    assert!(burl.has(note));
    burl.press(Key::Down);
    assert!(!burl.has("Packages"));
    burl.press(Key::Up);
    burl.press(Key::Tab);
    assert!(!burl.has("Packages"));
    burl.press(Key::Right);
    burl.listed("/Users/ann", &["node_modules"]);
    assert!(burl.has(note));

    let small = lines(&burl.buffer(60, 15)).join(" ");
    let words: Vec<&str> = small.split_whitespace().collect();
    assert!(words.join(" ").contains(note), "{small}");
}

#[test]
fn a_file_with_the_name_of_a_well_known_folder_has_no_note() {
    let mut burl = Burl::in_main("/Users/ann", vec![file("node_modules", 5)]);
    assert!(!burl.has("Packages"));
    burl.report(biggest(&[("/Users/ann/node_modules", 5)], counting(5)));
    burl.press(Key::Char('b'));
    assert!(!burl.has("Packages"));
}
