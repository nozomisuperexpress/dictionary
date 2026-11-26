//! Command-line access to `.its` and `.chm` containers.
//!
//!     itsdump <container>                      print a report
//!     itsdump get <container> <name>           write one internal file to output
//!     itsdump check <container>                read every internal file
//!     itsdump search <container> <word> [<container>...]
//!                                              look a word up
//!     itsdump verify <container> <folder>      compare with files that another
//!                                              program extracted into <folder>

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use dict_core::article;
use dict_core::index::{search_all, Index};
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

/// Reads everything, which exercises every compressed interval.
fn check(container: &str) -> Result<bool, Box<dyn std::error::Error>> {
    let mut its = ItsFile::open(File::open(container)?)?;
    let mut entries: Vec<_> = its.entries().to_vec();
    entries.sort_by_key(|e| (e.section, e.offset));

    let (mut read, mut bytes, mut failed) = (0u64, 0u64, 0u64);
    for entry in entries.iter().filter(|e| !e.name.ends_with('/')) {
        match its.read(&entry.name, u64::MAX) {
            Ok(data) => {
                read += 1;
                bytes += data.len() as u64;
            }
            Err(error) => {
                failed += 1;
                if failed <= 20 {
                    println!("FAILED: {}: {error}", entry.name);
                }
            }
        }
    }
    println!("{read} files, {bytes} bytes read; {failed} failed");
    Ok(failed == 0)
}

/// Searches one or more dictionaries together, as the app does.
fn search(containers: &[&String], word: &str) -> Result<bool, Box<dyn std::error::Error>> {
    let mut files = Vec::new();
    let mut indexes = Vec::new();
    for container in containers {
        let mut its = ItsFile::open(File::open(container)?)?;
        indexes.push(Index::load(&mut its)?);
        files.push(its);
    }
    let all: Vec<&Index> = indexes.iter().collect();
    let (rows, total) = search_all(&all, word, 15);
    let headwords: usize = all.iter().map(|index| index.headwords.len()).sum();
    println!("{total} of {headwords} headwords match");
    for row in rows {
        println!("{}", row.word);
        for (which, id) in row.targets {
            match all[which].article(id) {
                Some(a) => {
                    let (page, _) = article::load(&mut files[which], &a.file)?;
                    println!(
                        "    [{which}] {} {id} {} -> {} ({} bytes)",
                        all[which].dictionary_name(id),
                        a.title,
                        a.file,
                        page.len()
                    );
                }
                None => println!("    {id} is missing from the catalog"),
            }
        }
    }
    Ok(total > 0)
}

fn run(args: &[String]) -> Result<bool, Box<dyn std::error::Error>> {
    match args {
        [container] => {
            let mut its = ItsFile::open(File::open(container)?)?;
            print!("{}", its.report());
            Ok(true)
        }
        [command, container, folder] if command == "verify" => verify(container, folder),
        [command, container] if command == "check" => check(container),
        [command, container, word, more @ ..] if command == "search" => {
            let containers: Vec<_> = std::iter::once(container).chain(more).collect();
            search(&containers, word)
        }
        [command, container, name] if command == "get" => {
            let mut its = ItsFile::open(File::open(container)?)?;
            std::io::stdout().write_all(&its.read(name, u64::MAX)?)?;
            Ok(true)
        }
        _ => Err(
            "usage: itsdump <container> | itsdump get <container> <name> | \
                  itsdump check <container> | \
                  itsdump search <container> <word> [<container>...] | itsdump verify <container> <folder>"
                .into(),
        ),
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
