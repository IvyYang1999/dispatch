# Rehearsal: dispatch-demo

The looping demo in `docs/images/demo-en.gif` and `demo-zh.gif` (and the still
`demo-poster-en.png`), built with the stageshow kit. This folder holds the
scene (`index.tsx`, `demo.css`), the GIF recorder (`gif.mjs`) and these notes.
The kit is not copied here; see "Re-film" below.

Everything on screen is made up: session names, machines, the question, the
answer and the time. No third-party logos: "Codex" and "Claude Code" are plain
text tags.

## Gold

`examples/window-row` (sessions side by side at one height, focus by depth,
only filler cut by the stage). Kept: the stage idea, the window chrome,
row and type sizes, filler-only crop. Changed: two windows instead of a row,
the Codex window (MacBook) is the hero, inset one gutter top and left and run
off the bottom; the Claude Code window (Mac mini) stands in front of its right
edge at the same height and runs off the right and bottom. Each title bar
names its machine with a laptop or desktop icon. Narrow (under 600 px) the two
stack at one width, as `examples/stacked-cards`. Motion borrowed from
`examples/ai-chat` (a question typed and sent) and `examples/subscriptions`
(one object carried from one surface into a row opening for it in another).
Look: Dispatch's light tokens; sent and received bubbles follow
`apps/desktop/src/styles.css` (`.msg--prompt` bubble on the right, accent
tint, radius 14 14 4 14; received on the left, white with a hairline).

## Beats

1. The question is typed into Codex and sent (0.7 s to about 2.7 s into the loop).
2. Codex sends a Dispatch message; a copy buds off, flies to the Mac mini and
   lands in Claude Code's transcript, turning from the sent look into the
   received look; Claude Code keeps working throughout. Status: Delivered.
3. Claude Code's reply drops in and a copy flies back to Codex.
4. Payoff: the answer sits in Codex, the status rolls to Replied, Codex
   carries on (spinner row). Held 2.3 s.
5. Reset: this loop's rows fade where they are, then fold away newest first.

Loop: 13.6 s in English, 14.4 s in Chinese (slower typing), padded to whole
0.8 s spinner turns so the GIF joins without a jump. The GIF starts 0.2 s after
the `hold` mark, so its first frame is the settled payoff.

Real strings: the question (typed, and as the message), the answer, the two
session names (`web`, `api`), the machine names (`MacBook`, `Mac mini`), the
harness tags, and the message status (`Delivered`/`Replied`,
`已送达`/`已回复`). Everything else is filler.

## Captured

- Wide 880 x 500, English and Chinese; compact at 390 (stage 358 x 640), English.
- `--states` pass on the wide stage.
- Reduced motion: the poster (`poster` prop = payoff state), filmed at 2x.
- GIFs: 2x (1760 x 1000), 80 ms frames (12.5 fps), English 170 frames
  (1.75 MB), Chinese 180 frames (1.76 MB). Seam diff 0 px for both.

## Gate

Last line of every gate run on the final version (wide en, 390 en, wide zh,
`--states`), with no fault lines printed:

`rehearsal passed (necessary, not sufficient: references/verify.md and the fresh eye in review.md still stand)`

Coverage reports "inconclusive" every time: 25 to 52 sampling gaps over 27 ms
per run, so motion inside those gaps was not judged by the checker.

## Film

Gate lines met along the way, and the fix for each:

- Typing jump in the composer -> `data-typing` on the Field while it has text.
- "Steps in its box" / "lands on a transform" on bubbles and the status ->
  `will-change: transform` so they glide on their own layer.
- Entrance and exit at the Fly handoff -> flyer and landed bubble share a class
  signature; the landed bubble fades in under the flyer, then the flyer's lift
  fades off (on `.ss-fly__lift`, because the Fly root carries an inline
  transition).
- 390: tight lines between the two windows' clipped filler -> less filler in
  the Mac mini window when compact.
- 390: uneven composer while typing a two-line question -> shorter question.
- `--states`: hard edge when a row opened -> drop reveal on the landing rows.
- Still framing: the Mac mini composer 20 px short of the edge and "Mac mini"
  cut by the crop -> 72 px right padding in that window's bar and body.
- Half-pixel glyph on the 14 px arrow in a 103 px row -> the arrow in its own
  14 x 20 box.
- Recorder: loop not a whole number of frames -> the reset pads to the next
  whole 0.8 s turn from the page's time origin, and the recorder measures the
  loop between the second and third passes of its mark.

## Review

A fresh-eye reviewer judged the previous version from frames only. Its list
and what changed:

1. Didn't read as two computers -> tops aligned, the Mac mini window runs off
   the right, machine names with device icons in both bars, every message row
   names its machine. The windows still overlap by 32 px (depth, as in the
   gold); they are not split by a visible gap.
2. Empty top-right corner -> gone (same point).
3. The payoff looked like the same panel twice -> sent and received bubbles now
   differ as in the app; the copy in the air turns from one into the other.
4. The diff block pulled the eye -> tints about halved.
5. Empty boxes -> the earlier bubble holds a line; composers have a send button
   (blue while there is a draft). No placeholder words, to keep the word count.
6. First GIF frame all gray -> the GIF starts on the payoff.
7. 390: the flying copy crossed its landing row's label -> the landing row
   opens while the copy buds off, and when stacked the label shows as the copy
   lands. The copy still crosses the lower window's title bar (it has to, to
   get from one window to the other).
8. Reset slid faded text under the spinner -> rows fade in place first; the
   fold starts halfway through the fade.
9. Landings "miss sideways" -> stands: that is the Fly's arc (x and y on two
   curves) converging onto the measured spot; frame-checked.
10. Delivered/Replied smears for 3 frames -> stands: the kit Roll's fade.
11. A blank gap before the reply -> stands: the drop reveal fills within 1 to 2
    frames.
12. 390: dark shadow band between the stacked windows -> lighter shadow.
13. Chinese: badge words sat high -> centered on the ideographs' box. The
    question mark is U+FF1F drawn by PingFang (one em wide, mark at the left
    of its box, as Simplified Chinese fonts set it); a probe confirmed the
    width.

## Assumptions

- Session names `web` and `api`; the time 14:02 is made up.
- The status words count as part of the message UI, a deliberate addition to
  the brief's list of real strings.
- 880 px is the display width; the GIFs are 2x for sharpness, so the README
  should give them `width="880"`.

## Unresolved

- The two windows touch and overlap rather than sitting apart with a gap.
- No second fresh-eye review after these fixes.

## Not checked

- The GIFs played at real speed in a browser, on GitHub's README or on Product
  Hunt (only frames, contact sheets and the seam diff were checked).
- Chinese at 390 width (gated wide only); dark mode (not built).
- Motion inside the checker's sampling gaps.

## Re-film

The kit is the stageshow skill, MIT licensed (c) 2026 Benji Taylor. Work in a
copy of the skill folder on a plain local disk, never in a synced folder.

1. Copy the skill folder to a local folder, then `npm ci` there.
2. Copy `index.tsx` and `demo.css` from this folder to
   `<stageshow>/examples/dispatch-demo/`, and `gif.mjs` to
   `<stageshow>/scripts/gif.mjs`. The playground picks the example up as
   `?capture=dispatch-demo`.
3. Start the preview:
   `node node_modules/vite/bin/vite.js playground --config playground/vite.config.ts --port 5191 --strictPort`
4. Gate (each must end `rehearsal passed`):
   - `node scripts/film.mjs "http://127.0.0.1:5191/?capture=dispatch-demo" --select '#example' --every 500 --count 28 --gate --out loop.png`
   - the same with `--width 390`
   - `"...?capture=dispatch-demo&lang=zh"` with `--count 30`
   - `--states --gate` instead of `--every/--count`
5. Record (needs `gifenc` and `pngjs`; pass their folders, or have them in the
   stageshow copy's `node_modules`):
   `node scripts/gif.mjs "http://127.0.0.1:5191/?capture=dispatch-demo" --out demo-en.gif --scale 2 --every 80 --mark hold --offset -200 --grain 800 --poster demo-poster-en.png --gifenc <dir>/gifenc --pngjs <dir>/pngjs`
   and the same with `&lang=zh` and `--out demo-zh.gif`. It prints the loop
   length, the seam diff (should be 0 pixels) and the size.
6. Don't edit files while a gate or recording runs: the dev server hot-reloads
   and spoils the take (the seam diff shows it).
