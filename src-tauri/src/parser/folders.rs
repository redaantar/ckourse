//! Folder-name classification (subtitle folders, code/resource folders).


pub(crate) const CODE_FOLDER_NAMES: &[&str] = &[
    "code", "starter", "solution", "exercise", "exercises", "src", "source",
];
pub(crate) const SUBTITLE_FOLDER_NAMES: &[&str] = &[
    "subs", "sub", "subtitles", "subtitle", "captions",
];

pub(crate) fn is_code_folder(name: &str) -> bool {
    CODE_FOLDER_NAMES.contains(&name.to_lowercase().as_str())
}

pub(crate) fn is_subtitle_folder(name: &str) -> bool {
    SUBTITLE_FOLDER_NAMES.contains(&name.to_lowercase().as_str())
}
