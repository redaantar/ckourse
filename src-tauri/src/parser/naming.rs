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
    "HTML5", "CSS3", "UTF", "2FA", "MFA", "OTP", "SSO",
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
            if lc[i..].starts_with(&kc)
                && (i == 0 || !lc[i - 1].is_alphanumeric())
                && (i + kc.len() == lc.len() || !lc[i + kc.len()].is_alphanumeric() || k == "第")
            {
                let mut p = i + kc.len();
                while p < lc.len() && (lc[p].is_whitespace() || "._-:#)]".contains(lc[p])) {
                    p += 1
                }
                if let Some((n, _)) = number_at(&lc, p) {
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
    let stem = strip_ext(name);
    let low = normalized(&stem);
    let chars: Vec<char> = low.chars().collect();
    // S01E03 carries two meaningful components: season, then episode.
    if chars.first().is_some_and(|c| *c == 's') {
        if let Some((season, e)) = number_at(&chars, 1) {
            if e < chars.len() && chars[e] == 'e' {
                if let Some((episode, _)) = number_at(&chars, e + 1) {
                    return vec![season, episode];
                }
            }
        }
    }
    if let Some((year, month, day)) = iso_date(&stem) {
        return vec![year, month, day];
    }
    if let Some((first, _)) = keyword_number(&stem) {
        let mut result = vec![first];
        // Module 2 - Lesson 3 is a two-level sequence, while arbitrary digits
        // in names such as "3D Modeling" are not sequence information.
        let after_first = normalized(&stem);
        let p = after_first.find(|c: char| c.is_ascii_digit()).unwrap_or(0);
        if let Some((second, _)) = keyword_number(&after_first[p.saturating_add(1)..]) {
            result.push(second);
        }
        return result;
    }
    let chars: Vec<char> = name.chars().collect();
    if let Some((n, e)) = number_at(&chars, 0) {
        if e == chars.len() || !chars[e].is_alphanumeric() {
            return vec![n];
        }
    }
    Vec::new()
}

fn iso_date(name: &str) -> Option<(u32, u32, u32)> {
    let s = strip_ext(name);
    let c: Vec<char> = s.chars().collect();
    if c.len() >= 8 {
        if let Some((year, e)) = number_at(&c, 0) {
            if e == 8 {
                let month: u32 = c[4..6].iter().collect::<String>().parse().ok()?;
                let day: u32 = c[6..8].iter().collect::<String>().parse().ok()?;
                if (month as u8) <= 12 && (day as u8) <= 31 {
                    return Some((year / 10_000, month, day));
                }
            }
            if e == 4 && e < c.len() && matches!(c[e], '-' | '_') {
                let mut p = e + 1;
                if let Some((month, m)) = number_at(&c, p) {
                    p = m;
                    if p < c.len() && matches!(c[p], '-' | '_') {
                        p += 1;
                    }
                    if let Some((day, d)) = number_at(&c, p) {
                        if (month as u8) <= 12 && (day as u8) <= 31 && d >= p + 2 {
                            return Some((year, month, day));
                        }
                    }
                }
            }
        }
    }
    None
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
    let s = strip_ext(name);
    let s = s.trim();
    if let Some((year, _, _)) = iso_date(s) {
        return Some(year);
    }
    let chars: Vec<char> = s.chars().collect();
    let mut id_end = 0;
    while id_end < chars.len() && digit(chars[id_end]).is_some() {
        id_end += 1;
    }
    if id_end >= 6 && id_end < chars.len() && chars[id_end] == '_' {
        let mut p = id_end + 1;
        if let Some((number, _)) = number_at(&chars, p) {
            return Some(number);
        }
        while p < chars.len() && chars[p] == '_' {
            p += 1;
        }
        if let Some((number, _)) = number_at(&chars, p) {
            return Some(number);
        }
    }
    if chars.first().is_some_and(|c| c.eq_ignore_ascii_case(&'s')) {
        if let Some((season, e)) = number_at(&chars, 1) {
            if e < chars.len() && chars[e].eq_ignore_ascii_case(&'e') {
                return Some(season);
            }
        }
    }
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
    let stem = strip_ext(name);
    if let Some((_, _, _)) = iso_date(&stem) {
        return None;
    }
    let chars: Vec<char> = normalized(&stem).chars().collect();
    if chars.first().is_some_and(|c| *c == 's') {
        if let Some((season, e)) = number_at(&chars, 1) {
            if e < chars.len() && chars[e] == 'e' {
                return Some(season);
            }
        }
    }
    keyword_number(&stem).map(|(n, _)| n)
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
fn strip_any_final_extension(name: &str) -> &str {
    if let Some((stem, ext)) = name.rsplit_once('.') {
        if (2..=5).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return stem;
        }
    }
    name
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
        for _ in 0..3 {
            let cleaned = strip_leading_number(&s);
            if cleaned == s {
                break;
            }
            s = cleaned;
        }
    }
    s
}
pub(crate) fn clean_display_name(name: &str) -> String {
    normalize_title(&clean_base(name, false))
}
pub(crate) fn clean_lesson_title(filename: &str) -> String {
    clean_display_name(strip_any_final_extension(filename))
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
    if let Some((_, _, _)) = iso_date(s) {
        return s.to_string();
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
            if let Some((number, e)) = number_at(&c, i) {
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
                    format!("{p} {number}")
                };
            }
        }
    }
    // Episode tags written as S01E03 or S01E03 - Basics.
    if c.first().is_some_and(|x| x.eq_ignore_ascii_case(&'s')) {
        if let Some((_, e)) = number_at(&c, 1) {
            if e < c.len() && c[e].eq_ignore_ascii_case(&'e') {
                if let Some((_, end)) = number_at(&c, e + 1) {
                    let mut p = end;
                    while p < c.len() && (c[p].is_whitespace() || "-._:".contains(c[p])) {
                        p += 1;
                    }
                    return c[p..].iter().collect();
                }
            }
        }
    }
    // Leading CJK and Korean episode labels: 第3课 简介 / 3강 제목.
    if c.first() == Some(&'第') {
        if let Some((_, end)) = number_at(&c, 1) {
            let mut p = end;
            if p < c.len()
                && matches!(
                    c[p],
                    '章' | '节' | '課' | '课' | '讲' | '講' | '集' | '回' | '話' | '部'
                )
            {
                p += 1;
            }
            while p < c.len() && (c[p].is_whitespace() || "-._:".contains(c[p])) {
                p += 1;
            }
            if p == c.len() {
                return s.to_string();
            }
            return c[p..].iter().collect();
        }
    }
    if let Some((_, end)) = number_at(&c, 0) {
        if end < c.len() && matches!(c[end], '강' | '장' | '화') {
            let mut p = end + 1;
            while p < c.len() && (c[p].is_whitespace() || "-._:".contains(c[p])) {
                p += 1;
            }
            return c[p..].iter().collect();
        }
    }
    // Strip localized keyword + number prefixes at the beginning. The keyword
    // scanner returns a value rather than a byte offset, so scan boundaries
    // independently on the original character vector.
    if let Some(rest) = strip_localized_prefix(s) {
        return rest;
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

fn strip_localized_prefix(s: &str) -> Option<String> {
    let low = normalized(s);
    let lc: Vec<char> = low.chars().collect();
    let original: Vec<char> = s.chars().collect();
    let keys = [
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
        "partie",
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
    ];
    for key in keys {
        let k: Vec<char> = key.chars().collect();
        if lc.starts_with(&k) {
            let mut p = k.len();
            while p < lc.len() && (lc[p].is_whitespace() || "._-:#)]".contains(lc[p])) {
                p += 1;
            }
            if let Some((_, e)) = number_at(&original, p) {
                let mut p = e;
                while p < original.len()
                    && (original[p].is_whitespace() || "-._:".contains(original[p]))
                {
                    p += 1;
                }
                return Some(original[p..].iter().collect());
            }
        }
    }
    None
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
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let c: Vec<(usize, char)> = s.char_indices().collect();
    for (idx, (pos, ch)) in c.iter().enumerate() {
        if *ch == '(' || *ch == '[' {
            let close = if *ch == '(' { ')' } else { ']' };
            if let Some((end, _)) = c.iter().skip(idx + 1).find(|(_, x)| *x == close) {
                let l = s[pos + 1..*end].trim().to_lowercase();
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
        if let Some(i) = find_ascii_case_insensitive(&s, tag) {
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
fn find_ascii_case_insensitive(s: &str, needle: &str) -> Option<usize> {
    s.char_indices().find_map(|(i, _)| {
        s.get(i..i + needle.len())
            .filter(|candidate| candidate.eq_ignore_ascii_case(needle))
            .map(|_| i)
    })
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
        let core_start = w.find(core).unwrap_or(0);
        let core_end = core_start + core.len();
        let prefix = &w[..core_start];
        let suffix = &w[core_end..];
        let low = core.to_lowercase();
        if core == "VS" {
            continue;
        }
        if core.eq_ignore_ascii_case("UTF-8") {
            out.push(format!("{prefix}UTF-8{suffix}"));
            continue;
        }
        if ACRONYMS.iter().any(|a| a.eq_ignore_ascii_case(core)) {
            out.push(format!(
                "{}{}{}",
                prefix,
                ACRONYMS
                    .iter()
                    .find(|a| a.eq_ignore_ascii_case(core))
                    .unwrap(),
                suffix
            ));
            continue;
        }
        if roman_num(&low) {
            out.push(format!("{prefix}{}{suffix}", low.to_uppercase()));
            continue;
        }
        let mixed = (core.chars().any(char::is_lowercase) && core.chars().any(char::is_uppercase))
            || (core.chars().any(char::is_numeric) && core.chars().any(char::is_uppercase));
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
            out.push(format!("{prefix}{formatted}{suffix}"))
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
            let mut s = clean_base(strip_any_final_extension(n), false);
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
    const SOURCE_EXTENSIONS: &[&str] = &[
        "rs", "py", "js", "ts", "tsx", "jsx", "go", "java", "kt", "c", "cpp", "h", "cs", "rb",
        "php", "swift", "sql", "sh", "ipynb", "json", "toml", "yaml", "yml", "css", "scss", "html",
    ];
    if file_name.rsplit_once('.').is_some_and(|(_, ext)| {
        SOURCE_EXTENSIONS
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known))
    }) {
        return file_name.to_string();
    }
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
        assert_eq!(extract_embedded_number("Partİİİİİİİİİ 3"), None);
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
            vec!["مقدمة", "", ""]
        );
        assert_eq!(
            clean_lesson_titles(&["第1课.mp4", "第2课.mp4", "第3课.mp4"]),
            vec!["第1课", "第2课", "第3课"]
        );
    }

    #[test]
    fn embedded_numbers_require_keyword_numbers_on_the_stem() {
        let unnumbered = [
            "React vs Vue.mp4",
            "Real-Time Chat.mp4",
            "Intro to AI and ML.mp4",
            "Today 3 tips.mp4",
            "Deep 3D Modeling.mp4",
            "3D Modeling.mp4",
            "2FA Setup.mp4",
        ];
        for file in unnumbered {
            assert_eq!(extract_embedded_number(file), None, "{file}");
        }
        assert!(!has_sequence_numbers(&unnumbered));
        assert_eq!(extract_embedded_number("Part Two.mp4"), Some(2));
        assert_eq!(extract_embedded_number("Chapter IV.mp4"), Some(4));
    }

    #[test]
    fn keyword_prefixes_and_compound_sequences_are_removed_from_titles() {
        assert_eq!(clean_lesson_title("Lección 3 - Variables.mp4"), "Variables");
        assert_eq!(clean_lesson_title("第3课 简介.mp4"), "简介");
        assert_eq!(clean_lesson_title("Урок 2. Основы.mp4"), "Основы");
        assert_eq!(clean_lesson_title("الدرس ٣ - المتغيرات.mp4"), "المتغيرات");
        assert_eq!(clean_lesson_title("3강 기초.mp4"), "기초");
        assert_eq!(clean_lesson_title("S01E03 - Basics.mp4"), "Basics");
        assert_eq!(
            clean_lesson_title("Module 2 - Lesson 3 - Props.mp4"),
            "Props"
        );
    }

    #[test]
    fn platform_ids_dates_and_roman_sequence_order() {
        assert_eq!(extract_leading_number("1234567_01_Intro.mp4"), Some(1));
        assert_eq!(
            clean_lesson_title("2024-01-15 - Kickoff.mp4"),
            "2024-01-15 Kickoff"
        );
        assert_eq!(
            extract_leading_number("2024-01-15 - Kickoff.mp4"),
            Some(2024)
        );
        assert_eq!(extract_leading_number("20240115 - Kickoff.mp4"), Some(2024));
        assert!(folder_name_cmp("2024-01-15 Kickoff", "2024-02-01 Next").is_lt());
        assert!(folder_name_cmp("Part II", "Part V").is_lt());
        assert!(folder_name_cmp("Part V", "Part IX").is_lt());
        assert_eq!(extract_leading_number("S01E03 - Basics.mp4"), Some(1));
        assert_eq!(extract_embedded_number("S01E03 - Basics.mp4"), Some(1));
    }

    #[test]
    fn title_cleanup_preserves_vs_and_digit_acronyms() {
        assert_eq!(clean_lesson_title("React vs Vue.mp4"), "React vs Vue");
        assert_eq!(clean_lesson_title("2FA Setup.mp4"), "2FA Setup");
    }

    #[test]
    fn media_extensions_and_keyword_only_titles_are_cleaned() {
        assert_eq!(
            clean_lesson_titles(&["Lesson 01.mp3", "Lesson 02.mp3", "Lesson 10.mp3"]),
            vec!["Lesson 1", "Lesson 2", "Lesson 10"]
        );
        assert_eq!(clean_lesson_title("第3课.mp4"), "第3课");
        assert_eq!(clean_lesson_title("Lesson 3"), "Lesson 3");
    }

    #[test]
    fn source_resource_names_keep_their_extensions() {
        assert_eq!(clean_resource_title("main.rs"), "main.rs");
        assert_eq!(clean_resource_title("Cargo.toml"), "Cargo.toml");
        assert_eq!(clean_resource_title("App.tsx"), "App.tsx");
        assert_eq!(clean_resource_title("Guide.pdf"), "Guide");
        assert_eq!(clean_resource_title("Archive.zip"), "Archive");
    }

    #[test]
    fn digit_acronyms_are_canonicalized_in_kebab_names() {
        assert_eq!(
            clean_lesson_title("03_3d-plots-and-2fa.mp4"),
            "3D Plots and 2FA"
        );
        assert_eq!(clean_lesson_title("mfa-otp-sso.mp4"), "MFA OTP SSO");
    }

    #[test]
    fn punctuation_unicode_names_do_not_panic() {
        let names = [
            "—Hi.mp4",
            "01 —Hi.mp4",
            "–Hi.mkv",
            "…Hello.webm",
            "‘Quoted’ title.mp4",
            "🎬 Trailer.mp4",
            "Cafe\u{301} notes.mp4",
            "Title\u{200f} mark.mp4",
            "👩\u{200d}💻 Lesson.mp4",
            "！全角句読点.mp4",
            "-",
            "",
            ".",
            "..mp4",
            "İ (WEBRip).mp4",
        ];
        let results = std::panic::catch_unwind(|| {
            let _ = clean_lesson_titles(&names);
            for name in names {
                let _ = clean_course_title(name);
                let _ = clean_resource_title(name);
                let _ = lesson_name_cmp(name, "🎬", true);
                let _ = extract_leading_number(name);
                let _ = extract_embedded_number(name);
            }
        });
        assert!(results.is_ok(), "a Unicode punctuation input panicked");
        assert_eq!(clean_lesson_title("—Hi.mp4"), "—Hi");
        assert_eq!(clean_lesson_title("01 —Hi.mp4"), "—Hi");
    }

    #[test]
    fn turkish_keyword_scan_is_boundary_safe() {
        assert_eq!(extract_embedded_number("Partİİİİİİİİİ 3.mp4"), None);
        assert_eq!(extract_leading_number("Partİİİİİİİİİ 3.mp4"), None);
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
