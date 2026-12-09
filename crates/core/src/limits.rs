//! Limits on agents waking each other. Two agents that answer each other could go on without
//! end, each turn starting the next, and the user would see one folded row in the feed. Two
//! limits stop that, each this machine's own setting with a default, checked where a copy
//! arrives (sent here, or come from a paired machine):
//!
//! - **An exchange.** After `replies()` messages between two sessions in one exchange, back to
//!   the user's last word in it, a further one does not wake its session: it waits for that
//!   session's next turn. Going on takes a new message, after asking the user.
//! - **An hour.** One sender wakes one session at most `wakes()` times an hour.
//!
//! A copy kept quiet this way is noted (`wake capped`), its sender is told why, and the app tells
//! the user once (`watch::Event::Limited`). Zero turns a limit off.

use crate::i18n::{fill, t};
use crate::store::{self, Store};
use serde_json::json;

pub const REPLIES_KEY: &str = "reply_limit";
pub const WAKES_KEY: &str = "wake_limit";
pub const REPLIES_DEFAULT: u64 = 32;
pub const WAKES_DEFAULT: u64 = 120;
/// What Settings offers; 0 is no limit.
pub const REPLIES_CHOICES: [u64; 4] = [12, 32, 64, 0];
pub const WAKES_CHOICES: [u64; 4] = [30, 120, 300, 0];

fn read(key: &str, default: u64) -> u64 {
    crate::settings::get(key).and_then(|v| v.as_u64()).unwrap_or(default)
}

/// Messages between two sessions in one exchange before a further one stops waking; 0: no limit.
pub fn replies() -> u64 {
    read(REPLIES_KEY, REPLIES_DEFAULT)
}

/// Times one sender wakes one session in an hour; 0: no limit.
pub fn wakes() -> u64 {
    read(WAKES_KEY, WAKES_DEFAULT)
}

/// Set one of the two limits, from the choices Settings offers.
pub fn set(key: &str, n: u64) -> anyhow::Result<u64> {
    let ok = match key {
        REPLIES_KEY => REPLIES_CHOICES.contains(&n),
        WAKES_KEY => WAKES_CHOICES.contains(&n),
        _ => anyhow::bail!("unknown limit: {key}"),
    };
    if !ok {
        anyhow::bail!("{n} is not one of the choices for {key}");
    }
    crate::settings::set(key, json!(n))?;
    Ok(n)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Capped {
    /// This many messages between the two in the exchange already.
    Exchange(u64),
    /// This sender woke this session this many times in the last hour.
    Hourly(u64),
}

impl Capped {
    /// For the delivery log.
    pub fn log(&self) -> String {
        match self {
            Capped::Exchange(n) => format!("exchange: {n} messages between the two without the user"),
            Capped::Hourly(n) => format!("hourly: this sender woke it {n} times in the last hour"),
        }
    }

    /// For the sender: what happened to its message and what to do.
    pub fn tell(&self, to_name: &str) -> String {
        match self {
            Capped::Exchange(n) => fill(t("limit.exchange"), &[("to", to_name), ("n", &n.to_string())]),
            Capped::Hourly(n) => fill(t("limit.hourly"), &[("to", to_name), ("n", &n.to_string())]),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Capped::Exchange(_) => "exchange",
            Capped::Hourly(_) => "hourly",
        }
    }
}

/// A session or a bot, not the person (app, command line) and not Dispatch's own notices.
fn agent(from: &str) -> bool {
    !crate::send::is_person(from) && from != crate::ops::NOTICE_FROM
}

/// Whether a new copy from `from` to the session `to` stays quiet, and why. `exchange` is the
/// copy's exchange (its dispatch id), None for a channel post (each post is its own).
pub fn capped(store: &Store, from: &str, to: &str, exchange: Option<&str>) -> Option<Capped> {
    capped_with(store, from, to, exchange, replies(), wakes(), chrono::Local::now().naive_local())
}

fn capped_with(store: &Store, from: &str, to: &str, exchange: Option<&str>, replies: u64, wakes: u64, now: chrono::NaiveDateTime) -> Option<Capped> {
    if !agent(from) {
        return None;
    }
    if let (true, Some(d)) = (replies > 0, exchange) {
        let mut copies = store.copies(d).unwrap_or_default();
        copies.sort_by(|a, b| a.created.cmp(&b.created));
        // back to the person's last word in it
        let since = copies.iter().rposition(|c| crate::send::is_person(&c.from)).map(|i| i + 1).unwrap_or(0);
        let between = |c: &&store::Letter| (c.from.eq_ignore_ascii_case(from) && c.to.eq_ignore_ascii_case(to)) || (c.from.eq_ignore_ascii_case(to) && c.to.eq_ignore_ascii_case(from));
        let n = copies[since..].iter().filter(between).count() as u64;
        if n >= replies {
            return Some(Capped::Exchange(n));
        }
    }
    if wakes > 0 {
        let hour_ago = now - chrono::Duration::hours(1);
        let n = store
            .list(Some(to), false)
            .unwrap_or_default()
            .iter()
            .filter(|l| l.wake && l.from.eq_ignore_ascii_case(from) && store::parse_time(&l.created).is_some_and(|at| at > hour_ago))
            .count() as u64;
        if n >= wakes {
            return Some(Capped::Hourly(n));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Letter;

    fn letter(from: &str, to: &str, exchange: &str, created: &str, wake: bool) -> Letter {
        serde_json::from_value(json!({
            "id": uuid::Uuid::new_v4().to_string(), "dispatch_id": exchange, "from": from, "from_name": from,
            "to": to, "to_name": to, "urgency": "普通", "wake": wake, "status": "已读", "created": created, "body": "hi"
        }))
        .unwrap()
    }

    #[test]
    fn agents_stop_waking_each_other_after_the_limits() {
        let dir = std::env::temp_dir().join(format!("dispatch-limits-{}", uuid::Uuid::new_v4()));
        let s = Store::at(dir.clone());
        let (a, b) = ("aaaaaaaa-1111-4222-8333-444455556666", "bbbbbbbb-1111-4222-8333-444455556666");
        let now = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap().and_hms_opt(12, 0, 0).unwrap();
        let at = |m: u32| format!("2026-12-07 11:{m:02}");
        // the user started it; then four messages back and forth
        s.write_letter(&mut letter("app", a, "x1", &at(0), true)).unwrap();
        for i in 0..4 {
            let (f, t) = if i % 2 == 0 { (a, b) } else { (b, a) };
            s.write_letter(&mut letter(f, t, "x1", &at(1 + i), true)).unwrap();
        }
        assert_eq!(capped_with(&s, a, b, Some("x1"), 4, 0, now), Some(Capped::Exchange(4)));
        assert_eq!(capped_with(&s, a, b, Some("x1"), 5, 0, now), None);
        assert_eq!(capped_with(&s, a, b, Some("x1"), 0, 0, now), None, "no limit");
        assert_eq!(capped_with(&s, a, b, None, 4, 0, now), None, "a channel post is its own");
        assert_eq!(capped_with(&s, "app", b, Some("x1"), 4, 4, now), None, "the person is never limited");
        // the user's word in the exchange starts the count again
        s.write_letter(&mut letter("app", a, "x1", &at(9), true)).unwrap();
        assert_eq!(capped_with(&s, a, b, Some("x1"), 4, 0, now), None);
        // an hour: a woke b twice in it (in x1); once more an hour and a half ago, and once
        // quietly, neither of which counts
        let mut old = letter(a, b, "x2", "2026-12-07 10:30", true);
        s.write_letter(&mut old).unwrap();
        s.write_letter(&mut letter(a, b, "x3", &at(50), false)).unwrap();
        assert_eq!(capped_with(&s, a, b, Some("x9"), 0, 2, now), Some(Capped::Hourly(2)));
        assert_eq!(capped_with(&s, a, b, Some("x9"), 0, 3, now), None);
        let c = "cccccccc-1111-4222-8333-444455556666";
        assert_eq!(capped_with(&s, c, b, Some("x9"), 0, 1, now), None, "each sender has its own count");
        let _ = std::fs::remove_dir_all(dir);
    }
}
