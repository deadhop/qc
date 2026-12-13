//! `qc`: quality gates for the deadhop repositories.

mod markdown;
mod prose;

use std::path::Path;
use std::process::{Command, ExitCode};

use globset::{Glob, GlobSet, GlobSetBuilder};
use serde::Serialize;

use prose::{band, pooled, score_text, Allow, Config, FileScore};

const USAGE: &str = "\
usage: qc prose [--json] [--all]          score the repository against qc.toml
       qc prose [--json] FILE...          score files and list every finding

Run from the repository root. Prints the pooled score and the files below
the clean band (80) with their findings; --all lists every file. Exits 1
when the pooled score or a file falls below the minimum in qc.toml.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if command != "prose" {
        eprintln!("{USAGE}");
        return ExitCode::from(if command == "--help" || command == "-h" {
            0
        } else {
            2
        });
    }
    let json = rest.iter().any(|a| a == "--json");
    let all = rest.iter().any(|a| a == "--all");
    let files: Vec<&String> = rest.iter().filter(|a| !a.starts_with("--")).collect();
    if let Some(unknown) = rest
        .iter()
        .find(|a| a.starts_with("--") && *a != "--json" && *a != "--all")
    {
        eprintln!("qc: unknown option {unknown}\n\n{USAGE}");
        return ExitCode::from(2);
    }
    let result = if files.is_empty() {
        gate(json, all)
    } else {
        report(&files, json)
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("qc: {e}");
            ExitCode::from(2)
        }
    }
}

/// Scores the given files, prints every finding, never fails on the score.
fn report(paths: &[&String], json: bool) -> Result<bool, String> {
    let mut scores = Vec::new();
    for path in paths {
        let source = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        scores.push(score_text(path, &source, &[]).0);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&scores).unwrap());
    } else {
        for s in &scores {
            print_file(s, true);
        }
    }
    Ok(true)
}

#[derive(Serialize)]
struct Gate<'a> {
    score: i32,
    band: &'static str,
    min_score: i32,
    file_min_score: Option<i32>,
    file_min_words: usize,
    words: usize,
    passed: bool,
    failures: &'a [String],
    files: &'a [FileScore],
}

/// Scores the repository's files against `qc.toml`.
fn gate(json: bool, all: bool) -> Result<bool, String> {
    let root = Path::new(".");
    let config = prose::load_config(root)?;
    let paths = select(&tracked_files()?, &config)?;
    let mut failures = Vec::new();
    for a in &config.allow {
        if !paths.contains(&a.path) {
            failures.push(format!(
                "qc.toml allows text in {}, which is not a scored file",
                a.path
            ));
        }
    }
    let mut scores = Vec::new();
    for path in &paths {
        let source = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        let allow: Vec<&Allow> = config.allow.iter().filter(|a| &a.path == path).collect();
        let (score, stale) = score_text(path, &source, &allow);
        failures.extend(stale);
        scores.push(score);
    }
    scores.sort_by(|a, b| a.score.cmp(&b.score).then(a.path.cmp(&b.path)));

    let score = pooled(&scores);
    let words: usize = scores.iter().map(|f| f.words).sum();
    if score < config.min_score {
        failures.push(format!(
            "pooled prose score {score} is below the minimum {}",
            config.min_score
        ));
    }
    if let Some(min) = config.file_min_score {
        for f in &scores {
            if f.words >= config.file_min_words && f.score < min {
                failures.push(format!(
                    "{}: score {} is below the file minimum {min}",
                    f.path, f.score
                ));
            }
        }
    }
    let passed = failures.is_empty();

    if json {
        let gate = Gate {
            score,
            band: band(score),
            min_score: config.min_score,
            file_min_score: config.file_min_score,
            file_min_words: config.file_min_words,
            words,
            passed,
            failures: &failures,
            files: &scores,
        };
        println!("{}", serde_json::to_string_pretty(&gate).unwrap());
        return Ok(passed);
    }

    let floor = config
        .file_min_score
        .map(|m| format!(", each file of {}+ words {m}", config.file_min_words))
        .unwrap_or_default();
    println!(
        "prose: {} files, {words} words, score {score} ({}); minimum {}{floor}\n",
        scores.len(),
        band(score),
        config.min_score
    );
    for f in &scores {
        if all || f.score < 80 {
            print_file(f, f.score < 80);
        }
    }
    let annotate = std::env::var_os("GITHUB_ACTIONS").is_some();
    for failure in &failures {
        if annotate {
            match failure.split_once(": score ") {
                Some((file, rest)) => println!("::error file={file},title=qc prose::score {rest}"),
                None => println!("::error title=qc prose::{failure}"),
            }
        } else {
            eprintln!("FAIL {failure}");
        }
    }
    if passed {
        println!("\nqc prose: passed");
    } else {
        eprintln!(
            "\nqc prose: failed. Rewrite the findings above (`qc prose FILE` lists them), \
             or, for a finding kept on purpose, add it to [[prose.allow]] in qc.toml with a reason."
        );
    }
    Ok(passed)
}

fn print_file(f: &FileScore, findings: bool) {
    println!("{:>4} {:>6}  {}", f.score, f.words, f.path);
    if findings {
        for v in &f.violations {
            let text = if v.match_text.is_empty() || v.match_text == v.rule {
                &v.context
            } else {
                &v.match_text
            };
            println!("            {}: {}", v.rule, text.replace('\n', " "));
        }
    }
}

/// Every file git would commit: tracked ones and untracked ones not ignored.
fn tracked_files() -> Result<Vec<String>, String> {
    let out = Command::new("git")
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .output()
        .map_err(|e| format!("git ls-files: {e}"))?;
    if !out.status.success() {
        return Err("git ls-files failed: run qc from a git checkout".into());
    }
    let mut files: Vec<String> = out
        .stdout
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .filter(|p| Path::new(p).is_file())
        .collect();
    files.sort();
    files.dedup();
    Ok(files)
}

fn globs(patterns: &[String]) -> Result<GlobSet, String> {
    let mut b = GlobSetBuilder::new();
    for p in patterns {
        b.add(Glob::new(p).map_err(|e| format!("qc.toml: {p}: {e}"))?);
    }
    b.build().map_err(|e| e.to_string())
}

fn select(files: &[String], config: &Config) -> Result<Vec<String>, String> {
    let include = globs(&config.include)?;
    let exclude = globs(&config.exclude)?;
    Ok(files
        .iter()
        .filter(|f| include.is_match(f) && !exclude.is_match(f))
        .cloned()
        .collect())
}
