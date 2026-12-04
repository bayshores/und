//! Live MCP session tracking, read-only MCP config detection, and agent brand
//! connection status for Claude Code, Codex, and Antigravity.
//!
//! Live session leases are stored inside und's private `0o700` cache directory
//! (`<cache>/und/mcp-sessions/<pid>-<started_ms>.json`), never inside a project
//! repository, so read-only repositories work and `git status` stays clean.
//!
//! MCP config scanning reads only server/plugin keys (never env blocks, tokens,
//! or secrets) to check whether an `"und"` server entry is configured.

use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::und_folder;

/// Activity window during which an MCP session counts as actively working.
pub const WORKING_WINDOW_MS: i64 = 6_000;

/// Maximum bytes read from an MCP session JSON file.
const MAX_SESSION_BYTES: u64 = 64 * 1024;

/// Maximum bytes read from a user/project MCP config file (read-only key scan).
const MAX_CONFIG_BYTES: u64 = 2 * 1024 * 1024;

/// Monotonic guard so two leases created in the same millisecond inside one
/// process never collide on `<pid>-<started_ms>.json`.
static LAST_STARTED_MS: AtomicI64 = AtomicI64::new(0);

/// Known coding-agent brands plus custom MCP clients.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum AgentBrand {
    Claude,
    Codex,
    Antigravity,
    Custom(String),
}

impl AgentBrand {
    /// Plain display name shown in the UI.
    pub fn display_name(&self) -> &str {
        match self {
            AgentBrand::Claude => "Claude Code",
            AgentBrand::Codex => "Codex",
            AgentBrand::Antigravity => "Antigravity",
            AgentBrand::Custom(name) => name.as_str(),
        }
    }

    /// Stable lowercase identifier for known brands, or the custom name.
    pub fn id(&self) -> &str {
        match self {
            AgentBrand::Claude => "claude",
            AgentBrand::Codex => "codex",
            AgentBrand::Antigravity => "antigravity",
            AgentBrand::Custom(name) => name.as_str(),
        }
    }

    /// Normalizes an MCP `clientInfo.name` string into an [`AgentBrand`].
    pub fn from_client_name(client_name: &str) -> Self {
        let trimmed = client_name.trim();
        if trimmed.is_empty() {
            return AgentBrand::Custom("agent".to_string());
        }
        let lower = trimmed.to_ascii_lowercase();
        let has_token = |targets: &[&str]| {
            lower
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|tok| targets.contains(&tok))
        };
        if lower.starts_with("claude") || has_token(&["claude"]) {
            AgentBrand::Claude
        } else if lower.starts_with("codex")
            || lower.starts_with("openai")
            || lower.starts_with("chatgpt")
            || has_token(&["codex", "openai", "chatgpt"])
        {
            AgentBrand::Codex
        } else if lower.starts_with("antigravity")
            || lower.starts_with("agy")
            || lower.starts_with("gemini")
            || has_token(&["antigravity", "agy", "gemini"])
        {
            AgentBrand::Antigravity
        } else {
            AgentBrand::Custom(trimmed.to_string())
        }
    }
}

impl fmt::Display for AgentBrand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

/// Unified connection state for an agent badge or Settings row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentConnectionState {
    ConnectedLive {
        brand: AgentBrand,
        client_name: String,
        pid: u32,
        project_match: bool,
        working_now: bool,
    },
    Ready {
        brand: AgentBrand,
        cli_installed: bool,
        mcp_configured: bool,
    },
    Disconnected {
        brand: Option<AgentBrand>,
    },
}

/// On-disk record for one live `und mcp` process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpSession {
    pub pid: u32,
    pub started_ms: i64,
    pub last_seen_ms: i64,
    pub client_name: String,
    pub project_root: String,
}

impl McpSession {
    pub fn brand(&self) -> AgentBrand {
        AgentBrand::from_client_name(&self.client_name)
    }

    pub fn working_now(&self, now_ms: i64) -> bool {
        now_ms.saturating_sub(self.last_seen_ms) <= WORKING_WINDOW_MS
    }
}

/// A verified live MCP session read from `<cache>/und/mcp-sessions/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveMcpSession {
    pub session: McpSession,
    pub brand: AgentBrand,
    pub project_match: bool,
    pub working_now: bool,
}

impl LiveMcpSession {
    pub fn connection_state(&self) -> AgentConnectionState {
        AgentConnectionState::ConnectedLive {
            brand: self.brand.clone(),
            client_name: self.session.client_name.clone(),
            pid: self.session.pid,
            project_match: self.project_match,
            working_now: self.working_now,
        }
    }
}

/// Derives the [`AgentConnectionState`] for `brand` given live MCP sessions
/// and local CLI / MCP config readiness.
pub fn brand_connection_state(
    brand: AgentBrand,
    live_sessions: &[LiveMcpSession],
    cli_installed: bool,
    mcp_configured: bool,
) -> AgentConnectionState {
    if let Some(live) = live_sessions
        .iter()
        .find(|session| session.brand == brand && session.project_match)
        .or_else(|| live_sessions.iter().find(|session| session.brand == brand))
    {
        return live.connection_state();
    }
    if cli_installed || mcp_configured {
        AgentConnectionState::Ready {
            brand,
            cli_installed,
            mcp_configured,
        }
    } else {
        AgentConnectionState::Disconnected { brand: Some(brand) }
    }
}

/// Current Unix epoch time in milliseconds.
pub fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

fn next_started_ms() -> i64 {
    let now = now_epoch_ms();
    let mut prev = LAST_STARTED_MS.load(Ordering::Relaxed);
    loop {
        let next = now.max(prev.saturating_add(1));
        match LAST_STARTED_MS.compare_exchange_weak(prev, next, Ordering::SeqCst, Ordering::Relaxed)
        {
            Ok(_) => return next,
            Err(actual) => prev = actual,
        }
    }
}

/// Returns und's private MCP sessions cache folder without creating it.
pub fn sessions_dir() -> Result<Option<PathBuf>> {
    und_folder::cache_mcp_sessions_root(false)
}

/// Cheap mtime probe on und's MCP sessions folder for polling without reading
/// session files when nothing changed.
pub fn sessions_dir_mtime() -> Option<SystemTime> {
    let dir = sessions_dir().ok().flatten()?;
    sessions_dir_mtime_in(&dir)
}

/// Like [`sessions_dir_mtime`], for an explicit `dir`. Refuses symlinks.
pub fn sessions_dir_mtime_in(dir: &Path) -> Option<SystemTime> {
    let meta = std::fs::symlink_metadata(dir).ok()?;
    if !meta.is_dir() {
        return None;
    }
    meta.modified().ok()
}

/// RAII lease keeping one live `und mcp` session file on disk until the server
/// exits. Written atomically via a temp draft + rename and removed on [`Drop`].
#[derive(Debug)]
pub struct SessionLease {
    path: PathBuf,
    session: McpSession,
}

impl SessionLease {
    /// Creates a live session lease inside und's private cache directory
    /// (`<cache>/und/mcp-sessions/<pid>-<started_ms>.json`). Returns `Ok(None)`
    /// when no cache root is configured (for example in unit tests that have
    /// not called `trust::use_person_settings`).
    pub fn create(client_name: &str, project_root: &Path) -> Result<Option<Self>> {
        let Some(dir) = und_folder::cache_mcp_sessions_root(true)? else {
            return Ok(None);
        };
        Self::create_in(&dir, client_name, project_root).map(Some)
    }

    /// Creates a live session lease inside an explicit `sessions_dir`.
    pub fn create_in(sessions_dir: &Path, client_name: &str, project_root: &Path) -> Result<Self> {
        ensure_private_dir(sessions_dir)?;
        let pid = std::process::id();
        let started_ms = next_started_ms();
        let canonical = canonical_path_string(project_root);
        let session = McpSession {
            pid,
            started_ms,
            last_seen_ms: started_ms,
            client_name: normalize_client_field(client_name),
            project_root: canonical,
        };
        let path = sessions_dir.join(format!("{pid}-{started_ms}.json"));
        let lease = Self { path, session };
        lease.write_atomic()?;
        Ok(lease)
    }

    /// Path to the session file on disk.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Current session payload.
    pub fn session(&self) -> &McpSession {
        &self.session
    }

    /// Updates `last_seen_ms` to the current time and atomically rewrites the
    /// session file.
    pub fn touch(&mut self) -> Result<()> {
        self.touch_at(now_epoch_ms())
    }

    /// Updates `last_seen_ms` to `now_ms` and atomically rewrites the session
    /// file.
    pub fn touch_at(&mut self, now_ms: i64) -> Result<()> {
        self.session.last_seen_ms = now_ms.max(self.session.last_seen_ms);
        self.write_atomic()
    }

    /// Updates `client_name` (for example on a re-initialize) and refreshes
    /// `last_seen_ms`.
    pub fn set_client_name(&mut self, client_name: &str) -> Result<()> {
        self.session.client_name = normalize_client_field(client_name);
        self.touch()
    }

    fn write_atomic(&self) -> Result<()> {
        let json = serde_json::to_string(&self.session)?;
        und_folder::write_text(&self.path, &json)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }
}

impl Drop for SessionLease {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn normalize_client_field(client_name: &str) -> String {
    let trimmed = client_name.trim();
    if trimmed.is_empty() {
        "agent".to_string()
    } else {
        trimmed.to_string()
    }
}

fn ensure_private_dir(dir: &Path) -> Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(dir) {
        if !meta.is_dir() {
            return Err(crate::trust::LinkedMap.into());
        }
    }
    std::fs::create_dir_all(dir)
        .with_context(|| format!("could not create the folder {}", dir.display()))?;
    if let Ok(meta) = std::fs::symlink_metadata(dir) {
        if !meta.is_dir() {
            return Err(crate::trust::LinkedMap.into());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .with_context(|| format!("could not secure the folder {}", dir.display()))?;
    }
    Ok(())
}

fn canonical_path_string(path: &Path) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Reads all live MCP sessions from und's private cache directory, verifies
/// PID liveness, prunes stale dead-PID session files, and flags
/// `project_match` and `working_now`.
pub fn read_live_sessions(project_root: Option<&Path>, now_ms: i64) -> Vec<LiveMcpSession> {
    let Ok(Some(dir)) = sessions_dir() else {
        return Vec::new();
    };
    read_live_sessions_in(&dir, project_root, now_ms)
}

/// Like [`read_live_sessions`], reading from an explicit `sessions_dir`.
pub fn read_live_sessions_in(
    sessions_dir: &Path,
    project_root: Option<&Path>,
    now_ms: i64,
) -> Vec<LiveMcpSession> {
    let Ok(meta) = std::fs::symlink_metadata(sessions_dir) else {
        return Vec::new();
    };
    if !meta.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(sessions_dir) else {
        return Vec::new();
    };
    let target_root = project_root.map(canonical_path_string);
    let mut live = Vec::new();

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || !name.ends_with(".json") {
            continue;
        }
        let path = entry.path();
        let Ok(Some(bytes)) = und_folder::read_plain(&path, MAX_SESSION_BYTES) else {
            continue;
        };
        let Ok(session) = serde_json::from_slice::<McpSession>(&bytes) else {
            continue;
        };
        if !is_pid_alive(session.pid) {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        let brand = session.brand();
        let project_match = target_root.as_ref().is_some_and(|want| {
            let session_root = canonical_path_string(Path::new(&session.project_root));
            session_root == *want
        });
        let working_now = session.working_now(now_ms);
        live.push(LiveMcpSession {
            session,
            brand,
            project_match,
            working_now,
        });
    }

    live.sort_by(|a, b| {
        b.project_match
            .cmp(&a.project_match)
            .then_with(|| b.working_now.cmp(&a.working_now))
            .then_with(|| b.session.last_seen_ms.cmp(&a.session.last_seen_ms))
            .then_with(|| a.session.pid.cmp(&b.session.pid))
    });
    live
}

/// Returns `true` if a process with `pid` is currently alive on this computer.
pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        let Ok(raw_pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        if raw_pid <= 0 {
            return false;
        }
        let rc = unsafe { libc::kill(raw_pid, 0) };
        if rc == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        const STILL_ACTIVE: u32 = 259;
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return unsafe { GetLastError() } == ERROR_ACCESS_DENIED;
        }
        let mut exit_code: u32 = 0;
        let ok = unsafe { GetExitCodeProcess(handle, &mut exit_code) };
        unsafe { CloseHandle(handle) };
        ok != 0 && exit_code == STILL_ACTIVE
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        false
    }
}

/// Read-only summary of which agent ecosystems have an `"und"` MCP server
/// configured on this machine or in the open project.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpConfigured {
    pub claude: bool,
    pub codex: bool,
    pub antigravity: bool,
}

impl McpConfigured {
    pub fn is_configured(&self, brand: &AgentBrand) -> bool {
        match brand {
            AgentBrand::Claude => self.claude,
            AgentBrand::Codex => self.codex,
            AgentBrand::Antigravity => self.antigravity,
            AgentBrand::Custom(_) => false,
        }
    }
}

/// Checks Claude Code, Codex, and Antigravity MCP config files (read-only,
/// inspecting only server/plugin names, never env/secrets) for an `"und"`
/// entry.
pub fn detect_mcp_configured(project_root: Option<&Path>) -> McpConfigured {
    let home = current_home_dir();
    detect_mcp_configured_in(home.as_deref(), project_root)
}

/// Like [`detect_mcp_configured`], with an explicit `home` directory for tests.
pub fn detect_mcp_configured_in(home: Option<&Path>, project_root: Option<&Path>) -> McpConfigured {
    let claude = check_claude_mcp(home, project_root);
    let codex = check_codex_mcp(home, project_root);
    let antigravity = check_antigravity_mcp(home);
    McpConfigured {
        claude,
        codex,
        antigravity,
    }
}

fn check_claude_mcp(home: Option<&Path>, project_root: Option<&Path>) -> bool {
    if let Some(root) = project_root {
        if json_has_und_mcp_server(&root.join(".mcp.json"), None) {
            return true;
        }
    }
    let Some(home) = home else {
        return false;
    };
    if json_has_und_mcp_server(&home.join(".claude.json"), project_root) {
        return true;
    }
    json_has_und_claude_plugin(&home.join(".claude/plugins/installed_plugins.json"))
}

fn check_codex_mcp(home: Option<&Path>, project_root: Option<&Path>) -> bool {
    if let Some(root) = project_root {
        if toml_has_und_mcp_server(&root.join(".codex/config.toml")) {
            return true;
        }
    }
    let Some(home) = home else {
        return false;
    };
    toml_has_und_mcp_server(&home.join(".codex/config.toml"))
}

fn check_antigravity_mcp(home: Option<&Path>) -> bool {
    let Some(home) = home else {
        return false;
    };
    json_has_und_mcp_server(&home.join(".gemini/antigravity/mcp_config.json"), None)
        || json_has_und_mcp_server(&home.join(".gemini/settings.json"), None)
}

fn read_bounded_utf8(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    file.take(MAX_CONFIG_BYTES + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > MAX_CONFIG_BYTES {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn is_und_server_key(key: &str) -> bool {
    key.trim().eq_ignore_ascii_case("und")
}

fn server_entry_enabled(val: &Value) -> bool {
    if val.is_null() {
        return false;
    }
    if let Some(obj) = val.as_object() {
        if obj.get("disabled").and_then(Value::as_bool) == Some(true) {
            return false;
        }
        if obj.get("enabled").and_then(Value::as_bool) == Some(false) {
            return false;
        }
    }
    true
}

fn object_has_und_mcp_server(obj: &serde_json::Map<String, Value>) -> bool {
    obj.get("mcpServers")
        .and_then(Value::as_object)
        .is_some_and(|servers| {
            servers
                .iter()
                .any(|(key, val)| is_und_server_key(key) && server_entry_enabled(val))
        })
}

/// Checks `"mcpServers"` keys (and optionally `"projects.<root>.mcpServers"`
/// in `~/.claude.json`) without extracting any env/secret fields.
fn json_has_und_mcp_server(path: &Path, project_root: Option<&Path>) -> bool {
    let Some(text) = read_bounded_utf8(path) else {
        return false;
    };
    let Ok(Value::Object(root_obj)) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    if object_has_und_mcp_server(&root_obj) {
        return true;
    }
    if let (Some(project_root), Some(projects)) = (
        project_root,
        root_obj.get("projects").and_then(Value::as_object),
    ) {
        let want_canon = canonical_path_string(project_root);
        let want_raw = project_root.to_string_lossy();
        for (proj_key, proj_val) in projects {
            let matches_project = proj_key == want_raw.as_ref()
                || proj_key == &want_canon
                || canonical_path_string(Path::new(proj_key)) == want_canon;
            if matches_project && proj_val.as_object().is_some_and(object_has_und_mcp_server) {
                return true;
            }
        }
    }
    false
}

/// Checks Claude Code's `installed_plugins.json` for an installed `und` plugin
/// (such as `"und@und"`). Inspects only plugin key names and presence.
fn json_has_und_claude_plugin(path: &Path) -> bool {
    let Some(text) = read_bounded_utf8(path) else {
        return false;
    };
    let Ok(Value::Object(root_obj)) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    let plugins_map = root_obj
        .get("plugins")
        .and_then(Value::as_object)
        .unwrap_or(&root_obj);
    plugins_map.iter().any(|(key, val)| {
        let lower = key.to_ascii_lowercase();
        let is_und = lower == "und" || lower.starts_with("und@");
        if !is_und {
            return false;
        }
        match val {
            Value::Array(items) => !items.is_empty(),
            Value::Object(obj) => !obj.is_empty(),
            Value::Bool(enabled) => *enabled,
            Value::Null => false,
            _ => true,
        }
    })
}

/// Read-only TOML scan checking whether `[mcp_servers.und]` (or a key `und`
/// under `[mcp_servers]`) is defined in Codex's `config.toml` without being
/// explicitly disabled (`enabled = false`). Never stores values or secrets.
fn toml_has_und_mcp_server(path: &Path) -> bool {
    let Some(text) = read_bounded_utf8(path) else {
        return false;
    };
    let mut in_mcp_servers = false;
    let mut in_und_section = false;
    let mut found_und = false;
    let mut und_disabled = false;

    for raw_line in text.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(header) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let header = header.trim();
            // Skip `[[array]]` headers.
            if header.starts_with('[') {
                in_mcp_servers = false;
                in_und_section = false;
                continue;
            }
            let segments = split_toml_table_segments(header);
            in_mcp_servers = segments.len() == 1 && segments[0] == "mcp_servers";
            in_und_section = segments.len() >= 2
                && segments[0] == "mcp_servers"
                && segments[1].eq_ignore_ascii_case("und");
            if in_und_section && segments.len() == 2 {
                found_und = true;
            }
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = unquote_toml_key(key.trim());
        let val = val.trim();
        if in_mcp_servers && key.eq_ignore_ascii_case("und") {
            found_und = true;
            if val.contains("enabled") && val.contains("false") {
                und_disabled = true;
            }
        } else if in_und_section && key == "enabled" && val == "false" {
            und_disabled = true;
        }
    }
    found_und && !und_disabled
}

fn strip_toml_comment(line: &str) -> &str {
    let mut quote = None;
    for (at, c) in line.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), _) if c == open => quote = None,
            (None, '#') => return &line[..at],
            _ => {}
        }
    }
    line
}

fn split_toml_table_segments(header: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    for c in header.chars() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), _) if c == open => quote = None,
            (None, '.') => {
                let seg = current.trim().to_string();
                if !seg.is_empty() {
                    segments.push(seg);
                }
                current.clear();
            }
            _ => current.push(c),
        }
    }
    let seg = current.trim().to_string();
    if !seg.is_empty() {
        segments.push(seg);
    }
    segments
}

fn unquote_toml_key(key: &str) -> &str {
    key.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| key.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(key)
}

/// Detects an installed Antigravity CLI (`agy`) by checking `~/.local/bin/agy`,
/// absolute folders on `PATH`, and common install folders. Never executes `agy`
/// and keeps `agents::KNOWN` strictly for audited read-only headless runners.
pub fn detect_antigravity_cli() -> Option<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = current_home_dir() {
        let local_bin = home.join(".local/bin");
        if local_bin.is_absolute() {
            dirs.push(local_bin);
        }
    }
    for dir in crate::agents::search_dirs() {
        if dir.is_absolute() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    detect_antigravity_cli_in(&dirs)
}

/// Like [`detect_antigravity_cli`], searching only the explicit absolute
/// `dirs` (for tests).
pub fn detect_antigravity_cli_in(dirs: &[PathBuf]) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["agy.cmd", "agy.exe", "agy"]
    } else {
        &["agy"]
    };
    dirs.iter().filter(|dir| dir.is_absolute()).find_map(|dir| {
        names
            .iter()
            .map(|name| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

fn current_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "und-agent-status-{label}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn normalizes_client_names_into_brands_and_display_names() {
        assert_eq!(
            AgentBrand::from_client_name("claude-code"),
            AgentBrand::Claude
        );
        assert_eq!(
            AgentBrand::from_client_name("Claude Code"),
            AgentBrand::Claude
        );
        assert_eq!(AgentBrand::from_client_name("codex-cli"), AgentBrand::Codex);
        assert_eq!(
            AgentBrand::from_client_name("openai-codex"),
            AgentBrand::Codex
        );
        assert_eq!(AgentBrand::from_client_name("ChatGPT"), AgentBrand::Codex);
        assert_eq!(
            AgentBrand::from_client_name("antigravity"),
            AgentBrand::Antigravity
        );
        assert_eq!(AgentBrand::from_client_name("agy"), AgentBrand::Antigravity);
        assert_eq!(
            AgentBrand::from_client_name("gemini-cli"),
            AgentBrand::Antigravity
        );
        assert_eq!(
            AgentBrand::from_client_name("shaggy-bot"),
            AgentBrand::Custom("shaggy-bot".to_string())
        );

        assert_eq!(AgentBrand::Claude.display_name(), "Claude Code");
        assert_eq!(AgentBrand::Codex.display_name(), "Codex");
        assert_eq!(AgentBrand::Antigravity.display_name(), "Antigravity");
        assert_eq!(
            AgentBrand::Custom("Cursor".to_string()).display_name(),
            "Cursor"
        );
    }

    #[test]
    fn session_lease_lifecycle_touch_working_window_and_drop_cleanup() {
        let base = temp_dir("lease");
        let sessions = base.join("mcp-sessions");
        let project = base.join("repo");
        let other = base.join("other");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&other).unwrap();

        assert_eq!(sessions_dir_mtime_in(&sessions), None);

        let mut lease = SessionLease::create_in(&sessions, "claude-code", &project).unwrap();
        let lease_path = lease.path().to_path_buf();
        assert!(lease_path.is_file());
        assert!(sessions_dir_mtime_in(&sessions).is_some());

        let started = lease.session().started_ms;
        // Within 6s window -> working_now is true.
        let live = read_live_sessions_in(&sessions, Some(&project), started + 3_000);
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].brand, AgentBrand::Claude);
        assert!(live[0].project_match);
        assert!(live[0].working_now);
        assert_eq!(
            live[0].connection_state(),
            AgentConnectionState::ConnectedLive {
                brand: AgentBrand::Claude,
                client_name: "claude-code".to_string(),
                pid: std::process::id(),
                project_match: true,
                working_now: true,
            }
        );

        // Beyond 6s window -> connected live, working_now is false.
        let idle = read_live_sessions_in(&sessions, Some(&project), started + 7_500);
        assert_eq!(idle.len(), 1);
        assert!(!idle[0].working_now);

        // Different project -> project_match is false.
        let mismatch = read_live_sessions_in(&sessions, Some(&other), started + 1_000);
        assert_eq!(mismatch.len(), 1);
        assert!(!mismatch[0].project_match);

        // Touch refreshes last_seen_ms -> working_now becomes true again.
        lease.touch_at(started + 10_000).unwrap();
        let touched = read_live_sessions_in(&sessions, Some(&project), started + 12_000);
        assert_eq!(touched.len(), 1);
        assert!(touched[0].working_now);
        assert_eq!(touched[0].session.last_seen_ms, started + 10_000);

        // Dropping the lease removes the file automatically.
        drop(lease);
        assert!(!lease_path.exists());
        assert!(read_live_sessions_in(&sessions, Some(&project), started + 12_000).is_empty());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn prunes_stale_dead_pid_session_files() {
        let base = temp_dir("stale");
        let sessions = base.join("mcp-sessions");
        std::fs::create_dir_all(&sessions).unwrap();

        // Spawn a short-lived child and wait for it so its PID is guaranteed dead.
        #[cfg(unix)]
        let dead_pid = {
            let mut child = std::process::Command::new("/bin/sh")
                .args(["-c", "exit 0"])
                .spawn()
                .unwrap();
            let pid = child.id();
            let _ = child.wait();
            pid
        };
        #[cfg(not(unix))]
        let dead_pid = u32::MAX - 1;

        assert!(!is_pid_alive(dead_pid));
        assert!(is_pid_alive(std::process::id()));
        assert!(!is_pid_alive(0));

        let stale_path = sessions.join(format!("{dead_pid}-1000.json"));
        let stale = McpSession {
            pid: dead_pid,
            started_ms: 1000,
            last_seen_ms: 1000,
            client_name: "codex-cli".to_string(),
            project_root: base.to_string_lossy().into_owned(),
        };
        std::fs::write(&stale_path, serde_json::to_string(&stale).unwrap()).unwrap();
        assert!(stale_path.exists());

        let live = read_live_sessions_in(&sessions, Some(&base), 2000);
        assert!(live.is_empty());
        assert!(
            !stale_path.exists(),
            "stale dead-PID session file should be pruned"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn detects_mcp_config_across_claude_codex_and_antigravity() {
        let base = temp_dir("config");
        let home = base.join("home");
        let repo = base.join("repo");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&repo).unwrap();

        assert_eq!(
            detect_mcp_configured_in(Some(&home), Some(&repo)),
            McpConfigured::default()
        );

        // 1. Project-level Claude `.mcp.json`
        std::fs::write(
            repo.join(".mcp.json"),
            r#"{"mcpServers":{"und":{"command":"und","args":["mcp"],"env":{"SECRET":"do-not-read"}}}}"#,
        )
        .unwrap();
        assert_eq!(
            detect_mcp_configured_in(Some(&home), Some(&repo)),
            McpConfigured {
                claude: true,
                codex: false,
                antigravity: false,
            }
        );
        std::fs::remove_file(repo.join(".mcp.json")).unwrap();

        // 2. Claude Code installed plugin (`~/.claude/plugins/installed_plugins.json`)
        std::fs::create_dir_all(home.join(".claude/plugins")).unwrap();
        std::fs::write(
            home.join(".claude/plugins/installed_plugins.json"),
            r#"{"version":2,"plugins":{"und@und":[{"scope":"user"}]}}"#,
        )
        .unwrap();
        assert!(detect_mcp_configured_in(Some(&home), Some(&repo)).claude);
        std::fs::remove_file(home.join(".claude/plugins/installed_plugins.json")).unwrap();

        // 3. Claude user `~/.claude.json` per-project entry
        let canon_repo = canonical_path_string(&repo);
        std::fs::write(
            home.join(".claude.json"),
            serde_json::json!({
                "projects": {
                    canon_repo: {
                        "mcpServers": {
                            "und": { "command": "und" }
                        }
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        assert!(detect_mcp_configured_in(Some(&home), Some(&repo)).claude);
        assert!(!detect_mcp_configured_in(Some(&home), None).claude);

        // 4. Codex `~/.codex/config.toml` (disabled entry ignored, enabled detected)
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::write(
            home.join(".codex/config.toml"),
            "[mcp_servers.und]\ncommand = \"und\"\nenabled = false\n",
        )
        .unwrap();
        assert!(!detect_mcp_configured_in(Some(&home), Some(&repo)).codex);

        std::fs::create_dir_all(repo.join(".codex")).unwrap();
        std::fs::write(
            repo.join(".codex/config.toml"),
            "[mcp_servers.\"und\"]\ncommand = \"und\"\nargs = [\"mcp\"]\n",
        )
        .unwrap();
        assert!(detect_mcp_configured_in(Some(&home), Some(&repo)).codex);

        // 5. Antigravity `~/.gemini/antigravity/mcp_config.json` & `~/.gemini/settings.json`
        std::fs::create_dir_all(home.join(".gemini/antigravity")).unwrap();
        std::fs::write(
            home.join(".gemini/antigravity/mcp_config.json"),
            r#"{"mcpServers":{"und":{"command":"und","args":["mcp"]}}}"#,
        )
        .unwrap();
        assert!(detect_mcp_configured_in(Some(&home), Some(&repo)).antigravity);

        std::fs::remove_file(home.join(".gemini/antigravity/mcp_config.json")).unwrap();
        std::fs::write(
            home.join(".gemini/settings.json"),
            r#"{"mcpServers":{"und":{"command":"und"}}}"#,
        )
        .unwrap();
        assert!(detect_mcp_configured_in(Some(&home), Some(&repo)).antigravity);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn detects_antigravity_cli_without_touching_known_headless_runners() {
        let base = temp_dir("agy-cli");
        let bin_dir = base.join(".local/bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        assert_eq!(
            detect_antigravity_cli_in(std::slice::from_ref(&bin_dir)),
            None
        );

        let binary_name = if cfg!(windows) { "agy.exe" } else { "agy" };
        let agy_path = bin_dir.join(binary_name);
        std::fs::write(&agy_path, "#!/bin/sh\n").unwrap();
        assert_eq!(detect_antigravity_cli_in(&[bin_dir]), Some(agy_path));

        // `agents::KNOWN` must remain strictly audited read-only runners only.
        assert!(crate::agents::known("agy").is_none());
        assert!(crate::agents::known("antigravity").is_none());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn resolves_brand_connection_state_priority() {
        let live = vec![LiveMcpSession {
            session: McpSession {
                pid: 42,
                started_ms: 100,
                last_seen_ms: 100,
                client_name: "claude-code".to_string(),
                project_root: "/tmp/p".to_string(),
            },
            brand: AgentBrand::Claude,
            project_match: true,
            working_now: true,
        }];
        assert!(matches!(
            brand_connection_state(AgentBrand::Claude, &live, true, true),
            AgentConnectionState::ConnectedLive {
                working_now: true,
                project_match: true,
                ..
            }
        ));
        assert_eq!(
            brand_connection_state(AgentBrand::Codex, &live, true, false),
            AgentConnectionState::Ready {
                brand: AgentBrand::Codex,
                cli_installed: true,
                mcp_configured: false,
            }
        );
        assert_eq!(
            brand_connection_state(AgentBrand::Antigravity, &live, false, false),
            AgentConnectionState::Disconnected {
                brand: Some(AgentBrand::Antigravity),
            }
        );
    }
}
