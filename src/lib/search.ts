import type { SearchResult } from "@/types";

/**
 * Lowercased, accent-free text for matching: "Résumé" → "resume".
 * Mirrors `fold` in the backend's search module.
 */
export function fold(text: string): string {
  return text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
}

/** The folded words of a query; empty when there is nothing to search for. */
export function queryWords(query: string): string[] {
  return fold(query).split(/\s+/).filter(Boolean);
}

/** True when every word appears somewhere in `text`, in any order. */
export function matchesWords(words: string[], text: string): boolean {
  if (words.length === 0) return true;
  const haystack = fold(text);
  return words.every((w) => haystack.includes(w));
}

/** Where a result lives, outermost first: Course › Section › Lesson. */
export function resultPath(r: SearchResult): string[] {
  // A single-section course names its section after itself; don't say it twice.
  const section = r.sectionTitle && fold(r.sectionTitle) !== fold(r.courseTitle) ? r.sectionTitle : null;
  return parts({ ...r, sectionTitle: section });
}

function parts(r: SearchResult): string[] {
  switch (r.kind) {
    case "course":
      return [];
    case "section":
      return [r.courseTitle];
    case "lesson":
      return [r.courseTitle, r.sectionTitle].filter((p): p is string => !!p);
    case "resource":
      return [r.courseTitle, r.sectionTitle, r.lessonTitle].filter((p): p is string => !!p);
    case "note":
      return [r.courseTitle, r.lessonTitle].filter((p): p is string => !!p);
  }
}

/**
 * The course page link that opens a result: the lesson it belongs to, plus the
 * section to reveal or the file to open. `from` is where the Back button goes.
 */
export function resultLink(r: SearchResult, from: string): string {
  const params = new URLSearchParams();
  if (r.lessonId != null) params.set("lesson", String(r.lessonId));
  if (r.kind === "section" && r.sectionId != null) params.set("section", String(r.sectionId));
  if (r.kind === "resource" && r.resourceId != null) params.set("resource", String(r.resourceId));
  params.set("from", from);
  return `/course/${r.courseId}?${params}`;
}
