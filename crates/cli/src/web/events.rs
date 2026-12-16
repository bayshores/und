//! Server-Sent Events (`GET /api/events`) for live workspace updates, agent
//! trail badges (`.und/trail.db`), and streaming `und explain` progress.

use std::io::Write;
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde_json::json;

/// Streams SSE events (`ready`, `trail`, `revision`, `heartbeat`) to a browser
/// `EventSource` until the client disconnects.
pub fn stream_events(
    mut stream: TcpStream,
    revision_counter: Arc<AtomicU64>,
    root_provider: impl Fn() -> Option<PathBuf>,
) {
    let headers = "HTTP/1.1 200 OK\r\n\
        Content-Type: text/event-stream\r\n\
        Cache-Control: no-cache\r\n\
        Connection: keep-alive\r\n\
        X-Accel-Buffering: no\r\n\r\n";
    if stream.write_all(headers.as_bytes()).is_err() {
        return;
    }
    let _ = stream.flush();

    let mut last_rev = revision_counter.load(Ordering::Relaxed);
    let mut last_trail_id: i64 = 0;

    if send_sse(&mut stream, "ready", &json!({ "revision": last_rev })).is_err() {
        return;
    }

    let mut tick: u64 = 0;
    loop {
        thread::sleep(Duration::from_millis(1200));
        tick += 1;

        let cur_rev = revision_counter.load(Ordering::Relaxed);
        if cur_rev != last_rev {
            last_rev = cur_rev;
            if send_sse(&mut stream, "revision", &json!({ "revision": cur_rev })).is_err() {
                break;
            }
        }

        // Poll `.und/trail.db` for live coding-agent activity badges.
        if let Some(root) = root_provider() {
            if let Ok(events) = recent_trail_events(&root, last_trail_id) {
                if !events.is_empty() {
                    if let Some(max_id) = events
                        .iter()
                        .filter_map(|e| e.get("id").and_then(|v| v.as_i64()))
                        .max()
                    {
                        last_trail_id = max_id;
                    }
                    if send_sse(&mut stream, "trail", &json!({ "events": events })).is_err() {
                        break;
                    }
                }
            }
        }

        if tick % 10 == 0 && stream.write_all(b": keepalive\n\n").is_err() {
            break;
        }
        if stream.flush().is_err() {
            break;
        }
    }
}

fn send_sse(stream: &mut TcpStream, event: &str, data: &serde_json::Value) -> std::io::Result<()> {
    let payload = format!("event: {event}\ndata: {data}\n\n");
    stream.write_all(payload.as_bytes())?;
    stream.flush()
}

fn recent_trail_events(
    root: &std::path::Path,
    since_id: i64,
) -> anyhow::Result<Vec<serde_json::Value>> {
    let Some(trail) = und_core::trail::Trail::of_project(root)? else {
        return Ok(Vec::new());
    };
    let events = if since_id == 0 {
        trail.recent(12)?
    } else {
        trail.events_after(since_id)?
    };
    let out = events
        .into_iter()
        .map(|e| {
            json!({
                "id": e.id,
                "agent": e.agent,
                "action": e.kind.as_str(),
                "path": e.path,
                "detail": e.detail,
                "timestamp": e.at_ms,
            })
        })
        .collect();
    Ok(out)
}
