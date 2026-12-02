//! Teams: sessions the user put together.
//!
//! A team is a name and its members. A member is a session, on this machine or on a paired
//! one (`<machine>|<session id>`, the machine empty for this one), and nothing else: there is
//! no role a session holds for a while and hands on. When a session is gone its member stays
//! in the list, shown as gone, until the user takes it out or puts another session in.
//!
//! What being in a team means:
//!
//! - members write to each other without the review window (`review::needed`): making a team
//!   is the user saying so for every pair in it, in both directions. Whether such a message
//!   counts as the user's own word is another matter (`send::users_word`);
//! - a member is told who its teammates are and finds them first (`ops::whoami`, `ops::find`).
//!
//! Only the user makes or changes a team, in the app: a session that could put itself into
//! one would be granting itself the right to write unseen. Dispatch suggests teams
//! (`suggestions`: sessions lately at work on the same thing) and never makes one.
//!
//! Stored in `teams.json` in the store folder. Paired machines keep one book between them:
//! they compare `updated` and the newer book wins on both (`peer::sync_teams`). On the wire
//! every machine goes by its id; on disk the machine the file is on is the empty id.

use crate::model::{Harness, Session};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Member {
    /// `<machine>|<session id>`, the machine empty for this one.
    pub key: String,
    /// What it was called when it was put in: all there is to show once the session is gone.
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Team {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub members: Vec<Member>,
    /// When the user made it (ms since 1970).
    #[serde(default)]
    pub created: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Book {
    #[serde(default)]
    pub teams: Vec<Team>,
    /// Suggestions the user turned down (`Suggestion::key`).
    #[serde(default)]
    pub dismissed: Vec<String>,
    /// When the user last changed the book (ms since 1970): which copy is newer.
    #[serde(default)]
    pub updated: i64,
}

/// A team has at most this many members, and a name at most this long.
pub const MEMBERS_MAX: usize = 50;
pub const NAME_MAX: usize = 60;

pub fn member_key(host: Option<&str>, id: &str) -> String {
    format!("{}|{}", host.unwrap_or(""), id.trim().to_lowercase())
}

pub fn key_of(s: &Session) -> String {
    member_key(s.host.as_ref().map(|h| h.id.as_str()), &s.id)
}

/// A member key's machine (None for this one) and session id.
pub fn parts(key: &str) -> (Option<&str>, &str) {
    match key.split_once('|') {
        Some((host, id)) => (Some(host).filter(|h| !h.is_empty()), id),
        None => (None, key),
    }
}

fn clean_key(key: &str) -> Result<String> {
    let (host, id) = parts(key.trim());
    if id.trim().is_empty() || !key.contains('|') {
        return Err(anyhow!("not a member: {key}"));
    }
    Ok(member_key(host, id))
}

fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(anyhow!("a team needs a name"));
    }
    Ok(name.chars().take(NAME_MAX).collect())
}

impl Book {
    pub fn team(&self, id: &str) -> Option<&Team> {
        self.teams.iter().find(|t| t.id == id)
    }

    /// The teams this member is in.
    pub fn of(&self, key: &str) -> Vec<&Team> {
        self.teams.iter().filter(|t| t.members.iter().any(|m| m.key == key)).collect()
    }

    /// Whether two different members are in one team.
    pub fn together(&self, a: &str, b: &str) -> bool {
        a != b && self.teams.iter().any(|t| t.members.iter().any(|m| m.key == a) && t.members.iter().any(|m| m.key == b))
    }

    /// The names of the teams two different members are both in.
    pub fn shared(&self, a: &str, b: &str) -> Vec<String> {
        if a == b {
            return vec![];
        }
        self.teams.iter().filter(|t| t.members.iter().any(|m| m.key == a) && t.members.iter().any(|m| m.key == b)).map(|t| t.name.clone()).collect()
    }

    /// A new team of at least two members. Returns its id.
    pub fn create(&mut self, name: &str, members: Vec<Member>) -> Result<String> {
        let name = clean_name(name)?;
        let mut list: Vec<Member> = vec![];
        for m in members {
            let key = clean_key(&m.key)?;
            if !list.iter().any(|x| x.key == key) {
                list.push(Member { key, name: m.name.trim().to_string() });
            }
        }
        if list.len() < 2 {
            return Err(anyhow!("a team needs at least two members"));
        }
        if list.len() > MEMBERS_MAX {
            return Err(anyhow!("a team has at most {MEMBERS_MAX} members"));
        }
        let id = format!("t-{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
        self.teams.push(Team { id: id.clone(), name, members: list, created: crate::model::now_ms() });
        Ok(id)
    }

    fn team_mut(&mut self, id: &str) -> Result<&mut Team> {
        self.teams.iter_mut().find(|t| t.id == id).ok_or_else(|| anyhow!("no such team: {id}"))
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<()> {
        let name = clean_name(name)?;
        self.team_mut(id)?.name = name;
        Ok(())
    }

    pub fn delete(&mut self, id: &str) -> Result<()> {
        self.team_mut(id)?;
        self.teams.retain(|t| t.id != id);
        Ok(())
    }

    pub fn add(&mut self, id: &str, member: Member) -> Result<()> {
        let key = clean_key(&member.key)?;
        let team = self.team_mut(id)?;
        if team.members.iter().any(|m| m.key == key) {
            return Ok(());
        }
        if team.members.len() >= MEMBERS_MAX {
            return Err(anyhow!("a team has at most {MEMBERS_MAX} members"));
        }
        team.members.push(Member { key, name: member.name.trim().to_string() });
        Ok(())
    }

    /// Take a member out. The team stays, even with one member left: the user made it, and
    /// only they undo it.
    pub fn remove(&mut self, id: &str, key: &str) -> Result<()> {
        let key = clean_key(key)?;
        self.team_mut(id)?.members.retain(|m| m.key != key);
        Ok(())
    }

    pub fn dismiss(&mut self, key: &str) {
        if !self.dismissed.iter().any(|k| k == key) {
            self.dismissed.push(key.to_string());
        }
    }
}

fn path() -> PathBuf {
    crate::store::Store::open().root().join("teams.json")
}

pub fn load() -> Book {
    load_at(&path())
}

pub fn load_at(path: &std::path::Path) -> Book {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_at(path: &std::path::Path, book: &Book) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(book)? + "\n")?;
    Ok(())
}

/// Change the book on disk, and note when: the newer book is the one paired machines keep.
pub fn change<T>(f: impl FnOnce(&mut Book) -> Result<T>) -> Result<T> {
    let p = path();
    let mut book = load_at(&p);
    let out = f(&mut book)?;
    book.updated = crate::model::now_ms().max(book.updated + 1);
    save_at(&p, &book)?;
    Ok(out)
}

/// Take another machine's book as this machine's, as it is (its `updated` included).
pub fn adopt(book: &Book) -> Result<()> {
    save_at(&path(), book)
}

fn rehosted(book: &Book, f: impl Fn(&str) -> String) -> Book {
    let rehost = |key: &str| match key.split_once('|') {
        Some((host, rest)) => format!("{}|{rest}", f(host)),
        None => key.to_string(),
    };
    Book {
        teams: book.teams.iter().map(|t| Team { id: t.id.clone(), name: t.name.clone(), created: t.created, members: t.members.iter().map(|m| Member { key: rehost(&m.key), name: m.name.clone() }).collect() }).collect(),
        // a suggestion is known by a repository or a project, which name no machine, or by
        // one machine's folder (`Suggestion::key`)
        dismissed: book.dismissed.iter().map(|k| match k.strip_prefix("folder:") { Some(rest) => format!("folder:{}", rehost(rest)), None => k.clone() }).collect(),
        updated: book.updated,
    }
}

/// The book as another machine reads it: every machine by its id, this one (`me`) included.
pub fn to_wire(book: &Book, me: &str) -> Book {
    rehosted(book, |h| if h.is_empty() { me.to_string() } else { h.to_string() })
}

/// A book from the wire as this machine (`me`) keeps it: this machine is the empty id.
pub fn from_wire(book: &Book, me: &str) -> Book {
    rehosted(book, |h| if h == me { String::new() } else { h.to_string() })
}

/// A team Dispatch proposes: sessions lately at work on the same thing. Made only when the
/// user says so.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Suggestion {
    /// What the sessions have in common, the same on every machine: how a suggestion the
    /// user turned down is known again.
    pub key: String,
    pub name: String,
    /// `machines` when the work is on more than one machine, else `project`.
    pub why: &'static str,
    pub members: Vec<Member>,
}

/// A session counts as lately at work when it runs now or did something in this long.
const LATELY_MS: i64 = 14 * 24 * 3600 * 1000;
/// A suggestion names at most this many sessions (the most recent), and at most this many
/// suggestions are made at a time.
const SUGGEST_MEMBERS: usize = 6;
const SUGGEST_MAX: usize = 3;

/// Teams worth proposing. Sessions are at the same work when the user filed them in one
/// project, or when their folders are the same repository (`repo`: a digest of where the
/// folder's code comes from, the same on every machine that has it). Of each such group the
/// sessions lately at work are proposed, when there are at least two, the user has not turned
/// the group down, and no team has them all already. Work on two machines first: that is
/// where sessions most need each other. Bots are left out (nothing says what they work on);
/// the user can still put one in by hand.
pub fn suggestions(book: &Book, sessions: &[Session], filing: &crate::projects::Book, repo: &dyn Fn(&Session) -> Option<String>, now_ms: i64) -> Vec<Suggestion> {
    // each session with what it has in common with others: its project, its repository
    struct At<'a> {
        s: &'a Session,
        keys: Vec<String>,
        name: String,
        named: bool,
    }
    let mut at: Vec<At> = vec![];
    for s in sessions {
        if s.harness == Harness::Grok || !(s.running || now_ms - s.last_active <= LATELY_MS) {
            continue;
        }
        let g = filing.group_of(s);
        let mut keys = vec![];
        if !g.name.is_empty() {
            // a folder's id names its machine; a project the user made does not
            keys.push(if g.auto { format!("folder:{}", key_of_folder(s)) } else { format!("project:{}", g.id) });
        }
        if let Some(r) = repo(s) {
            keys.push(format!("repo:{r}"));
        }
        if !keys.is_empty() {
            at.push(At { s, keys, name: g.name, named: !g.auto });
        }
    }
    // sessions that share a key are one group
    let mut group: Vec<usize> = (0..at.len()).collect();
    fn root(group: &mut [usize], mut i: usize) -> usize {
        while group[i] != i {
            group[i] = group[group[i]];
            i = group[i];
        }
        i
    }
    let mut first: HashMap<&str, usize> = HashMap::new();
    for (i, a) in at.iter().enumerate() {
        for k in &a.keys {
            match first.get(k.as_str()) {
                Some(&j) => {
                    let (ri, rj) = (root(&mut group, i), root(&mut group, j));
                    group[ri] = rj;
                }
                None => {
                    first.insert(k, i);
                }
            }
        }
    }
    let mut by_root: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..at.len() {
        let r = root(&mut group, i);
        by_root.entry(r).or_default().push(i);
    }
    let mut out: Vec<(usize, usize, i64, Suggestion)> = vec![];
    for mut list in by_root.into_values() {
        if list.len() < 2 {
            continue;
        }
        list.sort_by(|&a, &b| at[b].s.running.cmp(&at[a].s.running).then(at[b].s.last_active.cmp(&at[a].s.last_active)));
        // what the group is known by on every machine: a repository or a project the user
        // made, never a folder's path
        let keys: BTreeSet<&str> = list.iter().flat_map(|&i| at[i].keys.iter().map(String::as_str)).filter(|k| !k.starts_with("folder:")).collect();
        let key = match keys.iter().next() {
            Some(k) => k.to_string(),
            // one untouched folder on one machine: known by its place
            None => at[list[0]].keys[0].clone(),
        };
        if book.dismissed.contains(&key) {
            continue;
        }
        let name = list.iter().find(|&&i| at[i].named).or(list.first()).map(|&i| at[i].name.clone()).unwrap_or_default();
        list.truncate(SUGGEST_MEMBERS);
        let members: Vec<Member> = list.iter().map(|&i| Member { key: key_of(at[i].s), name: at[i].s.display_name() }).collect();
        if book.teams.iter().any(|t| members.iter().all(|m| t.members.iter().any(|x| x.key == m.key))) {
            continue;
        }
        let machines: BTreeSet<Option<&str>> = list.iter().map(|&i| at[i].s.host.as_ref().map(|h| h.id.as_str())).collect();
        let latest = list.iter().map(|&i| at[i].s.last_active).max().unwrap_or(0);
        out.push((machines.len(), members.len(), latest, Suggestion { key, name, why: if machines.len() > 1 { "machines" } else { "project" }, members }));
    }
    out.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(b.2.cmp(&a.2)).then(a.3.key.cmp(&b.3.key)));
    out.into_iter().take(SUGGEST_MAX).map(|x| x.3).collect()
}

/// `<machine>|<folder>` of a session with a folder (the machine empty for this one).
fn key_of_folder(s: &Session) -> String {
    format!("{}|{}", s.host.as_ref().map(|h| h.id.as_str()).unwrap_or(""), s.cwd.as_deref().unwrap_or("").trim_end_matches(['/', '\\']))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Host;

    fn session(id: &str, cwd: Option<&str>, host: Option<&str>, harness: Harness, last_active: i64) -> Session {
        Session {
            harness,
            id: id.into(),
            short_id: id.chars().take(8).collect(),
            name: Some(format!("name of {id}")),
            cwd: cwd.map(str::to_string),
            title: None,
            last_active,
            running: false,
            desktop: false,
            host_session_id: None,
            status: None,
            transcript: None,
            host: host.map(|h| Host { id: h.into(), name: h.into() }),
            project: None,
            app_name: None,
        }
    }

    fn member(key: &str) -> Member {
        Member { key: key.into(), name: String::new() }
    }

    #[test]
    fn a_team_is_its_members_and_only_they_are_together() {
        let mut book = Book::default();
        assert!(book.create("  ", vec![member("|a"), member("|b")]).is_err(), "it needs a name");
        assert!(book.create("Shop", vec![member("|a"), member("|A")]).is_err(), "and two different members");
        assert!(book.create("Shop", vec![member("a"), member("|b")]).is_err(), "each on a machine, even this one");
        let id = book.create(" Shop ", vec![member("|A"), member("mini|b"), member("|a")]).unwrap();
        assert_eq!(book.team(&id).unwrap().name, "Shop");
        assert_eq!(book.team(&id).unwrap().members.iter().map(|m| m.key.as_str()).collect::<Vec<_>>(), vec!["|a", "mini|b"]);
        assert!(book.together("|a", "mini|b") && book.together("mini|b", "|a"), "both directions");
        assert!(!book.together("|a", "|a"), "a session is not its own teammate");
        assert!(!book.together("|a", "|b"), "the same id on this machine is another session");
        assert!(!book.together("|a", "|c"));
        // a second team: each pair is together only where both are members
        let other = book.create("Docs", vec![member("|a"), member("|c")]).unwrap();
        assert!(book.together("|a", "|c") && !book.together("mini|b", "|c"));
        assert_eq!(book.shared("|a", "|c"), vec!["Docs".to_string()]);
        assert_eq!(book.of("|a").len(), 2);
        // members come and go by the user's hand; the team stays
        book.add(&id, member("|c")).unwrap();
        book.add(&id, member("|C")).unwrap();
        assert!(book.together("mini|b", "|c") && book.team(&id).unwrap().members.len() == 3);
        book.remove(&id, "|c").unwrap();
        book.remove(&id, "mini|b").unwrap();
        assert!(!book.together("|a", "mini|b") && book.team(&id).is_some(), "one member left: still there, and it means nothing");
        book.rename(&id, "Shop 2").unwrap();
        assert!(book.rename(&id, "").is_err() && book.rename("t-none", "x").is_err());
        book.delete(&other).unwrap();
        assert!(!book.together("|a", "|c") && book.delete(&other).is_err());
    }

    #[test]
    fn two_machines_read_one_book_each_as_itself() {
        let mut here = Book::default();
        here.create("Shop", vec![member("|a"), member("mini|b")]).unwrap();
        here.dismiss("repo:abc");
        here.dismiss("folder:|/code/shop");
        let wire = to_wire(&here, "air");
        assert_eq!(wire.dismissed, vec!["repo:abc".to_string(), "folder:air|/code/shop".to_string()], "a folder is one machine's");
        assert_eq!(wire.teams[0].members.iter().map(|m| m.key.as_str()).collect::<Vec<_>>(), vec!["air|a", "mini|b"]);
        let there = from_wire(&wire, "mini");
        assert_eq!(there.teams[0].members.iter().map(|m| m.key.as_str()).collect::<Vec<_>>(), vec!["air|a", "|b"]);
        assert!(there.together("air|a", "|b"), "the same two sessions, seen from the other machine");
        assert_eq!(there.dismissed, vec!["repo:abc".to_string(), "folder:air|/code/shop".to_string()]);
        assert_eq!(from_wire(&to_wire(&there, "mini"), "air"), here, "and back");
    }

    #[test]
    fn sessions_lately_at_the_same_work_are_proposed_and_never_made() {
        let now = 100 * 24 * 3600 * 1000_i64;
        let day = 24 * 3600 * 1000_i64;
        let filing = crate::projects::Book::default();
        let none = |_: &Session| None::<String>;
        let a = session("a", Some("/code/shop"), None, Harness::Claude, now - day);
        let b = session("b", Some("/code/shop"), None, Harness::Codex, now - 2 * day);
        let old = session("old", Some("/code/shop"), None, Harness::Codex, now - 40 * day);
        let alone = session("alone", Some("/code/blog"), None, Harness::Claude, now);
        let bot = session("bot", None, None, Harness::Grok, now);
        let mut book = Book::default();
        let all = vec![a.clone(), b.clone(), old, alone, bot];
        let got = suggestions(&book, &all, &filing, &none, now);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!((got[0].name.as_str(), got[0].why), ("shop", "project"));
        assert_eq!(got[0].members.iter().map(|m| m.key.as_str()).collect::<Vec<_>>(), vec!["|a", "|b"], "the ones lately at work, the latest first");
        assert_eq!(got[0].members[0].name, "name of a");
        assert!(book.teams.is_empty(), "nothing was made");
        // the same repository on another machine, in a folder called something else: one group,
        // proposed first, and known by the repository on both machines
        let c = session("c", Some("/Users/me/work/store-app"), Some("mini"), Harness::Codex, now - 3 * day);
        let repo = |s: &Session| (s.cwd.as_deref() == Some("/code/shop") || s.id == "c").then(|| "r1".to_string());
        let pair = vec![session("x", Some("/code/blog"), None, Harness::Claude, now), session("y", Some("/code/blog"), None, Harness::Claude, now)];
        let mut all2 = vec![a.clone(), b.clone(), c.clone()];
        all2.extend(pair);
        let got = suggestions(&book, &all2, &filing, &repo, now);
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].key.as_str(), got[0].why, got[0].members.len()), ("repo:r1", "machines", 3));
        assert_eq!(got[1].name, "blog");
        // turned down: not proposed again, on either machine
        book.dismiss("repo:r1");
        assert_eq!(suggestions(&book, &all2, &filing, &repo, now).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["blog"]);
        // a team that has them all already: nothing to propose
        let mut made = Book::default();
        made.create("Shop", vec![member("|a"), member("|b"), member("mini|c"), member("|z")]).unwrap();
        assert_eq!(suggestions(&made, &all2, &filing, &repo, now).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["blog"]);
        // a team with only some of them: the rest may still belong
        let mut part = Book::default();
        part.create("Shop", vec![member("|a"), member("|b")]).unwrap();
        assert_eq!(suggestions(&part, &all2, &filing, &repo, now).len(), 2);
    }
}
