use std::{
    ffi::OsString,
    io, mem,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use crate::{
    directory::{BigRow, Directory, Rows, Shown},
    memory::Memory,
    model::{Entry, Kind, Located, Report},
    notes,
    sidebar::Sidebar,
};

const REST: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WalkId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Tab,
    Char(char),
    Interrupt,
}

#[derive(Debug)]
pub enum Input {
    Key(Key),
    Walk(WalkId, Report),
    Directories(PathBuf, io::Result<Vec<Entry>>),
    Tick,
}

/// Work for the runtime. At most one walk exists, so `StopWalk` needs no name.
#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    StartWalk(WalkId, PathBuf),
    StopWalk,
    ListDirectories(PathBuf),
    SaveMemory,
    Quit,
}

pub struct App {
    pub(crate) memory: Memory,
    pub(crate) sidebar: Sidebar,
    pub(crate) selected: Option<Selected>,
    home: PathBuf,
    walks: Walks,
    last_walk: WalkId,
}

enum Walks {
    Quiet,
    AheadResting {
        since: SystemTime,
    },
    AheadRunning(WalkId, Directory),
    SelectedRunning {
        id: WalkId,
        ahead_waiting_since: Option<SystemTime>,
    },
}

impl Walks {
    fn run(&self) -> bool {
        matches!(
            self,
            Walks::AheadRunning(..) | Walks::SelectedRunning { .. }
        )
    }

    fn ahead(since: Option<SystemTime>) -> Walks {
        since.map_or(Walks::Quiet, |since| Walks::AheadResting { since })
    }
}

pub(crate) struct Selected {
    pub directory: Directory,
    pub view: View,
    pub has_keys: bool,
    inside_cursor: Option<OsString>,
    biggest_cursor: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    Inside,
    Biggest,
}

enum Action {
    PointInSidebar(PathBuf),
    PointInMain(usize),
    Select(PathBuf),
    GoOutTo(PathBuf, OsString),
    OpenInSidebar,
    CloseInSidebar(PathBuf),
    SwitchPane,
    SwitchView,
    Quit,
}

impl App {
    pub fn new(memory: Memory, home: PathBuf, now: SystemTime) -> (App, Vec<Effect>) {
        let app = App {
            memory,
            sidebar: Sidebar::new(),
            selected: None,
            home,
            walks: Walks::AheadResting { since: now },
            last_walk: WalkId(0),
        };
        (app, vec![Effect::ListDirectories("/".into())])
    }

    pub fn handle(&mut self, input: Input, now: SystemTime) -> Vec<Effect> {
        let mut effects = Vec::new();
        match input {
            Input::Key(key) => {
                if let Some(action) = self.action(key) {
                    self.perform(action, now, &mut effects);
                }
            }
            Input::Walk(id, report) => self.report(id, report, now, &mut effects),
            Input::Directories(path, listed) => {
                if listed.is_err() {
                    self.memory.forget_tree(&path);
                }
                let cursor = self.sidebar.cursor.clone();
                self.sidebar.listed(path, listed);
                if self.sidebar.cursor != cursor {
                    self.sidebar_moved(now, &mut effects);
                }
            }
            Input::Tick => {}
        }
        self.measure_ahead(now, &mut effects);
        effects
    }

    /// How long until the cursor has rested and a tick starts the walk ahead.
    pub fn rest_left(&self, now: SystemTime) -> Option<Duration> {
        match self.walks {
            Walks::AheadResting { since } => {
                let rested = now.duration_since(since).unwrap_or(REST);
                Some(REST.saturating_sub(rested))
            }
            _ => None,
        }
    }

    pub fn works(&self, key: Key) -> bool {
        self.action(key).is_some()
    }

    pub(crate) fn measuring(&self) -> Option<&Directory> {
        match &self.walks {
            Walks::AheadRunning(_, directory) => Some(directory),
            Walks::SelectedRunning { .. } => self.selected.as_ref().map(|s| &s.directory),
            Walks::AheadResting { .. } | Walks::Quiet => None,
        }
    }

    pub(crate) fn measuring_selected(&self) -> bool {
        matches!(self.walks, Walks::SelectedRunning { .. })
    }

    pub(crate) fn note(&self) -> Option<&'static str> {
        let entry = self.under_cursor()?;
        match entry.kind {
            Kind::File => None,
            _ => notes::note(&entry.path, &self.home),
        }
    }

    fn under_cursor(&self) -> Option<Located> {
        match &self.selected {
            Some(selected) if selected.has_keys => selected.under_cursor(),
            _ => self.sidebar.under_cursor(),
        }
    }

    fn action(&self, key: Key) -> Option<Action> {
        match (key, &self.selected) {
            (Key::Char('q') | Key::Interrupt, _) => Some(Action::Quit),
            (Key::Tab, Some(_)) => Some(Action::SwitchPane),
            (Key::Char('b'), Some(_)) => Some(Action::SwitchView),
            (_, Some(selected)) if selected.has_keys => selected.action(key),
            (Key::Char(' '), selected) => {
                let path = &self.sidebar.cursor;
                let is_selected = selected.as_ref().is_some_and(|s| s.directory.path == *path);
                let runs = is_selected && self.measuring_selected();
                (!runs).then(|| Action::Select(self.sidebar.directory().to_owned()))
            }
            (Key::Up, _) => self.sidebar.beside(-1).map(Action::PointInSidebar),
            (Key::Down, _) => self.sidebar.beside(1).map(Action::PointInSidebar),
            (Key::Right, _) => self.sidebar.can_enter().then_some(Action::OpenInSidebar),
            (Key::Left, _) => {
                let parent = self.sidebar.cursor.parent()?;
                Some(Action::CloseInSidebar(parent.to_owned()))
            }
            _ => None,
        }
    }

    fn perform(&mut self, action: Action, now: SystemTime, effects: &mut Vec<Effect>) {
        match action {
            Action::PointInSidebar(path) => {
                self.sidebar.cursor = path;
                self.sidebar_moved(now, effects);
            }
            Action::OpenInSidebar => {
                let directory = self.sidebar.directory().to_owned();
                if directory != self.sidebar.cursor {
                    self.reveal(&directory, effects);
                }
                match self.sidebar.enter() {
                    Some(path) => effects.push(Effect::ListDirectories(path)),
                    None => self.sidebar_moved(now, effects),
                }
            }
            Action::CloseInSidebar(path) => {
                self.sidebar.leave_to(path);
                self.sidebar_moved(now, effects);
            }
            Action::PointInMain(index) => {
                if let Some(selected) = &mut self.selected {
                    selected.point(index);
                }
            }
            Action::Select(path) => self.select(path, None, now, effects),
            Action::GoOutTo(path, left) => {
                self.sidebar.leave_to(path.clone());
                self.select(path, Some(left), now, effects);
            }
            Action::SwitchPane => {
                if let Some(selected) = &mut self.selected {
                    selected.has_keys = !selected.has_keys;
                }
            }
            Action::SwitchView => {
                if let Some(selected) = &mut self.selected {
                    selected.view = match selected.view {
                        View::Inside => View::Biggest,
                        View::Biggest => View::Inside,
                    };
                }
            }
            Action::Quit => {
                self.stop_walk(effects);
                effects.extend([Effect::SaveMemory, Effect::Quit]);
            }
        }
    }

    fn select(
        &mut self,
        path: PathBuf,
        cursor: Option<OsString>,
        now: SystemTime,
        effects: &mut Vec<Effect>,
    ) {
        self.reveal(&path, effects);
        let (id, directory) = match mem::replace(&mut self.walks, Walks::Quiet) {
            Walks::AheadRunning(id, directory) if directory.path == path => (id, directory),
            walks => {
                if walks.run() {
                    effects.push(Effect::StopWalk);
                }
                let id = self.start_walk(path.clone(), effects);
                (id, Directory::new(path.clone(), &self.memory, now))
            }
        };
        self.walks = Walks::SelectedRunning {
            id,
            ahead_waiting_since: None,
        };
        match &mut self.selected {
            Some(selected) if selected.directory.path == path => selected.directory.since = now,
            selected => {
                *selected = Some(Selected {
                    directory,
                    view: View::Inside,
                    has_keys: selected.as_ref().is_some_and(|s| s.has_keys),
                    inside_cursor: cursor,
                    biggest_cursor: None,
                });
            }
        }
    }

    fn reveal(&mut self, path: &Path, effects: &mut Vec<Effect>) {
        let lists = self.sidebar.reveal(path);
        effects.extend(lists.into_iter().map(Effect::ListDirectories));
    }

    fn start_walk(&mut self, path: PathBuf, effects: &mut Vec<Effect>) -> WalkId {
        self.last_walk.0 += 1;
        effects.push(Effect::StartWalk(self.last_walk, path));
        self.last_walk
    }

    fn stop_walk(&mut self, effects: &mut Vec<Effect>) {
        if self.walks.run() {
            effects.push(Effect::StopWalk);
        }
        self.walks = Walks::Quiet;
    }

    fn sidebar_moved(&mut self, now: SystemTime, effects: &mut Vec<Effect>) {
        let selected = self.selected.as_ref().map(|s| s.directory.path.as_path());
        let since = (selected != Some(self.sidebar.directory())).then_some(now);
        if let Walks::SelectedRunning {
            ahead_waiting_since,
            ..
        } = &mut self.walks
        {
            *ahead_waiting_since = since;
        } else {
            self.stop_walk(effects);
            self.walks = Walks::ahead(since);
        }
    }

    fn measure_ahead(&mut self, now: SystemTime, effects: &mut Vec<Effect>) {
        if self.rest_left(now) == Some(Duration::ZERO) {
            let path = self.sidebar.directory().to_owned();
            let id = self.start_walk(path.clone(), effects);
            self.walks = Walks::AheadRunning(id, Directory::new(path, &self.memory, now));
        }
    }

    fn report(&mut self, id: WalkId, report: Report, now: SystemTime, effects: &mut Vec<Effect>) {
        let (directory, next) = match (&mut self.walks, &mut self.selected) {
            (Walks::AheadRunning(current, directory), _) if *current == id => {
                if !directory.ended_by(report, &mut self.memory, now) {
                    return;
                }
                (&*directory, Walks::Quiet)
            }
            (
                Walks::SelectedRunning {
                    id: current,
                    ahead_waiting_since,
                },
                Some(selected),
            ) if *current == id => {
                if !selected.ended_by(report, &mut self.memory, now) {
                    return;
                }
                effects.push(Effect::SaveMemory);
                (&selected.directory, Walks::ahead(*ahead_waiting_since))
            }
            _ => return,
        };
        if directory.total == Shown::NoAccess {
            self.sidebar.no_access(directory.path.clone());
        }
        self.walks = next;
    }
}

impl Selected {
    fn action(&self, key: Key) -> Option<Action> {
        match key {
            Key::Up => Some(Action::PointInMain(self.cursor()?.checked_sub(1)?)),
            Key::Down => {
                let next = self.cursor()? + 1;
                (next < self.len()).then_some(Action::PointInMain(next))
            }
            Key::Right | Key::Char(' ') => {
                let entry = self.under_cursor()?;
                match entry.kind {
                    Kind::File => None,
                    Kind::SameAs(path) => Some(Action::Select(path)),
                    Kind::Dir | Kind::OtherDisk => Some(Action::Select(entry.path)),
                }
            }
            Key::Left => {
                let parent = self.directory.path.parent()?;
                let left = self.directory.path.file_name()?;
                Some(Action::GoOutTo(parent.to_owned(), left.to_owned()))
            }
            _ => None,
        }
    }

    fn under_cursor(&self) -> Option<Located> {
        let cursor = self.cursor()?;
        match self.view {
            View::Inside => {
                let row = self.directory.rows.as_ref()?.get(cursor)?;
                Some(row.entry.inside(&self.directory.path))
            }
            View::Biggest => {
                let BigRow { file, .. } = self.directory.biggest.get(cursor)?;
                Some(Located {
                    path: file.path.clone(),
                    id: file.id,
                    kind: Kind::File,
                })
            }
        }
    }

    pub fn len(&self) -> usize {
        match self.view {
            View::Inside => self.directory.rows.as_ref().map_or(0, Rows::len),
            View::Biggest => self.directory.biggest.len(),
        }
    }

    pub fn cursor(&self) -> Option<usize> {
        let place = match self.view {
            View::Inside => self.inside_place(),
            View::Biggest => self.biggest_place(),
        };
        (self.len() > 0).then(|| place.unwrap_or(0))
    }

    fn inside_place(&self) -> Option<usize> {
        let name = self.inside_cursor.as_ref()?;
        self.directory.rows.as_ref()?.place(name)
    }

    fn biggest_place(&self) -> Option<usize> {
        let path = self.biggest_cursor.as_ref()?;
        let mut files = self.directory.biggest.iter();
        files.position(|row| row.file.path == *path)
    }

    fn point(&mut self, index: usize) {
        match self.view {
            View::Inside => self.point_inside(index),
            View::Biggest => self.point_biggest(index),
        }
    }

    fn point_inside(&mut self, index: usize) {
        let rows = self.directory.rows.as_ref();
        if let Some(row) = rows.and_then(|rows| rows.get(index).or(rows.iter().last())) {
            self.inside_cursor = Some(row.entry.name.clone());
        }
    }

    fn point_biggest(&mut self, index: usize) {
        let files = &self.directory.biggest;
        if let Some(row) = files.get(index).or(files.last()) {
            self.biggest_cursor = Some(row.file.path.clone());
        }
    }

    fn ended_by(&mut self, report: Report, memory: &mut Memory, now: SystemTime) -> bool {
        let (inside, biggest) = (self.inside_place(), self.biggest_place());
        let ended = self.directory.ended_by(report, memory, now);
        if let (Some(index), None) = (inside, self.inside_place()) {
            self.point_inside(index);
        }
        if let (Some(index), None) = (biggest, self.biggest_place()) {
            self.point_biggest(index);
        }
        ended
    }
}
