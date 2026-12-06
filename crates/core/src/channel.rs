//! Team channels: one post to every member of a team.
//!
//! A post is one dispatch with a copy for each member but the one who wrote it. The members it
//! names (`mentions`) are woken by theirs, as by any message. The others get a quiet copy
//! (`send::Request::quiet`), put away unread after a week. What becomes of a quiet copy is the
//! team's rule (`teams::Rules::channel`): by default it is not handed over (`held_back`), and
//! the member reads the channel when it needs to; a team set to reach every member hands it
//! over the next time the member speaks. Either way every machine holds every post, so the
//! channel reads the same on each. A team can keep each other informed without every note
//! costing every member a turn, or any tokens at all.
//!
//! A member of the team posts, or the user (in the app, or at a terminal). Copies between
//! members go without the review window, as any message within a team does
//! (`review::needed`). Each copy says it is a channel post and whether it names its reader
//! (`send::channel_text`).
//!
//! What a machine shows of a channel is what it holds: the posts with a copy for a member here,
//! and the ones written here.

use crate::i18n::t;
use crate::model::Session;
use crate::store::{self, Channel, Store};
use crate::teams::{Book, Member, Team};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

/// How long a quiet copy waits to be read before it is put away.
pub const QUIET_DAYS: i64 = 7;

/// The longest post, in characters: a channel is for notes, not documents.
pub const TEXT_MAX: usize = 4000;

/// Who writes a post: a session (its id and name), or the user.
#[derive(Debug, Clone)]
pub struct Poster {
    pub id: String,
    pub name: String,
}

impl Poster {
    fn person(&self) -> bool {
        matches!(self.id.as_str(), "app" | "cli")
    }

    fn key(&self) -> Option<String> {
        (!self.person()).then(|| crate::teams::member_key(None, &self.id))
    }
}

/// A quiet copy of a post that its team does not push (`teams::Rules::channel`): kept, shown in
/// the channel, never handed over by the hook or listed as unread in the inbox. Decided when it
/// would be handed over, by this machine's book, so a team's rule covers the copies already
/// waiting too.
pub fn held_back(book: &Book, l: &store::Letter) -> bool {
    !l.wake && l.channel.as_ref().is_some_and(|c| !book.pushes_all(&c.team))
}

/// `held_back`, reading the book only when there is a quiet post among `letters`.
pub fn without_held_back(letters: Vec<store::Letter>) -> Vec<store::Letter> {
    if !letters.iter().any(|l| !l.wake && l.channel.is_some()) {
        return letters;
    }
    let book = crate::teams::load();
    letters.into_iter().filter(|l| !held_back(&book, l)).collect()
}

/// The team a post is for: the one `query` names (its id, or its name, whole or in part), or,
/// with no query, the only one the poster is in. A session only finds the teams it is in.
pub fn pick<'a>(book: &'a Book, query: Option<&str>, me: Option<&str>) -> Result<&'a Team> {
    let mine: Vec<&Team> = match me {
        Some(k) => book.of(k),
        None => book.teams.iter().collect(),
    };
    if mine.is_empty() {
        return Err(anyhow!("{}", t(if me.is_some() { "channel.no_team" } else { "channel.no_teams" })));
    }
    let names = || mine.iter().map(|t| format!("「{}」", t.name)).collect::<Vec<_>>().join("、");
    let q = query.map(str::trim).filter(|q| !q.is_empty());
    let Some(q) = q else {
        return match mine.as_slice() {
            [one] => Ok(one),
            _ => Err(anyhow!("{}", t("channel.which_team").replace("{teams}", &names()))),
        };
    };
    let low = q.to_lowercase();
    let exact: Vec<&Team> = mine.iter().copied().filter(|t| t.id == q || t.name.to_lowercase() == low).collect();
    let found = if exact.is_empty() { mine.iter().copied().filter(|t| t.name.to_lowercase().contains(&low)).collect() } else { exact };
    match found.as_slice() {
        [one] => Ok(one),
        [] if me.is_some() && book.teams.iter().any(|t| t.id == q || t.name.to_lowercase() == low) => Err(anyhow!("{}", t("channel.not_member").replace("{team}", q))),
        [] => Err(anyhow!("{}", t("channel.no_such_team").replace("{q}", q).replace("{teams}", &names()))),
        _ => Err(anyhow!("{}", t("channel.which_team").replace("{teams}", &found.iter().map(|t| format!("「{}」", t.name)).collect::<Vec<_>>().join("、")))),
    }
}

/// A member as the post knows it: its key, the name to show, and its session when this machine
/// knows it now.
#[derive(Debug)]
struct Mate {
    key: String,
    name: String,
    session: Option<Session>,
    /// What else it answers to: its address-book name, its address.
    aliases: Vec<String>,
}

fn mates(team: &Team, all: &[Session], view: &crate::about::View) -> Vec<Mate> {
    crate::teams::distinct(&team.members)
        .into_iter()
        .map(|m: &Member| {
            let session = crate::ops::member_session(&m.key, all);
            let name = session.as_ref().map(|s| s.display_name()).unwrap_or_else(|| m.name.clone());
            let mut aliases = vec![m.name.clone()];
            if let Some(s) = &session {
                aliases.push(crate::ops::sure_address(s, view));
                aliases.push(s.address());
                aliases.extend(s.name.clone());
                aliases.extend(s.title.clone());
            }
            Mate { key: m.key.clone(), name, session, aliases }
        })
        .collect()
}

/// The member a mention means: by its key, its name or address, or the start of its session
/// id. An error when nobody, or more than one, answers to it.
fn mentioned<'a>(mates: &'a [Mate], q: &str) -> Result<&'a Mate> {
    let q = q.trim().trim_start_matches('@').trim();
    let low = q.to_lowercase();
    if let Some(m) = mates.iter().find(|m| m.key == q) {
        return Ok(m);
    }
    let by_name: Vec<&Mate> = mates.iter().filter(|m| m.name.to_lowercase() == low || m.aliases.iter().any(|a| a.to_lowercase() == low)).collect();
    let found: Vec<&Mate> = if !by_name.is_empty() {
        by_name
    } else if q.len() >= 4 {
        mates.iter().filter(|m| crate::teams::parts(&m.key).1.starts_with(&low)).collect()
    } else {
        vec![]
    };
    let names = || mates.iter().map(|m| format!("「{}」", m.name)).collect::<Vec<_>>().join("、");
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err(anyhow!("{}", t("channel.no_such_member").replace("{q}", q).replace("{members}", &names()))),
        _ => Err(anyhow!("{}", t("channel.which_member").replace("{q}", q))),
    }
}

/// Post `text` to a team's channel: a copy for every other member, the ones `mentions` names
/// woken by theirs. Members this machine cannot reach now are left out, and the answer says so.
pub fn post(store: &Store, team: Option<&str>, text: &str, mentions: &[String], from: &Poster) -> Result<Value> {
    let text = text.trim();
    if text.is_empty() {
        return Err(anyhow!("{}", t("channel.empty")));
    }
    if text.chars().count() > TEXT_MAX {
        return Err(anyhow!("{}", t("channel.too_long").replace("{n}", &TEXT_MAX.to_string())));
    }
    if crate::send::is_person(&from.id) && !from.person() {
        // `mcp`: a caller Dispatch could not tell. Only a member posts, or the user.
        return Err(anyhow!("{}", t("channel.unknown_caller")));
    }
    let book = crate::teams::load();
    let me = from.key();
    let team = pick(&book, team, me.as_deref())?.clone();
    let all = crate::discover::sessions();
    let view = crate::about::View::load();
    let mates = mates(&team, &all, &view);
    let mut named: Vec<&Mate> = vec![];
    for q in mentions.iter().filter(|q| !q.trim().is_empty()) {
        let m = mentioned(&mates, q)?;
        if Some(&m.key) != me.as_ref() && !named.iter().any(|x| x.key == m.key) {
            named.push(m);
        }
    }
    let channel = Channel { team: team.id.clone(), name: team.name.clone(), mentions: named.iter().map(|m| m.name.clone()).collect() };
    let to_all = team.rules.pushes_all();
    let dispatch_id = crate::send::new_id();
    let mut sent = vec![];
    let mut left_out = vec![];
    for m in mates.iter().filter(|m| Some(&m.key) != me.as_ref()) {
        let Some(to) = &m.session else {
            left_out.push(json!({ "name": m.name, "why": t("channel.unreachable") }));
            continue;
        };
        let wake = named.iter().any(|x| x.key == m.key);
        let rep = crate::send::send(
            store,
            crate::send::Request {
                to: to.clone(),
                from: from.id.clone(),
                from_name: from.name.clone(),
                text: text.to_string(),
                urgency: store::URGENCY_NORMAL.into(),
                dispatch_id: Some(dispatch_id.clone()),
                wait: false,
                allow_resume: false,
                deadline: (!wake).then(|| chrono::Duration::days(QUIET_DAYS)),
                review: true,
                quiet: !wake,
                channel: Some(channel.clone()),
            },
        )?;
        sent.push(json!({ "name": m.name, "address": to.address(), "named": wake, "pushed": wake || to_all, "letter_id": rep.letter_id, "route": rep.route, "detail": rep.detail }));
    }
    if sent.is_empty() {
        return Err(anyhow!("{}", t("channel.nobody").replace("{team}", &team.name)));
    }
    Ok(json!({
        "dispatch_id": dispatch_id,
        "team": { "id": team.id, "name": team.name },
        "named": channel.mentions,
        "sent": sent,
        "left_out": left_out,
        "note": t(if to_all { "channel.posted_note" } else { "channel.posted_note_named" }),
    }))
}

/// The latest `limit` posts in a team's channel that this machine holds, oldest first. Each is
/// one dispatch: who wrote it and when, what it says, whom it names and who got it.
pub fn posts(store: &Store, team: Option<&str>, limit: usize, me: Option<&str>) -> Result<Value> {
    let book = crate::teams::load();
    let team = pick(&book, team, me)?.clone();
    let mut letters: Vec<store::Letter> = store.list(None, false)?.into_iter().filter(|l| l.status != store::REVIEW && l.channel.as_ref().is_some_and(|c| c.team == team.id)).collect();
    letters.sort_by(|a, b| a.created.cmp(&b.created).then(a.path.cmp(&b.path)));
    let mut order: Vec<String> = vec![];
    let mut by: std::collections::HashMap<String, Vec<store::Letter>> = std::collections::HashMap::new();
    for l in letters {
        if !by.contains_key(&l.dispatch_id) {
            order.push(l.dispatch_id.clone());
        }
        by.entry(l.dispatch_id.clone()).or_default().push(l);
    }
    let skip = order.len().saturating_sub(limit.max(1));
    let list: Vec<Value> = order[skip..]
        .iter()
        .map(|d| {
            let copies = &by[d];
            let first = &copies[0];
            json!({
                "dispatch_id": d,
                "from": sender(first),
                "from_id": first.from,
                "by_user": crate::send::is_person(&first.from),
                "created": first.created,
                "body": first.body,
                "named": first.channel.as_ref().map(|c| c.mentions.clone()).unwrap_or_default(),
                "to": store::per_recipient(copies).into_iter().map(|(l, named)| json!({ "name": l.to_name, "status": crate::i18n::status_label(&l.status), "named": named, "held": store::pending(&l.status) && !named && held_back(&book, l) })).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({ "team": team_json(&team), "count": list.len(), "posts": list, "note": t("channel.posts_note") }))
}

/// A team as a channel answer names it: its introduction and brief go with it, for a member
/// that has not read them yet.
fn team_json(team: &Team) -> Value {
    let mut v = json!({ "id": team.id, "name": team.name });
    if !team.about.is_empty() {
        v["about"] = json!(team.about);
    }
    if !team.brief.is_empty() {
        v["brief"] = json!(team.brief);
    }
    v
}

/// The name a letter's sender goes by, with its machine when it is another one.
fn sender(l: &store::Letter) -> String {
    match &l.from_host_name {
        Some(h) if !crate::send::is_person(&l.from) => format!("{h}/{}", l.from_name),
        _ => l.from_name.clone(),
    }
}

/// What went on in a team, as far as this machine holds it, oldest first: the posts to its
/// channel, and the messages its members sent one another (replies included). One entry per
/// message sent, however many copies it had; `dispatch_id` opens its conversation.
pub fn activity(store: &Store, team_id: &str, limit: usize) -> Result<Value> {
    let book = crate::teams::load();
    let team = book.team(team_id).ok_or_else(|| anyhow!("no such team: {team_id}"))?.clone();
    // a member by its session id, whichever machine it was put in from (`teams::same`)
    let ids: std::collections::HashSet<String> = team.members.iter().map(|m| crate::teams::parts(&m.key).1.to_lowercase()).collect();
    let member = |k: &str| ids.contains(&crate::teams::parts(k).1.to_lowercase());
    let from_key = |l: &store::Letter| crate::teams::member_key(l.from_host.as_deref(), &l.from);
    let to_key = |l: &store::Letter| crate::teams::member_key(l.to_host.as_deref(), &l.to);
    let mut letters: Vec<store::Letter> = store
        .list(None, false)?
        .into_iter()
        .filter(|l| l.status != store::REVIEW)
        .filter(|l| match &l.channel {
            Some(c) => c.team == team.id,
            None => {
                let (a, b) = (from_key(l), to_key(l));
                !crate::teams::same(&a, &b) && member(&a) && member(&b)
            }
        })
        .collect();
    letters.sort_by(|a, b| a.created.cmp(&b.created).then(a.path.cmp(&b.path)));
    // the copies of one message: same conversation, same sender, same words
    let mut order: Vec<(String, String, String)> = vec![];
    let mut by: std::collections::HashMap<(String, String, String), Vec<store::Letter>> = std::collections::HashMap::new();
    for l in letters {
        let k = (l.dispatch_id.clone(), from_key(&l), l.body.clone());
        if !by.contains_key(&k) {
            order.push(k.clone());
        }
        by.entry(k).or_default().push(l);
    }
    // a conversation's first message is the one that opened it; later ones answer it
    let mut opened: std::collections::HashSet<String> = std::collections::HashSet::new();
    let entries: Vec<Value> = order
        .iter()
        .map(|k| {
            let copies = &by[k];
            let first = &copies[0];
            let reply = !opened.insert(k.0.clone());
            json!({
                "dispatch_id": first.dispatch_id,
                "kind": if first.channel.is_some() { "post" } else { "message" },
                "reply": reply,
                "from": sender(first),
                "from_key": (!crate::send::is_person(&first.from)).then(|| from_key(first)),
                "by_user": crate::send::is_person(&first.from),
                "created": first.created,
                "body": first.body,
                "named": first.channel.as_ref().map(|c| c.mentions.clone()).unwrap_or_default(),
                "to": store::per_recipient(copies).into_iter().map(|(l, named)| json!({ "name": l.to_name, "status": crate::i18n::status_label(&l.status), "kind": l.status, "held": store::pending(&l.status) && !named && held_back(&book, l) })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let skip = entries.len().saturating_sub(limit.max(1));
    Ok(json!({ "team": team_json(&team), "count": entries.len(), "entries": entries[skip..] }))
}

/// When something last went on in each team, as a letter's `created`: the newest post to its
/// channel or message between two of its members, leaving out what still waits for the user's
/// review (as `activity` does). One pass over the letters, for the mark on a team in the sidebar.
pub fn latest(store: &Store) -> Result<std::collections::HashMap<String, String>> {
    let book = crate::teams::load();
    let teams: Vec<(String, std::collections::HashSet<String>)> =
        book.teams.iter().map(|t| (t.id.clone(), t.members.iter().map(|m| crate::teams::parts(&m.key).1.to_lowercase()).collect())).collect();
    let mut out: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut bump = |team: &str, at: &str| {
        let e = out.entry(team.to_string()).or_default();
        if at > e.as_str() {
            *e = at.to_string();
        }
    };
    for l in store.list(None, false)? {
        if l.status == store::REVIEW {
            continue;
        }
        if let Some(c) = &l.channel {
            bump(&c.team, &l.created);
            continue;
        }
        let a = crate::teams::member_key(l.from_host.as_deref(), &l.from);
        let b = crate::teams::member_key(l.to_host.as_deref(), &l.to);
        if crate::teams::same(&a, &b) {
            continue;
        }
        let (a, b) = (crate::teams::parts(&a).1.to_lowercase(), crate::teams::parts(&b).1.to_lowercase());
        for (id, ids) in &teams {
            if ids.contains(&a) && ids.contains(&b) {
                bump(id, &l.created);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn team(name: &str, keys: &[&str]) -> Team {
        Team { id: format!("t-{name}"), name: name.into(), members: keys.iter().map(|k| Member { key: k.to_string(), name: format!("m{k}") }).collect(), created: 1, ..Default::default() }
    }

    /// By default a post is handed to the members it names only: the others' copies are kept
    /// for the channel and the hook leaves them. A team set to reach everyone hands them over.
    #[test]
    fn a_post_reaches_the_members_it_names_unless_the_team_pushes_to_all() {
        let dir = std::env::temp_dir().join(format!("dispatch-team-push-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open();
        let (a, b) = ("aaaa1111-0000-4000-8000-0000000000a1", "bbbb2222-0000-4000-8000-0000000000b2");
        let id = crate::teams::change(|bk| bk.create("Shop", vec![Member { key: format!("|{a}"), name: "A".into() }, Member { key: format!("|{b}"), name: "B".into() }])).unwrap();
        let ch = format!("channel: {}\n", serde_json::to_string(&Channel { team: id.clone(), name: "Shop".into(), mentions: vec![] }).unwrap());
        let put = |n: &str, wake: bool, ch: &str| {
            let mut l = crate::store::parse(&format!("---\nid: {n}\ndispatch_id: d-{n}\nfrom: {a}\nfrom_name: A\nto: {b}\nto_name: B\nurgency: 普通\nwake: {wake}\nstatus: 未读\ncreated: 2026-12-06 10:00\ndeadline: 2999-01-01 00:00\n{ch}---\nnote {n}\n")).unwrap();
            store.write_letter(&mut l).unwrap();
        };
        put("quiet", false, &ch);
        put("named", true, &ch);
        put("plain", false, "");
        let ids = |v: Vec<store::Letter>| {
            let mut v: Vec<String> = v.into_iter().map(|l| l.id).collect();
            v.sort();
            v
        };
        let unread = || store.list(Some(b), true).unwrap();
        assert_eq!(ids(without_held_back(unread())), vec!["named".to_string(), "plain".to_string()], "the quiet post is not handed over");
        let inbox = crate::ops::inbox(&store, Some(b), false).unwrap();
        assert_eq!(inbox["count"], 2, "nor listed as unread");
        assert_eq!(crate::ops::inbox(&store, Some(b), true).unwrap()["count"], 3, "but there with all");
        let posts = posts(&store, Some(&id), 10, None).unwrap();
        let mut held: Vec<(String, bool)> = posts["posts"].as_array().unwrap().iter().map(|p| (p["body"].as_str().unwrap().to_string(), p["to"][0]["held"].as_bool().unwrap())).collect();
        held.sort();
        assert_eq!(held, vec![("note named".to_string(), false), ("note quiet".to_string(), true)], "the channel shows the quiet copy as kept, not handed over");
        // the user sets the team to reach every member: the waiting copy is handed over too
        crate::teams::change(|bk| bk.set_rules(&id, crate::teams::Rules { channel: crate::teams::CHANNEL_ALL.into(), ..Default::default() })).unwrap();
        assert_eq!(without_held_back(unread()).len(), 3);
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A post that reached one session twice (a Grok bot put in the team from two machines,
    /// before 0.1.29) is one row: the copy that got furthest, named when either copy was.
    #[test]
    fn a_post_shows_each_recipient_once() {
        let _g = crate::i18n::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("dispatch-team-once-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open();
        let (a, c, d) = ("aaaa1111-0000-4000-8000-0000000000a1", "cccc3333-0000-4000-8000-0000000000c3", "dddd4444-0000-4000-8000-0000000000d4");
        let id = crate::teams::change(|bk| bk.create("Shop", vec![Member { key: format!("|{a}"), name: "A".into() }, Member { key: format!("|{c}"), name: "C".into() }, Member { key: format!("|{d}"), name: "D".into() }])).unwrap();
        let ch = format!("channel: {}\n", serde_json::to_string(&Channel { team: id.clone(), name: "Shop".into(), mentions: vec!["C".into()] }).unwrap());
        let put = |n: &str, to: &str, wake: bool, status: &str, extra: &str| {
            let mut l = crate::store::parse(&format!("---\nid: {n}\ndispatch_id: d-1\nfrom: {a}\nfrom_name: A\nto: {to}\nto_name: {to}\nurgency: 普通\nwake: {wake}\nstatus: {status}\ncreated: 2026-12-04 20:19\ndeadline: 2999-01-01 00:00\n{ch}{extra}---\nnew endpoint\n")).unwrap();
            store.write_letter(&mut l).unwrap();
        };
        // C, named: replied through the other machine's copy, delivered here through this one
        put("c1", c, false, store::REPLIED, "to_host: p1\nto_host_name: mini\n");
        put("c2", c, true, store::DELIVERED_GROK, "");
        // D, not named: delivered through one copy, the other still unread
        put("d1", d, false, store::DELIVERED_GROK, "to_host: p1\nto_host_name: mini\n");
        put("d2", d, false, store::UNREAD, "");
        let row = |v: &Value| (v["name"].as_str().unwrap().to_string(), v["status"].as_str().unwrap().to_string(), v["named"].as_bool().unwrap());
        let posts = posts(&store, Some(&id), 10, None).unwrap();
        let to: Vec<(String, String, bool)> = posts["posts"][0]["to"].as_array().unwrap().iter().map(row).collect();
        let label = |s: &str| crate::i18n::status_label(s).to_string();
        assert_eq!(to, vec![(c.to_string(), label(store::REPLIED), true), (d.to_string(), label(store::DELIVERED_GROK), false)]);
        let v = activity(&store, &id, 10).unwrap();
        let kinds: Vec<&str> = v["entries"][0]["to"].as_array().unwrap().iter().map(|r| r["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, vec![store::REPLIED, store::DELIVERED_GROK], "the team page too");
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_post_finds_its_team_by_name_or_alone_and_only_among_the_posters() {
        let _g = crate::i18n::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::i18n::set(crate::i18n::Lang::En);
        let book = Book { teams: vec![team("Shop", &["|a", "|b"]), team("Docs", &["|a", "|c"]), team("Ops", &["|c", "|d"])], ..Default::default() };
        assert!(pick(&book, None, Some("|a")).is_err(), "two teams: say which");
        assert_eq!(pick(&book, Some("shop"), Some("|a")).unwrap().id, "t-Shop", "by name, any case");
        assert_eq!(pick(&book, Some("t-Docs"), Some("|a")).unwrap().name, "Docs", "by id");
        assert_eq!(pick(&book, Some("Do"), Some("|a")).unwrap().name, "Docs", "by part of a name");
        assert_eq!(pick(&book, None, Some("|b")).unwrap().name, "Shop", "one team: that one");
        let e = pick(&book, Some("Ops"), Some("|a")).unwrap_err().to_string();
        assert!(e.contains("not a member"), "a team it is not in: {e}");
        assert!(pick(&book, None, Some("|z")).is_err(), "in no team");
        assert_eq!(pick(&book, Some("Ops"), None).unwrap().name, "Ops", "the user may post to any team");
    }

    #[test]
    fn a_teams_activity_is_its_posts_and_what_its_members_wrote_each_other() {
        let dir = std::env::temp_dir().join(format!("dispatch-team-activity-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open();
        // a and c here, b on a paired machine; d is in no team
        let (a, b, c, d) = ("aaaa1111-0000-4000-8000-000000000001", "bbbb2222-0000-4000-8000-000000000002", "cccc3333-0000-4000-8000-000000000003", "dddd4444-0000-4000-8000-000000000004");
        let id = crate::teams::change(|bk| bk.create("Shop", vec![Member { key: format!("|{a}"), name: "A".into() }, Member { key: format!("p1|{b}"), name: "B".into() }, Member { key: format!("|{c}"), name: "C".into() }])).unwrap();
        crate::teams::change(|bk| bk.describe(&id, "The shop", "Ship on Fridays.")).unwrap();
        let mut n = 0;
        let mut put = |dispatch: &str, from: &str, to: &str, created: &str, body: &str, extra: &str| {
            n += 1;
            let mut l = crate::store::parse(&format!("---\nid: l{n}\ndispatch_id: {dispatch}\nfrom: {from}\nfrom_name: {from}\nto: {to}\nto_name: {to}\nurgency: 普通\nstatus: 已送达\ncreated: {created}\n{extra}---\n{body}\n")).unwrap();
            store.write_letter(&mut l).unwrap();
        };
        // a writes to b (on the other machine), b answers in the same conversation
        put("d1", a, b, "2026-12-03 10:00", "API moved to v2", "to_host: p1\nto_host_name: mini\n");
        put("d1", b, a, "2026-12-03 10:05", "noted", "from_host: p1\nfrom_host_name: mini\n");
        // the user posts to the channel: a copy each for a, b and c
        let ch = format!("channel: {}\n", serde_json::to_string(&Channel { team: id.clone(), name: "Shop".into(), mentions: vec!["C".into()] }).unwrap());
        for to in [a, c] {
            put("d2", "app", to, "2026-12-03 11:00", "freeze on Friday", &ch);
        }
        // not the team's: a member and an outsider, the user and a member, a session and itself
        put("d3", a, d, "2026-12-03 12:00", "outside", "");
        put("d4", "app", c, "2026-12-03 12:01", "from the user", "");
        put("d5", c, c, "2026-12-03 12:02", "to myself", "");

        let v = activity(&store, &id, 50).unwrap();
        let rows: Vec<(String, String, bool, usize)> = v["entries"].as_array().unwrap().iter().map(|e| (e["kind"].as_str().unwrap().to_string(), e["body"].as_str().unwrap().to_string(), e["reply"].as_bool().unwrap(), e["to"].as_array().unwrap().len())).collect();
        assert_eq!(rows, vec![("message".into(), "API moved to v2".into(), false, 1), ("message".into(), "noted".into(), true, 1), ("post".into(), "freeze on Friday".into(), false, 2)]);
        assert_eq!(v["entries"][1]["from"], format!("mini/{b}"), "with its machine");
        assert_eq!(v["entries"][2]["by_user"], true);
        assert_eq!(v["entries"][2]["named"], json!(["C"]));
        assert_eq!((v["team"]["about"].as_str(), v["team"]["brief"].as_str()), (Some("The shop"), Some("Ship on Fridays.")));
        assert_eq!(activity(&store, &id, 1).unwrap()["entries"].as_array().unwrap().len(), 1, "the latest only");
        assert!(activity(&store, "t-none", 5).is_err());
        // the newest of what the page shows, not the messages outside the team after it
        assert_eq!(latest(&store).unwrap().get(&id).map(String::as_str), Some("2026-12-03 11:00"));
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_mention_means_one_member_by_name_or_id() {
        let _g = crate::i18n::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::i18n::set(crate::i18n::Lang::En);
        let mk = |key: &str, name: &str| Mate { key: key.into(), name: name.into(), session: None, aliases: vec![format!("{name} alias")] };
        let mates = vec![mk("|aaaa1111-0000", "Shop web"), mk("p1|bbbb2222-0000", "Shop API"), mk("|aaaa9999-0000", "Docs")];
        assert_eq!(mentioned(&mates, "@shop web").unwrap().name, "Shop web");
        assert_eq!(mentioned(&mates, "Shop API alias").unwrap().name, "Shop API");
        assert_eq!(mentioned(&mates, "bbbb2222").unwrap().name, "Shop API", "the start of its session id");
        assert!(mentioned(&mates, "aaaa").unwrap_err().to_string().contains("more than one"));
        assert!(mentioned(&mates, "Shop").is_err(), "a name only in part is no mention");
    }
}
