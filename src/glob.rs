// The patterns of `claudeMdExcludes`, with the rules of Claude Code 2.1.358. Its answers are the ones of the JavaScript
// library picomatch 4 with the option `dot`, so that library can answer a doubt about a pattern.
//
//     *  ?  [a-z]  [^a]  [[:digit:]]  {a,b}  {a..c}  (a|b)  @(a|b)  ?(a)  *(a)  +(a)  !(a)  "text"   inside a name
//     **   across folders            !   at the start: every other path
//
// A settings file of a cloned repository gives patterns, so the caller gives a limit for the work.
use std::collections::{HashMap, HashSet};

/// Claude Code ends with an error when a pattern is longer, and starts no session.
const LONGEST: usize = 65536;
/// How many groups can be open at one place: each one is a call on the stack.
const DEEPEST: usize = 100;

enum Node {
    Char(char),
    /// One character that is in the ranges, or, with `true`, one that is not.
    Class(bool, Vec<(char, char)>),
    /// `*`
    Star,
    /// `**`
    Deep,
    /// `**/`: no folder, or some folders
    Folders,
    Group(Vec<Vec<Node>>, Times),
    /// Takes no text: what comes next starts with one of these, or, with `not`, with none. `end`: and it ends there.
    Look { alts: Vec<Vec<Node>>, not: bool, end: bool },
}

/// How often a group can be there: also no time, also more than one time.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Times {
    none: bool,
    more: bool,
}
const ONCE: Times = Times { none: false, more: false };

pub struct Pattern {
    text: Vec<char>,
    not: bool,
    /// Empty when the pattern is broken: then it matches nothing, also with a `!`.
    alts: Vec<Vec<Node>>,
}

/// A text as JavaScript counts it: an emoji is two characters, here two of the private ones.
pub fn chars(text: &str) -> Vec<char> {
    text.encode_utf16().filter_map(|u| char::from_u32(u.into()).or(char::from_u32(0xF0000 + u32::from(u)))).collect()
}

impl Pattern {
    /// `folder` is a text, and `glob` after it is a pattern. None when the pattern is too long or too deep.
    pub fn new(folder: &str, glob: &str) -> Option<Pattern> {
        let (folder, glob) = (chars(folder), chars(glob));
        if folder.len() + glob.len() > LONGEST {
            return None;
        }
        // The last `!` of `!!(…)` belongs to the group.
        let marks = glob.iter().take_while(|&&c| c == '!').count();
        let marks = marks - usize::from(marks > 0 && glob.get(marks) == Some(&'('));
        let mut rest = &glob[marks..];
        while let ['.', '/', tail @ ..] = rest {
            rest = tail;
        }
        let mut alts = match parse(rest, if folder.is_empty() { Prev::Start } else { Prev::Text }) {
            Ok(alts) => alts,
            Err(Fault::Broken) => Vec::new(),
            Err(Fault::TooDeep) => return None,
        };
        if let Some(first) = alts.first_mut() {
            first.splice(0..0, folder.iter().map(|&c| Node::Char(c)));
        }
        Some(Pattern { not: marks % 2 == 1 && !alts.is_empty(), alts, text: [folder, glob].concat() })
    }

    /// None when `work` is not enough. One unit is one character of the path at one place of the pattern.
    pub fn matches(&self, path: &[char], work: &mut u64) -> Option<bool> {
        let mut end = vec![false; path.len() + 1];
        end[path.len()] = true;
        *work = work.checked_sub(end.len() as u64)?; // a broken pattern has no part that counts
        let found = path == self.text || any(&self.alts, path, &end, work)?[0];
        Some(if self.not { !found && !path.iter().any(|&c| ends_line(c)) } else { found })
    }
}

/// `**`, and a `!` at the start, do not go over the end of a line. The name of a folder can hold one.
fn ends_line(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `next[j]`: the rest of the pattern matches the path from `j`. The answer is the same for one of `alts` and then that rest.
fn any(alts: &[Vec<Node>], path: &[char], next: &[bool], work: &mut u64) -> Option<Vec<bool>> {
    let mut found = vec![false; next.len()];
    for alt in alts {
        let mut at = next.to_vec();
        all(alt, path, &mut at, work)?;
        add(&mut found, &at);
    }
    Some(found)
}

/// The same for all of `nodes`, from the last one to the first. `at` starts as `next`, and is then the answer.
fn all(nodes: &[Node], path: &[char], at: &mut Vec<bool>, work: &mut u64) -> Option<()> {
    let n = path.len();
    let round = at.len() as u64;
    *work = work.checked_sub(round)?;
    for node in nodes.iter().rev() {
        if !at.contains(&true) {
            break;
        }
        let units = if let Node::Class(_, ranges) = node { ranges.len() as u64 + 1 } else { 1 };
        *work = work.checked_sub(round * units)?;
        match node {
            Node::Char(c) => one(path, at, |p| p == *c),
            Node::Class(not, ranges) => one(path, at, |p| ranges.iter().any(|&(a, b)| (a..=b).contains(&p)) != *not),
            Node::Star => (0..n).rev().for_each(|j| at[j] |= path[j] != '/' && at[j + 1]),
            Node::Deep => (0..n).rev().for_each(|j| at[j] |= !ends_line(path[j]) && at[j + 1]),
            Node::Folders => {
                let mut deeper = false; // a later folder of the path starts a match
                for j in (0..n).rev() {
                    deeper = if path[j] == '/' { at[j + 1] } else { deeper && !ends_line(path[j]) };
                    at[j] |= deeper;
                }
            }
            Node::Group(alts, times) => {
                let next = at.clone();
                let mut found = any(alts, path, at, work)?;
                while times.more && found.iter().zip(&*at).any(|(f, a)| f > a) {
                    add(at, &found);
                    found = any(alts, path, at, work)?;
                }
                if times.none {
                    add(&mut found, &next);
                }
                *at = found;
            }
            Node::Look { alts, not, end } => {
                let mut after = vec![!end; n + 1];
                after[n] = true;
                let found = any(alts, path, &after, work)?;
                at.iter_mut().zip(found).for_each(|(a, f)| *a &= f != *not);
            }
        }
    }
    Some(())
}

fn one(path: &[char], at: &mut [bool], is: impl Fn(char) -> bool) {
    for (j, &c) in path.iter().enumerate() {
        at[j] = is(c) && at[j + 1];
    }
    at[path.len()] = false;
}

fn add(to: &mut [bool], from: &[bool]) {
    to.iter_mut().zip(from).for_each(|(t, f)| *t |= f);
}

enum Fault {
    /// Claude Code makes a regular expression of the pattern, and this one gives none.
    Broken,
    TooDeep,
}

/// What is before the current place. Some signs have another meaning after it.
#[derive(Clone, Copy, PartialEq)]
enum Prev {
    Start,
    /// `first`: the pattern starts with it. `after_star`: it follows a star.
    Slash { first: bool, after_star: bool },
    OpenParen,
    OpenBrace,
    Comma,
    Star,
    Bracket,
    Paren,
    Brace,
    Text,
}

struct Parser<'a> {
    p: &'a [char],
    i: usize,
    prev: Prev,
    /// The place of the `)` or the `}` for each `(` and `{` that has one.
    close: HashMap<usize, usize>,
    /// Each `{` with a comma, and each one with `..`.
    choices: HashSet<usize>,
    ranges: HashSet<usize>,
    last_bracket: usize,
    /// How many are open here.
    parens: usize,
    braces: usize,
    /// The group of a sign that is open here has a `/` and a `*` of its own.
    has: (bool, bool),
}

fn parse(p: &[char], prev: Prev) -> Result<Vec<Vec<Node>>, Fault> {
    let last_bracket = p.iter().rposition(|&c| c == ']').unwrap_or(0);
    let (close, choices, ranges) = Default::default();
    let mut parser = Parser { p, i: 0, prev, close, choices, ranges, last_bracket, parens: 0, braces: 0, has: (false, false) };
    parser.pairs()?;
    parser.alts(p.len(), false)
}

impl Parser<'_> {
    fn pairs(&mut self) -> Result<(), Fault> {
        let p = self.p;
        let mut open: Vec<usize> = Vec::new();
        let last_brace = |open: &[usize]| open.iter().rposition(|&o| p[o] == '{');
        let mut i = 0;
        while i < p.len() {
            let top = open.last().map(|&o| p[o]);
            match p[i] {
                '"' => i += p[i + 1..].iter().take_while(|&&c| c != '"').count() + 1,
                '[' if i < self.last_bracket => i += class(&p[i..])?.1 - 1,
                '(' | '{' if open.len() == DEEPEST => return Err(Fault::TooDeep),
                '(' | '{' => open.push(i),
                ')' if top == Some('(') => drop(self.close.insert(open.pop().unwrap_or_default(), i)),
                ')' if open.iter().any(|&o| p[o] == '(') => return Err(Fault::Broken),
                '}' => {
                    if let Some(k) = last_brace(&open) {
                        self.close.insert(open[k], i);
                        open.truncate(k);
                    }
                }
                ',' if top == Some('{') => drop(self.choices.insert(open[open.len() - 1])),
                '.' if p.get(i + 1) == Some(&'.') => {
                    self.ranges.extend(last_brace(&open).map(|k| open[k]));
                    i += 1;
                }
                _ => {}
            }
            i += 1;
        }
        if last_brace(&open).is_some() { Err(Fault::Broken) } else { Ok(()) }
    }

    /// The texts up to `end` that a `|` separates, and in a `{a,b}` also a comma.
    fn alts(&mut self, end: usize, choice: bool) -> Result<Vec<Vec<Node>>, Fault> {
        let (mut done, mut nodes) = (Vec::new(), Vec::new());
        while self.i < end {
            let (at, c) = (self.i, self.p[self.i]);
            self.i += 1;
            let mut prev = Prev::Text;
            match c {
                '\0' => prev = self.prev,
                '"' => {
                    let before = nodes.len();
                    nodes.extend(self.p[self.i..].iter().take_while(|&&c| c != '"').map(|&c| Node::Char(c)));
                    self.i += nodes.len() - before + 1;
                }
                '!' | '?' | '@' | '*' | '+' if self.starts_group(at) => {
                    nodes.push(self.signed_group(c)?);
                    prev = Prev::Paren;
                }
                '(' => match (self.close.get(&at), self.p.get(at + 1), self.p.get(at + 2)) {
                    (None, ..) => {
                        nodes.push(Node::Char(c));
                        self.parens += 1;
                        prev = Prev::OpenParen;
                    }
                    // A look back, which nobody writes here, and the sign of a group after a `?` that has no place there.
                    (Some(_), Some('?'), Some('<')) => return Err(Fault::Broken),
                    (Some(_), Some('?'), Some('!')) if self.p.get(at + 3) == Some(&'(') => return Err(Fault::Broken),
                    (Some(&close), Some('?'), Some(kind @ (':' | '=' | '!'))) => {
                        let alts = self.group(at + 3, close, Prev::Text)?;
                        nodes.push(match kind {
                            ':' => Node::Group(alts, ONCE),
                            _ => Node::Look { alts, not: *kind == '!', end: false },
                        });
                        prev = Prev::Paren;
                    }
                    (Some(&close), ..) => {
                        nodes.push(Node::Group(self.group(at + 1, close, Prev::OpenParen)?, ONCE));
                        prev = Prev::Paren;
                    }
                },
                ')' => {
                    nodes.push(Node::Char(c));
                    prev = Prev::Paren;
                }
                '{' => {
                    let &close = self.close.get(&at).ok_or(Fault::Broken)?;
                    self.braces += 1;
                    self.prev = Prev::OpenBrace;
                    if self.ranges.contains(&at) {
                        nodes.extend(range(&self.p[at + 1..close])?);
                    } else if self.choices.contains(&at) {
                        nodes.push(Node::Group(self.alts(close, true)?, ONCE));
                    } else {
                        nodes.push(Node::Char(c)); // `{a}` is a text, and its `}` comes later
                        continue;
                    }
                    self.i = close + 1;
                    self.braces -= 1;
                    prev = Prev::Brace;
                }
                '}' => {
                    nodes.push(Node::Char(c));
                    if self.braces > 0 {
                        self.braces -= 1;
                        prev = Prev::Brace;
                    }
                }
                ',' if choice => {
                    done.push(std::mem::take(&mut nodes));
                    prev = Prev::Comma;
                }
                ',' => {
                    nodes.push(Node::Char(c));
                    prev = Prev::Comma;
                }
                '|' => done.push(std::mem::take(&mut nodes)),
                '[' => {
                    let (node, len) = if at < self.last_bracket { class(&self.p[at..])? } else { (Node::Char(c), 1) };
                    nodes.push(node);
                    self.i = at + len;
                    prev = Prev::Bracket;
                }
                '/' => {
                    self.has.0 = true;
                    nodes.push(Node::Char(c));
                    prev = Prev::Slash { first: self.prev == Prev::Start, after_star: self.prev == Prev::Star };
                }
                '?' => match (self.prev, nodes.pop()) {
                    (Prev::Paren, Some(Node::Group(alts, times))) if times != ONCE => nodes.push(Node::Group(alts, times)),
                    (Prev::Paren, Some(node)) => nodes.push(repeat(node, Times { none: true, more: false })),
                    (before, node) => {
                        nodes.extend(node);
                        nodes.push(if before == Prev::OpenParen { Node::Char(c) } else { Node::Class(true, vec![('/', '/')]) });
                    }
                },
                '+' if self.repeats() => match nodes.pop() {
                    Some(node @ (Node::Char(_) | Node::Class(..) | Node::Group(_, ONCE))) => {
                        nodes.push(repeat(node, Times { none: false, more: true }));
                    }
                    _ => return Err(Fault::Broken),
                },
                '*' => prev = self.stars(at, &mut nodes),
                _ => nodes.push(Node::Char(c)),
            }
            self.prev = prev;
        }
        done.push(nodes);
        Ok(done)
    }

    /// A `+` that repeats what is before it, and not a text.
    fn repeats(&self) -> bool {
        match self.prev {
            Prev::OpenParen => false,
            Prev::Bracket | Prev::Paren | Prev::Brace | Prev::OpenBrace => true,
            _ => self.parens > 0,
        }
    }

    /// The sign at `at` and a `(` after it start a group, and not a `(?:`.
    fn starts_group(&self, at: usize) -> bool {
        let next = |n: usize| self.p.get(at + n);
        next(1) == Some(&'(')
            && match self.p[at] {
                '*' => next(2).is_some_and(|&c| c != '?'),
                '?' if self.prev == Prev::OpenParen => false,
                '!' => next(2) != Some(&'?') || !matches!(next(3), Some('=' | '!' | '<' | ':')),
                _ => next(2) != Some(&'?'),
            }
    }

    fn group(&mut self, from: usize, close: usize, prev: Prev) -> Result<Vec<Vec<Node>>, Fault> {
        self.i = from;
        self.prev = prev;
        self.parens += 1;
        let alts = self.alts(close, false)?;
        self.parens -= 1;
        self.i = close + 1;
        Ok(alts)
    }

    /// `@(…)`, `?(…)`, `*(…)`, `+(…)` or `!(…)`. The place is after the sign.
    fn signed_group(&mut self, sign: char) -> Result<Node, Fault> {
        let from = self.i + 1;
        let &close = self.close.get(&self.i).ok_or(Fault::Broken)?;
        if sign == '@' {
            return Ok(Node::Group(self.group(from, close, Prev::OpenParen)?, ONCE));
        }
        let around = (self.has.0, self.has.1 || sign == '*');
        self.has = (false, false);
        let mut alts = self.group(from, close, Prev::OpenParen)?;
        let (has_slash, has_star) = std::mem::replace(&mut self.has, around);
        if sign != '!' {
            return Ok(Node::Group(alts, Times { none: sign != '+', more: sign != '?' }));
        }
        // What `!(…)` refuses is only the start of a name: `!(a).md` does not match `ab.md`. With a star in it, or at the end of
        // the pattern, it refuses the whole name.
        let after = &self.p[close + 1..];
        let deep = has_slash && close - from > 1;
        let mut end = deep || after.iter().all(|&c| c == ')');
        if has_star && after.len() > 1 && after[0] == '.' && !after[1..].iter().any(|c| matches!(c, '.' | '/')) {
            alts = vec![vec![Node::Group(alts, ONCE), Node::Group(parse(after, Prev::Start)?, ONCE)]];
            end = false;
        }
        let star = if deep { Node::Deep } else { Node::Star };
        Ok(Node::Group(vec![vec![Node::Look { alts, not: true, end }, star]], ONCE))
    }

    /// The stars from `at`. Two of them are a `**` when they are a whole name.
    fn stars(&mut self, at: usize, nodes: &mut Vec<Node>) -> Prev {
        self.has.1 = true;
        let p = self.p;
        let count = p[at..].iter().take_while(|&&c| c == '*').count();
        let starts = match self.prev {
            Prev::Start | Prev::Slash { .. } | Prev::OpenParen | Prev::Paren => true,
            Prev::Comma | Prev::OpenBrace | Prev::Brace => self.braces > 0,
            _ => false,
        };
        self.i = at + count;
        // The last star of `a**(b)` belongs to the group.
        if self.starts_group(at + count - 1) && (count == 2 || !starts) {
            self.i -= 1;
        }
        let ends = match p.get(self.i) {
            None | Some('/' | '(' | ')' | '{') => true,
            Some(',' | '}') => self.braces > 0,
            Some('@') => self.starts_group(self.i),
            Some(_) => false,
        };
        if self.i != at + 2 || !starts || !ends {
            nodes.push(Node::Star);
            return Prev::Star;
        }
        let slash = |i: usize| p.get(i) == Some(&'/');
        while slash(self.i) && p[self.i + 1..].starts_with(&['*', '*']) && (self.i + 3 == p.len() || slash(self.i + 3)) {
            self.i += 3;
        }
        match self.prev {
            Prev::Start | Prev::Slash { first: false, .. } if slash(self.i) => {
                self.i += 1;
                nodes.push(Node::Folders);
                return Prev::Slash { first: false, after_star: true };
            }
            // `/a/**` matches `/a` too.
            Prev::Slash { first: false, after_star: false } if self.i == p.len() => {
                nodes.pop();
                nodes.push(Node::Group(vec![vec![Node::Char('/'), Node::Deep], Vec::new()], ONCE));
            }
            _ => nodes.push(Node::Deep),
        }
        Prev::Star
    }
}

fn repeat(node: Node, times: Times) -> Node {
    match node {
        Node::Group(alts, ONCE) => Node::Group(alts, times),
        node => Node::Group(vec![vec![node]], times),
    }
}

/// The class that starts at the `[` of `p`, and its length.
fn class(p: &[char]) -> Result<(Node, usize), Fault> {
    let not = p.get(1) == Some(&'^');
    let start = 1 + usize::from(not);
    let (mut named, mut text, mut i) = (Vec::<(char, char)>::new(), Vec::new(), start);
    loop {
        match p.get(i) {
            None => return Err(Fault::Broken),
            Some(']') if i > start => break,
            Some(&c) => {
                if c == '[' && p.get(i + 1) == Some(&':') {
                    let name: String = p[i + 2..].iter().take_while(|c| c.is_ascii_lowercase()).collect();
                    let ranges = named_class(&name);
                    if !ranges.is_empty() && p.get(i + 2 + name.len()) == Some(&':') {
                        named.extend(ranges);
                        i += name.len() + 4;
                        continue;
                    }
                }
                text.push(c);
                i += 1;
            }
        }
    }
    let mut ranges = ranges(&text).ok_or(Fault::Broken)?;
    // `[abc]` without a sign is also the text `[abc]`.
    let is_text = !not && named.is_empty() && !text.iter().any(|&c| "-*+?.^${}(|)[]".contains(c));
    if not && named.is_empty() && !text.contains(&'/') {
        ranges.push(('/', '/'));
    }
    ranges.extend(named);
    let mut node = Node::Class(not, ranges);
    if is_text {
        node = Node::Group(vec![p[..=i].iter().map(|&c| Node::Char(c)).collect(), vec![node]], ONCE);
    }
    Ok((node, i + 1))
}

fn named_class(name: &str) -> &'static [(char, char)] {
    match name {
        "alnum" => &[('a', 'z'), ('A', 'Z'), ('0', '9')],
        "alpha" => &[('a', 'z'), ('A', 'Z')],
        "ascii" => &[('\0', '\x7f')],
        "blank" => &[(' ', ' '), ('\t', '\t')],
        "cntrl" => &[('\0', '\x1f'), ('\x7f', '\x7f')],
        "digit" => &[('0', '9')],
        "graph" => &[('!', '~')],
        "lower" => &[('a', 'z')],
        "print" => &[(' ', '~')],
        "punct" => &[('!', '/'), (':', '@'), ('[', '`'), ('{', '~')],
        "space" => &[(' ', ' '), ('\t', '\r')],
        "upper" => &[('A', 'Z')],
        "word" => &[('A', 'Z'), ('a', 'z'), ('0', '9'), ('_', '_')],
        "xdigit" => &[('A', 'F'), ('a', 'f'), ('0', '9')],
        _ => &[],
    }
}

/// The inside of a class: `a-c` is a range, and one that goes back is a fault.
fn ranges(text: &[char]) -> Option<Vec<(char, char)>> {
    let (mut out, mut i) = (Vec::new(), 0);
    while i < text.len() {
        let to = if i + 2 < text.len() && text[i + 1] == '-' { i + 2 } else { i };
        if text[i] > text[to] {
            return None;
        }
        out.push((text[i], text[to]));
        i = to + 1;
    }
    Some(out)
}

/// The inside of `{a..c}`, which is the class `[a-c]`: its parts in the order of the alphabet, with a `-` between them. So `{1..10}`
/// is `[1-10]`, which is a 1 or a 0.
fn range(text: &[char]) -> Result<Vec<Node>, Fault> {
    let mut parts: Vec<Vec<char>> = Vec::new();
    let (mut goes_on, mut i) = (false, 0);
    while i < text.len() {
        let c = text[i];
        let alone = ",./*?+()".contains(c);
        if matches!(c, '{' | '}') {
            return Err(Fault::Broken);
        } else if c == '.' && text.get(i + 1) == Some(&'.') {
            i += 1;
        } else if let Some(part) = parts.last_mut().filter(|_| goes_on && !alone) {
            part.push(c);
        } else {
            parts.push(vec![c]);
        }
        goes_on = !alone;
        i += 1;
    }
    parts.sort();
    if let Some(ranges) = ranges(&parts.join(&'-')) {
        return Ok(vec![Node::Class(false, ranges)]);
    }
    // No class: the parts are texts, with two characters between them.
    let mut nodes = Vec::new();
    for (n, part) in parts.iter().enumerate() {
        let between = || Node::Class(true, vec![('\n', '\n'), ('\r', '\r'), ('\u{2028}', '\u{2029}')]);
        nodes.extend((0..if n == 0 { 0 } else { 2 }).map(|_| between()));
        nodes.extend(part.iter().map(|&c| Node::Char(c)));
    }
    Ok(nodes)
}

#[cfg(test)]
mod tests {
    use super::{Pattern, chars};

    fn matches(pattern: &str, path: &str) -> bool {
        Pattern::new("", pattern).unwrap().matches(&chars(path), &mut u64::MAX.clone()).unwrap()
    }

    /// Each row is an answer of Claude Code 2.1.358: the names of a folder that the pattern excludes there.
    #[test]
    fn a_pattern_matches_the_names_that_claude_code_excludes() {
        #[rustfmt::skip]
        const NAMES: [&str; 24] = [
            "a", "b", "c", "ab", "aa", "abc", "1", "9", "Q", "-", "!", "a+", "a-b", "a|b", "(a", "(a)", "[a", "[a]", "{a}", "n/a", "n/m/a", "l\nn",
            "l\nn/a", "\u{1f600}",
        ];
        #[rustfmt::skip]
        let rows: [(&str, &[&str]); 42] = [
            ("a.md", &["a"]),
            ("n/*", &["n/a"]),
            ("n/**", &["n/a", "n/m/a"]),
            ("**/a.md", &["a", "n/a", "n/m/a"]), // not over the end of a line
            ("**a.md", &["a", "aa", "(a", "[a"]),
            ("*b.md", &["b", "ab", "a-b", "a|b"]),
            ("?.md", &["a", "b", "c", "1", "9", "Q", "-", "!"]),
            ("??.md", &["ab", "aa", "a+", "(a", "[a", "\u{1f600}"]),
            ("{a,b}.md", &["a", "b"]),
            ("{a,{b,c}}.md", &["a", "b", "c"]),
            ("{a}.md", &["{a}"]),
            ("{a,b.md", &[]),
            ("{a..c}.md", &["a", "b", "c"]),
            ("{1..10}.md", &["1"]),
            ("{09..12}.md", &[]),
            ("{n/**,b}.md", &["b", "n/a", "n/m/a"]),
            ("(a|b).md", &["a", "b"]),
            ("@(a|n/a).md", &["a", "n/a"]),
            ("?(a)b.md", &["b", "ab"]),
            ("+(a).md", &["a", "aa"]),
            ("*(a|b).md", &["a", "b", "ab", "aa"]),
            ("(a|b)+.md", &["a", "b", "ab", "aa"]),
            ("(a|b)?.md", &["a", "b"]),
            ("(?:a|b).md", &["a", "b"]),
            ("(?!a)*.md", &["b", "c", "1", "9", "Q", "-", "!", "(a", "(a)", "[a", "[a]", "{a}", "l\nn", "\u{1f600}"]),
            ("(a.md", &["(a"]),
            ("!(a).md", &["b", "c", "1", "9", "Q", "-", "!", "(a", "(a)", "[a", "[a]", "{a}", "l\nn", "\u{1f600}"]),
            ("!(*b).md", &["a", "c", "aa", "abc", "1", "9", "Q", "-", "!", "a+", "(a", "(a)", "[a", "[a]", "{a}", "l\nn", "\u{1f600}"]),
            ("!(a)", &["a", "b", "c", "ab", "aa", "abc", "1", "9", "Q", "-", "!", "a+", "a-b", "a|b", "(a", "(a)", "[a", "[a]", "{a}", "l\nn", "\u{1f600}"]),
            ("!(n/a).md", &["a", "b", "c", "ab", "aa", "abc", "1", "9", "Q", "-", "!", "a+", "a-b", "a|b", "(a", "(a)", "[a", "[a]", "{a}", "n/a", "n/m/a", "\u{1f600}"]),
            ("[ab].md", &["a", "b"]),
            ("[!a].md", &["a", "!"]),
            ("[^a].md", &["b", "c", "1", "9", "Q", "-", "!"]),
            ("[a-c].md", &["a", "b", "c"]),
            ("[c-a].md", &[]),
            ("[[:digit:]].md", &["1", "9"]),
            ("[^[:digit:]a-z].md", &["Q", "-", "!"]),
            ("[a.md", &["[a"]),
            ("[ab]+.md", &["a", "b", "ab", "aa"]),
            ("\"a|b\".md", &["a|b"]),
            ("a|b.md", &[]),
            ("a+.md", &["a+"]),
        ];
        for (pattern, want) in rows {
            let found: Vec<&str> = NAMES.into_iter().filter(|n| matches(&format!("**/x/{pattern}"), &format!("/r/x/{n}.md"))).collect();
            assert_eq!(found, want, "{pattern}");
        }
    }

    /// These are answers of Claude Code 2.1.358 too.
    #[test]
    fn a_pattern_matches_the_whole_absolute_path() {
        for (pattern, path, want) in [
            ("/a/b/CLAUDE.md", "/a/b/CLAUDE.md", true),
            ("**/B/CLAUDE.md", "/a/b/CLAUDE.md", false),
            ("CLAUDE.md", "/a/CLAUDE.md", false),
            ("*.md", "/a/CLAUDE.md", false),
            ("/a/b", "/a/b/c.md", false),
            ("/a/**", "/a/.claude/rules/r.md", true),
            ("/a/b.md/**", "/a/b.md", true),
            ("/a/b.md/**/*", "/a/b.md", false),
            ("/**/c.md", "/a/c.md", true),
            ("./**/a.md", "/x/a.md", true),
            ("!**/a.md", "/x/a.md", false),
            ("!**/a.md", "/x/b.md", true),
            ("!!**/a.md", "/x/a.md", true),
            ("!!(**/a.md)", "/x/a.md", true),
            ("!**/{a.md", "/x/b.md", false),
            ("!**/a.md", "/x\n/b.md", false),
            ("/x/(a)[b].md", "/x/(a)[b].md", true),
        ] {
            assert_eq!(matches(pattern, path), want, "{pattern} {path}");
        }
    }

    #[test]
    fn the_work_for_a_pattern_has_a_limit() {
        let path = chars(&format!("/{}.md", "a".repeat(200)));
        // The end of each one matches the path, so no early answer is there.
        let slow = [
            format!("/zz**{}*.md", "(a|b|)".repeat(1000)),
            "/zz**+(+(+(a))).md".to_string(),
            format!("/zz**{}*.md", "!(*a)".repeat(1000)),
            format!("/zz**[{}a]*.md", "b".repeat(10_000)),
            format!("/zz**{{{}}}*.md", ",".repeat(10_000)),
        ];
        for pattern in &slow {
            assert_eq!(Pattern::new("", pattern).unwrap().matches(&path, &mut 50_000), None, "{pattern:.20}");
        }
        assert_eq!(Pattern::new("", "{").unwrap().matches(&path, &mut 100), None, "a broken one counts too");
        assert_eq!(Pattern::new("", "**/*.md").unwrap().matches(&path, &mut 50_000), Some(true));
        assert!(Pattern::new("", &"a".repeat(65536)).is_some() && Pattern::new("", &"a".repeat(65537)).is_none());
        assert!(Pattern::new("", &"(".repeat(60_000)).is_none());
        assert!(Pattern::new("", &"[[:digit:]".repeat(6000)).is_some());
    }
}
