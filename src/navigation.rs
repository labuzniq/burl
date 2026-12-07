use std::{
    collections::HashMap,
    ffi::OsString,
    io,
    path::{Path, PathBuf},
};

use crate::model::{Entry, Kind, Located};

pub(crate) struct Navigation {
    pub cursor: PathBuf,
    open: HashMap<PathBuf, Branch>,
}

enum Branch {
    Entering,
    Revealing(Option<OsString>),
    Listed(Vec<Entry>),
    NoAccess(Option<OsString>),
}

pub(crate) struct Line<'a> {
    pub path: PathBuf,
    pub depth: usize,
    pub kind: Option<&'a Kind>,
    pub no_access: bool,
}

impl Navigation {
    pub fn new() -> Navigation {
        Navigation {
            cursor: "/".into(),
            open: HashMap::from([("/".into(), Branch::Revealing(None))]),
        }
    }

    pub fn lines(&self) -> Vec<Line<'_>> {
        let mut lines = Vec::new();
        self.add_lines("/".into(), 0, None, &mut lines);
        lines
    }

    fn add_lines<'a>(
        &'a self,
        path: PathBuf,
        depth: usize,
        kind: Option<&'a Kind>,
        lines: &mut Vec<Line<'a>>,
    ) {
        let branch = self.open.get(&path);
        let index = lines.len();
        lines.push(Line {
            path,
            depth,
            kind,
            no_access: matches!(branch, Some(Branch::NoAccess(_))),
        });
        match branch {
            Some(Branch::Listed(entries)) => {
                for entry in entries {
                    let path = lines[index].path.join(&entry.name);
                    self.add_lines(path, depth + 1, Some(&entry.kind), lines);
                }
            }
            Some(Branch::Revealing(Some(name)) | Branch::NoAccess(Some(name))) => {
                self.add_lines(lines[index].path.join(name), depth + 1, None, lines);
            }
            _ => {}
        }
    }

    fn entry(&self) -> Option<&Entry> {
        let name = self.cursor.file_name()?;
        match self.open.get(self.cursor.parent()?)? {
            Branch::Listed(entries) => entries.iter().find(|entry| entry.name == name),
            _ => None,
        }
    }

    pub fn under_cursor(&self) -> Option<Located> {
        Some(self.entry()?.inside(self.cursor.parent()?))
    }

    pub fn directory(&self) -> &Path {
        match self.entry().map(|entry| &entry.kind) {
            Some(Kind::SameAs(path)) => path,
            _ => &self.cursor,
        }
    }

    pub fn beside(&self, by: isize) -> Option<PathBuf> {
        let mut lines = self.lines();
        let index = lines.iter().position(|line| line.path == self.cursor)?;
        let index = index.checked_add_signed(by)?;
        (index < lines.len()).then(|| lines.swap_remove(index).path)
    }

    fn first_inside(&self) -> Option<PathBuf> {
        let name = match self.open.get(&self.cursor)? {
            Branch::Listed(entries) => &entries.first()?.name,
            Branch::Revealing(name) | Branch::NoAccess(name) => name.as_ref()?,
            Branch::Entering => return None,
        };
        Some(self.cursor.join(name))
    }

    pub fn can_enter(&self) -> bool {
        match self.open.get(&self.cursor) {
            None | Some(Branch::Revealing(_)) => true,
            Some(_) => self.first_inside().is_some(),
        }
    }

    pub fn enter(&mut self) -> Option<PathBuf> {
        if let Some(first) = self.first_inside() {
            self.cursor = first;
            return None;
        }
        self.open.insert(self.cursor.clone(), Branch::Entering);
        Some(self.cursor.clone())
    }

    pub fn leave_to(&mut self, path: PathBuf) {
        self.open
            .retain(|open, _| !open.starts_with(&path) || open.parent().is_none());
        self.cursor = path;
    }

    pub fn reveal(&mut self, path: &Path) -> Vec<PathBuf> {
        self.cursor = path.to_owned();
        let mut lists = Vec::new();
        let mut below = path;
        while let (Some(above), Some(name)) = (below.parent(), below.file_name()) {
            match self.open.get_mut(above) {
                Some(Branch::Listed(entries)) if entries.iter().any(|e| e.name == name) => {}
                Some(Branch::Revealing(shown) | Branch::NoAccess(shown)) => {
                    *shown = Some(name.to_owned());
                }
                Some(branch @ Branch::Entering) => {
                    *branch = Branch::Revealing(Some(name.to_owned()));
                }
                Some(Branch::Listed(_)) | None => {
                    let branch = Branch::Revealing(Some(name.to_owned()));
                    self.open.insert(above.to_owned(), branch);
                    lists.push(above.to_owned());
                }
            }
            below = above;
        }
        lists
    }

    pub fn remove(&mut self, path: &Path) -> Option<PathBuf> {
        let (above, name) = (path.parent()?, path.file_name()?);
        self.open.retain(|open, _| !open.starts_with(path));
        let branch = self.open.get_mut(above);
        let old_listing_is_on_the_way =
            matches!(branch, Some(Branch::Entering | Branch::Revealing(_)));
        let mut nearest = above.to_owned();
        match branch {
            Some(Branch::Listed(entries)) => {
                let place = entries.iter().position(|entry| entry.name == name);
                let place = place.unwrap_or(entries.len());
                entries.retain(|entry| entry.name != name);
                if let Some(entry) = entries.get(place).or(entries.last()) {
                    nearest.push(&entry.name);
                }
            }
            Some(Branch::Revealing(shown) | Branch::NoAccess(shown)) => {
                shown.take_if(|shown| shown == name);
            }
            Some(Branch::Entering) | None => {}
        }
        if self.cursor.starts_with(path) {
            self.cursor = nearest;
        }
        old_listing_is_on_the_way.then(|| above.to_owned())
    }

    pub fn no_access(&mut self, path: PathBuf) {
        self.open.entry(path).or_insert(Branch::NoAccess(None));
    }

    pub fn listed(&mut self, path: PathBuf, listed: io::Result<Vec<Entry>>) {
        let Some(branch) = self.open.get_mut(&path) else {
            return;
        };
        let entering = matches!(branch, Branch::Entering);
        *branch = match (listed, &branch) {
            (Ok(entries), _) => Branch::Listed(entries),
            (Err(_), Branch::Revealing(name)) => Branch::NoAccess(name.clone()),
            (Err(_), _) => Branch::NoAccess(None),
        };
        if entering && self.cursor == path {
            self.cursor = self.first_inside().unwrap_or(path);
        } else if !self.lines().iter().any(|line| line.path == self.cursor) {
            self.cursor = path;
        }
    }
}
