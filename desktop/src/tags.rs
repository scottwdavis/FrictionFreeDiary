use regex::Regex;
use std::sync::LazyLock;

static HASHTAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#([a-zA-Z0-9_\p{L}]+)").unwrap());
static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*#{1,4} ").unwrap());

/// Same rules as HashtagParser.kt in the phone app and tags.ts on the server, so all three agree on an entry's tags.
pub fn extract_hashtags(text: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for line in text.lines().filter(|line| !HEADING.is_match(line)) {
        for found in HASHTAG.captures_iter(line) {
            let before = line[..found.get(0).unwrap().start()].chars().next_back();
            // The other two only count plain letters, digits and _ as part of a word here.
            if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                continue;
            }
            let tag = found[1].to_lowercase();
            if !tag.chars().all(char::is_numeric) && !tags.contains(&tag) {
                tags.push(tag);
            }
        }
    }
    tags
}

/// The tags after an edit: those in the new text, plus any that were never written in the old text.
pub fn retag(old_text: &str, old_tags: &[String], new_text: &str) -> Vec<String> {
    let from_text = extract_hashtags(old_text);
    let mut tags = extract_hashtags(new_text);
    for tag in old_tags {
        if !from_text.contains(tag) && !tags.contains(tag) {
            tags.push(tag.clone());
        }
    }
    tags.sort();
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_phones_rules() {
        assert_eq!(extract_hashtags("A #Walk, #walk and #été_2 but not a#b or #123"), ["walk", "été_2"]);
        assert_eq!(extract_hashtags("# Heading #no\n### Also #no\n##yes\n#one#two"), ["yes", "one"]);
    }

    #[test]
    fn keeps_tags_that_were_never_in_the_text() {
        let old = ["imported".to_string(), "walk".to_string()];
        assert_eq!(retag("A #walk", &old, "A #run"), ["imported", "run"]);
    }
}
