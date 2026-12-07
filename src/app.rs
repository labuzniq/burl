use std::{
    ffi::OsString,
    io, mem,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use unicode_segmentation::UnicodeSegmentation;

use crate::{
    directory::{BigRow, Directory, Rows, Shown},
    memory::Memory,
    model::{Entry, Kind, Located, Report},
    navigation::Navigation,
    notes,
    remove::{How, Refusal, Stopped, name_matches, shown_name},
};

const REST: Duration = Duration::from_millis(150);
const READ: Duration = Duration::from_millis(300);
const NO_RIGHTS: &str = "No administrator rights: the password was cancelled or refused, \
                         or this account may not use sudo.";
const BROKE: &str =
    "Measuring as administrator stopped before its end, so the sizes are unfinished.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WalkId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Tab,
    Enter,
    Escape,
    Backspace,
    Char(char),
    Interrupt,
}

#[derive(Debug)]
pub enum Input {
    Key(Key),
    Paste(String),
    Resized,
    Walk(WalkId, Report),
    Directories(PathBuf, io::Result<Vec<Entry>>),
    Removed(Result<(), Stopped>),
    RightsGiven,
    RightsRefused,
    WalkBroke(WalkId),
    Tick,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    StartWalk(WalkId, PathBuf),
    /// Ask for administrator rights to measure this directory. The answer comes before any key.
    AskAdministrator(PathBuf),
    /// Start the walk for which the rights were just given.
    StartAdministratorWalk(WalkId),
    StopWalk,
    ListDirectories(PathBuf),
    Remove(How, Located),
    SaveMemory,
    Quit,
}

pub struct App {
    pub(crate) memory: Memory,
    pub(crate) navigation: Navigation,
    pub(crate) selected: Option<Selected>,
    pub(crate) removal: Removal,
    pub(crate) message: Option<String>,
    pub(crate) help_is_open: bool,
    home: PathBuf,
    is_administrator: bool,
    walks: Walks,
    last_walk: WalkId,
}

pub(crate) enum Removal {
    Idle,
    Asking(Question),
    Running(How, Located),
}

pub(crate) struct Question {
    pub entry: Located,
    pub answer: Answer,
    on_screen_since: Option<SystemTime>,
}

pub(crate) enum Answer {
    Yes,
    Name(String),
}

enum Walks {
    Quiet,
    AheadResting {
        since: SystemTime,
    },
    AheadRunning(WalkId, Directory),
    SelectedRunning {
        id: WalkId,
        as_administrator: bool,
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
    pub content: Content,
    pub has_keys: bool,
    inside_cursor: Option<OsString>,
    biggest_cursor: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Content {
    Inside,
    Biggest,
}

enum Action {
    PointInNavigation(PathBuf),
    PointInView(usize),
    Select(PathBuf),
    GoOutTo(PathBuf, OsString),
    OpenInNavigation,
    CloseInNavigation(PathBuf),
    SwitchPane,
    SwitchContent,
    SwitchHelp,
    Ask(How, Located),
    Refuse(PathBuf, Refusal),
    Type(char),
    Untype,
    StopAsking,
    Remove(How, Located),
    AskAdministrator(PathBuf),
    Quit,
}

impl App {
    pub fn new(
        memory: Memory,
        home: PathBuf,
        is_administrator: bool,
        now: SystemTime,
    ) -> (App, Vec<Effect>) {
        let app = App {
            memory,
            navigation: Navigation::new(),
            selected: None,
            removal: Removal::Idle,
            message: None,
            help_is_open: false,
            home,
            is_administrator,
            walks: Walks::AheadResting { since: now },
            last_walk: WalkId(0),
        };
        (app, vec![Effect::ListDirectories("/".into())])
    }

    pub fn handle(&mut self, input: Input, now: SystemTime) -> Vec<Effect> {
        let mut effects = Vec::new();
        match input {
            Input::Key(key) => {
                if !self.help_is_open {
                    self.message = None;
                }
                if let Some(action) = self.action(key, now) {
                    self.perform(action, now, &mut effects);
                }
            }
            Input::Paste(text) => self.type_name(&text.replace(['\n', '\r'], "")),
            Input::Resized => self.drawn(false, now),
            Input::Walk(id, report) => self.report(id, report, now, &mut effects),
            Input::Directories(path, listed) => {
                if listed.is_err() {
                    self.memory.forget_tree(&path);
                }
                let cursor = self.navigation.cursor.clone();
                self.navigation.listed(path, listed);
                if self.navigation.cursor != cursor {
                    self.navigation_moved(now, &mut effects);
                }
            }
            Input::Removed(result) => self.removed(result, now, &mut effects),
            Input::RightsGiven => self.measure_as_administrator(now, &mut effects),
            Input::RightsRefused => self.message = Some(NO_RIGHTS.to_owned()),
            Input::WalkBroke(id) => self.broke(id, &mut effects),
            Input::Tick => {}
        }
        self.measure_ahead(now, &mut effects);
        effects
    }

    /// Says that a frame is on the screen now, and whether it shows the whole question.
    ///
    /// An answer counts only while the whole question is on the screen.
    pub fn drawn(&mut self, whole_question: bool, now: SystemTime) {
        if let Removal::Asking(question) = &mut self.removal {
            let since = question.on_screen_since.filter(|since| *since <= now);
            question.on_screen_since = whole_question.then_some(since.unwrap_or(now));
        }
    }

    pub fn next_tick(&self, now: SystemTime) -> Option<Duration> {
        let left = match &self.removal {
            Removal::Asking(question) => question.left_to_read(now).filter(|left| !left.is_zero()),
            Removal::Idle | Removal::Running(..) => None,
        };
        [self.rest_left(now), left].into_iter().flatten().min()
    }

    fn rest_left(&self, now: SystemTime) -> Option<Duration> {
        match self.walks {
            Walks::AheadResting { since } => {
                let rested = now.duration_since(since).unwrap_or(REST);
                Some(REST.saturating_sub(rested))
            }
            _ => None,
        }
    }

    pub fn works(&self, key: Key, now: SystemTime) -> bool {
        self.action(key, now)
            .is_some_and(|action| !matches!(action, Action::Refuse(..)))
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

    pub(crate) fn shown(&self, path: &Path) -> Shown {
        let selected = self.selected.as_ref().map(|s| &s.directory);
        let measured = [self.measuring(), selected].into_iter().flatten();
        let mut shown = measured.filter_map(|directory| directory.shown(path));
        shown
            .next()
            .unwrap_or_else(|| Shown::remembered(&self.memory, path))
    }

    pub(crate) fn removing(&self, path: &Path) -> Option<How> {
        match &self.removal {
            Removal::Running(how, entry) if entry.path == path => Some(*how),
            _ => None,
        }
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
            _ => self.navigation.under_cursor(),
        }
    }

    pub(crate) fn measuring_as_administrator(&self) -> bool {
        matches!(
            self.walks,
            Walks::SelectedRunning {
                as_administrator: true,
                ..
            }
        )
    }

    fn action(&self, key: Key, now: SystemTime) -> Option<Action> {
        if self.help_is_open {
            return match key {
                Key::Char('h') | Key::Escape => Some(Action::SwitchHelp),
                Key::Char('q') | Key::Interrupt => Some(Action::Quit),
                _ => None,
            };
        }
        match (key, &self.removal) {
            (Key::Interrupt, _) => Some(Action::Quit),
            (_, Removal::Idle) => match key {
                Key::Char('t') => self.ask(How::Trash),
                Key::Char('e') => self.ask(How::Erase),
                Key::Char('a') => self.ask_administrator(),
                _ => self.pane_action(key),
            },
            (_, Removal::Running(..)) => self.pane_action(key),
            (_, Removal::Asking(question)) => question.action(key, now),
        }
    }

    fn ask_administrator(&self) -> Option<Action> {
        let directory = &self.selected.as_ref()?.directory;
        let incomplete = match directory.total {
            Shown::NoAccess => true,
            total => total.size().is_some_and(|size| size.unread_dirs > 0),
        };
        (incomplete && !self.is_administrator && !self.measuring_as_administrator())
            .then(|| Action::AskAdministrator(directory.path.clone()))
    }

    fn ask(&self, how: How) -> Option<Action> {
        let in_view = self.selected.as_ref().is_some_and(|s| s.has_keys);
        if !in_view && self.navigation.cursor.parent().is_none() {
            return Some(Action::Refuse(
                self.navigation.cursor.clone(),
                Refusal::Root,
            ));
        }
        let entry = self.under_cursor()?;
        if self.is_administrator {
            return Some(Action::Refuse(entry.path, Refusal::Administrator));
        }
        Some(match Refusal::of(&entry.kind) {
            Ok(()) => Action::Ask(how, entry),
            Err(refusal) => Action::Refuse(entry.path, refusal),
        })
    }

    fn pane_action(&self, key: Key) -> Option<Action> {
        match (key, &self.selected) {
            (Key::Char('q'), _) => Some(Action::Quit),
            (Key::Char('h'), _) => Some(Action::SwitchHelp),
            (Key::Tab, Some(_)) => Some(Action::SwitchPane),
            (Key::Char('b'), Some(_)) => Some(Action::SwitchContent),
            (_, Some(selected)) if selected.has_keys => selected.action(key),
            (Key::Char(' '), selected) => {
                let path = &self.navigation.cursor;
                let is_selected = selected.as_ref().is_some_and(|s| s.directory.path == *path);
                let runs = is_selected && self.measuring_selected();
                (!runs).then(|| Action::Select(self.navigation.directory().to_owned()))
            }
            (Key::Up, _) => self.navigation.beside(-1).map(Action::PointInNavigation),
            (Key::Down, _) => self.navigation.beside(1).map(Action::PointInNavigation),
            (Key::Right, _) => self
                .navigation
                .can_enter()
                .then_some(Action::OpenInNavigation),
            (Key::Left, _) => {
                let parent = self.navigation.cursor.parent()?;
                Some(Action::CloseInNavigation(parent.to_owned()))
            }
            _ => None,
        }
    }

    fn perform(&mut self, action: Action, now: SystemTime, effects: &mut Vec<Effect>) {
        match action {
            Action::PointInNavigation(path) => {
                self.navigation.cursor = path;
                self.navigation_moved(now, effects);
            }
            Action::OpenInNavigation => {
                let directory = self.navigation.directory().to_owned();
                if directory != self.navigation.cursor {
                    self.reveal(&directory, effects);
                }
                match self.navigation.enter() {
                    Some(path) => effects.push(Effect::ListDirectories(path)),
                    None => self.navigation_moved(now, effects),
                }
            }
            Action::CloseInNavigation(path) => {
                self.navigation.leave_to(path);
                self.navigation_moved(now, effects);
            }
            Action::PointInView(index) => {
                if let Some(selected) = &mut self.selected {
                    selected.point(index);
                }
            }
            Action::Select(path) => self.select(path, None, now, effects),
            Action::GoOutTo(path, left) => {
                self.navigation.leave_to(path.clone());
                self.select(path, Some(left), now, effects);
            }
            Action::SwitchPane => {
                if let Some(selected) = &mut self.selected {
                    selected.has_keys = !selected.has_keys;
                }
            }
            Action::SwitchContent => {
                if let Some(selected) = &mut self.selected {
                    selected.content = match selected.content {
                        Content::Inside => Content::Biggest,
                        Content::Biggest => Content::Inside,
                    };
                }
            }
            Action::SwitchHelp => self.help_is_open = !self.help_is_open,
            Action::Ask(how, entry) => {
                let answer = match how {
                    How::Trash => Answer::Yes,
                    How::Erase => Answer::Name(String::new()),
                };
                self.removal = Removal::Asking(Question {
                    entry,
                    answer,
                    on_screen_since: None,
                });
            }
            Action::Refuse(path, refusal) => self.message = Some(refused(&path, &refusal)),
            Action::Type(char) => self.type_name(char.encode_utf8(&mut [0; 4])),
            Action::Untype => {
                if let Some(typed) = self.typed_name() {
                    let last = typed.grapheme_indices(true).next_back();
                    typed.truncate(last.map_or(0, |(start, _)| start));
                }
            }
            Action::StopAsking => self.removal = Removal::Idle,
            Action::Remove(how, entry) => {
                effects.push(Effect::Remove(how, entry.clone()));
                self.removal = Removal::Running(how, entry);
            }
            Action::AskAdministrator(path) => effects.push(Effect::AskAdministrator(path)),
            Action::Quit => {
                if let Removal::Running(_, entry) = &self.removal {
                    self.memory.forget(&entry.path);
                }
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
            as_administrator: false,
            ahead_waiting_since: None,
        };
        match &mut self.selected {
            Some(selected) if selected.directory.path == path => selected.directory.since = now,
            selected => {
                *selected = Some(Selected {
                    directory,
                    content: Content::Inside,
                    has_keys: selected.as_ref().is_some_and(|s| s.has_keys),
                    inside_cursor: cursor,
                    biggest_cursor: None,
                });
            }
        }
    }

    fn removed(&mut self, result: Result<(), Stopped>, now: SystemTime, effects: &mut Vec<Effect>) {
        let Removal::Running(_, Located { path, .. }) =
            mem::replace(&mut self.removal, Removal::Idle)
        else {
            return;
        };
        let partly = result.is_err();
        if let Err(stopped) = result {
            let partly_gone = matches!(&stopped, Stopped::Failed(failure) if failure.partly_gone);
            self.message = Some(match stopped {
                Stopped::Refused(refusal) => refused(&path, &refusal),
                Stopped::Failed(failure) => format!("burl {failure}"),
            });
            if !partly_gone {
                return;
            }
        }
        self.memory.forget(&path);
        self.stop_walk(effects);
        let mut nearest = path.as_path();
        if !partly {
            effects.extend(self.navigation.remove(&path).map(Effect::ListDirectories));
            nearest = path.parent().unwrap_or(nearest);
        }
        match &mut self.selected {
            None => self.navigation_moved(now, effects),
            Some(s) if s.directory.path.starts_with(&path) && s.directory.path != nearest => {
                self.select(nearest.to_owned(), None, now, effects);
            }
            Some(selected) => {
                selected.change(|directory| directory.forget_removed(&path, partly));
                selected.directory.since = now;
                let directory = selected.directory.path.clone();
                self.walks = Walks::SelectedRunning {
                    id: self.start_walk(directory, effects),
                    as_administrator: false,
                    ahead_waiting_since: self.resting_since(now),
                };
            }
        }
    }

    fn typed_name(&mut self) -> Option<&mut String> {
        match &mut self.removal {
            Removal::Asking(Question {
                answer: Answer::Name(typed),
                on_screen_since: Some(_),
                ..
            }) => Some(typed),
            _ => None,
        }
    }

    fn type_name(&mut self, text: &str) {
        if let Some(typed) = self.typed_name() {
            typed.push_str(text);
        }
    }

    fn measure_as_administrator(&mut self, now: SystemTime, effects: &mut Vec<Effect>) {
        self.stop_walk(effects);
        if let Some(selected) = &mut self.selected {
            selected.directory.since = now;
            self.last_walk.0 += 1;
            effects.push(Effect::StartAdministratorWalk(self.last_walk));
            self.walks = Walks::SelectedRunning {
                id: self.last_walk,
                as_administrator: true,
                ahead_waiting_since: self.resting_since(now),
            };
        }
    }

    fn broke(&mut self, broken: WalkId, effects: &mut Vec<Effect>) {
        if let Walks::SelectedRunning {
            id,
            ahead_waiting_since,
            ..
        } = self.walks
            && id == broken
        {
            self.message = Some(BROKE.to_owned());
            self.stop_walk(effects);
            self.walks = Walks::ahead(ahead_waiting_since);
        }
    }

    fn reveal(&mut self, path: &Path, effects: &mut Vec<Effect>) {
        let lists = self.navigation.reveal(path);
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

    fn navigation_moved(&mut self, now: SystemTime, effects: &mut Vec<Effect>) {
        let since = self.resting_since(now);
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

    fn resting_since(&self, now: SystemTime) -> Option<SystemTime> {
        let selected = self.selected.as_ref().map(|s| s.directory.path.as_path());
        (selected != Some(self.navigation.directory())).then_some(now)
    }

    fn measure_ahead(&mut self, now: SystemTime, effects: &mut Vec<Effect>) {
        if self.rest_left(now) == Some(Duration::ZERO) {
            let path = self.navigation.directory().to_owned();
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
                    ..
                },
                Some(selected),
            ) if *current == id => {
                if !selected.change(|directory| directory.ended_by(report, &mut self.memory, now)) {
                    return;
                }
                effects.push(Effect::SaveMemory);
                (&selected.directory, Walks::ahead(*ahead_waiting_since))
            }
            _ => return,
        };
        if directory.total == Shown::NoAccess {
            self.navigation.no_access(directory.path.clone());
        }
        self.walks = next;
    }
}

impl Question {
    fn left_to_read(&self, now: SystemTime) -> Option<Duration> {
        let on_screen = now.duration_since(self.on_screen_since?);
        Some(READ.saturating_sub(on_screen.unwrap_or_default()))
    }

    fn action(&self, key: Key, now: SystemTime) -> Option<Action> {
        if key == Key::Escape {
            return Some(Action::StopAsking);
        }
        let left = self.left_to_read(now)?;
        match (key, &self.answer) {
            (Key::Char('y'), Answer::Yes) => left
                .is_zero()
                .then(|| Action::Remove(How::Trash, self.entry.clone())),
            (Key::Char(char), Answer::Name(_)) => Some(Action::Type(char)),
            (Key::Backspace, Answer::Name(_)) => Some(Action::Untype),
            (Key::Enter, Answer::Name(typed)) => {
                let matches = name_matches(typed, self.entry.path.file_name()?);
                matches.then(|| Action::Remove(How::Erase, self.entry.clone()))
            }
            _ => None,
        }
    }
}

impl Selected {
    fn action(&self, key: Key) -> Option<Action> {
        match key {
            Key::Up => Some(Action::PointInView(self.cursor()?.checked_sub(1)?)),
            Key::Down => {
                let next = self.cursor()? + 1;
                (next < self.len()).then_some(Action::PointInView(next))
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
        match self.content {
            Content::Inside => {
                let row = self.directory.rows.as_ref()?.get(cursor)?;
                Some(row.entry.inside(&self.directory.path))
            }
            Content::Biggest => {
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
        match self.content {
            Content::Inside => self.directory.rows.as_ref().map_or(0, Rows::len),
            Content::Biggest => self.directory.biggest.len(),
        }
    }

    pub fn cursor(&self) -> Option<usize> {
        let place = match self.content {
            Content::Inside => self.inside_place(),
            Content::Biggest => self.biggest_place(),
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
        match self.content {
            Content::Inside => self.point_inside(index),
            Content::Biggest => self.point_biggest(index),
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

    fn change<T>(&mut self, change: impl FnOnce(&mut Directory) -> T) -> T {
        let (inside, biggest) = (self.inside_place(), self.biggest_place());
        let changed = change(&mut self.directory);
        if let (Some(index), None) = (inside, self.inside_place()) {
            self.point_inside(index);
        }
        if let (Some(index), None) = (biggest, self.biggest_place()) {
            self.point_biggest(index);
        }
        changed
    }
}

fn refused(path: &Path, refusal: &Refusal) -> String {
    let path = shown_name(path.as_os_str());
    format!("burl does not remove {path}: {refusal}")
}
