//! File classification by extension/name, junk filtering, and attaching resources to lessons.

use std::collections::HashMap;
use unicode_normalization::UnicodeNormalization;

use super::*;

pub(crate) const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "webm", "avi", "mov", "flv", "wmv", "m4v", "ts", "mts", "m2ts", "mpeg", "mpg",
    "vob", "ogv", "3gp", "f4v",
];

pub(crate) const SUBTITLE_EXTENSIONS: &[&str] = &["srt", "vtt", "ass", "ssa", "sub", "sbv"];

pub(crate) const DOCUMENT_EXTENSIONS: &[&str] = &[
    "pdf", "doc", "docx", "ppt", "pptx", "xls", "xlsx", "epub", "rtf", "odt", "odp", "ods", "csv",
    "key", "pages", "numbers",
];
pub(crate) const TEXT_EXTENSIONS: &[&str] = &["txt", "md"];
pub(crate) const ARCHIVE_EXTENSIONS: &[&str] = &[
    "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz",
];
pub(crate) const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "bmp", "webp", "svg", "avif", "heic",
];
pub(crate) const CODE_EXTENSIONS: &[&str] = &[
    "py", "js", "ts", "jsx", "tsx", "rs", "go", "java", "kt", "c", "cpp", "h", "cs", "rb", "php",
    "swift", "sql", "sh", "ipynb",
];
pub(crate) const LINK_EXTENSIONS: &[&str] = &["url", "webloc", "desktop"];
pub(crate) const HTML_EXTENSIONS: &[&str] = &["html", "htm"];

pub(crate) const THUMBNAIL_NAMES: &[&str] = &["thumbnail", "cover", "poster", "artwork"];
pub(crate) const DESCRIPTION_NAMES: &[&str] = &["readme.md", "description.txt", "about.txt"];

/// Explicit promo/trailer stems treated as sample videos even when numbered
/// (e.g. `"00 - trailer.mp4"`, `"00 - Course Preview.mp4"`).
const EXPLICIT_PROMO_STEMS: &[&str] = &[
    "trailer",
    "promo",
    "teaser",
    "advertisement",
    "intro_promo",
    "course_preview",
    "course_trailer",
];

/// Compound promo tokens recognized at word boundaries inside a numbered or
/// unnumbered stem (e.g. `"00 - Official Course Trailer.mp4"`).
const EXPLICIT_PROMO_COMPOUNDS: &[&str] = &["course_preview", "course_trailer", "intro_promo"];

/// Stems treated as sample videos ONLY when the file has no leading sequence
/// number (e.g. `"preview.mp4"` is excluded, while `"05 - Preview.mp4"` is kept).
const UNNUMBERED_SAMPLE_STEMS: &[&str] = &["preview", "sample"];

/// OS/NAS directories never shown nor used for structure detection.
const IGNORED_DIRS: &[&str] = &[
    "__macosx",
    "@eadir",
    "#recycle",
    "#snapshot",
    "$recycle.bin",
    "system volume information",
    "lost+found",
];

/// OS junk files never shown as resources.
const IGNORED_FILES: &[&str] = &[
    "thumbs.db",
    "ehthumbs.db",
    "ehthumbs_vista.db",
    "desktop.ini",
    ".ds_store",
];

/// Explicit download-site spam phrases in `.url`/`.html`/`.txt` filenames.
/// Matched case-insensitively even when preceded by a number.
const SPAM_KEYWORDS: &[&str] = &[
    "torrent downloaded from",
    "downloaded from",
    "freecoursesite",
    "freecourseweb",
    "tutsnode",
    "gigacourse",
    "downloadly",
    "courseclub",
    "getfreecourses",
    "desirecourse",
    "ftuapps",
    "get bonus downloads here",
    "get your files here",
];

/// Common web TLDs used to detect bare-domain spam links like
/// `www.example.com.url` or `[CourseClub.Me].url` without catching code names
/// like `Node.js.txt` or `01.Go.html`.
const WEB_TLDS: &[&str] = &[
    "com", "net", "org", "me", "ir", "io", "co", "cc", "to", "xyz", "site", "info", "biz", "club",
    "online", "pro", "tv", "ru", "in", "ws", "gg", "dev", "app", "edu", "gov", "uk", "de", "fr",
    "br", "ca", "au", "top", "vip", "pw", "ly",
];

/// NFC + Unicode case-folded key for matching filenames across macOS NFD / NFC
/// and case differences.
fn normalize_name(s: &str) -> String {
    s.nfc().collect::<String>().to_lowercase()
}

/// Strip the last extension from `name`, returning the stem.
fn stem_of(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

// --- File classification helpers ---

pub(crate) fn is_video(ext: &str) -> bool {
    VIDEO_EXTENSIONS.contains(&ext)
}

pub(crate) fn is_subtitle(ext: &str) -> bool {
    SUBTITLE_EXTENSIONS.contains(&ext)
}

pub(crate) fn is_hidden(name: &str) -> bool {
    name.starts_with('.')
}

pub(crate) fn is_thumbnail_file(name: &str) -> bool {
    let lower = name.to_lowercase();
    let stem = lower.rsplit_once('.').map(|(n, _)| n).unwrap_or(&lower);
    THUMBNAIL_NAMES.contains(&stem)
}

pub(crate) fn is_description_file(name: &str) -> bool {
    DESCRIPTION_NAMES.contains(&name.to_lowercase().as_str())
}

/// Technical/sidecar/incomplete-download extensions that should stay hidden
/// (`resource_type_of` returns `None`).
pub(crate) fn is_metadata_file(ext: &str) -> bool {
    matches!(
        ext,
        "json"
            | "nfo"
            | "sfv"
            | "md5"
            | "torrent"
            | "part"
            | "crdownload"
            | "!qb"
            | "aria2"
            | "ini"
            | "db"
            | "lnk"
    )
}

/// Check if a video file is a sample/trailer/promo that should be excluded from
/// lessons.
///
/// Unnumbered stems like `"preview.mp4"` and `"sample.avi"` are excluded, while
/// numbered lessons like `"05 - Preview.mp4"` survive unless they contain an
/// explicit promo token (`trailer`, `promo`, `teaser`, `advertisement`,
/// `course_preview`, `course_trailer`, `intro_promo`).
pub(crate) fn is_sample_video(name: &str) -> bool {
    let stem = normalize_name(stem_of(name));
    let stem_trimmed = stem.trim();
    let has_number = extract_leading_number(stem_trimmed).is_some();

    // Strip leading digits and common separators for explicit promo comparison.
    let cleaned = stem_trimmed.trim_start_matches(|c: char| {
        c.is_ascii_digit() || c == ' ' || c == '-' || c == '_' || c == '.'
    });
    let cleaned_snake = to_snake_tokens(cleaned);
    let stem_snake = to_snake_tokens(stem_trimmed);

    // Explicit promo tokens apply regardless of leading sequence numbers.
    if EXPLICIT_PROMO_STEMS.contains(&cleaned_snake.as_str())
        || EXPLICIT_PROMO_STEMS.contains(&stem_snake.as_str())
    {
        return true;
    }
    for &compound in EXPLICIT_PROMO_COMPOUNDS {
        if contains_snake_phrase(&cleaned_snake, compound) {
            return true;
        }
    }

    // Generic sample words (`preview`, `sample`) only filter unnumbered files
    // so real lessons like `"05 - Preview.mp4"` are preserved.
    !has_number && UNNUMBERED_SAMPLE_STEMS.contains(&stem_snake.as_str())
}

/// Normalize whitespace, hyphens, and underscores into single `_` tokens so
/// `"Course Preview"` and `"course-preview"` both become `"course_preview"`.
fn to_snake_tokens(s: &str) -> String {
    s.split(|c: char| c.is_whitespace() || c == '-' || c == '_' || c == '.')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

/// Check whether `haystack` (underscore-separated tokens) contains `phrase`
/// aligned to `_` token boundaries.
fn contains_snake_phrase(haystack: &str, phrase: &str) -> bool {
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(phrase) {
        let idx = start + rel;
        let end = idx + phrase.len();
        let left_ok = idx == 0 || haystack.as_bytes()[idx - 1] == b'_';
        let right_ok = end == haystack.len() || haystack.as_bytes()[end] == b'_';
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

/// True when `token` (already lowercase, trimmed of outer brackets/parens)
/// looks like a bare domain such as `www.example.com` or `courseclub.me`.
fn is_bare_domain(token: &str) -> bool {
    let mut s = token.trim();
    // Strip wrapping `[...]` or `(...)`
    loop {
        if let Some(inner) = s.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
            s = inner.trim();
        } else if let Some(inner) = s.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
            s = inner.trim();
        } else {
            break;
        }
    }
    if let Some(rest) = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")) {
        s = rest.trim_end_matches('/');
    }
    if s.is_empty() || s.contains(char::is_whitespace) || !s.contains('.') {
        return false;
    }
    if !s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return false;
    }
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() < 2 || parts.iter().any(|p| p.is_empty()) {
        return false;
    }
    let tld = *parts.last().unwrap();
    WEB_TLDS.contains(&tld)
}

/// True when any whitespace-separated word in `stem` looks like a domain or URL
/// (e.g. `"visit www.example.com"` or `"visit example.com"`).
fn contains_domain_token(stem: &str) -> bool {
    stem.split_whitespace().any(is_bare_domain)
}

/// Detect download-site spam files among `.url`, `.html`, `.htm`, `.txt`, `.webloc`.
fn is_spam_file(name: &str) -> bool {
    let ext = ext_of(name);
    if !matches!(ext.as_str(), "url" | "html" | "htm" | "txt" | "webloc") {
        return false;
    }
    let lower_name = normalize_name(name);
    let stem = stem_of(&lower_name).trim();
    if stem.is_empty() {
        return false;
    }

    // Exact known torrent spam filename
    if lower_name == "discuss.txt" {
        return true;
    }

    // Explicit pirate/download-site keywords (ignore even if numbered)
    if SPAM_KEYWORDS.iter().any(|kw| stem.contains(kw)) {
        return true;
    }

    // Bare domain filenames like `www.example.com.url` or `[CourseClub.Me].url`
    if is_bare_domain(stem) {
        return true;
    }

    // Conservative prefixes (`visit`, `read me`): require NO leading lesson
    // number unless the filename also carries an explicit domain.
    let has_number = extract_leading_number(stem).is_some();
    let is_visit = stem == "visit"
        || stem.starts_with("visit ")
        || stem.starts_with("visit_")
        || stem.starts_with("visit-");
    let is_read_me = stem == "read me"
        || stem == "read_me"
        || stem == "read-me"
        || stem.starts_with("read me ")
        || stem.starts_with("read me_")
        || stem.starts_with("read me-");

    if is_visit || is_read_me {
        return !has_number || contains_domain_token(stem);
    }

    // Numbered resource containing a domain inside a `visit` clause like
    // `"05 - Visit www.spam.com.url"`
    if contains_domain_token(stem) && stem.contains("visit") {
        return true;
    }

    false
}

fn name_looks_like_link(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("link")
        || lower.contains("url")
        || lower.contains("resource")
        || lower.contains("reference")
}

pub(crate) fn classify_resource(ext: &str, name: &str) -> ResourceType {
    if ext == "pdf" {
        ResourceType::Pdf
    } else if DOCUMENT_EXTENSIONS.contains(&ext) {
        ResourceType::Document
    } else if LINK_EXTENSIONS.contains(&ext) {
        ResourceType::Link
    } else if HTML_EXTENSIONS.contains(&ext) {
        if name_looks_like_link(name) {
            ResourceType::Link
        } else {
            ResourceType::Document
        }
    } else if TEXT_EXTENSIONS.contains(&ext) {
        if name_looks_like_link(name) {
            ResourceType::Link
        } else {
            ResourceType::Text
        }
    } else if ARCHIVE_EXTENSIONS.contains(&ext) {
        ResourceType::Archive
    } else if IMAGE_EXTENSIONS.contains(&ext) {
        ResourceType::Image
    } else if CODE_EXTENSIONS.contains(&ext) {
        ResourceType::Code
    } else {
        ResourceType::Other
    }
}

/// Returns `true` when `ext` is an unrecognized resource type (used by legacy
/// confidence calculation in `mod.rs`).
pub(crate) fn classify_resource_known(ext: &str, name: &str) -> bool {
    !is_known_resource(ext, name)
}

/// How many videos in a folder start with each lesson number.
pub(crate) fn leading_number_counts<'a>(
    names: impl Iterator<Item = &'a str>,
) -> HashMap<u32, usize> {
    let mut counts = HashMap::new();
    for name in names {
        if let Some(n) = extract_leading_number(name) {
            *counts.entry(n).or_insert(0) += 1;
        }
    }
    counts
}

fn exact_base_match(file_name: &str, video_name: &str) -> bool {
    normalize_name(stem_of(file_name)) == normalize_name(&video_base_name(video_name))
}

fn unique_number_match(
    file_name: &str,
    video_name: &str,
    video_numbers: &HashMap<u32, usize>,
) -> bool {
    match (
        extract_leading_number(file_name),
        extract_leading_number(video_name),
    ) {
        (Some(f), Some(v)) => f == v && video_numbers.get(&v) == Some(&1),
        _ => false,
    }
}

/// Whether an attachment belongs to a lesson video: the same base name after
/// NFC + case folding (`"intro.mp4"` / `"Intro.pdf"`), or the same leading
/// lesson number, as in Udemy downloads (`"004 Worksheet intro.mp4"` /
/// `"004 App-worksheet.pdf"`). Number matching only applies when no other video
/// in the folder shares the number.
pub(crate) fn resource_belongs_to(
    file_name: &str,
    video_name: &str,
    video_numbers: &HashMap<u32, usize>,
) -> bool {
    exact_base_match(file_name, video_name)
        || unique_number_match(file_name, video_name, video_numbers)
}

/// Lesson for a known resource with a leading lesson number that matched no
/// video directly. Udemy "article", starter code, and slide lectures ship a
/// numbered file with no video of their own (`"005 Starter Code.zip"`,
/// `"006 Article.html"`, `"007 Slides.pptx"` between lessons 004 and 008), so
/// it goes to the closest preceding lesson, or the first one. `video_names`
/// must be in lesson order.
pub(crate) fn orphan_pdf_lesson(
    file_name: &str,
    video_names: &[&str],
    video_numbers: &HashMap<u32, usize>,
) -> Option<usize> {
    let ext = ext_of(file_name);
    if !is_known_resource(&ext, file_name) || video_names.is_empty() {
        return None;
    }
    let number = extract_leading_number(file_name)?;
    if video_names
        .iter()
        .any(|v| resource_belongs_to(file_name, v, video_numbers))
    {
        return None;
    }
    let preceding = video_names
        .iter()
        .rposition(|v| extract_leading_number(v).is_some_and(|n| n < number));
    Some(preceding.unwrap_or(0))
}

/// Lesson for a file that matched no video by name or number. Any numbered
/// known resource follows `orphan_pdf_lesson`. In a section folder, any other
/// known resource goes to the section's first lesson, so a `"Workbook.pdf"`
/// beside the videos still shows up. At the course root (`in_section` false)
/// unmatched unnumbered files stay course-level resources, so they get no lesson.
pub(crate) fn unmatched_file_lesson(
    file_name: &str,
    video_names: &[&str],
    video_numbers: &HashMap<u32, usize>,
    in_section: bool,
) -> Option<usize> {
    if video_names.is_empty()
        || video_names
            .iter()
            .any(|v| resource_belongs_to(file_name, v, video_numbers))
    {
        return None;
    }
    if let Some(i) = orphan_pdf_lesson(file_name, video_names, video_numbers) {
        return Some(i);
    }
    (in_section && is_known_resource(&ext_of(file_name), file_name)).then_some(0)
}

/// A known resource (PDF, document, text, archive, image, code, or link) — not
/// an ignored metadata file or an unrecognized binary like `.exe`.
pub(crate) fn is_known_resource(ext: &str, name: &str) -> bool {
    !is_metadata_file(ext) && !matches!(classify_resource(ext, name), ResourceType::Other)
}

pub(crate) fn ext_of(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.to_lowercase())
        .unwrap_or_default()
}

// =====================================================================
// CONTRACT API — the structure code in mod.rs calls only these. Keep the
// signatures stable; change the internals freely.
// =====================================================================

/// Audio formats, used as lessons only by audio-only courses.
pub(crate) const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "aac", "ogg", "oga", "opus", "flac", "wav",
];

pub(crate) fn is_audio(ext: &str) -> bool {
    AUDIO_EXTENSIONS.contains(&ext)
}

/// Files and folders never shown nor used for structure detection: hidden
/// files, OS/NAS junk, and download-site spam. `is_dir` says which it is.
pub(crate) fn is_ignored_entry(name: &str, is_dir: bool) -> bool {
    if is_hidden(name) {
        return true;
    }
    let lower = normalize_name(name);
    if is_dir {
        return IGNORED_DIRS.contains(&lower.as_str()) || lower.starts_with(".trash");
    }
    if IGNORED_FILES.contains(&lower.as_str()) {
        return true;
    }
    is_spam_file(name)
}

/// Lesson file (video) by name; sample/trailer videos excluded.
pub(crate) fn is_lesson_video(name: &str) -> bool {
    is_video(&ext_of(name)) && !is_sample_video(name)
}

/// What a non-video, non-subtitle file is, or None if it should not be shown
/// at all (metadata such as `.nfo`/`.json`/`.torrent`/`.lnk`).
pub(crate) fn resource_type_of(name: &str) -> Option<ResourceType> {
    let ext = ext_of(name);
    if is_metadata_file(&ext) {
        return None;
    }
    Some(classify_resource(&ext, name))
}

/// For each of `file_names`, the lessons it attaches to (indices into
/// `video_names`, which are in lesson order). An empty list means it attaches
/// to none: at the course root (`in_section` false) such files are
/// course-level resources; inside a section they are dropped.
///
/// Attachment priority and uniqueness invariant:
/// 1. Exact NFC/case-insensitive base-name match. Only in this tier may a file
///    attach to more than one lesson (when multiple lessons share that exact
///    base name, e.g. `Intro.mp4` and `Intro.mkv`).
/// 2. Unique leading-number match (at most one lesson).
/// 3. Fallback via `unmatched_file_lesson`: numbered known resources attach to
///    the closest preceding lesson (or lesson 0); unnumbered known resources
///    inside a section attach to lesson 0 (at most one lesson).
pub(crate) fn assign_resources(
    video_names: &[&str],
    file_names: &[&str],
    in_section: bool,
) -> Vec<Vec<usize>> {
    let counts = leading_number_counts(video_names.iter().copied());
    file_names
        .iter()
        .map(|file| {
            // 1. Exact base-name match (may match multiple lessons ONLY when each
            //    has the exact same base name).
            let exact: Vec<usize> = video_names
                .iter()
                .enumerate()
                .filter(|(_, v)| exact_base_match(file, v))
                .map(|(i, _)| i)
                .collect();
            if !exact.is_empty() {
                return exact;
            }

            // 2. Unique leading-number match (guaranteed at most 1 lesson).
            if let Some(idx) = video_names
                .iter()
                .position(|v| unique_number_match(file, v, &counts))
            {
                return vec![idx];
            }

            // 3. Unmatched fallback (numbered known resource -> closest preceding
            //    lesson; section unnumbered known resource -> lesson 0).
            if let Some(i) = unmatched_file_lesson(file, video_names, &counts, in_section) {
                return vec![i];
            }

            Vec::new()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resources_match_lessons_by_base_name_or_unique_number() {
        let videos = [
            "003 Featured by app store.mp4",
            "004 WORKSHEET Fill this out.mp4",
            "5 a.mp4",
            "5 b.mp4",
        ];
        let counts = super::leading_number_counts(videos.iter().copied());
        let belongs = |file: &str, video: &str| super::resource_belongs_to(file, video, &counts);

        assert!(belongs("004 App-worksheet.pdf", videos[1]));
        assert!(belongs("003 Link-to-the-form.url", videos[0]));
        assert!(!belongs("004 App-worksheet.pdf", videos[0]));
        assert!(belongs("003 Featured by app store.pdf", videos[0]));
        // Ambiguous number: only an exact base-name match counts.
        assert!(!belongs("5 notes.pdf", videos[2]));
        assert!(belongs("5 a.pdf", videos[2]));
        assert!(!belongs("external-links.txt", videos[0]));
    }

    #[test]
    fn resource_base_name_match_is_nfc_and_case_insensitive() {
        let videos = ["01 Caf\u{00e9} Setup.mp4"];
        let files = ["01 cafe\u{0301} setup.pdf"];
        let assigned = assign_resources(&videos, &files, true);
        assert_eq!(assigned, vec![vec![0]]);
    }

    #[test]
    fn unmatched_numbered_resources_go_to_the_closest_preceding_lesson() {
        let videos = ["1. Intro.mp4", "4. How an app works.mp4", "10. Help.mp4"];
        let counts = super::leading_number_counts(videos.iter().copied());
        let lesson = |file: &str| super::orphan_pdf_lesson(file, &videos, &counts);

        assert_eq!(lesson("2. iOS Syllabus.pdf"), Some(0));
        assert_eq!(lesson("8. 12-Rules-eBook.pdf"), Some(1));
        assert_eq!(lesson("68. Playsheet.pdf"), Some(2));
        assert_eq!(lesson("0. Before you start.pdf"), Some(0));
        // Generalized beyond PDFs: any known numbered resource attaches to
        // the closest preceding lesson.
        assert_eq!(lesson("5. Starter Code.zip"), Some(1));
        assert_eq!(lesson("6. Article.html"), Some(1));
        assert_eq!(lesson("7. Slides.pptx"), Some(1));
        assert_eq!(lesson("2. Screenshot.png"), Some(0));
        assert_eq!(lesson("9. main.py"), Some(1));
        // Matched files, unnumbered files, metadata, and unknown binaries stay None.
        assert_eq!(lesson("4. Slides.pdf"), None);
        assert_eq!(lesson("Handbook.pdf"), None);
        assert_eq!(lesson("2. installer.exe"), None);
        assert_eq!(lesson("2. info.nfo"), None);
    }

    #[test]
    fn assign_resources_generalised_and_single_lesson_invariant() {
        let videos = ["004 Intro.mp4", "008 Deep Dive.mp4"];
        let files = [
            "005 Starter Code.zip",
            "006 Article.html",
            "007 Slides.pptx",
            "008 Deep Dive.pdf",
            "Bonus.pdf",
        ];
        let assigned = assign_resources(&videos, &files, false);
        assert_eq!(assigned[0], vec![0]); // 005 -> lesson 004
        assert_eq!(assigned[1], vec![0]); // 006 -> lesson 004
        assert_eq!(assigned[2], vec![0]); // 007 -> lesson 004
        assert_eq!(assigned[3], vec![1]); // exact match 008
        assert_eq!(assigned[4], Vec::<usize>::new()); // unnumbered at root -> course-level

        // Exact base-name match is the only case where a file attaches to >1 lesson.
        let dup_videos = ["Intro.mp4", "Intro.mkv"];
        let assigned_dup = assign_resources(&dup_videos, &["Intro.pdf"], true);
        assert_eq!(assigned_dup[0], vec![0, 1]);
    }

    #[test]
    fn unmatched_section_files_go_to_the_first_lesson() {
        let videos = ["1. Intro.mp4", "4. How an app works.mp4"];
        let counts = super::leading_number_counts(videos.iter().copied());
        let lesson =
            |file: &str, in_section: bool| super::unmatched_file_lesson(file, &videos, &counts, in_section);

        assert_eq!(lesson("Workbook.pdf", true), Some(0));
        assert_eq!(lesson("Slides.pptx", true), Some(0));
        assert_eq!(lesson("Starter code.zip", true), Some(0));
        // Numbered known resources go to the closest preceding lesson.
        assert_eq!(lesson("8. Cheatsheet.pdf", true), Some(1));
        assert_eq!(lesson("6. Article.html", true), Some(1));
        // Matched files are already attached; unknown types are skipped.
        assert_eq!(lesson("4. Slides.pdf", true), None);
        assert_eq!(lesson("setup.exe", true), None);
        // At the course root, unmatched unnumbered files stay course-level only.
        assert_eq!(lesson("Workbook.pdf", false), None);
        assert_eq!(lesson("8. Cheatsheet.pdf", false), Some(1));
    }

    // --- Item 5 & 6: File types, links, articles, metadata ---

    #[test]
    fn file_type_extensions_and_resource_classification() {
        // Video extensions
        for ext in ["mp4", "mkv", "ogv", "3gp", "f4v", "m2ts", "mts"] {
            assert!(is_video(ext), "expected video: {ext}");
        }
        assert!(!is_video("rmvb"));
        assert!(!is_video("divx"));

        // Audio extensions
        for ext in ["mp3", "m4a", "aac", "ogg", "oga", "opus", "flac", "wav"] {
            assert!(is_audio(ext), "expected audio: {ext}");
        }

        // Subtitle extensions
        for ext in ["srt", "vtt", "ass", "ssa", "sub", "sbv"] {
            assert!(is_subtitle(ext), "expected subtitle: {ext}");
        }

        // Archives
        for file in [
            "a.7z", "a.tar", "a.gz", "a.tgz", "a.bz2", "a.xz", "a.zip", "a.rar",
        ] {
            assert!(matches!(resource_type_of(file), Some(ResourceType::Archive)), "{file}");
        }

        // Documents
        for file in [
            "a.epub", "a.rtf", "a.odt", "a.odp", "a.ods", "a.csv", "a.key", "a.pages", "a.numbers",
        ] {
            assert!(matches!(resource_type_of(file), Some(ResourceType::Document)), "{file}");
        }

        // Code
        for file in [
            "app.py", "index.js", "app.ts", "comp.jsx", "comp.tsx", "main.rs", "main.go",
            "App.java", "App.kt", "main.c", "main.cpp", "defs.h", "Program.cs", "app.rb",
            "index.php", "App.swift", "schema.sql", "build.sh", "demo.ipynb",
        ] {
            assert!(matches!(resource_type_of(file), Some(ResourceType::Code)), "{file}");
        }

        // Images
        for file in ["diagram.svg", "photo.avif", "shot.heic"] {
            assert!(matches!(resource_type_of(file), Some(ResourceType::Image)), "{file}");
        }

        // Links and articles
        assert!(matches!(resource_type_of("003 Links.url"), Some(ResourceType::Link)));
        assert!(matches!(resource_type_of("Docs.webloc"), Some(ResourceType::Link)));
        assert!(matches!(resource_type_of("Docs.desktop"), Some(ResourceType::Link)));
        assert!(matches!(resource_type_of("004 Article.html"), Some(ResourceType::Document)));
        assert!(matches!(resource_type_of("004 Notes.htm"), Some(ResourceType::Document)));
        assert!(matches!(resource_type_of("005 Useful Links.html"), Some(ResourceType::Link)));
        assert!(matches!(resource_type_of("006 Course Resources.htm"), Some(ResourceType::Link)));
        assert!(matches!(resource_type_of("links.txt"), Some(ResourceType::Link)));
        assert!(matches!(resource_type_of("resources.txt"), Some(ResourceType::Link)));

        // Hidden metadata / incomplete downloads / Windows .lnk
        for hidden in [
            "meta.json",
            "release.nfo",
            "check.sfv",
            "check.md5",
            "course.torrent",
            "video.mp4.part",
            "video.mp4.crdownload",
            "video.mp4.!qb",
            "video.mp4.aria2",
            "desktop.ini",
            "Thumbs.db",
            "shortcut.lnk",
        ] {
            assert!(resource_type_of(hidden).is_none(), "expected None for {hidden}");
        }
    }

    // --- Item 7: Junk / spam filter ---

    #[test]
    fn ignored_entries_os_nas_and_download_spam() {
        // Hidden
        assert!(is_ignored_entry(".DS_Store", false));
        assert!(is_ignored_entry(".Trash-1000", true));
        assert!(is_ignored_entry(".git", true));

        // OS / NAS dirs
        for dir in [
            "__MACOSX",
            "@eaDir",
            "#recycle",
            "#snapshot",
            "$RECYCLE.BIN",
            "System Volume Information",
            "lost+found",
        ] {
            assert!(is_ignored_entry(dir, true), "expected ignored dir: {dir}");
        }

        // OS junk files
        for file in ["Thumbs.db", "desktop.ini", ".DS_Store", "ehthumbs.db"] {
            assert!(is_ignored_entry(file, false), "expected ignored file: {file}");
        }

        // Download-site spam files
        for spam in [
            "Torrent downloaded from Demonoid.me.txt",
            "Downloaded from FreeCourseSite.com.txt",
            "FreeCourseWeb.com.url",
            "TutsNode.com - Free Courses.url",
            "GigaCourse.com.html",
            "www.Downloadly.ir.url",
            "[CourseClub.Me].url",
            "GetFreeCourses.co.url",
            "DesireCourse.net.url",
            "FTUApps.com.txt",
            "Get Bonus Downloads Here.url",
            "Get your files here.txt",
            "Discuss.txt",
            "www.example.com.url",
            "Visit our site.url",
            "Read Me.txt",
            "001 FreeCourseSite.com.url",
        ] {
            assert!(is_ignored_entry(spam, false), "expected spam ignored: {spam}");
        }

        // Legitimate lesson resources must survive
        for legit in [
            "003 Visit the docs.url",
            "05 - Visit the Documentation.html",
            "01 - Read Me.txt",
            "README.md",
            "003 Links.url",
            "004 Article.html",
            "Node.js.txt",
            "01.Go.html",
            "Section 1",
        ] {
            assert!(!is_ignored_entry(legit, false), "should NOT ignore: {legit}");
        }
    }

    // --- Item 10: is_sample_video ---

    #[test]
    fn sample_video_detection() {
        assert!(is_sample_video("trailer.mp4"));
        assert!(is_sample_video("preview.mp4"));
        assert!(is_sample_video("promo.mkv"));
        assert!(is_sample_video("sample.avi"));
        assert!(is_sample_video("TRAILER.MP4"));
        assert!(is_sample_video("course_preview.mp4"));
        assert!(is_sample_video("Course Trailer.mp4"));
        assert!(is_sample_video("teaser.mp4"));
        assert!(is_sample_video("advertisement.mp4"));
    }

    #[test]
    fn sample_video_with_leading_number() {
        assert!(is_sample_video("00 - trailer.mp4"));
        assert!(is_sample_video("00 - Course Preview.mp4"));
        assert!(is_sample_video("00 - Course Trailer.mp4"));
        assert!(is_sample_video("01 - promo.mp4"));
        assert!(is_sample_video("00 - teaser.mp4"));
        // Numbered `preview` and `sample` lessons must NOT be dropped!
        assert!(!is_sample_video("05 - Preview.mp4"));
        assert!(!is_sample_video("01_sample.mp4"));
    }

    #[test]
    fn non_sample_videos() {
        assert!(!is_sample_video("01 - Introduction.mp4"));
        assert!(!is_sample_video("Lecture 3 - Algorithms.mp4"));
        assert!(!is_sample_video("trailer_park_boys.mp4")); // not an exact stem match
        assert!(!is_sample_video("ad.mp4")); // `ad` dropped (too short)
        assert!(!is_sample_video("03 - Ad Campaign.mp4"));
    }

    #[test]
    fn lesson_video_combines_video_ext_and_sample_filter() {
        assert!(is_lesson_video("01 - Intro.mp4"));
        assert!(is_lesson_video("05 - Preview.mp4"));
        assert!(is_lesson_video("02 - Clip.ogv"));
        assert!(!is_lesson_video("trailer.mp4"));
        assert!(!is_lesson_video("00 - Course Trailer.mp4"));
        assert!(!is_lesson_video("01 - Track.mp3"));
    }
}
