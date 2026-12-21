//! Subtitle file naming: base names and languages.

use super::*;

pub(crate) fn subtitle_base_name(filename: &str) -> String {
    // A subtitle might be: name.srt, name.en.srt, name.English.srt, name.en.vtt
    let mut name = filename.to_string();

    // Strip the subtitle extension
    for ext in SUBTITLE_EXTENSIONS {
        let suffix = format!(".{}", ext);
        if name.to_lowercase().ends_with(&suffix) {
            name = name[..name.len() - suffix.len()].to_string();
            break;
        }
    }

    // Strip language code if present (2-3 chars or full language name)
    if let Some((base, lang_part)) = name.rsplit_once('.') {
        let lang_lower = lang_part.to_lowercase();
        // Common language codes and names
        let is_lang = lang_lower.len() <= 3
            || matches!(
                lang_lower.as_str(),
                "english"
                    | "french"
                    | "spanish"
                    | "german"
                    | "japanese"
                    | "chinese"
                    | "korean"
                    | "portuguese"
                    | "italian"
                    | "russian"
                    | "arabic"
                    | "hindi"
                    | "dutch"
                    | "swedish"
                    | "norwegian"
                    | "danish"
                    | "finnish"
                    | "polish"
                    | "turkish"
                    | "thai"
                    | "vietnamese"
                    | "indonesian"
                    | "czech"
                    | "hungarian"
                    | "romanian"
                    | "greek"
                    | "hebrew"
                    | "brazilian"
            );

        if is_lang && !base.is_empty() {
            return base.to_string();
        }
    }

    name
}

pub(crate) fn extract_subtitle_language(subtitle_name: &str, video_base: &str) -> Option<String> {
    // Strip subtitle extension
    let mut name = subtitle_name.to_string();
    for ext in SUBTITLE_EXTENSIONS {
        let suffix = format!(".{}", ext);
        if name.to_lowercase().ends_with(&suffix) {
            name = name[..name.len() - suffix.len()].to_string();
            break;
        }
    }

    // The language code is what's between the video base name and the subtitle extension
    if name.len() > video_base.len() && name.starts_with(video_base) {
        let remainder = &name[video_base.len()..];
        let lang = remainder.trim_start_matches('.');
        if !lang.is_empty() {
            return Some(normalize_language(lang));
        }
    }

    None
}

pub fn normalize_language(code: &str) -> String {
    match code.to_lowercase().as_str() {
        "en" | "eng" | "english" => "English".to_string(),
        "fr" | "fra" | "fre" | "french" => "French".to_string(),
        "es" | "spa" | "spanish" => "Spanish".to_string(),
        "de" | "deu" | "ger" | "german" => "German".to_string(),
        "ja" | "jpn" | "japanese" => "Japanese".to_string(),
        "zh" | "chi" | "chinese" => "Chinese".to_string(),
        "ko" | "kor" | "korean" => "Korean".to_string(),
        "pt" | "por" | "portuguese" | "brazilian" => "Portuguese".to_string(),
        "it" | "ita" | "italian" => "Italian".to_string(),
        "ru" | "rus" | "russian" => "Russian".to_string(),
        "ar" | "ara" | "arabic" => "Arabic".to_string(),
        "hi" | "hin" | "hindi" => "Hindi".to_string(),
        other => {
            // Title case the raw code
            let mut chars = other.chars();
            match chars.next() {
                Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
                None => other.to_string(),
            }
        }
    }
}


// =====================================================================
// CONTRACT API — the structure code in mod.rs calls only these. Keep the
// signatures stable; change the internals freely.
// =====================================================================

/// A subtitle file offered for matching.
pub(crate) struct SubtitleFile<'a> {
    /// File name, e.g. "001 Intro.en.srt".
    pub name: &'a str,
    /// Name of the folder it sits in when that folder says something about it
    /// (e.g. "English" in "Subtitles/English/01.srt"); None otherwise.
    pub folder_hint: Option<&'a str>,
}

/// One subtitle attached to one lesson.
pub(crate) struct SubtitleMatch {
    /// Index into the `subtitles` slice given to `match_subtitles`.
    pub sub_index: usize,
    pub language: Option<String>,
    /// Matched by position only (uncertain).
    pub positional: bool,
}

/// Attach subtitle files to lesson videos. `video_names` are in lesson order;
/// the result has one entry per video.
pub(crate) fn match_subtitles(video_names: &[&str], subtitles: &[SubtitleFile]) -> Vec<Vec<SubtitleMatch>> {
    let has_numbers = has_sequence_numbers(video_names);

    let mut by_base: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, sub) in subtitles.iter().enumerate() {
        by_base.entry(subtitle_base_name(sub.name).to_lowercase()).or_default().push(i);
    }
    let mut sorted: Vec<usize> = (0..subtitles.len()).collect();
    sorted.sort_by(|&a, &b| lesson_name_cmp(subtitles[a].name, subtitles[b].name, has_numbers));

    video_names
        .iter()
        .enumerate()
        .map(|(i, video)| {
            let base = video_base_name(video);
            let mut matches: Vec<SubtitleMatch> = by_base
                .get(&base.to_lowercase())
                .map(|idx| {
                    idx.iter()
                        .map(|&s| SubtitleMatch {
                            sub_index: s,
                            language: extract_subtitle_language(subtitles[s].name, &base),
                            positional: false,
                        })
                        .collect()
                })
                .unwrap_or_default();
            if matches.is_empty() && sorted.len() == video_names.len() {
                matches.push(SubtitleMatch { sub_index: sorted[i], language: None, positional: true });
            }
            matches
        })
        .collect()
}
