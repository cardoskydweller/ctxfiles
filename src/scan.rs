// The walk: which files Claude Code looks at when a session starts, in its order, and what happens to each one.
use crate::markdown;
use crate::session::{Files, Places, Session, canon, in_scratchpad, instructions, normal, on_network};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// `CLAUDE.md` → 1 → 2 → 3 → 4. The import in the fourth file does not load.
const IMPORT_HOPS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    Loaded,
    Conditional,
    BlockedImport,
    BlockedSymlink,
    Excluded,
    NotRead,
    Missing,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Loaded => "loaded",
            Status::Conditional => "paths-only",
            Status::BlockedImport => "blocked-import",
            Status::BlockedSymlink => "blocked-symlink",
            Status::Excluded => "excluded",
            Status::NotRead => "not-read",
            Status::Missing => "missing",
        }
    }

    /// Nothing loads from this place, now or later.
    fn is_refusal(self) -> bool {
        !matches!(self, Status::Loaded | Status::Conditional)
    }
}

/// Whose file it is, and with that, what it can do.
#[derive(Clone, Copy, PartialEq)]
enum Owner {
    /// The organization: `claudeMdExcludes` does not apply.
    Managed,
    /// The user: imports and links to a file outside the project need no approval.
    User,
    Project,
    /// An `AGENTS.md`, and what it imports.
    Agents,
}

pub struct Entry {
    pub path: PathBuf,
    pub kind: &'static str,
    pub via: Option<PathBuf>,
    pub status: Status,
    /// What the session gets of a loaded file.
    pub text: String,
    real: PathBuf,
    owner: Owner,
    /// The place of its folder in the walk.
    step: usize,
}

struct Scan<'a> {
    session: &'a Session,
    home: &'a Path,
    entries: Vec<Entry>,
    /// The files that loaded, and the rules with `paths`: Claude Code looks at each file one time.
    seen: HashSet<PathBuf>,
    /// The files that got a row and can still load from another place.
    refused: HashSet<PathBuf>,
    /// The folders that are not on the network: a file can have very many imports from one folder.
    local: HashSet<PathBuf>,
    step: usize,
}

pub fn scan(session: &Session, places: &Places) -> Vec<Entry> {
    let (entries, seen, refused, local) = Default::default();
    let mut s = Scan { session, home: &places.home, entries, seen, refused, local, step: 0 };
    s.file(places.managed.join("CLAUDE.md"), "managed", Owner::Managed, false);

    let only_managed = session.files == Files::ManagedOnly;
    let user = places.user_dir();
    s.file(user.join("CLAUDE.md"), "user", Owner::User, only_managed);
    s.rules(&user.join("rules"), Owner::User, only_managed);

    // Claude Code skips the root of the file system, and `~/.claude` when the config folder is another one.
    let mut folders: Vec<&Path> = session.dir.ancestors().filter(|a| a.parent().is_some()).collect();
    folders.reverse();
    let old_config = canon(&places.home.join(".claude")).filter(|c| canon(&user).as_ref() != Some(c));
    let skipped = |folder: &Path| only_managed || old_config.as_deref() == Some(folder);
    for (n, a) in folders.iter().enumerate() {
        s.step = 2 * n;
        let (dot, around) = (a.join(".claude"), session.is_around_worktree(a));
        s.file(a.join("CLAUDE.md"), "CLAUDE.md", Owner::Project, around || skipped(a));
        s.file(dot.join("CLAUDE.md"), ".claude/CLAUDE.md", Owner::Project, around || skipped(&dot));
        s.rules(&dot.join("rules"), Owner::Project, around || skipped(&dot));
        s.file(a.join("CLAUDE.local.md"), "CLAUDE.local.md", Owner::Project, skipped(a));
    }

    let loaded = |e: &&Entry| e.owner == Owner::Project && e.status == Status::Loaded;
    let texts: HashSet<String> = s.entries.iter().filter(loaded).map(|e| e.text.trim().to_string()).collect();
    let agents = match session.files {
        Files::ClaudeAndAgents => true,
        Files::ClaudeOrAgents => {
            !s.entries.iter().filter(loaded).any(|e| matches!(e.kind, "CLAUDE.md" | ".claude/CLAUDE.md" | "CLAUDE.local.md"))
        }
        Files::Claude | Files::ManagedOnly => false,
    };
    for (n, a) in folders.iter().enumerate() {
        s.step = 2 * n + 1;
        let (dot, around) = (a.join(".claude"), session.is_around_worktree(a));
        s.file(a.join("AGENTS.md"), "AGENTS.md", Owner::Agents, !agents || around || skipped(a));
        s.file(dot.join("AGENTS.md"), ".claude/AGENTS.md", Owner::Agents, !agents || around || skipped(&dot));
    }

    let Scan { mut entries, seen, .. } = s;
    entries.retain(|e| !e.status.is_refusal() || !seen.contains(&e.real));
    // Claude Code drops an AGENTS.md, or its import, with the text of a project file that loaded.
    for e in entries.iter_mut().filter(|e| e.owner == Owner::Agents && e.status == Status::Loaded && texts.contains(e.text.trim())) {
        e.status = Status::NotRead;
    }
    entries.sort_by_key(|e| e.step);
    entries
}

impl Scan<'_> {
    fn trusted(&self, owner: Owner) -> bool {
        matches!(owner, Owner::Managed | Owner::User) || self.session.approved
    }

    /// Adds a row, but not a second refusal of one file.
    fn row(&mut self, entry: Entry) {
        if !entry.status.is_refusal() || self.refused.insert(entry.real.clone()) {
            self.entries.push(entry);
        }
    }

    fn on_network(&mut self, path: &Path) -> bool {
        let folder = path.parent().filter(|f| f.parent().is_some()).unwrap_or(path);
        if self.local.contains(folder) && fs::read_link(path).is_err() {
            return false;
        }
        let found = on_network(path);
        if !found {
            self.local.insert(folder.to_path_buf());
        }
        found
    }

    /// The row of a path that no file was read for.
    fn unread(&mut self, path: &Path, kind: &'static str, via: Option<&Path>, owner: Owner, status: Status) {
        let (path, via) = (path.to_path_buf(), via.map(Path::to_path_buf));
        self.row(Entry { real: path.clone(), path, kind, via, status, text: String::new(), owner, step: self.step });
    }

    /// A file at a fixed place. `skip`: Claude Code does not open it in this session.
    fn file(&mut self, path: PathBuf, kind: &'static str, owner: Owner, skip: bool) {
        self.load(path, kind, None, owner, skip, 0);
    }

    fn rules(&mut self, folder: &Path, owner: Owner, skip: bool) {
        self.rules_in(folder, owner, skip, &mut HashSet::new());
    }

    /// Each `*.md` of a rules folder and its subfolders, in the order that the file system gives, as Claude Code does.
    fn rules_in(&mut self, folder: &Path, owner: Owner, skip: bool, visited: &mut HashSet<PathBuf>) {
        if self.on_network(folder) {
            return self.unread(folder, "rules", None, owner, Status::BlockedSymlink);
        }
        let Some(real) = canon(folder).filter(|r| r.is_dir()) else { return };
        if self.is_outside_link(folder, &real) && !self.trusted(owner) {
            return self.unread(folder, "rules", None, owner, Status::BlockedSymlink);
        }
        if !visited.insert(real) {
            return;
        }
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if self.on_network(&path) || path.is_dir() {
                self.rules_in(&path, owner, skip, visited);
            } else if path.extension().is_some_and(|e| e == "md") {
                self.load(path, "rules", None, owner, skip, 0);
            }
        }
    }

    /// A rules file or folder that is a link, with a target outside the project.
    fn is_outside_link(&self, path: &Path, real: &Path) -> bool {
        !real.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy()) && !real.starts_with(&self.session.dir)
    }

    fn load(&mut self, path: PathBuf, kind: &'static str, via: Option<&Path>, owner: Owner, skip: bool, hops: usize) {
        if self.on_network(&path) {
            let status = if kind == "import" { Status::BlockedImport } else { Status::BlockedSymlink };
            return self.unread(&path, kind, via, owner, status);
        }
        let is_file = fs::metadata(&path).is_ok_and(|m| !m.is_dir());
        let Some(real) = is_file.then(|| fs::canonicalize(&path).ok()).flatten() else {
            if kind == "import" {
                self.unread(&path, kind, via, owner, Status::Missing);
            }
            return;
        };
        if self.seen.contains(&real) {
            return;
        }
        let outside_link = kind == "rules" && self.is_outside_link(&path, &real);
        // The documentation: with `managed-only`, a rule with `paths` still loads later.
        let skip_all = skip && !(kind == "rules" && self.session.files == Files::ManagedOnly);
        let mut file = None;
        // Claude Code compares a pattern with the target of a link only for the files of `rules/`.
        let target = (kind == "rules" && real != path).then_some(&real);
        let status = if owner != Owner::Managed && (self.session.excluded(&path) || target.is_some_and(|t| self.session.excluded(t))) {
            Status::Excluded
        } else if kind == "import" && !real.starts_with(&self.session.dir) && !self.trusted(owner) {
            Status::BlockedImport
        } else if outside_link && !self.trusted(owner) {
            Status::BlockedSymlink
        } else if skip_all || in_scratchpad(&path) || in_scratchpad(&real) {
            Status::NotRead
        } else {
            file = instructions(&real).map(|text| markdown::read(&text));
            match &file {
                // A link to a rule with `paths` outside the project does not load, also when external imports are approved.
                Some(f) if kind == "rules" && f.conditional && outside_link && owner != Owner::User => Status::BlockedSymlink,
                Some(f) if kind == "rules" && f.conditional => Status::Conditional,
                Some(f) if !skip && !f.shown.trim().is_empty() => Status::Loaded,
                _ => Status::NotRead,
            }
        };
        let (text, imports) = file.map(|f| (f.shown, f.imports)).unwrap_or_default();
        let via = via.map(Path::to_path_buf);
        self.row(Entry { path: path.clone(), kind, via, status, text, real: real.clone(), owner, step: self.step });
        // The imports of a rule with `paths` load at the start of the session too, although the rule does not.
        if !status.is_refusal() && !skip {
            self.seen.insert(real.clone());
            self.imports(&path, &real, imports, owner, hops);
        }
    }

    fn imports(&mut self, from: &Path, real: &Path, imports: Vec<markdown::Import>, owner: Owner, hops: usize) {
        let folder = real.parent().unwrap_or(Path::new("/"));
        for import in imports {
            let path = match import.path.strip_prefix("~/") {
                Some(rest) => normal(&self.home.join(rest)),
                None => normal(&folder.join(&import.path)),
            };
            if !import.meant && (!import.readable || self.on_network(&path) || !path.is_file()) {
                continue;
            }
            self.load(path, "import", Some(from), owner, !import.readable || hops == IMPORT_HOPS, hops + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The managed folder is at a fixed path that only an administrator writes, so no end-to-end test can use it.
    #[test]
    fn the_managed_file_is_first_and_no_setting_excludes_it() {
        let root = std::env::temp_dir().join(format!("ctxfiles-managed-{}", std::process::id()));
        let write = |path: &str, text: &str| {
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            fs::write(root.join(path), text).unwrap();
        };
        write("managed/CLAUDE.md", "@more.md");
        write("managed/more.md", "more");
        write("managed/managed-settings.json", r#"{"claudeMdExcludes": ["**/a.md"]}"#);
        write("managed/managed-settings.d/10.json", r#"{"claudeMdExcludes": ["**/b.md"]}"#);
        write("home/.claude/settings.json", r#"{"claudeMdExcludes": ["**/managed/**"]}"#);
        write("home/.claude/CLAUDE.md", "user");
        write("proj/CLAUDE.md", "@a.md @b.md");
        write("proj/a.md", "a");
        write("proj/b.md", "b");
        let real = fs::canonicalize(&root).unwrap();
        let places = Places { home: real.join("home"), config: None, managed: real.join("managed") };
        let entries = scan(&Session::new(real.join("proj"), &places), &places);
        let rows: Vec<String> = entries
            .iter()
            .filter_map(|e| Some(format!("{} {} {}", e.status.label(), e.kind, e.path.strip_prefix(&real).ok()?.display())))
            .collect();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            rows,
            [
                "loaded managed managed/CLAUDE.md",
                "loaded import managed/more.md",
                "loaded user home/.claude/CLAUDE.md",
                "loaded CLAUDE.md proj/CLAUDE.md",
                "excluded import proj/a.md",
                "excluded import proj/b.md"
            ]
        );
    }
}
