# Terminal interface

This spec fills in what `VISION.md` leaves open for the interface: the keys, the marks, and the rules that keep a size true.
`burl --json` and `burl trash` are not part of it.
`GLOSSARY.md` defines the words.

## Start

1. `burl` checks Full Disk Access. Without it, `burl` prints the steps to grant it, names the terminal app, and exits with status 1.
2. Navigation shows `/`, and below it the directories directly inside it. The cursor is on `/`.
3. View says that Space shows what is in a directory.

## Keys

A key does the same thing in both panes.

| Key | What it does |
| --- | --- |
| Up, Down | Move the cursor one row. |
| Space | Select the directory under the cursor and measure it. On the selected directory, measure it again. |
| Right | Go into the directory under the cursor. The cursor lands on its first row. |
| Left | Go out to the parent. The cursor lands on the directory that was left. |
| Tab | Move to the other pane. |
| `b` | Switch between what is in the selected directory and the biggest files below it. |
| `a` | Ask for the administrator password and measure the selected directory with it. |
| `t` | Move the entry under the cursor to the Trash, after one question. |
| `e` | Erase the entry under the cursor for good, after the person types its name. |
| `h` | Open the help window. |
| `q`, Ctrl-C | Quit. |

In View, going in or out selects the directory, because View shows only the selected one.
In Navigation, going in or out moves only the cursor.
Space and Right do nothing on a file.
On a second way to a directory, they go to that directory, and Navigation follows.
When View selects a directory, Navigation opens the way to it and puts its cursor there.

## Help bar

- It lists only the keys that work at that moment, and ends with what the colors of the age dots mean.
- Its text ends on the last row of the window. Its height has room for every key, so the panes do not move when other keys work.
- While a question is open, it shows only the keys of the question.

## Help window

- `h` opens it over the panes. It says in one line each what every key does, and what the age dots and the marks mean.
- `h` or Esc closes it. `q` and Ctrl-C quit. Every other key does nothing.
- Walks and removals go on behind it.
- It is shown in full or not at all. When the window is too small for it, `burl` says what size it needs, and that Esc goes back.
- A line about a failure or a removal stays on the screen when there is room for it. If not, it is there when the help window closes.

## Navigation

- It always takes 45 percent of the width. The split bar takes one column, and View takes the rest. A name that is too long is shortened.
- `/` is always the first row, with an empty row below it. The rest of the tree scrolls below that.
- `◆` is in front of the selected directory. On the row of the cursor, `›` takes its place.
- It lists directories by name, hidden ones too, and never re-sorts while the cursor is in it.
- Going into a directory shows its directories below it. Going out hides them.
- A directory with a remembered size shows the size, unless its name would become too short to read.
- A directory is listed away from the key loop, so a slow one never blocks the keys.

## View

- One row for each entry directly inside the selected directory, largest first.
- Rows appear as soon as the directory is listed. File sizes are final at once. Directory sizes grow while the walk runs.
- The cursor stays on the same entry when rows re-sort. Until the person moves it, it stays on the first row.
- The header shows the path and the total. The line below it says what is being measured and how many directories could not be read. When there is no room for both, the number is left out.
- A directory has another color than a file, and a `/` after its name.
- A bar compares each size with the largest one, when the window is wide enough.
- The biggest-files list shows up to 200 files with their paths relative to the selected directory, and grows with the walk.

## Walks

- A walk of the cursor's directory starts when the Navigation cursor has rested for 150 ms, and stops when the cursor moves on.
- Space on that directory keeps the walk that is already running.
- A walk that measures ahead waits until the walk of the selected directory has ended.
- Selecting another directory stops the walk of the one before.
- A walk shares its threads evenly between the rows, so a large directory never holds back the small ones beside it.

## Marks

| Size | Looks like |
| --- | --- |
| Final | `41.2 GB  •`, with an age dot |
| Unfinished | `12.3 GB…`, dim |
| Remembered with a date more than one minute in the future | `41.2 GB  ?` |
| Incomplete | `41.2 GB+ •`, and View says how many directories could not be read |
| Cannot be read | `no access` |
| On another disk | `other disk`, not part of the total |
| A second way to the same directory | `same as /Users`, not part of the total |

The color of the age dot tells when the size was measured.

| Age dot | Measured |
| --- | --- |
| Green | Up to 1 minute ago |
| Yellow | Up to 10 minutes ago |
| Red | More than 10 minutes ago |

A remembered size stays on the screen until the walk has a final one for that row.
Units are decimal, as in Finder.
A mark never depends on color alone, with one exception: the age dot is told by its color.
The questions before a removal show the age in words, as in `41.2 GB  3d`, because there the exact age matters.

## Cursor

- The row of the cursor is highlighted in both panes, stronger in the pane that has the keys. `›` is in front of its name.
- The highlight leaves out the age dot, so the dot keeps its color.

## What a size counts

- The space a file takes on the disk, with all its forks.
- A file with several hard links, or several APFS clones, counts once in each total. Two rows that share a file both count it, so rows can add up to more than the total.
- A file or directory whose content is only in iCloud takes no space. `burl` never causes a download.
- A symbolic link is never followed.
- A volume counts once. The volumes of the startup disk are part of `/`. `docs/adr/0001-count-shared-storage-once.md` has the reasons.

## Memory

- Directories of 1 MB or more are remembered in `~/Library/Caches/burl`, readable only by the person.
- A damaged or missing file means that nothing is remembered. It is never an error.
- A walk that has ended forgets the directories below that it did not find. It keeps those on another disk, because it did not look there.
- A directory that turns out to be gone or unreadable is forgotten, with everything below it.

## Notes

When the cursor is on a well-known folder, the line above the help bar says what it is and what brings it back.
A note that is wider than the window takes more lines; it is never shortened.
If nothing brings it back, the note says so.

## Trash and erase

- Both act on the one entry under the cursor of View, also in the biggest-files list. In Navigation they act on the directory under the cursor.
- Both questions show the full path, on as many lines as it needs, and the size, with its marks.
- `t` goes ahead only on `y`. `e` goes ahead only on Enter after the person typed the entry's name. Esc stops either one.
- A name is shown in a form that can be typed: a character that cannot be seen is `?`, unless it is part of an emoji, and every kind of space is a plain one.
- The real name can also be pasted. Pasted text goes only into that name, without its line breaks. Everywhere else `burl` ignores it.
- An answer counts only for a question that the person could see. `y` counts after the whole question was on the screen for 300 ms; an earlier `y` is ignored and the question stays.
- A question is shown in full or not at all. When the window is too small for it, `burl` says what size it needs, and only Esc and Ctrl-C work.
- While a question is open, every key belongs to it. Only Ctrl-C still quits.
- Both refuse `/`, a mount point, a directory that holds a mount point, and a second way to the same directory. A refusal that needs no look at the disk comes without a question.
- Both stop if the entry on the disk is no longer the one that the question showed.
- Both run away from the key loop, always with the person's own rights. Only one runs at a time, and the entry says that it is being moved or erased.
- Quitting stops an erase part way. `burl` says so while the erase runs.
- Afterwards the entry is gone from both panes, `burl` forgets the sizes of the directories above it, and the selected directory is measured again. If the selected directory went with the entry, the directory that held the entry is selected.
- A failure says what failed, until the next key. A partly erased directory stays in both panes without its old size, and is measured again.
- `burl` does not erase a directory whose content is only in iCloud, because that would download it first.

## Administrator rights

- `a` works when the selected directory cannot be read, or when its total leaves directories out. It does not work while a removal runs.
- `a` leaves the interface for the password question of `sudo`, then returns. The running walk goes on until the rights are given.
- If the password is cancelled or refused, one line says so and nothing else changes.
- `sudo` starts a second `burl` that only measures. It sends sizes back and ends when the walk ends, when the walk is stopped, or when `burl` quits.
- If the sizes stop before the end of the walk, one line says so, and the sizes stay marked as unfinished.
- A directory that still cannot be read keeps its mark.
- The next walk of the directory runs without administrator rights.
- If `burl` itself is started with administrator rights, it only measures: `t` and `e` are refused with one line that says why.
