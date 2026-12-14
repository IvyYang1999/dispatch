//! The desktop shell: thin Tauri commands over dispatch-core, a menu bar item and
//! system notifications.
//!
//! Every command is async and does its work on the blocking pool: the core reads
//! files and runs `ps`, and a sync command would do that on the main thread,
//! where it freezes clicks, drags and even the Dock's activate.
//!
//! A watcher thread reads the feed every few seconds. It keeps the menu bar item
//! current (how many dispatches are queued or failed, the most recent few), posts a
//! notification when a reply comes in or a delivery fails, and tells the window to
//! refresh. Closing the window hides it; the app stays in the menu bar until Quit.
//!
//! A second watcher looks every second for messages held for the user's review and brings
//! up the review window: on top of everything, but without taking the keyboard.
//!
//! A third looks every few seconds for messages waiting for their session to be opened (see
//! `dispatch_core::wake`) and opens each such session itself, at once, behind the user's
//! windows: in its own app, else in a Terminal window. A small reminder with Open comes up only
//! for what it could not do.

use dispatch_core::i18n::{self, t};
use dispatch_core::{hook, model, ops, peer, review, settings, store::Store, wake, watch};
use std::collections::HashSet;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, Theme};

mod banner;
mod cli_sync;
mod icons;
mod nudge;

const TRAY_ID: &str = "main";
const RECENT_IN_TRAY: usize = 6;

/// The watcher's latest feed, so the window's polls do not read everything again.
#[derive(Default)]
struct Cache {
    feed: Mutex<Option<(Instant, Value)>>,
}

/// Held copies the user put away by closing the review window: it comes back for a new one,
/// or when the user opens it from the feed.
#[derive(Default)]
struct Reviews {
    dismissed: Mutex<HashSet<String>>,
    /// What the review window last listed: what the user has in front of them when they close
    /// it. A copy held after that was never on screen, so closing the window does not put it away.
    listed: Mutex<Vec<String>>,
    /// What is held for review on the user's other machines, as they last said (issue #58).
    elsewhere: Mutex<Vec<peer::HeldThere>>,
}

/// How a copy held on another machine is listed in the review window: `machine-id/letter-id`.
fn there_id(h: &peer::HeldThere) -> String {
    format!("{}/{}", h.peer_id, h.letter_id)
}

fn held_there(app: &AppHandle) -> Vec<peer::HeldThere> {
    app.state::<Reviews>().elsewhere.lock().map(|e| e.clone()).unwrap_or_default()
}

/// The copy on another machine a review-window id names.
fn there_of(app: &AppHandle, id: &str) -> Option<peer::HeldThere> {
    id.contains('/').then(|| held_there(app).into_iter().find(|h| there_id(h) == id)).flatten()
}

/// What the review window lists: what is held here, then what is held on the user's other
/// machines, so they see it on the machine they are at.
fn all_held(app: &AppHandle, store: &Store) -> Vec<String> {
    let mut list = review::queued(store);
    list.extend(held_there(app).iter().map(there_id));
    list
}

const MAIN_WINDOW: &str = "main";
const REVIEW_WINDOW: &str = "review";

/// Messages waiting for their session to be opened: what the reminder shows now, what the user
/// put off with Later (the reminder comes back only for a new one), and when the app last
/// opened each session itself (it does not open one again and again).
#[derive(Default)]
struct Waits {
    current: Mutex<Vec<String>>,
    opened: Mutex<std::collections::HashMap<String, Instant>>,
    /// Sessions the app tried to open and could not.
    failed: Mutex<HashSet<String>>,
    /// Codex threads the app is running in the background now.
    running: std::sync::Arc<Mutex<std::collections::HashMap<String, BackgroundRun>>>,
    /// Claude app sessions being woken now (`nudge`): pressing Wake again waits for that.
    waking: Mutex<HashSet<String>>,
    /// Since when the app has seen each copy wait for a Claude app session that is not running.
    seen: Mutex<std::collections::HashMap<String, Instant>>,
}

/// How the reminder wakes a Claude app session here: `type` only on macOS.
fn claude_mode() -> &'static str {
    if cfg!(target_os = "macos") {
        wake::claude_mode()
    } else {
        "open"
    }
}

/// A Codex thread the app is running in the background: what the user sees of it, and the
/// switch that makes the run leave the thread.
#[derive(Clone)]
struct BackgroundRun {
    name: String,
    since: String,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// The longest the app runs a Codex thread in the background for one round of messages.
const BACKGROUND_MAX: Duration = Duration::from_secs(60 * 60);

/// The Codex app has started: a thread still run in the background would be locked against
/// the user there. Every run not stopping already is told to stop (it interrupts its turn and
/// lets go of its thread within a second); their threads' names, to say so.
fn give_way(running: &std::collections::HashMap<String, BackgroundRun>) -> Vec<String> {
    let mut names = vec![];
    for b in running.values() {
        if !b.stop.swap(true, std::sync::atomic::Ordering::Relaxed) {
            names.push(b.name.clone());
        }
    }
    names.sort();
    names
}

const WAIT_WINDOW: &str = "waiting";
/// Nobody typed or clicked for this long: a window that comes up now cannot catch a keystroke.
const QUIET_SECS: u64 = 3;
/// A session the app opened itself is not opened again for this long.
const REOPEN_SECS: u64 = 600;

/// With a Claude app session in front, the app waits for the user to have been away from
/// keyboard and mouse this long before it switches the window to another session and back.
const AWAY_SECS: u64 = 60;
/// How long the app keeps a copy for a Claude app session that is not running to itself
/// before the user is reminded of it: the time it takes to put the copy in by itself while
/// nothing is in the way, with room to spare. Counted from when the app saw it wait, not from
/// when it was sent: a session that stops with an old message unread gets the same time.
const ITSELF_SECS: u64 = 30;

/// Why a waiting message needs the user, or None when the app takes care of it: the user took
/// the session back from the app (`handed`), someone has to type in it, since opening a Claude
/// app session starts no turn (`type`: the app is not set or allowed to do that by itself, or
/// it tried and the message still waits, or it has found no moment to for half a minute), the
/// setting says remind only (`ask`), opening failed (`failed`), it was opened and still has
/// not taken the message (`stuck`), or there is no way to open it here (`manual`).
fn needs_you(app: &AppHandle, mode: &str, w: &Value) -> Option<&'static str> {
    let sid = w["session"]["id"].as_str().unwrap_or("");
    if w["handed"] == true {
        return Some("handed");
    }
    if w["needs_turn"] == true {
        // a line is being put in it now, or was a moment ago: the session is given time to take it
        if app.state::<Waits>().waking.lock().map(|x| x.contains(&sid.to_lowercase())).unwrap_or(false) {
            return None;
        }
        let brief = app.state::<Waits>().seen.lock().ok().and_then(|m| w["letter_id"].as_str().and_then(|id| m.get(id).map(|t| t.elapsed() < Duration::from_secs(ITSELF_SECS)))).unwrap_or(true);
        if brief && wake::delivers_itself(w, mode, claude_mode(), nudge::trusted(false)) {
            return None;
        }
        return Some("type");
    }
    if mode != "auto" {
        return Some("ask");
    }
    if app.state::<Waits>().failed.lock().map(|f| f.contains(sid)).unwrap_or(false) {
        return Some("failed");
    }
    if w["stuck"] == true {
        return Some("stuck");
    }
    if w["session"]["url"].is_null() && w["session"]["command"].is_null() {
        return Some("manual");
    }
    None
}

/// The messages waiting for their session that need the user, each with why.
#[tauri::command]
async fn wait_list(app: AppHandle) -> Result<Value, String> {
    let list = blocking(|| Ok(wake::waiting(&Store::open()))).await?;
    let mode = wake::mode();
    let need: Vec<Value> = list
        .into_iter()
        .filter_map(|mut w| {
            let why = needs_you(&app, mode, &w)?;
            w["why"] = json!(why);
            Some(w)
        })
        .collect();
    Ok(json!({ "mode": mode, "claude_mode": claude_mode(), "can_type": nudge::trusted(false), "waiting": need }))
}

/// Open a waiting session from the reminder, in front: the user asked for it. A Claude app
/// session takes its messages only once someone types in it: with Wake (`claude_mode` type)
/// Dispatch types a line in it for the user (`nudge`), and its copies are put away; when
/// nothing else needs the user the reminder goes. Without the Accessibility permission the
/// reminder's button says Open and says beforehand that a line must be typed (issue #56): the
/// session is only opened, nothing asks macOS for the permission here (Allow on the row does),
/// and the reminder stays until the message is taken. When it is only opened, its senders are
/// told the user opened it.
#[tauri::command]
async fn wait_open(app: AppHandle, id: String) -> Result<Value, String> {
    if app.state::<Waits>().waking.lock().map(|w| w.contains(&id.to_lowercase())).unwrap_or(false) {
        return Ok(json!({ "kind": "note", "note": t("wake.under_way") }));
    }
    let sid = id.clone();
    let (waits, name) = blocking(move || {
        let store = Store::open();
        let name = wake::waiting(&store).iter().find(|w| w["session"]["id"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(&sid))).and_then(|w| w["session"]["name"].as_str().map(str::to_string)).unwrap_or_default();
        Ok((wake::waiting_for_a_turn(&store, &sid), name))
    })
    .await?;
    let typing = !waits.is_empty() && claude_mode() == "type";
    let can_type = typing && nudge::trusted(false);
    if can_type {
        // typed in as the prompt: not handed over at the start of the process the link opens too
        let ids = waits.clone();
        blocking(move || {
            let store = Store::open();
            for l in &ids {
                let _ = store.append_run(l, "wake", hook::TYPING, "user");
            }
            Ok(())
        })
        .await?;
    }
    let mut v = open_session(id.clone()).await?;
    // opened by the user now: no longer one the app could not open
    if let Ok(mut f) = app.state::<Waits>().failed.lock() {
        f.retain(|s| !s.eq_ignore_ascii_case(&id));
    }
    let sid = id.clone();
    let typed = blocking(move || {
        let store = Store::open();
        let typed = wake::waiting_for_a_turn(&store, &sid);
        wake::opened(&store, &sid, "user");
        if !typed.is_empty() && (!typing || can_type) {
            wake::put_off(&store, &typed).map_err(err)?;
        }
        if !typed.is_empty() && !can_type {
            let _ = ops::notify_opened(&store, &typed);
        }
        Ok(typed)
    })
    .await?;
    if !typed.is_empty() && can_type {
        // the Claude app's own id for the session the link opened: what its window must show
        let shown = v["url"].as_str().and_then(|u| u.split_once("session=")).map(|(_, s)| s.to_string()).unwrap_or_default();
        start_waking(&app, &id, &name, &shown, typed.clone(), false);
        v["note"] = json!(t("wake.under_way"));
    } else if !typed.is_empty() && typing {
        v["note"] = json!(t("wake.need_access"));
    }
    if !typed.is_empty() && (!typing || can_type) && nothing_else_needs_you(&app) {
        if let Some(w) = app.get_webview_window(WAIT_WINDOW) {
            let _ = w.hide();
        }
    }
    forget_feed(&app);
    let _ = app.emit("wait:changed", ());
    let _ = app.emit("dispatch:changed", ());
    Ok(v)
}

/// One line is put into the Claude app at a time: it has one window.
static DELIVERING: Mutex<()> = Mutex::new(());

/// Wake a Claude app session: put its messages in as the prompt (`nudge`, `hook::typed_text`),
/// then watch for the session to take these copies. The user just opened it from the reminder,
/// or the app does it by itself, behind whatever the user has in front (`by_itself`). When the
/// session has not taken them within 40 seconds: after the user's Wake its senders are told
/// the user opened it, and the user is told to type in it; after the app's own try nothing is
/// said, and the reminder comes up for these copies as it did before the app could do this.
fn start_waking(app: &AppHandle, id: &str, name: &str, shown: &str, typed: Vec<String>, by_itself: bool) {
    let key = id.to_lowercase();
    if let Ok(mut w) = app.state::<Waits>().waking.lock() {
        w.insert(key.clone());
    }
    let (app, id, name, shown) = (app.clone(), id.to_string(), name.to_string(), shown.to_string());
    std::thread::spawn(move || {
        let store = Store::open();
        let result = match hook::typed_text(&store, &typed) {
            Some(text) => {
                let _one = DELIVERING.lock().unwrap_or_else(|e| e.into_inner());
                nudge::deliver(&text, &shown, by_itself)
            }
            None => Ok(()),
        };
        let detail = match &result {
            Ok(()) => if by_itself { "auto" } else { "user" }.to_string(),
            Err(e) => format!("failed: {e}"),
        };
        if let Err(e) = &result {
            eprintln!("dispatch: putting a line into the Claude app session {id}: {e}");
        }
        for l in &typed {
            let _ = store.append_run(l, "wake", "typed", &detail);
        }
        let waits = |store: &Store| store.list(Some(&id), true).map(|ls| ls.iter().any(|l| typed.iter().any(|i| i.eq_ignore_ascii_case(&l.id)))).unwrap_or(true);
        let taken = result.is_ok() && {
            let start = Instant::now();
            loop {
                if !waits(&store) {
                    break true;
                }
                if start.elapsed() > Duration::from_secs(40) {
                    break false;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        };
        if !taken && !by_itself {
            let _ = ops::notify_opened(&store, &typed);
            banner::show(&app, &t("wake.failed_title").replace("{name}", &name), t("wake.failed"), None);
        }
        if taken && by_itself && settings::notify_enabled() {
            banner::show(&app, &t("wake.delivered_title").replace("{name}", &name), t("wake.delivered"), None);
        }
        if let Ok(mut w) = app.state::<Waits>().waking.lock() {
            w.remove(&key);
        }
        forget_feed(&app);
        let _ = app.emit("wait:changed", ());
        let _ = app.emit("dispatch:changed", ());
    });
}

/// How the reminder wakes a Claude app session: `type` (Wake types a line in it) or `open`.
#[tauri::command]
async fn set_wake_claude(mode: String) -> Result<String, String> {
    blocking(move || wake::set_claude_mode(&mode).map(str::to_string).map_err(err)).await
}

/// Ask macOS to let Dispatch type into the Claude app: macOS shows its window, and System
/// Settings opens at Accessibility. Whether it is allowed already.
#[tauri::command]
fn allow_typing() -> bool {
    let ok = nudge::trusted(true);
    #[cfg(target_os = "macos")]
    if !ok {
        let _ = open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility");
    }
    ok
}

/// Whether every copy the reminder would show is put away.
fn nothing_else_needs_you(app: &AppHandle) -> bool {
    let store = Store::open();
    let mode = wake::mode();
    let off = wake::put_off_list(&store);
    wake::waiting(&store).iter().filter(|w| needs_you(app, &mode, w).is_some()).filter_map(|w| w["letter_id"].as_str()).all(|id| off.contains(&id.to_lowercase()))
}

/// The Codex threads the app is running in the background now, and the sessions the user took
/// back from it (those it will not open by itself).
#[tauri::command]
async fn background_list(app: AppHandle) -> Result<Value, String> {
    let running: Vec<Value> = app.state::<Waits>().running.lock().map(|r| r.iter().map(|(id, b)| json!({ "id": id, "name": b.name, "since": b.since, "stopping": b.stop.load(std::sync::atomic::Ordering::Relaxed) })).collect()).unwrap_or_default();
    blocking(move || {
        let handed: Vec<Value> = wake::handed_back_list()
            .into_iter()
            .map(|id| {
                let name = dispatch_core::discover::lookup(&id).map(|s| s.display_name()).unwrap_or_else(|| model::short_id(&id));
                json!({ "id": id, "name": name })
            })
            .collect();
        Ok(json!({ "running": running, "handed": handed }))
    })
    .await
}

/// Give a session back to its own app: the background run (if one has it) stops its turn and
/// lets go of the thread, and from now on the app only reminds about messages for it. Answers
/// once the thread is free, or after a while with `released: false` when it still is not.
#[tauri::command]
async fn hand_back(app: AppHandle, id: String) -> Result<Value, String> {
    let id = id.to_lowercase();
    let runs = app.state::<Waits>().running.clone();
    let was_running = match runs.lock() {
        Ok(r) => match r.get(&id) {
            Some(b) => {
                b.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                true
            }
            None => false,
        },
        Err(_) => false,
    };
    let id2 = id.clone();
    let released = blocking(move || {
        // noted on every copy pending for it: what was opened for before starts over, so a
        // message that was never taken is opened for again once the user lets Dispatch run it
        wake::hand_back(&Store::open(), &id2, true).map_err(err)?;
        // the run notices within a second, interrupts its turn and closes its Codex
        let until = Instant::now() + Duration::from_secs(25);
        while Instant::now() < until && runs.lock().map(|r| r.contains_key(&id2)).unwrap_or(false) {
            std::thread::sleep(Duration::from_millis(200));
        }
        let gone = !runs.lock().map(|r| r.contains_key(&id2)).unwrap_or(false);
        // what Codex's own lock says, where it can be told: free means the user can type or archive
        Ok(gone && dispatch_core::codex::thread_open(&id2) != Some(true))
    })
    .await?;
    forget_feed(&app);
    let _ = app.emit("wait:changed", ());
    let _ = app.emit("dispatch:changed", ());
    Ok(json!({ "id": id, "was_running": was_running, "released": released, "text": if released { t("wake.handed") } else { t("wake.handed_stuck") } }))
}

/// Let the app open a session by itself again.
#[tauri::command]
async fn hand_back_undo(app: AppHandle, id: String) -> Result<(), String> {
    blocking(move || wake::hand_back(&Store::open(), &id, false).map(|_| ()).map_err(err)).await?;
    forget_feed(&app);
    let _ = app.emit("wait:changed", ());
    let _ = app.emit("dispatch:changed", ());
    Ok(())
}

/// Later: put the reminder away for what it shows now.
#[tauri::command]
async fn wait_dismiss(app: AppHandle) -> Result<(), String> {
    put_off(&app);
    if let Some(w) = app.get_webview_window(WAIT_WINDOW) {
        let _ = w.hide();
    }
    Ok(())
}

/// Kept in the settings until each copy no longer waits (`wake::put_off`), so neither a
/// session that runs for a moment nor the app starting again brings the reminder back.
fn put_off(app: &AppHandle) {
    let now = app.state::<Waits>().current.lock().map(|c| c.clone()).unwrap_or_default();
    if let Err(e) = wake::put_off(&Store::open(), &now) {
        eprintln!("dispatch: putting the reminder away: {e:#}");
    }
}

/// What a session on this machine shares with other sessions: none, basic, asks or rounds.
#[tauri::command]
async fn share_set(id: String, level: String) -> Result<String, String> {
    blocking(move || dispatch_core::share::set_level(&id, None, &level).map(str::to_string).map_err(err)).await
}

/// What a session on this machine shares with other sessions when the user chose nothing for
/// it: none, basic, asks or rounds.
#[tauri::command]
async fn set_share_default(level: String) -> Result<String, String> {
    blocking(move || dispatch_core::share::set_default_level(&level).map(str::to_string).map_err(err)).await
}

/// Whether Grok bots here share their recent questions and latest rounds (off by default).
#[tauri::command]
async fn set_share_grok(on: bool) -> Result<bool, String> {
    blocking(move || dispatch_core::share::set_grok_rounds(on).map_err(err)).await
}

/// `auto`, `ask` or `off`: what happens when a message waits for its session to be opened.
#[tauri::command]
async fn set_wake(mode: String) -> Result<String, String> {
    blocking(move || wake::set_mode(&mode).map(str::to_string).map_err(err)).await
}

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn sessions(running_only: bool) -> Result<Value, String> {
    blocking(move || {
        let mut v = ops::sessions(running_only);
        // for the mark on Teams: two machines' teams changed apart, waiting for the user
        v["team_conflicts"] = json!(dispatch_core::teams::conflicts().len());
        // for the count on Teams: what sessions proposed, waiting for the user
        v["team_proposals"] = json!(dispatch_core::proposals::cards(&dispatch_core::proposals::pending()));
        // for the sidebar: each team, to open its page, and when something last went on in it
        let last = dispatch_core::channel::latest(&Store::open()).unwrap_or_default();
        v["teams"] = json!(dispatch_core::teams::load().teams.iter().map(|t| json!({ "id": t.id, "name": t.name, "n": dispatch_core::teams::distinct(&t.members).len(), "avatar": t.avatar, "last": last.get(&t.id), "members": dispatch_core::teams::distinct(&t.members).iter().map(|m| m.key.clone()).collect::<Vec<_>>() })).collect::<Vec<_>>());
        Ok(v)
    })
    .await
}

#[tauri::command]
async fn find(query: String) -> Result<Value, String> {
    blocking(move || Ok(ops::find(&query))).await
}

/// The feed: the watcher's copy when it is fresh, else read now.
/// The conversations, one per pair who wrote to each other (see `ops::threads`).
#[tauri::command]
async fn threads(limit: Option<usize>) -> Result<Value, String> {
    let limit = limit.unwrap_or(200);
    blocking(move || ops::threads(&Store::open(), limit).map_err(err)).await
}

#[tauri::command]
async fn feed(app: AppHandle, limit: Option<usize>) -> Result<Value, String> {
    let limit = limit.unwrap_or(200);
    if let Some((at, v)) = app.state::<Cache>().feed.lock().ok().and_then(|c| c.clone()) {
        if at.elapsed() < Duration::from_secs(6) {
            if let Some(list) = v["dispatches"].as_array() {
                if list.len() <= limit {
                    return Ok(v);
                }
                return Ok(json!({ "count": limit, "dispatches": list[..limit] }));
            }
        }
    }
    blocking(move || ops::feed(&Store::open(), limit).map_err(err)).await
}

#[tauri::command]
async fn dispatch_status(id: String) -> Result<Value, String> {
    blocking(move || ops::status(&Store::open(), &id).map_err(err)).await
}

#[tauri::command]
async fn send(app: AppHandle, to: Vec<String>, text: String, urgency: Option<String>, allow_resume: Option<bool>, deadline: Option<String>) -> Result<Value, String> {
    let urgency = urgency.unwrap_or_else(|| "normal".into());
    let r = blocking(move || ops::send_many_opts(&Store::open(), &to, &text, &urgency, Some(("app".into(), t("me").into())), allow_resume.unwrap_or(false), deadline.as_deref()).map_err(err)).await;
    forget_feed(&app);
    r
}

/// The language the app and every later `dispatch` process use: `en` or `zh`.
#[tauri::command]
async fn get_lang() -> Result<String, String> {
    blocking(|| Ok(i18n::lang().code().to_string())).await
}

#[tauri::command]
async fn set_lang(app: AppHandle, lang: String) -> Result<String, String> {
    let r = blocking(move || {
        let l = i18n::parse(&lang).ok_or_else(|| format!("unknown language {lang}"))?;
        i18n::save(l).map_err(|e| e.to_string())?;
        Ok(l.code().to_string())
    })
    .await;
    // Stage texts in the cached feed are in the old language; the tray follows on its next tick.
    forget_feed(&app);
    r
}

/// `system`, `light` or `dark`, from the settings file.
fn theme_setting() -> String {
    settings::get("theme").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| "system".into())
}

/// Put the saved appearance on the window; the page's dark styles follow `prefers-color-scheme`.
fn theme_now() -> Option<Theme> {
    match theme_setting().as_str() {
        "dark" => Some(Theme::Dark),
        "light" => Some(Theme::Light),
        _ => None,
    }
}

fn apply_theme(app: &AppHandle) {
    for label in ["main", REVIEW_WINDOW] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.set_theme(theme_now());
        }
    }
}

#[tauri::command]
async fn set_theme(app: AppHandle, theme: String) -> Result<String, String> {
    if !matches!(theme.as_str(), "system" | "light" | "dark") {
        return Err(format!("unknown theme {theme}"));
    }
    settings::set("theme", Value::String(theme.clone())).map_err(|e| e.to_string())?;
    apply_theme(&app);
    Ok(theme)
}

/// Claude Code's `crossSessionInbound`: `accept` lets sessions that bypass permission checks
/// take Dispatch's messages at once; off removes the key (Claude Code's own rule applies).
#[tauri::command]
async fn set_inbound(on: bool) -> Result<Value, String> {
    blocking(move || {
        dispatch_core::claude::set_inbound(if on { Some("accept") } else { None }).map_err(err)?;
        Ok(json!({ "inbound": dispatch_core::claude::inbound_setting() }))
    })
    .await
}

/// System notifications on or off (replies and failed deliveries).
#[tauri::command]
async fn set_notify(on: bool) -> Result<bool, String> {
    blocking(move || {
        settings::set("notify", Value::Bool(on)).map_err(|e| e.to_string())?;
        Ok(on)
    })
    .await
}

// ---- other machines ----

/// Me, the paired machines (with who answers right now) and the machines seen but not paired.
#[tauri::command]
async fn peers_overview() -> Result<Value, String> {
    blocking(|| peer::overview().map_err(err)).await
}

/// Browse the network for two seconds, then the overview.
#[tauri::command]
async fn peer_scan() -> Result<Value, String> {
    blocking(|| {
        peer::mdns::scan(Duration::from_secs(2));
        peer::overview().map_err(err)
    })
    .await
}

#[tauri::command]
async fn peer_set_name(name: String) -> Result<Value, String> {
    blocking(move || peer::set_name(&name).map(|m| json!({ "id": m.id, "name": m.name })).map_err(err)).await
}

/// A pairing code for two minutes; the other machine enters it.
#[tauri::command]
async fn peer_code() -> Result<Value, String> {
    blocking(|| peer::new_code().map(|(code, secs)| json!({ "code": code, "seconds_left": secs })).map_err(err)).await
}

/// Pair with the machine at `target` (a name seen on the network, or host:port) using its code,
/// or with a pairing link (then the code is not needed).
#[tauri::command]
async fn peer_pair(target: String, code: Option<String>) -> Result<Value, String> {
    blocking(move || {
        let p = if peer::is_link(&target) { peer::pair_link(&target) } else { peer::pair(&target, code.as_deref().unwrap_or("")) };
        let p = p.map_err(|e| e.to_string())?;
        let fingerprint = peer::fingerprint(&p.public_key).map_err(err)?;
        Ok(json!({ "id": p.id, "name": p.name, "verified": p.verified, "fingerprint": fingerprint }))
    })
    .await
}

/// A pairing link for a machine on another network: ten minutes, one use.
#[tauri::command]
async fn peer_link() -> Result<Value, String> {
    blocking(|| peer::new_link().map(|(link, secs)| json!({ "link": link, "seconds_left": secs })).map_err(err)).await
}

/// A person compared the fingerprints: confirm the machine and release its held letters.
#[tauri::command]
async fn peer_verify(name: String) -> Result<Value, String> {
    blocking(move || peer::verify_peer(&name).map(|(p, n)| json!({ "name": p.name, "released": n })).map_err(err)).await
}

#[tauri::command]
async fn peer_rule(name: String, rule: String) -> Result<Value, String> {
    blocking(move || peer::set_rule(&name, &rule).map(|p| json!({ "name": p.name, "rule": p.rule })).map_err(err)).await
}

/// The internet path on or off; it takes effect when the app restarts.
#[tauri::command]
async fn set_peer_internet(on: bool) -> Result<bool, String> {
    blocking(move || settings::set("peer_internet", Value::Bool(on)).map(|_| on).map_err(|e| e.to_string())).await
}

/// The user's own relay (an iroh-relay URL), or none for the default; takes effect on restart.
#[tauri::command]
async fn set_peer_relay(url: Option<String>) -> Result<Value, String> {
    blocking(move || {
        let v = url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
        if let Some(u) = &v {
            if !(u.starts_with("https://") || u.starts_with("http://")) {
                return Err("the relay address must start with https://".into());
            }
        }
        settings::set("peer_relay", v.clone().map(Value::String).unwrap_or(Value::Null)).map_err(|e| e.to_string())?;
        Ok(json!({ "relay": v }))
    })
    .await
}

#[tauri::command]
async fn peer_remove(name: String) -> Result<bool, String> {
    blocking(move || peer::forget(&name).map(|p| p.is_some()).map_err(err)).await
}

#[tauri::command]
async fn peer_set_address(name: String, address: Option<String>) -> Result<Value, String> {
    blocking(move || peer::set_address(&name, address).map(|p| json!({ "id": p.id, "name": p.name, "address": p.address })).map_err(err)).await
}

/// macOS: the Privacy & Security → Local Network pane, where the user allows Dispatch to reach
/// other machines; elsewhere nothing to open.
#[tauri::command]
async fn open_local_network_settings() -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork")?;
        return Ok(true);
    }
    #[allow(unreachable_code)]
    Ok(false)
}

/// Listen for other machines: the port from settings (`peer_port`), else the default.
fn start_listener() {
    std::thread::Builder::new()
        .name("dispatch-peer-start".into())
        .spawn(|| {
            let port = settings::get("peer_port").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
            match peer::serve(port) {
                Ok(h) => eprintln!("dispatch: listening for other machines on port {}{}", h.port, if h.mdns { "" } else { " (mDNS off)" }),
                Err(e) => eprintln!("dispatch: not listening for other machines: {e:#}"),
            }
        })
        .expect("spawn the listener");
}

/// Name a session in the address book (`session`: id or `machine/id`), with a line on its role.
#[tauri::command]
async fn contact_set(name: String, session: String, about: Option<String>, avatar: Option<dispatch_core::contacts::Look>) -> Result<Value, String> {
    blocking(move || {
        let v = ops::register(&name, Some(&session), "app", about.as_deref()).map_err(err)?;
        if let Some(look) = avatar {
            dispatch_core::contacts::set_avatar(v["name"].as_str().unwrap_or(&name), look).map_err(err)?;
        }
        Ok(v)
    })
    .await
}

/// The person's own name and picture, as the feed shows them.
#[tauri::command]
async fn me_set(name: Option<String>, avatar: dispatch_core::contacts::Look) -> Result<Value, String> {
    blocking(move || dispatch_core::contacts::set_me(name, avatar).map(|m| json!(m)).map_err(err)).await
}

/// One session's page: identity, the dispatches it took part in, its last turns.
#[tauri::command]
async fn session_page(id: String) -> Result<Value, String> {
    blocking(move || ops::session_page(&Store::open(), &id).map_err(err)).await
}

/// Every session with records here (any age) or on a paired machine that matches.
#[tauri::command]
async fn search_sessions(query: String) -> Result<Value, String> {
    blocking(move || Ok(ops::search(&query))).await
}

/// The installed clients' icons as data URLs, by harness key (claude, codex, grok, antigravity).
#[tauri::command]
async fn harness_icons() -> Result<Value, String> {
    blocking(|| Ok(icons::harness_icons(Store::open().root()))).await
}

#[tauri::command]
async fn contact_remove(name: String) -> Result<Value, String> {
    blocking(move || ops::unregister(&name).map_err(err)).await
}

/// Try a queued or failed copy again now.
/// The copies held for review, oldest first.
#[tauri::command]
async fn review_list(app: AppHandle) -> Result<Vec<String>, String> {
    let a = app.clone();
    let list = blocking(move || Ok(all_held(&a, &Store::open()))).await?;
    if let Ok(mut l) = app.state::<Reviews>().listed.lock() {
        *l = list.clone();
    }
    Ok(list)
}

/// Whether the review window is on screen now.
fn review_visible(app: &AppHandle) -> bool {
    app.get_webview_window(REVIEW_WINDOW).map(|w| w.is_visible().unwrap_or(false)).unwrap_or(false)
}

/// What the review window shows for one held copy. It counts as shown only while the window is
/// on screen: the page also reads it while hidden, and the sender must not hear that the user
/// has it in front of them when they do not (issue #57).
#[tauri::command]
async fn review_info(app: AppHandle, id: String) -> Result<Value, String> {
    let visible = review_visible(&app);
    if let Some(h) = there_of(&app, &id) {
        // held on another machine: that machine says what it is, and hears it is on screen
        return blocking(move || {
            let mut v = peer::review_there(&h.peer_id, &h.letter_id, if visible { "shown" } else { "info" }, None).map_err(|e| e.to_string())?;
            v["letter_id"] = json!(id);
            v["machine"] = json!(h.peer_name);
            Ok(v)
        })
        .await;
    }
    if id.contains('/') {
        return Err(t("review.gone_there").to_string());
    }
    blocking(move || {
        let store = Store::open();
        if visible {
            review::mark_shown(&store, &id).map_err(err)?;
        }
        review::info(&store, &id).map_err(err)
    })
    .await
}

/// The user's answer: send, trust (send, and let this sender write to this recipient from now
/// on) or decline.
#[tauri::command]
async fn review_decide(app: AppHandle, id: String, decision: String, seen: review::Seen) -> Result<Value, String> {
    if let Some(h) = there_of(&app, &id) {
        // carried out on the machine that holds it
        let r = blocking(move || peer::review_there(&h.peer_id, &h.letter_id, &decision, Some(&seen)).map_err(|e| e.to_string())).await;
        // answered, or gone there meanwhile: off the list until that machine says otherwise
        if let Ok(mut e) = app.state::<Reviews>().elsewhere.lock() {
            e.retain(|x| there_id(x) != id);
        }
        let _ = app.emit("review:changed", ());
        return r;
    }
    if id.contains('/') {
        return Err(t("review.gone_there").to_string());
    }
    let r = blocking(move || review::decide(&Store::open(), &id, &decision, &seen).map_err(err)).await;
    forget_feed(&app);
    let _ = app.emit("dispatch:changed", ());
    r
}

/// The window has nothing more to show (its list ran out, or the card after Send is done):
/// it goes away. The app does this, not the user, so nothing is put away and no sender hears
/// that the user closed it. A copy held in the meantime is shown instead (issue #57).
#[tauri::command]
async fn review_close(app: AppHandle) -> Result<(), String> {
    let a = app.clone();
    let held = blocking(move || Ok(all_held(&a, &Store::open()))).await?;
    let waiting = app.state::<Reviews>().dismissed.lock().map(|d| held.iter().any(|id| !d.contains(id))).unwrap_or(false);
    if waiting {
        let _ = app.emit("review:changed", ());
        return Ok(());
    }
    if let Some(w) = app.get_webview_window(REVIEW_WINDOW) {
        let _ = w.hide();
    }
    Ok(())
}

/// What the review window held when it was put away: still held, not brought back on its own,
/// its senders told the window was closed, and the feed offers Review to bring it back.
fn put_away(app: &AppHandle, held: Vec<String>) {
    // nothing held: say nothing, or the empty window, which closes itself on every change,
    // would hear this change and close again, for ever
    if held.is_empty() {
        return;
    }
    let store = Store::open();
    let there: Vec<peer::HeldThere> = held.iter().filter_map(|id| there_of(app, id)).collect();
    for id in held.iter().filter(|id| !id.contains('/')) {
        let _ = review::mark_closed(&store, id);
    }
    // its machine tells its sender, over the network: not on the window's thread
    if !there.is_empty() {
        std::thread::spawn(move || {
            for h in there {
                let _ = peer::review_there(&h.peer_id, &h.letter_id, "closed", None);
            }
        });
    }
    if let Ok(mut d) = app.state::<Reviews>().dismissed.lock() {
        d.extend(held);
    }
    let _ = app.emit("review:changed", ());
    let _ = app.emit("dispatch:changed", ());
}

/// Open the review window now, in front and with the keyboard (the user asked for it).
#[tauri::command]
async fn review_open(app: AppHandle) -> Result<(), String> {
    if let Ok(mut d) = app.state::<Reviews>().dismissed.lock() {
        d.clear();
    }
    show_review(&app, true);
    let _ = app.emit("review:changed", ());
    Ok(())
}

/// The review setting (`off`, `new`, `all`) and how many sender-recipient pairs go straight through.
#[tauri::command]
async fn review_settings() -> Result<Value, String> {
    blocking(|| Ok(json!({ "mode": review::mode(), "trusted": review::trusted_count(&Store::open()) }))).await
}

#[tauri::command]
async fn set_review(mode: String) -> Result<Value, String> {
    blocking(move || {
        let m = review::set_mode(&mode).map_err(err)?;
        Ok(json!({ "mode": m, "trusted": review::trusted_count(&Store::open()) }))
    })
    .await
}

/// What a message the user let through is worth to the session that gets it on this machine:
/// `reviewed`, `trusted` or `never` (`review::word_mode`).
#[tauri::command]
async fn set_users_word(mode: String) -> Result<Value, String> {
    blocking(move || Ok(json!({ "mode": review::set_word_mode(&mode).map_err(err)? }))).await
}

/// Set how many messages two agents exchange before a reply stops waking (`reply_limit`), or how
/// many times an hour one sender wakes one session (`wake_limit`); 0 is no limit.
#[tauri::command]
async fn set_limit(key: String, n: u64) -> Result<Value, String> {
    blocking(move || Ok(json!({ "key": key, "n": dispatch_core::limits::set(&key, n).map_err(err)? }))).await
}

/// Forget every trusted pair: each sender asks again the next time.
#[tauri::command]
async fn review_forget() -> Result<Value, String> {
    blocking(|| {
        let n = review::forget_all(&Store::open()).map_err(err)?;
        Ok(json!({ "mode": review::mode(), "trusted": 0, "forgot": n }))
    })
    .await
}

#[tauri::command]
async fn retry(app: AppHandle, id: String) -> Result<Value, String> {
    let r = blocking(move || ops::retry(&Store::open(), &id).map_err(err)).await;
    forget_feed(&app);
    r
}

/// Withdraw a queued or failed copy.
#[tauri::command]
async fn cancel(app: AppHandle, id: String) -> Result<Value, String> {
    let r = blocking(move || ops::cancel(&Store::open(), &id, "app").map_err(err)).await;
    forget_feed(&app);
    r
}

#[tauri::command]
async fn reply(app: AppHandle, id: String, text: String) -> Result<Value, String> {
    let r = blocking(move || ops::reply(&Store::open(), &id, &text).map_err(err)).await;
    forget_feed(&app);
    r
}

fn forget_feed(app: &AppHandle) {
    if let Ok(mut c) = app.state::<Cache>().feed.lock() {
        *c = None;
    }
}

fn open_url(url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("open").arg(url).status();
    #[cfg(target_os = "linux")]
    let status = std::process::Command::new("xdg-open").arg(url).status();
    #[cfg(target_os = "windows")]
    let status = std::process::Command::new("cmd").args(["/C", "start", "", url]).status();
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(t("app.open_failed_status").replace("{url}", url).replace("{s}", &s.to_string())),
        Err(e) => Err(t("app.open_failed").replace("{url}", url).replace("{e}", &e.to_string())),
    }
}

fn open_app(name: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("open").args(["-a", name]).status();
    #[cfg(not(target_os = "macos"))]
    let status: std::io::Result<std::process::ExitStatus> = Err(std::io::Error::other("no app launcher"));
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(t("app.open_failed_status").replace("{url}", name).replace("{s}", &s.to_string())),
        Err(e) => Err(t("app.open_failed").replace("{url}", name).replace("{e}", &e.to_string())),
    }
}

/// A closed terminal session: open Terminal in its folder and resume it there (macOS). `front`:
/// the user asked for it, so Terminal comes forward; otherwise it opens behind their windows.
#[cfg(target_os = "macos")]
fn open_in_terminal(command: &str, cwd: Option<&str>, front: bool) -> Result<(), String> {
    let sh_quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let shell = match cwd {
        Some(d) if !d.is_empty() => format!("cd {} && {}", sh_quote(d), command),
        _ => command.to_string(),
    };
    let as_quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!("tell application \"Terminal\"\n{}do script \"{}\"\nend tell", if front { "activate\n" } else { "" }, as_quote(&shell));
    let status = std::process::Command::new("osascript").args(["-e", &script]).status().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(t("app.open_failed_status").replace("{url}", "Terminal").replace("{s}", &status.to_string()))
    }
}

/// Linux: the first terminal emulator on PATH runs the command in a login shell and stays open.
#[cfg(target_os = "linux")]
fn open_in_terminal(command: &str, cwd: Option<&str>, _front: bool) -> Result<(), String> {
    let sh_quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let shell = match cwd {
        Some(d) if !d.is_empty() => format!("cd {} && {}; exec bash", sh_quote(d), command),
        _ => format!("{command}; exec bash"),
    };
    let on_path = |name: &str| std::env::var_os("PATH").map(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file())).unwrap_or(false);
    let (term, args): (&str, Vec<&str>) = if on_path("gnome-terminal") {
        ("gnome-terminal", vec!["--", "bash", "-lc", &shell])
    } else if on_path("konsole") {
        ("konsole", vec!["-e", "bash", "-lc", &shell])
    } else if on_path("x-terminal-emulator") {
        ("x-terminal-emulator", vec!["-e", "bash", "-lc", &shell])
    } else if on_path("xterm") {
        ("xterm", vec!["-e", "bash", "-lc", &shell])
    } else {
        return Err("no terminal emulator found".into());
    };
    std::process::Command::new(term).args(args).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn open_in_terminal(_command: &str, _cwd: Option<&str>, _front: bool) -> Result<(), String> {
    Err("no terminal launcher on this system".into())
}

/// Open the session: a claude:// or codex:// link goes to the system; a Grok bot brings its app
/// forward; a closed terminal session is resumed in a new Terminal window; a running terminal
/// session comes back as a note (Dispatch cannot tell which window it is in).
#[tauri::command]
async fn open_session(id: String) -> Result<Value, String> {
    blocking(move || {
        let mut v = ops::open_session(&id).map_err(err)?;
        if v["kind"] == "url" {
            open_url(v["url"].as_str().unwrap_or(""))?;
        } else if v["kind"] == "app" {
            open_app(v["app"].as_str().unwrap_or(""))?;
        } else if v["kind"] == "command" {
            if v["running"] == true {
                v["kind"] = json!("note");
                v["note"] = json!(t("open.terminal_running"));
            } else if open_in_terminal(v["command"].as_str().unwrap_or(""), v["cwd"].as_str(), true).is_ok() {
                v["kind"] = json!("note");
                v["note"] = json!(t("open.terminal_opened"));
            }
        }
        Ok(v)
    })
    .await
}

/// Where `dispatch install` puts the command line.
fn installed_cli() -> PathBuf {
    model::home_dir().join(".dispatch").join("bin").join(if cfg!(windows) { "dispatch.exe" } else { "dispatch" })
}

/// Only the sidecar; never use the installed copy as the source of an update.
fn bundled_cli() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let ext = if cfg!(windows) { ".exe" } else { "" };
            for name in ["dispatch", "dispatch-aarch64-apple-darwin", "dispatch-x86_64-apple-darwin", "dispatch-x86_64-unknown-linux-gnu", "dispatch-aarch64-unknown-linux-gnu", "dispatch-x86_64-pc-windows-msvc", "dispatch-aarch64-pc-windows-msvc"] {
                let p = dir.join(format!("{name}{ext}"));
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn cli_path() -> Option<PathBuf> {
    bundled_cli().or_else(|| {
        let installed = installed_cli();
        installed.is_file().then_some(installed)
    })
}

#[tauri::command]
async fn setup_status(app: AppHandle) -> Result<Value, String> {
    blocking(move || {
        let sync_error = app.state::<cli_sync::State>().ensure(bundled_cli().as_deref(), &installed_cli());
        let home = model::home_dir();
        let bin = installed_cli();
        let plugins = home.join(".claude").join("plugins");
        let plugin_installed = std::fs::read_to_string(plugins.join("installed_plugins.json")).map(|t| t.contains("dispatch@")).unwrap_or(false)
            || std::fs::read_dir(&plugins).map(|rd| rd.flatten().any(|e| e.file_name().to_string_lossy().contains("dispatch"))).unwrap_or(false);
        let codex = dispatch_core::codex::state();
        let grok = dispatch_core::grok::state();
        let codex_home = home.join(".codex");
        // `dispatch install` registers the MCP server here; the Codex plugin lands under plugins/
        let codex_mcp = std::fs::read_to_string(codex_home.join("config.toml")).map(|t| t.contains("[mcp_servers.dispatch]")).unwrap_or(false);
        let codex_plugin = std::fs::read_to_string(codex_home.join("config.toml")).map(|t| t.contains("[plugins.\"dispatch@")).unwrap_or(false) || names_dispatch(&codex_home.join("plugins"), 3);
        let mut status = json!({
            "hook_installed": hook::installed(),
            "binary": bin.is_file().then(|| bin.to_string_lossy().to_string()),
            "cli_sync_error": sync_error.map(|e| t("app.cli_sync_failed").replace("{e}", &e)),
            "bundled_cli": cli_path().map(|p| p.to_string_lossy().to_string()),
            "codex": dispatch_core::codex::executable().map(|p| p.to_string_lossy().to_string()),
            "codex_daemon": codex.daemon,
            "codex_loaded": codex.loaded.len(),
            "codex_mcp": codex_mcp,
            "codex_plugin": codex_plugin,
            "grok_app": grok.app,
            "grok_signed_in": grok.signed_in,
            "grok_changed": grok.changed,
            "grok_bots": grok.bots.iter().filter(|b| !b.is_group).count(),
            "grok_error": grok.error,
            "grok_sections": dispatch_core::grok::sections_mode(),
            "grok_section_count": dispatch_core::grok::sections().iter().filter(|s| !s.name.is_empty()).count(),
            "antigravity_app": dispatch_core::antigravity::installed(),
            "antigravity_open": dispatch_core::antigravity::hub().is_some(),
            "antigravity_conversations": dispatch_core::antigravity::conversations().len(),
            "antigravity_skill": dispatch_core::antigravity::skill_state(),
            "store_root": Store::open().root().to_string_lossy(),
            "claude_plugin": plugin_installed,
            "claude_cli": dispatch_core::claude::executable().map(|p| p.to_string_lossy().to_string()),
            "setup_done": settings::get("setup_done").filter(|v| v.is_array()).unwrap_or_else(|| json!([])),
            "notify": settings::notify_enabled(),
            "theme": theme_setting(),
            "inbound": dispatch_core::claude::inbound_setting(),
            "review": review::mode(),
            "users_word": review::word_mode(),
            "wake": wake::mode(),
            "wake_claude": claude_mode(),
            "wake_claude_here": cfg!(target_os = "macos"),
            "can_type": nudge::trusted(false),
            "share_default": dispatch_core::share::default_level(),
            "share_grok": dispatch_core::share::grok_rounds(),
            "review_trusted": review::trusted_count(&Store::open()),
            "reply_limit": dispatch_core::limits::replies(),
            "wake_limit": dispatch_core::limits::wakes(),
            "onboarded": settings::get("onboarded").and_then(|v| v.as_bool()).unwrap_or(false),
            "version": env!("CARGO_PKG_VERSION"),
        });
        // past what one json! can take: the presets go in afterwards
        status["busy"] = json!(dispatch_core::send::busy_mode());
        status["preset"] = json!(dispatch_core::preset::current());
        Ok(status)
    })
    .await
}

/// Whether a folder within `depth` levels of `dir` is named for Dispatch (an installed plugin).
fn names_dispatch(dir: &std::path::Path, depth: u32) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    rd.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).any(|e| e.file_name().to_string_lossy().to_lowercase().contains("dispatch") || (depth > 1 && names_dispatch(&e.path(), depth - 1)))
}

/// One click: put the bundled CLI at ~/.dispatch/bin, install the Claude Code hook from there,
/// register the MCP server with Codex. Runs the CLI's own `install`, so the two never drift.
#[tauri::command]
async fn install_cli(app: AppHandle) -> Result<String, String> {
    blocking(move || {
        app.state::<cli_sync::State>().ensure(bundled_cli().as_deref(), &installed_cli());
        let cli = cli_path().ok_or_else(|| t("app.no_bundled_cli").to_string())?;
        let out = std::process::Command::new(&cli).arg("install").output().map_err(|e| e.to_string())?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        if out.status.success() {
            app.state::<cli_sync::State>().installed();
            Ok(text)
        } else {
            Err(text)
        }
    })
    .await
}

/// Run a program to its end or to a deadline; whether it succeeded, and what it printed.
fn run_to_end(program: &std::path::Path, args: &[&str], secs: u64) -> (bool, String) {
    use std::io::Read;
    let mut command = std::process::Command::new(program);
    command.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let Ok(mut child) = command.spawn() else { return (false, format!("{}: could not start", program.display())) };
    let drain = |stream: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut s) = stream {
                let mut bytes = vec![];
                let _ = s.read_to_end(&mut bytes);
                text = String::from_utf8_lossy(&bytes).into_owned();
            }
            text
        })
    };
    let out = drain(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let errs = drain(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let text = [out.join().unwrap_or_default(), errs.join().unwrap_or_default()].iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
    (ok, text)
}

/// Where the plugin comes from: this repository is its own marketplace, named `dispatch`.
const PLUGIN_SOURCE: &str = "IvyYang1999/dispatch";

/// Install the Dispatch plugin into Claude Code or Codex with that program's own plugin
/// commands: add this repository as a marketplace, then install `dispatch` from it. Adding a
/// marketplace that is already there fails harmlessly, so only the install decides the result.
#[tauri::command]
async fn install_plugin(harness: String) -> Result<String, String> {
    blocking(move || {
        let (program, install) = match harness.as_str() {
            "claude" => (dispatch_core::claude::executable().ok_or("claude")?, "install"),
            "codex" => (dispatch_core::codex::executable().ok_or("codex")?, "add"),
            other => return Err(format!("no plugin for {other}")),
        };
        let (_, added) = run_to_end(&program, &["plugin", "marketplace", "add", PLUGIN_SOURCE], 150);
        let (ok, installed) = run_to_end(&program, &["plugin", install, "dispatch@dispatch"], 150);
        if ok {
            Ok(installed)
        } else {
            Err([added, installed].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join("\n"))
        }
    })
    .await
}

/// The session a project command names: `host` is the other machine's id, empty for this one.
fn session_named(host: &str, id: &str) -> Result<model::Session, String> {
    dispatch_core::discover::sessions().into_iter().find(|s| s.id.eq_ignore_ascii_case(id) && s.host.as_ref().map(|h| h.id.as_str()).unwrap_or("") == host).ok_or_else(|| format!("no such session: {id}"))
}

/// File one session under a project (`target`: a project's id, a folder's, or `new` with a
/// name). Answers with where it is now, and its folder when other sessions share it, so the app
/// can offer to file the whole folder there.
#[tauri::command]
async fn project_move(app: AppHandle, host: String, id: String, target: String, name: Option<String>) -> Result<Value, String> {
    let r = blocking(move || {
        let s = session_named(&host, &id)?;
        let group = dispatch_core::projects::change(|b| b.move_session(&s, &target, name.as_deref())).map_err(err)?;
        let folder = dispatch_core::projects::folder_of(&s);
        let book = dispatch_core::projects::load();
        // the rest of its folder stayed behind: how many, for the offer
        let behind = dispatch_core::discover::sessions().iter().filter(|o| dispatch_core::projects::folder_of(o) == folder && folder.is_some() && book.group_of(o).id != group).count();
        Ok(json!({ "group": group, "folder": folder, "behind": behind }))
    })
    .await;
    share_projects(&app);
    r
}

/// File a whole folder (`<machine>|<path>`) under a project: its sessions now and later.
#[tauri::command]
async fn project_folder(app: AppHandle, folder: String, target: String) -> Result<String, String> {
    let r = blocking(move || dispatch_core::projects::change(|b| b.move_folder(&folder, &target)).map_err(err)).await;
    share_projects(&app);
    r
}

/// Take a folder back out of the project it was filed under.
#[tauri::command]
async fn project_release(app: AppHandle, folder: String) -> Result<(), String> {
    let r = blocking(move || {
        dispatch_core::projects::change(|b| {
            b.release_folder(&folder);
            Ok(())
        })
        .map_err(err)
    })
    .await;
    share_projects(&app);
    r
}

/// Put everything in one project into another.
#[tauri::command]
async fn project_merge(app: AppHandle, from: String, into: String) -> Result<String, String> {
    let r = blocking(move || dispatch_core::projects::change(|b| b.merge(&from, &into)).map_err(err)).await;
    share_projects(&app);
    r
}

#[tauri::command]
async fn project_rename(app: AppHandle, id: String, name: String) -> Result<String, String> {
    let r = blocking(move || dispatch_core::projects::change(|b| b.rename(&id, &name)).map_err(err)).await;
    share_projects(&app);
    r
}

/// Undo a project: its folders stand on their own again.
#[tauri::command]
async fn project_dissolve(app: AppHandle, id: String) -> Result<(), String> {
    let r = blocking(move || {
        dispatch_core::projects::change(|b| {
            b.dissolve(&id);
            Ok(())
        })
        .map_err(err)
    })
    .await;
    share_projects(&app);
    r
}

/// The projects in the order the user dragged them into.
#[tauri::command]
async fn project_order(app: AppHandle, ids: Vec<String>) -> Result<(), String> {
    let r = blocking(move || {
        dispatch_core::projects::change(|b| {
            b.order = ids;
            Ok(())
        })
        .map_err(err)
    })
    .await;
    share_projects(&app);
    r
}

/// The teams the user made, each member with its session, and the teams worth proposing.
#[tauri::command]
async fn teams_view() -> Result<Value, String> {
    blocking(|| Ok(ops::teams())).await
}

/// Make a team of these sessions. From then on they write to each other without the review
/// window: the window that makes it says so. Returns the new team's id.
#[tauri::command]
async fn team_create(app: AppHandle, name: String, members: Vec<dispatch_core::teams::Member>) -> Result<String, String> {
    let r = blocking(move || dispatch_core::teams::change(|b| b.create(&name, members)).map_err(err)).await;
    share_teams(&app);
    r
}

#[tauri::command]
async fn team_rename(app: AppHandle, id: String, name: String) -> Result<(), String> {
    let r = blocking(move || dispatch_core::teams::change(|b| b.rename(&id, &name)).map_err(err)).await;
    share_teams(&app);
    r
}

/// What a team is for (one line) and what every member should know. Members are given both
/// with their teams.
#[tauri::command]
async fn team_describe(app: AppHandle, id: String, about: String, brief: String) -> Result<(), String> {
    let r = blocking(move || dispatch_core::teams::change(|b| b.describe(&id, &about, &brief)).map_err(err)).await;
    share_teams(&app);
    r
}

/// What a team lets its members do with each other: write without the review window, read
/// each other's latest rounds, and who a channel post is pushed to. Only the user sets it,
/// here; it goes to the paired machines with the teams.
#[tauri::command]
async fn team_rules(app: AppHandle, id: String, rules: dispatch_core::teams::Rules) -> Result<(), String> {
    let r = blocking(move || dispatch_core::teams::change(|b| b.set_rules(&id, rules)).map_err(err)).await;
    share_teams(&app);
    r
}

/// The user's rules between kinds of sessions, by machine and by harness (`rules`), with the
/// paired machines a rule can name.
#[tauri::command]
async fn rules_get() -> Result<Value, String> {
    blocking(|| {
        let peers = dispatch_core::peer::peers().unwrap_or_default();
        Ok(json!({ "rules": dispatch_core::rules::list(), "peers": peers.iter().map(|p| json!({ "id": p.id, "name": p.name })).collect::<Vec<_>>() }))
    })
    .await
}

/// Replace the rules (the Rules tab). Only the user sets them, here; they are this machine's.
#[tauri::command]
async fn rules_set(rules: Vec<dispatch_core::rules::Rule>) -> Result<Vec<dispatch_core::rules::Rule>, String> {
    blocking(move || dispatch_core::rules::set_all(rules).map_err(err)).await
}

/// The team's picture: an emoji on a color, or a small image; empty takes it away. It goes to
/// the paired machines with the teams.
#[tauri::command]
async fn team_picture(app: AppHandle, id: String, picture: dispatch_core::teams::Picture) -> Result<(), String> {
    let r = blocking(move || dispatch_core::teams::change(|b| b.picture(&id, picture)).map_err(err)).await;
    share_teams(&app);
    r
}

/// Open the system's emoji panel (macOS: Edit → Emoji & Symbols). What is picked there goes
/// into the field that has the focus: the team picture's emoji.
#[tauri::command]
fn emoji_palette(app: AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app.run_on_main_thread(|| {
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        // SAFETY: on the main thread, as AppKit wants, while the app (and so NSApp) runs
        unsafe {
            let ns_app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![ns_app, orderFrontCharacterPalette: std::ptr::null_mut::<AnyObject>()];
        }
    });
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

/// What went on in a team that this machine holds: its channel posts and what its members
/// wrote one another, oldest first.
#[tauri::command]
async fn team_activity(team: String, limit: Option<usize>) -> Result<Value, String> {
    blocking(move || dispatch_core::channel::activity(&Store::open(), &team, limit.unwrap_or(60)).map_err(err)).await
}

/// Undo a team: its sessions stay, and are asked about again when they write to each other.
#[tauri::command]
async fn team_delete(app: AppHandle, id: String) -> Result<(), String> {
    let r = blocking(move || dispatch_core::teams::change(|b| b.delete(&id)).map_err(err)).await;
    share_teams(&app);
    r
}

#[tauri::command]
async fn team_add(app: AppHandle, id: String, member: dispatch_core::teams::Member) -> Result<(), String> {
    let r = blocking(move || dispatch_core::teams::change(|b| b.add(&id, member)).map_err(err)).await;
    share_teams(&app);
    r
}

#[tauri::command]
async fn team_remove(app: AppHandle, id: String, key: String) -> Result<(), String> {
    let r = blocking(move || dispatch_core::teams::change(|b| b.remove(&id, &key)).map_err(err)).await;
    share_teams(&app);
    r
}

/// Keep one of the two team books this machine and `peer` changed apart: this machine's
/// (`keep` = "here") or the other one's ("there"). The other machine takes it when they meet.
#[tauri::command]
async fn team_resolve(app: AppHandle, peer: String, keep: String) -> Result<(), String> {
    let r = blocking(move || dispatch_core::teams::resolve(&peer, keep == "there").map_err(err)).await;
    share_teams(&app);
    r
}

/// The user accepted what a session proposed (`proposals`): make the team, or the change, as
/// the sheet showed it. Returns the team's id.
#[tauri::command]
async fn proposal_accept(app: AppHandle, id: String) -> Result<String, String> {
    let r = blocking(move || dispatch_core::proposals::accept(&id).map_err(err)).await;
    share_teams(&app);
    r
}

/// The user declined what a session proposed: nothing changes.
#[tauri::command]
async fn proposal_decline(app: AppHandle, id: String) -> Result<(), String> {
    let r = blocking(move || dispatch_core::proposals::decline(&id).map_err(err)).await;
    let _ = app.emit("dispatch:changed", ());
    r
}

/// Post to a team's channel as the user: every member gets it, the ones named (`mentions`:
/// member keys or names) are woken, the others read it the next time they speak.
#[tauri::command]
async fn team_post(app: AppHandle, team: String, text: String, mentions: Vec<String>) -> Result<Value, String> {
    let r = blocking(move || dispatch_core::channel::post(&Store::open(), Some(&team), &text, &mentions, &dispatch_core::channel::Poster { id: "app".into(), name: t("me").into() }).map_err(err)).await;
    let _ = app.emit("dispatch:changed", ());
    r
}

/// The latest posts in a team's channel that this machine holds.
#[tauri::command]
async fn team_channel(team: String, limit: Option<usize>) -> Result<Value, String> {
    blocking(move || dispatch_core::channel::posts(&Store::open(), Some(&team), limit.unwrap_or(20), None).map_err(err)).await
}

/// Turn a proposed team down for good.
#[tauri::command]
async fn team_dismiss(app: AppHandle, key: String) -> Result<(), String> {
    let r = blocking(move || {
        dispatch_core::teams::change(|b| {
            b.dismiss(&key);
            Ok(())
        })
        .map_err(err)
    })
    .await;
    share_teams(&app);
    r
}

/// The user changed a team: tell the window, and the paired machines (in the background).
fn share_teams(app: &AppHandle) {
    let _ = app.emit("dispatch:changed", ());
    let app = app.clone();
    std::thread::spawn(move || {
        if peer::sync_teams().unwrap_or(false) {
            let _ = app.emit("dispatch:changed", ());
        }
    });
}

/// The user changed how sessions are filed: tell the window, and the paired machines (in the
/// background: a machine that is off must not hold the click up).
fn share_projects(app: &AppHandle) {
    let _ = app.emit("dispatch:changed", ());
    let app = app.clone();
    std::thread::spawn(move || {
        if peer::sync_projects().unwrap_or(false) {
            let _ = app.emit("dispatch:changed", ());
        }
    });
}

/// Turn a merge suggestion down for good.
#[tauri::command]
async fn project_dismiss(app: AppHandle, key: String) -> Result<(), String> {
    let r = blocking(move || {
        dispatch_core::projects::change(|b| {
            if !b.dismissed.contains(&key) {
                b.dismissed.push(key);
            }
            Ok(())
        })
        .map_err(err)
    })
    .await;
    share_projects(&app);
    r
}

/// The first-run guide was seen (finished or skipped): it does not come up by itself again. The
/// first time, someone who chose no set there starts on the smooth one (`preset::for_new_user`).
#[tauri::command]
async fn set_onboarded(done: bool) -> Result<bool, String> {
    let was = settings::get("onboarded").and_then(|v| v.as_bool()).unwrap_or(false);
    if done {
        dispatch_core::preset::for_new_user(was).map_err(|e| e.to_string())?;
    }
    settings::set("onboarded", json!(done)).map_err(|e| e.to_string())?;
    Ok(done)
}

/// Apply a set of switches: `smooth` or `careful` (`preset`). `grok`: Grok bots' rounds go along,
/// as in Welcome; Settings leaves them as they are.
#[tauri::command]
async fn set_preset(name: String, grok: bool) -> Result<String, String> {
    blocking(move || dispatch_core::preset::apply(&name, grok).map(str::to_string).map_err(err)).await
}

/// `queue` or `steer`: what a message does to a Codex thread in the middle of a turn here.
#[tauri::command]
async fn set_busy(mode: String) -> Result<String, String> {
    blocking(move || dispatch_core::send::set_busy_mode(&mode).map(str::to_string).map_err(err)).await
}

/// How Grok Bot's own sidebar sections file its bots here: start, follow or off.
#[tauri::command]
async fn set_grok_sections(app: AppHandle, mode: String) -> Result<String, String> {
    let r = blocking(move || dispatch_core::grok::set_sections_mode(&mode).map(str::to_string).map_err(err)).await;
    let _ = app.emit("dispatch:changed", ());
    r
}

/// Tick or untick a setup step Dispatch cannot check for itself (a switch inside another app).
#[tauri::command]
async fn setup_mark(key: String, done: bool) -> Result<Value, String> {
    blocking(move || {
        let mut keys: Vec<String> = settings::get("setup_done").and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        keys.retain(|k| k != &key);
        if done {
            keys.push(key);
        }
        settings::set("setup_done", json!(keys)).map_err(|e| e.to_string())?;
        Ok(json!(keys))
    })
    .await
}

/// Write the Dispatch skill where every Antigravity conversation finds it.
#[tauri::command]
async fn install_antigravity_skill() -> Result<String, String> {
    blocking(|| dispatch_core::antigravity::install_skill().map(|p| p.to_string_lossy().to_string()).map_err(err)).await
}

/// Install the Claude Code hook alone, pointing at the installed command line.
#[tauri::command]
async fn install_hook() -> Result<String, String> {
    blocking(|| {
        let bin = installed_cli();
        if !bin.is_file() {
            return Err(t("app.cli_missing").into());
        }
        hook::install(&bin.to_string_lossy()).map_err(err)?;
        Ok(t("cli.hook_done").replace("{bin}", &bin.display().to_string()))
    })
    .await
}

fn updater(app: &tauri::AppHandle) -> Result<tauri_plugin_updater::Updater, String> {
    use tauri_plugin_updater::UpdaterExt;
    let mut b = app.updater_builder();
    // DISPATCH_UPDATE_URL points a build at a local latest.json while testing the flow.
    if let Ok(u) = std::env::var("DISPATCH_UPDATE_URL") {
        let url = u.parse().map_err(|e| format!("DISPATCH_UPDATE_URL：{e}"))?;
        b = b.endpoints(vec![url]).map_err(|e| e.to_string())?;
    }
    b.build().map_err(|e| e.to_string())
}

#[tauri::command]
async fn update_check(app: tauri::AppHandle) -> Result<Value, String> {
    let current = app.package_info().version.to_string();
    match updater(&app)?.check().await {
        Ok(Some(u)) => Ok(json!({ "available": true, "current": current, "version": u.version, "notes": u.body, "date": u.date.map(|d| d.to_string()) })),
        Ok(None) => Ok(json!({ "available": false, "current": current })),
        Err(e) => Err(t("app.update_check_failed").replace("{e}", &e.to_string())),
    }
}

/// Install now and restart: what was downloaded already, else whatever is newest.
#[tauri::command]
async fn update_install(app: tauri::AppHandle) -> Result<(), String> {
    let ready = app.state::<Updates>().0.lock().ok().and_then(|s| s.ready.clone());
    let installed = app.state::<Updates>().0.lock().ok().and_then(|s| s.installed.clone());
    if let Some((u, bytes)) = ready {
        u.install(bytes.as_slice()).map_err(|e| t("app.update_failed").replace("{e}", &e.to_string()))?;
    } else if installed.is_none() {
        let Some(u) = updater(&app)?.check().await.map_err(|e| e.to_string())? else {
            return Err(t("app.no_update").into());
        };
        u.download_and_install(|_, _| {}, || {}).await.map_err(|e| t("app.update_failed").replace("{e}", &e.to_string()))?;
    }
    app.restart();
}

// ---- updates in the background ----

/// How updates come in (settings key `updates`): `manual` (only when the user checks),
/// `notify` (check now and then, and say when one is out), `download` (the default: download
/// it, install when the user restarts or quits), `install` (download, install, and restart
/// when nobody is looking).
fn update_mode() -> &'static str {
    match settings::get("updates").as_ref().and_then(|v| v.as_str()) {
        Some("manual") => "manual",
        Some("notify") => "notify",
        Some("install") => "install",
        _ => "download",
    }
}

#[derive(Default)]
struct UpdateState {
    /// When it last looked (ms since 1970), and what went wrong then, if anything.
    checked_at: Option<i64>,
    error: Option<String>,
    /// The newer version that is out, with its notes.
    available: Option<(String, Option<String>)>,
    /// Downloaded and verified, waiting to be installed.
    ready: Option<(tauri_plugin_updater::Update, std::sync::Arc<Vec<u8>>)>,
    /// Installed on disk; this process is still the old one until it restarts.
    installed: Option<String>,
    /// The version the user was last told about, so each is said once.
    told: Option<String>,
}

#[derive(Default)]
struct Updates(Mutex<UpdateState>);

/// One round: look for a newer version and, as the mode says, tell, download or install it.
async fn update_round(app: &AppHandle) {
    let mode = update_mode();
    if mode == "manual" {
        return;
    }
    let found = match updater(app) {
        Ok(u) => u.check().await.map_err(|e| e.to_string()),
        Err(e) => Err(e),
    };
    let now = model::now_ms();
    let u = match found {
        Ok(Some(u)) => u,
        Ok(None) => {
            if let Ok(mut s) = app.state::<Updates>().0.lock() {
                (s.checked_at, s.error, s.available) = (Some(now), None, None);
            }
            return;
        }
        Err(e) => {
            if let Ok(mut s) = app.state::<Updates>().0.lock() {
                (s.checked_at, s.error) = (Some(now), Some(e));
            }
            return;
        }
    };
    let version = u.version.clone();
    let (have, done) = app.state::<Updates>().0.lock().map(|mut s| {
        (s.checked_at, s.error, s.available) = (Some(now), None, Some((version.clone(), u.body.clone())));
        (s.ready.as_ref().map(|(r, _)| r.version == version).unwrap_or(false), s.installed.as_deref() == Some(version.as_str()))
    }).unwrap_or((false, false));
    if done {
        return;
    }
    let mut said = None;
    if mode == "notify" {
        said = Some(t("update.out").replace("{v}", &version));
    } else if !have {
        match u.download(|_, _| {}, || {}).await {
            Ok(bytes) => {
                if mode == "install" {
                    match u.install(&bytes) {
                        Ok(()) => {
                            if let Ok(mut s) = app.state::<Updates>().0.lock() {
                                (s.installed, s.ready) = (Some(version.clone()), None);
                            }
                            said = Some(t("update.installed").replace("{v}", &version));
                        }
                        Err(e) => {
                            if let Ok(mut s) = app.state::<Updates>().0.lock() {
                                s.error = Some(e.to_string());
                            }
                        }
                    }
                } else {
                    if let Ok(mut s) = app.state::<Updates>().0.lock() {
                        s.ready = Some((u.clone(), std::sync::Arc::new(bytes)));
                    }
                    said = Some(t("update.ready").replace("{v}", &version));
                }
            }
            Err(e) => {
                if let Ok(mut s) = app.state::<Updates>().0.lock() {
                    s.error = Some(e.to_string());
                }
            }
        }
    }
    // each version is said once, and only when notifications are on
    if let Some(body) = said {
        let first = app.state::<Updates>().0.lock().map(|mut s| {
            let first = s.told.as_deref() != Some(body.as_str());
            s.told = Some(body.clone());
            first
        }).unwrap_or(false);
        if first && settings::notify_enabled() {
            banner::show(app, "Dispatch", &body, None);
        }
        let _ = app.emit("update:changed", ());
    }
}

/// Whether any of the app's windows is in front of the user.
fn anything_shown(app: &AppHandle) -> bool {
    [MAIN_WINDOW, REVIEW_WINDOW, WAIT_WINDOW].iter().any(|l| app.get_webview_window(l).map(|w| w.is_visible().unwrap_or(false)).unwrap_or(false))
}

/// A minute after launch and then every six hours, look for an update. An update installed in
/// the background takes effect with a restart, done when no window of the app is open.
/// The first start of each version: tell macOS to read this app again. An update replaces the
/// app in place, and macOS kept showing the old version's icon in the Dock (0.1.17's arrows
/// under 0.1.18) until the app was registered again by hand. Once per version.
fn refresh_icon_once() {
    #[cfg(target_os = "macos")]
    {
        let version = env!("CARGO_PKG_VERSION");
        if settings::get("icon_registered").and_then(|v| v.as_str().map(str::to_string)).as_deref() == Some(version) {
            return;
        }
        // …/Dispatch.app/Contents/MacOS/dispatch-desktop → …/Dispatch.app
        let Some(bundle) = std::env::current_exe().ok().and_then(|p| p.ancestors().nth(3).map(|b| b.to_path_buf())).filter(|b| b.extension().map(|e| e == "app").unwrap_or(false)) else { return };
        let _ = std::process::Command::new("/usr/bin/touch").arg(&bundle).status();
        let lsregister = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
        let ok = std::process::Command::new(lsregister).arg("-f").arg(&bundle).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
        if ok {
            let _ = settings::set("icon_registered", json!(version));
        }
    }
}

fn start_update_watcher(app: AppHandle) {
    std::thread::Builder::new()
        .name("dispatch-updates".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(60));
            let mut last: Option<Instant> = None;
            loop {
                if last.map(|t| t.elapsed() >= Duration::from_secs(6 * 3600)).unwrap_or(true) {
                    tauri::async_runtime::block_on(update_round(&app));
                    last = Some(Instant::now());
                }
                let installed = app.state::<Updates>().0.lock().ok().and_then(|s| s.installed.clone());
                if installed.is_some() && update_mode() == "install" && !anything_shown(&app) && review::queued(&Store::open()).is_empty() {
                    app.restart();
                }
                std::thread::sleep(Duration::from_secs(600));
            }
        })
        .expect("spawn the update watcher");
}

/// Where updates stand, for Settings.
#[tauri::command]
async fn update_status(app: AppHandle) -> Result<Value, String> {
    let s = app.state::<Updates>();
    let s = s.0.lock().map_err(|e| e.to_string())?;
    Ok(json!({
        "mode": update_mode(),
        "current": app.package_info().version.to_string(),
        "checked_at": s.checked_at,
        "error": s.error,
        "available": s.available.as_ref().map(|(v, notes)| json!({ "version": v, "notes": notes })),
        "ready": s.ready.as_ref().map(|(u, _)| u.version.clone()),
        "installed": s.installed,
    }))
}

#[tauri::command]
async fn set_update_mode(app: AppHandle, mode: String) -> Result<String, String> {
    let mode = match mode.as_str() {
        "manual" | "notify" | "download" | "install" => mode,
        other => return Err(format!("unknown mode: {other}")),
    };
    settings::set("updates", json!(mode)).map_err(|e| e.to_string())?;
    // a more eager choice acts now rather than in six hours
    let handle = app.clone();
    tauri::async_runtime::spawn(async move { update_round(&handle).await });
    Ok(mode)
}

// ---- the window, the menu bar item, the watcher ----

/// Bring the main window back, whether it was hidden, minimized or just behind.
fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Bring up the review window: above every other window and on every desktop, and, unless
/// the user asked for it, without taking the keyboard from what they are typing in.
fn show_review(app: &AppHandle, focus: bool) {
    // back after the user put it away: its senders hear it is on screen again
    let store = Store::open();
    for id in review::queued(&store) {
        let _ = review::mark_reopened(&store, &id);
    }
    if let Some(w) = app.get_webview_window(REVIEW_WINDOW) {
        let _ = w.show();
        let _ = w.unminimize();
        if focus {
            let _ = w.set_focus();
        }
        // the page read it while hidden, so it was not counted as shown then: it is now
        if let Some(head) = review::queued(&store).first() {
            let _ = review::mark_shown(&store, head);
        }
        return;
    }
    let builder = tauri::WebviewWindowBuilder::new(app, REVIEW_WINDOW, tauri::WebviewUrl::App("index.html#review".into()))
        .title(t("review.window_title"))
        .inner_size(480.0, 600.0)
        // small enough for the card that stays after Send; the window sizes itself to what it shows
        .min_inner_size(400.0, 160.0)
        .center()
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .focused(focus)
        .theme(theme_now());
    #[cfg(target_os = "macos")]
    let builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
    let _ = builder.build();
}

/// The reminder for messages waiting for their session: small, above every window and on every
/// desktop, never taking the keyboard.
fn show_waiting(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(WAIT_WINDOW) {
        let _ = w.show();
        let _ = w.unminimize();
        return;
    }
    let builder = tauri::WebviewWindowBuilder::new(app, WAIT_WINDOW, tauri::WebviewUrl::App("index.html#waiting".into()))
        .title(t("wait.window_title"))
        .inner_size(420.0, 220.0)
        .min_inner_size(360.0, 160.0)
        .center()
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .focused(false)
        .theme(theme_now());
    #[cfg(target_os = "macos")]
    let builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
    let _ = builder.build();
}

/// Seconds since anyone touched this Mac's keyboard, mouse or trackpad.
#[cfg(target_os = "macos")]
fn idle_secs() -> Option<u64> {
    let out = std::process::Command::new("ioreg").args(["-c", "IOHIDSystem", "-d", "4"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().find(|l| l.contains("\"HIDIdleTime\""))?;
    let ns: u64 = line.rsplit('=').next()?.trim().parse().ok()?;
    Some(ns / 1_000_000_000)
}

/// Elsewhere the app cannot tell, so it never opens a session on its own.
#[cfg(not(target_os = "macos"))]
fn idle_secs() -> Option<u64> {
    None
}

/// Open a link without bringing its app to the front.
fn open_url_behind(url: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").args(["-g", url]).status().map(|s| s.success()).unwrap_or(false)
    }
    #[cfg(not(target_os = "macos"))]
    {
        open_url(url).is_ok()
    }
}

/// Every five seconds: the messages waiting for their session to be opened. Open each such
/// session at once (the setting allowing), in its own app or else a Terminal window, once per
/// message, note it on the messages and say so in a notification; bring up the reminder only for
/// what needs the user.
/// Say once, for each version of the Grok Bot app that does it, that an update of that app
/// changed its interface and Dispatch cannot reach the bots until it is updated too.
fn grok_changed_notice(app: &AppHandle) {
    let Some(version) = dispatch_core::grok::changed_version() else { return };
    if settings::get("grok_changed_notified").and_then(|v| v.as_str().map(str::to_string)).as_deref() == Some(version.as_str()) {
        return;
    }
    let _ = settings::set("grok_changed_notified", json!(version));
    if settings::notify_enabled() {
        banner::show(app, t("grok.changed_title"), &t("grok.changed").replace("{v}", &version), None);
    }
}

/// Say once for each team a session proposes that it waits for the user under Teams, and tell
/// the window, so the card and the mark on Teams come up.
fn proposal_notice(app: &AppHandle) {
    let waiting = dispatch_core::proposals::pending();
    let told: Vec<String> = settings::get("proposals_notified").and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    let fresh: Vec<&dispatch_core::proposals::Proposal> = waiting.iter().filter(|p| !told.contains(&p.id)).collect();
    let ids: Vec<String> = waiting.iter().map(|p| p.id.clone()).collect();
    if fresh.is_empty() && told.iter().all(|id| ids.contains(id)) {
        return;
    }
    let _ = settings::set("proposals_notified", json!(ids));
    let _ = app.emit("dispatch:changed", ());
    if !settings::notify_enabled() {
        return;
    }
    let book = dispatch_core::teams::load();
    // several teams proposed at once say so once
    let mut said: Vec<&str> = vec![];
    for p in fresh {
        let card = dispatch_core::proposals::card(p);
        if said.contains(&card) {
            continue;
        }
        said.push(card);
        let n = waiting.iter().filter(|x| dispatch_core::proposals::card(x) == card).count();
        let title = match p.team.as_deref().and_then(|id| book.team(id)) {
            _ if n > 1 => t("propose.notify_batch").replace("{n}", &n.to_string()),
            Some(team) => t("propose.notify_change").replace("{team}", &team.name),
            None => t("propose.notify_new").replace("{team}", &p.name),
        };
        banner::show(app, &title.replace("{name}", &p.from.name), t("propose.notify_body"), None);
    }
}

fn start_wake_watcher(app: AppHandle) {
    std::thread::Builder::new()
        .name("dispatch-wake".into())
        .spawn(move || {
            let mut last: Vec<String> = vec![];
            // why the app last could not put a line into the Claude app by itself: logged once
            let mut last_wait: Option<String> = None;
            loop {
                std::thread::sleep(Duration::from_secs(5));
                grok_changed_notice(&app);
                proposal_notice(&app);
                let mode = wake::mode();
                let store = Store::open();
                let list = if mode == "off" { vec![] } else { wake::waiting(&store) };
                let ids: Vec<String> = list.iter().filter_map(|w| w["letter_id"].as_str().map(str::to_string)).collect();
                if ids != last {
                    let _ = app.emit("wait:changed", ());
                }
                if let Ok(mut c) = app.state::<Waits>().current.lock() {
                    *c = ids.clone();
                }
                // the Codex app was started while a thread runs in the background: the run gives
                // way at once, so the user finds no thread locked there. What it did is in the
                // thread; anything still waiting for it is opened in the app, like any other
                let busy = app.state::<Waits>().running.lock().map(|r| !r.is_empty()).unwrap_or(false);
                if busy && dispatch_core::codex::desktop_running() {
                    let names = app.state::<Waits>().running.lock().map(|r| give_way(&r)).unwrap_or_default();
                    if !names.is_empty() {
                        if settings::notify_enabled() {
                            for name in &names {
                                banner::show(&app, &t("wake.gave_way_title").replace("{name}", name), t("wake.gave_way"), None);
                            }
                        }
                        let _ = app.emit("wait:changed", ());
                    }
                }
                // a Codex thread nobody has open: with the Codex app running it is opened there,
                // further down, where the user sees it and can type in it. Only when the Codex app
                // is not running is it run in the background, no window: nobody is locked out then,
                // and whether someone is typing does not matter
                if mode == "auto" && list.iter().any(|w| w["session"]["harness"] == "Codex") && !dispatch_core::codex::desktop_running() {
                    for w in &list {
                        let s = &w["session"];
                        let (Some(sid), Some("Codex")) = (s["id"].as_str(), s["harness"].as_str()) else { continue };
                        // one the user took back is theirs: its messages wait, and they are reminded
                        if w["handed"] == true || w["woken"] == true || dispatch_core::codex::thread_open(sid) != Some(false) {
                            continue;
                        }
                        let running = app.state::<Waits>().running.clone();
                        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                        let fresh = running
                            .lock()
                            .map(|mut r| {
                                if r.contains_key(sid) {
                                    return false;
                                }
                                r.insert(sid.to_string(), BackgroundRun { name: s["name"].as_str().unwrap_or("").to_string(), since: dispatch_core::store::now_text(), stop: stop.clone() });
                                true
                            })
                            .unwrap_or(false);
                        if !fresh {
                            continue;
                        }
                        wake::opened(&store, sid, "auto, background");
                        if settings::notify_enabled() {
                            let name = s["name"].as_str().unwrap_or("");
                            banner::show(&app, &t("wake.background_title").replace("{name}", name), t("wake.background"), None);
                        }
                        let (app2, sid) = (app.clone(), sid.to_string());
                        let _ = std::thread::Builder::new().name("dispatch-codex-run".into()).spawn(move || {
                            let result = dispatch_core::codex::run_unopened_until(&sid, BACKGROUND_MAX, &stop);
                            if let Err(e) = &result {
                                eprintln!("dispatch: running Codex thread {sid} in the background: {e:#}");
                            }
                            if let Ok(mut r) = running.lock() {
                                r.remove(&sid);
                            }
                            forget_feed(&app2);
                            let _ = app2.emit("dispatch:changed", ());
                        });
                        forget_feed(&app);
                        let _ = app.emit("wait:changed", ());
                        let _ = app.emit("dispatch:changed", ());
                    }
                }
                // what runs in the background is taken care of: not opened, nobody reminded
                let running_now: HashSet<String> = app.state::<Waits>().running.lock().map(|r| r.keys().cloned().collect()).unwrap_or_default();
                let list: Vec<Value> = list.into_iter().filter(|w| !running_now.contains(w["session"]["id"].as_str().unwrap_or(""))).collect();
                // only while nobody is typing, so a window that comes up cannot take a keystroke
                if mode == "auto" && idle_secs().map(|s| s >= QUIET_SECS).unwrap_or(true) {
                    let mut seen = HashSet::new();
                    for w in &list {
                        let Some(sid) = w["session"]["id"].as_str() else { continue };
                        // once per message: a session opened for it that still did not take it is left to the user;
                        // never one the user took back; and never a Claude app session that is not running,
                        // which opening only shows: it takes the message once someone types in it
                        if w["handed"] == true || w["woken"] == true || w["needs_turn"] == true || !seen.insert(sid.to_string()) {
                            continue;
                        }
                        let tried = app.state::<Waits>().failed.lock().map(|f| f.contains(sid)).unwrap_or(false);
                        let recent = app.state::<Waits>().opened.lock().ok().and_then(|m| m.get(sid).map(|t| t.elapsed() < Duration::from_secs(REOPEN_SECS))).unwrap_or(false);
                        if tried || recent {
                            continue;
                        }
                        let s = &w["session"];
                        let how = if s["url"].as_str().map(open_url_behind).unwrap_or(false) {
                            Some("app")
                        } else if s["command"].as_str().map(|c| open_in_terminal(c, s["cwd"].as_str(), false).is_ok()).unwrap_or(false) {
                            Some("terminal")
                        } else {
                            None
                        };
                        match how {
                            Some(how) => {
                                wake::opened(&store, sid, &format!("auto, {how}"));
                                if let Ok(mut m) = app.state::<Waits>().opened.lock() {
                                    m.insert(sid.to_string(), Instant::now());
                                }
                                if settings::notify_enabled() {
                                    let name = s["name"].as_str().unwrap_or("");
                                    let body = if how == "app" { t("wake.opened_app").replace("{app}", s["harness"].as_str().unwrap_or("")) } else { t("wake.opened_terminal").to_string() };
                                    banner::show(&app, &t("wake.opened_title").replace("{name}", name), &body, None);
                                }
                            }
                            None => {
                                if let Ok(mut f) = app.state::<Waits>().failed.lock() {
                                    f.insert(sid.to_string());
                                }
                            }
                        }
                        forget_feed(&app);
                        let _ = app.emit("wait:changed", ());
                        let _ = app.emit("dispatch:changed", ());
                    }
                }
                // a Claude app session that is not running takes a message only with a turn: the
                // app puts the message into its message box and sends it, behind whatever the
                // user has in front, and puts the Claude app's window back on the session it
                // showed (`nudge`). One session at a time, and each copy once
                if let Ok(mut seen) = app.state::<Waits>().seen.lock() {
                    seen.retain(|id, _| ids.contains(id));
                    for w in list.iter().filter(|w| w["needs_turn"] == true) {
                        if let Some(id) = w["letter_id"].as_str() {
                            seen.entry(id.to_string()).or_insert_with(Instant::now);
                        }
                    }
                }
                let can_type = mode == "auto" && claude_mode() == "type" && nudge::trusted(false);
                let free = app.state::<Waits>().waking.lock().map(|w| w.is_empty()).unwrap_or(false);
                if can_type && free {
                    for w in &list {
                        if !wake::delivers_itself(w, mode, "type", true) {
                            continue;
                        }
                        let s = &w["session"];
                        let (Some(sid), Some(shown)) = (s["id"].as_str(), s["url"].as_str().and_then(|u| u.split_once("session=")).map(|(_, id)| id.to_string())) else { continue };
                        // with the Claude app in front its window is the user's: it is not
                        // switched under their eyes, only once they have been away for a while
                        if nudge::claude_in_front() && idle_secs().map(|s| s < AWAY_SECS).unwrap_or(true) {
                            break;
                        }
                        // not now (the screen is locked, a dialog is up, words not sent are in a
                        // message box): it waits, and the user is reminded after half a minute
                        if let Err(e) = nudge::ready_behind(&shown) {
                            if last_wait.as_deref() != Some(e.as_str()) {
                                eprintln!("dispatch: not putting a line into the Claude app by itself now: {e}");
                                last_wait = Some(e);
                            }
                            break;
                        }
                        last_wait = None;
                        let typed = wake::waiting_for_a_turn(&store, sid);
                        if typed.is_empty() {
                            continue;
                        }
                        // typed in as the prompt: not handed over at the start of the process too
                        for l in &typed {
                            let _ = store.append_run(l, "wake", hook::TYPING, "auto");
                        }
                        start_waking(&app, sid, s["name"].as_str().unwrap_or(""), &shown, typed, true);
                        let _ = app.emit("wait:changed", ());
                        break;
                    }
                }
                // the reminder: only what the app could not take care of
                let need: Vec<String> = list.iter().filter(|w| needs_you(&app, mode, w).is_some()).filter_map(|w| w["letter_id"].as_str().map(str::to_string)).collect();
                let window = app.get_webview_window(WAIT_WINDOW);
                // a minimized window is not visible: minimizing the reminder is Later, so it
                // stays in the Dock until something new needs the user
                let minimized = window.as_ref().map(|w| w.is_minimized().unwrap_or(false)).unwrap_or(false);
                if minimized && !need.is_empty() {
                    put_off(&app);
                }
                // what the user put away stays away until it no longer waits at all
                let fresh = !need.is_empty() && {
                    let off = wake::put_off_list(&store);
                    need.iter().any(|id| !off.contains(&id.to_lowercase()))
                };
                let visible = window.as_ref().map(|w| w.is_visible().unwrap_or(false)).unwrap_or(false);
                if fresh && !visible {
                    show_waiting(&app);
                } else if need.is_empty() && (visible || minimized) {
                    if let Some(w) = window {
                        let _ = w.hide();
                    }
                }
                last = ids;
            }
        })
        .expect("spawn the wake watcher");
}

/// Every second: tell senders the app is up, and bring the review window up when a held copy
/// is waiting that the user has not put away.
fn start_review_watcher(app: AppHandle) {
    std::thread::Builder::new()
        .name("dispatch-review".into())
        .spawn(move || {
            let mut last: Vec<String> = vec![];
            loop {
                let store = Store::open();
                review::touch_app(&store);
                let held = all_held(&app, &store);
                // one the user put away on the machine that holds it does not come up here on its own
                let away: HashSet<String> = held_there(&app).iter().filter(|h| h.state == "closed").map(there_id).collect();
                if held != last {
                    let _ = app.emit("review:changed", ());
                    // forget what was put away once it is decided, withdrawn or expired
                    if let Ok(mut d) = app.state::<Reviews>().dismissed.lock() {
                        d.retain(|id| held.contains(id));
                    }
                }
                let fresh = app.state::<Reviews>().dismissed.lock().map(|d| held.iter().any(|id| !d.contains(id) && !away.contains(id))).unwrap_or(true);
                let visible = app.get_webview_window(REVIEW_WINDOW).map(|w| w.is_visible().unwrap_or(false)).unwrap_or(false);
                if fresh && !visible {
                    show_review(&app, false);
                }
                last = held;
                std::thread::sleep(Duration::from_secs(1));
            }
        })
        .expect("spawn the review watcher");
}

/// Every 30 seconds: ask the user's other machines what is held there for their review, so the
/// review window comes up on the machine they are at (issue #58).
fn start_held_elsewhere_watcher(app: AppHandle) {
    std::thread::Builder::new()
        .name("dispatch-held-elsewhere".into())
        .spawn(move || loop {
            let found = peer::held_elsewhere();
            if let Ok(mut e) = app.state::<Reviews>().elsewhere.lock() {
                *e = found;
            }
            std::thread::sleep(Duration::from_secs(30));
        })
        .expect("spawn the held-elsewhere watcher");
}

/// The menu bar menu: the counts, the recent dispatches (each opens the app on that one),
/// Open, Send, support and Quit. Built on the main thread, where the system wants its menus made.
fn tray_menu(app: &AppHandle, sum: &watch::Summary) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::new(app)?;
    menu.append(&MenuItem::with_id(app, "counts", watch::headline(sum), false, None::<&str>)?)?;
    if !sum.recent.is_empty() {
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        for r in &sum.recent {
            menu.append(&MenuItem::with_id(app, format!("d:{}", r.dispatch_id), &r.line, true, None::<&str>)?)?;
        }
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "open", t("tray.open"), true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "compose", t("tray.compose"), true, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "support", t("tray.support"), true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "telegram", t("tray.telegram"), true, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::quit(app, Some(t("tray.quit")))?)?;
    Ok(menu)
}

fn on_tray_menu(app: &AppHandle, id: &str) {
    match id {
        "open" => show_main(app),
        "support" | "telegram" => {
            let url = if id == "telegram" { "https://t.me/+exNlklB-CJ80OTc1" } else { "https://discord.gg/dZFZBdAvJp" };
            if let Err(error) = open_url(url) {
                eprintln!("{error}");
            }
        }
        "compose" => {
            show_main(app);
            let _ = app.emit("tray:compose", ());
        }
        other => {
            if let Some(did) = other.strip_prefix("d:") {
                show_main(app);
                let _ = app.emit("tray:select", did.to_string());
            }
        }
    }
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    // macOS: the bare mark as a template image (the system tints it). Elsewhere the app icon,
    // since a black glyph would vanish on a dark taskbar.
    #[cfg(target_os = "macos")]
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;
    #[cfg(not(target_os = "macos"))]
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/32x32.png"))?;
    let menu = tray_menu(app, &watch::Summary::default())?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .icon_as_template(cfg!(target_os = "macos"))
        .tooltip("Dispatch")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, ev| on_tray_menu(app, ev.id().as_ref()))
        .build(app)?;
    Ok(())
}

/// Put the counts beside the icon and the recent list in the menu.
fn refresh_tray(app: &AppHandle, sum: watch::Summary) {
    let app2 = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(tray) = app2.tray_by_id(TRAY_ID) {
            if let Ok(menu) = tray_menu(&app2, &sum) {
                let _ = tray.set_menu(Some(menu));
            }
            let _ = tray.set_title(watch::title(&sum));
        }
    });
}

fn notify(app: &AppHandle, e: &watch::Event) {
    let (title, body) = watch::notification(e);
    // what clicking it opens
    let (watch::Event::Reply { dispatch_id, .. } | watch::Event::Failed { dispatch_id, .. } | watch::Event::Unanswered { dispatch_id, .. } | watch::Event::Limited { dispatch_id, .. }) = e;
    banner::show(app, &title, &body, Some(dispatch_id.as_str()).filter(|id| !id.is_empty()));
}

/// Read the feed every few seconds (less often while the window is hidden); keep the tray,
/// the notifications and the window's cached feed current.
fn start_watcher(app: AppHandle) {
    std::thread::Builder::new()
        .name("dispatch-watch".into())
        .spawn(move || {
            let mut prev: Option<watch::Snapshot> = None;
            let mut shown: Option<(&'static str, watch::Summary)> = None;
            let mut tick: u32 = 0;
            loop {
                // the postman's round every half minute: expire overdue copies, retry queued ones whose route opened
                if tick % 6 == 0 {
                    let _ = ops::sweep(&Store::open());
                }
                // and compare project books with the paired machines every minute or so
                if tick % 12 == 1 && peer::sync_projects().unwrap_or(false) {
                    let _ = app.emit("dispatch:changed", ());
                }
                // and team books, half a minute apart from that
                if tick % 12 == 7 && peer::sync_teams().unwrap_or(false) {
                    let _ = app.emit("dispatch:changed", ());
                }
                tick = tick.wrapping_add(1);
                if let Ok(feed) = ops::feed(&Store::open(), 200) {
                    let (snap, events) = watch::events(prev.as_ref(), &feed);
                    let changed = prev.as_ref() != Some(&snap);
                    prev = Some(snap);
                    if let Ok(mut c) = app.state::<Cache>().feed.lock() {
                        *c = Some((Instant::now(), feed.clone()));
                    }
                    if changed {
                        let _ = app.emit("dispatch:changed", ());
                    }
                    let sum = watch::summary(&feed, RECENT_IN_TRAY);
                    let lang = i18n::lang().code();
                    if shown.as_ref().map(|(l, s)| *l != lang || *s != sum).unwrap_or(true) {
                        refresh_tray(&app, sum.clone());
                        shown = Some((lang, sum));
                    }
                    if !events.is_empty() && settings::notify_enabled() {
                        for e in &events {
                            notify(&app, e);
                        }
                    }
                }
                let visible = app.get_webview_window("main").map(|w| w.is_visible().unwrap_or(false)).unwrap_or(false);
                std::thread::sleep(Duration::from_secs(if visible { 5 } else { 15 }));
            }
        })
        .expect("spawn the watcher");
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_notification::init())
        .manage(Cache::default())
        .manage(Reviews::default())
        .manage(Waits::default())
        .manage(Updates::default())
        .manage(cli_sync::State::default())
        .invoke_handler(tauri::generate_handler![
            sessions, find, feed, threads, dispatch_status, send, reply, open_session, setup_status, install_cli, install_hook, install_plugin, install_antigravity_skill, setup_mark, set_onboarded, set_grok_sections, project_move, project_folder, project_merge, project_order, project_release, project_rename, project_dissolve, project_dismiss, teams_view, team_create, team_rename, team_describe, team_rules, rules_get, rules_set, team_picture, emoji_palette, team_activity, team_delete, team_add, team_remove, team_dismiss, team_resolve, team_post, team_channel, proposal_accept, proposal_decline, update_check, update_install, update_status, set_update_mode, get_lang, set_lang, set_notify, set_theme, retry, cancel,
            peers_overview, peer_scan, peer_set_name, peer_code, peer_pair, peer_remove, peer_set_address, contact_set, contact_remove, me_set, search_sessions, harness_icons, session_page, set_inbound, open_local_network_settings,
            peer_link, peer_verify, peer_rule, set_peer_internet, set_peer_relay, review_list, review_info, review_decide, review_close, review_open, review_settings, set_review, set_users_word, set_limit, set_preset, set_busy, review_forget,
            wait_list, wait_open, wait_dismiss, background_list, hand_back, hand_back_undo, set_wake, set_wake_claude, allow_typing, set_share_default, set_share_grok, share_set
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                handle.state::<cli_sync::State>().ensure(bundled_cli().as_deref(), &installed_cli());
            });
            std::thread::spawn(refresh_icon_once);
            apply_theme(app.handle());
            build_tray(app.handle())?;
            start_listener();
            // a notification clicked: the window comes back, on the message it was about
            let clicked = app.handle().clone();
            banner::on_click(move |message| {
                show_main(&clicked);
                if let Some(dispatch_id) = message {
                    let _ = clicked.emit("tray:select", dispatch_id);
                }
            });
            start_watcher(app.handle().clone());
            start_review_watcher(app.handle().clone());
            start_held_elsewhere_watcher(app.handle().clone());
            start_wake_watcher(app.handle().clone());
            start_update_watcher(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window keeps the app in the menu bar; Quit is in the tray menu and ⌘Q.
            // Closing the review window puts away what it holds until something new comes.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                // only what the window listed: a copy held since was never in front of the user
                if window.label() == REVIEW_WINDOW {
                    let listed = window.app_handle().state::<Reviews>().listed.lock().map(|l| l.clone()).unwrap_or_default();
                    let held: Vec<String> = all_held(window.app_handle(), &Store::open()).into_iter().filter(|id| listed.contains(id)).collect();
                    put_away(window.app_handle(), held);
                }
                // closing the reminder is Later
                if window.label() == WAIT_WINDOW {
                    put_off(window.app_handle());
                }
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building Dispatch");
    app.run(|app, event| {
        // An update downloaded and waiting goes in as the app quits, so the next start is the new one.
        if let tauri::RunEvent::Exit = event {
            let ready = app.state::<Updates>().0.lock().ok().and_then(|mut s| s.ready.take());
            if let Some((u, bytes)) = ready {
                let _ = u.install(bytes.as_slice());
            }
        }
        // The Dock icon: bring the window back, whether it was hidden, minimized or just behind.
        // (A click on a notification is answered in `banner`.)
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = event {
            show_main(app);
        }
    });
}

#[cfg(test)]
mod background_tests {
    use super::{give_way, BackgroundRun};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[test]
    fn a_background_run_gives_way_to_the_codex_app_and_says_so_once() {
        let run = |name: &str, stopping: bool| BackgroundRun { name: name.to_string(), since: String::new(), stop: Arc::new(AtomicBool::new(stopping)) };
        let mut running = HashMap::new();
        running.insert("t1".to_string(), run("Builder", false));
        // one the user is taking back already: it is stopping, and nothing more is said about it
        running.insert("t2".to_string(), run("Auditor", true));
        running.insert("t3".to_string(), run("Archivist", false));
        assert_eq!(give_way(&running), vec!["Archivist".to_string(), "Builder".to_string()]);
        assert!(running.values().all(|b| b.stop.load(Ordering::Relaxed)), "every run is told to stop");
        assert!(give_way(&running).is_empty(), "told once, not every few seconds");
        assert!(give_way(&HashMap::new()).is_empty());
    }
}
