// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Makes the language pack of the reader (DEC-071): the 75 syntaxes of
//! syntect, plus the nine of `sources.tsv`, in syntect's own dump format, and
//! the notices of all of them, which the app installs.
//!
//! ```text
//! build-aux/syntax-pack/fetch.sh FOLDER
//! cargo run --release -- FOLDER PACK NOTICES
//! ```
//!
//! with `PACK` and `NOTICES` the two files of `crates/lectern-core/src/reader/`
//! (`syntaxes.packdump` and `syntaxes-notices.txt`). The pack is not
//! compressed: it loads in half a millisecond, and git compresses it anyway.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use syntect::dumps::dump_to_uncompressed_file;
use syntect::parsing::{SyntaxDefinition, SyntaxSet};

const SOURCES: &str = include_str!("../sources.tsv");

/// The one change to a file of the nine. `fancy-regex` has no subroutine call,
/// and the PowerShell syntax has one on the escape `` `u{...} ``, where
/// `\g<1>{1,5}` stands for the group `([0-9a-fA-F])` before it: the same set of
/// strings, written out. With `regex-onig` the file loads as it is. It is made
/// on the file as `fetch.sh` leaves it (its sum is checked there), and only if
/// the text is found exactly once.
const PATCHES: &[(&str, &str, &str)] = &[("PowerShell", r"0?\g<1>{1,5}", "0?[0-9a-fA-F]{1,5}")];

/// A row of `sources.tsv`.
struct Source<'a> {
    name: &'a str,
    /// The file to add to the pack; `None` for a row that only gives notices.
    file: Option<&'a str>,
    repository: &'a str,
    commit: &'a str,
    path: &'a str,
    license: &'a str,
    copyrights: Vec<&'a str>,
    note: &'a str,
}

fn sources() -> Result<Vec<Source<'static>>, String> {
    SOURCES
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|line| {
            let c: Vec<&str> = line.split('\t').collect();
            if c.len() != 9 {
                return Err(format!("sources.tsv: {} columns, not 9: {line}", c.len()));
            }
            Ok(Source {
                name: c[0],
                file: (c[1] != "-").then_some(c[1]),
                repository: c[2],
                commit: c[3],
                path: c[4],
                license: c[5],
                copyrights: c[6].split(" | ").filter(|s| *s != "-").collect(),
                note: c[8],
            })
        })
        .collect()
}

/// The notices of every syntax of the pack, from `sources.tsv`: whose it is,
/// where it comes from and under which license, whose text is installed beside
/// this file as `<license>.txt`.
fn notices(sources: &[Source]) -> Result<String, String> {
    let mut text = String::from(
        "Lectern colors the code of an article with the syntaxes below: the 75 that come\n\
         with the syntect library, and nine more that Lectern adds. Each has its own\n\
         license, in the file `<license>.txt` of this folder; the lines here are the\n\
         copyright notices that those licenses ask to keep. This file is made from\n\
         build-aux/syntax-pack/sources.tsv.\n",
    );
    for source in sources {
        let at = |e| format!("{}: {e}", source.name);
        write!(
            text,
            "\n== {} ==\nFrom: https://github.com/{}, commit {}, {}\nLicense: {} ({}.txt)\n",
            source.name, source.repository, source.commit, source.path, source.license, source.license
        )
        .map_err(at)?;
        for line in &source.copyrights {
            writeln!(text, "{line}").map_err(at)?;
        }
        if source.note != "-" {
            writeln!(text, "Note: {}", source.note).map_err(at)?;
        }
    }
    Ok(text)
}

fn run(folder: &Path, pack: &Path, notices_out: &Path) -> Result<(), String> {
    let sources = sources()?;
    let mut builder = SyntaxSet::load_defaults_newlines().into_builder();
    let mut added = 0;
    for source in &sources {
        let (name, Some(file)) = (source.name, source.file) else {
            continue;
        };
        let mut text =
            fs::read_to_string(folder.join(file)).map_err(|e| format!("{name}: {file}: {e}"))?;
        for (patched, from, to) in PATCHES {
            if *patched == name {
                if text.matches(from).count() != 1 {
                    return Err(format!("{name}: the text to patch is not there once"));
                }
                text = text.replace(from, to);
            }
        }
        let definition = SyntaxDefinition::load_from_str(&text, true, None)
            .map_err(|e| format!("{name}: {e}"))?;
        builder.add(definition);
        added += 1;
    }
    let set = builder.build();
    dump_to_uncompressed_file(&set, pack).map_err(|e| format!("{}: {e}", pack.display()))?;
    fs::write(notices_out, notices(&sources)?)
        .map_err(|e| format!("{}: {e}", notices_out.display()))?;
    println!(
        "{} syntaxes ({added} added) in {}, notices in {}",
        set.syntaxes().len(),
        pack.display(),
        notices_out.display()
    );
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 4 {
        eprintln!("usage: syntax-pack FOLDER PACK NOTICES");
        return ExitCode::from(2);
    }
    match run(Path::new(&args[1]), Path::new(&args[2]), Path::new(&args[3])) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
