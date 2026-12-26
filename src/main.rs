// ctxfiles: the instruction files that a Claude Code session started in a directory loads, computed from the file system,
// the settings and `.claude.json`, with no model call.
mod frontmatter;
mod glob;
mod markdown;
mod scan;
mod session;

use scan::Status;
use serde_json::{Value, json};
use session::{Places, Session};
use std::env;
use std::fs;
use std::path::Path;
use std::process::ExitCode;
use toolcrates_escape as escape;

const USAGE: &str = "usage: ctxfiles [<dir>] [--grep <text>] [--json]
  The instruction files that a Claude Code session started in <dir> (default .) loads, in order:
  the managed CLAUDE.md, the user's CLAUDE.md and rules/, then for each folder from the top down to <dir>
  CLAUDE.md, .claude/CLAUDE.md, .claude/rules/**/*.md, CLAUDE.local.md, AGENTS.md and .claude/AGENTS.md,
  and the @imports in them.
  status: loaded
          | paths-only (a rules file with paths: frontmatter, loaded when matching files are read)
          | blocked-import (outside <dir>, and the project has not approved external imports)
          | blocked-symlink (a rules symlink whose target is outside <dir>)
          | excluded (the setting claudeMdExcludes)
          | not-read (the file is there, and Claude Code does not load it: the README says when)
          | missing (an @ word that names no file)
  --grep <text>  the lines of loaded files that hold <text> (case-insensitive); exit 1 when none do
  --json         one object: dir, external_imports_approved, files[], matches[]
  --version      the version, its commit, and if a newer release exists";

// A file name, an import word and a line come from other people: each goes to the terminal through `escape`.
fn show(path: &Path, home: &Path) -> String {
    escape::text(&match path.strip_prefix(home) {
        Ok(rest) if home.parent().is_some() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    })
}

fn wrong(message: &str) -> ExitCode {
    eprintln!("ctxfiles: {}\n{USAGE}", escape::text(message));
    ExitCode::from(2)
}

fn main() -> ExitCode {
    // `ctxfiles … | head`: the first print after head quits panics. Say nothing for that one panic; it still unwinds,
    // so every cleanup runs (restoring SIGPIPE's default would end the process before them).
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !info.to_string().contains("failed printing to stdout") {
            default_hook(info)
        }
    }));
    let mut dir = None;
    let mut grep = None;
    let mut as_json = false;
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_string_lossy().as_ref() {
            "--version" | "-V" => {
                // The notice reads a cache file only: no network, no subprocess.
                let notice = toolmanifest::notice("ctxfiles", env!("CARGO_PKG_VERSION")).map_or(String::new(), |n| format!(" ({n})"));
                println!(
                    "ctxfiles {} ({}, built {}){notice}",
                    env!("CARGO_PKG_VERSION"),
                    option_env!("CTXFILES_BUILD_SHA").unwrap_or("unknown sha"),
                    option_env!("CTXFILES_BUILD_DATE").unwrap_or("unknown date")
                );
                return ExitCode::SUCCESS;
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--json" => as_json = true,
            "--grep" => match args.next() {
                Some(text) => grep = Some(text.to_string_lossy().to_lowercase()),
                None => return wrong("--grep needs a text"),
            },
            option if option.starts_with('-') => return wrong(&format!("unknown option {option}")),
            _ if dir.is_none() => dir = Some(arg),
            _ => return wrong("one directory only"),
        }
    }
    let dir = match fs::canonicalize(dir.unwrap_or_else(|| ".".into())) {
        Ok(d) if d.is_dir() => d,
        _ => {
            eprintln!("ctxfiles: not a directory");
            return ExitCode::from(2);
        }
    };
    let places = Places::from_env();
    let session = Session::new(dir, &places);
    let entries = scan::scan(&session, &places);
    if session.pattern_left_out.get() {
        eprintln!("ctxfiles: a pattern in claudeMdExcludes is too long, or takes too much work. A file that it matches can show as loaded.");
    }

    let mut matches = Vec::new();
    if let Some(needle) = &grep {
        for e in entries.iter().filter(|e| e.status == Status::Loaded) {
            matches.extend(e.text.lines().enumerate().filter(|(_, l)| l.to_lowercase().contains(needle)).map(|(n, l)| (&e.path, n + 1, l)));
        }
    }

    if as_json {
        let files: Vec<Value> = entries
            .iter()
            .map(|e| json!({"status": e.status.label(), "kind": e.kind, "path": e.path.to_string_lossy(), "via": e.via.as_ref().map(|v| v.to_string_lossy())}))
            .collect();
        let found: Vec<Value> = matches.iter().map(|(p, n, l)| json!({"path": p.to_string_lossy(), "line": n, "text": l})).collect();
        let out =
            json!({"dir": session.dir.to_string_lossy(), "external_imports_approved": session.approved, "files": files, "matches": found});
        println!("{}", escape::json(&format!("{out:#}")));
    } else if grep.is_some() {
        for (p, n, l) in &matches {
            println!("{}:{n}: {}", show(p, &places.home), escape::text(l.trim()));
        }
    } else {
        let approved = if session.approved { "approved" } else { "not approved" };
        println!("dir {}  (external imports {approved})", show(&session.dir, &places.home));
        for e in &entries {
            let via = e.via.as_ref().map(|v| format!("  ← {}", show(v, &places.home))).unwrap_or_default();
            println!("{:<15} {:<17} {}{via}", e.status.label(), e.kind, show(&e.path, &places.home));
        }
    }
    if grep.is_some() && matches.is_empty() { ExitCode::from(1) } else { ExitCode::SUCCESS }
}
