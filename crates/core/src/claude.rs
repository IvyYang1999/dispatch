//! A running Claude Code session: its live record, its inbox socket, its transcript.
//!
//! Claude Code lists each live session in `~/.claude/sessions/<pid>.json` with a
//! Unix socket (`messagingSocketPath`) and, since 2.1, a key file
//! `<pid>.<sha256(socket)>.key` whose `peerToken` a sender presents first. A
//! message written to the socket (priority "next") is read at the session's
//! next step: between tool calls of a running turn, or in a new turn when it is
//! idle. A session that bypasses permission prompts holds it instead, because
//! Dispatch does not attest a permission mode (`senderMode`) and Claude Code
//! delivers to such a session only from one that bypasses too, unless the
//! user's `crossSessionInbound` is `accept` (Settings → "跳过权限确认的会话立即收信",
//! or `dispatch inbound accept`). The app has no place to approve a held
//! message, so a message only counts as handed over once the transcript shows
//! it queued.

use crate::model::{home_dir, is_uuid, now_ms};
use anyhow::{Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
#[cfg(unix)]
use std::io::Write;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const SENDER: &str = "Dispatch";

#[derive(Debug, Clone)]
pub struct LiveInbox {
    pub session_id: String,
    pub pid: i32,
    pub socket: PathBuf,
    pub token: Option<String>,
    pub cwd: Option<String>,
    pub desktop: bool,
    pub host_session_id: Option<String>,
    pub name: Option<String>,
    pub status: Option<String>,
    pub updated_at: i64,
}

pub fn claude_home() -> PathBuf {
    if let Ok(h) = std::env::var("DISPATCH_CLAUDE_HOME") {
        return h.into();
    }
    home_dir().join(".claude")
}

#[cfg(unix)]
fn alive(pid: i32) -> bool {
    // kill(pid, 0) says whether the process exists; EPERM means it does, under another user.
    let r = unsafe { libc::kill(pid, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
fn alive(pid: i32) -> bool {
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
        .unwrap_or(false)
}

/// Whether this system can write to a session's inbox socket (Unix sockets). Elsewhere the
/// store and the hook carry every message.
pub fn inbox_supported() -> bool {
    cfg!(unix)
}

fn read_json(path: &Path, max: u64) -> Option<Value> {
    let md = fs::metadata(path).ok()?;
    if !md.is_file() || md.len() > max {
        return None;
    }
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

fn read_token(dir: &Path, pid: i32, socket: &str) -> Option<String> {
    let hash = hex::encode(Sha256::digest(socket.as_bytes()));
    let v = read_json(&dir.join(format!("{pid}.{hash}.key")), 64 * 1024)?;
    let t = v.get("peerToken")?.as_str()?;
    (t.len() >= 16 && t.len() <= 128 && t.chars().all(|c| c.is_ascii_hexdigit())).then(|| t.to_string())
}

/// Every live session with a usable inbox, newest record first per session.
pub fn live_records() -> Vec<LiveInbox> {
    let dir = claude_home().join("sessions");
    let Ok(entries) = fs::read_dir(&dir) else { return vec![] };
    let mut out: Vec<LiveInbox> = vec![];
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(stem) = name.strip_suffix(".json") else { continue };
        let Ok(pid) = stem.parse::<i32>() else { continue };
        let Some(r) = read_json(&e.path(), 256 * 1024) else { continue };
        let Some(sid) = r.get("sessionId").and_then(|v| v.as_str()) else { continue };
        if !is_uuid(sid) || r.get("pid").and_then(|v| v.as_i64()) != Some(pid as i64) || !alive(pid) {
            continue;
        }
        let Some(socket) = r.get("messagingSocketPath").and_then(|v| v.as_str()) else { continue };
        let sp = PathBuf::from(socket);
        if !sp.is_absolute() {
            continue;
        }
        #[cfg(unix)]
        {
            let Ok(md) = fs::symlink_metadata(&sp) else { continue };
            use std::os::unix::fs::FileTypeExt;
            if !md.file_type().is_socket() {
                continue;
            }
        }
        let inbox = LiveInbox {
            session_id: sid.to_lowercase(),
            pid,
            socket: sp,
            token: read_token(&dir, pid, socket),
            cwd: r.get("cwd").and_then(|v| v.as_str()).map(str::to_string),
            desktop: r.get("entrypoint").and_then(|v| v.as_str()).map(|s| s.starts_with("claude-desktop")).unwrap_or(false),
            host_session_id: r
                .get("hostSessionId")
                .and_then(|v| v.as_str())
                .filter(|s| s.starts_with("local_"))
                .map(str::to_string),
            name: r.get("name").and_then(|v| v.as_str()).map(str::to_string),
            status: r.get("status").and_then(|v| v.as_str()).map(str::to_string),
            updated_at: r.get("updatedAt").and_then(|v| v.as_i64()).unwrap_or(0),
        };
        match out.iter_mut().find(|x| x.session_id == inbox.session_id) {
            Some(prev) if prev.updated_at >= inbox.updated_at => {}
            Some(prev) => *prev = inbox,
            None => out.push(inbox),
        }
    }
    out
}

/// The live inbox of one session, or None when it is not running or has no inbox.
pub fn find_live(session_id: &str) -> Option<LiveInbox> {
    let want = session_id.to_lowercase();
    live_records().into_iter().find(|r| r.session_id == want)
}

/// The Claude Code session a command, a hook or an MCP server runs under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calling {
    pub session_id: String,
    /// The Claude Code process.
    pub pid: i32,
    pub cwd: Option<String>,
    pub desktop: bool,
    pub name: Option<String>,
}

/// What Claude Code's record for a running process says, inbox or not: a session that runs
/// unattended (a scheduled task's run) may have no inbox, and is still who it is (issue #58).
fn record_of(dir: &Path, pid: i32) -> Option<Calling> {
    let r = read_json(&dir.join(format!("{pid}.json")), 256 * 1024)?;
    let sid = r.get("sessionId").and_then(|v| v.as_str()).filter(|s| is_uuid(s))?;
    if r.get("pid").and_then(|v| v.as_i64()) != Some(pid as i64) || !alive(pid) {
        return None;
    }
    Some(Calling {
        session_id: sid.to_lowercase(),
        pid,
        cwd: r.get("cwd").and_then(|v| v.as_str()).map(str::to_string),
        desktop: r.get("entrypoint").and_then(|v| v.as_str()).is_some_and(|s| s.starts_with("claude-desktop")),
        name: r.get("name").and_then(|v| v.as_str()).map(str::to_string),
    })
}

/// The session Claude Code names to every process it starts (`CLAUDE_CODE_SESSION_ID`), taken
/// only with a Claude Code process among the parents (`claude`, the nearest one).
fn named_by_env(id: Option<&str>, claude: Option<i32>, entrypoint: Option<&str>, cwd: Option<String>) -> Option<Calling> {
    let id = id.map(str::trim).filter(|i| is_uuid(i))?;
    Some(Calling { session_id: id.to_lowercase(), pid: claude?, cwd, desktop: entrypoint.is_some_and(|e| e.starts_with("claude-desktop")), name: None })
}

/// Whether a program (its path, as `ps` gives it) is Claude Code itself.
fn is_claude_code(program: &str) -> bool {
    Path::new(program.trim()).file_name().and_then(|n| n.to_str()).is_some_and(|n| n == "claude" || n.eq_ignore_ascii_case("claude.exe"))
}

/// A process's parent, and its program's path where the platform says it cheaply.
#[cfg(unix)]
fn parent_and_program(pid: i32) -> Option<(i32, String)> {
    let out = std::process::Command::new("ps").args(["-o", "ppid=,comm=", "-p", &pid.to_string()]).output().ok()?;
    let line = String::from_utf8_lossy(&out.stdout);
    let (parent, program) = line.trim().split_once(char::is_whitespace)?;
    Some((parent.trim().parse().ok()?, program.trim().to_string()))
}

#[cfg(windows)]
fn parent_of(pid: i32) -> Option<i32> {
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &format!("(Get-CimInstance Win32_Process -Filter 'ProcessId={pid}').ParentProcessId")])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

#[cfg(windows)]
fn parent_and_program(pid: i32) -> Option<(i32, String)> {
    Some((parent_of(pid)?, String::new()))
}

fn my_parent() -> Option<i32> {
    #[cfg(unix)]
    {
        Some(std::os::unix::process::parent_id() as i32)
    }
    #[cfg(windows)]
    {
        parent_of(std::process::id() as i32)
    }
}

/// The Claude Code session this process was started by (an MCP server or a hook is its
/// child, sometimes through a shell): the first parent Claude Code keeps a record for, with an
/// inbox or without. Where no parent has one, the session Claude Code named to this process,
/// if a Claude Code process is among the parents (`named_by_env`); a session with a record is
/// always the one its record says.
pub fn caller_session() -> Option<Calling> {
    let dir = claude_home().join("sessions");
    let mut pid = my_parent()?;
    let mut claude: Option<i32> = None;
    for _ in 0..8 {
        if pid <= 1 {
            break;
        }
        if let Some(r) = record_of(&dir, pid) {
            return Some(r);
        }
        let Some((parent, program)) = parent_and_program(pid) else { break };
        if claude.is_none() && is_claude_code(&program) {
            claude = Some(pid);
        }
        pid = parent;
    }
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    named_by_env(env("CLAUDE_CODE_SESSION_ID").as_deref(), claude, env("CLAUDE_CODE_ENTRYPOINT").as_deref(), env("CLAUDE_PROJECT_DIR"))
}

/// Is the session's process alive at all (with or without an inbox)?
pub fn is_running(session_id: &str) -> bool {
    let want = session_id.to_lowercase();
    let dir = claude_home().join("sessions");
    let Ok(entries) = fs::read_dir(&dir) else { return false };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(stem) = name.strip_suffix(".json") else { continue };
        let Ok(pid) = stem.parse::<i32>() else { continue };
        let Some(r) = read_json(&e.path(), 256 * 1024) else { continue };
        if r.get("sessionId").and_then(|v| v.as_str()).map(|s| s.to_lowercase()) == Some(want.clone()) && alive(pid) {
            return true;
        }
    }
    false
}

/// What goes down the socket: the auth line (when there is a key), then the message as a user turn.
pub fn frames(inbox: &LiveInbox, text: &str, msg_id: &str) -> String {
    let mut lines = String::new();
    if let Some(t) = &inbox.token {
        lines.push_str(&serde_json::json!({ "type": "auth", "token": t }).to_string());
        lines.push('\n');
    }
    lines.push_str(
        &serde_json::json!({
            "type": "user",
            "session_id": inbox.session_id,
            "uuid": msg_id,
            "msg_id": msg_id,
            "from": SENDER,
            "priority": "next",
            "message": { "role": "user", "content": text }
        })
        .to_string(),
    );
    lines.push('\n');
    lines
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendOutcome {
    /// The frames were written: the session may have it, so never send again.
    Sent,
    /// Nothing was written (a stale record): the message can go another way.
    Unreachable,
}

#[cfg(windows)]
pub fn send(_inbox: &LiveInbox, _text: &str, _msg_id: &str, _timeout: Duration) -> SendOutcome {
    SendOutcome::Unreachable
}

#[cfg(unix)]
pub fn send(inbox: &LiveInbox, text: &str, msg_id: &str, timeout: Duration) -> SendOutcome {
    let Ok(mut s) = UnixStream::connect(&inbox.socket) else { return SendOutcome::Unreachable };
    let _ = s.set_write_timeout(Some(timeout));
    let _ = s.set_read_timeout(Some(timeout));
    if s.write_all(frames(inbox, text, msg_id).as_bytes()).is_err() {
        return SendOutcome::Unreachable;
    }
    let _ = s.shutdown(std::net::Shutdown::Write);
    // The session sends nothing back on success; drain whatever it might.
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    SendOutcome::Sent
}

// ---- Transcripts ----

/// Claude Code's project folder for a cwd: every non-alphanumeric character becomes '-'.
pub fn project_slug(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// `~/.claude/projects/<slug>/<id>.jsonl`, by cwd when known, else by searching every project.
pub fn transcript_path(session_id: &str, cwd: Option<&str>) -> Option<PathBuf> {
    let projects = claude_home().join("projects");
    if let Some(cwd) = cwd {
        let p = projects.join(project_slug(cwd)).join(format!("{session_id}.jsonl"));
        if p.is_file() {
            return Some(p);
        }
    }
    let mut best: Option<(PathBuf, std::time::SystemTime)> = None;
    for e in fs::read_dir(&projects).ok()?.flatten() {
        let p = e.path().join(format!("{session_id}.jsonl"));
        if let Ok(md) = fs::metadata(&p) {
            let m = md.modified().unwrap_or(std::time::UNIX_EPOCH);
            if best.as_ref().map(|(_, t)| m > *t).unwrap_or(true) {
                best = Some((p, m));
            }
        }
    }
    best.map(|(p, _)| p)
}

/// The `claude` program: on PATH or in the usual install folders, else the copy the Claude
/// desktop app keeps for its own Code sessions (the newest one). The app is started by Finder
/// without the terminal's PATH, so the folders are looked in directly.
pub fn executable() -> Option<PathBuf> {
    static FOUND: std::sync::Mutex<Option<(Instant, Option<PathBuf>)>> = std::sync::Mutex::new(None);
    if let Some((at, p)) = FOUND.lock().ok().and_then(|f| f.clone()) {
        if at.elapsed() < Duration::from_secs(60) {
            return p;
        }
    }
    let p = find_executable();
    if let Ok(mut f) = FOUND.lock() {
        *f = Some((Instant::now(), p.clone()));
    }
    p
}

fn find_executable() -> Option<PathBuf> {
    let home = home_dir();
    let names = crate::codex::command_names("claude");
    let mut candidates: Vec<PathBuf> = std::env::var_os("PATH").map(|paths| std::env::split_paths(&paths).flat_map(|dir| names.iter().map(move |n| dir.join(n)).collect::<Vec<_>>()).collect()).unwrap_or_default();
    for dir in [".local/bin", ".claude/local", ".local/node/bin", ".npm-global/bin", ".volta/bin", ".bun/bin"] {
        candidates.push(home.join(dir).join("claude"));
    }
    candidates.extend([PathBuf::from("/opt/homebrew/bin/claude"), PathBuf::from("/usr/local/bin/claude")]);
    if let Some(p) = candidates.into_iter().find(|p| crate::codex::is_executable(p)) {
        return Some(p);
    }
    let kept = home.join("Library/Application Support/Claude/claude-code");
    walkdir::WalkDir::new(kept)
        .max_depth(6)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file() && e.file_name() == "claude" && crate::codex::is_executable(e.path()))
        .max_by_key(|e| e.metadata().ok().and_then(|m| m.modified().ok()))
        .map(|e| e.path().to_path_buf())
}

/// The command that resumes a session in a terminal: the `claude` program found above, by its
/// full path (the terminal's own PATH may not have it, and the Claude app's copy is on no PATH).
/// None when there is no `claude` program on this machine at all.
pub fn resume_command(session_id: &str) -> Option<String> {
    let exe = executable()?;
    Some(format!("{} --resume {}", sh_quote(&exe.to_string_lossy()), session_id))
}

/// One word for a POSIX shell, whatever it holds.
pub fn sh_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+=:@%".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

thread_local! {
    /// The desktop app's records folder for this thread alone, ahead of the environment: how a
    /// test gives sessions a record of its own.
    static RECORDS_ROOT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Make this thread read the desktop app's records from `root` (None: back to the environment).
pub fn set_thread_records_root(root: Option<PathBuf>) {
    RECORDS_ROOT.with(|r| *r.borrow_mut() = root);
}

/// Where the Claude desktop app keeps a record of each of its Code sessions.
fn desktop_records_root() -> PathBuf {
    if let Some(r) = RECORDS_ROOT.with(|r| r.borrow().clone()) {
        return r;
    }
    if let Ok(d) = std::env::var("DISPATCH_CLAUDE_APP_SESSIONS") {
        return d.into();
    }
    home_dir().join("Library/Application Support/Claude/claude-code-sessions")
}

/// A run of a scheduled task in the Claude desktop app: the task's id, and the run's title (the
/// task's, unless the run was renamed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledRun {
    pub task: String,
    pub title: Option<String>,
}

/// What the desktop app's records say, by Claude Code session id: the app's own id for the
/// session, and the scheduled task it is a run of.
#[derive(Debug, Default)]
struct DesktopIndex {
    app_ids: std::sync::Arc<std::collections::HashMap<String, String>>,
    runs: std::collections::HashMap<String, ScheduledRun>,
}

/// The desktop app's records, read again when what was read is older than `max_age`.
fn desktop_index(max_age: Duration) -> std::sync::Arc<DesktopIndex> {
    type Kept = (PathBuf, Instant, std::sync::Arc<DesktopIndex>);
    static KEPT: std::sync::Mutex<Option<Kept>> = std::sync::Mutex::new(None);
    let root = desktop_records_root();
    if let Some((r, at, m)) = KEPT.lock().ok().and_then(|k| k.clone()) {
        if r == root && at.elapsed() < max_age {
            return m;
        }
    }
    let m = std::sync::Arc::new(desktop_index_in(&root));
    if let Ok(mut k) = KEPT.lock() {
        *k = Some((root, Instant::now(), m.clone()));
    }
    m
}

/// The Claude desktop app's Code sessions, as Claude Code session id → the app's own id
/// (`local_…`, what `claude://code/continue` opens). These records are there whether or not the
/// session is running, so a closed desktop session is opened in the app, not in a terminal.
pub fn desktop_sessions() -> std::sync::Arc<std::collections::HashMap<String, String>> {
    desktop_index(Duration::from_secs(30)).app_ids.clone()
}

/// The scheduled task a Claude session is a run of, as the desktop app's record of the run says.
/// Every run starts a new session, so what the user decides about one run is kept for the task
/// (issue #58). A run that started after the records were last read is looked for again.
pub fn scheduled_run(session_id: &str) -> Option<ScheduledRun> {
    let id = session_id.trim().to_lowercase();
    if !is_uuid(&id) {
        return None;
    }
    if let Some(r) = desktop_index(Duration::from_secs(30)).runs.get(&id) {
        return Some(r.clone());
    }
    desktop_index(Duration::from_secs(5)).runs.get(&id).cloned()
}

/// A scheduled task's id as the app writes it: a short slug, nothing else.
fn task_id(v: &str) -> Option<String> {
    let v = v.trim();
    (!v.is_empty() && v.len() <= 128 && v.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))).then(|| v.to_string())
}

fn desktop_index_in(root: &Path) -> DesktopIndex {
    let mut app_ids = std::collections::HashMap::new();
    let mut runs = std::collections::HashMap::new();
    for e in walkdir::WalkDir::new(root).max_depth(3).into_iter().flatten() {
        let name = e.file_name().to_string_lossy();
        if !e.file_type().is_file() || !name.starts_with("local_") || !name.ends_with(".json") {
            continue;
        }
        let Some(r) = read_json(e.path(), 4 * 1024 * 1024) else { continue };
        let Some(app_id) = r.get("sessionId").and_then(|v| v.as_str()).filter(|s| s.starts_with("local_")) else { continue };
        let task = r.get("scheduledTaskId").and_then(|v| v.as_str()).and_then(task_id);
        let title = r.get("title").and_then(|v| v.as_str()).map(crate::model::one_line).filter(|t| !t.is_empty());
        // the session it runs now, and the one it last answered from (a resume can start a new one)
        for k in ["cliSessionId", "lastAssistantCliSessionId"] {
            if let Some(id) = r.get(k).and_then(|v| v.as_str()).filter(|id| is_uuid(id)) {
                let id = id.to_lowercase();
                if let Some(task) = &task {
                    runs.entry(id.clone()).or_insert_with(|| ScheduledRun { task: task.clone(), title: title.clone() });
                }
                app_ids.entry(id).or_insert_with(|| app_id.to_string());
            }
        }
    }
    DesktopIndex { app_ids: std::sync::Arc::new(app_ids), runs }
}

/// The end of a file, whole lines only.
pub fn read_tail(path: &Path, bytes: u64) -> std::io::Result<String> {
    let mut f = fs::File::open(path)?;
    let size = f.metadata()?.len();
    let start = size.saturating_sub(bytes);
    f.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::with_capacity((size - start) as usize);
    f.read_to_end(&mut buf)?;
    let text = String::from_utf8_lossy(&buf).to_string();
    Ok(if start > 0 {
        match text.find('\n') {
            Some(i) => text[i + 1..].to_string(),
            None => String::new(),
        }
    } else {
        text
    })
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Did the session queue the message? It writes the queue entry to its transcript right
/// away, even mid-turn; a held or refused message leaves no trace until it is let in.
pub fn queued(session_id: &str, cwd: Option<&str>, msg_id: &str, text: &str, timeout: Duration) -> bool {
    let want = squash(text);
    let since = now_ms() - 5000;
    let deadline = Instant::now() + timeout;
    let mut file: Option<PathBuf> = None;
    loop {
        if file.is_none() {
            file = transcript_path(session_id, cwd);
        }
        if let Some(f) = &file {
            let tail = read_tail(f, 1024 * 1024).unwrap_or_default();
            for line in tail.lines() {
                if !line.contains(msg_id) && !line.contains("\"enqueue\"") {
                    continue;
                }
                let Ok(r) = serde_json::from_str::<Value>(line) else { continue };
                if r.get("uuid").and_then(|v| v.as_str()) == Some(msg_id)
                    || r.pointer("/origin/msg_id").and_then(|v| v.as_str()) == Some(msg_id)
                {
                    return true;
                }
                if r.get("type").and_then(|v| v.as_str()) == Some("queue-operation")
                    && r.get("operation").and_then(|v| v.as_str()) == Some("enqueue")
                    && r.get("content").and_then(|v| v.as_str()).map(squash) == Some(want.clone())
                {
                    let ts = r
                        .get("timestamp")
                        .and_then(|v| v.as_str())
                        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                        .map(|d| d.timestamp_millis())
                        .unwrap_or(0);
                    if ts >= since {
                        return true;
                    }
                }
            }
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Modes already read, keyed by transcript path, valid while the file's mtime and size hold.
static MODES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, (i64, u64, Option<String>)>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// The permission mode of the session's latest turn, as its transcript records it.
/// Every turn writes it, so the last half megabyte is enough.
pub fn mode(session_id: &str, cwd: Option<&str>) -> Option<String> {
    let file = transcript_path(session_id, cwd)?;
    let md = fs::metadata(&file).ok()?;
    let mtime = md.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
    let size = md.len();
    if let Some((m, s, mode)) = MODES.lock().unwrap().get(&file) {
        if *m == mtime && *s == size {
            return mode.clone();
        }
    }
    let cached = MODES.lock().unwrap().get(&file).cloned();
    let mode = match cached {
        // the file only grew: a newer mode can only be in the new bytes, else the old one stands
        Some((_, old_size, Some(old))) if size >= old_size => mode_in_range(&file, old_size, size).or(Some(old)),
        _ => mode_from_file(&file),
    };
    MODES.lock().unwrap().insert(file, (mtime, size, mode.clone()));
    mode
}

const MODE_CHUNK: u64 = 512 * 1024;
/// How far back a transcript is read for its mode before giving up (the record is written
/// once per mode change, so it is usually near the start of a long file).
const MODE_SCAN_MAX: u64 = 64 * 1024 * 1024;

fn last_mode_in(text: &str) -> Option<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#""permissionMode":"([A-Za-z]+)""#).unwrap());
    RE.captures_iter(text).last().map(|c| c[1].to_string())
}

fn read_range(path: &Path, from: u64, to: u64) -> Option<String> {
    let mut f = fs::File::open(path).ok()?;
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut buf = vec![0u8; (to - from) as usize];
    f.read_exact(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).to_string())
}

/// The last `permissionMode` written between two offsets.
fn mode_in_range(path: &Path, from: u64, to: u64) -> Option<String> {
    if to <= from {
        return None;
    }
    // a record straddling the old end is still seen
    let from = from.saturating_sub(4096);
    last_mode_in(&read_range(path, from, to)?)
}

/// The last `permissionMode` anywhere in the file: read backwards in half-megabyte pieces
/// (each overlapping the next by a few KB so a record on the seam is not missed).
pub fn mode_from_file(path: &Path) -> Option<String> {
    let size = fs::metadata(path).ok()?.len();
    let mut end = size;
    let mut scanned = 0u64;
    while end > 0 && scanned < MODE_SCAN_MAX {
        let start = end.saturating_sub(MODE_CHUNK);
        let text = read_range(path, start, (end + 4096).min(size))?;
        if let Some(m) = last_mode_in(&text) {
            return Some(m);
        }
        scanned += end - start;
        end = start;
    }
    None
}

/// Claude Code's `crossSessionInbound` in the user's settings: `accept`, `hold`, `refuse`, or None.
pub fn inbound_setting() -> Option<String> {
    read_json(&claude_home().join("settings.json"), 1024 * 1024)?.get("crossSessionInbound")?.as_str().map(str::to_string)
}

/// Set it, or clear it with None. The settings file is backed up first, like the hook does.
pub fn set_inbound(value: Option<&str>) -> Result<()> {
    let path = claude_home().join("settings.json");
    let mut v: Value = match fs::read_to_string(&path) {
        Ok(t) => serde_json::from_str(&t).context("settings.json is not valid JSON")?,
        Err(_) => serde_json::json!({}),
    };
    if path.exists() {
        let bak = claude_home().join(format!("settings.json.bak-dispatch-{}", chrono::Local::now().format("%Y%m%dT%H%M%S")));
        fs::copy(&path, &bak)?;
    }
    let obj = v.as_object_mut().context("settings.json root is not an object")?;
    match value {
        Some(x) => {
            obj.insert("crossSessionInbound".into(), serde_json::json!(x));
        }
        None => {
            obj.remove("crossSessionInbound");
        }
    }
    fs::create_dir_all(claude_home())?;
    fs::write(&path, serde_json::to_string_pretty(&v)? + "\n")?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Accept,
    Hold,
    Refuse,
}

/// What the session would do with a message from us. Claude Code holds messages while
/// the session runs in bypassPermissions unless `crossSessionInbound` says otherwise;
/// an unknown mode counts as holding, but is reported as unknown, not as bypassing.
pub fn gate(session_id: &str, cwd: Option<&str>) -> Gate {
    gate_reason(session_id, cwd).0
}

/// The gate and why: `crossSessionInbound=accept|hold|refuse`, `bypassPermissions`, `mode
/// unknown`, or `mode=<the mode>`.
pub fn gate_reason(session_id: &str, cwd: Option<&str>) -> (Gate, String) {
    let settings = read_json(&claude_home().join("settings.json"), 1024 * 1024);
    match settings.as_ref().and_then(|s| s.get("crossSessionInbound")).and_then(|v| v.as_str()) {
        Some("accept") => return (Gate::Accept, "crossSessionInbound=accept".into()),
        Some("refuse") => return (Gate::Refuse, "crossSessionInbound=refuse".into()),
        Some("hold") => return (Gate::Hold, "crossSessionInbound=hold".into()),
        _ => {}
    }
    match mode(session_id, cwd).as_deref() {
        None => (Gate::Hold, "mode unknown".into()),
        Some("bypassPermissions") => (Gate::Hold, "bypassPermissions".into()),
        Some(m) => (Gate::Accept, format!("mode={m}")),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Receipt {
    /// The message is not in the last 4 MiB of the transcript: held, refused, or out of range.
    NotFound,
    /// Found, nothing after it yet.
    Queued,
    /// The session has started answering it.
    Started,
    /// The session ended the turn it started on this message.
    Completed { turn_id: String },
}

/// One transcript row, as much of it as following a message needs.
struct Row {
    user: bool,
    assistant: bool,
    meta: bool,
    end_turn: bool,
    uuid: Option<String>,
    parent: Option<String>,
}

/// `message.stop_reason`, whatever else the message holds (and whatever it is: an object, or not).
#[derive(Default)]
struct StopReason(Option<String>);

impl<'de> serde::Deserialize<'de> for StopReason {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = StopReason;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a message")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> std::result::Result<StopReason, A::Error> {
                let mut out = None;
                while let Some(key) = map.next_key::<std::borrow::Cow<str>>()? {
                    if key == "stop_reason" {
                        out = map.next_value::<Option<String>>().unwrap_or(None);
                    } else {
                        map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
                Ok(StopReason(out))
            }
            fn visit_str<E>(self, _: &str) -> std::result::Result<StopReason, E> {
                Ok(StopReason(None))
            }
            fn visit_unit<E>(self) -> std::result::Result<StopReason, E> {
                Ok(StopReason(None))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<StopReason, A::Error> {
                while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                Ok(StopReason(None))
            }
        }
        d.deserialize_any(V)
    }
}

/// The fields of a row that are read; the rest (the text, the tool output) is skipped unparsed.
#[derive(serde::Deserialize)]
struct RawRow {
    #[serde(rename = "type", default)]
    ty: Option<String>,
    #[serde(default)]
    uuid: Option<String>,
    #[serde(rename = "parentUuid", default)]
    parent: Option<String>,
    #[serde(rename = "isMeta", default)]
    meta: Option<bool>,
    #[serde(default)]
    message: StopReason,
}

fn rows_of(tail: &str) -> Vec<Row> {
    tail.lines()
        .filter_map(|l| serde_json::from_str::<RawRow>(l).ok())
        .map(|r| Row {
            user: r.ty.as_deref() == Some("user"),
            assistant: r.ty.as_deref() == Some("assistant"),
            meta: r.meta.unwrap_or(false),
            end_turn: r.message.0.as_deref() == Some("end_turn"),
            uuid: r.uuid,
            parent: r.parent,
        })
        .collect()
}

/// The last 4 MiB of each transcript, read once per version of the file (its size and time).
/// Every copy delivered to a session asks about the same file, and the app asks every few
/// seconds; parsing it for each of them was most of the app's idle work.
type Tails = std::collections::HashMap<PathBuf, (u64, Option<std::time::SystemTime>, std::sync::Arc<Vec<Row>>)>;
static TAILS: std::sync::LazyLock<std::sync::Mutex<Tails>> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));
/// Where a session's transcript was last found, so the projects folder is not searched each time.
static TRANSCRIPTS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, PathBuf>>> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

fn transcript_of(session_id: &str, cwd: Option<&str>) -> Option<PathBuf> {
    if cwd.is_none() {
        if let Some(p) = TRANSCRIPTS.lock().ok().and_then(|m| m.get(session_id).cloned()) {
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let p = transcript_path(session_id, cwd)?;
    if let Ok(mut m) = TRANSCRIPTS.lock() {
        m.insert(session_id.to_string(), p.clone());
    }
    Some(p)
}

fn tail_rows(file: &Path) -> Result<std::sync::Arc<Vec<Row>>> {
    let md = fs::metadata(file)?;
    let (len, modified) = (md.len(), md.modified().ok());
    if let Some((l, m, rows)) = TAILS.lock().ok().and_then(|t| t.get(file).cloned()) {
        if l == len && m == modified {
            return Ok(rows);
        }
    }
    let rows = std::sync::Arc::new(rows_of(&read_tail(file, 4 * 1024 * 1024)?));
    if let Ok(mut t) = TAILS.lock() {
        // a handful of sessions are live at once; do not keep every file ever asked about
        if t.len() >= 64 {
            t.clear();
        }
        t.insert(file.to_path_buf(), (len, modified, rows.clone()));
    }
    Ok(rows)
}

/// Follow the message through the transcript: port of Dark Console's refresh.
pub fn receipt(session_id: &str, cwd: Option<&str>, msg_id: &str) -> Result<Receipt> {
    let file = transcript_of(session_id, cwd).context("transcript not found")?;
    Ok(receipt_in(&tail_rows(&file)?, msg_id))
}

fn receipt_in(rows: &[Row], msg_id: &str) -> Receipt {
    let Some(start) = rows.iter().position(|r| r.user && r.uuid.as_deref() == Some(msg_id)) else {
        return Receipt::NotFound;
    };
    let mut chain: std::collections::HashSet<&str> = std::collections::HashSet::new();
    chain.insert(msg_id);
    let mut answered = false;
    for row in &rows[start + 1..] {
        let Some(parent) = row.parent.as_deref() else { continue };
        if !chain.contains(parent) {
            continue;
        }
        if row.user && !row.meta {
            break;
        }
        if let Some(u) = row.uuid.as_deref() {
            chain.insert(u);
        }
        if row.assistant {
            answered = true;
            if row.end_turn {
                return Receipt::Completed { turn_id: row.uuid.clone().unwrap_or_default() };
            }
        }
    }
    if answered {
        Receipt::Started
    } else {
        Receipt::Queued
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_followed_through_the_rows_after_it() {
        let m = "11111111-2222-4333-8444-555555555555";
        let user = format!(r#"{{"type":"user","uuid":"{m}","parentUuid":"p0","message":{{"role":"user","content":"hello"}}}}"#);
        let other = r#"{"type":"user","uuid":"zz","parentUuid":"p0","message":"a plain string, as some rows carry"}"#;
        let working = r#"{"type":"assistant","uuid":"a1","parentUuid":"11111111-2222-4333-8444-555555555555","message":{"stop_reason":"tool_use","content":[{"type":"text","text":"on it"}]}}"#;
        let tool = r#"{"type":"user","isMeta":true,"uuid":"t1","parentUuid":"a1","message":{"content":[{"type":"tool_result","content":"x"}]}}"#;
        let done = r#"{"type":"assistant","uuid":"a2","parentUuid":"t1","message":{"stop_reason":"end_turn","content":[]}}"#;
        let state = |lines: &[&str]| receipt_in(&rows_of(&lines.join("\n")), m);
        assert_eq!(state(&[other]), Receipt::NotFound);
        assert_eq!(state(&[other, &user]), Receipt::Queued);
        assert_eq!(state(&[&user, working, "not json at all"]), Receipt::Started);
        assert_eq!(state(&[&user, working, tool, done]), Receipt::Completed { turn_id: "a2".into() });
        // the next thing the person says ends the chain: a later end_turn is not this message's
        let next = r#"{"type":"user","uuid":"u2","parentUuid":"a1","message":{"content":"and another thing"}}"#;
        let late = r#"{"type":"assistant","uuid":"a3","parentUuid":"u2","message":{"stop_reason":"end_turn"}}"#;
        assert_eq!(state(&[&user, working, next, late]), Receipt::Started);
    }

    #[test]
    fn a_session_without_an_inbox_is_still_recognized() {
        let dir = std::env::temp_dir().join(format!("dispatch-records-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let me = std::process::id() as i32;
        let id = "42929D07-E293-4AEC-8927-2F82342DA663";
        // an unattended run: no messagingSocketPath
        fs::write(dir.join(format!("{me}.json")), format!(r#"{{"pid":{me},"sessionId":"{id}","cwd":"/tmp/p","entrypoint":"claude-desktop","name":"daily check"}}"#)).unwrap();
        let c = record_of(&dir, me).unwrap();
        assert_eq!(c.session_id, id.to_lowercase());
        assert_eq!((c.pid, c.cwd.as_deref(), c.desktop, c.name.as_deref()), (me, Some("/tmp/p"), true, Some("daily check")));
        // a record that names another process, or no session, says nothing
        let other = me + 1;
        fs::write(dir.join(format!("{other}.json")), format!(r#"{{"pid":{me},"sessionId":"{id}"}}"#)).unwrap();
        assert!(record_of(&dir, other).is_none());
        fs::write(dir.join(format!("{me}.json")), format!(r#"{{"pid":{me},"sessionId":"not-a-session"}}"#)).unwrap();
        assert!(record_of(&dir, me).is_none());
        // nor does one for a process that has ended
        let gone = i32::MAX;
        fs::write(dir.join(format!("{gone}.json")), format!(r#"{{"pid":{gone},"sessionId":"{id}"}}"#)).unwrap();
        assert!(record_of(&dir, gone).is_none());
        assert!(record_of(&dir.join("missing"), me).is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_session_claude_code_names_counts_only_under_claude_code() {
        let id = "42929D07-E293-4AEC-8927-2F82342DA663";
        let c = named_by_env(Some(id), Some(4242), Some("claude-desktop"), Some("/tmp/p".into())).unwrap();
        assert_eq!((c.session_id.as_str(), c.pid, c.desktop, c.cwd.as_deref(), c.name), (id.to_lowercase().as_str(), 4242, true, Some("/tmp/p"), None));
        assert!(!named_by_env(Some(id), Some(1), Some("cli"), None).unwrap().desktop);
        assert_eq!(named_by_env(Some(id), None, Some("claude-desktop"), None), None, "no Claude Code among the parents");
        assert_eq!(named_by_env(Some("cli"), Some(4242), None, None), None);
        assert_eq!(named_by_env(None, Some(4242), None, None), None);
        assert!(is_claude_code("/Users/me/Library/Application Support/Claude/claude-code/2.1.335/claude"));
        assert!(is_claude_code("claude"));
        assert!(!is_claude_code("/Applications/Claude.app/Contents/MacOS/Claude"), "the desktop app is not Claude Code");
        assert!(!is_claude_code("/usr/local/bin/node"));
        assert!(!is_claude_code("/tmp/claude-helper"));
        assert!(!is_claude_code(""));
    }

    #[test]
    fn the_desktop_app_records_say_which_sessions_open_in_claude() {
        let dir = std::env::temp_dir().join(format!("dispatch-desktop-{}", uuid::Uuid::new_v4()));
        let inner = dir.join("account").join("org");
        fs::create_dir_all(&inner).unwrap();
        fs::write(inner.join("local_aaaa.json"), r#"{"sessionId":"local_aaaa","cliSessionId":"42929D07-E293-4AEC-8927-2F82342DA663","lastAssistantCliSessionId":"11111111-2222-4333-8444-555555555555","title":"handoff"}"#).unwrap();
        fs::write(inner.join("local_bbbb.json"), r#"{"sessionId":"not-local","cliSessionId":"22222222-2222-4333-8444-555555555555"}"#).unwrap();
        fs::write(inner.join("other.json"), r#"{"sessionId":"local_cccc","cliSessionId":"33333333-2222-4333-8444-555555555555"}"#).unwrap();
        fs::write(inner.join("local_dddd.json"), "not json").unwrap();
        let ix = desktop_index_in(&dir);
        let m = &ix.app_ids;
        assert_eq!(m.get("42929d07-e293-4aec-8927-2f82342da663").map(String::as_str), Some("local_aaaa"));
        assert_eq!(m.get("11111111-2222-4333-8444-555555555555").map(String::as_str), Some("local_aaaa"));
        assert_eq!(m.len(), 2, "only the app's own records, and only what they say");
        assert!(ix.runs.is_empty(), "none of them is a scheduled task's run");
        assert!(desktop_index_in(&dir.join("missing")).app_ids.is_empty());

        // a scheduled task's runs: each its own session, all of one task
        fs::write(inner.join("local_run1.json"), r#"{"sessionId":"local_run1","cliSessionId":"44444444-2222-4333-8444-555555555555","title":"Daily\ncheck","scheduledTaskId":"daily-check"}"#).unwrap();
        fs::write(inner.join("local_run2.json"), r#"{"sessionId":"local_run2","cliSessionId":"55555555-2222-4333-8444-555555555555","scheduledTaskId":"daily-check"}"#).unwrap();
        fs::write(inner.join("local_odd.json"), r#"{"sessionId":"local_odd","cliSessionId":"66666666-2222-4333-8444-555555555555","scheduledTaskId":"not a task id"}"#).unwrap();
        let ix = desktop_index_in(&dir);
        assert_eq!(ix.runs.get("44444444-2222-4333-8444-555555555555"), Some(&ScheduledRun { task: "daily-check".into(), title: Some("Daily check".into()) }), "the title is one line");
        assert_eq!(ix.runs.get("55555555-2222-4333-8444-555555555555").map(|r| r.task.as_str()), Some("daily-check"));
        assert!(!ix.runs.contains_key("66666666-2222-4333-8444-555555555555"), "an id that is no task's slug is not taken");
        set_thread_records_root(Some(dir.clone()));
        assert_eq!(scheduled_run("44444444-2222-4333-8444-555555555555").map(|r| r.task), Some("daily-check".into()));
        assert_eq!(scheduled_run("42929d07-e293-4aec-8927-2f82342da663"), None);
        assert_eq!(scheduled_run("cli"), None);
        set_thread_records_root(None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_path_is_one_word_to_the_shell() {
        assert_eq!(sh_quote("/usr/local/bin/claude"), "/usr/local/bin/claude");
        assert_eq!(sh_quote("/Users/me/Library/Application Support/Claude/claude"), "'/Users/me/Library/Application Support/Claude/claude'");
        assert_eq!(sh_quote("it's"), "'it'\\''s'");
        assert_eq!(sh_quote(""), "''");
    }

    #[test]
    fn a_transcript_is_read_once_per_version_of_the_file() {
        let dir = std::env::temp_dir().join(format!("dispatch-tail-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("t.jsonl");
        fs::write(&file, "{\"type\":\"user\",\"uuid\":\"m1\"}\n").unwrap();
        let first = tail_rows(&file).unwrap();
        let again = tail_rows(&file).unwrap();
        assert!(std::sync::Arc::ptr_eq(&first, &again), "unchanged file: the parsed rows are reused");
        fs::write(&file, "{\"type\":\"user\",\"uuid\":\"m1\"}\n{\"type\":\"assistant\",\"uuid\":\"a1\",\"parentUuid\":\"m1\"}\n").unwrap();
        let grown = tail_rows(&file).unwrap();
        assert_eq!(grown.len(), 2, "the file grew: read again");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn slug_matches_claude_code() {
        assert_eq!(project_slug("/Users/creator/vaults/main-2026-10-05/项目/开发项目/Agent信箱"), "-Users-creator-vaults-main-2026-10-05---------Agent--");
    }

    #[test]
    fn the_mode_is_found_however_far_back_and_the_newest_wins() {
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("dispatch-mode-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("s.jsonl");
        let mut text = String::from("{\"type\":\"user\",\"permissionMode\":\"auto\",\"message\":{\"content\":\"hi\"}}\n");
        let filler = format!("{{\"type\":\"assistant\",\"message\":{{\"content\":\"{}\"}}}}\n", "x".repeat(1000));
        for _ in 0..700 {
            text.push_str(&filler);
        }
        fs::write(&file, &text).unwrap();
        assert!(fs::metadata(&file).unwrap().len() > 512 * 1024, "the mode line is outside the old half-megabyte window");
        assert_eq!(mode_from_file(&file).as_deref(), Some("auto"));
        assert_eq!(mode_in_range(&file, 8192, fs::metadata(&file).unwrap().len()), None, "nothing newer after the first line");
        let before = fs::metadata(&file).unwrap().len();
        fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(b"{\"type\":\"user\",\"permissionMode\":\"bypassPermissions\"}\n").unwrap();
        assert_eq!(mode_in_range(&file, before, fs::metadata(&file).unwrap().len()).as_deref(), Some("bypassPermissions"), "the appended bytes carry the newer mode");
        assert_eq!(mode_from_file(&file).as_deref(), Some("bypassPermissions"));
        fs::write(&file, "{\"type\":\"user\"}\n").unwrap();
        assert_eq!(mode_from_file(&file), None, "no record: unknown, not bypass");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn frames_carry_auth_then_user() {
        let inbox = LiveInbox {
            session_id: "s".into(),
            pid: 1,
            socket: "/tmp/x".into(),
            token: Some("abcd".into()),
            cwd: None,
            desktop: false,
            host_session_id: None,
            name: None,
            status: None,
            updated_at: 0,
        };
        let f = frames(&inbox, "hi", "m1");
        let lines: Vec<&str> = f.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("\"auth\""));
        assert!(lines[1].contains("\"priority\":\"next\""));
    }
}
