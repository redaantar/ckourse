//! Library-wide search across courses, sections, lessons, files and notes.
//!
//! Everything comes from the local database, so it works the same for local,
//! Google Drive and server courses. Matching happens here rather than in SQL:
//! SQLite's `LOWER`/`LIKE` only fold ASCII, and we want "resume" to find
//! "Résumé" and the best matches ranked first.

use rusqlite::{Connection, Result as SqlResult};
use serde::Serialize;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

const MAX_COURSES: usize = 5;
const MAX_SECTIONS: usize = 5;
const MAX_LESSONS: usize = 10;
const MAX_FILES: usize = 8;
const MAX_NOTES: usize = 5;

/// Characters of note text shown before and after the match.
const SNIPPET_BEFORE: usize = 30;
const SNIPPET_AFTER: usize = 90;

/// Most recently used courses first, so ties favour what you're studying.
const COURSE_RECENCY: &str = "COALESCE(c.last_watched, c.updated_at) DESC";

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    /// "course" | "section" | "lesson" | "resource" | "note"
    pub kind: &'static str,
    /// The matched item's own name (for a note, its lesson's title).
    pub title: String,
    pub course_id: i64,
    pub course_title: String,
    pub accent_color: String,
    pub section_id: Option<i64>,
    pub section_title: Option<String>,
    /// The lesson to open. `None` for courses, sections, course-level files and
    /// notes whose lesson no longer exists.
    pub lesson_id: Option<i64>,
    pub lesson_title: Option<String>,
    pub resource_id: Option<i64>,
    pub resource_type: Option<String>,
    /// For notes: the stretch of text around the match.
    pub snippet: Option<String>,
}

impl SearchResult {
    fn new(kind: &'static str, title: String, course_id: i64, course_title: String, accent_color: String) -> Self {
        Self {
            kind,
            title,
            course_id,
            course_title,
            accent_color,
            section_id: None,
            section_title: None,
            lesson_id: None,
            lesson_title: None,
            resource_id: None,
            resource_type: None,
            snippet: None,
        }
    }
}

/// Lowercases and strips accents: "Résumé" → "resume". Folding is per
/// character, so a folded string can be mapped back to the original.
pub fn fold(s: &str) -> String {
    // Most titles are plain ASCII: skip the Unicode work for them.
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        push_folded(c, &mut out);
    }
    out
}

fn push_folded(c: char, out: &mut String) {
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
        return;
    }
    for lower in c.to_lowercase() {
        out.extend(std::iter::once(lower).nfd().filter(|m| !is_combining_mark(*m)));
    }
}

struct Query {
    /// The whole folded query, whitespace collapsed.
    phrase: String,
    tokens: Vec<String>,
}

impl Query {
    fn parse(raw: &str) -> Option<Self> {
        let tokens: Vec<String> = fold(raw).split_whitespace().map(str::to_string).collect();
        if tokens.is_empty() {
            return None;
        }
        Some(Self { phrase: tokens.join(" "), tokens })
    }
}

fn starts_word(s: &str, pos: usize) -> bool {
    s[..pos].chars().next_back().map_or(true, |c| !c.is_alphanumeric())
}

/// Scores an item by its `title`, letting words of the query also match its
/// `context` (the course, section… it sits in), so "react hooks" finds the
/// "Hooks" lesson of a React course. At least one word must hit the title
/// itself, or every lesson of a matching course would come back. `None` means
/// no match.
fn score(q: &Query, title: &str, context: &[String]) -> Option<u32> {
    let title = fold(title);
    let mut context_folded: Option<Vec<String>> = None;
    let mut score = 0;
    let mut hit_title = false;

    for token in &q.tokens {
        let mut positions = title.match_indices(token.as_str()).map(|(i, _)| i).peekable();
        if positions.peek().is_some() {
            hit_title = true;
            score += if positions.any(|i| starts_word(&title, i)) { 3 } else { 2 };
            continue;
        }
        let context = context_folded.get_or_insert_with(|| context.iter().map(|c| fold(c)).collect());
        if context.iter().any(|c| c.contains(token.as_str())) {
            score += 1;
        } else {
            return None;
        }
    }
    if !hit_title {
        return None;
    }

    if title == q.phrase {
        score += 20;
    } else if title.starts_with(&q.phrase) {
        score += 10;
    } else if title.contains(&q.phrase) {
        score += 5;
    }
    Some(score)
}

/// A searchable item as read from the database, before matching.
struct Candidate {
    /// Prefilled with everything but the snippet; `title` is what's matched.
    result: SearchResult,
    /// Names of what it sits in, matched when a word misses the title.
    context: Vec<String>,
}

/// Everything search looks at. It's read in one pass so the caller can release
/// the database lock before the (slower) matching and ranking.
pub struct Library {
    courses: Vec<Candidate>,
    sections: Vec<Candidate>,
    lessons: Vec<Candidate>,
    files: Vec<Candidate>,
    /// Note HTML alongside its result; the title is the lesson's.
    notes: Vec<(String, SearchResult)>,
}

#[cfg(test)]
fn search(conn: &Connection, raw_query: &str) -> SqlResult<Vec<SearchResult>> {
    Ok(rank(&load(conn)?, raw_query))
}

/// Ranks each kind of item against the query, best matches first. Equal scores
/// keep the load order: most recently used course first, then course order.
pub fn rank(lib: &Library, raw_query: &str) -> Vec<SearchResult> {
    let Some(q) = Query::parse(raw_query) else {
        return vec![];
    };
    let titled = |items: &[Candidate], limit: usize| {
        best(
            items
                .iter()
                .filter_map(|c| score(&q, &c.result.title, &c.context).map(|s| (s, c.result.clone())))
                .collect(),
            limit,
        )
    };
    let mut results = titled(&lib.courses, MAX_COURSES);
    results.extend(titled(&lib.sections, MAX_SECTIONS));
    results.extend(titled(&lib.lessons, MAX_LESSONS));
    results.extend(titled(&lib.files, MAX_FILES));

    let notes = lib
        .notes
        .iter()
        .filter_map(|(html, result)| {
            let text = html_to_text(html);
            let folded = fold(&text);
            if !q.tokens.iter().all(|t| folded.contains(t.as_str())) {
                return None;
            }
            let s = q.tokens.len() as u32 + if folded.contains(&q.phrase) { 5 } else { 0 };
            let mut r = result.clone();
            r.snippet = Some(snippet(&text, &q));
            Some((s, r))
        })
        .collect();
    results.extend(best(notes, MAX_NOTES));
    results
}

fn best(mut scored: Vec<(u32, SearchResult)>, limit: usize) -> Vec<SearchResult> {
    scored.sort_by(|a, b| b.0.cmp(&a.0)); // stable: ties keep load order
    scored.into_iter().take(limit).map(|(_, r)| r).collect()
}

pub fn load(conn: &Connection) -> SqlResult<Library> {
    Ok(Library {
        courses: load_courses(conn)?,
        sections: load_sections(conn)?,
        lessons: load_lessons(conn)?,
        files: load_files(conn)?,
        notes: load_notes(conn)?,
    })
}

fn load_courses(conn: &Connection) -> SqlResult<Vec<Candidate>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT c.id, c.title, c.accent_color FROM courses c ORDER BY {COURSE_RECENCY}"
    ))?;
    let rows = stmt.query_map([], |row| {
        let title: String = row.get(1)?;
        Ok(Candidate {
            result: SearchResult::new("course", title.clone(), row.get(0)?, title, row.get(2)?),
            context: vec![],
        })
    })?;
    rows.collect()
}

fn load_sections(conn: &Connection) -> SqlResult<Vec<Candidate>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT s.id, s.title, c.id, c.title, c.accent_color
         FROM sections s
         JOIN courses c ON c.id = s.course_id
         ORDER BY {COURSE_RECENCY}, s.sort_order"
    ))?;
    let rows = stmt.query_map([], |row| {
        let title: String = row.get(1)?;
        let course_title: String = row.get(3)?;
        let mut r = SearchResult::new("section", title.clone(), row.get(2)?, course_title.clone(), row.get(4)?);
        r.section_id = Some(row.get(0)?);
        r.section_title = Some(title);
        Ok(Candidate { result: r, context: vec![course_title] })
    })?;
    let mut sections = rows.collect::<SqlResult<Vec<_>>>()?;
    // A single-section course names its section after itself; the course
    // result already covers it.
    sections.retain(|c| fold(&c.result.title) != fold(&c.result.course_title));
    Ok(sections)
}

fn load_lessons(conn: &Connection) -> SqlResult<Vec<Candidate>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT l.id, l.title, s.id, s.title, c.id, c.title, c.accent_color
         FROM lessons l
         JOIN sections s ON s.id = l.section_id
         JOIN courses c ON c.id = s.course_id
         ORDER BY {COURSE_RECENCY}, s.sort_order, l.sort_order"
    ))?;
    let rows = stmt.query_map([], |row| {
        let title: String = row.get(1)?;
        let section_title: String = row.get(3)?;
        let course_title: String = row.get(5)?;
        let mut r = SearchResult::new("lesson", title.clone(), row.get(4)?, course_title.clone(), row.get(6)?);
        r.section_id = Some(row.get(2)?);
        r.section_title = Some(section_title.clone());
        r.lesson_id = Some(row.get(0)?);
        r.lesson_title = Some(title);
        Ok(Candidate { result: r, context: vec![section_title, course_title] })
    })?;
    rows.collect()
}

fn load_files(conn: &Connection) -> SqlResult<Vec<Candidate>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT r.id, r.title, r.resource_type, l.id, l.title, s.id, s.title, c.id, c.title, c.accent_color
         FROM resources r
         JOIN courses c ON c.id = r.course_id
         LEFT JOIN lessons l ON l.id = r.lesson_id
         LEFT JOIN sections s ON s.id = l.section_id
         ORDER BY {COURSE_RECENCY}, s.sort_order, l.sort_order, r.id"
    ))?;
    let rows = stmt.query_map([], |row| {
        let lesson_title: Option<String> = row.get(4)?;
        let section_title: Option<String> = row.get(6)?;
        let course_title: String = row.get(8)?;
        let context = [lesson_title.clone(), section_title.clone(), Some(course_title.clone())]
            .into_iter()
            .flatten()
            .collect();
        let mut r = SearchResult::new("resource", row.get(1)?, row.get(7)?, course_title, row.get(9)?);
        r.resource_id = Some(row.get(0)?);
        r.resource_type = Some(row.get(2)?);
        r.lesson_id = row.get(3)?;
        r.lesson_title = lesson_title;
        r.section_id = row.get(5)?;
        r.section_title = section_title;
        Ok(Candidate { result: r, context })
    })?;
    rows.collect()
}

fn load_notes(conn: &Connection) -> SqlResult<Vec<(String, SearchResult)>> {
    let mut stmt = conn.prepare(
        "SELECT n.content, n.lesson_title, l.id, s.id, s.title, c.id, c.title, c.accent_color
         FROM notes n
         JOIN courses c ON c.id = n.course_id
         LEFT JOIN lessons l ON l.id = n.lesson_id
         LEFT JOIN sections s ON s.id = l.section_id
         ORDER BY n.updated_at DESC",
    )?;
    let rows = stmt.query_map([], |row| {
        let lesson_title: String = row.get(1)?;
        let mut r = SearchResult::new("note", lesson_title.clone(), row.get(5)?, row.get(6)?, row.get(7)?);
        r.lesson_id = row.get(2)?;
        r.lesson_title = Some(lesson_title);
        r.section_id = row.get(3)?;
        r.section_title = row.get(4)?;
        Ok((row.get(0)?, r))
    })?;
    rows.collect()
}

/// Plain text of a note's HTML. Block-level tags become spaces so words on
/// separate lines don't run together; inline formatting disappears.
fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut tag: Option<String> = None;
    for c in html.chars() {
        match (&mut tag, c) {
            (None, '<') => tag = Some(String::new()),
            (Some(name), '>') => {
                let name = name.trim_start_matches('/').split([' ', '/']).next().unwrap_or("").to_ascii_lowercase();
                if matches!(name.as_str(), "br" | "div" | "p" | "li" | "ul" | "ol" | "h1" | "h2" | "h3" | "blockquote") {
                    out.push(' ');
                }
                tag = None;
            }
            (Some(name), c) => name.push(c),
            (None, c) => out.push(c),
        }
    }
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&amp;", "&");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The part of `text` around the earliest match of any query word, with
/// ellipses where it was cut.
fn snippet(text: &str, q: &Query) -> String {
    // Fold character by character, remembering which original character each
    // folded one came from, so a match in folded text maps back to `text`.
    let chars: Vec<char> = text.chars().collect();
    let mut folded = String::new();
    let mut origin: Vec<usize> = Vec::new(); // byte offset in `folded` → char index in `chars`
    for (i, c) in chars.iter().enumerate() {
        let before = folded.len();
        push_folded(*c, &mut folded);
        origin.resize(origin.len() + (folded.len() - before), i);
    }

    let start_char = q
        .tokens
        .iter()
        .filter_map(|t| folded.find(t.as_str()))
        .min()
        .map_or(0, |byte| origin[byte]);

    let from = start_char.saturating_sub(SNIPPET_BEFORE);
    let to = (start_char + SNIPPET_AFTER).min(chars.len());
    let mut out: String = chars[from..to].iter().collect();
    out = out.trim().to_string();
    if from > 0 {
        out.insert(0, '…');
    }
    if to < chars.len() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{init_db, save_parsed_course, SaveCourseInput};
    use crate::parser::{Confidence, ParsedCourse, ParsedLesson, ParsedResource, ParsedSection, ResourceType};

    fn temp_db() -> Connection {
        let dir = std::env::temp_dir().join(format!("ckourse-search-test-{}", uuid::Uuid::new_v4()));
        init_db(&dir).expect("init db")
    }

    fn lesson(title: &str, resources: Vec<ParsedResource>) -> ParsedLesson {
        ParsedLesson {
            title: title.into(),
            order: 0,
            video_path: format!("/c/{title}.mp4"),
            duration_secs: 60,
            subtitles: vec![],
            resources,
        }
    }

    fn pdf(title: &str) -> ParsedResource {
        ParsedResource { title: title.into(), path: format!("/c/{title}.pdf"), resource_type: ResourceType::Pdf }
    }

    fn add_course(conn: &Connection, title: &str, sections: Vec<(&str, Vec<ParsedLesson>)>) -> i64 {
        let parsed = ParsedCourse {
            title: title.into(),
            description: None,
            thumbnail_path: None,
            sections: sections
                .into_iter()
                .enumerate()
                .map(|(i, (t, lessons))| ParsedSection {
                    title: t.into(),
                    order: i,
                    lessons: lessons
                        .into_iter()
                        .enumerate()
                        .map(|(order, l)| ParsedLesson { order, ..l })
                        .collect(),
                })
                .collect(),
            resources: vec![pdf("Course handbook")],
            confidence: Confidence::High,
            confidence_reasons: vec![],
            total_video_count: 0,
            folder_path: "/c".into(),
        };
        let input = SaveCourseInput {
            title: title.into(),
            author: String::new(),
            accent_color: "#000000".into(),
            category: "other".into(),
        };
        save_parsed_course(conn, &parsed, &input).unwrap()
    }

    fn titles(results: &[SearchResult], kind: &str) -> Vec<String> {
        results.iter().filter(|r| r.kind == kind).map(|r| r.title.clone()).collect()
    }

    #[test]
    fn fold_ignores_case_and_accents() {
        assert_eq!(fold("Résumé ÉCOLE Ångström"), "resume ecole angstrom");
    }

    #[test]
    fn finds_every_kind_with_its_path() {
        let conn = temp_db();
        let course_id = add_course(
            &conn,
            "React Mastery",
            vec![
                ("Getting started", vec![lesson("Installing tools", vec![])]),
                ("Hooks in depth", vec![lesson("useEffect explained", vec![pdf("Hooks cheatsheet")])]),
            ],
        );

        let results = search(&conn, "hooks").unwrap();
        assert_eq!(titles(&results, "section"), vec!["Hooks in depth"]);
        assert_eq!(titles(&results, "resource"), vec!["Hooks cheatsheet"]);

        let file = results.iter().find(|r| r.kind == "resource").unwrap();
        assert_eq!(file.course_id, course_id);
        assert_eq!(file.section_title.as_deref(), Some("Hooks in depth"));
        assert_eq!(file.lesson_title.as_deref(), Some("useEffect explained"));

        // Course-level files have no lesson.
        let handbook = search(&conn, "handbook").unwrap();
        let handbook = handbook.iter().find(|r| r.kind == "resource").unwrap();
        assert_eq!(handbook.lesson_id, None);

        assert_eq!(titles(&search(&conn, "mastery").unwrap(), "course"), vec!["React Mastery"]);
    }

    #[test]
    fn matches_partially_and_without_accents() {
        let conn = temp_db();
        add_course(&conn, "Français", vec![("Leçons", vec![lesson("Le passé composé", vec![])])]);

        assert_eq!(titles(&search(&conn, "passe comp").unwrap(), "lesson"), vec!["Le passé composé"]);
        assert_eq!(titles(&search(&conn, "LECON").unwrap(), "section"), vec!["Leçons"]);
        assert_eq!(titles(&search(&conn, "francais").unwrap(), "course"), vec!["Français"]);
    }

    #[test]
    fn words_can_match_the_course_but_one_must_match_the_item() {
        let conn = temp_db();
        add_course(&conn, "React", vec![("Basics", vec![lesson("Hooks", vec![]), lesson("Props", vec![])])]);
        add_course(&conn, "Vue", vec![("Basics", vec![lesson("Hooks", vec![])])]);

        let results = search(&conn, "react hooks").unwrap();
        let lessons: Vec<_> = results.iter().filter(|r| r.kind == "lesson").collect();
        assert_eq!(lessons.len(), 1);
        assert_eq!(lessons[0].course_title, "React");

        // "react" alone matches the course, not every lesson in it.
        assert!(titles(&search(&conn, "react").unwrap(), "lesson").is_empty());
    }

    #[test]
    fn ranks_closer_matches_first() {
        let conn = temp_db();
        add_course(
            &conn,
            "Course",
            vec![("Main", vec![lesson("Advanced state routing", vec![]), lesson("Routing", vec![]), lesson("Rerouting", vec![])])],
        );
        assert_eq!(
            titles(&search(&conn, "routing").unwrap(), "lesson"),
            vec!["Routing", "Advanced state routing", "Rerouting"]
        );
    }

    #[test]
    fn searches_note_text_and_returns_a_snippet() {
        let conn = temp_db();
        let course_id = add_course(&conn, "Course", vec![("Main", vec![lesson("Intro", vec![])])]);
        let lesson_id: i64 = conn.query_row("SELECT id FROM lessons", [], |r| r.get(0)).unwrap();
        conn.execute(
            "INSERT INTO notes (course_id, lesson_id, lesson_title, content, created_at, updated_at)
             VALUES (?1, ?2, 'Intro', ?3, '2026-01-01', '2026-01-01')",
            rusqlite::params![course_id, lesson_id, "<div>Remember the <b>dé</b>pendency array &amp; cleanup</div>"],
        )
        .unwrap();

        let results = search(&conn, "dependency").unwrap();
        let note = results.iter().find(|r| r.kind == "note").expect("note result");
        assert_eq!(note.lesson_id, Some(lesson_id));
        assert_eq!(note.snippet.as_deref(), Some("Remember the dépendency array & cleanup"));

        // Tag names and attributes are not searchable text.
        assert!(search(&conn, "div").unwrap().iter().all(|r| r.kind != "note"));
    }

    #[test]
    fn snippet_cuts_long_text_around_the_match() {
        let q = Query::parse("needle").unwrap();
        let text = format!("{}needle{}", "a ".repeat(50), " b".repeat(80));
        let s = snippet(&text, &q);
        assert!(s.starts_with('…') && s.ends_with('…'));
        assert!(s.contains("needle"));
    }

    #[test]
    fn skips_a_section_named_after_its_course() {
        let conn = temp_db();
        add_course(&conn, "Apple Ads", vec![("Apple Ads", vec![lesson("Keywords", vec![])])]);
        let results = search(&conn, "apple").unwrap();
        assert_eq!(titles(&results, "course"), vec!["Apple Ads"]);
        assert!(titles(&results, "section").is_empty());
    }

    #[test]
    fn blank_query_returns_nothing() {
        let conn = temp_db();
        add_course(&conn, "Course", vec![]);
        assert!(search(&conn, "   ").unwrap().is_empty());
    }
}
