// Each load rule once, on a scratch tree, through the real binary. The author's oracle compares the same rules with
// Claude Code itself.
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

const SCOPED: &str = "---\npaths:\n  - \"src/**/*.ts\"\n---\nscoped\n";

/// `home/` is the home folder, and the session starts in `top/proj/`.
struct Tree(PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Tree {
    /// A file without a text gets its own path as text.
    fn new(files: &[(&str, &str)]) -> Tree {
        let dir = std::env::temp_dir().join(format!("ctxfiles-e2e-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        fs::create_dir_all(dir.join("top/proj")).unwrap();
        fs::create_dir(dir.join("home")).unwrap();
        let tree = Tree(fs::canonicalize(dir).unwrap());
        for (path, text) in files {
            tree.write(path, if text.is_empty() { path } else { text });
        }
        tree
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn link(&self, target: &str, path: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(target, path).unwrap();
    }

    fn approve(&self, project: &str, file: &str) {
        let key = self.0.join(project).to_string_lossy().to_string();
        self.write(file, &json!({"projects": {key: {"hasClaudeMdExternalIncludesApproved": true}}}).to_string());
    }

    fn command(&self, dir: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ctxfiles"));
        command.arg(self.0.join(dir)).env("HOME", self.0.join("home")).env_remove("CLAUDE_CONFIG_DIR");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command("top/proj").args(args).output().unwrap()
    }

    /// `<status> <path>` for each file of the tree, in order.
    fn rows_of(&self, command: &mut Command) -> Vec<String> {
        let out: Value = serde_json::from_slice(&command.arg("--json").output().unwrap().stdout).unwrap();
        let row = |f: &Value| {
            let path = PathBuf::from(f["path"].as_str().unwrap());
            Some(format!("{} {}", f["status"].as_str().unwrap(), path.strip_prefix(&self.0).ok()?.display()))
        };
        out["files"].as_array().unwrap().iter().filter_map(row).collect()
    }

    fn rows(&self) -> Vec<String> {
        self.rows_of(&mut self.command("top/proj"))
    }
}

#[test]
fn the_walk_goes_from_the_user_down_to_the_directory() {
    let t = Tree::new(&[
        ("home/.claude/CLAUDE.md", "@u.md"),
        ("home/.claude/u.md", ""),
        ("home/.claude/rules/sub/r.md", ""),
        ("top/CLAUDE.md", ""),
        ("top/.claude/CLAUDE.md", ""),
        ("top/.claude/rules/r.md", ""),
        ("top/CLAUDE.local.md", ""),
        ("top/proj/CLAUDE.md", "@a.md @CLAUDE.md"),
        ("top/proj/a.md", ""),
        ("top/proj/.claude/rules/scoped.md", &format!("\u{feff}{SCOPED}")),
        ("top/proj/.claude/rules/notes.txt", ""),
        ("top/proj/sub/CLAUDE.md", ""),
    ]);
    assert_eq!(
        t.rows(),
        [
            "loaded home/.claude/CLAUDE.md",
            "loaded home/.claude/u.md",
            "loaded home/.claude/rules/sub/r.md",
            "loaded top/CLAUDE.md",
            "loaded top/.claude/CLAUDE.md",
            "loaded top/.claude/rules/r.md",
            "loaded top/CLAUDE.local.md",
            "loaded top/proj/CLAUDE.md",
            "loaded top/proj/a.md",
            "paths-only top/proj/.claude/rules/scoped.md",
        ]
    );
}

#[test]
fn claude_config_dir_replaces_the_folder_in_home() {
    let t = Tree::new(&[
        ("home/.claude/CLAUDE.md", ""),
        ("home/.claude/rules/r.md", ""),
        ("home/p/CLAUDE.md", "@../../x.md"),
        ("x.md", ""),
        ("cfg/CLAUDE.md", ""),
        ("cfg/rules/r.md", ""),
    ]);
    t.approve("home/p", "home/.claude.json");
    assert_eq!(
        t.rows_of(&mut t.command("home/p")),
        ["loaded home/.claude/CLAUDE.md", "loaded home/.claude/rules/r.md", "loaded home/p/CLAUDE.md", "loaded x.md"]
    );
    let other = || t.rows_of(t.command("home/p").env("CLAUDE_CONFIG_DIR", t.0.join("cfg")));
    assert_eq!(
        other(),
        [
            "loaded cfg/CLAUDE.md",
            "loaded cfg/rules/r.md",
            "not-read home/.claude/CLAUDE.md",
            "not-read home/.claude/rules/r.md",
            "loaded home/p/CLAUDE.md",
            "blocked-import x.md"
        ]
    );
    t.approve("home/p", "cfg/.claude.json");
    assert_eq!(other().last().unwrap(), "loaded x.md");
}

#[test]
fn only_the_project_needs_an_approval_for_an_import_from_outside() {
    let t = Tree::new(&[
        ("home/.claude/CLAUDE.md", "@../../mine.md"),
        ("mine.md", ""),
        ("top/CLAUDE.md", "@beside.md"),
        ("top/beside.md", ""),
        ("top/proj/CLAUDE.md", "@docs/../../beside.md"),
    ]);
    let rows = |beside: &str| {
        let beside = format!("{beside} top/beside.md");
        ["loaded home/.claude/CLAUDE.md", "loaded mine.md", "loaded top/CLAUDE.md", &beside, "loaded top/proj/CLAUDE.md"].map(String::from)
    };
    assert_eq!(t.rows(), rows("blocked-import"));
    t.approve("top/proj", "home/.claude.json");
    assert_eq!(t.rows(), rows("loaded"));
}

#[test]
fn an_import_through_a_link_to_a_file_outside_needs_an_approval() {
    let t = Tree::new(&[("top/proj/CLAUDE.md", "@l.md"), ("top/beside.md", "")]);
    t.link("../beside.md", "top/proj/l.md");
    assert_eq!(t.rows(), ["loaded top/proj/CLAUDE.md", "blocked-import top/proj/l.md"]);
}

/// The files that `git worktree add` makes for a worktree at `at` of the checkout `main`.
fn worktree(t: &Tree, at: &str) {
    t.write(&format!("{at}/.git"), &format!("gitdir: {}\n", t.0.join("main/.git/worktrees/w").display()));
    t.write("main/.git/worktrees/w/commondir", "../..\n");
    t.write("main/.git/worktrees/w/gitdir", &format!("{}\n", t.0.join(at).join(".git").display()));
}

#[test]
fn a_worktree_uses_the_approval_of_its_main_checkout() {
    let t = Tree::new(&[("wt/CLAUDE.md", "@../x.md"), ("x.md", ""), ("other/.git", "")]);
    worktree(&t, "wt");
    t.approve("main", "home/.claude.json");
    assert_eq!(t.rows_of(&mut t.command("wt")), ["loaded wt/CLAUDE.md", "loaded x.md"]);
    t.write("main/.claude/settings.local.json", r#"{"claudeMdExcludes": ["**/x.md"]}"#);
    assert_eq!(t.rows_of(&mut t.command("wt")), ["loaded wt/CLAUDE.md", "excluded x.md"]);
    fs::remove_file(t.0.join("main/.claude/settings.local.json")).unwrap();
    // A cloned repository can hold a `.git` file that names a checkout with an approval. Git's own record decides.
    t.write("main/.git/worktrees/w/gitdir", &format!("{}\n", t.0.join("other/.git").display()));
    assert_eq!(t.rows_of(&mut t.command("wt")), ["loaded wt/CLAUDE.md", "blocked-import x.md"]);
}

#[test]
fn a_worktree_in_its_main_checkout_skips_the_files_around_it() {
    let t = Tree::new(&[
        ("CLAUDE.md", ""),
        ("main/CLAUDE.md", ""),
        ("main/.claude/rules/r.md", ""),
        ("main/CLAUDE.local.md", ""),
        ("main/wt/CLAUDE.md", ""),
    ]);
    worktree(&t, "main/wt");
    assert_eq!(
        t.rows_of(&mut t.command("main/wt")),
        [
            "loaded CLAUDE.md",
            "not-read main/CLAUDE.md",
            "not-read main/.claude/rules/r.md",
            "loaded main/CLAUDE.local.md",
            "loaded main/wt/CLAUDE.md"
        ]
    );
}

#[test]
fn imports_go_four_hops_deep() {
    let t = Tree::new(&[
        ("top/proj/CLAUDE.md", "@1.md"),
        ("top/proj/1.md", "@2.md"),
        ("top/proj/2.md", "@3.md"),
        ("top/proj/3.md", "@4.md"),
        ("top/proj/4.md", "@5.md"),
        ("top/proj/5.md", ""),
    ]);
    let four = ["CLAUDE.md", "1.md", "2.md", "3.md", "4.md"].map(|f| format!("loaded top/proj/{f}"));
    assert_eq!(t.rows()[..5], four);
    assert_eq!(t.rows()[5..], ["not-read top/proj/5.md"]);
    t.write("top/proj/CLAUDE.local.md", "@5.md");
    assert_eq!(t.rows()[5..], ["loaded top/proj/CLAUDE.local.md", "loaded top/proj/5.md"]);
}

#[test]
fn an_import_starts_at_the_real_folder_of_its_file() {
    let t = Tree::new(&[
        ("top/proj/CLAUDE.md", "@l.md @gone.md @dir `@code.md` @a.png"),
        ("top/proj/docs/m.md", "@n.md"),
        ("top/proj/docs/n.md", ""),
        ("top/proj/dir/x.md", ""),
        ("top/proj/code.md", ""),
        ("top/proj/a.png", ""),
    ]);
    t.link("docs/m.md", "top/proj/l.md");
    assert_eq!(
        t.rows(),
        [
            "loaded top/proj/CLAUDE.md",
            "loaded top/proj/l.md",
            "loaded top/proj/docs/n.md",
            "missing top/proj/gone.md",
            "missing top/proj/dir",
            "not-read top/proj/a.png"
        ]
    );
}

#[test]
fn a_code_span_in_a_list_item_imports_a_file_that_is_there() {
    let t = Tree::new(&[
        ("top/proj/CLAUDE.md", "- `see @a.md first` `@b.md` `npm i @scope/package -g` @gone.md\n"),
        ("top/proj/a.md", ""),
        ("top/proj/b.md", ""),
    ]);
    assert_eq!(t.rows(), ["loaded top/proj/CLAUDE.md", "loaded top/proj/a.md", "missing top/proj/gone.md"]);
}

#[test]
fn a_rules_link_that_leads_outside_needs_the_approval() {
    let t = Tree::new(&[("top/o.md", ""), ("top/scoped.md", SCOPED), ("top/od/d.md", ""), ("top/proj/in.md", "")]);
    t.link("../../../../o.md", "top/proj/.claude/rules/1/o.md");
    t.link("../../../../scoped.md", "top/proj/.claude/rules/2/s.md");
    t.link("../../../../od", "top/proj/.claude/rules/3/od");
    t.link("../../../in.md", "top/proj/.claude/rules/4/in.md");
    t.link("..", "top/proj/.claude/rules/4/loop");
    // The file system gives the order of the rules, so the test does not compare it.
    let sorted = || {
        let mut rows = t.rows();
        rows.iter_mut().for_each(|r| *r = r.replace("top/proj/.claude/rules/", ""));
        rows.sort();
        rows
    };
    let blocked = sorted();
    assert_eq!(blocked[..3], ["blocked-symlink 1/o.md", "blocked-symlink 2/s.md", "blocked-symlink 3/od"]);
    assert!(blocked.len() == 4 && blocked[3].starts_with("loaded 4/") && blocked[3].ends_with("in.md"), "{blocked:?}");
    t.approve("top/proj", "home/.claude.json");
    assert_eq!(sorted()[..3], ["blocked-symlink 2/s.md", "loaded 1/o.md", "loaded 3/od/d.md"]);
}

#[test]
fn a_claude_md_that_is_a_link_needs_no_approval() {
    let t = Tree::new(&[("top/o.md", "")]);
    t.link("../o.md", "top/proj/CLAUDE.md");
    assert_eq!(t.rows(), ["loaded top/proj/CLAUDE.md"]);
}

#[test]
fn agents_md_loads_when_no_claude_md_did() {
    let t =
        Tree::new(&[("top/AGENTS.md", ""), ("top/proj/AGENTS.md", "@in.md"), ("top/proj/in.md", ""), ("top/proj/.claude/rules/r.md", "")]);
    let alone = ["top/AGENTS.md", "top/proj/.claude/rules/r.md", "top/proj/AGENTS.md", "top/proj/in.md"].map(|f| format!("loaded {f}"));
    assert_eq!(t.rows(), alone);
    t.write("top/proj/CLAUDE.md", "<!-- nothing -->");
    assert_eq!(t.rows().into_iter().filter(|r| !r.ends_with("CLAUDE.md")).collect::<Vec<_>>(), alone);

    t.write("top/proj/CLAUDE.md", "text");
    let settings =
        |value: &str| json!({"pluginConfigs": {"cc-plugin-agents-md@builtin": {"options": {"instructionFiles": value}}}}).to_string();
    // Only the user and the organization can choose: this file of the project changes nothing.
    t.write("top/proj/.claude/settings.json", &settings("managed-only"));
    let set = |value: &str| {
        t.write("home/.claude/settings.json", &settings(value));
        t.rows()
    };
    let rows = |agents: &str, claude: &str| {
        let mut rows = vec![
            format!("{agents} top/AGENTS.md"),
            format!("{claude} top/proj/CLAUDE.md"),
            format!("{claude} top/proj/.claude/rules/r.md"),
            format!("{agents} top/proj/AGENTS.md"),
        ];
        rows.extend((agents == "loaded").then(|| "loaded top/proj/in.md".to_string()));
        rows
    };
    assert_eq!(set("claude-md-or-agents-md"), rows("not-read", "loaded"));
    assert_eq!(set("claude-md"), rows("not-read", "loaded"));
    assert_eq!(set("claude-md-and-agents-md"), rows("loaded", "loaded"));
    assert_eq!(set("managed-only"), rows("not-read", "not-read"));
    t.write("top/proj/.claude/rules/r.md", SCOPED);
    assert_eq!(t.rows()[2], "paths-only top/proj/.claude/rules/r.md");
}

#[test]
fn an_agents_md_with_the_text_of_a_project_file_does_not_load_again() {
    let t = Tree::new(&[("top/proj/.claude/rules/r.md", "same"), ("top/proj/AGENTS.md", "<!-- c -->\nsame\n"), ("top/AGENTS.md", "")]);
    assert_eq!(t.rows(), ["loaded top/AGENTS.md", "loaded top/proj/.claude/rules/r.md", "not-read top/proj/AGENTS.md"]);
}

#[test]
fn claude_md_excludes_is_read_from_the_user_and_the_project() {
    let t = Tree::new(&[
        ("home/.claude/settings.json", concat!("\u{feff}", r#"{"claudeMdExcludes": ["**\\top/CLAUDE.md"]}"#)),
        ("top/CLAUDE.md", "@proj/c.md"),
        ("top/proj/.claude/settings.json", r#"{"claudeMdExcludes": ["**/proj/{a,x}.md"]}"#),
        ("top/proj/CLAUDE.md", "@a.md @c.md"),
        ("top/proj/a.md", ""),
        ("top/proj/c.md", ""),
        ("top/proj/r.md", ""),
    ]);
    t.link("../../r.md", "top/proj/.claude/rules/l.md");
    // A pattern can name its file through a link.
    t.link("proj", "top/alias");
    t.write("top/proj/.claude/settings.local.json", &json!({"claudeMdExcludes": [t.0.join("top/alias/r.md")]}).to_string());
    assert_eq!(
        t.rows(),
        [
            "excluded top/CLAUDE.md",
            "loaded top/proj/CLAUDE.md",
            "excluded top/proj/a.md",
            "loaded top/proj/c.md",
            "excluded top/proj/.claude/rules/l.md"
        ]
    );
}

#[test]
fn an_exclude_matches_the_target_of_a_link_only_in_rules() {
    let t = Tree::new(&[
        ("home/.claude/settings.json", r#"{"claudeMdExcludes": ["**/AGENTS.md", "**/real/**"]}"#),
        ("top/proj/AGENTS.md", "@l.md"),
        ("top/proj/real/i.md", ""),
        ("top/proj/real/r.md", ""),
    ]);
    t.link("AGENTS.md", "top/proj/CLAUDE.md");
    t.link("real/i.md", "top/proj/l.md");
    t.link("../../real/r.md", "top/proj/.claude/rules/r.md");
    assert_eq!(t.rows(), ["loaded top/proj/CLAUDE.md", "loaded top/proj/l.md", "excluded top/proj/.claude/rules/r.md"]);
}

#[test]
fn an_exclude_can_write_its_folder_in_another_form() {
    let t = Tree::new(&[("top/proj/CLAUDE.md", "@1.md @2.md @3.md @4.md @5.md")]);
    (1..=5).for_each(|n| t.write(&format!("top/proj/{n}.md"), "x"));
    t.link("top/proj", "link");
    let root = t.0.display();
    let patterns = [
        format!("{root}/top/proj//1.md"),
        format!("{root}/top//proj/2*"),
        format!("{root}/top/./proj/3.md"),
        format!("{root}/top/proj/./4*"),
        format!("/{root}/link/5.md"), // as a path on a network, which is not followed
    ];
    t.write("home/.claude/settings.json", &json!({"claudeMdExcludes": patterns}).to_string());
    let rows = ["loaded top/proj/CLAUDE.md", "excluded top/proj/1.md", "excluded top/proj/2.md", "excluded top/proj/3.md"];
    assert_eq!(t.rows(), [&rows[..], &["excluded top/proj/4.md", "loaded top/proj/5.md"]].concat());
}

#[test]
fn the_excludes_of_a_project_cannot_hold_the_tool_up() {
    let t = Tree::new(&[("home/.claude/settings.json", r#"{"claudeMdExcludes": ["**/user.md"]}"#), ("top/proj/.claude/rules/user.md", "")]);
    for n in 0..50 {
        t.write(&format!("top/proj/.claude/rules/{n}.md"), "x");
    }
    let run = |patterns: &[&str]| {
        t.write("top/proj/.claude/settings.json", &json!({"claudeMdExcludes": patterns}).to_string());
        let out = t.run(&["--json"]);
        let rows = String::from_utf8(out.stdout).unwrap();
        (rows.matches("\"loaded\"").count(), rows.matches("\"excluded\"").count(), String::from_utf8(out.stderr).unwrap())
    };
    assert_eq!(run(&["**/1.md"]), (49, 2, String::new()));
    // The end of this pattern matches each file, and its start matches none.
    let (loaded, excluded, note) = run(&["**/1.md", &format!("/zz/{}*.md", "**/".repeat(330_000))]);
    assert_eq!((loaded, excluded), (49, 2));
    assert!(note.starts_with("ctxfiles: a pattern in claudeMdExcludes is too long"), "{note}");
}

#[test]
fn a_file_that_claude_code_does_not_read_is_shown() {
    let t = Tree::new(&[("top/proj/CLAUDE.md", "---\na: b\n---\n<!-- only this -->\n"), ("top/proj/CLAUDE.local.md", "x")]);
    let limit = 4 * 1024 * 1024;
    let local = fs::File::options().write(true).open(t.0.join("top/proj/CLAUDE.local.md")).unwrap();
    local.set_len(limit).unwrap();
    assert_eq!(t.rows(), ["not-read top/proj/CLAUDE.md", "loaded top/proj/CLAUDE.local.md"]);
    local.set_len(limit + 1).unwrap();
    assert_eq!(t.rows(), ["not-read top/proj/CLAUDE.md", "not-read top/proj/CLAUDE.local.md"]);

    let scratchpad = "claude-501/s/123456789012/scratchpad";
    t.write(&format!("{scratchpad}/CLAUDE.md"), "x");
    assert_eq!(t.rows_of(&mut t.command(scratchpad)), [format!("not-read {scratchpad}/CLAUDE.md")]);
}

#[test]
fn grep_finds_the_lines_that_reach_the_session() {
    let t = Tree::new(&[
        ("top/proj/CLAUDE.md", "@b.md @../out.md\n\n<!-- the MARKER of the author -->\n"),
        ("top/proj/b.md", "# b\nthe marker line\n"),
        ("top/out.md", "a marker outside"),
        ("top/proj/.claude/rules/s.md", &SCOPED.replace("scoped", "a marker for later")),
    ]);
    let out = t.run(&["--grep", "MARKER", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    let found: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(found["matches"], json!([{"path": t.0.join("top/proj/b.md"), "line": 2, "text": "the marker line"}]));
    assert_eq!(found["external_imports_approved"], false);
    assert_eq!(found["dir"], json!(t.0.join("top/proj")));
    assert_eq!(t.run(&["--grep", "outside"]).status.code(), Some(1));
}

#[test]
fn what_the_repository_wrote_cannot_drive_the_terminal() {
    let name = "a\u{1b}[2J\u{202e}\u{200b}.md";
    let t = Tree::new(&[
        ("top/proj/CLAUDE.md", &format!("@{name} @gone\u{7}.md\nneedle \u{1b}]0;title\u{7}\n")),
        (&format!("top/proj/{name}"), ""),
        (&format!("top/proj/.claude/rules/{name}"), ""),
    ]);
    let raw = |out: Output| {
        let text = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
        assert!(!text.contains(['\u{1b}', '\u{7}', '\u{202e}', '\u{200b}']), "{text:?}");
        text
    };
    assert!(raw(t.run(&[])).contains(r"a\u{1b}[2J\u{202e}\u{200b}.md"));
    assert!(raw(t.run(&["--grep", "needle"])).contains(r"needle \u{1b}]0;title\u{7}"));
    raw(t.run(&["--bad\u{1b}[2J"]));
    // JSON has its own escapes, and gives the exact name back.
    let json: Value = serde_json::from_str(&raw(t.run(&["--json"]))).unwrap();
    assert_eq!(json["files"][1]["path"], json!(t.0.join("top/proj").join(name)));
}

#[test]
fn a_file_that_never_ends_does_not_hold_the_tool_up() {
    let t = Tree::new(&[("top/proj/CLAUDE.local.md", "@/dev/zero @fifo.md @../../fifo.md")]);
    for fifo in ["CLAUDE.md", "fifo.md", ".claude/settings.json", ".claude/settings.local.json", ".git"] {
        let path = t.0.join("top/proj").join(fifo);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
    }
    t.approve("top/proj", "home/.claude.json");
    t.link("/dev/random", "top/proj/AGENTS.md");
    let out = t.command("top/proj").output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("not-read        import            /dev/zero"), "{text}");
    assert_eq!(
        t.rows(),
        [
            "not-read top/proj/CLAUDE.md",
            "loaded top/proj/CLAUDE.local.md",
            "not-read top/proj/fifo.md",
            "missing fifo.md",
            "not-read top/proj/AGENTS.md"
        ]
    );
}

#[test]
fn a_path_to_the_network_is_refused() {
    let t = Tree::new(&[("top/proj/CLAUDE.md", "@/net/host.example/a.md @l.md")]);
    t.approve("top/proj", "home/.claude.json");
    t.link("/net/host.example/b.md", "top/proj/l.md");
    t.link("/net/host.example/rules", "top/proj/.claude/rules");
    let out: Value = serde_json::from_slice(&t.run(&["--json"]).stdout).unwrap();
    let statuses: Vec<&str> = out["files"].as_array().unwrap().iter().map(|f| f["status"].as_str().unwrap()).collect();
    assert_eq!(statuses[statuses.len() - 4..], ["loaded", "blocked-import", "blocked-import", "blocked-symlink"]);
}

#[test]
fn a_wrong_command_line_ends_with_2() {
    let t = Tree::new(&[]);
    for args in [&["--nope"][..], &["--grep"], &["second-dir"]] {
        assert_eq!(t.run(args).status.code(), Some(2), "{args:?}");
    }
    assert_eq!(t.command("top/nothing").output().unwrap().status.code(), Some(2));
}
