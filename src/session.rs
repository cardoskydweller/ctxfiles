// What decides the answer beside the instruction files: the config folder, the settings, the git repository, and the
// approval of the project.
use crate::glob::{Pattern, chars};
use serde_json::Value;
use std::cell::Cell;
use std::env;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Claude Code skips an instruction file that is larger.
const LARGEST: u64 = 4 * 1024 * 1024;
/// The largest settings file that this tool reads. `.claude.json` holds a part for each project, and can be large.
const LARGEST_JSON: u64 = 64 * 1024 * 1024;
/// The `claudeMdExcludes` of a project can come from a cloned repository, and all of its patterns together have two limits:
/// their size in bytes, where each pattern counts for some more, and the work to match them (`Pattern::matches`).
const PATTERN_BYTES: usize = 1024 * 1024;
const PATTERN_WORK: u64 = 1_000_000_000;
/// No system call takes a longer path.
const LONGEST_PATH: usize = 4096;

/// Where the files of the user and of the organization are.
pub struct Places {
    pub home: PathBuf,
    /// `CLAUDE_CONFIG_DIR`, when it is set.
    pub config: Option<PathBuf>,
    pub managed: PathBuf,
}

impl Places {
    pub fn from_env() -> Places {
        let managed = if cfg!(target_os = "macos") { "/Library/Application Support/ClaudeCode" } else { "/etc/claude-code" };
        Places {
            home: env::home_dir().filter(|h| h.is_absolute()).unwrap_or_else(|| "/".into()),
            config: env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()).map(PathBuf::from),
            managed: managed.into(),
        }
    }

    pub fn user_dir(&self) -> PathBuf {
        self.config.clone().unwrap_or_else(|| self.home.join(".claude"))
    }
}

/// Which files hold the project instructions: the setting `instructionFiles`.
#[derive(Clone, Copy, PartialEq)]
pub enum Files {
    ClaudeOrAgents,
    ClaudeAndAgents,
    Claude,
    ManagedOnly,
}

pub struct Session {
    /// The canonical folder that the session starts in.
    pub dir: PathBuf,
    /// The project approved external imports.
    pub approved: bool,
    pub files: Files,
    /// A pattern of `claudeMdExcludes` had no answer: it is too long, or a limit is reached.
    pub pattern_left_out: Cell<bool>,
    /// The patterns of the user and the organization.
    excludes: Vec<Pattern>,
    project_excludes: Vec<Pattern>,
    work: Cell<u64>,
    /// The main checkout and this worktree, when the worktree is a folder in the main checkout.
    nested_worktree: Option<(PathBuf, PathBuf)>,
}

impl Session {
    pub fn new(dir: PathBuf, places: &Places) -> Session {
        let root = dir.ancestors().find(|a| canon(&a.join(".git")).is_some()).unwrap_or(&dir).to_path_buf();
        let main = main_checkout(&root).unwrap_or_else(|| root.clone());

        let user = json(&places.user_dir().join("settings.json"));
        let mut managed = vec![json(&places.managed.join("managed-settings.json"))];
        managed.extend(drop_ins(&places.managed.join("managed-settings.d")).iter().map(|p| json(p)));
        let project = [
            json(&dir.join(".claude/settings.json")),
            json(&main.join(".claude/settings.local.json")),
            json(&dir.join(".claude/settings.local.json")),
        ];
        let all: Vec<&Value> = std::iter::once(&user).chain(&project).chain(&managed).collect();

        let config = places.config.clone().unwrap_or_else(|| places.home.clone()).join(".claude.json");
        let approved = json(&config)["projects"][main.to_string_lossy().as_ref()]["hasClaudeMdExternalIncludesApproved"] == true;
        let (excludes, left_out) = patterns([&user].into_iter().chain(&managed), usize::MAX);
        let (project_excludes, project_left_out) = patterns(project.iter(), PATTERN_BYTES);
        Session {
            approved,
            files: instruction_files(std::iter::once(&user).chain(&managed), &all),
            pattern_left_out: Cell::new(left_out || project_left_out),
            excludes,
            project_excludes,
            work: Cell::new(PATTERN_WORK),
            nested_worktree: (main != root && root.starts_with(&main)).then_some((main, root)),
            dir,
        }
    }

    /// `folder` belongs to the main checkout around this worktree: Claude Code skips its project files, because the
    /// worktree has its own copy of them.
    pub fn is_around_worktree(&self, folder: &Path) -> bool {
        self.nested_worktree.as_ref().is_some_and(|(main, root)| folder.starts_with(main) && !folder.starts_with(root))
    }

    /// A pattern of `claudeMdExcludes` matches the path. When the work for the project is gone, only the patterns that the
    /// project cannot write count.
    pub fn excluded(&self, path: &Path) -> bool {
        let path = chars(&path.to_string_lossy());
        if self.excludes.iter().any(|p| p.matches(&path, &mut u64::MAX.clone()) == Some(true)) {
            return true;
        }
        let mut work = self.work.get();
        let answer = self.project_excludes.iter().map(|p| p.matches(&path, &mut work)).find(|a| *a != Some(false));
        if answer == Some(None) {
            self.pattern_left_out.set(true);
            work = 0;
        }
        self.work.set(work);
        answer == Some(Some(true))
    }
}

/// The checkout whose `.git` folder this worktree uses, when git's own record of the worktree names `root`.
fn main_checkout(root: &Path) -> Option<PathBuf> {
    let link = read(&root.join(".git"), LARGEST)?;
    let git_dir = root.join(link.strip_prefix("gitdir:")?.trim());
    let common = canon(&git_dir.join(read(&git_dir.join("commondir"), LARGEST)?.trim()))?;
    let recorded = canon(Path::new(read(&git_dir.join("gitdir"), LARGEST)?.trim()))?;
    if recorded != canon(&root.join(".git"))? {
        return None;
    }
    if common.file_name()? == ".git" { common.parent().map(Path::to_path_buf) } else { Some(common) }
}

/// The ids of the plugin of Claude Code that reads `AGENTS.md`: the current one first.
const PLUGIN: [&str; 2] = ["cc-plugin-agents-md@builtin", "agents-md@builtin"];

/// `setting` is read from the settings that a project cannot write. `all` can turn the plugin off. A later one wins.
fn instruction_files<'a>(setting: impl Iterator<Item = &'a Value>, all: &[&Value]) -> Files {
    let enabled = all.iter().rev().find_map(|s| PLUGIN.iter().find_map(|id| s["enabledPlugins"][id].as_bool()));
    if enabled == Some(false) {
        return Files::Claude;
    }
    let value = setting.filter_map(|s| PLUGIN.iter().find_map(|id| s["pluginConfigs"][id]["options"]["instructionFiles"].as_str())).last();
    match value {
        Some("claude-md-and-agents-md") => Files::ClaudeAndAgents,
        Some("claude-md") => Files::Claude,
        Some("managed-only") => Files::ManagedOnly,
        _ => Files::ClaudeOrAgents,
    }
}

/// The patterns of one settings file, where a `\` is a `/`. Claude Code ignores a list that holds something else than text.
fn excludes(settings: &Value) -> Vec<String> {
    let list = settings["claudeMdExcludes"].as_array().map(Vec::as_slice).unwrap_or_default();
    list.iter().map(|p| p.as_str().map(|p| p.replace('\\', "/"))).collect::<Option<Vec<_>>>().unwrap_or_default()
}

/// The patterns of some settings files, each one also with its links followed, and if one was left out: it cannot be used, or it
/// is after the first `bytes`.
fn patterns<'a>(settings: impl Iterator<Item = &'a Value>, mut bytes: usize) -> (Vec<Pattern>, bool) {
    let (mut found, mut left_out) = (Vec::new(), false);
    for text in settings.flat_map(excludes) {
        let Some(left) = bytes.checked_sub(text.len() + 64) else { return (found, true) };
        bytes = left;
        for pattern in [Some(Pattern::new("", &text)), resolved(&text)].into_iter().flatten() {
            left_out |= pattern.is_none();
            found.extend(pattern);
        }
    }
    (found, left_out)
}

/// An absolute pattern with the links in its first folders followed: `/tmp/x/a*` is `/private/tmp/x/a*` on macOS. The outer
/// None: there is nothing to follow. Claude Code takes the folder of the text before the first sign, and the folder of
/// `/tmp/x/` is `/tmp`. So `/tmp/*` is only `/tmp/*`. For Claude Code, a pattern with `//` at its start is on a network, and
/// it does not follow it.
fn resolved(pattern: &str) -> Option<Option<Pattern>> {
    let text = &pattern[..pattern.find(['*', '?', '[', '{']).unwrap_or(pattern.len())];
    let absolute = pattern.starts_with('/') && !pattern.starts_with("//");
    let folder = &pattern[..text.trim_end_matches('/').rfind('/').filter(|&end| end > 0 && absolute)?];
    // Compared as texts: `/a//b` and `/a/./b` are the same `Path` as `/a/b`, but no path matches them as a pattern.
    let real = canon(&normal(Path::new(folder))).filter(|r| r.as_os_str() != folder)?;
    Some(Pattern::new(&real.to_string_lossy(), &pattern[folder.len()..]))
}

/// `*.json` of a drop-in folder, in alphabetical order and without the hidden files.
fn drop_ins(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.retain(|p| p.extension().is_some_and(|e| e == "json") && !p.file_name().unwrap_or_default().to_string_lossy().starts_with('.'));
    files.sort();
    files
}

fn json(path: &Path) -> Value {
    read(path, LARGEST_JSON).and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or_default()
}

/// The text of an instruction file, when Claude Code would read it too.
pub fn instructions(path: &Path) -> Option<String> {
    read(path, LARGEST)
}

/// The text of a regular file. To open a FIFO or a device could wait without an end, or do something.
fn read(path: &Path, largest: u64) -> Option<String> {
    let path = canon(path).filter(|p| p.is_file())?;
    let mut bytes = Vec::new();
    fs::File::open(path).ok()?.take(largest + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= largest).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// The real path, when the file is there and not on the network.
pub fn canon(path: &Path) -> Option<PathBuf> {
    if on_network(path) { None } else { fs::canonicalize(path).ok() }
}

/// `path` leads to a folder where the automounter gets files from another computer, itself or through a link. To look at
/// such a path already sends a request, so this function only reads links. Claude Code refuses such paths too.
pub fn on_network(path: &Path) -> bool {
    if path.as_os_str().len() > LONGEST_PATH {
        return false;
    }
    let mut links = 0;
    let mut at = PathBuf::new();
    let mut todo: Vec<PathBuf> = path.components().rev().map(|c| c.as_os_str().into()).collect();
    while let Some(part) = todo.pop() {
        if part == Path::new("..") {
            at.pop();
            continue;
        }
        at.push(part);
        if at.as_os_str().eq_ignore_ascii_case("/net") || at.as_os_str().eq_ignore_ascii_case("/network") {
            return true;
        }
        if let Ok(target) = fs::read_link(&at) {
            links += 1;
            if links > 40 {
                return false; // a loop, which no program can open
            }
            at.pop();
            todo.extend(target.components().rev().map(|c| PathBuf::from(c.as_os_str())));
        }
    }
    false
}

/// `path` without `.` and `..`, as text: a `..` after a link goes back over the link, as in Claude Code.
pub fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => drop(out.pop()),
            part => out.push(part),
        }
    }
    out
}

/// Claude Code loads nothing from the scratchpad of a session, or from a folder that has the same names:
/// `claude/<project>/<session id>/scratchpad`, `claude/s/<12 digits>/scratchpad` (also `claude-<number>`), and
/// `.artifact-work`.
pub fn in_scratchpad(path: &Path) -> bool {
    let names: Vec<String> = path.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let session_id = |s: &str| {
        let parts: Vec<&str> = s.split('-').collect();
        parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12]) && parts.concat().bytes().all(|b| b.is_ascii_hexdigit())
    };
    names.iter().any(|n| n == ".artifact-work")
        || names.windows(4).any(|w| {
            (w[0] == "claude" || w[0].strip_prefix("claude-").is_some_and(digits))
                && w[3] == "scratchpad"
                && (session_id(&w[2]) || (w[1] == "s" && w[2].len() == 12 && digits(&w[2])))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_folders_that_look_like_a_scratchpad() {
        let id = "11111111-2222-4333-8444-555555555555";
        for (path, want) in [
            ("/t/claude-501/s/123456789012/scratchpad/p/CLAUDE.md".to_string(), true),
            ("/t/claude/s/123456789012/scratchpad/CLAUDE.md".to_string(), true),
            (format!("/t/claude/-a-proj/{id}/scratchpad/CLAUDE.md"), true),
            ("/t/x/.artifact-work/CLAUDE.md".to_string(), true),
            ("/t/CLAUDE-501/s/123456789012/Scratchpad/CLAUDE.md".to_string(), true),
            ("/t/claude/proj/notasession/scratchpad/CLAUDE.md".to_string(), false),
            ("/t/xclaude/s/123456789012/scratchpad/CLAUDE.md".to_string(), false),
            ("/t/claude-x/s/123456789012/scratchpad/CLAUDE.md".to_string(), false),
            ("/t/claude-501/s/1234567890123/scratchpad/CLAUDE.md".to_string(), false),
            ("/t/claude-501/s/123456789012/other/CLAUDE.md".to_string(), false),
            ("/t/scratchpad/CLAUDE.md".to_string(), false),
        ] {
            assert_eq!(in_scratchpad(Path::new(&path)), want, "{path}");
        }
    }

    #[test]
    fn the_setting_for_the_instruction_files_has_two_ids_and_the_last_file_wins() {
        let set = |id: &str, value: &str| json!({"pluginConfigs": {id: {"options": {"instructionFiles": value}}}});
        let of = |s: &[Value]| instruction_files(s.iter(), &s.iter().collect::<Vec<_>>());
        assert!(of(&[Value::Null]) == Files::ClaudeOrAgents);
        assert!(of(&[set(PLUGIN[0], "nonsense")]) == Files::ClaudeOrAgents);
        assert!(of(&[set(PLUGIN[0], "claude-md")]) == Files::Claude);
        assert!(of(&[set(PLUGIN[1], "managed-only")]) == Files::ManagedOnly);
        assert!(of(&[set(PLUGIN[0], "claude-md"), set(PLUGIN[1], "claude-md-and-agents-md")]) == Files::ClaudeAndAgents);
        let mut both = set(PLUGIN[0], "claude-md");
        both["pluginConfigs"][PLUGIN[1]] = set(PLUGIN[1], "managed-only")["pluginConfigs"][PLUGIN[1]].clone();
        assert!(of(&[both]) == Files::Claude);
        assert!(of(&[set(PLUGIN[0], "managed-only"), json!({"enabledPlugins": {PLUGIN[1]: false}})]) == Files::Claude);
    }

    #[test]
    fn a_path_that_leads_to_the_network_is_found_without_a_look_at_it() {
        let dir = std::env::temp_dir().join(format!("ctxfiles-net-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        std::os::unix::fs::symlink("/net/host.example", dir.join("link")).unwrap();
        std::os::unix::fs::symlink("link", dir.join("again")).unwrap();
        std::os::unix::fs::symlink("loop", dir.join("loop")).unwrap();
        let found = ["link", "again/x.md", "x/../link", "loop", "x.md"].map(|p| on_network(&dir.join(p)));
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, [true, true, true, false, false]);
        for (path, want) in [("/net/h/x", true), ("//NET/h", true), ("/a/../Network/h", true), ("/nets/h", false), ("/a/net/h", false)] {
            assert_eq!(on_network(Path::new(path)), want, "{path}");
        }
        // To follow each folder of a path that no system call takes would need minutes for the longest import.
        assert!(!on_network(&Path::new("/net").join("a/".repeat(LONGEST_PATH))));
    }

    /// Each row is an answer of Claude Code 2.1.358.
    #[test]
    fn a_pattern_follows_the_links_of_its_first_folders() {
        let root = std::env::temp_dir().join(format!("ctxfiles-links-{}", std::process::id()));
        fs::create_dir_all(root.join("real/p(q)")).unwrap();
        std::os::unix::fs::symlink("real", root.join("link")).unwrap();
        let real = fs::canonicalize(&root).unwrap();
        let found: Vec<(&str, Vec<&str>)> = ["a.md", "a*.md", "*.md", "{a,b}.md", "(a|b).md", "p(q)/a*.md", "p(q)/*.md", "no/../a.md", "../real/a*.md"]
            .into_iter()
            .map(|pattern| {
                let (patterns, _) = patterns([&json!({"claudeMdExcludes": [real.join("link").join(pattern)]})].into_iter(), usize::MAX);
                let matches = |name: &&str| {
                    let path = chars(&real.join("real").join(name).to_string_lossy());
                    patterns.iter().any(|p| p.matches(&path, &mut u64::MAX.clone()) == Some(true))
                };
                (pattern, ["a.md", "b.md", "p(q)/a.md", "pq/a.md"].into_iter().filter(matches).collect())
            })
            .collect();
        // Without a link to follow, a folder is a pattern too.
        let signs = json!({"claudeMdExcludes": [real.join("real/p(q)/a*.md")]});
        assert_eq!(patterns([&signs].into_iter(), usize::MAX).0.len(), 1);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            found,
            [
                ("a.md", vec!["a.md"]),
                ("a*.md", vec!["a.md"]),
                ("*.md", vec![]), // the folder of the text `…/link/` is the one above
                ("{a,b}.md", vec![]),
                ("(a|b).md", vec!["a.md", "b.md"]),
                ("p(q)/a*.md", vec!["p(q)/a.md"]), // the folder is a text
                ("p(q)/*.md", vec!["pq/a.md"]),
                ("no/../a.md", vec!["a.md"]),
                ("../real/a*.md", vec!["a.md"]),
            ]
        );
    }

    #[test]
    fn the_patterns_of_a_project_cannot_stop_the_ones_of_the_user() {
        let set = |patterns: &[&str]| json!({"claudeMdExcludes": patterns});
        let slow = format!("/zz**[{}a]*.md", "b".repeat(10_000));
        let mut session = Session::new("/".into(), &Places { home: "/nothing".into(), config: None, managed: "/nothing".into() });
        session.excludes = patterns([&set(&["**/user.md"])].into_iter(), usize::MAX).0;
        session.project_excludes = patterns([&set(&["**/first.md", &slow, "**/last.md"])].into_iter(), PATTERN_BYTES).0;
        session.work.set(10_000);
        let excluded = |name: &str| session.excluded(&Path::new("/x").join(name));
        assert!(excluded("first.md") && !session.pattern_left_out.get());
        assert!(!excluded("last.md") && session.pattern_left_out.get());
        assert!(!excluded("first.md"), "the work is gone");
        assert!(excluded("user.md"));
        assert!(patterns([&set(&vec!["*"; 20_000])].into_iter(), PATTERN_BYTES).1, "very many small patterns");
        assert!(!patterns([&set(&vec!["*"; 20_000])].into_iter(), usize::MAX).1);
    }

    #[test]
    fn a_list_of_excludes_with_a_value_that_is_no_text_does_not_count() {
        assert_eq!(excludes(&json!({"claudeMdExcludes": ["**/a.md"]})), ["**/a.md"]);
        assert!(excludes(&json!({"claudeMdExcludes": ["**/a.md", 3]})).is_empty());
        assert!(excludes(&json!({"claudeMdExcludes": "**/a.md"})).is_empty());
    }
}
