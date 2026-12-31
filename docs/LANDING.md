# Landing page direction

Chosen by Sebastian on 2026-12-22, with a request for more motion. It covers `site/` and builds on [DESIGN.md](DESIGN.md), which still decides colors, voice and the amber seam.

## Idea: one line

The whole page is a comparison, and one amber line runs through it. On the left is what you had, on the right is what Twoup shows you. As you scroll, the line moves from one comparison to the next, and you can grab it at any time. The line leads; everything else that moves answers to it, to the scroll or to the visitor.

A visitor should be able to say after five seconds: "it is a desktop app that shows me what my agents' pull requests really did".

## Rules for every section

- **The comparison is the section.** Copy introduces it in a few words. If a sentence describes something the stage already shows, cut the sentence.
- **Paired headings.** One heading in two halves, one on each side of the line: the left in `--soft`, the right in `--foreground`. In the markup it is a single `h1` or `h2` that reads well as one text.
- **Full width.** Stages touch both edges of the window, without cards, shadows or rounded corners. Sections are separated by space, not by rules.
- **Amber is the line and its handle.** Nothing else on the page is amber.
- **Real content only.** Captures and code come from the app's sample pull requests (`src/capture.rs`, `src/data.rs`) and the README. Say that they are samples. No testimonials, logos, usage figures or features that do not exist. There are no downloads until `release` is set in `site/src/config.ts`.
- **Type.** Inter 600, letter spacing -0.045em, line height 0.98. Paired headings are `clamp(44px, 5.4vw, 84px)`, and 39px up to 900px wide. Body is 16 or 17px. IBM Plex Mono is only for code, commands and repository names.

## Sections

"Rest" is where the line stops in that section, as a percentage of the window's width.

| # | Section | Rest | Left of the line | Right of the line |
| --- | --- | --- | --- | --- |
| 1 | Hero | 50% | "Your agents ship fast." The diff of the sample PR #482 | "Twoup shows you what they shipped." The page that diff produces |
| 2 | Look | 62% | "Before your agent touched it." The capture before | "After." The capture after, with what changed outlined |
| 3 | Answer | 44% | "You answer once." The request, then revision 1 of the file | "Your agent comes back with it fixed." What the agent reads, then revision 2 |
| 4 | Queue | 38% | "A list of pull requests." Titles only | "What needs you, and why." The same PRs, sorted, each with its reason |
| 5 | Numbers | 73% | "Numbers get a before too." 840 ms | "And an after." 310 ms |
| 6 | Expect | none | "What to expect before you install it" | One list of facts |
| 7 | Install | none | "Install" | The downloads and the commands |

### 1. Hero

- Under the left heading: "In this sample the diff looks fine and the checks pass. Drag the line to see the page."
- Under the right heading: "A desktop app for reviewing the pull requests your coding agents open." Then the main button, "Download v0.3.0", next to "View on GitHub", and "Linux and macOS."
- The diff is `export.ts` and `Toolbar.tsx` from the sample. It is always on a dark panel, in both themes. The capture is always light.
- What the visitor finds: 4 invoices on the screen, 1,284 rows in the file, and a PDF button nobody asked for.
- The stage starts inside the first screen at 1440 × 900 and at 390 × 844.

### 2. Look

- Three buttons under the stage change the sample: Charts upgrade (first), Date picker, CSV export. One line says what to notice: "The colors changed. You asked for the same look.", "Now it fits the screen.", "A PDF export nobody asked for, and 1,284 rows."
- Changing the sample keeps the line where it is.

### 3. Answer

- On the left, a text box with the request already written and one button, "Request changes". On the right, a terminal with `twoup reply … --wait 600`, which prints `waiting`.
- Sending prints `changes` and the request; on narrow screens it first scrolls the stage up to where its line is at rest. After 1.3 s the terminal types `twoup add …` and prints revision 2. Then the line wipes to the right and comes back, and the file goes from "1,284 rows, 212 kB" to "4 rows, 1 kB".
- Until then both sides show revision 1, and the right label is "Waiting for revision 2". "Start over" resets it.
- This section also says that Codex, Cursor or your own script can do the same.

### 4. Queue

- The same five PRs on both sides. On the left they are only titles, newest first. On the right they are in the app's order, with status, reason and age, and "Waiting 2" at the end.
- The left side is a plain list. It must not imitate GitHub's interface or claim what GitHub cannot do.

### 5. Numbers

- Two numbers up to 190px. On wide screens the line rests at 73% because 840 is 73% of 840 + 310, so the widths are the comparison.
- Under it, the option that sends them: `--metric "Page load,840,310,ms"`.

### 6 and 7. Expect and Install

- The line leaves before this part. No stage and no decoration.
- Expect is one list: Works today, Samples only, Not yet, On your machine, With GitHub, Built with. It replaces "What works today" and "It stays on your machine", and keeps their facts.
- Install keeps the requirements and commands of today's page, and changes with `release` as it does now.

## The line

One controller owns the position, `x`, as a percentage of the window's width. Sections only declare their rest, and their clipped layers read `--split`.

- **Wide screens (over 900px).** One fixed line as tall as the window, and one handle, centered on the visible part of the stage closest to the middle of the screen. Every stage clips its right side at `--split`.
- **Travel.** It eases from one rest to the next while the top of the next section goes from 92% to 42% of the window's height. It follows the scroll position, so it also works backwards and never takes over scrolling.
- **Dragging.** Works on the handle and on any stage. What the visitor moved is kept as an offset, which fades as they scroll (`offset *= exp(-pixels / 220)`), so the line returns to its route without a jump.
- **Opening.** Once, if the page opens at the top: from 94% to 50% with `--animate-open` (1.1 s after 0.25 s). A drag or a scroll takes over from where the line is.
- **Leaving.** The line fades out while the top of Expect goes from 92% to 60% of the window's height, and comes back the same way.

### Narrow screens (900px or less)

- No shared line. Each stage has its own, with its own handle, and scrolling moves it: it enters at 88% and eases to its rest while the top of the stage goes from 85% to 35% of the window's height. Scrolling up takes it back.
- The hero's stage is already on screen, so it opens as on wide screens, and then its line goes from 50% to 30% over the first 320px of scrolling.
- Dragging adds an offset that fades with the scroll, as on wide screens. Vertical scrolling always wins over a drag (`touch-action: pan-y`).
- Paired headings stack, left half first. In the hero, the "In this sample…" sentence goes right under the stage. In Answer, the request goes above the terminal.
- Captures are drawn for a narrow page (client and amount columns, both export buttons, the filters and the count). They are not a slice of the wide one.
- With large text (a window narrower than 17 of the person's own letters), what stands side by side takes more rows: the menu, the sample buttons, and the number and its unit, which start under the handle. The sides of the page stay at 16px. The letters keep the size the person chose.
- Queue rests at 4%, so the sorted list can be read whole. Numbers rests at 58%, so 310 fits.

### Reduced motion or no scripts

- One line per stage at any width, at its rest. It only moves when dragged or with the keyboard.
- Everything is complete from the start: final numbers, final order, whole headings, the whole first terminal command. No opening, travel, wipe, rolling, typing or reordering. In Answer, the second revision simply appears.
- With reduced motion, color and opacity feedback on controls stays; nothing changes position or size. If the setting changes while the page is open, whatever is running jumps to its end.
- Without scripts, both sides are still readable at their rest, and buttons that need scripts are hidden.

### Keyboard and screen readers

- There is one slider in the tab order on wide screens, and one per stage otherwise. Arrow keys move it by 4 points. Its value reads like today: "50% before, 50% after".
- Captures get a text alternative that says what changed. The diff is real text.
- Screen readers get the final number as one text; the rolling digits are `aria-hidden`. Typed commands and reordered rows are in the page whole and in their final order from the start.
- Answer announces its result once: "Revision 2. 4 rows, 1 kB."
- What a key does is immediate: the slider, the sample buttons and Copy change without a transition.
- The dim half of a heading keeps a contrast of at least 4.5:1.

## Motion

Three kinds, and nothing outside them:

- **Follows the scroll.** The position decides the state, so it works in both directions and stops when the visitor stops. The line and the outlines it crosses.
- **Plays once on arrival.** It explains something: a number that dropped, a list that was sorted. It never repeats when the visitor comes back.
- **Answers an action.** Pressing, dragging, copying, sending.

No loops, no parallax, no smooth-scrolling library, no pinned sections, and nothing that calls `preventDefault` on scroll.

### Curves and times

They live in `site/src/styles/tokens.css`. `--ease-develop`, `--animate-open` and the 150 ms default already exist there; add the rest. The time the line takes to move by itself stays in `lib/line.ts`.

| Token | Value | For |
| --- | --- | --- |
| `--ease-develop` | `cubic-bezier(0.3, 0, 0.1, 1)` | The line, when it moves by itself |
| `--ease-out` | `cubic-bezier(0.23, 1, 0.32, 1)` | What enters or answers |
| `--ease-in-out` | `cubic-bezier(0.77, 0, 0.175, 1)` | What goes from one place to another |
| `--time-press` | 120 ms | Buttons, the handle |
| `--time-state` | 180 ms | Copy, links, samples, outlines |
| `--time-enter` | 600 ms | Headings |
| `--time-sort` | 450 ms | The queue |
| `--time-roll` | 700 ms | Rolling numbers |

### By section

"Arrival" means the piece's top reaches 80% of the window's height; 45% for a piece inside a stage of a narrow screen, so the stage's line has crossed it. The rests, travel and drag of the line are in [The line](#the-line).

| Section | What moves | Trigger | Time and curve | Interrupted, or scrolling back |
| --- | --- | --- | --- | --- |
| Hero | The line opens the capture over the diff. Heading, copy and button are there from the first paint and do not move | Page opens at the top | 1.1 s after 0.25 s, `--ease-develop` | A drag or a scroll continues from where the line is. Never repeats |
| Look to Numbers | The two halves of the heading come out of the line: each is uncovered with `clip-path` from the line outwards and moves 24px. On narrow screens they are uncovered from the left, without moving | Arrival, once | `--time-enter`, `--ease-out`; the right half 60 ms later | Scrolling does not stop it. Going back leaves it whole |
| Look | Each outline of a change appears when the line uncovers it, from `scale(0.97)` and no opacity | The line crosses it, by scroll or drag | `--time-state`, `--ease-out` | Turns around from where it is; covered again, it hides |
| Look | Changing the sample crossfades the capture and the sentence, and the mark behind the pressed button slides to the new one | Click or tap | `--time-state`; `--ease-out` for the fade, `--ease-in-out` for the mark | Another click goes on from the current state to the last sample chosen |
| Answer | The terminal types `twoup reply … --wait 600`, then prints `waiting` | Arrival, once | 600 ms for the command, in one step per character | Sending finishes it at once. Going back leaves it typed |
| Answer | `changes` and the request print; the terminal types `twoup add …`; the line wipes right and comes back over revision 2; 1,284 rolls to 4 and 212 to 1 on the way back | "Request changes" | Print at 0, type at 1.3 s for 500 ms, wipe 320 ms, return 700 ms, both `--ease-develop`; digits `--time-roll`, `--ease-out` | A drag takes the line and shows revision 2 with its final numbers. Off screen, it jumps to the end. "Start over" cancels everything and resets at once |
| Queue | The right list starts in the left list's order and sorts itself: the date picker goes from fourth to second, Rewrite and Redis move down one. Then the reasons fade in | Arrival, once | `--time-sort`, `--ease-in-out`, 40 ms between rows; reasons `--time-state` | Dragging the line does not stop it. Off screen, it jumps to the end. Going back leaves it sorted |
| Numbers | The right number starts at 840 and rolls to 310. The left one stays still | Arrival, once | `--time-roll`, `--ease-out`, 60 ms between digits from the right | Off screen, it jumps to 310. Going back leaves 310 |
| Expect | Only the line, leaving | Scroll | Follows the scroll | Comes back the same way |
| Install | Only Copy and the links | Action | See below | See below |

Expect and Install are quiet on purpose: they are for reading and copying.

### Rolling numbers

- Only three: 840 to 310, 1,284 to 4 rows, and 212 to 1 kB. Dates, ages, the PR number and "Waiting 2" do not roll.
- Each digit is a column of 0 to 9 moved with `translateY` inside a clipped cell one digit wide, with tabular figures. Commas and units are still text.
- The number keeps the width of its longest value and is aligned to the right, so its unit never moves. From 1,284 to 4, the "1,28" rolls up and fades, and the 4 stays where it was. In the file of Answer, where the number is part of a line of text, the room of the columns that empty is taken back once they have rolled away.
- The final value is what the server renders. A number only goes back to its first value while it is outside the window, so nobody sees 310 turn into 840.
- It rolls on its own time and not with the scroll: stopping halfway would leave a number nobody measured.

### Small responses

Hover effects only with `@media (hover: hover) and (pointer: fine)`. All are CSS transitions, so they turn around from where they are.

| Piece | Hover | Press or change |
| --- | --- | --- |
| Buttons | Color, 150 ms | `scale(0.97)`, `--time-press`, `--ease-out` |
| Copy | Color, 150 ms | The icon crossfades to a check and the label says "Copied", `--time-state`. Back after 2 s; copying again restarts the 2 s |
| Sample switch | Color, 150 ms | The mark slides, as above |
| Handle | `scale(1.06)`, `--time-press` | `scale(0.94)` while held. The line follows the pointer with no easing, and nothing bounces on release |
| Links | The underline grows from the left with `scaleX`, `--time-state`, `--ease-out` | Color only |

### How to build it

- Animate only `transform`, `opacity` and `clip-path`, plus color on controls. Never `transition: all`.
- Use CSS transitions and `element.animate()`. Do not add Motion or another animation library: it costs about 40 kB and nothing here needs it.
- One scroll listener and one `requestAnimationFrame` for the whole page, in the line controller. Read positions first, then write. Nothing runs when nothing moves.
- Set `--split` on the visible clipped layers, not on the page: it is inherited, and changing it recalculates everything below. Move the line and its handle with `transform` directly.
- The script that plays a motion is the one that sets its starting state, and only on pieces below the window. If the script fails, is late, or the visitor lands on `#install`, the content is already complete.
- The hero's opening is CSS inside `@media (prefers-reduced-motion: no-preference) and (scripting: enabled)`.

### Budget

Measured on the production build, in Chromium with a 4× slower CPU, at 1440 × 900 and 390 × 844. Phones are also checked by hand on a real one.

| What | Limit |
| --- | --- |
| JavaScript of the whole page, gzip | 40 kB. `feat/landing-foundation` measures 28.6 kB with its copy button |
| Frames, scrolling from top to bottom and back in 10 s each way | 95% within 16.7 ms, none over 50 ms |
| Tasks over 50 ms during that scroll, a drag or the Answer sequence | 0 |
| Layout shift (CLS), whole visit | 0.01 or less |
| Largest paint (LCP) | 2.5 s or less, and at most 100 ms later than with reduced motion |
| Animation frames requested while the page is still | 0 |

## Components

Names describe the job. "Starts from" is what `feat/landing-foundation` (PR #22) had in `site/src/components/`, or the file that has since taken its place: extend it, do not write a second one. Everything interactive stays in Preact with `preact/compat`.

| Component | Needed by | Starts from | Contract |
| --- | --- | --- | --- |
| Line controller | 1 to 5 | `line/line.astro`, `lib/line.ts` (in `src/`), `twoup/seam.tsx` | Finds the sections with a rest, owns `x`, sets `--split`, draws the shared line and handle. Owns the page's only scroll listener and frame loop. Built first |
| Stage | 1 to 5 | `line/stage.tsx` | Two layers of the same size, `before` and `after`, two labels, a fixed height. Has its own line when there is no shared one |
| Paired heading | 1 to 5 | `twoup/headline.astro` | Two texts and a level. Its columns follow the section's rest. Comes out of the line on arrival, except in the hero |
| Capture | 1, 2, 3 | `demo/capture.tsx`, `demo/changed-part.tsx` | Sample (`invoices`, `file`, `charts`, `picker`), revision and width. Draws a narrow version under 600px |
| Diff | 1 | New | Lines with their kind. Never wraps; it is cut by the stage |
| Sample switch | 2 | New | Buttons with `aria-pressed`, a sliding mark, and the line that says what to notice |
| Request form, terminal | 3 | `demo/request-form.tsx`, `demo/answer.tsx` | One small state: `waiting`, `sent`, `landed`. Announces changes politely |
| Queue list | 4 | New | Rows with title, reason, age and tone; a plain variant with titles only |
| Fact list | 6 | `twoup/fact.astro` | Pairs of name and text |
| Command block | 7 | `twoup/command-block.astro` and its copy button | The one the page already has, with Copy |

Shared motion pieces, built with the controller and before the sections:

| Piece | Needed by | Contract |
| --- | --- | --- |
| Arrival | Headings, 3, 4, 5 | One `IntersectionObserver`. Tells a piece once to set its starting state, play, or jump to its end. The only place that reads reduced motion |
| Rolling number | 3, 5 | `from`, `to`, `play`. Final text for screen readers, digits for the eyes, fixed width |
| Typed line | 3 | A command that is whole in the page, uncovered with `clip-path` and `steps(characters)`. Never wraps. `finish()` |
| Sorted rows | 4 | Rows in their final order and the order they start from. Measures once, moves them with `translateY` |

Section contract: `<section data-rest="62">` with a paired heading, an optional block of copy and one stage. A section never moves the line itself, except Answer, which asks the controller for one wipe. That is enough to build sections 1 to 5 in parallel once the controller, the stage, the paired heading and the shared motion pieces exist. Sections 6 and 7 depend on none of them.

## What goes away

- The sentence about what a diff tells you: the hero now shows it.
- The second picture of the same invoices page inside the app window.
- The three numbered steps with their command blocks. The commands appear where they happen; the setup, `twoup setup`, moves next to the install commands.
- The rows with a title on the left and a paragraph on the right, and the lines between them.

## Done when

- At 1440, 768 and 390, in both themes, no text is unreadable with the line at rest, and nothing scrolls sideways.
- Each comparison can be understood without touching anything.
- It works with a mouse, touch, only a keyboard, reduced motion and no scripts.
- Every row of [By section](#by-section) was tried as written, interrupted, and scrolled back over.
- The page is within [the budget](#budget), and the numbers are in the pull request.
- Every claim is in the README, and every sample is one the app has.
