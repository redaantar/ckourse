//! Duration and embedded-subtitle probing (ffprobe, MP4 mvhd fallback).

use super::*;

// --- Video duration probing ---

pub fn find_bundled_bin(bin: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;

    // Tauri strips the target triple when copying externalBin into the app.
    // Keep old names as a fallback for existing developer layouts.
    let names = [
        bin.to_string(),
        format!("{bin}.exe"),
        format!("{bin}-aarch64-apple-darwin"),
        format!("{bin}-x86_64-apple-darwin"),
        format!("{bin}-universal-apple-darwin"),
        format!("{bin}-x86_64-pc-windows-msvc.exe"),
    ];
    names
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

pub(crate) fn probe_embedded_subtitles(path: &Path, ffprobe_bin: &str) -> Vec<ParsedSubtitle> {
    let mut cmd = std::process::Command::new(ffprobe_bin);
    cmd.args([
        "-v", "quiet",
        "-print_format", "json",
        "-show_streams",
        "-select_streams", "s",
    ])
    .arg(path);

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }

    let output = match cmd.output() {
        Ok(o) if o.status.success() => o,
        _ => return Vec::new(),
    };

    let json: serde_json::Value = match serde_json::from_slice(&output.stdout) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };

    let streams = match json.get("streams").and_then(|s| s.as_array()) {
        Some(s) => s,
        None => return Vec::new(),
    };

    let video_path_str = path.to_string_lossy();
    let mut result = Vec::new();

    for stream in streams {
        let index = match stream.get("index").and_then(|i| i.as_u64()) {
            Some(i) => i,
            None => continue,
        };

        // Skip image-based subtitle codecs (dvd_subtitle, hdmv_pgs_subtitle)
        let codec = stream
            .get("codec_name")
            .and_then(|c| c.as_str())
            .unwrap_or("");
        if matches!(codec, "dvd_subtitle" | "hdmv_pgs_subtitle" | "dvbsub" | "pgssub") {
            continue;
        }

        let language = stream
            .get("tags")
            .and_then(|t| t.get("language").or_else(|| t.get("title")))
            .and_then(|l| l.as_str())
            .filter(|l| !l.eq_ignore_ascii_case("und"))
            .map(|l| normalize_language(l));

        result.push(ParsedSubtitle {
            path: format!("{}#subtitle:{}", video_path_str, index),
            language,
            is_positional_match: false,
        });
    }

    result
}

pub(crate) fn probe_video_duration(path: &Path) -> u64 {
    // Try bundled ffprobe first, then fall back to system ffprobe
    let ffprobe_bin = find_bundled_bin("ffprobe")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ffprobe".to_string());

    if let Some(secs) = probe_with_ffprobe(path, &ffprobe_bin) {
        return secs;
    }
    // Fallback: parse mp4 container directly
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if matches!(ext.as_str(), "mp4" | "m4v" | "mov") {
        if let Some(secs) = probe_mp4_duration(path) {
            return secs;
        }
    }
    0
}

pub(crate) fn probe_with_ffprobe(path: &Path, ffprobe_bin: &str) -> Option<u64> {
    let mut cmd = std::process::Command::new(ffprobe_bin);
    cmd.args([
        "-v", "quiet",
        "-show_entries", "format=duration",
        "-of", "csv=p=0",
    ])
    .arg(path);

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }

    let output = cmd.output().ok()?;

    if !output.status.success() {
        return None;
    }

    let s = String::from_utf8_lossy(&output.stdout);
    let secs: f64 = s.trim().parse().ok()?;
    Some(secs as u64)
}

pub(crate) fn probe_mp4_duration(path: &Path) -> Option<u64> {
    use std::io::{Read, Seek, SeekFrom};

    let mut file = fs::File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    let mut pos: u64 = 0;

    // Scan top-level boxes for moov
    while pos < file_len {
        file.seek(SeekFrom::Start(pos)).ok()?;
        let mut header = [0u8; 8];
        if file.read_exact(&mut header).is_err() {
            break;
        }

        let size = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as u64;
        let box_type = &header[4..8];

        let box_size = if size == 1 {
            // 64-bit extended size
            let mut ext = [0u8; 8];
            file.read_exact(&mut ext).ok()?;
            u64::from_be_bytes(ext)
        } else if size == 0 {
            file_len - pos
        } else {
            size
        };

        if box_size < 8 {
            break;
        }

        if box_type == b"moov" {
            // Search inside moov for mvhd
            return find_mvhd_duration(&mut file, pos + 8, box_size - 8);
        }

        pos += box_size;
    }

    None
}

pub(crate) fn find_mvhd_duration(
    file: &mut fs::File,
    start: u64,
    len: u64,
) -> Option<u64> {
    use std::io::{Read, Seek, SeekFrom};

    let mut pos = start;
    let end = start + len;

    while pos < end {
        file.seek(SeekFrom::Start(pos)).ok()?;
        let mut header = [0u8; 8];
        if file.read_exact(&mut header).is_err() {
            break;
        }

        let size = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as u64;
        let box_type = &header[4..8];

        if size < 8 {
            break;
        }

        if box_type == b"mvhd" {
            // Read version byte
            let mut version = [0u8; 1];
            file.read_exact(&mut version).ok()?;

            if version[0] == 0 {
                // Version 0: skip 3 flags + 4 creation + 4 modification = 11 bytes
                file.seek(SeekFrom::Current(11)).ok()?;
                let mut buf = [0u8; 4];
                file.read_exact(&mut buf).ok()?;
                let timescale = u32::from_be_bytes(buf);
                file.read_exact(&mut buf).ok()?;
                let duration = u32::from_be_bytes(buf);
                if timescale > 0 {
                    return Some((duration as u64) / (timescale as u64));
                }
            } else {
                // Version 1: skip 3 flags + 8 creation + 8 modification = 19 bytes
                file.seek(SeekFrom::Current(19)).ok()?;
                let mut buf4 = [0u8; 4];
                file.read_exact(&mut buf4).ok()?;
                let timescale = u32::from_be_bytes(buf4);
                let mut buf8 = [0u8; 8];
                file.read_exact(&mut buf8).ok()?;
                let duration = u64::from_be_bytes(buf8);
                if timescale > 0 {
                    return Some(duration / (timescale as u64));
                }
            }
        }

        pos += size;
    }

    None
}


// =====================================================================
// CONTRACT API — the structure code in mod.rs calls only this. Keep the
// signature stable; change the internals freely.
// =====================================================================

/// Duration (seconds) and embedded subtitle tracks of local video files, in
/// the same order as `paths`.
pub(crate) fn probe_videos(paths: &[&Path]) -> Vec<(u64, Vec<ParsedSubtitle>)> {
    let ffprobe_bin = find_bundled_bin("ffprobe")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ffprobe".to_string());
    std::thread::scope(|scope| {
        let handles: Vec<_> = paths
            .iter()
            .map(|path| {
                let bin = &ffprobe_bin;
                scope.spawn(move || (probe_video_duration(path), probe_embedded_subtitles(path, bin)))
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    })
}
