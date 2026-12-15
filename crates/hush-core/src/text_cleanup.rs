use crate::cleanup::CleanupMode;
use crate::cleanup_rules::run_rules_pass;
use crate::settings::Settings;

const FILLER_WORDS: &[&str] = &[
    "um", "uh", "uhh", "umm", "hmm", "hm", "er", "erm", "ah", "ahh",
];

pub fn apply_post_cleanup(cleaned: &str, settings: &Settings) -> String {
    let mut text = cleaned.trim().to_string();
    if text.is_empty() {
        return String::new();
    }
    if !settings.custom_words.is_empty() {
        text = apply_custom_words(
            &text,
            &settings.custom_words,
            settings.word_correction_threshold,
        );
    }
    if settings.append_trailing_space && !text.ends_with(' ') && !text.ends_with('\n') {
        text.push(' ');
    }
    text
}

pub fn run_rules_cleanup(raw: &str, settings: &Settings) -> String {
    if settings.cleanup.mode == CleanupMode::Off {
        let mut text = raw.trim().to_string();
        if text.is_empty() {
            return String::new();
        }
        if settings.append_trailing_space && !text.ends_with(' ') {
            text.push(' ');
        }
        return text;
    }
    let ruled = run_rules_pass(raw, settings.filler_word_removal_enabled);
    apply_post_cleanup(&ruled, settings)
}

pub fn clean_transcript(raw: &str, settings: &Settings) -> String {
    let mut text = raw.trim().to_string();
    if text.is_empty() {
        return String::new();
    }

    if settings.filler_word_removal_enabled {
        text = remove_filler_words(&text);
    }

    if !settings.custom_words.is_empty() {
        text = apply_custom_words(
            &text,
            &settings.custom_words,
            settings.word_correction_threshold,
        );
    }

    text = collapse_whitespace(&text);

    if text.is_empty() {
        return String::new();
    }

    if settings.append_trailing_space {
        text.push(' ');
    }

    text
}

fn remove_filler_words(input: &str) -> String {
    let tokens: Vec<&str> = input.split_whitespace().collect();
    if tokens.is_empty() {
        return String::new();
    }

    let mut out: Vec<String> = Vec::with_capacity(tokens.len());
    let mut capitalize_next = false;

    for tok in tokens {
        let (lead, core, trail) = split_punctuation(tok);
        let lower = core.to_ascii_lowercase();
        let is_filler = !core.is_empty() && FILLER_WORDS.contains(&lower.as_str());

        if is_filler {
            // Preserve sentence capitalization if filler started a sentence (e.g., "Um, hello" -> "Hello").
            let started_sentence = core.chars().next().is_some_and(|c| c.is_uppercase())
                && out.is_empty()
                || out
                    .last()
                    .is_some_and(|prev| prev.ends_with(['.', '!', '?']));
            if started_sentence || trail.contains('.') || trail.contains('!') || trail.contains('?')
            {
                capitalize_next = true;
            }
            continue;
        }

        let mut word = String::new();
        word.push_str(lead);
        if capitalize_next {
            word.push_str(&capitalize_first(core));
            capitalize_next = false;
        } else {
            word.push_str(core);
        }
        word.push_str(trail);
        out.push(word);
    }

    out.join(" ")
}

fn apply_custom_words(input: &str, custom_words: &[String], threshold: f32) -> String {
    let candidates: Vec<&str> = custom_words
        .iter()
        .map(|w| w.trim())
        .filter(|w| !w.is_empty())
        .collect();
    if candidates.is_empty() {
        return input.to_string();
    }

    let mut out = Vec::new();
    for tok in input.split_whitespace() {
        let (lead, core, trail) = split_punctuation(tok);
        if core.chars().count() < 3 {
            out.push(tok.to_string());
            continue;
        }

        let core_lower = core.to_ascii_lowercase();
        let mut best: Option<(&str, f32)> = None;

        for &target in &candidates {
            let target_lower = target.to_ascii_lowercase();
            let max_len = core_lower.chars().count().max(target_lower.chars().count());
            if max_len == 0 {
                continue;
            }
            let dist = levenshtein(&core_lower, &target_lower);
            let ratio = dist as f32 / max_len as f32;
            if ratio <= threshold && best.is_none_or(|(_, best_ratio)| ratio < best_ratio) {
                best = Some((target, ratio));
            }
        }

        if let Some((replacement, _)) = best {
            out.push(format!("{lead}{replacement}{trail}"));
        } else {
            out.push(tok.to_string());
        }
    }

    out.join(" ")
}

fn split_punctuation(token: &str) -> (&str, &str, &str) {
    let mut start = 0usize;
    for (idx, ch) in token.char_indices() {
        if ch.is_alphanumeric() {
            start = idx;
            break;
        }
        start = idx + ch.len_utf8();
    }
    let mut end = start;
    for (idx, ch) in token[start..].char_indices() {
        if ch.is_alphanumeric() || ch == '\'' || ch == '-' || ch == '_' {
            end = start + idx + ch.len_utf8();
        }
    }
    while end > start {
        let last = token[start..end].chars().next_back();
        if last.is_some_and(|c| !c.is_alphanumeric()) {
            end -= last.map_or(0, |c| c.len_utf8());
        } else {
            break;
        }
    }
    (&token[..start], &token[start..end], &token[end..])
}

fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(s.len());
    out.extend(first.to_uppercase());
    out.push_str(chars.as_str());
    out
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = false;
    for ch in s.trim().chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            if (ch == ',' || ch == '.' || ch == '!' || ch == '?') && out.ends_with(' ') {
                out.pop();
            }
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    if a_chars.is_empty() {
        return b_chars.len();
    }
    if b_chars.is_empty() {
        return a_chars.len();
    }
    let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
    let mut curr = vec![0usize; b_chars.len() + 1];

    for (i, &ca) in a_chars.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b_chars.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b_chars.len()]
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleanup_preserves_words_and_normalizes_spacing() {
        let settings = Settings {
            append_trailing_space: false,
            ..Settings::default()
        };
        assert_eq!(
            clean_transcript("um hello   world", &settings),
            "hello world"
        );
        assert_eq!(clean_transcript("  umbrella  ", &settings), "umbrella");
        assert_eq!(clean_transcript("uh", &settings), "");
    }
    #[test]
    fn custom_vocabulary_and_trailing_space() {
        let settings = Settings {
            custom_words: vec!["Hush".into()],
            ..Settings::default()
        };
        assert_eq!(clean_transcript("hush", &settings), "Hush ");
    }

    #[test]
    fn off_mode_returns_raw_transcript_untouched() {
        let mut settings = Settings::default();
        settings.cleanup.mode = CleanupMode::Off;
        settings.append_trailing_space = false;
        assert_eq!(
            run_rules_cleanup("um what is the capital of France", &settings),
            "um what is the capital of France"
        );
    }
}
