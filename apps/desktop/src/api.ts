import { invoke } from '@tauri-apps/api/core'

export type ReachLevel = 'now' | 'later' | 'none'
/** How the user wants a session pictured: an emoji and/or a `#rrggbb` color. */
export interface Look {
  emoji?: string | null
  color?: string | null
  /** A Grok bot's face as its own app draws it: a shape name and a colour name. */
  bot_shape?: string | null
  bot_color?: string | null
}
/** A team's picture: an emoji on a `#rrggbb` background, or a small image (a data URL), which
 *  wins when there is one. */
export interface TeamPicture {
  emoji?: string | null
  color?: string | null
  image?: string | null
}
export interface Reach {
  level: ReachLevel
  text: string
  fix: string | null
  /** Claude Code's permission mode or Codex's approval policy, for a running session. */
  mode?: string | null
  /** desktop, terminal, exec (Codex without a person), or what Codex calls its front end. */
  client?: string | null
  /** What sending does, in a person's words (see dispatch_core::reach::plain). */
  plain?: Plain
}
/** The Codex threads the app is running in the background now, and the sessions the user took
 *  back from it (it will not open those by itself). */
export type BackgroundList = {
  running: { id: string; name: string; since: string; stopping: boolean }[]
  handed: { id: string; name: string }[]
}

/** What a session lets other sessions see: its name only, name and about, plus recent questions, plus recent rounds. */
export type ShareLevel = 'none' | 'basic' | 'asks' | 'rounds'
export interface Plain {
  kind: 'now' | 'auto' | 'you' | 'turn' | 'speak' | 'machine' | 'off'
  title: string
  detail: string
  todo?: string | null
}
export interface Host {
  id: string
  name: string
}
/** Where a session is filed: a project the user made, or (auto) the folder it runs in. */
export interface Group {
  id: string
  name: string
  auto: boolean
}
/** Two groups that look like the same work filed apart; `places` are the machines they are on (null: this one). */
export interface MergeSuggestion {
  key: string
  name: string
  from: string
  into: string
  places: (string | null)[]
}
export interface Session {
  group?: Group
  /** What it shares with other sessions (on this machine's sessions). */
  share?: ShareLevel
  id: string
  short_id: string
  name: string
  /** The name its own app shows (the Claude app's session name, the Codex sidebar title). */
  app_name?: string | null
  harness: string
  title?: string | null
  project?: string | null
  cwd: string | null
  cwd_short: string | null
  running: boolean
  status: string | null
  desktop: boolean
  host_session_id: string | null
  last_active: number
  /** The machine it is on, when that is another one. */
  host: Host | null
  /** `machine/name` for a remote session, the name alone here. */
  address: string
  /** Its name in the address book, when it has one. */
  contact?: string | null
  /** One line on what it is for, from the address book. */
  about?: string | null
  /** The picture the user chose for it, from the address book. */
  avatar?: Look | null
  /** The name came from a search, not a person; shown apart until confirmed. */
  provisional?: boolean
  reach: Reach
  reason?: string
  /** The last things it was asked, newest last: a session on this machine with a recent record. */
  lately?: string[]
}
export type Kind = 'review' | 'queued' | 'delivered' | 'working' | 'replied' | 'finished' | 'failed' | 'cancelled' | 'held'
/** Where the user's review of a held copy stands, as the sender sees it too. */
export interface ReviewState {
  state: 'asked' | 'shown' | 'closed' | 'approved' | 'trusted' | 'declined' | 'withdrawn' | 'expired'
  at: string
  app_running?: boolean | null
  steps: { step: string; at: string }[]
}
export interface Run {
  at: string
  action: string
  result: string
  detail: string
}
export interface Copy {
  letter_id: string
  short_id: string
  from: string
  from_name: string
  from_harness?: string | null
  from_host_name?: string | null
  to: string
  to_name: string
  to_harness?: string | null
  to_host?: string | null
  to_host_name?: string | null
  status: string
  stage: string
  kind: Kind
  created: string
  deadline?: string
  path: string
  body: string
  runs?: Run[]
  review?: ReviewState
  reply?: { letter_id: string; body: string; created: string; status: string }
}
export interface Dispatch {
  dispatch_id: string
  from: string
  from_name: string
  from_harness?: string | null
  from_host_name?: string | null
  created: string
  urgency: string
  text: string
  recipients: Copy[]
}
export interface SetupStatus {
  hook_installed: boolean
  binary: string | null
  bundled_cli: string | null
  codex: string | null
  codex_daemon: boolean
  codex_loaded: number
  grok_app: boolean
  grok_signed_in: boolean
  /** The Grok Bot app version whose update changed the interface Dispatch uses, when that is why the bots cannot be reached. */
  grok_changed?: string | null
  grok_bots: number
  grok_error: string | null
  /** How Grok Bot's own sidebar sections file its bots here. */
  grok_sections?: 'start' | 'follow' | 'off'
  grok_section_count?: number
  antigravity_app?: boolean
  /** The Antigravity App is running: its conversations can take a message now. */
  antigravity_open?: boolean
  antigravity_conversations?: number
  /** The Dispatch skill in Antigravity's skills folder: ours and current, ours from an older version, someone else's file, or absent. */
  antigravity_skill?: 'current' | 'old' | 'other' | 'none'
  store_root: string
  claude_plugin: boolean
  /** Where the `claude` program is, when Dispatch can run it to install the plugin. */
  claude_cli?: string | null
  /** Setup steps the user ticked by hand: Dispatch cannot see them. */
  setup_done?: string[]
  /** The first-run guide was seen. */
  onboarded?: boolean
  notify: boolean
  theme: 'system' | 'light' | 'dark'
  /** Claude Code's crossSessionInbound in the user's settings: accept / hold / refuse, or null. */
  inbound: string | null
  /** When a session's message waits for the user's review: off, new (first time per pair), all. */
  review: 'off' | 'new' | 'all'
  review_trusted: number
  /** What a message the user let through is worth to the session that gets it here: one they
   *  read in full and sent (reviewed), also one from a pair they let write unasked (trusted),
   *  or nothing (never). */
  users_word?: 'reviewed' | 'trusted' | 'never'
  /** Messages between two sessions in one exchange, since the user last spoke in it, before a
   *  further one stops waking its session; 0: no limit. */
  reply_limit?: number
  /** Times one session wakes another in an hour; 0: no limit. */
  wake_limit?: number
  /** What a message does to a Codex thread in the middle of a turn: goes in, or waits for the turn to end. */
  busy?: 'queue' | 'steer'
  /** Which set of switches (review, sharing, busy Codex) this machine is on. */
  preset?: 'smooth' | 'careful' | 'custom'
  /** The Dispatch MCP server is registered in ~/.codex/config.toml. */
  codex_mcp?: boolean
  /** The Dispatch plugin is installed in Codex. */
  codex_plugin?: boolean
  /** A message waiting for its session to be opened: auto (remind, open it when nobody is here), ask, off. */
  wake: 'auto' | 'ask' | 'off'
  /** A Claude app session that is not running: Wake opens it and types a line in it (type, macOS), or only opens it (open). */
  wake_claude?: 'type' | 'open'
  /** This machine can wake one by typing (macOS). */
  wake_claude_here?: boolean
  /** macOS lets Dispatch type into the Claude app (Accessibility). */
  can_type?: boolean
  /** What a session here shares with other sessions when nothing was chosen for it. */
  share_default?: ShareLevel
  /** Grok bots here share their recent questions and latest rounds (off by default). */
  share_grok?: boolean
  version: string
  cli_sync_error: string | null
}
export type UpdateMode = 'manual' | 'notify' | 'download' | 'install'
/** Where updates stand: what the app found in the background, and what it did with it. */
export interface UpdateStatus {
  mode: UpdateMode
  current: string
  checked_at: number | null
  error: string | null
  available: { version: string; notes: string | null } | null
  /** Downloaded, waiting to be installed. */
  ready: string | null
  /** Installed; takes effect when Dispatch restarts. */
  installed: string | null
}
export interface UpdateCheck {
  available: boolean
  current: string
  version?: string
  notes?: string | null
  date?: string | null
}
/** One side of a conversation: a session here or elsewhere, or the person (`you`). */
export interface Party {
  key: string
  id: string
  name: string
  app_name: string | null
  harness: string | null
  host_id: string | null
  host_name: string | null
  person: boolean
  /** What to hand compose and open: `machine-id/session-id` elsewhere, the id here; null for the person. */
  address: string | null
  running: boolean
  status: string | null
  cwd_short: string | null
  avatar: Look | null
  /** Its name in the address book, when the user gave it one. */
  contact: string | null
  about: string | null
  /** The command line or an MCP caller with no recognized session behind it: not the person. */
  unknown?: boolean
}
/** One message in a conversation: a stored copy with the side that wrote it. */
export interface ThreadMessage extends Copy {
  dispatch_id: string
  /** Set on the message a dispatch began with: its subject. */
  title?: string
  side: 'a' | 'b'
  /** When it happened on this machine's clock, `YYYY-MM-DD HH:MM`. */
  at: string
  /** The same message went to these as well. */
  also_to?: string[]
}
/** Two parties and everything between them, oldest message first. */
export interface Thread {
  key: string
  /** What they are talking about now: the subject of the latest message that began a dispatch. */
  title?: string
  a: Party
  b: Party
  last_at: string
  count: number
  /** The most pressing state that needs the user: review, failed, held or queued. */
  attention: Kind | null
  last: { side: 'a' | 'b'; body: string; kind: Kind; stage: string }
  messages: ThreadMessage[]
}
export interface Turn {
  role: 'user' | 'assistant'
  text: string
  at: string | null
  via_dispatch: boolean
  from_agent: string | null
}
export interface Round {
  user: Turn | null
  replies: Turn[]
}
/** One side of a read: a session here (`host` none) or on a paired machine. */
export interface ReadSide {
  id: string
  host?: string | null
  host_name?: string | null
  name: string
}
/** A session was handed another's recent questions or latest rounds (`reads.rs`). */
export interface ReadEntry {
  at: string
  reader: ReadSide
  target: ReadSide
  via: 'context' | 'list'
  level: 'asks' | 'rounds'
  questions: number
  rounds: number
  team?: string[]
}
export interface SessionPageData {
  session: Session
  dispatches: (Dispatch & { direction: 'in' | 'out' })[]
  rounds: Round[]
  transcript_available: boolean
  /** Who read it and whom it read; `elsewhere` when its machine did not answer. */
  reads?: { read_it: ReadEntry[]; it_read: ReadEntry[]; elsewhere: boolean }
  /** Grok bots here share their recent questions and latest rounds. */
  share_grok?: boolean
}
/** One message held for review, as the review window shows it. */
export interface ReviewInfo {
  letter_id: string
  dispatch_id: string
  waiting: boolean
  from: string
  from_name: string
  from_harness: string | null
  from_avatar?: Look | null
  from_unknown?: boolean
  to: string
  to_name: string
  to_harness: string | null
  to_host: string | null
  to_host_name: string | null
  body: string
  /** The digest of `body`; handed back with the decision, so what is sent is what was shown. */
  digest: string
  urgency: string
  created: string
  deadline: string
  session: Session | null
  /** The last thing the person asked that session (else the last message it got). */
  last_query: Turn | null
  transcript_available: boolean
  review: ReviewState | null
  first_time: boolean
  /** The sender is a run of this scheduled task: "don't ask again" is kept for the task. */
  task?: { id: string; name: string } | null
  /** The machine it is held on, when that is another one: the answer is carried out there. */
  machine?: string | null
  mode: 'off' | 'new' | 'all'
  queued: number
}
export interface ReviewSettings {
  mode: 'off' | 'new' | 'all'
  trusted: number
}
export interface PeerRow {
  id: string
  name: string
  address: string | null
  paired_at: string
  online: boolean
  seen: { addrs: string[]; port: number } | null
  /** Why it is offline, when it is: the last failure in words. */
  problem?: string | null
  /** How it was last reached: lan, direct (over the internet) or relay. */
  link?: 'lan' | 'direct' | 'relay' | null
  /** What both machines show; a person compares them. */
  fingerprint: string
  verified: boolean
  rule: 'all' | 'contacts' | 'ask'
  /** Its internet key is known, so it can be reached off the local network. */
  internet: boolean
  /** A later pairing has the same name, so the name no longer reaches this record. */
  superseded?: boolean
  /** This system refused the connection (the Local Network permission, or a firewall). */
  blocked?: boolean
}
export interface SeenRow {
  id: string
  name: string
  addrs: string[]
  port: number
}
export interface PeerOverview {
  me: { id: string; name: string; public_key: string; listening: number | null; iroh_id: string | null; internet_listening: boolean }
  internet: boolean
  relay: string | null
  peers: PeerRow[]
  seen: SeenRow[]
  code: { code: string; seconds_left: number } | null
}
/** A message waiting for its session to be opened, on the machine where the session lives. */
export interface WaitItem {
  letter_id: string
  from_name: string
  from_host_name: string | null
  /** When it started waiting (RFC 3339). */
  since: string
  /** The session was already opened for it, by the user or by the app. */
  woken: boolean
  /** Opening it does not help: a Claude app session that is not running takes it once someone types in it. */
  needs_turn?: boolean
  /** Why it needs the user: taken back from the app (handed), someone has to type in it (type), remind only is set (ask), opening failed, opened and still waiting (stuck), no way to open it here (manual). */
  why?: 'handed' | 'type' | 'ask' | 'failed' | 'stuck' | 'manual'
  session: { id: string; name: string; app_name: string | null; harness: string; desktop: boolean; avatar: Look | null; url: string | null }
}

/** One session in a team. `key` is `<machine id>|<session id lowercase>`, the machine id empty here. */
export interface TeamMember {
  key: string
  /** What it is called now, or was when it was put in. */
  name: string
  /** here: `session` is set. gone: one of this machine's, no record left. away: a paired machine
   *  does not list it now. unpaired: on a machine not paired with this one. */
  state: 'here' | 'gone' | 'away' | 'unpaired'
  /** The paired machine's name; null for this machine. */
  machine: string | null
  session: Session | null
}
/** Sessions the user put together: they message each other without the review window. */
/** What a team lets its members do with each other (`teams::Rules`). Fields a newer version
 *  adds are kept as they are and sent back unchanged. */
/** One side of a rule: a machine (`here`, `elsewhere` or a paired machine's id) and what the
 *  sessions run on. Nothing set: any session. */
export interface RuleSide {
  machine?: string
  harness?: 'claude' | 'codex' | 'grok' | 'antigravity'
}
/** A rule between kinds of sessions: who writes or reads (`from`), who is written to or read
 *  (`to`), and what it decides. A field left out is decided as without the rule. */
export interface PermRule {
  id: string
  from: RuleSide
  to: RuleSide
  review?: 'off' | 'new' | 'all'
  wake?: boolean
  read?: 'none' | 'basic' | 'asks' | 'rounds'
  word?: 'reviewed' | 'trusted' | 'never'
}
export interface TeamRules {
  /** Messages between members go without the review window. */
  skip_review: boolean
  /** Members read each other's latest rounds. */
  rounds: boolean
  /** Who a channel post is pushed to: the members it names, or every member. */
  channel: 'named' | 'all'
  [more: string]: unknown
}
export const RULES_DEFAULT: TeamRules = { skip_review: true, rounds: true, channel: 'named' }
export interface Team {
  id: string
  name: string
  created: number
  /** None from an older core: the defaults. */
  rules?: TeamRules
  /** One line on what it is for; empty until the user writes one. */
  about?: string
  /** What every member should know; members are given it with their teams. */
  brief?: string
  /** The picture the user chose; none: its initial on a color of its own. */
  avatar?: TeamPicture | null
  members: TeamMember[]
}
/** A team as the sidebar lists it. */
export interface TeamItem {
  id: string
  name: string
  n: number
  avatar?: TeamPicture | null
  /** When something last went on in it (a post, or a message between two members), `YYYY-MM-DD HH:MM`. */
  last?: string | null
  /** Its members' keys, each session once. */
  members?: string[]
}
/** One message in a team's activity: a channel post, or one member writing another. */
export interface TeamEntry {
  dispatch_id: string
  kind: 'post' | 'message'
  /** It answers an earlier message in the same conversation. */
  reply: boolean
  from: string
  from_key: string | null
  by_user: boolean
  created: string
  body: string
  named: string[]
  to: { name: string; status: string; kind: string }[]
}
export interface TeamActivity {
  team: { id: string; name: string; about?: string; brief?: string }
  count: number
  entries: TeamEntry[]
}
/** A team Dispatch thinks fits; nothing is made until the user says so. */
export interface TeamSuggestion {
  key: string
  name: string
  why: 'machines' | 'project'
  members: TeamMember[]
}
/** Another machine's teams, changed while the two could not reach each other, apart from this
 *  machine's. Each goes on with its own until the user keeps one. */
export interface TeamConflict {
  peer: string
  machine: string
  at: number
  mine_updated: number
  theirs_updated: number
  theirs: Team[]
}
/** What a session asked the user about a team, when the user asked it to set one up: a new
 *  team (`team` null), or a change to `team`. Nothing changes until the user accepts it. */
export interface TeamProposal {
  id: string
  at: number
  /** The session that proposed it. */
  from: TeamMember
  /** In its own words: why. */
  why: string
  /** Proposed together with others, for several teams at once: the same on each. */
  batch?: string | null
  team: { id: string; name: string; about: string; brief: string; avatar?: TeamPicture | null; n: number } | null
  /** A new team's name, or a new name for `team` (empty: unchanged). */
  name: string
  /** Sessions to put in; for a new team, all its members. */
  add: TeamMember[]
  remove: TeamMember[]
  /** A new introduction or brief; null: unchanged. */
  about: string | null
  brief: string | null
  /** Whether it gives the team a new picture: `avatar` (null: the team's own initial again). */
  picture?: boolean
  avatar?: TeamPicture | null
}
export interface TeamsView {
  teams: Team[]
  suggestions: TeamSuggestion[]
  conflicts?: TeamConflict[]
  proposals?: TeamProposal[]
}
/** One post in a team's channel: one dispatch, a copy for each member. */
export interface ChannelPost {
  dispatch_id: string
  from: string
  from_id: string
  by_user: boolean
  created: string
  body: string
  named: string[]
  to: { name: string; status: string; named: boolean }[]
}
export interface ChannelView {
  team: { id: string; name: string }
  count: number
  posts: ChannelPost[]
}
export interface PostResult {
  dispatch_id: string
  team: { id: string; name: string }
  named: string[]
  sent: { name: string; address: string; named: boolean; route: string; detail: string }[]
  left_out: { name: string; why: string }[]
}
/** The key a session goes into a team under. */
export const memberKey = (s: Session) => `${s.host?.id ?? ''}|${s.id.toLowerCase()}`
/** The session a member key names, whichever machine it was put in from: a Grok bot is one
 *  bot in the cloud, though each machine signed in to Grok Bot lists it. */
export const memberId = (key: string) => key.slice(key.indexOf('|') + 1).toLowerCase()

export interface OpenResult {
  kind: 'url' | 'command' | 'app' | 'note'
  url?: string
  app?: string
  command?: string
  cwd?: string | null
  exact: boolean
  note?: string
}

export const api = {
  sessions: (runningOnly: boolean) => invoke<{ hook_installed: boolean; sessions: Session[]; suggestions?: MergeSuggestion[]; project_order?: string[]; team_conflicts?: number; team_proposals?: number; teams?: TeamItem[] }>('sessions', { runningOnly }),
  projectOrder: (ids: string[]) => invoke<void>('project_order', { ids }),
  projectMove: (host: string, id: string, target: string, name?: string) => invoke<{ group: string; folder: string | null; behind: number }>('project_move', { host, id, target, name: name ?? null }),
  projectFolder: (folder: string, target: string) => invoke<string>('project_folder', { folder, target }),
  projectRelease: (folder: string) => invoke<void>('project_release', { folder }),
  projectMerge: (from: string, into: string) => invoke<string>('project_merge', { from, into }),
  projectRename: (id: string, name: string) => invoke<string>('project_rename', { id, name }),
  projectDissolve: (id: string) => invoke<void>('project_dissolve', { id }),
  projectDismiss: (key: string) => invoke<void>('project_dismiss', { key }),
  find: (query: string) => invoke<{ candidates: Session[] }>('find', { query }),
  feed: (limit = 200) => invoke<{ dispatches: Dispatch[] }>('feed', { limit }),
  threads: (limit = 200) => invoke<{ count: number; threads: Thread[] }>('threads', { limit }),
  status: (id: string) => invoke<{ dispatch_id: string; copies: Copy[] }>('dispatch_status', { id }),
  send: (to: string[], text: string, urgency: string, deadline?: string) => invoke<{ dispatch_id: string; recipients: { to: { name: string; address?: string }; route: string; detail: string }[] }>('send', { to, text, urgency, deadline }),
  reply: (id: string, text: string) => invoke<{ route: string; detail: string }>('reply', { id, text }),
  retry: (id: string) => invoke<{ retried: number; copies: { to_name: string; detail: string }[]; text: string }>('retry', { id }),
  cancel: (id: string) => invoke<{ cancelled: number; text: string }>('cancel', { id }),
  openSession: (id: string) => invoke<OpenResult>('open_session', { id }),
  setupStatus: () => invoke<SetupStatus>('setup_status'),
  installHook: () => invoke<string>('install_hook'),
  installAntigravitySkill: () => invoke<string>('install_antigravity_skill'),
  installCli: () => invoke<string>('install_cli'),
  installPlugin: (harness: 'claude' | 'codex') => invoke<string>('install_plugin', { harness }),
  setGrokSections: (mode: 'start' | 'follow' | 'off') => invoke<string>('set_grok_sections', { mode }),
  setOnboarded: (done: boolean) => invoke<boolean>('set_onboarded', { done }),
  setupMark: (key: string, done: boolean) => invoke<string[]>('setup_mark', { key, done }),
  updateCheck: () => invoke<UpdateCheck>('update_check'),
  updateInstall: () => invoke<void>('update_install'),
  updateStatus: () => invoke<UpdateStatus>('update_status'),
  setUpdateMode: (mode: UpdateMode) => invoke<string>('set_update_mode', { mode }),
  getLang: () => invoke<string>('get_lang'),
  setLang: (lang: string) => invoke<string>('set_lang', { lang }),
  setNotify: (on: boolean) => invoke<boolean>('set_notify', { on }),
  setInbound: (on: boolean) => invoke<{ inbound: string | null }>('set_inbound', { on }),
  openLocalNetworkSettings: () => invoke<boolean>('open_local_network_settings'),
  setTheme: (theme: string) => invoke<string>('set_theme', { theme }),
  peersOverview: () => invoke<PeerOverview>('peers_overview'),
  rules: () => invoke<{ rules: PermRule[]; peers: { id: string; name: string }[] }>('rules_get'),
  setRules: (rules: PermRule[]) => invoke<PermRule[]>('rules_set', { rules }),
  peerScan: () => invoke<PeerOverview>('peer_scan'),
  peerSetName: (name: string) => invoke<{ id: string; name: string }>('peer_set_name', { name }),
  peerCode: () => invoke<{ code: string; seconds_left: number }>('peer_code'),
  peerPair: (target: string, code: string | null) => invoke<{ id: string; name: string; verified: boolean; fingerprint: string }>('peer_pair', { target, code }),
  peerLink: () => invoke<{ link: string; seconds_left: number }>('peer_link'),
  peerVerify: (name: string) => invoke<{ name: string; released: number }>('peer_verify', { name }),
  peerRule: (name: string, rule: string) => invoke<{ name: string; rule: string }>('peer_rule', { name, rule }),
  setPeerInternet: (on: boolean) => invoke<boolean>('set_peer_internet', { on }),
  setPeerRelay: (url: string | null) => invoke<{ relay: string | null }>('set_peer_relay', { url }),
  peerRemove: (name: string) => invoke<boolean>('peer_remove', { name }),
  contactSet: (name: string, session: string, about: string | null, avatar?: Look) => invoke<{ name: string; address: string; text: string }>('contact_set', { name, session, about, avatar: avatar ?? null }),
  searchSessions: (query: string) => invoke<{ sessions: Session[] }>('search_sessions', { query }),
  sessionPage: (id: string) => invoke<SessionPageData>('session_page', { id }),
  harnessIcons: () => invoke<Record<string, string>>('harness_icons'),
  meSet: (name: string | null, avatar: Look) => invoke<{ name?: string; avatar?: Look }>('me_set', { name, avatar }),
  contactRemove: (name: string) => invoke<{ removed: string }>('contact_remove', { name }),
  reviewList: () => invoke<string[]>('review_list'),
  reviewInfo: (id: string) => invoke<ReviewInfo>('review_info', { id }),
  /** `seen`: the digest of the text the window showed, and whether all of it was visible. */
  reviewDecide: (id: string, decision: 'send' | 'trust' | 'decline', seen: { digest: string; whole: boolean }) =>
    invoke<{ letter_id: string; decision: string; route?: string; detail?: string; text: string; plain?: string }>('review_decide', { id, decision, seen }),
  reviewClose: () => invoke<void>('review_close'),
  reviewOpen: () => invoke<void>('review_open'),
  reviewSettings: () => invoke<ReviewSettings>('review_settings'),
  setReview: (mode: 'off' | 'new' | 'all') => invoke<ReviewSettings>('set_review', { mode }),
  setUsersWord: (mode: 'reviewed' | 'trusted' | 'never') => invoke<{ mode: string }>('set_users_word', { mode }),
  setLimit: (key: 'reply_limit' | 'wake_limit', n: number) => invoke<{ key: string; n: number }>('set_limit', { key, n }),
  setPreset: (name: 'smooth' | 'careful', grok: boolean) => invoke<string>('set_preset', { name, grok }),
  setBusy: (mode: 'queue' | 'steer') => invoke<string>('set_busy', { mode }),
  reviewForget: () => invoke<ReviewSettings>('review_forget'),
  waitList: () => invoke<{ mode: string; claude_mode?: 'type' | 'open'; can_type?: boolean; waiting: WaitItem[] }>('wait_list'),
  waitOpen: (id: string) => invoke<OpenResult>('wait_open', { id }),
  waitDismiss: () => invoke<void>('wait_dismiss'),
  backgroundList: () => invoke<BackgroundList>('background_list'),
  handBack: (id: string) => invoke<{ id: string; was_running: boolean; released: boolean; text: string }>('hand_back', { id }),
  handBackUndo: (id: string) => invoke<void>('hand_back_undo', { id }),
  setWake: (mode: 'auto' | 'ask' | 'off') => invoke<string>('set_wake', { mode }),
  setWakeClaude: (mode: 'type' | 'open') => invoke<string>('set_wake_claude', { mode }),
  allowTyping: () => invoke<boolean>('allow_typing'),
  setShareDefault: (level: ShareLevel) => invoke<string>('set_share_default', { level }),
  setShareGrok: (on: boolean) => invoke<boolean>('set_share_grok', { on }),
  shareSet: (id: string, level: ShareLevel) => invoke<string>('share_set', { id, level }),
  peerSetAddress: (name: string, address: string | null) => invoke<{ id: string; name: string; address: string | null }>('peer_set_address', { name, address }),
  teamsView: () => invoke<TeamsView>('teams_view'),
  teamCreate: (name: string, members: { key: string; name: string }[]) => invoke<string>('team_create', { name, members }),
  teamRename: (id: string, name: string) => invoke<void>('team_rename', { id, name }),
  teamDescribe: (id: string, about: string, brief: string) => invoke<void>('team_describe', { id, about, brief }),
  teamRules: (id: string, rules: TeamRules) => invoke<void>('team_rules', { id, rules }),
  teamPicture: (id: string, picture: TeamPicture) => invoke<void>('team_picture', { id, picture }),
  /** The system's emoji panel: what is picked goes into the focused field. */
  emojiPalette: () => invoke<void>('emoji_palette'),
  teamActivity: (team: string, limit?: number) => invoke<TeamActivity>('team_activity', { team, limit: limit ?? null }),
  teamDelete: (id: string) => invoke<void>('team_delete', { id }),
  teamAdd: (id: string, member: { key: string; name: string }) => invoke<void>('team_add', { id, member }),
  teamRemove: (id: string, key: string) => invoke<void>('team_remove', { id, key }),
  teamDismiss: (key: string) => invoke<void>('team_dismiss', { key }),
  teamResolve: (peer: string, keep: 'here' | 'there') => invoke<void>('team_resolve', { peer, keep }),
  teamPost: (team: string, text: string, mentions: string[]) => invoke<PostResult>('team_post', { team, text, mentions }),
  teamChannel: (team: string, limit?: number) => invoke<ChannelView>('team_channel', { team, limit: limit ?? null }),
  proposalAccept: (id: string) => invoke<string>('proposal_accept', { id }),
  proposalDecline: (id: string) => invoke<void>('proposal_decline', { id }),
}
