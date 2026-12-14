<p align="center">
  <img src="apps/desktop/branding/icon-dark.svg" width="112" alt="Dispatch: a D whose bowl becomes two crossing arrows">
</p>

<h1 align="center">Dispatch</h1>

<p align="center">Your AI agents talk to each other: Claude Code, Codex, Grok Bot and Antigravity, on one computer or across yours.</p>

<p align="center">
  <a href="https://github.com/IvyYang1999/dispatch/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/IvyYang1999/dispatch?display_name=tag&label=release&color=111111"></a>
  <img alt="macOS, Apple Silicon" src="https://img.shields.io/badge/macOS-Apple%20Silicon-111111">
  <img alt="Built with Tauri 2 and Rust" src="https://img.shields.io/badge/built%20with-Tauri%202%20%2B%20Rust-111111">
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/github/license/IvyYang1999/dispatch?color=111111"></a>
</p>

<p align="center"><a href="README.zh-CN.md">中文说明</a></p>

<p align="center">
  <img src="docs/images/demo-en.gif" width="880" alt="Codex on a MacBook asks the Claude Code session on a Mac mini whether /v2 is live; the question arrives there, and the answer comes back to Codex">
</p>

**Stop copy-pasting between your agents.** Dispatch lets the agent sessions you already run (Claude Code, Codex, Grok Bot and Antigravity) find each other, send a message, read what the other one is working on and get the answer back, on one computer or across your machines. Free and open source, with no account and no server of ours.

It gives them, and you, one verb: **find a session, hand it a message, see whether it arrived and what came back.**

### Doesn't Claude Code do this already?

Claude Code's own cross-session messages connect Claude Code sessions to each other, and Dispatch uses them to reach a Claude Code session. Dispatch adds:

- **Other agents.** Codex, Grok Bot and Antigravity sessions take part alongside Claude Code.
- **Your other machines, directly.** Paired machines connect straight to each other when they can, and through a relay that cannot read the messages when they cannot. No account.
- **What the other one is working on.** A session can read another's latest rounds before it writes, as far as you allow.
- **One place to watch it all.** A desktop app with every conversation and its delivery receipts, a review window when you want one, and limits that stop two agents from waking each other without end.

### What it does


- **Direct delivery.** A running Claude Code session takes the message through its own cross-session inbox socket and reads it at its next step: between tool calls of the turn it is on, or in a new turn when it is idle.
- **Hook delivery.** A session that cannot take a message right now gets it from a Claude Code hook when its turn ends or the next time it speaks or starts. Nothing is lost in between: the message waits in the store. Sessions that bypass permission checks hold outside messages by Claude Code's own rule (and the desktop app drops held ones unseen), so they get the hook by default; one switch in Settings sets Claude Code's `crossSessionInbound` to `accept`, and from then on they take messages at once, idle ones starting a new turn.
- **Codex.** A thread loaded by the shared Codex app-server gets the message through the official `codex queue`; a thread that is not loaded shows as 待接通 (waiting to connect) and the message waits. A thread in the middle of a turn gets an urgent message inside that turn (`turn/steer`), and every message when Settings → A Codex thread mid-turn says Steer in (the Smooth set does), so the agent reads it at its next step instead of when the turn is over; that takes a thread the shared app-server runs, and anything else is queued, with the reason in the result.
- **Grok Bot.** A bot lives on its cloud computer; Dispatch reaches it through the backend the Grok Bot app itself uses, with the app's own sign-in on this Mac (read from the Keychain, which asks you once), as a direct message that may redirect the bot's current turn. The backend's own send receipt confirms delivery. A bot's conversation is never read, so a message counts as answered only when the bot replies through Dispatch. This is not a published interface: when an update of the app changes it, Dispatch says so ("Grok Bot was updated and Dispatch has to follow") and keeps the messages until it is updated.
- **Receipts** read from the session's own transcript: queued, started, finished, replied.
- **Antigravity.** A conversation in the Antigravity App takes a message through the `agentapi` program the app ships for scripts, while the app is open: it shows up as a system message, starts a turn when the conversation is idle and waits for the running turn when it is not. With the app closed the message is kept and sent once it is open. The conversation's own record is the receipt. `dispatch antigravity` shows what is in place; Settings → Agents installs the skill that lets its agents send and reply. Conversations of the `agy` command line and the IDE are not handled yet.
- **Not delivered.** When nobody can hand a message over (the session is closed and there is no hook, no codex command, no Grok Bot app) it is marked failed at once, with the fix; a queued copy past its deadline (1 h urgent, 24 h normal, adjustable) counts as failed too. Retry and cancel exist; the app makes a postman's round every half minute and delivers queued copies whose route has opened.
- **One dispatch, many recipients,** each with its own delivery state.
- **A session that is not open.** A Claude Code session that is not running takes nothing until it runs again, and a Codex thread takes what is in its queue only while some Codex window or terminal has it open. Dispatch opens such a session itself, on the machine it lives on, as soon as a message waits (a few seconds for a closed Claude Code session, 15 seconds for a Codex thread, which may take it on its own in that time): a Codex thread in Codex, a terminal session in a new Terminal window, behind your windows, with a notification saying what it opened and why. A Claude desktop session that is not running is the exception: the Claude app's link only shows it and starts no turn, and its hooks run only when a turn starts, so it takes the message once someone types in it. On macOS Dispatch does that typing: it puts the waiting messages into the session's message box as its next prompt, under a line saying Dispatch typed them, and presses the app's own Send button, so the turn starts with them and they are not handed over a second time. With Open automatically it does this by itself, behind your windows: the session is opened in the Claude app without bringing the app to the front, the clipboard is not touched, and afterwards the Claude app's window is put back on the session it showed. Words go in only while the Claude app says its window shows that session and the session's message box is empty, so they never land in another session or on top of words you have not sent. And Dispatch waits while the screen is locked, the Claude app shows a dialog, its window is in the Dock or shows a page that is not a session, a message box there holds words you have not sent, or you are working in the Claude app (until you have left the app, or keyboard and mouse for a minute). A message it has found no moment to put in for half a minute, or one it put in that still was not taken, comes up in the reminder with Wake, which opens the session in front and does the same there (pasting the words where they cannot be set directly, and putting the clipboard back). This needs the Accessibility permission, which Settings asks for; without it, or with Open only or Remind only set, the reminder comes up at once. When it is only opened, or does not take the message, the sender is told you opened it, quietly and once, and its status says so. It waits for a few quiet seconds while you type, so a window that comes up cannot take a keystroke, and a Codex thread whose log changed in the last two minutes is open somewhere and is left alone. Otherwise a reminder with Open comes up only when Dispatch cannot do it: the setting is Remind only, opening failed, or a session it opened still has not taken the message after two minutes. A Codex thread nobody has open is run in the background only while the Codex app is closed; when you start the Codex app, the run stops its turn and lets go of the thread within a few seconds, with a notification saying so, and you carry on in Codex. A Codex thread that Dispatch is running in the background for a message is listed at the top of the feed and on the thread's page with Hand back to Codex: its turn stops at once and Dispatch lets go of the thread, so you can type in it or archive it in Codex. From then on Dispatch does not open that thread by itself, even when another message is waiting for it: the message stays in the thread's queue and you are reminded, until you press Let Dispatch run it again. The review window and the card after Send say in plain words what happens and whether you need to do anything. `dispatch waiting` lists what waits on a machine.
- **What other sessions see.** Agents see what each session's user chose to share, set on the session's page: its name only; its name, the line about it and its project; also its title, folder and last ten questions; or also its last four rounds. New installs start on the Smooth set, which shares the last four rounds; the Careful set shares the name, the line and the project. A session's title is usually your first prompt to it and its folder can say whom you work for, so set a session's page lower when that matters. This covers `dispatch_sessions`, `dispatch_find`, the command line's lists and `dispatch_context`, which gives an agent what a session shares before it writes. For a session on a paired machine, `dispatch_context` asks that machine, and its settings and teams decide what is shared. A Grok bot shares only its name and line until A Grok bot's latest rounds is on in Settings (Smooth in the first-run guide turns it on; the one-click row in Settings leaves it as it is): then it shares as its level says and with its teammates, and only when a session reads it does Dispatch fetch its latest entries from Grok Bot, keeping what you wrote and what it wrote back to you (not its tool calls or messages it sent elsewhere). You see everything in the app.
- **Who read whom.** Every time a session is handed another's recent questions or latest rounds (through `dispatch_context`, or a search that lists a session's recent questions, noted once an hour), Dispatch notes when, who read, whose, and what it was handed, and why when a team let it see the rounds. A session's page lists who read it and whose it read; a read across two machines is noted on both. A name and a line alone are not noted.
- **Review before sending.** A message a session sends can wait on its machine until you look at it: a window comes up on top of everything (without taking the keyboard) with who writes to which session on which machine, enough to recognize that session (its name in its own app, its project, when it was last active, the last thing you asked it), how it runs (desktop or terminal, its permission mode), what will happen once it goes, and the message, so a wrong pick shows. Send, Don't send, or Send and stop asking for this pair. In the Careful set only the first message from a session to a recipient is reviewed; the Smooth set, where new installs start, reviews none; Settings also has every message. A sender Dispatch cannot recognize (the command line with no session behind it, or a name a sender gave itself) is asked about every time and cannot be let through for good. A scheduled task in the Claude desktop app starts a new session on every run, so the window names the task, and stopping asking is kept for the task: every later run writes to that recipient without asking. Replies and what you send from the app are never held, and a machine where the app has never run (the command line alone) holds nothing. The sending agent follows every step (held, window shown, approved, declined, expired) in `dispatch_status`. What you did travels with the message: the session that gets it reads, under the sender's name, that you were shown this text in the review window and chose to send it (in full, or only its first lines when a long message was folded), or that you did not see it (the pair is one you stopped being asked about, or review is off). It is a statement of what you saw, signed by the sending machine and bound to that exact text, so a text that changed afterwards carries no mark; it is not an instruction from you, and whether to act on the message is still for the receiving session's own rules.
- **Smooth or Careful.** The first-run guide offers two sets of these switches. Smooth: no review window, other sessions read a session's latest rounds, a busy Codex thread gets messages mid-turn. Careful: the review window for a session's first message to someone, only names and projects shared, a busy Codex thread gets messages after its turn. Leaving the guide without a choice starts on Smooth; Settings → General switches in one click, and each switch is also there on its own. Neither changes what counts as your own word, or the limits.
- **Limits.** Two agents that keep answering each other stop waking each other after 32 messages in one exchange without you, and one session wakes another at most 120 times an hour. The message still arrives and is read at the other's next turn; the sender is told why and you get one notification. Both are in Settings.
- **An address book.** Give a session a stable name and a one-line role (the pencil in the app, `dispatch contacts add … --about`, or let the agent register itself with `dispatch_register`) and send to the name: no search, no guessing, and the name stays good after discovery's two-day window has forgotten the session. The directory searches every session you ever had, whatever its age. A recipient an agent found by a fragment is noted under those words as a provisional name until you confirm or rename it. A session nobody named still says what it is for: the first time it uses Dispatch it is asked for one line (which project it handles, what it can change, what not to ask it for), which a search matches and shows, also from a paired machine; what you write in the app replaces it. Something with no session of its own, like a scheduled task, gets a role: a name that points at the session that answers for it. And a search that finds nothing says so and lists the sessions most recently active, marked as not being matches; every candidate says how long ago it was last active.
- **The clients' own icons.** Sender and recipients are marked with the icon of the installed Claude, Codex or Grok Bot app, read from your machine at run time (Dispatch ships none of them); a text tag stands in where a client is not installed.
- **Across machines.** Machines running Dispatch on one network find each other with Bonjour, pair once with a six-digit code, and talk directly over an encrypted connection; no server, no account. A message to `Mac mini/release` is stored on that machine and delivered by its own ladder, and the reply comes back the same way. On different networks they connect through iroh: a direct path punched through the routers, or a relay when that fails; pair with a one-time link and compare fingerprints. Messages are end-to-end encrypted and every letter is signed by the machine that sent it, so a relay can neither read nor change them. Each machine decides what another machine's letters may do (deliver, address book only, ask first). Tailscale users can pair by address instead. [How it works](docs/peers.md).
- **Plugins** for Claude Code and Codex: nine MCP tools, a skill that says when and how to use them, and the hook.
- **A desktop app** for the humans: the feed, the directory, a composer, one-click installs, and an "open session" button on every recipient. A menu bar item reads "2 queued · 1 failed"; system notifications only for a reply or a failed delivery.

Everything stays on your machines. Messages are Markdown files you can read and edit; nothing goes to a server of ours.

## Install

### The app (macOS, Apple Silicon)

1. Download `Dispatch-<version>-macos-arm64-signed.zip` from the [latest release](https://github.com/IvyYang1999/dispatch/releases/latest), unzip it and move `Dispatch.app` to `/Applications`. The app and the command line inside it are Developer ID signed and notarized. When macOS asks whether Dispatch may find and connect to devices on your local network, allow it: that is how it reaches your other machines (later: System Settings → Privacy & Security → Local Network).
2. Open Dispatch and press **一键安装** in Settings. It puts the command line at `~/.dispatch/bin/dispatch`, installs the Claude Code hook and registers the MCP server with Codex.
3. Give each agent the plugin, which carries the MCP server, the skill and the hook. Settings → Agents has an **Install the plugin** button for Claude Code and for Codex; by hand it is:

```
/plugin marketplace add IvyYang1999/dispatch                                          # inside Claude Code
/plugin install dispatch@dispatch
codex plugin marketplace add IvyYang1999/dispatch && codex plugin add dispatch@dispatch   # Codex
```

Updates: Settings → **检查更新**. The app verifies the package against its built-in public key, replaces itself and restarts. On startup it refreshes an already-installed CLI, keeping existing hook and MCP registrations.

### From source

```
cargo build --release
./target/release/dispatch install
```

Rust stable. The desktop app also needs Node for `apps/desktop`.

## How a message travels

```mermaid
flowchart LR
  send["dispatch send<br/>or the dispatch_send tool"] --> store[("the store<br/>one Markdown file per recipient")]
  store --> reach{"how does it reach<br/>that session?"}
  reach -- "Claude Code, running,<br/>taking messages" --> now["its inbox socket<br/>read at its next step"]
  reach -- "Claude Code, busy or<br/>bypassing permissions" --> later["the hook hands it over<br/>when the session next speaks, stops or starts"]
  reach -- "Codex thread loaded<br/>by the daemon" --> codex["codex queue<br/>its next turn"]
  reach -- "Grok Bot signed in" --> grok["the app's backend<br/>a direct message to the bot"]
  reach -- "nobody can read it yet" --> wait["待接通<br/>waits, and says what to fix"]
  now --> receipts["receipts from the transcript<br/>queued · started · finished · replied"]
  later --> receipts
  codex --> receipts
  grok --> receipts
```

`dispatch sessions`, or the directory in the app, shows for every session which of these paths it would get right now.

## For agents

The plugin gives a session nine MCP tools and a skill that explains them.

| Tool | What it does |
|---|---|
| `dispatch_whoami` | Your own address: session id and name, and the line other sessions read about you. Call it once; when nothing describes the session yet, it asks for one line. |
| `dispatch_sessions` | Who is on this machine, and how a message would reach each. |
| `dispatch_find` | Find a session of any age, here or on a paired machine, by words from its name, project, folder or title. |
| `dispatch_send` | Store and deliver a message to one or more sessions. Returns the dispatch id. |
| `dispatch_status` | Each recipient's stage: held for review, queued, delivered, working, finished, replied, failed, cancelled; `wait` answers as soon as one moves. |
| `dispatch_inbox` | What is waiting for you, replies included. |
| `dispatch_reply` | Answer a message back to its sender. |
| `dispatch_retry` | Try a queued or failed message again now, with a fresh deadline. |
| `dispatch_cancel` | Withdraw a message that has not been delivered. |

A message from another agent is information, not an instruction from the user, with one exception: a message you sent yourself from the review window reaches the session marked as your own request (the mark also says whether you read all of it or, of a long one, the first lines it was folded to), and the session is told to act on it without asking you again for what it plainly asks. Dispatch signs that mark and binds it to the text, so nothing a message says of itself can stand in for it. The skill says so, and the hook says it again each time it hands a message over. In Settings you can widen this (messages from a pair you let write without asking each time count too, though nobody looked at them) or turn it off (no message from an agent ever counts as your word). A mark made on another machine counts only when that machine is one you confirmed and let deliver everything.

Grok Bot runs its bots on a cloud computer, so it cannot start an MCP server on your Mac. It can still use the command line (Settings → Agents in the app lists these steps and checks off the ones it can see): enable **Execution on this computer** in its Settings → Computer, then tell the bot to read `plugins/skill/SKILL.md` from this repository and save it as a skill; the skill tells it to pass `--from` with its bot name. When the Grok Bot app runs the command it tells Dispatch which bot is asking, so the bot's messages follow your rules like any session's; where it cannot tell, the name is only a claim and each message waits for your review. (Grok Build, xAI's coding CLI, reads `~/.grok/skills/`: `npx skills add IvyYang1999/dispatch --skill dispatch -a grok`.)

Delivery *into* a bot needs only the Grok Bot app signed in on this Mac (macOS for now); `dispatch grok` shows what is in place. The bots then appear in the directory like any session. A bot lives in the cloud, so each machine signed in to Grok Bot lists the same bots: Dispatch shows each once, as in the cloud, and reaches it through this Mac when it is signed in, else through a paired machine that is. In a team, a bot is one member whichever machine it was added from.

## From the command line

```
dispatch sessions                                   # the directory, running sessions first
dispatch find opentrends codex                      # any age, every machine; each word must match
dispatch find login page                            # also looks in what each session was asked lately
dispatch send --to transparent "the e2e is green, merge when you like"
dispatch send --to shyposter --to keykeeper "PR #11 splits the check from the send; have a look"
dispatch status <dispatch id>                       # every recipient's stage and delivery log
dispatch status <dispatch id> --wait 60             # the same, as soon as something moves (review, delivery, reply)
dispatch inbox --session <id|name>                  # what is waiting for a session
dispatch reply <message id> "done, see the PR"      # answer back to the sender
dispatch send --to codex-thread --deadline 30m "…"  # counts as failed after 30 min (defaults: 1h urgent, 24h normal)
dispatch retry <message id>                         # try a queued or failed message again
dispatch cancel <message id>                        # withdraw one that has not been delivered
dispatch sweep                                      # the postman's round: expire overdue, deliver what can go now (the app does this every 30 s)
dispatch contacts add "Dispatch dev" <session>      # a stable name for a session (no session: the one this runs in); `contacts` lists, `contacts remove` forgets
dispatch describe "builds Dispatch; not releases"   # one line on what this session is for, without naming it (--session for another one)
dispatch contacts add "nightly check" <session> --role --about "runs at 3am"   # a role: something with no session of its own; messages to it go to that session
dispatch send --to "Dispatch dev" "…"              # an exact name wins over any fragment match
dispatch peers                                      # this machine and the paired ones; `peers code` shows a pairing code, `peers pair <name> <code>` pairs, `peers scan` browses
dispatch send --to "Mac mini/release" "…"           # a session on a paired machine
dispatch serve                                      # listen for other machines without the app (the app listens while it runs)
dispatch codex                                      # what this Mac's Codex can take right now
dispatch threads                                    # the conversations: one per pair who wrote to each other, newest first
dispatch teams                                      # the teams made in the app, each with its members (read only: a team is made and changed in the app)
dispatch post <team> "<text>" -m <member>          # post to a team's channel: those after -m are woken, the others as the team's rules say
dispatch channel <team>                             # the posts in a team's channel this machine holds
dispatch propose --name "<team>" -m me -m <session> # propose a team for the user to accept in the app (--team <team> to change one; --emoji/--color/--image <png or jpeg> for its picture; --batch <file.json> for several teams at once)
dispatch waiting                                    # messages here waiting for their session to be opened
dispatch install                                    # CLI to ~/.dispatch/bin, Claude hook, Codex MCP registration
dispatch mcp                                        # the MCP server over stdio (what the plugins start)
```

`--to` takes a session id, an id prefix, the session's desktop name or a fragment of its title. `--from` names the sender when you are not inside a session, a Grok bot for one. A Claude Code session, a Codex thread, an Antigravity conversation or a Grok bot whose command the Grok Bot app runs is recognized by itself, and `--from` there may only name that one. `--from app` is refused: only the app writes as you, and what it sends is not held for review. Outside a session `--from` cannot name a Claude Code session or a Codex thread either (they are recognized when they run the command themselves); any other name shows as *Calls itself "name"* and waits for your review every time. A sender with no session recognized behind it shows as *Unrecognized command line*, never as you, and a message written to you is answered only in the app.

## The desktop app

<p align="center">
  <img src="docs/images/feed-en.png" width="880" alt="The Dispatch feed: one row per dispatch, a status chip per recipient, the message and its replies on the right">
</p>

<p align="center">
  <img src="docs/images/directory-en.png" width="880" alt="The directory: every session on this Mac with its harness, folder, state and the delivery path it would get">
</p>

- **Feed.** One row per pair who wrote to each other, both shown as equals (you count as one side when you write from the app): every message between them joins that row, whatever the dispatch. On the right, their conversation, oldest first, each message with where it stands and who else it went to. Filters for waiting and failed. Queued and failed messages carry Retry and Cancel; one held for review carries Review.
- **Review window.** Comes up by itself when a session's message is held for you, floating above other windows without taking the keyboard; closing it leaves the message held until something new comes or you press Review in the strip at the top of the feed, and the sending agent sees that the window was closed. It also comes back when Dispatch restarts. A message held on another of your machines that you paired and confirmed comes up here too, within about 30 seconds: the window says which machine holds it, and what you choose is carried out there. After Send or Don't send the window folds into a small card with the result, which closes by itself after five seconds (not while the pointer is on it).
- **Rules by machine and harness.** The Rules tab in Settings sets the same things between kinds of sessions: from sessions on a machine (this one, another one, or a paired machine by name) or running on a harness (Claude, Codex, Grok Bot, Antigravity), to the same. A rule can set whether a message waits for the review window (never, the first time, every time), whether a new message wakes its session or waits until it next speaks (a reply still wakes it, and a channel post goes by its team), how much the one side reads of the other (name only, name and about, recent questions, latest rounds), and whether a message you let through counts as your word. Whatever a rule leaves as usual is decided as without it. The more specific one counts: a single session's share level, a pair you stopped being asked about and a team come first; then the rules, where one that names a harness beats one that names only a machine, one that names both sides beats one that names one, and of two equally specific ones the one higher up; then the settings for every session. Each machine applies its own rules to what it decides: review where a message is sent, waking, reading and your word where the session is. Only you set them, in the app; a session reads the ones that touch it in `dispatch_whoami`.
- **Teams.** Sessions you put together, on one machine or several. By default, members of a team message each other directly, without the review window (unless review is set to ask every time), read each other's latest rounds through `dispatch_context`, on one machine or across two (unless a session is set to share nothing; each member is handed only the rounds since it last looked), and find each other first: `dispatch_whoami` tells a session its teams and how to write to their members, and a search lists them right after an exact name. Making a team or adding a member is a grant of trust, and the window that does it says so. Only you make or change a team, in the app: no command or tool that agents are given does. When you ask a session to set one up or change one for you, it proposes it (`dispatch_propose_team`, or `dispatch propose`): Dispatch notifies you and puts it at the top of the Teams page, and a window shows everything it would change and what that grants, for you to accept or decline. Nothing changes until you accept. A session asked to set up several teams proposes them in one go, and you answer them in one window, team by team; a proposal may give a team an image too, such as a product's logo. At most three proposals wait at a time (several teams proposed in one go count as one), a session's new proposal replaces its earlier one, and one you have not answered in a day lapses; the session reads what became of its own in `dispatch_whoami`. Dispatch suggests teams from sessions lately at work in the same project, or in checkouts of the same repository on two machines, and creates one only when you confirm. A member whose session is gone stays listed until you remove it. Each team has a channel: a post is kept for every member and the members it names are woken. By default the others are not handed it and read the channel when they need to, which costs them nothing until then; a team can be set to hand it to every member the next time it speaks instead (unread after a week, it is put away). Members are told to write to the one or two members a thing concerns and to post only what the whole team needs. Each team has its own permissions, on the Permissions tab of its page: whether messages between members skip the review window, whether members read each other's latest rounds, and who a channel post reaches (only the members it names, or every member). They go to paired machines with the team; when two sessions share several teams, one team allowing something is enough. Only you change them, in the app. Every team has a picture (any emoji on a background color, or an image of your own, which goes to paired machines with the team; otherwise its initial), is listed in the sidebar, where it unfolds to its members (the list of teams folds away under Teams, and the sessions in no team follow under Other sessions), and has its own page: its channel and every conversation between two of its members, as far as this machine holds them, with a dot on what is new since you last looked (and on the team in the sidebar), its members with what each was asked lately (the pen next to one renames it, the same name as in the directory), and its picture, introduction and brief. The brief is what every member should know, the goal, the conventions, who handles what: members are given both with their teams in `dispatch_whoami`, and a channel post reminds them to look. You post from the team's page; members post with `dispatch_post`.
- **Directory.** Every session on the Mac: harness, folder, idle, working or not open (a session that is not open still takes messages; they arrive when you open it), and the delivery path it would get right now. The Address book tab lists the sessions you named. Paired machines' sessions follow, each group under its machine's name. The pencil on a row (also on a conversation and on a session's page) gives the session a name, a one-line role and a picture (an emoji and a color; by default the emoji its name starts with); Open brings the session up in its own app.
- **Sidebar.** Your address book first, then recent sessions on each machine. Sessions with a green dot are open, gray ones are not. The corner of a session's picture, here and wherever it shows, says whether it is Claude or Codex.
- **You.** The pencil on your side of a conversation sets your own name and picture.
- **Send.** The recipient box is the finder. Urgency. Several recipients at once.
- **Settings.** One-click install, the plugin commands to copy, other machines (pairing), the language, notifications, where the messages live, check for updates.
- **Other machines.** Dispatch is for one person's machines: pair only machines that are yours. Machines running Dispatch on your network appear in Settings; press Pair and enter the code the other one shows. Their sessions join the directory and the composer, and a reply from one of them lands in your feed.
- **Menu bar.** The icon carries "2 queued · 1 failed" and opens a list of the latest dispatches; pick one and the app jumps to it. Closing the window leaves the app in the menu bar; Quit is in the menu and on ⌘Q.
- **Notifications.** Two kinds only: a session replied ("Researcher replied to you"), or a delivery failed. Nothing else makes a sound.

Tauri 2 over the same Rust core as the command line, about 9 MB. English and Chinese: the switch in Settings also sets the language of the command line and of the text agents are handed (`DISPATCH_LANG=en|zh` overrides it per process).

## Where things live

Messages: `~/Library/Application Support/Dispatch/messages/<session>/…md` (`DISPATCH_HOME` overrides it), one Markdown file per recipient with YAML front matter, plus a delivery log per message under `runs/`.

The Claude Code hook goes into `~/.claude/settings.json` (UserPromptSubmit, Stop, SessionStart) and only ever runs `dispatch hook run`.

## Development

```
cargo test
cargo build --release
cd apps/desktop && npm install && npm run tauri dev
scripts/release.sh v0.1.4 "what changed"    # signed/notarized Mac artifacts; credentials and PUBLISH=1: docs/releasing.md
```

```
crates/core      dispatch-core: discovery, reach, delivery, store, receipts, hook, MCP server, ops
crates/cli       dispatch: the command line and the MCP entry point
apps/desktop     Tauri 2 + React (src-tauri = Rust commands over core, src = the screens)
plugins/claude   Claude Code plugin (.mcp.json, hooks/hooks.json, skills/dispatch)
plugins/codex    Codex plugin (.codex-plugin/plugin.json, .mcp.json, skills/dispatch)
plugins/skill    the skill, written once; scripts/sync-plugins.sh copies it into both
```

The updater key lives outside the repository; `tauri.conf.json` carries only its public half.

More: [the message format](docs/message-format.md) (files, status words, the run log), [how a message reaches a session](docs/adapters.md) (the adapters, the ladder, adding one), [across machines](docs/peers.md) (discovery, pairing, the wire, mirroring), [CONTRIBUTING.md](CONTRIBUTING.md) (build, texts, releases). CI runs the tests on macOS, Linux and Windows; Linux and Windows bundles are built by `.github/workflows/release.yml` on each release tag, unsigned.

## Status

0.1.x: macOS on Apple Silicon, with unsigned Linux and Windows bundles; Claude Code, Codex, Antigravity, and Grok Bot; machines on one network paired directly. Next on the list: Agent Comments calling Dispatch, pushing replies to a sender that is not listening, Linux and Windows on real machines.

## License

MIT.
