# Twoup website

One static page, built with Astro, Tailwind and shadcn/ui components on Preact. Only the line, the samples you can use and the copy buttons load JavaScript files, and the theme switch is a short script in the page; the rest is plain HTML.

```sh
npm ci
npm run dev      # http://localhost:4321, and every component at /components
npm run build    # checks types and writes dist/
npm test         # behavior and accessibility, on dist/; needs Chrome or Chromium
```

`CHROME=/path/to/browser` tells the tests which browser to use.

## Deploy

The site is meant to live at `https://twoup.sebasval.dev`, as a container. `Dockerfile` builds the page with Node and serves it with Caddy, as plain HTTP on port 80: HTTPS belongs to whatever is in front.

```sh
docker build -t twoup-site .
docker run --rm -p 8080:80 twoup-site   # http://localhost:8080
```

In Coolify:

| Setting | Value |
| --- | --- |
| Build pack | Dockerfile |
| Base directory | `/site` |
| Dockerfile | `/Dockerfile` |
| Port | `80` |

Coolify doesn't deploy when a commit lands on `main`. After a change in `site/` is merged to `main`, open the application in Coolify and press Deploy, then open https://twoup.sebasval.dev and check the change. This is also the last step of a release, when `release` in `src/config.ts` changes.

Any static host works too: run `npm ci && npm run build` with Node 22.23.4 or newer and publish `dist`.

Two optional variables, read when building, not when the container starts:

| Variable | In the container | What it does |
| --- | --- | --- |
| `SITE_URL` | `https://twoup.sebasval.dev`, or another with `--build-arg` | Adds the canonical address, the image for link previews and the sitemap. Without the container it has no default, so set it before going public. |
| `BASE_PATH` | Not used: it serves from the root | Only when the site lives in a subfolder, such as `/twoup/`. |

`Caddyfile` holds the cache rules, the security headers and the not-found page.

`dist/404.html` is the not-found page. Files in `dist/_astro/` never change under the same name, so they can be cached forever.

## When a release is out

In `src/config.ts`, set the version in `release`, now `{ version: "0.3.0" }`. The main button leads to the downloads in the install section, which are the files that `scripts/package.sh` builds. Check both links before deploying. With `release` set to `null`, the page offers to build from source instead.

## Where things are

`src/pages/index.astro` only puts the sections in order. Each section is one file with its own words, so two people can work on two of them without touching the same file:

| Part of the page | File |
| --- | --- |
| Header and navigation | `src/components/sections/header.astro` |
| Headline, main buttons, and the diff next to its page | `src/components/sections/hero.astro` |
| Before and after of three samples (`#look`) | `src/components/sections/look.astro` |
| The request, what the agent reads and the second revision (`#answer`) | `src/components/sections/answer.astro` |
| The list that says what needs you (`#queue`) | `src/components/sections/queue.astro` |
| Numbers with a before (`#numbers`) | `src/components/sections/numbers.astro` |
| What to expect (`#expect`) | `src/components/sections/expect.astro` |
| Install (`#install`) | `src/components/sections/install.astro` |
| Footer | `src/components/sections/footer.astro` |

What the page says it does should match [What works today](../README.md#what-works-today).

- `src/styles/tokens.css`: every color, size, space, radius, shadow, layer and curve, named by what it is for. It follows [docs/DESIGN.md](../docs/DESIGN.md). Components write no values of their own, and `tests/tokens.test.mjs` checks it.
- `src/components/ui/`: shadcn/ui, adjusted to the tokens. Add more with `npx shadcn@latest add <name>`, then move its sizes, colors and shadows to the tokens: the test lists what is left.
- `src/components/interior/`: from [interior.dev](https://www.interior.dev), MIT. Add more with `npx shadcn@latest add @interior/<name>`, then read the code and move it to the tokens. Leave Interior Pro out, it is paid.
- `src/components/twoup/`: what is Twoup's own, such as the seam, the headline, a block of commands or a section.
- `src/components/line/`: the shared pieces of the new landing page. See [The line](#the-line).
- `src/components/demo/`: the sample pull request. `capture.tsx` draws its pages, wide and narrow, `diff.tsx` its diff, `sample-switch.tsx` is the three buttons of Look, and `answer.tsx` what happens when you ask for changes. It only shows what the app does today: the outlines are the ones `twoup add` finds in those captures, and the commands and their output are the real ones. The agent is scripted, and the page says so. The words and coordinates are in `src/lib/sample.ts`.
- `src/reference/`: the page with every token and every component in all its states, at `/components` in `npm run dev`, the line at work at `/components/line`, and the sections that compare a list and a number at `/components/sections`, where their tests run. It is never built. A new component goes there too. Tailwind doesn't read this folder, so its pages have their own styles.
- `src/layouts/page.astro`: the metadata, and the theme before anything is painted.
- `src/assets/fonts/`: the app's Inter, cut down to the characters the page uses, and IBM's own Latin file of Plex Mono, whose license reserves the name for unmodified files. Other characters fall back to a system font.
- `src/assets/shots/`: the app's own window with the demo's pull request, taken from a debug build. Its GitHub list is sample data. The outlines are the ones the app found.
- `public/og.png`: made from the page with `npm run og`, after a build.

## The line

The pieces of [docs/LANDING.md](../docs/LANDING.md). The hero and Look use them. `npm run dev` shows them still at `/components#line` and at work at `/components/line`.

```astro
<Line />  <!-- once, right before the first section with a rest -->
<Comparison rest={38} narrow={4} id="queue">
  <PairedHeading before="A list of pull requests." after="What needs you, and why." />
  <Stage name="pull requests" labels={["Titles", "Sorted"]} className="h-120">
    <PlainList slot="before" />
    <SortedList slot="after" />
  </Stage>
</Comparison>
```

| Piece | How to use it |
| --- | --- |
| `capture.tsx` (in `demo/`) | `sample` (`invoices`, `file`, `charts`, `picker`), `after` for a revision, `outline` (or `"uncover"`), and `alt`. The file takes `rows` and `kb` for numbers that roll |
| `line.astro` | Nothing to pass. `lib/line.ts` finds the sections and moves the line. To ask for a wipe from an island: `wipe(element, swap, signal)`; aborting the signal cancels it. When the visitor moves the line over a stage, the stage says `line-taken`, and it bubbles. The first section has to rest at 50, where the opening ends |
| `comparison.astro` | `rest`, and `narrow` when it rests elsewhere up to 900 px. It takes the whole width, so put it outside of any container |
| `stage.tsx` | `before` and `after`, as slots or props, `labels`, a `name` for screen readers and a height. It needs no `client:*` |
| `paired-heading.astro` | `before`, `after` and `level`. Level 1 doesn't move |
| `rolling-number.tsx` | `from` and `to`, whole numbers from 0 up. It rolls when it arrives, or when an island changes `play`. It keeps the width of the longer one, unless `fit` |
| `typed-line.tsx` | `text` and `time`. The same, and `finish(element)` from `lib/arrive.ts` ends it |
| `data-arrive data-sort` on a list | Rows in their final order, each with `data-was`, its first place from 0. Inside, `data-reason` shows when the list is sorted |
| `data-mark` inside a stage | Shows when the line uncovers it |
| `arrive(element, piece)` | From `lib/arrive.ts`, for anything else that plays once |

Everything is complete without scripts and with reduced motion: only what is still below the window is set back, right before it plays. Times and curves are in `tokens.css`, and what they move in `motion.css`. Nothing else listens to the scroll.

## Preact, not React

`preact/compat` runs components written for React, so the ones from shadcn/ui, Radix and interior.dev work without changes. What a visitor downloads as JavaScript, compressed, measured in December 2026:

| | JavaScript |
| --- | --- |
| Before the copy button | 25.9 kB |
| Preact, with the copy button moved by CSS (this site) | 28.6 kB |
| Preact, with the copy button as interior.dev ships it, on Motion | 69.7 kB |
| React, with the same | 127.8 kB |

Most interior.dev components bring Motion with them, 41 kB here. Move simple things with CSS, as `copy-button.tsx` does, and add Motion only for what needs springs or gestures.
