use std::fs;
use std::path::Path;
use crate::parser::find_bundled_bin;

/// Read a subtitle file and return its contents as WebVTT.
/// Supports: .vtt (passthrough), .srt (convert), .ass/.ssa (basic convert),
/// .sub (MicroDVD text format; VobSub .sub+.idx image subtitles are rejected),
/// and .sbv (YouTube).
/// Also supports virtual paths of the form `<video_path>#subtitle:<stream_index>`
/// for soft (embedded) subtitles extracted via ffmpeg.
pub fn read_as_vtt(path: &str) -> Result<String, String> {
    // Handle embedded subtitle virtual paths: "<video>#subtitle:<index>"
    if let Some((video_path, stream_idx)) = parse_embedded_subtitle_path(path) {
        return extract_embedded_subtitle(&video_path, stream_idx);
    }

    let p = Path::new(path);
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    // VobSub (.sub + .idx) is image-based; never feed it to a text converter.
    if ext == "sub" && has_sibling_idx(p) {
        return Err("Unsupported image-based VobSub subtitle (.sub + .idx)".to_string());
    }

    let raw = fs::read(p).map_err(|e| format!("Failed to read subtitle: {e}"))?;

    // Detect and decode UTF-16 (with or without BOM) before checking for binary
    // VobSub, because UTF-16 contains NUL bytes on every ASCII character.
    let decoded = if let Some(text) = try_decode_utf16(&raw) {
        text
    } else {
        if ext == "sub" && is_mpeg_ps_vobsub(&raw) {
            return Err("Unsupported binary VobSub subtitle (.sub)".to_string());
        }
        decode_utf8_or_latin1(&raw)
    };

    let content = decoded.strip_prefix('\u{FEFF}').unwrap_or(&decoded);

    match ext.as_str() {
        "vtt" => Ok(content.to_string()),
        "srt" => Ok(srt_to_vtt(content)),
        "ass" | "ssa" => Ok(ass_to_vtt(content)),
        "sub" => Ok(microdvd_to_vtt(content)),
        "sbv" => Ok(sbv_to_vtt(content)),
        _ => Err(format!("Unsupported subtitle format: .{ext}")),
    }
}

/// Convert subtitle bytes of unknown format (e.g. fetched from Google Drive) to
/// WebVTT, auto-detecting vtt/ass/microdvd/sbv/srt from the content (the source
/// gives us no reliable extension). Mirrors the conversions used by `read_as_vtt`.
pub fn convert_bytes_to_vtt(raw: &[u8]) -> Result<String, String> {
    let decoded = if let Some(text) = try_decode_utf16(raw) {
        text
    } else {
        if is_mpeg_ps_vobsub(raw) {
            return Err("Unsupported binary VobSub subtitle".to_string());
        }
        decode_utf8_or_latin1(raw)
    };

    let content = decoded.strip_prefix('\u{FEFF}').unwrap_or(&decoded);
    let trimmed = content.trim_start();
    if trimmed.starts_with("WEBVTT") {
        Ok(content.to_string())
    } else if content.contains("Dialogue:") {
        Ok(ass_to_vtt(content))
    } else if looks_like_microdvd(trimmed) {
        Ok(microdvd_to_vtt(content))
    } else if looks_like_sbv(trimmed) {
        Ok(sbv_to_vtt(content))
    } else {
        Ok(srt_to_vtt(content))
    }
}

/// True when a `.sub` file sits next to a VobSub `.idx` index of the same stem
/// (e.g. `Movie.sub` + `Movie.idx`).
fn has_sibling_idx(sub_path: &Path) -> bool {
    if sub_path.with_extension("idx").is_file() {
        return true;
    }
    let Some(stem) = sub_path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let Some(parent) = sub_path.parent() else {
        return false;
    };
    let Ok(entries) = fs::read_dir(parent) else {
        return false;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let ext_is_idx = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("idx"));
        let stem_matches = p
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case(stem));
        if ext_is_idx && stem_matches {
            return true;
        }
    }
    false
}

/// Detect VobSub binary `.sub` payloads by structure: MPEG-PS pack start code
/// `00 00 01 BA` at offset 0.
fn is_mpeg_ps_vobsub(raw: &[u8]) -> bool {
    raw.starts_with(&[0x00, 0x00, 0x01, 0xBA])
}

/// Detect and decode UTF-16LE / UTF-16BE (by BOM or by the even/odd NUL byte
/// pattern of BOM-less UTF-16 text). Returns `None` for non-UTF-16 inputs.
fn try_decode_utf16(raw: &[u8]) -> Option<String> {
    // 1. Explicit UTF-16 BOM
    if let Some(rest) = raw.strip_prefix(&[0xFF, 0xFE]) {
        return Some(decode_utf16_le(rest));
    }
    if let Some(rest) = raw.strip_prefix(&[0xFE, 0xFF]) {
        return Some(decode_utf16_be(rest));
    }

    // 2. BOM-less UTF-16 heuristic: even length >= 4 and a clear even/odd NUL
    //    pattern across the leading sample (subtitle timestamps/headers are ASCII).
    if raw.len() < 4 || !raw.len().is_multiple_of(2) {
        return None;
    }
    let sample_len = raw.len().min(512) & !1;
    let pairs = sample_len / 2;
    let mut even_nuls = 0usize;
    let mut odd_nuls = 0usize;
    let mut both_nuls = 0usize;

    for chunk in raw[..sample_len].chunks_exact(2) {
        match (chunk[0] == 0, chunk[1] == 0) {
            (true, true) => both_nuls += 1,
            (true, false) => even_nuls += 1,
            (false, true) => odd_nuls += 1,
            (false, false) => {}
        }
    }

    if both_nuls > 0 {
        return None;
    }

    if odd_nuls >= 2 && odd_nuls >= even_nuls.saturating_mul(4) && odd_nuls * 4 >= pairs {
        return Some(decode_utf16_le(raw));
    }
    if even_nuls >= 2 && even_nuls >= odd_nuls.saturating_mul(4) && even_nuls * 4 >= pairs {
        return Some(decode_utf16_be(raw));
    }

    None
}

fn decode_utf16_le(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

fn decode_utf16_be(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

/// Decode UTF-8 (stripping an optional UTF-8 BOM), falling back to Latin-1.
fn decode_utf8_or_latin1(raw: &[u8]) -> String {
    let bytes = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

fn looks_like_microdvd(trimmed: &str) -> bool {
    trimmed
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .is_some_and(|first| parse_microdvd_line(first).is_some())
}

fn looks_like_sbv(trimmed: &str) -> bool {
    trimmed
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .is_some_and(|first| parse_sbv_timestamp_line(first).is_some())
}

/// Parse a virtual embedded subtitle path like `<video>#subtitle:<index>`.
fn parse_embedded_subtitle_path(path: &str) -> Option<(String, u64)> {
    let sep = "#subtitle:";
    let pos = path.rfind(sep)?;
    let video_path = path[..pos].to_string();
    let index: u64 = path[pos + sep.len()..].parse().ok()?;
    Some((video_path, index))
}

/// Extract an embedded subtitle stream from a video file using ffmpeg and return it as WebVTT.
fn extract_embedded_subtitle(video_path: &str, stream_index: u64) -> Result<String, String> {
    let ffmpeg_bin = find_bundled_bin("ffmpeg")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ffmpeg".to_string());

    let mut cmd = std::process::Command::new(&ffmpeg_bin);
    cmd.args([
        "-v", "quiet",
        "-i", video_path,
        "-map", &format!("0:{}", stream_index),
        "-f", "webvtt",
        "pipe:1",
    ]);

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }

    let output = cmd.output().map_err(|e| format!("Failed to run ffmpeg: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffmpeg failed: {stderr}"));
    }

    String::from_utf8(output.stdout)
        .map_err(|e| format!("ffmpeg output is not valid UTF-8: {e}"))
}

/// Convert SRT to WebVTT.
/// SRT uses commas in timestamps (00:01:02,345), VTT uses dots (00:01:02.345).
fn srt_to_vtt(srt: &str) -> String {
    let mut vtt = String::from("WEBVTT\n\n");

    // Normalize line endings
    let content = srt.replace("\r\n", "\n").replace('\r', "\n");

    for block in content.split("\n\n") {
        let block = block.trim();
        if block.is_empty() {
            continue;
        }

        let lines: Vec<&str> = block.lines().collect();
        if lines.len() < 2 {
            continue;
        }

        // Find the timestamp line (contains " --> ")
        let ts_idx = lines.iter().position(|l| l.contains(" --> "));
        let Some(ts_idx) = ts_idx else {
            continue;
        };

        // Convert timestamp: replace commas with dots
        let timestamp = lines[ts_idx].replace(',', ".");
        vtt.push_str(&timestamp);
        vtt.push('\n');

        // Append all text lines after the timestamp, stripping HTML tags
        for line in &lines[ts_idx + 1..] {
            vtt.push_str(&strip_html_tags(line));
            vtt.push('\n');
        }
        vtt.push('\n');
    }

    vtt
}

/// Basic ASS/SSA to WebVTT conversion.
/// Extracts Dialogue lines, converts timestamps, strips formatting tags.
fn ass_to_vtt(ass: &str) -> String {
    let mut vtt = String::from("WEBVTT\n\n");

    for line in ass.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("Dialogue:") {
            continue;
        }

        // Dialogue: Layer,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text
        let after_prefix = &trimmed["Dialogue:".len()..].trim_start();
        let parts: Vec<&str> = after_prefix.splitn(10, ',').collect();
        if parts.len() < 10 {
            continue;
        }

        let start = ass_time_to_vtt(parts[1].trim());
        let end = ass_time_to_vtt(parts[2].trim());
        let text = parts[9]
            .replace("\\N", "\n")
            .replace("\\n", "\n");

        // Strip ASS override tags like {\b1}, {\an8}, etc.
        let clean = strip_ass_tags(&text);
        let clean = clean.trim();
        if clean.is_empty() {
            continue;
        }

        vtt.push_str(&format!("{start} --> {end}\n{clean}\n\n"));
    }

    vtt
}

/// Convert MicroDVD `.sub` (frame-based `{start}{end}text`) to WebVTT.
/// Assumes 23.976 fps unless the first line declares `{1}{1}fps` (or `{0}{0}fps`).
fn microdvd_to_vtt(sub: &str) -> String {
    const DEFAULT_FPS: f64 = 23.976;
    let mut fps = DEFAULT_FPS;
    let mut vtt = String::from("WEBVTT\n\n");
    let mut first_line = true;

    for raw_line in sub.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((start, end, text)) = parse_microdvd_line(line) else {
            continue;
        };

        if first_line {
            first_line = false;
            if start == end {
                if let Ok(declared) = text.trim().parse::<f64>() {
                    if declared.is_finite() && (1.0..=240.0).contains(&declared) {
                        fps = declared;
                        continue;
                    }
                }
            }
        }

        if end <= start {
            continue;
        }

        let clean = strip_ass_tags(&text.replace('|', "\n"));
        let clean = clean.trim();
        if clean.is_empty() {
            continue;
        }

        let start_ts = frame_to_vtt_time(start, fps);
        let end_ts = frame_to_vtt_time(end, fps);
        vtt.push_str(&format!("{start_ts} --> {end_ts}\n{clean}\n\n"));
    }

    vtt
}

fn parse_microdvd_line(line: &str) -> Option<(u64, u64, &str)> {
    let rest = line.strip_prefix('{')?;
    let end1 = rest.find('}')?;
    let start: u64 = rest[..end1].trim().parse().ok()?;
    let rest = rest[end1 + 1..].strip_prefix('{')?;
    let end2 = rest.find('}')?;
    let end: u64 = rest[..end2].trim().parse().ok()?;
    let text = &rest[end2 + 1..];
    Some((start, end, text))
}

fn frame_to_vtt_time(frame: u64, fps: f64) -> String {
    let total_ms = ((frame as f64 / fps) * 1000.0).round() as u64;
    let ms = total_ms % 1000;
    let total_secs = total_ms / 1000;
    let secs = total_secs % 60;
    let mins = (total_secs / 60) % 60;
    let hours = total_secs / 3600;
    format!("{hours:02}:{mins:02}:{secs:02}.{ms:03}")
}

/// Convert YouTube `.sbv` (`H:MM:SS.mmm,H:MM:SS.mmm\ntext`) to WebVTT.
fn sbv_to_vtt(sbv: &str) -> String {
    let mut vtt = String::from("WEBVTT\n\n");
    let content = sbv.replace("\r\n", "\n").replace('\r', "\n");

    for block in content.split("\n\n") {
        let block = block.trim();
        if block.is_empty() {
            continue;
        }
        let lines: Vec<&str> = block.lines().collect();
        if lines.len() < 2 {
            continue;
        }
        let Some((start, end)) = parse_sbv_timestamp_line(lines[0].trim()) else {
            continue;
        };

        vtt.push_str(&format!("{start} --> {end}\n"));
        for line in &lines[1..] {
            vtt.push_str(&strip_html_tags(line));
            vtt.push('\n');
        }
        vtt.push('\n');
    }

    vtt
}

fn parse_sbv_timestamp_line(line: &str) -> Option<(String, String)> {
    if line.contains(" --> ") {
        return None;
    }
    let (raw_start, raw_end) = line.split_once(',')?;
    let start = normalize_sbv_time(raw_start.trim())?;
    let end = normalize_sbv_time(raw_end.trim())?;
    Some((start, end))
}

fn normalize_sbv_time(ts: &str) -> Option<String> {
    let (hms, frac) = ts.split_once('.')?;
    if frac.is_empty() || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let parts: Vec<&str> = hms.split(':').collect();
    let (h, m, s): (u32, u32, u32) = match parts.as_slice() {
        [h, m, s] => (h.parse().ok()?, m.parse().ok()?, s.parse().ok()?),
        [m, s] => (0, m.parse().ok()?, s.parse().ok()?),
        _ => return None,
    };
    let ms = match frac.len() {
        1 => frac.parse::<u32>().ok()? * 100,
        2 => frac.parse::<u32>().ok()? * 10,
        3 => frac.parse::<u32>().ok()?,
        _ => frac[..3].parse::<u32>().ok()?,
    };
    Some(format!("{h:02}:{m:02}:{s:02}.{ms:03}"))
}

/// Convert ASS timestamp (H:MM:SS.cc) to VTT (HH:MM:SS.mmm)
fn ass_time_to_vtt(ts: &str) -> String {
    // ASS: 0:00:01.50 -> VTT: 00:00:01.500
    let parts: Vec<&str> = ts.splitn(2, '.').collect();
    let hms = parts[0];
    let centiseconds: u32 = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let milliseconds = centiseconds * 10;

    let hms_parts: Vec<&str> = hms.split(':').collect();
    if hms_parts.len() == 3 {
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            hms_parts[0].parse::<u32>().unwrap_or(0),
            hms_parts[1].parse::<u32>().unwrap_or(0),
            hms_parts[2].parse::<u32>().unwrap_or(0),
            milliseconds
        )
    } else {
        format!("00:00:00.{milliseconds:03}")
    }
}

/// Strip HTML tags commonly found in SRT files (<i>, <b>, <u>, <font>).
fn strip_html_tags(text: &str) -> String {
    let mut result = String::new();
    let mut in_tag = false;

    for ch in text.chars() {
        if ch == '<' {
            in_tag = true;
        } else if ch == '>' && in_tag {
            in_tag = false;
        } else if !in_tag {
            result.push(ch);
        }
    }

    result
}

/// Strip ASS/MicroDVD override tags like {\b1}, {\an8\pos(320,50)}, {y:i}, etc.
fn strip_ass_tags(text: &str) -> String {
    let mut result = String::new();
    let mut in_tag = false;

    for ch in text.chars() {
        if ch == '{' && !in_tag {
            in_tag = true;
        } else if ch == '}' && in_tag {
            in_tag = false;
        } else if !in_tag {
            result.push(ch);
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microdvd_converts_with_default_and_declared_fps() {
        // Explicit 25 fps header
        let sub_25 = "{1}{1}25.000\n{25}{75}Hello|World\n{100}{150}{y:i}Italic line\n";
        let vtt = microdvd_to_vtt(sub_25);
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(vtt.contains("00:00:01.000 --> 00:00:03.000\nHello\nWorld\n"));
        assert!(vtt.contains("00:00:04.000 --> 00:00:06.000\nItalic line\n"));
        assert!(!vtt.contains("25.000"));

        // Default 23.976 fps (24 frames ≈ 1.001s)
        let sub_default = "{0}{24}First line\n";
        let vtt_default = microdvd_to_vtt(sub_default);
        assert!(vtt_default.contains("00:00:00.000 --> 00:00:01.001\nFirst line\n"));
    }

    #[test]
    fn microdvd_and_sbv_autodetected_in_convert_bytes() {
        let microdvd = b"{1}{1}25\n{25}{50}From bytes\n";
        let vtt = convert_bytes_to_vtt(microdvd).unwrap();
        assert!(vtt.contains("00:00:01.000 --> 00:00:02.000\nFrom bytes\n"));

        let sbv = b"0:00:01.250,0:00:04.500\nLine one\nLine two\n\n0:01:02.5,0:01:05.00\nSecond cue\n";
        let vtt_sbv = convert_bytes_to_vtt(sbv).unwrap();
        assert!(vtt_sbv.contains("00:00:01.250 --> 00:00:04.500\nLine one\nLine two\n"));
        assert!(vtt_sbv.contains("00:01:02.500 --> 00:01:05.000\nSecond cue\n"));
    }

    #[test]
    fn vobsub_with_sibling_idx_or_binary_payload_is_rejected() {
        let dir = std::env::temp_dir().join("ckourse_test_vobsub_check");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Sibling .idx next to .sub -> rejected even if text
        let sub_with_idx = dir.join("01 Intro.sub");
        fs::write(&sub_with_idx, b"{0}{24}Should be skipped").unwrap();
        fs::write(dir.join("01 Intro.idx"), b"# VobSub index file").unwrap();
        let err = read_as_vtt(sub_with_idx.to_str().unwrap()).unwrap_err();
        assert!(err.contains("VobSub"), "unexpected error: {err}");

        // Binary MPEG-PS .sub without .idx -> rejected
        let bin_sub = dir.join("02 Binary.sub");
        fs::write(&bin_sub, [0x00, 0x00, 0x01, 0xBA, 0x44, 0x00, 0x04]).unwrap();
        let err_bin = read_as_vtt(bin_sub.to_str().unwrap()).unwrap_err();
        assert!(err_bin.contains("VobSub"), "unexpected error: {err_bin}");

        // Valid MicroDVD .sub without .idx -> succeeds
        let ok_sub = dir.join("03 MicroDVD.sub");
        fs::write(&ok_sub, b"{1}{1}25\n{25}{50}Works\n").unwrap();
        let vtt = read_as_vtt(ok_sub.to_str().unwrap()).unwrap();
        assert!(vtt.contains("00:00:01.000 --> 00:00:02.000\nWorks\n"));

        // Valid YouTube .sbv -> succeeds
        let ok_sbv = dir.join("04 YouTube.sbv");
        fs::write(&ok_sbv, b"0:00:02.000,0:00:05.500\nHello YouTube\n").unwrap();
        let vtt_sbv = read_as_vtt(ok_sbv.to_str().unwrap()).unwrap();
        assert!(vtt_sbv.contains("00:00:02.000 --> 00:00:05.500\nHello YouTube\n"));

        // MPEG-PS pack header rejected in convert_bytes_to_vtt too
        let err_bytes = convert_bytes_to_vtt(&[0x00, 0x00, 0x01, 0xBA, 0x44, 0x00, 0x04]).unwrap_err();
        assert!(err_bytes.contains("VobSub"), "unexpected error: {err_bytes}");

        let _ = fs::remove_dir_all(&dir);
    }

    fn encode_utf16_le(s: &str, with_bom: bool) -> Vec<u8> {
        let mut out = Vec::new();
        if with_bom {
            out.extend_from_slice(&[0xFF, 0xFE]);
        }
        for u in s.encode_utf16() {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    }

    fn encode_utf16_be(s: &str, with_bom: bool) -> Vec<u8> {
        let mut out = Vec::new();
        if with_bom {
            out.extend_from_slice(&[0xFE, 0xFF]);
        }
        for u in s.encode_utf16() {
            out.extend_from_slice(&u.to_be_bytes());
        }
        out
    }

    fn encode_utf8_bom(s: &str) -> Vec<u8> {
        let mut out = vec![0xEF, 0xBB, 0xBF];
        out.extend_from_slice(s.as_bytes());
        out
    }

    #[test]
    fn utf16_microdvd_sub_with_and_without_bom_succeeds() {
        let dir = std::env::temp_dir().join("ckourse_test_utf16_sub");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let text = "{0}{24}Hello Café\n";
        for (name, bytes) in [
            ("le_nobom.sub", encode_utf16_le(text, false)),
            ("le_bom.sub", encode_utf16_le(text, true)),
            ("be_nobom.sub", encode_utf16_be(text, false)),
            ("be_bom.sub", encode_utf16_be(text, true)),
            ("utf8_bom.sub", encode_utf8_bom(text)),
        ] {
            let p = dir.join(name);
            fs::write(&p, &bytes).unwrap();
            let vtt_file = read_as_vtt(p.to_str().unwrap())
                .unwrap_or_else(|e| panic!("{name} read_as_vtt failed: {e}"));
            assert!(
                vtt_file.contains("00:00:00.000 --> 00:00:01.001\nHello Café\n"),
                "{name}: got {vtt_file:?}"
            );

            let vtt_bytes = convert_bytes_to_vtt(&bytes)
                .unwrap_or_else(|e| panic!("{name} convert_bytes_to_vtt failed: {e}"));
            assert!(
                vtt_bytes.contains("00:00:00.000 --> 00:00:01.001\nHello Café\n"),
                "{name} bytes: got {vtt_bytes:?}"
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn utf16_and_utf8_bom_decoded_for_srt_vtt_and_sbv() {
        let dir = std::env::temp_dir().join("ckourse_test_utf16_formats");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let srt = "1\r\n00:00:01,000 --> 00:00:03,500\r\nWindows UTF-16 日本語\r\n";
        let vtt = "WEBVTT\r\n\r\n00:00:01.000 --> 00:00:03.500\r\nWebVTT line\r\n";
        let sbv = "0:00:01.250,0:00:04.500\r\nYouTube SBV\r\n";

        let cases: &[(&str, Vec<u8>, &str)] = &[
            ("win_le.srt", encode_utf16_le(srt, true), "00:00:01.000 --> 00:00:03.500\nWindows UTF-16 日本語\n"),
            ("win_le_nobom.srt", encode_utf16_le(srt, false), "00:00:01.000 --> 00:00:03.500\nWindows UTF-16 日本語\n"),
            ("win_be.srt", encode_utf16_be(srt, true), "00:00:01.000 --> 00:00:03.500\nWindows UTF-16 日本語\n"),
            ("win_utf8_bom.srt", encode_utf8_bom(srt), "00:00:01.000 --> 00:00:03.500\nWindows UTF-16 日本語\n"),
            ("win_le.vtt", encode_utf16_le(vtt, true), "WEBVTT"),
            ("win_be_nobom.vtt", encode_utf16_be(vtt, false), "WEBVTT"),
            ("win_utf8_bom.vtt", encode_utf8_bom(vtt), "WEBVTT"),
            ("win_le.sbv", encode_utf16_le(sbv, true), "00:00:01.250 --> 00:00:04.500\nYouTube SBV\n"),
            ("win_be_nobom.sbv", encode_utf16_be(sbv, false), "00:00:01.250 --> 00:00:04.500\nYouTube SBV\n"),
            ("win_utf8_bom.sbv", encode_utf8_bom(sbv), "00:00:01.250 --> 00:00:04.500\nYouTube SBV\n"),
        ];

        for (name, bytes, needle) in cases {
            let p = dir.join(name);
            fs::write(&p, bytes).unwrap();
            let out_file = read_as_vtt(p.to_str().unwrap())
                .unwrap_or_else(|e| panic!("{name} read_as_vtt failed: {e}"));
            assert!(!out_file.starts_with('\u{FEFF}'), "{name} kept BOM");
            assert!(out_file.contains(needle), "{name} file: got {out_file:?}");

            let out_bytes = convert_bytes_to_vtt(bytes)
                .unwrap_or_else(|e| panic!("{name} convert_bytes_to_vtt failed: {e}"));
            assert!(!out_bytes.starts_with('\u{FEFF}'), "{name} bytes kept BOM");
            assert!(out_bytes.contains(needle), "{name} bytes: got {out_bytes:?}");
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
