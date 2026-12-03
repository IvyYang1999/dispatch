//! Team proposals: a session asks the user to make a team, or to change one.
//!
//! Only the user makes or changes a team (`teams`): a session that could put itself in one
//! would be granting itself the right to write unseen. But the user may ask a session to set a
//! team up for them. So the session proposes one (`propose`): which team, which sessions go in
//! or out, what it is for, and why. Nothing changes until the user accepts it in the app, in a
//! window that says what it grants; they may decline it too. A session proposes only when its
//! user asked it to (the skill and the tool say so).
//!
//! At most `PENDING_MAX` proposals wait at a time, one per session (a new one replaces that
//! session's earlier one), and one not answered within `PENDING_HOURS` lapses. A session reads
//! what became of its own with its teams (`ops::whoami`).
//!
//! Kept in `team-proposals.json` in the store folder, on the machine where the proposing session
//! runs. Proposals stay on that machine; the teams they make go to paired machines as any team
//! does (`teams`).

use crate::i18n::t;
use crate::teams::{Book, Member, Picture, ABOUT_MAX, BRIEF_MAX, MEMBERS_MAX, NAME_MAX};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// At most this many proposals wait for the user at a time.
pub const PENDING_MAX: usize = 3;
/// A proposal nobody answered in this long lapses.
pub const PENDING_HOURS: i64 = 24;
/// An answered proposal is kept this long, for its session to read what became of it.
const KEEP_DAYS: i64 = 3;
/// The longest reason a session gives, in characters.
pub const WHY_MAX: usize = 300;

const HOUR_MS: i64 = 3600 * 1000;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Proposal {
    pub id: String,
    /// When it was made (ms since 1970).
    pub at: i64,
    /// The session that proposed it (this machine's).
    pub from: Member,
    /// The team to change, by id; none for a new team.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// A new team's name, or a new name for the team (empty: unchanged).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Sessions to put in: for a new team, all of its members.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add: Vec<Member>,
    /// Members to take out of the team.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<Member>,
    /// A new introduction (one line) for the team; none: unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// A new brief for the team; none: unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    /// A new emoji for the team's picture; none: unchanged, empty: no emoji.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji: Option<String>,
    /// A new background color (`#rrggbb`) for the team's picture; none: unchanged, empty: its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Why, in the session's words, for the user to read.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// `pending`, `accepted`, `declined`, `lapsed` (nobody answered in time) or `replaced` (its
    /// session proposed again).
    pub state: String,
    /// When it stopped waiting (ms since 1970).
    #[serde(default)]
    pub decided: i64,
    /// The team it made or changed, once accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<String>,
}

impl Proposal {
    pub fn pending(&self) -> bool {
        self.state == "pending"
    }
}

fn path() -> PathBuf {
    crate::store::Store::open().root().join("team-proposals.json")
}

fn load_at(path: &Path) -> Vec<Proposal> {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_at(path: &Path, list: &[Proposal]) -> Result<()> {
    if list.is_empty() {
        let _ = std::fs::remove_file(path);
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(list)? + "\n")?;
    Ok(())
}

/// Let lapse what waited too long, and forget what was answered long ago. True when it changed.
fn age(list: &mut Vec<Proposal>, now: i64) -> bool {
    let before = list.clone();
    for p in list.iter_mut().filter(|p| p.pending() && now - p.at > PENDING_HOURS * HOUR_MS) {
        p.state = "lapsed".into();
        p.decided = now;
    }
    list.retain(|p| p.pending() || now - p.decided.max(p.at) <= KEEP_DAYS * 24 * HOUR_MS);
    *list != before
}

/// Change the list on disk.
fn change<T>(f: impl FnOnce(&mut Vec<Proposal>) -> Result<T>) -> Result<T> {
    let p = path();
    let mut list = load_at(&p);
    age(&mut list, crate::model::now_ms());
    let out = f(&mut list)?;
    save_at(&p, &list)?;
    Ok(out)
}

/// Every proposal this machine keeps, waiting ones and the ones answered lately.
pub fn load() -> Vec<Proposal> {
    let p = path();
    let mut list = load_at(&p);
    if age(&mut list, crate::model::now_ms()) {
        let _ = save_at(&p, &list);
    }
    list
}

/// The ones waiting for the user, oldest first.
pub fn pending() -> Vec<Proposal> {
    load().into_iter().filter(Proposal::pending).collect()
}

/// The proposals a session made (its member key), newest first.
pub fn of(key: &str) -> Vec<Proposal> {
    let mut list: Vec<Proposal> = load().into_iter().filter(|p| p.from.key == key).collect();
    list.sort_by(|a, b| b.at.cmp(&a.at));
    list
}

fn one_line(text: &str, max: usize) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

/// The picture a proposal gives its team: the team's own (none for a new team) with the emoji
/// and the color it proposes. A session gives no image, and an image would hide the emoji, so a
/// proposed picture has none. None when the proposal leaves the picture alone; `Some(None)` when
/// it takes it away.
pub fn picture(book: &Book, p: &Proposal) -> Result<Option<Option<Picture>>> {
    if p.emoji.is_none() && p.color.is_none() {
        return Ok(None);
    }
    let was = p.team.as_ref().and_then(|id| book.team(id)).and_then(|t| t.avatar.clone()).unwrap_or_default();
    let next = Picture { emoji: p.emoji.clone().or(was.emoji), color: p.color.clone().or(was.color), image: None };
    Ok(Some(next.clean()?))
}

/// A proposal as it may wait for the user: tidied up, checked against the teams as they are.
fn checked(book: &Book, mut p: Proposal) -> Result<Proposal> {
    p.name = one_line(&p.name, NAME_MAX);
    p.why = one_line(&p.why, WHY_MAX);
    p.about = p.about.map(|a| one_line(&a, ABOUT_MAX));
    if let Some(b) = &p.brief {
        let b = b.trim().to_string();
        if b.chars().count() > BRIEF_MAX {
            return Err(anyhow!("a team's brief has at most {BRIEF_MAX} characters"));
        }
        p.brief = Some(b);
    }
    p.emoji = p.emoji.map(|e| e.trim().to_string());
    p.color = p.color.map(|c| c.trim().to_lowercase());
    let pictured = picture(book, &p)?;
    let mut add: Vec<Member> = vec![];
    for m in std::mem::take(&mut p.add) {
        if !add.iter().any(|x| x.key == m.key) {
            add.push(m);
        }
    }
    p.add = add;
    match &p.team {
        None => {
            if p.name.is_empty() {
                return Err(anyhow!("{}", t("propose.need_name")));
            }
            if !p.remove.is_empty() {
                return Err(anyhow!("{}", t("propose.remove_new")));
            }
            if p.add.len() < 2 {
                return Err(anyhow!("{}", t("propose.need_two")));
            }
            if p.add.len() > MEMBERS_MAX {
                return Err(anyhow!("{}", t("propose.too_many").replace("{n}", &MEMBERS_MAX.to_string())));
            }
            if pictured == Some(None) {
                p.emoji = None;
                p.color = None;
            }
        }
        Some(id) => {
            let team = book.team(id).ok_or_else(|| anyhow!("{}", t("propose.no_team")))?;
            let has = |k: &str| team.members.iter().any(|m| m.key == k);
            p.add.retain(|m| !has(&m.key));
            let mut remove: Vec<Member> = vec![];
            for m in std::mem::take(&mut p.remove) {
                if !has(&m.key) {
                    return Err(anyhow!("{}", t("propose.not_member").replace("{name}", &m.name).replace("{team}", &team.name)));
                }
                if !remove.iter().any(|x| x.key == m.key) {
                    remove.push(m);
                }
            }
            p.remove = remove;
            let left = team.members.len() + p.add.len() - p.remove.len();
            if left == 0 {
                return Err(anyhow!("{}", t("propose.empty_team")));
            }
            if left > MEMBERS_MAX {
                return Err(anyhow!("{}", t("propose.too_many").replace("{n}", &MEMBERS_MAX.to_string())));
            }
            if p.name == team.name {
                p.name.clear();
            }
            if p.about.as_deref() == Some(team.about.as_str()) {
                p.about = None;
            }
            if p.brief.as_deref() == Some(team.brief.as_str()) {
                p.brief = None;
            }
            if pictured.is_some_and(|x| x == team.avatar) {
                p.emoji = None;
                p.color = None;
            }
            if p.name.is_empty() && p.add.is_empty() && p.remove.is_empty() && p.about.is_none() && p.brief.is_none() && p.emoji.is_none() && p.color.is_none() {
                return Err(anyhow!("{}", t("propose.nothing")));
            }
        }
    }
    Ok(p)
}

/// Put a checked proposal on the list: it replaces its session's waiting one, and is turned
/// away when `PENDING_MAX` others wait already.
fn admit(list: &mut Vec<Proposal>, p: Proposal, now: i64) -> Result<Proposal> {
    let others = list.iter().filter(|x| x.pending() && x.from.key != p.from.key).count();
    if others >= PENDING_MAX {
        return Err(anyhow!("{}", t("propose.full").replace("{n}", &others.to_string())));
    }
    for x in list.iter_mut().filter(|x| x.pending() && x.from.key == p.from.key) {
        x.state = "replaced".into();
        x.decided = now;
    }
    list.push(p.clone());
    Ok(p)
}

/// A session proposes a team, or a change to one, for the user to accept or decline in the
/// app. `p.from` is the session; `p.team`, `p.name`, `p.add`, `p.remove`, `p.about`, `p.brief`,
/// `p.emoji`, `p.color` and `p.why` say what it proposes. Returns the proposal as it waits.
pub fn propose(mut p: Proposal) -> Result<Proposal> {
    if p.from.key.is_empty() {
        return Err(anyhow!("{}", t("propose.unknown_caller")));
    }
    let now = crate::model::now_ms();
    p.id = format!("p-{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
    p.at = now;
    p.state = "pending".into();
    p.decided = 0;
    p.made = None;
    let p = checked(&crate::teams::load(), p)?;
    change(|list| admit(list, p, now))
}

/// Make the change a proposal asks for in `book`. Returns the team it made or changed.
fn apply(book: &mut Book, p: &Proposal) -> Result<String> {
    match &p.team {
        None => {
            let pictured = picture(book, p)?;
            let id = book.create(&p.name, p.add.clone())?;
            if p.about.is_some() || p.brief.is_some() {
                book.describe(&id, p.about.as_deref().unwrap_or(""), p.brief.as_deref().unwrap_or(""))?;
            }
            if let Some(pic) = pictured {
                book.picture(&id, pic.unwrap_or_default())?;
            }
            Ok(id)
        }
        Some(id) => {
            if let Some(pic) = picture(book, p)? {
                book.picture(id, pic.unwrap_or_default())?;
            }
            if !p.name.is_empty() {
                book.rename(id, &p.name)?;
            }
            for m in &p.add {
                book.add(id, m.clone())?;
            }
            for m in &p.remove {
                book.remove(id, &m.key)?;
            }
            if p.about.is_some() || p.brief.is_some() {
                let team = book.team(id).ok_or_else(|| anyhow!("{}", t("propose.no_team")))?;
                let about = p.about.clone().unwrap_or_else(|| team.about.clone());
                let brief = p.brief.clone().unwrap_or_else(|| team.brief.clone());
                book.describe(id, &about, &brief)?;
            }
            Ok(id.clone())
        }
    }
}

/// The user accepted a proposal: make the change, as one change to the teams. Checked again
/// first, against the teams as they are now. Returns the team it made or changed.
pub fn accept(id: &str) -> Result<String> {
    change(|list| {
        let at = list.iter().position(|p| p.id == id).ok_or_else(|| anyhow!("{}", t("propose.no_such").replace("{id}", id)))?;
        if !list[at].pending() {
            return Err(anyhow!("{}", t("propose.answered").replace("{state}", &list[at].state)));
        }
        let p = checked(&crate::teams::load(), list[at].clone())?;
        let team = crate::teams::change(|book| apply(book, &p))?;
        list[at].state = "accepted".into();
        list[at].decided = crate::model::now_ms();
        list[at].made = Some(team.clone());
        Ok(team)
    })
}

/// The user declined a proposal: nothing changes.
pub fn decline(id: &str) -> Result<()> {
    change(|list| {
        let p = list.iter_mut().find(|p| p.id == id).ok_or_else(|| anyhow!("{}", t("propose.no_such").replace("{id}", id)))?;
        if !p.pending() {
            return Err(anyhow!("{}", t("propose.answered").replace("{state}", &p.state)));
        }
        p.state = "declined".into();
        p.decided = crate::model::now_ms();
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::Team;

    fn m(id: &str) -> Member {
        Member { key: format!("|{id}"), name: id.to_uppercase() }
    }

    fn book() -> Book {
        Book { teams: vec![Team { id: "t-shop".into(), name: "Shop".into(), members: vec![m("a"), m("b")], about: "The shop".into(), ..Default::default() }], ..Default::default() }
    }

    fn new_team(from: &str, name: &str, members: &[&str]) -> Proposal {
        Proposal { from: m(from), name: name.into(), add: members.iter().map(|x| m(x)).collect(), state: "pending".into(), ..Default::default() }
    }

    #[test]
    fn a_new_team_needs_a_name_and_two_members_and_takes_nobody_out() {
        let b = book();
        assert!(checked(&b, new_team("a", "", &["a", "c"])).is_err(), "a name");
        assert!(checked(&b, new_team("a", "Web", &["a", "a"])).is_err(), "two different members");
        let mut p = new_team("a", "Web", &["a", "c"]);
        p.remove = vec![m("b")];
        assert!(checked(&b, p).is_err(), "nobody to take out of a team that is not there yet");
        let p = checked(&b, new_team("a", "  Web\n team ", &["a", "c", "c"])).unwrap();
        assert_eq!(p.name, "Web team");
        assert_eq!(p.add.len(), 2);
    }

    #[test]
    fn a_change_drops_what_is_so_already_and_must_change_something() {
        let b = book();
        let change = |f: &dyn Fn(&mut Proposal)| {
            let mut p = Proposal { from: m("a"), team: Some("t-shop".into()), state: "pending".into(), ..Default::default() };
            f(&mut p);
            checked(&b, p)
        };
        assert!(change(&|p| p.add = vec![m("b")]).is_err(), "b is in already: nothing changes");
        assert!(change(&|p| p.about = Some("The shop".into())).is_err(), "the same introduction changes nothing");
        assert!(change(&|p| p.remove = vec![m("c")]).is_err(), "c is not a member");
        assert!(change(&|p| p.remove = vec![m("a"), m("b")]).is_err(), "nobody left: the user disbands a team");
        assert!(change(&|p| p.team = Some("t-none".into())).is_err(), "no such team");
        let p = change(&|p| {
            p.add = vec![m("b"), m("c")];
            p.name = "Shop".into();
        })
        .unwrap();
        assert_eq!(p.add, vec![m("c")], "only who is not in yet");
        assert!(p.name.is_empty(), "the same name is no rename");
    }

    #[test]
    fn at_most_three_wait_and_a_new_one_replaces_the_same_sessions() {
        let mut list = vec![];
        for (i, who) in ["a", "b", "c"].iter().enumerate() {
            admit(&mut list, Proposal { id: format!("p{i}"), ..new_team(who, "T", &["a", "b"]) }, 10).unwrap();
        }
        assert!(admit(&mut list, Proposal { id: "p3".into(), ..new_team("d", "T", &["a", "b"]) }, 11).is_err(), "three wait already");
        let p = admit(&mut list, Proposal { id: "p4".into(), ..new_team("a", "U", &["a", "b"]) }, 12).unwrap();
        assert_eq!(p.id, "p4", "a's own waiting one does not count against it");
        assert_eq!(list.iter().find(|p| p.id == "p0").unwrap().state, "replaced");
        assert_eq!(list.iter().filter(|p| p.pending()).count(), 3);
    }

    #[test]
    fn one_nobody_answered_lapses_and_old_answers_are_forgotten() {
        let now = 100 * 24 * HOUR_MS;
        let mut list = vec![
            Proposal { id: "fresh".into(), at: now - HOUR_MS, ..new_team("a", "T", &["a", "b"]) },
            Proposal { id: "stale".into(), at: now - 25 * HOUR_MS, ..new_team("b", "T", &["a", "b"]) },
            Proposal { id: "old".into(), at: now - 9 * 24 * HOUR_MS, state: "declined".into(), decided: now - 8 * 24 * HOUR_MS, ..new_team("c", "T", &["a", "b"]) },
        ];
        assert!(age(&mut list, now));
        assert_eq!(list.iter().map(|p| (p.id.as_str(), p.state.as_str())).collect::<Vec<_>>(), vec![("fresh", "pending"), ("stale", "lapsed")]);
    }

    #[test]
    fn accepting_makes_the_team_or_the_change_with_its_introduction_and_brief() {
        let mut b = book();
        let mut p = new_team("a", "Web", &["a", "c"]);
        p.about = Some("The web shop".into());
        p.brief = Some("Ship on Fridays".into());
        let p = checked(&b, p).unwrap();
        let id = apply(&mut b, &p).unwrap();
        let made = b.team(&id).unwrap();
        assert_eq!((made.name.as_str(), made.members.len(), made.about.as_str(), made.brief.as_str()), ("Web", 2, "The web shop", "Ship on Fridays"));

        let p = Proposal { from: m("a"), team: Some("t-shop".into()), name: "Shop team".into(), add: vec![m("c")], remove: vec![m("b")], brief: Some("Be kind".into()), state: "pending".into(), ..Default::default() };
        let p = checked(&b, p).unwrap();
        apply(&mut b, &p).unwrap();
        let shop = b.team("t-shop").unwrap();
        assert_eq!(shop.name, "Shop team");
        assert_eq!(shop.members.iter().map(|m| m.key.as_str()).collect::<Vec<_>>(), vec!["|a", "|c"]);
        assert_eq!((shop.about.as_str(), shop.brief.as_str()), ("The shop", "Be kind"), "the introduction stays as it was");
    }

    #[test]
    fn a_proposed_picture_keeps_what_it_does_not_name_and_drops_the_image() {
        let mut b = book();
        let pic = |e: Option<&str>, c: Option<&str>, i: Option<&str>| Picture { emoji: e.map(Into::into), color: c.map(Into::into), image: i.map(Into::into) };
        b.picture("t-shop", pic(Some("🛒"), Some("#0090ff"), Some("data:image/png;base64,AAAA"))).unwrap();
        let change = |f: &dyn Fn(&mut Proposal)| {
            let mut p = Proposal { from: m("a"), team: Some("t-shop".into()), state: "pending".into(), ..Default::default() };
            f(&mut p);
            p
        };
        assert!(checked(&b, change(&|p| p.color = Some("blue".into()))).is_err(), "a color is #rrggbb");

        let p = checked(&b, change(&|p| p.emoji = Some(" 🚀 ".into()))).unwrap();
        apply(&mut b, &p).unwrap();
        assert_eq!(b.team("t-shop").unwrap().avatar, Some(pic(Some("🚀"), Some("#0090ff"), None)), "the color stays; the image would hide the emoji");
        assert!(checked(&b, change(&|p| p.emoji = Some("🚀".into()))).is_err(), "the same picture changes nothing");

        let p = checked(&b, change(&|p| {
            p.emoji = Some(String::new());
            p.color = Some(String::new());
        }))
        .unwrap();
        apply(&mut b, &p).unwrap();
        assert_eq!(b.team("t-shop").unwrap().avatar, None, "both emptied: the team's own picture again");

        let mut p = new_team("a", "Web", &["a", "c"]);
        p.emoji = Some("🌐".into());
        let p = checked(&b, p).unwrap();
        let id = apply(&mut b, &p).unwrap();
        assert_eq!(b.team(&id).unwrap().avatar, Some(pic(Some("🌐"), None, None)));
    }
}
