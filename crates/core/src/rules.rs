//! The user's rules between kinds of sessions: by the machine they are on and by what they run
//! on (Claude, Codex, Grok Bot, Antigravity). Each rule names who writes or reads (`from`) and
//! who is written to or read (`to`), and may set any of four things:
//!
//! - `review`: whether a message from `from` to `to` waits for the user's review window
//!   (`off`, `new`: the first time a sender writes to a recipient, `all`). It is decided where
//!   the message is sent from, so it applies when `from` is on this machine.
//! - `wake`: whether such a message wakes its session (true), or the session reads it the next
//!   time it speaks (false). Decided where it arrives: `to` is on this machine.
//! - `read`: how much `from` reads of `to` when it lists sessions or asks about one
//!   (`share::LEVELS`). Decided by the machine `to` is on.
//! - `word`: what the user's letting a message through is worth at `to` (`review::word_mode`).
//!   Decided where it arrives.
//!
//! The more specific rule wins: a rule that names a harness beats one that names only a machine,
//! a named machine beats "another machine", and one that names both sides beats one that names
//! one. Among equally specific rules the first in the list wins. What no rule sets is decided as
//! before: by a single session's or pair's setting, a team the two share, then the settings for
//! every session (`review`, `wake`, `share_default`, `users_word`). A session's own share level
//! and a pair the user let write without asking stay more specific than any rule here, and so
//! does a team's: those are about these very sessions.
//!
//! Rules are kept in the settings file (`rules`), so the app, the command line and the hook
//! read the same ones. They are this machine's: each machine applies its own to what it
//! decides, and the user sets them in the app only. Agents are told the ones that apply to
//! them (`for_session`), never asked to change them.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// The machine a rule's side names: this one, any other one, or a paired machine's id.
pub const HERE: &str = "here";
pub const ELSEWHERE: &str = "elsewhere";
pub const HARNESSES: [&str; 4] = ["claude", "codex", "grok", "antigravity"];
const MAX_RULES: usize = 100;

/// One side of a rule. Nothing set: any session.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Side {
    /// `here`, `elsewhere` or a paired machine's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// `claude`, `codex`, `grok` or `antigravity`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Rule {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub from: Side,
    #[serde(default)]
    pub to: Side,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word: Option<String>,
}

/// One end of a message or a read, as a rule sees it: its machine (None: this one) and what it
/// runs on (None: not known, which only a rule naming no harness matches).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Party {
    pub host: Option<String>,
    pub harness: Option<String>,
}

impl Party {
    pub fn here(harness: Option<&str>) -> Party {
        Party { host: None, harness: harness.map(str::to_lowercase) }
    }

    pub fn on(host: Option<&str>, harness: Option<&str>) -> Party {
        Party { host: host.map(str::to_string), harness: harness.map(str::to_lowercase) }
    }

    pub fn of(s: &crate::model::Session) -> Party {
        Party::on(s.host.as_ref().map(|h| h.id.as_str()), Some(crate::send::harness_code(s.harness)))
    }
}

impl Side {
    fn matches(&self, p: &Party) -> bool {
        let machine = match self.machine.as_deref() {
            None => true,
            Some(HERE) => p.host.is_none(),
            Some(ELSEWHERE) => p.host.is_some(),
            Some(id) => p.host.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(id)),
        };
        let harness = match self.harness.as_deref() {
            None => true,
            Some(h) => p.harness.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(h)),
        };
        machine && harness
    }

    /// How specific this side is: a harness counts more than a machine, a named machine more
    /// than "another one".
    fn weight(&self) -> u8 {
        let machine = match self.machine.as_deref() {
            None => 0,
            Some(HERE | ELSEWHERE) => 1,
            Some(_) => 2,
        };
        machine + if self.harness.is_some() { 3 } else { 0 }
    }

    /// Whether this side can only be another machine.
    fn elsewhere(&self) -> bool {
        self.machine.as_deref().is_some_and(|m| m != HERE)
    }

    fn clean(mut self) -> Result<Side> {
        self.machine = self.machine.map(|m| m.trim().to_string()).filter(|m| !m.is_empty() && m != "any");
        self.harness = self.harness.map(|h| h.trim().to_lowercase()).filter(|h| !h.is_empty() && h != "any");
        if let Some(h) = &self.harness {
            if !HARNESSES.contains(&h.as_str()) {
                return Err(anyhow!("a rule names claude, codex, grok or antigravity, not \"{h}\""));
            }
        }
        if let Some(m) = &self.machine {
            if m.len() > 128 {
                return Err(anyhow!("a machine id is at most 128 characters"));
            }
        }
        Ok(self)
    }
}

impl Rule {
    pub fn weight(&self) -> u8 {
        self.from.weight() + self.to.weight()
    }

    /// Whether the rule sets nothing this machine could apply: review needs a sender here, the
    /// other three a recipient here.
    fn applies_somewhere(&self) -> bool {
        (self.review.is_some() && !self.from.elsewhere()) || ((self.wake.is_some() || self.read.is_some() || self.word.is_some()) && !self.to.elsewhere())
    }

    fn clean(mut self) -> Result<Rule> {
        self.from = self.from.clean()?;
        self.to = self.to.clean()?;
        if let Some(r) = &self.review {
            if ![crate::review::OFF, crate::review::NEW, crate::review::ALL].contains(&r.as_str()) {
                return Err(anyhow!("a rule's review is off, new or all, not \"{r}\""));
            }
        }
        if let Some(r) = &self.read {
            if !crate::share::LEVELS.contains(&r.as_str()) {
                return Err(anyhow!("a rule's read is none, basic, asks or rounds, not \"{r}\""));
            }
        }
        if let Some(w) = &self.word {
            if ![crate::review::WORD_REVIEWED, crate::review::WORD_TRUSTED, crate::review::WORD_NEVER].contains(&w.as_str()) {
                return Err(anyhow!("a rule's word is reviewed, trusted or never, not \"{w}\""));
            }
        }
        // what this machine cannot decide is not kept: it would read as if it held
        if self.from.elsewhere() {
            self.review = None;
        }
        if self.to.elsewhere() {
            self.wake = None;
            self.read = None;
            self.word = None;
        }
        if self.id.trim().is_empty() {
            self.id = format!("r-{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
        }
        Ok(self)
    }
}

/// The rules, in the user's order.
pub fn list() -> Vec<Rule> {
    list_in(&crate::settings::read())
}

fn list_in(settings: &serde_json::Map<String, serde_json::Value>) -> Vec<Rule> {
    settings.get("rules").and_then(|v| serde_json::from_value::<Vec<Rule>>(v.clone()).ok()).unwrap_or_default()
}

/// Replace every rule (the app's table): each is checked, given an id when it has none, and
/// left out when it sets nothing this machine could apply.
pub fn set_all(rules: Vec<Rule>) -> Result<Vec<Rule>> {
    if rules.len() > MAX_RULES {
        return Err(anyhow!("at most {MAX_RULES} rules"));
    }
    let mut kept = vec![];
    for r in rules {
        let r = r.clean()?;
        if r.applies_somewhere() {
            kept.push(r);
        }
    }
    crate::settings::set("rules", json!(kept))?;
    Ok(kept)
}

/// The most specific rule that sets `get` and covers `from` → `to`. The parties are worked out
/// only when some rule sets it at all.
fn pick<T>(rules: &[Rule], get: impl Fn(&Rule) -> Option<T>, parties: impl FnOnce() -> (Party, Party)) -> Option<(T, String)> {
    let mut with: Vec<&Rule> = rules.iter().filter(|r| get(r).is_some()).collect();
    if with.is_empty() {
        return None;
    }
    let (from, to) = parties();
    // stable: the first of equally specific rules wins
    with.sort_by_key(|r| std::cmp::Reverse(r.weight()));
    with.into_iter().find(|r| r.from.matches(&from) && r.to.matches(&to)).and_then(|r| get(r).map(|v| (v, r.id.clone())))
}

fn review_value(v: &str) -> &'static str {
    match v {
        "off" => crate::review::OFF,
        "all" => crate::review::ALL,
        _ => crate::review::NEW,
    }
}

/// When a message a session here sends waits for review, by the rules: None when no rule says.
pub fn review(from: impl FnOnce() -> Party, to: &Party) -> Option<&'static str> {
    let rules = list();
    pick(&rules, |r| r.review.clone().filter(|_| !r.from.elsewhere()), || (Party { host: None, ..from() }, to.clone())).map(|(v, _)| review_value(&v))
}

/// Whether a message to a session here wakes it, by the rules, and the rule's id.
pub fn wake(from: &Party, to: impl FnOnce() -> Party) -> Option<(bool, String)> {
    let rules = list();
    pick(&rules, |r| r.wake.filter(|_| !r.to.elsewhere()), || (from.clone(), Party { host: None, ..to() }))
}

/// How much a reader reads of a session here, by the rules.
pub fn read(reader: &Party, target: impl FnOnce() -> Party) -> Option<&'static str> {
    let rules = list();
    pick(&rules, |r| r.read.clone().filter(|_| !r.to.elsewhere()), || (reader.clone(), Party { host: None, ..target() }))
        .and_then(|(v, _)| crate::share::LEVELS.iter().copied().find(|l| *l == v))
}

/// What the user's letting a message through is worth to a session here, by the rules.
pub fn word(from: &Party, to: impl FnOnce() -> Party) -> Option<&'static str> {
    let rules = list();
    pick(&rules, |r| r.word.clone().filter(|_| !r.to.elsewhere()), || (from.clone(), Party { host: None, ..to() })).map(|(v, _)| match v.as_str() {
        "trusted" => crate::review::WORD_TRUSTED,
        "never" => crate::review::WORD_NEVER,
        _ => crate::review::WORD_REVIEWED,
    })
}

fn side_text(s: &Side, peers: &[crate::peer::PeerInfo]) -> String {
    let machine = match s.machine.as_deref() {
        None => None,
        Some(HERE) => Some("on this machine".to_string()),
        Some(ELSEWHERE) => Some("on another machine".to_string()),
        Some(id) => Some(format!("on {}", peers.iter().find(|p| p.id.eq_ignore_ascii_case(id)).map(|p| p.name.clone()).unwrap_or_else(|| id.to_string()))),
    };
    let harness = s.harness.as_deref().map(|h| match h {
        "claude" => "Claude sessions",
        "codex" => "Codex threads",
        "grok" => "Grok bots",
        _ => "Antigravity conversations",
    });
    match (harness, machine) {
        (Some(h), Some(m)) => format!("{h} {m}"),
        (Some(h), None) => h.to_string(),
        (None, Some(m)) => format!("sessions {m}"),
        (None, None) => "any session".to_string(),
    }
}

/// The rules that touch a session here, in plain words, for that session (`dispatch_whoami`):
/// what it may expect when it writes or reads, and when others write to it.
pub fn for_session(s: &crate::model::Session) -> Vec<String> {
    let mut rules = list();
    if rules.is_empty() {
        return vec![];
    }
    // the most specific first: of two that cover the same session, the first one counts
    rules.sort_by_key(|r| std::cmp::Reverse(r.weight()));
    let me = Party::of(s);
    let peers = crate::peer::peers().unwrap_or_default();
    let mut out = vec![];
    for r in &rules {
        let (sends, gets) = (r.from.matches(&me) && !r.from.elsewhere(), r.to.matches(&me) && !r.to.elsewhere());
        let (from, to) = (side_text(&r.from, &peers), side_text(&r.to, &peers));
        if sends {
            if let Some(v) = &r.review {
                let how = match v.as_str() {
                    "off" => "go without the user's review",
                    "all" => "wait for the user's review every time",
                    _ => "wait for the user's review the first time you write to each one",
                };
                out.push(format!("Your messages to {to} {how}."));
            }
            if let Some(v) = &r.read {
                let how = match v.as_str() {
                    "none" => "only their names",
                    "basic" => "their names, what they are for and their projects",
                    "asks" => "also their titles and recent questions",
                    _ => "also their latest rounds",
                };
                out.push(format!("Of {to}, you read {how}, unless the user chose otherwise for one of them or you share a team."));
            }
        }
        if gets {
            if let Some(w) = r.wake {
                out.push(if w { format!("Messages from {from} wake you.") } else { format!("Messages from {from} do not wake you: you read them the next time you speak (replies to you still wake you).") });
            }
        }
    }
    if out.len() > 1 {
        out.push("Where two of these cover the same session, the one listed first counts.".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(from: Side, to: Side) -> Rule {
        Rule { id: String::new(), from, to, ..Default::default() }
    }

    fn side(machine: Option<&str>, harness: Option<&str>) -> Side {
        Side { machine: machine.map(str::to_string), harness: harness.map(str::to_string) }
    }

    #[test]
    fn the_more_specific_rule_wins() {
        let mut any_elsewhere = rule(side(Some(ELSEWHERE), None), Side::default());
        any_elsewhere.wake = Some(true);
        any_elsewhere.read = Some("basic".into());
        let mut grok = rule(side(None, Some("grok")), Side::default());
        grok.wake = Some(false);
        grok.read = Some("none".into());
        let mut grok_to_codex = rule(side(None, Some("grok")), side(None, Some("codex")));
        grok_to_codex.wake = Some(true);
        let mut mini = rule(side(Some("mini"), None), Side::default());
        mini.read = Some("rounds".into());
        // listed least specific first: the order does not decide between different weights
        let rules = vec![any_elsewhere.clone(), mini.clone(), grok.clone(), grok_to_codex.clone()];
        let wake = |from: Party, to: Party| pick(&rules, |r| r.wake, || (from, to)).map(|(v, _)| v);
        let read = |from: Party, to: Party| pick(&rules, |r| r.read.clone(), || (from, to)).map(|(v, _)| v);
        let claude_here = Party::here(Some("claude"));
        let codex_here = Party::here(Some("codex"));
        assert_eq!(wake(Party::on(Some("mini"), Some("grok")), claude_here.clone()), Some(false), "a harness beats a machine");
        assert_eq!(wake(Party::on(Some("mini"), Some("grok")), codex_here.clone()), Some(true), "both sides beat one");
        assert_eq!(wake(Party::on(Some("mini"), Some("codex")), claude_here.clone()), Some(true));
        assert_eq!(wake(Party::here(Some("codex")), claude_here.clone()), None, "no rule: as before");
        assert_eq!(read(Party::on(Some("mini"), Some("codex")), claude_here.clone()).as_deref(), Some("rounds"), "a named machine beats another machine");
        assert_eq!(read(Party::on(Some("other"), Some("codex")), claude_here.clone()).as_deref(), Some("basic"));
        assert_eq!(read(Party::on(Some("mini"), Some("grok")), claude_here.clone()).as_deref(), Some("none"));
        assert_eq!(read(Party::on(Some("mini"), None), claude_here.clone()).as_deref(), Some("rounds"), "an unknown harness meets only rules that name none");
        // equally specific: the first one listed
        let mut a = rule(side(None, Some("codex")), Side::default());
        a.wake = Some(false);
        let mut b = rule(Side::default(), side(None, Some("claude")));
        b.wake = Some(true);
        let rules = vec![b, a];
        assert_eq!(pick(&rules, |r| r.wake, || (Party::here(Some("codex")), Party::here(Some("claude")))).map(|(v, _)| v), Some(true));
    }

    #[test]
    fn a_rule_keeps_only_what_this_machine_decides() {
        let mut r = rule(side(Some(ELSEWHERE), None), side(Some("mini"), None));
        r.review = Some("all".into());
        r.wake = Some(false);
        let r = r.clean().unwrap();
        assert!(r.review.is_none() && r.wake.is_none(), "neither is sent from nor arrives here");
        assert!(!r.applies_somewhere());
        assert!(r.id.starts_with("r-"));
        let mut r = rule(side(None, Some("Grok")), side(Some("any"), None));
        r.review = Some("all".into());
        let r = r.clean().unwrap();
        assert_eq!(r.from.harness.as_deref(), Some("grok"));
        assert_eq!(r.to.machine, None);
        assert!(r.applies_somewhere());
        let mut bad = rule(side(None, Some("gpt")), Side::default());
        bad.wake = Some(true);
        assert!(bad.clean().is_err());
        let mut bad = rule(Side::default(), Side::default());
        bad.read = Some("everything".into());
        assert!(bad.clean().is_err());
    }

    #[test]
    fn rules_are_read_from_the_settings() {
        let mut m = serde_json::Map::new();
        m.insert("rules".into(), json!([{ "id": "r-1", "from": { "harness": "grok" }, "to": {}, "review": "all" }, { "junk": true }]));
        let rules = list_in(&m);
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].review.as_deref(), Some("all"));
        m.insert("rules".into(), json!("not a list"));
        assert!(list_in(&m).is_empty());
    }
}
