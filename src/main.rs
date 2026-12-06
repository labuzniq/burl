use std::{
    env,
    io::{self, Write},
    process::ExitCode,
};

use burl::{access, runtime};

fn main() -> ExitCode {
    if !access::granted() {
        let term_program = env::var("TERM_PROGRAM").ok();
        eprint!("{}", access::steps(term_program.as_deref()));
        return ExitCode::FAILURE;
    }
    if let Err(error) = runtime::run() {
        let _ = writeln!(io::stderr(), "burl cannot use this terminal: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
