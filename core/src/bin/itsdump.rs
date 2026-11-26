//! Command-line access to `.its` and `.chm` containers.
//!
//!     itsdump <container>                      print a report
//!     itsdump verify <container> <folder>      compare with files that another
//!                                              program extracted into <folder>

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use dict_core::its::ItsFile;

fn files_under(folder: &Path, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for item in fs::read_dir(folder)? {
        let path = item?.path();
        if path.is_dir() {
            files_under(&path, found)?;
        } else {
            found.push(path);
        }
    }
    Ok(())
}

fn verify(container: &str, folder: &str) -> Result<bool, Box<dyn std::error::Error>> {
    let mut its = ItsFile::open(File::open(container)?)?;
    let folder = Path::new(folder);
    let mut references = Vec::new();
    files_under(folder, &mut references)?;

    let (mut same, mut compressed, mut different, mut unmatched) = (0, 0, 0, 0);
    for path in references {
        let relative = path
            .strip_prefix(folder)?
            .to_string_lossy()
            .replace('\\', "/");
        let name = format!("/{relative}");
        let Some(entry) = its.find(&name).cloned() else {
            unmatched += 1;
            continue;
        };
        match its.read(&name, u64::MAX) {
            Ok(data) if data == fs::read(&path)? => {
                same += 1;
                if entry.section != 0 && entry.length > 0 {
                    compressed += 1;
                }
            }
            Ok(_) => {
                different += 1;
                println!("  DIFFERENT: {name}");
            }
            Err(error) => {
                different += 1;
                println!("  FAILED: {name}: {error}");
            }
        }
    }
    println!(
        "{container}: {same} identical ({compressed} of them compressed), \
         {different} wrong, {unmatched} names not matched"
    );
    Ok(different == 0 && same > 0)
}

fn run(args: &[String]) -> Result<bool, Box<dyn std::error::Error>> {
    match args {
        [container] => {
            let mut its = ItsFile::open(File::open(container)?)?;
            print!("{}", its.report());
            Ok(true)
        }
        [command, container, folder] if command == "verify" => verify(container, folder),
        _ => Err("usage: itsdump <container> | itsdump verify <container> <folder>".into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
