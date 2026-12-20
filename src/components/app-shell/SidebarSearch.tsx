import { useState, useRef, useEffect, useCallback } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import {
  MagnifyingGlassIcon as MagnifyingGlass,
  BookOpenIcon as BookOpen,
  PlayCircleIcon as PlayCircle,
  FolderSimpleIcon as FolderSimple,
  NotePencilIcon as NotePencil,
  CaretRightIcon as CaretRight,
  XIcon as X,
} from "@phosphor-icons/react";
import { cn } from "@/lib/utils";
import { searchContent } from "@/lib/store";
import { resultLink, resultPath } from "@/lib/search";
import { resourceIcon } from "@/components/course-detail/ResourceList";
import type { SearchResult, SearchResultKind } from "@/types";
import { spring } from "./constants";
import { courseColor } from "@/lib/color";

const EASE_OUT = "cubic-bezier(0.16, 1, 0.3, 1)";

/** Result groups, in the order they're listed (the backend returns them in this order too). */
const GROUPS: { kind: SearchResultKind; label: string }[] = [
  { kind: "course", label: "Courses" },
  { kind: "section", label: "Sections" },
  { kind: "lesson", label: "Lessons" },
  { kind: "resource", label: "Files" },
  { kind: "note", label: "Notes" },
];

function resultIcon(r: SearchResult): React.ElementType {
  switch (r.kind) {
    case "course":
      return BookOpen;
    case "section":
      return FolderSimple;
    case "lesson":
      return PlayCircle;
    case "resource":
      return resourceIcon(r.resourceType);
    case "note":
      return NotePencil;
  }
}

function resultKey(r: SearchResult): string {
  return `${r.kind}-${r.resourceId ?? r.lessonId ?? r.sectionId ?? r.courseId}-${r.snippet ?? ""}`;
}

interface SidebarSearchProps {
  collapsed: boolean;
}

export function SidebarSearch({ collapsed }: SidebarSearchProps) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<SearchResult[]>([]);
  const [activeIndex, setActiveIndex] = useState(-1);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const debounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  // Only the newest search may show its results; an older, slower one is dropped.
  const requestRef = useRef(0);
  const navigate = useNavigate();
  const location = useLocation();

  const openModal = useCallback(() => setOpen(true), []);

  const closeModal = useCallback(() => {
    requestRef.current++;
    if (debounceRef.current) clearTimeout(debounceRef.current);
    setOpen(false);
    setQuery("");
    setResults([]);
    setActiveIndex(-1);
  }, []);

  // Focus input when modal opens
  useEffect(() => {
    if (open) {
      setTimeout(() => inputRef.current?.focus(), 50);
    }
  }, [open]);

  // "/" or ⌘K opens the modal
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const typing =
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        !!target?.isContentEditable;
      const isSlash = e.key === "/" && !typing && !e.metaKey && !e.ctrlKey;
      // Autofill and some IMEs dispatch keydown with no `key`, so guard it.
      const isCmdK = e.key?.toLowerCase() === "k" && (e.metaKey || e.ctrlKey);
      if (isSlash || isCmdK) {
        e.preventDefault();
        openModal();
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [openModal]);

  const runSearch = useCallback((q: string) => {
    const request = ++requestRef.current;
    if (!q.trim()) {
      setResults([]);
      setActiveIndex(-1);
      return;
    }
    searchContent(q)
      .then((res) => {
        if (request !== requestRef.current) return;
        setResults(res);
        setActiveIndex(res.length > 0 ? 0 : -1);
      })
      .catch((err) => console.debug("search failed", err));
  }, []);

  // Keep the highlighted row visible while arrowing through a long list
  useEffect(() => {
    listRef.current
      ?.querySelector(`[data-index="${activeIndex}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [activeIndex]);

  const handleChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const q = e.target.value;
    setQuery(q);
    if (debounceRef.current) clearTimeout(debounceRef.current);
    debounceRef.current = setTimeout(() => runSearch(q), 200);
  };

  const navigateToResult = useCallback(
    (result: SearchResult) => {
      // Back returns to where the search started. From a course page, keep that
      // page's own way back instead of bouncing between lessons.
      const sameCourse = location.pathname === `/course/${result.courseId}`;
      const from = sameCourse
        ? (new URLSearchParams(location.search).get("from") ?? "/")
        : location.pathname;
      navigate(resultLink(result, from));
      closeModal();
    },
    [navigate, closeModal, location.pathname, location.search],
  );

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActiveIndex((i) => Math.min(i + 1, results.length - 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActiveIndex((i) => Math.max(i - 1, -1));
    } else if (e.key === "Enter" && results.length > 0) {
      e.preventDefault();
      navigateToResult(results[Math.max(activeIndex, 0)]);
    } else if (e.key === "Escape") {
      closeModal();
    }
  };

  const hasResults = results.length > 0;
  const groups = GROUPS.map((g) => ({
    ...g,
    items: results.flatMap((r, index) => (r.kind === g.kind ? [{ r, index }] : [])),
  })).filter((g) => g.items.length > 0);

  return (
    <>
      {/* Sidebar trigger button */}
      <button
        onClick={openModal}
        aria-label="Search your library"
        aria-keyshortcuts="/ Meta+K"
        className={cn(
          "flex h-8 w-full items-center rounded-lg text-muted-foreground transition-colors hover:text-sidebar-foreground",
          // Collapsed, a filled field would read as the selected item; it becomes a plain icon button
          collapsed ? "justify-center px-0 hover:bg-sidebar-accent/60" : "gap-3 bg-sidebar-accent px-3",
        )}
      >
        <MagnifyingGlass className="size-4 shrink-0" />
        <div
          className="flex flex-1 items-center overflow-hidden"
          style={{
            opacity: collapsed ? 0 : 1,
            maxWidth: collapsed ? 0 : 200,
            transition: `opacity ${spring()}, max-width ${spring()}`,
          }}
        >
          <span className="font-sans text-[13px]">Search</span>
          <kbd className="ml-auto shrink-0 font-sans text-[11px] text-muted-foreground">
            ⌘K
          </kbd>
        </div>
      </button>

      {/* Backdrop */}
      <div
        className="fixed inset-0 z-50 bg-background/70 backdrop-blur-sm"
        style={{
          opacity: open ? 1 : 0,
          pointerEvents: open ? "auto" : "none",
          transition: `opacity 400ms cubic-bezier(0.32, 0.72, 0, 1)`,
        }}
        onPointerDown={closeModal}
      />

      {/* Modal */}
      <div
        className="fixed inset-0 z-50 flex items-start justify-center px-4 pt-[20vh]"
        style={{ pointerEvents: open ? "auto" : "none", visibility: open ? "visible" : "hidden", transition: open ? undefined : "visibility 0s 350ms" }}
        role="dialog"
        aria-modal="true"
        aria-label="Search"
        aria-hidden={!open}
        onPointerDown={closeModal}
      >
        <div
          className="relative w-full max-w-xl overflow-hidden rounded-2xl bg-popover shadow-pop"
          style={{
            opacity: open ? 1 : 0,
            transform: open ? "scale(1) translateY(0)" : "scale(0.96) translateY(-8px)",
            transition: `opacity 350ms ${EASE_OUT}, transform 350ms ${EASE_OUT}`,
          }}
          onPointerDown={(e) => e.stopPropagation()}
        >
          <div className="relative">
            {/* Search input row */}
            <div className="flex items-center gap-3 px-4 py-3.5">
              <MagnifyingGlass className="size-4 shrink-0 text-muted-foreground" />
              <input
                ref={inputRef}
                type="text"
                aria-label="Search your library"
                aria-activedescendant={activeIndex >= 0 ? `search-result-${activeIndex}` : undefined}
                value={query}
                onChange={handleChange}
                onKeyDown={handleKeyDown}
                placeholder="Search courses, lessons, files and notes…"
                className="flex-1 bg-transparent font-sans text-sm text-foreground placeholder:text-muted-foreground focus:outline-none"
              />
              {query ? (
                <button
                  onPointerDown={(e) => {
                    e.preventDefault();
                    setQuery("");
                    setResults([]);
                    setActiveIndex(-1);
                    inputRef.current?.focus();
                  }}
                  aria-label="Clear search"
                  className="text-muted-foreground transition-colors hover:text-foreground"
                >
                  <X className="size-4" />
                </button>
              ) : (
                <kbd className="shrink-0 rounded border border-border px-1.5 py-0.5 font-mono text-[10px] text-muted-foreground">
                  esc
                </kbd>
              )}
            </div>

            {/* Divider + results */}
            {hasResults && (
              <>
                <div className="h-px bg-border" />
                <div
                  ref={listRef}
                  role="listbox"
                  aria-label="Search results"
                  className="max-h-[min(28rem,60vh)] overflow-y-auto py-2"
                >
                  {groups.map((group, gi) => (
                    <div key={group.kind} role="group" aria-label={group.label}>
                      {gi > 0 && <div className="mx-4 my-1 h-px bg-border" />}
                      <div className="px-4 pb-1 pt-2">
                        <span className="font-mono text-[11px] font-medium uppercase tracking-wider text-muted-foreground">
                          {group.label}
                        </span>
                      </div>
                      {group.items.map(({ r, index }) => (
                        <ResultRow
                          key={resultKey(r)}
                          result={r}
                          index={index}
                          active={activeIndex === index}
                          onHover={setActiveIndex}
                          onChoose={navigateToResult}
                        />
                      ))}
                    </div>
                  ))}
                </div>
              </>
            )}

            {/* Empty state */}
            {query.trim() && !hasResults && (
              <>
                <div className="h-px bg-border" />
                <div className="px-4 py-8 text-center">
                  <p className="font-sans text-sm text-muted-foreground">
                    No results for <span className="text-foreground">"{query}"</span>
                  </p>
                </div>
              </>
            )}
          </div>
        </div>
      </div>
    </>
  );
}

interface ResultRowProps {
  result: SearchResult;
  index: number;
  active: boolean;
  onHover: (index: number) => void;
  onChoose: (result: SearchResult) => void;
}

function ResultRow({ result: r, index, active, onHover, onChoose }: ResultRowProps) {
  const Icon = resultIcon(r);
  const color = courseColor(r.accentColor);
  const path = resultPath(r);
  const isNote = r.kind === "note";

  return (
    <button
      id={`search-result-${index}`}
      data-index={index}
      role="option"
      aria-selected={active}
      tabIndex={-1}
      onPointerDown={(e) => {
        e.preventDefault();
        onChoose(r);
      }}
      onPointerMove={() => !active && onHover(index)}
      className={cn(
        "flex w-full items-center gap-3 px-4 py-2 text-left text-foreground transition-colors",
        active && "bg-secondary",
      )}
    >
      <span
        className="flex size-7 shrink-0 items-center justify-center rounded-lg"
        style={{ backgroundColor: `${color}22` }}
      >
        <Icon className="size-4" style={{ color }} weight="bold" />
      </span>
      <div className="min-w-0 flex-1">
        <div className={cn("font-sans text-sm", isNote ? "line-clamp-2" : "truncate")}>
          {isNote ? r.snippet : r.title}
        </div>
        {path.length > 0 && (
          <div className="flex min-w-0 items-center gap-1 font-sans text-xs text-muted-foreground">
            {path.map((part, i) => (
              <span key={i} className="flex min-w-0 items-center gap-1">
                {i > 0 && <CaretRight className="size-2.5 shrink-0" aria-hidden="true" />}
                <span className="truncate">{part}</span>
              </span>
            ))}
          </div>
        )}
      </div>
    </button>
  );
}
