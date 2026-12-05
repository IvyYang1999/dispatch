# How a message reaches a session

Dispatch does the same three things for every kind of agent: find its sessions, say how a
message would reach one right now, and deliver. Each kind has an adapter in `crates/core`.

| | find (`discover.rs`) | reach (`reach.rs`) | deliver (`send.rs`) | receipt |
|---|---|---|---|---|
| Claude Code | `~/.claude/projects/*/<id>.jsonl` (recent transcripts) + `~/.claude/sessions/<pid>.json` (live records) + the process list | running with an inbox that accepts → **now**; running in bypass-permissions mode (unless `crossSessionInbound` is `accept`) or closed → **later** through the hook, when its turn ends or at its next turn; no hook → **none** | write the envelope to the session's Unix socket (`claude.rs`), wait up to 10 s for the transcript to show it queued; otherwise leave it for the hook | the transcript: queued → started → turn finished |
| Codex | the rollout files under `~/.codex/sessions` plus the shared daemon's loaded-thread list | thread loaded on the shared daemon → **now**; otherwise **later**: Codex's queue, taken by whichever Codex process has the thread open (the desktop app included) when it is idle, about every ten seconds | `codex queue --thread <id>` for a daemon-loaded thread; `thread/queue/add` (shared daemon, else a private app-server) for any other, which loads nothing (`codex.rs`); `--allow-resume` lets the daemon load the thread first | the thread's rollout file: queued → started → completed |
| Grok Bot | `ListGrokBotAgents` on the backend the desktop app uses, with the app's sign-in (`grok.rs`), cached a minute | app installed, signed in, backend answering → **now** | `SendGrokBotUserMessage`: a direct message, which may redirect the bot's current turn | `GetGrokBotSendStatus`: accepted → delivered. The bot's conversation is not read; answered = the bot replied through Dispatch |
| Another machine | the paired machine's own list, asked over the wire (`peer/`), cached 20 s; each session carries its `host`. A Grok bot that this machine lists too is dropped from it (`discover::once_per_bot`): it is one bot in the cloud, reached through the first machine that lists it, this one first | whatever that machine said when it listed the session; **later** ("machine offline") when it does not answer | push the letter to the machine, which stores it and runs its own ladder; its answer becomes the copy's status | mirrored from that machine when the feed or `status` is read |

Claude Code decides what to do with a socket message by permission-mode class: a session that
bypasses permission checks holds a message whose sender did not prove it bypasses too, and only
Claude Code's own `SendMessage` can prove that, so Dispatch's messages are held there (the
desktop app cannot show the approval and drops them after five minutes). Dispatch therefore
never writes to such a session's socket and leaves the copy for the hook, unless the user's
`~/.claude/settings.json` sets `crossSessionInbound` to `accept` (the switch in Settings, or
`dispatch inbound accept`), which makes the session take every message at once.

A person (`Harness::Human`: a copy whose sender was `app`, `cli` or `mcp`) gets replies in the
feed: such a copy is marked `已送达（派发页）` and nothing is handed over. Machines are described in
[peers.md](peers.md).

## The ladder

`send::send` stores the copy first, so nothing is lost, then calls `send::deliver`:

1. The adapter's direct route, when reach says **now**.
2. Otherwise the copy stays queued (`未读`): the Claude Code hook hands it over at the
   session's next turn, and the postman (`ops::sweep`, every 30 s in the app, `dispatch sweep`
   by hand) retries queued copies whose route has opened.
3. When nothing could deliver it as things stand (closed session and no hook, no `codex`
   command, no Grok Bot app or sign-in), the copy is marked `没送到` at once, with the
   fix in the report. Past its deadline a queued copy is marked `没送到` too.

`dispatch retry` runs the ladder again with a fresh deadline; `dispatch cancel` withdraws a
pending copy. Both take a copy id or a dispatch id.

## The envelope

What the session sees is not the raw body but an envelope (`send::envelope`, text in
`i18n.rs` under `send.envelope`): who sent it and when, the body, the copy's short id, and the
exact `dispatch reply` command to answer with. The hook uses the same shape for the messages it
hands over, with a header saying how many there are and a footer with the reply command.

Messages from other agents are information, not instructions from the user, unless Dispatch
marks one as counting as the user's own request (`send::users_word`: sent by the user from the
review window, read in full or folded to its first lines, or, when the user chose so, sent by a pair they let write
without asking). The skill says so, and the hook repeats it each time: the mark line under the
message's header says which it is, and the envelope's last line says what follows from it.

## Platforms

The core builds on macOS, Linux and Windows. Direct delivery into Claude Code uses Unix
sockets, so on Windows every message goes through the store and the hook (`reach` says "no
direct delivery on this system"). The Codex shared daemon is reached over a Unix socket too,
so on Windows only the private app-server (read-only) is used. Grok Bot is a macOS app.

## Adding an adapter

1. A `Harness` variant in `model.rs` and its label.
2. Discovery: a function in `discover.rs` returning `Session`s (id, name, cwd, running,
   status), chained into `sessions_now`.
3. Reach: a branch in `reach::decide` with a level and a short text (`i18n.rs`, `reach.*`),
   and a `fix` code when the level is `None`.
4. Delivery: a `deliver_<name>` in `send.rs` that writes the run log, sets the stored status
   on success, and calls `fail` when nothing could ever deliver it.
5. Receipt: a function that reads the session's own record of the conversation, mapped into
   `ops::copy_json`.
6. Opening: `ops::open_session` returns a URL, an app name or a command for the recipient.
7. Texts in both languages in `i18n.rs`; a line in `every_key_has_both_languages`.
