use std::{env, fs, sync::mpsc, time::Instant};

use burl::{
    model::{Measure, Report},
    walk::Walk,
};

fn main() {
    let path = env::args().nth(1).expect("usage: walk <path>");
    let root = fs::canonicalize(path).expect("the path exists");
    let (send, reports) = mpsc::channel();
    let start = Instant::now();
    let _walk = Walk::start(root, move |report| {
        let _ = send.send((start.elapsed(), report));
    });

    let mut first_size = None;
    for (at, report) in reports {
        match report {
            Report::Listed(rows) => println!("listed      {at:>12.3?}  {} rows", rows.len()),
            Report::Progress { rows, total, .. } => {
                if first_size.is_none() && !rows.is_empty() {
                    first_size = Some(at);
                    println!("first size  {at:>12.3?}  {} rows", rows.len());
                }
                match total {
                    Measure::Counting(_) => {}
                    Measure::Final(size) => {
                        println!("end         {at:>12.3?}");
                        println!("total       {} bytes", size.bytes);
                        println!("unread      {} directories", size.unread_dirs);
                    }
                    Measure::NoAccess => println!("no access   {at:>12.3?}"),
                }
            }
        }
    }
}
