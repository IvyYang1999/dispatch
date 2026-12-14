//! The listener: accepts peers, answers their requests, and runs the mDNS side.

use super::wire::{self, Conn, RemoteCopy, RemoteSession, Request, Response};
use super::{mdns, me, net, peer_by_key, private_key, remember, sign, take_pairing, PeerInfo, DEFAULT_PORT};
use crate::i18n::t;
use crate::store::{self, Letter, Store};
use crate::{discover, hook, ops, reach, send};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

const IO_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_BODY: usize = 256 * 1024;

pub struct ServerHandle {
    pub port: u16,
    pub mdns: bool,
    /// This machine's iroh endpoint id when the internet path listens too.
    pub internet: Option<String>,
}

fn bind(pref: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind(("0.0.0.0", pref)).or_else(|_| TcpListener::bind(("0.0.0.0", 0)))
}

/// Start listening and advertising in background threads. `pref` 0 means the default port;
/// a taken port falls back to a free one.
pub fn serve(pref: u16) -> anyhow::Result<ServerHandle> {
    let pref = if pref == 0 { DEFAULT_PORT } else { pref };
    let listener = bind(pref)?;
    let port = listener.local_addr()?.port();
    let key = private_key()?;
    std::thread::Builder::new().name("dispatch-peer-accept".into()).spawn(move || {
        for s in listener.incoming() {
            let Ok(s) = s else { continue };
            let key = key.clone();
            let _ = std::thread::Builder::new().name("dispatch-peer-conn".into()).spawn(move || {
                let _ = handle_stream(s, &key);
            });
        }
    })?;
    let mdns_on = match mdns::start(port) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("dispatch: mDNS is off: {e:#}");
            mdns::note_serving(port, false);
            false
        }
    };
    let internet = if net::enabled() {
        match net::serve(port) {
            Ok(id) => Some(id),
            Err(e) => {
                eprintln!("dispatch: the internet path is off: {e:#}");
                None
            }
        }
    } else {
        None
    };
    Ok(ServerHandle { port, mdns: mdns_on, internet })
}

fn handle_stream(s: TcpStream, key: &[u8]) -> anyhow::Result<()> {
    s.set_read_timeout(Some(IO_TIMEOUT))?;
    s.set_write_timeout(Some(IO_TIMEOUT))?;
    let _ = s.set_nodelay(true);
    let mut conn = wire::respond(s, key)?;
    serve_conn(&mut conn)
}

/// Answer what one connection asks: the key exchange first when it comes, then one request.
pub(crate) fn serve_conn(conn: &mut Conn) -> anyhow::Result<()> {
    for _ in 0..2 {
        let req: Request = conn.recv()?;
        let keys = matches!(req, Request::Keys { .. });
        let resp = handle(conn, req);
        let refused = matches!(resp, Response::Error { .. });
        conn.send(&resp)?;
        if !keys || refused {
            break;
        }
    }
    Ok(())
}

/// Answer one request from an authenticated connection.
pub(crate) fn handle(conn: &Conn, req: Request) -> Response {
    let me = match me() { Ok(me) => me, Err(e) => return Response::Error { message: format!("{e:#}") } };
    match req {
        Request::Hello => Response::Welcome { id: me.id, name: me.name, version: env!("CARGO_PKG_VERSION").into(), iroh: net::my_id() },
        Request::Pair { proof, id, name, iroh, iroh_addr } => {
            if id.trim().is_empty() || name.trim().is_empty() {
                return Response::Error { message: "pairing needs an id and a name".into() };
            }
            match take_pairing(|code| wire::proof_ok(code, &conn.handshake_hash, &proof)) {
                Ok(Some(kind)) => {
                    let p = PeerInfo {
                        id: id.trim().to_string(),
                        name: name.trim().chars().take(48).collect(),
                        public_key: hex::encode(&conn.remote_key),
                        address: None,
                        paired_at: store::now_text(),
                        iroh_id: iroh,
                        iroh_addr,
                        // a code is shown and typed in the same room; a link travels, so its
                        // pairing waits for the fingerprints to be compared
                        verified: kind != "link",
                        rule: "all".into(),
                    };
                    match remember(p) {
                        Ok(()) => Response::Paired { id: me.id, name: me.name, iroh: net::my_id(), iroh_addr: net::my_addr() },
                        Err(e) => Response::Error { message: format!("{e:#}") },
                    }
                }
                Ok(None) => Response::Error { message: "the pairing code did not match".into() },
                Err(e) => Response::Error { message: e.into() },
            }
        }
        other => {
            let peer = match peer_by_key(&conn.remote_key) {
                Ok(Some(peer)) => peer,
                Ok(None) => return Response::Error { message: "not paired with this machine".into() },
                Err(e) => return Response::Error { message: format!("{e:#}") },
            };
            let store = Store::open();
            match other {
                Request::Sessions { query, knows } => {
                    sessions_response(query.as_deref(), &knows, &discover::ClientStates::snapshot(), Some(&peer.id))
                }
                Request::Keys { iroh, iroh_addr } => match super::pin_keys(&peer.id, iroh, iroh_addr) {
                    Ok(()) => Response::Keys { iroh: net::my_id(), iroh_addr: net::my_addr() },
                    Err(e) => Response::Error { message: e.to_string() },
                },
                Request::Deliver { letter, signature, zone } => deliver_in(&store, &peer, letter, signature, zone),
                Request::Status { dispatch_ids } => {
                    let key = net::secret().ok();
                    let mut copies = vec![];
                    for did in dispatch_ids.iter().take(200) {
                        for l in store.copies(did).unwrap_or_default() {
                            // only what concerns the asking machine; a copy held here for review
                            // has not left yet, so the other machine must not take it
                            if (l.from_host.as_deref() != Some(&peer.id) && l.to_host.as_deref() != Some(&peer.id)) || l.status == store::REVIEW {
                                continue;
                            }
                            let (kind, stage_key) = ops::stage_of(&store, &l);
                            // a machine on an older version knows no `finished`: on the wire it
                            // stays `replied`, and the stage key says which of the two it is
                            let kind = if kind == "finished" { "replied".to_string() } else { kind };
                            // a letter that started here (a reply) carries this machine's signature
                            let signature = if l.from_host.is_none() { key.as_ref().map(|k| sign::sign(k, &l)) } else { None };
                            let mut l = l;
                            match (&key, l.from_host.is_none()) {
                                (Some(k), true) => sign::seal_mark(k, &mut l),
                                // a mark another machine made is that machine's to pass on, not this one's
                                _ => l.review = None,
                            }
                            copies.push(RemoteCopy { letter: l, kind, stage_key, signature, zone: Some(store::local_zone()) });
                        }
                    }
                    Response::Status { copies }
                }
                Request::Cancel { letter_id } => {
                    let found = store.list(None, false).ok().and_then(|all| all.into_iter().find(|l| l.id == letter_id));
                    if let Some(mut l) = found {
                        if l.from_host.as_deref() == Some(&peer.id) && (store::pending(&l.status) || l.status == store::HELD) {
                            let _ = store.set_status(&mut l, store::CANCELLED);
                            let _ = store.append_run(&l.id, "cancel", "by", &format!("peer {}", peer.name));
                        }
                    }
                    Response::Ok
                }
                Request::Transcript { session_id, limit } => {
                    let turns = discover::lookup(&session_id).map(|s| crate::transcript::recent(&s, limit.min(100))).unwrap_or_default();
                    Response::Transcript { turns }
                }
                Request::Context { session_id, reader_id, reader_name, reader_harness, all } => {
                    let s = if peer.verified { discover::lookup(&session_id).filter(|s| s.host.is_none()) } else { None };
                    context_answer(&peer, s, reader_id, reader_name, reader_harness, all)
                }
                Request::Reads { session_id, limit } => {
                    if !peer.verified {
                        return Response::Error { message: "this pairing is not confirmed yet".into() };
                    }
                    let (read_it, it_read) = crate::reads::of(&session_id, None, limit.min(100));
                    Response::Reads { read_it, it_read }
                }
                // what waits for the user's review here is theirs to see and answer from a
                // machine they confirmed, no other
                Request::Held => {
                    if !peer.verified {
                        return Response::Error { message: "this pairing is not confirmed yet".into() };
                    }
                    let letters = crate::review::held_here(&store).into_iter().map(|(letter_id, state)| wire::HeldCopy { letter_id, state }).collect();
                    Response::Held { letters }
                }
                Request::Review { letter_id, action, seen } => {
                    if !peer.verified {
                        return Response::Error { message: "this pairing is not confirmed yet".into() };
                    }
                    match crate::review::answer_from(&store, &letter_id, &action, seen.as_ref(), &peer.name) {
                        Ok(result) => Response::Review { result },
                        Err(e) => Response::Error { message: format!("{e:#}") },
                    }
                }
                Request::Projects { book } => {
                    // how the user files sessions is theirs to change from a machine they confirmed, no other
                    if !peer.verified {
                        return Response::Error { message: "this pairing is not confirmed yet".into() };
                    }
                    match super::take_projects(book) {
                        Ok(book) => Response::Projects { book },
                        Err(e) => Response::Error { message: format!("{e:#}") },
                    }
                }
                Request::Teams { book } => {
                    // a team lets its members write without the user's look: the book is kept
                    // only with a machine the user confirmed and lets deliver everything
                    if !peer.verified || peer.rule != "all" {
                        return Response::Error { message: "teams are kept only with a confirmed machine that may deliver everything".into() };
                    }
                    match super::take_teams(&peer.id, book) {
                        Ok(book) => Response::Teams { book },
                        Err(e) => Response::Error { message: format!("{e:#}") },
                    }
                }
                Request::Hello | Request::Pair { .. } => Response::Error { message: "unexpected".into() },
            }
        }
    }
}

/// At most this many sessions answer a search from another machine.
const SEARCH_MAX: usize = 200;

/// Whether a machine that named `knows` can read this kind of session.
fn readable(harness: crate::model::Harness, knows: &[String]) -> bool {
    match harness {
        crate::model::Harness::Antigravity => knows.iter().any(|k| k == "antigravity"),
        _ => true,
    }
}

/// A session's repository is told for this long after it last did anything.
const REPO_FOR_MS: i64 = 30 * 24 * 3600 * 1000;

fn sessions_response(query: Option<&str>, knows: &[String], clients: &discover::ClientStates, peer: Option<&str>) -> Response {
    let hook_on = hook::installed();
    let query = query.map(str::trim).filter(|q| !q.is_empty());
    let limit = if query.is_some() { SEARCH_MAX } else { usize::MAX };
    let view = crate::about::View::load();
    let now = crate::model::now_ms();
    let sessions = discover::for_peer(query, clients).into_iter().filter(|(s, _)| readable(s.harness, knows)).take(limit)
        .map(|(s, why)| {
            // a session that shares only its name says nothing about itself to another machine either
            // (which of its sessions asks is not said: rules that name a harness wait for a read)
            let shares = crate::share::level_for(&s, &crate::rules::Party::on(peer, None)) != "none";
            let known = if shares { view.of(&s) } else { crate::about::Known::default() };
            // which repository it works in, for a session lately at work: how two machines
            // tell that folders with different names are the same work. Only what is already
            // known: this answer does not wait on the disk
            let lately = s.running || now - s.last_active <= REPO_FOR_MS;
            let repo = if shares && lately { s.cwd.as_deref().and_then(crate::repo::known) } else { None };
            RemoteSession { reach: reach::decide_with(&s, hook_on, Some(clients)), about: known.about, roles: known.roles, repo, session: s, reason: Some(why).filter(|w| *w == "asked").map(str::to_string) }
        }).collect();
    Response::Sessions { hook_installed: hook_on, sessions }
}

/// What a session here shares with a session on `peer`: this machine decides, by its own
/// settings and teams, and only for a machine the user confirmed. The read is noted here.
fn context_answer(peer: &PeerInfo, s: Option<crate::model::Session>, reader_id: Option<String>, reader_name: Option<String>, reader_harness: Option<String>, all: bool) -> Response {
    if !peer.verified {
        return Response::Error { message: "this pairing is not confirmed yet".into() };
    }
    let Some(s) = s else { return Response::Error { message: "no such session here".into() } };
    let key = reader_id.as_deref().map(|id| crate::teams::member_key(Some(&peer.id), id));
    let context = crate::share::context_by(&s, key.as_deref(), &crate::rules::Party::on(Some(&peer.id), reader_harness.as_deref()), all);
    let reader = crate::reads::Side {
        id: reader_id.unwrap_or_else(|| "cli".into()).to_lowercase(),
        host: Some(peer.id.clone()),
        host_name: Some(peer.name.clone()),
        name: reader_name.unwrap_or_default(),
    };
    crate::reads::context(&reader, &crate::reads::Side::of(&s), &context);
    Response::Context { context }
}

#[cfg(test)]
mod context_tests {
    use super::*;

    /// A teammate on another machine reads a session's latest rounds from the machine it is on,
    /// which notes who read it; a machine the user did not confirm gets nothing.
    #[test]
    fn a_teammate_elsewhere_reads_the_rounds_and_the_read_is_noted_here() {
        let root = std::env::temp_dir().join(format!("dispatch-peer-context-{}", uuid::Uuid::new_v4()));
        store::set_thread_root(Some(root.clone()));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("target.jsonl");
        std::fs::write(&file, concat!(
            r#"{"type":"user","timestamp":"2026-12-05T10:00:00Z","message":{"role":"user","content":"QUESTION_1"}}"#, "\n",
            r#"{"type":"assistant","timestamp":"2026-12-05T10:00:30Z","message":{"role":"assistant","content":[{"type":"text","text":"ANSWER_1"}]}}"#, "\n",
        )).unwrap();
        let target = "aaaaaaaa-0000-4000-8000-00000000000a";
        let reader = "bbbbbbbb-0000-4000-8000-00000000000b";
        let s = crate::model::Session { harness: crate::model::Harness::Claude, id: target.into(), short_id: "aaaaaaaa".into(), name: Some("Shop".into()),
            cwd: None, title: None, last_active: 0, running: false, desktop: false, host_session_id: None, status: None,
            transcript: Some(file.to_string_lossy().to_string()), host: None, project: None, app_name: None };
        crate::teams::change(|b| b.create("Shop team", vec![
            crate::teams::Member { key: format!("|{target}"), name: "Shop".into() },
            crate::teams::Member { key: format!("p1|{reader}"), name: "Web".into() },
        ])).unwrap();
        let peer: PeerInfo = serde_json::from_value(serde_json::json!({ "id": "p1", "name": "mini", "public_key": "00" })).unwrap();

        let Response::Context { context } = context_answer(&peer, Some(s.clone()), Some(reader.into()), Some("Web".into()), Some("codex".into()), false) else { panic!("expected context") };
        assert_eq!(context["share"], "rounds");
        assert!(context.to_string().contains("QUESTION_1"));
        let noted = crate::reads::list();
        assert_eq!(noted.len(), 1);
        assert_eq!((noted[0].reader.id.as_str(), noted[0].reader.host.as_deref(), noted[0].target.id.as_str(), noted[0].rounds), (reader, Some("p1"), target, 1));

        // someone else on that machine: the default, nothing read, nothing noted
        let Response::Context { context } = context_answer(&peer, Some(s.clone()), Some("cccccccc-0000-4000-8000-00000000000c".into()), None, None, false) else { panic!("expected context") };
        assert_eq!(context["share"], "basic");
        assert!(!context.to_string().contains("QUESTION_1"));
        assert_eq!(crate::reads::list().len(), 1);

        let unconfirmed: PeerInfo = serde_json::from_value(serde_json::json!({ "id": "p1", "name": "mini", "public_key": "00", "verified": false })).unwrap();
        assert!(matches!(context_answer(&unconfirmed, Some(s), Some(reader.into()), None, None, false), Response::Error { .. }));
        store::set_thread_root(None);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;

    #[test]
    fn a_machine_that_predates_a_kind_of_session_is_not_sent_it() {
        use crate::model::Harness as H;
        assert!(!readable(H::Antigravity, &[]), "it could not read the list at all");
        assert!(readable(H::Antigravity, &["antigravity".to_string()]));
        assert!(readable(H::Codex, &[]) && readable(H::Claude, &[]) && readable(H::Grok, &[]));
    }
    use crate::{contacts, discover::ClientStates, model::{Harness, Session}, snapshot::Snapshot};
    use std::sync::mpsc;
    use std::time::Instant;

    #[test]
    fn another_machine_is_told_what_a_session_is_for_unless_it_shares_only_its_name() {
        let root = std::env::temp_dir().join(format!("dispatch-peer-about-{}", uuid::Uuid::new_v4()));
        store::set_thread_root(Some(root.clone()));
        struct Reset(std::path::PathBuf);
        impl Drop for Reset {
            fn drop(&mut self) { store::set_thread_root(None); let _ = std::fs::remove_dir_all(&self.0); }
        }
        let _reset = Reset(root);
        let id = "about-fixture-session";
        let s = Session { harness: Harness::Codex, id: id.into(), short_id: id.into(), name: None,
            cwd: None, title: None, last_active: 0, running: false, desktop: false,
            host_session_id: None, status: None, transcript: None, host: None, project: None, app_name: None };
        // named so that it is listed whatever this machine has; it wrote its own line
        contacts::set("about-fixture", &s, "test", None, false).unwrap();
        crate::about::set_own(id, "负责夜间构建").unwrap();
        crate::about::set_role("夜间巡检fixture", &s, "self", Some("每晚跑一次的例行任务")).unwrap();
        let clients = ClientStates { codex: None, grok: None };
        let ask = |q: &str| {
            let Response::Sessions { sessions, .. } = crate::snapshot::without_blocking_probes(|| sessions_response(Some(q), &[], &clients, None)) else { panic!("expected sessions") };
            sessions.into_iter().find(|r| r.session.id == id)
        };
        // found by the role's name, and by its own line; both go along
        let found = ask("夜间巡检fixture").expect("found by the role it answers for");
        assert_eq!(found.about.as_deref(), Some("负责夜间构建"));
        assert_eq!(found.roles.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["夜间巡检fixture"]);
        assert!(ask("夜间构建").is_some());
        // older machines read the answer too: the fields are left out when empty, ignored when unknown
        let wire = serde_json::to_value(&found).unwrap();
        assert!(wire.get("about").is_some() && wire.get("roles").is_some());
        // it shares only its name: still found, nothing said about it
        crate::share::set_level(id, None, "none").unwrap();
        let found = ask("夜间巡检fixture").expect("still found");
        assert!(found.about.is_none() && found.roles.is_empty());
        assert!(serde_json::to_value(&found).unwrap().get("about").is_none());
    }

    #[test]
    fn peer_list_and_search_answer_while_client_probes_are_blocked() {
        let root = std::env::temp_dir().join(format!("dispatch-peer-snapshot-{}", uuid::Uuid::new_v4()));
        store::set_thread_root(Some(root.clone()));
        struct Reset(std::path::PathBuf);
        impl Drop for Reset {
            fn drop(&mut self) { store::set_thread_root(None); let _ = std::fs::remove_dir_all(&self.0); }
        }
        let _reset = Reset(root);
        // Named contacts missing from discovery must not fall through to a blocking lookup.
        let names = ["snapshot-codex-fixture", "snapshot-grok-fixture"];
        for (name, harness) in names.iter().zip([Harness::Codex, Harness::Grok]) {
            let s = Session { harness, id: name.to_string(), short_id: name.to_string(), name: None,
                cwd: None, title: None, last_active: 0, running: false, desktop: false,
                host_session_id: None, status: None, transcript: None, host: None, project: None, app_name: None };
            contacts::set(name, &s, "test", None, false).unwrap();
        }
        fn blocked<T: Clone + Send + 'static>(value: T) -> (Option<T>, mpsc::Sender<()>, mpsc::Receiver<()>) {
            let cache: &'static Snapshot<T> = Box::leak(Box::new(Snapshot::new()));
            let (release, wait) = mpsc::channel();
            let (entered_tx, entered) = mpsc::channel();
            let (done_tx, done) = mpsc::channel();
            let current = cache.read(Duration::from_secs(60), move |_| {
                entered_tx.send(()).unwrap();
                let _ = wait.recv_timeout(Duration::from_secs(30));
                let _ = done_tx.send(());
                value
            });
            entered.recv_timeout(Duration::from_secs(2)).unwrap();
            (current, release, done)
        }
        let (codex, release_codex, done_codex) = blocked(crate::codex::State { cli: true, daemon: true, loaded: Default::default(), at: 0 });
        let (grok, release_grok, done_grok) = blocked(crate::grok::State { app: true, signed_in: true, bots: vec![], error: None, changed: None, at: 0 });
        let clients = ClientStates { codex, grok };
        for query in [None, Some("snapshot")] {
            let start = Instant::now();
            let response = crate::snapshot::without_blocking_probes(|| sessions_response(query, &[], &clients, None));
            assert!(start.elapsed() < IO_TIMEOUT, "client probes blocked the peer response");
            let Response::Sessions { sessions, .. } = response else { panic!("expected sessions") };
            for name in names {
                let found = sessions.iter().find(|r| r.session.id == name).expect("named contact must remain listed");
                assert_eq!(found.reach.level, reach::Level::Later);
                assert!(found.reach.fix.is_none(), "a pending probe is not a missing installation");
                assert_eq!(found.reach.text, t("reach.checking"));
            }
        }
        let _ = release_codex.send(());
        let _ = release_grok.send(());
        done_codex.recv_timeout(Duration::from_secs(2)).unwrap();
        done_grok.recv_timeout(Duration::from_secs(2)).unwrap();
    }
}

fn ok_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// At most this many letters from one machine within `RATE_WINDOW`.
const RATE_MAX: usize = 30;
const RATE_WINDOW: Duration = Duration::from_secs(300);
static RATE: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, std::collections::VecDeque<std::time::Instant>>>> = std::sync::LazyLock::new(Default::default);

fn rate_ok(peer: &str) -> bool {
    let now = std::time::Instant::now();
    let mut all = RATE.lock().unwrap();
    let q = all.entry(peer.to_string()).or_default();
    while q.front().map(|t| now.duration_since(*t) > RATE_WINDOW).unwrap_or(false) {
        q.pop_front();
    }
    if q.len() >= RATE_MAX {
        return false;
    }
    q.push_back(now);
    true
}

fn refuse(peer: &PeerInfo, letter: &Letter, why: &str) -> Response {
    super::log_problem(&peer.name, &format!("refused letter {}: {why}", crate::model::short_id(&letter.id)));
    Response::Error { message: why.to_string() }
}

/// A letter from a peer for a session here: check its signature against the key pinned for
/// that machine, apply the machine's receiving rule, store it with the peer as its origin, and
/// run the ladder (or hold it for a person to approve). The same letter again (a retry) is
/// delivered again only while it is still waiting.
fn deliver_in(store: &Store, peer: &PeerInfo, mut letter: Letter, signature: Option<String>, zone: Option<String>) -> Response {
    if !ok_id(&letter.id) || !ok_id(&letter.dispatch_id) || letter.to.is_empty() || letter.to.len() > 128 {
        return Response::Error { message: "bad letter ids".into() };
    }
    if letter.body.len() > MAX_BODY {
        return Response::Error { message: "body too large".into() };
    }
    let Some(signer) = peer.iroh_id.as_deref() else { return refuse(peer, &letter, "no signing key is known for that machine yet; update Dispatch on both machines") };
    let Some(signature) = signature else { return refuse(peer, &letter, "the letter is not signed; refused") };
    if !sign::verify(signer, &letter, &signature) {
        return refuse(peer, &letter, "the letter's signature does not match the sending machine's key; refused");
    }
    // signed as sent; kept here as one line each, like every name
    letter.from_name = crate::model::one_line(&letter.from_name);
    letter.to_name = crate::model::one_line(&letter.to_name);
    if !rate_ok(&peer.id) {
        return refuse(peer, &letter, "too many messages from that machine in the last few minutes; refused");
    }
    if let Ok(all) = store.list(None, false) {
        if let Some(mut existing) = all.into_iter().find(|l| l.id == letter.id) {
            if existing.status == store::HELD {
                return Response::Delivered { status: existing.status.clone(), route: "stored".into(), detail: t("send.peer_held").into() };
            }
            if store::pending(&existing.status) {
                // this machine's own sweep may have just tried: no second attempt within five minutes
                let recent = store.runs(&existing.id).last().and_then(|r| chrono::DateTime::parse_from_rfc3339(&r.at).ok()).map(|at| (chrono::Local::now().fixed_offset() - at).num_seconds() < 300).unwrap_or(false);
                if recent {
                    return Response::Delivered { status: existing.status.clone(), route: "stored".into(), detail: t("send.peer_recent").into() };
                }
                return match send::redeliver(store, &mut existing) {
                    Ok(rep) => Response::Delivered { status: existing.status, route: rep.route, detail: rep.detail },
                    Err(e) => Response::Error { message: format!("{e:#}") },
                };
            }
            return Response::Delivered { status: existing.status.clone(), route: "inbox".into(), detail: t("send.peer_already").into() };
        }
    }
    if peer.rule == "contacts" && crate::contacts::for_session(&letter.to, None).is_none() {
        return refuse(peer, &letter, &t("send.peer_contacts_only").replace("{host}", &match me() { Ok(m) => m.name, Err(e) => return Response::Error { message: format!("{e:#}") } }));
    }
    let hold = !peer.verified || peer.rule == "ask";
    letter.from_host = Some(peer.id.clone());
    letter.from_host_name = Some(peer.name.clone());
    letter.to_host = None;
    letter.to_host_name = None;
    letter.signature = Some(signature);
    let unmarked = sign::keep_valid_mark(Some(signer), &mut letter);
    // checked: now its times go on this machine's clock
    if let Some(z) = zone.as_deref() {
        store::localize(&mut letter, z);
    }
    letter.status = if hold { store::HELD.into() } else { store::UNREAD.into() };
    letter.path = String::new();
    // a channel post that does not name its reader stays quiet here too, as it is on the
    // sending machine: it wakes nobody, and its team's rule says whether it is handed over.
    // Anything else wakes its session (a machine on an older version sent no quiet copies)
    letter.wake = letter.wake || letter.channel.is_none();
    // a new message from a session there (it carries a review mark; a reply and what the user
    // sent do not) waits for its session's next turn when the user's rules here say so
    let quieted = (letter.wake && letter.channel.is_none() && letter.review.is_some())
        .then(|| crate::rules::wake(&crate::rules::Party::on(Some(&peer.id), letter.from_harness.as_deref()), || crate::rules::Party::here(letter.to_harness.as_deref())))
        .flatten()
        .filter(|(wake, _)| !wake)
        .map(|(_, rule)| rule);
    if quieted.is_some() {
        letter.wake = false;
    }
    // agents that keep waking each other stop at this machine's limits, as they do here
    let capped = letter.wake.then(|| crate::limits::capped(store, &letter.from, &letter.to, letter.channel.is_none().then_some(letter.dispatch_id.as_str()))).flatten();
    if capped.is_some() {
        letter.wake = false;
    }
    letter.urgency = store::urgency_stored(&letter.urgency).into();
    if letter.created.is_empty() {
        letter.created = store::now_text();
    }
    if letter.deadline.is_none() {
        letter.deadline = Some(store::deadline_text(&letter.created, store::default_wait(&letter.urgency)));
    }
    if let Err(e) = store.write_letter(&mut letter) {
        return Response::Error { message: format!("{e:#}") };
    }
    let _ = store.append_run(&letter.id, "peer", "received", &format!("{}; signature verified", peer.name));
    if let Some(rule) = &quieted {
        let _ = store.append_run(&letter.id, "rule", "quiet", rule);
    }
    if let Some(c) = &capped {
        let _ = store.append_run(&letter.id, "wake", "capped", &c.log());
    }
    if unmarked {
        let _ = store.append_run(&letter.id, "mark", "dropped", "the review mark did not check out against that machine's key");
    }
    if hold {
        let why = if !peer.verified { "machine not confirmed yet" } else { "rule: ask first" };
        let _ = store.append_run(&letter.id, "peer", "held", why);
        return Response::Delivered { status: store::HELD.into(), route: "stored".into(), detail: t("send.peer_held").into() };
    }
    let to = send::target_of(&letter);
    match send::deliver(store, &to, &mut letter, true, false) {
        Ok(rep) => {
            let detail = match &capped {
                Some(c) => format!("{} {}", c.tell(&letter.to_name), rep.detail),
                None => rep.detail,
            };
            Response::Delivered { status: letter.status.clone(), route: rep.route, detail }
        }
        Err(e) => Response::Error { message: format!("{e:#}") },
    }
}
