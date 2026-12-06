# Count shared storage once

macOS shows the same storage at more than one path, and APFS (Apple File System) lets many files share the same blocks.
A plain sum of allocated sizes, which is what `du` prints, then reports more than the disk holds.
In a prototype the plain sum of one home folder was larger than the whole disk. Counting each clone once gave a sum that fits the volume.

## Decision

- A file that shares its storage is identified by its APFS clone ID and counts once in each total. Hard links have the same ID, so one rule covers both. Where a volume has no clone IDs, the file ID is used.
- A firmlink counts at its short path, such as `/Users`. The same directory below `/System/Volumes/Data` is shown as a second way to it and does not count.
- A mounted volume is part of the total only when it is in the same APFS container as the startup disk, and only once.
- macOS shows the contents of its system disk images inside the Preboot volume without a mount. The image file counts, and its contents are marked as another disk.
- Every other mounted volume is marked as another disk. A person can still select it.

## Consequences

- The clone ID makes a walk about 15 to 20 percent slower than reading allocated sizes alone.
- Two clones that have changed since the copy have different IDs. The blocks that they still share count twice. Asking for the private size of each file changed the prototype's total by less than 0.01 percent and made it about 45 percent slower than reading allocated sizes alone.
- A row can give back less than its size when a file in it is also shared with a file outside it.
