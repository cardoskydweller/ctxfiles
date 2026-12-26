// The frontmatter of a rules file, and whether its `paths` scope the rule. Claude Code reads the block as YAML. When that
// fails, it puts quotes around the values that hold a sign of YAML (`paths: **/*.ts`), and reads the block again. When
// that fails too, it ignores the block, and the rule loads for every file. So the check must know what is valid YAML.
//
// This reads the YAML that a frontmatter block has: maps, lists, texts, `|` and `>`, `[a, b]` and `{a: b}`. It does not
// know an alias (`*name`) of an anchor, a key that is a list or a map, or a second document.

const LARGEST: usize = 64 * 1024;
/// Lists in lists: enough for every real block, and not enough to use up the stack.
const DEEPEST: usize = 64;

/// The block between a first line of `---` and the next `---`, wherever that stands, and where the body starts.
pub fn split(text: &str) -> (&str, usize) {
    let Some(rest) = text.strip_prefix("---") else { return ("", 0) };
    let gap = rest.len() - rest.trim_start().len();
    let Some(start) = rest[..gap].rfind('\n') else { return ("", 0) };
    let Some(end) = rest[gap..].find("---") else { return ("", 0) };
    let mut body = 3 + gap + end + 3;
    body += text[body..].find(|c| !matches!(c, ' ' | '\t' | '\r')).unwrap_or(0);
    // The white space before the block has the indent of its first key.
    (if end <= LARGEST { &rest[start + 1..gap + end] } else { "" }, body)
}

pub fn has_paths(block: &str) -> bool {
    let Some(value) = parse(block).or_else(|| parse(&repaired(block))) else { return false };
    let Value::Map(keys) = value else { return false };
    let Some((_, paths)) = keys.into_iter().rfind(|(key, _)| key == "paths") else { return false };
    let mut patterns = Vec::new();
    paths.texts(&mut patterns);
    // Claude Code cuts `/**` from the end of a pattern. A rule for every file (`**`) is a rule for no file in particular.
    patterns.iter().flat_map(|p| p.split(',')).map(str::trim).any(|p| !matches!(p.strip_suffix("/**").unwrap_or(p), "" | "**"))
}

/// The block with quotes around the values of its plain top-level keys that hold a sign of YAML.
fn repaired(block: &str) -> String {
    let line = |line: &str| {
        let rest = line.trim_start_matches('\t');
        let line = "  ".repeat(line.len() - rest.len()) + rest;
        let Some((key, value)) = line.split_once(':') else { return line };
        let text = value.trim();
        let plain_key = !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphabetic() || matches!(b, b'_' | b'-'));
        let whole = text.starts_with(['"', '\'']) || (text.starts_with('[') && Flow::whole(text).is_some());
        let sign = text.contains(['{', '}', '[', ']', '*', '&', '#', '!', '|', '>', '%', '@', '`']) || text.contains(": ");
        if !plain_key || !value.starts_with([' ', '\t']) || whole || !sign {
            return line;
        }
        format!("{key}: \"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    };
    block.lines().map(line).collect::<Vec<_>>().join("\n")
}

enum Value {
    Text(String),
    List(Vec<Value>),
    Map(Vec<(String, Value)>),
    /// Null, true, false or a number: no pattern.
    Other,
}

impl Value {
    fn plain(text: &str) -> Value {
        let number = |t: &str| {
            let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
            digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') && digits.parse::<f64>().is_ok()
                || matches!(digits, ".inf" | ".Inf" | ".INF" | ".nan" | ".NaN" | ".NAN")
                || t.strip_prefix("0x").is_some_and(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()))
                || t.strip_prefix("0o").is_some_and(|o| !o.is_empty() && o.bytes().all(|b| (b'0'..=b'7').contains(&b)))
        };
        let word = ["", "~", "null", "Null", "NULL", "true", "True", "TRUE", "false", "False", "FALSE"].contains(&text);
        if word || number(text) { Value::Other } else { Value::Text(text.to_string()) }
    }

    fn texts(self, out: &mut Vec<String>) {
        match self {
            Value::Text(text) => out.push(text),
            Value::List(items) => items.into_iter().for_each(|i| i.texts(out)),
            Value::Map(_) | Value::Other => {}
        }
    }
}

/// `None` when the block is not valid.
fn parse(block: &str) -> Option<Value> {
    let lines: Vec<&str> = block.lines().collect();
    let tab = |l: &&str| l[..l.len() - l.trim_start().len()].contains('\t') && !l.trim_start().starts_with('#') && !l.trim().is_empty();
    if lines.iter().any(tab) {
        return None;
    }
    let mut block = Block { lines, at: 0, column: 0, depth: 0 };
    let value = block.node(-1, false)?;
    block.next().is_none().then_some(value)
}

fn is_item(text: &str) -> bool {
    text == "-" || text.starts_with("- ") || text.starts_with("-\t")
}

/// The key that starts `text`, and where its colon is.
fn key(text: &str) -> Option<(String, usize)> {
    let ends = |at: usize| text[at + 1..].is_empty() || text[at + 1..].starts_with([' ', '\t']);
    if text.starts_with(['"', '\'']) {
        let (name, end) = quoted(text)?;
        let colon = end + text[end..].find(|c| c != ' ')?;
        return (text[colon..].starts_with(':') && ends(colon)).then_some((name, colon));
    }
    if text.starts_with(['[', '{', '%', '@', '`', '*', '&', '!', '|', '>']) {
        return None;
    }
    let colon = text.match_indices(':').map(|(at, _)| at).find(|&at| ends(at))?;
    (!text[..colon].contains(" #")).then(|| (text[..colon].trim().to_string(), colon))
}

/// The text of a value in quotes at the start of `s`, and where it ends.
fn quoted(s: &str) -> Option<(String, usize)> {
    let quote = s.chars().next()?;
    let mut text = String::new();
    let mut chars = s.char_indices().skip(1).peekable();
    while let Some((at, c)) = chars.next() {
        if c == quote {
            if quote == '"' || chars.next_if(|&(_, c)| c == '\'').is_none() {
                return Some((text, at + 1));
            }
        } else if c == '\\' && quote == '"' {
            let (_, escape) = chars.next()?;
            if !"0abtnvfre \"/\\N_LPxuU\n\t".contains(escape) {
                return None;
            }
        }
        text.push(c);
    }
    None
}

fn without_comment(text: &str) -> &str {
    text.split(" #").next().unwrap_or(text).trim_end()
}

struct Block<'a> {
    lines: Vec<&'a str>,
    at: usize,
    /// Where the unread part of the line starts.
    column: usize,
    depth: usize,
}

impl<'a> Block<'a> {
    /// The next text that is no comment, and its indent.
    fn next(&mut self) -> Option<(i32, &'a str)> {
        loop {
            let line = *self.lines.get(self.at)?;
            let text = line[self.column..].trim_start();
            if text.is_empty() || text.starts_with('#') {
                self.next_line();
            } else {
                return Some(((line.len() - text.len()) as i32, text.trim_end()));
            }
        }
    }

    fn next_line(&mut self) {
        self.at += 1;
        self.column = 0;
    }

    /// The value that stands deeper than `parent`. `inline`: it starts on the line of its key.
    fn node(&mut self, parent: i32, inline: bool) -> Option<Value> {
        let Some((indent, text)) = self.next().filter(|n| n.0 > parent) else { return Some(Value::Other) };
        if self.depth == DEEPEST || (inline && (is_item(text) || text.starts_with("? "))) {
            return None;
        }
        self.depth += 1;
        let value = if is_item(text) {
            self.list(indent)
        } else if !inline && (key(text).is_some() || text.starts_with("? ")) {
            self.map(indent)
        } else {
            self.scalar(parent, text)
        };
        self.depth -= 1;
        value
    }

    fn list(&mut self, indent: i32) -> Option<Value> {
        let mut items = Vec::new();
        while let Some((at, text)) = self.next().filter(|n| n.0 >= indent) {
            if at > indent {
                return None;
            }
            if !is_item(text) {
                break;
            }
            self.column = indent as usize + 1;
            items.push(self.node(indent, false)?);
        }
        Some(Value::List(items))
    }

    fn map(&mut self, indent: i32) -> Option<Value> {
        let mut keys = Vec::new();
        while let Some((at, text)) = self.next().filter(|n| n.0 >= indent) {
            if at > indent {
                return None;
            }
            if text.starts_with("? ") {
                self.next_line();
                continue;
            }
            let (name, colon) = key(text)?;
            let line = self.at;
            self.column = indent as usize + colon + 1;
            let value = match self.next() {
                Some((at, text)) if self.at > line && at == indent && is_item(text) => self.list(indent)?,
                _ => self.node(indent, self.at == line)?,
            };
            keys.push((name, value));
        }
        Some(Value::Map(keys))
    }

    fn scalar(&mut self, parent: i32, text: &'a str) -> Option<Value> {
        match text.chars().next()? {
            '|' | '>' => {
                let header = &without_comment(text)[1..];
                if !header.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-')) {
                    return None;
                }
                // The header or the first line gives the indent of the text.
                let first = self.lines[self.at + 1..].iter().find(|l| !l.trim().is_empty());
                let indent = match header.bytes().find(u8::is_ascii_digit) {
                    Some(digit) => parent.max(0) + i32::from(digit - b'0'),
                    None => first.map_or(0, |l| (l.len() - l.trim_start().len()) as i32),
                };
                Some(Value::Text(self.deeper(parent.max(indent - 1), false)))
            }
            '"' | '\'' => {
                let all = text.to_string() + &self.deeper(parent, false);
                let (value, end) = quoted(&all)?;
                only_comments(&all[end..]).then_some(Value::Text(value))
            }
            '[' | '{' => {
                let all = text.to_string() + &self.deeper(parent, true);
                let mut flow = Flow { text: &all, at: 0 };
                let value = flow.value(0)?;
                only_comments(&all[flow.at..]).then_some(value)
            }
            '&' | '!' => {
                let name = text.split([' ', '\t']).next()?.len();
                let line = self.at;
                self.column = self.lines[line].len() - self.lines[line][self.column..].trim_start().len() + name;
                self.next();
                self.node(parent, self.at == line)
            }
            '*' | '@' | '`' | '%' | ']' | '}' => None,
            _ => {
                if key(text).is_some() {
                    return None;
                }
                let mut all = without_comment(text).to_string();
                let mut comment = all != text;
                self.next_line();
                let mut from = self.at;
                while let Some((_, text)) = self.next().filter(|n| n.0 > parent) {
                    // A comment ends the text, so a line after it is a mistake, as a key is.
                    comment |= self.lines[from..self.at].iter().any(|l| !l.trim().is_empty());
                    if comment || key(text).is_some() {
                        return None;
                    }
                    let part = without_comment(text);
                    comment = part != text;
                    all = all + " " + part;
                    self.next_line();
                    from = self.at;
                }
                Some(Value::plain(&all))
            }
        }
    }

    /// The lines below this one that are deeper than `parent`. `closing`: also a line that starts with the end of a list
    /// or a map in brackets.
    fn deeper(&mut self, parent: i32, closing: bool) -> String {
        let mut all = String::new();
        self.next_line();
        while let Some(line) = self.lines.get(self.at) {
            let text = line.trim_start();
            let ends = closing && text.starts_with([']', '}']);
            if !text.is_empty() && (line.len() - text.len()) as i32 <= parent && !ends {
                break;
            }
            all = all + "\n" + line;
            self.next_line();
        }
        all
    }
}

/// Only comments stand in `rest`, which follows a value.
fn only_comments(rest: &str) -> bool {
    rest.is_empty() || (rest.starts_with([' ', '\n']) && rest.lines().all(|l| l.trim().is_empty() || l.trim_start().starts_with('#')))
}

/// `[a, "b"]` and `{a: b}`
struct Flow<'a> {
    text: &'a str,
    at: usize,
}

impl Flow<'_> {
    /// The value, when it is all of `text`.
    fn whole(text: &str) -> Option<Value> {
        let mut flow = Flow { text, at: 0 };
        let value = flow.value(0)?;
        (flow.at == text.len()).then_some(value)
    }

    /// The next character that is no white space and in no comment.
    fn next(&mut self) -> Option<char> {
        loop {
            let rest = &self.text[self.at..];
            let text = rest.trim_start();
            self.at += rest.len() - text.len();
            if !text.starts_with('#') || text.len() == rest.len() {
                return text.chars().next();
            }
            self.at += text.find('\n')?;
        }
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        let open = self.next()?;
        match open {
            '[' | '{' => {
                let close = if open == '[' { ']' } else { '}' };
                self.at += 1;
                let mut items = Vec::new();
                loop {
                    if self.next()? != close {
                        if depth == DEEPEST {
                            return None;
                        }
                        items.push(self.value(depth + 1)?);
                        if self.next()? == ':' {
                            self.at += 1;
                            if !matches!(self.next()?, ',' | ']' | '}') {
                                self.value(depth + 1)?;
                            }
                            items.pop();
                        }
                    }
                    match self.next()? {
                        ',' => self.at += 1,
                        c if c == close => break,
                        _ => return None,
                    }
                }
                self.at += 1;
                Some(if open == '[' { Value::List(items) } else { Value::Map(Vec::new()) })
            }
            '"' | '\'' => {
                let (text, end) = quoted(&self.text[self.at..])?;
                self.at += end;
                Some(Value::Text(text))
            }
            '*' | '&' | '!' | '|' | '>' | '%' | '@' | '`' | '#' | ',' | ']' | '}' => None,
            _ => {
                let rest = &self.text[self.at..];
                let ends = |(at, c): (usize, char)| {
                    matches!(c, ',' | '[' | ']' | '{' | '}')
                        || (c == ':' && rest[at + 1..].starts_with([' ', '\n', ',', ']', '}']))
                        || (c == '#' && rest[..at].ends_with(' '))
                };
                let end = rest.char_indices().find(|&i| ends(i)).map_or(rest.len(), |i| i.0);
                self.at += end;
                Some(Value::plain(rest[..end].trim()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conditional(text: &str) -> bool {
        has_paths(split(text).0)
    }

    #[test]
    fn paths_scopes_a_rule() {
        for front in [
            "paths:\n  - \"src/**\"",
            "paths: src/**",
            "paths: [\"a\", \"b\"]",
            "paths: [\n  \"a\",\n  \"b\"\n]",
            "paths:\n- a\nfoo: b",
            "\"paths\": a",
            "paths : a",
            "  paths: a",
            "\n\npaths: a",
            "paths:\n  src/**",
            "paths: >\n  a",
            "paths:\n  - |-\n    a",
            "paths: # c\n  - a",
            "paths:\n  - \"a\"\n  # - \"b\"\n\n  - \"c\" # d",
            "paths:\n  - \"**\"\n  - \"**/*\"",
            "paths:\n  - - a",
            "paths: 2026-01-01",
            "paths: ?a",
            "paths: &x a",
            "paths:\n  - 'it''s'",
            "paths:\npaths: a",
            "description: it's \"b\"\npaths: a",
            "description: \"some text\n  that goes on\"\npaths: a",
            "description: >\n  text: with *stars*\n  - and \"quotes\npaths: a",
            "x:\n  - - b\n    - c: d\n      e: f\n  -\n    - g\npaths: a",
            "x: {b: c,\n  d: e\n}\npaths: a",
            "paths: |\n  a\n # b",
            "paths: |1\n   a\n  b",
        ] {
            assert!(conditional(&format!("---\n{front}\n---\nx")), "{front}");
        }
        assert!(conditional("---\r\npaths:\r\n  - \"a\"\r\n---\r\nx"));
        assert!(conditional("---  \npaths: a ---\nx"));
    }

    #[test]
    fn a_block_without_a_pattern_scopes_nothing() {
        for front in [
            "description: x",
            "Paths: a",
            "# paths: a",
            "foo:\n  paths: a",
            "foo: |\n  a\n  paths: b",
            "paths:a",
            "paths:",
            "paths: # c",
            "paths: ~",
            "paths: null",
            "paths: 3",
            "paths: 0x1f",
            "paths: .inf",
            "paths: true",
            "paths: \"\"",
            "paths: \",\"",
            "paths: []",
            "paths: [\"\"]",
            "paths: {a: b}",
            "paths: {a}",
            "paths:\n  a: b",
            "paths:\n  - a: b",
            "paths:\n  - {a}",
            "paths:\n  - 3",
            "paths:\n  -",
            "paths: !a",
            "paths: &a",
            "paths: \"**\"",
            "paths: /**",
            "paths: \"**/**\"",
            "paths: a\npaths:",
            "- paths: a",
        ] {
            assert!(!conditional(&format!("---\n{front}\n---\nx")), "{front}");
        }
        for text in
            ["\n---\npaths: a\n---\nx", " ---\npaths: a\n---\nx", "x\n---\npaths: a\n---", "----\npaths: a\n----\nx", "---\npaths: a\nx"]
        {
            assert!(!conditional(text), "{text}");
        }
        assert!(!conditional(&format!("---\npaths: a\nfoo: {}\n---\nx", "b".repeat(LARGEST))));
    }

    #[test]
    fn a_value_with_a_sign_of_yaml_is_read_as_text() {
        for front in [
            "paths: **/*.ts",
            "paths: {a,b}/*.ts",
            "paths: [a]/b",
            "paths: [**/*.ts, b]",
            "paths: [",
            "paths: `a`",
            "paths: a: b",
            "paths:\n\t- a",
            "paths:\t**/*.ts",
            "description: a: b\npaths: a",
            "description: @b\npaths: a",
            "globs: *.ts, *.js\npaths: src/**, lib/**\nalwaysApply: false",
            // The quotes make a text of what was a comment or a map.
            "paths: # c\nx: *a",
            "paths: {}\nx: *a",
        ] {
            assert!(conditional(&format!("---\n{front}\n---\nx")), "{front}");
        }
    }

    #[test]
    fn a_block_that_is_no_yaml_scopes_nothing() {
        for front in [
            "paths:\n  - **/*.ts",
            "paths:\n  - a\n  - *.b",
            "paths:\n  - {a,b}/*.ts",
            "paths:\n  - [a]/x",
            "paths:\n  - [**/*.ts]",
            "paths:\n  - @a",
            "paths:\n  - \"a\" b",
            "paths:\n  - \"a",
            "paths: - a",
            "paths: ? a",
            "paths: \"a\", \"b\"",
            "globs:\n  - *.ts\npaths: a",
            "description: \"a\" b\npaths: a",
            "description: \"C:\\dir\"\npaths: a",
            "foo bar\npaths: a",
            // The quotes are only for a plain key at the start of a line.
            " paths: *a",
            "\"paths\": *a",
            "paths : *a",
            "x:\n  y: *b\npaths: a",
            // A text in quotes has no more lines.
            "paths: >\n  a\nx: *b",
            "paths: # c\n  - a\nx: *b",
            // Wrong indents
            "paths:\n  - a\n  b",
            "paths:\n  - a\n - b",
            "paths: a\n  b: c",
            "  paths: a\nfoo: b",
            "foo: b\n  paths: a\npaths: c",
            "x: a\n\tpaths: b",
            "x:\n  - b\n  c: d\npaths: a",
            "x: \"b\nc\"\npaths: a",
            "paths: [\n\"a\"\n]",
            "paths: a\nfoo",
            "x: |x\n  a\npaths: a",
            "paths: |\n  a\n b",
            "paths: |\n  a\n # b\n  c",
            "paths:\n  a # c\n  b",
            "paths:\n  a\n  # c\n  b",
            // Only the tabs at the start of a line become spaces.
            "paths:\n \t- a",
        ] {
            assert!(!conditional(&format!("---\n{front}\n---\nx")), "{front}");
        }
    }

    #[test]
    fn a_block_made_to_be_slow_or_deep_ends() {
        for text in ["- ", "[", "{a: ", "\"", "? ", "&a ", "a: ", "[a, ", "'", "a\n ", "- a\n", "x: \"a\"\n\n"] {
            conditional(&format!("---\nx:\n  {}\n---\nx", text.repeat(60_000 / text.len())));
            conditional(&format!("---\npaths: {}\n---\nx", text.repeat(60_000 / text.len())));
        }
    }
}
