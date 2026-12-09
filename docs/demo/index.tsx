import type { ReactNode } from 'react'
import { ArrowDownLeft, ArrowUp, ArrowUpRight, Laptop, Monitor } from 'lucide-react'
import { Badge, Bar, Check, Collapse, Field, Fly, Roll, Spinner, Stage, Window, type Act, type Rect } from '../../kit'
import './demo.css'

// Dispatch: two agent sessions on two computers ask and answer each other.
// Copied from examples/window-row (sessions side by side at one height, focus
// by depth, filler only where the stage cuts), then rebuilt as two sessions:
// the Codex session on the MacBook is the hero, the Claude Code session on
// the Mac mini stands in front of its right edge at the same height and runs
// off the stage's right, as the second computer. On a phone-width stage the two stack at one width (as
// examples/stacked-cards). Motion borrowed from examples/ai-chat (a question
// typed and sent) and examples/subscriptions (one object carried from one
// surface into a row opening for it in the other).
//
// Beats: the question is typed in Codex and sent; Codex sends a message
// through Dispatch and a copy flies to the Mac mini, landing in Claude Code's
// transcript while Claude Code keeps working; Claude Code's reply drops in
// and a copy flies back; it lands in Codex, the status rolls from Delivered
// to Replied, Codex carries on. The rows this loop added fade where they are,
// then fold away in one reverse stagger: the seam. As in the app, a message a
// session sent sits on the right in the accent tint and one it got sits on
// the left, white with a hairline; the copy in the air turns from one into
// the other on the way.
//
// Real strings: the question (as typed, and as the message Codex sends), the
// answer, the two session names, the two machine names, the two harness
// tags, and the message status. Everything else is filler.

export type Lang = 'en' | 'zh'

const COPY = {
  en: {
    ask: "Ask the Mac mini's API session if /v2 is live.",
    message: 'Is the /v2 endpoint live?',
    answer: 'Yes, deployed at 14:02; tests pass.',
    delivered: 'Delivered',
    replied: 'Replied',
  },
  zh: {
    ask: '问问 Mac mini 上的 API 会话，/v2 上线了没？',
    message: '/v2 接口上线了吗？',
    answer: '上线了，14:02 部署，测试都过了。',
    delivered: '已送达',
    replied: '已回复',
  },
} as const

const WEB = { name: 'web', harness: 'Codex', machine: 'MacBook' }
const API = { name: 'api', harness: 'Claude Code', machine: 'Mac mini' }

type Flight = { from: Rect; to: Rect; go: boolean; done?: boolean } | null

type S = {
  draft: string
  focus: boolean
  asked: boolean
  out: boolean
  status: 'none' | 'delivered' | 'replied'
  inbox: boolean
  inLanded: boolean
  reply: boolean
  back: boolean
  backLanded: boolean
  carryOn: boolean
  clearing: boolean
  fly: Flight
  flyBack: Flight
}

const initial: S = {
  draft: '',
  focus: false,
  asked: false,
  out: false,
  status: 'none',
  inbox: false,
  inLanded: false,
  reply: false,
  back: false,
  backLanded: false,
  carryOn: false,
  clearing: false,
  fly: null,
  flyBack: null,
}


// The payoff: the answer in Codex, the message Replied, Codex carrying on
const POSTER: S = {
  ...initial,
  asked: true,
  out: true,
  status: 'replied',
  inbox: true,
  inLanded: true,
  reply: true,
  back: true,
  backLanded: true,
  carryOn: true,
}

// Where a bubble will sit once the row it is in has opened. The thread is
// pinned to its foot, so a row opening there pushes everything above it up
// and the bubble ends its own height plus the row's above where it is now.
function landing(a: Act<S>, bubble: string, row: string): Rect {
  const b = a.rect(bubble, { layout: true })
  const r = a.rect(row, { layout: true })
  return { ...b, y: b.y - r.height }
}

// One turn of the kit's Spinner
const SPIN = 800

function scriptFor(lang: Lang) {
  const t = COPY[lang]
  return async function script(a: Act<S>) {
    a.mark('loop')
    await a.wait(700)

    // 1. The question, typed into Codex and sent
    a.mark('type')
    await a.set({ focus: true })
    await a.wait(250)
    await a.type('draft', t.ask, { interval: lang === 'zh' ? 70 : 30 })
    await a.wait(350)
    a.mark('send')
    await a.set({ asked: true, draft: '', focus: false })
    await a.wait(650)

    // 2. Codex sends it through Dispatch: the message, then its copy flies to
    // the Mac mini, where a row opens in Claude Code's transcript for it
    await a.set({ out: true })
    // The row's glide settles at 800ms: measure the bubble once it rests
    await a.wait(900)
    a.mark('fly')
    const to = landing(a, 'in-bubble', 'in-row')
    // The row it lands in opens as the copy buds off, so its header is in
    // place before the copy arrives under it
    await a.set({ inbox: true, fly: { from: a.rect('out-bubble', { layout: true }), to, go: false } })
    await a.wait(220)
    await a.set((s) => ({ fly: { ...s.fly!, go: true } }))
    await a.wait(950)
    a.mark('delivered')
    // Landed: the bubble fades in under the flyer, then the flyer (and its
    // lift shadow) fades off it, so the handover is one object settling
    await a.set((s) => ({ fly: { ...s.fly!, done: true }, inLanded: true, status: 'delivered' }))
    await a.wait(340)
    await a.set({ fly: null })
    await a.wait(360)

    // 3. Claude Code reads it at its next step and replies. A Dispatch
    // message arrives whole, so the reply drops in whole, and holds long
    // enough to be read before it flies
    a.mark('reply')
    await a.set({ reply: true })
    await a.wait(1100)

    // 4. The answer flies back and lands in Codex
    a.mark('back')
    const home = landing(a, 'back-bubble', 'back-row')
    await a.set({ back: true, flyBack: { from: a.rect('reply-bubble', { layout: true }), to: home, go: false } })
    await a.wait(220)
    await a.set((s) => ({ flyBack: { ...s.flyBack!, go: true } }))
    await a.wait(950)
    a.mark('replied')
    await a.set((s) => ({ flyBack: { ...s.flyBack!, done: true }, backLanded: true, status: 'replied' }))
    await a.wait(340)
    await a.set({ flyBack: null })
    await a.wait(260)
    await a.set({ carryOn: true })
    a.mark('payoff')
    await a.wait(700)
    // Settled: the GIF starts here, so its first frame is the payoff
    a.mark('hold')
    await a.wait(1600)

    // 5. The rows this loop added fade where they are, then fold away, newest
    // first, and the earlier work slides back down in both sessions
    a.mark('reset')
    // The fold starts halfway through the fade: what is leaving is too faint
    // to read as it moves, and no empty band waits for the rows to fold
    await a.set({ clearing: true })
    await a.wait(140)
    await a.stagger(
      [{ carryOn: false }, { reply: false }, { back: false }, { inbox: false }, { out: false }, { asked: false }],
      (patch) => a.set(patch),
      50,
    )
    // At least 900ms for the rows to fold, then on to the next whole turn of
    // the spinners that never stop (0.8s each, counted from the page's time
    // origin). Every loop then lasts a whole number of turns, so a recording
    // of one loop joins without a jump: 13.6s in English, 14.4s in Chinese,
    // which types and streams more slowly
    const now = performance.now()
    await a.wait(Math.ceil((now + 900) / SPIN) * SPIN - now)
    await a.snap({ ...initial })
  }
}

// ---- Parts -------------------------------------------------------------

function Tag({ children }: { children: string }) {
  return <span className="dd-tag">{children}</span>
}

function Machine({ icon, name }: { icon: ReactNode; name: string }) {
  return (
    <span className="dd-machine">
      {icon}
      <span>{name}</span>
    </span>
  )
}

// Who a Dispatch message is to or from: the session and its machine
function Party({ dir, who, machine, children }: { dir: 'out' | 'in'; who: string; machine: string; children?: ReactNode }) {
  const Arrow = dir === 'out' ? ArrowUpRight : ArrowDownLeft
  return (
    <div className="dd-party">
      <span className="dd-party__mark">
        <Arrow size={14} strokeWidth={1.5} absoluteStrokeWidth className="dd-party__icon" aria-hidden />
      </span>
      <span className="dd-party__who">{who}</span>
      <span className="dd-party__machine">{machine}</span>
      {children}
    </div>
  )
}

// A finished step of the session's earlier work: a tick and a line
function Step({ w }: { w: number }) {
  return (
    <div className="dd-step">
      <Check on size={14} />
      <Bar w={w} h={6} r={3} tone={3} />
    </div>
  )
}

// An edit the session made: a few changed lines, as agents show a diff
function Diff({ lines }: { lines: [kind: 'ctx' | 'add' | 'del', w: number][] }) {
  return (
    <div className="dd-diff">
      {lines.map(([kind, w], i) => (
        <div key={i} className="dd-diff__line" data-kind={kind}>
          <Bar w={`${w}%`} h={6} r={3} tone={2} className="dd-diff__bar" />
        </div>
      ))}
    </div>
  )
}

function Lines({ ws }: { ws: number[] }) {
  return (
    <div className="dd-lines">
      {ws.map((w, i) => (
        <Bar key={i} w={`${w}%`} h={6} r={3} tone={2} />
      ))}
    </div>
  )
}

// The composer's send button: quiet until there is something to send
function Send({ on = false }: { on?: boolean }) {
  return (
    <span className="dd-send" data-on={on || undefined} aria-hidden>
      <ArrowUp size={14} strokeWidth={2} absoluteStrokeWidth />
    </span>
  )
}

// ---- The scene -----------------------------------------------------------

export function DispatchDemo({ lang = 'en' }: { lang?: Lang }) {
  const t = COPY[lang]
  return (
    <Stage
      width={880}
      height={500}
      compact={{ below: 600, width: 358, height: 640 }}
      initial={initial}
      poster={POSTER}
      script={scriptFor(lang)}
      className={`dd dd--${lang}`}
    >
      {(s, _rect, layout) => (
        <>
          <Window
            title={WEB.name}
            lead={<Tag>{WEB.harness}</Tag>}
            toolbar={<Machine icon={<Laptop size={14} strokeWidth={1.5} absoluteStrokeWidth aria-hidden />} name={WEB.machine} />}
            className="dd-win dd-win--web"
          >
            <div className="dd-body">
              <div className="dd-thread" data-crop data-clearing={s.clearing || undefined}>
                {/* Earlier work in this session: filler, scrolled up under the bar */}
                <Step w={124} />
                <Lines ws={[80, 66]} />
                <Step w={96} />
                <Lines ws={[88, 72, 46]} />
                <Diff lines={[['ctx', 54], ['del', 62], ['add', 70], ['add', 44], ['ctx', 36]]} />
                <Step w={150} />
                <Step w={118} />
                <div className="dd-me">
                  <div className="dd-past">
                    <Bar w={132} h={6} r={3} tone={3} />
                  </div>
                </div>
                <Lines ws={[84, 90, 58]} />
                <Step w={132} />

                <Collapse open={s.asked} reveal="drop" from="below">
                  <div className="dd-item dd-me dd-new">
                    <div className="dd-ask">{t.ask}</div>
                  </div>
                </Collapse>
                <Collapse open={s.out} reveal="drop" from="below">
                  <div className="dd-item dd-item--sent dd-new">
                    <Party dir="out" who={API.name} machine={API.machine}>
                      <span className="dd-status" data-on={s.status !== 'none' || undefined}>
                        <Badge tone={s.status === 'replied' ? 'success' : 'accent'} dot>
                          <Roll variant="fade">{s.status === 'replied' ? t.replied : t.delivered}</Roll>
                        </Badge>
                      </span>
                    </Party>
                    <div className="dd-msg dd-msg--sent" data-target="out-bubble">
                      {t.message}
                    </div>
                  </div>
                </Collapse>
                <Collapse open={s.back} reveal="drop" from="below">
                  <div className="dd-item dd-new" data-target="back-row">
                    <Party dir="in" who={API.name} machine={API.machine} />
                    <div className="dd-msg dd-msg--got" data-slot data-target="back-bubble" data-landed={s.backLanded || undefined}>
                      {t.answer}
                    </div>
                  </div>
                </Collapse>
                <Collapse open={s.carryOn && layout !== 'compact'} reveal="drop" from="below">
                  <div className="dd-item dd-working dd-new">
                    <Spinner size={14} />
                    <Bar w={190} h={6} r={3} tone={3} />
                  </div>
                </Collapse>
              </div>
              <Field className="dd-composer" value={s.draft} focused={s.focus} trailing={<Send on={!!s.draft} />} data-typing={s.draft ? true : undefined} />
            </div>
          </Window>

          <Window
            title={API.name}
            lead={<Tag>{API.harness}</Tag>}
            toolbar={<Machine icon={<Monitor size={14} strokeWidth={1.5} absoluteStrokeWidth aria-hidden />} name={API.machine} />}
            className="dd-win dd-win--api"
          >
            <div className="dd-body">
              <div className="dd-thread" data-crop data-clearing={s.clearing || undefined}>
                {/* Narrow, the window is short: less history scrolled away */}
                {layout !== 'compact' && (
                  <>
                    <Lines ws={[70, 86, 52]} />
                    <Step w={136} />
                    <Step w={128} />
                    <Lines ws={[82, 64]} />
                  </>
                )}
                <Step w={160} />
                <Step w={104} />
                <Step w={142} />
                <Lines ws={[90, 40]} />
                <Diff lines={[['ctx', 48], ['del', 58], ['add', 66], ['add', 38]]} />
                <Step w={116} />

                <Collapse open={s.inbox} reveal="drop" from="below">
                  <div className="dd-item dd-new" data-target="in-row">
                    <Party dir="in" who={WEB.name} machine={WEB.machine} />
                    <div className="dd-msg dd-msg--got" data-slot data-target="in-bubble" data-landed={s.inLanded || undefined}>
                      {t.message}
                    </div>
                  </div>
                </Collapse>
                <Collapse open={s.reply} reveal="drop" from="below">
                  <div className="dd-item dd-item--sent dd-new">
                    <Party dir="out" who={WEB.name} machine={WEB.machine} />
                    <div className="dd-msg dd-msg--sent" data-target="reply-bubble">
                      {t.answer}
                    </div>
                  </div>
                </Collapse>
                {/* Claude Code's own work goes on through all of it */}
                <div className="dd-working">
                  <Spinner size={14} />
                  <Bar w={150} h={6} r={3} tone={3} />
                </div>
              </div>
              <Field className="dd-composer" value="" trailing={<Send />} />
            </div>
          </Window>

          {s.fly && (
            <Fly from={s.fly.from} to={s.fly.to} go={s.fly.go} held duration={900} className={s.fly.done ? 'dd-fly dd-fly--done' : 'dd-fly'}>
              <div className="dd-msg dd-msg--got">{t.message}</div>
            </Fly>
          )}
          {s.flyBack && (
            <Fly from={s.flyBack.from} to={s.flyBack.to} go={s.flyBack.go} held duration={900} className={s.flyBack.done ? 'dd-fly dd-fly--done' : 'dd-fly'}>
              <div className="dd-msg dd-msg--got">{t.answer}</div>
            </Fly>
          )}
        </>
      )}
    </Stage>
  )
}

// The playground route: ?capture=dispatch-demo&lang=zh films the Chinese copy
export default function DispatchDemoRoute() {
  const lang = typeof location !== 'undefined' && new URLSearchParams(location.search).get('lang') === 'zh' ? 'zh' : 'en'
  return <DispatchDemo lang={lang} />
}
