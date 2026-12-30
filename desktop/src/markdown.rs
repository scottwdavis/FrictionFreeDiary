//! Reads an entry's text the way the phone app shows it: line by line, with every line break kept.
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading(u8, Vec<Span>),
    Line(Vec<Span>),
    Bullet(Vec<Span>),
    Numbered(String, Vec<Span>),
    Task(bool, Vec<Span>),
    Quote(Vec<Vec<Span>>),
    Code(String),
    Rule,
    Gap,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Span {
    Text(String),
    Bold(Vec<Span>),
    Italic(Vec<Span>),
    Strike(Vec<Span>),
    Code(String),
    Link { label: String, url: String },
    Image(String),
    Tag(String),
}

pub fn parse(text: &str) -> Vec<Block> {
    static NUMBERED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{1,9}[.)]) (.*)$").unwrap());
    let mut blocks = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        let strip = |prefixes: &[&str]| prefixes.iter().find_map(|prefix| trimmed.strip_prefix(prefix));
        blocks.push(if trimmed.is_empty() {
            Block::Gap
        } else if trimmed.starts_with("```") {
            let code: Vec<&str> = lines.by_ref().take_while(|line| !line.trim().starts_with("```")).collect();
            Block::Code(code.join("\n"))
        } else if matches!(trimmed, "---" | "***" | "___") {
            Block::Rule
        } else if let Some((level, title)) = heading(trimmed) {
            Block::Heading(level, spans(title))
        } else if let Some(task) = strip(&["- [ ]", "* [ ]"]) {
            Block::Task(false, spans(task.trim_start()))
        } else if let Some(task) = strip(&["- [x]", "- [X]", "* [x]", "* [X]"]) {
            Block::Task(true, spans(task.trim_start()))
        } else if let Some(item) = strip(&["- ", "* ", "• "]) {
            Block::Bullet(spans(item))
        } else if let Some(item) = NUMBERED.captures(trimmed) {
            Block::Numbered(item[1].into(), spans(item.get(2).unwrap().as_str()))
        } else if let Some(first) = quoted(trimmed) {
            let mut quote = vec![spans(first)];
            while let Some(next) = lines.peek().and_then(|line| quoted(line.trim())) {
                quote.push(spans(next));
                lines.next();
            }
            Block::Quote(quote)
        } else {
            Block::Line(spans(line.trim_end()))
        });
    }
    blocks
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let level = line.bytes().take_while(|byte| *byte == b'#').count();
    let title = line[level..].strip_prefix(' ')?;
    (1..=6).contains(&level).then_some((level as u8, title.trim()))
}

fn quoted(line: &str) -> Option<&str> {
    line.strip_prefix('>').map(str::trim_start)
}

/// Finds the formatting inside a line. Earlier alternatives win where two start at the same place.
pub fn spans(text: &str) -> Vec<Span> {
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"`(?<code>[^`]+)`",
            r"|!\[(?<image>[^\]]*)\]\((?:<[^>]+>|[^\s)]+)\)",
            r"|\[(?<label>[^\]]+)\]\((?:<(?<angled>[^>]+)>|(?<url>[^\s)]+))\)",
            r#"|(?<raw>(?i:https?://|www\.)[^\s<>"'{}|\\^`]+)"#,
            r"|\*\*(?<bold>.+?)\*\*(?<extra>\*?)",
            r"|__(?<bold2>[^_]+)__",
            r"|~~(?<strike>[^~]+)~~",
            r"|\*(?<italic>[^*\s](?:[^*]*[^*\s])?)\*",
            r"|\b_(?<italic2>[^_]+)_\b",
            r"|#(?<tag>[a-zA-Z0-9_\p{L}]+)",
        ))
        .unwrap()
    });
    let mut found = Vec::new();
    let mut plain = 0;
    let mut from = 0;
    while let Some(token) = TOKEN.captures_at(text, from) {
        let whole = token.get(0).unwrap();
        let get = |name| token.name(name).map(|part| part.as_str());
        let word_before = text[..whole.start()].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_');
        let mut end = whole.end();
        let span = if let Some(code) = get("code") {
            Some(Span::Code(code.into()))
        } else if let Some(alt) = get("image") {
            Some(Span::Image(alt.into()))
        } else if let Some(label) = get("label") {
            link(label, get("angled").or(get("url")).unwrap())
        } else if let Some(raw) = get("raw") {
            let raw = raw.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '*', '_']);
            end = whole.start() + raw.len();
            link(raw, raw)
        } else if let Some(bold) = get("bold") {
            // In ***both***, the third star closes the italics inside.
            let extra = get("extra").unwrap();
            let inner = if bold.matches('*').count() % 2 == 1 {
                format!("{bold}{extra}")
            } else {
                end -= extra.len();
                bold.to_string()
            };
            Some(Span::Bold(spans(&inner)))
        } else if let Some(bold) = get("bold2") {
            Some(Span::Bold(spans(bold)))
        } else if let Some(strike) = get("strike") {
            Some(Span::Strike(spans(strike)))
        } else if let Some(italic) = get("italic").or(get("italic2")) {
            (!word_before).then(|| Span::Italic(spans(italic)))
        } else {
            let tag = get("tag").unwrap();
            let is_tag = !word_before && !tag.chars().all(char::is_numeric);
            is_tag.then(|| Span::Tag(tag.into()))
        };
        match span {
            Some(span) => {
                if plain < whole.start() {
                    found.push(Span::Text(text[plain..whole.start()].into()));
                }
                found.push(span);
                plain = end;
                from = end;
            }
            // Not formatting after all, so carry on just after its first character.
            None => from = whole.start() + 1,
        }
    }
    if plain < text.len() {
        found.push(Span::Text(text[plain..].into()));
    }
    found
}

/// Only web and mail links, so that text in an entry can't start a program.
fn link(label: &str, url: &str) -> Option<Span> {
    let lower = url.to_lowercase();
    let url = if lower.starts_with("www.") { format!("https://{url}") } else { url.to_string() };
    let safe = ["https://", "http://", "mailto:"].iter().any(|scheme| url.to_lowercase().starts_with(scheme));
    (safe && url.len() > 8).then(|| Span::Link { label: label.into(), url })
}

/// The start of an entry as plain text, for the list.
pub fn preview(text: &str, length: usize) -> String {
    let mut preview = String::new();
    for block in parse(&text.chars().take(length * 3).collect::<String>()) {
        let lines = match block {
            Block::Heading(_, spans) | Block::Line(spans) | Block::Bullet(spans) | Block::Task(_, spans) => vec![spans],
            Block::Numbered(_, spans) => vec![spans],
            Block::Quote(lines) => lines,
            Block::Code(code) => vec![vec![Span::Text(code)]],
            Block::Rule | Block::Gap => continue,
        };
        for line in lines {
            if !preview.is_empty() {
                preview.push(' ');
            }
            plain_text(&line, &mut preview);
        }
        if preview.chars().count() > length {
            break;
        }
    }
    match preview.char_indices().nth(length) {
        Some((end, _)) => format!("{}…", preview[..end].trim_end()),
        None => preview,
    }
}

fn plain_text(spans: &[Span], out: &mut String) {
    for span in spans {
        match span {
            Span::Text(text) | Span::Code(text) => out.push_str(text),
            Span::Bold(inner) | Span::Italic(inner) | Span::Strike(inner) => plain_text(inner, out),
            Span::Link { label, .. } => out.push_str(label),
            Span::Image(alt) => out.push_str(alt),
            Span::Tag(tag) => {
                out.push('#');
                out.push_str(tag);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Span {
        Span::Text(text.into())
    }

    #[test]
    fn reads_blocks() {
        let blocks = parse("### Day\nOne\nTwo\n\n- a\n- [ ] b\n- [x] c\n2. d\n> e\n> f\n---\n```\n# code\n```\nend");
        assert_eq!(
            blocks,
            [
                Block::Heading(3, vec![text("Day")]),
                Block::Line(vec![text("One")]),
                Block::Line(vec![text("Two")]),
                Block::Gap,
                Block::Bullet(vec![text("a")]),
                Block::Task(false, vec![text("b")]),
                Block::Task(true, vec![text("c")]),
                Block::Numbered("2.".into(), vec![text("d")]),
                Block::Quote(vec![vec![text("e")], vec![text("f")]]),
                Block::Rule,
                Block::Code("# code".into()),
                Block::Line(vec![text("end")]),
            ]
        );
        assert_eq!(parse("```\nnever closed"), [Block::Code("never closed".into())]);
    }

    #[test]
    fn reads_formatting() {
        assert_eq!(
            spans("a **b *c*** `*d*` ~~e~~ #tag"),
            [
                text("a "),
                Span::Bold(vec![text("b "), Span::Italic(vec![text("c")])]),
                text(" "),
                Span::Code("*d*".into()),
                text(" "),
                Span::Strike(vec![text("e")]),
                text(" "),
                Span::Tag("tag".into()),
            ]
        );
        assert_eq!(spans("***both***"), [Span::Bold(vec![Span::Italic(vec![text("both")])])]);
    }

    #[test]
    fn leaves_ordinary_text_alone() {
        for plain in ["2 * 3 * 4", "snake_case_name", "#1 and a#b", "é*x*y", "**", "[x](file:///c:/run.exe)", "[x](javascript:alert(1))"] {
            assert_eq!(spans(plain), [text(plain)], "{plain}");
        }
    }

    #[test]
    fn links_stop_before_punctuation() {
        assert_eq!(
            spans("See https://example.com/a. [Here](www.example.com)"),
            [
                text("See "),
                Span::Link { label: "https://example.com/a".into(), url: "https://example.com/a".into() },
                text(". "),
                Span::Link { label: "Here".into(), url: "https://www.example.com".into() },
            ]
        );
    }

    #[test]
    fn previews_without_markup() {
        assert_eq!(preview("# Title\n\n- **one** #two\n", 50), "Title one #two");
        assert_eq!(preview("ééééé ééééé", 7), "ééééé é…");
    }
}
