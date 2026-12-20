import {
  useRef,
  useState,
  useCallback,
  useEffect,
  useImperativeHandle,
  forwardRef,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { useNavigate } from "react-router-dom";
import {
  PlayIcon as Play,
  PauseIcon as Pause,
  SpeakerHighIcon as SpeakerHigh,
  SpeakerLowIcon as SpeakerLow,
  SpeakerSlashIcon as SpeakerSlash,
  CornersOutIcon as CornersOut,
  CornersInIcon as CornersIn,
  SkipForwardIcon as SkipForward,
  ArrowClockwiseIcon as Clockwise,
  ArrowCounterClockwiseIcon as CounterClockwise,
  SubtitlesIcon as Subtitles,
  GaugeIcon as Gauge,
  PictureInPictureIcon as PictureInPicture,
  CaretRightIcon as CaretRight,
  GearSixIcon as GearSix,
  GoogleDriveLogoIcon as GoogleDriveLogo,
  WarningIcon as Warning,
} from "@phosphor-icons/react";
import { cn } from "@/lib/utils";
import { formatVideoTime } from "@/lib/format";
import type { Lesson, Subtitle, VideoPlayerHandle } from "@/types";
import { getSubtitleVtt } from "@/lib/store";
import {
  driveAcknowledgeAbuse,
  driveAuthStatus,
  driveConnect,
  driveCredentialsStatus,
  drivePlaybackDiagnostics,
  type DrivePlaybackDiagnostics,
} from "@/lib/drive";
import { reportError } from "@/lib/posthog";
import { EASE_OUT } from "@/lib/constants";
import { courseColor } from "@/lib/color";

interface VideoPlayerProps {
  lesson: Lesson | undefined;
  subtitles: Subtitle[];
  hasNext: boolean;
  accentColor?: string;
  autoPlay?: boolean;
  autoSkipEnabled?: boolean;
  autoSkipSeconds?: number;
  initialTime?: number | null;
  defaultSpeed?: number;
  defaultVolume?: number;
  skipSeconds?: number;
  onTimeUpdate?: (time: number) => void;
  onDurationChange?: (duration: number) => void;
  onPlayStateChange?: (playing: boolean) => void;
  onEnded?: () => void;
  onNext?: () => void;
}

const SPEED_OPTIONS = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];
const AUTO_SKIP_SECONDS = 5;
// Tick interval (ms) for the auto-skip countdown.
const AUTO_SKIP_TICK_MS = 50;

// Extract the file extension from a path or URL (lowercased, no leading dot).
function getFileExtension(path: string | undefined): string | undefined {
  if (!path) return undefined;
  // `#` and `?` are legal local filename characters, not URL delimiters.
  const isLocalPath = path.startsWith("/") || path.startsWith("\\") || /^[a-z]:[\\/]/i.test(path);
  const clean = isLocalPath ? path : path.split(/[?#]/)[0];
  const idx = clean.lastIndexOf(".");
  if (idx < 0 || idx === clean.length - 1) return undefined;
  return clean.slice(idx + 1).toLowerCase();
}

const MEDIA_ERROR_NAMES = [
  "",
  "MEDIA_ERR_ABORTED",
  "MEDIA_ERR_NETWORK",
  "MEDIA_ERR_DECODE",
  "MEDIA_ERR_SRC_NOT_SUPPORTED",
];

interface SafePlayContext {
  lessonId?: number;
  videoPath?: string;
  trigger: "autoplay" | "togglePlay" | "keyboard" | "replay" | "rebuffer";
}

// Starvation watchdog thresholds (remote sources): pause when the buffered
// runway ahead of the playhead drops below STARVE_BELOW seconds, resume once it
// recovers past RESUME_ABOVE. The gap is the hysteresis that stops flapping.
const STARVE_BELOW = 0.5;
const RESUME_ABOVE = 3;

// Seconds of media buffered ahead of the playhead, from the buffered range that
// contains it. No ranges at all reads as "unknown" (Infinity) so the watchdog
// stays quiet rather than pausing on missing data it can't see.
function bufferedAheadSeconds(v: HTMLVideoElement): number {
  const buf = v.buffered;
  if (buf.length === 0) return Number.POSITIVE_INFINITY;
  const t = v.currentTime;
  for (let i = 0; i < buf.length; i++) {
    if (buf.start(i) <= t + 0.1 && t <= buf.end(i)) return buf.end(i) - t;
  }
  return 0;
}

// Containers the app's webview plays. Anything else on Drive (MKV, AVI, WMV,
// MPEG-TS, FLV, MOV on Windows, …) fails as "no supported sources".
const PLAYABLE_DRIVE_MIME = new Set(["video/mp4", "video/webm", "video/ogg", "video/x-m4v"]);

// Drive load failures already sent to telemetry this session, keyed by
// lesson + reason, so repeated retries of one broken lesson report once.
const reportedDriveFailures = new Set<string>();

// Drive file ids the user chose to "Play anyway" despite Drive's malware/spam
// flag. If the acknowledged retry is still refused, Drive won't allow it for
// this user (only owners can acknowledge), so we stop offering the button.
const abuseAcknowledgedFiles = new Set<string>();

// Explain a failed Drive lesson from what the gdrive:// protocol recorded:
// Drive's refusal reason when it refused the download, otherwise the file's
// format when the bytes arrived but the player can't decode them.
function driveErrorMessage(diag: DrivePlaybackDiagnostics | null): string | null {
  const reason = diag?.error?.reason;
  const status = diag?.error?.status;
  if (reason === "downloadQuotaExceeded") {
    return "Google Drive has paused downloads of this video because it's been downloaded too many times. Try again in a few hours, or make a copy in your own Drive and import that.";
  }
  if (reason === "cannotDownloadAbusiveFile") {
    // Reached only after the user already chose "Play anyway" and Drive still
    // refused: Drive lets only a file's owner acknowledge the warning.
    return "Google Drive flagged this video as possible malware or spam and won't let you download it. Only its owner can get it unblocked.";
  }
  if (reason === "notAVideo") {
    return "This Drive item isn't a video file, so it can't be played.";
  }
  if (reason === "userRateLimitExceeded" || reason === "rateLimitExceeded" || status === 429) {
    return "Google Drive is limiting requests right now. Wait a minute and try again.";
  }
  if (reason === "notFound" || status === 404) {
    return "This video is no longer on Google Drive, or you've lost access to it. If the course folder moved, import it again.";
  }
  if (status === 403) {
    return "Google Drive won't let you download this video. The owner may have turned off downloads or removed your access.";
  }
  if (reason === "network") return null; // the generic connection message fits
  if (!diag?.error && diag?.mimeType && !PLAYABLE_DRIVE_MIME.has(diag.mimeType)) {
    return `This video's format (${diag.mimeType}) can't be played in Ckourse. Convert it to MP4 and upload it to Drive again.`;
  }
  return null;
}

// HTMLMediaElement.play() returns a Promise that rejects with NotSupportedError,
// NotAllowedError, AbortError, etc. Catch it explicitly so it doesn't surface as
// an unhandled promise rejection, and report to PostHog with media diagnostics.
// AbortError is normal (e.g. play() interrupted by a new load) and not reported.
function safePlay(video: HTMLVideoElement | null, ctx: SafePlayContext) {
  if (!video) return;
  const result = video.play();
  if (!result || typeof result.catch !== "function") return;
  result.catch((err: unknown) => {
    const name = err instanceof DOMException ? err.name : undefined;
    if (name === "AbortError") return;
    const mediaErr = video.error;
    reportError(err, "VideoPlayer.safePlay", {
      trigger: ctx.trigger,
      lessonId: ctx.lessonId,
      videoPath: ctx.videoPath,
      videoExtension: getFileExtension(ctx.videoPath ?? video.currentSrc),
      currentSrc: video.currentSrc,
      readyState: video.readyState,
      networkState: video.networkState,
      videoWidth: video.videoWidth,
      videoHeight: video.videoHeight,
      duration: Number.isFinite(video.duration) ? video.duration : null,
      currentTime: video.currentTime,
      muted: video.muted,
      volume: video.volume,
      playbackRate: video.playbackRate,
      mediaErrorCode: mediaErr?.code,
      mediaErrorName: mediaErr ? MEDIA_ERROR_NAMES[mediaErr.code] : undefined,
      mediaErrorMessage: mediaErr?.message,
      userAgent: navigator.userAgent,
    });
  });
}

// Wrap a fullscreen / PiP promise so DOMException rejections get reported
// instead of becoming unhandled rejections. NotAllowedError is benign (user
// gesture missing or denied) so it's filtered out.
function safeDomPromise(
  promise: Promise<unknown> | undefined,
  source: string,
  extra?: Record<string, unknown>,
) {
  if (!promise || typeof promise.catch !== "function") return;
  promise.catch((err: unknown) => {
    const name = err instanceof DOMException ? err.name : undefined;
    if (name === "AbortError" || name === "NotAllowedError") return;
    reportError(err, source, extra);
  });
}

const SUB_SIZE_OPTIONS = [
  { label: "Small", value: 14 },
  { label: "Medium", value: 18 },
  { label: "Large", value: 24 },
  { label: "XL", value: 32 },
] as const;

const SUB_COLOR_OPTIONS = [
  { label: "White", value: "#FFFFFF" },
  { label: "Yellow", value: "#FFFF00" },
  { label: "Cyan", value: "#00FFFF" },
  { label: "Lime", value: "#C8F135" },
] as const;

const SUB_BG_OPTIONS = [
  { label: "75%", value: 0.75 },
  { label: "50%", value: 0.5 },
  { label: "25%", value: 0.25 },
  { label: "None", value: 0 },
] as const;

const SUB_BOTTOM_OPTIONS = [
  { label: "Low", value: 8 },
  { label: "Default", value: 14 },
  { label: "Mid", value: 22 },
  { label: "High", value: 32 },
] as const;

interface SubtitleStyle {
  fontSize: number;
  color: string;
  bgOpacity: number;
  bottomPct: number;
}

const SUB_STYLE_KEY = "ckourse:subtitle-style";

const DEFAULT_SUB_STYLE: SubtitleStyle = {
  fontSize: 18,
  color: "#FFFFFF",
  bgOpacity: 0.75,
  bottomPct: 14,
};

function loadSubStyle(): SubtitleStyle {
  try {
    const raw = localStorage.getItem(SUB_STYLE_KEY);
    if (raw) return { ...DEFAULT_SUB_STYLE, ...JSON.parse(raw) };
  } catch {
    // ignore
  }
  return DEFAULT_SUB_STYLE;
}

export const VideoPlayer = forwardRef<VideoPlayerHandle, VideoPlayerProps>(function VideoPlayer({
  lesson,
  subtitles,
  hasNext,
  accentColor,
  autoPlay,
  autoSkipEnabled = true,
  autoSkipSeconds = AUTO_SKIP_SECONDS,
  initialTime,
  defaultSpeed = 1,
  defaultVolume = 100,
  skipSeconds = 10,
  onTimeUpdate,
  onDurationChange,
  onPlayStateChange,
  onEnded,
  onNext,
}, ref) {
  const navigate = useNavigate();
  const containerRef = useRef<HTMLDivElement>(null);
  const videoRef = useRef<HTMLVideoElement>(null);
  const hideTimeoutRef = useRef<ReturnType<typeof setTimeout>>(null);
  const seekBarRef = useRef<HTMLDivElement>(null);
  const pendingSeekRef = useRef<number | null>(null);
  // Track whether we've applied initial setup for the current lesson
  const initialSeekAppliedRef = useRef<number | null>(null);

  useImperativeHandle(ref, () => ({
    seekTo(seconds: number) {
      if (videoRef.current) {
        // Until the lesson's start position is applied it would overwrite this seek, so hand it over
        if (videoRef.current.readyState < 1 || initialSeekAppliedRef.current === null) pendingSeekRef.current = seconds;
        if (videoRef.current.readyState >= 1) videoRef.current.currentTime = seconds;
        setVideoTime(seconds);
        onTimeUpdate?.(seconds);
      }
    },
    pause() {
      if (videoRef.current && !videoRef.current.paused) {
        videoRef.current.pause();
      }
    },
  }), [onTimeUpdate]);

  const [videoTime, setVideoTime] = useState(0);
  const [videoDuration, setVideoDuration] = useState(0);
  const [isPlaying, setIsPlaying] = useState(false);
  const [isBuffering, setIsBuffering] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  // True when the load failure is a Drive auth problem (token expired/revoked):
  // the fix is reconnecting Drive, not retrying the network.
  const [needsReconnect, setNeedsReconnect] = useState(false);
  // True when Drive credentials are missing entirely (cleared in Settings):
  // reconnecting can't work, the user must re-add credentials in Settings.
  const [needsSetup, setNeedsSetup] = useState(false);
  // True when Drive flagged the file as possible malware/spam: the user can
  // choose to play it anyway, at their own risk.
  const [needsAbuseAck, setNeedsAbuseAck] = useState(false);
  const [isMuted, setIsMuted] = useState(false);
  const [volume, setVolume] = useState(defaultVolume / 100);
  const [showControls, setShowControls] = useState(true);
  const [showVolumeSlider, setShowVolumeSlider] = useState(false);
  const [showSpeedMenu, setShowSpeedMenu] = useState(false);
  const [showSubtitleMenu, setShowSubtitleMenu] = useState(false);
  const [playbackSpeed, setPlaybackSpeed] = useState(defaultSpeed);
  const [activeSubtitleIdx, setActiveSubtitleIdx] = useState(-1);
  const [isSeeking, setIsSeeking] = useState(false);
  const [seekPreviewTime, setSeekPreviewTime] = useState<number | null>(null);
  const [seekPreviewX, setSeekPreviewX] = useState(0);
  const [hasEnded, setHasEnded] = useState(false);
  const [buffered, setBuffered] = useState(0);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [subStyle, setSubStyle] = useState<SubtitleStyle>(loadSubStyle);
  const [subMenuView, setSubMenuView] = useState<"tracks" | "settings">(
    "tracks",
  );
  const [autoSkipRemaining, setAutoSkipRemaining] = useState(autoSkipSeconds);
  const [autoSkipCancelled, setAutoSkipCancelled] = useState(false);

  // True while the starvation watchdog has the element paused waiting for data.
  // The UI keeps reading "playing" (spinner up, pause icon) the whole time.
  const starvedRef = useRef(false);
  // Mirrors isSeeking for handlers that shouldn't re-render to see it.
  const isSeekingRef = useRef(false);

  // Identifies the lesson currently shown, so async error handling can tell
  // when the user moved to another lesson while it was awaiting.
  const lessonKey = lesson ? `${lesson.id}:${lesson.videoPath}` : null;
  const lessonKeyRef = useRef(lessonKey);
  lessonKeyRef.current = lessonKey;

  const isRemoteSource =
    !!lesson &&
    (lesson.videoPath.startsWith("gdrive:") || lesson.videoPath.startsWith("srv:"));

  // Auto-skip countdown when video ends
  const autoSkipFiredRef = useRef(false);
  useEffect(() => {
    if (!hasEnded || !hasNext || !autoSkipEnabled || autoSkipCancelled) {
      setAutoSkipRemaining(autoSkipSeconds);
      autoSkipFiredRef.current = false;
      return;
    }
    if (autoSkipFiredRef.current) return;
    if (autoSkipRemaining <= 0) {
      autoSkipFiredRef.current = true;
      onNext?.();
      return;
    }
    const tick = AUTO_SKIP_TICK_MS / 1000;
    const timer = setTimeout(() => {
      setAutoSkipRemaining((t) => t - tick);
    }, AUTO_SKIP_TICK_MS);
    return () => clearTimeout(timer);
  }, [hasEnded, hasNext, autoSkipEnabled, autoSkipCancelled, autoSkipRemaining, autoSkipSeconds, onNext]);

  // Reset auto-skip cancelled state when lesson changes
  useEffect(() => {
    setAutoSkipCancelled(false);
  }, [lesson?.id]);

  // Persist subtitle style to localStorage
  useEffect(() => {
    localStorage.setItem(SUB_STYLE_KEY, JSON.stringify(subStyle));
  }, [subStyle]);

  // Parsed subtitle cues per track index
  const [parsedTracks, setParsedTracks] = useState<
    Map<number, { start: number; end: number; text: string }[]>
  >(new Map());

  // Track preferred subtitle language and speed across lesson changes
  const preferredSubLangRef = useRef<string | null>(null);
  const playbackSpeedRef = useRef(playbackSpeed);

  // Each source has its own streaming protocol: local lessons read from disk via
  // `stream://`, Drive lessons store `gdrive:<fileId>`, and lessons on a saved
  // server store `srv:<serverId>:<path>`. All three support range requests, so
  // seeking works the same way everywhere.
  const [prepared, setPrepared] = useState<{ path: string; src: string } | null>(null);
  const [prepareAttempt, setPrepareAttempt] = useState(0);
  const needsPreparation = !!lesson && !isRemoteSource && getFileExtension(lesson.videoPath) === "ts";
  const videoSrc = lesson
    ? needsPreparation
      ? prepared?.path === lesson.videoPath ? prepared.src : undefined
      : lesson.videoPath.startsWith("gdrive:")
        ? convertFileSrc(lesson.videoPath.slice("gdrive:".length), "gdrive")
        : lesson.videoPath.startsWith("srv:")
          ? convertFileSrc(lesson.videoPath.slice("srv:".length), "srv")
          : convertFileSrc(lesson.videoPath, "stream")
    : undefined;

  useEffect(() => {
    if (!needsPreparation || !lesson) return;
    let cancelled = false;
    let settled = false;
    const path = lesson.videoPath;
    const requestId = crypto.randomUUID();
    setPrepared(null);
    setLoadError(null);
    setIsBuffering(true);
    invoke<string>("prepare_local_video", { path, requestId })
      .then((playbackPath) => {
        if (!cancelled) setPrepared({ path, src: convertFileSrc(playbackPath, "stream") });
      })
      .catch((error: unknown) => {
        if (!cancelled) {
          setIsBuffering(false);
          setLoadError(String(error));
        }
      })
      .finally(() => {
        settled = true;
      });
    return () => {
      cancelled = true;
      // Stop the encode (or drop it from the queue) so switching lessons
      // doesn't leave ffmpeg working on a video nobody is waiting for.
      if (!settled) {
        invoke("cancel_local_video_preparation", { requestId }).catch(() => {});
      }
    };
  }, [lesson?.id, lesson?.videoPath, needsPreparation, prepareAttempt]);

  // Reset state when lesson changes
  useEffect(() => {
    setHasEnded(false);
    setVideoTime(0);
    setVideoDuration(0);
    setIsPlaying(false);
    setLoadError(null);
    setNeedsReconnect(false);
    setNeedsSetup(false);
    setNeedsAbuseAck(false);
    // Start in the buffering state so the spinner shows immediately while the
    // new source loads (the `waiting` event doesn't fire during initial metadata
    // fetch); `canplay`/`playing` clear it once the video is ready.
    setIsBuffering(!!lesson);
    setShowControls(true);
    setParsedTracks(new Map());
    setBuffered(0);
    starvedRef.current = false;
  }, [lesson?.id]);

  // Restore subtitle selection by language when lesson changes
  useEffect(() => {
    if (preferredSubLangRef.current && subtitles.length > 0) {
      const idx = subtitles.findIndex(
        (s) => s.language === preferredSubLangRef.current,
      );
      setActiveSubtitleIdx(idx >= 0 ? idx : -1);
    }
  }, [lesson?.id, subtitles]);


  // Reset the flag when lesson changes
  useEffect(() => {
    initialSeekAppliedRef.current = null;
    pendingSeekRef.current = null;
  }, [lesson?.id]);

  // Apply initial position, speed, volume, and autoplay when video is ready
  // initialTime === null means "settings not loaded yet" — wait before applying
  useEffect(() => {
    if (!videoRef.current || !lesson?.id) return;
    if (initialTime === null) return; // settings not ready yet
    if (initialSeekAppliedRef.current === lesson.id) return;
    const video = videoRef.current;

    const applyInitial = () => {
      if (initialSeekAppliedRef.current === lesson.id) return;
      initialSeekAppliedRef.current = lesson.id;
      const startAt = pendingSeekRef.current ?? initialTime;
      pendingSeekRef.current = null;
      if (startAt && startAt > 0 && startAt < video.duration) {
        video.currentTime = startAt;
      }
      video.playbackRate = playbackSpeedRef.current;
      video.volume = defaultVolume / 100;
      if (autoPlay) {
        safePlay(video, {
          trigger: "autoplay",
          lessonId: lesson.id,
          videoPath: lesson.videoPath,
        });
      }
    };

    // If metadata is already loaded, apply immediately
    if (video.readyState >= 1) {
      applyInitial();
    } else {
      video.addEventListener("loadedmetadata", applyInitial);
      return () => video.removeEventListener("loadedmetadata", applyInitial);
    }
  }, [lesson?.id, initialTime, autoPlay, defaultVolume]);

  // Parse subtitle files into cue arrays
  useEffect(() => {
    setParsedTracks(new Map());
    if (subtitles.length === 0) return;

    let cancelled = false;
    Promise.all(
      subtitles.map(async (sub, idx) => {
        // A subtitle file that was moved or deleted since import shouldn't take
        // the lesson's other tracks down with it: that track just has no cues.
        const vtt = await getSubtitleVtt(sub.path).catch((err: unknown) => {
          console.warn("[subtitles] couldn't load", sub.path, err);
          return "";
        });
        return [idx, parseVttCues(vtt)] as [
          number,
          { start: number; end: number; text: string }[],
        ];
      }),
    ).then((entries) => {
      if (!cancelled) setParsedTracks(new Map(entries));
    });

    return () => {
      cancelled = true;
    };
  }, [subtitles]);

  // Get the active cue text for the current time
  const activeCueText =
    activeSubtitleIdx >= 0
      ? getActiveCue(parsedTracks.get(activeSubtitleIdx), videoTime)
      : null;

  // Auto-hide controls
  const resetHideTimer = useCallback(() => {
    setShowControls(true);
    if (hideTimeoutRef.current) clearTimeout(hideTimeoutRef.current);
    hideTimeoutRef.current = setTimeout(() => {
      if (videoRef.current && !videoRef.current.paused) {
        setShowControls(false);
        setShowSpeedMenu(false);
        setShowSubtitleMenu(false);
        setShowVolumeSlider(false);
      }
    }, 3000);
  }, []);

  const handleMouseMove = useCallback(() => {
    resetHideTimer();
  }, [resetHideTimer]);

  const handleMouseLeave = useCallback(() => {
    if (videoRef.current && !videoRef.current.paused) {
      if (hideTimeoutRef.current) clearTimeout(hideTimeoutRef.current);
      hideTimeoutRef.current = setTimeout(() => {
        setShowControls(false);
        setShowSpeedMenu(false);
        setShowSubtitleMenu(false);
        setShowVolumeSlider(false);
      }, 800);
    }
  }, []);

  useEffect(() => {
    function handleKeyDown(e: KeyboardEvent) {
      if (!videoRef.current) return;
      // Don't capture when typing in inputs
      const tag = (e.target as HTMLElement).tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if ((e.target as HTMLElement).isContentEditable) return;

      const v = videoRef.current;
      switch (e.key) {
        case "Escape":
          setShowSpeedMenu(false);
          setShowSubtitleMenu(false);
          if (document.fullscreenElement) {
            e.preventDefault();
            safeDomPromise(
              document.exitFullscreen(),
              "VideoPlayer.exitFullscreen",
              { trigger: "escape" },
            );
          }
          break;
        case " ":
        case "k":
          e.preventDefault();
          // togglePlay knows about ended/starved states; keep one code path.
          togglePlay();
          resetHideTimer();
          break;
        case "ArrowLeft":
          e.preventDefault();
          v.currentTime = Math.max(0, v.currentTime - skipSeconds);
          resetHideTimer();
          break;
        case "ArrowRight":
          e.preventDefault();
          v.currentTime = Math.min(v.duration, v.currentTime + skipSeconds);
          resetHideTimer();
          break;
        case "ArrowUp":
          e.preventDefault();
          v.volume = Math.min(1, v.volume + 0.1);
          setVolume(v.volume);
          if (v.muted) {
            v.muted = false;
            setIsMuted(false);
          }
          resetHideTimer();
          break;
        case "ArrowDown":
          e.preventDefault();
          v.volume = Math.max(0, v.volume - 0.1);
          setVolume(v.volume);
          resetHideTimer();
          break;
        case "f":
          e.preventDefault();
          toggleFullscreen();
          break;
        case "m":
          e.preventDefault();
          toggleMute();
          resetHideTimer();
          break;
        case "j":
          e.preventDefault();
          v.currentTime = Math.max(0, v.currentTime - skipSeconds);
          resetHideTimer();
          break;
        case "l":
          e.preventDefault();
          v.currentTime = Math.min(v.duration, v.currentTime + skipSeconds);
          resetHideTimer();
          break;
        case "c":
          e.preventDefault();
          cycleSubtitles();
          resetHideTimer();
          break;
        case "p":
          e.preventDefault();
          togglePiP();
          break;
        case ",":
          if (e.shiftKey) {
            e.preventDefault();
            const idx = SPEED_OPTIONS.indexOf(playbackSpeed);
            if (idx > 0) changeSpeed(SPEED_OPTIONS[idx - 1]);
          }
          break;
        case ".":
          if (e.shiftKey) {
            e.preventDefault();
            const idx = SPEED_OPTIONS.indexOf(playbackSpeed);
            if (idx < SPEED_OPTIONS.length - 1)
              changeSpeed(SPEED_OPTIONS[idx + 1]);
          }
          break;
      }
    }

    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [playbackSpeed, hasEnded, skipSeconds, resetHideTimer]);

  const togglePlay = useCallback(() => {
    if (!videoRef.current) return;
    if (hasEnded) {
      handleReplay();
      return;
    }
    if (starvedRef.current) {
      // The watchdog paused the element but the UI still reads "playing" — a
      // toggle here means the user wants a real pause.
      starvedRef.current = false;
      setIsBuffering(false);
      setIsPlaying(false);
      onPlayStateChange?.(false);
      setShowControls(true);
      return;
    }
    if (videoRef.current.paused) {
      safePlay(videoRef.current, {
        trigger: "togglePlay",
        lessonId: lesson?.id,
        videoPath: lesson?.videoPath,
      });
    } else {
      videoRef.current.pause();
    }
  }, [hasEnded, lesson?.id, lesson?.videoPath, onPlayStateChange]);

  const toggleMute = useCallback(() => {
    if (!videoRef.current) return;
    videoRef.current.muted = !videoRef.current.muted;
    setIsMuted(videoRef.current.muted);
  }, []);

  const handleVolumeChange = useCallback((e: React.ChangeEvent<HTMLInputElement>) => {
    if (!videoRef.current) return;
    const val = parseFloat(e.target.value);
    videoRef.current.volume = val;
    setVolume(val);
    if (val === 0) {
      videoRef.current.muted = true;
      setIsMuted(true);
    } else if (videoRef.current.muted) {
      videoRef.current.muted = false;
      setIsMuted(false);
    }
  }, []);

  const changeSpeed = useCallback((speed: number) => {
    if (!videoRef.current) return;
    videoRef.current.playbackRate = speed;
    setPlaybackSpeed(speed);
    playbackSpeedRef.current = speed;
    setShowSpeedMenu(false);
  }, []);

  const cycleSubtitles = useCallback(() => {
    if (subtitles.length === 0) return;
    setActiveSubtitleIdx((prev) => {
      const next = prev + 1 >= subtitles.length ? -1 : prev + 1;
      preferredSubLangRef.current =
        next >= 0 ? (subtitles[next].language ?? null) : null;
      return next;
    });
  }, [subtitles]);

  const selectSubtitle = useCallback(
    (idx: number) => {
      setActiveSubtitleIdx(idx);
      preferredSubLangRef.current =
        idx >= 0 ? (subtitles[idx]?.language ?? null) : null;
      setShowSubtitleMenu(false);
    },
    [subtitles],
  );

  // Fullscreen via DOM Fullscreen API (enabled by macos-private-api on macOS)
  const toggleFullscreen = useCallback(() => {
    if (document.fullscreenElement) {
      safeDomPromise(
        document.exitFullscreen(),
        "VideoPlayer.exitFullscreen",
        { trigger: "toggle" },
      );
    } else {
      safeDomPromise(
        containerRef.current?.requestFullscreen(),
        "VideoPlayer.requestFullscreen",
        { trigger: "toggle" },
      );
    }
  }, []);

  // Sync isFullscreen state with DOM fullscreen changes
  useEffect(() => {
    const handleChange = () => {
      setIsFullscreen(!!document.fullscreenElement);
    };
    document.addEventListener("fullscreenchange", handleChange);
    return () => document.removeEventListener("fullscreenchange", handleChange);
  }, []);

  const togglePiP = useCallback(() => {
    if (!videoRef.current) return;
    if (document.pictureInPictureElement) {
      safeDomPromise(
        document.exitPictureInPicture(),
        "VideoPlayer.exitPiP",
      );
    } else {
      safeDomPromise(
        videoRef.current.requestPictureInPicture(),
        "VideoPlayer.requestPiP",
        { videoSrc: videoRef.current.currentSrc },
      );
    }
  }, []);

  const skipForward = useCallback(() => {
    if (!videoRef.current) return;
    videoRef.current.currentTime = Math.min(
      videoRef.current.duration,
      videoRef.current.currentTime + skipSeconds,
    );
    resetHideTimer();
  }, [resetHideTimer, skipSeconds]);

  const skipBackward = useCallback(() => {
    if (!videoRef.current) return;
    videoRef.current.currentTime = Math.max(
      0,
      videoRef.current.currentTime - skipSeconds,
    );
    resetHideTimer();
  }, [resetHideTimer, skipSeconds]);

  const handleReplay = useCallback(() => {
    if (!videoRef.current) return;
    videoRef.current.currentTime = 0;
    safePlay(videoRef.current, {
      trigger: "replay",
      lessonId: lesson?.id,
      videoPath: lesson?.videoPath,
    });
    setHasEnded(false);
  }, [lesson?.id, lesson?.videoPath]);

  const handleDoubleClick = useCallback(() => {
    toggleFullscreen();
  }, [toggleFullscreen]);

  // Grey "loaded" bar — the buffered range the playhead is inside, like
  // YouTube. Ranges elsewhere (left over from seeks) don't count: they'd show
  // runway the playhead doesn't actually have.
  const updateBuffered = useCallback(() => {
    const v = videoRef.current;
    if (!v || !v.duration) return;
    const buf = v.buffered;
    const t = v.currentTime;
    let end = 0;
    for (let i = 0; i < buf.length; i++) {
      if (buf.start(i) <= t + 0.1 && t <= buf.end(i)) {
        end = buf.end(i);
        break;
      }
    }
    setBuffered(end / v.duration);
  }, []);

  const handleTimeUpdate = useCallback(() => {
    if (!videoRef.current) return;
    // While dragging the seek bar the drag owns the playhead display.
    if (isSeekingRef.current) return;
    const t = videoRef.current.currentTime;
    setVideoTime(t);
    onTimeUpdate?.(t);
    updateBuffered();
  }, [onTimeUpdate, updateBuffered]);

  const handleDurationChange = useCallback(() => {
    if (videoRef.current) {
      const dur = videoRef.current.duration;
      setVideoDuration(dur);
      onDurationChange?.(dur);
    }
  }, [onDurationChange]);

  const handlePlay = useCallback(() => {
    setIsPlaying(true);
    setHasEnded(false);
    onPlayStateChange?.(true);
    resetHideTimer();
  }, [onPlayStateChange, resetHideTimer]);

  const handlePause = useCallback(() => {
    // A watchdog pause isn't a user pause: keep the UI in "playing + buffering".
    if (starvedRef.current) return;
    setIsPlaying(false);
    setIsBuffering(false);
    onPlayStateChange?.(false);
    setShowControls(true);
    if (hideTimeoutRef.current) clearTimeout(hideTimeoutRef.current);
  }, [onPlayStateChange]);

  const handleEnded = useCallback(() => {
    setHasEnded(true);
    setIsPlaying(false);
    setIsBuffering(false);
    setShowControls(true);
    onPlayStateChange?.(false);
    onEnded?.();
  }, [onEnded, onPlayStateChange]);

  // Buffering state: `waiting`/`stalled` fire when playback is starved (common
  // for streamed Drive videos while the next block is fetched); `playing`/
  // `canplay`/`seeked` clear it.
  const handleWaiting = useCallback(() => setIsBuffering(true), []);
  const handlePlaying = useCallback(() => setIsBuffering(false), []);
  // `canplay` fires with only a couple of frames decoded — while the starvation
  // watchdog is holding playback it's not enough, so keep the spinner up.
  const handleCanPlay = useCallback(() => setIsBuffering(starvedRef.current), []);

  // YouTube-style rebuffering for streamed sources. When data arrives slower
  // than playback, WKWebView happily lets the media clock keep running and then
  // skips frames to catch up — the "progress moves but the picture froze" bug.
  // Watch the buffered runway ourselves: pause the element (spinner up, UI
  // still "playing") when it runs dry, resume once a few seconds are buffered.
  useEffect(() => {
    if (!isRemoteSource) return;
    const id = setInterval(() => {
      const v = videoRef.current;
      if (!v || hasEnded || loadError) return;
      if (starvedRef.current) {
        const ahead = bufferedAheadSeconds(v);
        const bufferedToEnd =
          Number.isFinite(v.duration) &&
          Number.isFinite(ahead) &&
          v.currentTime + ahead >= v.duration - 0.3;
        if (ahead >= RESUME_ABOVE || bufferedToEnd) {
          starvedRef.current = false;
          setIsBuffering(false);
          safePlay(v, {
            trigger: "rebuffer",
            lessonId: lesson?.id,
            videoPath: lesson?.videoPath,
          });
        }
      } else {
        if (v.paused || v.seeking || !v.duration) return;
        const ahead = bufferedAheadSeconds(v);
        if (ahead < STARVE_BELOW && v.currentTime < v.duration - 1) {
          starvedRef.current = true;
          setIsBuffering(true);
          v.pause();
        }
      }
    }, 250);
    return () => clearInterval(id);
  }, [isRemoteSource, hasEnded, loadError, lesson?.id, lesson?.videoPath]);

  // Recover from a load/network error: clear the error, re-fetch the source, and
  // resume from where we were. The buffered chunk in our Drive proxy makes retry cheap.
  const handleRetry = useCallback(() => {
    const v = videoRef.current;
    if (!v) return;
    if (needsPreparation && !videoSrc) {
      setPrepareAttempt((attempt) => attempt + 1);
      return;
    }
    const resumeAt = videoTime;
    starvedRef.current = false;
    setLoadError(null);
    setNeedsReconnect(false);
    setNeedsSetup(false);
    setNeedsAbuseAck(false);
    setIsBuffering(true);
    v.load();
    const onReady = () => {
      if (resumeAt > 0 && resumeAt < v.duration) v.currentTime = resumeAt;
      safePlay(v, { trigger: "replay", lessonId: lesson?.id, videoPath: lesson?.videoPath });
      v.removeEventListener("loadedmetadata", onReady);
    };
    v.addEventListener("loadedmetadata", onReady);
  }, [videoTime, lesson?.id, lesson?.videoPath, needsPreparation, videoSrc]);

  // Decide which load-error message to show. Drive lessons can fail because the
  // access/refresh token lapsed (test-mode tokens expire ~weekly), which looks
  // like a generic media error but is fixed by reconnecting, not retrying.
  const surfaceLoadError = useCallback(async () => {
    const key = lessonKeyRef.current;
    // After each await: bail if the user switched lessons in the meantime, so
    // this lesson's error doesn't land on the next one.
    const stale = () => lessonKeyRef.current !== key;
    setIsBuffering(false);
    setNeedsReconnect(false);
    setNeedsSetup(false);
    setNeedsAbuseAck(false);
    if (!navigator.onLine) {
      setLoadError("You're offline. Reconnect to keep watching.");
      return;
    }
    if (lesson?.videoPath.startsWith("gdrive:")) {
      // Credentials cleared entirely → reconnecting can't help; send to Settings.
      const credsSet = await driveCredentialsStatus().catch(() => true);
      if (stale()) return;
      if (!credsSet) {
        setNeedsSetup(true);
        setLoadError("Google Drive isn't set up. Add your credentials in Settings to watch this course.");
        return;
      }
      // Credentials present but the token lapsed → reconnecting fixes it.
      const connected = await driveAuthStatus()
        .then((s) => s.connected)
        .catch(() => true); // on an inconclusive check, fall back to the generic message
      if (stale()) return;
      if (!connected) {
        setNeedsReconnect(true);
        setLoadError("Your Google Drive connection expired. Reconnect to keep watching.");
        return;
      }
      // Connected, so the failure is about this one file. Ask the protocol why
      // and report it: the media error alone says only "no supported sources".
      const fileId = lesson.videoPath.slice("gdrive:".length);
      const diag = await drivePlaybackDiagnostics(fileId).catch(() => null);
      if (stale()) return;
      const media = videoRef.current?.error;
      const reason = diag?.error?.reason ?? diag?.mimeType ?? "unknown";
      // Network failures are the user's connection, not a Drive problem worth
      // reporting. No Drive file ids or Drive's free-text message (it can
      // include file names) leave the machine.
      const reportKey = `${lesson.id}:${reason}`;
      if (
        navigator.onLine &&
        diag?.error?.reason !== "network" &&
        !reportedDriveFailures.has(reportKey)
      ) {
        reportedDriveFailures.add(reportKey);
        reportError(
          new Error(`Drive playback failed: ${reason}`),
          "VideoPlayer.driveLoadError",
          {
            lessonId: lesson.id,
            driveStatus: diag?.error?.status,
            driveReason: diag?.error?.reason,
            driveMimeType: diag?.mimeType,
            driveSize: diag?.size,
            mediaErrorCode: media?.code,
            mediaErrorMessage: media?.message,
          },
        );
      }
      if (
        diag?.error?.reason === "cannotDownloadAbusiveFile" &&
        !abuseAcknowledgedFiles.has(fileId)
      ) {
        setNeedsAbuseAck(true);
        setLoadError(
          "Google Drive flagged this video as possible malware or spam. You can play it anyway, at your own risk.",
        );
        return;
      }
      const message = driveErrorMessage(diag);
      if (message) {
        setLoadError(message);
        return;
      }
    }
    if (lesson?.videoPath.startsWith("srv:")) {
      setLoadError(
        "Couldn't reach the server for this lesson. Check it's online and that the course folder hasn't moved.",
      );
      return;
    }
    setLoadError("Couldn't load this video. Check your connection and try again.");
  }, [lesson?.videoPath, lesson?.id]);

  // Reconnect Drive (opens the system browser), then retry from where we were.
  const handleReconnect = useCallback(async () => {
    try {
      await driveConnect();
    } catch {
      return; // user cancelled or it failed — leave the error showing
    }
    handleRetry();
  }, [handleRetry]);

  // The user accepted Drive's malware/spam warning: tell the protocol to stream
  // this file with acknowledgement, then retry from where we were.
  const handlePlayAnyway = useCallback(async () => {
    if (!lesson?.videoPath.startsWith("gdrive:")) return;
    const fileId = lesson.videoPath.slice("gdrive:".length);
    try {
      await driveAcknowledgeAbuse(fileId);
    } catch {
      return; // leave the warning showing
    }
    abuseAcknowledgedFiles.add(fileId);
    handleRetry();
  }, [lesson?.videoPath, handleRetry]);

  // Auto-retry once the network comes back while an error is showing. Skip it for
  // auth failures — coming back online won't refresh an expired Drive token — and
  // for Drive's malware flag, which waits on the user's choice.
  useEffect(() => {
    if (!loadError || needsReconnect || needsSetup || needsAbuseAck) return;
    const onOnline = () => handleRetry();
    window.addEventListener("online", onOnline);
    return () => window.removeEventListener("online", onOnline);
  }, [loadError, needsReconnect, needsSetup, needsAbuseAck, handleRetry]);

  const getSeekRatio = (e: ReactMouseEvent | MouseEvent) => {
    if (!seekBarRef.current) return 0;
    const rect = seekBarRef.current.getBoundingClientRect();
    return Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
  };

  const handleSeekMouseDown = useCallback(
    (e: ReactMouseEvent<HTMLDivElement>) => {
      if (!videoRef.current || !videoDuration) return;
      e.preventDefault();
      setIsSeeking(true);
      isSeekingRef.current = true;

      const commit = (r: number) => {
        if (videoRef.current) videoRef.current.currentTime = r * videoDuration;
      };
      let ratio = getSeekRatio(e);
      setVideoTime(ratio * videoDuration);
      // Local files scrub live. Remote sources commit only on release — every
      // scrub position would otherwise fire its own network fetches, and on a
      // slow connection those bury the position the user actually lands on.
      if (!isRemoteSource) commit(ratio);

      const handleMouseMove = (ev: MouseEvent) => {
        ratio = getSeekRatio(ev);
        setVideoTime(ratio * videoDuration);
        if (!isRemoteSource) commit(ratio);
      };

      const handleMouseUp = () => {
        commit(ratio);
        setIsSeeking(false);
        isSeekingRef.current = false;
        window.removeEventListener("mousemove", handleMouseMove);
        window.removeEventListener("mouseup", handleMouseUp);
      };

      window.addEventListener("mousemove", handleMouseMove);
      window.addEventListener("mouseup", handleMouseUp);
    },
    [videoDuration, isRemoteSource],
  );

  const handleSeekHover = useCallback(
    (e: ReactMouseEvent<HTMLDivElement>) => {
      if (!seekBarRef.current || !videoDuration) return;
      const rect = seekBarRef.current.getBoundingClientRect();
      const ratio = Math.max(
        0,
        Math.min(1, (e.clientX - rect.left) / rect.width),
      );
      setSeekPreviewTime(ratio * videoDuration);
      setSeekPreviewX(e.clientX - rect.left);
    },
    [videoDuration],
  );

  const handleSeekLeave = useCallback(() => {
    setSeekPreviewTime(null);
  }, []);

  useEffect(() => {
    if (!showSpeedMenu && !showSubtitleMenu) return;
    const handleClick = () => {
      setShowSpeedMenu(false);
      setShowSubtitleMenu(false);
    };
    // Delay to avoid closing immediately
    const timer = setTimeout(
      () => window.addEventListener("click", handleClick),
      0,
    );
    return () => {
      clearTimeout(timer);
      window.removeEventListener("click", handleClick);
    };
  }, [showSpeedMenu, showSubtitleMenu]);

  const VolumeIcon = isMuted || volume === 0 ? SpeakerSlash : volume < 0.5 ? SpeakerLow : SpeakerHigh;
  const progress = videoDuration > 0 ? (videoTime / videoDuration) * 100 : 0;

  if (!lesson) {
    return (
      <div className="relative overflow-hidden rounded-2xl border border-border bg-black">
        <div className="flex aspect-video items-center justify-center bg-card">
          <p className="font-sans text-sm text-muted-foreground">
            No lesson selected
          </p>
        </div>
      </div>
    );
  }

  return (
    <div
      ref={containerRef}
      className="group/player relative overflow-hidden rounded-2xl border border-border bg-black shadow-card"
      onMouseMove={handleMouseMove}
      onMouseLeave={handleMouseLeave}
      style={{ cursor: showControls ? "default" : "none" }}
    >
      <video
        ref={videoRef}
        key={lesson?.id}
        className="aspect-video w-full bg-black"
        src={videoSrc}
        muted={isMuted}
        onTimeUpdate={handleTimeUpdate}
        onDurationChange={handleDurationChange}
        onPlay={handlePlay}
        onPause={handlePause}
        onEnded={handleEnded}
        onProgress={updateBuffered}
        onWaiting={handleWaiting}
        onPlaying={handlePlaying}
        onCanPlay={handleCanPlay}
        onClick={togglePlay}
        onDoubleClick={handleDoubleClick}
        onLoadedMetadata={(e) => {
          const v = e.currentTarget;
          console.log("[video] loadedmetadata", {
            src: v.currentSrc,
            duration: v.duration,
            readyState: v.readyState,
            videoWidth: v.videoWidth,
            videoHeight: v.videoHeight,
          });
        }}
        onStalled={() => {
          console.warn("[video] stalled", videoSrc);
          setIsBuffering(true);
        }}
        onSeeking={() => setIsBuffering(true)}
        onSeeked={() => {
          updateBuffered();
          // A seek that lands while the watchdog is waiting for data keeps the
          // spinner up until the runway refills.
          setIsBuffering(starvedRef.current);
        }}
        onAbort={() => console.warn("[video] abort", videoSrc)}
        onError={(e) => {
          const v = e.currentTarget;
          const err = v.error;
          const codeName = err
            ? ["", "MEDIA_ERR_ABORTED", "MEDIA_ERR_NETWORK", "MEDIA_ERR_DECODE", "MEDIA_ERR_SRC_NOT_SUPPORTED"][err.code] ?? `code=${err.code}`
            : "unknown";
          console.error("[video] error", {
            src: v.currentSrc,
            code: err?.code,
            codeName,
            message: err?.message,
            networkState: v.networkState,
            readyState: v.readyState,
          });
          void surfaceLoadError();
        }}
      />

      {activeCueText && (
        <div
          className="pointer-events-none absolute inset-x-0 flex justify-center px-8"
          style={{ bottom: `${subStyle.bottomPct}%` }}
        >
          <span
            className="inline-block max-w-[80%] rounded px-3 py-1.5 text-center font-sans leading-relaxed"
            style={{
              fontSize: isFullscreen
                ? subStyle.fontSize * 1.5
                : subStyle.fontSize,
              color: subStyle.color,
              backgroundColor: `rgba(0, 0, 0, ${subStyle.bgOpacity})`,
              textShadow:
                subStyle.bgOpacity < 0.25
                  ? "0 1px 4px rgba(0,0,0,0.8), 0 0 2px rgba(0,0,0,0.6)"
                  : "none",
            }}
            dangerouslySetInnerHTML={{ __html: activeCueText }}
          />
        </div>
      )}

      {hasEnded && (
        <div className="absolute inset-0 flex items-center justify-center bg-black/70">
          <div
            className="flex flex-col items-center gap-5"
            style={{
              animation: `fadeInUp 400ms ${EASE_OUT} both`,
            }}
          >
            <p className="font-heading text-base font-semibold text-white">
              Lesson Complete
            </p>
            <div className="flex items-center gap-3">
              <button
                onClick={handleReplay}
                className="flex items-center gap-2 rounded-lg border border-white/20 bg-white/10 px-4 py-2.5 font-sans text-sm font-medium text-white backdrop-blur-sm transition-colors hover:bg-white/20"
              >
                <CounterClockwise className="size-4" />
                Replay
              </button>
              {hasNext && (
                <div className="relative">
                  {autoSkipEnabled && !autoSkipCancelled && (
                    <svg
                      className="absolute -inset-1 size-[calc(100%+8px)]"
                      viewBox="0 0 100 40"
                      preserveAspectRatio="none"
                    >
                      <rect
                        x="1"
                        y="1"
                        width="98"
                        height="38"
                        rx="10"
                        ry="10"
                        fill="none"
                        stroke="rgba(255,255,255,0.15)"
                        strokeWidth="2"
                      />
                      <rect
                        x="1"
                        y="1"
                        width="98"
                        height="38"
                        rx="10"
                        ry="10"
                        fill="none"
                        stroke="currentColor"
                        strokeWidth="2"
                        className="text-white"
                        strokeDasharray={`${(autoSkipSeconds > 0 ? (autoSkipSeconds - autoSkipRemaining) / autoSkipSeconds : 1) * 272} 272`}
                        style={{ transition: "stroke-dasharray 50ms linear" }}
                      />
                    </svg>
                  )}
                  <button
                    onClick={onNext}
                    className="relative flex items-center gap-2 rounded-lg bg-white px-4 py-2.5 font-sans text-sm font-medium text-black transition-opacity hover:opacity-90"
                  >
                    Next lesson
                    {autoSkipEnabled && !autoSkipCancelled && (
                      <span className="font-mono text-xs font-normal opacity-80" aria-label={`in ${Math.ceil(autoSkipRemaining)} seconds`}>
                        {Math.ceil(autoSkipRemaining)}
                      </span>
                    )}
                    <CaretRight className="size-4" weight="bold" />
                  </button>
                  {autoSkipEnabled && !autoSkipCancelled && (
                    <button
                      onClick={(e) => {
                        e.stopPropagation();
                        setAutoSkipCancelled(true);
                      }}
                      className="absolute -right-2 -top-2 flex size-5 items-center justify-center rounded-full bg-white/25 font-sans text-[10px] text-white backdrop-blur-sm transition-colors hover:bg-white/40"
                      title="Cancel auto-skip"
                      aria-label="Cancel auto-skip"
                    >
                      ✕
                    </button>
                  )}
                </div>
              )}
            </div>
          </div>
        </div>
      )}

      {isBuffering && !hasEnded && !loadError && (
        <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center gap-3">
          <div className="size-10 animate-spin rounded-full border-[3px] border-white/20 border-t-white/90" />
          {needsPreparation && !videoSrc && (
            <p className="font-sans text-sm text-white/90" role="status">Preparing video for playback…</p>
          )}
        </div>
      )}

      {loadError && (
        <div className="absolute inset-0 flex items-center justify-center bg-black/70">
          <div
            className="flex max-w-sm flex-col items-center gap-4 px-6 text-center"
            style={{ animation: `fadeInUp 400ms ${EASE_OUT} both` }}
          >
            <p role="alert" className="font-sans text-sm text-white select-text">{loadError}</p>
            {needsSetup ? (
              <button
                onClick={() => navigate("/settings")}
                className="flex items-center gap-2 rounded-full bg-white px-4 py-2.5 font-sans text-sm font-medium text-black transition-opacity hover:opacity-90"
              >
                <GoogleDriveLogo className="size-4" weight="fill" />
                Go to Settings
              </button>
            ) : needsReconnect ? (
              <button
                onClick={handleReconnect}
                className="flex items-center gap-2 rounded-full bg-white px-4 py-2.5 font-sans text-sm font-medium text-black transition-opacity hover:opacity-90"
              >
                <GoogleDriveLogo className="size-4" weight="fill" />
                Reconnect Google Drive
              </button>
            ) : needsAbuseAck ? (
              <button
                onClick={handlePlayAnyway}
                className="flex items-center gap-2 rounded-full bg-white px-4 py-2.5 font-sans text-sm font-medium text-black transition-opacity hover:opacity-90"
              >
                <Warning className="size-4" weight="bold" />
                Play anyway
              </button>
            ) : (
              <button
                onClick={handleRetry}
                className="flex items-center gap-2 rounded-full bg-white px-4 py-2.5 font-sans text-sm font-medium text-black transition-opacity hover:opacity-90"
              >
                <Clockwise className="size-4" weight="bold" />
                Try again
              </button>
            )}
          </div>
        </div>
      )}

      {!isPlaying && !hasEnded && !isBuffering && !loadError && videoDuration > 0 && (
        <button
          onClick={togglePlay}
          aria-label="Play"
          className="absolute inset-0 flex items-center justify-center"
        >
          <div
            className="flex size-16 items-center justify-center rounded-full text-white backdrop-blur-sm transition-transform hover:scale-110"
            style={{
              transitionTimingFunction: EASE_OUT,
              background: accentColor
                ? `linear-gradient(135deg, ${courseColor(accentColor)}30, ${courseColor(accentColor)}15)`
                : "rgba(255,255,255,0.15)",
              boxShadow: accentColor
                ? `0 0 24px ${courseColor(accentColor)}20`
                : "none",
            }}
          >
            <Play className="size-7 translate-x-0.5" weight="fill" />
          </div>
        </button>
      )}

      <div
        className={cn(
          "absolute inset-x-0 bottom-0 flex flex-col bg-linear-to-t from-black/80 via-black/40 to-transparent px-3 pb-2.5 pt-10 transition-opacity duration-300",
          showControls || isSeeking ? "opacity-100" : "opacity-0 pointer-events-none",
        )}
        onFocus={resetHideTimer}
      >
        <div
          ref={seekBarRef}
          className="group/seek relative mb-2 h-1 cursor-pointer rounded-full bg-white/25"
          role="slider"
          aria-label="Seek"
          aria-valuemin={0}
          aria-valuemax={Math.round(videoDuration)}
          aria-valuenow={Math.round(videoTime)}
          aria-valuetext={`${formatVideoTime(videoTime)} of ${formatVideoTime(videoDuration)}`}
          onMouseDown={handleSeekMouseDown}
          onMouseMove={handleSeekHover}
          onMouseLeave={handleSeekLeave}
        >
          <div
            className="absolute inset-y-0 left-0 rounded-full bg-white/25"
            style={{ width: `${buffered * 100}%` }}
          />
          <div
            className="absolute inset-y-0 left-0 rounded-full bg-primary transition-[width] duration-75"
            style={{ width: `${progress}%` }}
          />
          <div
            className="absolute top-1/2 size-3 -translate-x-1/2 -translate-y-1/2 rounded-full bg-primary opacity-0 shadow-md transition-opacity group-hover/seek:opacity-100"
            style={{ left: `${progress}%` }}
          />
          <div className="absolute -inset-y-1 inset-x-0 group-hover/seek:-inset-y-0.5" />
          {seekPreviewTime !== null && (
            <div
              className="absolute -top-8 -translate-x-1/2 rounded bg-black/90 px-1.5 py-0.5 font-mono text-[10px] text-white"
              style={{ left: `${seekPreviewX}px` }}
            >
              {formatVideoTime(seekPreviewTime)}
            </div>
          )}
        </div>

        <div className="flex items-center gap-1">
          <ControlButton onClick={togglePlay} tooltip={isPlaying ? "Pause (K)" : "Play (K)"}>
            {isPlaying ? (
              <Pause className="size-5" weight="fill" />
            ) : (
              <Play className="size-5" weight="fill" />
            )}
          </ControlButton>

          <ControlButton onClick={skipBackward} tooltip={`Back ${skipSeconds}s (J)`}>
            <CounterClockwise className="size-4" weight="bold" />
          </ControlButton>

          <ControlButton onClick={skipForward} tooltip={`Forward ${skipSeconds}s (L)`}>
            <Clockwise className="size-4" weight="bold" />
          </ControlButton>

          {hasNext && (
            <ControlButton onClick={onNext} tooltip="Next lesson">
              <SkipForward className="size-4" weight="fill" />
            </ControlButton>
          )}

          <div
            className="relative flex items-center"
            onMouseEnter={() => setShowVolumeSlider(true)}
            onMouseLeave={() => setShowVolumeSlider(false)}
            onFocus={() => setShowVolumeSlider(true)}
            onBlur={(e) => {
              if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setShowVolumeSlider(false);
            }}
          >
            <ControlButton onClick={toggleMute} tooltip={isMuted ? "Unmute (M)" : "Mute (M)"}>
              <VolumeIcon className="size-4" />
            </ControlButton>
            <div
              className={cn(
                "flex items-center overflow-hidden transition-all duration-200",
                showVolumeSlider ? "w-20 opacity-100 ml-0.5" : "w-0 opacity-0",
              )}
            >
              <input
                type="range"
                aria-label="Volume"
                min={0}
                max={1}
                step={0.05}
                value={isMuted ? 0 : volume}
                onChange={handleVolumeChange}
                className="volume-slider h-1 w-full cursor-pointer appearance-none rounded-full bg-white/20 accent-primary [&::-webkit-slider-thumb]:size-3 [&::-webkit-slider-thumb]:appearance-none [&::-webkit-slider-thumb]:rounded-full [&::-webkit-slider-thumb]:bg-white"
              />
            </div>
          </div>

          <span className="ml-1 font-mono text-[11px] whitespace-nowrap text-white/90 select-none">
            {formatVideoTime(videoTime)}
            {videoDuration > 0 && (
              <span className="text-white/70">
                {" / "}
                {formatVideoTime(videoDuration)}
              </span>
            )}
          </span>

          <div className="flex-1" />

          <div className="relative">
            <ControlButton
              onClick={(e) => {
                e.stopPropagation();
                setShowSpeedMenu((s) => !s);
                setShowSubtitleMenu(false);
              }}
              tooltip="Playback speed"
              active={playbackSpeed !== 1}
              expanded={showSpeedMenu}
            >
              {playbackSpeed !== 1 ? (
                <span className="font-mono text-[11px] font-bold">{playbackSpeed}x</span>
              ) : (
                <Gauge className="size-4" />
              )}
            </ControlButton>
            {showSpeedMenu && (
              <PopupMenu>
                <p className="mb-1 px-2 font-sans text-[10px] font-semibold uppercase tracking-wider text-white/60">
                  Speed
                </p>
                {SPEED_OPTIONS.map((s) => (
                  <button
                    key={s}
                    onClick={(e) => {
                      e.stopPropagation();
                      changeSpeed(s);
                    }}
                    aria-pressed={s === playbackSpeed}
                    className={cn(
                      "flex w-full items-center justify-between rounded px-2 py-1 font-mono text-xs transition-colors hover:bg-white/10",
                      s === playbackSpeed
                        ? "text-primary font-semibold"
                        : "text-white/80",
                    )}
                  >
                    {s}x
                    {s === 1 && (
                      <span className="text-[10px] text-white/60">Normal</span>
                    )}
                  </button>
                ))}
              </PopupMenu>
            )}
          </div>

          {subtitles.length > 0 && (
            <div className="relative">
              <ControlButton
                onClick={(e) => {
                  e.stopPropagation();
                  setShowSubtitleMenu((s) => {
                    if (!s) setSubMenuView("tracks");
                    return !s;
                  });
                  setShowSpeedMenu(false);
                }}
                tooltip="Subtitles (C)"
                active={activeSubtitleIdx >= 0}
                expanded={showSubtitleMenu}
              >
                <Subtitles className="size-4" />
              </ControlButton>
              {showSubtitleMenu && (
                <PopupMenu wide={subMenuView === "settings"}>
                  {subMenuView === "tracks" ? (
                    <>
                      <div className="mb-1 flex items-center justify-between px-2">
                        <p className="font-sans text-[10px] font-semibold uppercase tracking-wider text-white/60">
                          Subtitles
                        </p>
                        <button
                          onClick={(e) => {
                            e.stopPropagation();
                            setSubMenuView("settings");
                          }}
                          aria-label="Subtitle style"
                          title="Subtitle style"
                          className="rounded p-0.5 text-white/70 transition-colors hover:bg-white/10 hover:text-white"
                        >
                          <GearSix className="size-3.5" />
                        </button>
                      </div>
                      <button
                        onClick={(e) => {
                          e.stopPropagation();
                          selectSubtitle(-1);
                        }}
                        aria-pressed={activeSubtitleIdx === -1}
                        className={cn(
                          "w-full rounded px-2 py-1 text-left font-sans text-xs transition-colors hover:bg-white/10",
                          activeSubtitleIdx === -1
                            ? "text-primary font-semibold"
                            : "text-white/80",
                        )}
                      >
                        Off
                      </button>
                      {subtitles.map((sub, i) => (
                        <button
                          key={sub.id}
                          onClick={(e) => {
                            e.stopPropagation();
                            selectSubtitle(i);
                          }}
                          aria-pressed={activeSubtitleIdx === i}
                          className={cn(
                            "w-full rounded px-2 py-1 text-left font-sans text-xs transition-colors hover:bg-white/10",
                            activeSubtitleIdx === i
                              ? "text-primary font-semibold"
                              : "text-white/80",
                          )}
                        >
                          {sub.language ?? "Subtitles"}
                        </button>
                      ))}
                    </>
                  ) : (
                    <>
                      <div className="mb-2 flex items-center gap-2 px-2">
                        <button
                          onClick={(e) => {
                            e.stopPropagation();
                            setSubMenuView("tracks");
                          }}
                          aria-label="Back to subtitle tracks"
                          title="Back"
                          className="rounded px-1 font-sans text-xs text-white/70 transition-colors hover:bg-white/10 hover:text-white"
                        >
                          &larr;
                        </button>
                        <p className="font-sans text-[10px] font-semibold uppercase tracking-wider text-white/60">
                          Subtitle Style
                        </p>
                      </div>

                      <SubSettingRow label="Size">
                        {SUB_SIZE_OPTIONS.map((opt) => (
                          <SubSettingChip
                            key={opt.value}
                            label={opt.label}
                            active={subStyle.fontSize === opt.value}
                            onClick={(e) => {
                              e.stopPropagation();
                              setSubStyle((s) => ({ ...s, fontSize: opt.value }));
                            }}
                          />
                        ))}
                      </SubSettingRow>

                      <SubSettingRow label="Color">
                        {SUB_COLOR_OPTIONS.map((opt) => (
                          <button
                            key={opt.value}
                            onClick={(e) => {
                              e.stopPropagation();
                              setSubStyle((s) => ({ ...s, color: opt.value }));
                            }}
                            className={cn(
                              "size-5 rounded-full border-2 transition-all hover:scale-110",
                              subStyle.color === opt.value
                                ? "border-primary scale-110"
                                : "border-white/30 hover:border-white/60",
                            )}
                            style={{ backgroundColor: opt.value }}
                            title={opt.label}
                            aria-label={opt.label}
                            aria-pressed={subStyle.color === opt.value}
                          />
                        ))}
                      </SubSettingRow>

                      <SubSettingRow label="Background">
                        {SUB_BG_OPTIONS.map((opt) => (
                          <SubSettingChip
                            key={opt.value}
                            label={opt.label}
                            active={subStyle.bgOpacity === opt.value}
                            onClick={(e) => {
                              e.stopPropagation();
                              setSubStyle((s) => ({ ...s, bgOpacity: opt.value }));
                            }}
                          />
                        ))}
                      </SubSettingRow>

                      <SubSettingRow label="Position" last>
                        {SUB_BOTTOM_OPTIONS.map((opt) => (
                          <SubSettingChip
                            key={opt.value}
                            label={opt.label}
                            active={subStyle.bottomPct === opt.value}
                            onClick={(e) => {
                              e.stopPropagation();
                              setSubStyle((s) => ({ ...s, bottomPct: opt.value }));
                            }}
                          />
                        ))}
                      </SubSettingRow>
                    </>
                  )}
                </PopupMenu>
              )}
            </div>
          )}

          <ControlButton onClick={togglePiP} tooltip="Picture-in-Picture (P)">
            <PictureInPicture className="size-4" />
          </ControlButton>

          <ControlButton onClick={toggleFullscreen} tooltip={isFullscreen ? "Exit fullscreen (Esc)" : "Fullscreen (F)"}>
            {isFullscreen ? (
              <CornersIn className="size-4" />
            ) : (
              <CornersOut className="size-4" />
            )}
          </ControlButton>
        </div>
      </div>

      <style>{`
        @keyframes fadeInUp {
          from {
            opacity: 0;
            transform: translateY(12px);
          }
          to {
            opacity: 1;
            transform: translateY(0);
          }
        }
      `}</style>
    </div>
  );
});

function ControlButton({
  onClick,
  tooltip,
  active,
  expanded,
  children,
}: {
  onClick?: (e: ReactMouseEvent<HTMLButtonElement>) => void;
  tooltip?: string;
  active?: boolean;
  expanded?: boolean;
  children: React.ReactNode;
}) {
  return (
    <button
      onClick={onClick}
      title={tooltip}
      aria-label={tooltip}
      aria-expanded={expanded}
      className={cn(
        "group/btn relative rounded-md p-1.5 transition-colors hover:bg-white/10",
        active ? "text-primary" : "text-white/90 hover:text-white",
      )}
    >
      {children}
    </button>
  );
}

function PopupMenu({
  children,
  wide,
}: {
  children: React.ReactNode;
  wide?: boolean;
}) {
  return (
    <div
      className={cn(
        "absolute bottom-full right-0 mb-2 rounded-lg border border-white/10 bg-black/90 p-1.5 shadow-xl backdrop-blur-md",
        wide ? "min-w-44" : "min-w-28",
      )}
      onClick={(e) => e.stopPropagation()}
    >
      {children}
    </div>
  );
}

function SubSettingRow({
  label,
  last,
  children,
}: {
  label: string;
  last?: boolean;
  children: React.ReactNode;
}) {
  return (
    <div className={cn(!last && "mb-2.5")}>
      <p className="mb-1 px-2 font-sans text-[10px] font-medium text-white/60">
        {label}
      </p>
      <div className="flex items-center gap-1 px-1.5">{children}</div>
    </div>
  );
}

function SubSettingChip({
  label,
  active,
  onClick,
}: {
  label: string;
  active: boolean;
  onClick: (e: ReactMouseEvent<HTMLButtonElement>) => void;
}) {
  return (
    <button
      onClick={onClick}
      aria-pressed={active}
      className={cn(
        "flex-1 rounded-md px-1 py-1 font-sans text-[11px] transition-colors hover:bg-white/10",
        active
          ? "bg-white/10 font-semibold text-primary"
          : "text-white/80",
      )}
    >
      {label}
    </button>
  );
}

function parseVttTimestamp(ts: string): number {
  // Handles both "HH:MM:SS.mmm" and "MM:SS.mmm"
  const parts = ts.trim().split(":");
  if (parts.length === 3) {
    const [h, m, rest] = parts;
    const [s, ms] = rest.split(".");
    return (
      parseInt(h) * 3600 +
      parseInt(m) * 60 +
      parseInt(s) +
      parseInt(ms || "0") / 1000
    );
  }
  if (parts.length === 2) {
    const [m, rest] = parts;
    const [s, ms] = rest.split(".");
    return parseInt(m) * 60 + parseInt(s) + parseInt(ms || "0") / 1000;
  }
  return 0;
}

function parseVttCues(
  vtt: string,
): { start: number; end: number; text: string }[] {
  const cues: { start: number; end: number; text: string }[] = [];
  const blocks = vtt
    .replace(/\r\n/g, "\n")
    .replace(/\r/g, "\n")
    .split("\n\n");

  for (const block of blocks) {
    const lines = block.trim().split("\n");
    const tsLine = lines.find((l) => l.includes(" --> "));
    if (!tsLine) continue;

    const [startStr, endStr] = tsLine.split(" --> ");
    const start = parseVttTimestamp(startStr);
    const end = parseVttTimestamp(endStr.split(" ")[0]); // strip position metadata

    const tsIdx = lines.indexOf(tsLine);
    const text = lines
      .slice(tsIdx + 1)
      .join("\n")
      .trim();
    if (text) {
      // Convert newlines to <br> for HTML rendering, escape HTML
      const safe = text
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/\n/g, "<br/>");
      cues.push({ start, end, text: safe });
    }
  }

  return cues;
}

function getActiveCue(
  cues: { start: number; end: number; text: string }[] | undefined,
  time: number,
): string | null {
  if (!cues) return null;
  for (const cue of cues) {
    if (time >= cue.start && time <= cue.end) {
      return cue.text;
    }
  }
  return null;
}
