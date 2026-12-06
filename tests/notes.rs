use std::path::Path;

use burl::notes::note;

fn at(path: &str) -> Option<&'static str> {
    note(Path::new(path), Path::new("/Users/ana"))
}

#[track_caller]
fn says(path: &str, words: &str) {
    let note = at(path).unwrap_or_else(|| panic!("no note for {path}"));
    assert!(note.contains(words), "{path}: {note}");
}

#[test]
fn a_place_in_the_home_folder_has_its_own_note() {
    says("/Users/ana/Library/Caches", "apps keep");
    says("/Users/ana/Library/Caches/Homebrew", "Homebrew");
    says("/Users/ana/Library/Developer/Xcode/DerivedData/", "Xcode");
    says(
        "/Users/ana/Library/Developer/Xcode/Archives",
        "Nothing brings them back",
    );
    says("/Users/ana/.Trash", "Trash");
}

#[test]
fn an_absolute_place_has_a_note() {
    says("/opt/homebrew/Cellar", "Homebrew");
    says("/Applications/Xcode.app", "App Store");
}

#[test]
fn some_names_have_a_note_anywhere() {
    says("/Users/ana/code/site/node_modules", "JavaScript");
    says("/srv/node_modules", "JavaScript");
    says(
        "/Users/ana/Pictures/Photos Library.photoslibrary",
        "Photos library",
    );
    says("/Volumes/disk/Fotos.photoslibrary", "Photos library");
}

#[test]
fn near_misses_have_no_note() {
    for path in [
        "/",
        "/Users/ana",
        "/Users/ana/Library",
        "/Library/Caches",
        "/Users/eva/Library/Caches",
        "/Users/ana/code/Library/Caches",
        "/Users/ana/Library/Caches/other",
        "/Users/ana/Library/Caches2",
        "/Users/ana/code/DerivedData",
        "/Users/ana/opt/homebrew/Cellar",
        "/Users/ana/code/node_modules/left-pad",
        "/Users/ana/code/node_modules.old",
        "/Users/ana/photoslibrary",
        "/Users/ana/code/app/target",
        "/Users/ana/code/app/build",
        "/Users/ana/code/app/dist",
        "/Users/ana/code/app/vendor",
        "/Users/ana/code/Archives",
    ] {
        assert_eq!(at(path), None, "{path}");
    }
}
