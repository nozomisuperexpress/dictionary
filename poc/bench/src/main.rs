//! `dict-bench prepare <folder>` or `dict-bench <current|odict|sqlite> <folder>`

use dict_bench::{prepare, run, Kind};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = Path::new(&args[1]);
    let kind = match args[0].as_str() {
        "prepare" => return prepare(folder).unwrap(),
        "current" => Kind::Current,
        "odict" => Kind::Odict,
        "sqlite" => Kind::Sqlite,
        other => panic!("unknown: {other}"),
    };
    // With HOLD set, stay open after the searches so that memory can be
    // measured from outside.
    let calls = std::cell::Cell::new(0);
    let memory = || {
        calls.set(calls.get() + 1);
        if calls.get() == 2 && std::env::var("HOLD").is_ok() {
            std::thread::sleep(std::time::Duration::from_secs(8));
        }
        0.0
    };
    println!("{kind:?} {:?}", run(kind, folder, &memory).unwrap());
}
