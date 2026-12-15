use std::sync::LazyLock;

use regex::Regex;

static RE_PHRASE_FILLERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[\s,]+)(?:you\s+know|i\s+mean)(?:[\s,]+|$)").expect("phrase filler regex")
});

static RE_WORD_FILLERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:u+m+|u+h+|h+m+|e+r+m?|a+h+)\b[,\s]*").expect("word filler regex")
});

static RE_FILLER_LIKE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i),\s*like,\s*").expect("like filler regex")
});

static RE_SENTENCE_START_LIKE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(^|[.!?]\s+)like,\s+").expect("sentence start like regex")
});

static RE_SPACE_BEFORE_PUNCT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s+([,.;!?])").expect("space before punct regex")
});

static RE_MULTI_PUNCT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r",\s*([,.;!?])").expect("multi punct regex")
});

static RE_LEADING_PUNCT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[,;:\s]+").expect("leading punct regex")
});

static RE_MULTI_SPACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[ \t]{2,}").expect("multi space regex")
});

pub fn run_rules_pass(input: &str, remove_fillers: bool) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let mut text = trimmed.to_string();

    if remove_fillers {
        text = RE_FILLER_LIKE.replace_all(&text, ", ").into_owned();
        text = RE_SENTENCE_START_LIKE.replace_all(&text, "$1").into_owned();
        text = RE_PHRASE_FILLERS.replace_all(&text, " ").into_owned();
        text = RE_WORD_FILLERS.replace_all(&text, " ").into_owned();
    }

    text = collapse_repeated_words(&text);
    text = RE_SPACE_BEFORE_PUNCT.replace_all(&text, "$1").into_owned();
    text = RE_MULTI_PUNCT.replace_all(&text, "$1").into_owned();
    text = RE_MULTI_SPACE.replace_all(&text, " ").into_owned();
    text = RE_LEADING_PUNCT.replace(&text, "").into_owned();
    text = text.trim().to_string();

    if text.is_empty() {
        return String::new();
    }

    fix_sentence_casing(&text)
}

fn collapse_repeated_words(input: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut prev_norm = String::new();
    for tok in input.split_whitespace() {
        let norm = tok
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
            .to_ascii_lowercase();
        let prev_ends_sentence = out
            .last()
            .is_some_and(|p| p.ends_with(['.', '!', '?', ',', ';', ':']));
        if !norm.is_empty() && norm == prev_norm && !prev_ends_sentence {
            if tok.ends_with(['.', '!', '?', ',']) {
                if let Some(last) = out.last_mut() {
                    *last = tok;
                }
            }
            continue;
        }
        prev_norm = norm;
        out.push(tok);
    }
    out.join(" ")
}

fn fix_sentence_casing(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cap_next = true;
    for ch in input.chars() {
        if cap_next && ch.is_alphabetic() {
            for upper in ch.to_uppercase() {
                out.push(upper);
            }
            cap_next = false;
        } else {
            out.push(ch);
            if matches!(ch, '.' | '!' | '?' | '\n') {
                cap_next = true;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_strip_fillers_and_repeats_and_fix_casing() {
        assert_eq!(
            run_rules_pass("um so I need to to buy milk, like, eggs and uh bread", true),
            "So I need to buy milk, eggs and bread"
        );
        assert_eq!(run_rules_pass("uh", true), "");
        assert_eq!(run_rules_pass("  umbrella  ", true), "Umbrella");
        assert_eq!(
            run_rules_pass("hello world. um how are you", true),
            "Hello world. How are you"
        );
    }

    #[test]
    fn rules_skip_fillers_when_disabled() {
        assert_eq!(run_rules_pass("um hello hello", false), "Um hello");
    }
}
