// What Claude Code takes from one instruction file: its `@` imports, and the text that is left when the frontmatter and
// the block comments are gone. Every rule here has a case in the author's oracle, which asks Claude Code itself.
use crate::frontmatter;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::collections::HashSet;
use std::ops::Range;

/// The endings that an import can have, besides none. Found by an import of about 300 endings.
const IMPORT_ENDINGS: &str = "md txt text rst adoc asciidoc org tex log json yaml yml toml ini cfg conf config env properties \
    xml html htm css scss sass less js mjs cjs jsx ts mts cts tsx vue svelte astro py pyi pyw rb erb rake go rs java kt kts \
    scala sbt gradle clj cljs cljc edn c h cc cpp cxx hpp hxx cs swift dart php pl pm lua r hs lhs elm ex exs erl hrl ml mli \
    sh bash zsh fish ps1 bat cmd sql graphql gql proto cmake make lock csv diff patch hbs ejs pug jade f f90 f95 for";

pub struct Markdown {
    pub imports: Vec<Import>,
    /// The file as the session gets it. Each removed line stays as an empty line, so line numbers hold.
    pub shown: String,
    /// `paths` frontmatter: a rules file with it loads later, when the session reads a matching file.
    pub conditional: bool,
}

#[derive(Debug, PartialEq)]
pub struct Import {
    pub path: String,
    /// Claude Code opens a file with this ending.
    pub readable: bool,
    /// False for a word that stands only in the code or the markup of a list item. Claude Code opens such a file too, but
    /// a word there that names no file (`npm i @scope/package`) is no mistake.
    pub meant: bool,
}

pub fn read(text: &str) -> Markdown {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (front, body_at) = frontmatter::split(text);
    let body = blank(&text[..body_at]) + &text[body_at..];
    let mut scan = Scan { body: &body, words: Vec::new(), run: None, item: None };

    let mut comments: Vec<Range<usize>> = Vec::new();
    let mut html = String::new();
    let mut blocks: Vec<bool> = Vec::new(); // the open blocks, with whether each one is a list item
    let mut skip = 0usize; // inside a code block or the text of an image
    for (event, range) in Parser::new(&body).into_offset_iter() {
        if is_inline(&event) {
            if blocks.last() == Some(&true) {
                // The backslash of an escaped character stands before its event.
                let start = range.start - usize::from(body[..range.start].ends_with('\\'));
                scan.item.get_or_insert((start..range.end, scan.words.len())).0.end = range.end;
            }
        } else {
            scan.end_run();
            scan.end_item();
        }
        match event {
            Event::Text(_) if skip == 0 => {
                match &mut scan.run {
                    Some(run) if run.end == range.start => run.end = range.end,
                    _ => {
                        scan.end_run();
                        scan.run = Some(range);
                    }
                }
                continue;
            }
            Event::Start(Tag::Image { .. }) => skip += 1,
            Event::End(TagEnd::Image) => skip -= 1,
            Event::Html(_) => html.push_str(&body[range]),
            Event::Start(tag) if !is_inline_tag(tag.to_end()) => {
                match tag {
                    Tag::Paragraph if blocks.last() == Some(&true) => scan.item = Some((range, scan.words.len())),
                    Tag::CodeBlock(_) => skip += 1,
                    Tag::HtmlBlock => {
                        html.clear();
                        if blocks.is_empty() && body[range.clone()].trim_start().starts_with("<!--") {
                            comments.extend(comment_ranges(&body[range.clone()]).map(|c| range.start + c.start..range.start + c.end));
                        }
                    }
                    _ => {}
                }
                blocks.push(tag == Tag::Item);
            }
            Event::End(tag) if !is_inline_tag(tag) => {
                blocks.pop();
                match tag {
                    TagEnd::CodeBlock => skip -= 1,
                    // Of an HTML block, only the text that is left beside a comment at its start holds imports.
                    TagEnd::HtmlBlock if html.trim_start().starts_with("<!--") && html.contains("-->") => {
                        scan.take(&cut(&html, comment_ranges(&html)), true);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        scan.end_run();
    }
    let shown = cut(&body, comments.into_iter());
    Markdown { imports: scan.imports(), shown, conditional: frontmatter::has_paths(front) }
}

fn is_inline_tag(tag: TagEnd) -> bool {
    matches!(tag, TagEnd::Emphasis | TagEnd::Strong | TagEnd::Link | TagEnd::Image)
}

fn is_inline(event: &Event) -> bool {
    match event {
        Event::Start(tag) => is_inline_tag(tag.to_end()),
        Event::End(tag) => is_inline_tag(*tag),
        Event::Html(_) | Event::Rule => false,
        _ => true,
    }
}

struct Scan<'a> {
    body: &'a str,
    /// The words after an `@`, with `Import::meant`.
    words: Vec<(String, bool)>,
    /// Text events that follow each other are one text.
    run: Option<Range<usize>>,
    /// The text of a list item, with the count of the words before it. Claude Code looks for imports in the source of
    /// this text first, with the code and the markup in it, and then in its parts.
    item: Option<(Range<usize>, usize)>,
}

impl Scan<'_> {
    fn end_run(&mut self) {
        if let Some(run) = self.run.take() {
            let text = &self.body[run.clone()];
            // A character after a backslash (`\@`) is a text of its own, so a word does not start there.
            let escaped = if self.body[..run.start].ends_with('\\') { text.chars().next().map_or(0, char::len_utf8) } else { 0 };
            self.take(&text[escaped..], true);
        }
    }

    fn end_item(&mut self) {
        if let Some((source, before)) = self.item.take() {
            let parts = self.words.split_off(before);
            self.take(&self.body[source], false);
            self.words.extend(parts);
        }
    }

    /// The words after an `@` that starts `text` or follows white space. `\ ` is a space in the word, and another
    /// backslash ends the word.
    fn take(&mut self, text: &str, meant: bool) {
        let mut before = None;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '@' || !before.is_none_or(space) {
                before = Some(c);
                continue;
            }
            let mut word = String::new();
            before = Some('@');
            while let Some(c) = chars.next_if(|&c| !space(c)) {
                before = Some(c);
                if c != '\\' {
                    word.push(c);
                } else if chars.next_if_eq(&' ').is_some() {
                    word.push(' ');
                } else {
                    break;
                }
            }
            self.words.push((word, meant));
        }
    }

    /// Claude Code looks at a file one time, so only the first of equal words counts.
    fn imports(self) -> Vec<Import> {
        let meant: HashSet<&String> = self.words.iter().filter(|w| w.1).map(|w| &w.0).collect();
        let mut seen = HashSet::new();
        self.words.iter().filter(|(w, _)| seen.insert(w)).filter_map(|(w, _)| import(w, meant.contains(w))).collect()
    }
}

/// The closed comments of an HTML block.
fn comment_ranges(html: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at + html[at..].find("<!--")?;
        let end = start + 4 + html[start + 4..].find("-->")? + 3;
        at = end;
        Some(start..end)
    })
}

/// `text` without the ranges, but with their line ends.
fn cut(text: &str, ranges: impl Iterator<Item = Range<usize>>) -> String {
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    for r in ranges {
        out.push_str(&text[at..r.start]);
        out.push_str(&blank(&text[r.clone()]));
        at = r.end;
    }
    out + &text[at..]
}

fn blank(text: &str) -> String {
    text.chars().filter(|&c| c == '\n').collect()
}

/// White space as JavaScript has it.
fn space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

fn import(word: &str, meant: bool) -> Option<Import> {
    let word = word.split('#').next()?.trim_end();
    let first = word.chars().next()?;
    if !(first.is_ascii_alphanumeric() || matches!(first, '.' | '_' | '-' | '/') || word.starts_with("~/")) {
        return None;
    }
    // Punctuation at the end of a sentence is no part of the path, but Claude Code cuts it only after a known ending.
    let bare = word.trim_end_matches(['.', ',', ':', ';', '!', '?', ')', ']', '}']);
    if known_ending(bare) == Some(true) {
        return Some(Import { path: bare.to_string(), readable: true, meant });
    }
    Some(Import { path: word.to_string(), readable: bare == word && known_ending(word) != Some(false), meant })
}

/// `None` when the path has no ending.
fn known_ending(path: &str) -> Option<bool> {
    let ending = std::path::Path::new(path).extension()?.to_string_lossy().to_lowercase();
    Some(IMPORT_ENDINGS.split_whitespace().any(|e| e == ending))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn imports(text: &str) -> Vec<String> {
        read(text).imports.into_iter().filter(|i| i.readable).map(|i| i.path).collect()
    }

    #[test]
    fn an_import_word_ends_at_white_space_and_loses_the_punctuation_after_its_ending() {
        assert_eq!(imports("see @d/a.md. and @b.md, (x @c.md)."), ["d/a.md", "b.md", "c.md"]);
        assert_eq!(imports("@a.md#part @b.md.) @c\\ d/e\\ f.md. @g.md\\  @h.md\\"), ["a.md", "b.md", "c d/e f.md", "g.md", "h.md"]);
        assert_eq!(imports("x\u{a0}@a.md\u{3000}@b.md"), ["a.md", "b.md"]);
        assert_eq!(imports("@Makefile @.env @~/x.md @/abs/y.md @../z.MD"), ["Makefile", ".env", "~/x.md", "/abs/y.md", "../z.MD"]);
    }

    #[test]
    fn a_word_that_is_no_import_gives_none() {
        for text in [
            "mail me@x.org",
            "(@a.md)",
            "\"@a.md\"",
            "'@a.md'",
            "@\"a.md\"",
            "@@a.md",
            "[@a.md]",
            "~~@a.md~~",
            "@(a.md",
            "@é.md",
            "@#a",
            "@ a",
        ] {
            assert_eq!(imports(text), [""; 0], "{text}");
        }
    }

    #[test]
    fn an_ending_that_claude_code_does_not_open_is_marked() {
        let read = read("@a.png @LICENSE. @b.md:12 @v1.2").imports;
        assert_eq!(
            read.iter().map(|i| (i.path.as_str(), i.readable)).collect::<Vec<_>>(),
            [("a.png", false), ("LICENSE.", false), ("b.md:12", false), ("v1.2", false)]
        );
    }

    #[test]
    fn code_holds_no_import() {
        assert_eq!(imports("`@a.md` ``x ` @b.md`` `open\n@c.md` ` @d.md ` @e.md"), ["e.md"]);
        assert_eq!(imports("```\n@a.md\n```\n````\n```\n@b.md\n```\n@c.md\n````\n~~~\n@d.md\n~~~\n@e.md"), ["e.md"]);
        assert_eq!(imports("# T\n\n    @a.md\n\n- x\n\n      @b.md\n\n    @c.md"), ["c.md"]);
        assert_eq!(imports("```\r\n@a.md\r\n```\r\n@b.md\r\n"), ["b.md"]);
    }

    #[test]
    fn code_and_comments_in_the_text_of_a_list_item_hold_imports() {
        let words = |text: &str| read(text).imports.into_iter().map(|i| (i.path, i.meant)).collect::<Vec<_>>();
        let list = |all: &[(&str, bool)]| all.iter().map(|&(p, meant)| (p.to_string(), meant)).collect::<Vec<_>>();
        assert_eq!(
            words("- `see @a.md now` @b.md **@c.md** @d.md"),
            list(&[("a.md", false), ("b.md", true), ("d.md", true), ("c.md", true)])
        );
        assert_eq!(
            words("1. x\n\n   ` @a.md ` <!-- @b.md -->\n   - ` @c.md `"),
            list(&[("a.md", false), ("b.md", false), ("c.md", false)])
        );
        assert_eq!(words("- # ` @a.md `\n- > ` @b.md `\n- `@c.md`\n- \\@f.md\n\n ```\n  @d.md\n  ```\n\n` @e.md `"), []);
    }

    #[test]
    fn markup_starts_a_word_and_links_hold_imports() {
        assert_eq!(imports("**@a.md** `c`@b.md [x @c.md](u) ![x @d.md](u)\n> - @e.md"), ["a.md", "b.md", "c.md", "e.md"]);
        assert_eq!(imports("\\`@a.md\\` \\@b.md \\\\@c.md"), ["a.md", "c.md"]);
    }

    #[test]
    fn a_comment_holds_no_import_and_the_text_beside_it_does() {
        assert_eq!(imports("<!-- @a.md -->\n\n<!--\n@b.md\n--> @c.md\n@d.md\n\nx <!-- @e.md --> @f.md"), ["c.md", "d.md", "f.md"]);
        assert_eq!(
            imports("<div>\n@a.md\n</div>\n\n<div><!-- c --> @b.md </div>\n\n<!-- c --> **@c.md**\n\n@d.md\n\n<!-- open\n\n@e.md"),
            ["d.md"]
        );
    }

    #[test]
    fn frontmatter_and_top_level_comments_are_not_shown_and_line_numbers_hold() {
        let read = read("---\nx: @a.md\n---\n<!-- a\nb --> c\n\n- x\n  <!-- d -->\n");
        assert_eq!(read.shown, "\n\n\n\n c\n\n- x\n  <!-- d -->\n");
        assert_eq!(read.imports, []);
        assert_eq!(super::read("<!-- only -->\n").shown.trim(), "");
    }
}
