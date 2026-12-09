//! dispatch-core: find an agent session on this machine and deliver a message into it.
//!
//! - `discover`: the sessions on this machine (Claude Code, Codex), live or recent.
//! - `antigravity`: the Antigravity App's conversations, through the app's own `agentapi`.
//! - `claude`: a running Claude Code session's inbox socket, its transcript, receipts.
//! - `store`: the message store (one Markdown file per recipient, a run log per message).
//! - `reach`: how a message reaches a session right now (at once, later, not at all).
//! - `hook`: the Claude Code hook that hands waiting messages over.
//! - `send`: the delivery ladder, tying the above together.
//! - `i18n`: the language of everything a person reads (English, Chinese).
//! - `lately`: what a session was asked lately, for finding the right one.
//! - `settings`: the settings file the app writes and the CLI and hook read.
//! - `watch`: what changed in the feed, for the menu bar item and notifications.
//! - `peer`: other machines running Dispatch: pairing, the wire, remote sessions, mirroring.
//! - `contacts`: the address book: stable names for sessions, kept past discovery's window.
//! - `transcript`: the last turns of a session's own record, for the session page.
//! - `rules`: the user's rules between kinds of sessions, by machine and by harness.

mod snapshot;
pub mod about;
pub mod antigravity;
pub mod channel;
pub mod claude;
pub mod codex;
pub mod contacts;
pub mod discover;
pub mod grok;
pub mod hook;
pub mod i18n;
pub mod lately;
pub mod limits;
pub mod mcp;
pub mod model;
pub mod ops;
pub mod peer;
pub mod preset;
pub mod projects;
pub mod proposals;
pub mod reach;
pub mod repo;
pub mod rules;
pub mod review;
pub mod send;
pub mod settings;
pub mod share;
pub mod reads;
pub mod store;
pub mod teams;
pub mod transcript;
pub mod wake;
pub mod watch;

pub use model::*;
