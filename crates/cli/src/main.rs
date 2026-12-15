use anyhow::{anyhow, Result};
use clap::{Parser, Subcommand};
use dispatch_core::i18n::{status_label, t};
use dispatch_core::{claude, discover, hook, model, peer, reach, send, store};
use std::io::{Read, Write};
use std::time::Duration;

#[derive(Parser)]
#[command(name = "dispatch", version, about = "Find an agent session on this machine and deliver a message into it")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List the sessions on this machine (running first)
    Sessions {
        #[arg(long)]
        json: bool,
        /// Include sessions that are not running
        #[arg(long)]
        all: bool,
    },
    /// Find sessions of any age, here and on paired machines; every word must match
    Find {
        /// Words from its name, project, folder, title, kind (Claude, Codex) or machine;
        /// `<machine>/<words>` looks on that machine only
        #[arg(required = true)]
        query: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Send a message to a session (id, id prefix, desktop name or title fragment)
    Send {
        #[arg(long)]
        to: Vec<String>,
        /// Who it is from, when not run inside a session: a name, which always waits for review (defaults to the session running this, a Grok bot's when the Grok Bot app ran the command, else "cli"; never "app", and never another Claude Code session or Codex thread)
        #[arg(long)]
        from: Option<String>,
        /// normal or urgent. Urgent: a Codex thread in the middle of a turn gets it inside that turn (when the shared Codex daemon runs it), and it counts as not delivered after 1 h instead of 24 h
        #[arg(long, default_value = "normal")]
        urgency: String,
        /// Do not wait for the transcript to confirm the queue
        #[arg(long)]
        no_wait: bool,
        /// Codex only: let `codex queue --resume` load a thread the daemon has not loaded
        #[arg(long)]
        allow_resume: bool,
        /// How long it may wait before it counts as not delivered: 30m, 2h, 1d (default: 1h urgent, 24h normal)
        #[arg(long)]
        deadline: Option<String>,
        /// What it is about in a few words, like a subject line: sent as the first line, and shown in the app's list
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        json: bool,
        text: Vec<String>,
    },
    /// Try a queued or failed message again now (by letter id or dispatch id)
    Retry {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Withdraw a queued or failed message: nothing delivers it any more
    Cancel {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// The postman's round: expire overdue messages, retry queued ones whose route is open now
    Sweep {
        #[arg(long)]
        json: bool,
    },
    /// Reply to a message (by its id) back to its sender
    Reply {
        id: String,
        text: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// The messages waiting for a session (what the hook hands over)
    Inbox {
        #[arg(long)]
        session: String,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Where a message stands: its copies, their delivery runs and receipts
    Status {
        id: String,
        /// Wait up to this many seconds (at most 120) for a copy to move on: reviewed, delivered, answered
        #[arg(long, default_value_t = 0)]
        wait: u64,
        #[arg(long)]
        json: bool,
        /// With --json, also give the full text of your own message (by default its first line and length; replies always come whole)
        #[arg(long)]
        body: bool,
    },
    /// Messages on this machine waiting for their session to be opened (a Claude Code session
    /// that is not running, a Codex thread no window has open), and how the app would open each
    Waiting {
        #[arg(long)]
        json: bool,
    },
    /// The conversations: one per pair who wrote to each other, newest first
    Threads {
        #[arg(long, default_value_t = 30)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// The Claude Code hook
    Hook {
        #[command(subcommand)]
        cmd: HookCmd,
    },
    /// Serve MCP over stdio (what the plugins start)
    Mcp,
    /// Who am I, as the session that started this process sees it
    Whoami,
    /// The teams the user made in the Dispatch app, each with its members (read only: a team
    /// is made and changed in the app)
    Teams {
        #[arg(long)]
        json: bool,
    },
    /// Propose a team, or a change to one, for the user to accept in the Dispatch app. Only
    /// when the user asked the session running this to set one up
    Propose {
        /// The team to change (its name or id); leave out to propose a new team
        #[arg(long)]
        team: Option<String>,
        /// The new team's name, or a new name for --team
        #[arg(long)]
        name: Option<String>,
        /// A session to put in (repeat): its address, id or <machine>/<session>; "me" is the
        /// session running this
        #[arg(long = "member", short = 'm')]
        members: Vec<String>,
        /// A member to take out of --team (repeat)
        #[arg(long)]
        remove: Vec<String>,
        /// One line on what the team is for
        #[arg(long)]
        about: Option<String>,
        /// What every member should know
        #[arg(long)]
        brief: Option<String>,
        /// One emoji for the team's picture ("" takes it away)
        #[arg(long)]
        emoji: Option<String>,
        /// The picture's background, #rrggbb ("" for the team's own)
        #[arg(long)]
        color: Option<String>,
        /// An image for the team's picture: a PNG or JPEG file, such as a product's logo, made
        /// small if it is large ("" takes it away)
        #[arg(long)]
        image: Option<String>,
        /// Several teams at once: a JSON file holding a list with one object per team, each with
        /// the fields above (team, name, members, remove, about, brief, emoji, color, image,
        /// why). The user sees them together and answers team by team
        #[arg(long)]
        batch: Option<String>,
        /// One line for the user: why you propose it
        #[arg(long)]
        why: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Post to a team's channel: every other member gets it; the ones named with --mention
    /// are woken, the others read it the next time they speak
    Post {
        /// The team's name or id
        team: String,
        text: Vec<String>,
        /// A member to wake (its name or address); repeat for more
        #[arg(long, short = 'm')]
        mention: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// The latest posts in a team's channel that this machine holds
    Channel {
        /// The team's name or id (default: the only team)
        team: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Say in one line what a session is for (the session this command runs in, unless
    /// --session names another), without putting it in the address book
    Describe {
        text: Vec<String>,
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// What this machine's Codex can do right now: CLI, daemon, loaded threads
    Codex,
    /// What this machine's Grok Bot can do right now: app, sign-in, the bots
    Grok,
    /// What this machine's Antigravity App can do right now: app, whether it is open, the
    /// conversations, the Dispatch skill
    Antigravity {
        /// Write the Dispatch skill into Antigravity's global skills folder
        #[arg(long)]
        install_skill: bool,
    },
    /// Put the binary at ~/.dispatch/bin/dispatch, install the hook from there, register with Codex
    Install,
    /// Other machines running Dispatch: list them, name this one, pair, scan the network
    Peers {
        #[command(subcommand)]
        cmd: Option<PeersCmd>,
        #[arg(long)]
        json: bool,
    },
    /// The address book: stable names for sessions (`add <name> [session]`, `remove <name>`)
    Contacts {
        #[command(subcommand)]
        cmd: Option<ContactsCmd>,
        #[arg(long)]
        json: bool,
    },
    /// Claude Code's setting for messages from other sessions: show it, or set accept / hold / refuse / default
    Inbound { value: Option<String> },
    /// Listen for other machines in the foreground (the app does this while it runs)
    Serve {
        /// Port to listen on (default 47831)
        #[arg(long)]
        port: Option<u16>,
    },
    /// Print the store folder
    Where,
}

#[derive(Subcommand)]
enum ContactsCmd {
    /// Every name and the session it points at
    List,
    /// Name a session (id, prefix, name or title fragment); without one, the session this command runs in
    Add {
        name: String,
        session: Option<String>,
        /// One line on what the session is for (other agents match it when looking for a role)
        #[arg(long)]
        about: Option<String>,
        /// The name is not the session's own but something it answers for that has no session
        /// of its own (a scheduled task, a bot): a message to that name goes to the session
        #[arg(long)]
        role: bool,
    },
    /// Forget a name
    Remove { name: String },
}

#[derive(Subcommand)]
enum PeersCmd {
    /// This machine and the paired ones, with who is online
    List,
    /// Rename this machine (the name other machines see)
    Name { name: String },
    /// Browse the network for other machines running Dispatch
    Scan,
    /// Show a pairing code for two minutes; the other machine pairs with it
    Code,
    /// Make a pairing link (ten minutes, one use) for a machine on another network
    Link,
    /// Pair with a machine: its name as seen on the network (or host:port) and the code it shows,
    /// or a pairing link from it
    Pair { target: String, code: Option<String> },
    /// Mark a machine confirmed after comparing the fingerprints both machines show
    Verify { name: String },
    /// What a machine's letters may do here: all, contacts (only to named sessions), ask (each waits for approval)
    Rule { name: String, rule: String },
    /// Turn the internet path (iroh) on or off; off means the local network only
    Internet { state: String },
    /// Use your own relay server (an iroh-relay URL), or `default` for n0's public relays
    Relay { url: String },
    /// Give a paired machine a fixed address (host:port) for when the network cannot see it
    Add { name: String, address: String },
    /// Forget a paired machine
    Remove { name: String },
}

#[derive(Subcommand)]
enum HookCmd {
    /// Add the hook to ~/.claude/settings.json (idempotent)
    Install,
    /// Remove it
    Uninstall,
    /// Is it installed?
    Status,
    /// Handle one hook event (Claude Code pipes the event JSON to stdin)
    Run,
}

fn main() {
    // `dispatch sessions | head` closes the pipe early: end quietly instead of panicking in println.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let code = match run() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("dispatch: {e:#}");
            1
        }
    };
    std::process::exit(code);
}

/// Who a command-line message is from.
///
/// - `app` is never accepted: only the app writes as the person, and what it sends skips review.
/// - Run inside a Claude Code session, a Codex thread, an Antigravity conversation or for a
///   Grok bot by the Grok Bot app, the command sends as that one, and `--from` may only name it.
/// - Run anywhere else, `--from` may not name a Claude Code session or a Codex thread (they are
///   recognized when they run the command themselves). Any other name, a Grok bot's for one, is
///   taken as what the sender calls itself: it always waits for the user's review, and the app
///   shows it as a claim.
/// - With neither, the sender is the unrecognized command line.
fn sender_identity(from: Option<String>) -> Result<(String, String)> {
    // one line, and short: it is shown as the sender in the line that introduces the message
    let from = from.map(|f| dispatch_core::model::one_line(&f).chars().take(60).collect::<String>().trim().to_string()).filter(|f| !f.is_empty());
    if from.as_deref().map(|f| f.eq_ignore_ascii_case("app")).unwrap_or(false) {
        return Err(anyhow!("{}", t("cli.from_app")));
    }
    match (running_inside(), from) {
        (Some((id, name)), Some(f)) => {
            if names(&f, &id, &name) {
                Ok((id, name))
            } else {
                let shown = dispatch_core::contacts::for_session(&id, None).map(|c| c.name).unwrap_or(name);
                Err(anyhow!("{}", t("cli.from_other").replace("{me}", &shown).replace("{from}", &f)))
            }
        }
        (Some(me), None) => Ok(me),
        (None, Some(f)) => {
            if claims_a_session(&f) {
                Err(anyhow!("{}", t("cli.from_session").replace("{from}", &f)))
            } else {
                Ok((f.clone(), f))
            }
        }
        (None, None) => Ok(("cli".into(), "cli".into())),
    }
}

/// The Claude Code session or Codex thread this command runs in, when it runs in one.
fn running_inside() -> Option<(String, String)> {
    if let Ok(sid) = std::env::var("CLAUDE_SESSION_ID") {
        if model::is_uuid(&sid) {
            let name = claude::find_live(&sid).and_then(|i| i.name).unwrap_or_else(|| model::short_id(&sid));
            return Some((sid.to_lowercase(), name));
        }
    }
    dispatch_core::ops::caller().map(|c| (c.id, c.name))
}

/// Whether `f` names this session: its id, an id prefix, its name, or anything that resolves to it.
fn names(f: &str, id: &str, name: &str) -> bool {
    f.eq_ignore_ascii_case(id)
        || (f.len() >= 8 && id.starts_with(&f.to_lowercase()))
        || f.eq_ignore_ascii_case(name)
        || send::resolve(f).map(|s| s.id.eq_ignore_ascii_case(id)).unwrap_or(false)
}

/// Whether `f` is a Claude Code session or a Codex thread: an id, or a name or id prefix that
/// picks one out (a fragment of a title does not count).
fn claims_a_session(f: &str) -> bool {
    if model::is_uuid(f) {
        return true;
    }
    matches!(send::resolve_how(f), Ok((s, m)) if m != send::Match::Fragment && matches!(s.harness, model::Harness::Claude | model::Harness::Codex | model::Harness::Antigravity))
}

fn run() -> Result<i32> {
    let cli = Cli::parse();
    let st = store::Store::open();
    match cli.cmd {
        Cmd::Where => {
            println!("{}", st.root().display());
        }
        Cmd::Mcp => {
            dispatch_core::mcp::serve(&st);
        }
        Cmd::Whoami => {
            println!("{}", serde_json::to_string_pretty(&dispatch_core::ops::whoami()?)?);
        }
        Cmd::Teams { json } => {
            let v = dispatch_core::ops::teams();
            if json {
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(v.clone()))?);
            } else {
                let teams = v["teams"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
                for c in v["conflicts"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
                    println!("{}", t("cli.teams_conflict").replace("{machine}", c["machine"].as_str().unwrap_or("")));
                }
                if teams.is_empty() {
                    println!("{}", t("cli.teams_none"));
                }
                for team in teams {
                    match team["about"].as_str().filter(|a| !a.is_empty()) {
                        Some(about) => println!("{}  · {about}", team["name"].as_str().unwrap_or("")),
                        None => println!("{}", team["name"].as_str().unwrap_or("")),
                    }
                    for m in team["members"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
                        let s = &m["session"];
                        let mark = if s["running"].as_bool().unwrap_or(false) { "●" } else { "○" };
                        let place = match (m["state"].as_str().unwrap_or(""), m["machine"].as_str()) {
                            ("here", Some(machine)) => format!("{} · {machine}", s["harness"].as_str().unwrap_or("")),
                            ("here", None) => s["harness"].as_str().unwrap_or("").to_string(),
                            ("away", Some(machine)) => format!("{machine} · {}", t("cli.teams_away")),
                            ("gone", _) => t("cli.teams_gone").to_string(),
                            _ => t("cli.teams_unpaired").to_string(),
                        };
                        println!("  {mark} {}  ({place})", m["name"].as_str().unwrap_or(""));
                    }
                }
            }
        }
        Cmd::Propose { team, name, members, remove, about, brief, emoji, color, image, batch, why, json } => {
            let v = match batch {
                Some(file) => {
                    let text = std::fs::read_to_string(&file).map_err(|e| anyhow!("{file}: {e}"))?;
                    let list: Vec<serde_json::Value> = serde_json::from_str(&text).map_err(|e| anyhow!("{file}: {e}"))?;
                    let of = |v: &serde_json::Value| {
                        let text = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
                        let list = |k: &str| v.get(k).and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
                        dispatch_core::ops::TeamProposal { team: text("team"), name: text("name"), members: list("members"), remove: list("remove"), about: text("about"), brief: text("brief"), emoji: text("emoji"), color: text("color"), image: text("image"), why: text("why") }
                    };
                    dispatch_core::ops::propose_teams(list.iter().map(of).collect(), why)?
                }
                None => dispatch_core::ops::propose_team(dispatch_core::ops::TeamProposal { team, name, members, remove, about, brief, emoji, color, image, why })?,
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(v.clone()))?);
            } else {
                let ids: Vec<&str> = match v["proposals"].as_array() {
                    Some(all) => all.iter().filter_map(|p| p["id"].as_str()).collect(),
                    None => v["proposal"]["id"].as_str().into_iter().collect(),
                };
                println!("{}", t("cli.proposed").replace("{id}", &ids.join(", ")));
            }
        }
        Cmd::Post { team, text, mention, json } => {
            let body = read_text(text)?;
            // a session posts as itself; a person at a terminal as the user
            let (id, name) = running_inside().unwrap_or_else(|| ("cli".into(), t("me").into()));
            let v = dispatch_core::channel::post(&st, Some(&team), &body, &mention, &dispatch_core::channel::Poster { id, name })?;
            if json {
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(v.clone()))?);
            } else {
                let names = |key: &str, named: Option<bool>| v[key].as_array().map(|a| a.iter().filter(|x| named.is_none_or(|n| x["named"].as_bool() == Some(n))).filter_map(|x| x["name"].as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
                println!("{}", t("cli.posted").replace("{team}", v["team"]["name"].as_str().unwrap_or("")));
                let woken = names("sent", Some(true));
                if !woken.is_empty() {
                    println!("  {}", t("cli.posted_woken").replace("{list}", &woken));
                }
                let unnamed = |pushed: bool| v["sent"].as_array().map(|a| a.iter().filter(|x| x["named"].as_bool() == Some(false) && x["pushed"].as_bool().unwrap_or(true) == pushed).filter_map(|x| x["name"].as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
                let quiet = unnamed(true);
                if !quiet.is_empty() {
                    println!("  {}", t("cli.posted_quiet").replace("{list}", &quiet));
                }
                let kept = unnamed(false);
                if !kept.is_empty() {
                    println!("  {}", t("cli.posted_kept").replace("{list}", &kept));
                }
                let left = names("left_out", None);
                if !left.is_empty() {
                    println!("  {}", t("cli.posted_left").replace("{list}", &left));
                }
            }
        }
        Cmd::Channel { team, limit, json } => {
            let me = running_inside().map(|(id, _)| dispatch_core::teams::member_key(None, &id));
            let v = dispatch_core::channel::posts(&st, team.as_deref(), limit, me.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(v.clone()))?);
            } else {
                let posts = v["posts"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
                if posts.is_empty() {
                    println!("{}", t("cli.channel_none").replace("{team}", v["team"]["name"].as_str().unwrap_or("")));
                }
                for p in posts {
                    let named: Vec<&str> = p["named"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
                    let at = if named.is_empty() { String::new() } else { format!("  → {}", named.iter().map(|n| format!("@{n}")).collect::<Vec<_>>().join(" ")) };
                    println!("{}  {}{at}", p["created"].as_str().unwrap_or(""), p["from"].as_str().unwrap_or(""));
                    for line in p["body"].as_str().unwrap_or("").lines() {
                        println!("  {line}");
                    }
                }
            }
        }
        Cmd::Describe { text, session, json } => {
            let v = dispatch_core::ops::describe(session.as_deref(), &text.join(" "))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(v.clone()))?);
            } else {
                println!("{}", v["text"].as_str().unwrap_or(""));
            }
        }
        Cmd::Codex => {
            let s = dispatch_core::codex::state_now();
            println!("{}", t("cli.codex_cmd").replace("{v}", if s.cli { t("cli.yes") } else { t("cli.no") }));
            println!("{}", t("cli.daemon").replace("{v}", if s.daemon { t("cli.on") } else { t("cli.off") }).replace("{p}", &dispatch_core::codex::daemon_socket().display().to_string()));
            println!("{}", t("cli.loaded").replace("{v}", &if s.loaded.is_empty() { t("cli.none").to_string() } else { s.loaded.iter().map(|x| model::short_id(x)).collect::<Vec<_>>().join(" ") }));
            if s.cli {
                match dispatch_core::codex::Server::connect() {
                    Ok(mut srv) => {
                        println!("{}", t("cli.appserver").replace("{v}", if srv.shared { t("cli.shared") } else { t("cli.private") }));
                        match srv.list_threads(5) {
                            Ok(list) => {
                                println!("{}", t("cli.thread_list").replace("{n}", &list.len().to_string()));
                                for th in list {
                                    println!("  {} {} {}", th.get("id").and_then(|v| v.as_str()).map(model::short_id).unwrap_or_default(), th.pointer("/status/type").and_then(|v| v.as_str()).unwrap_or("?"), th.get("name").or(th.get("title")).and_then(|v| v.as_str()).unwrap_or(""));
                                }
                            }
                            Err(e) => println!("{}", t("cli.thread_list_failed").replace("{e}", &format!("{e:#}"))),
                        }
                    }
                    Err(e) => println!("{}", t("cli.appserver_failed").replace("{e}", &format!("{e:#}"))),
                }
            }
        }
        Cmd::Antigravity { install_skill } => {
            use dispatch_core::antigravity as agy;
            if install_skill {
                println!("{}", t("cli.agy_skill_done").replace("{path}", &agy::install_skill()?.display().to_string()));
            }
            let yes = |v: bool| if v { t("cli.yes") } else { t("cli.no") };
            println!("{}", t("cli.agy_app").replace("{v}", yes(agy::installed())));
            println!("{}", t("cli.agy_open").replace("{v}", yes(agy::hub().is_some())));
            println!("{}", t("cli.agy_skill").replace("{v}", agy::skill_state()));
            let list = agy::conversations();
            println!("{}", t("cli.agy_conversations").replace("{n}", &list.len().to_string()));
            for c in list.iter().take(20) {
                let name = if c.title.is_empty() { &c.preview } else { &c.title };
                println!("  {}  {}  {}{}", model::short_id(&c.id), model::local_minute(c.last_active), truncate(name, 48), if c.busy { "  …" } else { "" });
            }
        }
        Cmd::Grok => {
            let s = dispatch_core::grok::state_now();
            println!("{}", t("cli.grok_app").replace("{v}", if s.app { t("cli.yes") } else { t("cli.no") }));
            println!("{}", t("cli.grok_login").replace("{v}", if s.signed_in { t("cli.yes") } else { t("cli.no") }));
            if let Some(e) = &s.error {
                println!("{}", t("cli.grok_error").replace("{e}", e));
            }
            println!("{}", t("cli.grok_bots").replace("{n}", &s.bots.len().to_string()));
            for b in &s.bots {
                println!("  {}  {}{}  {}", model::short_id(&b.id), b.name, if b.is_group { " (group)" } else { "" }, truncate(&b.description, 48));
            }
        }
        Cmd::Install => {
            let home = model::home_dir();
            let bin_dir = home.join(".dispatch").join("bin");
            std::fs::create_dir_all(&bin_dir)?;
            let target = bin_dir.join(if cfg!(windows) { "dispatch.exe" } else { "dispatch" });
            let me = std::env::current_exe()?;
            if me != target {
                let tmp = bin_dir.join(".dispatch.tmp");
                std::fs::copy(&me, &tmp)?;
                std::fs::rename(&tmp, &target)?;
            }
            println!("{}", t("cli.binary").replace("{p}", &target.display().to_string()));
            hook::install(&target.to_string_lossy())?;
            println!("{}", t("cli.hook_installed"));
            if let Ok(out) = dispatch_core::codex::command().args(["mcp", "add", "dispatch", "--", &target.to_string_lossy(), "mcp"]).output() {
                if out.status.success() {
                    println!("{}", t("cli.codex_registered"));
                } else {
                    println!("{}", t("cli.codex_register_failed").replace("{e}", String::from_utf8_lossy(&out.stderr).trim()));
                }
            } else {
                println!("{}", t("cli.codex_missing"));
            }
            println!("{}", t("cli.claude_plugin").replace("{cmd}", "claude plugin marketplace add IvyYang1999/dispatch && claude plugin install dispatch@dispatch"));
        }
        Cmd::Peers { cmd, json } => match cmd.unwrap_or(PeersCmd::List) {
            PeersCmd::List => {
                let v = peer::overview()?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(v.clone()))?);
                } else {
                    print_peers(&v);
                }
            }
            PeersCmd::Name { name } => {
                let me = peer::set_name(&name)?;
                println!("{}", t("cli.peers_named").replace("{name}", &me.name));
            }
            PeersCmd::Scan => {
                peer::mdns::scan(Duration::from_secs(2));
                let v = peer::overview()?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(v.clone()))?);
                } else {
                    print_peers(&v);
                }
            }
            PeersCmd::Code => {
                if peer::mdns::serving().is_none() {
                    println!("{}", t("cli.peers_code_needs_listener"));
                }
                let (code, secs) = peer::new_code()?;
                let me = peer::me()?;
                println!("{}", t("cli.peers_code").replace("{code}", &code).replace("{secs}", &secs.to_string()).replace("{name}", &me.name));
            }
            PeersCmd::Link => {
                let (link, secs) = peer::new_link()?;
                println!("{}", t("cli.peers_link").replace("{link}", &link).replace("{secs}", &secs.to_string()));
            }
            PeersCmd::Pair { target, code } => {
                let p = if peer::is_link(&target) {
                    peer::pair_link(&target)?
                } else {
                    peer::pair(&target, code.as_deref().ok_or_else(|| anyhow!("{}", t("cli.peers_need_code")))?)?
                };
                println!("{}", t("cli.peers_paired").replace("{name}", &p.name).replace("{id}", &model::short_id(&p.id)));
                println!("  {}", peer::fingerprint(&p.public_key)?);
                if !p.verified {
                    println!("{}", t("cli.peers_unverified").replace("{name}", &p.name));
                }
            }
            PeersCmd::Verify { name } => {
                let (p, n) = peer::verify_peer(&name)?;
                println!("{}", t("cli.peers_verified").replace("{name}", &p.name).replace("{n}", &n.to_string()));
            }
            PeersCmd::Rule { name, rule } => {
                let p = peer::set_rule(&name, rule.trim())?;
                println!("{}", t("cli.peers_rule").replace("{name}", &p.name).replace("{rule}", &p.rule));
            }
            PeersCmd::Internet { state } => {
                let on = matches!(state.trim(), "on" | "true" | "1" | "yes");
                dispatch_core::settings::set("peer_internet", serde_json::Value::Bool(on))?;
                println!("{}", t("cli.peers_internet").replace("{v}", if on { t("cli.on") } else { t("cli.off") }));
                println!("{}", t("cli.peers_restart"));
            }
            PeersCmd::Relay { url } => {
                let url = url.trim();
                if url == "default" || url.is_empty() {
                    dispatch_core::settings::set("peer_relay", serde_json::Value::Null)?;
                } else {
                    dispatch_core::settings::set("peer_relay", serde_json::Value::String(url.to_string()))?;
                }
                println!("{}", t("cli.peers_relay").replace("{v}", &peer::net::relay_url().unwrap_or_else(|| t("cli.peers_relay_default").to_string())));
                println!("{}", t("cli.peers_restart"));
            }
            PeersCmd::Add { name, address } => {
                let p = peer::set_address(&name, Some(address))?;
                println!("{}", t("cli.peers_address").replace("{name}", &p.name).replace("{addr}", p.address.as_deref().unwrap_or("")));
            }
            PeersCmd::Remove { name } => match peer::forget(&name)? {
                Some(p) => println!("{}", t("cli.peers_removed").replace("{name}", &p.name)),
                None => return Err(anyhow!("{}", t("cli.peers_not_found").replace("{q}", &name))),
            },
        },
        Cmd::Contacts { cmd, json } => match cmd.unwrap_or(ContactsCmd::List) {
            ContactsCmd::List => {
                let v = dispatch_core::ops::contacts();
                if json {
                    println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(v.clone()))?);
                } else {
                    let rows = v["contacts"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
                    if rows.is_empty() {
                        println!("{}", t("cli.contacts_none"));
                    }
                    for c in rows {
                        let mark = if c["provisional"].as_bool().unwrap_or(false) { "≈ " } else { "" };
                        println!("{:<24} {:<8} {:<9} {:<4} {:<32} {}", truncate(&format!("{mark}{}", c["address"].as_str().unwrap_or("")), 24), c["harness"].as_str().unwrap_or(""), c["short_id"].as_str().unwrap_or(""), if c["running"].as_bool().unwrap_or(false) { t("cli.running_mark") } else { "  " }, truncate(&c["cwd"].as_str().map(model::short_cwd).unwrap_or_default(), 32), c["about"].as_str().unwrap_or(""));
                    }
                    let roles = v["roles"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
                    if !roles.is_empty() {
                        println!("{}", t("cli.roles_title"));
                    }
                    for r in roles {
                        println!("{:<24} → {:<9} {:<26} {}", truncate(r["name"].as_str().unwrap_or(""), 24), r["short_id"].as_str().unwrap_or(""), truncate(r["session_name"].as_str().unwrap_or(""), 26), r["about"].as_str().unwrap_or(""));
                    }
                }
            }
            ContactsCmd::Add { name, session, about, role } => {
                let v = if role { dispatch_core::ops::register_role(&name, session.as_deref(), "cli", about.as_deref())? } else { dispatch_core::ops::register(&name, session.as_deref(), "cli", about.as_deref())? };
                if json {
                    println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(v.clone()))?);
                } else {
                    println!("{}", v["text"].as_str().unwrap_or(""));
                }
            }
            ContactsCmd::Remove { name } => {
                dispatch_core::ops::unregister(&name)?;
                println!("{}", t("cli.contacts_removed").replace("{name}", &name));
            }
        },
        Cmd::Inbound { value } => {
            if let Some(v) = value {
                let v = v.trim().to_ascii_lowercase();
                let set = match v.as_str() {
                    "accept" | "hold" | "refuse" => Some(v.as_str()),
                    "default" | "unset" | "none" => None,
                    _ => return Err(anyhow!("{}", t("cli.inbound_bad"))),
                };
                claude::set_inbound(set)?;
                println!("{}", t("cli.inbound_set"));
            }
            let now = claude::inbound_setting();
            println!("{}", t("cli.inbound_now").replace("{v}", now.as_deref().unwrap_or("-")));
            println!("{}", match now.as_deref() { Some("accept") => t("cli.inbound_accept"), Some("hold") => t("cli.inbound_hold"), Some("refuse") => t("cli.inbound_refuse"), _ => t("cli.inbound_unset") });
        }
        Cmd::Serve { port } => {
            if let Some(p) = peer::mdns::serving() {
                return Err(anyhow!("{}", t("cli.serve_busy").replace("{port}", &p.to_string())));
            }
            let h = peer::serve(port.unwrap_or(0))?;
            println!("{}", t("cli.serve").replace("{port}", &h.port.to_string()).replace("{mdns}", if h.mdns { t("cli.on") } else { t("cli.off") }));
            if let Some(id) = &h.internet {
                println!("{}", t("cli.serve_internet").replace("{id}", id));
            }
            // the postman's round, as the app's watcher would do it
            loop {
                std::thread::sleep(Duration::from_secs(30));
                let _ = dispatch_core::ops::sweep(&st);
            }
        }
        Cmd::Sessions { json, all } => {
            let hook_on = hook::installed();
            let list: Vec<model::Session> = discover::sessions().into_iter().filter(|s| all || s.running).collect();
            if json {
                // what each session shares with other sessions (agents read this too)
                let rows: Vec<serde_json::Value> = list
                    .iter()
                    .map(|s| {
                        let mut r = serde_json::to_value(reach::decide(s, hook_on)).unwrap_or_default();
                        if let Some(o) = r.as_object_mut() {
                            o.remove("mode");
                            o.remove("client");
                        }
                        serde_json::json!({ "session": dispatch_core::share::for_agents(serde_json::to_value(s).unwrap_or_default()), "reach": r })
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(serde_json::to_value(&rows)?))?);
            } else {
                if list.is_empty() {
                    println!("{}", t("cli.no_running"));
                }
                for s in &list {
                    let r = reach::decide(s, hook_on);
                    let shown = dispatch_core::share::for_agents(serde_json::to_value(s).unwrap_or_default());
                    println!(
                        "{:<18} {:<7} {:<4} {:<26} {:<32} {}",
                        truncate(&s.short_address(), 18),
                        s.harness.label(),
                        if s.running { t("cli.running_mark") } else { "  " },
                        truncate(shown["name"].as_str().unwrap_or(""), 26),
                        truncate(shown["cwd"].as_str().map(model::short_cwd).or_else(|| shown["project"].as_str().map(str::to_string)).as_deref().unwrap_or(""), 32),
                        r.text
                    );
                }
            }
        }
        Cmd::Find { query, json } => {
            let q = query.join(" ");
            if json {
                println!("{}", serde_json::to_string_pretty(&dispatch_core::share::list_for_agents(dispatch_core::ops::search(&q), "sessions"))?);
            } else {
                let hook_on = hook::installed();
                let mut found = dispatch_core::ops::find_sessions(&q);
                if found.is_empty() {
                    println!("{}", t("cli.find_none").replace("{q}", &q));
                    // somewhere to go from here: the recent ones, said not to be matches
                    found = dispatch_core::ops::recent_instead(&q).into_iter().map(|s| (s, "recent")).collect();
                    if !found.is_empty() {
                        println!("{}", t("cli.find_recent"));
                    }
                }
                let now = model::now_ms();
                let view = dispatch_core::about::View::load();
                for (i, (s, why)) in found.iter().enumerate() {
                    let r = reach::decide(s, hook_on);
                    let shown = dispatch_core::share::for_agents(serde_json::to_value(s).unwrap_or_default());
                    // what it was asked lately, for the first few and only where it shares that
                    let lately = if i < 20 && matches!(shown["share"].as_str(), Some("asks" | "rounds")) && dispatch_core::lately::readable(s, now) { dispatch_core::lately::shown(s) } else { vec![] };
                    println!(
                        "{:<26} {:<7} {:<4} {:<11} {:<26} {:<32} {}",
                        truncate(&s.short_address(), 26),
                        s.harness.label(),
                        if s.running { t("cli.running_mark") } else { "  " },
                        model::local_minute(s.last_active),
                        truncate(shown["name"].as_str().unwrap_or(""), 26),
                        truncate(shown["cwd"].as_str().map(model::short_cwd).or_else(|| shown["project"].as_str().map(str::to_string)).as_deref().unwrap_or(""), 32),
                        r.text
                    );
                    // what it is for and what it answers for, unless it shares only its name
                    if shown["share"].as_str() != Some("none") {
                        let known = view.of(s);
                        if let Some(a) = &known.about {
                            println!("    {}", truncate(a, 110));
                        }
                        for r in &known.roles {
                            println!("    ↳ {}{}", r.name, r.about.as_deref().map(|a| format!(": {}", truncate(a, 90))).unwrap_or_default());
                        }
                    }
                    if *why == "asked" {
                        println!("    {}", t("cli.find_asked"));
                    }
                    for l in &lately {
                        println!("    › {}", truncate(l, 110));
                    }
                }
            }
        }
        Cmd::Send { to, from, urgency, no_wait, allow_resume, deadline, title, json, text } => {
            if to.is_empty() {
                return Err(anyhow!("{}", t("cli.to_required")));
            }
            let body = dispatch_core::ops::with_title(title.as_deref(), &read_text(text)?);
            let deadline = dispatch_core::ops::parse_deadline(deadline.as_deref())?;
            let (from_id, from_name) = sender_identity(from)?;
            let dispatch_id = uuid_v4();
            let urgency = store::urgency_stored(&urgency).to_string();
            let mut reports = vec![];
            // a sender not recognized: why, in each copy's log, worked out once
            let mut why = None;
            for who in &to {
                let (target, how) = send::resolve_how(who)?;
                let rep = send::send(&st, send::Request { to: target.clone(), from: from_id.clone(), from_name: from_name.clone(), text: body.clone(), urgency: urgency.clone(), dispatch_id: Some(dispatch_id.clone()), wait: !no_wait, allow_resume, deadline, review: true, quiet: false, channel: None })?;
                dispatch_core::ops::note_unrecognized(&st, &rep.letter_id, &from_id, &mut why);
                if !json {
                    println!("→ {} ({}): {} [{}]", target.address(), target.short_id, rep.detail, model::short_id(&rep.letter_id));
                    if let Some(n) = dispatch_core::ops::remember_match(who, &target, how) {
                        println!("  {}", n["note"].as_str().unwrap_or(""));
                    }
                } else {
                    dispatch_core::ops::remember_match(who, &target, how);
                }
                reports.push(rep);
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(serde_json::to_value(&reports)?))?);
            }
        }
        Cmd::Reply { id, text, json } => {
            let body = read_text(text)?;
            let v = dispatch_core::ops::reply_as_agent(&st, &id, &body)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(v.clone()))?);
            } else {
                println!("↩ {} ({}): {}", v["to"]["name"].as_str().unwrap_or(""), model::short_id(v["to"]["id"].as_str().unwrap_or("")), v["detail"].as_str().unwrap_or(""));
            }
            // the reply did not go: a script must not take it for an answer
            if v["replied"] == false {
                std::process::exit(1);
            }
        }
        Cmd::Inbox { session, all, json } => {
            let target = send::resolve(&session)?;
            // held for the user's review: not sent yet, so not in its recipient's inbox
            let letters: Vec<store::Letter> = st.list(Some(&target.id), !all)?.into_iter().filter(|l| l.status != store::REVIEW).collect();
            if json {
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(serde_json::to_value(&letters)?))?);
            } else if letters.is_empty() {
                println!("{}", t("cli.inbox_empty").replace("{who}", &target.display_name()).replace("{unread}", if all { "" } else { t("cli.unread") }));
            } else {
                for l in &letters {
                    println!("{}\n    {}", t("cli.inbox_line").replace("{id}", &model::short_id(&l.id)).replace("{status}", status_label(&l.status)).replace("{from}", &send::sender_text(l)).replace("{created}", &l.created), first_line(&l.body));
                    // what the user saw of it, when the sending machine said
                    if let Some(mark) = send::mark_text(l) {
                        println!("    {mark}");
                    }
                }
            }
        }
        Cmd::Retry { id, json } => {
            let v = dispatch_core::ops::retry(&st, &id)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(v.clone()))?);
            } else {
                for c in v["copies"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
                    println!("↻ {} ({}): {}", c["to_name"].as_str().unwrap_or(""), model::short_id(c["to"].as_str().unwrap_or("")), c["detail"].as_str().unwrap_or(""));
                }
            }
        }
        Cmd::Cancel { id, json } => {
            let v = dispatch_core::ops::cancel(&st, &id, "cli")?;
            if json {
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(v.clone()))?);
            } else {
                println!("{}", v["text"].as_str().unwrap_or(""));
            }
        }
        Cmd::Sweep { json } => {
            let v = dispatch_core::ops::sweep(&st)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(v.clone()))?);
            } else {
                let retried = v["retried"].as_array().map(|a| a.len()).unwrap_or(0);
                println!("{}", t("cli.sweep").replace("{failed}", &v["failed"].to_string()).replace("{retried}", &retried.to_string()));
                for c in v["retried"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
                    println!("{}", t("cli.sweep_retry").replace("{to}", c["to_name"].as_str().unwrap_or("")).replace("{detail}", c["detail"].as_str().unwrap_or("")));
                }
            }
        }
        Cmd::Status { id, wait, json, body } => {
            let v = dispatch_core::ops::status_wait(&st, &id, wait)?;
            if json {
                let mut out = v.clone();
                dispatch_core::ops::for_sender(&mut out, dispatch_core::ops::caller().map(|c| c.id).as_deref(), body);
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(out))?);
            } else {
                for c in v["copies"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
                    println!("{} → {} ({}): {}\n    {}", c["from_name"].as_str().unwrap_or(""), c["to_name"].as_str().unwrap_or(""), model::short_id(c["to"].as_str().unwrap_or("")), c["stage"].as_str().unwrap_or(""), t("cli.file").replace("{p}", c["path"].as_str().unwrap_or("")));
                    for r in c["runs"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
                        let at = r["at"].as_str().unwrap_or("");
                        println!("    {} {} {} {}", at.get(11..19).unwrap_or(at), r["action"].as_str().unwrap_or(""), r["result"].as_str().unwrap_or(""), r["detail"].as_str().unwrap_or(""));
                    }
                }
            }
        }
        Cmd::Waiting { json } => {
            let list = dispatch_core::wake::waiting(&st);
            if json {
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(serde_json::json!({ "mode": dispatch_core::wake::mode(), "waiting": list })))?);
            } else {
                for w in &list {
                    let s = &w["session"];
                    let how = s["url"].as_str().unwrap_or("-");
                    println!("{}  {} ({})  from {}  since {}{}\n    {}", model::short_id(w["letter_id"].as_str().unwrap_or("")), s["name"].as_str().unwrap_or(""), s["harness"].as_str().unwrap_or(""), w["from_name"].as_str().unwrap_or(""), w["since"].as_str().unwrap_or(""), if w["woken"] == true { "  [opened]" } else { "" }, how);
                }
            }
        }
        Cmd::Threads { limit, json } => {
            let v = dispatch_core::ops::threads(&st, limit)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&dispatch_core::store::for_agents(v.clone()))?);
            } else {
                for th in v["threads"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
                    let who = |p: &serde_json::Value| match p["host_name"].as_str() {
                        Some(h) if !h.is_empty() => format!("{} @ {h}", p["name"].as_str().unwrap_or("")),
                        _ => p["name"].as_str().unwrap_or("").to_string(),
                    };
                    let last = th["last"]["body"].as_str().unwrap_or("").lines().next().unwrap_or("").chars().take(60).collect::<String>();
                    let attention = th["attention"].as_str().map(|k| format!("  [{k}]")).unwrap_or_default();
                    println!("{} ⇄ {}  ({})  {}{}\n    {}", who(&th["a"]), who(&th["b"]), th["count"], th["last_at"].as_str().unwrap_or(""), attention, last);
                }
            }
        }
        Cmd::Hook { cmd } => match cmd {
            HookCmd::Install => {
                let bin = std::env::current_exe()?.to_string_lossy().to_string();
                hook::install(&bin)?;
                println!("{}", t("cli.hook_done").replace("{bin}", &bin));
            }
            HookCmd::Uninstall => {
                hook::uninstall()?;
                println!("{}", t("cli.hook_removed"));
            }
            HookCmd::Status => {
                println!("{}", if hook::installed() { t("cli.installed") } else { t("cli.not_installed") });
            }
            HookCmd::Run => {
                let mut input = String::new();
                std::io::stdin().read_to_string(&mut input)?;
                let out = hook::run(&st, &input)?;
                if out.to_stderr {
                    eprint!("{}", out.text);
                } else {
                    print!("{}", out.text);
                }
                let _ = std::io::stdout().flush();
                return Ok(out.exit_code);
            }
        },
    }
    Ok(0)
}

fn print_peers(v: &serde_json::Value) {
    let me = &v["me"];
    println!("{}", t("cli.peers_me").replace("{name}", me["name"].as_str().unwrap_or("")).replace("{id}", &model::short_id(me["id"].as_str().unwrap_or(""))));
    let listening = me["listening"].as_u64().map(|p| p.to_string()).unwrap_or_else(|| t("cli.peers_not_listening").to_string());
    println!("{}", t("cli.peers_listening").replace("{v}", &listening));
    println!("{}", t("cli.peers_internet").replace("{v}", if v["internet"].as_bool().unwrap_or(false) { t("cli.on") } else { t("cli.off") }));
    println!("{}", t("cli.peers_relay").replace("{v}", v["relay"].as_str().unwrap_or(t("cli.peers_relay_default"))));
    let peers = v["peers"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
    if peers.is_empty() {
        println!("{}", t("cli.peers_none"));
    }
    for p in peers {
        let state = if p["online"].as_bool().unwrap_or(false) { t("cli.peers_online") } else { t("cli.peers_offline") };
        let link = p["link"].as_str().unwrap_or("-");
        let confirmed = if p["verified"].as_bool().unwrap_or(false) { "✓" } else { "?" };
        println!(
            "  {:<20} {:<9} {:<6} {:<7} {} {}  {}  {}",
            truncate(p["name"].as_str().unwrap_or(""), 20),
            model::short_id(p["id"].as_str().unwrap_or("")),
            state,
            link,
            confirmed,
            p["fingerprint"].as_str().unwrap_or(""),
            p["rule"].as_str().unwrap_or("all"),
            p["address"].as_str().unwrap_or("")
        );
        if p["superseded"].as_bool().unwrap_or(false) {
            println!("    {}", t("cli.peers_superseded").replace("{id}", &model::short_id(p["id"].as_str().unwrap_or(""))));
        } else if !p["verified"].as_bool().unwrap_or(true) {
            println!("    {}", t("cli.peers_unverified").replace("{name}", p["name"].as_str().unwrap_or("")));
        }
    }
    let seen = v["seen"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
    if !seen.is_empty() {
        println!("{}", t("cli.peers_seen"));
        for s in seen {
            // IPv4 first: that is the address a person would type
            let addrs = s["addrs"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
            let addr = addrs.iter().filter_map(|a| a.as_str()).find(|a| !a.contains(':')).or_else(|| addrs.first().and_then(|a| a.as_str())).unwrap_or("?");
            println!("  {:<20} {:<9} {}:{}", truncate(s["name"].as_str().unwrap_or(""), 20), model::short_id(s["id"].as_str().unwrap_or("")), addr, s["port"]);
        }
    }
}

fn read_text(words: Vec<String>) -> Result<String> {
    let joined = words.join(" ");
    if !joined.trim().is_empty() {
        return Ok(joined);
    }
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s)?;
    if s.trim().is_empty() {
        return Err(anyhow!("{}", t("cli.empty_text")));
    }
    Ok(s)
}

fn uuid_v4() -> String {
    // the core crate owns the uuid dependency; a v4 from there keeps versions aligned
    dispatch_core::send::new_id()
}

fn truncate(s: &str, n: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= n {
        s.to_string()
    } else {
        format!("{}…", chars[..n - 1].iter().collect::<String>())
    }
}

fn first_line(s: &str) -> String {
    truncate(s.lines().next().unwrap_or(""), 60)
}
