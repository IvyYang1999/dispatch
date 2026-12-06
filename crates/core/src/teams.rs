//! Teams: sessions the user put together.
//!
//! A team is a name and its members. A member is a session, on this machine or on a paired
//! one (`<machine>|<session id>`, the machine empty for this one), and nothing else: there is
//! no role a session holds for a while and hands on. The session id says which session it is
//! (`same`): the machine is where it was reached from when it was put in. A Grok bot lives in
//! the cloud and every machine signed in to Grok Bot lists it, so it may be put in from each;
//! it is one member all the same (`distinct`). When a session is gone its member stays
//! in the list, shown as gone, until the user takes it out or puts another session in.
//!
//! What being in a team means, as its rules say (`Rules`; the user sets them per team, in the
//! app):
//!
//! - members write to each other without the review window (`review::needed`): making a team
//!   is the user saying so for every pair in it, in both directions, unless its rules say its
//!   messages are reviewed. Whether such a message counts as the user's own word is another
//!   matter (`send::users_word`);
//! - members read each other's latest rounds (`share::context_for`), unless its rules say not;
//! - a channel post is pushed only to the members it names, unless its rules say to every
//!   member (`channel`);
//! - a member is told who its teammates are and finds them first (`ops::whoami`, `ops::find`).
//!
//! Only the user makes or changes a team, in the app: a session that could put itself into
//! one would be granting itself the right to write unseen. Dispatch suggests teams
//! (`suggestions`: sessions lately at work on the same thing) and never makes one. A session
//! the user asked to set up a team proposes it (`proposals`), and the user accepts or declines.
//!
//! Stored in `teams.json` in the store folder. Paired machines keep one book between them
//! (`peer::sync_teams`, `meet`): a book made from the other machine's replaces it there. When
//! both were changed since they last agreed (two machines changed teams while they could not
//! reach each other), neither is replaced: each machine goes on with its own and the user picks
//! the one to keep (`conflicts`, `resolve`). On the wire every machine goes by its id; on disk
//! the machine the file is on is the empty id.

use crate::model::{Harness, Session};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Member {
    /// `<machine>|<session id>`, the machine empty for this one.
    pub key: String,
    /// What it was called when it was put in: all there is to show once the session is gone.
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Team {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub members: Vec<Member>,
    /// When the user made it (ms since 1970).
    #[serde(default)]
    pub created: i64,
    /// One line on what the team is for, as the user put it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
    /// What the user wants every member to know (the goal, the conventions, who handles what).
    /// Each member is given it with its teams (`dispatch_whoami`) and with the channel.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub brief: String,
    /// The team's picture, when the user picked one: else its initial on a color of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<Picture>,
    /// What the user lets its members do with each other; written only when it is not the
    /// default. A machine on an older version keeps it (`rest`) and goes by its own defaults.
    #[serde(default, skip_serializing_if = "Rules::is_default")]
    pub rules: Rules,
    /// What a newer version keeps about a team, kept as it is: a machine that does not know it
    /// yet hands it on unchanged instead of dropping it.
    #[serde(flatten)]
    pub rest: serde_json::Map<String, serde_json::Value>,
}

impl Team {
    /// Whether this member is in it (by its session id, from whichever machine).
    pub fn has(&self, key: &str) -> bool {
        self.members.iter().any(|m| same(&m.key, key))
    }
}

/// A channel post goes to the members it names only; the others read the channel when they
/// need it (`dispatch_channel`).
pub const CHANNEL_NAMED: &str = "named";
/// A channel post goes to every member: the ones it does not name get it the next time they speak.
pub const CHANNEL_ALL: &str = "all";

/// What the user lets the members of one team do with each other. A team nobody set them for
/// has the defaults: members write to each other without the review window and read each
/// other's latest rounds, and a channel post is pushed only to the members it names.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Rules {
    /// Messages between members go without the review window (`review::needed`). Off, they
    /// are reviewed as any other message is.
    #[serde(default = "on")]
    pub skip_review: bool,
    /// Members read each other's latest rounds (`share::context_for`), unless one shares
    /// nothing. Off, each shares with them what it shares with any session.
    #[serde(default = "on")]
    pub rounds: bool,
    /// Who a channel post is pushed to: `CHANNEL_NAMED` or `CHANNEL_ALL`.
    #[serde(default = "named")]
    pub channel: String,
    /// What a newer version keeps in a team's rules, handed on as it is.
    #[serde(flatten)]
    pub rest: serde_json::Map<String, serde_json::Value>,
}

fn on() -> bool {
    true
}

fn named() -> String {
    CHANNEL_NAMED.into()
}

impl Default for Rules {
    fn default() -> Self {
        Rules { skip_review: true, rounds: true, channel: CHANNEL_NAMED.into(), rest: Default::default() }
    }
}

impl Rules {
    pub fn is_default(&self) -> bool {
        *self == Rules::default()
    }

    /// Whether a post reaches every member, not only the ones it names.
    pub fn pushes_all(&self) -> bool {
        self.channel == CHANNEL_ALL
    }

    fn clean(self) -> Result<Rules> {
        if self.channel != CHANNEL_NAMED && self.channel != CHANNEL_ALL {
            return Err(anyhow!("a team's channel goes to `{CHANNEL_NAMED}` or `{CHANNEL_ALL}`, not `{}`", self.channel));
        }
        Ok(self)
    }

    /// The rules in plain words, for a member (`dispatch_whoami`).
    pub fn for_members(&self) -> String {
        let review = if self.skip_review { "Messages between members go without the user's review." } else { "Messages between members wait for the user's review, as any message does." };
        let rounds = if self.rounds { "Members read each other's latest rounds (dispatch_context)." } else { "Members do not read each other's latest rounds: each shares what it shares with any session." };
        let channel = if self.pushes_all() {
            "A channel post reaches every member: the ones it names are woken, the others read it the next time they speak."
        } else {
            "A channel post reaches only the members it names, who are woken; the others are not handed it, and read the channel (dispatch_channel) when they need to."
        };
        format!("{review} {rounds} {channel}")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Book {
    #[serde(default)]
    pub teams: Vec<Team>,
    /// Suggestions the user turned down (`Suggestion::key`).
    #[serde(default)]
    pub dismissed: Vec<String>,
    /// When the user last changed the book (ms since 1970): which version it is.
    #[serde(default)]
    pub updated: i64,
    /// The versions (`updated`) this book was made from, oldest first: a book whose lineage
    /// holds another's version was made from it, and replaces it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lineage: Vec<i64>,
}

/// How many earlier versions a book remembers: every change made on one machine while the
/// other was away, for a long time. Past that, two books that did come one from the other are
/// taken as changed apart, and the user is asked: the safe side to be wrong on.
const LINEAGE_MAX: usize = 400;

fn trimmed(mut v: Vec<i64>) -> Vec<i64> {
    v.sort_unstable();
    v.dedup();
    if v.len() > LINEAGE_MAX {
        v.drain(..v.len() - LINEAGE_MAX);
    }
    v
}

/// A team's picture: an emoji on a background color, or a small image the user chose (which
/// wins when there is one). It travels with the book to the paired machines, so the image is
/// kept small: the app scales it down to a square of a few kilobytes before it gets here.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Picture {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji: Option<String>,
    /// `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// A `data:image/png;base64,…` or `data:image/jpeg;base64,…` URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

/// The longest image a picture holds, in characters of its data URL (about 45 KB of image).
pub const IMAGE_MAX: usize = 60_000;

impl Picture {
    /// Trimmed and checked: one emoji (a few code points), a `#rrggbb` color, a small PNG or
    /// JPEG; None when all are empty.
    pub fn clean(self) -> Result<Option<Picture>> {
        let emoji = self.emoji.map(|e| e.trim().to_string()).filter(|e| !e.is_empty());
        if emoji.as_ref().is_some_and(|e| e.chars().count() > 12) {
            return Err(anyhow!("the picture is longer than one emoji"));
        }
        let color = self.color.map(|c| c.trim().to_lowercase()).filter(|c| !c.is_empty());
        if color.as_ref().is_some_and(|c| c.len() != 7 || !c.starts_with('#') || !c[1..].chars().all(|x| x.is_ascii_hexdigit())) {
            return Err(anyhow!("a color is written #rrggbb"));
        }
        let image = self.image.map(|i| i.trim().to_string()).filter(|i| !i.is_empty());
        if let Some(i) = &image {
            let data = i.strip_prefix("data:image/png;base64,").or_else(|| i.strip_prefix("data:image/jpeg;base64,"));
            if !data.is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=')) {
                return Err(anyhow!("a team's image is a PNG or JPEG"));
            }
            if i.len() > IMAGE_MAX {
                return Err(anyhow!("the image is too large: pick a smaller one"));
            }
        }
        Ok((emoji.is_some() || color.is_some() || image.is_some()).then_some(Picture { emoji, color, image }))
    }
}

/// A team's image from a PNG or JPEG file, as a picture keeps it: a data URL of at most
/// `IMAGE_MAX` characters. One too large, or in another format the system reads (a GIF, a
/// HEIC), is made a small PNG first where the system can (macOS: `sips`). For a session's
/// proposal: the app scales what the user picks itself.
pub fn image_file(path: &std::path::Path) -> Result<String> {
    use base64::Engine;
    let shown = path.display().to_string();
    let url = |bytes: &[u8]| -> Option<String> {
        let kind = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "png"
        } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            "jpeg"
        } else {
            return None;
        };
        Some(format!("data:image/{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
    };
    let bytes = std::fs::read(path).map_err(|e| anyhow!("{shown}: {e}"))?;
    let first = url(&bytes);
    if let Some(u) = first.as_ref().filter(|u| u.len() <= IMAGE_MAX) {
        return Ok(u.clone());
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::env::temp_dir().join(format!("dispatch-team-image-{}.png", uuid::Uuid::new_v4().simple()));
        for side in ["256", "160", "128", "96"] {
            let done = std::process::Command::new("/usr/bin/sips")
                .args(["-s", "format", "png", "-Z", side])
                .arg(path)
                .arg("--out")
                .arg(&out)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            let made = if done { std::fs::read(&out).ok().and_then(|b| url(&b)) } else { None };
            if let Some(u) = made.filter(|u| u.len() <= IMAGE_MAX) {
                let _ = std::fs::remove_file(&out);
                return Ok(u);
            }
            if !done {
                break;
            }
        }
        let _ = std::fs::remove_file(&out);
    }
    match first {
        Some(_) => Err(anyhow!("{}", crate::i18n::t("propose.image_large").replace("{path}", &shown))),
        None => Err(anyhow!("{}", crate::i18n::t("propose.image_kind").replace("{path}", &shown))),
    }
}

/// A team has at most this many members, and a name at most this long.
pub const MEMBERS_MAX: usize = 50;
pub const NAME_MAX: usize = 60;
/// The longest introduction, in characters: one line.
pub const ABOUT_MAX: usize = 200;
/// The longest brief, in characters: every member reads it, so it stays a page.
pub const BRIEF_MAX: usize = 4000;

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

/// Whether two member keys name one session. A session id names one session wherever it is
/// listed: a Grok bot lives in the cloud, so every machine signed in to Grok Bot lists it, and
/// it may have been put in from either. The machine in a key is where it was reached from.
pub fn same(a: &str, b: &str) -> bool {
    parts(a).1.eq_ignore_ascii_case(parts(b).1)
}

/// A team's members, each session once: the first of the keys that name it.
pub fn distinct(members: &[Member]) -> Vec<&Member> {
    let mut out: Vec<&Member> = vec![];
    for m in members {
        if !out.iter().any(|x| same(&x.key, &m.key)) {
            out.push(m);
        }
    }
    out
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
        self.teams.iter().filter(|t| t.members.iter().any(|m| same(&m.key, key))).collect()
    }

    /// Whether two different members are in one team.
    pub fn together(&self, a: &str, b: &str) -> bool {
        !same(a, b) && self.teams.iter().any(|t| t.has(a) && t.has(b))
    }

    /// Whether `a` may write to `b` without the review window: a team has them both and lets
    /// its members (`Rules::skip_review`). Each team is a grant of its own: one that reviews
    /// its messages takes nothing away that another gives.
    pub fn writes_unseen(&self, a: &str, b: &str) -> bool {
        !same(a, b) && self.teams.iter().any(|t| t.rules.skip_review && t.has(a) && t.has(b))
    }

    /// The names of the teams that let `a` read `b`'s latest rounds (`Rules::rounds`).
    pub fn rounds_between(&self, a: &str, b: &str) -> Vec<String> {
        if same(a, b) {
            return vec![];
        }
        self.teams.iter().filter(|t| t.rules.rounds && t.has(a) && t.has(b)).map(|t| t.name.clone()).collect()
    }

    /// Whether a post to this team reaches every member. A team this machine does not know
    /// (gone, or not here yet) goes by the default: the members a post names only.
    pub fn pushes_all(&self, team: &str) -> bool {
        self.team(team).map(|t| t.rules.pushes_all()).unwrap_or(false)
    }

    /// Set what a team lets its members do with each other.
    pub fn set_rules(&mut self, id: &str, rules: Rules) -> Result<()> {
        let rules = rules.clean()?;
        self.team_mut(id)?.rules = rules;
        Ok(())
    }

    /// The names of the teams two different members are both in.
    pub fn shared(&self, a: &str, b: &str) -> Vec<String> {
        if same(a, b) {
            return vec![];
        }
        self.teams.iter().filter(|t| t.members.iter().any(|m| same(&m.key, a)) && t.members.iter().any(|m| same(&m.key, b))).map(|t| t.name.clone()).collect()
    }

    /// A new team of at least two members. Returns its id.
    pub fn create(&mut self, name: &str, members: Vec<Member>) -> Result<String> {
        let name = clean_name(name)?;
        let mut list: Vec<Member> = vec![];
        for m in members {
            let key = clean_key(&m.key)?;
            if !list.iter().any(|x| same(&x.key, &key)) {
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
        self.teams.push(Team { id: id.clone(), name, members: list, created: crate::model::now_ms(), ..Default::default() });
        Ok(id)
    }

    /// Set what a team is for (`about`, one line) and what every member should know (`brief`).
    /// Empty clears either.
    pub fn describe(&mut self, id: &str, about: &str, brief: &str) -> Result<()> {
        let about: String = about.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(ABOUT_MAX).collect();
        let brief = brief.trim();
        if brief.chars().count() > BRIEF_MAX {
            return Err(anyhow!("a team's brief has at most {BRIEF_MAX} characters"));
        }
        let team = self.team_mut(id)?;
        team.about = about;
        team.brief = brief.to_string();
        Ok(())
    }

    fn team_mut(&mut self, id: &str) -> Result<&mut Team> {
        self.teams.iter_mut().find(|t| t.id == id).ok_or_else(|| anyhow!("no such team: {id}"))
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<()> {
        let name = clean_name(name)?;
        self.team_mut(id)?.name = name;
        Ok(())
    }

    /// Give a team its picture; an empty one takes it away.
    pub fn picture(&mut self, id: &str, picture: Picture) -> Result<()> {
        let picture = picture.clean()?;
        self.team_mut(id)?.avatar = picture;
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
        if team.members.iter().any(|m| same(&m.key, &key)) {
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
        // every key that names it: one put in from each machine
        self.team_mut(id)?.members.retain(|m| !same(&m.key, &key));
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
    let before = book.updated;
    let out = f(&mut book)?;
    if before > 0 {
        book.lineage.push(before);
        book.lineage = trimmed(std::mem::take(&mut book.lineage));
    }
    book.updated = crate::model::now_ms().max(before + 1);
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
        teams: book.teams.iter().map(|t| Team { members: t.members.iter().map(|m| Member { key: rehost(&m.key), name: m.name.clone() }).collect(), ..t.clone() }).collect(),
        // a suggestion is known by a repository or a project, which name no machine, or by
        // one machine's folder (`Suggestion::key`)
        dismissed: book.dismissed.iter().map(|k| match k.strip_prefix("folder:") { Some(rest) => format!("folder:{}", rehost(rest)), None => k.clone() }).collect(),
        updated: book.updated,
        lineage: book.lineage.clone(),
    }
}

/// What to do when this machine's book meets another machine's (both as this machine keeps
/// them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Meet {
    /// The same version, or this one was made from theirs: nothing changes here.
    Keep,
    /// Theirs was made from this one, or this machine never had one, or the two differ only
    /// in the suggestions turned down: this book is what this machine keeps now.
    Take(Book),
    /// Both were changed since they last agreed, and their teams differ: the user picks one.
    Apart,
}

/// Compare two books. Never loses a change the user made: one book replaces the other only
/// when it was made from it.
pub fn meet(mine: &Book, theirs: &Book) -> Meet {
    if mine.updated == theirs.updated {
        return Meet::Keep;
    }
    if mine.updated == 0 || theirs.lineage.contains(&mine.updated) {
        return Meet::Take(theirs.clone());
    }
    if theirs.updated == 0 || mine.lineage.contains(&theirs.updated) {
        return Meet::Keep;
    }
    if mine.teams == theirs.teams {
        // one turned a suggestion down here, the other there: keep both refusals. Both
        // machines make the same book of the two, so they agree after one meeting.
        let mut dismissed = mine.dismissed.clone();
        for k in &theirs.dismissed {
            if !dismissed.contains(k) {
                dismissed.push(k.clone());
            }
        }
        dismissed.sort();
        return Meet::Take(Book { teams: mine.teams.clone(), dismissed, updated: mine.updated.max(theirs.updated) + 1, lineage: joined(mine, theirs) });
    }
    Meet::Apart
}

/// Every version both books were made from, and both books' own.
fn joined(a: &Book, b: &Book) -> Vec<i64> {
    let mut v: Vec<i64> = a.lineage.iter().chain(&b.lineage).copied().collect();
    v.extend([a.updated, b.updated].into_iter().filter(|u| *u > 0));
    trimmed(v)
}

/// The book the user chose of two that were changed apart (`keep_theirs`: the other machine's),
/// made from both: the other machine takes it when they next meet, whichever was chosen.
pub fn settle(mine: &Book, theirs: &Book, keep_theirs: bool, now_ms: i64) -> Book {
    let chosen = if keep_theirs { theirs } else { mine };
    Book { teams: chosen.teams.clone(), dismissed: chosen.dismissed.clone(), updated: now_ms.max(mine.updated.max(theirs.updated) + 1), lineage: joined(mine, theirs) }
}

/// Another machine's book that was changed apart from this one's, kept until the user picks.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Conflict {
    /// The paired machine's id.
    pub peer: String,
    /// Its book, as this machine keeps books (this machine the empty id).
    pub theirs: Book,
    /// When this machine first found them apart (ms since 1970).
    pub at: i64,
}

fn conflicts_path() -> PathBuf {
    crate::store::Store::open().root().join("teams-conflicts.json")
}

/// The books other machines have that were changed apart from this one's.
pub fn conflicts() -> Vec<Conflict> {
    std::fs::read_to_string(conflicts_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_conflicts(list: &[Conflict]) -> Result<()> {
    let p = conflicts_path();
    if list.is_empty() {
        let _ = std::fs::remove_file(&p);
        return Ok(());
    }
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&p, serde_json::to_string_pretty(list)? + "\n")?;
    Ok(())
}

/// This machine's book and `peer`'s book met: keep what follows from it. True when what the
/// app shows changed (this machine's book, or a conflict that came or went).
pub fn met(peer: &str, theirs: &Book) -> Result<bool> {
    let mine = load();
    let mut list = conflicts();
    let before = list.clone();
    let took = match meet(&mine, theirs) {
        Meet::Keep => false,
        Meet::Take(book) => {
            adopt(&book)?;
            true
        }
        Meet::Apart => {
            let at = list.iter().find(|c| c.peer == peer).map(|c| c.at).unwrap_or_else(crate::model::now_ms);
            list.retain(|c| c.peer != peer);
            list.push(Conflict { peer: peer.to_string(), theirs: theirs.clone(), at });
            save_conflicts(&list)?;
            return Ok(list != before);
        }
    };
    list.retain(|c| c.peer != peer);
    if list != before {
        save_conflicts(&list)?;
    }
    Ok(took || list != before)
}

/// The user picked which book to keep of the two this machine and `peer` changed apart.
pub fn resolve(peer: &str, keep_theirs: bool) -> Result<()> {
    let mut list = conflicts();
    let c = list.iter().find(|c| c.peer == peer).cloned().ok_or_else(|| anyhow!("no conflict with that machine"))?;
    adopt(&settle(&load(), &c.theirs, keep_theirs, crate::model::now_ms()))?;
    list.retain(|c| c.peer != peer);
    save_conflicts(&list)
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
        assert!(book.together("|a", "|b"), "a session id names one session, whichever machine lists it");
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

    /// A Grok bot lives in the cloud: each machine signed in to Grok Bot lists it, by one id, and
    /// it may have been put in from each. It is one member.
    #[test]
    fn a_bot_put_in_from_two_machines_is_one_member() {
        let bot = "524fe60f-0010-4e9f-bfc1-1936ea44b486";
        let mut book = Book::default();
        assert!(book.create("Pair", vec![member(&format!("|{bot}")), member(&format!("mini|{bot}"))]).is_err(), "two keys of one bot are not two members");
        let id = book.create("Shop", vec![member("|a"), member(&format!("|{bot}"))]).unwrap();
        book.add(&id, member(&format!("mini|{}", bot.to_uppercase()))).unwrap();
        assert_eq!(book.team(&id).unwrap().members.len(), 2, "added from the other machine: already in");
        // a book made before this knew: both keys stay as the user left them, and count once
        book.teams[0].members.push(member(&format!("mini|{bot}")));
        let team = book.team(&id).unwrap();
        assert_eq!(distinct(&team.members).iter().map(|m| m.key.as_str()).collect::<Vec<_>>(), vec!["|a".to_string(), format!("|{bot}")]);
        assert!(book.together("|a", &format!("mini|{bot}")) && book.together(&format!("other|{bot}"), "|a"), "whichever machine reaches it");
        assert!(!book.together(&format!("|{bot}"), &format!("mini|{bot}")), "not its own teammate");
        assert_eq!(book.of(&format!("mini|{bot}")).len(), 1);
        // taken out: every key that names it
        book.remove(&id, &format!("|{bot}")).unwrap();
        assert_eq!(book.team(&id).unwrap().members.iter().map(|m| m.key.as_str()).collect::<Vec<_>>(), vec!["|a"]);
    }

    /// A session's proposal reads its image from a file: a PNG or JPEG as it is when small.
    #[test]
    fn an_image_file_becomes_a_small_data_url() {
        let dir = std::env::temp_dir().join(format!("dispatch-image-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("logo.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\n0000").unwrap();
        assert_eq!(image_file(&png).unwrap(), "data:image/png;base64,iVBORw0KGgowMDAw");
        let jpg = dir.join("logo.jpg");
        std::fs::write(&jpg, [0xff, 0xd8, 0xff, 0xe0]).unwrap();
        assert!(image_file(&jpg).unwrap().starts_with("data:image/jpeg;base64,"));
        let text = dir.join("notes.txt");
        std::fs::write(&text, "not a picture").unwrap();
        assert!(image_file(&text).is_err());
        assert!(image_file(&dir.join("missing.png")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One too large is made a small PNG (macOS: sips): the app's own icon, at 1024 px.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_large_image_file_is_made_small() {
        let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/branding/icon-1024.png");
        assert!(std::fs::metadata(&icon).unwrap().len() as usize * 4 / 3 > IMAGE_MAX, "too large as it is");
        let url = image_file(&icon).unwrap();
        assert!(url.starts_with("data:image/png;base64,") && url.len() <= IMAGE_MAX);
        assert!(Picture { image: Some(url), ..Default::default() }.clean().unwrap().is_some());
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
    fn a_team_says_what_it_is_for_and_keeps_what_a_newer_version_wrote() {
        let mut book = Book::default();
        let id = book.create("Shop", vec![member("|a"), member("mini|b")]).unwrap();
        book.describe(&id, "  The shop's\nweb and API  ", "  Ship on Fridays.\nAsk Docs before renaming.  ").unwrap();
        let t = book.team(&id).unwrap().clone();
        assert_eq!(t.about, "The shop's web and API", "one line");
        assert_eq!(t.brief, "Ship on Fridays.\nAsk Docs before renaming.", "lines kept, ends trimmed");
        assert!(book.describe(&id, "", &"x".repeat(BRIEF_MAX + 1)).is_err(), "a brief is a page at most");
        assert!(book.describe("t-none", "x", "").is_err());
        // it goes to the other machine with the team
        let there = from_wire(&to_wire(&book, "air"), "mini");
        assert_eq!((there.teams[0].about.as_str(), there.teams[0].brief.as_str()), (t.about.as_str(), t.brief.as_str()));
        // a team with neither writes neither
        let plain = serde_json::to_string(&Team { id: "t-1".into(), name: "x".into(), ..Default::default() }).unwrap();
        assert!(!plain.contains("about") && !plain.contains("brief"), "{plain}");
        // what a newer version keeps about a team is saved and handed on as it is
        let newer = r#"{"teams":[{"id":"t-1","name":"Shop","members":[],"created":1,"folders":{"|":"/code/shop"}}],"updated":5}"#;
        let read: Book = serde_json::from_str(newer).unwrap();
        assert_eq!(read.teams[0].rest["folders"]["|"], "/code/shop");
        let again: Book = serde_json::from_str(&serde_json::to_string(&from_wire(&to_wire(&read, "air"), "mini")).unwrap()).unwrap();
        assert_eq!(again.teams[0].rest, read.teams[0].rest);
    }

    /// A team's rules: the defaults are written nowhere; each one changes only its own grant;
    /// they go to the other machine with the team; a newer version's rule is kept.
    #[test]
    fn a_teams_rules_decide_review_rounds_and_the_channel_for_it_alone() {
        let mut book = Book::default();
        let shop = book.create("Shop", vec![member("|a"), member("mini|b")]).unwrap();
        let docs = book.create("Docs", vec![member("|a"), member("|c")]).unwrap();
        assert!(book.writes_unseen("|a", "mini|b") && book.writes_unseen("mini|b", "|a"));
        assert_eq!(book.rounds_between("|a", "|c"), vec!["Docs".to_string()]);
        assert!(!book.pushes_all(&shop), "by default a post goes to the members it names");
        assert!(!book.pushes_all("t-none"));
        let plain = serde_json::to_string(&book.team(&shop).unwrap()).unwrap();
        assert!(!plain.contains("rules"), "the defaults are not written: {plain}");
        let strict = Rules { skip_review: false, rounds: false, channel: CHANNEL_ALL.into(), ..Default::default() };
        book.set_rules(&shop, strict.clone()).unwrap();
        assert!(!book.writes_unseen("|a", "mini|b"), "Shop reviews its messages");
        assert!(book.together("|a", "mini|b"), "and they are still teammates");
        assert!(book.rounds_between("|a", "mini|b").is_empty());
        assert!(book.pushes_all(&shop));
        assert!(book.writes_unseen("|a", "|c") && book.rounds_between("|c", "|a") == vec!["Docs".to_string()], "Docs is as it was");
        // a pair in both teams: Docs still lets them
        book.add(&docs, member("mini|b")).unwrap();
        assert!(book.writes_unseen("|a", "mini|b"));
        assert_eq!(book.rounds_between("mini|b", "|a"), vec!["Docs".to_string()]);
        assert!(book.set_rules(&shop, Rules { channel: "everyone".into(), ..Default::default() }).is_err());
        assert!(book.set_rules("t-none", Rules::default()).is_err());
        // to the other machine and back
        let there = from_wire(&to_wire(&book, "air"), "mini");
        assert_eq!(there.team(&shop).unwrap().rules, strict);
        // a rule a newer version adds is kept, and a book that predates rules reads as the defaults
        let newer = r#"{"teams":[{"id":"t-1","name":"Shop","members":[],"rules":{"channel":"all","files":"none"}},{"id":"t-2","name":"Old","members":[]}],"updated":5}"#;
        let read: Book = serde_json::from_str(newer).unwrap();
        assert!(read.teams[0].rules.pushes_all() && read.teams[0].rules.skip_review && read.teams[0].rules.rounds);
        assert_eq!(read.teams[0].rules.rest["files"], "none");
        assert!(serde_json::to_string(&read).unwrap().contains("\"files\":\"none\""));
        assert!(read.teams[1].rules.is_default());
        assert!(strict.for_members().contains("wait for the user's review") && Rules::default().for_members().contains("only the members it names"));
    }

    #[test]
    fn a_team_has_a_picture_of_its_own_that_goes_with_it() {
        let mut book = Book::default();
        let id = book.create("Shop", vec![member("|a"), member("mini|b")]).unwrap();
        let pic = |e: &str, c: &str, i: &str| Picture { emoji: Some(e.into()), color: Some(c.into()), image: Some(i.into()) };
        assert!(book.picture(&id, pic("🛒", "blue", "")).is_err(), "a color is #rrggbb");
        assert!(book.picture(&id, pic(&"🛒".repeat(13), "", "")).is_err(), "one emoji");
        assert!(book.picture(&id, pic("", "", "https://example.com/a.png")).is_err(), "an image is in the book, not fetched");
        assert!(book.picture(&id, pic("", "", "data:image/svg+xml;base64,PHN2Zz4=")).is_err(), "a PNG or a JPEG");
        assert!(book.picture(&id, pic("", "", &format!("data:image/png;base64,{}", "A".repeat(IMAGE_MAX)))).is_err(), "a small one");
        book.picture(&id, pic(" 🛒 ", "#0090FF", " data:image/jpeg;base64,/9j/AA== ")).unwrap();
        let shop = book.team(&id).unwrap().avatar.clone().unwrap();
        assert_eq!((shop.emoji.as_deref(), shop.color.as_deref(), shop.image.as_deref()), (Some("🛒"), Some("#0090ff"), Some("data:image/jpeg;base64,/9j/AA==")));
        // it goes to the other machine with the team
        let there = from_wire(&to_wire(&book, "air"), "mini");
        assert_eq!(there.teams[0].avatar, Some(shop));
        // an empty picture takes it away, and a team without one writes none
        book.picture(&id, pic(" ", "", "")).unwrap();
        assert_eq!(book.team(&id).unwrap().avatar, None);
        assert!(!serde_json::to_string(&book).unwrap().contains("avatar"));
        // a machine that does not know pictures yet hands one on as it is
        let older: Team = serde_json::from_str(r#"{"id":"t-1","name":"x","avatar":{"emoji":"🛒"}}"#).unwrap();
        assert_eq!(older.avatar.and_then(|a| a.emoji).as_deref(), Some("🛒"));
    }

    /// Two machines' books: one replaces the other only when it was made from it. Changed on
    /// both while apart, neither is replaced until the user picks, and after that both agree.
    #[test]
    fn a_book_replaces_another_only_when_made_from_it() {
        let book = |updated: i64, lineage: Vec<i64>, names: &[&str]| Book {
            teams: names.iter().map(|n| Team { id: format!("t-{n}"), name: n.to_string(), created: 1, members: vec![member("|a"), member("m|b")], ..Default::default() }).collect(),
            dismissed: vec![],
            updated,
            lineage,
        };
        let base = book(100, vec![], &["Shop"]);
        // the same version; and nothing here yet
        assert_eq!(meet(&base, &base), Meet::Keep);
        assert_eq!(meet(&Book::default(), &base), Meet::Take(base.clone()));
        assert_eq!(meet(&base, &Book::default()), Meet::Keep);
        // changed on one side only: the newer one wins on both, however its clock compares
        let later = book(90, vec![50, 100], &["Shop", "Docs"]);
        assert_eq!(meet(&base, &later), Meet::Take(later.clone()), "made from ours, even with a clock behind");
        assert_eq!(meet(&later, &base), Meet::Keep);
        // changed on both while apart: nobody's change is dropped
        let here = book(200, vec![100], &["Shop", "Docs"]);
        let there = book(210, vec![100], &["Shop", "Blog"]);
        assert_eq!(meet(&here, &there), Meet::Apart);
        assert_eq!(meet(&there, &here), Meet::Apart);
        // the user keeps one: it is made from both, so the other machine takes it, and then they agree
        for keep_theirs in [false, true] {
            let kept = settle(&here, &there, keep_theirs, 150);
            assert_eq!(kept.teams, if keep_theirs { there.teams.clone() } else { here.teams.clone() });
            assert!(kept.updated > 210, "newer than both, whatever the clock says");
            assert_eq!(meet(&there, &kept), Meet::Take(kept.clone()));
            assert_eq!(meet(&here, &kept), Meet::Take(kept.clone()));
            assert_eq!(meet(&kept, &there), Meet::Keep);
        }
        // apart, but only a suggestion turned down on each side: both refusals kept, no question,
        // and both machines make the same book
        let mut a = here.clone();
        a.dismissed = vec!["repo:x".into()];
        let mut b = here.clone();
        b.updated = 220;
        b.lineage = vec![100];
        b.dismissed = vec!["repo:y".into()];
        let (Meet::Take(ab), Meet::Take(ba)) = (meet(&a, &b), meet(&b, &a)) else { panic!("merged") };
        assert_eq!(ab, ba);
        assert_eq!(ab.dismissed, vec!["repo:x".to_string(), "repo:y".to_string()]);
        assert_eq!(meet(&ab, &ba), Meet::Keep);
    }

    /// A change on this machine remembers the version it was made from; the book travels with
    /// that memory, and the conflict waits on disk until the user picks.
    #[test]
    fn a_change_remembers_what_it_was_made_from_and_a_conflict_waits_for_the_user() {
        let _g = crate::i18n::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("dispatch-teams-lineage-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        change(|b| b.create("Shop", vec![member("|a"), member("m|b")]).map(|_| ())).unwrap();
        let first = load().updated;
        assert!(load().lineage.is_empty(), "nothing before the first change");
        change(|b| {
            b.dismiss("repo:x");
            Ok(())
        })
        .unwrap();
        let second = load();
        assert_eq!(second.lineage, vec![first]);
        assert_eq!(to_wire(&second, "me").lineage, vec![first], "and it travels");
        // the other machine changed its copy of the first version while apart
        let theirs = Book { teams: vec![], dismissed: vec![], updated: second.updated + 5, lineage: vec![first] };
        assert!(met("mini", &theirs).unwrap(), "a conflict is something to show");
        assert_eq!(load(), second, "this machine goes on with its own");
        assert_eq!(conflicts().len(), 1);
        assert!(!met("mini", &theirs).unwrap(), "met again: nothing new");
        assert_eq!(conflicts()[0].peer, "mini");
        // the user keeps the other machine's
        resolve("mini", true).unwrap();
        assert!(conflicts().is_empty() && load().teams.is_empty());
        assert!(matches!(meet(&theirs, &load()), Meet::Take(_)), "and the other machine will take it");
        assert!(resolve("mini", true).is_err(), "nothing left to pick");
        // a conflict is dropped when the books come together another way
        change(|b| b.create("Docs", vec![member("|a"), member("m|c")]).map(|_| ())).unwrap();
        let apart = Book { teams: vec![], dismissed: vec!["repo:z".into()], updated: load().updated + 9, lineage: vec![] };
        met("mini", &apart).unwrap();
        assert_eq!(conflicts().len(), 1);
        let made_from_ours = Book { teams: vec![], dismissed: vec![], updated: load().updated + 20, lineage: vec![load().updated, apart.updated] };
        assert!(met("mini", &made_from_ours).unwrap());
        assert!(conflicts().is_empty());
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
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
