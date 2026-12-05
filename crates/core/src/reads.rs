//! Who read whom. Every time a session is handed what another session shares beyond its name
//! and the line about it (its recent questions, or its latest rounds), a line goes into
//! `reads.jsonl` on this machine: when, who read, whose, and what it was handed. A read across
//! two machines is kept on both: the one that served it and the one that asked. The app shows
//! them on a session's page: who read it, and whom it read.
//!
//! Two ways in: `dispatch_context` on one session (`context`), and a list of sessions
//! (`dispatch_find`, `dispatch_sessions`) where a session that shares its questions shows the
//! last ones (`list`). A list is noted once an hour for each reader and session, or a search
//! would write a line for every candidate every time.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Lines kept: when the file passes this, the oldest go.
const KEEP: usize = 2000;
/// A list read again by the same reader within this long is not noted again.
const LIST_QUIET_SECS: i64 = 3600;

/// One side of a read: a session, on this machine (`host` none) or on a paired one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Side {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_name: Option<String>,
    #[serde(default)]
    pub name: String,
}

impl Side {
    pub fn of(s: &crate::model::Session) -> Side {
        Side { id: s.id.to_lowercase(), host: s.host.as_ref().map(|h| h.id.clone()), host_name: s.host.as_ref().map(|h| h.name.clone()), name: s.display_name() }
    }

    /// The session calling Dispatch here, or the command line when none is behind it.
    pub fn caller() -> Side {
        match crate::ops::caller() {
            Some(c) => Side { id: c.id.to_lowercase(), host: None, host_name: None, name: c.name },
            None => Side { id: "cli".into(), host: None, host_name: None, name: crate::i18n::t("reads.cli").to_string() },
        }
    }

    fn is(&self, id: &str, host: Option<&str>) -> bool {
        self.id.eq_ignore_ascii_case(id) && self.host.as_deref() == host
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Read {
    /// When, as an RFC 3339 time on this machine's clock.
    pub at: String,
    pub reader: Side,
    pub target: Side,
    /// `context` (it asked for this session) or `list` (it was in a search or a list).
    pub via: String,
    /// What it was handed: `asks` (recent questions) or `rounds` (the latest rounds too).
    pub level: String,
    #[serde(default)]
    pub questions: usize,
    #[serde(default)]
    pub rounds: usize,
    /// The teams it shares with the reader, when that is why it saw the rounds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub team: Vec<String>,
}

fn path() -> std::path::PathBuf {
    crate::store::Store::open().root().join("reads.jsonl")
}

/// Every read noted here, oldest first.
pub fn list() -> Vec<Read> {
    std::fs::read_to_string(path()).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

fn append(new: &[Read]) {
    if new.is_empty() {
        return;
    }
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut all: Vec<String> = std::fs::read_to_string(&p).unwrap_or_default().lines().map(str::to_string).collect();
    all.extend(new.iter().filter_map(|r| serde_json::to_string(r).ok()));
    if all.len() > KEEP {
        all.drain(..all.len() - KEEP);
    }
    let tmp = p.with_extension("jsonl.tmp");
    if std::fs::write(&tmp, all.join("\n") + "\n").is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

/// Note what `context` handed `reader` about `target`, when it was more than a name and a line.
pub fn context(reader: &Side, target: &Side, handed: &Value) {
    let questions = handed["questions"].as_array().map(|a| a.len()).unwrap_or(0);
    let rounds = handed["rounds"].as_array().map(|a| a.len()).unwrap_or(0);
    if questions == 0 && rounds == 0 {
        return;
    }
    let team = handed["team"].as_array().map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_string)).collect()).unwrap_or_default();
    append(&[Read {
        at: chrono::Local::now().to_rfc3339(),
        reader: reader.clone(),
        target: target.clone(),
        via: "context".into(),
        level: if rounds > 0 { "rounds" } else { "asks" }.into(),
        questions,
        rounds,
        team,
    }]);
}

/// Note the sessions in a list for agents (`share::list_for_agents`) that showed their recent
/// questions, once an hour for each reader and session.
pub fn listed(reader: &Side, shown: &[Value]) {
    let now = chrono::Local::now();
    let mut new = Vec::new();
    let recent: Vec<Read> = list().into_iter().rev().take_while(|r| chrono::DateTime::parse_from_rfc3339(&r.at).map(|at| (now.fixed_offset() - at).num_seconds() < LIST_QUIET_SECS).unwrap_or(false)).collect();
    for v in shown {
        let n = v["lately"].as_array().map(|a| a.len()).unwrap_or(0);
        if n == 0 {
            continue;
        }
        let target = Side {
            id: v["id"].as_str().unwrap_or("").to_lowercase(),
            host: v["host"]["id"].as_str().map(str::to_string),
            host_name: v["host"]["name"].as_str().map(str::to_string),
            name: v["name"].as_str().unwrap_or("").to_string(),
        };
        if target.id.is_empty() || recent.iter().any(|r| r.via == "list" && r.reader == *reader && r.target.is(&target.id, target.host.as_deref())) {
            continue;
        }
        if new.iter().any(|r: &Read| r.target.is(&target.id, target.host.as_deref())) {
            continue;
        }
        new.push(Read { at: now.to_rfc3339(), reader: reader.clone(), target, via: "list".into(), level: "asks".into(), questions: n, rounds: 0, team: vec![] });
    }
    append(&new);
}

/// What was read of a session, and what it read: newest first, at most `limit` each.
pub fn of(id: &str, host: Option<&str>, limit: usize) -> (Vec<Read>, Vec<Read>) {
    let all = list();
    let read_it = all.iter().rev().filter(|r| r.target.is(id, host)).take(limit).cloned().collect();
    let it_read = all.iter().rev().filter(|r| r.reader.is(id, host)).take(limit).cloned().collect();
    (read_it, it_read)
}

/// The reads of a session as the app shows them: on its own machine when it is elsewhere and
/// that machine answers (its reads are kept there), with what this machine noted itself.
pub fn page(s: &crate::model::Session, limit: usize) -> Value {
    let host = s.host.as_ref().map(|h| h.id.as_str());
    let (mut read_it, mut it_read) = of(&s.id, host, limit);
    let mut elsewhere = false;
    if let Some(h) = &s.host {
        match crate::peer::reads(h, &s.id, limit) {
            Ok((theirs_read_it, theirs_it_read)) => {
                // as that machine wrote them: its own sessions have no host there
                let here = |side: &mut Side| {
                    if side.host.is_none() {
                        side.host = Some(h.id.clone());
                        side.host_name = Some(h.name.clone());
                    } else if side.host.as_deref() == Some(crate::peer::me().map(|m| m.id).unwrap_or_default().as_str()) {
                        side.host = None;
                        side.host_name = None;
                    }
                };
                for mut r in theirs_read_it.into_iter().chain(theirs_it_read) {
                    here(&mut r.reader);
                    here(&mut r.target);
                    let list = if r.target.is(&s.id, host) { &mut read_it } else { &mut it_read };
                    // a read between this machine and that one is kept on both
                    if !list.iter().any(|x| x.reader == r.reader && x.target == r.target && x.via == r.via && near(&x.at, &r.at)) {
                        list.push(r);
                    }
                }
                for list in [&mut read_it, &mut it_read] {
                    list.sort_by(|a, b| b.at.cmp(&a.at));
                    list.truncate(limit);
                }
            }
            Err(_) => elsewhere = true,
        }
    }
    serde_json::json!({ "read_it": read_it, "it_read": it_read, "elsewhere": elsewhere })
}

/// Two times of one read written on two machines, a moment apart.
fn near(a: &str, b: &str) -> bool {
    match (chrono::DateTime::parse_from_rfc3339(a), chrono::DateTime::parse_from_rfc3339(b)) {
        (Ok(a), Ok(b)) => (a - b).num_seconds().abs() < 120,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn side(id: &str, host: Option<&str>) -> Side {
        Side { id: id.into(), host: host.map(str::to_string), host_name: host.map(|h| format!("{h}-name")), name: id.to_uppercase() }
    }

    #[test]
    fn a_read_of_questions_or_rounds_is_noted_and_a_name_alone_is_not() {
        let dir = std::env::temp_dir().join(format!("dispatch-reads-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        std::fs::create_dir_all(&dir).unwrap();
        let (r, t) = (side("aaaa", None), side("bbbb", Some("m2")));
        context(&r, &t, &json!({ "share": "basic", "about": "shop" }));
        assert!(list().is_empty(), "a name and a line are not a read");
        context(&r, &t, &json!({ "share": "rounds", "team": ["Shop"], "questions": [1, 2, 3], "rounds": [1, 2] }));
        let l = list();
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].level.as_str(), l[0].rounds, l[0].questions, l[0].team.clone()), ("rounds", 2, 3, vec!["Shop".to_string()]));
        let (read_it, it_read) = of("bbbb", Some("m2"), 10);
        assert_eq!((read_it.len(), it_read.len()), (1, 0));
        assert_eq!(of("aaaa", None, 10).1.len(), 1, "what it read");
        assert!(of("bbbb", None, 10).0.is_empty(), "the same id on this machine is another session");

        // a list shows recent questions: noted once an hour for a reader and a session
        let shown = vec![json!({ "id": "cccc", "name": "C", "lately": ["x", "y"] }), json!({ "id": "dddd", "name": "D" })];
        listed(&r, &shown);
        listed(&r, &shown);
        let lists: Vec<Read> = list().into_iter().filter(|x| x.via == "list").collect();
        assert_eq!(lists.len(), 1, "once, and not for one that showed nothing");
        assert_eq!((lists[0].target.id.as_str(), lists[0].questions), ("cccc", 2));
        listed(&side("eeee", None), &shown);
        assert_eq!(list().iter().filter(|x| x.via == "list").count(), 2, "another reader is noted");
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_file_keeps_the_latest_lines() {
        let dir = std::env::temp_dir().join(format!("dispatch-reads-keep-{}", uuid::Uuid::new_v4()));
        crate::store::set_thread_root(Some(dir.clone()));
        std::fs::create_dir_all(&dir).unwrap();
        let line = |n: usize| serde_json::to_string(&Read { at: format!("t{n}"), reader: side("a", None), target: side(&format!("s{n}"), None), via: "context".into(), level: "asks".into(), questions: 1, ..Default::default() }).unwrap();
        std::fs::write(path(), (0..KEEP).map(line).collect::<Vec<_>>().join("\n") + "\n").unwrap();
        context(&side("a", None), &side("last", None), &json!({ "questions": [1] }));
        let l = list();
        assert_eq!(l.len(), KEEP);
        assert_eq!((l[0].target.id.as_str(), l[KEEP - 1].target.id.as_str()), ("s1", "last"));
        crate::store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
