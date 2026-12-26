# Changelog

What changed in each version, and why.

## 0.2.0 — 2026-12-26

**ctxfiles is open source, under the licence MIT OR Apache-2.0.** Its load rules are now the rules of Claude Code 2.1.358.
A comparison with Claude Code itself decided each rule. The README names the few that it cannot show.

New rules:

- **`AGENTS.md` and `.claude/AGENTS.md`,** with the setting `instructionFiles`.
- **`CLAUDE_CONFIG_DIR`.** The user files, the settings and `.claude.json` come from that folder.
- **The managed `CLAUDE.md`** of an organization, on macOS and Linux.
- **`claudeMdExcludes`,** in the settings of the user, the project and the organization. The README lists the signs that a
  pattern can use.
- **A git worktree** uses the approval of its main checkout. When it is a folder in the main checkout, the project files
  around it do not load.
- **The scratchpad of a session.** No file in it loads.

Corrected rules:

- An import can be four files away from its `CLAUDE.md`, not five.
- An import in a file of the user needs no approval.
- The approval of a project belongs to its git root, not to the folder where the session starts.
- In the text of a list item, code spans and comments are plain text, so an import in them can load.
- The rest of the Markdown follows CommonMark: indented code, HTML blocks, comments, escapes, and code spans over lines.
- An import path can hold `\ ` for a space. It ends at a `#`, and a file extension must be one that Claude Code opens.
- The check for `paths` reads the frontmatter as YAML. A rules file with invalid frontmatter loads at the start.
- `CLAUDE.local.md` comes after the rules of its folder.
- The files of a `rules/` folder show in the order of the file system, as Claude Code loads them. Before, ctxfiles sorted them
  by name. The order of `files` in the JSON changes too.

**Two new status values:** `excluded`, and `not-read` for a file that is there and does not load. The JSON keys and the exit
codes are the same as before. A path in the output has no `..` in it now.

**`--grep` searches the text that the session gets.** That is the file without its frontmatter and its top-level comments.

**Hostile input.** Control characters in a path or a line show as escapes. ctxfiles does not open a FIFO, a device or a
network path. The work to match the patterns of a project has a limit. When a project reaches it, ctxfiles tells you on stderr.

**Release binaries.** A tag `v<version>` starts the release workflow. It builds `aarch64-apple-darwin` and
`x86_64-unknown-linux-musl`, attests each file, and publishes the files with a `SHA256SUMS` file. The README shows how to
check them.

Earlier versions, up to 0.1.2, were private. Their history stays in the private repository.
