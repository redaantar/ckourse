//! Name parsing: sequence numbers, sort order, display-title cleaning.

use super::*;

pub(crate) const ACRONYMS: &[&str] = &[
    "HTML", "CSS", "API", "REST", "SQL", "JSON", "XML", "HTTP", "HTTPS", "URL", "URI", "DOM",
    "JWT", "OAuth", "CORS", "CRUD", "ORM", "MVP", "MVC", "CLI", "SDK", "CDN", "AWS", "GCP",
    "SSH", "SSL", "TLS", "DNS", "TCP", "UDP", "IP", "GPU", "CPU", "RAM", "SSD", "HDD", "USB",
    "YAML", "TOML", "CSV", "PDF", "PNG", "JPG", "SVG", "GIF", "MP4", "WebRTC", "GraphQL",
    "NoSQL", "DevOps", "CI", "CD", "IDE", "VS", "npm", "NPM", "TS", "JS", "JSX", "TSX",
];

#[derive(Clone)]
pub(crate) enum SortKey {
    Numeric(u32),
    Alphabetic(String),
}

impl PartialEq for SortKey {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (SortKey::Numeric(a), SortKey::Numeric(b)) => a == b,
            (SortKey::Alphabetic(a), SortKey::Alphabetic(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for SortKey {}

impl PartialOrd for SortKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SortKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match (self, other) {
            (SortKey::Numeric(a), SortKey::Numeric(b)) => a.cmp(b),
            (SortKey::Alphabetic(a), SortKey::Alphabetic(b)) => a.cmp(b),
            (SortKey::Numeric(_), SortKey::Alphabetic(_)) => std::cmp::Ordering::Less,
            (SortKey::Alphabetic(_), SortKey::Numeric(_)) => std::cmp::Ordering::Greater,
        }
    }
}

// --- Name parsing ---

pub(crate) fn extract_sort_key(name: &str) -> SortKey {
    if let Some(num) = extract_leading_number(name) {
        SortKey::Numeric(num)
    } else if let Some(num) = extract_embedded_number(name) {
        SortKey::Numeric(num)
    } else {
        SortKey::Alphabetic(name.to_lowercase())
    }
}

pub(crate) fn extract_leading_number(name: &str) -> Option<u32> {
    let s = name.trim();

    // Try to find a leading number, possibly surrounded by brackets/parens
    // Patterns: "01", "01 -", "01.", "[01]", "(01)", "Section 1"
    let chars: Vec<char> = s.chars().collect();

    if chars.is_empty() {
        return None;
    }

    // Skip "Section", "Chapter", "Part", "Lesson" prefix
    let prefixes = ["section", "chapter", "part", "lesson", "lecture", "module", "week", "day"];
    let mut start = s;
    for prefix in &prefixes {
        if let Some(rest) = s.to_lowercase().strip_prefix(prefix) {
            let rest = rest.trim_start();
            start = &s[s.len() - rest.len()..];
            break;
        }
    }

    // Strip leading brackets/parens
    let start = start
        .trim_start_matches('[')
        .trim_start_matches('(')
        .trim_start();

    // Extract digits
    let digits: String = start.chars().take_while(|c| c.is_ascii_digit()).collect();

    if digits.is_empty() {
        return None;
    }

    let num: u32 = digits.parse().ok()?;

    // Check if it's a platform ID (6+ digits before underscore) — skip it
    if digits.len() >= 6 {
        // Check if followed by underscore
        let rest = &start[digits.len()..];
        if rest.starts_with('_') {
            // This is likely a platform ID — try to find the real number after it
            let after_id = rest.trim_start_matches('_');
            let real_digits: String = after_id.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !real_digits.is_empty() {
                return real_digits.parse().ok();
            }
            return None;
        }
    }

    Some(num)
}

/// Search for keyword+number patterns anywhere in the name.
/// Handles filenames like "CS50x 2026 - Lecture 3 - Algorithms" where the
/// sortable number isn't at the start.
pub(crate) fn extract_embedded_number(name: &str) -> Option<u32> {
    let lower = name.to_lowercase();
    let keywords = [
        "section", "chapter", "part", "lesson", "lecture", "module", "week", "day", "episode",
        "ep", "ep.", "vol", "vol.",
    ];

    for keyword in &keywords {
        if let Some(pos) = lower.find(keyword) {
            let after = &name[pos + keyword.len()..];
            let after = after.trim_start_matches(|c: char| c == ' ' || c == '.' || c == '_' || c == '-' || c == ':');
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                return digits.parse().ok();
            }
        }
    }

    None
}

pub(crate) fn video_base_name(filename: &str) -> String {
    // Strip extension, then return the base
    let stem = filename
        .rsplit_once('.')
        .map(|(n, _)| n)
        .unwrap_or(filename);
    stem.to_string()
}

// --- Display name cleaning ---

pub(crate) fn clean_display_name(name: &str) -> String {
    let mut result = name.to_string();

    // Strip file extension (from any known type)
    if let Some((stem, ext)) = result.rsplit_once('.') {
        let ext_lower = ext.to_lowercase();
        if is_video(&ext_lower)
            || is_subtitle(&ext_lower)
            || DOCUMENT_EXTENSIONS.contains(&ext_lower.as_str())
            || TEXT_EXTENSIONS.contains(&ext_lower.as_str())
            || ARCHIVE_EXTENSIONS.contains(&ext_lower.as_str())
            || IMAGE_EXTENSIONS.contains(&ext_lower.as_str())
        {
            result = stem.to_string();
        }
    }

    // Strip platform prefix (e.g., "Udemy - ")
    let platform_prefixes = ["Udemy - ", "Coursera - ", "Pluralsight - ", "Skillshare - "];
    for prefix in &platform_prefixes {
        if let Some(rest) = result.strip_prefix(prefix) {
            result = rest.to_string();
        }
    }

    // Strip resolution/quality tags like (720p), (1080p), [4K], (HD), etc.
    result = strip_quality_tags(&result);

    result = strip_leading_number(&result);

    // Strip platform ID prefixes (long numeric + underscore)
    let re_platform_id = regex_strip_platform_id(&result);
    if let Some(cleaned) = re_platform_id {
        result = cleaned;
    }

    // Replace underscores and hyphens with spaces
    result = result.replace('_', " ").replace('-', " ");

    // Collapse duplicate spaces
    while result.contains("  ") {
        result = result.replace("  ", " ");
    }

    // Apply title case, preserving acronyms
    result = apply_title_case(&result);

    result.trim().to_string()
}

pub(crate) fn clean_lesson_title(filename: &str) -> String {
    clean_display_name(filename)
}

pub(crate) fn strip_leading_number(name: &str) -> String {
    let s = name.trim();

    // Patterns: "01 - ", "01. ", "[01] ", "(01) ", "01- ", "01 "
    let chars: Vec<char> = s.chars().collect();

    if chars.is_empty() {
        return s.to_string();
    }

    // Handle bracketed numbers: [01] or (01)
    if chars[0] == '[' || chars[0] == '(' {
        let close = if chars[0] == '[' { ']' } else { ')' };
        if let Some(close_pos) = chars.iter().position(|c| *c == close) {
            let inner: String = chars[1..close_pos].iter().collect();
            if inner.chars().all(|c| c.is_ascii_digit()) {
                let rest: String = chars[close_pos + 1..].iter().collect();
                let rest = rest.trim_start_matches(|c: char| c == ' ' || c == '-' || c == '.' || c == '_');
                return rest.to_string();
            }
        }
    }

    // Handle "Section X", "Chapter X" etc. prefixes
    let prefixes = ["section", "chapter", "part", "lesson", "lecture", "module", "week", "day"];
    let lower = s.to_lowercase();
    for prefix in &prefixes {
        if lower.starts_with(prefix) {
            let rest = &s[prefix.len()..];
            let rest = rest.trim_start();
            // Strip the number after the prefix
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
            if !digits.is_empty() {
                let after = &rest[digits.len()..];
                let after = after.trim_start_matches(|c: char| c == ' ' || c == '-' || c == '.' || c == '_' || c == ':');
                if !after.is_empty() {
                    return after.to_string();
                }
            }
        }
    }

    // Handle plain leading numbers
    let digits: String = chars.iter().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() {
        let rest: String = chars[digits.len()..].iter().collect();
        let rest = rest.trim_start_matches(|c: char| c == ' ' || c == '-' || c == '.' || c == '_');
        if !rest.is_empty() {
            return rest.to_string();
        }
        // If stripping the number leaves nothing, keep the original
        return s.to_string();
    }

    s.to_string()
}

pub(crate) fn regex_strip_platform_id(name: &str) -> Option<String> {
    // Match pattern: 123456_rest or 1234567_01_rest
    let chars: Vec<char> = name.chars().collect();
    let digits: String = chars.iter().take_while(|c| c.is_ascii_digit()).collect();

    if digits.len() >= 6 {
        let rest = &name[digits.len()..];
        if let Some(stripped) = rest.strip_prefix('_') {
            return Some(stripped.to_string());
        }
    }

    None
}

/// Given a list of titles, detect and strip common prefix and suffix shared by all.
/// Only strips at word/delimiter boundaries to avoid cutting mid-word.
/// Requires at least 3 titles to activate (avoids false positives on small sets).
pub(crate) fn strip_common_affixes(titles: &mut [String]) {
    if titles.len() < 3 {
        return;
    }

    // Find common prefix
    let first = &titles[0];
    let mut prefix_len = first.len();
    for title in titles.iter().skip(1) {
        prefix_len = prefix_len.min(title.len());
        for (i, (a, b)) in first.chars().zip(title.chars()).enumerate() {
            if a != b || i >= prefix_len {
                prefix_len = i;
                break;
            }
        }
    }

    // Snap prefix to a structural separator boundary (" - ", " – ", " _ ")
    // to avoid cutting in the middle of meaningful words like "Lecture"
    if prefix_len > 0 {
        let prefix_str = &first[..prefix_len];
        let separators = [" - ", " – ", " _ "];
        let mut best_boundary = 0;
        for sep in &separators {
            if let Some(pos) = prefix_str.rfind(sep) {
                let boundary = pos + sep.len();
                if boundary > best_boundary {
                    best_boundary = boundary;
                }
            }
        }
        prefix_len = best_boundary;
    }

    // Find common suffix
    let first_rev: Vec<char> = first.chars().rev().collect();
    let mut suffix_len = first.len();
    for title in titles.iter().skip(1) {
        let rev: Vec<char> = title.chars().rev().collect();
        suffix_len = suffix_len.min(rev.len());
        for i in 0..suffix_len {
            if i >= first_rev.len() || i >= rev.len() || first_rev[i] != rev[i] {
                suffix_len = i;
                break;
            }
        }
    }

    // Snap suffix to a structural separator boundary
    if suffix_len > 0 {
        let suffix_start = first.len() - suffix_len;
        let suffix_str = &first[suffix_start..];
        let separators = [" - ", " – ", " _ "];
        let mut best_boundary = 0;
        for sep in &separators {
            if let Some(pos) = suffix_str.find(sep) {
                // suffix_len = everything from this separator onwards
                let candidate = suffix_str.len() - pos;
                if candidate > best_boundary {
                    best_boundary = candidate;
                }
            }
        }
        suffix_len = best_boundary;
    }

    // Apply stripping — only if the result is non-empty for all titles
    for title in titles.iter_mut() {
        let end = title.len().saturating_sub(suffix_len);
        if prefix_len < end {
            let stripped = title[prefix_len..end].trim().to_string();
            if !stripped.is_empty() {
                *title = stripped;
            }
        }
    }
}

pub(crate) fn strip_quality_tags(name: &str) -> String {
    let quality_tags = [
        "(720p)", "(1080p)", "(480p)", "(360p)", "(240p)", "(2160p)", "(4K)", "(4k)",
        "(HD)", "(FHD)", "(UHD)", "(hd)", "(fhd)", "(uhd)",
        "[720p]", "[1080p]", "[480p]", "[360p]", "[240p]", "[2160p]", "[4K]", "[4k]",
        "[HD]", "[FHD]", "[UHD]", "[hd]", "[fhd]", "[uhd]",
    ];
    let mut result = name.to_string();
    for tag in &quality_tags {
        result = result.replace(tag, "");
    }
    result
}

pub(crate) fn apply_title_case(text: &str) -> String {
    text.split_whitespace()
        .map(|word| {
            // Strip trailing punctuation for acronym matching, then reattach
            let alpha_end = word
                .char_indices()
                .rev()
                .find(|(_, c)| c.is_alphanumeric())
                .map(|(i, c)| i + c.len_utf8())
                .unwrap_or(word.len());
            let (core, trailing) = word.split_at(alpha_end);

            // Check if the core is an acronym (preserve canonical form)
            if ACRONYMS.iter().any(|a| a.eq_ignore_ascii_case(core)) {
                let canonical = ACRONYMS
                    .iter()
                    .find(|a| a.eq_ignore_ascii_case(core))
                    .map(|a| a.to_string())
                    .unwrap_or(core.to_string());
                format!("{}{}", canonical, trailing)
            } else if core.chars().all(|c| c.is_uppercase() || !c.is_alphabetic()) && core.len() > 1 {
                // ALL CAPS word that's not a known acronym — title case it
                let mut chars = core.chars();
                match chars.next() {
                    Some(c) => {
                        format!(
                            "{}{}{}",
                            c.to_uppercase(),
                            chars.as_str().to_lowercase(),
                            trailing
                        )
                    }
                    None => word.to_string(),
                }
            } else {
                // Already mixed case — leave it
                word.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}


// =====================================================================
// CONTRACT API — the structure code in mod.rs calls only these. Keep the
// signatures stable; change the internals freely.
// =====================================================================

/// Whether any of these file/folder names carries a sequence number, so a
/// batch is ordered numerically rather than alphabetically.
pub(crate) fn has_sequence_numbers(names: &[&str]) -> bool {
    names
        .iter()
        .any(|n| extract_leading_number(n).is_some() || extract_embedded_number(n).is_some())
}

/// Order of two lesson files in one folder. `has_numbers` comes from
/// `has_sequence_numbers` over the whole batch.
pub(crate) fn lesson_name_cmp(a: &str, b: &str, has_numbers: bool) -> std::cmp::Ordering {
    if has_numbers {
        let na = extract_leading_number(a).or_else(|| extract_embedded_number(a));
        let nb = extract_leading_number(b).or_else(|| extract_embedded_number(b));
        match (na, nb) {
            (Some(x), Some(y)) => x.cmp(&y).then_with(|| a.cmp(b)),
            (None, Some(_)) => std::cmp::Ordering::Less,
            (Some(_), None) => std::cmp::Ordering::Greater,
            (None, None) => a.to_lowercase().cmp(&b.to_lowercase()),
        }
    } else {
        a.to_lowercase().cmp(&b.to_lowercase())
    }
}

/// Order of two sibling section folders.
pub(crate) fn folder_name_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    extract_sort_key(a).cmp(&extract_sort_key(b))
}

/// Display titles for one folder's lessons, from their file names, in the
/// same order. Batch-level cleanup (shared prefixes/suffixes) happens here.
pub(crate) fn clean_lesson_titles(file_names: &[&str]) -> Vec<String> {
    let mut titles: Vec<String> = file_names.iter().map(|n| clean_lesson_title(n)).collect();
    strip_common_affixes(&mut titles);
    titles
}

/// Display title of the course, from the picked root folder's name.
pub(crate) fn clean_course_title(folder_name: &str) -> String {
    clean_display_name(folder_name)
}

/// Display title of a section, from its folder name.
pub(crate) fn clean_section_title(folder_name: &str) -> String {
    clean_display_name(folder_name)
}

/// Display title of a resource file (PDF, archive, link, ...).
pub(crate) fn clean_resource_title(file_name: &str) -> String {
    clean_display_name(file_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- extract_leading_number ---

    #[test]
    fn leading_number_plain() {
        assert_eq!(extract_leading_number("01 - Introduction"), Some(1));
        assert_eq!(extract_leading_number("12. Arrays"), Some(12));
    }

    #[test]
    fn leading_number_with_lecture_prefix() {
        assert_eq!(extract_leading_number("Lecture 3 - Algorithms"), Some(3));
        assert_eq!(extract_leading_number("lecture 10 - The End"), Some(10));
    }

    #[test]
    fn leading_number_no_match() {
        assert_eq!(extract_leading_number("CS50x 2026 - Lecture 0"), None);
        assert_eq!(extract_leading_number("Introduction"), None);
    }

    // --- extract_embedded_number ---

    #[test]
    fn embedded_number_lecture() {
        assert_eq!(
            extract_embedded_number("CS50x 2026 - Lecture 0 - Scratch - CS50 (720p)"),
            Some(0)
        );
        assert_eq!(
            extract_embedded_number("CS50x 2026 - Lecture 10 - The End - CS50 (720p)"),
            Some(10)
        );
    }

    #[test]
    fn embedded_number_episode() {
        assert_eq!(
            extract_embedded_number("The Great Course - Episode 5 - Something"),
            Some(5)
        );
        assert_eq!(extract_embedded_number("Ep.3 - Title"), Some(3));
    }

    #[test]
    fn embedded_number_none() {
        assert_eq!(extract_embedded_number("Just a plain title"), None);
    }

    // --- strip_quality_tags ---

    #[test]
    fn quality_tags_removed() {
        assert_eq!(strip_quality_tags("Video (720p)"), "Video ");
        assert_eq!(strip_quality_tags("Video [1080p]"), "Video ");
        assert_eq!(strip_quality_tags("Video (4K)"), "Video ");
        assert_eq!(strip_quality_tags("No tag here"), "No tag here");
    }

    // --- strip_common_affixes ---

    #[test]
    fn common_affixes_cs50_style() {
        let mut titles = vec![
            "CS50x 2026 - Lecture 0 - Scratch - CS50".to_string(),
            "CS50x 2026 - Lecture 1 - C - CS50".to_string(),
            "CS50x 2026 - Lecture 2 - Arrays - CS50".to_string(),
            "CS50x 2026 - Lecture 3 - Algorithms - CS50".to_string(),
        ];
        strip_common_affixes(&mut titles);
        assert_eq!(titles[0], "Lecture 0 - Scratch");
        assert_eq!(titles[1], "Lecture 1 - C");
        assert_eq!(titles[2], "Lecture 2 - Arrays");
        assert_eq!(titles[3], "Lecture 3 - Algorithms");
    }

    #[test]
    fn common_affixes_no_strip_when_too_few() {
        let mut titles = vec!["A - Foo".to_string(), "A - Bar".to_string()];
        strip_common_affixes(&mut titles);
        // Should not strip with only 2 titles
        assert_eq!(titles[0], "A - Foo");
        assert_eq!(titles[1], "A - Bar");
    }

    #[test]
    fn common_affixes_prefix_only() {
        let mut titles = vec![
            "Course Name - Part 1".to_string(),
            "Course Name - Part 2".to_string(),
            "Course Name - Part 3".to_string(),
        ];
        strip_common_affixes(&mut titles);
        assert_eq!(titles[0], "Part 1");
        assert_eq!(titles[1], "Part 2");
        assert_eq!(titles[2], "Part 3");
    }

    // --- clean_display_name ---

    #[test]
    fn clean_display_name_cs50() {
        let result = clean_display_name("CS50x 2026 - Lecture 0 - Scratch - CS50 (720p).mp4");
        // Should strip extension, resolution tag, then remaining hyphens become spaces
        assert!(!result.contains("720p"), "Should strip resolution tag, got: {}", result);
        assert!(!result.contains(".mp4"), "Should strip extension, got: {}", result);
    }

    #[test]
    fn clean_display_name_preserves_acronyms() {
        let result = clean_display_name("08 - HTML, CSS, JavaScript.mp4");
        assert!(result.contains("HTML"), "got: {}", result);
        assert!(result.contains("CSS"), "got: {}", result);
    }

    // --- sort_key with embedded numbers ---

    #[test]
    fn sort_key_embedded_lecture() {
        let key = extract_sort_key("CS50x 2026 - Lecture 3 - Algorithms");
        assert!(matches!(key, SortKey::Numeric(3)));
    }

    #[test]
    fn sort_key_leading_wins_over_embedded() {
        // "02 - Lecture 5" should use leading 2, not embedded 5
        let key = extract_sort_key("02 - Lecture 5 - Something");
        assert!(matches!(key, SortKey::Numeric(2)));
    }

    // --- strip_leading_number with lecture ---

    #[test]
    fn strip_leading_lecture() {
        let result = strip_leading_number("Lecture 3 - Algorithms");
        assert_eq!(result, "Algorithms");
    }

    #[test]
    fn strip_leading_lecture_no_title_after() {
        // "Lecture 3" with nothing after should keep original
        let result = strip_leading_number("Lecture 3");
        assert_eq!(result, "Lecture 3");
    }
}

