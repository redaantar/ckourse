//! Structure detection: one algorithm turning a `SourceEntry` tree (read from
//! a local folder or listed from Drive/SFTP/WebDAV/S3) into sections, lessons,
//! subtitles and resources. Local-only extras (durations, embedded subtitles,
//! description, thumbnail) are post-passes in `mod.rs`.

use std::collections::HashMap;

use super::classify::{
    assign_resources, ext_of, is_audio, is_description_file, is_lesson_video, is_subtitle, is_thumbnail_file,
    resource_type_of,
};
use super::folders::{is_code_folder, is_junk_resource_folder, is_subtitle_folder};
use super::naming::{
    clean_course_title, clean_lesson_titles, clean_resource_title, clean_section_title, folder_name_cmp,
    has_sequence_numbers, lesson_name_cmp,
};
use super::subtitles::{match_subtitles, SubtitleFile};
use super::{Confidence, ParsedCourse, ParsedLesson, ParsedResource, ParsedSection, ParsedSubtitle, ResourceType, SourceEntry};

/// Most files listed from one resource folder ("Exercise Files/", "Resources/").
const MAX_RESOURCE_FILES: usize = 200;

/// Video stems that say nothing about the lesson, as in Domestika or Frontend
/// Masters downloads where every lesson folder holds a "video.mp4".
const GENERIC_STEMS: &[&str] = &[
    "", "video", "lesson", "lecture", "index", "main", "master", "movie", "clip", "output", "default",
    "2160p", "1440p", "1080p", "720p", "480p", "360p", "240p", "hd", "sd", "full", "playlist",
];

/// What a course's lessons are: videos, or audio files for an audio-only course.
#[derive(Clone, Copy, PartialEq)]
enum LessonKind {
    Video,
    Audio,
}

/// Whether `name` has a video extension, sample or not. Classify's contract
/// only answers "is this a lesson video", which excludes trailers, so ask it
/// about a neutral stem with the same extension.
fn has_video_ext(name: &str) -> bool {
    let ext = ext_of(name);
    !ext.is_empty() && is_lesson_video(&format!("lesson.{ext}"))
}

/// MIME type `walk.rs` gives a local ".ts" file whose bytes are MPEG-TS: a
/// verdict from the bytes, so unlike Drive's plain `video/mp2t` it is final.
pub(crate) const SNIFFED_MPEG_TS_MIME: &str = "video/mp2t+sniffed";
/// What Drive reports for any ".ts", recording or TypeScript.
const MPEG_TS_MIME: &str = "video/mp2t";
/// MIME type `walk.rs` gives a local ".ts" file that is TypeScript source.
pub(crate) const TYPESCRIPT_MIME: &str = "text/typescript";

/// Siblings that mark a folder as a code project: a ".ts" beside them is
/// TypeScript, not an MPEG-TS recording.
fn is_code_sibling(e: &SourceEntry) -> bool {
    let lower = e.name.to_lowercase();
    matches!(ext_of(&lower).as_str(), "js" | "jsx" | "tsx" | "mjs" | "cjs" | "json")
        || (ext_of(&lower) == "ts" && is_code_ts_name(&e.name))
}

/// A ".ts" name that reads as TypeScript: "types.d.ts", "app.spec.ts",
/// "index.ts", or an identifier such as "types.ts" / "userService.ts" — not a
/// lesson title like "01 Intro.ts".
fn is_code_ts_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    if [".d.ts", ".spec.ts", ".test.ts"].iter().any(|s| lower.ends_with(s)) {
        return true;
    }
    let stem = &name[..name.len() - 3];
    let identifier = stem.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && stem.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    stem == "index" || identifier
}

/// Whether a ".ts" file is an MPEG-TS video. Local files were sniffed by
/// `walk.rs` and carry the verdict as their MIME type; Drive reports one; a
/// bare SFTP/WebDAV/S3 listing is judged by its name and its neighbours.
///
/// Drive types every ".ts" as `video/mp2t`, TypeScript included, so that MIME
/// type alone settles nothing: a real recording also has a duration (Drive's
/// videoMediaMetadata), else the name and neighbours decide as for a bare
/// listing. Local entries never reach that case: their sniffed MIME is final.
fn is_mpeg_ts(e: &SourceEntry, siblings: &[SourceEntry]) -> bool {
    let looks_like_lesson =
        || !is_code_ts_name(&e.name) && !siblings.iter().any(|s| !s.is_folder && !std::ptr::eq(s, e) && is_code_sibling(s));
    match e.mime_type.as_str() {
        "" => looks_like_lesson(),
        MPEG_TS_MIME => e.duration_secs > 0 || looks_like_lesson(),
        mime => mime.starts_with("video/"),
    }
}

/// `siblings` is the folder listing `e` belongs to.
fn is_lesson(e: &SourceEntry, siblings: &[SourceEntry], kind: LessonKind) -> bool {
    if e.is_folder {
        return false;
    }
    match kind {
        LessonKind::Video => {
            // ".ts" is both MPEG-TS and TypeScript; decide before the
            // extension table, whether or not it lists "ts".
            if ext_of(&e.name) == "ts" {
                return is_mpeg_ts(e, siblings) && is_lesson_video(&format!("{}.mp4", &e.name[..e.name.len() - 3]));
            }
            if has_video_ext(&e.name) {
                return is_lesson_video(&e.name);
            }
            // Drive video files often have no extension ("Lecture 3"), so trust
            // the MIME type or a reported duration; still drop "Trailer".
            (e.mime_type.starts_with("video/") || e.duration_secs > 0) && is_lesson_video(&format!("{}.mp4", e.name))
        }
        LessonKind::Audio => is_audio(&ext_of(&e.name)) || e.mime_type.starts_with("audio/"),
    }
}

/// Whether lessons sit anywhere below. Code folders ("code/", "Starter
/// Files/") never hold lessons: their files are resources.
fn has_lessons(entries: &[SourceEntry], kind: LessonKind) -> bool {
    entries.iter().any(|e| {
        if e.is_folder {
            !is_code_folder(&e.name) && has_lessons(&e.children, kind)
        } else {
            is_lesson(e, entries, kind)
        }
    })
}

fn is_subtitle_file(e: &SourceEntry) -> bool {
    !e.is_folder && is_subtitle(&ext_of(&e.name))
}

/// One folder's children, split by the role they play in the structure.
struct View<'a> {
    /// Lesson files directly in the folder.
    lessons: Vec<&'a SourceEntry>,
    /// Subtitle files directly in the folder.
    subs: Vec<&'a SourceEntry>,
    /// Other files directly in the folder: resource candidates.
    files: Vec<&'a SourceEntry>,
    /// Folders with lessons somewhere below, in section order.
    content: Vec<&'a SourceEntry>,
    /// Subtitle-only folders ("Subs/", "Subtitles/English/").
    sub_folders: Vec<&'a SourceEntry>,
    /// Folders with no lessons below ("Resources/", "Exercise Files/").
    res_folders: Vec<&'a SourceEntry>,
}

impl<'a> View<'a> {
    fn of(children: &'a [SourceEntry], kind: LessonKind) -> Self {
        let mut v = View {
            lessons: Vec::new(),
            subs: Vec::new(),
            files: Vec::new(),
            content: Vec::new(),
            sub_folders: Vec::new(),
            res_folders: Vec::new(),
        };
        for e in children {
            if e.is_folder {
                if !is_code_folder(&e.name) && has_lessons(&e.children, kind) {
                    v.content.push(e);
                } else if is_subtitle_folder(&e.name) {
                    v.sub_folders.push(e);
                } else {
                    v.res_folders.push(e);
                }
            } else if is_lesson(e, children, kind) {
                v.lessons.push(e);
            } else if is_subtitle_file(e) {
                v.subs.push(e);
            } else {
                v.files.push(e);
            }
        }
        v.content.sort_by(|a, b| folder_name_cmp(&a.name, &b.name));
        v.files.sort_by_key(|e| e.name.to_lowercase());
        v.res_folders.sort_by(|a, b| folder_name_cmp(&a.name, &b.name));
        v
    }

    /// Loose files that are resources here. At the course root the
    /// description and thumbnail files are course metadata, not resources.
    fn resource_files(&self, is_root: bool) -> Vec<&'a SourceEntry> {
        self.files
            .iter()
            .copied()
            // Sample videos ("trailer.mp4") are neither lessons nor resources;
            // a ".ts" that is not a lesson is TypeScript.
            .filter(|f| !has_video_ext(&f.name) || ext_of(&f.name) == "ts")
            .filter(|f| !is_root || !(is_description_file(&f.name) || is_thumbnail_file(&f.name)))
            .collect()
    }
}

/// A subtitle file offered to one folder's lessons, with the language folder
/// it came from ("English" in "Subtitles/English/01.srt").
#[derive(Clone, Copy)]
struct SubInput<'a> {
    entry: &'a SourceEntry,
    hint: Option<&'a str>,
}

/// Subtitles for a folder's own lessons, plus those its subtitle folder routes
/// to child sections: "Subtitles/01 Basics/01.srt" mirrors the "01 Basics"
/// section, while "Subtitles/English/01.srt" is a language folder.
fn gather_subs<'a>(v: &View<'a>, inherited: Vec<SubInput<'a>>) -> (Vec<SubInput<'a>>, HashMap<String, Vec<SubInput<'a>>>) {
    let mut own = inherited;
    own.extend(v.subs.iter().map(|&entry| SubInput { entry, hint: None }));
    let mut routed: HashMap<String, Vec<SubInput<'a>>> = HashMap::new();
    let section_names: Vec<String> = v.content.iter().map(|c| c.name.to_lowercase()).collect();

    for folder in &v.sub_folders {
        for e in &folder.children {
            if is_subtitle_file(e) {
                own.push(SubInput { entry: e, hint: None });
            } else if e.is_folder {
                let key = e.name.to_lowercase();
                let files = e.children.iter().filter(|f| is_subtitle_file(f));
                if section_names.contains(&key) {
                    routed.entry(key).or_default().extend(files.map(|entry| SubInput { entry, hint: None }));
                } else {
                    own.extend(files.map(|entry| SubInput { entry, hint: Some(e.name.as_str()) }));
                }
            }
        }
    }
    (own, routed)
}

fn make_resource(e: &SourceEntry, code: bool) -> Option<ParsedResource> {
    let resource_type = match resource_type_of(&e.name)? {
        ResourceType::Other if code || ext_of(&e.name) == "ts" => ResourceType::Code,
        // Classify may call ".ts" video (MPEG-TS); here it is source code.
        _ if ext_of(&e.name) == "ts" => ResourceType::Code,
        rt => rt,
    };
    Some(ParsedResource { title: clean_resource_title(&e.name), path: e.uri.clone(), resource_type })
}

/// Every shown file inside a folder with no lessons, recursively, skipping
/// build/dependency folders. Code-ish folders ("Exercise Files/") mark
/// unrecognised files as code.
fn folder_resources(folder: &SourceEntry) -> Vec<ParsedResource> {
    fn collect(folder: &SourceEntry, code: bool, out: &mut Vec<ParsedResource>) {
        let code = code || is_code_folder(&folder.name);
        let mut children: Vec<&SourceEntry> = folder.children.iter().collect();
        children.sort_by(|a, b| (a.is_folder, a.name.to_lowercase()).cmp(&(b.is_folder, b.name.to_lowercase())));
        for e in children {
            if out.len() >= MAX_RESOURCE_FILES {
                return;
            }
            if e.is_folder {
                if !is_junk_resource_folder(&e.name) {
                    collect(e, code, out);
                }
            } else if let Some(r) = make_resource(e, code) {
                out.push(r);
            }
        }
    }
    let mut out = Vec::new();
    collect(folder, false, &mut out);
    out
}

fn stem_of(name: &str) -> String {
    let ext = ext_of(name);
    let stem = if ext.is_empty() { name } else { &name[..name.len() - ext.len() - 1] };
    stem.to_lowercase()
}

/// "video", "01_lesson", "1080p" — a stem that names no lesson.
fn is_generic_stem(stem: &str) -> bool {
    let trimmed = stem.trim_matches(|c: char| c.is_ascii_digit() || matches!(c, ' ' | '-' | '_' | '.'));
    GENERIC_STEMS.contains(&trimmed) || GENERIC_STEMS.contains(&stem)
}

/// One lesson of a per-lesson-folder section ("01 Basics/02 Props/video.mp4").
struct LessonFolder<'a> {
    folder: &'a SourceEntry,
    view: View<'a>,
}

/// The lesson folders of a folder laid out one lesson per subfolder, as in
/// Domestika or Frontend Masters downloads, or None when it is not. Requires
/// no direct lessons and ≥2 subfolders each holding exactly one lesson and no
/// deeper lessons; and, against two real sections that happen to hold one
/// video each, ≥3 of them or video names that say nothing ("video.mp4").
fn lesson_folders<'a>(v: &View<'a>, kind: LessonKind) -> Option<Vec<LessonFolder<'a>>> {
    if !v.lessons.is_empty() || v.content.len() < 2 {
        return None;
    }
    let units: Vec<LessonFolder> = v
        .content
        .iter()
        .map(|&folder| LessonFolder { folder, view: View::of(&folder.children, kind) })
        .collect();
    if units.iter().any(|u| u.view.lessons.len() != 1 || !u.view.content.is_empty()) {
        return None;
    }
    let stems: Vec<String> = units.iter().map(|u| stem_of(&u.view.lessons[0].name)).collect();
    let identical = stems.iter().all(|s| *s == stems[0]);
    let generic = stems.iter().all(|s| is_generic_stem(s));
    (units.len() >= 3 || identical || generic).then_some(units)
}

/// Builds the course: sections in depth-first folder order, resources, and the
/// confidence verdict.
struct Builder {
    kind: LessonKind,
    sections: Vec<ParsedSection>,
    course_resources: Vec<ParsedResource>,
    /// Names that fixed lesson order, for the "No numbered files" check.
    order_names: Vec<String>,
    positional: bool,
    /// Per section: whether it is a direct child folder of the course root.
    top_level: Vec<bool>,
}

/// Section titles that already mean "the start of the course".
const INTRO_TITLES: &[&str] = &["introduction", "intro", "welcome", "getting started", "start here", "overview"];

fn is_intro_title(title: &str) -> bool {
    INTRO_TITLES.contains(&title.trim().to_lowercase().as_str())
}

/// Two folders can clean to one title ("01 Basics" and "Basics"); number the
/// repeats so every section stays distinguishable: "Basics", "Basics (2)".
fn dedupe_titles(sections: &mut [ParsedSection]) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for section in sections.iter_mut() {
        let count = seen.entry(section.title.to_lowercase()).or_insert(0);
        *count += 1;
        if *count > 1 {
            section.title = format!("{} ({})", section.title, count);
        }
    }
}

impl Builder {
    /// Lessons from one folder's lesson files, sorted, titled, and with their
    /// subtitles matched.
    /// Also returns the lesson file names in lesson order.
    fn build_lessons(&mut self, files: &[&SourceEntry], subs: &[SubInput]) -> (Vec<ParsedLesson>, Vec<String>) {
        let mut files = files.to_vec();
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        let numbered = has_sequence_numbers(&names);
        files.sort_by(|a, b| lesson_name_cmp(&a.name, &b.name, numbered));
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        self.order_names.extend(names.iter().map(|n| n.to_string()));

        let titles = clean_lesson_titles(&names);
        let subtitles = self.match_subs(&names, subs);
        let lessons = files
            .iter()
            .zip(titles)
            .zip(subtitles)
            .enumerate()
            .map(|(order, ((f, title), subtitles))| ParsedLesson {
                title,
                order,
                video_path: f.uri.clone(),
                duration_secs: f.duration_secs,
                subtitles,
                resources: Vec::new(),
            })
            .collect();
        (lessons, names.iter().map(|n| n.to_string()).collect())
    }

    fn match_subs(&mut self, lesson_names: &[&str], subs: &[SubInput]) -> Vec<Vec<ParsedSubtitle>> {
        let files: Vec<SubtitleFile> = subs.iter().map(|s| SubtitleFile { name: &s.entry.name, folder_hint: s.hint }).collect();
        match_subtitles(lesson_names, &files)
            .into_iter()
            .map(|matches| {
                matches
                    .into_iter()
                    .map(|m| {
                        self.positional |= m.positional;
                        ParsedSubtitle {
                            path: subs[m.sub_index].entry.uri.clone(),
                            language: m.language,
                            is_positional_match: m.positional,
                        }
                    })
                    .collect()
            })
            .collect()
    }

    /// Attach a folder's loose files to its lessons. Files matching no lesson
    /// become course resources at the root and are dropped in a section, as
    /// `assign_resources` decides.
    /// `lesson_names` are the lesson file names in lesson order.
    fn attach_files(&mut self, lessons: &mut [ParsedLesson], lesson_names: &[String], files: &[&SourceEntry], is_root: bool) {
        let lesson_names: Vec<&str> = lesson_names.iter().map(String::as_str).collect();
        let file_names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        for (file, targets) in files.iter().zip(assign_resources(&lesson_names, &file_names, !is_root)) {
            let Some(resource) = make_resource(file, false) else { continue };
            if targets.is_empty() {
                if is_root {
                    self.course_resources.push(resource);
                } else if matches!(resource.resource_type, ResourceType::Code) {
                    // "02 Generics/starter.ts" beside the videos: the
                    // section's code, kept on its first lesson.
                    if let Some(lesson) = lessons.first_mut() {
                        lesson.resources.push(resource);
                    }
                }
                continue;
            }
            for i in targets {
                if let Some(lesson) = lessons.get_mut(i) {
                    lesson.resources.push(resource.clone());
                }
            }
        }
    }

    /// Lessons of a per-lesson-folder section: each subfolder's video, titled
    /// by its folder when the video name is generic, with that folder's
    /// subtitles and files.
    ///
    /// `parent_subs` are the subtitles of the folder holding the lesson
    /// folders ("Subtitles/English/01 First.srt" beside "01 First/video.mp4"):
    /// matched against the lesson folder names, since the video names are
    /// generic. `routed` holds those its subtitle folder mirrors per lesson
    /// folder ("Subtitles/01 First/video.srt").
    fn build_lesson_folders(
        &mut self,
        units: &[LessonFolder],
        parent_subs: &[SubInput],
        routed: &mut HashMap<String, Vec<SubInput>>,
    ) -> Vec<ParsedLesson> {
        let videos: Vec<&str> = units.iter().map(|u| u.view.lessons[0].name.as_str()).collect();
        // "01 First" + the video's extension, so subtitle matching sees a
        // lesson file name: "01 First.mp4" ↔ "01 First.srt".
        let folder_lessons: Vec<String> = units
            .iter()
            .map(|u| format!("{}.{}", u.folder.name, ext_of(&u.view.lessons[0].name)))
            .collect();
        let folder_lessons: Vec<&str> = folder_lessons.iter().map(String::as_str).collect();
        let mut parent_matches =
            if parent_subs.is_empty() { vec![Vec::new(); units.len()] } else { self.match_subs(&folder_lessons, parent_subs) };
        let stems: Vec<String> = videos.iter().map(|v| stem_of(v)).collect();
        let identical = stems.iter().all(|s| *s == stems[0]);
        let video_titles = clean_lesson_titles(&videos);
        self.order_names.extend(units.iter().map(|u| u.folder.name.clone()));

        units
            .iter()
            .enumerate()
            .map(|(order, u)| {
                let video = u.view.lessons[0];
                let inherited = routed.remove(&u.folder.name.to_lowercase()).unwrap_or_default();
                let (subs, _) = gather_subs(&u.view, inherited);
                let mut subtitles = self.match_subs(&[video.name.as_str()], &subs).pop().unwrap_or_default();
                subtitles.append(&mut parent_matches[order]);
                let title = if identical || is_generic_stem(&stems[order]) {
                    clean_section_title(&u.folder.name)
                } else {
                    video_titles[order].clone()
                };
                let mut resources: Vec<ParsedResource> =
                    u.view.resource_files(false).iter().filter_map(|f| make_resource(f, false)).collect();
                resources.extend(u.view.res_folders.iter().flat_map(|f| folder_resources(f)));
                ParsedLesson {
                    title,
                    order,
                    video_path: video.uri.clone(),
                    duration_secs: video.duration_secs,
                    subtitles,
                    resources,
                }
            })
            .collect()
    }

    /// Resources of a folder that are not attached by name: files in its
    /// resource folders and, when it has no lessons of its own, its loose
    /// files. They go to the folder's first lesson, or to the course at the root.
    fn place_extras(&mut self, extras: Vec<ParsedResource>, first_section: usize, is_root: bool) {
        if extras.is_empty() {
            return;
        }
        match self.sections.get_mut(first_section).and_then(|s| s.lessons.first_mut()) {
            Some(lesson) if !is_root => lesson.resources.extend(extras),
            _ => self.course_resources.extend(extras),
        }
    }

    /// Depth-first over one folder: its own lessons become a section titled by
    /// its path below the course root, then each lesson-bearing subfolder in
    /// order. `path` is empty for the root.
    fn walk(&mut self, children: &[SourceEntry], path: &[String], inherited: Vec<SubInput>, is_root: bool) {
        let v = View::of(children, self.kind);
        let (subs, mut routed) = gather_subs(&v, inherited);
        let first_section = self.sections.len();
        let mut extras: Vec<ParsedResource> = v.res_folders.iter().flat_map(|f| folder_resources(f)).collect();

        if let Some(units) = lesson_folders(&v, self.kind) {
            let lessons = self.build_lesson_folders(&units, &subs, &mut routed);
            self.push_section(path, lessons);
            extras.splice(0..0, v.resource_files(is_root).iter().filter_map(|f| make_resource(f, false)));
            self.place_extras(extras, first_section, is_root);
            return;
        }

        if !v.lessons.is_empty() {
            let (mut lessons, names) = self.build_lessons(&v.lessons, &subs);
            self.attach_files(&mut lessons, &names, &v.resource_files(is_root), is_root);
            self.push_section(path, lessons);
        } else {
            extras.splice(0..0, v.resource_files(is_root).iter().filter_map(|f| make_resource(f, false)));
        }

        for child in &v.content {
            let mut child_path = path.to_vec();
            child_path.push(clean_section_title(&child.name));
            let inherited = routed.remove(&child.name.to_lowercase()).unwrap_or_default();
            self.walk(&child.children, &child_path, inherited, false);
        }
        self.place_extras(extras, first_section, is_root);
    }

    /// Root lessons get a placeholder title, fixed once all sections are known.
    fn push_section(&mut self, path: &[String], lessons: Vec<ParsedLesson>) {
        let order = self.sections.len();
        self.sections.push(ParsedSection { title: path.join(" — "), order, lessons });
        self.top_level.push(path.len() == 1);
    }

    /// Root videos beside sections, when a top-level section is already an
    /// introduction ("Welcome.mp4" beside "Introduction/01 Hi.mp4"), open that
    /// section, moved first, rather than a second "Introduction". Section 0
    /// must be the root's. Returns whether it merged.
    fn merge_root_into_intro(&mut self) -> bool {
        let Some(target) = (1..self.sections.len())
            .find(|&i| self.top_level[i] && is_intro_title(&self.sections[i].title))
        else {
            return false;
        };
        let root = self.sections.remove(0);
        self.top_level.remove(0);
        // It now opens the course, so it moves first even when numbered
        // folders ("01 Setup") sort ahead of an unnumbered "Introduction".
        // Its subsections ("Introduction — Tools") follow it in depth-first
        // order, up to the next top-level section, and move with it.
        let start = target - 1;
        let end = (start + 1..self.sections.len()).find(|&i| self.top_level[i]).unwrap_or(self.sections.len());
        self.sections[..end].rotate_right(end - start);
        self.top_level[..end].rotate_right(end - start);
        let section = &mut self.sections[0];
        let rest = std::mem::take(&mut section.lessons);
        section.lessons = root.lessons.into_iter().chain(rest).collect();
        for (order, lesson) in section.lessons.iter_mut().enumerate() {
            lesson.order = order;
        }
        for (order, section) in self.sections.iter_mut().enumerate() {
            section.order = order;
        }
        true
    }
}

/// The structure of a course whose root folder is called `root_name`, from
/// its (pruned) children. Durations come from the entries; description and
/// thumbnail are left to the caller.
pub(crate) fn build_course(root_name: &str, children: &[SourceEntry], root_uri: &str) -> Result<ParsedCourse, String> {
    let mut confidence_reasons: Vec<String> = Vec::new();
    let kind = if has_lessons(children, LessonKind::Video) {
        LessonKind::Video
    } else if has_lessons(children, LessonKind::Audio) {
        confidence_reasons.push("Audio-only course".to_string());
        LessonKind::Audio
    } else {
        return Err("No video files found in this folder".to_string());
    };

    let mut builder = Builder {
        kind,
        sections: Vec::new(),
        course_resources: Vec::new(),
        order_names: Vec::new(),
        positional: false,
        top_level: Vec::new(),
    };

    // Unwrap "React Course/React Course/01 Intro/…": while the root holds no
    // lessons and one lesson-bearing folder, descend; what sits beside it stays
    // with the course.
    let mut root = children;
    let mut inherited: Vec<SubInput> = Vec::new();
    loop {
        let v = View::of(root, kind);
        if !v.lessons.is_empty() || v.content.len() != 1 {
            break;
        }
        let (subs, _) = gather_subs(&v, std::mem::take(&mut inherited));
        inherited = subs;
        builder.course_resources.extend(v.resource_files(true).iter().filter_map(|f| make_resource(f, false)));
        builder.course_resources.extend(v.res_folders.iter().flat_map(|f| folder_resources(f)));
        root = &v.content[0].children;
    }

    let root_view = View::of(root, kind);
    let root_has_lessons = !root_view.lessons.is_empty() || lesson_folders(&root_view, kind).is_some();
    builder.walk(root, &[], inherited, true);

    let title = clean_course_title(root_name);
    if root_has_lessons {
        if builder.sections.len() == 1 {
            builder.sections[0].title = title.clone();
        } else if !builder.merge_root_into_intro() {
            builder.sections[0].title = "Introduction".to_string();
            confidence_reasons.push("Mixed flat and nested structure detected".to_string());
        }
    }
    dedupe_titles(&mut builder.sections);

    let total_video_count: usize = builder.sections.iter().map(|s| s.lessons.len()).sum();
    let order_names: Vec<&str> = builder.order_names.iter().map(String::as_str).collect();
    if !has_sequence_numbers(&order_names) {
        confidence_reasons.push("No numbered files — using alphabetical order".to_string());
    }
    if builder.positional {
        confidence_reasons.push("Some subtitles matched by position (uncertain)".to_string());
    }
    if total_video_count <= 2 {
        confidence_reasons.push("Very few video files found".to_string());
    }
    if unrecognized_ratio(&root_view) > 0.3 {
        confidence_reasons.push("More than 30% of files unrecognized".to_string());
    }

    let confidence = if confidence_reasons.is_empty() {
        Confidence::High
    } else if confidence_reasons.len() <= 1 && !builder.positional {
        Confidence::Medium
    } else {
        Confidence::Low
    };

    Ok(ParsedCourse {
        title,
        description: None,
        thumbnail_path: None,
        sections: builder.sections,
        resources: builder.course_resources,
        confidence,
        confidence_reasons,
        total_video_count,
        folder_path: root_uri.to_string(),
    })
}

/// Share of the course root's files that are neither lessons, subtitles,
/// metadata nor a known resource type: a sign the folder is not a course.
fn unrecognized_ratio(root: &View) -> f64 {
    let total = root.lessons.len() + root.subs.len() + root.files.len();
    if total == 0 {
        return 0.0;
    }
    let unknown = root
        .resource_files(true)
        .iter()
        .filter(|f| matches!(resource_type_of(&f.name), Some(ResourceType::Other)))
        .count();
    unknown as f64 / total as f64
}
