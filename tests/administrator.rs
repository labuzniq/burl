use std::{
    fs::{self, Permissions},
    io::Read,
    os::unix::{fs::PermissionsExt, process::ExitStatusExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

use burl::{
    administrator::{AdministratorWalk, Granted, MEASURE, ask},
    model::{Measure, Report, Size},
    walk::Walk,
};
use tempfile::TempDir;

const BURL: &str = env!("CARGO_BIN_EXE_burl");
const RUN_IT: &str = r#"shift; exec "$@""#;

struct Sudo {
    dir: TempDir,
}

impl Sudo {
    fn that(does: &str) -> Sudo {
        let sudo = Sudo {
            dir: TempDir::new().unwrap(),
        };
        let script = format!("#!/bin/sh\necho $$ > \"$0.pid\"\n{does}\n");
        fs::write(sudo.path(), script).unwrap();
        fs::set_permissions(sudo.path(), Permissions::from_mode(0o700)).unwrap();
        sudo
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join("sudo")
    }

    fn ask(&self, path: &Path) -> Option<Granted> {
        ask(&self.path(), Path::new(BURL), path)
    }

    fn runs(&self) -> bool {
        let pid = fs::read_to_string(self.dir.path().join("sudo.pid")).unwrap();
        unsafe { libc::kill(pid.trim().parse().unwrap(), 0) == 0 }
    }

    fn ends(&self) {
        let start = Instant::now();
        while self.runs() {
            assert!(start.elapsed() < Duration::from_secs(10), "it still runs");
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn measure(granted: Granted) -> (AdministratorWalk, Receiver<Option<Report>>) {
    let (send, reports) = mpsc::channel();
    let walk = granted.measure(move |report| drop(send.send(report)));
    (walk, reports)
}

fn next(reports: &Receiver<Option<Report>>) -> Option<Report> {
    reports.recv_timeout(Duration::from_secs(60)).unwrap()
}

fn tree() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("a/žluť")).unwrap();
    fs::write(root.join("a/žluť/big"), vec![7; 2_000_000]).unwrap();
    fs::write(root.join("small"), "small").unwrap();
    (dir, root)
}

#[test]
fn the_reports_are_those_of_a_walk_and_the_process_ends_with_it() {
    let (_dir, root) = tree();
    let sudo = Sudo::that(RUN_IT);
    let (_walk, reports) = measure(sudo.ask(&root).unwrap());
    let received: Vec<Report> = reports.iter().map(Option::unwrap).collect();
    sudo.ends();

    let (send, reports) = mpsc::channel();
    let _walk = Walk::start(root, move |report| drop(send.send(report)));
    let expected: Vec<Report> = reports.iter().collect();
    assert_eq!(received.first(), expected.first());
    assert_eq!(total(&received), total(&expected));
    assert!(total(&received).bytes >= 2_000_000);
    assert_eq!(finished(&received), finished(&expected));
    assert_eq!(finished(&received).len(), 2);
}

fn total(reports: &[Report]) -> Size {
    match reports.last() {
        Some(Report::Progress {
            total: Measure::Final(size),
            ..
        }) => *size,
        report => panic!("the last report is {report:?}"),
    }
}

fn finished(reports: &[Report]) -> Vec<(PathBuf, Size)> {
    let finished = reports.iter().flat_map(|report| match report {
        Report::Listed(_) => Vec::new(),
        Report::Progress { finished_below, .. } => finished_below.clone(),
    });
    finished.collect()
}

#[test]
fn a_stopped_walk_ends_the_process() {
    let sudo = Sudo::that(RUN_IT);
    let (walk, reports) = measure(sudo.ask(Path::new("/")).unwrap());
    assert!(matches!(next(&reports), Some(Report::Listed(_))));
    assert!(sudo.runs());
    drop(walk);
    sudo.ends();
}

#[test]
fn rights_that_are_never_used_end_the_process() {
    let sudo = Sudo::that(RUN_IT);
    let granted = sudo.ask(Path::new("/")).unwrap();
    let pid = fs::read_to_string(sudo.dir.path().join("sudo.pid")).unwrap();
    drop(granted);
    let mut status = 0;
    let pid: i32 = pid.trim().parse().unwrap();
    assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
    sudo.ends();
}

#[test]
fn nothing_is_measured_without_rights() {
    for refuses in ["exit 1", "kill -INT $$", "echo garbage; exec cat"] {
        let sudo = Sudo::that(refuses);
        assert!(sudo.ask(Path::new("/")).is_none(), "{refuses}");
        assert!(!sudo.runs(), "{refuses}");
    }
    let missing = Path::new("/nowhere/sudo");
    assert!(ask(missing, Path::new(BURL), Path::new("/")).is_none());
}

#[test]
fn a_broken_stream_is_told_and_has_no_final_size() {
    let (_dir, root) = tree();
    let ready = r"printf '\001\000\000\000\000'";
    for breaks in [
        format!("{ready}; exit 0"),
        format!("{ready}; printf '\\377\\377\\377\\377xx'"),
        format!("{ready}; printf '\\003\\000\\000\\000xyz'; exec cat"),
        format!("{ready}; {ready}; exec cat"),
        "shift; \"$@\" | head -c 40".to_owned(),
    ] {
        let sudo = Sudo::that(&breaks);
        let (walk, reports) = measure(sudo.ask(&root).unwrap());
        assert_eq!(next(&reports), None, "{breaks}");
        drop(walk);
        assert!(reports.recv().is_err());
        sudo.ends();
    }
}

#[test]
fn the_process_ends_when_its_input_closes() {
    let home = TempDir::new().unwrap();
    let mut burl = Command::new(BURL)
        .args([MEASURE, "/"])
        .env("HOME", home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = burl.stdout.take().unwrap();
    output.read_exact(&mut [0; 100]).unwrap();
    assert!(burl.try_wait().unwrap().is_none());
    drop(burl.stdin.take());
    let start = Instant::now();
    let status = loop {
        match burl.try_wait().unwrap() {
            Some(status) => break status,
            None => thread::sleep(Duration::from_millis(5)),
        }
        assert!(start.elapsed() < Duration::from_secs(10), "it still runs");
    };
    assert_eq!(status.signal(), None);
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn it_takes_one_absolute_path_and_nothing_else() {
    for arguments in [&[][..], &["tmp"], &["/", "/"], &["--help"]] {
        let output = Command::new(BURL).arg(MEASURE).args(arguments).output();
        let output = output.unwrap();
        assert!(!output.status.success(), "{arguments:?}");
        assert!(output.stdout.is_empty(), "{arguments:?}");
    }
}
