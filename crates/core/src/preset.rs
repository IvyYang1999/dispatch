//! Two ready sets of the switches that decide how freely sessions reach and read each other.
//!
//! - `smooth`: a session's message goes out without the review window; other sessions read a
//!   session's latest rounds; a Codex thread in the middle of a turn gets a message inside it.
//! - `careful`: how Dispatch was before there were sets: the review window the first time a
//!   session writes to someone; other sessions see a session's name, line and project only; a
//!   Codex thread in the middle of a turn gets a message after it, unless it is urgent.
//!
//! A new user starts on `smooth`: Welcome offers both, and leaving it without a choice applies
//! `smooth` (`for_new_user`). The defaults in code stay `careful`, so nothing changes under
//! anyone who used Dispatch before. Welcome's choice takes Grok bots along (their rounds shared in
//! `smooth`); Settings' leaves Grok bots as they are, so one click there never opens a bot's
//! conversations. Neither touches what counts as the user's own word, the limits, or Claude
//! Code's own switch for sessions that skip permission checks (Welcome asks about that by itself).

use crate::review;
use crate::send::{BUSY_QUEUE, BUSY_STEER};
use anyhow::{anyhow, Result};
use serde_json::json;

pub const SMOOTH: &str = "smooth";
pub const CAREFUL: &str = "careful";
pub const CUSTOM: &str = "custom";

/// The three switches of a set: review, what a session shares by default, a busy Codex thread.
fn switches(name: &str) -> Option<(&'static str, &'static str, &'static str, &'static str)> {
    match name {
        SMOOTH => Some((SMOOTH, review::OFF, "rounds", BUSY_STEER)),
        CAREFUL => Some((CAREFUL, review::NEW, "basic", BUSY_QUEUE)),
        _ => None,
    }
}

/// Apply a set. `grok`: Grok bots' rounds go along (shared in `smooth`, not in `careful`).
pub fn apply(name: &str, grok: bool) -> Result<&'static str> {
    let (name, review_mode, share, busy) = switches(name).ok_or_else(|| anyhow!("a set is smooth or careful, not \"{name}\""))?;
    review::set_mode(review_mode)?;
    crate::share::set_default_level(share)?;
    crate::send::set_busy_mode(busy)?;
    if grok {
        crate::share::set_grok_rounds(name == SMOOTH)?;
    }
    crate::settings::set("preset", json!(name))?;
    Ok(name)
}

/// Which set these switches make, or `custom`.
fn matching(review_mode: &str, share: &str, busy: &str) -> &'static str {
    [SMOOTH, CAREFUL]
        .into_iter()
        .find(|n| switches(n).is_some_and(|(_, r, s, b)| (r, s, b) == (review_mode, share, busy)))
        .unwrap_or(CUSTOM)
}

/// Which set the switches make now, or `custom`.
pub fn current() -> &'static str {
    matching(review::mode(), crate::share::default_level(), crate::send::busy_mode())
}

/// Someone leaving Welcome for the first time without having chosen starts on `smooth`, Grok
/// bots included. Nothing changes when Welcome was seen through before (`was_onboarded`), a set
/// was chosen, or the switches were changed one by one meanwhile; Grok bots stay as they are when
/// their switch was set.
pub fn for_new_user(was_onboarded: bool) -> Result<()> {
    if was_onboarded || crate::settings::get("preset").is_some() || current() != CAREFUL {
        return Ok(());
    }
    apply(SMOOTH, crate::settings::get("share_grok").is_none()).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_name_their_set_or_custom() {
        assert_eq!(matching(review::OFF, "rounds", BUSY_STEER), SMOOTH);
        assert_eq!(matching(review::NEW, "basic", BUSY_QUEUE), CAREFUL);
        assert_eq!(matching(review::ALL, "basic", BUSY_QUEUE), CUSTOM);
        assert_eq!(matching(review::OFF, "rounds", BUSY_QUEUE), CUSTOM);
        assert!(switches("loose").is_none());
    }
}
