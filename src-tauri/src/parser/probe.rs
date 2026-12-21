//! Duration and embedded-subtitle probing (ffprobe, MP4 mvhd fallback).

use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use super::*;

/// Maximum number of worker threads spawned by `probe_videos` so importing a
/// 500-lesson course does not spawn 500 OS threads / ffprobe processes at once.
const MAX_PROBE_CONCURRENCY: usize = 8;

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
    if !path.is_file() {
        return Vec::new();
    }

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
            .map(normalize_language);

        result.push(ParsedSubtitle {
            path: format!("{}#subtitle:{}", video_path_str, index),
            language,
            is_positional_match: false,
        });
    }

    result
}

pub(crate) fn probe_video_duration(path: &Path) -> u64 {
    let ffprobe_bin = find_bundled_bin("ffprobe")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ffprobe".to_string());
    probe_video_duration_with_bin(path, &ffprobe_bin)
}

fn probe_video_duration_with_bin(path: &Path, ffprobe_bin: &str) -> u64 {
    if !path.is_file() {
        return 0;
    }
    if let Some(secs) = probe_with_ffprobe(path, ffprobe_bin) {
        return secs;
    }
    // Fallback: parse ISO BMFF (MP4/MOV/M4V/M4A/3GP/F4V) container directly.
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if matches!(ext.as_str(), "mp4" | "m4v" | "mov" | "m4a" | "3gp" | "f4v") {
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
    if secs.is_finite() && secs >= 0.0 {
        Some(secs as u64)
    } else {
        None
    }
}

pub(crate) fn probe_mp4_duration(path: &Path) -> Option<u64> {
    let mut file = fs::File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    probe_mp4_duration_from_reader(&mut file, file_len)
}

/// Read an ISO BMFF box header at `pos` bounded by `limit`.
/// Returns `(box_type, header_len, box_size)` where `header_len` is 16 for
/// 64-bit extended boxes (`size == 1`) and 8 otherwise (`size == 0` extends
/// to `limit`).
fn read_box_header<R: Read + Seek>(
    reader: &mut R,
    pos: u64,
    limit: u64,
) -> Option<([u8; 4], u64, u64)> {
    let remaining = limit.checked_sub(pos)?;
    if remaining < 8 {
        return None;
    }
    reader.seek(SeekFrom::Start(pos)).ok()?;
    let mut header = [0u8; 8];
    reader.read_exact(&mut header).ok()?;

    let size32 = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as u64;
    let box_type = [header[4], header[5], header[6], header[7]];

    let (header_len, box_size) = if size32 == 1 {
        // 64-bit largesize box: 8-byte header + 8-byte extended size = 16 bytes
        if remaining < 16 {
            return None;
        }
        let mut ext = [0u8; 8];
        reader.read_exact(&mut ext).ok()?;
        (16u64, u64::from_be_bytes(ext))
    } else if size32 == 0 {
        // Box extends to the end of its enclosing container / file.
        (8u64, remaining)
    } else {
        (8u64, size32)
    };

    if box_size < header_len {
        return None;
    }

    Some((box_type, header_len, box_size))
}

fn probe_mp4_duration_from_reader<R: Read + Seek>(
    reader: &mut R,
    file_len: u64,
) -> Option<u64> {
    let mut pos: u64 = 0;

    // Scan top-level boxes for `moov`.
    while pos < file_len {
        let Some((box_type, header_len, box_size)) = read_box_header(reader, pos, file_len) else {
            break;
        };

        if &box_type == b"moov" {
            let payload_start = pos.checked_add(header_len)?;
            let payload_len = (box_size - header_len).min(file_len.saturating_sub(payload_start));
            return find_mvhd_duration(reader, payload_start, payload_len);
        }

        pos = pos.checked_add(box_size)?;
    }

    None
}

pub(crate) fn find_mvhd_duration<R: Read + Seek>(
    reader: &mut R,
    start: u64,
    len: u64,
) -> Option<u64> {
    let mut pos = start;
    let end = start.checked_add(len)?;

    while pos < end {
        let Some((box_type, _header_len, box_size)) = read_box_header(reader, pos, end) else {
            break;
        };

        if &box_type == b"mvhd" {
            // Cursor is immediately after the 8- or 16-byte box header.
            let mut version = [0u8; 1];
            reader.read_exact(&mut version).ok()?;

            if version[0] == 0 {
                // Version 0: skip 3 flags + 4 creation + 4 modification = 11 bytes
                reader.seek(SeekFrom::Current(11)).ok()?;
                let mut buf = [0u8; 4];
                reader.read_exact(&mut buf).ok()?;
                let timescale = u32::from_be_bytes(buf);
                reader.read_exact(&mut buf).ok()?;
                let duration = u32::from_be_bytes(buf);
                if timescale > 0 {
                    return Some((duration as u64) / (timescale as u64));
                }
                return None;
            } else if version[0] == 1 {
                // Version 1: skip 3 flags + 8 creation + 8 modification = 19 bytes
                reader.seek(SeekFrom::Current(19)).ok()?;
                let mut buf4 = [0u8; 4];
                reader.read_exact(&mut buf4).ok()?;
                let timescale = u32::from_be_bytes(buf4);
                let mut buf8 = [0u8; 8];
                reader.read_exact(&mut buf8).ok()?;
                let duration = u64::from_be_bytes(buf8);
                if timescale > 0 {
                    return Some(duration / (timescale as u64));
                }
                return None;
            } else {
                return None;
            }
        }

        pos = pos.checked_add(box_size)?;
    }

    None
}

// =====================================================================
// CONTRACT API — the structure code in mod.rs calls only this. Keep the
// signature stable; change the internals freely.
// =====================================================================

type ProbeOutcome = (u64, Vec<ParsedSubtitle>);

/// Duration (seconds) and embedded subtitle tracks of local video files, in
/// the same order as `paths`. Concurrency is bounded to `MAX_PROBE_CONCURRENCY`
/// worker threads and missing/unreadable files return `(0, vec![])` without panicking.
pub(crate) fn probe_videos(paths: &[&Path]) -> Vec<(u64, Vec<ParsedSubtitle>)> {
    if paths.is_empty() {
        return Vec::new();
    }

    let ffprobe_bin = find_bundled_bin("ffprobe")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ffprobe".to_string());

    let worker_count = paths.len().min(MAX_PROBE_CONCURRENCY);
    let next_idx = AtomicUsize::new(0);
    let results: Vec<Mutex<Option<ProbeOutcome>>> =
        (0..paths.len()).map(|_| Mutex::new(None)).collect();

    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            let bin = &ffprobe_bin;
            let next_idx = &next_idx;
            let results = &results;
            scope.spawn(move || loop {
                let i = next_idx.fetch_add(1, Ordering::Relaxed);
                if i >= paths.len() {
                    break;
                }
                let path = paths[i];
                let duration = probe_video_duration_with_bin(path, bin);
                let embedded = probe_embedded_subtitles(path, bin);
                if let Ok(mut slot) = results[i].lock() {
                    *slot = Some((duration, embedded));
                }
            });
        }
    });

    results
        .into_iter()
        .map(|slot| slot.into_inner().ok().flatten().unwrap_or_default())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Build a standard 32-bit ISO BMFF box.
    fn make_box(box_type: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let total = (8 + payload.len()) as u32;
        let mut out = Vec::with_capacity(total as usize);
        out.extend_from_slice(&total.to_be_bytes());
        out.extend_from_slice(box_type);
        out.extend_from_slice(payload);
        out
    }

    /// Build a 64-bit extended-size (`size == 1`, 16-byte header) ISO BMFF box.
    fn make_box64(box_type: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let total = (16 + payload.len()) as u64;
        let mut out = Vec::with_capacity(total as usize);
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(box_type);
        out.extend_from_slice(&total.to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    /// Build a `size == 0` (to-EOF / end-of-container) ISO BMFF box.
    fn make_box_to_eof(box_type: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(box_type);
        out.extend_from_slice(payload);
        out
    }

    /// Build a version 0 `mvhd` payload (timescale + duration).
    fn mvhd_v0_payload(timescale: u32, duration: u32) -> Vec<u8> {
        let mut p = Vec::new();
        p.push(0); // version 0
        p.extend_from_slice(&[0u8; 3]); // flags
        p.extend_from_slice(&[0u8; 4]); // creation_time
        p.extend_from_slice(&[0u8; 4]); // modification_time
        p.extend_from_slice(&timescale.to_be_bytes());
        p.extend_from_slice(&duration.to_be_bytes());
        p
    }

    /// Build a version 1 `mvhd` payload (64-bit duration).
    fn mvhd_v1_payload(timescale: u32, duration: u64) -> Vec<u8> {
        let mut p = Vec::new();
        p.push(1); // version 1
        p.extend_from_slice(&[0u8; 3]); // flags
        p.extend_from_slice(&[0u8; 8]); // creation_time
        p.extend_from_slice(&[0u8; 8]); // modification_time
        p.extend_from_slice(&timescale.to_be_bytes());
        p.extend_from_slice(&duration.to_be_bytes());
        p
    }

    #[test]
    fn mp4_duration_parses_32bit_and_v1_mvhd() {
        let mut buf = make_box(b"ftyp", b"isom\0\0\0\0");
        let mvhd = make_box(b"mvhd", &mvhd_v0_payload(1000, 125_000));
        buf.extend_from_slice(&make_box(b"moov", &mvhd));

        let mut cursor = Cursor::new(&buf);
        assert_eq!(probe_mp4_duration_from_reader(&mut cursor, buf.len() as u64), Some(125));

        let mut buf_v1 = make_box(b"ftyp", b"isom\0\0\0\0");
        let mvhd_v1 = make_box(b"mvhd", &mvhd_v1_payload(90_000, 90_000 * 3600));
        buf_v1.extend_from_slice(&make_box(b"moov", &mvhd_v1));
        let mut cursor_v1 = Cursor::new(&buf_v1);
        assert_eq!(
            probe_mp4_duration_from_reader(&mut cursor_v1, buf_v1.len() as u64),
            Some(3600)
        );
    }

    #[test]
    fn mp4_duration_handles_64bit_extended_moov_and_child_boxes() {
        // Preceding 64-bit `mdat` box + 64-bit `moov` box (16-byte header)
        // containing a 64-bit `free` child box before a 64-bit `mvhd` box.
        let mut buf = make_box(b"ftyp", b"isom\0\0\0\0");
        buf.extend_from_slice(&make_box64(b"mdat", &[0u8; 32]));

        let mut moov_payload = make_box64(b"free", &[0u8; 12]);
        moov_payload.extend_from_slice(&make_box64(b"mvhd", &mvhd_v0_payload(600, 600 * 42)));
        buf.extend_from_slice(&make_box64(b"moov", &moov_payload));

        let mut cursor = Cursor::new(&buf);
        assert_eq!(probe_mp4_duration_from_reader(&mut cursor, buf.len() as u64), Some(42));
    }

    #[test]
    fn mp4_duration_handles_size_zero_to_eof_boxes() {
        // Both `moov` and inner `mvhd` use size == 0 (extends to end of container/file).
        let mut buf = make_box(b"ftyp", b"isom\0\0\0\0");
        let mvhd = make_box_to_eof(b"mvhd", &mvhd_v0_payload(1000, 95_000));
        buf.extend_from_slice(&make_box_to_eof(b"moov", &mvhd));

        let mut cursor = Cursor::new(&buf);
        assert_eq!(probe_mp4_duration_from_reader(&mut cursor, buf.len() as u64), Some(95));
    }

    #[test]
    fn mp4_duration_never_panics_on_corrupt_or_truncated_buffers() {
        for bad in [
            vec![],
            vec![0, 0, 0, 1], // truncated 64-bit header
            vec![0, 0, 0, 1, b'm', b'o', b'o', b'v', 0, 0, 0, 0, 0, 0, 0, 8], // largesize < 16
            vec![0, 0, 0, 1, b'f', b'r', b'e', b'e', 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF], // u64::MAX
            vec![0, 0, 0, 4, b'm', b'o', b'o', b'v'], // size < 8
        ] {
            let mut cursor = Cursor::new(&bad);
            assert_eq!(probe_mp4_duration_from_reader(&mut cursor, bad.len() as u64), None);
        }
    }

    #[test]
    fn probe_videos_preserves_order_and_handles_missing_and_unreadable_paths() {
        let dir = std::env::temp_dir().join("ckourse_test_probe_videos");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Create 12 entries (> MAX_PROBE_CONCURRENCY = 8) mixing valid synthetic
        // MP4s with distinct durations, a missing file, a directory, and garbage.
        let mut owned_paths: Vec<PathBuf> = Vec::new();
        let mut expected_durations: Vec<u64> = Vec::new();

        for idx in 0..10u64 {
            let secs = (idx + 1) * 10;
            let mut buf = make_box(b"ftyp", b"isom\0\0\0\0");
            let mvhd = make_box(b"mvhd", &mvhd_v0_payload(1000, (secs * 1000) as u32));
            buf.extend_from_slice(&make_box64(b"moov", &mvhd));
            let p = dir.join(format!("lesson_{idx:02}.mp4"));
            fs::write(&p, &buf).unwrap();
            owned_paths.push(p);
            expected_durations.push(secs);
        }

        // Missing file -> must not panic, returns (0, [])
        owned_paths.push(dir.join("does_not_exist.mp4"));
        expected_durations.push(0);

        // Directory path -> must not panic, returns (0, [])
        owned_paths.push(dir.clone());
        expected_durations.push(0);

        // Garbage MP4 -> must not panic, returns (0, [])
        let garbage = dir.join("corrupt.mp4");
        fs::write(&garbage, b"not an mp4 file").unwrap();
        owned_paths.push(garbage);
        expected_durations.push(0);

        let refs: Vec<&Path> = owned_paths.iter().map(PathBuf::as_path).collect();
        let results = probe_videos(&refs);

        assert_eq!(results.len(), expected_durations.len());
        for (i, ((dur, subs), &exp)) in results.iter().zip(expected_durations.iter()).enumerate() {
            assert_eq!(*dur, exp, "duration mismatch at index {i}");
            assert!(subs.is_empty(), "expected no embedded subs at index {i}");
        }

        assert!(probe_videos(&[]).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
