//! The operations both the CLI and the MCP server expose, as JSON-friendly values.

use crate::claude;
use crate::discover;
use crate::hook;
use crate::i18n::t;
use crate::model::{is_uuid, short_cwd, short_id, Session};
use crate::reach;
use crate::send;
use crate::store::{self, Store};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

/// One session as the app shows it: names, where it runs, and how a message reaches it now.
pub fn session_json(s: &Session) -> Value {
    let mut v = session_json_with(s, hook::installed(), &crate::about::View::load());
    v["group"] = json!(crate::projects::load().group_of(s));
    v
}

fn session_json_with(s: &Session, hook_on: bool, view: &crate::about::View) -> Value {
    let r = reach::decide(s, hook_on);
    let host_id = s.host.as_ref().map(|h| h.id.as_str());
    let known = view.of(s);
    let contact = view.contacts().iter().find(|c| c.session_id.eq_ignore_ascii_case(&s.id) && c.host.as_ref().map(|h| h.id.as_str()) == host_id);
    json!({
        "contact": contact.map(|c| c.name.clone()),
        "avatar": match contact.and_then(|c| c.avatar.clone()) {
            Some(look) => json!(look),
            // no picture chosen here: a Grok bot keeps the face its own app gave it
            None if s.harness == crate::model::Harness::Grok && s.host.is_none() => json!(crate::grok::look(&s.id)),
            None => Value::Null,
        },
        // the address book's line, else the one the session wrote about itself (`self`), else
        // what its own machine said (`machine`)
        "about": known.about,
        "about_by": known.by,
        // what it answers for that has no session of its own
        "roles": known.roles,
        "provisional": contact.map(|c| c.provisional).unwrap_or(false),
        "id": s.id,
        "short_id": s.short_id,
        "name": s.display_name(),
        // a name the address book gave is not the app's: then only what the app was seen to call it
        "app_name": if contact.is_some() { s.app_name.clone() } else { s.app_name.clone().or_else(|| s.name.clone()) },
        "harness": s.harness.label(),
        "title": s.title,
        "project": s.project,
        "cwd": s.cwd,
        "cwd_short": s.cwd.as_deref().map(short_cwd),
        "running": s.running,
        "status": s.status,
        "desktop": s.desktop,
        "host_session_id": s.host_session_id,
        "last_active": s.last_active,
        "host": s.host,
        "address": s.address(),
        "reach": { "level": r.level, "text": r.text, "fix": r.fix, "mode": r.mode, "client": r.client, "plain": reach::plain(s, &r) },
        "share": crate::share::level(&s.id, host_id),
    })
}

/// A Codex thread id handed over with the current MCP call (`_meta.threadId`, which Codex puts
/// on every tool call). Set by the MCP server around each call.
static MCP_THREAD: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn set_mcp_thread(id: Option<String>) {
    if let Ok(mut t) = MCP_THREAD.lock() {
        *t = id.filter(|i| is_uuid(i)).map(|i| i.to_lowercase());
    }
}

/// The session making this call.
#[derive(Debug, Clone)]
pub struct Caller {
    pub id: String,
    pub name: String,
    pub harness: crate::model::Harness,
    pub cwd: Option<String>,
    pub desktop: bool,
}

/// Who is calling: the Codex thread named on this MCP call, else the Claude Code session this
/// process was started by, else the Codex thread whose command started it (Codex sets
/// `CODEX_THREAD_ID` on the commands it runs). None for a person at a terminal.
pub fn caller() -> Option<Caller> {
    let mcp = MCP_THREAD.lock().ok().and_then(|t| t.clone());
    if let Some(id) = mcp {
        return Some(codex_caller(&id));
    }
    if let Some(i) = claude::caller_session() {
        let name = i.name.clone().or_else(|| discover::lookup(&i.session_id).map(|s| s.display_name())).unwrap_or_else(|| short_id(&i.session_id));
        return Some(Caller { id: i.session_id.to_lowercase(), name, harness: crate::model::Harness::Claude, cwd: i.cwd.clone(), desktop: i.desktop });
    }
    if let Some(c) = std::env::var("CODEX_THREAD_ID").ok().filter(|i| is_uuid(i)).map(|id| codex_caller(&id.to_lowercase())) {
        return Some(c);
    }
    // the Antigravity App names the conversation on every command its agent runs
    if let Some(id) = crate::antigravity::caller_conversation() {
        let s = discover::lookup(&id);
        let name = crate::contacts::for_session(&id, None).map(|c| c.name).or_else(|| s.as_ref().and_then(|s| s.name.clone().or_else(|| s.title.clone()))).unwrap_or_else(|| short_id(&id));
        return Some(Caller { name, harness: crate::model::Harness::Antigravity, cwd: s.as_ref().and_then(|s| s.cwd.clone()), desktop: true, id });
    }
    // the Grok Bot app names the bot on every command it runs for one here (issue #54)
    crate::grok::caller_bot().map(|id| {
        let s = discover::lookup(&id);
        let name = crate::contacts::for_session(&id, None).map(|c| c.name).or_else(|| s.as_ref().map(|s| s.display_name())).unwrap_or_else(|| short_id(&id));
        Caller { name, harness: crate::model::Harness::Grok, cwd: None, desktop: true, id }
    })
}

/// What the session apps set on the commands they run, by which `caller` tells who runs one.
const MARKERS: [&str; 5] = ["CLAUDE_CODE_SESSION_ID", "CLAUDE_SESSION_ID", "CODEX_THREAD_ID", "ANTIGRAVITY_CONVERSATION_ID", "CURSOR_CONVERSATION_ID"];

/// Why this process was not recognized as a session, for the log of a copy it sends under a
/// name it gave itself, or under none (`cli`, `mcp`): which of the markers the session apps set
/// on the commands they run are here, and the programs it was started by. Without this nobody
/// can tell afterwards which condition was missing (issue #54: a Grok bot recognized in one
/// turn and not in the next). Only the ids those markers carry and the programs' names: no
/// arguments, no other variables.
pub fn unrecognized_note() -> String {
    let markers: Vec<(&str, String)> = MARKERS.iter().filter_map(|m| std::env::var(m).ok().map(|v| (*m, v))).collect();
    unrecognized_text(&markers, &parent_programs())
}

fn unrecognized_text(markers: &[(&str, String)], parents: &[String]) -> String {
    let markers: Vec<String> = markers
        .iter()
        .map(|(name, value)| {
            let v = value.trim();
            if is_uuid(v) {
                format!("{name}={}", short_id(&v.to_lowercase()))
            } else if v.is_empty() {
                format!("{name} empty")
            } else {
                format!("{name} set, not an id")
            }
        })
        .collect();
    let markers = if markers.is_empty() { "no session marker".to_string() } else { markers.join(", ") };
    let names: Vec<&str> = parents.iter().map(|p| p.trim().rsplit('/').next().unwrap_or("").trim_start_matches('-')).filter(|n| !n.is_empty()).collect();
    let parents = if names.is_empty() { "unknown".to_string() } else { names.join(" < ") };
    format!("{markers}; parents: {parents}")
}

/// The programs this process was started by, nearest first, as far as launchd.
#[cfg(unix)]
fn parent_programs() -> Vec<String> {
    let mut out = vec![];
    let mut pid = std::os::unix::process::parent_id() as i32;
    for _ in 0..16 {
        if pid <= 0 {
            break;
        }
        let Ok(o) = std::process::Command::new("ps").args(["-o", "ppid=,comm=", "-p", &pid.to_string()]).output() else { break };
        let Some((parent, program)) = crate::grok::ps_line(&String::from_utf8_lossy(&o.stdout)) else { break };
        out.push(program);
        if pid == 1 {
            break;
        }
        pid = parent;
    }
    out
}

#[cfg(not(unix))]
fn parent_programs() -> Vec<String> {
    vec![]
}

/// Note on a copy just sent why its sender was not recognized (`unrecognized_note`), when it
/// was not: a name the sender gave itself, or none.
pub fn note_unrecognized(store: &Store, letter_id: &str, from: &str, why: &mut Option<String>) {
    if send::recognized_sender(from) || from == NOTICE_FROM {
        return;
    }
    let why = why.get_or_insert_with(unrecognized_note);
    let _ = store.append_run(letter_id, "sender", "unrecognized", why);
}

#[cfg(test)]
mod unrecognized_tests {
    use super::*;

    /// Issue #54 again: a Grok bot recognized in one turn and not in the next, and nothing to
    /// tell which condition was missing. The copy's log now says which markers were there and
    /// what started the command, by name only.
    #[test]
    fn an_unrecognized_sender_leaves_its_markers_and_parents_in_the_log() {
        let parents = ["-zsh", "/bin/zsh", "/Applications/Grok Bot.app/Contents/Frameworks/Grok Bot Helper.app/Contents/MacOS/Grok Bot Helper", "/sbin/launchd"].map(String::from);
        let bot = ("CURSOR_CONVERSATION_ID", "2F159DF7-50AE-4B1E-8665-DD8FD3B1B548".to_string());
        assert_eq!(unrecognized_text(&[bot.clone()], &parents), "CURSOR_CONVERSATION_ID=2f159df7; parents: zsh < zsh < Grok Bot Helper < launchd");
        let odd = [("CODEX_THREAD_ID", " ".to_string()), ("CLAUDE_SESSION_ID", "not an id --x".to_string())];
        assert_eq!(unrecognized_text(&odd, &[]), "CODEX_THREAD_ID empty, CLAUDE_SESSION_ID set, not an id; parents: unknown");
        // what a value that is not an id holds is never written down
        assert!(!unrecognized_text(&odd, &[]).contains("--x"));
        assert_eq!(unrecognized_text(&[], &["/sbin/launchd".to_string()]), "no session marker; parents: launchd");

        let dir = std::env::temp_dir().join(format!("dispatch-unrecognized-{}", uuid::Uuid::new_v4()));
        let store = Store::at(dir.clone());
        let mut why = None;
        let (a, b, c, d) = ("a1".to_string(), "b2".to_string(), "c3".to_string(), "d4".to_string());
        note_unrecognized(&store, &a, "polymarket助手", &mut why);
        note_unrecognized(&store, &b, "polymarket助手", &mut why);
        let noted = |id: &str| store.runs(id).iter().filter(|r| r.action == "sender" && r.result == "unrecognized").map(|r| r.detail.clone()).collect::<Vec<_>>();
        assert_eq!(noted(&a).len(), 1);
        assert_eq!(noted(&a), noted(&b), "worked out once for every copy of one send");
        assert!(noted(&a)[0].contains("; parents: "), "{:?}", noted(&a));
        // a session, the app and Dispatch's own notices are recognized: nothing is noted
        note_unrecognized(&store, &c, "2f159df7-50ae-4b1e-8665-dd8fd3b1b548", &mut why);
        note_unrecognized(&store, &d, "app", &mut why);
        note_unrecognized(&store, &d, NOTICE_FROM, &mut why);
        assert!(noted(&c).is_empty() && noted(&d).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A Codex thread as a sender: its address-book name, else the title Codex shows, else its id.
fn codex_caller(id: &str) -> Caller {
    let s = discover::lookup(id);
    let name = crate::contacts::for_session(id, None).map(|c| c.name).or_else(|| s.as_ref().and_then(|s| s.app_name.clone().or_else(|| s.name.clone()).or_else(|| s.title.clone()))).unwrap_or_else(|| short_id(id));
    Caller { id: id.to_string(), name, harness: crate::model::Harness::Codex, cwd: s.as_ref().and_then(|s| s.cwd.clone()), desktop: false }
}

/// What `whoami` tells a session nobody has described.
const ABOUT_NOTE: &str = "Nothing says what this session is for, so a sender looking for who handles something cannot tell it is you. Unless the user would not want that shared, call dispatch_register with only `description` (command line: dispatch describe \"<line>\"): one line on which project or area you handle, what you can change, and what not to ask you for. No secrets and no personal details. Other agents and paired machines read it; the user can change it in Dispatch.";

/// The caller as a session on this machine: enough to ask what is known about it.
fn bare_caller(c: &Caller) -> Session {
    let mut s = crate::peer::remote_target("", "", &c.id, Some(c.name.clone()), c.harness);
    s.host = None;
    s.cwd = c.cwd.clone();
    s
}

/// What `whoami` tells a session the user put in a team.
const TEAMS_NOTE: &str = "The user put this session in the team(s) under `teams`; `members` are the other sessions in each. A team's `about` says what it is for, and its `brief` is what the user wants every member to know (the goal, the conventions, who handles what): follow it in the team's work. For that work a member is who to write to first: send to its `address`, no search needed. Each team's `rules` say what the user lets its members do: whether their messages to each other skip the review window (each message still says whether the user saw it), whether they read each other's latest rounds, and whether a channel post reaches every member or only the ones it names. Write to the one or two members a thing concerns with dispatch_send: that is the default. Post with dispatch_post only what every member needs (a decision, a change others build on), never a status update, and mention the members who must act on it. dispatch_channel shows what the team posted: read it when you need to catch up. dispatch_context on a member gives its latest rounds (the ones since you last looked), when its team allows it, so you can follow its work without asking.";

/// The teams the calling session shares with others (`teams`).
struct Mates {
    book: crate::teams::Book,
    me: Option<String>,
}

impl Mates {
    fn load() -> Self {
        let book = crate::teams::load();
        // no team at all: nobody is asked who is calling
        let me = if book.teams.is_empty() { None } else { caller().map(|c| crate::teams::member_key(None, &c.id)) };
        Mates { book, me }
    }

    /// The names of the teams this session and the caller are both in.
    fn with(&self, s: &Session) -> Vec<String> {
        match &self.me {
            Some(me) => self.book.shared(me, &crate::teams::key_of(s)),
            None => vec![],
        }
    }

    fn tag(&self, s: &Session, v: &mut Value) {
        let names = self.with(s);
        if !names.is_empty() {
            v["team"] = json!(names);
        }
    }
}

/// A team member as a session, when this machine knows it now: among the recent sessions here
/// and on paired machines, else (one of this machine's) from its files. A key put in from
/// another machine than the one listing the session now still finds it (`teams::same`): a
/// Grok bot is listed once, by whichever machine reaches it.
pub(crate) fn member_session(key: &str, all: &[Session]) -> Option<Session> {
    let (host, id) = crate::teams::parts(key);
    all.iter()
        .find(|s| crate::teams::key_of(s) == key)
        .or_else(|| all.iter().find(|s| crate::teams::same(&crate::teams::key_of(s), key)))
        .cloned()
        .or_else(|| if host.is_none() { discover::lookup_files(id) } else { None })
}

/// The surest way to write to a session: its address-book name when it has one, else its id,
/// with its machine in front when it is elsewhere.
pub(crate) fn sure_address(s: &Session, view: &crate::about::View) -> String {
    let host_id = s.host.as_ref().map(|h| h.id.as_str());
    let handle = view.contacts().iter().find(|c| c.session_id.eq_ignore_ascii_case(&s.id) && c.host.as_ref().map(|h| h.id.as_str()) == host_id).map(|c| c.name.clone()).unwrap_or_else(|| s.id.clone());
    match &s.host {
        Some(h) => format!("{}/{handle}", h.name),
        None => handle,
    }
}

/// The teams a session of this machine is in, each with its other members and how to write to them.
fn teams_of(id: &str) -> Vec<Value> {
    let book = crate::teams::load();
    let me = crate::teams::member_key(None, id);
    if book.of(&me).is_empty() {
        return vec![];
    }
    let all = discover::sessions();
    let view = crate::about::View::load();
    let peers = crate::peer::peers().unwrap_or_default();
    teams_with(&book, &me, &all, &view, &peers)
}

/// `teams_of`, from what it looks at.
fn teams_with(book: &crate::teams::Book, me: &str, all: &[Session], view: &crate::about::View, peers: &[crate::peer::PeerInfo]) -> Vec<Value> {
    let mate = |m: &crate::teams::Member| {
        let (host, id) = crate::teams::parts(&m.key);
        match member_session(&m.key, all) {
            Some(s) => json!({ "name": s.display_name(), "address": sure_address(&s, view), "harness": s.harness.label(), "machine": s.host.as_ref().map(|h| h.name.clone()), "running": s.running, "active": crate::about::active_text(s.running, s.last_active, crate::model::now_ms()), "about": view.of(&s).about }),
            None => match host.and_then(|h| peers.iter().find(|p| p.id == h)) {
                // on a paired machine that is not answering, or idle too long to be listed:
                // still written to by its id
                Some(p) => json!({ "name": m.name, "address": format!("{}/{id}", p.name), "machine": p.name, "seen": false }),
                None => json!({ "name": m.name, "gone": true }),
            },
        }
    };
    book.of(me)
        .iter()
        .map(|t| {
            let mut v = json!({ "name": t.name, "members": crate::teams::distinct(&t.members).into_iter().filter(|m| !crate::teams::same(&m.key, me)).map(&mate).collect::<Vec<_>>() });
            if !t.about.is_empty() {
                v["about"] = json!(t.about);
            }
            if !t.brief.is_empty() {
                v["brief"] = json!(t.brief);
            }
            v["rules"] = json!(t.rules.for_members());
            v
        })
        .collect()
}

/// The teams the user made and the ones worth proposing, as the app shows them. A member
/// comes with its session when this machine knows it now, else with why not (`state`: `gone`
/// for one of this machine's with no record left, `away` for one on a paired machine that
/// does not list it now, `unpaired` for one on a machine this one is not paired with).
pub fn teams() -> Value {
    let hook_on = hook::installed();
    let view = crate::about::View::load();
    let book = crate::teams::load();
    let filing = crate::projects::load();
    let all = discover::sessions();
    let peers = crate::peer::peers().unwrap_or_default();
    let now = crate::model::now_ms();
    let member = |m: &crate::teams::Member| {
        let (host, _) = crate::teams::parts(&m.key);
        let peer = host.and_then(|h| peers.iter().find(|p| p.id == h));
        let found = member_session(&m.key, &all);
        let state = match (&found, host, peer) {
            (Some(_), _, _) => "here",
            (None, None, _) => "gone",
            (None, Some(_), Some(_)) => "away",
            (None, Some(_), None) => "unpaired",
        };
        let name = found.as_ref().map(|s| s.display_name()).unwrap_or_else(|| m.name.clone());
        let cloud = found.as_ref().is_some_and(|s| s.harness == crate::model::Harness::Grok);
        let session = found.map(|s| {
            let mut v = session_json_with(&s, hook_on, &view);
            v["group"] = json!(filing.group_of(&s));
            // what it was asked lately, for the team page: one of this machine's, active lately
            if crate::lately::readable(&s, now) {
                let lines = crate::lately::shown(&s);
                if !lines.is_empty() {
                    v["lately"] = json!(lines);
                }
            }
            v
        });
        let machine = if cloud { None } else { peer.map(|p| p.name.clone()) };
        json!({ "key": m.key, "name": name, "state": state, "machine": machine, "session": session })
    };
    let teams: Vec<Value> = book.teams.iter().map(|t| json!({ "id": t.id, "name": t.name, "created": t.created, "about": t.about, "brief": t.brief, "avatar": t.avatar, "rules": t.rules, "members": crate::teams::distinct(&t.members).into_iter().map(&member).collect::<Vec<_>>() })).collect();
    // which repository a session works in: read here for this machine's, as told for another's
    let repo = |s: &Session| match &s.host {
        None => s.cwd.as_deref().and_then(crate::repo::digest),
        Some(h) => crate::peer::told(&h.id, &s.id).and_then(|t| t.repo),
    };
    let suggestions: Vec<Value> = crate::teams::suggestions(&book, &all, &filing, &repo, crate::model::now_ms()).iter().map(|s| json!({ "key": s.key, "name": s.name, "why": s.why, "members": s.members.iter().map(&member).collect::<Vec<_>>() })).collect();
    // another machine's teams changed apart from these: both, for the user to pick one
    let conflicts: Vec<Value> = crate::teams::conflicts()
        .iter()
        .map(|c| {
            let theirs: Vec<Value> = c.theirs.teams.iter().map(|t| json!({ "id": t.id, "name": t.name, "created": t.created, "about": t.about, "brief": t.brief, "avatar": t.avatar, "members": crate::teams::distinct(&t.members).into_iter().map(&member).collect::<Vec<_>>() })).collect();
            json!({ "peer": c.peer, "machine": peers.iter().find(|p| p.id == c.peer).map(|p| p.name.clone()).unwrap_or_else(|| c.peer.clone()), "at": c.at, "mine_updated": book.updated, "theirs_updated": c.theirs.updated, "theirs": theirs })
        })
        .collect();
    // what sessions proposed, waiting for the user to accept or decline
    let proposals: Vec<Value> = crate::proposals::pending()
        .iter()
        .map(|p| {
            let team = p.team.as_deref().and_then(|id| book.team(id));
            let pic = crate::proposals::picture(&book, p).ok().flatten();
            json!({
                "id": p.id, "at": p.at, "from": member(&p.from), "why": p.why, "batch": p.batch,
                "team": team.map(|t| json!({ "id": t.id, "name": t.name, "about": t.about, "brief": t.brief, "avatar": t.avatar, "n": crate::teams::distinct(&t.members).len() })),
                "name": p.name, "add": p.add.iter().map(&member).collect::<Vec<_>>(), "remove": p.remove.iter().map(&member).collect::<Vec<_>>(),
                "about": p.about, "brief": p.brief,
                // the picture it gives the team (null: the team's own initial again)
                "picture": pic.is_some(), "avatar": pic.flatten(),
            })
        })
        .collect();
    crate::lately::flush();
    json!({ "teams": teams, "suggestions": suggestions, "conflicts": conflicts, "proposals": proposals })
}

/// Who is calling, as `dispatch_whoami` answers.
pub fn whoami() -> Result<Value> {
    let me = crate::peer::me()?;
    let machine = json!({ "id": me.id, "name": me.name });
    Ok(match caller() {
        Some(c) => {
            let contact = crate::contacts::for_session(&c.id, None).map(|c| c.name);
            let handle = contact.clone().unwrap_or_else(|| short_id(&c.id));
            let known = crate::about::of(&bare_caller(&c));
            let mut v = json!({ "session_id": c.id, "short_id": short_id(&c.id), "name": c.name, "contact": contact, "about": known.about, "roles": known.roles, "harness": c.harness.label(), "cwd": c.cwd, "desktop": c.desktop, "machine": machine, "address_elsewhere": format!("{}/{}", me.name, handle) });
            // nothing says what this session is for, and it shares more than its name: ask it once
            if known.about.is_none() && crate::share::level(&c.id, None) != "none" {
                v["note"] = json!(ABOUT_NOTE);
            }
            // who the user put it together with: the ones to write to first
            // the user's rules that touch it: what to expect when it writes and when others do
            let rules = crate::rules::for_session(&bare_caller(&c));
            if !rules.is_empty() {
                v["rules"] = json!(rules);
            }
            let teams = teams_of(&c.id);
            if !teams.is_empty() {
                v["teams"] = json!(teams);
                v["teams_note"] = json!(TEAMS_NOTE);
            }
            // what became of the teams it proposed lately
            let mine = crate::proposals::of(&crate::teams::member_key(None, &c.id));
            if !mine.is_empty() {
                let book = crate::teams::load();
                v["proposals"] = json!(mine.iter().map(|p| proposal_json(p, &book)).collect::<Vec<_>>());
            }
            v
        }
        None => json!({ "session_id": null, "name": "unknown", "harness": null, "machine": machine }),
    })
}

/// The caller's identity for `from`: (id, name).
pub fn caller_identity() -> (String, String) {
    match caller() {
        Some(c) => (c.id, c.name),
        None => ("mcp".into(), "mcp".into()),
    }
}

/// What a session asks of the user about a team (`proposals`): a new team (no `team`), or a
/// change to the team `team` names. Sessions are named as for a message (`send::resolve`);
/// `me` is the session proposing.
pub struct TeamProposal {
    pub team: Option<String>,
    pub name: Option<String>,
    pub members: Vec<String>,
    pub remove: Vec<String>,
    pub about: Option<String>,
    pub brief: Option<String>,
    /// The team's picture: an emoji and a background color (`#rrggbb`); empty clears either.
    pub emoji: Option<String>,
    pub color: Option<String>,
    /// An image for the picture: a PNG or JPEG file (`teams::image_file`); empty takes it away.
    pub image: Option<String>,
    pub why: Option<String>,
}

/// The calling session proposes a team, or a change to one: it waits for the user in the app.
pub fn propose_team(req: TeamProposal) -> Result<Value> {
    let book = crate::teams::load();
    let p = crate::proposals::propose(proposal_of(req, &calling_member()?, &book)?)?;
    Ok(json!({ "proposal": proposal_json(&p, &book), "note": crate::i18n::t("propose.note") }))
}

/// The calling session proposes for several teams at once (`proposals::propose_all`): the user
/// sees them together and answers team by team. `why` is for all of them, unless one says its own.
pub fn propose_teams(reqs: Vec<TeamProposal>, why: Option<String>) -> Result<Value> {
    let from = calling_member()?;
    let book = crate::teams::load();
    let mut list = vec![];
    for mut req in reqs {
        if req.why.as_deref().is_none_or(|w| w.trim().is_empty()) {
            req.why = why.clone();
        }
        list.push(proposal_of(req, &from, &book)?);
    }
    let made = crate::proposals::propose_all(list)?;
    Ok(json!({ "proposals": made.iter().map(|p| proposal_json(p, &book)).collect::<Vec<_>>(), "note": crate::i18n::t("propose.note") }))
}

/// A path as typed: `~/` is the home folder.
fn home_path(path: &str) -> std::path::PathBuf {
    match (path.strip_prefix("~/"), dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => std::path::PathBuf::from(path),
    }
}

fn calling_member() -> Result<crate::teams::Member> {
    let c = caller().ok_or_else(|| anyhow!("{}", crate::i18n::t("propose.unknown_caller")))?;
    Ok(crate::teams::Member { key: crate::teams::member_key(None, &c.id), name: c.name.clone() })
}

/// What a session asks, as a proposal from `from`: sessions found by what names them, the
/// team by its name or id, an image read from its file.
fn proposal_of(req: TeamProposal, from: &crate::teams::Member, book: &crate::teams::Book) -> Result<crate::proposals::Proposal> {
    let image = match req.image.as_deref().map(str::trim) {
        None => None,
        Some("") => Some(String::new()),
        Some(path) => Some(crate::teams::image_file(&home_path(path))?),
    };
    let team = match req.team.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
        Some(q) => Some(crate::channel::pick(book, Some(q), None)?.clone()),
        None => None,
    };
    let session_of = |q: &str| -> Result<crate::teams::Member> {
        let q = q.trim();
        if matches!(q.to_lowercase().as_str(), "me" | "self" | "myself") {
            return Ok(from.clone());
        }
        let s = crate::send::resolve(q)?;
        if s.harness == crate::model::Harness::Human {
            return Err(anyhow!("{}", crate::i18n::t("propose.person").replace("{q}", q)));
        }
        Ok(crate::teams::Member { key: crate::teams::key_of(&s), name: s.display_name() })
    };
    let mut add = vec![];
    for q in req.members.iter().filter(|q| !q.trim().is_empty()) {
        add.push(session_of(q)?);
    }
    // a member to take out: one of the team's by its key, name or the start of its id (a
    // session that is gone has nothing else to go by), else whichever session `q` names
    let mut remove = vec![];
    for q in req.remove.iter().map(|q| q.trim()).filter(|q| !q.is_empty()) {
        let low = q.to_lowercase();
        let known = team.as_ref().and_then(|t| {
            let hits: Vec<&crate::teams::Member> = crate::teams::distinct(&t.members).into_iter().filter(|m| m.key == q || m.name.to_lowercase() == low || (low.len() >= 4 && crate::teams::parts(&m.key).1.starts_with(&low))).collect();
            match hits.as_slice() {
                [one] => Some((*one).clone()),
                _ => None,
            }
        });
        remove.push(match known {
            Some(m) => m,
            None => session_of(q)?,
        });
    }
    Ok(crate::proposals::Proposal {
        from: from.clone(),
        team: team.as_ref().map(|t| t.id.clone()),
        name: req.name.unwrap_or_default(),
        add,
        remove,
        about: req.about,
        brief: req.brief,
        emoji: req.emoji,
        color: req.color,
        image,
        why: req.why.unwrap_or_default(),
        ..Default::default()
    })
}

/// A proposal as a session reads it.
fn proposal_json(p: &crate::proposals::Proposal, book: &crate::teams::Book) -> Value {
    let names = |list: &[crate::teams::Member]| list.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
    let team = p.team.as_deref().or(p.made.as_deref()).and_then(|id| book.team(id)).map(|t| t.name.clone());
    let mut v = json!({ "id": p.id, "state": p.state, "kind": if p.team.is_some() { "change" } else { "new" }, "proposed": crate::about::active_text(false, p.at, crate::model::now_ms()) });
    if let Some(name) = team {
        v["team"] = json!(name);
    }
    if !p.name.is_empty() {
        v["name"] = json!(p.name);
    }
    if !p.add.is_empty() {
        v["add"] = json!(names(&p.add));
    }
    if !p.remove.is_empty() {
        v["remove"] = json!(names(&p.remove));
    }
    if p.about.is_some() {
        v["about"] = json!(p.about);
    }
    if p.brief.is_some() {
        v["brief_changed"] = json!(true);
    }
    if p.emoji.is_some() {
        v["emoji"] = json!(p.emoji);
    }
    if p.color.is_some() {
        v["color"] = json!(p.color);
    }
    v
}

pub fn sessions(running_only: bool) -> Value {
    let hook_on = hook::installed();
    let view = crate::about::View::load();
    let contacts = view.contacts();
    // a named session is listed whether or not it is running: that is what the name is for
    let all = discover::sessions();
    let book = crate::projects::load();
    let list: Vec<Value> = all
        .iter()
        .filter(|s| !running_only || s.running || contacts.iter().any(|c| c.session_id.eq_ignore_ascii_case(&s.id)))
        .map(|s| {
            let mut v = session_json_with(s, hook_on, &view);
            v["group"] = json!(book.group_of(s));
            v
        })
        .collect();
    // folders that look like the same work filed apart, each with the machines they are on
    let suggestions: Vec<Value> = book
        .suggestions(&all)
        .into_iter()
        .map(|mut sug| {
            let on = |id: &str| all.iter().find(|s| book.group_of(s).id == id).map(|s| s.host.as_ref().map(|h| h.name.clone()));
            sug["places"] = json!([on(sug["from"].as_str().unwrap_or("")).flatten(), on(sug["into"].as_str().unwrap_or("")).flatten()]);
            sug
        })
        .collect();
    json!({ "hook_installed": hook_on, "sessions": list, "suggestions": suggestions, "project_order": book.order })
}

/// The address book, each name with the session it points at.
pub fn contacts() -> Value {
    let all = discover::sessions();
    let rows: Vec<Value> = crate::contacts::list()
        .into_iter()
        .map(|c| {
            let live = all.iter().find(|s| s.id.eq_ignore_ascii_case(&c.session_id) && s.host.as_ref().map(|h| &h.id) == c.host.as_ref().map(|h| &h.id));
            json!({ "name": c.name, "session_id": c.session_id, "short_id": short_id(&c.session_id), "harness": c.harness.label(), "host": c.host, "cwd": c.cwd, "set_by": c.set_by, "updated": c.updated, "about": c.description, "provisional": c.provisional, "running": live.map(|s| s.running).unwrap_or(false), "address": match &c.host { Some(h) => format!("{}/{}", h.name, c.name), None => c.name.clone() } })
        })
        .collect();
    let roles: Vec<Value> = crate::about::roles()
        .into_iter()
        .map(|r| {
            let owner = all.iter().find(|s| s.id.eq_ignore_ascii_case(&r.session_id) && s.host.as_ref().map(|h| &h.id) == r.host.as_ref().map(|h| &h.id));
            json!({ "name": r.name, "about": r.about, "session_id": r.session_id, "short_id": short_id(&r.session_id), "session_name": owner.map(|s| s.display_name()), "harness": r.harness.label(), "host": r.host, "set_by": r.set_by, "updated": r.updated })
        })
        .collect();
    json!({ "count": rows.len(), "contacts": rows, "roles": roles })
}

/// Give a session a stable name (and a line on what it is for): the one `session` names, else
/// the calling session.
pub fn register(name: &str, session: Option<&str>, by: &str, description: Option<&str>) -> Result<Value> {
    let target = named_or_caller(session)?;
    let c = crate::contacts::set(name, &target, by, description, false)?;
    Ok(json!({ "name": c.name, "about": c.description, "session_id": c.session_id, "short_id": short_id(&c.session_id), "harness": c.harness.label(), "host": c.host, "address": match &c.host { Some(h) => format!("{}/{}", h.name, c.name), None => c.name.clone() }, "text": t("ops.registered").replace("{name}", &c.name).replace("{who}", &target.display_name()) }))
}

/// The session `session` names, else the calling session.
fn named_or_caller(session: Option<&str>) -> Result<Session> {
    match session.map(str::trim).filter(|s| !s.is_empty()) {
        Some(q) => send::resolve(q),
        None => {
            let i = caller().ok_or_else(|| anyhow!("no session given and the caller is not a Claude Code or Codex session; pass the session's id or name"))?;
            Ok(discover::lookup(&i.id).unwrap_or_else(|| bare_caller(&i)))
        }
    }
}

/// Say what a session is for without naming it: the one `session` names, else the calling
/// session. The line is the session's own; what the user wrote in the address book stays what
/// others read, and a line the session gave when it named itself is replaced.
pub fn describe(session: Option<&str>, text: &str) -> Result<Value> {
    let target = named_or_caller(session)?;
    let host = target.host.as_ref().map(|h| h.id.as_str());
    let contact = crate::contacts::for_session(&target.id, host);
    match &contact {
        // it named itself and said what it does then: this is the same line, said again
        Some(c) if !c.provisional && matches!(c.set_by.as_str(), "self" | "mcp") && c.description.is_some() => {
            crate::contacts::set(&c.name, &target, &c.set_by, Some(text), false)?;
        }
        _ if host.is_some() => return Err(anyhow!("{}", t("ops.describe_remote"))),
        _ => {}
    }
    if host.is_none() {
        crate::about::set_own(&target.id, text)?;
    }
    let known = crate::about::of(&target);
    let text = match known.by {
        Some("book") if known.about.as_deref().map(str::trim) != Some(text.trim()) => t("ops.described_book").replace("{line}", known.about.as_deref().unwrap_or("")),
        _ => t("ops.described").replace("{who}", &target.display_name()),
    };
    Ok(json!({ "session_id": target.id, "short_id": short_id(&target.id), "about": known.about, "about_by": known.by, "text": text }))
}

/// Name something a session answers for that has no session of its own (a scheduled task, a
/// bot that only runs now and then): the one `session` names, else the calling session.
pub fn register_role(name: &str, session: Option<&str>, by: &str, about: Option<&str>) -> Result<Value> {
    let target = named_or_caller(session)?;
    let r = crate::about::set_role(name, &target, by, about)?;
    Ok(json!({ "role": r.name, "about": r.about, "session_id": r.session_id, "short_id": short_id(&r.session_id), "session_name": target.display_name(), "harness": r.harness.label(), "host": r.host, "address": match &r.host { Some(h) => format!("{}/{}", h.name, r.name), None => r.name.clone() }, "text": t("ops.role_registered").replace("{name}", &r.name).replace("{who}", &target.display_name()) }))
}

pub fn unregister(name: &str) -> Result<Value> {
    if let Some(c) = crate::contacts::remove(name)? {
        return Ok(json!({ "removed": c.name }));
    }
    match crate::about::remove_role(name)? {
        Some(r) => Ok(json!({ "removed": r.name, "role": true })),
        None => Err(anyhow!("{}", t("ops.no_contact").replace("{name}", name))),
    }
}

/// At most this many candidates come back from a find.
const FIND_MAX: usize = 20;

/// Every session, of any age, here or on a paired machine, whose fields hold all the words of
/// the query, each with why it matched: one named exactly by the query first, then running
/// ones, then the most recently active. `<machine>/<words>` looks on that machine only.
pub fn find_sessions(query: &str) -> Vec<(Session, &'static str)> {
    let (host, q) = match crate::peer::split_address(query.trim()).ok().flatten() {
        Some((p, rest)) => (Some(p), rest),
        None => (None, query.trim().to_string()),
    };
    // nothing to look for: the recent ones, as the session list shows them
    let pool = if q.trim().is_empty() { discover::sessions() } else { discover::anywhere(&q, host.as_ref()) };
    let mut pool: Vec<Session> = pool.into_iter().filter(|s| host.as_ref().map(|p| s.host.as_ref().map(|h| h.id == p.id).unwrap_or(false)).unwrap_or(true)).collect();
    // a role named here for a session over there: its machine does not know the role, so it
    // did not send the session for these words
    for r in crate::about::roles() {
        let Some(h) = &r.host else { continue };
        if host.as_ref().map(|p| p.id != h.id).unwrap_or(false) || pool.iter().any(|s| s.id.eq_ignore_ascii_case(&r.session_id) && s.host.as_ref().map(|x| x.id == h.id).unwrap_or(false)) {
            continue;
        }
        pool.push(crate::peer::remote_target(&h.id, &h.name, &r.session_id, None, r.harness));
    }
    let book = crate::contacts::list();
    let ql = q.trim().to_lowercase();
    let exact = |s: &Session| {
        let host_id = s.host.as_ref().map(|h| h.id.as_str());
        !ql.is_empty()
            && (s.name.as_deref().map(|n| n.to_lowercase() == ql).unwrap_or(false)
                || book.iter().any(|c| c.name.to_lowercase() == ql && crate::contacts::names(c, &s.id, host_id)))
    };
    let out = discover::matching(&q, pool);
    // where whoever is asking is filed: the same work, on whichever machine, comes first
    let filing = crate::projects::load();
    let mine = caller().and_then(|c| discover::lookup(&c.id)).map(|s| filing.group_of(&s)).filter(|g| !g.name.is_empty()).map(|g| g.id);
    let mates = Mates::load();
    in_order(out, &exact, &|s| !mates.with(s).is_empty(), mine.as_deref(), &filing)
}

/// What a search found, in the order a sender reads it: one named exactly by the query, then
/// those in a team with whoever is asking (`mate`), then those filed in the same project as them
/// (`mine`), then those found by what they are called or where they are before those found
/// only by what they were asked, running ones, and the most recently active.
fn in_order(found: Vec<(Session, &'static str)>, exact: &dyn Fn(&Session) -> bool, mate: &dyn Fn(&Session) -> bool, mine: Option<&str>, filing: &crate::projects::Book) -> Vec<(Session, &'static str)> {
    let mut keyed: Vec<((bool, bool, bool), (Session, &'static str))> = found.into_iter().map(|(s, r)| ((exact(&s), mate(&s), mine.map(|id| filing.group_of(&s).id == id).unwrap_or(false)), (s, r))).collect();
    keyed.sort_by(|(ka, (a, ra)), (kb, (b, rb))| kb.cmp(ka).then((*ra == "asked").cmp(&(*rb == "asked"))).then(b.running.cmp(&a.running)).then(b.last_active.cmp(&a.last_active)));
    keyed.into_iter().map(|(_, x)| x).collect()
}

/// What `find_sessions` finds, as candidates for an agent: at most `FIND_MAX`, with how many matched.
pub fn find(query: &str) -> Value {
    let hook_on = hook::installed();
    let book = crate::about::View::load();
    let filing = crate::projects::load();
    let mut all = find_sessions(query);
    // the caller nearly always matches a search for its own work: it is not a candidate
    let me = caller().map(|c| c.id);
    let before = all.len();
    all.retain(|(s, _)| !(s.host.is_none() && me.as_deref().is_some_and(|id| s.id.eq_ignore_ascii_case(id))));
    let left_me_out = all.len() < before;
    let count = all.len();
    let mates = Mates::load();
    let out: Vec<Value> = all
        .iter()
        .take(FIND_MAX)
        .map(|(s, r)| {
            let mut v = with_reason(s, r, hook_on, &book, &filing);
            let words = discover::matched_words(query, s, &book, &filing);
            if !words.is_empty() {
                v["matched"] = Value::Object(words.into_iter().map(|(w, f)| (w, json!(f))).collect());
            }
            mates.tag(s, &mut v);
            v
        })
        .collect();
    let mut note = "Send only when exactly one candidate is the right one; otherwise ask the user or refine the query. Sessions of any age are searched; every word of the query must match, and `matched` says where each word was found (`reason` is the strongest of those). A session is also found by what it was asked lately (reason `asked`), so words for the work itself are worth trying when a name is not known. `about` says what a candidate is for and `active` how long ago it last did anything: one that has not been active for weeks has probably lost its context. `roles` are things a candidate answers for that have no session of their own (a scheduled task, a bot): write to that session about them.".to_string();
    if out.iter().any(|v| v.get("team").is_some()) {
        note.push_str(" `team` names the team(s) a candidate is in with you: the user put you together, and a message between you is delivered without their review window.");
    }
    if left_me_out {
        note.push_str(" You matched as well and are left out: every candidate is another session.");
    }
    if count > out.len() {
        note = format!("{count} sessions matched; these are the {} most relevant. Add a word to narrow it down. {note}", out.len());
    }
    let mut v = json!({ "query": query, "count": count, "candidates": out, "note": note });
    if count == 0 && !query.trim().is_empty() {
        let recent: Vec<Value> = recent_instead(query).iter().map(|s| with_reason_only(s, "recent", hook_on, &book, &filing)).collect();
        v["note"] = json!(format!("Nothing is called or described as \"{}\": no session, address-book name or role matches every word. `recent` lists the sessions most recently active{}; they are NOT matches, so do not send to one because it looks closest. Try other words (the project, what the work is about), or ask the user who handles this.", query.trim(), if recent.is_empty() { " (none)" } else { "" }));
        v["recent"] = json!(recent);
    }
    v
}

/// At most this many recent sessions stand in when a search finds nothing.
const RECENT_MAX: usize = 5;

/// When nothing matches: the sessions most recently active (on the machine the query named,
/// when it named one), those filed with the caller first, the caller itself left out.
pub fn recent_instead(query: &str) -> Vec<Session> {
    let host = crate::peer::split_address(query.trim()).ok().flatten().map(|(p, _)| p);
    let me = caller().map(|c| c.id);
    let projects = crate::projects::load();
    let all = discover::sessions();
    recent_of(all, host.as_ref().map(|p| p.id.as_str()), me.as_deref(), &|s| projects.group_of(s).id)
}

/// `recent_instead`, from what it looks at: every session, the machine asked for, the caller,
/// and where each session is filed.
fn recent_of(all: Vec<Session>, host: Option<&str>, me: Option<&str>, group: &dyn Fn(&Session) -> String) -> Vec<Session> {
    let is_me = |s: &Session| s.host.is_none() && me.map(|id| s.id.eq_ignore_ascii_case(id)).unwrap_or(false);
    let mine = all.iter().find(|s| is_me(s)).map(group);
    let mut list: Vec<Session> = all.into_iter().filter(|s| host.map(|p| s.host.as_ref().map(|h| h.id == p).unwrap_or(false)).unwrap_or(true)).filter(|s| !is_me(s)).collect();
    let with_me = |s: &Session| mine.as_ref().map(|g| &group(s) == g).unwrap_or(false);
    list.sort_by(|a, b| with_me(b).cmp(&with_me(a)).then(b.running.cmp(&a.running)).then(b.last_active.cmp(&a.last_active)));
    // bots that are always on would fill the list: two of a kind first, then whoever is next
    let mut taken: Vec<usize> = vec![];
    for (i, s) in list.iter().enumerate() {
        if taken.len() < RECENT_MAX && taken.iter().filter(|j| list[**j].harness == s.harness).count() < 2 {
            taken.push(i);
        }
    }
    for i in 0..list.len() {
        if taken.len() < RECENT_MAX && !taken.contains(&i) {
            taken.push(i);
        }
    }
    taken.sort();
    taken.into_iter().map(|i| list[i].clone()).collect()
}

/// Every session this machine has records of or a paired machine finds (any age), that matches.
pub fn search(query: &str) -> Value {
    let hook_on = hook::installed();
    let book = crate::about::View::load();
    let filing = crate::projects::load();
    // what each was asked lately, for the first screenful: enough to tell candidates apart
    let mates = Mates::load();
    let out: Vec<Value> = find_sessions(query)
        .iter()
        .enumerate()
        .map(|(i, (s, r))| {
            let mut v = if i < FIND_MAX { with_reason(s, r, hook_on, &book, &filing) } else { with_reason_only(s, r, hook_on, &book, &filing) };
            mates.tag(s, &mut v);
            v
        })
        .collect();
    json!({ "query": query, "count": out.len(), "sessions": out })
}

fn with_reason_only(s: &Session, reason: &str, hook_on: bool, book: &crate::about::View, filing: &crate::projects::Book) -> Value {
    let mut v = session_json_with(s, hook_on, book);
    v["reason"] = json!(reason);
    // where the user filed it, as the session list says it: a candidate found by its project's
    // name is shown under that name, not under its folder's
    v["group"] = json!(filing.group_of(s));
    // how long ago it last did anything, in words: a number of milliseconds does not stand out
    v["active"] = json!(crate::about::active_text(s.running, s.last_active, crate::model::now_ms()));
    v
}

/// A candidate: why it matched, and the last things it was asked (a session here with a
/// recent record; what an agent sees of them is cut down by `share::for_agents`).
fn with_reason(s: &Session, reason: &str, hook_on: bool, book: &crate::about::View, filing: &crate::projects::Book) -> Value {
    let mut v = with_reason_only(s, reason, hook_on, book, filing);
    if crate::lately::readable(s, crate::model::now_ms()) {
        let lines = crate::lately::shown(s);
        if !lines.is_empty() {
            v["lately"] = json!(lines);
        }
    }
    v
}

pub fn send_many(store: &Store, to: &[String], text: &str, urgency: &str, from: Option<(String, String)>) -> Result<Value> {
    send_many_opts(store, to, text, urgency, from, false, None)
}

/// `30m`, `2h`, `1d` → a wait; None → the urgency's default.
pub fn parse_deadline(s: Option<&str>) -> Result<Option<chrono::Duration>> {
    match s.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => store::parse_duration(s).map(Some).ok_or_else(|| anyhow!("{}", t("ops.bad_deadline").replace("{s}", s))),
    }
}

pub fn send_many_opts(store: &Store, to: &[String], text: &str, urgency: &str, from: Option<(String, String)>, allow_resume: bool, deadline: Option<&str>) -> Result<Value> {
    if to.is_empty() {
        return Err(anyhow!("`to` must name at least one session"));
    }
    let deadline = parse_deadline(deadline)?;
    let (from_id, from_name) = from.unwrap_or_else(caller_identity);
    let dispatch_id = send::new_id();
    let urgency = store::urgency_stored(urgency);
    let mut reports = vec![];
    let mut why = None;
    for who in to {
        let (target, how) = send::resolve_how(who)?;
        let rep = send::send(store, send::Request { to: target.clone(), from: from_id.clone(), from_name: from_name.clone(), text: text.to_string(), urgency: urgency.to_string(), dispatch_id: Some(dispatch_id.clone()), wait: true, allow_resume, deadline, review: true, quiet: false, channel: None })?;
        note_unrecognized(store, &rep.letter_id, &from_id, &mut why);
        let named = remember_match(who, &target, how);
        reports.push(json!({ "to": { "id": target.id, "short_id": target.short_id, "name": target.display_name(), "host": target.host, "address": target.address() }, "letter_id": rep.letter_id, "route": rep.route, "detail": rep.detail, "path": rep.path, "named": named }));
    }
    Ok(json!({ "dispatch_id": dispatch_id, "from": { "id": from_id, "name": from_name }, "recipients": reports }))
}

/// A recipient found by a fragment and not yet in the address book gets the words it was found
/// by as a provisional name, so the same words hit it directly next time. Returns the name.
pub fn remember_match(query: &str, target: &Session, how: send::Match) -> Option<Value> {
    if how != send::Match::Fragment || send::is_person(&target.id) {
        return None;
    }
    let (_, q) = crate::peer::split_address(query.trim()).ok().flatten().map(|(p, rest)| (Some(p), rest)).unwrap_or((None, query.trim().to_string()));
    if q.is_empty() || crate::contacts::for_session(&target.id, target.host.as_ref().map(|h| h.id.as_str())).is_some() {
        return None;
    }
    crate::contacts::set(&q, target, "auto", None, true).ok().map(|c| json!({ "name": c.name, "provisional": true, "note": t("ops.provisional_note").replace("{name}", &c.name) }))
}

/// Mark every queued copy past its deadline as not delivered. Returns how many changed.
pub fn reconcile(store: &Store, letters: &mut [store::Letter]) -> Result<usize> {
    let now = chrono::Local::now().naive_local();
    let mut n = 0;
    for l in letters.iter_mut() {
        if crate::review::expire(store, l, now)? {
            n += 1;
            continue;
        }
        // a quiet copy nobody read in time is put away: it was never something to deliver,
        // so it is not a failed delivery
        if l.overdue(now) && !l.wake {
            store.set_status(l, store::CANCELLED)?;
            store.append_run(&l.id, "deadline", "lapsed", "a quiet note nobody read in time")?;
            continue;
        }
        if l.overdue(now) {
            store.set_status(l, store::FAILED)?;
            store.append_run(&l.id, "deadline", "failed", &t("send.deadline_passed").replace("{t}", &store::time_text(l.deadline_at())))?;
            n += 1;
        }
    }
    Ok(n)
}

/// The copies `id` names: one copy (by id or prefix), or every copy of a dispatch (by its id).
fn copies_named(store: &Store, id: &str) -> Result<Vec<store::Letter>> {
    let all = store.list(None, false)?;
    if let Some(l) = all.iter().find(|l| l.id.starts_with(id)) {
        return Ok(vec![l.clone()]);
    }
    let copies: Vec<store::Letter> = all.into_iter().filter(|l| l.dispatch_id.starts_with(id)).collect();
    if copies.is_empty() {
        return Err(anyhow!("no message whose id starts with \"{id}\""));
    }
    Ok(copies)
}

/// Withdraw the still pending copies `id` names: nothing delivers them any more.
pub fn cancel(store: &Store, id: &str, by: &str) -> Result<Value> {
    let copies = copies_named(store, id)?;
    let mut done = vec![];
    for mut l in copies.iter().filter(|l| store::pending(&l.status) || l.status == store::HELD || l.status == store::REVIEW).cloned() {
        if l.status == store::REVIEW {
            crate::review::dequeue(store, &l.id);
            store.append_run(&l.id, "review", "withdrawn", by)?;
        }
        store.set_status(&mut l, store::CANCELLED)?;
        store.append_run(&l.id, "cancel", "by", by)?;
        if let Some(h) = &l.to_host {
            crate::peer::cancel(&crate::model::Host { id: h.clone(), name: l.to_host_name.clone().unwrap_or_default() }, &l.id);
        }
        done.push(json!({ "letter_id": l.id, "to": l.to, "to_name": l.to_name }));
    }
    if done.is_empty() {
        let status = copies.first().map(|l| crate::i18n::status_label(&l.status)).unwrap_or("");
        return Err(anyhow!("{}", t("ops.not_pending").replace("{status}", status)));
    }
    Ok(json!({ "cancelled": done.len(), "copies": done, "text": t("ops.cancelled").replace("{n}", &done.len().to_string()) }))
}

/// Try the still pending copies `id` names again now, each with a fresh deadline.
pub fn retry(store: &Store, id: &str) -> Result<Value> {
    let copies = copies_named(store, id)?;
    let mut reports = vec![];
    // a copy whose review ran out asks the user again; retrying never skips the review
    for mut l in copies.iter().filter(|l| l.status == store::CANCELLED && crate::review::state(&store.runs(&l.id)).map(|(s, _)| s == "expired").unwrap_or(false)).cloned() {
        let fresh = store::deadline_text(&store::now_text(), store::default_wait(&l.urgency));
        store.set_deadline(&mut l, &fresh)?;
        store.set_status(&mut l, store::REVIEW)?;
        store.append_run(&l.id, "review", "asked", "again")?;
        crate::review::enqueue(store, &l.id)?;
        reports.push(json!({ "letter_id": l.id, "to": l.to, "to_name": l.to_name, "route": "review", "detail": t("send.review"), "status": l.status }));
    }
    for mut l in copies.iter().filter(|l| store::pending(&l.status) || (l.status == store::HELD && l.from_host.is_some())).cloned() {
        // a letter held for approval: retrying it is the approval
        if l.status == store::HELD {
            store.set_status(&mut l, store::UNREAD)?;
            store.append_run(&l.id, "approve", "by", "user")?;
        }
        let fresh = store::deadline_text(&store::now_text(), store::default_wait(&l.urgency));
        store.set_deadline(&mut l, &fresh)?;
        let rep = send::redeliver(store, &mut l)?;
        reports.push(json!({ "letter_id": l.id, "to": l.to, "to_name": l.to_name, "route": rep.route, "detail": rep.detail, "status": l.status }));
    }
    if reports.is_empty() {
        let status = copies.first().map(|l| crate::i18n::status_label(&l.status)).unwrap_or("");
        return Err(anyhow!("{}", t("ops.not_pending").replace("{status}", status)));
    }
    Ok(json!({ "retried": reports.len(), "copies": reports, "text": t("ops.retried").replace("{n}", &reports.len().to_string()) }))
}

/// A delivery attempt that reached the session (so a retry could duplicate it).
fn was_handed(runs: &[store::Run]) -> bool {
    runs.iter().any(|r| matches!((r.action.as_str(), r.result.as_str()), ("inbox", "written") | ("codex", "queued") | ("grok", "sent") | ("antigravity", "sent") | ("hook", "handed") | ("peer", "inbox")))
}

/// Who a notice about an unanswered message is from: Dispatch itself, not a session.
pub const NOTICE_FROM: &str = "dispatch";
/// How long after a turn was first seen finished the sender is told nothing came back: a reply
/// written in the turn's last moments, or one still on its way from another machine, gets here first.
const UNANSWERED_AFTER_SECS: i64 = 45;
/// A notice is news only for a while: a message older than this, or a turn seen finished
/// longer ago than `UNANSWERED_STALE_SECS`, gets none. Without this the first round after an
/// update would write to every session that ever went unanswered.
const UNANSWERED_MAX_AGE_HOURS: i64 = 12;
const UNANSWERED_STALE_SECS: i64 = 30 * 60;

/// Tell a session that the session it wrote to finished its turn without replying. The sender
/// otherwise waits for an answer that is not coming, and tells its user so. The notice says
/// that, and how to go on; it does not carry what the other session said, which is that
/// session's own record. Once per message, to the sender's machine only (the copy that was
/// sent from here), and never about a notice itself. A person who sent from the app is told
/// by a notification instead (`watch`). Returns the notices sent.
///
/// The notice is quiet: it is left in the sender's inbox and starts no turn. A turn that ended
/// is often not an answer withheld: the other session may be waiting for its own user, or
/// working over several turns, and waking the sender for that costs it a whole turn in which
/// it can only go and ask its user.
pub fn notify_unanswered(store: &Store) -> Result<Vec<Value>> {
    notify_unanswered_after(store, UNANSWERED_AFTER_SECS)
}

fn notify_unanswered_after(store: &Store, after_secs: i64) -> Result<Vec<Value>> {
    notify_among(store, &store.list(None, false)?, after_secs)
}

fn notify_among(store: &Store, letters: &[store::Letter], after_secs: i64) -> Result<Vec<Value>> {
    let mut out = vec![];
    for c in letters {
        if !notice_due(store, c, after_secs)? {
            continue;
        }
        let target = match send::reply_target(&c.from) {
            Ok(s) if s.harness != crate::model::Harness::Human => s,
            _ => {
                store.append_run(&c.id, "notice", "skipped", "the sender is not a session here")?;
                continue;
            }
        };
        let text = unanswered_text(c, sender_reads_rounds(c));
        let rep = send::send(store, send::Request { to: target.clone(), from: NOTICE_FROM.into(), from_name: "Dispatch".into(), text, urgency: store::urgency_stored("normal").to_string(), dispatch_id: Some(c.dispatch_id.clone()), wait: false, allow_resume: false, deadline: None, review: false, quiet: true, channel: None })?;
        store.append_run(&c.id, "notice", "sent", &rep.letter_id)?;
        out.push(json!({ "about": c.id, "to": target.id, "letter_id": rep.letter_id, "route": rep.route }));
    }
    Ok(out)
}

/// Whether the session that sent `c` can read the latest rounds of the one it went to, by the
/// rules `dispatch_context` answers by (#52): only then is it told to go and read them. For a
/// session here that is decided here, without noting a read. A session on another machine is
/// that machine's to share; what this one knows of it is a team of the two that reads each
/// other's rounds.
fn sender_reads_rounds(c: &store::Letter) -> bool {
    let reader = crate::teams::member_key(None, &c.from);
    if let Some(host) = c.to_host.as_deref() {
        return !crate::teams::load().rounds_between(&reader, &crate::teams::member_key(Some(host), &c.to)).is_empty();
    }
    let Some(s) = discover::all_local().into_iter().find(|s| s.id.eq_ignore_ascii_case(&c.to)) else { return false };
    let party = crate::rules::Party::here(c.from_harness.as_deref());
    crate::share::level_toward(&s, Some(&reader), &party).0 == "rounds"
}

/// The notice that `c` went unanswered: how the sender can find out what happened depends on
/// whether it can read the other session's rounds and where that session is.
fn unanswered_text(c: &store::Letter, readable: bool) -> String {
    let host = c.to_host_name.as_deref().or(c.to_host.as_deref());
    let address = match host {
        Some(h) => format!("{h}/{}", c.to),
        None => c.to.clone(),
    };
    let key = match (readable, host.is_some()) {
        (true, _) => "notice.unanswered_readable",
        (false, true) => "notice.unanswered_elsewhere",
        (false, false) => "notice.unanswered",
    };
    let look = match host {
        Some(h) => t("notice.look_elsewhere").replace("{host}", h),
        None => t("notice.look_here").to_string(),
    };
    t(key).replace("{to}", &c.to_name).replace("{id}", &short_id(&c.id)).replace("{address}", &address).replace("{host}", host.unwrap_or("")).replace("{look}", &look)
}

/// Tell the sessions that wrote these copies that the user opened their recipient and it still
/// has not taken them: a Claude app session that is not running starts a turn only once someone
/// types in it. Without this the sender keeps telling its user to open a session the user
/// already opened. Quiet (it starts no turn), once per message, and only to a sender on this
/// machine (one elsewhere sees it in the copy's stage). Returns the notices sent.
pub fn notify_opened(store: &Store, letter_ids: &[String]) -> Result<usize> {
    let mut n = 0;
    for c in store.list(None, false)?.iter().filter(|l| letter_ids.iter().any(|i| i.eq_ignore_ascii_case(&l.id))) {
        if !store::pending(&c.status) || c.from_host.is_some() || c.from == NOTICE_FROM || send::is_person(&c.from) {
            continue;
        }
        if store.runs(&c.id).iter().any(|r| r.action == "notice" && r.result == "opened") {
            continue;
        }
        let target = match send::reply_target(&c.from) {
            Ok(s) if s.harness != crate::model::Harness::Human => s,
            _ => continue,
        };
        let text = t("notice.opened_untaken").replace("{to}", &c.to_name).replace("{id}", &short_id(&c.id)).replace("{t}", short_time(&store::time_text(c.deadline_at())));
        let rep = send::send(store, send::Request { to: target, from: NOTICE_FROM.into(), from_name: "Dispatch".into(), text, urgency: store::urgency_stored("normal").to_string(), dispatch_id: Some(c.dispatch_id.clone()), wait: false, allow_resume: false, deadline: None, review: false, quiet: true, channel: None })?;
        store.append_run(&c.id, "notice", "opened", &rep.letter_id)?;
        n += 1;
    }
    Ok(n)
}

/// Whether the session that sent this copy is owed a notice now: it was sent from here by a
/// session (not a person, not Dispatch itself), the turn it started was seen finished at least
/// `after_secs` ago, nothing came back, and no notice was sent or ruled out before.
fn notice_due(store: &Store, c: &store::Letter, after_secs: i64) -> Result<bool> {
    if c.status == store::REPLIED || c.from_host.is_some() || c.from == NOTICE_FROM || send::is_person(&c.from) {
        return Ok(false);
    }
    // old history is not news
    let created = store::parse_time(&c.created);
    if created.map(|at| chrono::Local::now().naive_local() - at > chrono::Duration::hours(UNANSWERED_MAX_AGE_HOURS)).unwrap_or(true) {
        return Ok(false);
    }
    if stage_of(store, c).0 != "finished" {
        return Ok(false);
    }
    let runs = store.runs(&c.id);
    if runs.iter().any(|r| r.action == "notice" && r.result != "opened") {
        return Ok(false);
    }
    // when it was first seen finished: `stage_of` writes that down for a copy on this machine;
    // for one on another machine it is written down now
    let Some(seen) = runs.iter().find(|r| r.action == "receipt" && r.result == "completed") else {
        store.append_run(&c.id, "receipt", "completed", "there")?;
        return Ok(after_secs <= 0);
    };
    let age = chrono::DateTime::parse_from_rfc3339(&seen.at).ok().map(|at| (chrono::Local::now().fixed_offset() - at).num_seconds()).unwrap_or(0);
    if age < after_secs {
        return Ok(false);
    }
    if age > UNANSWERED_STALE_SECS {
        store.append_run(&c.id, "notice", "skipped", "finished long ago")?;
        return Ok(false);
    }
    // an answer that came as its own letter counts, whatever this copy's status says
    if store.copies(&c.dispatch_id)?.iter().any(|r| r.id != c.id && r.from == c.to && r.to == c.from) {
        store.append_run(&c.id, "notice", "skipped", "it was answered")?;
        return Ok(false);
    }
    Ok(true)
}

fn last_run_age_secs(runs: &[store::Run]) -> i64 {
    runs.last().and_then(|r| chrono::DateTime::parse_from_rfc3339(&r.at).ok()).map(|at| (chrono::Local::now().fixed_offset() - at).num_seconds()).unwrap_or(i64::MAX)
}

/// The postman's round: expire overdue copies, and deliver queued copies whose route is open now
/// (the session came back, the daemon loaded the thread, the gateway answers). Copies marked not
/// delivered are left for a person to retry; a copy is not tried again within five minutes.
pub fn sweep(store: &Store) -> Result<Value> {
    let _ = crate::peer::mirror(store);
    let mut letters = store.list(None, false)?;
    let failed = reconcile(store, &mut letters)?;
    // sessions whose message was worked on and not answered are told so (the list is already read)
    let _ = notify_among(store, &letters, UNANSWERED_AFTER_SECS);
    // (a quiet copy is not delivered: it waits for its session to speak)
    let queued: Vec<&store::Letter> = letters.iter().filter(|l| l.status == store::UNREAD && l.wake).collect();
    let mut retried = vec![];
    if !queued.is_empty() {
        let all = discover::sessions();
        let hook_on = hook::installed();
        for l in queued {
            let Some(s) = all.iter().find(|s| s.id.eq_ignore_ascii_case(&l.to)) else { continue };
            if reach::decide(s, hook_on).level != reach::Level::Now {
                continue;
            }
            let runs = store.runs(&l.id);
            // not again within five minutes, unless the session was just opened for this message
            let just_opened = runs.last().map(|r| r.action == "wake").unwrap_or(false);
            if was_handed(&runs) || (last_run_age_secs(&runs) < 300 && !just_opened) {
                continue;
            }
            let mut l = l.clone();
            store.append_run(&l.id, "retry", "started", "sweep")?;
            let rep = send::deliver(store, s, &mut l, true, false)?;
            retried.push(json!({ "letter_id": l.id, "to": l.to, "to_name": l.to_name, "route": rep.route, "detail": rep.detail }));
        }
    }
    Ok(json!({ "failed": failed, "retried": retried }))
}

pub fn inbox(store: &Store, session: Option<&str>, all: bool) -> Result<Value> {
    let sid = match session {
        Some(s) => send::resolve(s)?.id,
        None => caller().map(|c| c.id).ok_or_else(|| anyhow!("no session given and the caller is not a Claude Code or Codex session"))?,
    };
    // a message still held for the user's review has not been sent: its recipient does not see it
    let mut letters: Vec<store::Letter> = store.list(Some(&sid), !all)?.into_iter().filter(|l| l.status != store::REVIEW).collect();
    // nor is a channel post its team does not push unread: it is in the channel (`dispatch_channel`)
    if !all {
        letters = crate::channel::without_held_back(letters);
    }
    let rows: Vec<Value> = letters
        .iter()
        .map(|l| json!({ "id": l.id, "short_id": short_id(&l.id), "dispatch_id": l.dispatch_id, "from": l.from, "from_name": l.from_name, "from_host_name": l.from_host_name, "status": l.status, "created": l.created, "urgency": l.urgency, "body": l.body, "path": l.path, "can_reply": send::can_reply(l), "review": mark_json(l), "users_word": send::users_word(l), "channel": l.channel }))
        .collect();
    Ok(json!({ "session_id": sid, "unread_only": !all, "count": rows.len(), "messages": rows }))
}

pub fn reply(store: &Store, id: &str, text: &str) -> Result<Value> {
    let mut orig = store.find(id)?.ok_or_else(|| anyhow!("no message whose id starts with \"{id}\""))?;
    // A session id (Claude, Codex) or a bot id (Grok) can be answered; "cli", "app" and names cannot.
    // A sender on another machine is answered there: that machine resolves the id.
    // A person who wrote from the app or the command line gets the reply in the feed.
    let target = match &orig.from_host {
        Some(h) => {
            let harness = if send::is_person(&orig.from) { crate::model::Harness::Human } else { send::harness_of(orig.from_harness.as_deref()) };
            let host_name = orig.from_host_name.as_deref().unwrap_or("");
            // a bot that signed with its name (issue #54) is answered at the id of the bot of
            // that name there: its machine's Grok Bot knows bots only by id (issue #55)
            let id = if harness == crate::model::Harness::Grok && !is_uuid(&orig.from) {
                let peer = crate::peer::find_peer(h).ok().flatten();
                let bots = send::bots_called(&orig.from, crate::peer::remote_find(&orig.from, peer.as_ref()));
                match bots.len() {
                    1 => bots[0].id.clone(),
                    0 => return Err(anyhow!("{}", crate::i18n::fill(t("reply.no_bot_there"), &[("from", &orig.from), ("host", host_name)]))),
                    n => return Err(anyhow!("{}", crate::i18n::fill(t("reply.several_bots_there"), &[("from", &orig.from), ("host", host_name), ("n", &n.to_string())]))),
                }
            } else {
                orig.from.clone()
            };
            crate::peer::remote_target(h, host_name, &id, Some(orig.from_name.clone()), harness)
        }
        None => send::reply_target(&orig.from)?,
    };
    let rep = send::send(store, send::Request { to: target.clone(), from: orig.to.clone(), from_name: orig.to_name.clone(), text: text.to_string(), urgency: orig.urgency.clone(), dispatch_id: Some(orig.dispatch_id.clone()), wait: true, allow_resume: false, deadline: None, review: false, quiet: false, channel: None })?;
    // a reply that could not go is no answer: the message stays as it was, and says so
    if rep.route == "failed" {
        store.append_run(&orig.id, "reply", "failed", &rep.letter_id)?;
        return Ok(json!({ "replied_to": orig.id, "replied": false, "to": { "id": target.id, "name": target.display_name() }, "letter_id": rep.letter_id, "route": rep.route, "detail": format!("{} {}", t("reply.not_delivered"), rep.detail) }));
    }
    store.set_status(&mut orig, store::REPLIED)?;
    // "sent" when it reached the sender, "queued" when it waits to (the reply's own status says when it does)
    store.append_run(&orig.id, "reply", if rep.route == "stored" { "queued" } else { "sent" }, &rep.letter_id)?;
    Ok(json!({ "replied_to": orig.id, "replied": true, "to": { "id": target.id, "name": target.display_name() }, "letter_id": rep.letter_id, "route": rep.route, "detail": rep.detail }))
}

/// A reply from the command line or MCP: as `reply`, except that a message written to the
/// person is answered only in the app. A reply goes out as the one the message was for, so
/// answering a message to the person from outside the app would speak as the person.
pub fn reply_as_agent(store: &Store, id: &str, text: &str) -> Result<Value> {
    let orig = store.find(id)?.ok_or_else(|| anyhow!("no message whose id starts with \"{id}\""))?;
    if orig.to.eq_ignore_ascii_case("app") {
        return Err(anyhow!("{}", t("reply.person_only_in_app")));
    }
    if !may_reply(caller().map(|c| c.id).as_deref(), &orig) {
        return Err(anyhow!("{}", t("reply.not_yours").replace("{to}", &orig.to_name)));
    }
    reply(store, &orig.id, text)
}

/// A reply speaks as the one the message was for, skips review and wakes the sender, so a
/// session Dispatch recognizes answers only the messages written to it. Run where no session
/// is recognized (a terminal), it is answered as before.
fn may_reply(caller: Option<&str>, orig: &store::Letter) -> bool {
    match caller {
        // a copy written to a bot's name is that bot's when the name is its own here
        Some(me) => me.eq_ignore_ascii_case(&orig.to) || (!is_uuid(&orig.to) && send::reply_target(&orig.to).map(|s| s.id.eq_ignore_ascii_case(me)).unwrap_or(false)),
        None => true,
    }
}

/// `claude` / `codex` / `grok` / `human` as the label a person reads; None for anything else.
fn harness_label(code: Option<&str>) -> Option<&'static str> {
    use crate::model::Harness;
    Some(
        match code? {
            "claude" => Harness::Claude,
            "codex" => Harness::Codex,
            "grok" => Harness::Grok,
            "antigravity" => Harness::Antigravity,
            "human" => Harness::Human,
            _ => return None,
        }
        .label(),
    )
}

/// The sender's harness: what the copy recorded, else what discovery says about the id now.
fn sender_label(c: &store::Letter) -> Option<&'static str> {
    harness_label(c.from_harness.as_deref()).or_else(|| harness_label(send::sender_harness(&c.from)))
}

/// The stage of a copy from its status alone: (i18n key, kind).
fn stage_by_status(status: &str) -> (&'static str, &'static str) {
    match status {
        store::REPLIED => ("stage.replied", "replied"),
        store::READ_BY_HOOK => ("stage.delivered_hook", "delivered"),
        store::DELIVERED_INBOX | store::DELIVERED_GROK | store::DELIVERED_FEED => ("stage.delivered", "delivered"),
        store::DELIVERED_CODEX => ("stage.queued_codex", "delivered"),
        store::FAILED => ("stage.failed", "failed"),
        store::CANCELLED => ("stage.cancelled", "cancelled"),
        store::HELD => ("stage.held", "held"),
        store::REVIEW => ("stage.review_asked", "review"),
        _ => ("stage.queued", "queued"),
    }
}

const STAGE_KEYS: [&str; 29] = ["stage.wait_type", "stage.wait_type_opened", "stage.stopped", "stage.wait_open_codex", "stage.woken", "stage.review_asked", "stage.review_no_app", "stage.review_shown", "stage.review_closed", "stage.review_declined", "stage.review_expired", "stage.held", "stage.held_there", "stage.replied", "stage.finished", "stage.working", "stage.queued_after_turn", "stage.delivered_hook", "stage.delivered", "stage.queued_codex", "stage.failed", "stage.cancelled", "stage.queued", "stage.queued_until", "stage.wait_open", "stage.wait_turn_end", "stage.wait_speak", "stage.wait_codex", "stage.wait_peer"];

/// Why a pending copy waits, from the recipient's state right now: the session is closed, busy
/// (the hook hands it over when the turn ends), idle (its next turn), a Codex thread not on the
/// daemon, or a machine that is off.
fn waiting_key(c: &store::Letter) -> &'static str {
    if c.to_host.is_some() {
        return "stage.wait_peer";
    }
    let Some(s) = discover::local().into_iter().find(|s| s.id.eq_ignore_ascii_case(&c.to)) else { return "stage.wait_open" };
    match s.harness {
        crate::model::Harness::Codex => {
            if s.running && s.status.as_deref() == Some("loaded") {
                "stage.queued_until"
            } else {
                "stage.wait_codex"
            }
        }
        crate::model::Harness::Claude => {
            if crate::wake::needs_turn(&s) {
                "stage.wait_type"
            } else if !s.running {
                "stage.wait_open"
            } else if matches!(s.status.as_deref(), Some("busy") | Some("running")) {
                "stage.wait_turn_end"
            } else {
                "stage.wait_speak"
            }
        }
        _ => "stage.queued_until",
    }
}

/// The coarse state of a copy (`kind`: queued, delivered, working, replied, failed, cancelled) and
/// the i18n key of its stage text, from the store's status and, after a direct delivery here, the
/// transcript's receipt. A copy on another machine shows what that machine last said about it.
pub fn stage_of(store: &Store, c: &store::Letter) -> (String, String) {
    // held here for the user's review, wherever it is going: nothing has left this machine
    if c.status == store::REVIEW {
        return ("review".into(), crate::review::waiting_stage(store, &store.runs(&c.id)).into());
    }
    if c.status == store::CANCELLED {
        match crate::review::state(&store.runs(&c.id)).map(|(s, _)| s).as_deref() {
            Some("declined") => return ("cancelled".into(), "stage.review_declined".into()),
            Some("expired") => return ("failed".into(), "stage.review_expired".into()),
            _ => {}
        }
    }
    if c.to_host.is_some() {
        // held over there: waiting for a person on that machine, nothing to approve here
        if c.status == store::HELD {
            return ("queued".into(), "stage.held_there".into());
        }
        if let Some(remote) = crate::peer::remote_stage(&c.id) {
            if remote.0 == "held" {
                return ("queued".into(), "stage.held_there".into());
            }
            // between machines a finished turn still travels as `replied` with this stage, so
            // that a machine on an older version can read it: here it is told apart again
            if remote.1 == "stage.finished" {
                return ("finished".into(), remote.1);
            }
            return remote;
        }
        let (key, kind) = stage_by_status(&c.status);
        let key = if kind == "queued" { waiting_key(c) } else { key };
        return (kind.into(), key.into());
    }
    // answered: nothing in a transcript can change that
    if c.status == store::REPLIED {
        return ("replied".into(), "stage.replied".into());
    }
    let runs = store.runs(&c.id);
    let delivered_inbox = runs.iter().any(|r| r.action == "inbox" && r.result == "written");
    let queued_codex = runs.iter().any(|r| r.action == "codex" && r.result == "queued");
    // a message to a Grok bot stands as delivered until the bot replies through Dispatch: its
    // conversation is the user's private record and is not read to see whether it answered
    let sent_antigravity = runs.iter().any(|r| r.action == "antigravity" && r.result == "sent");
    // a turn seen finished stays finished: it is written down once and never looked up again
    let finished = runs.iter().any(|r| r.action == "receipt" && r.result == "completed");
    let receipt = if finished {
        Some(claude::Receipt::Completed { turn_id: String::new() })
    } else if delivered_inbox {
        claude::receipt(&c.to, None, &c.id).ok()
    } else if queued_codex {
        Some(match crate::wake::codex_receipt(store, c, &runs) {
            crate::codex::Receipt::Completed => claude::Receipt::Completed { turn_id: String::new() },
            // it arrived and its turn was cut short: not being worked on, and not a turn that
            // ended by itself with nothing to say
            crate::codex::Receipt::Stopped => return ("delivered".into(), "stage.stopped".into()),
            crate::codex::Receipt::Started => claude::Receipt::Started,
            crate::codex::Receipt::Queued => claude::Receipt::Queued,
            crate::codex::Receipt::NotFound => claude::Receipt::NotFound,
        })
    } else if sent_antigravity {
        Some(match crate::antigravity::receipt(&c.to, &format!("id {}", short_id(&c.id))) {
            crate::antigravity::Receipt::Answered => claude::Receipt::Completed { turn_id: String::new() },
            crate::antigravity::Receipt::Working => claude::Receipt::Started,
            // handed to the app while a turn was running: it is next in line
            crate::antigravity::Receipt::NotFound => claude::Receipt::Queued,
            crate::antigravity::Receipt::Delivered => claude::Receipt::NotFound,
        })
    } else {
        None
    };
    if !finished && matches!(receipt, Some(claude::Receipt::Completed { .. })) {
        let _ = store.append_run(&c.id, "receipt", "completed", "");
    }
    let (key, kind) = match (&receipt, c.status.as_str()) {
        (_, store::REPLIED) => ("stage.replied", "replied"),
        // the turn is over and nothing came back: not an answer, and the sender is told so
        (Some(claude::Receipt::Completed { .. }), _) => ("stage.finished", "finished"),
        (Some(claude::Receipt::Started), _) => ("stage.working", "working"),
        (Some(claude::Receipt::Queued), _) => ("stage.queued_after_turn", "delivered"),
        _ => stage_by_status(&c.status),
    };
    // in Codex's queue and untaken: nobody has the thread open (said once it is clear, after a while)
    let woken = crate::wake::woken(&runs);
    let key = if queued_codex && matches!(receipt, Some(claude::Receipt::NotFound)) && crate::wake::codex_left_alone(c, &runs) {
        if woken { "stage.woken" } else { "stage.wait_open_codex" }
    } else {
        key
    };
    let key = if kind == "queued" {
        match waiting_key(c) {
            "stage.wait_open" if woken => "stage.woken",
            // the sender can say the user already tried: opening it was not enough
            "stage.wait_type" if crate::wake::opened_by_user(&runs) => "stage.wait_type_opened",
            k => k,
        }
    } else {
        key
    };
    (kind.into(), key.into())
}

/// One recipient copy with its stage (see `stage_of`), the machines involved, and its run log.
/// The review mark as a reader gets it: its state, when, and the sentence the recipient is
/// shown. Null when the message has none that holds (`send::mark_text`).
fn mark_json(l: &store::Letter) -> Value {
    match (l.review.as_ref(), send::mark_text(l)) {
        (Some(m), Some(text)) => json!({ "state": m.state, "at": m.at, "text": text }),
        _ => Value::Null,
    }
}

fn copy_json(store: &Store, c: &store::Letter, with_runs: bool) -> Value {
    let (kind, key) = stage_of(store, c);
    let deadline = store::time_text(c.deadline_at());
    let stage = if kind == "queued" {
        t(if STAGE_KEYS.contains(&key.as_str()) { &key } else { "stage.queued_until" }).replace("{t}", short_time(&deadline))
    } else if STAGE_KEYS.contains(&key.as_str()) {
        t(&key).to_string()
    } else {
        crate::i18n::status_label(&c.status).to_string()
    };
    let mut v = json!({ "letter_id": c.id, "short_id": short_id(&c.id), "from": c.from, "from_name": c.from_name, "from_harness": sender_label(c), "from_host_name": c.from_host_name, "to": c.to, "to_name": c.to_name, "to_harness": harness_label(c.to_harness.as_deref()), "to_host": c.to_host, "to_host_name": c.to_host_name, "status": c.status, "stage": stage, "kind": kind, "created": c.created, "deadline": deadline, "path": c.path, "body": c.body });
    let runs = store.runs(&c.id);
    if let Some(r) = crate::review::summary(store, &runs) {
        v["review"] = r;
    }
    // what the recipient is told about the user's review of it
    let mark = mark_json(c);
    if !mark.is_null() {
        v["mark"] = mark;
    }
    if let Some(ch) = &c.channel {
        v["channel"] = json!(ch);
    }
    // what its deadline does to it
    if store::pending(&c.status) {
        v["after_deadline"] = json!(t(if c.wake { "status.after_deadline" } else { "status.after_deadline_quiet" }));
    }
    if with_runs {
        v["runs"] = json!(runs);
    }
    v
}

/// `2026-11-08 16:30` → `16:30` today, `11-08 16:30` otherwise.
fn short_time(t: &str) -> &str {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    if t.starts_with(&today) {
        t.get(11..).unwrap_or(t)
    } else {
        t.get(5..).unwrap_or(t)
    }
}

/// Where a message stands: its copies, each with a stage read from the store and the transcript.
pub fn status(store: &Store, id: &str) -> Result<Value> {
    let _ = crate::peer::mirror(store);
    let l = store.find(id)?.ok_or_else(|| anyhow!("no message whose id starts with \"{id}\""))?;
    let mut copies = store.copies(&l.dispatch_id)?;
    reconcile(store, &mut copies)?;
    let rows: Vec<Value> = copies.iter().map(|c| copy_json(store, c, true)).collect();
    Ok(json!({ "dispatch_id": l.dispatch_id, "copies": rows }))
}

/// `status` as an agent following its own message reads it. The store's own status word goes:
/// it lags behind `kind` and `stage`, which say where a copy is. Unless `body`, so does the text
/// it wrote, which it would get again on every look: the first line and its length stand in
/// (replies keep theirs: they are what it waits for). Its own copies are those from `me` (the
/// caller), or, with no caller, from whoever wrote the first copy of the dispatch.
pub fn for_sender(v: &mut Value, me: Option<&str>, body: bool) {
    if let Some(copies) = v["copies"].as_array_mut() {
        for c in copies.iter_mut() {
            if let Some(o) = c.as_object_mut() {
                o.remove("status");
            }
        }
    }
    if !body {
        brief_bodies(v, me);
    }
}

fn brief_bodies(v: &mut Value, me: Option<&str>) {
    let Some(copies) = v["copies"].as_array_mut() else { return };
    let author = me.map(str::to_lowercase).or_else(|| {
        copies.iter().min_by(|a, b| a["created"].as_str().cmp(&b["created"].as_str())).and_then(|c| c["from"].as_str()).map(str::to_lowercase)
    });
    let Some(author) = author else { return };
    for c in copies.iter_mut() {
        if c["from"].as_str().map(str::to_lowercase).as_deref() != Some(author.as_str()) {
            continue;
        }
        let Some(body) = c.get("body").and_then(|b| b.as_str()).map(str::to_string) else { continue };
        let first = body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
        let title: String = if first.chars().count() > 80 { format!("{}…", first.chars().take(80).collect::<String>()) } else { first.to_string() };
        let o = c.as_object_mut().expect("a copy is an object");
        o.remove("body");
        o.insert("title".into(), json!(title));
        o.insert("body_chars".into(), json!(body.chars().count()));
    }
}

/// `status`, waiting up to `wait_secs` (at most two minutes) for any copy to move on: its kind,
/// stage or review step. Returns at once when nothing waits (all delivered, replied, failed,
/// cancelled) or when `wait_secs` is 0. `changed` says whether something moved.
pub fn status_wait(store: &Store, id: &str, wait_secs: u64) -> Result<Value> {
    let first = status(store, id)?;
    let key = |v: &Value| -> Vec<String> {
        v["copies"].as_array().into_iter().flatten().map(|c| format!("{}|{}|{}", c["kind"], c["stage"], c["review"]["state"])).collect()
    };
    let settled = |v: &Value| v["copies"].as_array().into_iter().flatten().all(|c| matches!(c["kind"].as_str(), Some("replied" | "finished" | "failed" | "cancelled")));
    let wait = std::time::Duration::from_secs(wait_secs.min(120));
    if wait.is_zero() || settled(&first) {
        let mut v = first;
        v["changed"] = json!(false);
        return Ok(v);
    }
    let start = std::time::Instant::now();
    let before = key(&first);
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let now = status(store, id)?;
        if key(&now) != before || start.elapsed() >= wait {
            let mut v = now;
            v["changed"] = json!(key(&v) != before);
            v["waited_secs"] = json!(start.elapsed().as_secs());
            return Ok(v);
        }
    }
}

/// The feed: every dispatch (one message, its recipients), newest first.
pub fn feed(store: &Store, limit: usize) -> Result<Value> {
    let _ = crate::peer::mirror(store);
    let mut letters = store.list(None, false)?;
    reconcile(store, &mut letters)?;
    let mut order: Vec<String> = vec![];
    let mut groups: std::collections::HashMap<String, Vec<&store::Letter>> = std::collections::HashMap::new();
    for l in &letters {
        let g = groups.entry(l.dispatch_id.clone()).or_default();
        if g.is_empty() {
            order.push(l.dispatch_id.clone());
        }
        g.push(l);
    }
    let mut out = vec![];
    for did in order.into_iter().take(limit) {
        let mut copies: Vec<&store::Letter> = groups[&did].clone();
        copies.sort_by(|a, b| a.created.cmp(&b.created).then(a.path.cmp(&b.path)));
        // The oldest copy is the sender's; the copies it sent are the recipients, the rest are replies
        // (a reply shares the dispatch id and goes back to the sender). A session that writes to
        // itself has one recipient copy with from == to; any later copy like it is its reply.
        let first = copies[0];
        let sender = first.from.clone();
        let mut sent: Vec<&store::Letter> = vec![];
        let mut replies: Vec<&store::Letter> = vec![];
        for c in &copies {
            if c.from == sender && (c.to != sender || !sent.iter().any(|s| s.to == c.to)) {
                sent.push(c);
            } else {
                replies.push(c);
            }
        }
        // a session that got two copies (through two machines) is one recipient
        let sent: Vec<&store::Letter> = store::per_recipient(sent).into_iter().map(|(c, _)| c).collect();
        let recipients: Vec<Value> = sent
            .iter()
            .map(|c| {
                let mut v = copy_json(store, c, false);
                if let Some(r) = replies.iter().find(|r| r.from == c.to) {
                    v["reply"] = json!({ "letter_id": r.id, "body": r.body, "created": r.created, "status": r.status });
                    if v["kind"] != "replied" {
                        v["kind"] = json!("replied");
                        v["stage"] = json!(t("stage.replied"));
                    }
                }
                v
            })
            .collect();
        // a copy kept quiet by a limit (`limits`): the app tells the user once
        let limited = copies.iter().find(|c| !c.wake && store.runs(&c.id).iter().any(|r| r.action == "wake" && r.result == "capped")).map(|c| {
            let kind = store.runs(&c.id).iter().rev().find(|r| r.action == "wake" && r.result == "capped").map(|r| if r.detail.starts_with("hourly") { "hourly" } else { "exchange" }).unwrap_or("exchange");
            json!({ "kind": kind, "from": c.from, "from_name": c.from_name, "to": c.to, "to_name": c.to_name })
        });
        out.push(json!({ "dispatch_id": did, "from": sender, "from_name": first.from_name, "from_harness": sender_label(first), "from_host_name": first.from_host_name, "created": first.created, "urgency": first.urgency, "text": first.body, "recipients": recipients, "limited": limited }));
    }
    Ok(json!({ "count": out.len(), "dispatches": out }))
}

/// One side of a conversation: a session (here or on a paired machine), the person at the app or
/// the command line (on any machine: one person), or a process that did not say who it is.
fn party_of(id: &str, stored_name: &str, harness: Option<&str>, host: Option<(&str, &str)>, index: &std::collections::HashMap<String, Session>, book: &[crate::contacts::Contact]) -> (String, Value) {
    if id == "app" {
        let me = crate::contacts::me();
        return ("you".into(), json!({ "key": "you", "id": id, "name": me.name.unwrap_or_else(|| t("party.you").to_string()), "app_name": null, "harness": crate::model::Harness::Human.label(), "host_id": null, "host_name": null, "person": true, "address": null, "running": false, "status": null, "cwd_short": null, "avatar": me.avatar, "contact": null, "about": null }));
    }
    // the command line or an MCP caller that no session was recognized behind: a person typing
    // or an agent, Dispatch cannot tell, so it is never shown as the person
    if id == "cli" || id == "mcp" {
        let key = format!("unknown|{id}");
        let name = t(if id == "cli" { "party.cli" } else { "party.mcp" });
        return (key.clone(), json!({ "key": key, "id": id, "name": name, "app_name": null, "harness": null, "host_id": null, "host_name": null, "person": false, "unknown": true, "address": null, "running": false, "status": null, "cwd_short": null, "avatar": null, "contact": null, "about": null }));
    }
    let host_id = host.map(|h| h.0).unwrap_or("");
    let key = format!("{host_id}|{}", id.to_lowercase());
    let s = index.get(&key);
    // a name a command line gave itself, with no session of that id behind it: shown as the claim it is
    if s.is_none() && !crate::send::recognized_sender(id) {
        let name = t("party.claimed").replace("{name}", stored_name);
        return (key.clone(), json!({ "key": key, "id": id, "name": name, "app_name": null, "harness": null, "host_id": host.map(|h| h.0), "host_name": host.map(|h| h.1), "person": false, "unknown": true, "address": null, "running": false, "status": null, "cwd_short": null, "avatar": null, "contact": null, "about": null }));
    }
    let name = s.map(|s| s.display_name()).unwrap_or_else(|| stored_name.to_string());
    let harness = s.map(|s| s.harness.label()).or_else(|| harness_label(harness));
    let address = if id == "mcp" { None } else { Some(match host { Some((h, _)) => format!("{h}/{id}"), None => id.to_string() }) };
    let contact = book.iter().find(|c| c.session_id.eq_ignore_ascii_case(id) && c.host.as_ref().map(|h| h.id.as_str()) == host.map(|h| h.0));
    let v = json!({
        "key": key,
        "id": id,
        "name": name,
        "app_name": s.and_then(|s| s.app_name.clone().or_else(|| s.name.clone())),
        "harness": harness,
        "host_id": host.map(|h| h.0),
        "host_name": host.map(|h| h.1),
        "person": false,
        "address": address,
        "running": s.map(|s| s.running).unwrap_or(false),
        "status": s.and_then(|s| s.status.clone()),
        "cwd_short": s.and_then(|s| s.cwd.as_deref().map(short_cwd)),
        "avatar": contact.and_then(|c| c.avatar.clone()),
        "contact": contact.filter(|c| !c.provisional).map(|c| c.name.clone()),
        "about": contact.and_then(|c| c.description.clone()),
    });
    (key, v)
}

/// What a message is about, in a few words: its first line when the sender gave it a subject
/// (a short line of its own), else the start of its first sentence. For the feed's rows.
pub fn title_of(body: &str) -> String {
    const MAX: usize = 38;
    let first = body.lines().map(|l| l.trim().trim_start_matches(['#', '*', '>', '-', ' ']).trim_end_matches(['*', '#', ' ']).trim()).find(|l| !l.is_empty()).unwrap_or("");
    let chars: Vec<char> = first.chars().collect();
    let mut end = chars.len();
    for (i, c) in chars.iter().enumerate() {
        let stop = matches!(c, '。' | '！' | '？' | '!' | '?' | '；' | ';') || (*c == '.' && chars.get(i + 1).map(|n| n.is_whitespace()).unwrap_or(true));
        if stop && i > 0 {
            end = i;
            break;
        }
    }
    if end > MAX {
        chars[..MAX].iter().collect::<String>().trim_end().to_string() + "…"
    } else {
        chars[..end].iter().collect()
    }
}

/// A message with its subject as its first line. The subject is part of what is sent: the
/// recipient reads it like an email's, and the feed shows it as the row's title.
pub fn with_title(title: Option<&str>, text: &str) -> String {
    match title.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) if !text.trim_start().starts_with(t) => format!("{t}\n\n{}", text.trim_start()),
        _ => text.to_string(),
    }
}

/// When a copy came to be on this machine's clock: its first run (written here, or received),
/// else its `created` read as local time.
fn happened_at(store: &Store, l: &store::Letter) -> chrono::DateTime<chrono::Local> {
    store
        .runs(&l.id)
        .first()
        .and_then(|r| chrono::DateTime::parse_from_rfc3339(&r.at).ok())
        .map(|t| t.with_timezone(&chrono::Local))
        .or_else(|| store::parse_time(&l.created).and_then(|t| t.and_local_timezone(chrono::Local).earliest()))
        .unwrap_or_else(chrono::Local::now)
}

/// How much a copy needs the user: review first, then not delivered, held, waiting.
fn attention_rank(kind: &str) -> Option<u8> {
    match kind {
        "review" => Some(0),
        "failed" => Some(1),
        "held" => Some(2),
        "queued" => Some(3),
        _ => None,
    }
}

/// The conversations: one per pair of parties who wrote to each other, whatever the dispatch,
/// newest activity first. Each has both parties as equals, every message between them in order
/// (with who else a message went to), and the most pressing state that needs the user, if any.
pub fn threads(store: &Store, limit: usize) -> Result<Value> {
    let _ = crate::peer::mirror(store);
    let mut letters = store.list(None, false)?;
    reconcile(store, &mut letters)?;
    let mut index: std::collections::HashMap<String, Session> = std::collections::HashMap::new();
    for s in discover::sessions() {
        let host = s.host.as_ref().map(|h| h.id.clone()).unwrap_or_default();
        index.insert(format!("{host}|{}", s.id.to_lowercase()), s);
    }
    let book = crate::contacts::list();
    // a machine paired again under the same name is one machine: its old records join the new one
    let peers = crate::peer::peers().unwrap_or_default();
    let mut hosts: std::collections::HashMap<String, (String, String)> = std::collections::HashMap::new();
    for (i, p) in peers.iter().enumerate() {
        let latest = peers[i..].iter().rev().find(|x| x.name.eq_ignore_ascii_case(&p.name)).unwrap_or(p);
        hosts.insert(p.id.clone(), (latest.id.clone(), latest.name.clone()));
    }
    let host_of = |id: Option<&str>, name: Option<&str>| -> Option<(String, String)> {
        let id = id?;
        Some(hosts.get(id).cloned().unwrap_or_else(|| (id.to_string(), name.unwrap_or("").to_string())))
    };
    // A copy's `created` is the writing machine's wall clock, with no zone; two machines in
    // different zones would interleave wrongly. Its first run here (written, or received from
    // the other machine) carries the zone: that is when it happened on this machine's clock.
    let when: std::collections::HashMap<String, chrono::DateTime<chrono::Local>> = letters.iter().map(|l| (l.id.clone(), happened_at(store, l))).collect();
    letters.sort_by(|a, b| when[&a.id].cmp(&when[&b.id]).then(a.path.cmp(&b.path)));
    // the copies of each dispatch, to tell who else a message went to
    let mut by_dispatch: std::collections::HashMap<&str, Vec<&store::Letter>> = std::collections::HashMap::new();
    for l in &letters {
        by_dispatch.entry(l.dispatch_id.as_str()).or_default().push(l);
    }
    struct Thread {
        a: Value,
        b: Value,
        a_key: String,
        messages: Vec<Value>,
        last_at: String,
    }
    let mut order: Vec<String> = vec![];
    let mut threads: std::collections::HashMap<String, Thread> = std::collections::HashMap::new();
    for l in &letters {
        // a channel post a member reads in passing is no exchange between the two: the team's
        // channel shows it. One that names the member is, and a reply to it needs it here.
        if l.channel.is_some() && !l.wake {
            continue;
        }
        let from_host = host_of(l.from_host.as_deref(), l.from_host_name.as_deref());
        let to_host = host_of(l.to_host.as_deref(), l.to_host_name.as_deref());
        let (fk, fv) = party_of(&l.from, &l.from_name, l.from_harness.as_deref(), from_host.as_ref().map(|(i, n)| (i.as_str(), n.as_str())), &index, &book);
        let (tk, tv) = party_of(&l.to, &l.to_name, l.to_harness.as_deref(), to_host.as_ref().map(|(i, n)| (i.as_str(), n.as_str())), &index, &book);
        let key = if fk <= tk { format!("{fk}\u{1f}{tk}") } else { format!("{tk}\u{1f}{fk}") };
        let th = threads.entry(key.clone()).or_insert_with(|| {
            order.push(key.clone());
            Thread { a: fv.clone(), b: tv.clone(), a_key: fk.clone(), messages: vec![], last_at: String::new() }
        });
        let mut m = copy_json(store, l, false);
        m["dispatch_id"] = json!(l.dispatch_id);
        m["side"] = json!(if fk == th.a_key { "a" } else { "b" });
        // the same message sent to others as well
        let others: Vec<Value> = by_dispatch
            .get(l.dispatch_id.as_str())
            .into_iter()
            .flatten()
            .filter(|o| o.dispatch_id == l.dispatch_id && o.from == l.from && o.id != l.id && !(o.to == l.to && o.to_host == l.to_host) && o.body == l.body)
            .map(|o| json!(match &o.to_host_name { Some(h) => format!("{} @ {h}", o.to_name), None => o.to_name.clone() }))
            .collect();
        if !others.is_empty() {
            m["also_to"] = json!(others);
        }
        // the message a dispatch began with says what the exchange is about; replies do not
        if by_dispatch.get(l.dispatch_id.as_str()).and_then(|v| v.first()).map(|first| first.from == l.from && first.body == l.body).unwrap_or(false) {
            m["title"] = json!(title_of(&l.body));
        }
        let at = when[&l.id].format("%Y-%m-%d %H:%M").to_string();
        m["at"] = json!(at);
        th.last_at = at;
        th.messages.push(m);
    }
    let mut out: Vec<Value> = order
        .into_iter()
        .filter_map(|k| threads.remove(&k).map(|t| (k, t)))
        .map(|(key, t)| {
            // what needs the user now: anything held for review, and whatever has not gone through
            // since the last message that did (an old failure the talk has moved past is history)
            let went = t.messages.iter().rposition(|m| matches!(m["kind"].as_str(), Some("delivered" | "working" | "replied" | "finished"))).map(|i| i + 1).unwrap_or(0);
            let attention = t.messages.iter().enumerate().filter(|(i, m)| *i >= went || m["kind"] == "review").filter_map(|(_, m)| m["kind"].as_str().and_then(|k| attention_rank(k).map(|r| (r, k.to_string())))).min().map(|(_, k)| k);
            let last = t.messages.last().cloned().unwrap_or(Value::Null);
            // what they are talking about now: the subject of the latest message that began a dispatch
            let title = t.messages.iter().rev().find_map(|m| m["title"].as_str().filter(|s| !s.is_empty()).map(str::to_string)).or_else(|| last["body"].as_str().map(title_of)).unwrap_or_default();
            let count = t.messages.len();
            let keep = count.saturating_sub(60);
            json!({ "key": key, "a": t.a, "b": t.b, "title": title, "last_at": t.last_at, "count": count, "attention": attention, "last": { "side": last["side"], "body": last["body"], "kind": last["kind"], "stage": last["stage"] }, "messages": t.messages[keep..].to_vec() })
        })
        .collect();
    out.sort_by(|x, y| y["last_at"].as_str().cmp(&x["last_at"].as_str()));
    out.truncate(limit);
    Ok(json!({ "count": out.len(), "threads": out }))
}

/// One session's page: who it is, the dispatches it took part in (each marked as received or
/// sent from its point of view), and the last turns of its own record, with the messages
/// Dispatch handed over marked. A session on a peer is asked for over the wire.
pub fn session_page(store: &Store, query: &str) -> Result<Value> {
    let s = send::resolve(query)?;
    let hook_on = hook::installed();
    let book = crate::about::View::load();
    let mut session = session_json_with(&s, hook_on, &book);
    session["group"] = json!(crate::projects::load().group_of(&s));
    let all = feed(store, 500)?;
    let empty = vec![];
    let mut dispatches = vec![];
    for d in all["dispatches"].as_array().unwrap_or(&empty) {
        let from_it = d["from"].as_str().map(|f| f.eq_ignore_ascii_case(&s.id)).unwrap_or(false);
        let to_it = d["recipients"].as_array().map(|rs| rs.iter().any(|r| r["to"].as_str().map(|t| t.eq_ignore_ascii_case(&s.id)).unwrap_or(false))).unwrap_or(false);
        if from_it || to_it {
            let mut v = d.clone();
            v["direction"] = json!(if from_it { "out" } else { "in" });
            dispatches.push(v);
        }
    }
    let (turns, readable) = match &s.host {
        Some(h) => (crate::peer::transcript(h, &s.id, 80).unwrap_or_default(), true),
        None => (crate::transcript::recent(&s, 80), s.transcript.is_some()),
    };
    let rounds = crate::transcript::rounds(&turns, 16);
    let reads = crate::reads::page(&s, 30);
    Ok(json!({ "session": session, "dispatches": dispatches, "rounds": rounds, "transcript_available": readable, "reads": reads, "share_grok": crate::share::grok_rounds() }))
}

/// How to open a session on this machine: a URL the system opens, or a command to copy.
pub fn open_session(session_id: &str) -> Result<Value> {
    let s = send::resolve(session_id)?;
    if let Some(h) = &s.host {
        return Ok(json!({ "kind": "note", "exact": false, "note": t("open.remote_note").replace("{host}", &h.name) }));
    }
    match s.harness {
        crate::model::Harness::Claude => {
            if let Some(host) = s.host_session_id.as_deref().filter(|_| s.desktop) {
                return Ok(json!({ "kind": "url", "url": format!("claude://code/continue?session={host}"), "exact": true }));
            }
            match crate::claude::resume_command(&s.id) {
                Some(command) => Ok(json!({ "kind": "command", "command": command, "cwd": s.cwd, "running": s.running, "exact": false, "note": t("open.terminal_note") })),
                None => Ok(json!({ "kind": "note", "exact": false, "note": t("open.no_claude") })),
            }
        }
        crate::model::Harness::Codex => Ok(json!({ "kind": "url", "url": format!("codex://threads/{}", s.id), "exact": true })),
        crate::model::Harness::Antigravity => Ok(json!({ "kind": "app", "app": "Antigravity", "exact": false, "note": t("open.antigravity_note").replace("{name}", &s.display_name()) })),
        crate::model::Harness::Grok => Ok(json!({ "kind": "app", "app": "Grok Bot", "exact": false, "note": t("open.grok_note").replace("{name}", &s.display_name()) })),
        _ => Err(anyhow!("{}", t("open.unknown"))),
    }
}

#[cfg(test)]
mod tests {
    /// Issue #47: following its own long message, an agent got all of it back on every look.
    #[test]
    fn status_gives_back_the_first_line_of_your_own_message_and_replies_whole() {
        let long = format!("Ship 0.1.31\n\n{}", "x".repeat(1300));
        let mut v = json!({ "copies": [
            { "from": "AAA", "to": "b", "created": "2026-12-07 10:00", "body": long, "status": "已送达（Codex 已入队）", "kind": "working" },
            { "from": "aaa", "to": "c", "created": "2026-12-07 10:00", "body": long },
            { "from": "b", "to": "aaa", "created": "2026-12-07 10:05", "body": "Done, tag v0.1.31" },
        ] });
        let mut whole = v.clone();
        for_sender(&mut whole, Some("aaa"), true);
        assert_eq!(whole["copies"][0]["body"], long.as_str());
        // issue #48: the stored status word lagged behind kind and stage
        assert!(whole["copies"][0].get("status").is_none() && whole["copies"][0]["kind"] == "working");
        let mut by_caller = v.clone();
        for_sender(&mut by_caller, Some("aaa"), false);
        let c = &by_caller["copies"];
        assert!(c[0].get("body").is_none() && c[1].get("body").is_none());
        assert_eq!(c[0]["title"], "Ship 0.1.31");
        assert_eq!(c[0]["body_chars"], long.chars().count());
        assert_eq!(c[2]["body"], "Done, tag v0.1.31", "a reply comes whole");
        // no caller (a person at a terminal): the first copy's writer
        for_sender(&mut v, None, false);
        assert!(v["copies"][0].get("body").is_none() && v["copies"][2]["body"].is_string());
    }

    use super::*;
    use crate::store::{Letter, Store, CANCELLED, FAILED, UNREAD};

    fn letter(s: &Store, created: &str, deadline: Option<&str>, status: &str) -> Letter {
        let mut l = Letter {
            id: uuid::Uuid::new_v4().to_string(),
            dispatch_id: "d-test".into(),
            from: "app".into(),
            from_name: "me".into(),
            to: "11111111-2222-3333-4444-555555555555".into(),
            to_name: "T".into(),
            urgency: "普通".into(),
            wake: true,
            status: status.into(),
            created: created.into(),
            deadline: deadline.map(str::to_string),
            to_harness: Some("claude".into()),
            from_host: None,
            from_host_name: None,
            to_host: None,
            to_host_name: None,
            from_harness: None,
            signature: None,
            review: None,
            channel: None,
            body: "hi".into(),
            path: String::new(),
        };
        s.write_letter(&mut l).unwrap();
        l
    }

    #[test]
    fn conversations_are_pairs_whatever_the_dispatch() {
        use crate::store::{DELIVERED_INBOX, REPLIED};
        let dir = std::env::temp_dir().join(format!("dispatch-ops-threads-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        let s = Store::at(dir.clone());
        let (a, b, c) = ("aaaaaaaa-1111-4222-8333-444455556666", "bbbbbbbb-1111-4222-8333-444455556666", "cccccccc-1111-4222-8333-444455556666");
        let mk = |did: &str, from: &str, from_name: &str, to: &str, to_name: &str, body: &str, created: &str, status: &str| -> String {
            let mut l = Letter {
                id: uuid::Uuid::new_v4().to_string(),
                dispatch_id: did.into(),
                from: from.into(),
                from_name: from_name.into(),
                to: to.into(),
                to_name: to_name.into(),
                urgency: "普通".into(),
                wake: true,
                status: status.into(),
                created: created.into(),
                deadline: Some("2999-01-01 00:00".into()),
                to_harness: Some("claude".into()),
                from_host: None,
                from_host_name: None,
                to_host: None,
                to_host_name: None,
                from_harness: Some("claude".into()),
                signature: None,
                review: None,
                channel: None,
                body: body.into(),
                path: String::new(),
            };
            s.write_letter(&mut l).unwrap();
            l.id
        };
        mk("d0", "app", "me", a, "A", "from you", "2026-11-08 08:00", DELIVERED_INBOX);
        mk("d1", a, "A", b, "B", "hello", "2026-11-08 09:00", REPLIED);
        mk("d1", b, "B", a, "A", "hi back", "2026-11-08 09:01", DELIVERED_INBOX);
        mk("d2", a, "A", b, "B", "second", "2026-11-08 10:00", FAILED);
        mk("d2", a, "A", c, "C", "second", "2026-11-08 10:00", UNREAD);
        mk("d3", b, "B", a, "A", "third", "2026-11-08 11:00", DELIVERED_INBOX);
        let v = threads(&s, 10).unwrap();
        let list = v["threads"].as_array().unwrap();
        assert_eq!(list.len(), 3, "A-B, A-C and you-A: {v:#}");
        let ab = &list[0];
        assert_eq!(ab["count"], 4, "both directions and both dispatches in one conversation");
        let bodies: Vec<&str> = ab["messages"].as_array().unwrap().iter().map(|m| m["body"].as_str().unwrap()).collect();
        assert_eq!(bodies, ["hello", "hi back", "second", "third"]);
        let sides: Vec<&str> = ab["messages"].as_array().unwrap().iter().map(|m| m["side"].as_str().unwrap()).collect();
        assert_eq!(sides, ["a", "b", "a", "b"], "a is whoever wrote first");
        assert_eq!(ab["messages"][2]["also_to"], json!(["C"]));
        assert_eq!(ab["attention"], Value::Null, "the failure was followed by a message that went through");
        let ac = list.iter().find(|t| t["b"]["name"] == "C").unwrap();
        assert_eq!(ac["attention"], "queued");
        let you = list.iter().find(|t| t["a"]["person"] == true).unwrap();
        assert_eq!(you["a"]["name"], t("party.you"));
        assert_eq!(you["a"]["address"], Value::Null, "the person is not a session to write to");

        // the command line with no session behind it is not the person
        mk("d4", "cli", "cli", a, "A", "from a terminal", "2026-11-08 12:00", DELIVERED_INBOX);
        let to_you = mk("d5", a, "A", "app", "me", "to you", "2026-11-08 12:30", DELIVERED_INBOX);
        let v = threads(&s, 10).unwrap();
        let list = v["threads"].as_array().unwrap();
        assert_eq!(list.len(), 4, "the unrecognized command line is a party of its own: {v:#}");
        let unknown = list.iter().find(|t| t["a"]["id"] == "cli").unwrap();
        assert_eq!(unknown["a"]["name"], t("party.cli"));
        assert_eq!(unknown["a"]["person"], false);
        assert_eq!(list.iter().filter(|t| t["a"]["person"] == true || t["b"]["person"] == true).count(), 1, "you and A, both ways, one conversation");
        crate::contacts::set_me(Some("yyt".into()), crate::contacts::Look { emoji: Some("🦊".into()), color: None }).unwrap();
        let v = threads(&s, 10).unwrap();
        let you = v["threads"].as_array().unwrap().iter().find(|t| t["a"]["person"] == true || t["b"]["person"] == true).unwrap().clone();
        let me = if you["a"]["person"] == true { &you["a"] } else { &you["b"] };
        assert_eq!((me["name"].as_str(), me["avatar"]["emoji"].as_str()), (Some("yyt"), Some("🦊")), "the person's own name and picture");

        // a message to the person is answered in the app only, never as the person from outside
        let e = reply_as_agent(&s, &to_you, "as you").unwrap_err().to_string();
        assert_eq!(e, t("reply.person_only_in_app"));

        // a name a command line gave itself is shown as the claim it is
        mk("d6", "Test Bot", "Test Bot", a, "A", "a claim", "2026-11-08 13:00", DELIVERED_INBOX);
        let v = threads(&s, 10).unwrap();
        let claim = v["threads"].as_array().unwrap().iter().find(|t| t["a"]["id"] == "Test Bot" || t["b"]["id"] == "Test Bot").unwrap().clone();
        let side = if claim["a"]["id"] == "Test Bot" { &claim["a"] } else { &claim["b"] };
        assert_eq!(side["name"], t("party.claimed").replace("{name}", "Test Bot"));
        assert_eq!(side["unknown"], true);
        assert_eq!(side["address"], Value::Null);
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A turn seen finished is written into the copy's log, and from then on its stage needs no
    /// transcript: here the session does not even exist.
    #[test]
    fn a_finished_turn_is_remembered_without_its_transcript() {
        use crate::store::{Letter, DELIVERED_INBOX, REPLIED};
        let dir = std::env::temp_dir().join(format!("dispatch-finished-{}", uuid::Uuid::new_v4()));
        let s = Store::at(dir.clone());
        let mk = |status: &str| {
            let mut l = Letter {
                id: uuid::Uuid::new_v4().to_string(),
                dispatch_id: uuid::Uuid::new_v4().to_string(),
                from: "aaaaaaaa-1111-4222-8333-444455556666".into(),
                from_name: "A".into(),
                to: "bbbbbbbb-1111-4222-8333-444455556666".into(),
                to_name: "B".into(),
                urgency: "普通".into(),
                wake: true,
                status: status.into(),
                created: crate::store::now_text(),
                deadline: None,
                to_harness: Some("claude".into()),
                from_host: None,
                from_host_name: None,
                to_host: None,
                to_host_name: None,
                from_harness: Some("claude".into()),
                signature: None,
                review: None,
                channel: None,
                body: "hello".into(),
                path: String::new(),
            };
            s.write_letter(&mut l).unwrap();
            s.append_run(&l.id, "inbox", "written", "").unwrap();
            l
        };
        let delivered = mk(DELIVERED_INBOX);
        assert_eq!(stage_of(&s, &delivered), ("delivered".to_string(), "stage.delivered".to_string()), "no transcript to read: it stands as delivered");
        s.append_run(&delivered.id, "receipt", "completed", "").unwrap();
        assert_eq!(stage_of(&s, &delivered), ("finished".to_string(), "stage.finished".to_string()), "a turn that ended is not an answer");
        assert_eq!(s.runs(&delivered.id).iter().filter(|r| r.action == "receipt").count(), 1, "written down once");
        let replied = mk(REPLIED);
        assert_eq!(stage_of(&s, &replied), ("replied".to_string(), "stage.replied".to_string()));

        // the sender is owed a notice once the finished turn has stood unanswered for a while
        assert!(!notice_due(&s, &delivered, 45).unwrap(), "just finished: a reply may still be on its way");
        assert!(notice_due(&s, &delivered, 0).unwrap());
        assert!(!notice_due(&s, &replied, 0).unwrap(), "it answered");
        let waiting = mk(DELIVERED_INBOX);
        assert!(!notice_due(&s, &waiting, 0).unwrap(), "still delivered: its turn is not over");
        // never to a person (the app notifies them), about a notice, or for a copy sent from elsewhere
        for change in [0, 1, 2] {
            let mut other = mk(DELIVERED_INBOX);
            s.append_run(&other.id, "receipt", "completed", "").unwrap();
            match change {
                0 => other.from = "app".into(),
                1 => other.from = NOTICE_FROM.into(),
                _ => other.from_host = Some("peer-1".into()),
            }
            assert!(!notice_due(&s, &other, 0).unwrap(), "case {change}");
        }
        // an answer that arrived as its own letter is an answer, whatever the copy's status says
        let asked = mk(DELIVERED_INBOX);
        s.append_run(&asked.id, "receipt", "completed", "").unwrap();
        let mut answer = mk(DELIVERED_INBOX);
        answer.dispatch_id = asked.dispatch_id.clone();
        answer.from = asked.to.clone();
        answer.to = asked.from.clone();
        s.write_letter(&mut answer).unwrap();
        assert!(!notice_due(&s, &asked, 0).unwrap());
        assert!(s.runs(&asked.id).iter().any(|r| r.action == "notice" && r.result == "skipped"));
        // old history is not news: a message from yesterday gets no notice, however it ended
        let mut old = mk(DELIVERED_INBOX);
        s.append_run(&old.id, "receipt", "completed", "").unwrap();
        old.created = crate::store::time_text(chrono::Local::now().naive_local() - chrono::Duration::hours(UNANSWERED_MAX_AGE_HOURS + 1));
        assert!(!notice_due(&s, &old, 0).unwrap());
        // the notice: a letter from Dispatch to the session that wrote, in the same exchange,
        // saying that nothing came back and nothing of what the other session said
        let sent = notify_unanswered_after(&s, 0).unwrap();
        let about: Vec<&str> = sent.iter().filter_map(|n| n["about"].as_str()).collect();
        assert!(about.contains(&delivered.id.as_str()));
        assert!(!about.contains(&replied.id.as_str()) && !about.contains(&waiting.id.as_str()) && !about.contains(&asked.id.as_str()), "only those that are due");
        let notice = s.copies(&delivered.dispatch_id).unwrap().into_iter().find(|l| l.from == NOTICE_FROM).expect("the notice");
        assert_eq!((notice.to.as_str(), notice.from_name.as_str()), (delivered.from.as_str(), "Dispatch"));
        assert!(notice.body.contains(&short_id(&delivered.id)) && notice.body.contains("B"), "{}", notice.body);
        assert!(!notice.body.contains("hello"), "not what was written, and nothing of what the other session said");
        // it is left for the sender to read and starts no turn: often the other session is only
        // waiting for its own user
        assert!(!notice.wake && notice.status == UNREAD, "{}", notice.status);
        assert!(s.runs(&notice.id).iter().all(|r| r.action == "store"), "nothing handed it over");
        assert!(!notice.body.contains("dispatch_send"), "and it does not suggest writing again");
        // it shares nothing with the sender: nothing to read, the user looks (#52)
        assert!(!notice.body.contains("dispatch_context"), "{}", notice.body);
        let readable = unanswered_text(&delivered, true);
        assert!(readable.contains("dispatch_context") && readable.contains(&delivered.to), "{readable}");
        let mut far = delivered.clone();
        far.to_host = Some("peer-1".into());
        far.to_host_name = Some("Studio".into());
        let unread = unanswered_text(&far, false);
        assert!(unread.contains("Studio") && !unread.contains("dispatch_context"), "{unread}");
        assert!(unanswered_text(&far, true).contains("Studio/bbbbbbbb-1111-4222-8333-444455556666"), "a session elsewhere is read by <machine>/<id>");
        // once, and never a notice about a notice
        assert!(notify_unanswered_after(&s, 0).unwrap().is_empty());
        assert!(!notice_due(&s, &delivered, 0).unwrap() && !notice_due(&s, &notice, 0).unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A session answers only what was written to it: a reply speaks as the recipient.
    #[test]
    fn a_session_replies_only_to_its_own_messages() {
        let mut l: store::Letter = serde_json::from_value(json!({
            "id": "11111111-1111-4111-8111-111111111111", "dispatch_id": "22222222-2222-4222-8222-222222222222",
            "from": "aaaaaaaa-1111-4222-8333-444455556666", "from_name": "A",
            "to": "BBBBBBBB-1111-4222-8333-444455556666", "to_name": "B",
            "urgency": "普通", "wake": true, "status": "未读", "created": "2026-12-07 12:00", "body": "hi"
        }))
        .unwrap();
        assert!(may_reply(Some("bbbbbbbb-1111-4222-8333-444455556666"), &l), "its own, whatever the case");
        assert!(!may_reply(Some("cccccccc-1111-4222-8333-444455556666"), &l), "another session's message");
        assert!(!may_reply(Some("aaaaaaaa-1111-4222-8333-444455556666"), &l), "not even its sender's");
        assert!(may_reply(None, &l), "a terminal is answered as before");
        l.to = "app".into();
        assert!(!may_reply(Some("bbbbbbbb-1111-4222-8333-444455556666"), &l));
    }

    /// The user opened a session that is not running and it still has not taken the message
    /// (#44): the sender is told once, quietly, and the status says what the deadline does.
    #[test]
    fn the_sender_is_told_once_that_the_user_opened_its_recipient() {
        use crate::store::{Letter, DELIVERED_INBOX, UNREAD};
        let dir = std::env::temp_dir().join(format!("dispatch-opened-{}", uuid::Uuid::new_v4()));
        let s = Store::at(dir.clone());
        let mk = |status: &str, wake: bool| {
            let mut l = Letter {
                id: uuid::Uuid::new_v4().to_string(),
                dispatch_id: uuid::Uuid::new_v4().to_string(),
                from: "aaaaaaaa-1111-4222-8333-444455556666".into(),
                from_name: "A".into(),
                to: "bbbbbbbb-1111-4222-8333-444455556666".into(),
                to_name: "B".into(),
                urgency: "普通".into(),
                wake,
                status: status.into(),
                created: crate::store::now_text(),
                deadline: None,
                to_harness: Some("claude".into()),
                from_host: None,
                from_host_name: None,
                to_host: None,
                to_host_name: None,
                from_harness: Some("claude".into()),
                signature: None,
                review: None,
                channel: None,
                body: "make the share image".into(),
                path: String::new(),
            };
            s.write_letter(&mut l).unwrap();
            l
        };
        let waiting = mk(UNREAD, true);
        let quiet = mk(UNREAD, false);
        let taken = mk(DELIVERED_INBOX, true);
        assert!(copy_json(&s, &waiting, false)["after_deadline"].as_str().is_some_and(|t| t.contains("dispatch_cancel")));
        assert!(copy_json(&s, &quiet, false)["after_deadline"].is_string());
        assert!(copy_json(&s, &taken, false)["after_deadline"].is_null(), "only while it waits");
        s.append_run(&waiting.id, "wake", "opened", "user").unwrap();
        assert!(crate::wake::opened_by_user(&s.runs(&waiting.id)));
        let ids = vec![waiting.id.clone(), taken.id.clone()];
        assert_eq!(notify_opened(&s, &ids).unwrap(), 1, "only the copy still waiting");
        let notice = s.copies(&waiting.dispatch_id).unwrap().into_iter().find(|l| l.from == NOTICE_FROM).expect("the notice");
        assert_eq!(notice.to, waiting.from);
        assert!(!notice.wake && notice.body.contains(&short_id(&waiting.id)), "{}", notice.body);
        assert!(!notice.body.contains("share image"), "not what was written");
        assert_eq!(notify_opened(&s, &ids).unwrap(), 0, "once");
        // it does not stand in for the notice about an unanswered turn later
        s.append_run(&waiting.id, "inbox", "written", "").unwrap();
        s.append_run(&waiting.id, "receipt", "completed", "").unwrap();
        let mut w = waiting.clone();
        s.set_status(&mut w, DELIVERED_INBOX).unwrap();
        assert!(notice_due(&s, &w, 0).unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn what_a_search_finds_is_led_by_the_exact_name_then_by_the_callers_own_project() {
        let s = |id: &str, cwd: &str, at: i64, running: bool, host: Option<&str>| Session {
            harness: crate::model::Harness::Codex, id: id.into(), short_id: short_id(id), name: None, cwd: Some(cwd.into()), title: None, last_active: at, running,
            desktop: false, host_session_id: None, status: None, transcript: None, host: host.map(|h| crate::model::Host { id: h.into(), name: h.into() }), project: None, app_name: None,
        };
        // two folders on two machines, merged into one project by the user
        let mut filing = crate::projects::Book::default();
        let project = filing.merge("folder:m2|/y/日记插件", "folder:|/c/日历小插件").unwrap();
        let found = vec![
            (s("old-dcc-thread", "/y/modular-diary-dcc", 50, true, Some("m2")), "cwd"),
            (s("asked-in-project", "/y/日记插件", 10, false, Some("m2")), "asked"),
            (s("named-in-project", "/y/日记插件", 20, false, Some("m2")), "project"),
            (s("the-exact-one", "/y/elsewhere", 1, false, Some("m2")), "name"),
            (s("newer-elsewhere", "/y/elsewhere", 90, false, Some("m2")), "title"),
        ];
        let exact = |x: &Session| x.id == "the-exact-one";
        let ids = |v: Vec<(Session, &'static str)>| v.into_iter().map(|(s, _)| s.id).collect::<Vec<_>>();
        // asked from a session in that project: the exact name still leads, then the project's
        // own (called so before asked so), then the rest as before (running, then the newest)
        let nobody = |_: &Session| false;
        assert_eq!(ids(in_order(found.clone(), &exact, &nobody, Some(&project), &filing)), ["the-exact-one", "named-in-project", "asked-in-project", "old-dcc-thread", "newer-elsewhere"]);
        // asked by nobody in particular (the app, a terminal): the order it always had
        assert_eq!(ids(in_order(found.clone(), &exact, &nobody, None, &filing)), ["the-exact-one", "old-dcc-thread", "newer-elsewhere", "named-in-project", "asked-in-project"]);
        // one in a team with whoever is asking: after the exact name, before its project's own
        let mate = |x: &Session| x.id == "newer-elsewhere";
        assert_eq!(ids(in_order(found, &exact, &mate, Some(&project), &filing)), ["the-exact-one", "newer-elsewhere", "named-in-project", "asked-in-project", "old-dcc-thread"]);
    }

    /// A session is told its teams: each other member with the surest way to write to it, one on
    /// a paired machine that does not list it now still by its id, and never itself.
    #[test]
    fn a_session_is_told_its_teams_and_how_to_write_to_their_members() {
        let s = |id: &str, name: &str, host: Option<&str>| {
            let mut x = crate::peer::remote_target(host.unwrap_or(""), host.unwrap_or(""), id, Some(name.to_string()), crate::model::Harness::Codex);
            if host.is_none() {
                x.host = None;
            }
            x
        };
        let member = |key: &str, name: &str| crate::teams::Member { key: key.into(), name: name.into() };
        let mut book = crate::teams::Book::default();
        book.create("Shop", vec![member("|me", "Me"), member("|near", "Near"), member("mini|far", "Far"), member("mini|idle", "Idle"), member("lost|x", "Lost")]).unwrap();
        book.create("Docs", vec![member("|near", "Near"), member("|other", "Other")]).unwrap();
        let all = vec![s("me", "Me", None), s("near", "Near now", None), s("far", "Far", Some("mini"))];
        let peers: Vec<crate::peer::PeerInfo> = vec![serde_json::from_value(json!({ "id": "mini", "name": "mini", "public_key": "" })).unwrap()];
        // nothing is in the address book, and nothing says what anyone is for
        let _g = crate::i18n::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("dispatch-ops-team-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        let view = crate::about::View::with(vec![]);
        let got = teams_with(&book, "|me", &all, &view, &peers);
        assert_eq!(got.len(), 1, "only the team it is in: {got:?}");
        assert_eq!(got[0]["name"], "Shop");
        let mates = got[0]["members"].as_array().unwrap();
        assert_eq!(mates.iter().map(|m| m["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Near now", "Far", "Idle", "Lost"], "not itself; a session found goes by what it is called now");
        assert_eq!((mates[0]["address"].as_str(), mates[1]["address"].as_str()), (Some("near"), Some("mini/far")));
        assert_eq!((mates[2]["address"].as_str(), mates[2]["seen"].as_bool()), (Some("mini/idle"), Some(false)), "not listed now: still written to by its id");
        assert_eq!((mates[3]["gone"].as_bool(), mates[3].get("address")), (Some(true), None), "a machine this one is not paired with: no address to give");
        assert!(teams_with(&book, "|stranger", &all, &view, &peers).is_empty());
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn when_nothing_matches_the_recent_sessions_stand_in_and_the_callers_project_comes_first() {
        let s = |id: &str, cwd: &str, at: i64, running: bool, host: Option<&str>| Session {
            harness: crate::model::Harness::Codex, id: id.into(), short_id: short_id(id), name: None, cwd: Some(cwd.into()), title: None, last_active: at, running,
            desktop: false, host_session_id: None, status: None, transcript: None, host: host.map(|h| crate::model::Host { id: h.into(), name: h.into() }), project: None, app_name: None,
        };
        let all = vec![
            s("me", "/w/handoff", 90, true, None),
            s("old-same-project", "/w/handoff", 10, false, None),
            s("running-elsewhere", "/w/other", 50, true, None),
            s("newer-elsewhere", "/w/other", 80, false, None),
            s("over-there", "/w/handoff", 70, false, Some("m2")),
            s("a", "/w/x", 5, false, None),
            s("b", "/w/x", 4, false, None),
            s("c", "/w/x", 3, false, None),
        ];
        let group = |s: &Session| s.cwd.clone().unwrap_or_default();
        let ids = |v: Vec<Session>| v.into_iter().map(|s| s.id).collect::<Vec<_>>();
        // the caller is left out; its project first, then running, then the newest; five at most
        assert_eq!(ids(recent_of(all.clone(), None, Some("me"), &group)), ["over-there", "old-same-project", "running-elsewhere", "newer-elsewhere", "a"]);
        // a machine was named: only that machine's
        assert_eq!(ids(recent_of(all.clone(), Some("m2"), Some("me"), &group)), ["over-there"]);
        // nobody is calling (a person at a terminal): running first, then the newest
        assert_eq!(ids(recent_of(all.clone(), None, None, &group))[..3], ["me", "running-elsewhere", "newer-elsewhere"]);
        // bots that are always on do not fill the list: two of a kind, then the others
        let mut mixed: Vec<Session> = (0..6).map(|i| { let mut b = s(&format!("bot{i}"), "/bots", 1000 - i, true, None); b.harness = crate::model::Harness::Grok; b }).collect();
        mixed.extend(all);
        assert_eq!(ids(recent_of(mixed, None, None, &group)), ["bot0", "bot1", "bot2", "me", "running-elsewhere"], "two bots, two threads, then the next in line; in the list's order");
    }

    #[test]
    fn a_session_is_described_without_being_named_and_the_users_line_stays() {
        let dir = std::env::temp_dir().join(format!("dispatch-describe-{}", uuid::Uuid::new_v4()));
        store::set_thread_root(Some(dir.clone()));
        let id = "5e5e5e5e-1111-4222-8333-444455556666";
        let v = describe(Some(id), "负责 Handoff 的代码，不要找我发版").unwrap();
        assert_eq!(v["about"], "负责 Handoff 的代码，不要找我发版");
        assert_eq!(v["about_by"], "self");
        assert!(crate::contacts::list().is_empty(), "describing is not naming");
        // it named itself with a line: describing again replaces that line
        register("Handoff dev", Some(id), "self", Some("旧的一句")).unwrap();
        let v = describe(Some(id), "新的一句").unwrap();
        assert_eq!((v["about"].as_str(), v["about_by"].as_str()), (Some("新的一句"), Some("book")));
        // the user wrote the line: it stays what others read, and the answer says so
        register("Handoff dev", Some(id), "app", Some("用户写的")).unwrap();
        let v = describe(Some(id), "会话又写了一句").unwrap();
        assert_eq!(v["about"], "用户写的");
        assert!(v["text"].as_str().unwrap().contains("用户写的"));
        // a role beside the name: both are removed by name
        register_role("handoff助理", Some(id), "self", Some("例行任务")).unwrap();
        assert_eq!(contacts()["roles"][0]["name"], "handoff助理");
        assert_eq!(unregister("handoff助理").unwrap()["role"], true);
        assert!(unregister("handoff助理").is_err());
        store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_message_is_titled_by_its_subject_or_its_first_sentence() {
        assert_eq!(title_of("0.1.16 发版\n\n请读 vault 里的提示词照做。"), "0.1.16 发版");
        assert_eq!(title_of("## Release 0.1.16\nPlease ship it."), "Release 0.1.16");
        assert_eq!(title_of("请从 main 打 v2.0-rc1 的 tag。签好名后在这里回我。"), "请从 main 打 v2.0-rc1 的 tag");
        assert_eq!(title_of("Shipped 1.4. Signed and notarized."), "Shipped 1.4");
        let long = title_of(&"字".repeat(80));
        assert_eq!(long.chars().count(), 39);
        assert!(long.ends_with('…'));
        assert_eq!(title_of("\n\n"), "");
        assert_eq!(with_title(Some("发版"), "请照做"), "发版\n\n请照做");
        assert_eq!(with_title(Some("  "), "请照做"), "请照做");
        assert_eq!(with_title(Some("发版"), "发版\n\n请照做"), "发版\n\n请照做", "a subject already on top is not repeated");
        assert_eq!(with_title(None, "x"), "x");
    }

    #[test]
    fn a_codex_thread_named_on_the_call_is_the_sender() {
        let id = "019a0000-1111-7222-8333-444455556666";
        set_mcp_thread(Some(id.to_uppercase()));
        let c = caller().unwrap();
        assert_eq!(c.id, id);
        assert_eq!(c.harness, crate::model::Harness::Codex);
        assert_eq!(caller_identity().0, id);
        set_mcp_thread(Some("not-an-id".into()));
        assert_ne!(caller().map(|c| c.id).as_deref(), Some("not-an-id"));
        set_mcp_thread(None);
    }

    #[test]
    fn a_dispatch_to_oneself_shows_one_recipient_and_its_reply() {
        let dir = std::env::temp_dir().join(format!("dispatch-ops-self-{}", uuid::Uuid::new_v4()));
        let s = Store::at(dir.clone());
        let me = "22222222-3333-4444-8555-666666666666";
        let mk = |body: &str, created: &str| {
            let mut l = Letter {
                id: uuid::Uuid::new_v4().to_string(),
                dispatch_id: "d-self".into(),
                from: me.into(),
                from_name: "Me".into(),
                to: me.into(),
                to_name: "Me".into(),
                urgency: "普通".into(),
                wake: true,
                status: UNREAD.into(),
                created: created.into(),
                deadline: Some("2999-01-01 00:00".into()),
                to_harness: Some("claude".into()),
                from_host: None,
                from_host_name: None,
                to_host: None,
                to_host_name: None,
                from_harness: Some("claude".into()),
                signature: None,
                review: None,
                channel: None,
                body: body.into(),
                path: String::new(),
            };
            s.write_letter(&mut l).unwrap();
            l
        };
        mk("note to self", "2026-11-08 09:00");
        mk("done", "2026-11-08 09:05");
        let v = feed(&s, 10).unwrap();
        let d = &v["dispatches"][0];
        assert_eq!(d["recipients"].as_array().unwrap().len(), 1, "one recipient, not two");
        assert_eq!(d["recipients"][0]["reply"]["body"], "done");
        assert_eq!(d["recipients"][0]["kind"], "replied");
        assert_eq!(d["from_harness"], "Claude");
        assert_eq!(d["recipients"][0]["to_harness"], "Claude");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn overdue_copies_fail_and_can_be_cancelled_but_not_retried_once_cancelled() {
        let dir = std::env::temp_dir().join(format!("dispatch-ops-{}", uuid::Uuid::new_v4()));
        let s = Store::at(dir.clone());
        let old = letter(&s, "2020-01-01 10:00", None, UNREAD);
        let fresh = letter(&s, "2020-01-01 10:00", Some("2999-01-01 10:00"), UNREAD);
        let mut all = s.list(None, false).unwrap();
        assert_eq!(reconcile(&s, &mut all).unwrap(), 1);
        let got = s.list(None, false).unwrap();
        assert_eq!(got.iter().find(|l| l.id == old.id).unwrap().status, FAILED);
        assert_eq!(got.iter().find(|l| l.id == fresh.id).unwrap().status, UNREAD);
        assert!(s.runs(&old.id).iter().any(|r| r.action == "deadline" && r.result == "failed"));
        // a quiet note nobody read in time is put away, not reported as a failed delivery
        let note = letter(&s, "2020-01-01 10:00", None, UNREAD);
        std::fs::write(&note.path, std::fs::read_to_string(&note.path).unwrap().replace("wake: true", "wake: false")).unwrap();
        let mut all: Vec<Letter> = s.list(None, false).unwrap().into_iter().filter(|l| l.id == note.id).collect();
        assert_eq!(all.len(), 1);
        assert_eq!(reconcile(&s, &mut all).unwrap(), 0, "not counted among the failures");
        assert_eq!(s.find(&note.id).unwrap().unwrap().status, CANCELLED);
        cancel(&s, &note.id, "test").unwrap_err();
        // a failed copy is still pending: the hook would hand it over, a cancel withdraws it
        assert_eq!(s.list(Some(&old.to), true).unwrap().len(), 2);
        let v = cancel(&s, &old.id[..8], "test").unwrap();
        assert_eq!(v["cancelled"], 1);
        assert_eq!(s.find(&old.id).unwrap().unwrap().status, CANCELLED);
        assert!(cancel(&s, &old.id, "test").is_err());
        assert!(retry(&s, &old.id).is_err());
        // by dispatch id: only the pending copy is cancelled
        let v = cancel(&s, "d-test", "test").unwrap();
        assert_eq!(v["cancelled"], 1);
        assert_eq!(s.find(&fresh.id).unwrap().unwrap().status, CANCELLED);
        let _ = std::fs::remove_dir_all(dir);
    }
}
