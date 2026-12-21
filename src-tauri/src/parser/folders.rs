//! Folder-name classification (subtitle folders, code/resource folders).

/// Folders holding exercise code or project files, e.g. LinkedIn Learning's
/// "Exercise Files/" or a Udemy course's "Starter Files/". Unrecognised files
/// inside them are shown as code rather than as "other".
pub(crate) const CODE_FOLDER_NAMES: &[&str] = &[
    "code", "src", "source", "source code", "starter", "starter files", "starter code",
    "solution", "solutions", "final", "begin", "end", "exercise", "exercises",
    "exercise files", "project files", "course files",
];

/// Folders holding only subtitles, e.g. "Subs/01 Intro.srt" or
/// "Subtitles/English/01 Intro.srt".
pub(crate) const SUBTITLE_FOLDER_NAMES: &[&str] = &[
    "subs", "sub", "subtitles", "subtitle", "captions", "caption", "cc", "srt", "vtt",
    "english subtitles",
];

/// Folders never worth listing as resources: build output, dependencies and
/// tool caches inside "Exercise Files/" or "Source Code/".
pub(crate) const JUNK_RESOURCE_FOLDERS: &[&str] = &[
    "node_modules", ".git", "target", "dist", "build", "__pycache__", ".venv", "venv",
];

pub(crate) fn is_code_folder(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    // LinkedIn Learning ships "Ex_Files_React_Essentials" archives/folders.
    CODE_FOLDER_NAMES.contains(&lower.as_str()) || lower.starts_with("ex_files")
}

pub(crate) fn is_subtitle_folder(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    // "subtitles_en", "Subtitles (English)", "English Subtitles", "Arabic subs".
    SUBTITLE_FOLDER_NAMES.contains(&lower.as_str())
        || lower.starts_with("subtitles_")
        || lower.starts_with("subtitles (")
        || lower.ends_with(" subtitles")
        || lower.ends_with(" subs")
}

/// Whether a folder inside a resource folder is skipped while listing its
/// files ("Exercise Files/app/node_modules/…").
pub(crate) fn is_junk_resource_folder(name: &str) -> bool {
    JUNK_RESOURCE_FOLDERS.contains(&name.to_lowercase().as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitle_folder_detection() {
        assert!(is_subtitle_folder("Subs"));
        assert!(is_subtitle_folder("subs"));
        assert!(is_subtitle_folder("Subtitles"));
        assert!(is_subtitle_folder("SUBTITLES"));
        assert!(is_subtitle_folder("captions"));
        assert!(is_subtitle_folder("CC"));
        assert!(is_subtitle_folder("English Subtitles"));
        assert!(is_subtitle_folder("subtitles_en"));
        assert!(!is_subtitle_folder("code"));
        assert!(!is_subtitle_folder("Section 1"));
    }

    #[test]
    fn code_folder_detection() {
        assert!(is_code_folder("Exercise Files"));
        assert!(is_code_folder("Ex_Files_React_Essentials"));
        assert!(is_code_folder("Starter Files"));
        assert!(is_code_folder("solutions"));
        assert!(!is_code_folder("Resources"));
        assert!(!is_code_folder("01 Basics"));
    }

    #[test]
    fn junk_resource_folders() {
        assert!(is_junk_resource_folder("node_modules"));
        assert!(is_junk_resource_folder("__pycache__"));
        assert!(!is_junk_resource_folder("src"));
    }
}
