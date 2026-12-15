use hush_core::cleanup_rules::run_rules_pass;

use crate::settings::{CleanupMode, Settings};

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

pub fn clean_transcript(raw: &str, settings: &Settings) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    if settings.cleanup.mode == CleanupMode::Off {
        let mut text = trimmed.to_string();
        if settings.append_trailing_space && !text.ends_with(' ') {
            text.push(' ');
        }
        return text;
    }

    let mut text = run_rules_pass(trimmed, settings.filler_word_removal_enabled);
    if !settings.custom_words.is_empty() {
        text = apply_custom_words(
            &text,
            &settings.custom_words,
            settings.word_correction_threshold,
        );
    }

    if text.is_empty() {
        return String::new();
    }

    if settings.append_trailing_space && !text.ends_with(' ') && !text.ends_with('\n') {
        text.push(' ');
    }

    text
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
            if ratio <= threshold
                && best.is_none_or(|(_, best_ratio)| ratio < best_ratio)
            {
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
