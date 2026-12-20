// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The language pack of the reader (DEC-071, TAR-087): the 75 syntaxes of
//! syntect and nine more, made by `build-aux/syntax-pack/`. The test loads the
//! committed pack the way the app does and highlights a sample of each new
//! language, so that it fails at once if the pack and the `syntect` of the app
//! drift apart (a new version of `syntect`, or of its dump format).

use syntect::dumps::from_uncompressed_data;
use syntect::html::{ClassStyle, ClassedHTMLGenerator};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

const PACK: &[u8] = include_bytes!("../src/reader/syntaxes.packdump");

/// One language: the token the app finds it by (the info string of a fence),
/// a sample, and words of the sample that must come out inside a span with a
/// class (`hl-`), which only a working syntax gives them.
struct Sample {
    token: &'static str,
    code: &'static str,
    colored: &'static [&'static str],
}

const NEW: &[Sample] = &[
    Sample {
        token: "typescript",
        code: "interface Article { id: number; title?: string }\n\
               export async function load(id: number): Promise<Article> {\n\
               \x20   const url = `/articles/${id}`; // fetch it\n\
               \x20   return fetch(url).then((r) => r.json());\n}\n",
        colored: &["interface", "number", "export", "async", "function", "const", "return"],
    },
    Sample {
        token: "tsx",
        code: "import React from 'react';\n\
               export const Title = (props: { text: string }) => {\n\
               \x20   return <h1 className=\"title\">{props.text}</h1>;\n};\n",
        colored: &["import", "export", "const", "return", "h1", "className"],
    },
    Sample {
        token: "toml",
        code: "# the package\n[package]\nname = \"lectern\"\nversion = \"0.1.0\"\nwidth = 62\n\
               enabled = true\n",
        colored: &["package", "name", "62", "true"],
    },
    Sample {
        token: "scss",
        code: "@use 'sass:math';\n$measure: 62ch;\n.reader {\n  max-width: $measure;\n  \
               color: #3a6ea5;\n  &:hover { margin: 0 auto; }\n}\n",
        colored: &["use", "62", "ch", "3a6ea5", "max-width", "margin"],
    },
    Sample {
        token: "kotlin",
        code: "package app.lectern\n\n// the reader\nclass Article(val id: Int, var title: String?) {\n\
               \x20   fun show(): String = \"Title: $title\"\n}\n\
               fun main() { println(Article(1, \"x\").show()) }\n",
        colored: &["package", "class", "val", "var", "fun", "Int"],
    },
    Sample {
        token: "swift",
        code: "import Foundation\n\
               // the reader\nstruct Article {\n    let id: Int\n    var title: String?\n\
               \x20   func show() -> String { return \"Title\" }\n}\n",
        colored: &["import", "struct", "let", "var", "func", "return"],
    },
    Sample {
        token: "dockerfile",
        code: "FROM rust:1.100 AS build\nWORKDIR /app\nCOPY . .\n# build it\n\
               RUN cargo build --release\nEXPOSE 8080\nCMD [\"./lectern\"]\n",
        colored: &["FROM", "AS", "WORKDIR", "COPY", "RUN", "EXPOSE", "CMD"],
    },
    Sample {
        token: "powershell",
        code: "# the reader\nfunction Get-Article {\n    param([int]$Id, [string]$Title)\n\
               \x20   $url = \"https://example.org/$Id\"\n    if ($Id -gt 10) { return $url }\n\
               \x20   foreach ($i in 1..3) { Write-Host \"`u{1F600} $i\" }\n}\n",
        colored: &["function", "param", "if", "return", "foreach", "-gt"],
    },
];

/// Some of the 75 of syntect, which the pack must keep.
const KEPT: &[Sample] = &[
    Sample {
        token: "rust",
        code: "fn main() {\n    let width = 62; // measure\n}\n",
        colored: &["fn", "let", "62"],
    },
    Sample {
        token: "python",
        code: "def show(title):\n    return f\"{title}\"\n",
        colored: &["def", "return"],
    },
    Sample {
        token: "js",
        code: "const width = 62;\nfunction show() { return width; }\n",
        colored: &["const", "function", "return"],
    },
    Sample {
        token: "sql",
        code: "SELECT id, title FROM articles WHERE id = 1;\n",
        colored: &["SELECT", "FROM", "WHERE"],
    },
];

type Outcome<T> = Result<T, String>;

fn pack() -> Outcome<SyntaxSet> {
    from_uncompressed_data(PACK).map_err(|e| format!("the committed pack does not load: {e}"))
}

fn highlight(set: &SyntaxSet, sample: &Sample) -> Outcome<String> {
    let syntax = set
        .find_syntax_by_token(sample.token)
        .ok_or_else(|| format!("no syntax for `{}`", sample.token))?;
    let mut generator = ClassedHTMLGenerator::new_with_class_style(
        syntax,
        set,
        ClassStyle::SpacedPrefixed { prefix: "hl-" },
    );
    for line in LinesWithEndings::from(sample.code) {
        generator
            .parse_html_for_line_which_includes_newline(line)
            .map_err(|e| format!("{}: a line does not parse: {e}", sample.token))?;
    }
    Ok(generator.finalize())
}

/// Whether `word` stands as the whole text of a span that has a `hl-` class
/// (some syntaxes take the space after a keyword into it).
fn is_colored(html: &str, word: &str) -> bool {
    [format!(">{word}</span>"), format!(">{word} </span>")]
        .iter()
        .any(|closed| {
            html.match_indices(closed.as_str()).any(|(at, _)| {
                html[..at]
                    .rfind("<span ")
                    .is_some_and(|open| html[open..].starts_with("<span class=\"hl-"))
            })
        })
}

fn check(set: &SyntaxSet, samples: &[Sample]) -> Outcome<()> {
    for sample in samples {
        let html = highlight(set, sample)?;
        let plain: Vec<&&str> = sample
            .colored
            .iter()
            .filter(|word| !is_colored(&html, word))
            .collect();
        assert!(
            plain.is_empty(),
            "{}: not colored: {plain:?}\n{html}",
            sample.token
        );
    }
    Ok(())
}

#[test]
fn the_pack_has_the_75_of_syntect_and_the_nine_more() -> Outcome<()> {
    assert_eq!(pack()?.syntaxes().len(), 84);
    Ok(())
}

#[test]
fn each_of_the_nine_new_languages_is_colored() -> Outcome<()> {
    check(&pack()?, NEW)
}

#[test]
fn the_languages_of_syntect_are_still_there() -> Outcome<()> {
    check(&pack()?, KEPT)
}

#[test]
fn a_fence_names_its_language_by_the_token_and_by_the_extension() -> Outcome<()> {
    let set = pack()?;
    // The app takes the language from the info string of the fence and asks
    // for it by token: Markdown embeds none of them by itself.
    for token in [
        "typescript",
        "ts",
        "tsx",
        "toml",
        "scss",
        "sass",
        "kotlin",
        "kt",
        "swift",
        "dockerfile",
        "powershell",
        "ps1",
    ] {
        assert!(set.find_syntax_by_token(token).is_some(), "{token}");
    }
    Ok(())
}

#[test]
fn powershell_keeps_its_unicode_escape_after_the_patch() -> Outcome<()> {
    // The one line of the PowerShell syntax that `fancy-regex` could not load as
    // it was: the escape `u{...}` of a string.
    let set = pack()?;
    let html = highlight(
        &set,
        &Sample {
            token: "powershell",
            code: "\"a`u{1F600}b\"\n",
            colored: &[],
        },
    )?;
    assert!(html.contains("hl-constant"), "{html}");
    Ok(())
}

/// The manifest of the pack, the notices that the package installs and the
/// install list: the three must say the same of every syntax.
const SOURCES: &str = include_str!("../../../build-aux/syntax-pack/sources.tsv");
const NOTICES: &str = include_str!("../src/reader/syntaxes-notices.txt");
const MESON: &str = include_str!("../../../meson.build");

#[test]
fn every_syntax_of_the_manifest_has_its_notice_and_its_license_is_installed() -> Outcome<()> {
    let rows: Vec<Vec<&str>> = SOURCES
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| l.split('\t').collect())
        .collect();
    // The nine of the pack, the rest of syntect's 75, and the three of them that
    // have a license of their own
    let names: Vec<&str> = rows.iter().map(|r| r[0]).collect();
    for wanted in ["TypeScript", "PowerShell", "YAML", "Rust", "C#"] {
        assert!(
            names.contains(&wanted),
            "the manifest has no row for {wanted}"
        );
    }
    assert_eq!(rows.iter().filter(|r| r[1] != "-").count(), 9);

    for row in rows {
        assert_eq!(row.len(), 9, "{}: the columns", row[0]);
        let (name, commit, license) = (row[0], row[3], row[5]);
        let heading = format!("\n== {name} ==\n");
        let start = NOTICES
            .find(&heading)
            .ok_or_else(|| format!("{name}: no notice in syntaxes-notices.txt"))?;
        let section = &NOTICES[start + heading.len()..];
        let section = section.split("\n== ").next().unwrap_or(section);
        assert!(section.contains(commit), "{name}: its commit");
        assert!(
            section.contains(&format!("License: {license} ({license}.txt)")),
            "{name}: its license"
        );
        for line in row[6].split(" | ").filter(|l| *l != "-") {
            assert!(section.contains(line), "{name}: the notice `{line}`");
        }
        // The text of the license travels with the notice
        assert!(
            MESON.contains(&format!("'LICENSES/{license}.txt'")),
            "{name}: LICENSES/{license}.txt is not in the install list of meson.build"
        );
    }
    assert!(
        MESON.contains("syntaxes-notices.txt'"),
        "the notices are not in the install list of meson.build"
    );
    Ok(())
}
