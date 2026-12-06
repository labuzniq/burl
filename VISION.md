# Vision

`burl` exists so that a person at a terminal can see how big every folder on their Mac is, in one spot.
It serves a Mac user who asks three things in a row: which folder is big, what is in it, and can it go.
It replaces opening Finder, clicking through folders for their information, and remembering slow shell commands.
It owns exactly one thing: the way from "what is big?" to "that can go", one directory at a time.

## Two panes, one selected directory

The sidebar takes at least a quarter of the width, grows with the names in it up to half, starts at root, and reaches every directory with the arrow keys.
Space selects a directory, and the main window shows the sizes of what is in it.
When the cursor rests on a directory, `burl` starts to measure it, and stops when the cursor moves on.
The person can also move into the main window and open a directory from its row; the sidebar follows.
Both panes always agree on which directory is selected, and the same keys do the same thing in both.
A directory that has been measured shows its size in the sidebar too.

## The main window is flat

The main window never renders a tree.
It shows the files and directories directly inside the selected directory, one row each, with a size.
The size of a directory is the sum of everything below it, at any depth.
One key switches to the biggest files anywhere below the selected directory, as a flat list with paths.
Rows that expand, indentation and nested previews are refused, even as an option.

## Fast is the reason it exists

`burl` is written in Rust because it must be fast.
The time from Space to the first useful sizes is the number that matters most.
Rows appear at once, and their sizes grow and re-sort while the measurement runs.
Sizes from an earlier run appear immediately and are replaced by new ones.
A slow directory never blocks the keys and never delays the directories beside it.
Measuring ahead never slows the directory the person has selected.

## A size is true or it is marked

A size is the space taken on the disk, because that is what deleting can give back.
It may differ from the size Finder lists, and there is no switch between the two.
An unfinished size looks unfinished, and a remembered size shows its age.
`burl` does not start without Full Disk Access; it shows the steps to grant it and quits.
Some system directories need more than that; on request, `burl` asks for the administrator password and measures them too.
Administrator rights are used to measure, never to delete.
A directory that still cannot be read says so, and a total that leaves it out is marked as incomplete.

## burl never picks what goes

A short note on a well-known folder says what it is and what brings it back.
A note states a fact; it is not a score and not advice to delete.
`burl` never gathers candidates from across the disk and never offers them as one batch to confirm.
In the interface, one key moves an entry to the Trash, after `burl` shows its name and size and asks once.
Another key erases an entry for good, because the Trash frees no space until it is emptied; the person types the entry's name to confirm.
These are the only changes `burl` makes to the person's files.

## Scripts and agents get the same tool

`burl --json` prints the same flat list, with the same sizes and marks.
`burl trash <path> --yes` moves exactly the path it is given to the Trash, without a question.
The script or agent chooses the path; `burl` does not choose for it.
Erasing for good exists only in the interface, where a person types the name.

## Small on purpose

Arrow keys and Space are enough to find what is big; every other key is extra.
Full Disk Access is the only setup, and there is no configuration file.
An option, a mode or an extension point is added only for a need that real use has shown.
Nothing keeps running after the person quits.

## Scope

`burl` is not a file manager: it does not copy, rename, move or edit files.
It is not a cleaner that finds junk, not a disk monitor and not an app with its own window.
It targets macOS.
Paths, file names and sizes from a real person's machine stay out of this repo.

A change aligns when it shortens the way from "what is big?" to "that can go", keeps the main window flat, keeps every size true or marked, and leaves arrow keys and Space enough to find what is big.
A change should be resisted when it renders a tree in the main window, delays the first sizes, shows an old, unfinished or incomplete number as a final one, picks or batches what to delete, erases without a typed name, deletes with administrator rights, or adds an option that no real use asked for.
