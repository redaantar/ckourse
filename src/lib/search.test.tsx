import { describe, expect, it } from "vitest";
import { fold, matchesWords, queryWords, resultLink, resultPath } from "@/lib/search";
import type { SearchResult } from "@/types";

const base: SearchResult = {
  kind: "lesson",
  title: "useEffect",
  courseId: 3,
  courseTitle: "React",
  accentColor: "#000000",
  sectionId: 7,
  sectionTitle: "Hooks",
  lessonId: 42,
  lessonTitle: "useEffect",
  resourceId: null,
  resourceType: null,
  snippet: null,
};

describe("matching", () => {
  it("ignores case and accents", () => {
    expect(fold("Résumé ÉCOLE")).toBe("resume ecole");
    expect(matchesWords(queryWords("passe COMP"), "Le passé composé")).toBe(true);
  });

  it("needs every word, in any order", () => {
    expect(matchesWords(queryWords("compose passe"), "Le passé composé")).toBe(true);
    expect(matchesWords(queryWords("passe futur"), "Le passé composé")).toBe(false);
    expect(matchesWords(queryWords("   "), "anything")).toBe(true);
  });
});

describe("results", () => {
  it("builds the path from course down", () => {
    expect(resultPath(base)).toEqual(["React", "Hooks"]);
    expect(resultPath({ ...base, kind: "course", sectionTitle: null, lessonTitle: null })).toEqual([]);
    expect(
      resultPath({ ...base, kind: "resource", title: "Cheatsheet", resourceId: 9 }),
    ).toEqual(["React", "Hooks", "useEffect"]);
    expect(resultPath({ ...base, sectionTitle: "react" })).toEqual(["React"]);
  });

  it("links to the lesson, section or file", () => {
    const params = (r: SearchResult) => new URL(resultLink(r, "/notes"), "http://x").searchParams;

    const lesson = params(base);
    expect(lesson.get("lesson")).toBe("42");
    expect(lesson.get("from")).toBe("/notes");

    const section = params({ ...base, kind: "section", lessonId: null });
    expect(section.get("section")).toBe("7");
    expect(section.has("lesson")).toBe(false);

    const file = params({ ...base, kind: "resource", resourceId: 9 });
    expect(file.get("resource")).toBe("9");
    expect(file.get("lesson")).toBe("42");

    expect(resultLink({ ...base, kind: "course" }, "/").startsWith("/course/3?")).toBe(true);
  });
});
