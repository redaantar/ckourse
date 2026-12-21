use serde::{Deserialize, Serialize};
// The helper modules import these through `use super::*`.
#[allow(unused_imports)]
use std::collections::HashMap;
use std::fs;
#[allow(unused_imports)]
use std::path::{Path, PathBuf};

mod classify;
mod folders;
mod naming;
mod probe;
mod subtitles;
mod tree;
mod walk;

// Glob imports: the helper modules see each other through `use super::*`.
// The structure code itself calls only their CONTRACT API.
#[allow(unused_imports)]
use classify::*;
#[allow(unused_imports)]
use folders::*;
#[allow(unused_imports)]
use naming::*;
#[allow(unused_imports)]
use probe::*;
#[allow(unused_imports)]
use subtitles::*;

pub use probe::find_bundled_bin;
#[allow(unused_imports)]
pub use subtitles::normalize_language;

// --- Output types ---

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ParsedCourse {
    pub title: String,
    pub description: Option<String>,
    pub thumbnail_path: Option<String>,
    pub sections: Vec<ParsedSection>,
    pub resources: Vec<ParsedResource>,
    pub confidence: Confidence,
    pub confidence_reasons: Vec<String>,
    pub total_video_count: usize,
    pub folder_path: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ParsedSection {
    pub title: String,
    pub order: usize,
    pub lessons: Vec<ParsedLesson>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ParsedLesson {
    pub title: String,
    pub order: usize,
    pub video_path: String,
    pub duration_secs: u64,
    pub subtitles: Vec<ParsedSubtitle>,
    pub resources: Vec<ParsedResource>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ParsedSubtitle {
    pub path: String,
    pub language: Option<String>,
    pub is_positional_match: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ParsedResource {
    pub title: String,
    pub path: String,
    #[serde(rename = "type")]
    pub resource_type: ResourceType,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub enum ResourceType {
    Pdf,
    Document,
    Text,
    Archive,
    Image,
    Code,
    Link,
    Other,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub enum Confidence {
    High,
    Medium,
    Low,
}


// --- Entry points ---
//
// Both sources run the same structure algorithm (`tree::build_course`) over a
// `SourceEntry` tree: a local folder is read into one first, a remote source
// lists one up front. Only the post-passes differ: local lessons get their
// durations and embedded subtitles probed, and the course its description and
// thumbnail from the files beside it.

/// Lesson files probed at once; each probe may run an ffprobe process.
const PROBE_CONCURRENCY: usize = 8;

pub fn parse_folder(folder_path: &Path) -> Result<ParsedCourse, String> {
    if !folder_path.is_dir() {
        return Err("Path is not a directory".to_string());
    }

    let folder_name = folder_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Untitled Course")
        .to_string();

    let (children, truncated) = walk::read_local_tree(folder_path)?;
    let children = walk::prune(children, 0);
    let mut course = tree::build_course(&folder_name, &children, &folder_path.to_string_lossy())?;

    course.description = detect_description(&children);
    course.thumbnail_path = detect_thumbnail(&children);
    probe_lessons(&mut course.sections);
    if truncated {
        course.confidence_reasons.push("Folder too large — some files were skipped".to_string());
        course.confidence = Confidence::Low;
    }
    Ok(course)
}

/// Durations and embedded subtitle tracks of every local lesson, a bounded
/// number of files at a time.
fn probe_lessons(sections: &mut [ParsedSection]) {
    let mut lessons: Vec<&mut ParsedLesson> = sections.iter_mut().flat_map(|s| s.lessons.iter_mut()).collect();
    for chunk in lessons.chunks_mut(PROBE_CONCURRENCY) {
        let paths: Vec<&Path> = chunk.iter().map(|l| Path::new(l.video_path.as_str())).collect();
        let results = probe_videos(&paths);
        for (lesson, (duration, embedded)) in chunk.iter_mut().zip(results) {
            lesson.duration_secs = duration;
            lesson.subtitles.extend(embedded);
        }
    }
}

// --- Description & thumbnail detection (local only) ---

/// Text of a "README.md" / "description.txt" beside the course's videos.
fn detect_description(root: &[SourceEntry]) -> Option<String> {
    root.iter()
        .filter(|e| !e.is_folder && is_description_file(&e.name))
        .filter_map(|e| fs::read_to_string(&e.uri).ok())
        .map(|content| content.trim().to_string())
        .find(|content| !content.is_empty())
}

/// A "cover.jpg" / "thumbnail.png" beside the course's videos.
fn detect_thumbnail(root: &[SourceEntry]) -> Option<String> {
    root.iter()
        .find(|e| {
            !e.is_folder
                && is_thumbnail_file(&e.name)
                && matches!(resource_type_of(&e.name), Some(ResourceType::Image))
        })
        .map(|e| e.uri.clone())
}

// =====================================================================
// Remote sources (Google Drive, SFTP, WebDAV, S3)
//
// No remote source can be walked lazily or probed with ffprobe, so the caller
// fetches the whole subtree up front into an in-memory `SourceEntry` tree.
//
// Each entry carries the `uri` it should be stored under (`gdrive:<fileId>`,
// `srv:<serverId>:<path>`), so progress/resume keys on a stable identifier and
// the matching URI-scheme protocol can stream it back.
// =====================================================================

/// An in-memory node from a remote listing (Drive files.list, SFTP readdir,
/// WebDAV PROPFIND, S3 ListObjectsV2), or from reading a local folder.
pub struct SourceEntry {
    /// The URI this entry is stored as — `gdrive:<fileId>`, `srv:<serverId>:<path>`,
    /// or a filesystem path for a local folder.
    pub uri: String,
    pub name: String,
    /// MIME type (e.g. "video/mp4", "application/vnd.google-apps.folder").
    /// Sources that don't report one leave this empty and classification falls
    /// back to the file extension.
    pub mime_type: String,
    pub is_folder: bool,
    /// Seconds, when the source reports it (Drive's videoMediaMetadata); 0
    /// otherwise — the player backfills it on first playback.
    pub duration_secs: u64,
    /// Populated for folders.
    pub children: Vec<SourceEntry>,
}

/// Build a `ParsedCourse` from an in-memory remote subtree. `root_uri`
/// identifies the picked root (stored as the course's `folder_path` so it can
/// be re-synced later).
pub fn parse_source_tree(
    root_name: &str,
    root_children: Vec<SourceEntry>,
    root_uri: &str,
) -> Result<ParsedCourse, String> {
    let children = walk::prune(root_children, 0);
    tree::build_course(root_name, &children, root_uri)
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- remote sources (SFTP / WebDAV / S3) ---
    //
    // Remote listings report no MIME type and no duration, so classification
    // rests entirely on the file extension — unlike Drive, which supplies both.

    fn remote_file(name: &str) -> SourceEntry {
        SourceEntry {
            uri: format!("srv:srv-1:/Course/{name}"),
            name: name.to_string(),
            mime_type: String::new(),
            is_folder: false,
            duration_secs: 0,
            children: Vec::new(),
        }
    }

    fn remote_folder(name: &str, children: Vec<SourceEntry>) -> SourceEntry {
        SourceEntry {
            uri: format!("srv:srv-1:/Course/{name}"),
            name: name.to_string(),
            mime_type: String::new(),
            is_folder: true,
            duration_secs: 0,
            children,
        }
    }

    #[test]
    fn remote_flat_course_detects_videos_by_extension() {
        let children = vec![
            remote_file("01 - Intro.mp4"),
            remote_file("02 - Setup.mkv"),
            remote_file("notes.pdf"),
        ];
        let course = parse_source_tree("Rust 101", children, "srv:srv-1:/Course").unwrap();

        assert_eq!(course.total_video_count, 2);
        assert_eq!(course.folder_path, "srv:srv-1:/Course");
        assert_eq!(course.sections[0].lessons[0].video_path, "srv:srv-1:/Course/01 - Intro.mp4");
        // The PDF is a course resource, not a lesson.
        assert_eq!(course.resources.len(), 1);
        assert!(course.sections[0].lessons.iter().all(|l| l.resources.is_empty()));
    }

    #[test]
    fn remote_unmatched_files_in_a_section_folder_are_kept() {
        let children = vec![
            remote_folder(
                "01 - Basics",
                vec![remote_file("01 - Hello.mp4"), remote_file("02 - Types.mp4"), remote_file("Workbook.pdf")],
            ),
            remote_folder(
                "02 - Advanced",
                vec![
                    remote_file("Handout.docx"),
                    // Two videos each, so these are real subsections, not
                    // one-lesson-per-folder.
                    remote_folder("01 - Traits", vec![remote_file("01 - Intro.mp4"), remote_file("02 - Bounds.mp4")]),
                    remote_folder("02 - Macros", vec![remote_file("01 - Intro.mp4"), remote_file("02 - Hygiene.mp4")]),
                ],
            ),
        ];
        let course = parse_source_tree("Rust", children, "srv:srv-1:/Course").unwrap();
        let names = |s: usize, l: usize| -> Vec<String> {
            course.sections[s].lessons[l].resources.iter().map(|r| r.title.clone()).collect()
        };

        assert_eq!(names(0, 0), vec!["Workbook"]);
        assert!(names(0, 1).is_empty());
        // A file beside subsections goes to the module's first lesson.
        assert_eq!(names(1, 0), vec!["Handout"]);
        assert!(names(2, 0).is_empty());
    }

    #[test]
    fn remote_lessons_have_no_duration_until_played() {
        let children = vec![remote_file("01 - Intro.mp4")];
        let course = parse_source_tree("Rust", children, "srv:srv-1:/Course").unwrap();
        assert_eq!(course.sections[0].lessons[0].duration_secs, 0);
    }

    #[test]
    fn remote_section_folders_become_sections() {
        let children = vec![
            remote_folder("01 - Basics", vec![remote_file("01 - Hello.mp4")]),
            remote_folder("02 - Advanced", vec![remote_file("01 - Traits.mp4")]),
        ];
        let course = parse_source_tree("Rust", children, "srv:srv-1:/Course").unwrap();

        assert_eq!(course.sections.len(), 2);
        assert_eq!(course.sections[0].title, "Basics");
        assert_eq!(course.sections[1].title, "Advanced");
        assert_eq!(course.total_video_count, 2);
    }

    #[test]
    fn remote_subtitles_match_their_video() {
        let children = vec![
            remote_file("01 - Intro.mp4"),
            remote_file("01 - Intro.srt"),
        ];
        let course = parse_source_tree("Rust", children, "srv:srv-1:/Course").unwrap();
        let lesson = &course.sections[0].lessons[0];

        assert_eq!(lesson.subtitles.len(), 1);
        assert_eq!(lesson.subtitles[0].path, "srv:srv-1:/Course/01 - Intro.srt");
        assert!(!lesson.subtitles[0].is_positional_match);
    }

    #[test]
    fn remote_folder_with_no_videos_is_rejected() {
        let children = vec![remote_file("readme.txt"), remote_file("notes.pdf")];
        assert!(parse_source_tree("Empty", children, "srv:srv-1:/Course").is_err());
    }

    // --- Integration: parse_folder with subtitle subfolder ---

    #[test]
    fn parse_folder_with_subtitle_subfolder() {
        use std::fs;

        let dir = std::env::temp_dir().join("ckourse_test_subs_folder");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Create dummy video files (empty — duration will be 0)
        fs::write(dir.join("01 - Intro.mp4"), b"").unwrap();
        fs::write(dir.join("02 - Basics.mp4"), b"").unwrap();

        // Create subtitle subfolder with matching subs
        let subs_dir = dir.join("Subs");
        fs::create_dir_all(&subs_dir).unwrap();
        fs::write(subs_dir.join("01 - Intro.srt"), b"1\n00:00:00,000 --> 00:00:01,000\nHello").unwrap();
        fs::write(subs_dir.join("02 - Basics.srt"), b"1\n00:00:00,000 --> 00:00:01,000\nWorld").unwrap();

        let result = parse_folder(&dir).unwrap();
        assert_eq!(result.total_video_count, 2);

        // Check that subtitles were matched from the subfolder
        let lesson1 = &result.sections[0].lessons[0];
        let lesson2 = &result.sections[0].lessons[1];
        let has_file_sub = |l: &ParsedLesson| l.subtitles.iter().any(|s| !s.path.contains("#subtitle:"));
        assert!(has_file_sub(lesson1), "Lesson 1 should have subtitle from Subs/ folder");
        assert!(has_file_sub(lesson2), "Lesson 2 should have subtitle from Subs/ folder");

        let _ = fs::remove_dir_all(&dir);
    }

    // --- Integration: unmatched files in a section folder ---

    #[test]
    fn parse_folder_keeps_unmatched_section_files() {
        use std::fs;

        let dir = std::env::temp_dir().join("ckourse_test_unmatched_section_files");
        let _ = fs::remove_dir_all(&dir);
        let section = dir.join("01 - Basics");
        fs::create_dir_all(&section).unwrap();
        fs::write(section.join("01 - Intro.mp4"), b"").unwrap();
        fs::write(section.join("02 - Setup.mp4"), b"").unwrap();
        fs::write(section.join("Workbook.pdf"), b"").unwrap();
        fs::write(section.join("tool.exe"), b"").unwrap();
        // A second section, so the first is not unwrapped as a wrapper folder.
        fs::create_dir_all(dir.join("02 - Next")).unwrap();
        fs::write(dir.join("02 - Next").join("01 - More.mp4"), b"").unwrap();
        fs::write(dir.join("Syllabus.pdf"), b"").unwrap();

        let result = parse_folder(&dir).unwrap();
        let lessons = &result.sections[0].lessons;
        let names: Vec<&str> = lessons[0].resources.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(names, vec!["Workbook"]);
        assert!(matches!(lessons[0].resources[0].resource_type, ResourceType::Pdf));
        assert!(lessons[1].resources.is_empty());
        // Root files stay course-level.
        assert_eq!(result.resources.len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    // --- Integration: sample videos filtered out ---

    #[test]
    fn parse_folder_filters_samples() {
        use std::fs;

        let dir = std::env::temp_dir().join("ckourse_test_sample_filter");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        fs::write(dir.join("01 - Intro.mp4"), b"").unwrap();
        fs::write(dir.join("02 - Basics.mp4"), b"").unwrap();
        fs::write(dir.join("trailer.mp4"), b"").unwrap();
        fs::write(dir.join("preview.mp4"), b"").unwrap();

        let result = parse_folder(&dir).unwrap();
        assert_eq!(result.total_video_count, 2, "Should exclude trailer and preview");

        let titles: Vec<&str> = result.sections[0].lessons.iter().map(|l| l.title.as_str()).collect();
        assert!(!titles.iter().any(|t| t.to_lowercase().contains("trailer")));
        assert!(!titles.iter().any(|t| t.to_lowercase().contains("preview")));

        let _ = fs::remove_dir_all(&dir);
    }

    // --- Integration: subtitle-only subfolder doesn't break pattern detection ---

    #[test]
    fn subs_folder_doesnt_trigger_pattern4() {
        use std::fs;

        let dir = std::env::temp_dir().join("ckourse_test_subs_pattern");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        fs::write(dir.join("01 - Intro.mp4"), b"").unwrap();
        fs::write(dir.join("02 - Basics.mp4"), b"").unwrap();
        fs::write(dir.join("03 - Advanced.mp4"), b"").unwrap();

        // Subs folder — should NOT turn this into Pattern 4 (mixed)
        let subs_dir = dir.join("Subtitles");
        fs::create_dir_all(&subs_dir).unwrap();
        fs::write(subs_dir.join("01 - Intro.srt"), b"sub").unwrap();

        let result = parse_folder(&dir).unwrap();
        // Pattern 1 = single section with course title
        assert_eq!(result.sections.len(), 1, "Should be Pattern 1 (flat), not Pattern 4 (mixed)");
        assert_eq!(result.total_video_count, 3);

        let _ = fs::remove_dir_all(&dir);
    }

    // --- Local / remote parity ---
    //
    // Each fixture is a list of file paths below the course root. It is built
    // both as a temp folder (parsed by `parse_folder`) and as a `SourceEntry`
    // tree (parsed by `parse_source_tree`); both must give the same structure.

    /// A course reduced to what both sources must agree on, with every path
    /// made relative to the course root.
    #[derive(Debug, PartialEq)]
    struct Snapshot {
        title: String,
        /// (section title, order, lessons)
        sections: Vec<(String, usize, Vec<LessonSnap>)>,
        resources: Vec<String>,
        reasons: Vec<String>,
    }

    #[derive(Debug, PartialEq)]
    struct LessonSnap {
        title: String,
        order: usize,
        video: String,
        subtitles: Vec<String>,
        resources: Vec<String>,
    }

    fn snapshot(course: &ParsedCourse, root: &str) -> Snapshot {
        let rel = |p: &str| p.strip_prefix(root).unwrap_or(p).trim_start_matches('/').replace('\\', "/");
        let res = |r: &ParsedResource| format!("{}|{}|{:?}", r.title, rel(&r.path), r.resource_type);
        Snapshot {
            title: course.title.clone(),
            sections: course
                .sections
                .iter()
                .map(|s| {
                    let lessons = s
                        .lessons
                        .iter()
                        .map(|l| LessonSnap {
                            title: l.title.clone(),
                            order: l.order,
                            video: rel(&l.video_path),
                            subtitles: l.subtitles.iter().map(|t| rel(&t.path)).collect(),
                            resources: l.resources.iter().map(res).collect(),
                        })
                        .collect();
                    (s.title.clone(), s.order, lessons)
                })
                .collect(),
            resources: course.resources.iter().map(res).collect(),
            reasons: course.confidence_reasons.clone(),
        }
    }

    fn entry_tree(root_uri: &str, paths: &[&str]) -> Vec<SourceEntry> {
        fn insert(entries: &mut Vec<SourceEntry>, prefix: &str, parts: &[&str]) {
            let uri = format!("{prefix}/{}", parts[0]);
            if parts.len() == 1 {
                entries.push(SourceEntry {
                    uri,
                    name: parts[0].to_string(),
                    mime_type: String::new(),
                    is_folder: false,
                    duration_secs: 0,
                    children: Vec::new(),
                });
                return;
            }
            let idx = match entries.iter().position(|e| e.is_folder && e.name == parts[0]) {
                Some(i) => i,
                None => {
                    entries.push(SourceEntry {
                        uri: uri.clone(),
                        name: parts[0].to_string(),
                        mime_type: String::new(),
                        is_folder: true,
                        duration_secs: 0,
                        children: Vec::new(),
                    });
                    entries.len() - 1
                }
            };
            insert(&mut entries[idx].children, &uri, &parts[1..]);
        }
        let mut root = Vec::new();
        for path in paths {
            let parts: Vec<&str> = path.split('/').collect();
            insert(&mut root, root_uri, &parts);
        }
        root
    }

    /// Parse the fixture both ways, assert they agree, return the remote parse.
    fn parse_both(case: &str, course_name: &str, paths: &[&str]) -> ParsedCourse {
        let files: Vec<(&str, &[u8])> = paths.iter().map(|p| (*p, &b""[..])).collect();
        parse_both_files(case, course_name, &files)
    }

    /// Like `parse_both`, with file contents for the local copy (the remote
    /// listing has names only, as SFTP/WebDAV/S3 give).
    fn parse_both_files(case: &str, course_name: &str, files: &[(&str, &[u8])]) -> ParsedCourse {
        let paths: Vec<&str> = files.iter().map(|(p, _)| *p).collect();
        let paths = &paths[..];
        let base = std::env::temp_dir().join(format!("ckourse_parity_{case}"));
        let _ = fs::remove_dir_all(&base);
        let dir = base.join(course_name);
        for (path, bytes) in files {
            let file = dir.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, bytes).unwrap();
        }
        let local = parse_folder(&dir);
        let _ = fs::remove_dir_all(&base);

        let root_uri = format!("srv:srv-1:/{course_name}");
        let remote = parse_source_tree(course_name, entry_tree(&root_uri, paths), &root_uri);
        let (local, remote) = match (local, remote) {
            (Ok(l), Ok(r)) => (l, r),
            (l, r) => panic!("{case}: local {:?} / remote {:?}", l.err(), r.err()),
        };
        let local_root = dir.to_string_lossy().to_string();
        assert_eq!(snapshot(&local, &local_root), snapshot(&remote, &root_uri), "{case}: local and remote differ");
        remote
    }

    fn section_titles(c: &ParsedCourse) -> Vec<&str> {
        c.sections.iter().map(|s| s.title.as_str()).collect()
    }

    fn lesson_titles(s: &ParsedSection) -> Vec<&str> {
        s.lessons.iter().map(|l| l.title.as_str()).collect()
    }

    fn resource_titles(r: &[ParsedResource]) -> Vec<&str> {
        r.iter().map(|r| r.title.as_str()).collect()
    }

    fn orders(c: &ParsedCourse) -> Vec<usize> {
        c.sections.iter().map(|s| s.order).collect()
    }

    #[test]
    fn parity_flat_course_is_one_section_with_high_confidence() {
        let c = parse_both("flat", "Rust Basics", &["01 - Intro.mp4", "02 - Setup.mp4", "03 - Types.mp4"]);
        assert_eq!(section_titles(&c), vec!["Rust Basics"]);
        assert_eq!(c.total_video_count, 3);
        // Numbered files keep High confidence (the "No numbered files" check
        // reads the original names, not the cleaned titles).
        assert!(c.confidence_reasons.is_empty(), "{:?}", c.confidence_reasons);
        assert!(matches!(c.confidence, Confidence::High));
    }

    #[test]
    fn parity_section_folders() {
        let c = parse_both(
            "sections",
            "Rust",
            &["01 - Basics/01 - Hello.mp4", "01 - Basics/02 - Types.mp4", "02 - Advanced/01 - Traits.mp4", "02 - Advanced/02 - Macros.mp4"],
        );
        assert_eq!(section_titles(&c), vec!["Basics", "Advanced"]);
        assert_eq!(orders(&c), vec![0, 1]);
        assert!(!c.confidence_reasons.iter().any(|r| r.contains("Mixed")));
    }

    #[test]
    fn parity_three_level_nesting() {
        let c = parse_both(
            "three_levels",
            "Course",
            &[
                "Part 1/Section 1/01 a.mp4",
                "Part 1/Section 1/02 b.mp4",
                "Part 1/Section 2/01 c.mp4",
                "Part 1/Section 2/02 d.mp4",
                "Part 2/Section 1/01 e.mp4",
                "Part 2/Section 1/02 f.mp4",
            ],
        );
        assert_eq!(section_titles(&c), vec!["Part 1 — Section 1", "Part 1 — Section 2", "Part 2 — Section 1"]);
        assert_eq!(orders(&c), vec![0, 1, 2]);
        assert_eq!(c.total_video_count, 6);
    }

    #[test]
    fn parity_four_levels_behind_a_wrapper_keeps_every_video() {
        // Used to fail with "No video files found": videos sat 3 levels deep.
        let c = parse_both(
            "four_levels",
            "Course",
            &[
                "Wrapper/Part 1/01 Overview.mp4",
                "Wrapper/Part 1/Section 1/01 a.mp4",
                "Wrapper/Part 1/Section 1/02 b.mp4",
                "Wrapper/Part 2/Section 1/01 c.mp4",
                "Wrapper/Part 2/Section 1/02 d.mp4",
                "Wrapper/Part 2/Section 1/Deep/01 e.mp4",
                "Wrapper/Part 2/Section 1/Deep/02 f.mp4",
            ],
        );
        assert_eq!(
            section_titles(&c),
            vec!["Part 1", "Part 1 — Section 1", "Part 2 — Section 1", "Part 2 — Section 1 — Deep"]
        );
        assert_eq!(orders(&c), vec![0, 1, 2, 3]);
        assert_eq!(c.total_video_count, 7);
        assert_eq!(c.title, "Course");
    }

    #[test]
    fn parity_wrapper_folder_is_unwrapped() {
        let c = parse_both(
            "wrapper",
            "React Course",
            &[
                "React Course/01 Intro/01 Welcome.mp4",
                "React Course/01 Intro/02 Setup.mp4",
                "React Course/02 Hooks/01 State.mp4",
                "React Course/02 Hooks/02 Effects.mp4",
                "Syllabus.pdf",
            ],
        );
        assert_eq!(section_titles(&c), vec!["Intro", "Hooks"]);
        assert_eq!(c.title, "React Course");
        // What sits beside the wrapper stays with the course.
        assert_eq!(resource_titles(&c.resources), vec!["Syllabus"]);
    }

    #[test]
    fn parity_per_lesson_folders_collapse_into_one_section() {
        let c = parse_both(
            "per_lesson",
            "React",
            &[
                "01 Basics/01 Setup/video.mp4",
                "01 Basics/01 Setup/slides.pdf",
                "01 Basics/01 Setup/video.en.srt",
                "01 Basics/02 Props/video.mp4",
                "02 Advanced/01 Hooks/video.mp4",
                "02 Advanced/02 Context/video.mp4",
                "02 Advanced/03 Refs/video.mp4",
            ],
        );
        assert_eq!(section_titles(&c), vec!["Basics", "Advanced"]);
        assert_eq!(lesson_titles(&c.sections[0]), vec!["Setup", "Props"]);
        assert_eq!(lesson_titles(&c.sections[1]), vec!["Hooks", "Context", "Refs"]);
        let setup = &c.sections[0].lessons[0];
        assert_eq!(setup.resources.len(), 1);
        assert!(setup.resources[0].path.ends_with("01 Setup/slides.pdf"));
        assert_eq!(setup.subtitles.len(), 1);
        assert!(c.sections[0].lessons[1].resources.is_empty());
    }

    #[test]
    fn two_real_sections_with_one_video_each_are_not_collapsed() {
        let c = parse_both(
            "not_per_lesson",
            "Course",
            &["01 Basics/01 Hello world.mp4", "02 Advanced/01 Generics deep dive.mp4"],
        );
        assert_eq!(section_titles(&c), vec!["Basics", "Advanced"]);
    }

    #[test]
    fn parity_resource_folders_keep_a_flat_course_flat() {
        let c = parse_both(
            "flat_resources",
            "Course",
            &[
                "01 Intro.mp4",
                "02 Basics.mp4",
                "03 Next.mp4",
                "Resources/Cheatsheet.pdf",
                "Exercise Files/app.js",
                "Exercise Files/node_modules/left-pad/index.js",
                "Exercise Files/notes.txt",
            ],
        );
        assert_eq!(section_titles(&c), vec!["Course"]);
        assert!(!c.confidence_reasons.iter().any(|r| r.contains("Mixed")), "{:?}", c.confidence_reasons);
        let types: Vec<String> = c.resources.iter().map(|r| format!("{}:{:?}", r.path.rsplit('/').next().unwrap(), r.resource_type)).collect();
        assert_eq!(types, vec!["app.js:Code", "notes.txt:Text", "Cheatsheet.pdf:Pdf"]);
    }

    #[test]
    fn resource_folder_inside_a_section_goes_to_its_first_lesson() {
        let c = parse_both(
            "section_resources",
            "Course",
            &["01 Basics/01 a.mp4", "01 Basics/02 b.mp4", "01 Basics/Code/main.rs", "02 More/01 c.mp4"],
        );
        assert_eq!(section_titles(&c), vec!["Basics", "More"]);
        let first = &c.sections[0].lessons[0];
        assert!(matches!(first.resources[0].resource_type, ResourceType::Code));
        assert!(c.resources.is_empty());
    }

    #[test]
    fn parity_root_videos_with_sections_get_an_introduction() {
        let c = parse_both(
            "mixed",
            "Course",
            &["00 Welcome.mp4", "01 Basics/01 a.mp4", "01 Basics/02 b.mp4", "02 More/01 c.mp4", "02 More/02 d.mp4"],
        );
        assert_eq!(section_titles(&c), vec!["Introduction", "Basics", "More"]);
        assert_eq!(orders(&c), vec![0, 1, 2]);
        assert!(c.confidence_reasons.iter().any(|r| r.contains("Mixed")));
    }

    #[test]
    fn parity_junk_only_folders_count_as_nothing() {
        let mut paths = vec!["01 Intro.mp4", "02 Next.mp4", "03 End.mp4", "Empty/.DS_Store", ".hidden/01 x.mp4"];
        // Synology/macOS junk folders: recognised once classify's
        // `is_ignored_entry` knows them.
        if is_ignored_entry("__MACOSX", true) && is_ignored_entry("@eaDir", true) {
            paths.extend(["__MACOSX/01 Intro.mp4", "@eaDir/01 Intro.mp4/SYNOFILE_THUMB_M.jpg"]);
        }
        let c = parse_both("junk", "Course", &paths);
        assert_eq!(section_titles(&c), vec!["Course"]);
        assert_eq!(c.total_video_count, 3);
        assert!(c.resources.is_empty());
        assert!(c.confidence_reasons.is_empty(), "{:?}", c.confidence_reasons);
    }

    #[test]
    fn parity_audio_only_course() {
        if !is_audio("mp3") {
            eprintln!("skipped: classify's AUDIO_EXTENSIONS does not list mp3 yet");
            return;
        }
        let c = parse_both("audio", "Podcast", &["01 Episode.mp3", "02 Episode.mp3", "03 Episode.mp3"]);
        assert_eq!(c.total_video_count, 3);
        assert!(c.confidence_reasons.iter().any(|r| r == "Audio-only course"));
    }

    #[test]
    fn remote_audio_only_course_by_mime_type() {
        let mut children = entry_tree("gdrive:", &["Episode A", "Episode B", "Episode C"]);
        for c in &mut children {
            c.mime_type = "audio/mpeg".to_string();
        }
        let c = parse_source_tree("Podcast", children, "gdrive:root").unwrap();
        assert_eq!(c.total_video_count, 3);
        assert!(c.confidence_reasons.iter().any(|r| r == "Audio-only course"));
    }

    #[test]
    fn audio_is_ignored_when_videos_exist() {
        let mut children = entry_tree("gdrive:", &["01 Intro.mp4", "02 Next.mp4", "Bonus"]);
        children[2].mime_type = "audio/mpeg".to_string();
        let c = parse_source_tree("Course", children, "gdrive:root").unwrap();
        assert_eq!(c.total_video_count, 2);
    }

    #[test]
    fn parity_root_pdf_matched_to_a_lesson_is_not_a_course_resource() {
        let c = parse_both("root_pdf", "Course", &["001 Intro.mp4", "001 Intro.pdf", "002 Next.mp4", "Syllabus.pdf"]);
        assert_eq!(resource_titles(&c.sections[0].lessons[0].resources), vec!["Intro"]);
        assert_eq!(resource_titles(&c.resources), vec!["Syllabus"]);
    }

    #[test]
    fn parity_nested_language_subtitle_folder() {
        let c = parse_both(
            "subs_lang",
            "Course",
            &["01 Intro.mp4", "02 Next.mp4", "Subtitles/English/01 Intro.srt", "Subtitles/English/02 Next.srt"],
        );
        assert_eq!(section_titles(&c), vec!["Course"]);
        for lesson in &c.sections[0].lessons {
            assert_eq!(lesson.subtitles.len(), 1, "{}", lesson.title);
            assert!(lesson.subtitles[0].path.contains("Subtitles/English/"));
        }
    }

    #[test]
    fn parity_root_subtitle_folder_mirrors_sections() {
        let c = parse_both(
            "subs_mirror",
            "Course",
            &[
                "01 Basics/01 a.mp4",
                "01 Basics/02 b.mp4",
                "02 More/01 c.mp4",
                "02 More/02 d.mp4",
                "Subtitles/01 Basics/01 a.srt",
                "Subtitles/02 More/02 d.srt",
            ],
        );
        assert_eq!(section_titles(&c), vec!["Basics", "More"]);
        assert!(c.sections[0].lessons[0].subtitles[0].path.ends_with("Subtitles/01 Basics/01 a.srt"));
        assert!(c.sections[1].lessons[1].subtitles[0].path.ends_with("Subtitles/02 More/02 d.srt"));
    }

    #[test]
    fn remote_hidden_and_empty_folders_are_skipped() {
        let mut children = entry_tree("srv:s:/C", &["01 a.mp4", "02 b.mp4", "03 c.mp4", ".git/HEAD"]);
        children.push(remote_folder("Empty", Vec::new()));
        let c = parse_source_tree("C", children, "srv:s:/C").unwrap();
        assert!(c.resources.is_empty());
        assert_eq!(section_titles(&c), vec!["C"]);
    }

    // --- ".ts": MPEG-TS video or TypeScript ---

    /// Two MPEG-TS packets: sync byte 0x47 at offsets 0 and 188.
    fn mpeg_ts_bytes() -> Vec<u8> {
        let mut b = vec![0u8; 376];
        b[0] = 0x47;
        b[188] = 0x47;
        b
    }

    #[test]
    fn parity_typescript_files_are_code_not_lessons() {
        let ts = b"export const x: number = 1;\n";
        let c = parse_both_files(
            "typescript",
            "TS Course",
            &[
                ("01 Basics/01 Intro.mp4", b""),
                ("01 Basics/02 Types.mp4", b""),
                ("01 Basics/code/index.ts", ts),
                ("01 Basics/code/types.ts", ts),
                ("02 Generics/01 Generics.mp4", b""),
                ("02 Generics/02 Constraints.mp4", b""),
                ("02 Generics/starter.ts", ts),
            ],
        );
        assert_eq!(section_titles(&c), vec!["Basics", "Generics"]);
        assert_eq!(c.total_video_count, 4);
        let code = |s: usize| -> Vec<String> {
            c.sections[s].lessons[0]
                .resources
                .iter()
                .filter(|r| matches!(r.resource_type, ResourceType::Code))
                .map(|r| r.path.rsplit('/').next().unwrap().to_string())
                .collect()
        };
        assert_eq!(code(0), vec!["index.ts", "types.ts"]);
        assert_eq!(code(1), vec!["starter.ts"]);
    }

    #[test]
    fn parity_mpeg_ts_recordings_stay_lessons() {
        let ts = mpeg_ts_bytes();
        let c = parse_both_files(
            "mpeg_ts",
            "Stream Rip",
            &[("01 Intro.ts", &ts[..]), ("02 Setup.ts", &ts[..]), ("03 Deploy.ts", &ts[..])],
        );
        assert_eq!(c.total_video_count, 3);
        assert_eq!(lesson_titles(&c.sections[0]).len(), 3);
    }

    #[test]
    fn local_ts_text_file_with_a_lesson_name_is_not_a_lesson() {
        // The bytes decide locally, whatever the name says.
        let base = std::env::temp_dir().join("ckourse_ts_sniff");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join("01 Intro.mp4"), b"").unwrap();
        fs::write(base.join("02 Intro.ts"), b"const a = 1;").unwrap();
        let c = parse_folder(&base).unwrap();
        let _ = fs::remove_dir_all(&base);
        assert_eq!(c.total_video_count, 1);
        // A numbered resource with no video of its own goes to the closest
        // preceding lesson.
        let lesson = &c.sections[0].lessons[0];
        assert!(lesson.resources.iter().any(|r| matches!(r.resource_type, ResourceType::Code)));
    }

    #[test]
    fn remote_ts_follows_mime_type_then_name_and_neighbours() {
        let mut drive = entry_tree("gdrive:", &["lesson.ts", "02 Intro.ts"]);
        drive[0].mime_type = "video/mp2t".to_string();
        // A duration proves a recording, even under a code-ish name.
        drive[0].duration_secs = 1200;
        drive[1].mime_type = "text/vnd.trolltech.linguist".to_string();
        let c = parse_source_tree("C", drive, "gdrive:root").unwrap();
        assert_eq!(c.total_video_count, 1, "Drive MIME decides");

        let beside_code = entry_tree("srv:s:/C", &["01 Intro.mp4", "02 Intro.ts", "package.json"]);
        let c = parse_source_tree("C", beside_code, "srv:s:/C").unwrap();
        assert_eq!(c.total_video_count, 1, "a .ts beside package.json is TypeScript");

        let code_names = entry_tree("srv:s:/C", &["01 Intro.mp4", "app.spec.ts", "types.d.ts", "utils.ts"]);
        let c = parse_source_tree("C", code_names, "srv:s:/C").unwrap();
        assert_eq!(c.total_video_count, 1);
        assert_eq!(c.resources.len(), 3);
        assert!(c.resources.iter().all(|r| matches!(r.resource_type, ResourceType::Code)));
    }

    #[test]
    fn code_folder_with_videos_is_not_a_section() {
        let c = parse_both(
            "code_folder_videos",
            "Course",
            &["01 Basics/01 a.mp4", "01 Basics/02 b.mp4", "01 Basics/Source Code/demo.mp4", "02 More/01 c.mp4", "02 More/02 d.mp4"],
        );
        assert_eq!(section_titles(&c), vec!["Basics", "More"]);
        assert_eq!(c.total_video_count, 4);
    }

    // --- Root videos beside an intro section ---

    #[test]
    fn parity_root_videos_join_an_existing_intro_section() {
        let c = parse_both(
            "intro_merge",
            "Mixed intro",
            &[
                "Welcome.mp4",
                "Introduction/01 Hi.mp4",
                "Introduction/02 Plan.mp4",
                "Introduction/Tools/01 Editor.mp4",
                "Introduction/Tools/02 Terminal.mp4",
                "01 Setup/01 Install.mp4",
                "01 Setup/02 Run.mp4",
            ],
        );
        assert_eq!(section_titles(&c), vec!["Introduction", "Introduction — Tools", "Setup"]);
        assert_eq!(orders(&c), vec![0, 1, 2]);
        let intro = &c.sections[0];
        assert!(intro.lessons[0].video_path.ends_with("/Welcome.mp4"));
        assert_eq!(intro.lessons.iter().map(|l| l.order).collect::<Vec<_>>(), vec![0, 1, 2]);
        assert!(!c.confidence_reasons.iter().any(|r| r.contains("Mixed")));
    }

    #[test]
    fn section_titles_are_never_repeated() {
        let c = parse_both(
            "dup_titles",
            "Course",
            &["01 Basics/01 a.mp4", "01 Basics/02 b.mp4", "Basics/01 c.mp4", "Basics/02 d.mp4"],
        );
        let titles = section_titles(&c);
        assert_eq!(titles.len(), 2);
        assert_ne!(titles[0], titles[1]);
    }

    #[test]
    fn drive_typescript_reported_as_mp2t_is_code() {
        // Drive types every ".ts" as video/mp2t; without a duration, code
        // names stay code.
        let mut drive = entry_tree("gdrive:", &["01 Intro.mp4", "index.ts", "types.ts", "02 Recording.ts"]);
        for e in drive.iter_mut().skip(1) {
            e.mime_type = "video/mp2t".to_string();
        }
        let c = parse_source_tree("C", drive, "gdrive:root").unwrap();
        // "02 Recording.ts" sits beside TypeScript and has no duration: code
        // too. Being numbered, it goes to the preceding lesson; the others
        // stay course-level.
        assert_eq!(c.total_video_count, 1);
        assert_eq!(c.resources.len(), 2);
        assert!(c.resources.iter().all(|r| matches!(r.resource_type, ResourceType::Code)));
        let lesson = &c.sections[0].lessons[0];
        assert!(lesson.resources.iter().any(|r| matches!(r.resource_type, ResourceType::Code)));

        // A lesson-like name with no code beside it is a recording.
        let mut drive = entry_tree("gdrive:", &["01 Intro.mp4", "02 Recording.ts"]);
        drive[1].mime_type = "video/mp2t".to_string();
        let c = parse_source_tree("C", drive, "gdrive:root").unwrap();
        assert_eq!(c.total_video_count, 2);
    }

    #[test]
    fn drive_mp2t_with_code_siblings_needs_a_duration() {
        let mut drive = entry_tree("gdrive:", &["01 Intro.mp4", "02 Intro.ts", "03 Talk.ts", "package.json"]);
        drive[1].mime_type = "video/mp2t".to_string();
        drive[2].mime_type = "video/mp2t".to_string();
        drive[2].duration_secs = 600;
        let c = parse_source_tree("C", drive, "gdrive:root").unwrap();
        assert_eq!(c.total_video_count, 2);
        assert!(c.sections[0].lessons.iter().any(|l| l.video_path.ends_with("03 Talk.ts")));
    }

    #[test]
    fn local_sniffed_mpeg_ts_is_final_whatever_its_name() {
        let base = std::env::temp_dir().join("ckourse_ts_sniff_final");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join("index.ts"), mpeg_ts_bytes()).unwrap();
        fs::write(base.join("package.json"), b"{}").unwrap();
        let c = parse_folder(&base).unwrap();
        let _ = fs::remove_dir_all(&base);
        assert_eq!(c.total_video_count, 1);
    }

    #[test]
    fn parity_parent_subtitles_reach_per_lesson_folders() {
        let c = parse_both(
            "per_lesson_parent_subs",
            "Course",
            &[
                "01 First/video.mp4",
                "02 Second/video.mp4",
                "03 Third/video.mp4",
                "Subtitles/English/01 First.srt",
                "Subtitles/English/02 Second.srt",
                "Subtitles/English/03 Third.srt",
            ],
        );
        assert_eq!(section_titles(&c), vec!["Course"]);
        for (lesson, name) in c.sections[0].lessons.iter().zip(["01 First", "02 Second", "03 Third"]) {
            assert_eq!(lesson.subtitles.len(), 1, "{}", lesson.title);
            assert!(lesson.subtitles[0].path.ends_with(&format!("Subtitles/English/{name}.srt")));
            assert!(!lesson.subtitles[0].is_positional_match);
        }
    }

    #[test]
    fn parity_mirrored_subtitle_folders_reach_per_lesson_folders() {
        let c = parse_both(
            "per_lesson_mirrored_subs",
            "Course",
            &["01 First/video.mp4", "02 Second/video.mp4", "Subtitles/01 First/video.srt", "Subtitles/02 Second/video.srt"],
        );
        for (lesson, name) in c.sections[0].lessons.iter().zip(["01 First", "02 Second"]) {
            assert_eq!(lesson.subtitles.len(), 1, "{}", lesson.title);
            assert!(lesson.subtitles[0].path.ends_with(&format!("Subtitles/{name}/video.srt")));
        }
    }
}

