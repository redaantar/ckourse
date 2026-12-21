//! Turning a local folder into the same in-memory `SourceEntry` tree that the
//! remote sources (Drive, SFTP, WebDAV, S3) list, and cleaning either kind of
//! tree before structure detection.

use std::fs;
use std::path::Path;

use super::classify::is_ignored_entry;
use super::SourceEntry;

/// Deepest folder level read below the course root. Real courses rarely go
/// past "Course/Part 1/Module 2/Lesson 3/"; anything deeper is project code.
pub(crate) const MAX_DEPTH: usize = 8;

/// Most entries read from one local course, so pointing the importer at a
/// home folder or a whole NAS share cannot hang the app.
pub(crate) const MAX_ENTRIES: usize = 50_000;

/// Dependency/cache folders never read at all: an "Exercise Files/app/" with a
/// `node_modules/` would otherwise eat the whole entry budget.
const SKIPPED_DIRS: &[&str] = &["node_modules", "__pycache__", "venv"];

/// A local course folder as a `SourceEntry` tree, ignored entries already
/// skipped. Each entry's `uri` is its filesystem path. The flag says whether
/// `MAX_ENTRIES` cut the read short.
pub(crate) fn read_local_tree(root: &Path) -> Result<(Vec<SourceEntry>, bool), String> {
    let mut budget = MAX_ENTRIES;
    let children = read_dir_entries(root, 0, &mut budget)?;
    Ok((children, budget == 0))
}

fn read_dir_entries(dir: &Path, depth: usize, budget: &mut usize) -> Result<Vec<SourceEntry>, String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("Failed to read directory: {}", e))?;
    // Sorted so the cut made by the entry budget is deterministic.
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());

    let mut out = Vec::new();
    for entry in entries {
        if *budget == 0 {
            break;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        // Follows symlinks, like the old parser; `MAX_DEPTH` bounds link loops.
        let is_dir = path.is_dir();
        if is_ignored_entry(&name, is_dir) {
            continue;
        }
        *budget -= 1;
        let uri = path.to_string_lossy().to_string();
        if is_dir {
            if depth + 1 >= MAX_DEPTH || SKIPPED_DIRS.contains(&name.to_lowercase().as_str()) {
                continue;
            }
            let children = read_dir_entries(&path, depth + 1, budget).unwrap_or_default();
            out.push(SourceEntry { uri, name, mime_type: String::new(), is_folder: true, duration_secs: 0, children });
        } else if path.is_file() {
            out.push(SourceEntry { uri, name, mime_type: String::new(), is_folder: false, duration_secs: 0, children: Vec::new() });
        }
    }
    Ok(out)
}

/// Drop ignored entries (`.DS_Store`, `__MACOSX/`, Synology `@eaDir/`, …),
/// folders below `MAX_DEPTH`, and folders left empty by either, so a folder
/// holding only junk counts as nothing at all. `depth` is the level of
/// `entries` below the course root (0 for the root's children).
pub(crate) fn prune(entries: Vec<SourceEntry>, depth: usize) -> Vec<SourceEntry> {
    entries
        .into_iter()
        .filter(|e| !is_ignored_entry(&e.name, e.is_folder))
        .filter_map(|mut e| {
            if !e.is_folder {
                return Some(e);
            }
            if depth + 1 >= MAX_DEPTH {
                return None;
            }
            e.children = prune(std::mem::take(&mut e.children), depth + 1);
            (!e.children.is_empty()).then_some(e)
        })
        .collect()
}
