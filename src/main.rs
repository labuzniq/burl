use std::{
    env,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

use burl::{access, administrator, runtime};

fn main() -> ExitCode {
    let mut arguments = env::args_os().skip(1);
    if arguments
        .next()
        .is_some_and(|first| first == administrator::MEASURE)
    {
        return administrator::serve(arguments);
    }
    if !access::granted() {
        let term_program = env::var("TERM_PROGRAM").ok();
        eprint!("{}", access::steps(term_program.as_deref()));
        return ExitCode::FAILURE;
    }
    if let Err(error) = runtime::run(Path::new("/usr/bin/sudo")) {
        let _ = writeln!(io::stderr(), "burl cannot use this terminal: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
