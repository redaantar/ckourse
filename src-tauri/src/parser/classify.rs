//! File classification by extension/name, and attaching resources to lessons.

use super::*;

pub(crate) const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "webm", "avi", "mov", "flv", "wmv", "m4v", "ts", "mpeg", "mpg", "vob",
];

pub(crate) const SUBTITLE_EXTENSIONS: &[&str] = &["srt", "vtt", "ass", "ssa", "sub"];

pub(crate) const DOCUMENT_EXTENSIONS: &[&str] = &["pdf", "doc", "docx", "ppt", "pptx", "xls", "xlsx"];
pub(crate) const TEXT_EXTENSIONS: &[&str] = &["txt", "md"];
pub(crate) const ARCHIVE_EXTENSIONS: &[&str] = &["zip", "rar"];
pub(crate) const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "gif", "bmp", "webp"];
pub(crate) const THUMBNAIL_NAMES: &[&str] = &["thumbnail", "cover", "poster", "artwork"];
pub(crate) const DESCRIPTION_NAMES: &[&str] = &["readme.md", "description.txt", "about.txt"];
pub(crate) const SAMPLE_VIDEO_STEMS: &[&str] = &[
    "trailer", "preview", "promo", "sample", "teaser", "intro_promo", "course_preview",
    "course_trailer", "advertisement", "ad",
];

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

pub(crate) fn is_metadata_file(ext: &str) -> bool {
    matches!(ext, "json" | "html" | "htm" | "nfo" | "url")
}

/// Check if a video file is a sample/trailer/promo that should be excluded from lessons.
pub(crate) fn is_sample_video(name: &str) -> bool {
    let stem = name
        .rsplit_once('.')
        .map(|(n, _)| n)
        .unwrap_or(name)
        .to_lowercase();
    // Clean the stem the same way we clean for matching — strip leading numbers, underscores, hyphens
    let cleaned = stem
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ' || c == '-' || c == '_' || c == '.');
    SAMPLE_VIDEO_STEMS.contains(&cleaned)
        || SAMPLE_VIDEO_STEMS.contains(&stem.as_str())
}

pub(crate) fn classify_resource(ext: &str, name: &str) -> ResourceType {
    if ext == "pdf" {
        ResourceType::Pdf
    } else if DOCUMENT_EXTENSIONS.contains(&ext) {
        ResourceType::Document
    } else if TEXT_EXTENSIONS.contains(&ext) {
        // Check if it's a links file
        let lower = name.to_lowercase();
        if lower.contains("link") || lower.contains("resource") || lower.contains("reference") {
            ResourceType::Link
        } else {
            ResourceType::Text
        }
    } else if ARCHIVE_EXTENSIONS.contains(&ext) {
        ResourceType::Archive
    } else if IMAGE_EXTENSIONS.contains(&ext) {
        ResourceType::Image
    } else {
        ResourceType::Other
    }
}

pub(crate) fn classify_resource_known(ext: &str, _name: &str) -> bool {
    !(DOCUMENT_EXTENSIONS.contains(&ext)
        || TEXT_EXTENSIONS.contains(&ext)
        || ARCHIVE_EXTENSIONS.contains(&ext)
        || IMAGE_EXTENSIONS.contains(&ext))
}

/// How many videos in a folder start with each lesson number.
pub(crate) fn leading_number_counts<'a>(names: impl Iterator<Item = &'a str>) -> HashMap<u32, usize> {
    let mut counts = HashMap::new();
    for name in names {
        if let Some(n) = extract_leading_number(name) {
            *counts.entry(n).or_insert(0) += 1;
        }
    }
    counts
}

/// Whether an attachment belongs to a lesson video: the same base name
/// ("intro.mp4" / "intro.pdf"), or the same leading lesson number, as in Udemy
/// downloads ("004 Worksheet intro.mp4" / "004 App-worksheet.pdf"). Number
/// matching only applies when no other video in the folder shares the number.
pub(crate) fn resource_belongs_to(
    file_name: &str,
    video_name: &str,
    video_numbers: &HashMap<u32, usize>,
) -> bool {
    let file_base = file_name
        .rsplit_once('.')
        .map_or(file_name, |(n, _)| n)
        .to_lowercase();
    if file_base == video_base_name(video_name).to_lowercase() {
        return true;
    }
    match (extract_leading_number(file_name), extract_leading_number(video_name)) {
        (Some(f), Some(v)) => f == v && video_numbers.get(&v) == Some(&1),
        _ => false,
    }
}

/// Lesson for a PDF that matched no video. Udemy "article" lectures ship a PDF
/// with no video of their own ("2. Syllabus.pdf" beside "1. Intro.mp4"), so it
/// goes to the closest preceding lesson, or the first one. `video_names` must be
/// in lesson order.
pub(crate) fn orphan_pdf_lesson(
    file_name: &str,
    video_names: &[&str],
    video_numbers: &HashMap<u32, usize>,
) -> Option<usize> {
    if !file_name.to_lowercase().ends_with(".pdf") || video_names.is_empty() {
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

/// Lesson for a file that matched no video by name or number. Numbered PDFs
/// follow `orphan_pdf_lesson`. In a section folder, any other document, text,
/// archive or image goes to the section's first lesson, so a "Workbook.pdf"
/// beside the videos still shows up. At the course root (`in_section` false)
/// unmatched files are already course-level resources, so they get no lesson.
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

/// A document, text file, archive or image, not some unrecognised file.
pub(crate) fn is_known_resource(ext: &str, name: &str) -> bool {
    !matches!(classify_resource(ext, name), ResourceType::Other)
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
pub(crate) const AUDIO_EXTENSIONS: &[&str] = &[];

pub(crate) fn is_audio(ext: &str) -> bool {
    AUDIO_EXTENSIONS.contains(&ext)
}

/// Files and folders never shown nor used for structure detection: hidden
/// files, OS junk, download-site spam. `is_dir` says which it is.
pub(crate) fn is_ignored_entry(name: &str, _is_dir: bool) -> bool {
    is_hidden(name)
}

/// Lesson file (video) by name; sample/trailer videos excluded.
pub(crate) fn is_lesson_video(name: &str) -> bool {
    is_video(&ext_of(name)) && !is_sample_video(name)
}

/// What a non-video, non-subtitle file is, or None if it should not be shown
/// at all (metadata such as .nfo/.json).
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
pub(crate) fn assign_resources(video_names: &[&str], file_names: &[&str], in_section: bool) -> Vec<Vec<usize>> {
    let counts = leading_number_counts(video_names.iter().copied());
    file_names
        .iter()
        .map(|file| {
            let mut lessons: Vec<usize> = video_names
                .iter()
                .enumerate()
                .filter(|(_, v)| resource_belongs_to(file, v, &counts))
                .map(|(i, _)| i)
                .collect();
            if lessons.is_empty() {
                if let Some(i) = unmatched_file_lesson(file, video_names, &counts, in_section) {
                    lessons.push(i);
                }
            }
            lessons
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resources_match_lessons_by_base_name_or_unique_number() {
        let videos = ["003 Featured by app store.mp4", "004 WORKSHEET Fill this out.mp4", "5 a.mp4", "5 b.mp4"];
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
    fn unmatched_pdfs_go_to_the_closest_preceding_lesson() {
        let videos = ["1. Intro.mp4", "4. How an app works.mp4", "10. Help.mp4"];
        let counts = super::leading_number_counts(videos.iter().copied());
        let lesson = |file: &str| super::orphan_pdf_lesson(file, &videos, &counts);

        assert_eq!(lesson("2. iOS Syllabus.pdf"), Some(0));
        assert_eq!(lesson("8. 12-Rules-eBook.pdf"), Some(1));
        assert_eq!(lesson("68. Playsheet.pdf"), Some(2));
        assert_eq!(lesson("0. Before you start.pdf"), Some(0));
        // Matched PDFs, unnumbered PDFs and other types are left alone.
        assert_eq!(lesson("4. Slides.pdf"), None);
        assert_eq!(lesson("Handbook.pdf"), None);
        assert_eq!(lesson("2. Screenshot.png"), None);
    }

    #[test]
    fn unmatched_section_files_go_to_the_first_lesson() {
        let videos = ["1. Intro.mp4", "4. How an app works.mp4"];
        let counts = super::leading_number_counts(videos.iter().copied());
        let lesson = |file: &str, in_section: bool| super::unmatched_file_lesson(file, &videos, &counts, in_section);

        assert_eq!(lesson("Workbook.pdf", true), Some(0));
        assert_eq!(lesson("Slides.pptx", true), Some(0));
        assert_eq!(lesson("Starter code.zip", true), Some(0));
        // Numbered PDFs still go to the closest preceding lesson.
        assert_eq!(lesson("8. Cheatsheet.pdf", true), Some(1));
        // Matched files are already attached; unknown types are skipped.
        assert_eq!(lesson("4. Slides.pdf", true), None);
        assert_eq!(lesson("setup.exe", true), None);
        // At the course root, unmatched files stay course-level only.
        assert_eq!(lesson("Workbook.pdf", false), None);
        assert_eq!(lesson("8. Cheatsheet.pdf", false), Some(1));
    }

    // --- is_sample_video ---

    #[test]
    fn sample_video_detection() {
        assert!(is_sample_video("trailer.mp4"));
        assert!(is_sample_video("preview.mp4"));
        assert!(is_sample_video("promo.mkv"));
        assert!(is_sample_video("sample.avi"));
        assert!(is_sample_video("TRAILER.MP4"));
        assert!(is_sample_video("course_preview.mp4"));
    }

    #[test]
    fn sample_video_with_leading_number() {
        assert!(is_sample_video("00 - trailer.mp4"));
        assert!(is_sample_video("01_sample.mp4"));
    }

    #[test]
    fn non_sample_videos() {
        assert!(!is_sample_video("01 - Introduction.mp4"));
        assert!(!is_sample_video("Lecture 3 - Algorithms.mp4"));
        assert!(!is_sample_video("trailer_park_boys.mp4")); // not an exact stem match
    }
}

