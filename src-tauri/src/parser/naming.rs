//! Name parsing: sequence numbers, sort order, display-title cleaning.

use super::*;
use std::cmp::Ordering;
use unicode_normalization::UnicodeNormalization;

pub(crate) const ACRONYMS: &[&str] = &[
    "HTML", "CSS", "API", "REST", "SQL", "JSON", "XML", "HTTP", "HTTPS", "URL", "URI", "DOM",
    "JWT", "OAuth", "CORS", "CRUD", "ORM", "MVP", "MVC", "CLI", "SDK", "CDN", "AWS", "GCP", "SSH",
    "SSL", "TLS", "DNS", "TCP", "UDP", "IP", "GPU", "CPU", "RAM", "SSD", "HDD", "USB", "YAML",
    "TOML", "CSV", "PDF", "PNG", "JPG", "SVG", "GIF", "MP4", "WebRTC", "GraphQL", "NoSQL",
    "DevOps", "CI", "CD", "IDE", "npm", "TS", "JS", "JSX", "TSX", "AI", "ML", "LLM", "NLP", "RAG",
    "UI", "UX", "OOP", "TDD", "DDD", "PHP", "SEO", "VPN", "XSS", "CSRF", "gRPC", "WASM", "SPA",
    "SSR", "PWA", "GUI", "SaaS", "IoT", "SQLite", "2D", "3D", "VR", "AR", "K8s", "OS", "QA", "ES6",
    "HTML5", "CSS3", "UTF",
];

#[derive(Clone, Debug)]
pub(crate) enum SortKey {
    Numeric(u32),
    Alphabetic(String),
}
impl PartialEq for SortKey {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for SortKey {}
impl PartialOrd for SortKey {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for SortKey {
    fn cmp(&self, o: &Self) -> Ordering {
        match (self, o) {
            (Self::Numeric(a), Self::Numeric(b)) => a.cmp(b),
            (Self::Numeric(_), Self::Alphabetic(_)) => Ordering::Less,
            (Self::Alphabetic(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::Alphabetic(a), Self::Alphabetic(b)) => natural_cmp(a, b),
        }
    }
}

fn digit(c: char) -> Option<u32> {
    let n = c as u32;
    for start in [
        0x30, 0x660, 0x6f0, 0xff10, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66,
        0xe50, 0xed0, 0xf20,
    ] {
        if (start..start + 10).contains(&n) {
            return Some(n - start);
        }
    }
    None
}
fn normalized(s: &str) -> String {
    s.nfc().collect::<String>().to_lowercase()
}
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ac: Vec<char> = normalized(a).chars().collect();
    let bc: Vec<char> = normalized(b).chars().collect();
    let (mut i, mut j) = (0, 0);
    while i < ac.len() && j < bc.len() {
        if digit(ac[i]).is_some() && digit(bc[j]).is_some() {
            let (mut x, mut y) = (0u128, 0u128);
            while i < ac.len() {
                if let Some(d) = digit(ac[i]) {
                    x = x.saturating_mul(10).saturating_add(d as u128);
                    i += 1
                } else {
                    break;
                }
            }
            while j < bc.len() {
                if let Some(d) = digit(bc[j]) {
                    y = y.saturating_mul(10).saturating_add(d as u128);
                    j += 1
                } else {
                    break;
                }
            }
            let c = x.cmp(&y);
            if c != Ordering::Equal {
                return c;
            }
        } else {
            let c = ac[i].cmp(&bc[j]);
            if c != Ordering::Equal {
                return c;
            }
            i += 1;
            j += 1
        }
    }
    ac.len().cmp(&bc.len()).then_with(|| a.cmp(b))
}
fn number_at(chars: &[char], start: usize) -> Option<(u32, usize)> {
    let mut n = 0u32;
    let mut i = start;
    while i < chars.len() {
        if let Some(d) = digit(chars[i]) {
            n = n.saturating_mul(10).saturating_add(d);
            i += 1
        } else {
            break;
        }
    }
    (i > start).then_some((n, i))
}
fn keyword_number(s: &str) -> Option<(u32, usize)> {
    let chars: Vec<char> = s.chars().collect();
    let low = normalized(s);
    let lc: Vec<char> = low.chars().collect();
    let keys = [
        "section",
        "chapter",
        "part",
        "lesson",
        "lecture",
        "module",
        "week",
        "day",
        "episode",
        "ep",
        "vol",
        "ch",
        "sec",
        "mod",
        "lec",
        "unit",
        "topic",
        "session",
        "class",
        "video",
        "step",
        "lab",
        "no",
        "sección",
        "capítulo",
        "módulo",
        "lección",
        "clase",
        "tema",
        "parte",
        "aula",
        "leçon",
        "chapitre",
        "séance",
        "lektion",
        "kapitel",
        "teil",
        "lezione",
        "capitolo",
        "урок",
        "глава",
        "часть",
        "модуль",
        "раздел",
        "лекция",
        "ders",
        "bölüm",
        "الدرس",
        "المحاضرة",
        "الجزء",
        "الوحدة",
        "الفصل",
        "درس",
        "第",
    ];
    for i in 0..lc.len() {
        for k in keys {
            let kc: Vec<char> = k.chars().collect();
            if lc[i..].starts_with(&kc) && (i == 0 || !lc[i - 1].is_alphanumeric()) {
                let mut p = i + kc.len();
                while p < lc.len() && (lc[p].is_whitespace() || "._-:#)]".contains(lc[p])) {
                    p += 1
                }
                if let Some((n, _)) = number_at(&chars, p) {
                    return Some((n, i));
                }
                let roman = [
                    ("xx", 20),
                    ("xix", 19),
                    ("xviii", 18),
                    ("xvii", 17),
                    ("xvi", 16),
                    ("xv", 15),
                    ("xiv", 14),
                    ("xiii", 13),
                    ("xii", 12),
                    ("xi", 11),
                    ("x", 10),
                    ("ix", 9),
                    ("viii", 8),
                    ("vii", 7),
                    ("vi", 6),
                    ("v", 5),
                    ("iv", 4),
                    ("iii", 3),
                    ("ii", 2),
                    ("i", 1),
                ];
                for (r, n) in roman {
                    if lc[p..].starts_with(&r.chars().collect::<Vec<_>>()) {
                        return Some((n, i));
                    }
                }
                let words = [
                    "twenty",
                    "nineteen",
                    "eighteen",
                    "seventeen",
                    "sixteen",
                    "fifteen",
                    "fourteen",
                    "thirteen",
                    "twelve",
                    "eleven",
                    "ten",
                    "nine",
                    "eight",
                    "seven",
                    "six",
                    "five",
                    "four",
                    "three",
                    "two",
                    "one",
                ];
                for (idx, w) in words.iter().enumerate() {
                    if lc[p..].starts_with(&w.chars().collect::<Vec<_>>()) {
                        return Some((20 - idx as u32, i));
                    }
                }
            }
        }
    }
    // CJK 第N章 / 第N集 etc.
    if let Some(i) = lc.iter().position(|c| *c == '第') {
        let mut p = i + 1;
        while p < lc.len() && digit(lc[p]).is_some() {
            p += 1
        }
        if let Some((n, _)) = number_at(&chars, i + 1) {
            return Some((n, i));
        }
    }
    None
}
fn sequence_key(name: &str) -> Vec<u32> {
    if let Some((n, _)) = keyword_number(name) {
        let chars: Vec<char> = name.chars().collect();
        let mut result = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            if let Some((v, e)) = number_at(&chars, i) {
                result.push(v);
                i = e
            } else {
                i += 1
            }
        }
        if result.is_empty() {
            return vec![n];
        }
        return result;
    }
    let chars: Vec<char> = name.chars().collect();
    let mut nums = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some((n, e)) = number_at(&chars, i) {
            nums.push(n);
            i = e
        } else {
            i += 1
        }
    }
    // A year alone is not a sequence number unless it is part of a date or a multi-component key.
    if nums.len() == 1 && (1900..=2099).contains(&nums[0]) && !name.contains(['-', '_', '.']) {
        return vec![];
    }
    if nums.len() > 1 {
        nums
    } else {
        nums
    }
}
pub(crate) fn extract_sort_key(name: &str) -> SortKey {
    let k = sequence_key(name);
    if let Some(n) = k.first() {
        SortKey::Numeric(*n)
    } else {
        SortKey::Alphabetic(normalized(name))
    }
}
pub(crate) fn extract_leading_number(name: &str) -> Option<u32> {
    let s = name.trim();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    if chars.first().is_some_and(|c| matches!(c, '[' | '(')) {
        i = 1
    }
    let lower = normalized(s);
    for p in [
        "section", "chapter", "part", "lesson", "lecture", "module", "week", "day",
    ] {
        if lower.starts_with(p) {
            i = p.chars().count();
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1
            }
            break;
        }
    }
    if let Some((n, e)) = number_at(&chars, i) {
        if e < chars.len() && chars[e].is_alphanumeric() {
            return None;
        }
        return Some(n);
    }
    None
}
pub(crate) fn extract_embedded_number(name: &str) -> Option<u32> {
    sequence_key(name).first().copied()
}
pub(crate) fn video_base_name(filename: &str) -> String {
    filename
        .rsplit_once('.')
        .map(|(n, _)| n)
        .unwrap_or(filename)
        .to_string()
}

fn strip_ext(name: &str) -> String {
    if let Some((stem, ext)) = name.rsplit_once('.') {
        let e = ext.to_lowercase();
        if is_video(&e)
            || is_subtitle(&e)
            || DOCUMENT_EXTENSIONS.contains(&e.as_str())
            || TEXT_EXTENSIONS.contains(&e.as_str())
            || ARCHIVE_EXTENSIONS.contains(&e.as_str())
            || IMAGE_EXTENSIONS.contains(&e.as_str())
        {
            return stem.to_string();
        }
    }
    name.to_string()
}
fn strip_ids(s: &str) -> String {
    let mut out = s.to_string();
    if let Some(end) = out.rfind(']') {
        if let Some(start) = out[..end].rfind('[') {
            let t = &out[start + 1..end];
            if t.chars().count() == 11
                && t.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                && (t
                    .chars()
                    .any(|c| c.is_ascii_digit() || c == '_' || c == '-')
                    || (t.chars().any(char::is_uppercase) && t.chars().any(char::is_lowercase)))
            {
                out.truncate(start);
                out = out.trim_end().to_string()
            }
        }
    }
    let c: Vec<char> = out.chars().collect();
    if c.len() >= 12 {
        let token: String = c[c.len() - 11..].iter().collect();
        if token
            .chars()
            .all(|x| x.is_ascii_alphanumeric() || x == '_' || x == '-')
            && (token
                .chars()
                .any(|x| x.is_ascii_digit() || x.is_ascii_uppercase() || x == '_'))
            && c[c.len() - 12] == '-'
        {
            out = c[..c.len() - 12]
                .iter()
                .collect::<String>()
                .trim_end()
                .to_string()
        }
    }
    out
}
fn strip_domain_platform(s: &str) -> String {
    let mut x = s.trim().to_string();
    let known = [
        "[freecoursesite.com] ",
        "[ freecourseweb.com ] ",
        "[tutsnode.com] - ",
        "www.downloadly.ir - ",
        "[gigacourse.com] ",
    ];
    for p in known {
        if normalized(&x).starts_with(p) {
            x = x[p.len().min(x.len())..].to_string();
            break;
        }
    }
    if x.starts_with('[') {
        if let Some(i) = x.find(']') {
            let d = &x[1..i];
            if d.contains('.') {
                x = x[i + 1..]
                    .trim_start_matches([' ', '-', '–', '—'])
                    .to_string()
            }
        }
    } else if let Some(i) = x.find(' ') {
        let d = &x[..i];
        if d.contains('.') {
            x = x[i + 1..].to_string()
        }
    }
    for p in [
        "Udemy",
        "Coursera",
        "Pluralsight",
        "Skillshare",
        "LinkedIn Learning",
        "Lynda",
        "Frontend Masters",
        "Egghead",
        "Domestika",
        "MasterClass",
        "O'Reilly",
        "Udacity",
        "edX",
        "Educative",
        "Packt",
        "Manning",
        "Laracasts",
        "Zero To Mastery",
        "ZTM",
    ] {
        if normalized(&x).starts_with(&normalized(p)) {
            let rest = &x[p.len().min(x.len())..];
            if rest.starts_with(" - ") {
                x = rest[3..].to_string();
                break;
            }
            if rest.starts_with(" – ") {
                x = rest[5..].to_string();
                break;
            }
            if rest.starts_with(": ") {
                x = rest[2..].to_string();
                break;
            }
        }
    }
    x
}
fn clean_base(name: &str, course: bool) -> String {
    let mut s = strip_ext(name).nfc().collect::<String>();
    s = strip_domain_platform(&s);
    s = strip_ids(&s);
    s = strip_quality_tags(&s);
    s = regex_strip_platform_id(&s).unwrap_or(s);
    if course {
        let c: Vec<char> = s.chars().collect();
        if let Some((_, e)) = number_at(&c, 0) {
            if e < c.len() && matches!(c[e], '.' | '-' | '_' | ')' | ']') {
                s = c[e + 1..].iter().collect::<String>().trim().to_string()
            }
        }
    } else {
        s = strip_leading_number(&s)
    }
    s
}
pub(crate) fn clean_display_name(name: &str) -> String {
    normalize_title(&clean_base(name, false))
}
pub(crate) fn clean_lesson_title(filename: &str) -> String {
    clean_display_name(filename)
}
pub(crate) fn strip_leading_number(name: &str) -> String {
    let s = name.trim();
    let c: Vec<char> = s.chars().collect();
    if c.is_empty() {
        return s.to_string();
    }
    let mut i = 0;
    if matches!(c[0], '[' | '(') {
        let close = if c[0] == '[' { ']' } else { ')' };
        if let Some(e) = c.iter().position(|x| *x == close) {
            if c[1..e].iter().all(|x| digit(*x).is_some()) {
                i = e + 1;
                while i < c.len() && (c[i].is_whitespace() || "-._:".contains(c[i])) {
                    i += 1
                }
                return c[i..].iter().collect();
            }
        }
    }
    let low = normalized(s);
    for p in [
        "section", "chapter", "part", "lesson", "lecture", "module", "week", "day",
    ] {
        if low.starts_with(p) {
            i = p.chars().count();
            while i < c.len() && c[i].is_whitespace() {
                i += 1
            }
            if let Some((_, e)) = number_at(&c, i) {
                if e < c.len() && c[e].is_alphanumeric() {
                    return s.to_string();
                }
                i = e;
                while i < c.len() && (c[i].is_whitespace() || "-._:".contains(c[i])) {
                    i += 1
                }
                return if i < c.len() {
                    c[i..].iter().collect()
                } else {
                    s.to_string()
                };
            }
        }
    }
    if let Some((_, e)) = number_at(&c, 0) {
        if e < c.len() && !matches!(c[e], ' ' | '.' | '-' | '_' | ':' | ')' | ']') {
            return s.to_string();
        }
        let mut i = e;
        while i < c.len() && (c[i].is_whitespace() || "-._:)]".contains(c[i])) {
            i += 1
        }
        if i < c.len() {
            return c[i..].iter().collect();
        }
    }
    s.to_string()
}
pub(crate) fn regex_strip_platform_id(name: &str) -> Option<String> {
    let c: Vec<char> = name.chars().collect();
    let mut i = 0;
    while i < c.len() && digit(c[i]).is_some() {
        i += 1
    }
    if i >= 6 && i < c.len() && c[i] == '_' {
        let mut j = i;
        while j < c.len() && c[j] == '_' {
            j += 1
        }
        while j < c.len() && digit(c[j]).is_some() {
            j += 1
        }
        if j < c.len() && c[j] == '_' {
            return Some(c[j + 1..].iter().collect());
        }
        return Some(c[j..].iter().collect());
    }
    None
}
pub(crate) fn strip_common_affixes(titles: &mut [String]) {
    if titles.len() < 3 {
        return;
    }
    let sep = [" - ", " – ", " — ", " _ ", " | ", ": "];
    let first = &titles[0];
    let mut pref = first.len();
    for t in titles.iter().skip(1) {
        let mut n = 0;
        for ((i, a), b) in first.char_indices().zip(t.chars()) {
            if a != b {
                break;
            }
            n = i + a.len_utf8()
        }
        pref = pref.min(n)
    }
    let p = &first[..pref];
    pref = sep
        .iter()
        .filter_map(|x| p.rfind(x).map(|i| i + x.len()))
        .max()
        .unwrap_or(0);
    let mut suffix = 0;
    for t in titles.iter().skip(1) {
        let mut n = 0;
        for (a, b) in first.chars().rev().zip(t.chars().rev()) {
            if a != b {
                break;
            }
            n += a.len_utf8()
        }
        suffix = if suffix == 0 { n } else { suffix.min(n) }
    }
    let st = first.len().saturating_sub(suffix);
    let ss = &first[st..];
    suffix = sep
        .iter()
        .filter_map(|x| ss.find(x).map(|i| ss.len() - i))
        .max()
        .unwrap_or(0);
    for t in titles {
        let end = t.len().saturating_sub(suffix);
        if pref < end && t.is_char_boundary(pref) && t.is_char_boundary(end) {
            let v = t[pref..end].trim().to_string();
            if !v.is_empty() {
                *t = v
            }
        }
    }
}
pub(crate) fn strip_quality_tags(name: &str) -> String {
    let mut s = name.to_string();
    let low = s.to_lowercase();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let c: Vec<(usize, char)> = s.char_indices().collect();
    for (idx, (pos, ch)) in c.iter().enumerate() {
        if *ch == '(' || *ch == '[' {
            let close = if *ch == '(' { ')' } else { ']' };
            if let Some((end, _)) = c.iter().skip(idx + 1).find(|(_, x)| *x == close) {
                let inside = low[pos + 1..*end].trim();
                let l = inside.to_lowercase();
                if l.ends_with('p') && l[..l.len() - 1].chars().all(|x| x.is_ascii_digit())
                    || l.contains('x') && l.chars().all(|x| x.is_ascii_digit() || x == 'x')
                    || ["4k", "hd", "fhd", "uhd"].contains(&l.as_str())
                    || l.contains("fps")
                    || l.contains("h264")
                    || l.contains("aac")
                {
                    ranges.push((*pos, *end + 1))
                }
            }
        }
    }
    for tag in ["x264", "hevc", "webrip"] {
        let l = s.to_lowercase();
        if let Some(i) = l.find(tag) {
            ranges.push((i, i + tag.len()))
        }
    }
    if s.to_lowercase().trim_end().ends_with("1080p") {
        let e = s.trim_end().len();
        ranges.push((e - 5, e))
    }
    ranges.sort_by(|a, b| b.0.cmp(&a.0));
    for (a, b) in ranges {
        if a <= s.len() && b <= s.len() && s.is_char_boundary(a) && s.is_char_boundary(b) {
            s.replace_range(a..b, "")
        }
    }
    s
}
fn normalize_title(text: &str) -> String {
    let mut s = text.trim().to_string(); // Separate kebab-case while retaining meaningful intra-word hyphens.
    let kebab = s.contains('-')
        && !s.contains(" - ")
        && s.split('-')
            .all(|w| !w.is_empty() && w.chars().all(|c| c.is_lowercase() || c.is_numeric()));
    if kebab {
        s = s.replace('-', " ")
    } else {
        s = s
            .replace(" - ", " ")
            .replace(" – ", " ")
            .replace(" — ", " ")
    }
    s = s.replace('_', " ");
    while s.contains("  ") {
        s = s.replace("  ", " ")
    }
    let all_lower = s
        .chars()
        .filter(|c| c.is_alphabetic())
        .all(char::is_lowercase);
    let words: Vec<&str> = s.split_whitespace().collect();
    let minor = [
        "a", "an", "the", "and", "but", "or", "for", "nor", "on", "at", "to", "from", "by", "in",
        "of",
    ];
    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let core = w.trim_matches(|c: char| !c.is_alphanumeric());
        let low = core.to_lowercase();
        if low == "vs" {
            continue;
        }
        let punct = &w[core.len().min(w.len())..];
        if core.eq_ignore_ascii_case("UTF-8") {
            out.push(format!("UTF-8{punct}"));
            continue;
        }
        if ACRONYMS.iter().any(|a| a.eq_ignore_ascii_case(core)) {
            out.push(format!(
                "{}{}",
                ACRONYMS
                    .iter()
                    .find(|a| a.eq_ignore_ascii_case(core))
                    .unwrap(),
                punct
            ));
            continue;
        }
        if roman_num(&low) {
            out.push(format!("{}{}", low.to_uppercase(), punct));
            continue;
        }
        let mixed = core.chars().any(char::is_lowercase) && core.chars().any(char::is_uppercase);
        let caps = core
            .chars()
            .filter(|c| c.is_alphabetic())
            .all(char::is_uppercase)
            && core.chars().filter(|c| c.is_alphabetic()).count() > 1;
        if mixed {
            out.push(w.to_string())
        } else if all_lower || caps {
            let formatted = if i > 0 && minor.contains(&low.as_str()) {
                low
            } else {
                let mut c = core.chars();
                c.next()
                    .map(|f| f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase())
                    .unwrap_or_default()
            };
            out.push(format!("{formatted}{punct}"))
        } else {
            out.push(w.to_string())
        }
    }
    out.join(" ")
}
fn roman_num(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| "ivxlcdm".contains(c))
}
pub(crate) fn apply_title_case(text: &str) -> String {
    normalize_title(text)
}

// =====================================================================
// CONTRACT API — keep these signatures stable.
// =====================================================================
pub(crate) fn has_sequence_numbers(names: &[&str]) -> bool {
    names.iter().any(|n| !sequence_key(n).is_empty())
}
fn intro(s: &str) -> bool {
    let l = normalized(s);
    [
        "intro",
        "introduction",
        "welcome",
        "getting started",
        "overview",
        "start here",
        "course overview",
        "bienvenue",
        "مقدمة",
        "介绍",
        "入门",
    ]
    .iter()
    .any(|x| l.contains(x))
}
fn outro(s: &str) -> bool {
    let l = normalized(s);
    [
        "bonus",
        "extra",
        "extras",
        "appendix",
        "conclusion",
        "outro",
        "wrap up",
        "final words",
        "next steps",
        "what's next",
    ]
    .iter()
    .any(|x| l.contains(x))
}
fn compare(a: &str, b: &str, lesson: bool, has: bool) -> Ordering {
    let ka = sequence_key(a);
    let kb = sequence_key(b);
    let ia = intro(a);
    let ib = intro(b);
    if ia != ib {
        return if ia {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    let oa = outro(a);
    let ob = outro(b);
    if oa != ob {
        return if oa {
            Ordering::Greater
        } else {
            Ordering::Less
        };
    }
    if lesson || has {
        match (ka.is_empty(), kb.is_empty()) {
            (false, false) => {
                let c = ka.cmp(&kb);
                if c != Ordering::Equal {
                    return c;
                }
            }
            (false, true) => return Ordering::Less,
            (true, false) => return Ordering::Greater,
            _ => {}
        }
    }
    natural_cmp(a, b).then_with(|| a.cmp(b))
}
pub(crate) fn lesson_name_cmp(a: &str, b: &str, has_numbers: bool) -> Ordering {
    compare(a, b, true, has_numbers)
}
pub(crate) fn folder_name_cmp(a: &str, b: &str) -> Ordering {
    compare(a, b, false, true)
}
pub(crate) fn clean_lesson_titles(file_names: &[&str]) -> Vec<String> {
    let mut raw: Vec<String> = file_names
        .iter()
        .map(|n| {
            let mut s = clean_base(n, false);
            s = strip_quality_tags(&s);
            s
        })
        .collect();
    strip_common_affixes(&mut raw);
    raw.into_iter()
        .map(|s| normalize_title(&s.replace('_', " ")))
        .collect()
}
pub(crate) fn clean_course_title(folder_name: &str) -> String {
    normalize_title(&clean_base(folder_name, true).replace('_', " "))
}
pub(crate) fn clean_section_title(folder_name: &str) -> String {
    clean_display_name(folder_name)
}
pub(crate) fn clean_resource_title(file_name: &str) -> String {
    clean_display_name(file_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_number_slicing_is_safe() {
        assert_eq!(extract_leading_number("مقدمة / متغيرات / مصفوفات"), None);
        assert_eq!(extract_leading_number("第一课 / 第二课 / 第三课"), None);
        assert_eq!(extract_leading_number("Course – A"), None);
        assert_eq!(extract_leading_number("Partİİİİİİİİİ 3"), None);
        assert_eq!(strip_leading_number("Partİİİİİİİİİ 3"), "Partİİİİİİİİİ 3");
        assert_eq!(extract_embedded_number("Partİİİİİİİİİ 3"), Some(3));
    }
    #[test]
    fn structured_natural_order() {
        assert_eq!(lesson_name_cmp("1.2 A", "1.10 B", true), Ordering::Less);
        assert_eq!(
            lesson_name_cmp("Module 2 - Lesson 10", "Module 2 - Lesson 2", true),
            Ordering::Greater
        );
        assert_eq!(
            folder_name_cmp("01-02_types", "01-10_generics"),
            Ordering::Less
        );
        assert_eq!(folder_name_cmp("S01E03", "S01E12"), Ordering::Less);
        assert_eq!(
            folder_name_cmp("٠٢ Arabic", "１０ Japanese"),
            Ordering::Less
        );
    }
    #[test]
    fn title_cleaning_end_to_end() {
        assert_eq!(
            clean_lesson_titles(&[
                "CS50x 2026 - Lecture 0 - Scratch - CS50 (720p).mp4",
                "CS50x 2026 - Lecture 1 - C - CS50 (720p).mp4",
                "CS50x 2026 - Lecture 2 - Arrays - CS50 (720p).mp4"
            ]),
            vec!["Lecture 0 Scratch", "Lecture 1 C", "Lecture 2 Arrays"]
        );
        assert_eq!(
            clean_lesson_titles(&[
                "01 - Title [dQw4w9WgXcQ].mp4",
                "02 - Other [aBcDefGhijk].mp4"
            ]),
            vec!["Title", "Other"]
        );
        assert_eq!(
            clean_lesson_titles(&[
                "[FreeCourseSite.com] Udemy - 001 Intro.mp4",
                "[FreeCourseSite.com] Udemy - 002 Setup.mp4",
                "[FreeCourseSite.com] Udemy - 003 End.mp4"
            ]),
            vec!["Intro", "Setup", "End"]
        );
        assert_eq!(
            clean_lesson_titles(&[
                "01_intro-to-ml.mp4",
                "02_model-training.mp4",
                "03_evaluation.mp4"
            ]),
            vec!["Intro to ML", "Model Training", "Evaluation"]
        );
        assert_eq!(
            clean_lesson_titles(&["01 - مقدمة.mp4", "02 - الدرس ٢.mp4", "03 - الفصل ٣.mp4"]),
            vec!["مقدمة", "الدرس ٢", "الفصل ٣"]
        );
        assert_eq!(
            clean_lesson_titles(&["第1课.mp4", "第2课.mp4", "第3课.mp4"]),
            vec!["第1课", "第2课", "第3课"]
        );
    }
    #[test]
    fn separator_and_acronyms() {
        assert_eq!(
            clean_display_name(
                "Real-Time Full-Stack UTF-8 e-commerce iOS eBPF macOS AI VS npm NPM Part II"
            ),
            "Real-Time Full-Stack UTF-8 e-commerce iOS eBPF macOS AI npm npm Part II"
        );
        assert_eq!(clean_course_title("100 Days of Code"), "100 Days of Code");
        assert_eq!(clean_course_title("30 Days of React"), "30 Days of React");
    }
    #[test]
    fn course_id_and_prefix_cleaning() {
        assert_eq!(
            clean_lesson_titles(&[
                "1234567_01_Intro.mp4",
                "1234567_02_Setup.mp4",
                "1234567_03_End.mp4"
            ]),
            vec!["Intro", "Setup", "End"]
        );
        assert_eq!(
            strip_common_affixes(&mut ["A".into(), "B".into(), "C".into()]),
            ()
        );
    }
    #[test]
    fn lesson_intro_outro_order() {
        assert_eq!(lesson_name_cmp("Welcome", "Lesson 1", true), Ordering::Less);
        assert_eq!(lesson_name_cmp("Misc", "Lesson 1", true), Ordering::Greater);
        assert_eq!(folder_name_cmp("Bonus", "Module 9"), Ordering::Greater);
    }
}
