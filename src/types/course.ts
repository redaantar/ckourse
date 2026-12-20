export type CourseStatus = "in-progress" | "completed" | "not-started";
export type CourseCategory = "frontend" | "backend" | "devops" | "database" | "design" | "other";

export interface Course {
  id: number;
  title: string;
  author: string;
  completedLessons: number;
  totalLessons: number;
  status: "in-progress" | "completed" | "not-started";
  accentColor: string;
  lastWatched: string | null;
  category: string;
  folderPath: string;
  description: string | null;
  thumbnailPath: string | null;
  bookmarked: boolean;
}

export interface CourseDetail {
  courseId: number;
  totalDuration: number;
  resources: Resource[];
  sections: Section[];
}

export interface Section {
  id: number;
  title: string;
  lessons: Lesson[];
}

export interface Lesson {
  id: number;
  title: string;
  duration: number;
  completed: boolean;
  isLastWatched: boolean;
  videoPath: string;
  lastPosition: number;
  favorited: boolean;
}

export interface Resource {
  id: number;
  /** `null` for course-level resources, the owning lesson otherwise. */
  lessonId: number | null;
  title: string;
  type: string;
  path: string;
}

export interface Note {
  id: number;
  courseId: number;
  lessonId: number;
  lessonTitle: string;
  content: string;
  createdAt: string;
  updatedAt: string;
}

export interface Subtitle {
  id: number;
  lessonId: number;
  path: string;
  language: string | null;
}

export interface SaveCourseConfig {
  title: string;
  author: string;
  accentColor: string;
  category: string;
}

export interface NoteWithCourse {
  id: number;
  courseId: number;
  lessonId: number;
  lessonTitle: string;
  content: string;
  createdAt: string;
  updatedAt: string;
  courseTitle: string;
  accentColor: string;
  /** Empty when the lesson no longer exists */
  videoPath: string;
}

export type SearchResultKind = "course" | "section" | "lesson" | "resource" | "note";

export interface SearchResult {
  kind: SearchResultKind;
  /** The matched item's own name (for a note, its lesson's title). */
  title: string;
  courseId: number;
  courseTitle: string;
  accentColor: string;
  sectionId: number | null;
  sectionTitle: string | null;
  /** `null` for courses, sections, course-level files and notes whose lesson is gone. */
  lessonId: number | null;
  lessonTitle: string | null;
  resourceId: number | null;
  resourceType: string | null;
  /** For notes: the text around the match. */
  snippet: string | null;
}

export interface FavoriteLesson {
  id: number;
  lessonId: number;
  lessonTitle: string;
  duration: number;
  completed: boolean;
  lastPosition: number;
  courseId: number;
  courseTitle: string;
  accentColor: string;
  createdAt: string;
}
