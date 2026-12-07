//! What other sessions may see of a session. The person at the app sees everything; this is
//! what agents get from `dispatch_sessions`, `dispatch_find`, the command line's lists and
//! `dispatch_context`:
//!
//! - `none`: its name in the address book (else its short id), so it can be written to.
//! - `basic` (the default): its name, the line about it, its project and whether it is open.
//! - `asks`: also its title and folder, and the questions it was asked lately.
//! - `rounds`: also the latest rounds, question and answer.
//!
//! A session's title is usually its first prompt and its folder can say whom it works for, so
//! neither goes out unless the user chose so. The user can choose once for every session on
//! this machine (`share_default` in the settings) and again for any one of them.
//!
//! A search looks in the title, the folder and what the session was asked lately whatever the
//! level: it says that a session matched and in which of them, never what it found there. The
//! lines themselves (`lately`) are in a list of candidates only from `asks` up.
//!
//! A session in a team with the reader shares its latest rounds with it, whatever its level,
//! unless that level is `none`: putting sessions in a team is the user letting them follow each
//! other's work. A member reads a teammate's rounds once: `context_for` hands over only the
//! rounds newer than the last ones it read (`team-reads.json`), unless it asks for all.

use crate::model::{short_cwd, short_id, Session};
use anyhow::{anyhow, Result};
use serde_json::{json, Map, Value};

pub const LEVELS: [&str; 4] = ["none", "basic", "asks", "rounds"];
const ASKS: usize = 10;
const ROUNDS: usize = 4;
const CLIP: usize = 600;

fn key(id: &str, host: Option<&str>) -> String {
    format!("{}|{}", host.unwrap_or(""), id.to_lowercase())
}

fn book() -> Map<String, Value> {
    crate::settings::get("share").and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

/// What a session on this machine shares when the user chose nothing for it: `basic` unless
/// they set another level for all of them.
pub fn default_level() -> &'static str {
    let v = crate::settings::get("share_default");
    let v = v.as_ref().and_then(|v| v.as_str()).unwrap_or("basic");
    LEVELS.iter().copied().find(|l| *l == v).unwrap_or("basic")
}

/// Whether Grok bots on this machine share their recent questions and latest rounds, as each
/// one's level says and with its teammates. Off unless the user turns it on: a bot's
/// conversations are read from Grok Bot's backend only then.
pub fn grok_rounds() -> bool {
    crate::settings::get("share_grok").and_then(|v| v.as_bool()).unwrap_or(false)
}

pub fn set_grok_rounds(on: bool) -> Result<bool> {
    crate::settings::set("share_grok", json!(on))?;
    Ok(on)
}

/// What a session has said lately, for sharing: its transcript here; for a Grok bot, the latest
/// entries Grok Bot keeps, when the user shares them (else none, and a note says why).
fn shared_turns(s: &Session) -> Result<Vec<crate::transcript::Turn>, &'static str> {
    if s.harness != crate::model::Harness::Grok {
        return Ok(crate::transcript::recent(s, 200));
    }
    if !grok_rounds() {
        return Err("share.grok_off");
    }
    crate::grok::transcript(&s.id, 100).map_err(|_| "share.grok_failed")
}

pub fn set_default_level(level: &str) -> Result<&'static str> {
    let l = LEVELS.iter().copied().find(|l| *l == level).ok_or_else(|| anyhow!("share is none, basic, asks or rounds, not \"{level}\""))?;
    crate::settings::set("share_default", json!(l))?;
    Ok(l)
}

/// What a session shares when nothing was chosen for it: this machine's default for a session
/// here, `basic` for one on another machine (its own machine's choice is not known here).
fn unset(host: Option<&str>) -> &'static str {
    if host.is_none() { default_level() } else { "basic" }
}

/// The level the user chose for this one session, if they did.
fn chosen(id: &str, host: Option<&str>) -> Option<&'static str> {
    book().get(&key(id, host)).and_then(|v| v.as_str()).map(|v| LEVELS.iter().copied().find(|l| *l == v).unwrap_or("basic"))
}

/// What this session shares with other sessions.
pub fn level(id: &str, host: Option<&str>) -> &'static str {
    chosen(id, host).unwrap_or_else(|| unset(host))
}

/// What the session shares with this reader: the level the user chose for it; else, for a
/// session here, what the user's rules give a reader like this one (`rules::read`); else this
/// machine's default.
pub fn level_for(s: &Session, reader: &crate::rules::Party) -> &'static str {
    let host = s.host.as_ref().map(|h| h.id.as_str());
    chosen(&s.id, host)
        .or_else(|| host.is_none().then(|| crate::rules::read(reader, || crate::rules::Party::of(s))).flatten())
        .unwrap_or_else(|| unset(host))
}

/// The session calling Dispatch here, as a reader the rules can place; None when no rule says
/// how much anyone reads, so the caller is not looked for.
fn reader_here() -> Option<crate::rules::Party> {
    if !crate::rules::list().iter().any(|r| r.read.is_some()) {
        return None;
    }
    Some(crate::rules::Party::here(crate::ops::caller().map(|c| crate::send::harness_code(c.harness))))
}

/// A harness's code from its label in a session JSON (`Claude`, `Grok Bot`, ...) or its
/// serialized name.
fn harness_code_of(v: &Value) -> Option<&'static str> {
    let h = v["harness"].as_str()?.to_lowercase();
    ["claude", "codex", "grok", "antigravity"].into_iter().find(|c| h.starts_with(c))
}

pub fn set_level(id: &str, host: Option<&str>, level: &str) -> Result<&'static str> {
    let l = LEVELS.iter().copied().find(|l| *l == level).ok_or_else(|| anyhow!("share is none, basic, asks or rounds, not \"{level}\""))?;
    let mut b = book();
    if l == unset(host) {
        b.remove(&key(id, host));
    } else {
        b.insert(key(id, host), json!(l));
    }
    crate::settings::set("share", Value::Object(b))?;
    Ok(l)
}

fn last_folder(cwd: &str) -> Option<String> {
    cwd.trim_end_matches('/').rsplit('/').next().filter(|s| !s.is_empty()).map(str::to_string)
}

fn clip(text: &str) -> String {
    let t = text.trim();
    if t.chars().count() <= CLIP {
        t.to_string()
    } else {
        format!("{}…", t.chars().take(CLIP).collect::<String>())
    }
}

/// What the agent said in a round, as much as fits: its last words first (that is where the
/// answer is; what comes before them is mostly "let me look at X" on the way there), then the
/// ones before them, latest first, while they fit. A first line "…" says something earlier was
/// left out.
fn answer_of(replies: &[crate::transcript::Turn]) -> String {
    let said: Vec<&str> = replies.iter().map(|r| r.text.trim()).filter(|t| !t.is_empty()).collect();
    let Some((last, before)) = said.split_last() else { return String::new() };
    let mut kept = vec![clip(last)];
    let mut used = kept[0].chars().count();
    let mut left_out = false;
    for t in before.iter().rev() {
        let n = t.chars().count() + 2;
        if used + n > CLIP {
            left_out = true;
            break;
        }
        kept.push(t.to_string());
        used += n;
    }
    kept.reverse();
    let text = kept.join("\n\n");
    if left_out { format!("…\n\n{text}") } else { text }
}

// Display names can fall back to the first prompt. Shared identities must use only an
// explicit name (the address book takes precedence), or the short id when none was given.
fn shared_name(id: &str, lvl: &str, explicit: Option<&str>, contact: Option<&str>) -> String {
    contact.or_else(|| if lvl == "none" { None } else { explicit })
        .map(str::to_string).unwrap_or_else(|| short_id(id))
}

// Both the local and paired-machine resolvers accept ids; a routing address never needs a
// display name or a private prompt. A peer id also avoids ambiguous same-name computers.
fn shared_address(id: &str, host: Option<&str>) -> String {
    host.map(|h| format!("{h}/{id}")).unwrap_or_else(|| id.to_string())
}

/// A session as `ops::session_json` describes it, cut down to what it shares with agents.
pub fn for_agents(v: Value) -> Value {
    let reader = reader_here();
    for_agents_by(v, reader.as_ref())
}

/// `for_agents`, for this reader (None: no rule says how much anyone reads).
fn for_agents_by(mut v: Value, reader: Option<&crate::rules::Party>) -> Value {
    let id = v["id"].as_str().unwrap_or("").to_string();
    let host = v["host"]["id"].as_str().map(str::to_string);
    let lvl = match (chosen(&id, host.as_deref()), reader, &host) {
        (Some(l), _, _) => l,
        (None, Some(r), None) => crate::rules::read(r, || crate::rules::Party::here(harness_code_of(&v))).unwrap_or_else(default_level),
        _ => level(&id, host.as_deref()),
    };
    let contact = v["contact"].as_str().map(str::to_string)
        .or_else(|| crate::contacts::for_session(&id, host.as_deref()).map(|c| c.name));
    // ops::session_json's `name` has already fallen back to the title; its `app_name`
    // preserves the explicit name. A raw serialized Session (CLI) has no `contact` field
    // and its `name` is still explicit, with no title fallback.
    let explicit = if v.get("contact").is_some() { v["app_name"].as_str() } else { v["name"].as_str() };
    let name = shared_name(&id, lvl, explicit, contact.as_deref());
    let address = shared_address(&id, host.as_deref());
    // the project the user filed it under is the one to tell; else its app's, else its folder's name
    let filed = v["group"]["name"].as_str().filter(|n| !n.is_empty()).map(str::to_string);
    let project = filed.or_else(|| v["project"].as_str().map(str::to_string)).or_else(|| v["cwd"].as_str().and_then(last_folder));
    let Some(o) = v.as_object_mut() else { return v };
    o.insert("address".into(), json!(address));
    // where it is filed is the app's own bookkeeping, and a folder's id spells out its path
    o.remove("group");
    // how it runs and where its record lives are nobody else's business
    o.remove("host_session_id");
    o.remove("transcript");
    if let Some(r) = o.get_mut("reach").and_then(|r| r.as_object_mut()) {
        r.remove("mode");
        r.remove("client");
    }
    match lvl {
        "none" => {
            o.insert("name".into(), json!(name));
            for k in ["about", "about_by", "roles", "avatar", "app_name", "title", "project", "cwd", "cwd_short", "lately"] {
                o.remove(k);
            }
        }
        "basic" => {
            o.insert("name".into(), json!(name));
            for k in ["app_name", "title", "cwd", "cwd_short", "lately"] {
                o.remove(k);
            }
            o.insert("project".into(), json!(project));
        }
        "asks" => {
            o.remove("cwd");
        }
        _ => {}
    }
    o.insert("share".into(), json!(lvl));
    v
}

/// Every session in a list of session JSONs (under `key`), cut down for agents.
pub fn list_for_agents(mut v: Value, key: &str) -> Value {
    // merge suggestions name folders by their paths: for the app only
    if let Some(o) = v.as_object_mut() {
        o.remove("suggestions");
        o.remove("project_order");
    }
    if let Some(a) = v.get_mut(key).and_then(|a| a.as_array_mut()) {
        let reader = reader_here();
        for s in a.iter_mut() {
            *s = for_agents_by(s.take(), reader.as_ref());
        }
        // a session that shares its questions showed them: that is a read too
        crate::reads::listed(&crate::reads::Side::caller(), a);
    }
    v
}

/// What an agent may know of a session before writing to it, as its share setting allows.
pub fn context(s: &Session) -> Value {
    context_for(s, None, true)
}

/// What `dispatch_context` hands the calling session about `s`: `context_for` for a session
/// here; for one on a paired machine, what that machine answers by its own settings and teams
/// (it notes the read too). A read of questions or rounds is noted here (`reads`).
pub fn context_of(s: &Session, all: bool) -> Value {
    let reader = crate::reads::Side::caller();
    let known = reader.id != "cli";
    let harness = crate::ops::caller().map(|c| crate::send::harness_code(c.harness));
    let v = match &s.host {
        None => {
            let key = known.then(|| crate::teams::member_key(None, &reader.id));
            context_by(s, key.as_deref(), &crate::rules::Party::here(harness), all)
        }
        Some(h) => match crate::peer::context(h, &s.id, known.then_some(&reader), harness, all) {
            Ok(mut v) => {
                // that machine wrote its own address for it; from here it is <machine>/<id>
                v["address"] = json!(shared_address(&s.id, Some(&h.id)));
                v
            }
            Err(e) => {
                let mut v = context_for(s, None, all);
                let why = match e {
                    crate::peer::PeerError::Offline(_) => "share.remote_offline",
                    _ => "share.remote_failed",
                };
                v["note"] = json!(crate::i18n::t(why).replace("{host}", &h.name));
                v
            }
        },
    };
    crate::reads::context(&reader, &crate::reads::Side::of(s), &v);
    v
}

/// Where a member's reading of its teammates' rounds is kept: `<reader> <target>` → the time of
/// the newest round it was handed.
fn reads_path() -> std::path::PathBuf {
    crate::store::Store::open().root().join("team-reads.json")
}

fn reads() -> Map<String, Value> {
    std::fs::read_to_string(reads_path()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn mark_read(pair: &str, at: &str) {
    let mut r = reads();
    r.insert(pair.to_string(), json!(at));
    let path = reads_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, Value::Object(r).to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// When a round last moved: its newest turn's time, as a comparable instant.
fn round_at(r: &crate::transcript::Round) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    r.user.iter().chain(r.replies.iter()).filter_map(|t| t.at.as_deref()).filter_map(|a| chrono::DateTime::parse_from_rfc3339(a).ok()).max()
}

/// `context`, for `reader` (a member key: `teams::member_key`). A teammate of the reader, in a
/// team that lets its members read each other's rounds (`teams::Rules::rounds`), shares its
/// latest rounds unless it shares nothing; of those, only the ones newer than what this reader
/// was last handed, unless `all`.
pub fn context_for(s: &Session, reader: Option<&str>, all: bool) -> Value {
    let party = reader.map(|r| crate::teams::parts(r).0).map(|h| crate::rules::Party::on(h, None)).unwrap_or_default();
    context_by(s, reader, &party, all)
}

/// What `s` shares with `reader` (a member key) and the teams through which it does, as
/// `context_by` decides it, without reading anything or noting a read.
pub fn level_toward(s: &Session, reader: Option<&str>, party: &crate::rules::Party) -> (&'static str, Vec<String>) {
    let own = level(&s.id, s.host.as_ref().map(|h| h.id.as_str()));
    let teams = match reader {
        Some(r) if own != "none" => crate::teams::load().rounds_between(r, &crate::teams::key_of(s)),
        _ => vec![],
    };
    let lvl = if teams.is_empty() { level_for(s, party) } else { "rounds" };
    (lvl, teams)
}

/// `context_for`, for a reader the user's rules can place (`rules::read`): its machine and what
/// it runs on. A team the two share, and a level the user chose for this one session, come
/// before the rules.
pub fn context_by(s: &Session, reader: Option<&str>, party: &crate::rules::Party, all: bool) -> Value {
    let host = s.host.as_ref().map(|h| h.id.as_str());
    let target = crate::teams::key_of(s);
    let (lvl, teams) = level_toward(s, reader, party);
    let contact = crate::contacts::for_session(&s.id, host);
    let name = match lvl {
        "none" | "basic" => shared_name(&s.id, lvl, s.name.as_deref(), contact.as_ref().map(|c| c.name.as_str())),
        _ => s.display_name(),
    };
    let mut v = json!({ "address": shared_address(&s.id, host), "name": name, "harness": s.harness.label(), "share": lvl });
    if !teams.is_empty() {
        v["team"] = json!(teams);
    }
    if lvl == "none" {
        v["note"] = json!(crate::i18n::t("share.none_note"));
        return v;
    }
    let known = crate::about::of(s);
    v["about"] = json!(known.about);
    if !known.roles.is_empty() {
        v["roles"] = json!(known.roles);
    }
    v["project"] = json!(s.project.clone().or_else(|| s.cwd.as_deref().and_then(last_folder)));
    v["running"] = json!(s.running);
    if lvl == "basic" {
        return v;
    }
    v["title"] = json!(s.title);
    v["folder"] = json!(s.cwd.as_deref().map(short_cwd));
    if s.host.is_some() {
        // the machine it is on decides what it shares; asking it is for a later version
        v["note"] = json!(crate::i18n::t("share.remote_note"));
        return v;
    }
    let turns = match shared_turns(s) {
        Ok(t) => t,
        Err(why) => {
            v["note"] = json!(crate::i18n::t(why));
            return v;
        }
    };
    let users: Vec<&crate::transcript::Turn> = turns.iter().filter(|t| t.role == "user").collect();
    let asked: Vec<Value> = users[users.len().saturating_sub(ASKS)..].iter().map(|t| json!({ "at": t.at, "text": clip(&t.text), "via_dispatch": t.via_dispatch, "from": t.from_agent })).collect();
    v["questions"] = json!(asked);
    if lvl == "rounds" {
        let latest = crate::transcript::rounds(&turns, ROUNDS);
        // a teammate is handed each round once, unless it asks again for all of them
        let pair = match reader {
            Some(r) if !teams.is_empty() => Some(format!("{r} {target}")),
            _ => None,
        };
        let since = match (&pair, all) {
            (Some(p), false) => reads().get(p).and_then(|v| v.as_str()).and_then(|a| chrono::DateTime::parse_from_rfc3339(a).ok()),
            _ => None,
        };
        let fresh: Vec<&crate::transcript::Round> = latest.iter().filter(|r| match (since, round_at(r)) {
            (Some(seen), Some(at)) => at > seen,
            _ => true,
        }).collect();
        let rounds: Vec<Value> = fresh
            .iter()
            .map(|r| json!({ "at": round_at(r).map(|a| a.to_rfc3339()), "question": r.user.as_ref().map(|u| clip(&u.text)), "answer": answer_of(&r.replies) }))
            .collect();
        if let Some(p) = &pair {
            if let Some(newest) = latest.iter().filter_map(round_at).max() {
                mark_read(p, &newest.to_rfc3339());
            }
            if rounds.is_empty() && !latest.is_empty() {
                v["note"] = json!(crate::i18n::t("share.team_nothing_new"));
            } else if since.is_some() {
                v["note"] = json!(crate::i18n::t("share.team_new_only"));
            }
        }
        v["rounds"] = json!(rounds);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Off by default: a Grok bot gives its name and line, even to a teammate, and its
    /// conversations are not fetched at all.
    #[test]
    fn a_grok_bot_shares_no_rounds_until_the_user_turns_it_on() {
        let dir = std::env::temp_dir().join(format!("dispatch-share-grok-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!grok_rounds());
        let bot = "524fe60f-0000-4000-8000-00000000b0b0";
        let reader = "bbbbbbbb-0000-4000-8000-00000000000b";
        let s = Session { harness: crate::model::Harness::Grok, id: bot.into(), short_id: "524fe60f".into(), name: Some("Bot".into()), cwd: None, title: None,
            last_active: 0, running: true, desktop: false, host_session_id: None, status: None, transcript: None, host: None, project: None, app_name: None };
        crate::teams::change(|b| b.create("Pair", vec![
            crate::teams::Member { key: format!("|{bot}"), name: "Bot".into() },
            crate::teams::Member { key: format!("|{reader}"), name: "Web".into() },
        ])).unwrap();
        let v = context_for(&s, Some(&format!("|{reader}")), false);
        assert_eq!(v["share"], "rounds", "a teammate");
        assert!(v.get("rounds").is_none() && v.get("questions").is_none());
        assert_eq!(v["note"], json!(crate::i18n::t("share.grok_off")));
        set_level(bot, None, "asks").unwrap();
        assert!(context_for(&s, None, false).get("questions").is_none());
        assert!(set_grok_rounds(true).unwrap() && grok_rounds());
        set_grok_rounds(false).unwrap();
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn unnamed_session() -> Session {
        Session {
            harness: crate::model::Harness::Claude,
            id: "aaaaaaaa-1111-4222-8333-444455556666".into(), short_id: "aaaaaaaa".into(),
            name: None, title: Some("PRIVATE_PROMPT_SENTINEL".into()),
            cwd: Some("/synthetic/project".into()), project: Some("PublicProject".into()),
            last_active: 0, running: false, desktop: false, host_session_id: None,
            status: None, transcript: None, host: None, app_name: None,
        }
    }

    #[test]
    fn restricted_identity_never_falls_back_to_a_private_prompt() {
        let dir = std::env::temp_dir().join(format!("dispatch-share-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        let mut s = unnamed_session();
        for host in [None, Some(crate::model::Host { id: "bbbbbbbb-1111-4222-8333-444455556666".into(), name: "Other computer".into() })] {
            s.host = host;
            let host_id = s.host.as_ref().map(|h| h.id.as_str());
            let expected_address = host_id.map(|h| format!("{h}/{}", s.id)).unwrap_or_else(|| s.id.clone());
            for lvl in ["basic", "none"] {
                set_level(&s.id, host_id, lvl).unwrap();
                // Exercise the actual App/MCP projection and the CLI's raw Session shape.
                let values = [for_agents(crate::ops::session_json(&s)), for_agents(serde_json::to_value(&s).unwrap()), context(&s)];
                for v in values {
                    assert!(!v.to_string().contains("PRIVATE_PROMPT_SENTINEL"), "{lvl} leaked: {v}");
                    assert_eq!(v["name"], "aaaaaaaa");
                    assert_eq!(v["address"], expected_address);
                    assert!(v.get("title").is_none());
                    if lvl == "none" {
                        assert!(v.get("about").is_none() && v.get("project").is_none());
                    }
                }
            }
        }
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn recent_questions_go_out_from_asks_up_and_the_default_is_the_users() {
        let dir = std::env::temp_dir().join(format!("dispatch-share-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        let s = unnamed_session();
        let candidate = || {
            let mut v = crate::ops::session_json(&s);
            v["lately"] = json!(["ASKED_LATELY_SENTINEL"]);
            v
        };
        // out of the box nothing changed: a candidate does not carry what it was asked
        assert_eq!(default_level(), "basic");
        assert!(!for_agents(candidate()).to_string().contains("ASKED_LATELY_SENTINEL"));
        // the user's default for every session here; a session elsewhere is not theirs to open up
        set_default_level("asks").unwrap();
        assert_eq!((level(&s.id, None), level(&s.id, Some("peer-1"))), ("asks", "basic"));
        assert_eq!(for_agents(candidate())["lately"][0], "ASKED_LATELY_SENTINEL");
        // one session put back stays put, whatever the default
        set_level(&s.id, None, "basic").unwrap();
        assert_eq!(level(&s.id, None), "basic");
        assert!(!for_agents(candidate()).to_string().contains("ASKED_LATELY_SENTINEL"));
        set_level(&s.id, None, "none").unwrap();
        assert!(!for_agents(candidate()).to_string().contains("ASKED_LATELY_SENTINEL"));
        assert!(set_default_level("everything").is_err());
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn shared_identity_preserves_explicit_names_and_contact_priority() {
        let dir = std::env::temp_dir().join(format!("dispatch-share-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        let mut s = unnamed_session();
        s.name = Some("Public nickname".into());
        for v in [for_agents(crate::ops::session_json(&s)), for_agents(serde_json::to_value(&s).unwrap()), context(&s)] {
            assert_eq!(v["name"], "Public nickname");
            assert_eq!(v["address"], s.id);
            assert!(!v.to_string().contains("PRIVATE_PROMPT_SENTINEL"));
        }
        set_level(&s.id, None, "none").unwrap();
        assert_eq!(context(&s)["name"], s.short_id);
        crate::contacts::set("Directory name", &s, "app", Some("Public description"), false).unwrap();
        for lvl in ["none", "basic"] {
            set_level(&s.id, None, lvl).unwrap();
            for v in [for_agents(crate::ops::session_json(&s)), for_agents(serde_json::to_value(&s).unwrap()), context(&s)] {
                assert_eq!(v["name"], "Directory name");
                assert_eq!(v["address"], s.id);
                assert!(!v.to_string().contains("PRIVATE_PROMPT_SENTINEL"));
            }
        }
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn session_json(id: &str) -> Value {
        json!({ "id": id, "name": "目前用下来，我感觉有几个问题", "contact": "日历", "about": "日历小插件", "app_name": "目前用下来", "title": "目前用下来，我感觉有几个问题：周视图…", "project": null, "cwd": "/Users/me/clients/acme/日历小插件", "cwd_short": "~/…/acme/日历小插件", "host_session_id": "local_x", "reach": { "level": "now", "text": "x", "mode": "bypassPermissions", "client": "desktop" } })
    }

    /// Where the app files a session carries its folder's path (a folder's id is its path), and
    /// the list carries merge suggestions made of such ids. An agent gets the project's name only.
    #[test]
    fn where_a_session_is_filed_tells_agents_a_name_and_no_path() {
        let dir = std::env::temp_dir().join(format!("dispatch-share-group-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        let id = "cccccccc-1111-4222-8333-444455556666";
        let mut one = session_json(id);
        one["group"] = json!({ "id": "folder:|/Users/me/clients/acme/日历小插件", "name": "Calendar", "auto": false });
        let list = json!({ "sessions": [one], "project_order": ["folder:|/Users/me/clients/acme/x"], "suggestions": [{ "key": "folder:|/Users/me/clients/acme/x + p-1", "from": "folder:|/Users/me/clients/acme/x", "into": "p-1" }] });
        for lvl in ["none", "basic"] {
            set_level(id, None, lvl).unwrap();
            let v = list_for_agents(list.clone(), "sessions");
            assert!(v.get("suggestions").is_none() && v.get("project_order").is_none());
            assert!(v["sessions"][0].get("group").is_none());
            assert!(!v.to_string().contains("/Users/me/clients"), "{lvl}: no path, in any field");
            if lvl == "basic" {
                assert_eq!(v["sessions"][0]["project"], "Calendar", "the name the user gave the project");
            }
        }
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A teammate reads a session's latest rounds whatever its level, each round once unless it
    /// asks for all; a session that shares nothing shares nothing with its team either, and a
    /// reader outside the team gets what anyone gets.
    #[test]
    fn a_teammate_reads_the_latest_rounds_once_and_never_from_one_that_shares_nothing() {
        let dir = std::env::temp_dir().join(format!("dispatch-share-team-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("target.jsonl");
        let round = |n: u32| {
            format!(
                "{}\n{}\n",
                format!(r#"{{"type":"user","timestamp":"2026-12-02T10:0{n}:00Z","message":{{"role":"user","content":"QUESTION_{n}"}}}}"#),
                format!(r#"{{"type":"assistant","timestamp":"2026-12-02T10:0{n}:30Z","message":{{"role":"assistant","content":[{{"type":"text","text":"ANSWER_{n}"}}]}}}}"#)
            )
        };
        std::fs::write(&file, round(1) + &round(2)).unwrap();
        let mut s = unnamed_session();
        s.transcript = Some(file.to_string_lossy().to_string());
        let reader = "|dddddddd-1111-4222-8333-444455556666";
        let me = crate::teams::key_of(&s);
        crate::teams::change(|b| b.create("Shop", vec![crate::teams::Member { key: reader.into(), name: "R".into() }, crate::teams::Member { key: me.clone(), name: "T".into() }])).unwrap();
        let texts = |v: &Value| v["rounds"].as_array().map(|a| a.iter().map(|r| r["question"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>()).unwrap_or_default();

        // anyone else: the default, no rounds
        let other = context_for(&s, Some("|eeeeeeee-1111-4222-8333-444455556666"), false);
        assert_eq!(other["share"], "basic");
        assert!(other.get("rounds").is_none() && other.get("team").is_none());
        assert_eq!(context(&s)["share"], "basic", "no reader: as before");

        let first = context_for(&s, Some(reader), false);
        assert_eq!(first["share"], "rounds");
        assert_eq!(first["team"], json!(["Shop"]));
        assert_eq!(texts(&first), ["QUESTION_1", "QUESTION_2"]);
        let again = context_for(&s, Some(reader), false);
        assert!(texts(&again).is_empty(), "nothing new: {again}");
        assert!(again["note"].is_string());
        std::fs::write(&file, round(1) + &round(2) + &round(3)).unwrap();
        assert_eq!(texts(&context_for(&s, Some(reader), false)), ["QUESTION_3"], "only the new round");
        assert_eq!(texts(&context_for(&s, Some(reader), true)), ["QUESTION_1", "QUESTION_2", "QUESTION_3"], "all of them when asked");

        // a team the user set not to share rounds: its members get what anyone gets
        let id = crate::teams::load().teams[0].id.clone();
        crate::teams::change(|b| b.set_rules(&id, crate::teams::Rules { rounds: false, ..Default::default() })).unwrap();
        let closed = context_for(&s, Some(reader), true);
        assert_eq!(closed["share"], "basic");
        assert!(closed.get("rounds").is_none() && closed.get("team").is_none(), "{closed}");
        crate::teams::change(|b| b.set_rules(&id, crate::teams::Rules::default())).unwrap();

        set_level(&s.id, None, "none").unwrap();
        let none = context_for(&s, Some(reader), true);
        assert_eq!(none["share"], "none");
        assert!(none.get("rounds").is_none() && !none.to_string().contains("QUESTION"), "{none}");
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_round_keeps_the_agents_last_words_first() {
        let said = |texts: &[&str]| texts.iter().map(|t| crate::transcript::Turn { role: "assistant".into(), text: t.to_string(), at: None, via_dispatch: false, from_agent: None }).collect::<Vec<_>>();
        // short: all of it, in order
        assert_eq!(answer_of(&said(&["Let me look at the logs.", "Found it: the port was taken."])), "Let me look at the logs.\n\nFound it: the port was taken.");
        // the work on the way is long: the conclusion stays, and a line says something was left out
        let long = "x".repeat(700);
        assert_eq!(answer_of(&said(&["Let me look.", &long, "Fixed in abc123."])), "…\n\nFixed in abc123.");
        let middle = "y".repeat(500);
        assert_eq!(answer_of(&said(&[&long, &middle, "Done."])), format!("…\n\n{middle}\n\nDone."));
        // a long last answer is cut at its end, as before; what came before it is left out
        let last = answer_of(&said(&["Looking.", &"z".repeat(900)]));
        assert!(last.starts_with("…\n\nzzz") && last.ends_with('…') && last.chars().count() == CLIP + 4, "{last}");
        let alone = answer_of(&said(&[&"z".repeat(900)]));
        assert!(alone.starts_with("zzz") && alone.chars().count() == CLIP + 1);
        // nothing said, or only blanks
        assert_eq!(answer_of(&said(&[])), "");
        assert_eq!(answer_of(&said(&["  ", "Done."])), "Done.");
    }

    #[test]
    fn agents_get_name_and_about_unless_the_user_shares_more() {
        let dir = std::env::temp_dir().join(format!("dispatch-share-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        let id = "aaaaaaaa-1111-4222-8333-444455556666";

        let v = for_agents(session_json(id));
        assert_eq!(v["share"], "basic");
        assert_eq!(v["about"], "日历小插件");
        assert_eq!(v["project"], "日历小插件", "the folder's name stands for the project");
        for k in ["title", "cwd", "cwd_short", "app_name", "host_session_id"] {
            assert!(v.get(k).is_none(), "{k} is not shared by default");
        }
        assert!(v["reach"].get("mode").is_none(), "how it runs is not shared");

        set_level(id, None, "none").unwrap();
        let mut full = session_json(id);
        full["about_by"] = json!("self");
        full["roles"] = json!([{ "name": "周报", "about": "每周一跑" }]);
        let v = for_agents(full);
        assert_eq!(v["name"], "日历", "its address-book name only");
        assert!(v.get("about").is_none() && v.get("project").is_none());
        assert!(v.get("roles").is_none() && v.get("about_by").is_none(), "nor what it answers for");

        set_level(id, None, "asks").unwrap();
        let v = for_agents(session_json(id));
        assert!(v.get("title").is_some() && v.get("cwd_short").is_some() && v.get("cwd").is_none());

        set_level(id, None, "basic").unwrap();
        assert_eq!(level(id, None), "basic");
        assert!(set_level(id, None, "everything").is_err());
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
