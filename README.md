# burl

`burl` shows how big every folder on your Mac is, in your terminal.
You find the big folder, look at what is in it, and move it to the Trash or erase it.

```text
  /                                        │    /Users/ann                           158.0 GB…
                                           │    measuring
  Applications                  38.2 GB  • │  › Library/                    ━━━━━━━━  61.0 GB…
  Library                                  │    Movies/                     ━━━━━━━   54.3 GB  •
  System                                   │    Downloads/                  ━━━       21.7 GB  •
  Users                                    │    Projects/                   ━╸        12.9 GB…
    Shared                                 │    Documents/                  ━          8.1 GB  •
›   ann                        158.0 GB…   │    notes.txt                             12.3 KB  •
                                           │
 ↑↓ move  space measure  → go in  ← go out  tab other pane  b biggest files  t trash  e erase
 h help  q quit  measured • 0-1m  • 1-10m  • 10m+ ago
```

Navigation is on the left, and you move through your directories there.
View is on the right. It lists what is in the selected directory, largest first, and the sizes grow while `burl` measures.

## Install

You need a Mac, a current stable [Rust toolchain](https://www.rust-lang.org/tools/install), and a terminal window of at least 60 columns by 15 rows.

1. Install `burl` from this repository:

	```sh
	cargo install --locked --git https://github.com/labuzniq/burl
	```

2. Open **System Settings**, then **Privacy & Security**, then **Full Disk Access**.
3. Turn on the switch for your terminal app. If the app is not in the list, click **+** and choose it.
4. Quit the terminal app and open it again.
5. Run `burl`.

Without Full Disk Access, `burl` prints these steps and quits.

## Find what is big

1. Press the Up and Down keys to move to a directory. Press Right to go into it, and Left to go out.
2. Press Space to measure the directory and show what is in it.
3. Press Tab to move to View, and continue there with the same keys.

| Key | What it does |
| --- | --- |
| Up, Down | Move the cursor one row. |
| Space | Measure the directory and show what is in it. |
| Right, Left | Go into the directory, or out to the one above. |
| Tab | Move between Navigation and View. |
| `b` | Switch to the biggest files below the selected directory, and back. |
| `t` | Move the entry to the Trash. |
| `e` | Erase the entry for good. |
| `a` | Measure again with administrator rights, when some directories could not be read. |
| `h` | Open the help window, and close it. |
| `q`, Ctrl-C | Quit. |

## Read a size

A size is the space taken on the disk, so it can differ from the size that Finder lists.
Hard links and APFS clones of one file count once in each total. [The decision to count shared storage once](docs/adr/0001-count-shared-storage-once.md) has the reasons.

| Mark | Meaning |
| --- | --- |
| `•` | The size comes from a measurement that ended. The dot is green up to 1 minute after the measurement, yellow up to 10 minutes, and then red. |
| `…` | The size is not finished. |
| `+` | Some directories inside could not be read, so the size leaves them out. |
| `?` | The size has a date in the future. |
| `no access` | The directory cannot be read. |
| `other disk` | The directory is on another disk and is not part of the total. |
| `same as /Users` | The row is a second way to `/Users` and is not part of the total. |

`burl` remembers the sizes of directories of 1 MB or more in `~/Library/Caches/burl`, and shows them the next time you run it.

## Remove an entry

`burl` removes only the one entry under the cursor, and it asks first.

- `t` moves the entry to the Trash after you press `y`. The space is free only after you empty the Trash.
- `e` erases the entry after you type its name and press Enter. You cannot undo it.
- Esc closes either question and keeps the entry.

On a well-known folder, such as Xcode's `DerivedData`, a note says what the folder is and what brings it back.

`burl` never deletes with administrator rights. `a` asks for your password through `sudo` and uses the rights only to measure.

## Work on burl

CI runs these checks on every pull request:

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

To time one measurement without the interface, run the `walk` example:

```sh
cargo run --release --example walk -- <path>
```

Read these before you change how `burl` behaves:

- [`VISION.md`](VISION.md) says what `burl` is for and what it refuses to do. It also describes `burl --json` and `burl trash`, which are not built yet.
- [`GLOSSARY.md`](GLOSSARY.md) defines the words that the code and the docs use.
- [The terminal interface spec](docs/specs/terminal-ui.md) has every rule for the keys, the marks, and the questions.
