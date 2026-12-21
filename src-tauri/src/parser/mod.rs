use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

mod classify;
mod folders;
mod naming;
mod probe;
mod subtitles;

use classify::*;
use folders::*;
use naming::*;
use probe::*;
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

// --- Internal types ---

struct FileEntry {
    path: PathBuf,
    name: String,
    extension: String,
}

struct FolderEntry {
    path: PathBuf,
    name: String,
    sort_key: SortKey,
}

// --- Main parse function ---

pub fn parse_folder(folder_path: &Path) -> Result<ParsedCourse, String> {
    if !folder_path.is_dir() {
        return Err("Path is not a directory".to_string());
    }

    let folder_name = folder_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Untitled Course")
        .to_string();

    let title = clean_display_name(&folder_name);

    // Read root directory entries
    let (root_files, root_folders) = read_directory(folder_path)?;

    // Detect description
    let description = detect_description(&root_files);

    // Detect thumbnail
    let thumbnail_path = detect_thumbnail(&root_files);

    // Classify root files
    let root_videos: Vec<&FileEntry> = root_files.iter().filter(|f| is_video(&f.extension) && !is_sample_video(&f.name)).collect();
    let root_subtitles: Vec<&FileEntry> = root_files.iter().filter(|f| is_subtitle(&f.extension)).collect();
    let root_other: Vec<&FileEntry> = root_files
        .iter()
        .filter(|f| {
            !is_video(&f.extension)
                && !is_subtitle(&f.extension)
                && !is_hidden(&f.name)
                && !is_thumbnail_file(&f.name)
                && !is_description_file(&f.name)
                && !is_metadata_file(&f.extension)
        })
        .collect();

    let mut confidence_reasons: Vec<String> = Vec::new();
    let mut sections: Vec<ParsedSection>;
    let mut course_resources: Vec<ParsedResource> = Vec::new();
    let mut used_positional_subtitle = false;

    // Collect subtitles from subtitle subfolders (Subs/, Subtitles/, etc.)
    let sub_folder_subs = collect_subtitle_folder_files(&root_folders);
    let sub_folder_sub_refs: Vec<&FileEntry> = sub_folder_subs.iter().collect();
    let mut all_root_subtitles: Vec<&FileEntry> = root_subtitles.clone();
    all_root_subtitles.extend(sub_folder_sub_refs.iter().copied());

    // Determine pattern — exclude subtitle-only folders from structure detection
    let has_root_videos = !root_videos.is_empty();
    let content_folders: Vec<&FolderEntry> = root_folders.iter().filter(|f| !is_subtitle_folder(&f.name)).collect();
    let has_subfolders = !content_folders.is_empty();
    let subfolders_have_videos = content_folders.iter().any(|f| folder_has_videos(&f.path));

    if !has_root_videos && !subfolders_have_videos {
        return Err("No video files found in this folder".to_string());
    }

    if has_root_videos && !has_subfolders {
        // Pattern 1: Flat
        let (lessons, positional) = build_lessons_from_files(&root_videos, &all_root_subtitles, &root_other, false);
        used_positional_subtitle = positional;
        sections = vec![ParsedSection {
            title: title.clone(),
            order: 0,
            lessons,
        }];
    } else if !has_root_videos && has_subfolders && subfolders_have_videos {
        // Pattern 2 or 3: Section folders
        sections = Vec::new();
        let mut sorted_folders: Vec<&FolderEntry> = content_folders.clone();
        sorted_folders.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));

        for (i, folder) in sorted_folders.iter().enumerate() {
            let (sub_files, sub_folders) = match read_directory(&folder.path) {
                Ok(r) => r,
                Err(_) => continue,
            };

            let sub_videos: Vec<&FileEntry> = sub_files.iter().filter(|f| is_video(&f.extension) && !is_sample_video(&f.name)).collect();
            let mut sub_subtitles: Vec<&FileEntry> = sub_files.iter().filter(|f| is_subtitle(&f.extension)).collect();
            let sub_folder_subs = collect_subtitle_folder_files(&sub_folders);
            let sub_folder_sub_refs: Vec<&FileEntry> = sub_folder_subs.iter().collect();
            sub_subtitles.extend(sub_folder_sub_refs.iter().copied());
            let sub_other: Vec<&FileEntry> = sub_files
                .iter()
                .filter(|f| !is_video(&f.extension) && !is_subtitle(&f.extension) && !is_hidden(&f.name) && !is_metadata_file(&f.extension))
                .collect();

            let content_sub_folders: Vec<&FolderEntry> = sub_folders.iter().filter(|f| !is_subtitle_folder(&f.name)).collect();

            if sub_videos.is_empty() && !content_sub_folders.is_empty() {
                // Pattern 3: Two levels — subsections contain videos
                let mut sub_sorted = content_sub_folders;
                sub_sorted.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));
                let first_section = sections.len();

                for (j, sub_folder) in sub_sorted.iter().enumerate() {
                    let (ss_files, ss_folders) = match read_directory(&sub_folder.path) {
                        Ok(r) => r,
                        Err(_) => continue,
                    };
                    let ss_videos: Vec<&FileEntry> = ss_files.iter().filter(|f| is_video(&f.extension) && !is_sample_video(&f.name)).collect();
                    let mut ss_subtitles: Vec<&FileEntry> = ss_files.iter().filter(|f| is_subtitle(&f.extension)).collect();
                    let ss_folder_subs = collect_subtitle_folder_files(&ss_folders);
                    let ss_folder_sub_refs: Vec<&FileEntry> = ss_folder_subs.iter().collect();
                    ss_subtitles.extend(ss_folder_sub_refs.iter().copied());
                    let ss_other: Vec<&FileEntry> = ss_files
                        .iter()
                        .filter(|f| !is_video(&f.extension) && !is_subtitle(&f.extension) && !is_hidden(&f.name) && !is_metadata_file(&f.extension))
                        .collect();

                    if ss_videos.is_empty() {
                        continue;
                    }

                    let (lessons, positional) = build_lessons_from_files(&ss_videos, &ss_subtitles, &ss_other, true);
                    if positional {
                        used_positional_subtitle = true;
                    }

                    let section_title = format!("{} — {}", clean_display_name(&folder.name), clean_display_name(&sub_folder.name));
                    sections.push(ParsedSection {
                        title: section_title,
                        order: i * 100 + j,
                        lessons,
                    });
                }

                // Files beside the subsections ("Module 1/Workbook.pdf") go to
                // the module's first lesson.
                if let Some(lesson) = sections.get_mut(first_section).and_then(|s| s.lessons.first_mut()) {
                    for file in sub_other.iter().filter(|f| is_known_resource(&f.extension, &f.name)) {
                        lesson.resources.push(ParsedResource {
                            title: clean_display_name(&file.name),
                            path: file.path.to_string_lossy().to_string(),
                            resource_type: classify_resource(&file.extension, &file.name),
                        });
                    }
                }
            } else if !sub_videos.is_empty() {
                // Pattern 2: Direct section with videos
                let (lessons, positional) = build_lessons_from_files(&sub_videos, &sub_subtitles, &sub_other, true);
                if positional {
                    used_positional_subtitle = true;
                }

                // Collect resources from code/resource subfolders
                for sub_folder in &sub_folders {
                    if is_code_folder(&sub_folder.name) {
                        if let Ok((code_files, _)) = read_directory(&sub_folder.path) {
                            for file in &code_files {
                                if !is_hidden(&file.name) {
                                    course_resources.push(ParsedResource {
                                        title: file.name.clone(),
                                        path: file.path.to_string_lossy().to_string(),
                                        resource_type: ResourceType::Code,
                                    });
                                }
                            }
                        }
                    }
                }

                sections.push(ParsedSection {
                    title: clean_display_name(&folder.name),
                    order: i,
                    lessons,
                });
            }
        }
    } else if has_root_videos && has_subfolders {
        // Pattern 4: Mixed flat and nested
        sections = Vec::new();

        // Root videos become a virtual section
        let (root_lessons, positional) = build_lessons_from_files(&root_videos, &all_root_subtitles, &root_other, false);
        if positional {
            used_positional_subtitle = true;
        }
        sections.push(ParsedSection {
            title: "Introduction".to_string(),
            order: 0,
            lessons: root_lessons,
        });

        // Subfolders become sections
        let mut sorted_folders: Vec<&FolderEntry> = content_folders.clone();
        sorted_folders.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));

        for (i, folder) in sorted_folders.iter().enumerate() {
            let (sub_files, sub_folders) = match read_directory(&folder.path) {
                Ok(r) => r,
                Err(_) => continue,
            };

            let sub_videos: Vec<&FileEntry> = sub_files.iter().filter(|f| is_video(&f.extension) && !is_sample_video(&f.name)).collect();
            let mut sub_subtitles: Vec<&FileEntry> = sub_files.iter().filter(|f| is_subtitle(&f.extension)).collect();
            let sub_folder_subs = collect_subtitle_folder_files(&sub_folders);
            let sub_folder_sub_refs: Vec<&FileEntry> = sub_folder_subs.iter().collect();
            sub_subtitles.extend(sub_folder_sub_refs.iter().copied());
            let sub_other: Vec<&FileEntry> = sub_files
                .iter()
                .filter(|f| !is_video(&f.extension) && !is_subtitle(&f.extension) && !is_hidden(&f.name) && !is_metadata_file(&f.extension))
                .collect();

            if sub_videos.is_empty() {
                continue;
            }

            let (lessons, positional) = build_lessons_from_files(&sub_videos, &sub_subtitles, &sub_other, true);
            if positional {
                used_positional_subtitle = true;
            }

            sections.push(ParsedSection {
                title: clean_display_name(&folder.name),
                order: i + 1,
                lessons,
            });
        }

        confidence_reasons.push("Mixed flat and nested structure detected".to_string());
    } else {
        return Err("No recognizable course structure found".to_string());
    }

    // Collect course-level resources from root
    for file in &root_other {
        let rt = classify_resource(&file.extension, &file.name);
        course_resources.push(ParsedResource {
            title: clean_display_name(
                &file
                    .name
                    .rsplit_once('.')
                    .map(|(n, _)| n.to_string())
                    .unwrap_or(file.name.clone()),
            ),
            path: file.path.to_string_lossy().to_string(),
            resource_type: rt,
        });
    }

    // Count total videos
    let total_video_count: usize = sections.iter().map(|s| s.lessons.len()).sum();

    // Compute confidence
    let total_files_in_root = root_files.len();
    let unrecognized_count = root_files
        .iter()
        .filter(|f| {
            !is_video(&f.extension)
                && !is_subtitle(&f.extension)
                && !is_thumbnail_file(&f.name)
                && !is_description_file(&f.name)
                && !is_metadata_file(&f.extension)
                && classify_resource_known(&f.extension, &f.name)
        })
        .count();

    let has_numbers = sections.iter().any(|s| {
        s.lessons
            .iter()
            .any(|l| extract_leading_number(&l.title).is_some() || extract_embedded_number(&l.title).is_some())
    });

    if !has_numbers {
        confidence_reasons.push("No numbered files — using alphabetical order".to_string());
    }
    if used_positional_subtitle {
        confidence_reasons.push("Some subtitles matched by position (uncertain)".to_string());
    }
    if total_video_count <= 2 {
        confidence_reasons.push("Very few video files found".to_string());
    }
    if total_files_in_root > 0 {
        let unrecognized_ratio = unrecognized_count as f64 / total_files_in_root as f64;
        if unrecognized_ratio > 0.3 {
            confidence_reasons.push("More than 30% of files unrecognized".to_string());
        }
    }

    let confidence = if confidence_reasons.is_empty() {
        Confidence::High
    } else if confidence_reasons.len() <= 1 && !used_positional_subtitle {
        Confidence::Medium
    } else {
        Confidence::Low
    };

    Ok(ParsedCourse {
        title,
        description,
        thumbnail_path,
        sections,
        resources: course_resources,
        confidence,
        confidence_reasons,
        total_video_count,
        folder_path: folder_path.to_string_lossy().to_string(),
    })
}

// --- Directory reading ---

fn read_directory(path: &Path) -> Result<(Vec<FileEntry>, Vec<FolderEntry>), String> {
    let entries = fs::read_dir(path).map_err(|e| format!("Failed to read directory: {}", e))?;

    let mut files = Vec::new();
    let mut folders = Vec::new();

    for entry in entries.flatten() {
        let entry_path = entry.path();
        let name = entry
            .file_name()
            .to_string_lossy()
            .to_string();

        // Skip hidden files
        if is_hidden(&name) {
            continue;
        }

        if entry_path.is_dir() {
            // Skip empty folders
            if dir_is_empty(&entry_path) {
                continue;
            }

            let sort_key = extract_sort_key(&name);
            folders.push(FolderEntry {
                path: entry_path,
                name,
                sort_key,
            });
        } else if entry_path.is_file() || entry_path.is_symlink() {
            let extension = entry_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();

            files.push(FileEntry {
                path: entry_path,
                name,
                extension,
            });
        }
    }

    Ok((files, folders))
}

// --- Lesson building ---

fn build_lessons_from_files(
    videos: &[&FileEntry],
    subtitles: &[&FileEntry],
    other_files: &[&FileEntry],
    in_section: bool,
) -> (Vec<ParsedLesson>, bool) {
    let mut sorted_videos: Vec<&&FileEntry> = videos.iter().collect();

    // Determine if we have numbers (leading or embedded like "Lecture 3")
    let has_leading = sorted_videos
        .iter()
        .any(|v| extract_leading_number(&v.name).is_some());
    let has_embedded = sorted_videos
        .iter()
        .any(|v| extract_embedded_number(&v.name).is_some());
    let has_numbers = has_leading || has_embedded;

    if has_numbers {
        // Two-tier sort: unnumbered files first (intro/overview content),
        // then numbered files in numeric order
        sorted_videos.sort_by(|a, b| {
            let na = extract_leading_number(&a.name).or_else(|| extract_embedded_number(&a.name));
            let nb = extract_leading_number(&b.name).or_else(|| extract_embedded_number(&b.name));
            match (na, nb) {
                (Some(a_num), Some(b_num)) => a_num.cmp(&b_num).then_with(|| a.name.cmp(&b.name)),
                (None, Some(_)) => std::cmp::Ordering::Less,    // unnumbered before numbered
                (Some(_), None) => std::cmp::Ordering::Greater, // numbered after unnumbered
                (None, None) => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            }
        });
    } else {
        sorted_videos.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    }

    // Build subtitle map by base name (case-insensitive)
    let mut subtitle_map: HashMap<String, Vec<&FileEntry>> = HashMap::new();
    for sub in subtitles {
        let base = subtitle_base_name(&sub.name).to_lowercase();
        subtitle_map.entry(base).or_default().push(sub);
    }

    // Sort subtitles the same way as videos for positional fallback
    let mut sorted_subtitles: Vec<&&FileEntry> = subtitles.iter().collect();
    if has_numbers {
        sorted_subtitles.sort_by(|a, b| {
            let na = extract_leading_number(&a.name).or_else(|| extract_embedded_number(&a.name));
            let nb = extract_leading_number(&b.name).or_else(|| extract_embedded_number(&b.name));
            match (na, nb) {
                (Some(a_num), Some(b_num)) => a_num.cmp(&b_num).then_with(|| a.name.cmp(&b.name)),
                (None, Some(_)) => std::cmp::Ordering::Less,
                (Some(_), None) => std::cmp::Ordering::Greater,
                (None, None) => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            }
        });
    } else {
        sorted_subtitles.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    }

    let mut used_positional = false;

    // Resolve ffprobe binary once
    let ffprobe_bin = find_bundled_bin("ffprobe")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ffprobe".to_string());

    // Probe durations and embedded subtitles in parallel using scoped threads
    let video_paths: Vec<&Path> = sorted_videos.iter().map(|v| v.path.as_path()).collect();
    let probe_results: Vec<(u64, Vec<ParsedSubtitle>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = video_paths
            .iter()
            .map(|path| {
                let bin = &ffprobe_bin;
                scope.spawn(move || {
                    let duration = probe_video_duration(path);
                    let embedded = probe_embedded_subtitles(path, bin);
                    (duration, embedded)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    let video_numbers = leading_number_counts(sorted_videos.iter().map(|v| v.name.as_str()));
    let mut lessons = Vec::new();

    for (i, video) in sorted_videos.iter().enumerate() {
        let video_base = video_base_name(&video.name);
        let clean_title = clean_lesson_title(&video.name);

        // Match subtitles by base name (case-insensitive)
        let mut matched_subs: Vec<ParsedSubtitle> = Vec::new();
        if let Some(subs) = subtitle_map.get(&video_base.to_lowercase()) {
            for sub in subs {
                let lang = extract_subtitle_language(&sub.name, &video_base);
                matched_subs.push(ParsedSubtitle {
                    path: sub.path.to_string_lossy().to_string(),
                    language: lang,
                    is_positional_match: false,
                });
            }
        }

        // Fallback: positional matching (both lists sorted the same way)
        if matched_subs.is_empty() && sorted_subtitles.len() == sorted_videos.len() {
            if let Some(sub) = sorted_subtitles.get(i) {
                matched_subs.push(ParsedSubtitle {
                    path: sub.path.to_string_lossy().to_string(),
                    language: None,
                    is_positional_match: true,
                });
                used_positional = true;
            }
        }

        // Match resources by base name or shared lesson number
        let mut lesson_resources: Vec<ParsedResource> = Vec::new();
        for file in other_files {
            if resource_belongs_to(&file.name, &video.name, &video_numbers) {
                let rt = classify_resource(&file.extension, &file.name);
                lesson_resources.push(ParsedResource {
                    title: clean_display_name(&file.name),
                    path: file.path.to_string_lossy().to_string(),
                    resource_type: rt,
                });
            }
        }

        let (duration_secs, embedded_subs) = &probe_results[i];
        matched_subs.extend(embedded_subs.clone());

        lessons.push(ParsedLesson {
            title: clean_title,
            order: i,
            video_path: video.path.to_string_lossy().to_string(),
            duration_secs: *duration_secs,
            subtitles: matched_subs,
            resources: lesson_resources,
        });
    }

    let video_names: Vec<&str> = sorted_videos.iter().map(|v| v.name.as_str()).collect();
    for file in other_files {
        if let Some(i) = unmatched_file_lesson(&file.name, &video_names, &video_numbers, in_section) {
            lessons[i].resources.push(ParsedResource {
                title: clean_display_name(&file.name),
                path: file.path.to_string_lossy().to_string(),
                resource_type: classify_resource(&file.extension, &file.name),
            });
        }
    }

    // Strip common prefix/suffix across all lesson titles in this batch
    // (e.g., "CS50x 2026 - " prefix and " - CS50" suffix)
    let mut titles: Vec<String> = lessons.iter().map(|l| l.title.clone()).collect();
    strip_common_affixes(&mut titles);
    for (lesson, title) in lessons.iter_mut().zip(titles.into_iter()) {
        lesson.title = title;
    }

    (lessons, used_positional)
}

/// Collect subtitle files from known subtitle subfolders (Subs/, Subtitles/, etc.)
fn collect_subtitle_folder_files(folders: &[FolderEntry]) -> Vec<FileEntry> {
    let mut subtitle_files = Vec::new();
    for folder in folders {
        if is_subtitle_folder(&folder.name) {
            if let Ok((files, _)) = read_directory(&folder.path) {
                for file in files {
                    if is_subtitle(&file.extension) {
                        subtitle_files.push(file);
                    }
                }
            }
        }
    }
    subtitle_files
}

fn folder_has_videos(path: &Path) -> bool {
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if p.is_file() {
                if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                    if is_video(&ext.to_lowercase()) && !is_sample_video(&name) {
                        return true;
                    }
                }
            }
            // Check one level deeper for Pattern 3
            if p.is_dir() {
                if let Ok(sub_entries) = fs::read_dir(&p) {
                    for sub_entry in sub_entries.flatten() {
                        let sp = sub_entry.path();
                        let sname = sub_entry.file_name().to_string_lossy().to_string();
                        if sp.is_file() {
                            if let Some(ext) = sp.extension().and_then(|e| e.to_str()) {
                                if is_video(&ext.to_lowercase()) && !is_sample_video(&sname) {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    false
}

fn dir_is_empty(path: &Path) -> bool {
    fs::read_dir(path)
        .map(|mut entries| entries.next().is_none())
        .unwrap_or(true)
}

// --- Description & thumbnail detection ---

fn detect_description(files: &[FileEntry]) -> Option<String> {
    for file in files {
        if is_description_file(&file.name) {
            if let Ok(content) = fs::read_to_string(&file.path) {
                let trimmed = content.trim().to_string();
                if !trimmed.is_empty() {
                    return Some(trimmed);
                }
            }
        }
    }
    None
}

fn detect_thumbnail(files: &[FileEntry]) -> Option<String> {
    for file in files {
        if is_thumbnail_file(&file.name) && IMAGE_EXTENSIONS.contains(&file.extension.as_str()) {
            return Some(file.path.to_string_lossy().to_string());
        }
    }
    None
}

// =====================================================================
// Remote sources (Google Drive, SFTP, WebDAV, S3)
//
// The local parser above walks the filesystem lazily and probes durations with
// ffprobe. No remote source can do either, so the caller fetches the whole
// subtree up front into an in-memory `SourceEntry` tree and we run the SAME
// heuristics over it here — reusing every pure helper above (sorting, name
// cleaning, classification, subtitle matching, affix stripping). Only the I/O
// differs; `parse_folder` and its tests are untouched.
//
// Each entry carries the `uri` it should be stored under (`gdrive:<fileId>`,
// `srv:<serverId>:<path>`), so progress/resume keys on a stable identifier and
// the matching URI-scheme protocol can stream it back.
// =====================================================================

/// An in-memory node from a remote listing (Drive files.list, SFTP readdir,
/// WebDAV PROPFIND, S3 ListObjectsV2).
pub struct SourceEntry {
    /// The URI this entry is stored as — `gdrive:<fileId>` or `srv:<serverId>:<path>`.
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


/// Drive video files often have no extension in their name, so classify by
/// mimeType or the presence of a probed duration — not just the extension.
fn is_source_video(e: &SourceEntry) -> bool {
    !e.is_folder
        && (e.mime_type.starts_with("video/")
            || is_video(&ext_of(&e.name))
            || e.duration_secs > 0)
        && !is_sample_video(&e.name)
}

struct SourceSplit<'a> {
    videos: Vec<&'a SourceEntry>,
    /// Direct subtitle files + those inside subtitle-only subfolders (Subs/, etc.).
    subtitles: Vec<&'a SourceEntry>,
    other: Vec<&'a SourceEntry>,
    content_folders: Vec<&'a SourceEntry>,
}

/// Classify a folder's children the same way the local parser classifies a directory.
fn split_source_children(children: &[SourceEntry]) -> SourceSplit<'_> {
    let mut videos = Vec::new();
    let mut subtitles = Vec::new();
    let mut other = Vec::new();
    let mut content_folders = Vec::new();

    for c in children {
        if c.is_folder {
            if is_subtitle_folder(&c.name) {
                for f in &c.children {
                    if !f.is_folder && is_subtitle(&ext_of(&f.name)) {
                        subtitles.push(f);
                    }
                }
            } else {
                content_folders.push(c);
            }
        } else {
            let ext = ext_of(&c.name);
            if is_source_video(c) {
                videos.push(c);
            } else if is_subtitle(&ext) {
                subtitles.push(c);
            } else if !is_hidden(&c.name)
                && !is_thumbnail_file(&c.name)
                && !is_description_file(&c.name)
                && !is_metadata_file(&ext)
            {
                other.push(c);
            }
        }
    }

    SourceSplit { videos, subtitles, other, content_folders }
}

fn source_folder_has_videos(folder: &SourceEntry) -> bool {
    for c in &folder.children {
        if !c.is_folder {
            if is_source_video(c) {
                return true;
            }
        } else {
            // One level deeper (Pattern 3).
            for d in &c.children {
                if is_source_video(d) {
                    return true;
                }
            }
        }
    }
    false
}

/// Numeric-aware comparator matching the local `build_lessons_from_files` sort.
fn source_name_cmp(a: &SourceEntry, b: &SourceEntry, has_numbers: bool) -> std::cmp::Ordering {
    if has_numbers {
        let na = extract_leading_number(&a.name).or_else(|| extract_embedded_number(&a.name));
        let nb = extract_leading_number(&b.name).or_else(|| extract_embedded_number(&b.name));
        match (na, nb) {
            (Some(x), Some(y)) => x.cmp(&y).then_with(|| a.name.cmp(&b.name)),
            (None, Some(_)) => std::cmp::Ordering::Less,
            (Some(_), None) => std::cmp::Ordering::Greater,
            (None, None) => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        }
    } else {
        a.name.to_lowercase().cmp(&b.name.to_lowercase())
    }
}

fn build_lessons_from_source(
    videos: &[&SourceEntry],
    subtitles: &[&SourceEntry],
    other_files: &[&SourceEntry],
    in_section: bool,
) -> (Vec<ParsedLesson>, bool) {
    let mut sorted_videos: Vec<&&SourceEntry> = videos.iter().collect();
    let has_numbers = sorted_videos.iter().any(|v| {
        extract_leading_number(&v.name).is_some() || extract_embedded_number(&v.name).is_some()
    });
    sorted_videos.sort_by(|a, b| source_name_cmp(a, b, has_numbers));

    let mut subtitle_map: HashMap<String, Vec<&SourceEntry>> = HashMap::new();
    for sub in subtitles {
        subtitle_map
            .entry(subtitle_base_name(&sub.name).to_lowercase())
            .or_default()
            .push(sub);
    }

    let mut sorted_subtitles: Vec<&&SourceEntry> = subtitles.iter().collect();
    sorted_subtitles.sort_by(|a, b| source_name_cmp(a, b, has_numbers));

    let mut used_positional = false;
    let video_numbers = leading_number_counts(sorted_videos.iter().map(|v| v.name.as_str()));
    let mut lessons = Vec::new();

    for (i, video) in sorted_videos.iter().enumerate() {
        let video_base = video_base_name(&video.name);
        let clean_title = clean_lesson_title(&video.name);

        let mut matched_subs: Vec<ParsedSubtitle> = Vec::new();
        if let Some(subs) = subtitle_map.get(&video_base.to_lowercase()) {
            for sub in subs {
                matched_subs.push(ParsedSubtitle {
                    path: sub.uri.clone(),
                    language: extract_subtitle_language(&sub.name, &video_base),
                    is_positional_match: false,
                });
            }
        }

        if matched_subs.is_empty() && sorted_subtitles.len() == sorted_videos.len() {
            if let Some(sub) = sorted_subtitles.get(i) {
                matched_subs.push(ParsedSubtitle {
                    path: sub.uri.clone(),
                    language: None,
                    is_positional_match: true,
                });
                used_positional = true;
            }
        }

        let mut lesson_resources: Vec<ParsedResource> = Vec::new();
        for file in other_files {
            if resource_belongs_to(&file.name, &video.name, &video_numbers) {
                lesson_resources.push(ParsedResource {
                    title: clean_display_name(&file.name),
                    path: file.uri.clone(),
                    resource_type: classify_resource(&ext_of(&file.name), &file.name),
                });
            }
        }

        lessons.push(ParsedLesson {
            title: clean_title,
            order: i,
            video_path: video.uri.clone(),
            duration_secs: video.duration_secs,
            subtitles: matched_subs,
            resources: lesson_resources,
        });
    }

    let video_names: Vec<&str> = sorted_videos.iter().map(|v| v.name.as_str()).collect();
    for file in other_files {
        if let Some(i) = unmatched_file_lesson(&file.name, &video_names, &video_numbers, in_section) {
            lessons[i].resources.push(ParsedResource {
                title: clean_display_name(&file.name),
                path: file.uri.clone(),
                resource_type: classify_resource(&ext_of(&file.name), &file.name),
            });
        }
    }

    let mut titles: Vec<String> = lessons.iter().map(|l| l.title.clone()).collect();
    strip_common_affixes(&mut titles);
    for (lesson, title) in lessons.iter_mut().zip(titles.into_iter()) {
        lesson.title = title;
    }

    (lessons, used_positional)
}

/// Build a `ParsedCourse` from an in-memory remote subtree. Mirrors `parse_folder`'s
/// Pattern 1–4 detection. `root_uri` identifies the picked root (stored as the
/// course's `folder_path` so it can be re-synced later).
pub fn parse_source_tree(
    root_name: &str,
    root_children: Vec<SourceEntry>,
    root_uri: &str,
) -> Result<ParsedCourse, String> {
    let title = clean_display_name(root_name);
    let root = split_source_children(&root_children);

    let has_root_videos = !root.videos.is_empty();
    let has_subfolders = !root.content_folders.is_empty();
    let subfolders_have_videos = root.content_folders.iter().any(|f| source_folder_has_videos(f));

    if !has_root_videos && !subfolders_have_videos {
        return Err("No video files found in this folder".to_string());
    }

    let mut sections: Vec<ParsedSection> = Vec::new();
    let mut course_resources: Vec<ParsedResource> = Vec::new();
    let mut used_positional = false;
    let mut confidence_reasons: Vec<String> = Vec::new();

    if has_root_videos && !has_subfolders {
        // Pattern 1: Flat
        let (lessons, pos) = build_lessons_from_source(&root.videos, &root.subtitles, &root.other, false);
        used_positional = pos;
        sections.push(ParsedSection { title: title.clone(), order: 0, lessons });
    } else if !has_root_videos && has_subfolders && subfolders_have_videos {
        // Pattern 2 or 3: Section folders
        let mut folders = root.content_folders.clone();
        folders.sort_by(|a, b| extract_sort_key(&a.name).cmp(&extract_sort_key(&b.name)));

        for (i, folder) in folders.iter().enumerate() {
            let sub = split_source_children(&folder.children);

            if sub.videos.is_empty() && !sub.content_folders.is_empty() {
                // Pattern 3: Two levels
                let mut subfolders = sub.content_folders.clone();
                subfolders.sort_by(|a, b| extract_sort_key(&a.name).cmp(&extract_sort_key(&b.name)));
                let first_section = sections.len();
                for (j, sf) in subfolders.iter().enumerate() {
                    let ss = split_source_children(&sf.children);
                    if ss.videos.is_empty() {
                        continue;
                    }
                    let (lessons, pos) = build_lessons_from_source(&ss.videos, &ss.subtitles, &ss.other, true);
                    if pos {
                        used_positional = true;
                    }
                    sections.push(ParsedSection {
                        title: format!(
                            "{} — {}",
                            clean_display_name(&folder.name),
                            clean_display_name(&sf.name)
                        ),
                        order: i * 100 + j,
                        lessons,
                    });
                }

                // Files beside the subsections ("Module 1/Workbook.pdf") go to
                // the module's first lesson.
                if let Some(lesson) = sections.get_mut(first_section).and_then(|s| s.lessons.first_mut()) {
                    for file in sub.other.iter().filter(|f| is_known_resource(&ext_of(&f.name), &f.name)) {
                        lesson.resources.push(ParsedResource {
                            title: clean_display_name(&file.name),
                            path: file.uri.clone(),
                            resource_type: classify_resource(&ext_of(&file.name), &file.name),
                        });
                    }
                }
            } else if !sub.videos.is_empty() {
                // Pattern 2: Direct section with videos
                let (lessons, pos) = build_lessons_from_source(&sub.videos, &sub.subtitles, &sub.other, true);
                if pos {
                    used_positional = true;
                }
                for cf in &folder.children {
                    if cf.is_folder && is_code_folder(&cf.name) {
                        for file in &cf.children {
                            if !file.is_folder && !is_hidden(&file.name) {
                                course_resources.push(ParsedResource {
                                    title: file.name.clone(),
                                    path: file.uri.clone(),
                                    resource_type: ResourceType::Code,
                                });
                            }
                        }
                    }
                }
                sections.push(ParsedSection {
                    title: clean_display_name(&folder.name),
                    order: i,
                    lessons,
                });
            }
        }
    } else if has_root_videos && has_subfolders {
        // Pattern 4: Mixed
        let (root_lessons, pos) = build_lessons_from_source(&root.videos, &root.subtitles, &root.other, false);
        if pos {
            used_positional = true;
        }
        sections.push(ParsedSection {
            title: "Introduction".to_string(),
            order: 0,
            lessons: root_lessons,
        });

        let mut folders = root.content_folders.clone();
        folders.sort_by(|a, b| extract_sort_key(&a.name).cmp(&extract_sort_key(&b.name)));
        for (i, folder) in folders.iter().enumerate() {
            let sub = split_source_children(&folder.children);
            if sub.videos.is_empty() {
                continue;
            }
            let (lessons, pos) = build_lessons_from_source(&sub.videos, &sub.subtitles, &sub.other, true);
            if pos {
                used_positional = true;
            }
            sections.push(ParsedSection {
                title: clean_display_name(&folder.name),
                order: i + 1,
                lessons,
            });
        }
        confidence_reasons.push("Mixed flat and nested structure detected".to_string());
    } else {
        return Err("No recognizable course structure found".to_string());
    }

    // Course-level resources from the root
    for file in &root.other {
        let rt = classify_resource(&ext_of(&file.name), &file.name);
        course_resources.push(ParsedResource {
            title: clean_display_name(
                &file
                    .name
                    .rsplit_once('.')
                    .map(|(n, _)| n.to_string())
                    .unwrap_or_else(|| file.name.clone()),
            ),
            path: file.uri.clone(),
            resource_type: rt,
        });
    }

    let total_video_count: usize = sections.iter().map(|s| s.lessons.len()).sum();

    let has_numbers = sections.iter().any(|s| {
        s.lessons.iter().any(|l| {
            extract_leading_number(&l.title).is_some() || extract_embedded_number(&l.title).is_some()
        })
    });
    if !has_numbers {
        confidence_reasons.push("No numbered files — using alphabetical order".to_string());
    }
    if used_positional {
        confidence_reasons.push("Some subtitles matched by position (uncertain)".to_string());
    }
    if total_video_count <= 2 {
        confidence_reasons.push("Very few video files found".to_string());
    }

    let confidence = if confidence_reasons.is_empty() {
        Confidence::High
    } else if confidence_reasons.len() <= 1 && !used_positional {
        Confidence::Medium
    } else {
        Confidence::Low
    };

    Ok(ParsedCourse {
        title,
        description: None,
        thumbnail_path: None,
        sections,
        resources: course_resources,
        confidence,
        confidence_reasons,
        total_video_count,
        folder_path: root_uri.to_string(),
    })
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
                    remote_folder("01 - Traits", vec![remote_file("01 - Intro.mp4")]),
                    remote_folder("02 - Macros", vec![remote_file("01 - Intro.mp4")]),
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

    // --- is_subtitle_folder ---

    #[test]
    fn subtitle_folder_detection() {
        assert!(is_subtitle_folder("Subs"));
        assert!(is_subtitle_folder("subs"));
        assert!(is_subtitle_folder("Subtitles"));
        assert!(is_subtitle_folder("SUBTITLES"));
        assert!(is_subtitle_folder("captions"));
        assert!(!is_subtitle_folder("code"));
        assert!(!is_subtitle_folder("Section 1"));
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
}

