import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore, type KeyboardEvent, type ReactNode } from 'react'
import { listen } from '@tauri-apps/api/event'
import { api, memberId, memberKey, type BackgroundList, type Kind, type Look, type UpdateStatus, type WaitItem, type OpenResult, type Party, type PeerOverview, type PermRule, type RuleSide, type ReadEntry, type ReadSide, RULES_DEFAULT, type Session, type SessionPageData, type TeamRules, type SetupStatus, type Team, type TeamActivity, type TeamConflict, type TeamEntry, type TeamItem, type TeamMember, type TeamPicture, type TeamProposal, type TeamsView, type Thread, type UpdateCheck } from './api'
import { loadLang, setLang, t, useLang, type Lang } from './i18n'

type Screen = 'feed' | 'agents' | 'teams' | 'team' | 'compose' | 'settings' | 'session'

const kindText = (k: Kind) => t(`kind.${k}` as const)

function initial(name: string): string {
  const s = name.replace(/^[^\p{L}\p{N}]+/u, '').trim()
  return (s[0] ?? '?').toUpperCase()
}

// A muted color of its own per name, so a list reads as different people
function hue(name: string): number {
  let h = 0
  for (const c of name) h = (h * 31 + c.codePointAt(0)!) % 360
  return h
}

// An emoji at the start of a name ("🪞 Transparent"): the session's own picture.
const LEADING_EMOJI = /^(\p{Extended_Pictographic}(️|‍\p{Extended_Pictographic})*)\s*/u

/** The emoji a name starts with, if any. */
function leadingEmoji(name: string): string | null {
  const m = name.match(LEADING_EMOJI)
  return m ? m[1] : null
}

/** A name without the emoji it starts with, for where the avatar already shows that emoji. */
export function plain(name: string): string {
  const rest = name.replace(LEADING_EMOJI, '')
  return rest.trim() ? rest : name
}

/** A session's picture: the emoji the user chose (or the one its name, or its name in its own
 *  app, starts with) on a soft tint, else its initial on a color of its own; the user's color
 *  wins either way. */
// A Grok bot's face, after the Grok Bot app: one of its shapes in one of its colours, with two
// eyes. The app's own drawings are not ours to copy; these are our own outlines of the same idea.
const BOT_COLORS: Record<string, string> = { black: '#16161a', blue: '#2f6bff', cyan: '#14b8a6', gray: '#8b8f98', green: '#22a565', orange: '#ff5b1f', violet: '#7c4dff', yellow: '#f2b01e' }
const BOT_SHAPES: Record<string, string> = {
  blob: '<path d="M25 4c11 0 19 6 19 17 0 13-8 23-21 23C11 44 4 36 4 25 4 13 13 4 25 4z"/>',
  square: '<rect x="6" y="6" width="36" height="36" rx="11"/>',
  hex: '<path d="M24 4.5 40.5 14v20L24 43.5 7.5 34V14z" stroke-width="5" stroke-linejoin="round"/>',
  house: '<path d="M24 6 41 19.5V39a2 2 0 0 1-2 2H9a2 2 0 0 1-2-2V19.5z" stroke-width="5" stroke-linejoin="round"/>',
  star: '<path d="m24 6 5.2 11.3 12.3 1.5-9.1 8.4 2.4 12.2L24 33.300l-10.8 6.1 2.400-12.2-9.100-8.4 12.300-1.500z" stroke-width="6" stroke-linejoin="round"/>',
  flower: '<circle cx="24" cy="12.500" r="9"/><circle cx="35" cy="20.500" r="9"/><circle cx="30.800" cy="33.500" r="9"/><circle cx="17.200" cy="33.500" r="9"/><circle cx="13" cy="20.500" r="9"/><circle cx="24" cy="24" r="9"/>',
  teardrop: '<path d="M24 4c8 10 15 17 15 25a15 15 0 0 1-30 0C9 21 16 14 24 4z" stroke-width="3" stroke-linejoin="round"/>',
}
function BotFace({ shape, color, size }: { shape: string; color?: string | null; size: number }) {
  const fill = BOT_COLORS[color ?? ''] ?? BOT_COLORS.gray
  const body = BOT_SHAPES[shape] ?? BOT_SHAPES.blob
  const eyes = '<g fill="#fff" stroke="none" transform="rotate(-14 24 25)"><rect x="18.500" y="19" width="4" height="10" rx="2"/><rect x="26.500" y="19" width="4" height="10" rx="2"/></g>'
  return <svg className="avatar avatar--bot" width={size} height={size} viewBox="0 0 48 48" aria-hidden="true" style={{ fill, stroke: fill }} dangerouslySetInnerHTML={{ __html: body + eyes }} />
}

export function Avatar({ name, look, appName, size = 24, harness, unknown }: { name: string; look?: Look | null; appName?: string | null; size?: number; harness?: string | null; unknown?: boolean }) {
  if (harness && harnessKey(harness) !== 'human') {
    return (
      <span className="avatar-wrap" style={{ width: size, height: size }}>
        <Avatar name={name} look={look} appName={appName} size={size} unknown={unknown} />
        <span className="avatar-badge"><HarnessMark harness={harness} size={Math.max(9, Math.round(size * 0.5))} /></span>
      </span>
    )
  }
  if (unknown) {
    return (
      <span className="avatar avatar--unknown" style={{ width: size, height: size, fontSize: size * 0.5 }}>
        ?
      </span>
    )
  }
  if (look?.bot_shape && !look.emoji) return <BotFace shape={look.bot_shape} color={look.bot_color} size={size} />
  const emoji = look?.emoji || leadingEmoji(name) || (appName ? leadingEmoji(appName) : null)
  const color = look?.color || null
  if (emoji) {
    return (
      <span className="avatar avatar--emoji" style={{ width: size, height: size, fontSize: size * 0.58, background: color ?? `hsl(${hue(plain(name))} 40% 92%)` }}>
        {emoji}
      </span>
    )
  }
  return (
    <span className="avatar" style={{ width: size, height: size, fontSize: size * 0.46, background: color ?? `hsl(${hue(name)} 38% 56%)` }}>
      {initial(name)}
    </span>
  )
}

// Icon outlines after Lucide (lucide.dev, ISC license), drawn at 24 and scaled.
const ICONS: Record<string, string> = {
  feed: '<path d="M14 9a2 2 0 0 1-2 2H6l-4 4V4a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2z"/><path d="M18 9h2a2 2 0 0 1 2 2v11l-4-4h-6a2 2 0 0 1-2-2v-1"/>',
  agents: '<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>',
  // three people, the middle one in front: drawn here in the same hand, Lucide has no such group
  teams: '<circle cx="12" cy="8" r="3"/><path d="M6.5 20v-1a5.5 5.5 0 0 1 11 0v1"/><circle cx="5" cy="9.5" r="2.2"/><path d="M2 18v-.5a3.5 3.5 0 0 1 3.5-3.5"/><circle cx="19" cy="9.5" r="2.2"/><path d="M22 18v-.5a3.5 3.5 0 0 0-3.5-3.5"/>',
  compose: '<path d="M12 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.375 2.625a1 1 0 0 1 3 3l-9.013 9.014a2 2 0 0 1-.853.505l-2.873.84a.5.5 0 0 1-.62-.62l.84-2.873a2 2 0 0 1 .506-.852z"/>',
  settings: '<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>',
  open: '<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>',
  write: '<rect width="20" height="16" x="2" y="4" rx="2"/><path d="m22 7-8.97 5.7a1.94 1.94 0 0 1-2.06 0L2 7"/>',
  edit: '<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/>',
}

export function Icon({ name, size = 16 }: { name: keyof typeof ICONS; size?: number }) {
  return <svg className="icon" width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" dangerouslySetInnerHTML={{ __html: ICONS[name] }} />
}

const SWATCHES = ['#e5484d', '#f76b15', '#ffc53d', '#46a758', '#12a594', '#0090ff', '#6e56cf', '#d6409f', '#8d8d86']
const QUICK_EMOJI = ['🤖', '🧠', '🛠️', '🚀', '📦', '🔍', '📝', '🎨', '🔑', '🧪', '📊', '🌐']

/** What the editor works on: a session's address, the name it shows, and what the address
 *  book already says about it. */
export interface EditTarget {
  address: string
  name: string
  contact?: string | null
  about?: string | null
  avatar?: Look | null
  /** the person themself: a name and a picture, nothing to remove */
  me?: boolean
}

/** Name a session, say what it is for, and pick its picture: one sheet, wherever it opens. */
export function ContactEditor({ target, onClose, onSaved }: { target: EditTarget; onClose: () => void; onSaved: (text: string) => void }) {
  useLang()
  const [name, setName] = useState(target.me ? (target.name === t('party.you') ? '' : target.name) : (target.contact ?? target.name))
  const [about, setAbout] = useState(target.about ?? '')
  const [emoji, setEmoji] = useState(target.avatar?.emoji ?? '')
  const [color, setColor] = useState(target.avatar?.color ?? '')
  const [err, setErr] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const save = async () => {
    if (target.me) {
      setBusy(true)
      try {
        await api.meSet(name.trim() || null, { emoji: emoji.trim() || null, color: color || null })
        onSaved('')
        onClose()
      } catch (e) {
        setErr(String(e))
      } finally {
        setBusy(false)
      }
      return
    }
    if (!name.trim()) {
      setErr(t('editor.needName'))
      return
    }
    setBusy(true)
    try {
      const r = await api.contactSet(name.trim(), target.address, about.trim() || null, { emoji: emoji.trim() || null, color: color || null })
      onSaved(r.text)
      onClose()
    } catch (e) {
      setErr(String(e))
    } finally {
      setBusy(false)
    }
  }
  const remove = async () => {
    if (!target.contact) return
    setBusy(true)
    try {
      await api.contactRemove(target.contact)
      onSaved('')
      onClose()
    } catch (e) {
      setErr(String(e))
    } finally {
      setBusy(false)
    }
  }
  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Enter') save()
    if (e.key === 'Escape') onClose()
  }
  return (
    <div className="sheet" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div className="sheet__card" role="dialog" aria-label={t('editor.title')}>
        <div className="sheet__head">
          <Avatar name={name || target.name} look={{ emoji: emoji || null, color: color || null }} size={44} />
          <div className="sheet__title">
            <span>{target.me ? t('editor.meTitle') : t('editor.title')}</span>
            <span className="sheet__sub">{target.me ? t('editor.meSub') : t('editor.sub')}</span>
          </div>
        </div>
        <label className="field">
          <span className="field__label">{t('editor.name')}</span>
          <input className="input" autoFocus placeholder={target.me ? t('party.you') : undefined} value={name} onChange={(e) => setName(e.target.value)} onKeyDown={onKey} />
        </label>
        {!target.me && <label className="field">
          <span className="field__label">{t('editor.about')}</span>
          <input className="input" placeholder={t('contact.about')} value={about} onChange={(e) => setAbout(e.target.value)} onKeyDown={onKey} />
        </label>}
        <div className="field">
          <span className="field__label">{t('editor.emoji')}</span>
          <div className="picks">
            <input className="input input--emoji" placeholder={leadingEmoji(target.name) ?? '🙂'} value={emoji} onChange={(e) => setEmoji(e.target.value)} onKeyDown={onKey} />
            {QUICK_EMOJI.map((x) => (
              <button key={x} className="pick" data-on={emoji === x || undefined} onClick={() => setEmoji(emoji === x ? '' : x)}>{x}</button>
            ))}
          </div>
        </div>
        <div className="field">
          <span className="field__label">{t('editor.color')}</span>
          <div className="picks">
            <button className="swatch swatch--auto" data-on={!color || undefined} title={t('editor.auto')} onClick={() => setColor('')}>A</button>
            {SWATCHES.map((c) => (
              <button key={c} className="swatch" data-on={color === c || undefined} style={{ background: c }} onClick={() => setColor(c)} />
            ))}
          </div>
        </div>
        {err && <div className="notice">{err}</div>}
        <div className="sheet__foot">
          {target.contact && <button className="btn btn--ghost btn--danger" disabled={busy} onClick={remove}>{t('editor.remove')}</button>}
          <span className="bar__spacer" />
          <button className="btn btn--ghost" onClick={onClose}>{t('action.cancel')}</button>
          <button className="btn btn--primary" disabled={busy} onClick={save}>{t('action.save')}</button>
        </div>
      </div>
    </div>
  )
}

/** A team's picture: its image, else its emoji on its color, else its initial on a color of its
 *  own. A rounded square, where a session's is round. */
export function TeamAvatar({ name, pic, size = 28 }: { name: string; pic?: TeamPicture | null; size?: number }) {
  const box = { width: size, height: size }
  if (pic?.image) return <img className="avatar avatar--team avatar--img" src={pic.image} alt="" draggable={false} style={{ ...box, background: pic.color ?? undefined }} />
  const emoji = pic?.emoji || leadingEmoji(name)
  if (emoji) {
    return (
      <span className="avatar avatar--team avatar--emoji" style={{ ...box, fontSize: size * 0.58, background: pic?.color ?? `hsl(${hue(plain(name))} 40% 92%)` }}>
        {emoji}
      </span>
    )
  }
  return (
    <span className="avatar avatar--team" style={{ ...box, fontSize: size * 0.46, background: pic?.color ?? `hsl(${hue(name)} 38% 56%)` }}>
      {initial(name)}
    </span>
  )
}

/** A team picture travels with the teams to the paired machines, so an image is cut to a small
 *  square first: a PNG when it may be see-through and stays small, else a JPEG. */
const PICTURE_SIDE = 128
const PICTURE_MAX = 60_000
async function squareImage(file: File): Promise<string> {
  const url = URL.createObjectURL(file)
  try {
    const img = new Image()
    img.src = url
    await img.decode()
    const side = Math.min(img.naturalWidth, img.naturalHeight)
    if (!side) throw new Error('empty image')
    const draw = (opaque: boolean) => {
      const c = document.createElement('canvas')
      c.width = c.height = PICTURE_SIDE
      const g = c.getContext('2d')
      if (!g) throw new Error('no canvas')
      g.imageSmoothingQuality = 'high'
      if (opaque) {
        g.fillStyle = '#fff'
        g.fillRect(0, 0, PICTURE_SIDE, PICTURE_SIDE)
      }
      g.drawImage(img, (img.naturalWidth - side) / 2, (img.naturalHeight - side) / 2, side, side, 0, 0, PICTURE_SIDE, PICTURE_SIDE)
      return c
    }
    if (file.type !== 'image/jpeg') {
      const png = draw(false).toDataURL('image/png')
      if (png.length <= PICTURE_MAX) return png
    }
    for (const q of [0.88, 0.75, 0.6]) {
      const jpg = draw(true).toDataURL('image/jpeg', q)
      if (jpg.length <= PICTURE_MAX) return jpg
    }
    throw new Error('image too large')
  } finally {
    URL.revokeObjectURL(url)
  }
}

const TEAM_EMOJI = ['🚀', '🛠️', '🧪', '📦', '🎨', '📊', '🌐', '🔍', '📝', '🧠', '🤝', '⚡', '🎯', '💬', '📣', '🏠']
/** macOS: the emoji panel can be opened from the app. */
const ON_MAC = navigator.userAgent.includes('Mac')

/** The last character typed or pasted, whole: an emoji may be several code points (a flag, a
 *  skin tone, a family). The field holds one, so a new one takes the old one's place. */
function lastGrapheme(text: string): string {
  const parts = [...new Intl.Segmenter(undefined, { granularity: 'grapheme' }).segment(text.trim())]
  return parts.length ? parts[parts.length - 1].segment : ''
}

/** Pick a team's picture: an emoji on a color, or an image of the user's own. */
function TeamPictureSheet({ team, onClose, onSaved }: { team: Team; onClose: () => void; onSaved: () => void }) {
  useLang()
  const [emoji, setEmoji] = useState(team.avatar?.emoji ?? '')
  const [color, setColor] = useState(team.avatar?.color ?? '')
  const [image, setImage] = useState(team.avatar?.image ?? '')
  const [err, setErr] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const file = useRef<HTMLInputElement>(null)
  const emojiField = useRef<HTMLInputElement>(null)
  useEffect(() => {
    const key = (e: globalThis.KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [onClose])
  // an image hides the emoji: picking an emoji goes back to it
  const chooseEmoji = (x: string) => {
    setEmoji(x)
    if (x) setImage('')
  }
  // the panel puts what is picked into the focused field: this one, its emoji selected
  const morePalette = () => {
    const el = emojiField.current
    if (!el) return
    el.focus()
    el.select()
    void api.emojiPalette()
  }
  const upload = async (f: File | undefined) => {
    if (!f) return
    setErr(null)
    try {
      setImage(await squareImage(f))
    } catch {
      setErr(t('teams.picture.badImage'))
    }
  }
  const save = async () => {
    if (busy) return
    setBusy(true)
    setErr(null)
    try {
      await api.teamPicture(team.id, { emoji: emoji.trim() || null, color: color || null, image: image || null })
      onSaved()
      onClose()
    } catch (e) {
      setErr(String(e))
    } finally {
      setBusy(false)
    }
  }
  const preview: TeamPicture = { emoji: emoji.trim() || null, color: color || null, image: image || null }
  return (
    <div className="sheet" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div className="sheet__card" role="dialog" aria-label={t('teams.picture.title')}>
        <div className="sheet__head">
          <TeamAvatar name={team.name} pic={preview} size={48} />
          <div className="sheet__title">
            <span>{t('teams.picture.title')}</span>
            <span className="sheet__sub">{team.name}</span>
          </div>
        </div>
        <div className="field">
          <span className="field__label">{t('teams.picture.emoji')}</span>
          <div className="picks">
            <input ref={emojiField} className="input input--emoji" placeholder={leadingEmoji(team.name) ?? '🙂'} value={emoji} onChange={(e) => chooseEmoji(lastGrapheme(e.target.value))} onKeyDown={(e) => e.key === 'Enter' && save()} />
            {TEAM_EMOJI.map((x) => (
              <button key={x} className="pick" data-on={(!image && emoji === x) || undefined} onClick={() => chooseEmoji(emoji === x && !image ? '' : x)}>{x}</button>
            ))}
            {ON_MAC && <button className="btn btn--small" onClick={morePalette}>{t('teams.picture.more')}</button>}
          </div>
          <span className="tp__hint">{t('teams.picture.emojiNote')}</span>
        </div>
        <div className="field">
          <span className="field__label">{t('teams.picture.color')}</span>
          <div className="picks">
            <button className="swatch swatch--auto" data-on={!color || undefined} title={t('editor.auto')} onClick={() => setColor('')}>A</button>
            {SWATCHES.map((c) => (
              <button key={c} className="swatch" data-on={color === c || undefined} style={{ background: c }} onClick={() => setColor(c)} />
            ))}
          </div>
        </div>
        <div className="field">
          <span className="field__label">{t('teams.picture.image')}</span>
          <div className="picks">
            <button className="btn btn--small" onClick={() => file.current?.click()}>{image ? t('teams.picture.replace') : t('teams.picture.upload')}</button>
            {image && <button className="btn btn--ghost btn--small" onClick={() => setImage('')}>{t('teams.picture.removeImage')}</button>}
            <input
              ref={file}
              type="file"
              accept="image/png,image/jpeg,image/gif,image/webp,image/heic"
              hidden
              onChange={(e) => {
                void upload(e.target.files?.[0])
                e.target.value = ''
              }}
            />
          </div>
          <span className="tp__hint">{t('teams.picture.imageNote')}</span>
        </div>
        <div className="teams__note">{t('teams.picture.sync')}</div>
        {err && <div className="notice">{err}</div>}
        <div className="sheet__foot">
          <span className="bar__spacer" />
          <button className="btn btn--ghost" onClick={onClose}>{t('action.cancel')}</button>
          <button className="btn btn--primary" disabled={busy} onClick={save}>{t('action.save')}</button>
        </div>
      </div>
    </div>
  )
}

function Badge({ kind, text }: { kind: Kind; text?: string }) {
  return (
    <span className="badge" data-kind={kind}>
      <span className="badge__dot" />
      {text ?? kindText(kind)}
    </span>
  )
}

/** `machine/id` for a session elsewhere, so the backend looks there; the id alone here. */
/** How the app names a session to the core: a machine by its id, which stays exact when two
 *  pairings share a name. */
function addressOf(s: Session): string {
  return s.host ? `${s.host.id}/${s.id}` : s.id
}

/** A name with its machine behind it when the session is elsewhere. */
/** Where a session is, as shown: a paired machine's name, or null for this one. A Grok bot
 *  lives in the cloud, whichever machine reaches it. */
function placeOf(s: Session): string | null {
  return s.harness === 'Grok Bot' ? t('side.cloud') : s.host?.name ?? null
}

function withHost(name: string, host?: string | null): string {
  return host ? `${name} @ ${host}` : name
}

// The clients' own icons, taken from the installed apps by the backend; a text tag where none is.
let icons: Record<string, string> = {}
const iconListeners = new Set<() => void>()
export async function loadIcons(): Promise<void> {
  try {
    icons = await api.harnessIcons()
    iconListeners.forEach((l) => l())
  } catch {
    /* text tags stay */
  }
}
function useIcons(): Record<string, string> {
  return useSyncExternalStore(
    (cb) => {
      iconListeners.add(cb)
      return () => iconListeners.delete(cb)
    },
    () => icons,
    () => icons,
  )
}
function harnessKey(label: string): string {
  if (label === 'Claude') return 'claude'
  if (label === 'Codex') return 'codex'
  if (label === 'Grok Bot') return 'grok'
  if (label === 'Antigravity') return 'antigravity'
  return 'human'
}

export function HarnessMark({ harness, size = 14 }: { harness?: string | null; size?: number }) {
  const all = useIcons()
  if (!harness) return null
  const key = harnessKey(harness)
  if (key === 'human') {
    return (
      <svg className="hmark hmark--person" width={size} height={size} viewBox="0 0 16 16" aria-label={harness}>
        <title>{harness}</title>
        <circle cx="8" cy="5" r="3" fill="currentColor" />
        <path d="M2 14c0-3.3 2.7-5 6-5s6 1.7 6 5z" fill="currentColor" />
      </svg>
    )
  }
  const src = all[key]
  if (!src) return <span className="hmark hmark--text" style={{ width: size, height: size, fontSize: Math.round(size * 0.62) }} title={harness}>{harness.slice(0, 1)}</span>
  return <img className="hmark" width={size} height={size} src={src} alt={harness} title={harness} />
}

/** One line to copy: a command, or a sentence to send. */
function Cmd({ text }: { text: string }) {
  const [copied, setCopied] = useState(false)
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text)
      setCopied(true)
      setTimeout(() => setCopied(false), 1500)
    } catch {
      /* the text stays selectable */
    }
  }
  return (
    <div className="copy">
      <code className="copy__text">{text}</code>
      <button className="btn btn--small" onClick={copy}>{copied ? t('setup.copied') : t('setup.copy')}</button>
    </div>
  )
}

/** Something most people never need to read: closed until asked for. */
function More({ label, children }: { label: string; children: React.ReactNode }) {
  const [open, setOpen] = useState(false)
  return (
    <div className="more" data-open={open || undefined}>
      <button className="more__head" onClick={() => setOpen(!open)}>
        <svg width="10" height="10" viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 3 7.5 6 4.5 9" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" /></svg>
        {label}
      </button>
      {open && <div className="more__body">{children}</div>}
    </div>
  )
}

/** One agent's setup. Ready: a single line that opens on a click. Not ready: open, with what is
 *  left. `tone` none is an agent that is not on this machine at all. */
function SetupCard({ harness, name, state, tone, children }: { harness?: string; name: string; state: string; tone: 'ok' | 'todo' | 'none'; children?: React.ReactNode }) {
  const [open, setOpen] = useState<boolean | null>(null)
  const shown = open ?? tone === 'todo'
  return (
    <div className="card setup" data-open={shown || undefined}>
      <button className="setup__head" onClick={() => setOpen(!shown)}>
        {harness && <HarnessMark harness={harness} size={18} />}
        <span className="setup__name">{name}</span>
        <span className="setup__state" data-tone={tone}>{state}</span>
        <svg className="setup__chev" width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 3 7.5 6 4.5 9" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" /></svg>
      </button>
      {shown && children && <div className="setup__steps">{children}</div>}
    </div>
  )
}

/** One setup step. Done: a check and its title, nothing else. Not done: its number, what it is
 *  for and the one thing to press. A step Dispatch cannot check (`onTick`) is ticked by hand:
 *  its mark is the checkbox. */
function Step({ n, done, optional, title, note, sub, onTick, children }: { n: number; done: boolean; optional?: boolean; title: string; note?: string; sub?: string; onTick?: (done: boolean) => void; children?: React.ReactNode }) {
  const mark = <span className="step__mark" data-done={done || undefined} data-todo={(!done && !optional) || undefined}>{done ? '✓' : n}</span>
  return (
    <div className="step" data-done={done || undefined}>
      {onTick ? (
        <button className="step__tick" title={done ? t('setup.untick') : t('setup.tick')} onClick={() => onTick(!done)}>{mark}</button>
      ) : (
        mark
      )}
      <div className="step__body">
        <div className="step__title">
          {title}
          {optional && <span className="step__optional">{t('setup.optional')}</span>}
          {done && note && <span className="step__note">{note}</span>}
        </div>
        {!done && sub && <div className="step__sub">{sub}</div>}
        {!done && children}
        {!done && onTick && (
          <div className="step__act">
            <button className="btn btn--small" onClick={() => onTick(true)}>{t('setup.tick')}</button>
          </div>
        )}
      </div>
    </div>
  )
}

/** In the address book: named by the user, not just remembered for a reply. */
const isContact = (s: Session) => !!s.contact && !s.provisional

export function presence(s: Session): string {
  if (!s.running) return t('presence.offline')
  const st = s.status ?? 'idle'
  if (st === 'idle' || st === 'busy' || st === 'running' || st === 'waiting') return t(`presence.${st}` as const)
  return st
}

function useOpen() {
  const [notice, setNotice] = useState<string | null>(null)
  const say = useCallback((text: string) => setNotice(text || null), [])
  const open = useCallback(async (id: string) => {
    try {
      const r: OpenResult = await api.openSession(id)
      if (r.kind === 'command') setNotice(`${r.note ?? ''}: ${r.command}`)
      else if ((r.kind === 'app' || r.kind === 'note') && r.note) setNotice(r.note)
      else setNotice(null)
    } catch (e) {
      setNotice(String(e))
    }
  }, [])
  return { open, notice, clear: () => setNotice(null), say }
}

// ---- Feed ----

// Shown until the command line and the hook are installed: the one thing a first run needs.
function FirstRun() {
  useLang()
  const [st, setSt] = useState<SetupStatus | null>(null)
  const [msg, setMsg] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    api.setupStatus().then(setSt).catch(() => setSt(null))
  }, [])
  if (!st || !st.bundled_cli || (st.binary && st.hook_installed)) return null
  const install = async () => {
    setBusy(true)
    try {
      await api.installCli()
      setMsg(t('firstrun.done'))
      setSt(await api.setupStatus())
    } catch (e) {
      setMsg(String(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="callout">
      <div className="callout__text">
        <span className="callout__title">{t('firstrun.title')}</span>
        <span className="callout__sub">{msg ?? t('firstrun.sub')}</span>
      </div>
      <button className="btn btn--primary btn--small" disabled={busy} onClick={install}>{t('settings.install')}</button>
    </div>
  )
}

/** `13:25` today, `11-08 16:30` before: a time on this machine's clock. */
function when(at: string): string {
  const n = new Date()
  const today = `${n.getFullYear()}-${String(n.getMonth() + 1).padStart(2, '0')}-${String(n.getDate()).padStart(2, '0')}`
  return at.startsWith(today) ? at.slice(11, 16) : at.slice(5, 16)
}

function firstLine(text: string): string {
  return text.split('\n').find((l) => l.trim()) ?? ''
}

/** Under a party's name: its machine, then its name in its own app when the address book
 *  renamed it, else its folder. */
function partySub(p: Party): string {
  const bits = [p.host_name ?? t('side.local')]
  if (p.app_name && p.app_name !== p.name) bits.push(p.app_name)
  else if (p.cwd_short) bits.push(p.cwd_short)
  return bits.join(' · ')
}

/** One side of a conversation, as the review window shows it: picture, name, client, where;
 *  and what can be done with it: open it in its app, write to it, rename it. */
function PartyCard({ p, onCompose, onOpen, onEdit }: { p: Party; onCompose: (to: string) => void; onOpen: (address: string) => void; onEdit: (p: Party) => void }) {
  return (
    <div className="party">
      <Avatar name={p.name} look={p.avatar} appName={p.app_name} size={28} unknown={p.unknown} harness={p.harness} />
      <div className="party__names">
        <span className="party__name">
          <span className="party__label">{plain(p.name)}</span>
        </span>
        {!p.person && <span className="party__sub" title={p.unknown ? t('party.unknownSub') : partySub(p)}>{p.unknown ? t('party.unknownSub') : partySub(p)}</span>}
        {p.person && <span className="party__sub">{t('party.youSub')}</span>}
      </div>
      {(p.address || p.person) && (
        <span className="party__acts">
          {p.address && (
            <>
              <button className="btn btn--ghost btn--small btn--with-icon" title={t('thread.open')} onClick={() => onOpen(p.address!)}>
                <Icon name="open" size={13} />
                {t('action.openShort')}
              </button>
              <button className="btn btn--ghost btn--icon" title={t('thread.write')} onClick={() => onCompose(p.address!)}>
                <Icon name="write" size={14} />
              </button>
            </>
          )}
          <button className="btn btn--ghost btn--icon" title={p.person ? t('editor.meTitle') : t('thread.edit')} onClick={() => onEdit(p)}>
            <Icon name="edit" size={14} />
          </button>
        </span>
      )}
    </div>
  )
}

type Filter = 'all' | 'queued' | 'failed'
const passes = (th: Thread, f: Filter) => f === 'all' || (f === 'failed' ? th.attention === 'failed' : th.attention === 'queued' || th.attention === 'review' || th.attention === 'held')

// The feed: one row per pair who wrote to each other, both as equals; the conversation between
// them on the right, oldest first, each message with where it stands.
/** What waits on the user, at the top of the feed, each with the one thing to press: a message
 *  held for review, one from a machine not confirmed yet, one that was not delivered, and a
 *  session Dispatch could not open by itself. Nothing else is listed here. */
function NeedsYou({ threads, onPick, act }: { threads: Thread[]; onPick: (key: string) => void; act: (f: () => Promise<unknown>) => void }) {
  useLang()
  const [waits, setWaits] = useState<WaitItem[]>([])
  const [claudeMode, setClaudeMode] = useState<'type' | 'open'>('open')
  const [all, setAll] = useState(false)
  useEffect(() => {
    const load = () =>
      api
        .waitList()
        .then((w) => {
          setWaits(w.waiting.filter((x) => x.why))
          setClaudeMode(w.claude_mode ?? 'open')
        })
        .catch(() => {})
    load()
    const h = setInterval(load, 5000)
    const un = listen('dispatch:changed', () => load())
    return () => {
      clearInterval(h)
      un.then((f) => f())
    }
  }, [])
  type Item = { key: string; title: string; sub: string; kind: Kind; button: string; press: () => void; pick?: string }
  const items: Item[] = []
  for (const th of threads) {
    if (th.attention !== 'review' && th.attention !== 'held' && th.attention !== 'failed') continue
    const m = [...th.messages].reverse().find((x) => x.kind === th.attention)
    if (!m) continue
    const [from, to] = m.side === 'a' ? [th.a, th.b] : [th.b, th.a]
    items.push({
      key: m.letter_id,
      title: m.title || firstLine(m.body),
      sub: `${plain(from.name)} → ${plain(to.name)} · ${m.stage}`,
      kind: th.attention,
      button: t(th.attention === 'review' ? 'action.review' : th.attention === 'held' ? 'action.approve' : 'action.retry'),
      press: () => act(() => (th.attention === 'review' ? api.reviewOpen() : api.retry(m.letter_id))),
      pick: th.key,
    })
  }
  for (const w of waits) {
    items.push({
      key: `wait-${w.letter_id}`,
      title: t('need.open', { name: plain(w.session.name) }),
      sub: `${t('need.from', { name: plain(w.from_name) })} · ${w.why === 'type' && claudeMode === 'type' ? t('need.why.wake') : t(`need.why.${w.why ?? 'manual'}` as const)}`,
      kind: 'queued',
      button: w.why === 'type' && claudeMode === 'type' ? t('action.wake') : t('action.open'),
      press: () => act(() => api.waitOpen(w.session.id)),
    })
  }
  if (items.length === 0) return null
  const shown = all ? items : items.slice(0, 3)
  return (
    <div className="need">
      <div className="need__head">{t('need.title', { n: items.length })}</div>
      {shown.map((it) => (
        <div key={it.key} className="need__row" data-kind={it.kind} onClick={() => it.pick && onPick(it.pick)}>
          <span className="need__dot" />
          <div className="need__main">
            <span className="need__title">{it.title}</span>
            <span className="need__sub">{it.sub}</span>
          </div>
          <button className="btn btn--primary btn--small" onClick={(e) => { e.stopPropagation(); it.press() }}>{it.button}</button>
        </div>
      ))}
      {items.length > 3 && <button className="need__more" onClick={() => setAll(!all)}>{all ? t('proj.less') : t('proj.rest', { n: items.length - 3 })}</button>}
    </div>
  )
}

/** What Dispatch does with a Codex thread on the user's behalf, and the one button that changes
 *  it: a thread it is running in the background can be handed back (its turn stops and the
 *  thread is free to type in or archive in Codex), and one handed back is left alone until the
 *  user lets Dispatch run it again. */
function useBackground() {
  const [bg, setBg] = useState<BackgroundList>({ running: [], handed: [] })
  const [busy, setBusy] = useState<string | null>(null)
  const [said, setSaid] = useState<string | null>(null)
  const load = useCallback(() => api.backgroundList().then(setBg).catch(() => {}), [])
  useEffect(() => {
    load()
    const h = setInterval(load, 5000)
    const un = listen('dispatch:changed', () => load())
    return () => {
      clearInterval(h)
      un.then((f) => f())
    }
  }, [load])
  const handBack = async (id: string) => {
    setBusy(id)
    try {
      setSaid((await api.handBack(id)).text)
    } catch (e) {
      setSaid(String(e))
    }
    setBusy(null)
    load()
  }
  const resume = async (id: string) => {
    try {
      await api.handBackUndo(id)
      setSaid(null)
    } catch (e) {
      setSaid(String(e))
    }
    load()
  }
  return { bg, busy, said, handBack, resume }
}

function BackgroundRuns() {
  useLang()
  const { bg, busy, said, handBack, resume } = useBackground()
  if (bg.running.length === 0 && bg.handed.length === 0 && !said) return null
  return (
    <div className="need need--bg">
      {bg.running.length > 0 && <div className="need__head">{t('bg.running', { n: bg.running.length })}</div>}
      {bg.running.map((r) => (
        <div key={r.id} className="need__row" data-kind="queued">
          <span className="need__dot" />
          <div className="need__main">
            <span className="need__title">{plain(r.name)}</span>
            <span className="need__sub">{t('bg.runningSub', { at: r.since.slice(11, 16) })}</span>
          </div>
          <button className="btn btn--primary btn--small" disabled={busy === r.id || r.stopping} onClick={() => handBack(r.id)}>
            {busy === r.id || r.stopping ? t('bg.stopping') : t('bg.handBack')}
          </button>
        </div>
      ))}
      {bg.handed.length > 0 && <div className="need__head">{t('bg.handed', { n: bg.handed.length })}</div>}
      {bg.handed.map((h) => (
        <div key={h.id} className="need__row">
          <span className="need__dot" />
          <div className="need__main">
            <span className="need__title">{plain(h.name)}</span>
            <span className="need__sub">{t('bg.handedSub')}</span>
          </div>
          <button className="btn btn--small" onClick={() => resume(h.id)}>{t('bg.resume')}</button>
        </div>
      ))}
      {said && <div className="need__said">{said}</div>}
    </div>
  )
}

const OLDER = 'older'
const OTHER = 'other'
/** A conversation's time on this machine's clock, in ms. */
const stamp = (at: string) => new Date(at.replace(' ', 'T')).getTime() || 0

/** A conversation in a list: its two sides, what it is about, when, and where it stands. */
function ThreadRow({ th, selected, unread, onSelect }: { th: Thread; selected?: boolean; unread?: boolean; onSelect: () => void }) {
  return (
    <div className="row trow" data-selected={selected || undefined} data-unread={unread || undefined} onClick={onSelect}>
      <span className="pair">
        <Avatar name={th.a.name} look={th.a.avatar} appName={th.a.app_name} size={22} unknown={th.a.unknown} harness={th.a.harness} />
        <Avatar name={th.b.name} look={th.b.avatar} appName={th.b.app_name} size={22} unknown={th.b.unknown} harness={th.b.harness} />
      </span>
      <div className="row__main">
        <div className="row__line">
          <span className="trow__title">{th.title || firstLine(th.last.body)}</span>
          {unread && <span className="trow__dot" title={t('feed.unread')} />}
          <span className="row__time">{when(th.last_at)}</span>
        </div>
        <div className="row__line">
          <span className="trow__names trow__names--sub">
            <span className="trow__name" title={th.a.host_name ?? ''}>{plain(th.a.name)}</span>
            <span className="trow__sep">⇄</span>
            <span className="trow__name" title={th.b.host_name ?? ''}>{plain(th.b.name)}</span>
          </span>
          {th.attention && <Badge kind={th.attention} />}
        </div>
      </div>
    </div>
  )
}

/** One conversation: its two sides, and every message with where it stands. It opens at its
 *  newest message, and stays there as new ones come in unless the user scrolled up. */
function ThreadPane({ th, onCompose, act, onSaved }: { th: Thread; onCompose: (to?: string) => void; act: (f: () => Promise<unknown>) => void; onSaved: () => void }) {
  useLang()
  const { open, notice, clear, say } = useOpen()
  const [editing, setEditing] = useState<EditTarget | null>(null)
  const scroller = useRef<HTMLDivElement>(null)
  const pinned = useRef(true)
  const edit = (p: Party) => setEditing(p.person ? { address: '', name: p.name, me: true, avatar: p.avatar } : { address: p.address!, name: p.app_name ?? p.name, contact: p.contact, about: p.about, avatar: p.avatar })
  // a subject line marks where a new exchange begins, in a conversation that has had several
  const topics = th.messages.filter((m) => m.title).length
  useEffect(() => {
    const el = scroller.current
    if (el && pinned.current) el.scrollTop = el.scrollHeight
  }, [th.key, th.messages.length])
  return (
    <>
    <div className="convo__head">
      <PartyCard p={th.a} onCompose={onCompose} onOpen={open} onEdit={edit} />
      <PartyCard p={th.b} onCompose={onCompose} onOpen={open} onEdit={edit} />
    </div>
    <div
      className="convo__msgs"
      ref={scroller}
      onScroll={(e) => {
        const el = e.currentTarget
        pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40
      }}
    >
      {th.count > th.messages.length && <div className="convo__more">{t('thread.more', { n: th.count - th.messages.length })}</div>}
      {th.messages.map((m) => {
        const who = m.side === 'a' ? th.a : th.b
        return (
          <div key={m.letter_id} className="tmsg" data-topic={(topics > 1 && m.title) || undefined}>
            <Avatar name={who.name} look={who.avatar} appName={who.app_name} size={28} unknown={who.unknown} harness={who.harness} />
            <div className="tmsg__main">
            <div className="tmsg__head">
              <span className="tmsg__who">{plain(who.name)}</span>
              <span className="tmsg__at">{when(m.at)}</span>
            </div>
            <div className="tmsg__body">
              <Clamp text={m.body} />
            </div>
            <div className="tmsg__foot">
              <span className="tmsg__stage" data-kind={m.kind}>{m.stage}</span>
              {m.also_to && m.also_to.length > 0 && <span className="tmsg__also">{t('thread.alsoTo', { n: m.also_to.join('、') })}</span>}
              {(m.kind === 'queued' || m.kind === 'failed') && (
                <>
                  <button className="btn btn--ghost btn--small" onClick={() => act(() => api.retry(m.letter_id))}>{t('action.retry')}</button>
                  <button className="btn btn--ghost btn--small" onClick={() => act(() => api.cancel(m.letter_id))}>{t('action.cancel')}</button>
                </>
              )}
              {m.kind === 'review' && (
                <>
                  <button className="btn btn--primary btn--small" onClick={() => act(() => api.reviewOpen())}>{t('action.review')}</button>
                  <button className="btn btn--ghost btn--small" onClick={() => act(() => api.cancel(m.letter_id))}>{t('action.cancel')}</button>
                </>
              )}
              {m.kind === 'held' && (
                <>
                  <button className="btn btn--primary btn--small" onClick={() => act(() => api.retry(m.letter_id))}>{t('action.approve')}</button>
                  <button className="btn btn--ghost btn--small" onClick={() => act(() => api.cancel(m.letter_id))}>{t('action.reject')}</button>
                </>
              )}
            </div>
            </div>
          </div>
        )
      })}
    </div>
    {notice && (
      <div className="notice convo__notice" onClick={clear}>
        {notice}
      </div>
    )}
      {editing && <ContactEditor target={editing} onClose={() => setEditing(null)} onSaved={(text) => { say(text); onSaved() }} />}
    </>
  )
}

function Feed({ onCompose, pick, onPicked, teams }: { onCompose: (to?: string) => void; pick: string | null; onPicked: () => void; teams: TeamItem[] }) {
  const lang = useLang()
  const [items, setItems] = useState<Thread[]>([])
  const [closed, toggleClosed] = useKeptSet('dispatch.feed.closed')
  const [byTime, setByTime] = useState(() => {
    try {
      return localStorage.getItem('dispatch.feed.mode') === 'time'
    } catch {
      return false
    }
  })
  const setMode = (time: boolean) => {
    setByTime(time)
    try {
      localStorage.setItem('dispatch.feed.mode', time ? 'time' : 'team')
    } catch {
      /* for now only */
    }
  }
  const [selected, setSelected] = useState<string | null>(null)
  const [picked, setPicked] = useState<string | null>(null)
  const [filter, setFilter] = useState<Filter>('all')
  const [err, setErr] = useState<string | null>(null)
  // picked in the menu bar or from a notification (a dispatch): show the conversation it is
  // in, whatever the filter. Taken once: the same one picked again opens again, and coming
  // back to this page later does not.
  useEffect(() => {
    if (pick) {
      setPicked(pick)
      setFilter('all')
      onPicked()
    }
  }, [pick, onPicked])
  useEffect(() => {
    if (!picked) return
    const th = items.find((x) => x.messages.some((m) => m.dispatch_id === picked))
    if (th) {
      setSelected(th.key)
      setPicked(null)
    }
  }, [picked, items])

  const load = useCallback(async () => {
    try {
      const r = await api.threads()
      setItems(r.threads)
      setErr(null)
    } catch (e) {
      setErr(String(e))
    }
  }, [lang])
  useEffect(() => {
    load()
    const h = setInterval(load, 5000)
    const un = listen('dispatch:changed', () => load())
    return () => {
      clearInterval(h)
      un.then((f) => f())
    }
  }, [load])

  const shown = useMemo(() => items.filter((th) => passes(th, filter)), [items, filter])
  const counts = useMemo(() => ({ queued: items.filter((th) => passes(th, 'queued')).length, failed: items.filter((th) => passes(th, 'failed')).length }), [items])
  const current = shown.find((th) => th.key === selected) ?? shown[0] ?? null

  // each conversation under the first team that has both its sides (with the user on one side,
  // the team of the other); the rest under "other", and what has been quiet for a week under "earlier"
  const sections = useMemo(() => {
    const sets = teams.map((tm) => ({ tm, ids: new Set((tm.members ?? []).map(memberId)) }))
    const side = (p: Party) => (p.person || p.unknown ? null : p.id.toLowerCase())
    const now = Date.now()
    const by = new Map<string, { id: string; name: string; pic?: TeamPicture | null; rows: Thread[]; latest: number }>()
    for (const th of shown) {
      const [a, b] = [side(th.a), side(th.b)]
      const home = a || b ? sets.find(({ ids }) => (!a || ids.has(a)) && (!b || ids.has(b)))?.tm : undefined
      const g = now - stamp(th.last_at) > WEEK_MS ? { id: OLDER, name: t('feed.older') } : home ? { id: home.id, name: home.name, pic: home.avatar } : { id: OTHER, name: t('feed.other') }
      const have = by.get(g.id) ?? { ...g, rows: [], latest: 0 }
      have.rows.push(th)
      have.latest = Math.max(have.latest, stamp(th.last_at))
      by.set(g.id, have)
    }
    // the teams in the sidebar's order; then other, earlier
    const tail = [OTHER, OLDER]
    const at = (id: string) => teams.findIndex((tm) => tm.id === id)
    return [...by.values()].sort((x, y) => tail.indexOf(x.id) - tail.indexOf(y.id) || at(x.id) - at(y.id) || y.latest - x.latest)
  }, [shown, teams, lang])
  const isClosed = (id: string) => (id === OLDER ? !closed.has(id) : closed.has(id))

  const act = async (f: () => Promise<unknown>) => {
    try {
      await f()
      setErr(null)
    } catch (e) {
      setErr(String(e))
    }
    load()
  }

  return (
    <>
      <header className="bar" data-tauri-drag-region>
        <span className="bar__title" data-tauri-drag-region>{t('nav.feed')}</span>
        <span className="tabs">
          <button className="tab" data-active={filter === 'all' || undefined} onClick={() => setFilter('all')}>{t('tabs.all')}</button>
          <button className="tab" data-active={filter === 'queued' || undefined} onClick={() => setFilter('queued')}>{t('tabs.queued')} <i>{counts.queued}</i></button>
          <button className="tab" data-active={filter === 'failed' || undefined} onClick={() => setFilter('failed')}>{t('tabs.failed')} <i>{counts.failed}</i></button>
        </span>
        <span className="bar__spacer" />
        <span className="seg seg--small">
          <button data-active={!byTime || undefined} onClick={() => setMode(false)}>{t('feed.byTeam')}</button>
          <button data-active={byTime || undefined} onClick={() => setMode(true)}>{t('feed.byTime')}</button>
        </span>
      </header>
      <NeedsYou threads={items} onPick={(key) => { setFilter('all'); setSelected(key) }} act={act} />
      <BackgroundRuns />
      <div className="split">
        <div className="list tlist">
          <FirstRun />
          {err && <div className="empty">{err}</div>}
          {!err && shown.length === 0 && <div className="empty">{t('feed.empty')}</div>}
          {(byTime ? [{ id: '', name: '', rows: shown, latest: 0 }] : sections).map((sec) => (
            <div key={sec.id} className="fgroup">
              {!byTime && (
                <button className="fgroup__head" onClick={() => toggleClosed(sec.id)}>
                  <svg className="proj__chev" data-open={!isClosed(sec.id) || undefined} width="10" height="10" viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 3 7.5 6 4.5 9" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" /></svg>
                  {'pic' in sec && <TeamAvatar name={sec.name} pic={sec.pic} size={14} />}
                  <span className="fgroup__name">{sec.name}</span>
                  {sec.rows.some((th) => th.attention === 'review' || th.attention === 'held' || th.attention === 'failed') && <span className="fgroup__flag" />}
                  <span className="fgroup__count">{sec.rows.length}</span>
                </button>
              )}
              {(byTime || !isClosed(sec.id)) && sec.rows.map((th) => <ThreadRow key={th.key} th={th} selected={current?.key === th.key} onSelect={() => setSelected(th.key)} />)}
            </div>
          ))}
        </div>
        <aside className="convo">
          {current ? (
            <ThreadPane key={current.key} th={current} onCompose={onCompose} act={act} onSaved={load} />
          ) : (
            <div className="empty">{t('thread.pick')}</div>
          )}
        </aside>
      </div>
    </>
  )
}

// ---- Agents ----

function Agents({ onCompose, onOpenPage }: { onCompose: (to: string) => void; onOpenPage: (id: string) => void }) {
  const lang = useLang()
  const [sessions, setSessions] = useState<Session[]>([])
  const [tool, setTool] = useState<string>('all')
  const [query, setQuery] = useState('')
  const [results, setResults] = useState<Session[] | null>(null)
  const [editing, setEditing] = useState<EditTarget | null>(null)
  const { open, notice, clear, say } = useOpen()
  const load = useCallback(async () => {
    try {
      const r = await api.sessions(true)
      setSessions(r.sessions)
    } catch {
      /* keep the last list */
    }
  }, [lang])
  useEffect(() => {
    load()
    const h = setInterval(load, 10000)
    return () => clearInterval(h)
  }, [load])
  // the search box looks through every session with records here, whatever its age
  const search = useCallback(async (q: string) => {
    if (!q.trim()) {
      setResults(null)
      return
    }
    try {
      const r = await api.searchSessions(q)
      setResults(r.sessions)
    } catch {
      setResults([])
    }
  }, [])
  useEffect(() => {
    const h = setTimeout(() => search(query), 200)
    return () => clearTimeout(h)
  }, [query, search, lang])
  const base = results ?? sessions
  const tools = useMemo(() => Array.from(new Set(base.map((s) => s.harness))), [base])
  const shown = base.filter((s) => tool === 'all' || (tool === 'contacts' ? isContact(s) : s.harness === tool))
  // this machine first, then each paired machine under its own name
  const groups = useMemo(() => {
    const m = new Map<string, { key: string; title: string; items: Session[] }>()
    for (const s of shown) {
      const key = s.harness === 'Grok Bot' ? 'cloud' : s.host?.id ?? 'local'
      if (!m.has(key)) m.set(key, { key, title: placeOf(s) ?? t('side.local'), items: [] })
      m.get(key)!.items.push(s)
    }
    return Array.from(m.values())
  }, [shown, lang])
  return (
    <>
      <header className="bar" data-tauri-drag-region>
        <span className="bar__title" data-tauri-drag-region>{t('nav.agents')}</span>
        <span className="tabs">
          <button className="tab" data-active={tool === 'all' || undefined} onClick={() => setTool('all')}>{t('tabs.all')} <i>{base.length}</i></button>
          <button className="tab" data-active={tool === 'contacts' || undefined} title={t('agents.contactsTip')} onClick={() => setTool('contacts')}>{t('agents.contacts')} <i>{base.filter(isContact).length}</i></button>
          {tools.map((h) => (
            <button key={h} className="tab" data-active={tool === h || undefined} onClick={() => setTool(h)}>{h} <i>{base.filter((s) => s.harness === h).length}</i></button>
          ))}
        </span>
        <span className="bar__spacer" />
        <input className="input input--search" placeholder={t('agents.search')} title={t('agents.searchTip')} value={query} onChange={(e) => setQuery(e.target.value)} />
      </header>
      <div className="lines">
        {groups.map((g) => (
          <div key={g.key}>
            {groups.length > 1 && <div className="lines__group">{g.title} <i>{g.items.length}</i></div>}
            {g.items.map((s) => (
              <div
                key={s.id}
                className="line line--link"
                onClick={(e) => {
                  if ((e.target as HTMLElement).closest('button, input')) return
                  onOpenPage(addressOf(s))
                }}
              >
                <Avatar name={s.name} look={s.avatar} appName={s.app_name} />
                {(
                  <>
                    <span className="line__who" title={s.id}>
                      <span className="line__name">
                        {plain(s.name)}
                        {s.contact && s.provisional && <span className="line__prov" title={t('contact.provisional')}>≈ {s.contact}</span>}
                      </span>
                      {s.about && <span className="line__about">{s.about}</span>}
                    </span>
                    <HarnessMark harness={s.harness} size={16} />
                    <span className="line__where" title={s.cwd ?? ''}>{s.cwd_short ?? ''}</span>
                    <span className="line__presence" data-presence={s.running ? (s.status ?? 'idle') : 'offline'} title={s.running ? undefined : t('presence.offlineTip')}>
                      <span className="line__dot" />
                      {presence(s)}
                    </span>
                    <span className="line__how" data-reach={s.reach.level} title={s.reach.text}>{s.reach.text}</span>
                    <span className="line__actions">
                      <button className="btn btn--ghost btn--small btn--with-icon" title={t('action.open')} onClick={() => open(addressOf(s))}>
                        <Icon name="open" size={13} />
                        {t('action.openShort')}
                      </button>
                      <button className="btn btn--ghost btn--icon" title={t('action.message')} onClick={() => onCompose(addressOf(s))}><Icon name="write" size={14} /></button>
                      <button className="btn btn--ghost btn--icon" title={t('action.edit')} onClick={() => setEditing({ address: addressOf(s), name: s.app_name ?? s.name, contact: s.provisional ? null : s.contact, about: s.about, avatar: s.avatar })}><Icon name="edit" size={14} /></button>
                    </span>
                  </>
                )}
              </div>
            ))}
          </div>
        ))}
        {shown.length === 0 && <div className="empty">{results ? t('agents.noResults') : t('agents.empty')}</div>}
        {notice && <div className="notice" onClick={clear}>{notice}</div>}
      </div>
      {editing && (
        <ContactEditor
          target={editing}
          onClose={() => setEditing(null)}
          onSaved={(text) => {
            say(text)
            load()
            if (results) search(query)
          }}
        />
      )}
    </>
  )
}

// ---- Session page ----

/** `MM-DD HH:mm` in this machine's time; records carry UTC. */
export function localStamp(iso: string | null | undefined): string {
  if (!iso) return ''
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return ''
  const p = (n: number) => String(n).padStart(2, '0')
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`
}

/** Long text folds to a few lines with a toggle. `onWhole` hears whether all of the text is
 *  on show: it is short, or the person opened it. */
export function Clamp({ text, onWhole }: { text: string; onWhole?: (whole: boolean) => void }) {
  useLang()
  const [open, setOpen] = useState(false)
  const long = text.length > 420 || text.split('\n').length > 9
  useEffect(() => {
    onWhole?.(!long || open)
  }, [long, open, onWhole])
  return (
    <>
      <p className={`msg__text${long && !open ? ' msg__text--clamp' : ''}`}>{text}</p>
      {long && <button className="msg__more" onClick={() => setOpen(!open)}>{open ? t('msg.less') : t('msg.more')}</button>}
    </>
  )
}

/** What sending to this session does right now, in plain words: how it gets the message and
 *  what, if anything, the user has to do. `ok` it gets it at once; `auto` Dispatch opens it;
 *  `wait` it gets it when its turn ends; `you` the user has to act; `off` it cannot get it. */
function plainReach(s: Session): { tone: 'ok' | 'auto' | 'wait' | 'you' | 'off'; title: string; detail: string; todo?: string } {
  const p = s.reach.plain
  if (p) {
    const tone = ({ now: 'ok', auto: 'auto', you: 'you', turn: 'wait', speak: 'you', machine: 'wait', off: 'off' } as const)[p.kind]
    return { tone, title: p.title, detail: p.detail, todo: p.todo ?? undefined }
  }
  if (s.reach.level === 'now') return { tone: 'ok', title: t('reach2.nowTitle'), detail: t('reach2.now') }
  if (s.reach.level === 'none') return { tone: 'off', title: t('reach2.offTitle'), detail: s.reach.text }
  if (s.harness === 'Codex') return { tone: 'auto', title: t('reach2.autoTitle'), detail: t('reach2.codex') }
  // one the Claude app keeps starts no turn when opened there: someone has to type in it
  if (!s.running && s.desktop) return { tone: 'you', title: t('reach2.typeTitle'), detail: t('reach2.claudeDesktop') }
  if (!s.running) return { tone: 'auto', title: t('reach2.autoTitle'), detail: t('reach2.claudeTerminal') }
  if (s.status === 'busy' || s.status === 'running') return { tone: 'wait', title: t('reach2.turnTitle'), detail: t('reach2.turn') }
  return { tone: 'you', title: t('reach2.speakTitle'), detail: t('reach2.speak'), todo: t('reach2.speakTodo') }
}

/** The sessions this one exchanged messages with: how many each way, and the latest. */
type Tie = { key: string; name: string; harness?: string | null; host?: string | null; got: number; sent: number; last: string; dispatch: string }
function tiesOf(page: SessionPageData): Tie[] {
  const m = new Map<string, Tie>()
  const add = (key: string, name: string, harness: string | null | undefined, host: string | null | undefined, dir: 'in' | 'out', at: string, dispatch: string) => {
    const t0 = m.get(key) ?? { key, name, harness, host, got: 0, sent: 0, last: '', dispatch }
    if (dir === 'in') t0.got += 1
    else t0.sent += 1
    if (at > t0.last) {
      t0.last = at
      t0.dispatch = dispatch
    }
    m.set(key, t0)
  }
  for (const d of page.dispatches) {
    if (d.direction === 'in') add(`${d.from_host_name ?? ''}|${d.from}`, d.from_name, d.from_harness, d.from_host_name, 'in', d.created, d.dispatch_id)
    else for (const r of d.recipients) add(`${r.to_host_name ?? ''}|${r.to}`, r.to_name, r.to_harness, r.to_host_name, 'out', d.created, d.dispatch_id)
  }
  return [...m.values()].sort((a, b) => b.got + b.sent - (a.got + a.sent))
}

/** This session in the middle, the ones it wrote with around it. An arrow points at whoever got
 *  messages (both ends when they wrote both ways), the line carries how many, and pointing at a
 *  line, a picture or a row in the list shows each way and when they last wrote. */
function TieMap({ s, ties, hot, onHot, onPick }: { s: Session; ties: Tie[]; hot: string | null; onHot: (key: string | null) => void; onPick: (t: Tie) => void }) {
  const shown = ties.slice(0, 6)
  const W = 300
  const H = 176
  const cx = W / 2
  const cy = H / 2
  const R0 = 21
  const R1 = 15
  // spread around the middle, never straight above or below it, where the lines would be stubs
  const n = Math.max(shown.length, 1)
  const start = n === 1 ? 0 : -Math.PI / 2 + Math.PI / n
  const spots = shown.map((_, i) => {
    const a = start + (i * 2 * Math.PI) / n
    return { x: cx + Math.cos(a) * 118, y: cy + Math.sin(a) * 66 }
  })
  const most = Math.max(1, ...shown.map((x) => x.got + x.sent))
  const tip = shown.findIndex((x) => x.key === hot)
  return (
    <div className="tiemap" style={{ width: W, height: H + 20 }} onMouseLeave={() => onHot(null)}>
      <svg width={W} height={H} aria-hidden="true">
        <defs>
          <marker id="tie-arrow" viewBox="0 0 8 8" refX="7" refY="4" markerUnits="userSpaceOnUse" markerWidth="9" markerHeight="9" orient="auto-start-reverse">
            <path d="M0 0.5 7.5 4 0 7.5z" className="tiemap__head" />
          </marker>
          <marker id="tie-arrow-hot" viewBox="0 0 8 8" refX="7" refY="4" markerUnits="userSpaceOnUse" markerWidth="9" markerHeight="9" orient="auto-start-reverse">
            <path d="M0 0.5 7.5 4 0 7.5z" className="tiemap__head tiemap__head--hot" />
          </marker>
        </defs>
        {shown.map((x, i) => {
          const dx = spots[i].x - cx
          const dy = spots[i].y - cy
          const len = Math.hypot(dx, dy) || 1
          const ux = dx / len
          const uy = dy / len
          const on = x.key === hot
          const arrow = on ? 'url(#tie-arrow-hot)' : 'url(#tie-arrow)'
          return (
            <line
              key={x.key}
              x1={cx + ux * (R0 + 3)}
              y1={cy + uy * (R0 + 3)}
              x2={spots[i].x - ux * (R1 + 3)}
              y2={spots[i].y - uy * (R1 + 3)}
              className="tiemap__line"
              data-hot={on || undefined}
              strokeWidth={1.5 + (2.5 * (x.got + x.sent)) / most}
              markerEnd={x.sent > 0 ? arrow : undefined}
              markerStart={x.got > 0 ? arrow : undefined}
            />
          )
        })}
      </svg>
      {shown.map((x, i) => (
        <button
          key={`n${x.key}`}
          className="tiemap__count"
          data-hot={x.key === hot || undefined}
          style={{ left: (cx + spots[i].x) / 2, top: (cy + spots[i].y) / 2 }}
          onMouseEnter={() => onHot(x.key)}
          onClick={() => onPick(x)}
        >
          {x.got + x.sent}
        </button>
      ))}
      <span className="tiemap__node tiemap__node--me" style={{ left: cx, top: cy }}>
        <Avatar name={s.name} look={s.avatar} appName={s.app_name} size={R0 * 2} />
      </span>
      {shown.map((x, i) => (
        <button key={x.key} className="tiemap__node" data-hot={x.key === hot || undefined} style={{ left: spots[i].x, top: spots[i].y }} onMouseEnter={() => onHot(x.key)} onClick={() => onPick(x)}>
          <Avatar name={x.name} size={R1 * 2} />
        </button>
      ))}
      <div className="tiemap__caption" style={{ top: H }}>
        {tip >= 0 ? (
          <>
            <b>{withHost(plain(shown[tip].name), shown[tip].host)}</b>
            {' · '}
            {t('sp.tieWays', { sent: shown[tip].sent, got: shown[tip].got })}
            {' · '}
            {t('sp.tieLast', { at: shown[tip].last.slice(5) })}
          </>
        ) : (
          t('sp.tieHow')
        )}
      </div>
    </div>
  )
}

/** A day heading for the history: 今天, 昨天, else the date. */
function dayOf(at: string | null | undefined): string {
  if (!at) return ''
  const d = new Date(at)
  const today = new Date()
  const y = new Date(today.getTime() - 86400000)
  const same = (a: Date, b: Date) => a.toDateString() === b.toDateString()
  if (same(d, today)) return t('day.today')
  if (same(d, y)) return t('day.yesterday')
  return `${d.getMonth() + 1}-${String(d.getDate()).padStart(2, '0')}`
}

function hhmm(at: string | null | undefined): string {
  if (!at) return ''
  const d = new Date(at)
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}

/** Who read a session's recent questions or latest rounds, and whose it read: when, what it
 *  was handed, and the team that let it see the rounds. */
function SessionReads({ reads, onOpenPage }: { reads: NonNullable<SessionPageData['reads']>; onOpenPage: (id: string) => void }) {
  const [way, setWay] = useState<'read_it' | 'it_read'>(reads.read_it.length === 0 && reads.it_read.length > 0 ? 'it_read' : 'read_it')
  const list = reads[way]
  const other = (r: ReadEntry): ReadSide => (way === 'read_it' ? r.reader : r.target)
  const what = (r: ReadEntry) => {
    const parts = [r.level === 'rounds' ? t('sp.reads.rounds', { n: r.rounds }) : t('sp.reads.asks', { n: r.questions })]
    if (r.via === 'list') parts.push(t('sp.reads.inList'))
    if (r.team && r.team.length > 0) parts.push(t('sp.reads.team', { team: r.team.join(t('sp.reads.and')) }))
    return parts.join(' · ')
  }
  return (
    <section className="sp__card sp__reads">
      <div className="sp__histhead">
        <span className="sp__label">{t('sp.reads')}</span>
        <span className="seg seg--small">
          {(['read_it', 'it_read'] as const).map((k) => (
            <button key={k} data-active={way === k || undefined} onClick={() => setWay(k)}>
              {t(k === 'read_it' ? 'sp.reads.readIt' : 'sp.reads.itRead')} <i>{reads[k].length}</i>
            </button>
          ))}
        </span>
      </div>
      {reads.elsewhere && <p className="sp__detail">{t('sp.reads.elsewhere')}</p>}
      {list.length === 0 ? (
        <p className="sp__detail">{t(way === 'read_it' ? 'sp.reads.emptyIn' : 'sp.reads.emptyOut')}</p>
      ) : (
        <div className="sp__tielist sp__readlist">
          {list.map((r, i) => {
            const o = other(r)
            const known = o.id !== 'cli'
            return (
              <button key={`${r.at}-${i}`} className="sp__tie sp__read" disabled={!known} onClick={() => known && onOpenPage(o.host ? `${o.host}/${o.id}` : o.id)}>
                <Avatar name={o.name || '?'} size={18} />
                <span className="sp__tiename">{withHost(plain(o.name || o.id.slice(0, 8)), o.host_name)}</span>
                <span className="sp__readwhat">{what(r)}</span>
                <span className="sp__readat">{localStamp(r.at)}</span>
              </button>
            )
          })}
        </div>
      )}
    </section>
  )
}

function SessionPage({ id, teams, onTeamsChanged, onOpenTeam, onOpenPage, onCompose, onFeedPick, onBack }: { id: string; teams: TeamItem[]; onTeamsChanged: () => void; onOpenTeam: (id: string) => void; onOpenPage: (id: string) => void; onCompose: (to: string) => void; onFeedPick: (dispatchId: string) => void; onBack: () => void }) {
  const lang = useLang()
  const [page, setPage] = useState<SessionPageData | null>(null)
  const [err, setErr] = useState<string | null>(null)
  const [editing, setEditing] = useState<EditTarget | null>(null)
  const [only, setOnly] = useState<'all' | 'you' | 'dispatch'>('all')
  const [openRound, setOpenRound] = useState<number | null>(null)
  const [hotTie, setHotTie] = useState<string | null>(null)
  const { open, notice, clear } = useOpen()
  const load = useCallback(() => api.sessionPage(id).then((p) => { setPage(p); setErr(null) }).catch((e) => setErr(String(e))), [id, lang])
  useEffect(() => {
    load()
    const h = setInterval(load, 5000)
    return () => clearInterval(h)
  }, [load])
  const s = page?.session
  const background = useBackground()
  const bgRunning = s && !s.host ? background.bg.running.find((r) => r.id === s.id.toLowerCase()) : undefined
  const bgHanded = s && !s.host ? background.bg.handed.find((h) => h.id === s.id.toLowerCase()) : undefined
  const edit = () => s && setEditing({ address: addressOf(s), name: s.app_name ?? s.name, contact: s.provisional ? null : s.contact, about: s.about, avatar: s.avatar })
  const reach = s ? plainReach(s) : null
  const ties = page ? tiesOf(page) : []
  const asked = (page?.rounds ?? []).map((r, i) => ({ r, i })).filter((x) => x.r.user)
  const counts = { all: asked.length, you: asked.filter((x) => !x.r.user!.via_dispatch).length, dispatch: asked.filter((x) => x.r.user!.via_dispatch).length }
  const listed = asked.filter((x) => only === 'all' || (only === 'dispatch') === x.r.user!.via_dispatch).reverse()
  let lastDay = ''
  return (
    <>
      <header className="bar" data-tauri-drag-region>
        <button className="btn btn--ghost btn--small" onClick={onBack}>‹ {t('session.back')}</button>
        <span className="bar__title" data-tauri-drag-region>{s ? plain(s.name) : ''}</span>
        <span className="bar__spacer" />
        {s && <button className="btn btn--primary" onClick={() => onCompose(addressOf(s))}>{t('action.message')}</button>}
      </header>
      {err && <div className="empty">{err}</div>}
      {s && page && reach && (
        <div className="sp">
          <section className="sp__card sp__idcard">
            <div className="sp__id">
              <button className="sp__face" title={t('action.edit')} onClick={edit}>
                <Avatar name={s.name} look={s.avatar} appName={s.app_name} size={48} harness={s.harness} />
              </button>
              <div className="sp__who">
                <button className="sp__name" onClick={edit}>
                  {plain(s.name)}
                  <Icon name="edit" size={13} />
                </button>
                <button className="sp__about" data-empty={!s.about || undefined} onClick={edit}>{s.about || t('sp.addAbout')}</button>
                <div className="sp__chips">
                  <SessionTeams s={s} teams={teams} onChanged={onTeamsChanged} onOpenTeam={onOpenTeam} />
                  <span className="sp__chip">{s.harness} · {placeOf(s) ?? t('side.local')}</span>
                  {s.cwd_short && <span className="sp__chip sp__chip--path" title={s.cwd ?? ''}>{s.cwd_short}</span>}
                </div>
                {!s.host && (
                  <div className="sp__share">
                    <span className="sp__sharelabel">{t('share.label')}</span>
                    <span className="seg seg--small">
                      {(['none', 'basic', 'asks', 'rounds'] as const).map((l) => (
                        <button key={l} data-active={(s.share ?? 'basic') === l || undefined} title={t(`share.tip.${l}` as const)} onClick={() => api.shareSet(s.id, l).then(load)}>
                          {t(`share.${l}` as const)}
                        </button>
                      ))}
                    </span>
                  </div>
                )}
                {!s.host && s.harness === 'Grok Bot' && !page.share_grok && <p className="sp__detail sp__grokoff">{t('share.grokOff')}</p>}
              </div>
              <button className="btn btn--small btn--with-icon" onClick={() => open(addressOf(s))}>
                <Icon name="open" size={13} />
                {t('action.open')}
              </button>
            </div>
            <div className="sp__reach" data-tone={reach.tone}>
              <span className="sp__dot" />
              <div className="sp__reachtext">
                <div className="sp__label">{t('sp.ifSent')}</div>
                <div className="sp__state">{reach.title}</div>
                <p className="sp__detail">{reach.detail}</p>
                {reach.todo && <p className="sp__todo">{reach.todo}</p>}
                {bgRunning && (
                  <p className="sp__todo sp__bg">
                    <span>{t('sp.bgRunning')}</span>
                    <button className="btn btn--primary btn--small" disabled={background.busy === bgRunning.id || bgRunning.stopping} onClick={() => background.handBack(bgRunning.id)}>
                      {background.busy === bgRunning.id || bgRunning.stopping ? t('bg.stopping') : t('bg.handBack')}
                    </button>
                  </p>
                )}
                {!bgRunning && bgHanded && (
                  <p className="sp__todo sp__bg">
                    <span>{t('sp.bgHanded')}</span>
                    <button className="btn btn--small" onClick={() => background.resume(bgHanded.id)}>{t('bg.resume')}</button>
                  </p>
                )}
                {background.said && (bgRunning || bgHanded) && <p className="sp__detail">{background.said}</p>}
              </div>
              <div className="sp__reachside">
                <span className="sp__seen">{presence(s)}{s.last_active ? ` · ${t('sp.lastActive')} ${localStamp(new Date(s.last_active).toISOString())}` : ''}</span>
                {(reach.tone === 'auto' || reach.tone === 'you') && (
                  <button className="btn btn--small btn--with-icon" onClick={() => open(addressOf(s))}>
                    <Icon name="open" size={13} />
                    {t('sp.wake')}
                  </button>
                )}
              </div>
            </div>
          </section>

          <section className="sp__card sp__ties">
            <div className="sp__label">{t('sp.ties')}</div>
            {ties.length === 0 ? (
              <p className="sp__detail">{t('sp.noTies')}</p>
            ) : (
              <div className="sp__tiesbody">
                <TieMap s={s} ties={ties} hot={hotTie} onHot={setHotTie} onPick={(x) => onFeedPick(x.dispatch)} />
                <div className="sp__tielist" onMouseLeave={() => setHotTie(null)}>
                  {ties.map((x) => (
                    <button key={x.key} className="sp__tie" data-hot={x.key === hotTie || undefined} onMouseEnter={() => setHotTie(x.key)} onClick={() => onFeedPick(x.dispatch)}>
                      <Avatar name={x.name} size={18} />
                      <span className="sp__tiename">{withHost(plain(x.name), x.host)}</span>
                      <span className="sp__tiecount">{x.sent > 0 && <span title={t('sp.sentTip')}>→ {x.sent}</span>}{x.got > 0 && <span title={t('sp.gotTip')}>← {x.got}</span>}</span>
                    </button>
                  ))}
                </div>
              </div>
            )}
          </section>

          {page.reads && <SessionReads key={id} reads={page.reads} onOpenPage={onOpenPage} />}

          <section className="sp__card sp__history">
            <div className="sp__histhead">
              <span className="sp__label">{t('sp.history')}</span>
              <span className="seg seg--small">
                {(['all', 'you', 'dispatch'] as const).map((k) => (
                  <button key={k} data-active={only === k || undefined} onClick={() => setOnly(k)}>
                    {t(`sp.only.${k}` as const)} <i>{counts[k]}</i>
                  </button>
                ))}
              </span>
            </div>
            {!page.transcript_available && <p className="sp__detail">{t('session.noTranscript')}</p>}
            {page.transcript_available && listed.length === 0 && <p className="sp__detail">{t('session.emptyTranscript')}</p>}
            <div className="sp__asks">
              {listed.map(({ r, i }) => {
                const u = r.user!
                const day = dayOf(u.at)
                const head = day !== lastDay ? day : null
                lastDay = day
                const isOpen = openRound === i
                return (
                  <div key={i}>
                    {head && <div className="sp__day">{head}</div>}
                    <div className="askblock" data-open={isOpen || undefined}>
                    <button className="ask" data-dispatch={u.via_dispatch || undefined} data-open={isOpen || undefined} onClick={() => setOpenRound(isOpen ? null : i)}>
                      <span className="ask__time">{hhmm(u.at)}</span>
                      <span className="ask__who">
                        {u.via_dispatch ? <Avatar name={u.from_agent ?? '?'} size={18} /> : <span className="ask__you">{t('sp.you')}</span>}
                      </span>
                      <span className="ask__body">
                        {u.via_dispatch && <span className="ask__from">{t('sp.viaDispatch', { from: u.from_agent ?? '?' })}</span>}
                        <span className="ask__text">{isOpen ? u.text.trim() : firstLine(u.text)}</span>
                      </span>
                      <svg className="ask__chev" width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 3 7.5 6 4.5 9" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" /></svg>
                    </button>
                    {isOpen && (
                      <div className="ask ask--answer">
                        <span className="ask__time" />
                        <span className="ask__who">
                          <Avatar name={s.name} look={s.avatar} appName={s.app_name} size={18} />
                        </span>
                        <span className="ask__body">
                          <span className="ask__from ask__from--answer">{t('sp.answer')}</span>
                          {r.replies.length === 0 ? <span className="ask__text ask__text--faint">{t('round.pending')}</span> : <Clamp text={r.replies.map((x) => x.text).join('\n\n')} />}
                        </span>
                        <span />
                      </div>
                    )}
                    </div>
                  </div>
                )
              })}
            </div>
          </section>
          {notice && <div className="notice" onClick={clear}>{notice}</div>}
        </div>
      )}
      {editing && <ContactEditor target={editing} onClose={() => setEditing(null)} onSaved={() => load()} />}
    </>
  )
}

// ---- Compose ----

const URGENCIES = ['normal', 'urgent'] as const
const DEADLINES = ['default', '30m', '2h', '1d'] as const

function reasonText(c: Session): string {
  if (c.reason === 'host') return t('reason.host', { host: c.host?.name ?? '' })
  if (c.reason === 'name') return t('reason.name')
  if (c.reason === 'cwd') return t('reason.cwd', { cwd: c.cwd_short ?? '' })
  if (c.reason === 'id') return t('reason.id')
  if (c.reason === 'asked') return t('reason.asked')
  return t('reason.title')
}

function Compose({ presetTo, onSent }: { presetTo?: string; onSent: () => void }) {
  useLang()
  const [query, setQuery] = useState('')
  const [cands, setCands] = useState<Session[]>([])
  const [to, setTo] = useState<Session[]>([])
  const [text, setText] = useState('')
  const [urgency, setUrgency] = useState<(typeof URGENCIES)[number]>('normal')
  const [deadline, setDeadline] = useState<(typeof DEADLINES)[number]>('default')
  const [result, setResult] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (!presetTo) return
    api.find(presetTo).then((r) => {
      const hit = r.candidates.find((c) => c.id === presetTo || addressOf(c) === presetTo) ?? r.candidates[0]
      if (hit) setTo([hit])
    })
  }, [presetTo])
  useEffect(() => {
    if (query.trim().length < 1) {
      setCands([])
      return
    }
    const h = setTimeout(() => api.find(query).then((r) => setCands(r.candidates.filter((c) => !to.some((x) => x.id === c.id)))), 150)
    return () => clearTimeout(h)
  }, [query, to])

  const submit = async () => {
    if (to.length === 0 || !text.trim()) return
    setBusy(true)
    try {
      const r = await api.send(to.map(addressOf), text, urgency, deadline === 'default' ? undefined : deadline)
      setResult(r.recipients.map((x) => `${x.to.address ?? x.to.name}: ${x.detail}`).join('\n'))
      setText('')
      setTimeout(onSent, 1200)
    } catch (e) {
      setResult(String(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <header className="bar" data-tauri-drag-region>
        <span className="bar__title" data-tauri-drag-region>{t('nav.compose')}</span>
      </header>
      <div className="form">
        <label className="label">{t('compose.to')}</label>
        <div className="to">
          {to.map((x) => (
            <span key={x.id} className="to__chip">
              {x.address}
              <button onClick={() => setTo(to.filter((y) => y.id !== x.id))}>×</button>
            </span>
          ))}
          <input className="to__input" placeholder={to.length ? t('compose.addMore') : t('compose.toPlaceholder')} value={query} onChange={(e) => setQuery(e.target.value)} />
        </div>
        {cands.length > 0 && (
          <div className="picker">
            {cands.map((c) => (
              <div key={c.id} className="cand" onClick={() => { setTo([...to, c]); setQuery(''); setCands([]) }}>
                <Avatar name={c.name} size={22} />
                <div className="cand__who">
                  <div className="cand__line">
                    <span className="cand__name">{c.address}</span>
                    <HarnessMark harness={c.harness} />
                    <span className="cand__presence">{presence(c)}</span>
                  </div>
                  <span className="cand__reason">{reasonText(c)} · {c.reach.text}</span>
                  {c.lately && c.lately.length > 0 && <span className="cand__lately" title={c.lately.join('\n')}>{t('picker.lately')}{c.lately[c.lately.length - 1]}</span>}
                </div>
              </div>
            ))}
            <div className="picker__hint">{t('picker.hint')}</div>
          </div>
        )}
        <label className="label">{t('compose.body')}</label>
        <textarea className="body" rows={6} placeholder={t('compose.bodyPlaceholder')} value={text} onChange={(e) => setText(e.target.value)} />
        <div className="form__row">
          <span className="label">{t('compose.urgency')}</span>
          <span className="seg" title={t('compose.urgencyHint')}>
            {URGENCIES.map((u) => (
              <button key={u} data-active={urgency === u || undefined} onClick={() => setUrgency(u)}>{t(`urgency.${u}` as const)}</button>
            ))}
          </span>
          <span className="label">{t('compose.deadline')}</span>
          <span className="seg" title={t('compose.deadlineHint')}>
            {DEADLINES.map((d) => (
              <button key={d} data-active={deadline === d || undefined} onClick={() => setDeadline(d)}>{t(`deadline.${d}` as const)}</button>
            ))}
          </span>
        </div>
        <div className="form__actions">
          <button className="btn btn--primary" disabled={busy || to.length === 0 || !text.trim()} onClick={submit}>{t('compose.send')}</button>
        </div>
        {result && <pre className="result">{result}</pre>}
      </div>
    </>
  )
}

// ---- Settings ----

const LANGS: { key: Lang; label: string }[] = [
  { key: 'zh', label: '中文' },
  { key: 'en', label: 'English' },
]

function Peers() {
  const lang = useLang()
  const [ov, setOv] = useState<PeerOverview | null>(null)
  const [msg, setMsg] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [renaming, setRenaming] = useState<string | null>(null)
  const [pairing, setPairing] = useState<string | null>(null)
  const [code, setCode] = useState('')
  const [manual, setManual] = useState('')
  const [manualCode, setManualCode] = useState('')
  const [link, setLink] = useState('')
  const [shown, setShown] = useState<{ code: string; until: number } | null>(null)
  const [linkShown, setLinkShown] = useState<{ link: string; until: number } | null>(null)
  const [copied, setCopied] = useState(false)
  const [relay, setRelay] = useState<string | null>(null)
  const [now, setNow] = useState(Date.now())
  const [adding, setAdding] = useState<boolean | null>(null)
  const [where, setWhere] = useState<'near' | 'far'>('near')
  const [detail, setDetail] = useState<string | null>(null)
  const load = useCallback(() => api.peersOverview().then(setOv).catch((e) => setMsg(String(e))), [])
  useEffect(() => {
    load()
    const h = setInterval(load, 10000)
    return () => clearInterval(h)
  }, [load, lang])
  useEffect(() => {
    const h = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(h)
  }, [])
  const run = async (f: () => Promise<unknown>) => {
    setBusy(true)
    try {
      await f()
    } catch (e) {
      setMsg(String(e))
    } finally {
      setBusy(false)
      load()
    }
  }
  const showCode = () =>
    run(async () => {
      const r = await api.peerCode()
      setShown({ code: r.code, until: Date.now() + r.seconds_left * 1000 })
      setMsg(null)
    })
  const makeLink = () =>
    run(async () => {
      const r = await api.peerLink()
      setLinkShown({ link: r.link, until: Date.now() + r.seconds_left * 1000 })
      setCopied(false)
      setMsg(null)
    })
  const copyLink = async () => {
    if (!linkShown) return
    try {
      await navigator.clipboard.writeText(linkShown.link)
      setCopied(true)
    } catch (e) {
      setMsg(String(e))
    }
  }
  const pair = (target: string, c: string | null) =>
    run(async () => {
      const p = await api.peerPair(target, c)
      setMsg(p.verified ? t('peers.pairedWith', { name: p.name }) : t('peers.pairedUnconfirmed', { name: p.name, fp: p.fingerprint }))
      setPairing(null)
      setCode('')
      setManual('')
      setManualCode('')
      setLink('')
      setAdding(false)
    })
  const left = shown ? Math.max(0, Math.round((shown.until - now) / 1000)) : 0
  const linkLeft = linkShown ? Math.max(0, Math.round((linkShown.until - now) / 1000)) : 0
  const addrOf = (s: { addrs: string[]; port: number }) => `${s.addrs.find((a) => !a.includes(':')) ?? s.addrs[0] ?? ''}:${s.port}`
  const peers = ov?.peers ?? []
  const seen = ov?.seen ?? []
  // nothing paired yet: the guide is the page
  const guide = adding ?? (ov !== null && peers.length === 0)
  return (
    <>
      <div className="section-head">
        <div className="section-head__title">{t('settings.peers')}</div>
        <div className="section-head__sub">{t('peers.intro')}</div>
      </div>
      <div className="card">
        <div className="host">
          <div className="host__who">
            {renaming !== null ? (
              <span className="inline">
                <input className="input" value={renaming} onChange={(e) => setRenaming(e.target.value)} autoFocus />
                <button className="btn btn--small" disabled={busy || !renaming.trim()} onClick={() => run(async () => { await api.peerSetName(renaming); setRenaming(null) })}>{t('peers.save')}</button>
                <button className="btn btn--ghost btn--small" onClick={() => setRenaming(null)}>{t('action.cancel')}</button>
              </span>
            ) : (
              <span className="host__name">{t('peers.me', { name: ov?.me.name ?? '' })}</span>
            )}
            <span className="host__found host__found--wrap">{ov?.me.listening ? t('peers.meSub') : t('peers.notListening')}</span>
          </div>
          {renaming === null && <button className="btn btn--ghost btn--small" disabled={busy} onClick={() => setRenaming(ov?.me.name ?? '')}>{t('peers.rename')}</button>}
        </div>
        {peers.some((p) => p.blocked) && (
          <div className="host host--code">
            <span className="host__found host__found--wrap">{t('peers.blocked')}</span>
            <button className="btn btn--small" onClick={() => run(api.openLocalNetworkSettings)}>{t('peers.openPrivacy')}</button>
          </div>
        )}
        {peers.map((p) => (
          <div key={p.id} className="peer" data-open={detail === p.id || undefined}>
            <button className="peer__head" onClick={() => setDetail(detail === p.id ? null : p.id)}>
              <span className="presence" data-on={p.online || undefined} />
              <span className="peer__name">{p.name}</span>
              <span className="peer__state">
                {p.online ? (p.link ? t(`peers.link.${p.link}` as const) : t('peers.online')) : t('peers.offline')}
                {!p.verified && ` · ${t('peers.needsConfirm')}`}
              </span>
              <svg className="setup__chev" width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 3 7.5 6 4.5 9" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" /></svg>
            </button>
            {(detail === p.id || !p.verified) && (
              <div className="peer__body">
                {!p.online && p.problem && <div className="peer__line">{p.problem}</div>}
                {p.superseded && <div className="peer__line">{t('peers.superseded')}</div>}
                <div className="peer__line">
                  <span className="fp">{t('peers.fingerprint', { fp: p.fingerprint })}</span>
                  {' · '}
                  {p.verified ? t('peers.confirmed') : t('peers.unconfirmed')}
                  {!p.verified && <button className="btn btn--primary btn--small" disabled={busy} onClick={() => run(async () => { const r = await api.peerVerify(p.id); setMsg(t('peers.pairedWith', { name: r.name })) })}>{t('peers.confirm')}</button>}
                </div>
                <div className="peer__line">
                  <span>{t('peers.rule')}</span>
                  <span className="seg seg--small">
                    {(['all', 'contacts', 'ask'] as const).map((r) => (
                      <button key={r} data-active={p.rule === r || undefined} onClick={() => run(() => api.peerRule(p.id, r))}>{t(`peers.rule.${r}` as const)}</button>
                    ))}
                  </span>
                </div>
                <div className="peer__line peer__line--faint">
                  <span>{p.address ?? (p.seen ? addrOf(p.seen) : t('peers.pairedAt', { t: p.paired_at }))}</span>
                  <button className="btn btn--ghost btn--small btn--danger" disabled={busy} onClick={() => run(() => api.peerRemove(p.id))}>{t('peers.remove')}</button>
                </div>
              </div>
            )}
          </div>
        ))}
        {!guide && (
          <div className="host">
            <div className="host__who">
              <span className="host__found host__found--wrap">{t('peers.many')}</span>
            </div>
            <button className="btn btn--primary btn--small" onClick={() => setAdding(true)}>{t('peers.add')}</button>
          </div>
        )}
      </div>

      {guide && (
        <div className="card setup" data-open>
          <div className="setup__head setup__head--plain">
            <span className="setup__name">{t('peers.add')}</span>
            <span className="seg seg--small setup__where">
              <button data-active={where === 'near' || undefined} onClick={() => setWhere('near')}>{t('peers.near')}</button>
              <button data-active={where === 'far' || undefined} onClick={() => setWhere('far')}>{t('peers.far')}</button>
            </span>
            {peers.length > 0 && <button className="btn btn--ghost btn--small" onClick={() => setAdding(false)}>{t('action.cancel')}</button>}
          </div>
          <div className="setup__steps">
            {where === 'near' ? (
              <>
                <Step n={1} done={false} title={t('peers.near1')} sub={t('peers.near1Sub')} />
                <Step n={2} done={false} title={t('peers.near2')} sub={seen.length === 0 ? t('peers.noneSeen') : undefined}>
                  {seen.map((s) => (
                    <div key={s.id} className="found">
                      <span className="found__name">{s.name || s.id.slice(0, 8)}</span>
                      {pairing === s.id ? (
                        <span className="inline">
                          <input className="input input--code" placeholder={t('peers.codePlaceholder')} value={code} onChange={(e) => setCode(e.target.value)} autoFocus />
                          <button className="btn btn--primary btn--small" disabled={busy || code.replace(/\s/g, '').length !== 6} onClick={() => pair(addrOf(s), code.replace(/\s/g, ''))}>{t('peers.pair')}</button>
                          <button className="btn btn--ghost btn--small" onClick={() => setPairing(null)}>{t('action.cancel')}</button>
                        </span>
                      ) : (
                        <button className="btn btn--primary btn--small" disabled={busy} onClick={() => { setPairing(s.id); setCode('') }}>{t('peers.pair')}</button>
                      )}
                    </div>
                  ))}
                  {seen.length === 0 && (
                    <div className="step__act">
                      <button className="btn btn--small" disabled={busy} onClick={() => run(api.peerScan)}>{t('peers.scan')}</button>
                    </div>
                  )}
                </Step>
                <Step n={3} done={false} title={t('peers.near3')} sub={t('peers.near3Sub')} />
                <div className="step step--aside">
                  <div className="step__body">
                    <div className="step__sub">{t('peers.otherWay')}</div>
                    {shown && left > 0 ? (
                      <div className="showcode">
                        <span className="code">{shown.code}</span>
                        <span className="step__sub">{t('peers.codeShown', { s: left })}</span>
                      </div>
                    ) : (
                      <div className="step__act">
                        <button className="btn btn--small" disabled={busy || !ov?.me.listening} onClick={showCode}>{t('peers.showCode')}</button>
                      </div>
                    )}
                  </div>
                </div>
              </>
            ) : (
              <>
                <Step n={1} done={!!ov?.internet} title={t('peers.far1')} sub={t('peers.far1Sub')}>
                  <div className="step__act">
                    <button className="btn btn--primary btn--small" disabled={busy} onClick={() => run(() => api.setPeerInternet(true))}>{t('peers.far1On')}</button>
                  </div>
                </Step>
                <Step n={2} done={false} title={t('peers.far2')} sub={t('peers.far2Sub')}>
                  {linkShown && linkLeft > 0 ? (
                    <>
                      <div className="copy">
                        <code className="copy__text">{linkShown.link}</code>
                        <button className="btn btn--primary btn--small" onClick={copyLink}>{copied ? t('peers.copied') : t('peers.copy')}</button>
                      </div>
                      <div className="step__sub">{t('peers.linkShown', { s: linkLeft })}</div>
                    </>
                  ) : (
                    <div className="step__act">
                      <button className="btn btn--small" disabled={busy || !ov?.internet || !ov?.me.internet_listening} onClick={makeLink}>{t('peers.makeLink')}</button>
                      {ov?.internet && !ov?.me.internet_listening && <span className="step__sub">{t('peers.restartFirst')}</span>}
                    </div>
                  )}
                </Step>
                <Step n={3} done={false} title={t('peers.far3')} sub={t('peers.far3Sub')}>
                  <div className="found">
                    <input className="input input--wide" placeholder={t('peers.linkPlaceholder')} value={link} onChange={(e) => setLink(e.target.value)} />
                    <button className="btn btn--small" disabled={busy || !link.trim().startsWith('dispatch-pair:')} onClick={() => pair(link.trim(), null)}>{t('peers.pair')}</button>
                  </div>
                </Step>
              </>
            )}
          </div>
        </div>
      )}

      <More label={t('peers.advanced')}>
        <div className="card">
          <div className="host">
            <div className="host__who">
              <span className="host__name">{t('peers.internet')}</span>
              <span className="host__found host__found--wrap">{t('peers.internetSub')}</span>
            </div>
            <span className="seg">
              <button data-active={ov?.internet || undefined} onClick={() => run(() => api.setPeerInternet(true))}>{t('settings.notifyOn')}</button>
              <button data-active={!ov?.internet || undefined} onClick={() => run(() => api.setPeerInternet(false))}>{t('settings.notifyOff')}</button>
            </span>
          </div>
          <div className="host">
            <div className="host__who">
              <span className="host__name">{t('peers.manual')}</span>
              <span className="host__found host__found--wrap">{t('peers.manualSub')}</span>
            </div>
            <span className="inline">
              <input className="input" placeholder={t('peers.manualTarget')} value={manual} onChange={(e) => setManual(e.target.value)} />
              <input className="input input--code" placeholder={t('peers.codePlaceholder')} value={manualCode} onChange={(e) => setManualCode(e.target.value)} />
              <button className="btn btn--small" disabled={busy || !manual.trim() || manualCode.replace(/\s/g, '').length !== 6} onClick={() => pair(manual.trim(), manualCode.replace(/\s/g, ''))}>{t('peers.pair')}</button>
            </span>
          </div>
          <div className="host">
            <div className="host__who">
              <span className="host__name">{t('peers.relay')}</span>
              <span className="host__found host__found--wrap">{t('peers.relaySub')}</span>
            </div>
            <span className="inline">
              <input className="input input--relay" placeholder={t('peers.relayDefault')} value={relay ?? ov?.relay ?? ''} onChange={(e) => setRelay(e.target.value)} />
              <button className="btn btn--small" disabled={busy || relay === null} onClick={() => run(async () => { await api.setPeerRelay(relay?.trim() ? relay.trim() : null); setRelay(null) })}>{t('peers.relaySave')}</button>
            </span>
          </div>
          {ov?.me.listening && (
            <div className="host">
              <div className="host__who">
                <span className="host__found host__found--wrap">{t('peers.listening', { p: ov.me.listening })}</span>
              </div>
            </div>
          )}
        </div>
      </More>
      {msg && <div className="notice" onClick={() => setMsg(null)}>{msg}</div>}
    </>
  )
}

type SettingsTab = 'agents' | 'peers' | 'rules' | 'general'

type RuleOpt<V> = { v: V; label: string }

/** The user's rules between kinds of sessions, by machine and by harness: each says from whom
 *  to whom, and any of four things; what it leaves alone is decided as without it. */
function Rules() {
  useLang()
  const [rules, setRules] = useState<PermRule[] | null>(null)
  const [peers, setPeers] = useState<{ id: string; name: string }[]>([])
  const [busy, setBusy] = useState(false)
  const [note, setNote] = useState<{ ok: boolean; text: string } | null>(null)
  useEffect(() => {
    api
      .rules()
      .then((r) => {
        setRules(r.rules)
        setPeers(r.peers)
      })
      .catch((e) => setNote({ ok: false, text: String(e) }))
  }, [])
  const elsewhere = (s: RuleSide) => !!s.machine && s.machine !== 'here'
  const decides = (r: PermRule) => r.review !== undefined || r.wake !== undefined || r.read !== undefined || r.word !== undefined
  const save = async (next: PermRule[]) => {
    if (busy) return
    setRules(next)
    setBusy(true)
    try {
      // a new rule that decides nothing yet stays here until it does
      const kept = await api.setRules(next.filter(decides))
      setRules(next.map((r) => kept.find((k) => k.id === r.id) ?? r))
      setNote({ ok: true, text: t('rules.saved') })
    } catch (e) {
      setNote({ ok: false, text: String(e) })
    }
    setBusy(false)
  }
  // what this machine cannot decide is not kept, here as in the store: review is decided where a
  // message is sent, the other three where its session is
  const tidy = (r: PermRule): PermRule => {
    const x = { ...r }
    if (elsewhere(x.from)) delete x.review
    if (elsewhere(x.to)) {
      delete x.wake
      delete x.read
      delete x.word
    }
    return x
  }
  const change = (id: string, f: (r: PermRule) => PermRule) => rules && save(rules.map((r) => (r.id === id ? tidy(f(r)) : r)))
  const add = () => rules && setRules([...rules, { id: `r-${Math.random().toString(36).slice(2, 12)}`, from: {}, to: {} }])
  const remove = (id: string) => rules && save(rules.filter((r) => r.id !== id))
  const machines: RuleOpt<string | undefined>[] = [
    { v: undefined, label: t('rules.machine.any') },
    { v: 'here', label: t('rules.machine.here') },
    ...(peers.length > 0 ? [{ v: 'elsewhere', label: t('rules.machine.elsewhere') }] : []),
    ...peers.map((p) => ({ v: p.id, label: p.name })),
  ]
  const harnesses: RuleOpt<RuleSide['harness']>[] = [
    { v: undefined, label: t('rules.harness.any') },
    { v: 'claude', label: 'Claude' },
    { v: 'codex', label: 'Codex' },
    { v: 'grok', label: 'Grok Bot' },
    { v: 'antigravity', label: 'Antigravity' },
  ]
  const seg = <V,>(value: V, options: RuleOpt<V>[], pick: (v: V) => void, off?: boolean) => (
    <span className="seg seg--small">
      {options.map((o) => (
        <button key={String(o.v)} data-active={value === o.v || undefined} disabled={busy || off} onClick={() => value !== o.v && pick(o.v)}>{o.label}</button>
      ))}
    </span>
  )
  const inherit = t('rules.inherit')
  return (
    <div className="rules">
      <div className="teams__note rules__intro">{t('rules.intro')}</div>
      {rules?.length === 0 && <div className="card"><div className="host"><span className="host__found host__found--wrap">{t('rules.empty')}</span></div></div>}
      {rules?.map((r) => {
        const fromAway = elsewhere(r.from)
        const toAway = elsewhere(r.to)
        const rows: { key: string; name: string; sub: string; body: ReactNode }[] = [
          {
            key: 'review',
            name: t('rules.review'),
            sub: fromAway ? t('rules.review.elsewhere') : t('rules.review.sub'),
            body: seg(r.review, [{ v: undefined, label: inherit }, { v: 'off', label: t('rules.review.off') }, { v: 'new', label: t('rules.review.new') }, { v: 'all', label: t('rules.review.all') }] as RuleOpt<PermRule['review']>[], (v) => change(r.id, (x) => ({ ...x, review: v })), fromAway),
          },
          {
            key: 'wake',
            name: t('rules.wake'),
            sub: toAway ? t('rules.to.elsewhere') : t('rules.wake.sub'),
            body: seg(r.wake, [{ v: undefined, label: inherit }, { v: true, label: t('rules.wake.on') }, { v: false, label: t('rules.wake.off') }] as RuleOpt<boolean | undefined>[], (v) => change(r.id, (x) => ({ ...x, wake: v })), toAway),
          },
          {
            key: 'read',
            name: t('rules.read'),
            sub: toAway ? t('rules.to.elsewhere') : t('rules.read.sub'),
            body: seg(r.read, [{ v: undefined, label: inherit }, { v: 'none', label: t('rules.read.none') }, { v: 'basic', label: t('rules.read.basic') }, { v: 'asks', label: t('rules.read.asks') }, { v: 'rounds', label: t('rules.read.rounds') }] as RuleOpt<PermRule['read']>[], (v) => change(r.id, (x) => ({ ...x, read: v })), toAway),
          },
          {
            key: 'word',
            name: t('rules.word'),
            sub: toAway ? t('rules.to.elsewhere') : t('rules.word.sub'),
            body: seg(r.word, [{ v: undefined, label: inherit }, { v: 'reviewed', label: t('rules.word.reviewed') }, { v: 'trusted', label: t('rules.word.trusted') }, { v: 'never', label: t('rules.word.never') }] as RuleOpt<PermRule['word']>[], (v) => change(r.id, (x) => ({ ...x, word: v })), toAway),
          },
        ]
        const side = (label: string, s: RuleSide, put: (s: RuleSide) => void) => (
          <div className="rules__line">
            <span className="rules__label">{label}</span>
            <span className="rules__segs">
              {seg(s.machine, machines, (v) => put({ ...s, machine: v }))}
              {seg(s.harness, harnesses, (v) => put({ ...s, harness: v }))}
            </span>
          </div>
        )
        return (
          <div key={r.id} className="card rules__rule">
            <div className="host rules__who">
              <div className="rules__sides">
                {side(t('rules.from'), r.from, (s) => change(r.id, (x) => ({ ...x, from: s })))}
                {side(t('rules.to'), r.to, (s) => change(r.id, (x) => ({ ...x, to: s })))}
              </div>
              <button className="btn btn--small" disabled={busy} onClick={() => remove(r.id)}>{t('rules.remove')}</button>
            </div>
            {rows.map((row) => (
              <div key={row.key} className="host">
                <div className="host__who">
                  <span className="host__name">{row.name}</span>
                  <span className="host__found host__found--wrap">{row.sub}</span>
                </div>
                {row.body}
              </div>
            ))}
          </div>
        )
      })}
      {rules && (
        <div className="rules__foot">
          <button className="btn btn--small" disabled={busy} onClick={add}>{t('rules.add')}</button>
          {note && <span className="tp__saved" data-err={!note.ok || undefined}>{note.text}</span>}
        </div>
      )}
    </div>
  )
}

function Settings({ tab0, onWelcome }: { tab0?: SettingsTab; onWelcome: () => void }) {
  const lang = useLang()
  const [tab, setTab] = useState<SettingsTab>(tab0 ?? 'agents')
  useEffect(() => {
    if (tab0) setTab(tab0)
  }, [tab0])
  const [st, setSt] = useState<SetupStatus | null>(null)
  const [msg, setMsg] = useState<string | null>(null)
  const [upd, setUpd] = useState<UpdateCheck | null>(null)
  const [ups, setUps] = useState<UpdateStatus | null>(null)
  useEffect(() => {
    const load = () => api.updateStatus().then(setUps).catch(() => {})
    load()
    const un = listen('update:changed', load)
    const h = setInterval(load, 15000)
    return () => {
      clearInterval(h)
      un.then((f) => f())
    }
  }, [])
  const [busy, setBusy] = useState<string | null>(null)
  const load = useCallback(() => api.setupStatus().then((s) => {
    setSt(s)
    if (s.cli_sync_error) setMsg(s.cli_sync_error)
  }).catch((e) => setMsg(String(e))), [])
  useEffect(() => {
    load()
  }, [load])
  const run = async (what: string, f: () => Promise<string | void>, say?: string) => {
    setBusy(what)
    try {
      const r = await f()
      setMsg(say ?? (typeof r === 'string' ? r : null))
      await load()
    } catch (e) {
      setMsg(String(e))
    } finally {
      setBusy(null)
    }
  }
  const check = () => run('check', async () => { setUpd(await api.updateCheck()); setUps(await api.updateStatus()) })
  // what to say about updates: what was done in the background first, then what a check found
  const updateLine = (): string => {
    if (ups?.installed) return t('upd.installed', { v: ups.installed })
    if (ups?.ready) return t('upd.ready', { v: ups.ready })
    if (upd?.available) return `${t('settings.updateAvailable', { v: upd.version ?? '' })}${upd.notes ? `: ${upd.notes}` : ''}`
    if (ups?.available) return t('settings.updateAvailable', { v: ups.available.version })
    if (upd) return t('settings.upToDate')
    if (ups?.checked_at) return t('upd.checked', { at: localStamp(new Date(ups.checked_at).toISOString()) })
    return t('settings.updateIdle')
  }
  const restartable = !!(ups?.installed || ups?.ready || upd?.available || ups?.available)
  const ticked = (key: string) => !!st?.setup_done?.includes(key)
  const tick = (key: string) => (done: boolean) => run(key, async () => { await api.setupMark(key, done) })
  const plugin = (harness: 'claude' | 'codex') => run(`plugin-${harness}`, async () => { await api.installPlugin(harness) }, t(harness === 'claude' ? 'setup.claudePluginDone' : 'setup.codexPluginDone'))
  const left = (n: number) => t('setup.left', { n })
  // Claude Code
  const claudeLeft = [st?.hook_installed, st?.claude_plugin].filter((x) => !x).length
  // Codex
  const codexLeft = [st?.codex_mcp].filter((x) => !x).length
  // Grok Bot: receiving needs the app and its sign-in; sending needs two things only the user can see
  const grokIn = !!st?.grok_app && !!st?.grok_signed_in
  const grokOutLeft = [ticked('grok_computer'), ticked('grok_skill')].filter((x) => !x).length
  const grokLeft = [st?.grok_signed_in].filter((x) => !x).length + grokOutLeft
  // everything is installed and yet the bots cannot be reached: say that, not "receives"
  const grokDown = grokIn && !!st?.grok_error
  return (
    <>
      <header className="bar bar--page" data-tauri-drag-region>
        <span className="bar__title" data-tauri-drag-region>{t('nav.settings')}</span>
        <span className="seg seg--small bar__tabs">
          {(['agents', 'peers', 'rules', 'general'] as const).map((k) => (
            <button key={k} data-active={tab === k || undefined} onClick={() => { setTab(k); setMsg(null) }}>{t(`settings.tab.${k}` as const)}</button>
          ))}
        </span>
      </header>
      <div className="settings">
        {tab === 'agents' && st && (
          <>
            <div className="section-head">
              <div className="section-head__title">{t('settings.agents')}</div>
              <div className="section-head__sub">{t('setup.sub')}</div>
            </div>
            {!st.binary && (
              <div className="card">
                <div className="host host--code">
                  <div className="host__who">
                    <span className="host__name">{t('setup.first')}</span>
                    <span className="host__found host__found--wrap">{st.bundled_cli ? t('setup.cliWhat') : t('settings.cliNone')}</span>
                  </div>
                  <button className="btn btn--primary btn--small" disabled={busy !== null || !st.bundled_cli} onClick={() => run('install', api.installCli)}>{busy === 'install' ? t('setup.installing') : t('settings.install')}</button>
                </div>
              </div>
            )}

            <SetupCard harness="Claude" name="Claude Code" tone={claudeLeft === 0 ? 'ok' : 'todo'} state={claudeLeft === 0 ? t('setup.ready') : left(claudeLeft)}>
              <Step n={1} done={st.hook_installed} title={t('setup.claudeHook')} sub={t('setup.claudeHookSub')}>
                <div className="step__act">
                  <button className="btn btn--primary btn--small" disabled={busy !== null || !st.bundled_cli} onClick={() => run('hook', st.binary ? api.installHook : api.installCli)}>{t('settings.install')}</button>
                </div>
              </Step>
              <Step n={2} done={st.claude_plugin} title={t('setup.claudePlugin')} sub={t('setup.claudePluginSub')}>
                {st.claude_cli ? (
                  <>
                    <div className="step__act">
                      <button className="btn btn--primary btn--small" disabled={busy !== null} onClick={() => plugin('claude')}>{busy === 'plugin-claude' ? t('setup.installing') : t('setup.installPlugin')}</button>
                    </div>
                    <More label={t('setup.byHand')}>
                      <div className="step__sub">{t('setup.claudePluginWhere')}</div>
                      <Cmd text="/plugin marketplace add IvyYang1999/dispatch" />
                      <Cmd text="/plugin install dispatch@dispatch" />
                    </More>
                  </>
                ) : (
                  <>
                    <div className="step__sub">{t('setup.claudePluginWhere')}</div>
                    <Cmd text="/plugin marketplace add IvyYang1999/dispatch" />
                    <Cmd text="/plugin install dispatch@dispatch" />
                  </>
                )}
              </Step>
              <div className="step step--pref">
                <div className="step__body">
                  <div className="step__title">
                    {t('settings.inbound')}
                    <span className="step__optional">{t('setup.optional')}</span>
                  </div>
                  <div className="step__sub">{st.inbound && st.inbound !== 'accept' ? `${t('settings.inboundOther', { v: st.inbound })} ` : ''}{t('settings.inboundShort')}</div>
                  <More label={t('setup.details')}>
                    <div className="step__sub">{t('settings.inboundSub')}</div>
                  </More>
                </div>
                <span className="seg seg--small">
                  <button data-active={st.inbound === 'accept' || undefined} onClick={() => run('inbound', async () => { await api.setInbound(true) })}>{t('settings.notifyOn')}</button>
                  <button data-active={st.inbound !== 'accept' || undefined} onClick={() => run('inbound', async () => { await api.setInbound(false) })}>{t('settings.notifyOff')}</button>
                </span>
              </div>
            </SetupCard>

            {st.codex ? (
              <SetupCard harness="Codex" name="Codex" tone={codexLeft === 0 ? 'ok' : 'todo'} state={codexLeft === 0 ? t('setup.ready') : left(codexLeft)}>
                <Step n={1} done={!!st.codex_mcp} title={t('setup.codexMcp')} sub={t('setup.codexMcpSub')}>
                  <div className="step__act">
                    <button className="btn btn--primary btn--small" disabled={busy !== null || !st.bundled_cli} onClick={() => run('install', api.installCli)}>{t('setup.register')}</button>
                  </div>
                </Step>
                <Step n={2} done={!!st.codex_plugin} optional title={t('setup.codexPlugin')} sub={t('setup.codexPluginSub')}>
                  <div className="step__act">
                    <button className="btn btn--small" disabled={busy !== null} onClick={() => plugin('codex')}>{busy === 'plugin-codex' ? t('setup.installing') : t('setup.installPlugin')}</button>
                  </div>
                  <More label={t('setup.byHand')}>
                    <div className="step__sub">{t('setup.inTerminal')}</div>
                    <Cmd text="codex plugin marketplace add IvyYang1999/dispatch" />
                    <Cmd text="codex plugin add dispatch@dispatch" />
                  </More>
                </Step>
              </SetupCard>
            ) : (
              <SetupCard harness="Codex" name="Codex" tone="none" state={t('setup.notHere')}>
                <div className="step"><div className="step__body"><div className="step__sub">{t('setup.codexNone')}</div></div></div>
              </SetupCard>
            )}

            {st.grok_app ? (
              <SetupCard harness="Grok Bot" name="Grok Bot" tone={grokLeft === 0 && !grokDown ? 'ok' : 'todo'} state={grokDown ? t('setup.grokDown') : grokLeft === 0 ? t('setup.ready') : grokIn ? t('setup.grokHalf', { n: grokOutLeft }) : left(grokLeft)}>
                <div className="setup__part">{t('setup.grokIn')}{grokIn && !st.grok_error && <span className="step__note">{t('setup.grokBots', { n: st.grok_bots })}</span>}</div>
                <Step n={1} done={st.grok_signed_in} title={t('setup.grokApp')} sub={t('settings.grokSignIn')} />
                <div className="step"><div className="step__body"><div className="step__sub">{t('setup.grokDirect')}</div></div></div>
                {grokIn && st.grok_error && <div className="step"><div className="step__body"><div className="step__sub step__sub--warn">{t('settings.grokOffline', { e: st.grok_error })}</div></div></div>}
                <div className="setup__part">{t('setup.grokOut')}</div>
                <Step n={2} done={ticked('grok_computer')} onTick={tick('grok_computer')} title={t('setup.grokComputer')} sub={t('setup.grokComputerSub')} />
                <Step n={3} done={ticked('grok_skill')} onTick={tick('grok_skill')} title={t('setup.grokSkill')} sub={t('setup.grokSkillSub')}>
                  <Cmd text={t('settings.grokCmd')} />
                </Step>
              </SetupCard>
            ) : (
              <SetupCard harness="Grok Bot" name="Grok Bot" tone="none" state={t('setup.notHere')}>
                <div className="step"><div className="step__body"><div className="step__sub">{t('settings.grokMissing')}</div></div></div>
              </SetupCard>
            )}

            {st.antigravity_app ? (
              <SetupCard harness="Antigravity" name="Antigravity" tone={st.antigravity_skill === 'current' ? 'ok' : 'todo'} state={st.antigravity_skill === 'current' ? t('setup.ready') : t('setup.agyHalf')}>
                <div className="setup__part">{t('setup.agyIn')}<span className="step__note">{st.antigravity_open ? t('setup.agyOpen', { n: st.antigravity_conversations ?? 0 }) : t('setup.agyClosed')}</span></div>
                <div className="step"><div className="step__body"><div className="step__sub">{t('setup.agyInSub')}</div></div></div>
                <div className="setup__part">{t('setup.agyOut')}</div>
                <Step n={1} done={st.antigravity_skill === 'current'} title={t('setup.agySkill')} sub={t(st.antigravity_skill === 'other' ? 'setup.agySkillOther' : st.antigravity_skill === 'old' ? 'setup.agySkillOld' : 'setup.agySkillSub')}>
                  {st.antigravity_skill !== 'current' && st.antigravity_skill !== 'other' && (
                    <div className="step__act">
                      <button className="btn btn--primary btn--small" disabled={busy !== null || !st.binary} onClick={() => run('agy-skill', async () => { await api.installAntigravitySkill() }, t('setup.agySkillDone'))}>{busy === 'agy-skill' ? t('setup.installing') : t(st.antigravity_skill === 'old' ? 'setup.agySkillUpdate' : 'setup.agySkillInstall')}</button>
                    </div>
                  )}
                </Step>
                <div className="step"><div className="step__body"><div className="step__sub">{t('setup.agyAsk')}</div></div></div>
              </SetupCard>
            ) : (
              <SetupCard harness="Antigravity" name="Antigravity" tone="none" state={t('setup.notHere')}>
                <div className="step"><div className="step__body"><div className="step__sub">{t('setup.agyMissing')}</div></div></div>
              </SetupCard>
            )}

            {st.binary && (
              <div className="repair">
                <span>{t('setup.cliOk', { p: st.binary })}</span>
                <button className="repair__btn" disabled={busy !== null || !st.bundled_cli} onClick={() => run('install', api.installCli)}>{busy === 'install' ? t('setup.installing') : t('setup.repair')}</button>
              </div>
            )}
          </>
        )}

        {tab === 'peers' && <Peers />}

        {tab === 'rules' && <Rules />}

        {tab === 'general' && (
          <div className="card">
            <div className="host">
              <div className="host__who">
                <span className="host__name">{t('settings.language')}</span>
                <span className="host__found">{t('settings.languageSub')}</span>
              </div>
              <span className="seg">
                {LANGS.map((l) => (
                  <button key={l.key} data-active={lang === l.key || undefined} onClick={() => setLang(l.key)}>{l.label}</button>
                ))}
              </span>
            </div>
            <div className="host">
              <div className="host__who">
                <span className="host__name">{t('settings.theme')}</span>
                <span className="host__found">{t('settings.themeSub')}</span>
              </div>
              <span className="seg">
                {(['system', 'light', 'dark'] as const).map((th) => (
                  <button key={th} data-active={(st?.theme ?? 'system') === th || undefined} onClick={() => run('theme', async () => { await api.setTheme(th) })}>{t(`theme.${th}` as const)}</button>
                ))}
              </span>
            </div>
            <div className="host">
              <div className="host__who">
                <span className="host__name">{t('settings.preset')}</span>
                <span className="host__found host__found--wrap">{st?.preset === 'custom' ? `${t('settings.presetCustom')} ` : ''}{t('settings.presetShort')}</span>
              </div>
              <span className="seg">
                {(['smooth', 'careful'] as const).map((p) => (
                  <button key={p} data-active={st?.preset === p || undefined} onClick={() => run('preset', async () => { await api.setPreset(p, false) })}>{t(`preset.${p}` as const)}</button>
                ))}
              </span>
            </div>
            <div className="host">
              <div className="host__who">
                <span className="host__name">{t('settings.review')}</span>
                <span className="host__found host__found--wrap">{t('settings.reviewShort')}</span>
                <More label={t('setup.details')}>
                  <span className="host__found host__found--wrap">{t('settings.reviewSub')}</span>
                </More>
                {(st?.review_trusted ?? 0) > 0 && (
                  <span className="host__found host__found--wrap">
                    {t('settings.reviewTrusted', { n: st?.review_trusted ?? 0 })}{' '}
                    <button className="repair__btn" onClick={() => run('review', async () => { await api.reviewForget() })}>{t('settings.reviewForget')}</button>
                  </span>
                )}
              </div>
              <span className="seg">
                <button data-active={(st?.review ?? 'new') === 'new' || undefined} onClick={() => run('review', async () => { await api.setReview('new') })}>{t('settings.reviewNew')}</button>
                <button data-active={st?.review === 'all' || undefined} onClick={() => run('review', async () => { await api.setReview('all') })}>{t('settings.reviewAll')}</button>
                <button data-active={st?.review === 'off' || undefined} onClick={() => run('review', async () => { await api.setReview('off') })}>{t('settings.reviewOff')}</button>
              </span>
            </div>
            <div className="host">
              <div className="host__who">
                <span className="host__name">{t('settings.word')}</span>
                <span className="host__found host__found--wrap">{t('settings.wordShort')}</span>
                <More label={t('setup.details')}>
                  <span className="host__found host__found--wrap">{t('settings.wordSub')}</span>
                </More>
              </div>
              <span className="seg">
                <button data-active={(st?.users_word ?? 'reviewed') === 'reviewed' || undefined} onClick={() => run('word', async () => { await api.setUsersWord('reviewed') })}>{t('settings.wordReviewed')}</button>
                <button data-active={st?.users_word === 'trusted' || undefined} onClick={() => run('word', async () => { await api.setUsersWord('trusted') })}>{t('settings.wordTrusted')}</button>
                <button data-active={st?.users_word === 'never' || undefined} onClick={() => run('word', async () => { await api.setUsersWord('never') })}>{t('settings.wordNever')}</button>
              </span>
            </div>
            <div className="host">
              <div className="host__who">
                <span className="host__name">{t('settings.replyLimit')}</span>
                <span className="host__found host__found--wrap">{t('settings.replyLimitShort')}</span>
                <More label={t('setup.details')}>
                  <span className="host__found host__found--wrap">{t('settings.limitSub')}</span>
                </More>
              </div>
              <span className="seg">
                {[12, 32, 64, 0].map((n) => (
                  <button key={n} data-active={(st?.reply_limit ?? 32) === n || undefined} onClick={() => run('limit', async () => { await api.setLimit('reply_limit', n) })}>{n ? String(n) : t('settings.limitNone')}</button>
                ))}
              </span>
            </div>
            <div className="host">
              <div className="host__who">
                <span className="host__name">{t('settings.wakeLimit')}</span>
                <span className="host__found host__found--wrap">{t('settings.wakeLimitShort')}</span>
              </div>
              <span className="seg">
                {[30, 120, 300, 0].map((n) => (
                  <button key={n} data-active={(st?.wake_limit ?? 120) === n || undefined} onClick={() => run('limit', async () => { await api.setLimit('wake_limit', n) })}>{n ? String(n) : t('settings.limitNone')}</button>
                ))}
              </span>
            </div>
            <div className="host">
              <div className="host__who">
                <span className="host__name">{t('settings.shareDefault')}</span>
                <span className="host__found host__found--wrap">{t('settings.shareDefaultShort')}</span>
                <More label={t('setup.details')}>
                  <span className="host__found host__found--wrap">{t('settings.shareDefaultSub')}</span>
                </More>
              </div>
              <span className="seg">
                {(['none', 'basic', 'asks', 'rounds'] as const).map((l) => (
                  <button key={l} data-active={(st?.share_default ?? 'basic') === l || undefined} title={t(`share.tip.${l}` as const)} onClick={() => run('share-default', async () => { await api.setShareDefault(l) })}>{t(`share.${l}` as const)}</button>
                ))}
              </span>
            </div>
            <div className="host">
              <div className="host__who">
                <span className="host__name">{t('settings.shareGrok')}</span>
                <span className="host__found host__found--wrap">{t('settings.shareGrokShort')}</span>
                <More label={t('setup.details')}>
                  <span className="host__found host__found--wrap">{t('settings.shareGrokSub')}</span>
                </More>
              </div>
              <span className="seg">
                <button data-active={st?.share_grok || undefined} onClick={() => run('share-grok', async () => { await api.setShareGrok(true) })}>{t('settings.notifyOn')}</button>
                <button data-active={!st?.share_grok || undefined} onClick={() => run('share-grok', async () => { await api.setShareGrok(false) })}>{t('settings.notifyOff')}</button>
              </span>
            </div>
            <div className="host">
              <div className="host__who">
                <span className="host__name">{t('settings.busy')}</span>
                <span className="host__found host__found--wrap">{t('settings.busyShort')}</span>
              </div>
              <span className="seg">
                <button data-active={st?.busy === 'steer' || undefined} onClick={() => run('busy', async () => { await api.setBusy('steer') })}>{t('settings.busySteer')}</button>
                <button data-active={(st?.busy ?? 'queue') === 'queue' || undefined} onClick={() => run('busy', async () => { await api.setBusy('queue') })}>{t('settings.busyQueue')}</button>
              </span>
            </div>
            <div className="host">
              <div className="host__who">
                <span className="host__name">{t('settings.wake')}</span>
                <span className="host__found host__found--wrap">{t('settings.wakeShort')}</span>
                <More label={t('setup.details')}>
                  <span className="host__found host__found--wrap">{t('settings.wakeSub')}</span>
                </More>
              </div>
              <span className="seg">
                {(['auto', 'ask', 'off'] as const).map((m) => (
                  <button key={m} data-active={(st?.wake ?? 'auto') === m || undefined} onClick={() => run('wake', async () => { await api.setWake(m) })}>{t(m === 'auto' ? 'settings.wakeAuto' : m === 'ask' ? 'settings.wakeAsk' : 'settings.wakeOff')}</button>
                ))}
              </span>
            </div>
            {st?.wake_claude_here && (
              <div className="host">
                <div className="host__who">
                  <span className="host__name">{t('settings.wakeClaude')}</span>
                  <span className="host__found host__found--wrap">{t('settings.wakeClaudeShort')}</span>
                  {st.wake_claude === 'type' && (
                    <span className="host__found host__found--wrap">
                      {st.can_type ? t('settings.wakeClaudeAllowed') : t('settings.wakeClaudeAccess')}{' '}
                      {!st.can_type && (
                        <button className="btn btn--small" onClick={() => run('allow-typing', async () => { await api.allowTyping() })}>{t('settings.wakeClaudeAllow')}</button>
                      )}
                    </span>
                  )}
                </div>
                <span className="seg">
                  {(['type', 'open'] as const).map((m) => (
                    <button key={m} data-active={(st.wake_claude ?? 'type') === m || undefined} onClick={() => run('wake-claude', async () => { await api.setWakeClaude(m) })}>{t(m === 'type' ? 'settings.wakeClaudeType' : 'settings.wakeClaudeOpen')}</button>
                  ))}
                </span>
              </div>
            )}
            <div className="host">
              <div className="host__who">
                <span className="host__name">{t('settings.notify')}</span>
                <span className="host__found host__found--wrap">{t('settings.notifySub')}</span>
              </div>
              <span className="seg">
                <button data-active={st?.notify !== false || undefined} onClick={() => run('notify', async () => { await api.setNotify(true) })}>{t('settings.notifyOn')}</button>
                <button data-active={st?.notify === false || undefined} onClick={() => run('notify', async () => { await api.setNotify(false) })}>{t('settings.notifyOff')}</button>
              </span>
            </div>
            <div className="host">
              <div className="host__who">
                <span className="host__name">{t('welcome.again')}</span>
                <span className="host__found host__found--wrap">{t('welcome.againSub')}</span>
              </div>
              <button className="btn btn--small" onClick={onWelcome}>{t('welcome.open')}</button>
            </div>
            <div className="host">
              <div className="host__who">
                <span className="host__name">{t('settings.storeWhere')}</span>
                <span className="host__found">{st?.store_root}</span>
              </div>
            </div>
            <div className="host host--update">
              <div className="host__who">
                <span className="host__name">Dispatch {st?.version ?? ''}</span>
                <span className="host__found host__found--wrap">{updateLine()}</span>
                <span className="host__row">
                  <span className="seg seg--small">
                    {(['manual', 'notify', 'download', 'install'] as const).map((m) => (
                      <button key={m} data-active={(ups?.mode ?? 'download') === m || undefined} title={t(`upd.mode.${m}Sub` as const)} onClick={() => run('upd-mode', async () => { await api.setUpdateMode(m); setUps(await api.updateStatus()) })}>{t(`upd.mode.${m}` as const)}</button>
                    ))}
                  </span>
                </span>
                <span className="host__found host__found--wrap">{t(`upd.mode.${ups?.mode ?? 'download'}Sub` as const)}</span>
                {ups?.error && !restartable && <span className="host__found host__found--wrap">{t('upd.error', { e: ups.error })}</span>}
              </div>
              {restartable ? (
                <button className="btn btn--primary btn--small" disabled={busy !== null} onClick={() => run('update', api.updateInstall)}>{busy === 'update' ? t('setup.installing') : t('settings.updateRestart')}</button>
              ) : (
                <button className="btn btn--small" disabled={busy !== null} onClick={check}>{busy === 'check' ? t('settings.checking') : t('settings.check')}</button>
              )}
            </div>
          </div>
        )}
        {msg && <div className="notice" onClick={() => setMsg(null)}>{msg}</div>}
      </div>
    </>
  )
}

// ---- Teams ----

/** Someone picked for a team: a session listed now, or a member of a suggestion that may not be. */
type Mate = { key: string; name: string; machine: string | null; session: Session | null }

const mateOf = (s: Session): Mate => ({ key: memberKey(s), name: s.name, machine: s.harness === 'Grok Bot' ? null : s.host?.name ?? null, session: s })
const liveliest = (a: Session, b: Session) => Number(b.running) - Number(a.running) || b.last_active - a.last_active

/** Every word of the search somewhere in what the picker shows of a session. */
function pickMatch(s: Session, q: string): boolean {
  const words = q.toLowerCase().split(/\s+/).filter(Boolean)
  if (words.length === 0) return true
  const hay = [s.name, s.app_name, s.contact, s.group?.name, s.cwd, placeOf(s) ?? t('side.local'), s.harness].filter(Boolean).join('\n').toLowerCase()
  return words.every((w) => hay.includes(w))
}

/** A member as a small chip: picture, name, and the machine when it is not this one. */
function MateChip({ m, onRemove }: { m: Mate; onRemove?: () => void }) {
  const name = m.session?.name ?? m.name
  return (
    <span className="tchip" title={withHost(plain(name), m.machine)}>
      <Avatar name={name} look={m.session?.avatar} appName={m.session?.app_name} size={16} />
      <span className="tchip__name">{plain(name)}</span>
      {m.machine && <span className="chip__host">{m.machine}</span>}
      {onRemove && <button className="tchip__x" aria-label={plain(name)} onClick={onRemove}>×</button>}
    </span>
  )
}

/** Sessions to tick, with a search box; what is ticked sits above the list. */
function MatePicker({ label, sessions, picked, skip, onPick, searchRef }: { label: string; sessions: Session[]; picked: Mate[]; skip?: Set<string>; onPick: (next: Mate[]) => void; searchRef?: React.Ref<HTMLInputElement> }) {
  const [query, setQuery] = useState('')
  const has = new Set(picked.map((p) => p.key))
  const rows = sessions.filter((s) => !skip?.has(memberId(memberKey(s))) && pickMatch(s, query))
  const toggle = (s: Session) => {
    const k = memberKey(s)
    onPick(has.has(k) ? picked.filter((p) => p.key !== k) : [...picked, mateOf(s)])
  }
  return (
    <div className="field tpick">
      <span className="field__label">{label}</span>
      {picked.length > 0 && (
        <div className="tpick__chips">
          {picked.map((p) => <MateChip key={p.key} m={p} onRemove={() => onPick(picked.filter((x) => x.key !== p.key))} />)}
        </div>
      )}
      <input ref={searchRef} className="input" placeholder={t('teams.create.search')} value={query} onChange={(e) => setQuery(e.target.value)} />
      <div className="tpick__list">
        {rows.map((s) => {
          const k = memberKey(s)
          return (
            <label key={k} className="tpick__row" data-on={has.has(k) || undefined} title={s.cwd ?? undefined}>
              <input type="checkbox" checked={has.has(k)} onChange={() => toggle(s)} />
              <Avatar name={s.name} look={s.avatar} appName={s.app_name} size={22} />
              <span className="tpick__who">
                <span className="tpick__line">
                  <span className="tpick__name">{plain(s.name)}</span>
                  <HarnessMark harness={s.harness} size={13} />
                </span>
                <span className="tpick__sub">{[placeOf(s) ?? t('side.local'), s.group?.name || s.cwd_short].filter(Boolean).join(' · ')}</span>
              </span>
              <span className="presence" data-on={s.running || undefined} title={s.running ? t('presence.onTip') : presence(s)} />
            </label>
          )
        })}
        {rows.length === 0 && <div className="tpick__none">{t('teams.create.none')}</div>}
      </div>
    </div>
  )
}

type TeamSheetFor = { kind: 'create'; name: string; members: Mate[] } | { kind: 'add'; team: Team }

/** Make a team, or add to one. Either is a grant of trust, so the sheet says what it grants
 *  right above the button that grants it. */
function TeamSheet({ what, onClose }: { what: TeamSheetFor; onClose: () => void }) {
  useLang()
  const create = what.kind === 'create'
  const [name, setName] = useState(what.kind === 'create' ? what.name : '')
  const [picked, setPicked] = useState<Mate[]>(what.kind === 'create' ? what.members : [])
  const [sessions, setSessions] = useState<Session[]>([])
  const [err, setErr] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const search = useRef<HTMLInputElement>(null)
  useEffect(() => {
    api.sessions(false).then((r) => setSessions([...r.sessions].sort(liveliest))).catch((e) => setErr(String(e)))
  }, [])
  useEffect(() => {
    const key = (e: globalThis.KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [onClose])
  const skip = useMemo(() => (what.kind === 'add' ? new Set(what.team.members.map((m) => memberId(m.key))) : undefined), [what])
  const ready = create ? !!name.trim() && picked.length >= 2 : picked.length >= 1
  const go = async () => {
    if (!ready || busy) return
    setBusy(true)
    setErr(null)
    try {
      if (what.kind === 'create') await api.teamCreate(name.trim(), picked.map((p) => ({ key: p.key, name: p.name })))
      else for (const p of picked) await api.teamAdd(what.team.id, { key: p.key, name: p.name })
      onClose()
    } catch (e) {
      setErr(String(e))
    } finally {
      setBusy(false)
    }
  }
  // Enter in the name makes the team only once it can be made; before that it goes on to the members
  const onNameKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key !== 'Enter') return
    e.preventDefault()
    if (ready) void go()
    else search.current?.focus()
  }
  return (
    <div className="sheet" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div className="sheet__card sheet__card--team" role="dialog" aria-label={create ? t('teams.create.title') : t('teams.add')}>
        <div className="sheet__head">
          <div className="sheet__title">
            <span>{create ? t('teams.create.title') : t('teams.add')}</span>
            {what.kind === 'add' && <span className="sheet__sub">{what.team.name}</span>}
          </div>
        </div>
        {create && (
          <label className="field">
            <span className="field__label">{t('teams.create.name')}</span>
            <input className="input" autoFocus value={name} onChange={(e) => setName(e.target.value)} onKeyDown={onNameKey} />
          </label>
        )}
        <MatePicker label={create ? t('teams.create.pick') : t('teams.add.pick')} sessions={sessions} picked={picked} skip={skip} onPick={setPicked} searchRef={search} />
        <div className="team__trust">{create ? t('teams.create.trust') : t('teams.add.trust')}</div>
        {err && <div className="notice">{err}</div>}
        <div className="sheet__foot">
          <span className="bar__spacer" />
          <button className="btn btn--ghost" onClick={onClose}>{t('action.cancel')}</button>
          <button className="btn btn--primary" disabled={!ready || busy} onClick={go}>{create ? t('teams.create.go') : t('teams.add.go')}</button>
        </div>
      </div>
    </div>
  )
}

/** One member of a team. A session that is gone stays listed, faint, until the user removes it.
 *  Under its name, the last thing it was asked, when this machine has its record. */
function TeamMemberRow({ m, onRemove, onEdit, onCompose, onOpenPage }: { m: TeamMember; onRemove: () => void; onEdit: (target: EditTarget) => void; onCompose: (to: string) => void; onOpenPage: (id: string) => void }) {
  const s = m.session
  const name = s?.name ?? m.name
  const off = m.state === 'gone' ? t('teams.state.gone') : m.state === 'away' ? t('teams.state.away', { machine: m.machine ?? '' }) : m.state === 'unpaired' ? t('teams.state.unpaired') : ''
  const lately = s?.lately?.[s.lately.length - 1]
  return (
    <div
      className="tmember"
      data-link={s ? true : undefined}
      data-off={!s || undefined}
      title={s?.cwd ?? undefined}
      onClick={(e) => {
        if (!s || (e.target as HTMLElement).closest('button')) return
        onOpenPage(addressOf(s))
      }}
    >
      <Avatar name={name} look={s?.avatar} appName={s?.app_name} />
      <span className="tmember__main">
        <span className="tmember__who">
          <span className="tmember__name">{plain(name)}</span>
          {s && <HarnessMark harness={s.harness} size={14} />}
          {m.machine && m.state !== 'away' && <span className="tmember__host">{m.machine}</span>}
        </span>
        {lately && <span className="tmember__lately" title={lately}>{t('teams.members.lately', { text: lately })}</span>}
      </span>
      {s ? (
        <span className="line__presence" data-presence={s.running ? (s.status ?? 'idle') : 'offline'} title={s.running ? undefined : t('presence.offlineTip')}>
          <span className="line__dot" />
          {presence(s)}
        </span>
      ) : (
        <span className="tmember__state" title={off}>{off}</span>
      )}
      <span className="tmember__acts">
        {s && (
          <button className="btn btn--ghost btn--icon" title={t('teams.members.edit')} aria-label={t('teams.members.edit')} onClick={() => onEdit({ address: addressOf(s), name: s.app_name ?? s.name, contact: s.provisional ? null : s.contact, about: s.about, avatar: s.avatar })}>
            <Icon name="edit" size={14} />
          </button>
        )}
        {s && (
          <button className="btn btn--ghost btn--small btn--with-icon" onClick={() => onCompose(addressOf(s))}>
            <Icon name="write" size={13} />
            {t('action.message')}
          </button>
        )}
        <button className="btn btn--ghost btn--small" onClick={onRemove}>{t('teams.remove')}</button>
      </span>
    </div>
  )
}

/** The box to post to a team's channel as the user. The members a post names are woken; the
 *  others read it the next time they speak. */
function TeamComposer({ team, onPosted }: { team: Team; onPosted: () => void }) {
  const lang = useLang()
  const [text, setText] = useState('')
  const [named, setNamed] = useState<string[]>([])
  const [busy, setBusy] = useState(false)
  const [note, setNote] = useState<string | null>(null)
  const join = (names: string[]) => names.join(lang === 'zh' ? '、' : ', ')
  const reachable = team.members.filter((m) => m.session)
  const post = async () => {
    const body = text.trim()
    if (!body || busy) return
    setBusy(true)
    try {
      const r = await api.teamPost(team.id, body, named)
      setText('')
      setNamed([])
      setNote(r.left_out.length ? t('teams.channel.leftOut', { list: join(r.left_out.map((x) => x.name)) }) : null)
      onPosted()
    } catch (e) {
      setNote(String(e))
    }
    setBusy(false)
  }
  return (
    <div className="tchan__compose tp__compose">
      <textarea
        className="body tchan__input"
        rows={2}
        value={text}
        placeholder={t('teams.channel.placeholder')}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
            e.preventDefault()
            post()
          }
        }}
      />
      <div className="tchan__bar">
        {reachable.length > 0 && <span className="tchan__label">{t('teams.channel.wake')}</span>}
        <span className="tchan__chips">
          {reachable.map((m) => {
            const on = named.includes(m.key)
            return (
              <button key={m.key} className="tchan__chip" data-on={on || undefined} aria-pressed={on} onClick={() => setNamed(on ? named.filter((k) => k !== m.key) : [...named, m.key])}>
                @{plain(m.session?.name ?? m.name)}
              </button>
            )
          })}
        </span>
        <button className="btn btn--primary btn--small" disabled={!text.trim() || busy} onClick={post}>{t('teams.channel.post')}</button>
      </div>
      <div className="tchan__foot">
        {note ??
          (() => {
            // what becomes of the members a post does not name is the team's rule
            const toAll = team.rules?.channel === 'all'
            const woken = join(reachable.filter((m) => named.includes(m.key)).map((m) => plain(m.session?.name ?? m.name)))
            if (named.length) return t(toAll ? 'teams.channel.willWake' : 'teams.channel.willWakeNamed', { list: woken })
            return t(toAll ? 'teams.channel.noWake' : 'teams.channel.noWakeNamed')
          })()}
      </div>
    </div>
  )
}

/** `今天`, `昨天` or `12-01`, from a letter's `2026-12-03 15:18` (this machine's clock). */
const letterDay = (created: string) => dayOf(`${created.slice(0, 10)}T00:00:00`)

/** What the user has seen in the app, by key: the time of the newest thing seen there, as the
 *  app shows times (`YYYY-MM-DD HH:MM`). A team's channel, a conversation, a team as a whole.
 *  Kept on this machine only. */
const SEEN_KEY = 'dispatch.seen'
function readSeen(): Record<string, string> {
  try {
    const v = JSON.parse(localStorage.getItem(SEEN_KEY) || '{}')
    return v && typeof v === 'object' ? v : {}
  } catch {
    return {}
  }
}
/** What was seen, and a way to mark more: each key moves only forward. Every mark reads what is
 *  stored first, so two parts of the app marking at once keep each other's marks. */
function useSeen(): [Record<string, string>, (marks: [string, string | null | undefined][]) => void] {
  const [seen, setSeen] = useState(readSeen)
  const mark = useCallback((marks: [string, string | null | undefined][]) => {
    const next = readSeen()
    let changed = false
    for (const [k, at] of marks) {
      if (at && (!next[k] || at > next[k])) {
        next[k] = at
        changed = true
      }
    }
    if (!changed) return
    try {
      localStorage.setItem(SEEN_KEY, JSON.stringify(next))
    } catch {
      /* for now only */
    }
    setSeen(next)
  }, [])
  return [seen, mark]
}

/** A team's channel: what was posted to it, oldest first and the newest at the foot as in a
 *  conversation, and where to post. A post that named members opens its conversation. */
function TeamChannel({ team, posts, loaded, onFeedPick, onPosted }: { team: Team; posts: TeamEntry[]; loaded: boolean; onFeedPick: (dispatchId: string) => void; onPosted: () => void }) {
  useLang()
  const feed = useRef<HTMLDivElement>(null)
  // keep the newest in view when something arrives
  const last = posts[posts.length - 1]?.dispatch_id
  useEffect(() => {
    const el = feed.current
    if (el) el.scrollTop = el.scrollHeight
  }, [last])
  const byKey = new Map(team.members.map((m) => [memberId(m.key), m]))
  let lastDay = ''
  return (
    <>
      <div className="tp__feed" ref={feed}>
        {loaded && posts.length === 0 && <div className="tp__empty">{t('teams.channel.empty')}</div>}
        {posts.map((e) => {
          const day = letterDay(e.created)
          const head = day !== lastDay ? day : null
          lastDay = day
          const who = e.from_key ? byKey.get(memberId(e.from_key)) : undefined
          const name = e.by_user ? t('teams.channel.you') : plain(who?.session?.name ?? e.from)
          const opens = e.named.length > 0
          return (
            <div key={e.dispatch_id + e.created + e.from}>
              {head && <div className="sp__day">{head}</div>}
              <div
                className="tact"
                role={opens ? 'button' : undefined}
                tabIndex={opens ? 0 : undefined}
                data-static={!opens || undefined}
                title={opens ? t('teams.activity.open') : undefined}
                onClick={(ev) => {
                  if (!opens || (ev.target as HTMLElement).closest('button')) return
                  onFeedPick(e.dispatch_id)
                }}
                onKeyDown={(ev) => opens && ev.key === 'Enter' && onFeedPick(e.dispatch_id)}
              >
                <Avatar name={name} look={who?.session?.avatar} appName={who?.session?.app_name} size={26} />
                <div className="tact__main">
                  <div className="tact__meta">
                    <span className="tact__from">{name}</span>
                    {e.named.map((n) => (
                      <span key={n} className="tpost__at">@{plain(n)}</span>
                    ))}
                    <span className="tact__when">{e.created.slice(11, 16)}</span>
                  </div>
                  <Clamp text={e.body} />
                </div>
              </div>
            </div>
          )
        })}
      </div>
      {team.members.length > 1 ? <TeamComposer team={team} onPosted={onPosted} /> : <div className="tp__foot team__note">{t('teams.one_left')}</div>}
    </>
  )
}

const CHANNEL = 'channel'

/** A team's first tab, laid out as Dispatch's list: its channel first, then every conversation
 *  between two of its members, newest first. A dot marks one with something new since it was
 *  last open here; the first time a team's page opens, what is there already counts as seen. */
function TeamFeed({ team, onCompose, onFeedPick }: { team: Team; onCompose: (to?: string) => void; onFeedPick: (dispatchId: string) => void }) {
  const lang = useLang()
  const [activity, setActivity] = useState<TeamActivity | null>(null)
  const [threads, setThreads] = useState<Thread[] | null>(null)
  const [selected, setSelected] = useState<string>(CHANNEL)
  const [err, setErr] = useState<string | null>(null)
  const [seen, markSeen] = useSeen()
  const load = useCallback(async () => {
    const [a, th] = await Promise.all([
      api.teamActivity(team.id, 80).catch((): TeamActivity => ({ team: { id: team.id, name: team.name }, count: 0, entries: [] })),
      api.threads().then((r) => r.threads).catch((e) => {
        setErr(String(e))
        return null
      }),
    ])
    setActivity(a)
    if (th) {
      setThreads(th)
      setErr(null)
    }
  }, [team.id, team.name, lang])
  useEffect(() => {
    load()
    const h = setInterval(load, 10000)
    const un = listen('dispatch:changed', () => load())
    return () => {
      clearInterval(h)
      un.then((f) => f())
    }
  }, [load])
  const act = async (f: () => Promise<unknown>) => {
    try {
      await f()
      setErr(null)
    } catch (e) {
      setErr(String(e))
    }
    load()
  }

  // a member by its session id, whichever machine it was put in from
  const ids = useMemo(() => new Set(team.members.map((m) => memberId(m.key))), [team.members])
  const pairs = useMemo(
    () =>
      (threads ?? [])
        .filter((th) => !th.a.person && !th.b.person && th.a.id.toLowerCase() !== th.b.id.toLowerCase() && ids.has(th.a.id.toLowerCase()) && ids.has(th.b.id.toLowerCase()))
        .sort((x, y) => stamp(y.last_at) - stamp(x.last_at)),
    [threads, ids],
  )
  const posts = useMemo(() => (activity?.entries ?? []).filter((e) => e.kind === 'post'), [activity])
  const lastPost = posts[posts.length - 1]
  const chanKey = `team:${team.id}:channel`
  const firstKey = `team:${team.id}:feed`
  const current = selected === CHANNEL ? null : pairs.find((th) => th.key === selected) ?? null

  // the first time: what is there already counts as seen
  useEffect(() => {
    if (!activity || !threads || seen[firstKey]) return
    markSeen([[firstKey, '1'], [chanKey, lastPost?.created], ...pairs.map((th): [string, string] => [th.key, th.last_at])])
  }, [activity, threads, seen, firstKey, chanKey, lastPost, pairs, markSeen])
  // what is open is seen, and so is what arrives in it
  const openAt = current ? current.last_at : lastPost?.created
  useEffect(() => {
    if (seen[firstKey]) markSeen([[current ? current.key : chanKey, openAt]])
  }, [current?.key, openAt, chanKey, firstKey, seen[firstKey], markSeen])
  const unread = (key: string, at: string | undefined) => !!seen[firstKey] && !!at && (!seen[key] || at > seen[key])

  const byKey = new Map(team.members.map((m) => [memberId(m.key), m]))
  const poster = lastPost ? (lastPost.by_user ? t('teams.channel.you') : plain((lastPost.from_key ? byKey.get(memberId(lastPost.from_key))?.session?.name : null) ?? lastPost.from)) : ''
  // messages between two members on another machine are kept there, not here
  const elsewhere = team.members.some((m) => m.machine)
  return (
    <div className="split tfeed">
      <div className="list tlist">
        {err && <div className="empty">{err}</div>}
        <div className="row trow tfeed__chan" data-selected={selected === CHANNEL || undefined} data-unread={unread(chanKey, lastPost?.created) || undefined} onClick={() => setSelected(CHANNEL)}>
          <span className="tfeed__pic"><TeamAvatar name={team.name} pic={team.avatar} size={28} /></span>
          <div className="row__main">
            <div className="row__line">
              <span className="trow__title">{t('teams.feed.channel')}</span>
              {unread(chanKey, lastPost?.created) && <span className="trow__dot" title={t('feed.unread')} />}
              {lastPost && <span className="row__time">{when(lastPost.created)}</span>}
            </div>
            <div className="row__line">
              <span className="trow__last">{lastPost ? `${poster}${lang === 'zh' ? '：' : ': '}${firstLine(lastPost.body)}` : t('teams.feed.channelNone')}</span>
            </div>
          </div>
        </div>
        <div className="tfeed__head">{t('teams.feed.pairs')}</div>
        {pairs.map((th) => (
          <ThreadRow key={th.key} th={th} selected={selected === th.key} unread={unread(th.key, th.last_at)} onSelect={() => setSelected(th.key)} />
        ))}
        {threads && pairs.length === 0 && <div className="tfeed__none">{t('teams.feed.noPairs')}</div>}
        {elsewhere && <div className="tp__local">{t('teams.activity.local')}</div>}
      </div>
      <aside className="convo">
        {current ? (
          <ThreadPane key={current.key} th={current} onCompose={onCompose} act={act} onSaved={load} />
        ) : (
          <TeamChannel team={team} posts={posts} loaded={!!activity} onFeedPick={onFeedPick} onPosted={load} />
        )}
      </aside>
    </div>
  )
}

/** What a team is for, in one line, and what every member should know. Kept as typed until
 *  saved; what another machine changes meanwhile comes in only while nothing is typed. */
function TeamAboutForm({ team, onSaved, onPicture }: { team: Team; onSaved: () => void; onPicture: () => void }) {
  useLang()
  const [about, setAbout] = useState(team.about ?? '')
  const [brief, setBrief] = useState(team.brief ?? '')
  const [busy, setBusy] = useState(false)
  const [note, setNote] = useState<{ ok: boolean; text: string } | null>(null)
  const dirty = about.trim() !== (team.about ?? '') || brief.trim() !== (team.brief ?? '')
  const typed = useRef(false)
  useEffect(() => {
    if (typed.current) return
    setAbout(team.about ?? '')
    setBrief(team.brief ?? '')
  }, [team.about, team.brief])
  const save = async () => {
    if (!dirty || busy) return
    setBusy(true)
    try {
      await api.teamDescribe(team.id, about, brief)
      typed.current = false
      setNote({ ok: true, text: t('teams.brief.saved') })
      onSaved()
    } catch (e) {
      setNote({ ok: false, text: String(e) })
    }
    setBusy(false)
  }
  return (
    <div className="tp__body">
      <section className="sp__card tp__form">
        <div className="field">
          <span className="field__label">{t('teams.picture')}</span>
          <span className="tp__picrow">
            <TeamAvatar name={team.name} pic={team.avatar} size={32} />
            <button className="btn btn--small" onClick={onPicture}>{t('teams.picture.change')}</button>
          </span>
        </div>
        <label className="field">
          <span className="field__label">{t('teams.about.label')}</span>
          <input
            className="input"
            value={about}
            maxLength={200}
            placeholder={t('teams.about.placeholder')}
            onChange={(e) => {
              typed.current = true
              setNote(null)
              setAbout(e.target.value)
            }}
          />
        </label>
        <label className="field">
          <span className="field__label">{t('teams.brief.label')}</span>
          <textarea
            className="body tp__brief"
            rows={9}
            value={brief}
            maxLength={4000}
            placeholder={t('teams.brief.placeholder')}
            onChange={(e) => {
              typed.current = true
              setNote(null)
              setBrief(e.target.value)
            }}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
                e.preventDefault()
                save()
              }
            }}
          />
        </label>
        <div className="tp__hint">{t('teams.brief.hint')}</div>
        <div className="tp__savebar">
          {note && <span className="tp__saved" data-err={!note.ok || undefined}>{note.text}</span>}
          <span className="bar__spacer" />
          <button className="btn btn--primary btn--small" disabled={!dirty || busy} onClick={save}>{t('teams.brief.save')}</button>
        </div>
      </section>
      <div className="teams__note">{t('teams.brief.sync')}</div>
    </div>
  )
}

/** What a team lets its members do with each other. Each choice is saved as it is made and
 *  goes to the paired machines with the team. */
function TeamRulesForm({ team, onSaved }: { team: Team; onSaved: () => void }) {
  useLang()
  const rules: TeamRules = { ...RULES_DEFAULT, ...(team.rules ?? {}) }
  const [busy, setBusy] = useState(false)
  const [note, setNote] = useState<{ ok: boolean; text: string } | null>(null)
  const set = async (change: Partial<TeamRules>) => {
    if (busy) return
    setBusy(true)
    try {
      await api.teamRules(team.id, { ...rules, ...change })
      setNote({ ok: true, text: t('teams.rules.saved') })
      onSaved()
    } catch (e) {
      setNote({ ok: false, text: String(e) })
    }
    setBusy(false)
  }
  const rows: { name: string; sub: string; options: { on: boolean; label: string; pick: () => void }[] }[] = [
    {
      name: t('teams.rules.review'),
      sub: t(rules.skip_review ? 'teams.rules.review.skipSub' : 'teams.rules.review.askSub'),
      options: [
        { on: rules.skip_review, label: t('teams.rules.review.skip'), pick: () => set({ skip_review: true }) },
        { on: !rules.skip_review, label: t('teams.rules.review.ask'), pick: () => set({ skip_review: false }) },
      ],
    },
    {
      name: t('teams.rules.rounds'),
      sub: t(rules.rounds ? 'teams.rules.rounds.onSub' : 'teams.rules.rounds.offSub'),
      options: [
        { on: rules.rounds, label: t('teams.rules.rounds.on'), pick: () => set({ rounds: true }) },
        { on: !rules.rounds, label: t('teams.rules.rounds.off'), pick: () => set({ rounds: false }) },
      ],
    },
    {
      name: t('teams.rules.channel'),
      sub: t(rules.channel === 'all' ? 'teams.rules.channel.allSub' : 'teams.rules.channel.namedSub'),
      options: [
        { on: rules.channel !== 'all', label: t('teams.rules.channel.named'), pick: () => set({ channel: 'named' }) },
        { on: rules.channel === 'all', label: t('teams.rules.channel.all'), pick: () => set({ channel: 'all' }) },
      ],
    },
  ]
  return (
    <div className="tp__body">
      <div className="card tp__rules">
        {rows.map((r) => (
          <div key={r.name} className="host">
            <div className="host__who">
              <span className="host__name">{r.name}</span>
              <span className="host__found host__found--wrap">{r.sub}</span>
            </div>
            <span className="seg">
              {r.options.map((o) => (
                <button key={o.label} data-active={o.on || undefined} disabled={busy} onClick={() => !o.on && o.pick()}>{o.label}</button>
              ))}
            </span>
          </div>
        ))}
      </div>
      {note && <span className="tp__saved tp__rulesnote" data-err={!note.ok || undefined}>{note.text}</span>}
      <div className="teams__note">{t('teams.rules.sync')}</div>
    </div>
  )
}

type TeamTab = 'activity' | 'members' | 'rules' | 'about'

/** A team's own page: what went on in it, who is in it, and what it is for. */
function TeamPage({ id, onBack, onCompose, onOpenPage, onFeedPick, onChanged }: { id: string; onBack: () => void; onCompose: (to?: string) => void; onOpenPage: (id: string) => void; onFeedPick: (dispatchId: string) => void; onChanged: () => void }) {
  const lang = useLang()
  const [view, setView] = useState<TeamsView | null>(null)
  const [tab, setTab] = useState<TeamTab>('activity')
  const [adding, setAdding] = useState(false)
  const [renaming, setRenaming] = useState<string | null>(null)
  const [deleting, setDeleting] = useState(false)
  const [picturing, setPicturing] = useState(false)
  const [editing, setEditing] = useState<EditTarget | null>(null)
  const [msg, setMsg] = useState<string | null>(null)
  const load = useCallback(() => {
    api.teamsView().then(setView).catch((e) => setMsg(String(e)))
  }, [])
  useEffect(() => {
    load()
    const h = setInterval(load, 10000)
    const un = listen('dispatch:changed', () => load())
    return () => {
      clearInterval(h)
      un.then((f) => f())
    }
  }, [load, lang])
  useEffect(() => {
    setTab('activity')
    setRenaming(null)
    setDeleting(false)
    setMsg(null)
  }, [id])
  const act = async (f: () => Promise<unknown>) => {
    try {
      await f()
      setMsg(null)
    } catch (e) {
      setMsg(String(e))
    }
    load()
    onChanged()
  }
  const closeSheet = useCallback(() => {
    setAdding(false)
    load()
    onChanged()
  }, [load, onChanged])
  const team = view?.teams.find((x) => x.id === id) ?? null
  if (view && !team) {
    return (
      <>
        <header className="bar" data-tauri-drag-region>
          <button className="btn btn--ghost btn--small" onClick={onBack}>‹ {t('teams.page.back')}</button>
          <span className="bar__spacer" data-tauri-drag-region />
        </header>
        <div className="empty">{t('teams.page.gone')}</div>
      </>
    )
  }
  const tabs: { key: TeamTab; label: string; n?: number }[] = [
    { key: 'activity', label: t('teams.page.tab.activity') },
    { key: 'members', label: t('teams.page.tab.members'), n: team?.members.length },
    { key: 'rules', label: t('teams.page.tab.rules') },
    { key: 'about', label: t('teams.page.tab.about') },
  ]
  return (
    <>
      <header className="bar" data-tauri-drag-region>
        <button className="btn btn--ghost btn--small" onClick={onBack}>‹ {t('teams.page.back')}</button>
        {renaming !== null && team ? (
          <form className="team__rename" onSubmit={(e) => { e.preventDefault(); const n = renaming.trim(); setRenaming(null); if (n && n !== team.name) act(() => api.teamRename(team.id, n)) }}>
            <input className="input" autoFocus value={renaming} onChange={(e) => setRenaming(e.target.value)} onBlur={() => setRenaming(null)} onKeyDown={(e) => e.key === 'Escape' && setRenaming(null)} />
          </form>
        ) : (
          <span className="bar__title" data-tauri-drag-region title={team?.name}>{team?.name ?? ''}</span>
        )}
        <span className="bar__spacer" data-tauri-drag-region />
        {team && (
          <>
            <button className="btn btn--ghost btn--small" onClick={() => { setDeleting(false); setRenaming(team.name) }}>{t('teams.rename')}</button>
            <button className="btn btn--ghost btn--small btn--danger" onClick={() => setDeleting(true)}>{t('teams.delete')}</button>
          </>
        )}
      </header>
      {team && (
        <div className="tp">
          {deleting && (
            <div className="team__confirm tp__confirm">
              <span className="team__confirmtext">{t('teams.delete.confirm', { name: team.name })}</span>
              <button className="btn btn--ghost btn--small" onClick={() => setDeleting(false)}>{t('action.cancel')}</button>
              <button className="btn btn--small btn--danger" onClick={() => act(() => api.teamDelete(team.id)).then(onBack)}>{t('teams.delete.go')}</button>
            </div>
          )}
          <div className="tp__head">
            <button className="tp__pic" title={t('teams.picture.edit')} aria-label={t('teams.picture.edit')} onClick={() => setPicturing(true)}>
              <TeamAvatar name={team.name} pic={team.avatar} size={36} />
            </button>
            <div className="tp__faces" title={team.members.map((m) => plain(m.session?.name ?? m.name)).join('\n')}>
              {team.members.slice(0, 8).map((m) => (
                <span key={m.key} className="tp__face" data-off={!m.session || undefined}>
                  <Avatar name={m.session?.name ?? m.name} look={m.session?.avatar} appName={m.session?.app_name} size={22} />
                </span>
              ))}
              {team.members.length > 8 && <span className="tp__facemore">+{team.members.length - 8}</span>}
            </div>
            <button className="tp__about" data-empty={!team.about || undefined} onClick={() => setTab('about')}>{team.about || t('teams.page.aboutEmpty')}</button>
          </div>
          <div className="tp__tabs">
            {tabs.map((x) => (
              <button key={x.key} className="tab" data-active={tab === x.key || undefined} onClick={() => setTab(x.key)}>
                {x.label}
                {x.n !== undefined && <i> {x.n}</i>}
              </button>
            ))}
          </div>
          {msg && <div className="notice" onClick={() => setMsg(null)}>{msg}</div>}
          {tab === 'activity' && <TeamFeed key={team.id} team={team} onCompose={onCompose} onFeedPick={onFeedPick} />}
          {tab === 'members' && (
            <div className="tp__body">
              <div className="card">
                <div className="team__members">
                  {team.members.map((m) => (
                    <TeamMemberRow key={m.key} m={m} onRemove={() => act(() => api.teamRemove(team.id, m.key))} onEdit={setEditing} onCompose={onCompose} onOpenPage={onOpenPage} />
                  ))}
                  {team.members.length === 1 && <div className="team__note">{t('teams.one_left')}</div>}
                </div>
              </div>
              <div className="tp__row">
                <button className="btn btn--small" onClick={() => setAdding(true)}>{t('teams.add')}</button>
                <span className="tp__hint">{t('teams.members.editHint')}</span>
              </div>
            </div>
          )}
          {tab === 'rules' && <TeamRulesForm key={team.id} team={team} onSaved={() => { load(); onChanged() }} />}
          {tab === 'about' && <TeamAboutForm key={team.id} team={team} onSaved={load} onPicture={() => setPicturing(true)} />}
        </div>
      )}
      {adding && team && <TeamSheet what={{ kind: 'add', team }} onClose={closeSheet} />}
      {picturing && team && <TeamPictureSheet team={team} onClose={() => setPicturing(false)} onSaved={() => { load(); onChanged() }} />}
      {editing && <ContactEditor target={editing} onClose={() => setEditing(null)} onSaved={(text) => { if (text) setMsg(text); load(); onChanged() }} />}
    </>
  )
}

/** A team in the list on the teams screen: its name, what it is for, and who is in it. */
function TeamRow({ team, onOpen }: { team: Team; onOpen: () => void }) {
  return (
    <button className="teamrow" onClick={onOpen}>
      <TeamAvatar name={team.name} pic={team.avatar} size={34} />
      <span className="teamrow__main">
        <span className="teamrow__line">
          <span className="team__name" title={team.name}>{team.name}</span>
          <span className="team__count">{team.members.length === 1 ? t('teams.count1') : t('teams.count', { n: team.members.length })}</span>
        </span>
        <span className="teamrow__about" data-empty={!team.about || undefined}>{team.about || t('teams.list.noAbout')}</span>
      </span>
      <span className="teamrow__faces">
        {team.members.slice(0, 5).map((m) => (
          <span key={m.key} className="tp__face" data-off={!m.session || undefined}>
            <Avatar name={m.session?.name ?? m.name} look={m.session?.avatar} appName={m.session?.app_name} size={20} />
          </span>
        ))}
      </span>
      <span className="teamrow__go">›</span>
    </button>
  )
}

/** `3 分钟前`: how long ago, from Unix milliseconds. */
export function ago(ms: number): string {
  const m = Math.floor((Date.now() - ms) / 60000)
  if (m < 1) return t('ago.now')
  if (m < 60) return t('ago.min', { n: m })
  const h = Math.floor(m / 60)
  if (h < 24) return t('ago.hour', { n: h })
  return t('ago.day', { n: Math.floor(h / 24) })
}

/** What one version of the teams says of each team, next to the other version: only here,
 *  or with other members or another name there. */
function versionLines(mine: Team[], other: Team[]): { id: string; name: string; n: number; note: string | null }[] {
  return mine.map((tm) => {
    const there = other.find((o) => o.id === tm.id)
    const keys = (x: Team) => x.members.map((m) => m.key).sort().join('\n')
    const said = (x: Team) => `${x.about ?? ''}\n${x.brief ?? ''}`
    const pic = (x: Team) => JSON.stringify(x.avatar ?? null)
    const note = !there ? t('teams.conflict.only') : keys(there) !== keys(tm) ? t('teams.conflict.members') : there.name !== tm.name ? t('teams.conflict.renamed') : said(there) !== said(tm) ? t('teams.conflict.brief') : pic(there) !== pic(tm) ? t('teams.conflict.picture') : null
    return { id: tm.id, name: tm.name, n: tm.members.length, note }
  })
}

/** Two machines changed teams while apart. Each goes on with its own until the user keeps one;
 *  both versions side by side, what differs marked. */
function TeamConflictCard({ c, mine, act }: { c: TeamConflict; mine: Team[]; act: (f: () => Promise<unknown>) => void }) {
  const side = (title: string, changed: number, teams: Team[], other: Team[], keep: 'here' | 'there', label: string) => (
    <div className="tconf__side">
      <div className="tconf__title">
        {title}
        {changed > 0 && <span className="tconf__when">{t('teams.conflict.changed', { ago: ago(changed) })}</span>}
      </div>
      {teams.length === 0 && <div className="tconf__line tconf__line--none">{t('teams.conflict.none')}</div>}
      {versionLines(teams, other).map((l) => (
        <div key={l.id} className="tconf__line" data-diff={l.note ? true : undefined}>
          <span className="tconf__name" title={l.name}>{l.name}</span>
          <span className="tconf__n">{l.n === 1 ? t('teams.count1') : t('teams.count', { n: l.n })}</span>
          {l.note && <span className="tconf__note">{l.note}</span>}
        </div>
      ))}
      <button className="btn btn--small" onClick={() => act(() => api.teamResolve(c.peer, keep))}>{label}</button>
    </div>
  )
  return (
    <div className="card tconf">
      <div className="tconf__head">
        <span className="tconf__headline">{t('teams.conflict.title', { machine: c.machine })}</span>
        <span className="tconf__sub">{t('teams.conflict.sub', { machine: c.machine })}</span>
      </div>
      <div className="tconf__sides">
        {side(t('teams.conflict.here'), c.mine_updated, mine, c.theirs, 'here', t('teams.conflict.keepHere'))}
        {side(c.machine, c.theirs_updated, c.theirs, mine, 'there', t('teams.conflict.keepThere', { machine: c.machine }))}
      </div>
    </div>
  )
}

/** The teams the user made, and the ones Dispatch thinks would fit. Only the user makes or changes one. */
/** Proposals as the user sees them: one card each, the ones proposed together as one. */
function proposalCards(list: TeamProposal[]): TeamProposal[][] {
  const by = new Map<string, TeamProposal[]>()
  for (const p of list) {
    const k = p.batch ?? p.id
    if (!by.has(k)) by.set(k, [])
    by.get(k)!.push(p)
  }
  return [...by.values()]
}

const proposalTitle = (p: TeamProposal) =>
  p.team ? t('teams.proposal.change', { name: plain(p.from.name), team: p.team.name }) : t('teams.proposal.new', { name: plain(p.from.name), team: p.name })

/** What a session proposed, waiting for the user: who, what, why, and the way to decide. */
function ProposalCard({ p, onReview, onDecline }: { p: TeamProposal; onReview: () => void; onDecline: () => void }) {
  return (
    <div className="card team">
      <div className="team__head team__head--top">
        <TeamAvatar name={p.team?.name ?? p.name} pic={p.team ? p.team.avatar : p.avatar} size={30} />
        <div className="team__main">
          <span className="team__name" title={proposalTitle(p)}>{proposalTitle(p)}</span>
          {p.why && <span className="team__why">{t('teams.proposal.why', { why: p.why })}</span>}
          {(p.add.length > 0 || p.remove.length > 0) && (
            <div className="team__chips">
              {p.add.map((m) => <MateChip key={m.key} m={m} />)}
              {p.remove.map((m) => <span key={m.key} className="tprop__out"><MateChip m={m} /></span>)}
            </div>
          )}
        </div>
        <span className="team__acts">
          <button className="btn btn--ghost btn--small" onClick={onDecline}>{t('teams.proposal.decline')}</button>
          <button className="btn btn--primary btn--small" onClick={onReview}>{t('teams.proposal.review')}</button>
        </span>
      </div>
    </div>
  )
}

/** What a proposal changes, row by row: in the sheet for one team and for each in a batch. */
function ProposalRows({ p }: { p: TeamProposal }) {
  useLang()
  const row = (label: string, body: ReactNode) => (
    <div className="tprop__row">
      <span className="field__label">{label}</span>
      {body}
    </div>
  )
  const text = (v: string) => (v ? <span className="tprop__text">{v}</span> : <span className="tprop__text tprop__text--faint">{t('teams.proposal.cleared')}</span>)
  return (
    <>
      {!p.team && row(t('teams.proposal.name'), text(p.name))}
      {p.team && p.name && row(t('teams.proposal.rename'), text(p.name))}
      {p.add.length > 0 && row(p.team ? t('teams.proposal.add') : t('teams.proposal.members'), <div className="team__chips">{p.add.map((m) => <MateChip key={m.key} m={m} />)}</div>)}
      {p.remove.length > 0 && row(t('teams.proposal.remove'), <div className="team__chips">{p.remove.map((m) => <span key={m.key} className="tprop__out"><MateChip m={m} /></span>)}</div>)}
      {p.picture &&
        row(
          t('teams.proposal.picture'),
          <span className="tprop__pic">
            {p.team && (
              <>
                <TeamAvatar name={p.team.name} pic={p.team.avatar} size={28} />
                <span className="tprop__arrow">→</span>
              </>
                )}
                <TeamAvatar name={p.name || p.team?.name || ''} pic={p.avatar} size={28} />
                {!p.avatar && <span className="tprop__text tprop__text--faint">{t('teams.proposal.pictureCleared')}</span>}
              </span>,
            )}
          {p.about !== null && row(t('teams.proposal.about'), text(p.about))}
          {p.brief !== null && row(t('teams.proposal.brief'), p.brief ? <div className="tprop__brief">{p.brief}</div> : text(''))}
    </>
  )
}

/** A proposal in full, with what accepting it grants right above the button that accepts it:
 *  only the user makes or changes a team, and here they see exactly what changes. */
function ProposalSheet({ p, onClose, onAccepted }: { p: TeamProposal; onClose: () => void; onAccepted: (teamId: string) => void }) {
  const lang = useLang()
  const [err, setErr] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    const key = (e: globalThis.KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [onClose])
  const decide = async (accept: boolean) => {
    if (busy) return
    setBusy(true)
    setErr(null)
    try {
      if (accept) onAccepted(await api.proposalAccept(p.id))
      else {
        await api.proposalDecline(p.id)
        onClose()
      }
    } catch (e) {
      setErr(String(e))
    } finally {
      setBusy(false)
    }
  }
  const trust = !p.team
    ? t('teams.create.trust')
    : [p.add.length > 0 ? t('teams.add.trust') : '', p.remove.length > 0 ? t('teams.proposal.removeTrust') : '', p.add.length + p.remove.length === 0 ? t('teams.proposal.textTrust') : ''].filter(Boolean).join(lang === 'zh' ? '' : ' ')
  return (
    <div className="sheet" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div className="sheet__card sheet__card--team" role="dialog" aria-label={t('teams.proposal.title')}>
        <div className="sheet__head">
          <div className="sheet__title">
            <span>{proposalTitle(p)}</span>
            <span className="sheet__sub">{t('teams.proposal.from', { name: plain(p.from.name) })}{p.from.machine ? ` · ${p.from.machine}` : ''}</span>
          </div>
        </div>
        {p.why && <div className="tprop__why">{t('teams.proposal.why', { why: p.why })}</div>}
        <ProposalRows p={p} />
        <div className="teams__note">{t('teams.proposal.note')}</div>
        <div className="team__trust">{trust}</div>
        {err && <div className="notice">{err}</div>}
        <div className="sheet__foot">
          <span className="bar__spacer" />
          <button className="btn btn--ghost" disabled={busy} onClick={() => decide(false)}>{t('teams.proposal.decline')}</button>
          <button className="btn btn--primary" disabled={busy} onClick={() => decide(true)}>{t('teams.proposal.accept')}</button>
        </div>
      </div>
    </div>
  )
}

/** Several teams a session proposed at once: one card, decided team by team in its sheet. */
function BatchCard({ list, onReview, onDecline }: { list: TeamProposal[]; onReview: () => void; onDecline: () => void }) {
  useLang()
  const first = list[0]
  return (
    <div className="card team">
      <div className="team__head team__head--top">
        <TeamAvatar name={first.team?.name ?? first.name} pic={first.picture ? first.avatar : first.team?.avatar} size={30} />
        <div className="team__main">
          <span className="team__name">{t('teams.proposal.batch', { name: plain(first.from.name), n: String(list.length) })}</span>
          {first.why && <span className="team__why">{t('teams.proposal.why', { why: first.why })}</span>}
          <div className="tbatch__faces">
            {list.map((p) => (
              <span key={p.id} className="tbatch__face">
                <TeamAvatar name={p.team?.name ?? p.name} pic={p.picture ? p.avatar : p.team?.avatar} size={18} />
                <span className="tbatch__facename">{p.team?.name ?? p.name}</span>
              </span>
            ))}
          </div>
        </div>
        <span className="team__acts">
          <button className="btn btn--ghost btn--small" onClick={onDecline}>{t('teams.proposal.declineAll')}</button>
          <button className="btn btn--primary btn--small" onClick={onReview}>{t('teams.proposal.review')}</button>
        </span>
      </div>
    </div>
  )
}

/** A batch in full: every team it proposes, each ticked to begin with. Accepting makes the
 *  ticked ones and declines the rest; what accepting grants is said above the button. */
function BatchSheet({ list, onClose, onDone }: { list: TeamProposal[]; onClose: () => void; onDone: () => void }) {
  const lang = useLang()
  const [picked, setPicked] = useState<Set<string>>(() => new Set(list.map((p) => p.id)))
  const [err, setErr] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    const key = (e: globalThis.KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [onClose])
  const toggle = (id: string) =>
    setPicked((old) => {
      const next = new Set(old)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  const chosen = list.filter((p) => picked.has(p.id))
  // one at a time, as the sheet for one does: a team that cannot be made says so and the rest go on
  const decide = async (accept: boolean) => {
    if (busy) return
    setBusy(true)
    setErr(null)
    const failed: string[] = []
    for (const p of list) {
      try {
        if (accept && picked.has(p.id)) await api.proposalAccept(p.id)
        else await api.proposalDecline(p.id)
      } catch (e) {
        failed.push(`${p.team?.name ?? p.name}: ${String(e)}`)
      }
    }
    setBusy(false)
    if (failed.length > 0) setErr(failed.join('\n'))
    else onDone()
  }
  const trust = [
    chosen.some((p) => !p.team) ? t('teams.create.trust') : '',
    chosen.some((p) => p.team && p.add.length > 0) ? t('teams.add.trust') : '',
    chosen.some((p) => p.remove.length > 0) ? t('teams.proposal.removeTrust') : '',
    chosen.every((p) => p.team && p.add.length + p.remove.length === 0) ? t('teams.proposal.textTrust') : '',
  ]
    .filter(Boolean)
    .join(lang === 'zh' ? '' : ' ')
  const first = list[0]
  return (
    <div className="sheet" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div className="sheet__card sheet__card--team" role="dialog" aria-label={t('teams.proposal.title')}>
        <div className="sheet__head">
          <div className="sheet__title">
            <span>{t('teams.proposal.batch', { name: plain(first.from.name), n: String(list.length) })}</span>
            <span className="sheet__sub">{t('teams.proposal.from', { name: plain(first.from.name) })}{first.from.machine ? ` · ${first.from.machine}` : ''}</span>
          </div>
        </div>
        {first.why && <div className="tprop__why">{t('teams.proposal.why', { why: first.why })}</div>}
        <div className="tbatch">
          {list.map((p) => (
            <div key={p.id} className="tbatch__item" data-off={!picked.has(p.id) || undefined}>
              <label className="tbatch__head">
                <input type="checkbox" checked={picked.has(p.id)} onChange={() => toggle(p.id)} />
                <TeamAvatar name={p.team?.name ?? p.name} pic={p.picture ? p.avatar : p.team?.avatar} size={24} />
                <span className="tbatch__name">{p.team?.name ?? p.name}</span>
                <span className="tbatch__kind">{p.team ? t('teams.proposal.kindChange') : t('teams.proposal.kindNew')}</span>
              </label>
              {picked.has(p.id) && (
                <div className="tbatch__rows">
                  <ProposalRows p={p} />
                </div>
              )}
            </div>
          ))}
        </div>
        <div className="teams__note">{t('teams.proposal.batchNote')}</div>
        {chosen.length > 0 && <div className="team__trust">{trust}</div>}
        {err && <div className="notice">{err}</div>}
        <div className="sheet__foot">
          <span className="bar__spacer" />
          <button className="btn btn--ghost" disabled={busy} onClick={() => decide(false)}>{t('teams.proposal.declineAll')}</button>
          <button className="btn btn--primary" disabled={busy || chosen.length === 0} onClick={() => decide(true)}>{t('teams.proposal.acceptPicked', { n: String(chosen.length) })}</button>
        </div>
      </div>
    </div>
  )
}

function Teams({ onOpenTeam, onChanged }: { onOpenTeam: (id: string) => void; onChanged: () => void }) {
  const lang = useLang()
  const [view, setView] = useState<TeamsView | null>(null)
  const [mode, setMode] = useState<'off' | 'new' | 'all' | null>(null)
  const [sheet, setSheet] = useState<TeamSheetFor | null>(null)
  const [reviewing, setReviewing] = useState<TeamProposal | null>(null)
  const [reviewingBatch, setReviewingBatch] = useState<TeamProposal[] | null>(null)
  const [msg, setMsg] = useState<string | null>(null)
  const load = useCallback(() => {
    api.teamsView().then(setView).catch((e) => setMsg(String(e)))
    api.reviewSettings().then((r) => setMode(r.mode)).catch(() => {})
  }, [])
  useEffect(() => {
    load()
    const h = setInterval(load, 10000)
    const un = listen('dispatch:changed', () => load())
    return () => {
      clearInterval(h)
      un.then((f) => f())
    }
  }, [load, lang])
  const act = async (f: () => Promise<unknown>) => {
    try {
      await f()
      setMsg(null)
    } catch (e) {
      setMsg(String(e))
    }
    load()
  }
  const closeSheet = useCallback(() => {
    setSheet(null)
    load()
    onChanged()
  }, [load, onChanged])
  const fresh = () => setSheet({ kind: 'create', name: '', members: [] })
  const teams = view?.teams ?? []
  const sugs = view?.suggestions ?? []
  // this machine counts as one of the machines, under null
  const why = (sg: { why: 'machines' | 'project'; name: string; members: TeamMember[] }) =>
    sg.why === 'machines' ? t('teams.why.machines', { n: new Set(sg.members.map((m) => m.machine)).size }) : t('teams.why.project', { name: sg.name })
  return (
    <>
      <header className="bar bar--page" data-tauri-drag-region>
        <span className="bar__title" data-tauri-drag-region>{t('teams.title')}</span>
        <span className="bar__spacer" data-tauri-drag-region />
        <button className="btn btn--primary btn--small" onClick={fresh}>{t('teams.new')}</button>
      </header>
      <div className="settings">
        <div className="section-head">
          <div className="section-head__sub">{t('teams.lead')}</div>
          {mode === 'all' && <div className="teams__note">{t('teams.review_all', { mode: t('settings.reviewAll') })}</div>}
          <div className="teams__note">{t('teams.sync')}</div>
        </div>
        {(view?.conflicts ?? []).map((c) => <TeamConflictCard key={c.peer} c={c} mine={teams} act={act} />)}
        {(view?.proposals ?? []).length > 0 && (
          <>
            <div className="section-head">
              <div className="section-head__title">{t('teams.proposed')}</div>
              <div className="section-head__sub">{t('teams.proposed.sub')}</div>
            </div>
            {proposalCards(view?.proposals ?? []).map((list) =>
              list.length > 1 ? (
                <BatchCard
                  key={list[0].batch ?? list[0].id}
                  list={list}
                  onReview={() => setReviewingBatch(list)}
                  onDecline={() =>
                    act(async () => {
                      for (const p of list) await api.proposalDecline(p.id)
                    }).then(onChanged)
                  }
                />
              ) : (
                <ProposalCard key={list[0].id} p={list[0]} onReview={() => setReviewing(list[0])} onDecline={() => act(() => api.proposalDecline(list[0].id)).then(onChanged)} />
              ),
            )}
            {sugs.length === 0 && teams.length > 0 && (
              <div className="section-head">
                <div className="section-head__title">{t('teams.title')}</div>
              </div>
            )}
          </>
        )}
        {sugs.length > 0 && (
          <>
            <div className="section-head">
              <div className="section-head__title">{t('teams.suggested')}</div>
              <div className="section-head__sub">{t('teams.suggested.sub')}</div>
            </div>
            {sugs.map((sg) => (
              <div key={sg.key} className="card team">
                <div className="team__head team__head--top">
                  <div className="team__main">
                    <span className="team__name" title={sg.name}>{sg.name}</span>
                    <span className="team__why">{why(sg)}</span>
                    <div className="team__chips">
                      {sg.members.map((m) => <MateChip key={m.key} m={m} />)}
                    </div>
                  </div>
                  <span className="team__acts">
                    <button className="btn btn--ghost btn--small" onClick={() => act(() => api.teamDismiss(sg.key))}>{t('teams.suggest.dismiss')}</button>
                    <button className="btn btn--primary btn--small" onClick={() => setSheet({ kind: 'create', name: sg.name, members: sg.members })}>{t('teams.suggest.make')}</button>
                  </span>
                </div>
              </div>
            ))}
            {teams.length > 0 && (
              <div className="section-head">
                <div className="section-head__title">{t('teams.title')}</div>
              </div>
            )}
          </>
        )}
        {view && teams.length === 0 && (
          <div className="card teams__empty">
            <span className="teams__emptytitle">{t('teams.empty.title')}</span>
            <span className="teams__emptybody">{t('teams.empty.body')}</span>
            <button className="btn btn--primary btn--small" onClick={fresh}>{t('teams.new')}</button>
          </div>
        )}
        {teams.map((tm) => (
          <TeamRow key={tm.id} team={tm} onOpen={() => onOpenTeam(tm.id)} />
        ))}
        {msg && <div className="notice" onClick={() => setMsg(null)}>{msg}</div>}
      </div>
      {sheet && <TeamSheet what={sheet} onClose={closeSheet} />}
      {reviewingBatch && (
        <BatchSheet
          list={reviewingBatch}
          onClose={() => {
            setReviewingBatch(null)
            load()
            onChanged()
          }}
          onDone={() => {
            setReviewingBatch(null)
            load()
            onChanged()
          }}
        />
      )}
      {reviewing && (
        <ProposalSheet
          p={reviewing}
          onClose={() => {
            setReviewing(null)
            load()
            onChanged()
          }}
          onAccepted={(id) => {
            setReviewing(null)
            onChanged()
            onOpenTeam(id)
          }}
        />
      )}
    </>
  )
}

// ---- Sidebar: the teams with their members, then the other sessions ----

const WEEK_MS = 7 * 24 * 3600 * 1000
const hostKey = (s: Session) => s.host?.id ?? ''
const OTHERS = 'others'

/** A set of ids kept in this window's storage (which groups are folded). It works without storage too. */
function useKeptSet(key: string): [Set<string>, (id: string) => void] {
  const [set, setSet] = useState<Set<string>>(() => {
    try {
      return new Set(JSON.parse(localStorage.getItem(key) ?? '[]') as string[])
    } catch {
      return new Set()
    }
  })
  const toggle = (id: string) =>
    setSet((old) => {
      const next = new Set(old)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      try {
        localStorage.setItem(key, JSON.stringify([...next]))
      } catch {
        /* folded for now only */
      }
      return next
    })
  return [set, toggle]
}

/** A session in the sidebar: its picture, its name, where it is when that is not here, and
 *  whether it is open. It opens the session's page. */
function SideSession({ s, sub, active, onOpen }: { s: Session; sub?: boolean; active: boolean; onOpen: (address: string) => void }) {
  return (
    <div className="agent agent--link" data-sub={sub || undefined} title={[placeOf(s), s.cwd].filter(Boolean).join(' · ')} data-active={active || undefined} onClick={() => onOpen(addressOf(s))}>
      <Avatar name={s.name} look={s.avatar} appName={s.app_name} size={20} harness={s.harness} />
      <span className="agent__name">{plain(s.name)}</span>
      {s.host && s.harness !== 'Grok Bot' && <span className="agent__host">{s.host.name}</span>}
      <span className="presence" data-on={s.running || undefined} title={s.running ? t('presence.onTip') : t('presence.offlineTip')} />
    </div>
  )
}

/** The sidebar under Teams: each team, which opens its page and unfolds to its members, then the
 *  sessions in no team (the ones worth showing: in the address book, open, active this week, or
 *  in a conversation). Folded under Teams, only the open team shows. */
function SideTree({ teams, sessions, wrote, folded, openTeam, active, isNew, onOpenTeam, onOpen }: { teams: TeamItem[]; sessions: Session[]; wrote: Set<string>; folded: boolean; openTeam: string | null; active: string | null; isNew: (tm: TeamItem) => boolean; onOpenTeam: (id: string) => void; onOpen: (address: string) => void }) {
  const [unfolded, toggleUnfolded] = useKeptSet('dispatch.side.teamopen')
  const [closed, toggleClosed] = useKeptSet('dispatch.side.closed')
  const [all, setAll] = useState(false)
  const byId = useMemo(() => {
    const m = new Map<string, Session[]>()
    for (const s of sessions) m.set(s.id.toLowerCase(), [...(m.get(s.id.toLowerCase()) ?? []), s])
    return m
  }, [sessions])
  // a member by its session id, whichever machine lists it: the machine it was put in from first
  const sessionOf = (key: string) => {
    const list = byId.get(memberId(key)) ?? []
    const host = key.slice(0, key.indexOf('|'))
    return list.find((s) => hostKey(s) === host) ?? list[0] ?? null
  }
  const inTeam = new Set(teams.flatMap((tm) => (tm.members ?? []).map(memberId)))
  const now = Date.now()
  const others = sessions
    .filter((s) => !inTeam.has(s.id.toLowerCase()) && (isContact(s) || s.running || now - s.last_active < WEEK_MS || wrote.has(s.id)))
    .sort((a, b) => Number(isContact(b)) - Number(isContact(a)) || b.last_active - a.last_active)
  const rest = all ? others : others.slice(0, 8)
  return (
    <div className="side__sessions">
      {teams.length > 0 && (
        <div className="sideteams">
          {teams.filter((tm) => !folded || openTeam === tm.id).map((tm) => {
            const open = unfolded.has(tm.id)
            const members = (tm.members ?? []).map(sessionOf).filter((s): s is Session => !!s)
            return (
              <div key={tm.id} className="sideteam">
                <div className="sideteam__row">
                  <button className="sideteam__chev" title={open ? t('side.teamFold') : t('side.teamUnfold')} aria-expanded={open} onClick={() => toggleUnfolded(tm.id)}>
                    <svg className="proj__chev" data-open={open || undefined} width="10" height="10" viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 3 7.5 6 4.5 9" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" /></svg>
                  </button>
                  <button className="nav nav--sub" data-active={openTeam === tm.id || undefined} title={tm.name} onClick={() => onOpenTeam(tm.id)}>
                    <TeamAvatar name={tm.name} pic={tm.avatar} size={16} />
                    <span className="nav__label">{tm.name}</span>
                    {isNew(tm) ? <span className="nav__dot" title={t('feed.unread')} /> : <span className="nav__n">{tm.n}</span>}
                  </button>
                </div>
                {open && members.map((s) => <SideSession key={`${hostKey(s)}|${s.id}`} s={s} sub active={active === addressOf(s)} onOpen={onOpen} />)}
              </div>
            )
          })}
        </div>
      )}
      {others.length > 0 && (
        <div className="proj">
          <div className="proj__head">
            <button className="proj__toggle" onClick={() => toggleClosed(OTHERS)}>
              <svg className="proj__chev" data-open={!closed.has(OTHERS) || undefined} width="10" height="10" viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 3 7.5 6 4.5 9" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" /></svg>
              <span className="proj__name">{teams.length > 0 ? t('side.others') : t('side.sessions')}</span>
            </button>
            <span className="proj__count">{others.length}</span>
          </div>
          {!closed.has(OTHERS) && rest.map((s) => <SideSession key={`${hostKey(s)}|${s.id}`} s={s} active={active === addressOf(s)} onOpen={onOpen} />)}
          {!closed.has(OTHERS) && others.length > 8 && (
            <button className="proj__rest" onClick={() => setAll(!all)}>{all ? t('proj.less') : t('proj.rest', { n: others.length - 8 })}</button>
          )}
        </div>
      )}
    </div>
  )
}

/** On a session's page: the teams it is in, each opening its page, and a way to put it in
 *  another. The user does this here; a session can only propose it. */
function SessionTeams({ s, teams, onChanged, onOpenTeam }: { s: Session; teams: TeamItem[]; onChanged: () => void; onOpenTeam: (id: string) => void }) {
  const [open, setOpen] = useState(false)
  const [err, setErr] = useState<string | null>(null)
  const id = s.id.toLowerCase()
  const mine = teams.filter((tm) => (tm.members ?? []).some((k) => memberId(k) === id))
  const rest = teams.filter((tm) => !mine.includes(tm))
  const join = async (tm: TeamItem) => {
    setOpen(false)
    try {
      await api.teamAdd(tm.id, { key: memberKey(s), name: plain(s.name) })
      setErr(null)
    } catch (e) {
      setErr(String(e))
    }
    onChanged()
  }
  return (
    <>
      {mine.map((tm) => (
        <button key={tm.id} className="sp__chip sp__chip--team" title={t('sp.openTeam')} onClick={() => onOpenTeam(tm.id)}>
          <TeamAvatar name={tm.name} pic={tm.avatar} size={14} />
          {tm.name}
        </button>
      ))}
      {rest.length > 0 && (
        <span className="ppick">
          <button className="sp__chip sp__chip--project" onClick={() => setOpen(!open)}>＋ {t('sp.joinTeam')}</button>
          {open && (
            <div className="picker__menu" onMouseLeave={() => setOpen(false)}>
              <div className="picker__label">{t('sp.joinTeam')}</div>
              {rest.map((tm) => (
                <button key={tm.id} className="picker__team" onClick={() => join(tm)}>
                  <TeamAvatar name={tm.name} pic={tm.avatar} size={14} />
                  {tm.name}
                </button>
              ))}
            </div>
          )}
        </span>
      )}
      {err && <span className="sp__chip sp__chip--err">{err}</span>}
    </>
  )
}

// ---- Welcome: the first-run guide ----

type WelcomeStep = 'hello' | 'cli' | 'agents' | 'how' | 'try' | 'more'
const WELCOME_STEPS: WelcomeStep[] = ['hello', 'cli', 'agents', 'how', 'try', 'more']

/** One agent in the guide: whether it is on this computer, what is left, and the one button that does it. */
function WelcomeAgent({ harness, name, state, done, children }: { harness: string; name: string; state: string; done: boolean | null; children?: React.ReactNode }) {
  return (
    <div className="wagent" data-done={done === true || undefined} data-none={done === null || undefined}>
      <HarnessMark harness={harness} size={22} />
      <div className="wagent__main">
        <span className="wagent__name">{name}</span>
        <span className="wagent__state">{state}</span>
      </div>
      {done === true ? <span className="wagent__check">✓</span> : children}
    </div>
  )
}

/** The guide a new user sees once: what Dispatch is, the command line, each agent, a first
 *  message, and where the rest lives. Every step can be skipped; Settings opens it again. */
function Welcome({ onDone, onSettings, onTeams }: { onDone: () => void; onSettings: (tab: SettingsTab) => void; onTeams: () => void }) {
  useLang()
  const [step, setStep] = useState<WelcomeStep>('hello')
  const [st, setSt] = useState<SetupStatus | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [msg, setMsg] = useState<string | null>(null)
  const [first, setFirst] = useState<number | null>(null)
  const [copied, setCopied] = useState(false)
  const [picked, setPicked] = useState<'smooth' | 'careful' | null>(null)
  const load = useCallback(() => api.setupStatus().then(setSt).catch(() => {}), [])
  useEffect(() => {
    load()
    // back from System Settings (the Accessibility switch): see what changed
    window.addEventListener('focus', load)
    return () => window.removeEventListener('focus', load)
  }, [load])
  // on the "try it" step, watch for the first message to appear
  useEffect(() => {
    if (step !== 'try') return
    let base: number | null = null
    const look = () =>
      api.feed(50).then((f) => {
        const n = f.dispatches.length
        if (base === null) base = n
        else if (n > base) setFirst(n)
      }).catch(() => {})
    look()
    const h = setInterval(look, 3000)
    return () => clearInterval(h)
  }, [step])
  const run = async (what: string, f: () => Promise<unknown>) => {
    setBusy(what)
    setMsg(null)
    try {
      await f()
    } catch (e) {
      setMsg(String(e))
    } finally {
      setBusy(null)
      load()
    }
  }
  const at = WELCOME_STEPS.indexOf(step)
  const next = () => (at < WELCOME_STEPS.length - 1 ? setStep(WELCOME_STEPS[at + 1]) : onDone())
  const back = () => at > 0 && setStep(WELCOME_STEPS[at - 1])
  const cliDone = !!st?.binary && !!st?.hook_installed
  const claudeDone = !!st?.hook_installed && !!st?.claude_plugin
  const codexDone = !!st?.codex_mcp
  const grokDone = !!st?.grok_signed_in
  // someone new who picks no set starts on the smooth one when they leave the guide
  const shownPreset = st?.onboarded ? st.preset : picked ?? 'smooth'
  const tryText = t('welcome.tryText')
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(tryText)
      setCopied(true)
      setTimeout(() => setCopied(false), 1500)
    } catch {
      /* the text stays selectable */
    }
  }
  return (
    <div className="welcome" data-tauri-drag-region>
      <div className="welcome__card">
        <div className="welcome__dots">
          {WELCOME_STEPS.map((s, i) => (
            <button key={s} className="welcome__dot" data-on={i <= at || undefined} aria-label={t(`welcome.${s}.title` as const)} onClick={() => setStep(s)} />
          ))}
          <button className="welcome__skip" onClick={onDone}>{t('welcome.skip')}</button>
        </div>

        {step === 'hello' && (
          <div className="welcome__body">
            <img className="welcome__logo" src="./app-icon.png" alt="" width={72} height={72} />
            <h1 className="welcome__title">{t('welcome.hello.title')}</h1>
            <p className="welcome__lead">{t('welcome.hello.lead')}</p>
            <ul className="welcome__points">
              <li><b>{t('welcome.hello.p1')}</b>{t('welcome.hello.p1Sub')}</li>
              <li><b>{t('welcome.hello.p2')}</b>{t('welcome.hello.p2Sub')}</li>
              <li><b>{t('welcome.hello.p3')}</b>{t('welcome.hello.p3Sub')}</li>
            </ul>
          </div>
        )}

        {step === 'cli' && (
          <div className="welcome__body">
            <h1 className="welcome__title">{t('welcome.cli.title')}</h1>
            <p className="welcome__lead">{t('welcome.cli.lead')}</p>
            <div className="wagent" data-done={cliDone || undefined}>
              <span className="wagent__icon">⌘</span>
              <div className="wagent__main">
                <span className="wagent__name">{t('welcome.cli.what')}</span>
                <span className="wagent__state">{cliDone ? t('welcome.cli.done', { p: st?.binary ?? '' }) : st?.bundled_cli ? t('welcome.cli.todo') : t('settings.cliNone')}</span>
              </div>
              {cliDone ? <span className="wagent__check">✓</span> : (
                <button className="btn btn--primary" disabled={busy !== null || !st?.bundled_cli} onClick={() => run('cli', api.installCli)}>{busy === 'cli' ? t('setup.installing') : t('settings.install')}</button>
              )}
            </div>
          </div>
        )}

        {step === 'agents' && (
          <div className="welcome__body">
            <h1 className="welcome__title">{t('welcome.agents.title')}</h1>
            <p className="welcome__lead">{t('welcome.agents.lead')}</p>
            <WelcomeAgent harness="Claude" name="Claude Code" done={claudeDone} state={claudeDone ? t('welcome.agents.ready') : !st?.hook_installed ? t('welcome.agents.claudeHook') : t('welcome.agents.claudePlugin')}>
              {!st?.hook_installed ? (
                <button className="btn btn--primary btn--small" disabled={busy !== null || !st?.bundled_cli} onClick={() => run('hook', st?.binary ? api.installHook : api.installCli)}>{t('settings.install')}</button>
              ) : (
                <button className="btn btn--primary btn--small" disabled={busy !== null || !st?.claude_cli} title={st?.claude_cli ? undefined : t('welcome.agents.noClaude')} onClick={() => run('claude', () => api.installPlugin('claude'))}>{busy === 'claude' ? t('setup.installing') : t('setup.installPlugin')}</button>
              )}
            </WelcomeAgent>
            <div className="wagent wagent--pref">
              <div className="wagent__main">
                <span className="wagent__name">
                  {t('settings.inbound')}
                  <span className="step__optional">{t('setup.recommended')}</span>
                </span>
                <span className="wagent__state">{st?.inbound && st.inbound !== 'accept' ? `${t('settings.inboundOther', { v: st.inbound })} ` : ''}{t('welcome.agents.inbound')}</span>
                <More label={t('setup.details')}>
                  <span className="wagent__state">{t('settings.inboundSub')}</span>
                </More>
              </div>
              <span className="seg seg--small">
                <button data-active={st?.inbound === 'accept' || undefined} disabled={busy !== null || !st} onClick={() => run('inbound', () => api.setInbound(true))}>{t('settings.notifyOn')}</button>
                <button data-active={(!!st && st.inbound !== 'accept') || undefined} disabled={busy !== null || !st} onClick={() => run('inbound', () => api.setInbound(false))}>{t('settings.notifyOff')}</button>
              </span>
            </div>
            {st?.wake_claude_here && st.wake_claude !== 'open' && (
              <div className="wagent wagent--pref">
                <div className="wagent__main">
                  <span className="wagent__name">
                    {t('settings.wakeClaudeType')}
                    <span className="step__optional">{t('setup.recommended')}</span>
                  </span>
                  <span className="wagent__state">{st.can_type ? t('settings.wakeClaudeAllowed') : t('welcome.agents.wake')}</span>
                  <More label={t('setup.details')}>
                    <span className="wagent__state">{t('settings.wakeClaudeAccess')}</span>
                  </More>
                </div>
                {st.can_type ? <span className="wagent__check">✓</span> : (
                  <button className="btn btn--primary btn--small" disabled={busy !== null} onClick={() => run('allow-typing', api.allowTyping)}>{t('settings.wakeClaudeAllow')}</button>
                )}
              </div>
            )}
            {st?.codex ? (
              <WelcomeAgent harness="Codex" name="Codex" done={codexDone} state={codexDone ? t('welcome.agents.ready') : t('welcome.agents.codexTodo')}>
                <button className="btn btn--primary btn--small" disabled={busy !== null || !st?.bundled_cli} onClick={() => run('codex', api.installCli)}>{busy === 'codex' ? t('setup.installing') : t('setup.register')}</button>
              </WelcomeAgent>
            ) : (
              <WelcomeAgent harness="Codex" name="Codex" done={null} state={t('setup.notHere')} />
            )}
            {st?.grok_app ? (
              <WelcomeAgent harness="Grok Bot" name="Grok Bot" done={grokDone} state={grokDone ? t('setup.grokBots', { n: st.grok_bots }) : t('welcome.agents.grokTodo')}>
                <button className="btn btn--small" onClick={() => onSettings('agents')}>{t('welcome.agents.grokSteps')}</button>
              </WelcomeAgent>
            ) : (
              <WelcomeAgent harness="Grok Bot" name="Grok Bot" done={null} state={t('setup.notHere')} />
            )}
            {st?.antigravity_app && (
              <WelcomeAgent harness="Antigravity" name="Antigravity" done={st.antigravity_skill === 'current'} state={st.antigravity_skill === 'current' ? t('welcome.agents.ready') : t('setup.agyHalf')}>
                <button className="btn btn--small" onClick={() => onSettings('agents')}>{t('welcome.agents.grokSteps')}</button>
              </WelcomeAgent>
            )}
            <p className="welcome__note">{t('welcome.agents.restart')}</p>
          </div>
        )}

        {step === 'how' && (
          <div className="welcome__body">
            <h1 className="welcome__title">{t('welcome.how.title')}</h1>
            <p className="welcome__lead">{t('welcome.how.lead')}</p>
            {(['smooth', 'careful'] as const).map((p) => (
              <button key={p} className="wpreset" data-active={shownPreset === p || undefined} disabled={busy !== null || !st} onClick={() => run('preset', async () => { await api.setPreset(p, true); setPicked(p) })}>
                <span className="wpreset__name">
                  {t(`preset.${p}` as const)}
                  {p === 'smooth' && <span className="step__optional">{t('setup.recommended')}</span>}
                </span>
                <span className="wpreset__sub">{t(`welcome.how.${p}Sub` as const)}</span>
              </button>
            ))}
            <p className="welcome__note">{t('welcome.how.both')}</p>
          </div>
        )}

        {step === 'try' && (
          <div className="welcome__body">
            <h1 className="welcome__title">{t('welcome.try.title')}</h1>
            <p className="welcome__lead">{t('welcome.try.lead')}</p>
            <div className="copy welcome__copy">
              <code className="copy__text">{tryText}</code>
              <button className="btn btn--small" onClick={copy}>{copied ? t('setup.copied') : t('setup.copy')}</button>
            </div>
            <ol className="welcome__how">
              <li>{t('welcome.try.s1')}</li>
              <li>{t('welcome.try.s2')}</li>
              <li>{t('welcome.try.s3')}</li>
            </ol>
            <div className="welcome__watch" data-done={first !== null || undefined}>
              <span className="welcome__pulse" />
              {first !== null ? t('welcome.try.got') : t('welcome.try.waiting')}
            </div>
          </div>
        )}

        {step === 'more' && (
          <div className="welcome__body">
            <h1 className="welcome__title">{t('welcome.more.title')}</h1>
            <ul className="welcome__points">
              <li><b>{t('welcome.more.feed')}</b>{t('welcome.more.feedSub')}</li>
              <li><b>{t('welcome.more.side')}</b>{t('welcome.more.sideSub')}</li>
              <li><b>{t('welcome.more.review')}</b>{t('welcome.more.reviewSub')}</li>
              <li>
                <b>{t('welcome.more.peers')}</b>
                {t('welcome.more.peersSub')}{' '}
                <button className="welcome__link" onClick={() => onSettings('peers')}>{t('welcome.more.peersGo')}</button>
              </li>
              <li>
                <b>{t('welcome.teams.title')}</b>
                {t('welcome.teams.body')}{' '}
                <button className="welcome__link" onClick={onTeams}>{t('welcome.teams.go')}</button>
              </li>
            </ul>
          </div>
        )}

        {msg && <div className="notice" onClick={() => setMsg(null)}>{msg}</div>}
        <div className="welcome__foot">
          {at > 0 && <button className="btn btn--ghost" onClick={back}>{t('welcome.back')}</button>}
          <span className="bar__spacer" />
          <button className="btn btn--primary" onClick={next}>{at === 0 ? t('welcome.start') : at === WELCOME_STEPS.length - 1 ? t('welcome.finish') : t('welcome.next')}</button>
        </div>
      </div>
    </div>
  )
}

// ---- Shell ----

const NAV: { key: Screen; label: 'nav.feed' | 'nav.agents' | 'nav.teams' | 'nav.compose' | 'nav.settings'; icon: 'feed' | 'agents' | 'teams' | 'compose' | 'settings' }[] = [
  { key: 'feed', label: 'nav.feed', icon: 'feed' },
  { key: 'agents', label: 'nav.agents', icon: 'agents' },
  { key: 'teams', label: 'nav.teams', icon: 'teams' },
]

export function App() {
  const lang = useLang()
  const [screen, setScreen] = useState<Screen>('feed')
  const [composeTo, setComposeTo] = useState<string | undefined>(undefined)
  const [live, setLive] = useState<Session[]>([])
  const [wrote, setWrote] = useState<Set<string>>(new Set())
  const [queued, setQueued] = useState(0)
  const [teamConflicts, setTeamConflicts] = useState(0)
  const [teamProposals, setTeamProposals] = useState(0)
  const [sideTeams, setSideTeams] = useState<TeamItem[]>([])
  // the teams under Teams can be folded away; the open team still shows
  const [folded, toggleFolded] = useKeptSet('dispatch.side.folded')
  const teamsFolded = folded.has('teams')
  const [teamId, setTeamId] = useState<string | null>(null)
  // a team with something new since its page was last open here; a team seen for the first time
  // starts with what it has, and the open one is seen as things come in
  const [seen, markSeen] = useSeen()
  useEffect(() => {
    markSeen(sideTeams.filter((tm) => !seen[`team:${tm.id}`] || (screen === 'team' && teamId === tm.id)).map((tm): [string, string] => [`team:${tm.id}`, tm.last ?? '0']))
  }, [sideTeams, screen, teamId, seen, markSeen])
  const teamNew = (tm: TeamItem) => !!tm.last && !!seen[`team:${tm.id}`] && tm.last > seen[`team:${tm.id}`]
  const [pick, setPick] = useState<string | null>(null)
  const [sessionId, setSessionId] = useState<string | null>(null)
  const [welcome, setWelcome] = useState(false)
  const [settingsTab, setSettingsTab] = useState<SettingsTab | undefined>(undefined)
  // the guide comes up by itself once, for someone who has not set anything up or sent anything yet
  useEffect(() => {
    api.setupStatus().then(async (st) => {
      if (st.onboarded) return
      const fresh = !st.binary || (await api.feed(1).then((f) => f.dispatches.length === 0).catch(() => true))
      if (fresh) setWelcome(true)
      else api.setOnboarded(true).catch(() => {})
    }).catch(() => {})
  }, [])
  const closeWelcome = () => {
    setWelcome(false)
    api.setOnboarded(true).catch(() => {})
  }
  const openPage = (id: string) => {
    setSessionId(id)
    setScreen('session')
  }
  const clearPick = useCallback(() => setPick(null), [])
  const feedPick = (dispatchId: string) => {
    setPick(dispatchId)
    setScreen('feed')
  }
  const openTeam = (id: string) => {
    setTeamId(id)
    setScreen('team')
  }

  useEffect(() => {
    loadLang()
    loadIcons()
  }, [])
  // the menu bar item: a dispatch picked from its list, or Send
  useEffect(() => {
    const un1 = listen<string>('tray:select', (e) => {
      setPick(e.payload)
      setScreen('feed')
    })
    const un2 = listen('tray:compose', () => {
      setComposeTo(undefined)
      setScreen('compose')
    })
    return () => {
      un1.then((f) => f())
      un2.then((f) => f())
    }
  }, [])
  // every session with its project, and who has written through Dispatch (those stay in the sidebar)
  const tick = useCallback(async () => {
    try {
      const [s, f] = await Promise.all([api.sessions(false), api.feed(100)])
      setLive(s.sessions)
      setTeamConflicts(s.team_conflicts ?? 0)
      setTeamProposals(s.team_proposals ?? 0)
      setSideTeams(s.teams ?? [])
      setWrote(new Set(f.dispatches.flatMap((d) => [d.from, ...d.recipients.map((r) => r.to)])))
      // only what waits on the user: a message held for review, or one held for approval
      setQueued(f.dispatches.filter((d) => d.recipients.some((r) => r.kind === 'review' || r.kind === 'held')).length)
    } catch {
      /* the backend may not be up yet */
    }
  }, [])
  useEffect(() => {
    tick()
    const h = setInterval(tick, 12000)
    return () => clearInterval(h)
  }, [tick, lang])

  const compose = (to?: string) => {
    setComposeTo(to)
    setScreen('compose')
  }

  return (
    <div className="shell">
      <nav className="side" data-tauri-drag-region>
        <div className="brand" data-tauri-drag-region>Dispatch</div>
        <div className="group" data-tauri-drag-region>
          {NAV.map((n) => {
            const row = (
              <button key={n.key} className="nav" data-active={screen === n.key || undefined} onClick={() => setScreen(n.key)}>
                <span className="nav__icon"><Icon name={n.icon} size={17} /></span>
                <span className="nav__label">{t(n.label)}</span>
                {n.key === 'feed' && queued > 0 && <span className="count" title={t('nav.waiting', { n: queued })}>{queued}</span>}
                {n.key === 'teams' && teamConflicts > 0 && <span className="count" title={t('teams.conflict.nav')}>!</span>}
                {n.key === 'teams' && teamConflicts === 0 && teamProposals > 0 && <span className="count" title={t('teams.proposal.nav', { n: teamProposals })}>{teamProposals}</span>}
              </button>
            )
            if (n.key !== 'teams' || sideTeams.length === 0) return row
            return (
              <div key={n.key} className="navfold">
                {row}
                <button className="navfold__toggle" title={teamsFolded ? t('nav.teams.unfold') : t('nav.teams.fold')} aria-expanded={!teamsFolded} onClick={() => toggleFolded('teams')}>
                  <svg className="proj__chev" data-open={!teamsFolded || undefined} width="10" height="10" viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 3 7.5 6 4.5 9" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" /></svg>
                </button>
              </div>
            )
          })}
        </div>
        <SideTree teams={sideTeams} sessions={live} wrote={wrote} folded={teamsFolded} openTeam={screen === 'team' ? teamId : null} active={screen === 'session' ? sessionId : null} isNew={teamNew} onOpenTeam={openTeam} onOpen={openPage} />
        <div className="side__foot">
          <button className="nav" data-active={screen === 'settings' || undefined} onClick={() => setScreen('settings')}>
            <span className="nav__icon"><Icon name="settings" size={17} /></span>
            <span className="nav__label">{t('nav.settings')}</span>
          </button>
        </div>
      </nav>
      <main className="panel">
        {screen === 'feed' && <Feed onCompose={compose} pick={pick} onPicked={clearPick} teams={sideTeams} />}
        {screen === 'agents' && <Agents onCompose={compose} onOpenPage={openPage} />}
        {screen === 'teams' && <Teams onOpenTeam={openTeam} onChanged={tick} />}
        {screen === 'team' && teamId && <TeamPage id={teamId} onBack={() => setScreen('teams')} onCompose={compose} onOpenPage={openPage} onFeedPick={feedPick} onChanged={tick} />}
        {screen === 'session' && sessionId && <SessionPage id={sessionId} teams={sideTeams} onTeamsChanged={tick} onOpenTeam={openTeam} onOpenPage={openPage} onCompose={compose} onFeedPick={feedPick} onBack={() => setScreen('agents')} />}
        {screen === 'compose' && <Compose presetTo={composeTo} onSent={() => setScreen('feed')} />}
        {screen === 'settings' && <Settings tab0={settingsTab} onWelcome={() => setWelcome(true)} />}
      </main>
      {welcome && <Welcome onDone={closeWelcome} onSettings={(tab) => { closeWelcome(); setSettingsTab(tab); setScreen('settings') }} onTeams={() => { closeWelcome(); setScreen('teams') }} />}
    </div>
  )
}
