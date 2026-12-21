//! Subtitle file naming: base names, language parsing, and video matching.

use std::collections::HashMap;
use unicode_normalization::UnicodeNormalization;

use super::*;

/// Modifiers stripped from subtitle filenames (e.g. `Title.en.forced.srt`,
/// `Title.en-orig.vtt`, `Title.en.sdh.srt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubtitleModifier {
    Forced,
    Sdh,
    Cc,
    Hi,
    Auto,
    Default,
    Orig,
}

impl SubtitleModifier {
    fn label(self) -> Option<&'static str> {
        match self {
            SubtitleModifier::Forced => Some("Forced"),
            SubtitleModifier::Sdh => Some("SDH"),
            SubtitleModifier::Cc => Some("CC"),
            SubtitleModifier::Hi => Some("HI"),
            SubtitleModifier::Auto => Some("Auto"),
            // Player metadata flags — strip from base without cluttering the track label.
            SubtitleModifier::Default | SubtitleModifier::Orig => None,
        }
    }
}

/// Result of parsing a subtitle filename into its base video stem, display
/// language label (if any), and stripped modifier flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedSubtitleName {
    /// Base stem used to match against video base names (NFC-normalized).
    pub base: String,
    /// Human-readable language label with region/modifiers, e.g. `"English (US)"`,
    /// `"Portuguese (Brazil)"`, `"English (SDH)"`, or `None` when none detected.
    pub language: Option<String>,
    /// Modifiers stripped from the filename in left-to-right order.
    pub modifiers: Vec<SubtitleModifier>,
}

/// NFC + Unicode case-folded key for exact and parsed-base comparisons so
/// macOS NFD filenames (`e\u{0301}`) match NFC counterparts (`é`) regardless of case.
fn normalize_key(s: &str) -> String {
    s.nfc().collect::<String>().to_lowercase()
}

/// Strip a known subtitle extension from `filename` (case-insensitive),
/// returning the stem unchanged if no subtitle extension matched.
fn strip_subtitle_ext(filename: &str) -> &str {
    if let Some((stem, ext)) = filename.rsplit_once('.') {
        if is_subtitle(&ext.to_lowercase()) {
            return stem;
        }
    }
    filename
}

/// Look up a base language token (ISO 639-1, ISO 639-2/B+T, English name, or
/// native name; expects NFC lowercase input) and return its canonical English
/// name plus an optional default qualifier (e.g. `"brazilian"` -> `("Portuguese", Some("Brazil"))`).
fn lookup_base_language(token: &str) -> Option<(&'static str, Option<&'static str>)> {
    match token {
        // Major world languages & common course languages
        "en" | "eng" | "english" => Some(("English", None)),
        "es" | "spa" | "spanish" | "español" | "espanol" | "castellano" => Some(("Spanish", None)),
        "fr" | "fra" | "fre" | "french" | "français" | "francais" => Some(("French", None)),
        "de" | "deu" | "ger" | "german" | "deutsch" => Some(("German", None)),
        "pt" | "por" | "portuguese" | "português" | "portugues" => Some(("Portuguese", None)),
        "pob" | "pb" | "brazilian" | "brasileiro" => Some(("Portuguese", Some("Brazil"))),
        "it" | "ita" | "italian" | "italiano" => Some(("Italian", None)),
        "ru" | "rus" | "russian" | "русский" => Some(("Russian", None)),
        "ar" | "ara" | "arabic" | "العربية" | "عربي" => Some(("Arabic", None)),
        "zh" | "zho" | "chi" | "cmn" | "chinese" | "mandarin" | "中文" => Some(("Chinese", None)),
        "chs" | "简体中文" | "简体" | "中文简体" | "simplified chinese" | "chinese simplified" => {
            Some(("Chinese", Some("Simplified")))
        }
        "cht" | "繁體中文" | "繁体中文" | "繁體" | "中文繁體" | "traditional chinese" | "chinese traditional" => {
            Some(("Chinese", Some("Traditional")))
        }
        "yue" | "cantonese" | "粵語" | "粤语" => Some(("Cantonese", None)),
        "ja" | "jpn" | "japanese" | "日本語" => Some(("Japanese", None)),
        "ko" | "kor" | "korean" | "한국어" | "한국말" => Some(("Korean", None)),
        "tr" | "tur" | "turkish" | "türkçe" | "turkce" => Some(("Turkish", None)),
        "hi" | "hin" | "hindi" | "हिन्दी" | "हिंदी" => Some(("Hindi", None)),
        "nl" | "nld" | "dut" | "dutch" | "nederlands" => Some(("Dutch", None)),
        "sv" | "swe" | "swedish" | "svenska" => Some(("Swedish", None)),
        "no" | "nor" | "nb" | "nob" | "nn" | "nno" | "norwegian" | "norsk" => {
            Some(("Norwegian", None))
        }
        "da" | "dan" | "danish" | "dansk" => Some(("Danish", None)),
        "fi" | "fin" | "finnish" | "suomi" => Some(("Finnish", None)),
        "pl" | "pol" | "polish" | "polski" => Some(("Polish", None)),
        "th" | "tha" | "thai" | "ไทย" => Some(("Thai", None)),
        "vi" | "vie" | "vietnamese" | "tiếng việt" | "tieng viet" => Some(("Vietnamese", None)),
        "id" | "ind" | "indonesian" | "bahasa indonesia" => Some(("Indonesian", None)),
        "ms" | "msa" | "may" | "malay" | "bahasa melayu" => Some(("Malay", None)),
        "cs" | "ces" | "cze" | "czech" | "čeština" | "cestina" => Some(("Czech", None)),
        "hu" | "hun" | "hungarian" | "magyar" => Some(("Hungarian", None)),
        "ro" | "ron" | "rum" | "romanian" | "română" | "romana" => Some(("Romanian", None)),
        "el" | "ell" | "gre" | "greek" | "ελληνικά" => Some(("Greek", None)),
        "he" | "heb" | "iw" | "hebrew" | "עברית" => Some(("Hebrew", None)),
        "uk" | "ukr" | "ukrainian" | "українська" => Some(("Ukrainian", None)),
        "bg" | "bul" | "bulgarian" | "български" => Some(("Bulgarian", None)),
        "hr" | "hrv" | "croatian" | "hrvatski" => Some(("Croatian", None)),
        "sr" | "srp" | "serbian" | "српски" | "srpski" => Some(("Serbian", None)),
        "sk" | "slk" | "slo" | "slovak" | "slovenčina" | "slovencina" => Some(("Slovak", None)),
        "sl" | "slv" | "slovenian" | "slovenščina" | "slovenscina" => Some(("Slovenian", None)),
        "fa" | "fas" | "per" | "persian" | "farsi" | "فارسی" => Some(("Persian", None)),
        "ur" | "urd" | "urdu" | "اردو" => Some(("Urdu", None)),
        "bn" | "ben" | "bengali" | "bangla" | "বাংলা" => Some(("Bengali", None)),
        "ta" | "tam" | "tamil" | "தமிழ்" => Some(("Tamil", None)),
        "te" | "tel" | "telugu" | "తెలుగు" => Some(("Telugu", None)),
        "tl" | "tgl" | "fil" | "tagalog" | "filipino" => Some(("Filipino", None)),
        "ca" | "cat" | "catalan" | "català" => Some(("Catalan", None)),
        "et" | "est" | "estonian" | "eesti" => Some(("Estonian", None)),
        "lv" | "lav" | "latvian" | "latviešu" => Some(("Latvian", None)),
        "lt" | "lit" | "lithuanian" | "lietuvių" => Some(("Lithuanian", None)),
        "is" | "isl" | "ice" | "icelandic" | "íslenska" => Some(("Icelandic", None)),
        "ka" | "kat" | "geo" | "georgian" | "ქართული" => Some(("Georgian", None)),
        "hy" | "hye" | "arm" | "armenian" => Some(("Armenian", None)),
        "az" | "aze" | "azerbaijani" | "azərbaycan" => Some(("Azerbaijani", None)),
        "kk" | "kaz" | "kazakh" | "қазақ" => Some(("Kazakh", None)),
        "sw" | "swa" | "swahili" | "kiswahili" => Some(("Swahili", None)),
        "af" | "afr" | "afrikaans" => Some(("Afrikaans", None)),
        "sq" | "sqi" | "alb" | "albanian" | "shqip" => Some(("Albanian", None)),
        "eu" | "eus" | "baq" | "basque" | "euskara" => Some(("Basque", None)),
        "gl" | "glg" | "galician" | "galego" => Some(("Galician", None)),
        "ga" | "gle" | "irish" | "gaeilge" => Some(("Irish", None)),
        "cy" | "cym" | "wel" | "welsh" | "cymraeg" => Some(("Welsh", None)),
        "mk" | "mkd" | "mac" | "macedonian" => Some(("Macedonian", None)),
        "bs" | "bos" | "bosnian" | "bosanski" => Some(("Bosnian", None)),
        "be" | "bel" | "belarusian" => Some(("Belarusian", None)),
        "mn" | "mon" | "mongolian" => Some(("Mongolian", None)),
        "ne" | "nep" | "nepali" => Some(("Nepali", None)),
        "si" | "sin" | "sinhala" | "sinhalese" => Some(("Sinhala", None)),
        "my" | "mya" | "bur" | "burmese" => Some(("Burmese", None)),
        "km" | "khm" | "khmer" => Some(("Khmer", None)),
        "lo" | "lao" => Some(("Lao", None)),
        "pa" | "pan" | "punjabi" => Some(("Punjabi", None)),
        "mr" | "mar" | "marathi" => Some(("Marathi", None)),
        "gu" | "guj" | "gujarati" => Some(("Gujarati", None)),
        "kn" | "kan" | "kannada" => Some(("Kannada", None)),
        "ml" | "mal" | "malayalam" => Some(("Malayalam", None)),
        "uz" | "uzb" | "uzbek" => Some(("Uzbek", None)),
        "ku" | "kur" | "kurdish" => Some(("Kurdish", None)),
        "ps" | "pus" | "pashto" => Some(("Pashto", None)),
        "so" | "som" | "somali" => Some(("Somali", None)),
        "am" | "amh" | "amharic" => Some(("Amharic", None)),
        "la" | "lat" | "latin" => Some(("Latin", None)),
        "eo" | "epo" | "esperanto" => Some(("Esperanto", None)),
        "jv" | "jav" | "javanese" => Some(("Javanese", None)),
        "mt" | "mlt" | "maltese" => Some(("Maltese", None)),
        "ha" | "hau" | "hausa" => Some(("Hausa", None)),
        "yo" | "yor" | "yoruba" => Some(("Yoruba", None)),
        "zu" | "zul" | "zulu" => Some(("Zulu", None)),
        _ => None,
    }
}

/// Look up a BCP-47 script or region subtag (lowercase) for a given canonical
/// base language.
fn lookup_region_or_script(base_lang: &str, subtag: &str) -> Option<&'static str> {
    if base_lang == "Chinese" {
        return match subtag {
            "hans" | "cn" | "sg" | "chs" | "simplified" => Some("Simplified"),
            "hant" | "tw" | "hk" | "mo" | "cht" | "traditional" => Some("Traditional"),
            _ => None,
        };
    }

    match subtag {
        "us" => Some("US"),
        "gb" | "uk" => Some("UK"),
        "au" => Some("Australia"),
        "ca" => Some("Canada"),
        "nz" => Some("New Zealand"),
        "ie" => Some("Ireland"),
        "in" => Some("India"),
        "br" => Some("Brazil"),
        "pt" => Some("Portugal"),
        "es" => Some("Spain"),
        "mx" => Some("Mexico"),
        "ar" => Some("Argentina"),
        "co" => Some("Colombia"),
        "cl" => Some("Chile"),
        "pe" => Some("Peru"),
        "419" | "latam" => Some("Latin America"),
        "fr" => Some("France"),
        "be" => Some("Belgium"),
        "ch" => Some("Switzerland"),
        "de" => Some("Germany"),
        "at" => Some("Austria"),
        "nl" => Some("Netherlands"),
        "it" => Some("Italy"),
        "jp" => Some("Japan"),
        "kr" => Some("South Korea"),
        "ru" => Some("Russia"),
        "tr" => Some("Turkey"),
        "pl" => Some("Poland"),
        "se" => Some("Sweden"),
        "no" => Some("Norway"),
        "dk" => Some("Denmark"),
        "fi" => Some("Finland"),
        "cz" => Some("Czechia"),
        "hu" => Some("Hungary"),
        "ro" => Some("Romania"),
        "gr" => Some("Greece"),
        "il" => Some("Israel"),
        "sa" => Some("Saudi Arabia"),
        "eg" => Some("Egypt"),
        "ua" => Some("Ukraine"),
        "vn" => Some("Vietnam"),
        "th" => Some("Thailand"),
        "id" => Some("Indonesia"),
        "my" => Some("Malaysia"),
        "ph" => Some("Philippines"),
        "latn" => Some("Latin"),
        "cyrl" => Some("Cyrillic"),
        "hans" => Some("Simplified"),
        "hant" => Some("Traditional"),
        _ => None,
    }
}

fn lookup_modifier(token: &str) -> Option<SubtitleModifier> {
    match token {
        "forced" => Some(SubtitleModifier::Forced),
        "sdh" => Some(SubtitleModifier::Sdh),
        "cc" => Some(SubtitleModifier::Cc),
        "hi" => Some(SubtitleModifier::Hi),
        "default" => Some(SubtitleModifier::Default),
        "auto" | "auto-generated" | "auto_generated" | "autogenerated" => {
            Some(SubtitleModifier::Auto)
        }
        "orig" => Some(SubtitleModifier::Orig),
        _ => None,
    }
}

/// Format a base language, optional region/script qualifier, and modifiers into
/// the canonical display label, e.g. `"English (US) (SDH)"`, `"Chinese (Simplified)"`.
fn format_language_label(
    base: &str,
    qualifier: Option<&str>,
    modifiers: &[SubtitleModifier],
) -> String {
    let mut out = match qualifier {
        Some(q) => format!("{base} ({q})"),
        None => base.to_string(),
    };
    let mut seen_labels: Vec<&str> = Vec::new();
    for m in modifiers {
        if let Some(lbl) = m.label() {
            if !seen_labels.contains(&lbl) {
                seen_labels.push(lbl);
                out.push_str(" (");
                out.push_str(lbl);
                out.push(')');
            }
        }
    }
    out
}

/// Try to parse a standalone language tag (possibly with region/script and/or
/// modifiers joined by `-`, `_`, or `.`, e.g. `"en-US"`, `"zh-Hans-CN"`,
/// `"pt_BR"`, `"es-419"`, `"en-orig"`, `"en.forced"`, `"English"`).
fn parse_language_spec(spec: &str) -> Option<(&'static str, Option<&'static str>, Vec<SubtitleModifier>)> {
    let norm = normalize_key(spec.trim());
    if norm.is_empty() {
        return None;
    }

    // Direct match first (handles multi-word names like "simplified chinese",
    // "bahasa indonesia", "tiếng việt").
    if let Some((base, qual)) = lookup_base_language(&norm) {
        return Some((base, qual, Vec::new()));
    }

    // Collapse "auto-generated" / "auto_generated" before splitting on '-' / '_' / '.'.
    let normalized_mod = norm
        .replace("auto-generated", "autogenerated")
        .replace("auto_generated", "autogenerated");

    let parts: Vec<&str> = normalized_mod
        .split(['-', '_', '.'])
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return None;
    }

    // Try 2-word base language first (e.g. "latin-america" won't match,
    // "bahasa-indonesia" will).
    let (base, mut qual, mut idx) = if parts.len() >= 2 {
        let joined = format!("{} {}", parts[0], parts[1]);
        if let Some((b, q)) = lookup_base_language(&joined) {
            (b, q, 2)
        } else if let Some((b, q)) = lookup_base_language(parts[0]) {
            (b, q, 1)
        } else {
            return None;
        }
    } else if let Some((b, q)) = lookup_base_language(parts[0]) {
        (b, q, 1)
    } else {
        return None;
    };

    let mut mods: Vec<SubtitleModifier> = Vec::new();
    while idx < parts.len() {
        let part = parts[idx];
        // For "zh-Hans-CN", accept script then redundant region without failing.
        if let Some(q) = lookup_region_or_script(base, part) {
            if qual.is_none() || qual == Some(q) {
                qual = Some(q);
                idx += 1;
                continue;
            }
            // Different second region (e.g. zh-Hans-HK): keep first script qualifier.
            if base == "Chinese" {
                idx += 1;
                continue;
            }
            return None;
        }
        if let Some(m) = lookup_modifier(part) {
            mods.push(m);
            idx += 1;
            continue;
        }
        return None;
    }

    Some((base, qual, mods))
}

/// Parse the contents of a trailing `(...)` or `[...]` group, such as
/// `(English)`, `[en]`, `[pt-BR]`, `(English - Auto-generated)`, `(CC)`, `[SDH]`.
enum WrappedTag {
    ModifiersOnly(Vec<SubtitleModifier>),
    Language(&'static str, Option<&'static str>, Vec<SubtitleModifier>),
}

fn parse_wrapped_tag(inner: &str, allow_language: bool) -> Option<WrappedTag> {
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return None;
    }
    let norm = normalize_key(trimmed);

    // Pure single modifier like (CC), [SDH], (Forced), (Auto-generated)
    if let Some(m) = lookup_modifier(&norm) {
        return Some(WrappedTag::ModifiersOnly(vec![m]));
    }

    if !allow_language {
        // Still allow multiple modifiers like (SDH, Forced)
        let norm_mod = norm
            .replace("auto-generated", "autogenerated")
            .replace("auto_generated", "autogenerated");
        let tokens: Vec<&str> = norm_mod
            .split([',', '-', '_', '.', ' '])
            .filter(|s| !s.is_empty())
            .collect();
        if !tokens.is_empty() && tokens.iter().all(|t| lookup_modifier(t).is_some()) {
            let mods = tokens.iter().filter_map(|t| lookup_modifier(t)).collect();
            return Some(WrappedTag::ModifiersOnly(mods));
        }
        return None;
    }

    // Whole inner text as a language spec (e.g. "English", "en-US", "pt-BR",
    // "Chinese - Simplified", "English - Auto-generated", "Español")
    if let Some((b, q, m)) = parse_language_spec(&norm) {
        return Some(WrappedTag::Language(b, q, m));
    }

    // Handle space/comma/hyphen-separated inside brackets: e.g. "English - Auto-generated",
    // "English, Forced", "Spanish (Latin America)" -> wait no nested parens,
    // "Spanish - Latin America", "Chinese - Simplified".
    let norm_mod = norm
        .replace("auto-generated", "autogenerated")
        .replace("auto_generated", "autogenerated")
        .replace("latin america", "latam");
    let parts: Vec<&str> = norm_mod
        .split([',', '-', '_', '.'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() >= 2 {
        if let Some((base, mut qual, mut mods)) = parse_language_spec(parts[0]) {
            let mut ok = true;
            for &part in &parts[1..] {
                if let Some(q) = lookup_region_or_script(base, part) {
                    if qual.is_none() || qual == Some(q) {
                        qual = Some(q);
                    } else {
                        ok = false;
                        break;
                    }
                } else if let Some(m) = lookup_modifier(part) {
                    mods.push(m);
                } else {
                    ok = false;
                    break;
                }
            }
            if ok {
                return Some(WrappedTag::Language(base, qual, mods));
            }
        }
    }

    None
}

/// Try to split `s` into `(prefix, tail)` at the last separator `.`, `_`, or `-`
/// (allowing optional spaces around `-`, e.g. `"01 Intro - English"`).
fn rsplit_token(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut i = bytes.len();
    while i > 0 {
        i -= 1;
        let b = bytes[i];
        if b == b'.' || b == b'_' || b == b'-' {
            let tail = s[i + 1..].trim();
            if tail.is_empty() {
                return None;
            }
            let prefix = if b == b'-' {
                s[..i].trim_end()
            } else {
                &s[..i]
            };
            return Some((prefix, tail));
        }
        // Only scan the last whitespace-free token unless preceded by ` - `
        if b == b' ' {
            let before = s[..i].trim_end();
            if let Some(stripped) = before.strip_suffix('-') {
                let tail = s[i + 1..].trim();
                if !tail.is_empty() {
                    return Some((stripped.trim_end(), tail));
                }
            }
            return None;
        }
    }
    None
}

/// Try to peel a 2- or 3-segment BCP-47 language tag (joined by `-` or `_`, e.g.
/// `en-US`, `en_GB`, `pt-BR`, `zh-Hans`, `zh-Hans-CN`, `es-419`) from the end of `s`.
/// Must be preceded by `.`, `_`, `-`, or start-of-string.
fn peel_trailing_bcp47(s: &str) -> Option<(&str, &'static str, Option<&'static str>, Vec<SubtitleModifier>)> {
    // Try 3 segments first (e.g. zh-Hans-CN), then 2 segments (e.g. en-US, pt_BR).
    for segs in [3usize, 2usize] {
        // Walk backwards across `segs` segments separated by '-' or '_'.
        let mut cut = s.len();
        let mut ok = true;
        for step in 0..segs {
            let slice = &s[..cut];
            let sep_pos = slice.rfind(['-', '_', '.', ' ']);
            match sep_pos {
                Some(pos) => {
                    let sep = slice.as_bytes()[pos];
                    if step + 1 < segs {
                        // Internal BCP-47 joiner must be '-' or '_'
                        if sep != b'-' && sep != b'_' {
                            ok = false;
                            break;
                        }
                        cut = pos;
                    } else {
                        // Outer boundary before the BCP-47 tag must be '.', '_', '-'
                        // (or " - ").
                        if sep == b'.' || sep == b'_' || sep == b'-' {
                            let tag = &s[pos + 1..];
                            let prefix = if sep == b'-' {
                                s[..pos].trim_end()
                            } else {
                                &s[..pos]
                            };
                            if let Some((b, q, m)) = parse_language_spec(tag) {
                                // Require a qualifier or modifier so we actually matched a compound tag
                                if q.is_some() || !m.is_empty() {
                                    return Some((prefix, b, q, m));
                                }
                            }
                        } else if sep == b' ' {
                            let before = s[..pos].trim_end();
                            if let Some(stripped) = before.strip_suffix('-') {
                                let tag = &s[pos + 1..];
                                if let Some((b, q, m)) = parse_language_spec(tag) {
                                    if q.is_some() || !m.is_empty() {
                                        return Some((stripped.trim_end(), b, q, m));
                                    }
                                }
                            }
                        }
                        ok = false;
                    }
                }
                None => {
                    if step + 1 == segs {
                        // Entire string `s` is the compound BCP-47 tag (e.g. "en-US.srt")
                        if let Some((b, q, m)) = parse_language_spec(s) {
                            if q.is_some() || !m.is_empty() {
                                return Some(("", b, q, m));
                            }
                        }
                    }
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
    }
    None
}

/// Parse a subtitle filename into its base video stem, normalized language
/// label, and stripped modifiers.
///
/// Examples:
/// - `"001 Intro_en.srt"` -> base `"001 Intro"`, language `Some("English")`
/// - `"Title [dQw4w9WgXcQ].en-orig.vtt"` -> base `"Title [dQw4w9WgXcQ]"`, language `Some("English")`
/// - `"Intro.mp4.en.srt"` -> base `"Intro"`, language `Some("English")`
/// - `"Intro.mp4.srt"` -> base `"Intro"`, language `None`
/// - `"Lecture 1.2.srt"` -> base `"Lecture 1.2"`, language `None`
/// - `"Node.js.srt"` -> base `"Node.js"`, language `None`
/// - `"01.Go.srt"` -> base `"01.Go"`, language `None`
pub(crate) fn parse_subtitle_name(filename: &str) -> ParsedSubtitleName {
    let nfc: String = filename.nfc().collect();
    let stem = strip_subtitle_ext(&nfc);
    let mut cur = stem;

    let mut found_lang: Option<(&'static str, Option<&'static str>)> = None;
    // Modifiers collected right-to-left; reversed before formatting.
    let mut mods_rev: Vec<SubtitleModifier> = Vec::new();
    // Track whether `hi` was stripped as a modifier before any language was
    // found; if no language is found, `hi` is promoted to Hindi.
    let mut saw_ambiguous_hi = false;

    loop {
        let trimmed = cur.trim_end();
        if trimmed.is_empty() {
            break;
        }

        // 1. Trailing wrapped group: `(English)`, `[en]`, `(CC)`, `[pt-BR]`, etc.
        if let Some(last_ch) = trimmed.chars().last() {
            if last_ch == ')' || last_ch == ']' {
                let open_ch = if last_ch == ')' { '(' } else { '[' };
                if let Some(open_idx) = trimmed.rfind(open_ch) {
                    let inner = &trimmed[open_idx + 1..trimmed.len() - 1];
                    if let Some(parsed_group) = parse_wrapped_tag(inner, found_lang.is_none()) {
                        match parsed_group {
                            WrappedTag::ModifiersOnly(ms) => {
                                for m in ms.into_iter().rev() {
                                    if m == SubtitleModifier::Hi && found_lang.is_none() {
                                        saw_ambiguous_hi = true;
                                    }
                                    mods_rev.push(m);
                                }
                            }
                            WrappedTag::Language(b, q, ms) => {
                                found_lang = Some((b, q));
                                for m in ms.into_iter().rev() {
                                    mods_rev.push(m);
                                }
                            }
                        }
                        cur = trimmed[..open_idx]
                            .trim_end()
                            .trim_end_matches(['.', '_', '-'])
                            .trim_end();
                        continue;
                    }
                }
            }
        }

        // 2. Trailing `auto-generated` / `auto_generated` (compound modifier).
        let lower_cur = trimmed.to_lowercase();
        if lower_cur.ends_with("auto-generated") || lower_cur.ends_with("auto_generated") {
            let suffix_len = "auto-generated".len();
            let prefix = &trimmed[..trimmed.len() - suffix_len];
            if prefix.is_empty() {
                mods_rev.push(SubtitleModifier::Auto);
                cur = "";
                continue;
            }
            if let Some(sep) = prefix.chars().last() {
                if matches!(sep, '.' | '_' | '-') {
                    mods_rev.push(SubtitleModifier::Auto);
                    let rest = &prefix[..prefix.len() - sep.len_utf8()];
                    cur = if sep == '-' { rest.trim_end() } else { rest };
                    continue;
                } else if sep == ' ' {
                    let before_sp = prefix.trim_end();
                    if let Some(rest) = before_sp.strip_suffix('-') {
                        mods_rev.push(SubtitleModifier::Auto);
                        cur = rest.trim_end();
                        continue;
                    }
                }
            }
        }

        // 3. Compound BCP-47 tag (e.g. `en-US`, `en_GB`, `pt-BR`, `zh-Hans`,
        //    `zh-Hans-CN`, `es-419`, `hi-IN`) — checked before single tokens so
        //    `hi-IN` isn't misread as modifier `hi`.
        if found_lang.is_none() {
            if let Some((prefix, b, q, ms)) = peel_trailing_bcp47(trimmed) {
                found_lang = Some((b, q));
                for m in ms.into_iter().rev() {
                    mods_rev.push(m);
                }
                cur = prefix;
                continue;
            }
        }

        // 4. Single trailing token separated by `.`, `_`, or `-`.
        if let Some((prefix, tail)) = rsplit_token(trimmed) {
            let tail_lower = tail.to_lowercase();
            if let Some(m) = lookup_modifier(&tail_lower) {
                if m == SubtitleModifier::Hi && found_lang.is_none() {
                    saw_ambiguous_hi = true;
                }
                mods_rev.push(m);
                cur = prefix;
                continue;
            }
            if found_lang.is_none() {
                if let Some((b, q)) = lookup_base_language(&tail_lower) {
                    found_lang = Some((b, q));
                    cur = prefix;
                    continue;
                }
            }
        }

        // 5. Entire remaining stem is a language or modifier (e.g. `English.srt`,
        //    `en.srt`, `pt-BR.srt`, `es.forced.srt`).
        if found_lang.is_none() {
            if let Some((b, q, ms)) = parse_language_spec(trimmed) {
                found_lang = Some((b, q));
                for m in ms.into_iter().rev() {
                    mods_rev.push(m);
                }
                cur = "";
                continue;
            }
        }

        break;
    }

    // Strip an optional leftover media extension (e.g. `Intro.mp4.en.srt` -> `Intro`,
    // `Intro.mp4.srt` -> `Intro`).
    let cur = cur.trim_end();
    let final_base = if let Some((before_ext, maybe_ext)) = cur.rsplit_once('.') {
        let ext_lower = maybe_ext.to_lowercase();
        if !before_ext.is_empty() && (is_video(&ext_lower) || is_audio(&ext_lower)) {
            before_ext
        } else {
            cur
        }
    } else {
        cur
    };

    mods_rev.reverse();

    // Disambiguate `hi`: if no other language was found, `hi` means Hindi,
    // not the Hearing-Impaired modifier.
    if found_lang.is_none() && saw_ambiguous_hi {
        found_lang = Some(("Hindi", None));
        if let Some(pos) = mods_rev.iter().position(|&m| m == SubtitleModifier::Hi) {
            mods_rev.remove(pos);
        }
    }

    let language = found_lang.map(|(b, q)| format_language_label(b, q, &mods_rev));

    ParsedSubtitleName {
        base: final_base.to_string(),
        language,
        modifiers: mods_rev,
    }
}

/// Extract a language label from a subtitle subfolder hint like `"English"`,
/// `"es"`, `"Subtitles_Spanish"`, `"Subs (pt-BR)"`, `"zh-Hans"`.
pub(crate) fn language_from_folder_hint(hint: &str) -> Option<String> {
    let trimmed = hint.trim();
    if trimmed.is_empty() {
        return None;
    }
    let nfc: String = trimmed.nfc().collect();

    // Direct match first (e.g. "English", "es", "pt-BR", "zh-Hans", "Español")
    if let Some((b, q, m)) = parse_language_spec(&nfc) {
        return Some(format_language_label(b, q, &m));
    }

    // Try peeling a trailing language token or wrapped tag from names like
    // "Subtitles_Spanish", "Subs - French", "Subtitles (zh-CN)", "Subs_pt-BR".
    let parsed = parse_subtitle_name(&nfc);
    if parsed.language.is_some() {
        return parsed.language;
    }

    // Also handle prefix-first forms like "Spanish Subtitles", "English Subs"
    let lower = nfc.to_lowercase();
    let folder_words = [
        "subtitles",
        "subtitle",
        "captions",
        "caption",
        "subs",
        "sub",
        "transcripts",
        "transcript",
        "srt",
        "vtt",
    ];
    for word in &folder_words {
        if let Some(rest) = lower.strip_suffix(word) {
            let candidate = rest.trim_end_matches([' ', '_', '-', '.']);
            if let Some((b, q, m)) = parse_language_spec(candidate) {
                return Some(format_language_label(b, q, &m));
            }
        }
        if let Some(rest) = lower.strip_prefix(word) {
            let candidate = rest.trim_start_matches([' ', '_', '-', '.']);
            if let Some((b, q, m)) = parse_language_spec(candidate) {
                return Some(format_language_label(b, q, &m));
            }
        }
    }

    None
}

// --- Legacy helpers kept for callers not yet on CONTRACT API ---

pub(crate) fn subtitle_base_name(filename: &str) -> String {
    let parsed = parse_subtitle_name(filename);
    if parsed.base.is_empty() {
        strip_subtitle_ext(filename).to_string()
    } else {
        parsed.base
    }
}

pub(crate) fn extract_subtitle_language(subtitle_name: &str, video_base: &str) -> Option<String> {
    let raw_stem = strip_subtitle_ext(subtitle_name);
    // Exact stem match (case- and NFC-insensitive): no language in filename.
    if normalize_key(raw_stem) == normalize_key(video_base) {
        return None;
    }
    parse_subtitle_name(subtitle_name).language
}

/// Normalize a language code, BCP-47 tag, or native/English language name to a
/// clean display label (e.g. `"en-US"` -> `"English (US)"`, `"pt-BR"` ->
/// `"Portuguese (Brazil)"`, `"zh-Hans"` -> `"Chinese (Simplified)"`,
/// `"es-419"` -> `"Spanish (Latin America)"`, `"en.forced"` -> `"English (Forced)"`).
///
/// Unknown tokens are returned verbatim (trimmed) — never title-cased into junk
/// like `"Mp4"`.
pub fn normalize_language(code: &str) -> String {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some((base, qual, mods)) = parse_language_spec(trimmed) {
        return format_language_label(base, qual, &mods);
    }
    // Also handle wrapped modifier form like "English (Forced)" or "en (SDH)"
    if let Some(WrappedTag::Language(base, qual, mods)) = parse_wrapped_tag(trimmed, true) {
        return format_language_label(base, qual, &mods);
    }
    trimmed.to_string()
}

// =====================================================================
// CONTRACT API — the structure code in mod.rs calls only these. Keep the
// signatures stable; change the internals freely.
// =====================================================================

/// A subtitle file offered for matching.
pub(crate) struct SubtitleFile<'a> {
    /// File name, e.g. "001 Intro.en.srt".
    pub name: &'a str,
    /// Name of the folder it sits in when that folder says something about it
    /// (e.g. "English" in "Subtitles/English/01.srt"); None otherwise.
    pub folder_hint: Option<&'a str>,
}

/// One subtitle attached to one lesson.
pub(crate) struct SubtitleMatch {
    /// Index into the `subtitles` slice given to `match_subtitles`.
    pub sub_index: usize,
    pub language: Option<String>,
    /// Matched by position only (uncertain).
    pub positional: bool,
}

/// Attach subtitle files to lesson videos. `video_names` are in lesson order;
/// the result has one entry per video.
///
/// Matching runs in four tiers so stronger matches always take precedence and
/// each subtitle file is assigned to at most one video:
/// 1. Exact stem match after NFC + case folding (`Node.js.mp4` <-> `Node.js.srt`).
/// 2. Parsed-base match after stripping modifiers, language, and leftover video ext.
/// 3. Unique sequence-number match (`001 Intro.mp4` <-> `001.en.srt` when only
///    one video carries number 1).
/// 4. Positional fallback ONLY when counts match and NO video matched in tiers 1–3.
pub(crate) fn match_subtitles(
    video_names: &[&str],
    subtitles: &[SubtitleFile],
) -> Vec<Vec<SubtitleMatch>> {
    let mut results: Vec<Vec<SubtitleMatch>> =
        (0..video_names.len()).map(|_| Vec::new()).collect();
    if video_names.is_empty() || subtitles.is_empty() {
        return results;
    }

    let video_stems_norm: Vec<String> = video_names
        .iter()
        .map(|v| normalize_key(&video_base_name(v)))
        .collect();

    let video_seq_nums: Vec<Option<u32>> = video_names
        .iter()
        .map(|v| extract_leading_number(v).or_else(|| extract_embedded_number(v)))
        .collect();
    let mut video_seq_counts: HashMap<u32, usize> = HashMap::new();
    for &seq in &video_seq_nums {
        if let Some(n) = seq {
            *video_seq_counts.entry(n).or_insert(0) += 1;
        }
    }

    let raw_stems_norm: Vec<String> = subtitles
        .iter()
        .map(|s| normalize_key(strip_subtitle_ext(s.name)))
        .collect();
    let parsed_subs: Vec<ParsedSubtitleName> = subtitles
        .iter()
        .map(|s| parse_subtitle_name(s.name))
        .collect();
    let parsed_bases_norm: Vec<String> = parsed_subs
        .iter()
        .map(|p| normalize_key(&p.base))
        .collect();
    let folder_langs: Vec<Option<String>> = subtitles
        .iter()
        .map(|s| s.folder_hint.and_then(language_from_folder_hint))
        .collect();

    let mut assigned = vec![false; subtitles.len()];

    // Tier (a): exact stem match after NFC + case folding.
    // Because the entire raw stem matched the video stem, no language was
    // encoded in the filename; fall back to `folder_hint` only.
    for (v, v_stem) in video_stems_norm.iter().enumerate() {
        for s in 0..subtitles.len() {
            if !assigned[s] && &raw_stems_norm[s] == v_stem {
                assigned[s] = true;
                results[v].push(SubtitleMatch {
                    sub_index: s,
                    language: folder_langs[s].clone(),
                    positional: false,
                });
            }
        }
    }

    // Tier (b): parsed-base match (after stripping modifiers, language, leftover video ext).
    for (v, v_stem) in video_stems_norm.iter().enumerate() {
        for s in 0..subtitles.len() {
            if !assigned[s] && !parsed_bases_norm[s].is_empty() && &parsed_bases_norm[s] == v_stem {
                assigned[s] = true;
                let language = parsed_subs[s]
                    .language
                    .clone()
                    .or_else(|| folder_langs[s].clone());
                results[v].push(SubtitleMatch {
                    sub_index: s,
                    language,
                    positional: false,
                });
            }
        }
    }

    // Tier (c): unique sequence-number match (`001 Intro.mp4` <-> `001.en.srt`
    // or `001 Welcome_en.srt` when only one video has sequence number 1).
    let sub_seq_nums: Vec<Option<u32>> = parsed_subs
        .iter()
        .enumerate()
        .map(|(s, p)| {
            let source = if p.base.is_empty() {
                strip_subtitle_ext(subtitles[s].name)
            } else {
                p.base.as_str()
            };
            extract_leading_number(source).or_else(|| extract_embedded_number(source))
        })
        .collect();

    for (v, &v_seq) in video_seq_nums.iter().enumerate() {
        let Some(num) = v_seq else { continue };
        if video_seq_counts.get(&num) != Some(&1) {
            continue;
        }
        for s in 0..subtitles.len() {
            if !assigned[s] && sub_seq_nums[s] == Some(num) {
                assigned[s] = true;
                let language = parsed_subs[s]
                    .language
                    .clone()
                    .or_else(|| folder_langs[s].clone());
                results[v].push(SubtitleMatch {
                    sub_index: s,
                    language,
                    positional: false,
                });
            }
        }
    }

    // Tier (d): positional fallback ONLY when counts match AND no video
    // received a tier (a)-(c) match.
    let any_matched = results.iter().any(|m| !m.is_empty());
    if !any_matched && subtitles.len() == video_names.len() {
        let has_numbers = has_sequence_numbers(video_names);
        let mut sorted: Vec<usize> = (0..subtitles.len()).collect();
        sorted.sort_by(|&a, &b| lesson_name_cmp(subtitles[a].name, subtitles[b].name, has_numbers));
        for (v, &s) in sorted.iter().enumerate() {
            assigned[s] = true;
            let language = parsed_subs[s]
                .language
                .clone()
                .or_else(|| folder_langs[s].clone());
            results[v].push(SubtitleMatch {
                sub_index: s,
                language,
                positional: true,
            });
        }
    }

    results
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub<'a>(name: &'a str) -> SubtitleFile<'a> {
        SubtitleFile {
            name,
            folder_hint: None,
        }
    }

    fn sub_hint<'a>(name: &'a str, hint: &'a str) -> SubtitleFile<'a> {
        SubtitleFile {
            name,
            folder_hint: Some(hint),
        }
    }

    // --- Item 1: Subtitle name parsing ---

    #[test]
    fn non_language_dot_segments_are_not_stripped() {
        for (file, expected_base) in [
            ("Lecture 1.2.srt", "Lecture 1.2"),
            ("Node.js.srt", "Node.js"),
            ("Python 3.12.srt", "Python 3.12"),
            ("01.Go.srt", "01.Go"),
            ("01.SQL.srt", "01.SQL"),
        ] {
            let p = parse_subtitle_name(file);
            assert_eq!(p.base, expected_base, "file: {file}");
            assert_eq!(p.language, None, "file: {file}");
        }
    }

    #[test]
    fn leftover_video_extension_stripped_without_bogus_language() {
        let p = parse_subtitle_name("Intro.mp4.srt");
        assert_eq!(p.base, "Intro");
        assert_eq!(p.language, None);

        let p2 = parse_subtitle_name("Intro.mp4.en.srt");
        assert_eq!(p2.base, "Intro");
        assert_eq!(p2.language.as_deref(), Some("English"));

        let p3 = parse_subtitle_name("01 Setup.mkv.pt-BR.sdh.vtt");
        assert_eq!(p3.base, "01 Setup");
        assert_eq!(p3.language.as_deref(), Some("Portuguese (Brazil) (SDH)"));
    }

    #[test]
    fn udemy_ytdlp_and_wrapped_subtitle_patterns() {
        // Udemy underscore separator
        let p = parse_subtitle_name("001 Intro_en.srt");
        assert_eq!(p.base, "001 Intro");
        assert_eq!(p.language.as_deref(), Some("English"));

        // yt-dlp with video id in brackets
        let p = parse_subtitle_name("Title [dQw4w9WgXcQ].en.vtt");
        assert_eq!(p.base, "Title [dQw4w9WgXcQ]");
        assert_eq!(p.language.as_deref(), Some("English"));

        // yt-dlp original track flag
        let p = parse_subtitle_name("Title [dQw4w9WgXcQ].en-orig.vtt");
        assert_eq!(p.base, "Title [dQw4w9WgXcQ]");
        assert_eq!(p.language.as_deref(), Some("English"));

        // Wrapped language & modifiers
        let p = parse_subtitle_name("01 Welcome (English).srt");
        assert_eq!(p.base, "01 Welcome");
        assert_eq!(p.language.as_deref(), Some("English"));

        let p = parse_subtitle_name("01 Welcome [en].srt");
        assert_eq!(p.base, "01 Welcome");
        assert_eq!(p.language.as_deref(), Some("English"));

        let p = parse_subtitle_name("01 Welcome.en.forced.srt");
        assert_eq!(p.base, "01 Welcome");
        assert_eq!(p.language.as_deref(), Some("English (Forced)"));

        let p = parse_subtitle_name("01 Welcome.en-auto-generated.vtt");
        assert_eq!(p.base, "01 Welcome");
        assert_eq!(p.language.as_deref(), Some("English (Auto)"));
    }

    #[test]
    fn hi_disambiguates_hindi_vs_hearing_impaired() {
        let hindi = parse_subtitle_name("01 Intro.hi.srt");
        assert_eq!(hindi.base, "01 Intro");
        assert_eq!(hindi.language.as_deref(), Some("Hindi"));

        let hindi_forced = parse_subtitle_name("01 Intro.hi.forced.srt");
        assert_eq!(hindi_forced.base, "01 Intro");
        assert_eq!(hindi_forced.language.as_deref(), Some("Hindi (Forced)"));

        let en_hi = parse_subtitle_name("01 Intro.en.hi.srt");
        assert_eq!(en_hi.base, "01 Intro");
        assert_eq!(en_hi.language.as_deref(), Some("English (HI)"));

        let hi_in = parse_subtitle_name("01 Intro.hi-IN.srt");
        assert_eq!(hi_in.base, "01 Intro");
        assert_eq!(hi_in.language.as_deref(), Some("Hindi (India)"));
    }

    #[test]
    fn native_language_names_and_bcp47_in_filenames() {
        for (file, expected_base, expected_lang) in [
            ("01 Intro.Español.srt", "01 Intro", "Spanish"),
            ("01 Intro.Français.srt", "01 Intro", "French"),
            ("01 Intro.Deutsch.srt", "01 Intro", "German"),
            ("01 Intro.Português.srt", "01 Intro", "Portuguese"),
            ("01 Intro.Italiano.srt", "01 Intro", "Italian"),
            ("01 Intro.Русский.srt", "01 Intro", "Russian"),
            ("01 Intro.العربية.srt", "01 Intro", "Arabic"),
            ("01 Intro.中文.srt", "01 Intro", "Chinese"),
            ("01 Intro.日本語.srt", "01 Intro", "Japanese"),
            ("01 Intro.한국어.srt", "01 Intro", "Korean"),
            ("01 Intro.Türkçe.srt", "01 Intro", "Turkish"),
            ("01 Intro.en-US.srt", "01 Intro", "English (US)"),
            ("01 Intro_en_GB.srt", "01 Intro", "English (UK)"),
            ("01 Intro.pt-BR.srt", "01 Intro", "Portuguese (Brazil)"),
            ("01 Intro.zh-Hans.srt", "01 Intro", "Chinese (Simplified)"),
            ("01 Intro.zh-CN.srt", "01 Intro", "Chinese (Simplified)"),
            ("01 Intro.zh-TW.srt", "01 Intro", "Chinese (Traditional)"),
            ("01 Intro.es-419.srt", "01 Intro", "Spanish (Latin America)"),
        ] {
            let p = parse_subtitle_name(file);
            assert_eq!(p.base, expected_base, "file: {file}");
            assert_eq!(p.language.as_deref(), Some(expected_lang), "file: {file}");
        }
    }

    // --- Item 3: normalize_language ---

    #[test]
    fn normalize_language_regions_modifiers_and_unknown() {
        assert_eq!(normalize_language("en"), "English");
        assert_eq!(normalize_language("en-US"), "English (US)");
        assert_eq!(normalize_language("en_GB"), "English (UK)");
        assert_eq!(normalize_language("pt-BR"), "Portuguese (Brazil)");
        assert_eq!(normalize_language("zh-Hans"), "Chinese (Simplified)");
        assert_eq!(normalize_language("zh-CN"), "Chinese (Simplified)");
        assert_eq!(normalize_language("zh-Hant"), "Chinese (Traditional)");
        assert_eq!(normalize_language("zh-TW"), "Chinese (Traditional)");
        assert_eq!(normalize_language("zh-HK"), "Chinese (Traditional)");
        assert_eq!(normalize_language("zh-Hans-CN"), "Chinese (Simplified)");
        assert_eq!(normalize_language("es-419"), "Spanish (Latin America)");
        assert_eq!(normalize_language("en-forced"), "English (Forced)");
        assert_eq!(normalize_language("en.sdh"), "English (SDH)");
        assert_eq!(normalize_language("en-orig"), "English");
        // Unknown tokens must NOT be title-cased into junk
        assert_eq!(normalize_language("mp4"), "mp4");
        assert_eq!(normalize_language("xyz"), "xyz");
    }

    // --- Item 2: match_subtitles tiers ---

    #[test]
    fn tier_a_exact_stem_with_nfc_and_case_folding() {
        // NFD "Cafe\u{0301}" vs NFC "Café"
        let videos = ["Node.js.mp4", "Caf\u{00e9}.mp4"];
        let subs = [sub("Node.js.srt"), sub("Cafe\u{0301}.srt")];
        let matched = match_subtitles(&videos, &subs);

        assert_eq!(matched[0].len(), 1);
        assert_eq!(matched[0][0].sub_index, 0);
        assert_eq!(matched[0][0].language, None);
        assert!(!matched[0][0].positional);

        assert_eq!(matched[1].len(), 1);
        assert_eq!(matched[1][0].sub_index, 1);
        assert_eq!(matched[1][0].language, None);
    }

    #[test]
    fn tier_b_case_insensitive_language_detection() {
        let videos = ["Intro.MP4"];
        let subs = [sub("intro.EN.srt"), sub("INTRO.pt-BR.vtt")];
        let matched = match_subtitles(&videos, &subs);

        assert_eq!(matched[0].len(), 2);
        assert_eq!(matched[0][0].language.as_deref(), Some("English"));
        assert_eq!(matched[0][1].language.as_deref(), Some("Portuguese (Brazil)"));
    }

    #[test]
    fn tier_c_unique_sequence_number_match() {
        let videos = ["001 Intro.mp4", "002 Setup.mp4"];
        let subs = [sub("001.en.srt"), sub("002 Welcome_es.srt")];
        let matched = match_subtitles(&videos, &subs);

        assert_eq!(matched[0].len(), 1);
        assert_eq!(matched[0][0].sub_index, 0);
        assert_eq!(matched[0][0].language.as_deref(), Some("English"));
        assert!(!matched[0][0].positional);

        assert_eq!(matched[1].len(), 1);
        assert_eq!(matched[1][0].sub_index, 1);
        assert_eq!(matched[1][0].language.as_deref(), Some("Spanish"));
        assert!(!matched[1][0].positional);
    }

    #[test]
    fn tier_c_skips_ambiguous_sequence_numbers() {
        let videos = ["01 Part A.mp4", "01 Part B.mp4"];
        let subs = [sub("01.en.srt")];
        let matched = match_subtitles(&videos, &subs);

        assert!(matched[0].is_empty());
        assert!(matched[1].is_empty());
    }

    #[test]
    fn tier_d_positional_only_when_zero_tier_a_to_c_matches_and_preserves_language() {
        // No video matches by name or number -> positional kicks in and keeps language
        let videos = ["Alpha.mp4", "Beta.mp4"];
        let subs = [sub("sub_a.en.srt"), sub("sub_b.en.srt")];
        let matched = match_subtitles(&videos, &subs);

        assert_eq!(matched[0].len(), 1);
        assert!(matched[0][0].positional);
        assert_eq!(matched[0][0].language.as_deref(), Some("English"));
        assert_eq!(matched[1].len(), 1);
        assert!(matched[1][0].positional);
        assert_eq!(matched[1][0].language.as_deref(), Some("English"));

        // If ONE video matched by name, positional must NOT mis-pair the other!
        let videos2 = ["Alpha.mp4", "Beta.mp4"];
        let subs2 = [sub("Alpha.en.srt"), sub("unrelated_bonus.en.srt")];
        let matched2 = match_subtitles(&videos2, &subs2);

        assert_eq!(matched2[0].len(), 1);
        assert!(!matched2[0][0].positional);
        assert!(matched2[1].is_empty(), "must not positional-match when another video matched");
    }

    #[test]
    fn folder_hint_fallback_when_filename_has_no_language() {
        let videos = ["01 Intro.mp4", "02 Basics.mp4"];
        let subs = [
            sub_hint("01 Intro.srt", "English"),
            sub_hint("02 Basics.srt", "Subtitles_Spanish"),
            sub_hint("01 Intro.fr.srt", "English"), // filename language wins over hint
        ];
        let matched = match_subtitles(&videos, &subs);

        assert_eq!(matched[0].len(), 2);
        assert_eq!(matched[0][0].language.as_deref(), Some("English"));
        assert_eq!(matched[0][1].language.as_deref(), Some("French"));
        assert_eq!(matched[1].len(), 1);
        assert_eq!(matched[1][0].language.as_deref(), Some("Spanish"));

        // Folder hint also supplies language on positional fallback
        let p_videos = ["Alpha.mp4", "Beta.mp4"];
        let p_subs = [sub_hint("track_1.srt", "es"), sub_hint("track_2.srt", "es")];
        let p_matched = match_subtitles(&p_videos, &p_subs);
        assert!(p_matched[0][0].positional);
        assert_eq!(p_matched[0][0].language.as_deref(), Some("Spanish"));
        assert!(p_matched[1][0].positional);
        assert_eq!(p_matched[1][0].language.as_deref(), Some("Spanish"));

        // NFD native language name in filename (Franc\u{0327}ais)
        let nfd = parse_subtitle_name("01 Intro.Franc\u{0327}ais.srt");
        assert_eq!(nfd.base, "01 Intro");
        assert_eq!(nfd.language.as_deref(), Some("French"));
    }

    #[test]
    fn one_subtitle_never_assigned_to_two_videos() {
        // Two videos with identical stem (e.g. Intro.mp4 + Intro.mkv)
        let videos = ["Intro.mp4", "Intro.mkv"];
        let subs = [sub("Intro.en.srt")];
        let matched = match_subtitles(&videos, &subs);

        let total: usize = matched.iter().map(Vec::len).sum();
        assert_eq!(total, 1, "one subtitle must never be assigned to two videos");
    }
}
