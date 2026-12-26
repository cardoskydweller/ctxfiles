# ctxfiles
<!-- tool: scope=any | when=before relying on a CLAUDE.md, rules file or @import to reach a session: which instruction files a Claude Code session started in a directory loads, and which are blocked (import outside the project, rules symlink outside); --grep says which loaded file holds a rule | run=ctxfiles [<dir>] [--grep <text>] [--json] -->

**Which instruction files does a Claude Code session load when it starts in this folder? ctxfiles shows each one, in order,
and it shows the files that do not load.**

    $ ctxfiles ~/work/shop/api
    dir ~/work/shop/api  (external imports not approved)
    loaded          user              ~/.claude/CLAUDE.md
    loaded          CLAUDE.md         ~/work/shop/CLAUDE.md
    blocked-import  import            ~/work/shop/docs/style.md  ← ~/work/shop/CLAUDE.md
    loaded          CLAUDE.md         ~/work/shop/api/CLAUDE.md
    blocked-import  import            ~/work/shop/docs/deploy.md  ← ~/work/shop/api/CLAUDE.md
    missing         import            ~/work/shop/api/schema.md  ← ~/work/shop/api/CLAUDE.md
    paths-only      rules             ~/work/shop/api/.claude/rules/sql.md
    blocked-symlink rules             ~/work/shop/api/.claude/rules/team.md
    not-read        AGENTS.md         ~/work/shop/api/AGENTS.md

Here, a session in `api` does not get the style guide, the deploy notes or the rules of the team. ctxfiles reads the files, the
settings and `.claude.json`. It starts no session, calls no model and writes nothing.

## Install

ctxfiles runs on macOS and Linux.

Download a binary and `SHA256SUMS` from the [Releases page](https://github.com/cardoskydweller/ctxfiles/releases). The
release workflow builds each binary from the public source. Check it before you run it:

    gh attestation verify ctxfiles-<version>-<target> --repo cardoskydweller/ctxfiles
    shasum -a 256 -c SHA256SUMS --ignore-missing

Then make the file executable. Move it to `~/.local/bin` with the name `ctxfiles`.

Or build it from a clone. You need a current stable Rust:

    git clone https://github.com/cardoskydweller/ctxfiles
    cd ctxfiles
    ./install.sh                 # installs a copy to ~/.local/bin; another folder: ./install.sh <dir>/bin

Or install straight from the source:

    cargo install --git https://github.com/cardoskydweller/ctxfiles --locked

## Commands

    ctxfiles [<dir>]               one row for each file: status, kind, path, and the file that imports it
    ctxfiles <dir> --grep <text>   the lines of the loaded files that hold <text>, in capitals or not
    ctxfiles <dir> --json          one object: dir, external_imports_approved, files[], matches[]
    ctxfiles --version | -V        the version, its commit, and if a newer release exists
    ctxfiles --help | -h           the usage

`--grep` answers this question: does this rule reach the session, and from which file? It searches the text that the session
gets:

    $ ctxfiles ~/work/shop/api --grep deploy
    ~/work/shop/api/CLAUDE.md:3: Read @../docs/deploy.md before a release.

`--json` gives `status`, `kind`, `path` and `via` for each file. With `--grep`, it also gives `path`, `line` and `text` for each
match.

The exit status is 0. It is 1 when `--grep` finds nothing, and 2 when the command line is wrong.

## Status values

| status | meaning |
|---|---|
| `loaded` | The session gets the file at its start |
| `paths-only` | A rules file with `paths` in its frontmatter. The session gets it when Claude reads a file that matches |
| `blocked-import` | An `@` import of a file outside `<dir>`, and the project did not approve external imports |
| `blocked-symlink` | A file or a folder in `rules/` that is a link to a place outside `<dir>`. Also a `CLAUDE.md` or an `AGENTS.md` that is a link to a network path |
| `excluded` | A pattern in the setting `claudeMdExcludes` matches the file |
| `not-read` | The file is there, but Claude Code does not load it. The next section gives the reasons |
| `missing` | An `@` word that names no file |

To approve external imports, start Claude Code in the project and say yes to its question.

## The load rules

These are the rules of Claude Code 2.1.358. A comparison with Claude Code itself on 2026-12-26 gave the same files in the same
order for all 154 test folders. Another version can have other rules. `claude --version` shows yours.

**The order.** A file loads one time, at its first place.

1. The managed `CLAUDE.md`: `/Library/Application Support/ClaudeCode/CLAUDE.md` on macOS, `/etc/claude-code/CLAUDE.md` on Linux.
2. `~/.claude/CLAUDE.md`, then each `*.md` in `~/.claude/rules/` and its subfolders. When `CLAUDE_CONFIG_DIR` is set, that
   folder replaces `~/.claude`.
3. For each folder from the top down to `<dir>`: `CLAUDE.md`, `.claude/CLAUDE.md`, each `*.md` in `.claude/rules/`, and
   `CLAUDE.local.md`. Then `AGENTS.md` and `.claude/AGENTS.md`. The root folder `/` does not count.

The files of one `rules/` folder load in the order that the file system gives. An import comes directly after its file.

**Imports.** `@path` imports a file when the `@` starts a text or follows white space.

- A relative path starts at the folder of the file that holds it. `~/` is your home folder. `\ ` is a space in a path.
- A path has no file extension, or it has the extension of a text file or a source file. `@logo.png` does not load.
- An import in a code span, a code block or a comment does not load. There is one exception. In the text of a list item, Claude
  Code reads code spans and comments as plain text: `` `see @a.md first` `` imports `a.md`. `` `@a.md` `` does not, because the
  `@` follows a backtick.
- An import can be four files away from the first file.
- An import of a file outside `<dir>` needs the approval of the project. An import in a file of the user or in a managed
  file does not.
- The approval belongs to the git root. A worktree uses the approval of its main checkout.

**`AGENTS.md`** loads when no `CLAUDE.md`, `.claude/CLAUDE.md` or `CLAUDE.local.md` of the project loaded. The setting
`instructionFiles` of the user changes that:

| value | the project files that load |
|---|---|
| `claude-md-or-agents-md` | The default |
| `claude-md-and-agents-md` | Both |
| `claude-md` | No `AGENTS.md` |
| `managed-only` | Only the managed file. The files of the user do not load either |

**`paths`.** The frontmatter is YAML. When it is not valid YAML, Claude Code ignores it, and the rule loads at the start. A
common mistake is a list item without quotes: `- **/*.ts`. On one line, `paths: **/*.ts` is correct.

**Links.** A link in `rules/` to a place outside `<dir>` needs the approval of the project. A rule with `paths` behind such a
link does not load. A `CLAUDE.md` or an `AGENTS.md` can be a link to any place.

**`claudeMdExcludes`.** A pattern must match the whole absolute path of a file. It can use these signs:

    *   ?   [a-c]   [^a]   [[:digit:]]    a part of one name
    **                                    a path across folders
    {a,b}   {a..c}   (a|b)   @(a|b)       one of the texts
    ?(a)   *(a)   +(a)                    the text not at all or one time; any number of times; one or more times
    !(a)                                  a part of a name that does not start with the text
    "a"                                   the text itself, without signs
    !                                     at the start: each path that the rest does not match

- `[!a]` is not `[^a]`: it matches a `!` or an `a`. A `\` counts as a `/`.
- When the first folders of an absolute pattern go through a link, the pattern also matches the real path. The same is true when
  they hold a `//` or a `/./`. A pattern with `//` at its start matches only as you wrote it.
- For a `CLAUDE.md`, an `AGENTS.md` or an import that is a link, a pattern must match the path of the link. The path of its
  target does not count. For a file in `rules/`, one of the two paths is sufficient.

**A file is `not-read` for one of these reasons:**

- It is an `AGENTS.md`, and the rule for `AGENTS.md` leaves it out. Or a project file with the same text loaded.
- It holds only frontmatter and comments, or it is empty.
- It is larger than 4 MiB, it is not a regular file, or you cannot read it.
- It is an import with a file extension that Claude Code does not open, or an import that is five files away.
- It is in the scratchpad of a session, for example `claude-501/…/scratchpad/`.
- It is in the main checkout around a worktree. A `CLAUDE.local.md` there still loads.
- It is in `~/.claude`, and `CLAUDE_CONFIG_DIR` names another folder.
- The setting `instructionFiles` is `managed-only`.

## Limits

- **Files that load later.** ctxfiles shows the start of a session. Claude Code reads a `CLAUDE.md` in a subfolder of `<dir>`
  when it reads files there. ctxfiles does not show these files.
- **Options of the command line.** ctxfiles does not know `--add-dir`, `--setting-sources` and `--settings`.
- **Auto memory.** The session also gets its `MEMORY.md`. That is no instruction file, and ctxfiles does not show it.
- **Managed settings.** ctxfiles reads `managed-settings.json` and the folder `managed-settings.d`. It does not read the key
  `claudeMd`, the settings of a device manager, or settings from a server.
- **`CLAUDE_CODE_DISABLE_CLAUDE_MDS`.** With this variable, a session loads no instruction file. ctxfiles does not read it.
- **Broken Markdown.** Claude Code and ctxfiles use different readers. They can differ on an import beside broken markup, for
  example `**@a.md*` or a `</pre>` that closes nothing.
- **Unusual YAML.** ctxfiles does not know the aliases (`*name`) of YAML.
- **Unusual patterns.** In `claudeMdExcludes`, ctxfiles can give a wrong answer for a pattern with one of these:
  - a `(` or a `"` that nothing closes, together with other groups
  - a `(?<`, or a `//` beside a `**`
  - a `.` in the same pattern as `{a..c}` or `[[:digit:]]`. Claude Code can read that `.` as any character, and ctxfiles does
    not.
- **Patterns that ctxfiles leaves out.** ctxfiles tells you on stderr when it leaves one out, because a file can then show as
  `loaded` by mistake. These are:
  - a pattern with more than 65,536 characters. Claude Code itself stops with an error there.
  - a pattern with more than 100 groups, one in the other
  - the patterns of a project after the first 1 MiB, or after a fixed quantity of work
- **Not compared with Claude Code:** the managed files, a `CLAUDE.md` in the root folder, and paths on a network. For these,
  ctxfiles follows the documentation.

## Extending

This section lists what the tool already handles. Read it before you change the tool.

- `src/scan.rs` walks the folders and gives each file its status.
- `src/markdown.rs` finds the imports and the text that the session gets. `src/frontmatter.rs` reads `paths`.
- `src/session.rs` reads the settings, the approval and the git root. `src/glob.rs` matches a `claudeMdExcludes` pattern.
- `src/main.rs` has the command line and the output.

To change a load rule:

1. Prove the new rule with Claude Code. Start `claude -p` in a test folder, and look at the files that it loads. The first
   request to the API holds `Contents of <path>` for each one.
2. Add the case to `tests/e2e.rs`, or to the tests of the module.
3. Change the version of Claude Code in "The load rules".

For a `claudeMdExcludes` pattern, the JavaScript library picomatch 4 with the option `dot` gives the answers of Claude Code.

The dependencies and their cost, from `cargo tree -e normal` (2026-12-26):

- `serde_json` reads the settings and writes the JSON. It adds 5 crates: itself, `serde_core`, `itoa`, `memchr` and `zmij`.
- `pulldown-cmark` (no default features) reads the Markdown. It adds 3 crates: itself, `bitflags` and `unicase`. It also uses
  `memchr`.
- `toolcrates-escape` (one crate) writes control characters as escapes.
- `toolmanifest` (no default features) tells of a newer release in `--version`. It adds 7 crates: itself, `serde`,
  `serde_derive`, `syn`, `quote`, `proc-macro2` and `unicode-ident`. It reads one local file and uses no network.

Cases that the tool already handles:

- **A hostile repository.** Control, bidi and zero-width characters show as escapes in every path and every line.
- **A FIFO, a device or a very large file.** ctxfiles does not wait for it.
- **A path on a network** (`/net`, `/Network`), also behind a link. ctxfiles refuses it before it looks at it.
- **A link in `rules/` that leads back to a folder above.** ctxfiles reads each folder one time.
- **Input that makes a reader slow:** a pattern, a frontmatter block or a Markdown file. The work has a limit. For patterns, it
  is one limit for all the patterns of the project and all the files. The patterns of the user always count.
- **A `.git` file that names the checkout of another project.** It gets the approval only when git's own record of the
  worktree agrees.
- **A word such as `@scope/package` in a code span of a list item.** It gets no `missing` row.

Not built, on purpose:

- **A YAML crate.** The check needs only to know if the block is valid, and which texts `paths` has.
- **Other agents for code.** Each one has its own load rules.
- **A change of a file or a setting.** ctxfiles only reads.

`cargo test` runs the tests. They need no Claude Code, no network and no settings of yours.

## Licence

MIT or Apache-2.0, at your choice. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).
