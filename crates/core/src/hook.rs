//! The Claude Code hook that hands waiting messages over.
//!
//! Installed into `~/.claude/settings.json` as three entries (UserPromptSubmit,
//! Stop, SessionStart) that run `dispatch hook run`. The hook reads the
//! session id from the event on stdin, lists that session's unread messages,
//! prints them (stdout for prompt/start events, stderr with exit 2 for Stop so
//! the session keeps working on them) and marks them read.
//!
//! What SessionStart prints reaches the model only if a turn follows in that process. Opening a
//! session can start a process that runs the hook and then no turn at all (the Claude app does,
//! for a session nobody types in), so what it handed over stays unread until the session shows
//! it took it: a later prompt or stop in the same process, or the message in the session's
//! record. Until then it is handed over again at the session's next start or prompt.

use crate::claude::claude_home;
use crate::i18n::t;
use crate::store::{Store, READ_BY_HOOK};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::fs;

const EVENTS: [&str; 3] = ["UserPromptSubmit", "Stop", "SessionStart"];
const MARK: &str = " hook run";

fn command_for(bin: &str) -> String {
    format!("\"{bin}\"{MARK}")
}

fn is_ours(entry: &Value) -> bool {
    entry
        .get("hooks")
        .and_then(|h| h.as_array())
        .map(|hs| hs.iter().any(|h| h.get("command").and_then(|c| c.as_str()).map(|c| c.contains(MARK) && c.contains("dispatch")).unwrap_or(false)))
        .unwrap_or(false)
}

pub fn installed() -> bool {
    let Some(v) = fs::read_to_string(claude_home().join("settings.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return false };
    EVENTS.iter().all(|ev| v.pointer(&format!("/hooks/{ev}")).and_then(|a| a.as_array()).map(|a| a.iter().any(is_ours)).unwrap_or(false))
}

/// Add the three entries, replacing any earlier ones of ours (so the hook follows the
/// binary when it moves). Backs the settings file up first.
pub fn install(bin: &str) -> Result<()> {
    let path = claude_home().join("settings.json");
    let mut v: Value = match fs::read_to_string(&path) {
        Ok(t) => serde_json::from_str(&t).context("settings.json is not valid JSON")?,
        Err(_) => json!({}),
    };
    if path.exists() {
        let bak = claude_home().join(format!("settings.json.bak-dispatch-{}", chrono::Local::now().format("%Y%m%dT%H%M%S")));
        fs::copy(&path, &bak)?;
    }
    let hooks = v.as_object_mut().context("settings.json root is not an object")?.entry("hooks").or_insert(json!({}));
    let hooks = hooks.as_object_mut().context("hooks is not an object")?;
    for ev in EVENTS {
        let arr = hooks.entry(ev).or_insert(json!([]));
        let arr = arr.as_array_mut().context("hook list is not an array")?;
        arr.retain(|e| !is_ours(e));
        arr.push(json!({ "hooks": [{ "type": "command", "command": command_for(bin), "timeout": 20 }] }));
    }
    fs::create_dir_all(claude_home())?;
    fs::write(&path, serde_json::to_string_pretty(&v)? + "\n")?;
    Ok(())
}

/// Remove exactly our entries.
pub fn uninstall() -> Result<()> {
    let path = claude_home().join("settings.json");
    let Ok(t) = fs::read_to_string(&path) else { return Ok(()) };
    let mut v: Value = serde_json::from_str(&t)?;
    if let Some(hooks) = v.get_mut("hooks").and_then(|h| h.as_object_mut()) {
        for ev in EVENTS {
            if let Some(arr) = hooks.get_mut(ev).and_then(|a| a.as_array_mut()) {
                arr.retain(|e| !is_ours(e));
            }
        }
    }
    fs::write(&path, serde_json::to_string_pretty(&v)? + "\n")?;
    Ok(())
}

/// Take a copy out of the box while it is handed over, so a second hook run (the plugin's and
/// the installed one both fire on the same event) does not hand it over as well. The file comes
/// back under its name once marked.
fn claim(path: &str) -> Option<String> {
    let claimed = format!("{path}.handing");
    fs::rename(path, &claimed).ok()?;
    Some(claimed)
}

fn release(claimed: &str) -> Option<String> {
    let back = claimed.strip_suffix(".handing")?.to_string();
    fs::rename(claimed, &back).ok()?;
    Some(back)
}

/// A copy left claimed by a run that died comes back after `age`.
pub fn recover_stale(store: &Store, age: std::time::Duration) -> usize {
    let mut n = 0;
    let Ok(boxes) = fs::read_dir(store.messages_dir()) else { return 0 };
    for b in boxes.flatten() {
        let Ok(files) = fs::read_dir(b.path()) else { continue };
        for f in files.flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            if !name.ends_with(".md.handing") {
                continue;
            }
            let old = f.metadata().and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok()).map(|e| e >= age).unwrap_or(true);
            if old && release(&f.path().to_string_lossy()).is_some() {
                n += 1;
            }
        }
    }
    n
}

/// How a SessionStart handing is written in the run log: the process it was for, when known.
fn start_detail(process: Option<i32>) -> String {
    match process {
        Some(p) => format!("SessionStart pid {p}"),
        None => "SessionStart".into(),
    }
}

/// The last time SessionStart handed this copy over, and the process it was for: None when it
/// never did; Some(None) when the process was not known.
fn handed_at_start(runs: &[crate::store::Run]) -> Option<Option<i32>> {
    runs.iter().rev().find(|r| r.action == "hook" && r.result == "handed" && r.detail.starts_with("SessionStart")).map(|r| r.detail.strip_prefix("SessionStart pid ").and_then(|p| p.trim().parse().ok()))
}

pub struct HookOutput {
    pub text: String,
    pub to_stderr: bool,
    pub exit_code: i32,
}

/// Handle one hook event: `input` is the JSON Claude Code pipes to the hook.
pub fn run(store: &Store, input: &str) -> Result<HookOutput> {
    run_for(store, input, || crate::claude::caller_session().map(|c| c.pid))
}

/// `run`, for the Claude Code process `process` finds: what SessionStart hands over is part of
/// that process's next turn.
fn run_for(store: &Store, input: &str, process: impl FnOnce() -> Option<i32>) -> Result<HookOutput> {
    let quiet = HookOutput { text: String::new(), to_stderr: false, exit_code: 0 };
    let Ok(ev) = serde_json::from_str::<Value>(input) else { return Ok(quiet) };
    let Some(sid) = ev.get("session_id").and_then(|v| v.as_str()) else { return Ok(quiet) };
    let event = ev.get("hook_event_name").and_then(|v| v.as_str()).unwrap_or("");
    if ev.get("stop_hook_active").and_then(|v| v.as_bool()).unwrap_or(false) {
        return Ok(quiet);
    }
    recover_stale(store, std::time::Duration::from_secs(60));
    // a channel post its team does not push stays in the channel (`channel::held_back`)
    let mut letters = crate::channel::without_held_back(store.list(Some(sid), true)?);
    if letters.is_empty() {
        return Ok(quiet);
    }
    letters.sort_by(|a, b| a.created.cmp(&b.created));
    let starting = event == "SessionStart";
    // what was typed: messages Dispatch typed in as this prompt are the session's already
    let prompt = if event == "UserPromptSubmit" { ev.get("prompt").and_then(|v| v.as_str()) } else { None };
    let process = process();
    let record = ev.get("transcript_path").and_then(|v| v.as_str()).map(str::to_string);
    let mut tail: Option<Option<String>> = None;
    let mut items = String::new();
    let mut n = 0;
    // the ones that count as the user's own request: the footer names them
    let mut word_ids: Vec<String> = vec![];
    for l in letters.iter_mut() {
        // Dispatch is typing it in as this session's next prompt: not handed over at the start too
        if starting && being_typed(&store.runs(&l.id)) {
            continue;
        }
        // handed over when a process of this session started: taken if a turn shows it was
        let at_start = if starting { None } else { handed_at_start(&store.runs(&l.id)) };
        let taken = at_start.map(|started| {
            if process.is_some_and(|p| started == Some(p)) {
                return Some("handed at the start of this process");
            }
            let tail = tail.get_or_insert_with(|| record.as_deref().and_then(|p| crate::claude::read_tail(std::path::Path::new(p), 4 * 1024 * 1024).ok()));
            tail.as_deref().is_some_and(|t| t.contains(&crate::model::short_id(&l.id))).then_some("in the session's record")
        });
        // another run of the hook has this one
        let Some(claimed) = claim(&l.path) else { continue };
        l.path = claimed;
        let typed_in = prompt.is_some_and(|p| p.contains(&crate::send::fence(&crate::model::short_id(&l.id)).0));
        let taken = if typed_in { Some(Some("typed into this prompt")) } else { taken };
        if let Some(Some(how)) = taken {
            store.set_status(l, READ_BY_HOOK)?;
            store.append_run(&l.id, "hook", "taken", how)?;
            if let Some(back) = release(&l.path) {
                l.path = back;
            }
            continue;
        }
        n += 1;
        if crate::send::users_word(l) {
            word_ids.push(crate::model::short_id(&l.id));
        }
        items.push_str(&item(n, l));
        if starting {
            // unread until a turn shows the session took it
            store.append_run(&l.id, "hook", "handed", &start_detail(process))?;
        } else {
            store.set_status(l, READ_BY_HOOK)?;
            store.append_run(&l.id, "hook", "handed", event)?;
        }
        if let Some(back) = release(&l.path) {
            l.path = back;
        }
    }
    if n == 0 {
        return Ok(quiet);
    }
    let text = handed(n, &items, &word_ids);
    Ok(HookOutput { text, to_stderr: event == "Stop", exit_code: if event == "Stop" { 2 } else { 0 } })
}

/// One message as it is handed to a session: numbered, its sender and time, its body fenced.
fn item(n: usize, l: &crate::store::Letter) -> String {
    let id = crate::model::short_id(&l.id);
    let (open, close) = crate::send::fence(&id);
    crate::i18n::fill(
        t("hook.item"),
        &[("i", &n.to_string()), ("mark", &crate::send::mark_line(l)), ("from", &crate::send::sender_text(l)), ("created", &crate::store::iso(&l.created)), ("id", &id), ("open", &open), ("body", l.body.trim()), ("close", &close)],
    )
}

/// The messages handed over, under the header and over the footer that says how to take them.
fn handed(n: usize, items: &str, word_ids: &[String]) -> String {
    let mut text = t("hook.header").replace("{n}", &n.to_string());
    text.push_str(items);
    let ids = word_ids.join(", ");
    text.push_str(&crate::i18n::fill(t(if word_ids.is_empty() { "hook.footer" } else { "hook.footer_word" }), &[("ids", &ids), ("cmd", &crate::model::self_cmd())]));
    text
}

/// The wake run Dispatch writes for a copy before it opens the session to type it in.
pub const TYPING: &str = "typing";

/// Whether Dispatch is typing this copy into its session as the next prompt, or just did: its
/// last wake run says so, from the last minute and a half (`user`: the user pressed Wake;
/// `auto`: the app did it by itself). A wake that failed, or died, leaves the copy to the hook
/// again.
fn being_typed(runs: &[crate::store::Run]) -> bool {
    let Some(r) = runs.iter().rev().find(|r| r.action == "wake") else { return false };
    let typing = r.result == TYPING || (r.result == "typed" && matches!(r.detail.as_str(), "user" | "auto"));
    let recent = chrono::DateTime::parse_from_rfc3339(&r.at).map(|at| chrono::Local::now().signed_duration_since(at) < chrono::Duration::seconds(90)).unwrap_or(false);
    typing && recent
}

/// What Dispatch types into a Claude app session it wakes for the user: these copies as the
/// hook hands them over, under a line that says Dispatch typed it. Typed as the session's
/// prompt they are in that turn already, so the hook hands them over neither with it nor at the
/// start of the process the app opens for it. None when none of them still waits.
pub fn typed_text(store: &Store, ids: &[String]) -> Option<String> {
    let mut letters: Vec<crate::store::Letter> = ids.iter().filter_map(|id| store.find(id).ok().flatten()).filter(|l| l.status == crate::store::UNREAD).collect();
    if letters.is_empty() {
        return None;
    }
    letters.sort_by(|a, b| a.created.cmp(&b.created));
    let mut items = String::new();
    let mut word_ids = vec![];
    for (i, l) in letters.iter().enumerate() {
        if crate::send::users_word(l) {
            word_ids.push(crate::model::short_id(&l.id));
        }
        items.push_str(&item(i + 1, l));
    }
    Some(format!("{}\n\n{}", t("wake.typed_line"), handed(letters.len(), &items, &word_ids)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Letter, UNREAD};

    #[test]
    fn a_copy_another_run_holds_is_skipped_and_a_stale_claim_comes_back() {
        let dir = std::env::temp_dir().join(format!("dispatch-hook-{}", uuid::Uuid::new_v4()));
        let s = Store::at(dir.clone());
        let sid = "55555555-6666-4777-8888-999999999999";
        let mk = |body: &str| {
            let mut l = Letter {
                id: uuid::Uuid::new_v4().to_string(),
                dispatch_id: uuid::Uuid::new_v4().to_string(),
                from: "cli".into(),
                from_name: "cli".into(),
                to: sid.into(),
                to_name: "T".into(),
                urgency: "普通".into(),
                wake: true,
                status: UNREAD.into(),
                created: crate::store::now_text(),
                deadline: Some("2999-01-01 00:00".into()),
                to_harness: Some("claude".into()),
                from_host: None,
                from_host_name: None,
                to_host: None,
                to_host_name: None,
                from_harness: Some("human".into()),
                signature: None,
                review: None,
                channel: None,
                body: body.into(),
                path: String::new(),
            };
            s.write_letter(&mut l).unwrap();
            l
        };
        let a = mk("first");
        let b = mk("second");
        // another run has b
        let held = claim(&b.path).unwrap();
        let out = run(&s, &format!(r#"{{"session_id":"{sid}","hook_event_name":"UserPromptSubmit"}}"#)).unwrap();
        assert!(out.text.contains("first") && !out.text.contains("second"), "{}", out.text);
        assert!(out.text.contains("1 message") || out.text.contains("1 条"));
        assert_eq!(s.find(&a.id).unwrap().unwrap().status, READ_BY_HOOK);
        assert!(std::path::Path::new(&a.path).is_file(), "a is back under its name");
        assert!(std::path::Path::new(&held).is_file(), "b is still held");
        // the held copy is invisible to the box until it is released
        assert_eq!(s.list(Some(sid), true).unwrap().len(), 0);
        assert_eq!(recover_stale(&s, std::time::Duration::ZERO), 1);
        assert_eq!(s.list(Some(sid), true).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Dispatch wakes a Claude app session by typing its messages in as the prompt. They are in
    /// that turn already: the hook hands them over neither at the start of the process the app
    /// opens for it nor with the prompt. A message that was not typed in is handed over as ever.
    #[test]
    fn messages_typed_in_as_the_prompt_are_not_handed_over_again() {
        let dir = std::env::temp_dir().join(format!("dispatch-hook-typed-{}", uuid::Uuid::new_v4()));
        let s = Store::at(dir.clone());
        let sid = "77777777-8888-4999-aaaa-bbbbbbbbbbbb";
        let mk = |body: &str| {
            let mut l = Letter {
                id: uuid::Uuid::new_v4().to_string(),
                dispatch_id: uuid::Uuid::new_v4().to_string(),
                from: "cli".into(),
                from_name: "cli".into(),
                to: sid.into(),
                to_name: "T".into(),
                urgency: "普通".into(),
                wake: true,
                status: UNREAD.into(),
                created: crate::store::now_text(),
                deadline: Some("2999-01-01 00:00".into()),
                to_harness: Some("claude".into()),
                from_host: None,
                from_host_name: None,
                to_host: None,
                to_host_name: None,
                from_harness: Some("human".into()),
                signature: None,
                review: None,
                channel: None,
                body: body.into(),
                path: String::new(),
            };
            s.write_letter(&mut l).unwrap();
            l
        };
        let event = |name: &str, prompt: &str| run_for(&s, &json!({ "session_id": sid, "hook_event_name": name, "prompt": prompt }).to_string(), || None).unwrap();
        let status = |l: &Letter| s.find(&l.id).unwrap().unwrap().status;
        let a = mk("first body");
        let b = mk("second body");
        let typed = typed_text(&s, &[a.id.clone()]).unwrap();
        assert!(typed.contains("first body") && !typed.contains("second body"), "{typed}");
        s.append_run(&a.id, "wake", TYPING, "user").unwrap();
        // the app opens a process for the session: only the one not being typed is printed
        let out = event("SessionStart", "");
        assert!(out.text.contains("second body") && !out.text.contains("first body"), "{}", out.text);
        // the typed prompt arrives: the typed one is taken, the other handed with it
        let out = event("UserPromptSubmit", &typed);
        assert!(!out.text.contains("first body"), "{}", out.text);
        assert!(out.text.contains("second body"), "{}", out.text);
        assert_eq!(status(&a), READ_BY_HOOK);
        assert_eq!(status(&b), READ_BY_HOOK);
        assert!(s.runs(&a.id).iter().any(|r| r.action == "hook" && r.result == "taken"));
        assert!(typed_text(&s, &[a.id.clone()]).is_none(), "nothing left to type");
        // a wake that failed leaves the copy to the hook at the next start
        let c = mk("third body");
        s.append_run(&c.id, "wake", TYPING, "user").unwrap();
        s.append_run(&c.id, "wake", "typed", "failed: the screen is locked").unwrap();
        assert!(event("SessionStart", "").text.contains("third body"));
        // what the app put in by itself is in that turn just the same
        let d = mk("fourth body");
        s.append_run(&d.id, "wake", TYPING, "auto").unwrap();
        s.append_run(&d.id, "wake", "typed", "auto").unwrap();
        assert!(!event("SessionStart", "").text.contains("fourth body"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Issue #50: opening a session ran SessionStart and no turn followed, and the messages it
    /// printed were marked read though the model never saw them.
    #[test]
    fn what_session_start_hands_over_stays_unread_until_a_turn_shows_it() {
        let dir = std::env::temp_dir().join(format!("dispatch-hook-start-{}", uuid::Uuid::new_v4()));
        let s = Store::at(dir.clone());
        let sid = "66666666-7777-4888-9999-aaaaaaaaaaaa";
        let mk = |body: &str| {
            let mut l = Letter {
                id: uuid::Uuid::new_v4().to_string(),
                dispatch_id: uuid::Uuid::new_v4().to_string(),
                from: "cli".into(),
                from_name: "cli".into(),
                to: sid.into(),
                to_name: "T".into(),
                urgency: "普通".into(),
                wake: true,
                status: UNREAD.into(),
                created: crate::store::now_text(),
                deadline: Some("2999-01-01 00:00".into()),
                to_harness: Some("claude".into()),
                from_host: None,
                from_host_name: None,
                to_host: None,
                to_host_name: None,
                from_harness: Some("human".into()),
                signature: None,
                review: None,
                channel: None,
                body: body.into(),
                path: String::new(),
            };
            s.write_letter(&mut l).unwrap();
            l
        };
        let record = dir.join("record.jsonl");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&record, "{}\n").unwrap();
        let event_in = |name: &str, process: Option<i32>| run_for(&s, &json!({ "session_id": sid, "hook_event_name": name, "transcript_path": record.to_string_lossy() }).to_string(), || process).unwrap();
        // the process is not known (a start in one, a prompt in another)
        let event = |name: &str| event_in(name, None);
        let status = |l: &Letter| s.find(&l.id).unwrap().unwrap().status;

        let a = mk("first");
        // opened, no turn: printed, still unread, and printed again at the next start
        assert!(event("SessionStart").text.contains("first"));
        assert_eq!(status(&a), UNREAD);
        assert!(event("SessionStart").text.contains("first"));
        assert_eq!(status(&a), UNREAD);
        // a prompt in a process whose record does not show it: handed over with the prompt
        let out = event("UserPromptSubmit");
        assert!(out.text.contains("first"), "{}", out.text);
        assert_eq!(status(&a), READ_BY_HOOK);

        // a start whose output the session's record shows: taken, not printed twice
        let b = mk("second");
        assert!(event("SessionStart").text.contains("second"));
        std::fs::write(&record, format!("{{\"type\":\"attachment\",\"content\":\"id {}\"}}\n", crate::model::short_id(&b.id))).unwrap();
        let out = event("UserPromptSubmit");
        assert!(out.text.is_empty(), "{}", out.text);
        assert_eq!(status(&b), READ_BY_HOOK);
        assert!(s.runs(&b.id).iter().any(|r| r.action == "hook" && r.result == "taken"));

        // the process is known: a prompt in the same one takes what its start printed, one in
        // another process gets it again
        let c = mk("third");
        assert!(event_in("SessionStart", Some(4242)).text.contains("third"));
        assert!(event_in("UserPromptSubmit", Some(4242)).text.is_empty());
        assert_eq!(status(&c), READ_BY_HOOK);
        let d = mk("fourth");
        assert!(event_in("SessionStart", Some(4242)).text.contains("fourth"));
        assert!(event_in("Stop", Some(5151)).text.contains("fourth"));
        assert_eq!(status(&d), READ_BY_HOOK);
        assert_eq!(handed_at_start(&[crate::store::Run { at: String::new(), action: "hook".into(), result: "handed".into(), detail: start_detail(Some(4242)) }]), Some(Some(4242)));
        assert_eq!(handed_at_start(&[crate::store::Run { at: String::new(), action: "hook".into(), result: "handed".into(), detail: start_detail(None) }]), Some(None));
        assert_eq!(handed_at_start(&[crate::store::Run { at: String::new(), action: "hook".into(), result: "handed".into(), detail: "UserPromptSubmit".into() }]), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
