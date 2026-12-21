//! `gdrive://` URI scheme — streams Google Drive videos with seeking.
//!
//! All the streaming smarts (block cache, in-flight de-dup, read-ahead) live in
//! [`crate::stream_cache`]; this module only knows how to talk to the Drive API:
//! file metadata for size/type, and `files.get?alt=media` with a Range header
//! for the bytes.
//!
//! A `<video>` element only ever sees "no supported sources" when a response
//! fails, so every Drive failure is also recorded per file in [`DIAGNOSTICS`].
//! The player reads it back through [`diagnostics`] to explain what went wrong
//! (download quota hit, file flagged, access lost, …) instead of a generic error.
//!
//! Drive refuses files it flagged as malware/spam (`cannotDownloadAbusiveFile`)
//! unless the request acknowledges the risk. That is never done silently: the
//! player shows the flag, and only once the user chooses to play anyway does
//! [`acknowledge_abuse`] add the file to [`ACKNOWLEDGED`], after which block
//! requests for it carry `acknowledgeAbuse=true`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use percent_encoding::percent_decode_str;
use serde::Serialize;
use tauri::http::{header, Request, Response, StatusCode};
use tauri::{UriSchemeContext, UriSchemeResponder, Wry};

use crate::stream_cache::{status_only, Engine, FetchFn};

pub const SCHEME: &str = "gdrive";

const SHORTCUT_MIME: &str = "application/vnd.google-apps.shortcut";

static ENGINE: Engine = Engine::new("gdrive");

static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
fn client() -> &'static reqwest::Client {
    CLIENT.get_or_init(reqwest::Client::new)
}

/// Why Drive refused a request, as the Drive API reported it.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveFailure {
    /// HTTP status from Drive (0 when the request never got a response).
    pub status: u16,
    /// Drive's machine-readable reason, e.g. `downloadQuotaExceeded`,
    /// `cannotDownloadAbusiveFile`, `notFound`; or one of ours: `notAVideo`.
    pub reason: Option<String>,
    pub message: String,
}

/// What the player needs to explain a failed Drive lesson.
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveDiagnostics {
    /// Drive's own mimeType for the file (before our `video/mp4` fallback).
    pub mime_type: Option<String>,
    pub size: Option<u64>,
    /// Set when the lesson points at a shortcut: the file actually streamed.
    pub resolved_id: Option<String>,
    /// The most recent failure, cleared once a block downloads successfully.
    pub error: Option<DriveFailure>,
}

static DIAGNOSTICS: OnceLock<Mutex<HashMap<String, DriveDiagnostics>>> = OnceLock::new();

/// Ceiling on files tracked in [`DIAGNOSTICS`]; past it the map starts over
/// (only the lesson being played matters).
const MAX_DIAGNOSTICS: usize = 256;

/// Lesson file ids the user explicitly chose to play despite Drive flagging
/// them as abusive. Lives for the app session.
static ACKNOWLEDGED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn with_diag(file_id: &str, f: impl FnOnce(&mut DriveDiagnostics)) {
    let map = DIAGNOSTICS.get_or_init(Default::default);
    if let Ok(mut map) = map.lock() {
        if map.len() >= MAX_DIAGNOSTICS && !map.contains_key(file_id) {
            map.clear();
        }
        f(map.entry(file_id.to_string()).or_default());
    }
}

fn record_failure(file_id: &str, failure: DriveFailure) {
    eprintln!(
        "[gdrive] {file_id}: {} {:?} {}",
        failure.status, failure.reason, failure.message
    );
    with_diag(file_id, |d| d.error = Some(failure));
}

/// Diagnostics recorded for `file_id` since the app started, if any.
pub fn diagnostics(file_id: &str) -> Option<DriveDiagnostics> {
    DIAGNOSTICS.get()?.lock().ok()?.get(file_id).cloned()
}

/// Record the user's consent to download `file_id` even though Drive flagged
/// it as malware/spam. Block fetches check this at send time, so the next
/// reload of the lesson picks it up.
pub fn acknowledge_abuse(file_id: &str) -> Result<(), String> {
    if !crate::google::is_valid_file_id(file_id) {
        return Err("Invalid Drive file id".into());
    }
    ACKNOWLEDGED
        .get_or_init(Default::default)
        .lock()
        .map_err(|e| e.to_string())?
        .insert(file_id.to_string());
    Ok(())
}

fn is_acknowledged(file_id: &str) -> bool {
    ACKNOWLEDGED
        .get()
        .and_then(|set| set.lock().ok().map(|set| set.contains(file_id)))
        .unwrap_or(false)
}

pub fn handle(
    _ctx: UriSchemeContext<'_, Wry>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    tauri::async_runtime::spawn(async move {
        let response = serve(request).await;
        responder.respond(response);
    });
}

async fn serve(request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let file_id = match decode_file_id(&request) {
        Some(id) if crate::google::is_valid_file_id(&id) => id,
        _ => return status_only(StatusCode::BAD_REQUEST),
    };

    // A fresh request starts with a clean slate, so a failure from an earlier
    // attempt (e.g. before "Play anyway" or a reconnect) isn't reported again.
    with_diag(&file_id, |d| d.error = None);

    // Check auth up front: a lapsed token must surface as 401 so the frontend
    // can offer "Reconnect Google Drive" instead of a generic retry.
    let token = match crate::google::valid_access_token().await {
        Ok(t) => t,
        Err(e) => {
            eprintln!("[gdrive] UNAUTHORIZED: {e}");
            record_failure(
                &file_id,
                DriveFailure {
                    status: 401,
                    reason: Some("unauthorized".into()),
                    message: e,
                },
            );
            return status_only(StatusCode::UNAUTHORIZED);
        }
    };

    // The metadata step resolves shortcuts; the block fetches then download the
    // shortcut's target. Both closures share this cell for one cache entry.
    let target: Arc<OnceLock<String>> = Arc::new(OnceLock::new());

    let meta = fetch_meta(file_id.clone(), token, target.clone());
    let fetch: FetchFn = {
        let file_id = file_id.clone();
        Arc::new(move |start, end| {
            let target = target.get().cloned().unwrap_or_else(|| file_id.clone());
            Box::pin(fetch_block(file_id.clone(), target, start, end))
        })
    };
    ENGINE.serve(&file_id, &request, meta, fetch).await
}

/// File size and content type from the Drive metadata endpoint, following one
/// shortcut hop (courses imported before shortcuts were resolved at import time
/// may still point at one).
async fn fetch_meta(
    file_id: String,
    token: String,
    target: Arc<OnceLock<String>>,
) -> Result<(u64, String), String> {
    let mut id = file_id.clone();
    let mut json = get_meta(&file_id, &id, &token).await?;

    if json.get("mimeType").and_then(|m| m.as_str()) == Some(SHORTCUT_MIME) {
        let target_id = json
            .pointer("/shortcutDetails/targetId")
            .and_then(|t| t.as_str())
            .filter(|t| crate::google::is_valid_file_id(t))
            .map(str::to_string);
        match target_id {
            Some(t) => {
                id = t;
                json = get_meta(&file_id, &id, &token).await?;
                let _ = target.set(id.clone());
                with_diag(&file_id, |d| d.resolved_id = Some(id.clone()));
            }
            None => {
                let failure = DriveFailure {
                    status: 404,
                    reason: Some("notFound".into()),
                    message: "Shortcut target is missing or invalid".into(),
                };
                record_failure(&file_id, failure);
                return Err("shortcut without a target".into());
            }
        }
    }

    let total: u64 = json
        .get("size")
        .and_then(|s| s.as_str())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let raw_mime = json
        .get("mimeType")
        .and_then(|s| s.as_str())
        .map(str::to_string);
    with_diag(&file_id, |d| {
        d.mime_type = raw_mime.clone();
        d.size = Some(total);
    });

    // Google Docs, folders and other non-binary items have no size and no bytes.
    if total == 0 {
        record_failure(
            &file_id,
            DriveFailure {
                status: 0,
                reason: Some("notAVideo".into()),
                message: format!(
                    "Drive item has no downloadable content ({})",
                    raw_mime.as_deref().unwrap_or("unknown type")
                ),
            },
        );
        return Err("no downloadable content".into());
    }

    let content_type = raw_mime
        .filter(|m| m.starts_with("video/") || m.starts_with("audio/"))
        .unwrap_or_else(|| "video/mp4".to_string());
    Ok((total, content_type))
}

/// One files.get metadata call. Failures are recorded against `lesson_id`.
async fn get_meta(lesson_id: &str, id: &str, token: &str) -> Result<serde_json::Value, String> {
    let url = format!(
        "https://www.googleapis.com/drive/v3/files/{id}\
         ?fields=size,mimeType,shortcutDetails(targetId,targetMimeType)&supportsAllDrives=true"
    );
    let resp = client()
        .get(&url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| {
            record_failure(lesson_id, network_failure(&e));
            e.to_string()
        })?;
    if !resp.status().is_success() {
        let failure = drive_failure(resp).await;
        let msg = format!("metadata {}", failure.status);
        record_failure(lesson_id, failure);
        return Err(msg);
    }
    resp.json().await.map_err(|e| {
        record_failure(
            lesson_id,
            DriveFailure {
                status: 0,
                reason: Some("badResponse".into()),
                message: e.to_string(),
            },
        );
        e.to_string()
    })
}

/// One block's bytes. Refreshes the access token itself so background read-ahead
/// keeps working across a token expiry. `acknowledgeAbuse` is sent only when the
/// user has approved this lesson's file, decided per request at send time.
async fn fetch_block(
    lesson_id: String,
    file_id: String,
    start: u64,
    end: u64,
) -> Result<Vec<u8>, String> {
    let token = crate::google::valid_access_token().await.inspect_err(|e| {
        record_failure(
            &lesson_id,
            DriveFailure {
                status: 401,
                reason: Some("unauthorized".into()),
                message: e.clone(),
            },
        );
    })?;
    let acknowledge_abuse = is_acknowledged(&lesson_id);
    let resp = get_range(&file_id, &token, acknowledge_abuse, start, end)
        .await
        .map_err(|e| {
            record_failure(&lesson_id, network_failure(&e));
            e.to_string()
        })?;

    if !resp.status().is_success() {
        // A `cannotDownloadAbusiveFile` refusal lands here too; the player
        // asks the user before anything retries it (see `acknowledge_abuse`).
        let failure = drive_failure(resp).await;
        let msg = format!("block {}", failure.status);
        record_failure(&lesson_id, failure);
        return Err(msg);
    }

    let bytes = resp.bytes().await.map_err(|e| {
        record_failure(&lesson_id, network_failure(&e));
        e.to_string()
    })?;
    with_diag(&lesson_id, |d| d.error = None);
    Ok(bytes.to_vec())
}

async fn get_range(
    file_id: &str,
    token: &str,
    acknowledge_abuse: bool,
    start: u64,
    end: u64,
) -> Result<reqwest::Response, reqwest::Error> {
    let mut url = format!(
        "https://www.googleapis.com/drive/v3/files/{file_id}?alt=media&supportsAllDrives=true"
    );
    if acknowledge_abuse {
        url.push_str("&acknowledgeAbuse=true");
    }
    client()
        .get(&url)
        .bearer_auth(token)
        .header(header::RANGE, format!("bytes={start}-{end}"))
        .send()
        .await
}

/// Turn a failed Drive response into its status, reason and message. Drive
/// errors look like `{"error":{"code":403,"message":"…","errors":[{"reason":"…"}]}}`.
async fn drive_failure(resp: reqwest::Response) -> DriveFailure {
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    let json: Option<serde_json::Value> = serde_json::from_str(&body).ok();
    let reason = json
        .as_ref()
        .and_then(|j| {
            j.pointer("/error/errors/0/reason")
                .or_else(|| j.pointer("/error/status"))
        })
        .and_then(|r| r.as_str())
        .map(str::to_string);
    let message = json
        .as_ref()
        .and_then(|j| j.pointer("/error/message"))
        .and_then(|m| m.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| body.chars().take(200).collect());
    DriveFailure {
        status,
        reason,
        message,
    }
}

fn network_failure(e: &reqwest::Error) -> DriveFailure {
    DriveFailure {
        status: 0,
        reason: Some("network".into()),
        message: e.to_string(),
    }
}

fn decode_file_id(request: &Request<Vec<u8>>) -> Option<String> {
    let raw = request.uri().path().trim_start_matches('/');
    let decoded = percent_decode_str(raw).decode_utf8().ok()?;
    Some(decoded.into_owned())
}
