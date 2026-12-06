use std::{
    ffi::{OsStr, OsString},
    io::{self, BufReader, Read, Write},
    panic,
    path::{Path, PathBuf},
    process::{self, Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio},
    thread,
};

use serde::{Deserialize, Serialize};

use crate::{model::Report, walk::Walk};

/// The first argument of a `burl` that only measures. One absolute path must follow it.
pub const MEASURE: &str = "measure-for-burl";

const LONGEST_MESSAGE: u32 = 256 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
enum Message {
    Ready,
    Report(Report),
}

/// Measures the one directory in `arguments` and writes each report to the standard output.
///
/// It ends with the walk, or when its standard input closes. A process without administrator rights
/// cannot send it a signal, but the input closes however that process ends.
pub fn serve(mut arguments: impl Iterator<Item = OsString>) -> ExitCode {
    let path = match (arguments.next().map(PathBuf::from), arguments.next()) {
        (Some(path), None) if path.is_absolute() => path,
        _ => {
            eprintln!("{MEASURE} takes one absolute path");
            return ExitCode::FAILURE;
        }
    };
    panic::set_hook(Box::new(|_| process::exit(101)));
    if send(&Message::Ready).is_err() {
        return ExitCode::FAILURE;
    }
    let _walk = Walk::start(path, |report| {
        let ends = report.ends_walk();
        let sent = send(&Message::Report(report));
        if ends || sent.is_err() {
            process::exit(sent.is_err().into());
        }
    });
    let _ = io::copy(&mut io::stdin(), &mut io::sink());
    ExitCode::SUCCESS
}

/// A `burl` that has started with administrator rights and waits for someone to read its reports.
pub struct Granted {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

/// Lets `sudo` ask for the password on the terminal, and starts `burl` to measure `path`.
///
/// Returns when that `burl` runs, or `None` when `sudo` did not start it.
pub fn ask(sudo: &Path, burl: &Path, path: &Path) -> Option<Granted> {
    let mut child = Command::new(sudo)
        .args([OsStr::new("--"), burl.as_ref(), MEASURE.as_ref()])
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let input = child.stdin.take()?;
    let mut output = BufReader::new(child.stdout.take()?);
    if let Some(Message::Ready) = receive(&mut output) {
        return Some(Granted {
            child,
            input,
            output,
        });
    }
    drop((input, output));
    let _ = child.wait();
    None
}

/// A walk in another process. Dropping it ends that process.
pub struct AdministratorWalk {
    _input: ChildStdin,
}

impl Granted {
    /// Passes each report to `sink` on another thread, as [`Walk::start`] does.
    /// `None` is the last one when the reports stop before the end of the walk.
    pub fn measure(self, sink: impl Fn(Option<Report>) + Send + 'static) -> AdministratorWalk {
        let Granted {
            mut child,
            input,
            mut output,
        } = self;
        thread::spawn(move || {
            loop {
                let report = match receive(&mut output) {
                    Some(Message::Report(report)) => Some(report),
                    Some(Message::Ready) | None => None,
                };
                let ends = report.as_ref().is_none_or(Report::ends_walk);
                sink(report);
                if ends {
                    break;
                }
            }
            drop(output);
            let _ = child.wait();
        });
        AdministratorWalk { _input: input }
    }
}

fn send(message: &Message) -> io::Result<()> {
    let message = postcard::to_stdvec(message).map_err(io::Error::other)?;
    let length = u32::try_from(message.len()).map_err(io::Error::other)?;
    let mut output = io::stdout().lock();
    output.write_all(&length.to_le_bytes())?;
    output.write_all(&message)?;
    output.flush()
}

fn receive(output: &mut impl Read) -> Option<Message> {
    let mut length = [0; 4];
    output.read_exact(&mut length).ok()?;
    let length = u32::from_le_bytes(length);
    if length > LONGEST_MESSAGE {
        return None;
    }
    let mut message = Vec::new();
    output.take(length.into()).read_to_end(&mut message).ok()?;
    match postcard::take_from_bytes(&message).ok()? {
        (message, []) => Some(message),
        _ => None,
    }
}
