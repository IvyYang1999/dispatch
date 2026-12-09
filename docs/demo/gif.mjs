#!/usr/bin/env node
// Record one loop of a looping stage as a GIF, frame-exact.
//
//   node scripts/gif.mjs "<url>" --out demo.gif [--scale 2] [--every 80]
//        [--select .ss-stage] [--mark loop] [--poster poster.png]
//        [--frames <dir>] [--preview <png>] [--grain 800]
//        [--gifenc <dir>] [--pngjs <dir>]
//
// --poster writes the stage's reduced-motion still (its poster) at 2x;
// --frames keeps every captured frame as a PNG; --preview writes the middle
// frame as the GIF will show it (after the palette), to judge banding;
// --grain 800 stops unless the loop is a whole number of 800ms turns (a
// spinner that never stops would jump at the seam otherwise).
//
// Lives in a stageshow checkout's scripts/ folder: it bundles ../kit/clock.ts
// with esbuild and drives Chrome with playwright-core, both from that
// checkout. gifenc and pngjs are not stageshow dependencies: pass their
// package folders with --gifenc and --pngjs (default: ../node_modules).
//
// The page runs on the kit's virtual clock (kit/clock.ts, injected before
// any page code), so time only moves when this script steps it: every frame
// is the same on every run and nothing drops. It measures the loop as the
// time between two passes of --mark (an act.mark() the script calls once per
// loop), then shoots one full loop, starting at the first frame of a loop,
// every --every ms. The loop length must be a whole number of frames, or the
// GIF's seam would skip or repeat a beat; it stops and says so otherwise.
//
// After the loop it steps once more and compares that frame with the first:
// "seam: ... differs in 0 pixels" means the GIF joins exactly.
//
// Encoding: one global palette (the most common exact colors, then gifenc's
// quantizer for the shades between), then each frame after the first
// carries only the pixels that changed from the one before (the rest is the
// transparent index, drawn over the previous frame), which keeps a mostly
// still UI small.
import { build } from 'esbuild'
import { mkdirSync, writeFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { chromium } from 'playwright-core'

const here = dirname(fileURLToPath(import.meta.url))
const args = process.argv.slice(2)
const opt = (name, fallback) => {
  const i = args.indexOf(`--${name}`)
  return i >= 0 ? args[i + 1] : fallback
}
const url = args.find((a, i) => !a.startsWith('--') && !(i > 0 && args[i - 1].startsWith('--')))
if (!url) {
  console.error('usage: node scripts/gif.mjs <url> --out demo.gif [--scale 2] [--every 80] [--mark loop] [--grain 800] [--poster poster.png]')
  process.exit(2)
}
const out = resolve(opt('out', 'demo.gif'))
const scale = Number(opt('scale', 1))
const every = Number(opt('every', 80))
const select = opt('select', '.ss-stage')
const markName = opt('mark', 'loop')
const poster = opt('poster', null)
const framesDir = opt('frames', null)
const framesEvery = Number(opt('frames-every', 1))
const preview = opt('preview', null)
const gifencDir = opt('gifenc', resolve(here, '../node_modules/gifenc'))
const pngjsDir = opt('pngjs', resolve(here, '../node_modules/pngjs'))
const FPS = 50 // the clock's step: 20ms, a divisor of every frame interval used here
if ((every * FPS) % 1000) throw new Error(`--every ${every} is not a whole number of ${1000 / FPS}ms steps`)
const stepsPerFrame = (every * FPS) / 1000

const { GIFEncoder, quantize } = await import(pathToFileURL(resolve(gifencDir, 'dist/gifenc.esm.js')).href)
const { PNG } = (await import(pathToFileURL(resolve(pngjsDir, 'lib/png.js')).href)).default

// The kit's own clock, bundled to run as an init script
const bundled = await build({
  entryPoints: [resolve(here, '../kit/clock.ts')],
  bundle: true,
  write: false,
  format: 'iife',
  globalName: '__ssClockModule',
  target: 'es2020',
})
const init = `${bundled.outputFiles[0].text}\n;__ssClockModule.installVirtualClock({ fps: ${FPS}, epoch: Date.UTC(2026, 11, 8, 6, 0, 0) });`

const browser = await chromium.launch({ channel: process.env.CHROME_PATH ? undefined : 'chrome', executablePath: process.env.CHROME_PATH || undefined })
const context = await browser.newContext({ viewport: { width: 1200, height: 900 }, deviceScaleFactor: scale, colorScheme: 'light', reducedMotion: 'no-preference' })
const page = await context.newPage()
page.on('pageerror', (e) => console.error('pageerror:', e.message))
page.on('console', (m) => { if (m.type() === 'error' || m.type() === 'warning') console.error(`console ${m.type()}:`, m.text()) })

// The poster: the stage's own reduced-motion still
if (poster) {
  const still = await browser.newContext({ viewport: { width: 1200, height: 900 }, deviceScaleFactor: 2, colorScheme: 'light', reducedMotion: 'reduce' })
  const p = await still.newPage()
  await p.goto(url)
  const el = p.locator(select).first()
  await el.waitFor()
  await p.evaluate(() => document.fonts.ready)
  await p.waitForTimeout(1500)
  mkdirSync(dirname(resolve(poster)), { recursive: true })
  await el.screenshot({ path: resolve(poster) })
  console.log(`poster -> ${resolve(poster)}`)
  await still.close()
}

await page.addInitScript(init)
await page.goto(url)
const stage = page.locator(select).first()
await stage.waitFor()
await page.evaluate(() => document.fonts.ready)
// Note every mark with the virtual time it was set at
await page.evaluate((sel) => {
  const el = document.querySelector(sel)
  window.__marks = []
  new MutationObserver(() => window.__marks.push({ mark: el.getAttribute('data-mark'), at: performance.now() })).observe(el, { attributes: true, attributeFilter: ['data-mark'] })
}, select)
const step = (n) => page.evaluate((k) => window.__stageshow.clock.step(k), n)
const now = () => page.evaluate(() => window.__stageshow.clock.now())
const passes = () => page.evaluate((name) => window.__marks.filter((m) => m.mark === name).map((m) => m.at), markName)

// Run until the mark has passed three times. The first loop starts whenever
// the page loaded and may pad its end to a whole turn of something, so its
// length can differ; the loop is measured between the second and third passes
let seen = []
for (let guard = 0; guard < 90 * FPS; guard++) {
  await step(5)
  seen = await passes()
  if (seen.length >= 3) break
}
if (seen.length < 3) throw new Error(`the mark "${markName}" did not pass three times in 90s of scene time`)
const loop = seen[2] - seen[1]
console.log(`loop ${loop.toFixed(1)}ms (${(loop / every).toFixed(3)} frames of ${every}ms)`)
if (Math.abs(loop / every - Math.round(loop / every)) > 1e-6) throw new Error(`the loop is not a whole number of ${every}ms frames; pad the script's last wait`)
const frames = Math.round(loop / every)
// Anything that turns on its own through every loop (a spinner) must make
// whole turns in it, or it jumps at the seam
const grain = Number(opt('grain', 0))
if (grain && Math.abs(loop / grain - Math.round(loop / grain)) > 1e-6) throw new Error(`the loop is not a whole number of ${grain}ms turns`)

// The next loop starts one loop after the third pass. The mark sits a fixed
// time into each loop, so an offset from it carries over.
const offset = Number(opt('offset', 0))
const start = seen[2] - offset + loop
while ((await now()) + 1e-6 < start) await step(1)
// Now on the first 20ms step at or after the loop's start
const box = await stage.boundingBox()
const shots = []
for (let i = 0; i < frames; i++) {
  if (i) await step(stepsPerFrame)
  const buf = await page.screenshot({ clip: box, animations: 'allow' })
  if (framesDir && i % framesEvery === 0) {
    mkdirSync(resolve(framesDir), { recursive: true })
    writeFileSync(resolve(framesDir, `f${String(i).padStart(3, '0')}-${((i * every) / 1000).toFixed(2)}s.png`), buf)
  }
  // Kept compressed: a 2x loop decoded at once would be over a gigabyte
  shots.push(buf)
  if (i % 50 === 0) console.log(`frame ${i}/${frames}`)
}
// The seam: one more step lands on the next loop's first frame, which must be
// the first frame again, pixel for pixel
await step(stepsPerFrame)
const next = await page.screenshot({ clip: box, animations: 'allow' })
await browser.close()
const decode = (buf) => PNG.sync.read(buf)
{
  const a = decode(shots[0]).data, b = decode(next).data
  const w = decode(next).width
  let off = 0, x0 = 1e9, y0 = 1e9, x1 = -1, y1 = -1, most = 0
  for (let p = 0; p < a.length; p += 4) {
    const d = Math.max(Math.abs(a[p] - b[p]), Math.abs(a[p + 1] - b[p + 1]), Math.abs(a[p + 2] - b[p + 2]))
    if (!d) continue
    off++
    most = Math.max(most, d)
    const x = (p / 4) % w, y = Math.floor(p / 4 / w)
    x0 = Math.min(x0, x); y0 = Math.min(y0, y); x1 = Math.max(x1, x); y1 = Math.max(y1, y)
  }
  console.log(`seam: the next loop's first frame differs from this one's in ${off} pixels${off ? ` (x ${x0}-${x1}, y ${y0}-${y1}, up to ${most}/255)` : ''}`)
}
const { width, height } = decode(shots[0])
console.log(`shot ${frames} frames at ${width}x${height}`)

// One palette for the whole film, with one index left for "unchanged". A UI
// is mostly flat fills (the surface, the ground, bubbles, text), so the most
// common exact colors go in as they are, and the quantizer fills the rest
// with the shades between (shadows, antialiased edges). Without that, white
// comes out a tinted near-white and the flat areas shift.
const sample = shots.filter((_, i) => i % (scale > 1 ? 8 : 4) === 0).map(decode)
const counts = new Map()
for (const f of sample) for (let p = 0; p < f.data.length; p += 4) {
  const k = (f.data[p] << 16) | (f.data[p + 1] << 8) | f.data[p + 2]
  counts.set(k, (counts.get(k) || 0) + 1)
}
const EXACT = 64
const exact = [...counts.entries()].sort((a, b) => b[1] - a[1]).slice(0, EXACT).map(([k]) => [k >> 16, (k >> 8) & 255, k & 255])
const joined = new Uint8Array(sample.length * width * height * 4)
sample.forEach((s, i) => joined.set(s.data, i * width * height * 4))
const palette = [...exact, ...quantize(joined, 255 - exact.length, { format: 'rgb565' })].slice(0, 255)
while (palette.length < 256) palette.push([0, 0, 0])
const T = 255
// Each exact color maps to its nearest palette entry once (weighted for the
// eye: green counts most, blue least)
const nearest = new Map()
const indexOf = (r, g, b) => {
  const k = (r << 16) | (g << 8) | b
  let i = nearest.get(k)
  if (i !== undefined) return i
  let best = Infinity
  for (let j = 0; j < 255; j++) {
    const c = palette[j]
    const d = 2 * (c[0] - r) ** 2 + 4 * (c[1] - g) ** 2 + 3 * (c[2] - b) ** 2
    if (d < best) { best = d; i = j; if (!d) break }
  }
  nearest.set(k, i)
  return i
}
const applyExact = (data) => {
  const out = new Uint8Array(data.length / 4)
  for (let p = 0, q = 0; p < data.length; p += 4, q++) out[q] = indexOf(data[p], data[p + 1], data[p + 2])
  return out
}

const gif = GIFEncoder()
let prev = null
let changed = 0
shots.forEach((buf, i) => {
  const s = decode(buf)
  const index = applyExact(s.data)
  if (preview && i === Math.floor(frames / 2)) {
    const img = new PNG({ width, height })
    for (let p = 0; p < index.length; p++) {
      const c = palette[index[p]]
      img.data[p * 4] = c[0]; img.data[p * 4 + 1] = c[1]; img.data[p * 4 + 2] = c[2]; img.data[p * 4 + 3] = 255
    }
    mkdirSync(dirname(resolve(preview)), { recursive: true })
    writeFileSync(resolve(preview), PNG.sync.write(img))
  }
  if (!prev) {
    gif.writeFrame(index, width, height, { palette, delay: every, repeat: 0 })
  } else {
    const delta = new Uint8Array(index.length)
    let n = 0
    for (let p = 0; p < index.length; p++) {
      if (index[p] === prev[p]) delta[p] = T
      else { delta[p] = index[p]; n++ }
    }
    changed += n
    gif.writeFrame(delta, width, height, { delay: every, transparent: true, transparentIndex: T, dispose: 1 })
  }
  prev = index
})
gif.finish()
mkdirSync(dirname(out), { recursive: true })
writeFileSync(out, gif.bytes())
const kb = gif.bytes().length / 1024
console.log(`gif -> ${out}: ${frames} frames, ${(frames * every / 1000).toFixed(2)}s, ${width}x${height}, ${kb >= 1024 ? `${(kb / 1024).toFixed(2)} MB` : `${kb.toFixed(0)} KB`}; ${((changed / (width * height * (frames - 1))) * 100).toFixed(1)}% of pixels change frame to frame`)
