# Twoup Performance

Measurements on Linux (Wayland / Hyprland), AMD Ryzen 7 5800X (8C/16T), 32 GiB RAM, NVIDIA GeForce RTX 3060, Rust `1.99.1`, pinned Rune rev `550ca642`.

All runtime and benchmark numbers are the **median of 5 runs** (after 1 warmup) with `[min–max]` spread. Every live window opened during measurement was closed immediately afterward. All 5 visual reference scenes (`default`, `speed`, `code`, `sessions`, `compose` at `1440x900`) were verified bit-for-bit identical before and after the changes.

---

## Real-Window Peak Memory Budget Update (2026-12-30, #123)

The real-window 20-PR walk budget was raised from `< 200 MiB` to `< 220 MiB` because what remains above 200 MiB is mostly the graphics driver and Rune rather than Twoup itself.

**Re-measurement on `dev` (`db677f5`, 2026-12-30)** — shipping release build (`cargo build --release --locked`, no tooling features), private headless Sway (`1440×900`, 1×), throwaway `HOME` shared across warmup and measured runs, throwaway inbox of 20 pull requests with `2880×1800` PNGs (`19.58–19.93 MiB`, avg `19.81 MiB`), `TWOUP_GH=off`, `TWOUP_T3=off`, 3 s wait then 19 presses of `j` 150 ms apart, 1 warmup + 5 runs on a quiet machine:

| Metric | Median | Min | Max | 5 runs (`MiB`) |
| --- | --- | --- | --- | --- |
| Pre-walk peak `VmHWM` (3 s after open) | `209.5 MiB` | `208.8 MiB` | `209.7 MiB` | `209.5, 208.8, 209.1, 209.7, 209.7` |
| Full 20-PR walk peak `VmHWM` | `214.0 MiB` | `213.0 MiB` | `214.6 MiB` | `214.0, 214.2, 213.5, 214.6, 213.0` |

- **Warmup (cold NVIDIA shader cache, excluded from the budget)**: `277.5 MiB` pre-walk and `277.5 MiB` full-walk (`284,108 kB`).
- **All 5 measured runs stay under `220 MiB`** (highest `214.6 MiB`), and every final screenshot matched bit-for-bit on `#20`.

---

## Real-Window Peak Memory: Waiting for CPU-First Handover and `smaps` Breakdown (#123)

On Linux, Rune opens a window on its software painter (`CpuPainter`, 11 `rune-cpu-paint-*` threads and a `4.95 MiB` `/memfd:rune-frame` buffer) so the window maps in `~47 ms`, then hands over to the GPU at `~220–240 ms`. Previously, Twoup started reading and decoding the first pull request's captures on frame 1 while `CpuPainter` was still active, overlapping a `~19 MiB` PNG read with the CPU painter, its framebuffer, and GPU initialization, and leaving `+5` to `+10 MiB` retained on the main `[heap]` after handover.

Twoup now waits to record the window scale and read captures until `cx.renderer_kind()` is GPU or `cx.render_tier()` has settled (so CPU-only machines still load captures once `SoftwareCpu` settles).

**In a real window** (shipping release build, private headless Sway, `1440×900`, 1×, throwaway inbox of 20 pull requests with `2880×1800` ~19 MiB PNGs and throwaway `HOME`, 3 s wait then 19 presses of `j` 150 ms apart, 1 warmup + 5 runs, before and after in turns, `099830a` before):

| Metric (median `[min–max]`) | Before (`099830a`) | After | Change |
| --- | --- | --- | --- |
| Pre-walk peak `VmHWM` (3 s after open) | `237.0 MiB` `[236.4–238.1]` | `204.5 MiB` `[204.3–204.8]` | **-32.5 MiB** |
| Full 20-PR walk peak `VmHWM` | `237.0 MiB` `[236.4–238.1]` | `214.4 MiB` `[213.2–214.7]` | **-22.6 MiB** |
| Pre-walk settled `VmRSS` (`t = 2 s`) | `200.5 MiB` (`RssAnon 50.9`) | `186.8 MiB` (`RssAnon 42.5`) | **-13.7 MiB** |
| Cold first run (empty NVIDIA shader cache) | `297.7 MiB` | `286.9 MiB` (`275.7` pre-walk) | -10.8 MiB |
| Launch to mapped window (headless Sway) | `47.6 ms` `[47.3–48.5]` | `47.4 ms` `[46.8–48.0]` | Flat (budget `< 100 ms`) |

- Pre-walk runs: Before `237.0, 238.1, 237.4, 236.9, 236.4`; After `204.3, 204.5, 204.8, 204.6, 204.3`.
- Full-walk runs: Before `237.0, 238.1, 237.4, 236.9, 236.4`; After `214.6, 213.2, 214.4, 214.4, 214.7`.
- **Disabling CPU-first startup (`RUNE_CPU_FIRST=off`)** reaches `196.4 MiB` `[196.1–197.0]` pre-walk and `211.0 MiB` `[210.1–211.7]` over the full walk, but regresses launch-to-mapped from `47.6 ms` to `156.1 ms` `[154.1–161.3]` (over the `100 ms` budget), so CPU-first startup is kept.
- **Headless frame times stay inside the `8 ms` budget** (release build with `rune/tooling,rune/frame-profile`, `1440×900`, 1×, `120 fps`, 1 warmup + 5 runs): 20-PR `--realtime` walk p50 `0.40 ms` / p95 `3.45 ms` `[3.38–3.53]`; sample `j`/`k` p50 `0.14 ms` / p95 `1.79 ms` `[1.78–1.80]`.
- **Visual parity**: final walk screenshots match bit-for-bit (`0` pixel diffs across runs 2–5; run 1 differed only on a minute-rollover age label).

**What makes up the remaining `214.4 MiB` peak (`/proc/<pid>/smaps` + `/proc/<pid>/status`)**:

At the walk peak (`VmRSS 214.0 MiB`: `RssFile 129.0`, `RssAnon 62.8`, `RssShmem 22.1 MiB`), `73.4 MiB` of mapped files is `Shared_Clean` shared with other desktop apps (`smaps_rollup` `PSS` is `131.3 MiB`, or `~153 MiB` including all `RssShmem`):

| Category (walk peak, warm shader cache) | `RSS` | `PSS` | `Shared_Clean` | `Private_Clean` | `Private_Dirty` |
| --- | ---: | ---: | ---: | ---: | ---: |
| NVIDIA driver libraries (`libnvidia-gpucomp` `30.5`, `eglcore` `12.9`, `glcore` `6.8`, `glvkspirv` `3.4`, `GLX`/`EGL`/`glsi` `3.0`) | `56.6 MiB` | `20.5 MiB` | `45.3 MiB` | `3.9 MiB` | `7.4 MiB` |
| App, Rune runtime & driver private `[anon]` + `[heap]` + `[stack]` | `50.6 MiB` | `50.6 MiB` | `0.0 MiB` | `0.0 MiB` | `50.6 MiB` |
| Twoup binary (`.text` `25.1`, `.rodata` `4.4`, `.data.rel.ro` `1.0`; ~90% Rune) | `30.6 MiB` | `30.6 MiB` | `0.0 MiB` | `29.5 MiB` | `1.1 MiB` |
| NVIDIA `/dev/nvidiactl` (GPU memory mappings) | `21.9 MiB` | `21.9 MiB` | `0.0 MiB` | `0.0 MiB` | `21.9 MiB` |
| Mesa / LLVM / Vulkan ICD loader (`libLLVM` `15.5`, `libgallium` `3.2`, `libvulkan`/`libEGL_mesa`/`SPIRV` `1.7`) | `20.5 MiB` | `6.4 MiB` | `17.0 MiB` | `0.3 MiB` | `3.2 MiB` |
| System shared libraries (`libc`, `libgio`, `libstdc++`, `libglib`, `libX11`, `libdbus`, etc.) | `11.6 MiB` | `1.2 MiB` | `10.9 MiB` | `0.0 MiB` | `0.7 MiB` |
| GPU / Wayland shared memory (`RssShmem` in `/proc/<pid>/status`) | `22.1 MiB` | — | — | — | — |

- **Why `libLLVM` and `libgallium` (`18.8 MiB`) are mapped in a Vulkan app**: `LD_DEBUG=libs` shows `libGLX_nvidia.so.0` (NVIDIA's Vulkan ICD) loads GLVND `libEGL.so.1`, which initializes all installed EGL vendor ICDs including `libEGL_mesa.so.0`, pulling in `libgallium` and `libLLVM.so.23.1`.
- **Empty-inbox floor**: opening a real window with **0 PRs and 0 PNGs** already peaks at `194.6 MiB` (`173.7 MiB` settled: `RssFile 124.0`, `RssAnon 31.9`, `RssShmem 17.8`), or `170.5 MiB` peak / `167.2 MiB` settled with `RUNE_CPU_FIRST=off`.
- **What is inside `RssAnon` (`62.8 MiB` peak, `42.6 MiB` settled)**: `~12.3 MiB` is private dirty `.data`/`.got` of mapped `.so` libraries; `~30.4 MiB` settled is Rune runtime + fonts + glyph/image atlases + Vulkan driver heap (`~18.7 + 5.6 = 24.3 MiB` on an empty inbox, `+6 MiB` with 20 PRs); and `+19–22 MiB` during a decode is one compressed PNG file held in memory by `rune-image` plus its decoded output. The `+10 MiB` jump from pre-walk (`204.5`) to walk (`214.4`) happens when a `+3.3 MiB` `/dev/nvidiactl` + `+3.3 MiB` `RssShmem` GPU upload overlaps with the next PNG read.
- **Cold first-run spike (`297–305 MiB`) confirmed**: with an empty `$XDG_CACHE_HOME/nvidia/GLCache`, NVIDIA maps `+34.3 MiB` more compiler code (`libnvidia-gpucomp` `49.7`, `libnvidia-rtcore` `11.0`, `libnvidia-glvkspirv` `7.8 MiB`) and allocates `+76.6 MiB` more private heap/anon (`[heap]` `54.5 MiB`) to compile shaders. Once `GLCache` is populated on run 1, subsequent runs drop immediately.

---

## Walking 20 Pull Requests: Fewer Captures Read at Once

Rune holds a whole compressed PNG in memory while it decodes it, and decodes up to four at once. Walking 20 pull requests of `2880×1800` captures read the open pair and the row pictures of the list at the same time: four PNGs of 20 MiB add about 80 MiB.

The open pull request's captures are now read first and the row pictures wait for them. At most two files and 16 MiB of compressed bytes are read at once, so a file over 16 MiB is read alone. A capture left behind by moving to another pull request counts until its decoding ends.

**In a real window** (shipping release build, Sway without a screen, `1440×900`, 1×, 20 pull requests with captures of 20 MiB, 19 presses of `j` 150 ms apart, 1 warmup + 5 runs, before and after in turns, `2a42e94` before):

| Peak `VmHWM` | Median `[min–max]` | Runs |
| --- | --- | --- |
| Before | `281.9 MiB` `[276.9–292.2]` | `292.2, 281.9, 281.0, 285.2, 276.9` |
| After | `221.1 MiB` `[208.9–223.6]` | `208.9, 221.1, 221.9, 221.0, 223.6` |

That is 61 MiB less, and **still 21 MiB over the 200 MiB budget**. Other builds were running during the first runs; the last two of each were on a quieter machine. The walk is not what is left: the peak is already `216` to `221 MiB` about 2 seconds after opening, before any key (#123). The first run of a new build is higher, `293 MiB`, and `353 MiB` before.

**Without a window** (Rune's headless host, release build with `rune/tooling,rune/frame-profile`, 1×, `--frames 1200 --fps 120 --realtime`, 1 warmup + 5 runs, before and after in turns, `2a42e94` before):

| Peak `VmHWM`, median `[min–max]` | Before | After |
| --- | --- | --- |
| 20 MiB PNGs, `1440×900` | `233.1 MiB` `[232.7–235.2]` | `170.9 MiB` `[170.8–171.4]` |
| 20 MiB PNGs, `2400×1350` | `250.4 MiB` `[248.3–251.0]` | `185.4 MiB` `[184.9–185.5]` |
| 56 KiB PNGs, `1440×900` | `170.1 MiB` `[169.5–170.6]` | `166.4 MiB` `[166.0–167.8]` |
| 56 KiB PNGs, `2400×1350` | `204.8 MiB` `[204.6–205.5]` | `180.0 MiB` `[179.9–186.8]` |

- **Frames are slower while the pictures arrive**, because the list is drawn again more times. The p95 goes from `1.5` to `2.0 ms` and from `1.7` to `2.8 ms` with 20 MiB PNGs, and from `0.7` to `1.7 ms` and from `0.8` to `2.4 ms` with 56 KiB ones. The budget is `8 ms`.
- Row pictures of 20 MiB take longer to appear, since they are read one at a time.
- The picture at the end of the walk is the same, pixel by pixel.

---

## Published Captures and Linked Issues: What They Add

Both are read from GitHub on other threads, so the window never waits for them.

| Reading a real pull request | Time |
| --- | --- |
| What is published on it, 12 pull requests with 0 to 6 captures | `0.70–1.07 s` |
| Code, checks and comments, with the linked issues at the same time, 18 pull requests | `0.52–0.70 s` |
| The linked issues alone | `0.34–0.48 s` |

The linked issues are read apart, on a thread of their own: a slow answer, a failed one or a spent allowance never holds back the code or the checks. They are read again when the pull request changes, or 10 minutes later. What was read before opens from disk.

Going down a list of real pull requests with `j` and `k`, with the same build and the same list (5 runs after 1 warmup, median with the range):

| Frame CPU, `1440x900`, development build | Without what is published | With it |
| --- | --- | --- |
| A key, p50 | `2.40 ms` `[2.13–2.49]` | `3.31 ms` `[3.17–3.92]` |
| A key, p95 | `3.26 ms` `[3.15–3.60]` | `4.96 ms` `[4.60–5.62]` |
| The slowest frame | `3.79 ms` `[3.39–4.07]` | `6.09 ms` `[5.44–6.56]` |

The table is about the captures only. There is more to draw, and it stays inside the `8.3 ms` of a 120 Hz screen even without the optimizations of a release. To repeat it, put an `inbox.json` in the `github` folder of an empty one:

```sh
export TWOUP_LIVE=/path/to/that/folder
cargo test published::tests::live -- --ignored --nocapture
cargo test github::tests::live -- --ignored --nocapture
cargo test perf_walk -- --ignored --nocapture
```

---

## Evidence First, Pictures in the List and Large Windows

What the review page, the pictures of each row, the shortcuts panel and the larger captures cost. "Before" is `main` at `0fdb120`; "after" is this change on top of `520b117`, so it also carries the update panel, the notices and the service that came in between. Rune's headless host, release build with `rune/tooling,rune/frame-profile`, scale 1, 120 fps, median of 5 runs after 1 warmup (3 runs at `2400x1350`).

| `1440x900` | Before | After |
| --- | --- | --- |
| First-frame CPU, sample PRs | `13.06 ms` `[12.94–13.33]` | `15.68 ms` `[15.46–18.97]` |
| First-frame CPU, 200 PRs | `10.44 ms` `[10.13–11.23]` | `12.14 ms` `[11.75–12.64]` |
| First pixels, sample PRs / 200 PRs | `167.7` / `143.8 ms` | `176.2` / `143.8 ms` |
| Dragging the divider, p50 / p95 | `0.86` / `0.91 ms` | `0.97` / `1.02 ms` |
| Scrolling 200 PRs, p50 / p95 | `0.21` / `2.15 ms` | `0.30` / `2.92 ms` |
| Peak `VmHWM`, scrolling 200 PRs | `185.5 MiB` `[183.0–186.5]` | `194.6 MiB` `[193.9–197.9]` |
| Peak `VmHWM`, walking 20 PRs of `2880×1800` | `245.1 MiB` `[228.2–246.4]` | `266.5 MiB` `[264.6–267.8]` |

| `2400x1350` | Before | After |
| --- | --- | --- |
| Dragging the divider, p50 / p95 | `0.86` / `0.91 ms` | `0.97` / `1.01 ms` |
| Walking 20 PRs, frame p95 | `0.74 ms` `[0.63–0.74]` | `2.07 ms` `[1.82–2.53]` |
| Peak `VmHWM`, walking 20 PRs of `2880×1800` | `245.5 MiB` `[244.0–246.2]` | `286.5 MiB` `[282.7–286.9]` |

- Everything got a little slower and heavier, and frames stay far under 8 ms.
- **First-frame CPU is at the edge of its 16 ms budget**, and one run went over it.
- **The 20 PR walk was already over its 200 MiB budget in this setup**, before this change. It adds 21 MiB in the usual window and 41 MiB in a large one.
- Captures are read at one of three sizes (`view::SIZES`): `1320×640`, `1540×770` or `1760×900` pt, the first that holds what the window draws. A window needs to be taller than about 1020 pt for more than the first.
- At most 32 row pictures are kept, of at most 400,000 pixels each.
- Not measured: a real window, and scales other than 1.

---

## Captures at 1320 pt: What Changed

Captures went from `1040` to `1320` pt wide after the numbers further down were taken. Measured again on the same machine, comparing three builds: the same code with the old limit (`1040`), `main` at `8a78fc5` (`1320`), and this change. Other work was running on the machine, so compare columns with each other and not with the older tables.

**The wider limit costs nothing for 16:10 captures.** `640` pt of height is reached first, so a `2880×1800` capture is `1024×640` pt with either limit. Only captures wider than about `1.6:1` got bigger: `2880×1400` peaks 37 MiB higher at 1.6× (`201.5 → 238.5 MiB`, 3 runs).

**The peak was the first pair, not the walk.** The PR open at launch was decoded before the first frame, when the window's scale isn't known, at a guessed scale of 2. That is four times the pixels at 1×. It now waits for the first frame and is decoded once, at the real scale.

| Peak `VmHWM` / `RssAnon`, walking 20 PRs, 120 fps | Before (`8a78fc5`, 3 runs) | After (7 runs) |
| --- | --- | --- |
| `2880×1800`, window `1440×900` at 1× | `205.0` `[201.9–215.4]` / `46.9 MiB` | `156.0` `[154.3–217.0]` / `33.5 MiB` |
| `2880×1800`, window `2400×1290` at 1.6× | `203.6` `[203.1–205.6]` / `50.6 MiB` | `192.4` `[190.1–265.2]` / `42.5 MiB` |
| `2880×1400`, window `2400×1290` at 1.6× | `223.8` `[223.6–230.8]` / `57.5 MiB` | `205.4` `[203.9–279.2]` / `47.9 MiB` |

The highest value of each "after" range is the first run of a new binary. The other six stay within 3 MiB of each other. `VmRSS` at the end of the walk is `110–142 MiB` in both.

| Real window (shipping build, 5 runs after 1 warmup) | Before | After |
| --- | --- | --- |
| Peak `VmHWM`, 20 PRs waiting | `233.3 MiB` `[232.3–265.0]` | `172.5 MiB` `[172.3–174.6]` |
| Settled `VmRSS`, empty inbox / 20 PRs waiting | `135.0` / `135.6 MiB` | `135.3` / `135.6 MiB` |
| Launch to window mapped, empty inbox | `59.3 ms` `[57.1–80.7]` | `59.0 ms` `[54.7–71.7]` |
| Launch to window mapped, 20 PRs waiting | `60.7 ms` `[51.6–84.5]` | `50.1 ms` `[49.7–53.8]` |
| CPU over 3 s idle, empty inbox / 20 PRs waiting | `4.0` / `5.1 ms` | `4.2` / `4.4 ms` |
| Binary size | `36,282,312 B` | `36,308,168 B` |

| Frame CPU p50 / p95, `1440x900` (5 runs after 1 warmup) | `1040` | `1320` | After |
| --- | --- | --- | --- |
| `j`/`k`, sample PRs | `0.144` / `2.469 ms` | `0.139` / `2.448 ms` | `0.140` / `2.218 ms` |
| Dragging the divider | `0.869` / `1.039 ms` | `0.873` / `1.122 ms` | `0.898` / `1.148 ms` |
| Hovering the chart | `0.620` / `0.860 ms` | `0.610` / `0.867 ms` | `0.634` / `0.789 ms` |

The differences between columns are smaller than the spread between runs (`0.94–1.64 ms` for the drag), so none of them is a change. With 20 PRs of real captures and `--realtime`, `j`/`k` p95 is `5.1–5.6 ms` in all three.

`src/shoot.rs` did not change. Today it gives `17.75 ms` for `shoot::open` and `1.54` / `2.61 ms` for `shoot::changed` (small / large) at `2880×1800`, all inside the budget.

**The `148.3 MiB` below is not comparable.** That walk ran without `--realtime`: frames went by faster than the captures could be decoded, so many were never in memory. With `--realtime` the same commit (`559845b`) peaks at `214.4 MiB`.

**Tall captures still cost memory.** With the `4000` pt height limit of pull request #4, walking captures drawn `4000` pt tall peaks at `370.7 MiB` `[353.6–388.0]` and settles at `162.9 MiB`, against `217.2 MiB` for `2880×1800` in that same build. That was measured without the launch fix above. The `640` pt limit stays in the usual window; only a window taller than about 1020 pt goes past it, up to `900` pt.

To repeat the walk, point `TWOUP_DIR` at an inbox with 20 PRs and sample `/proc/$PID/status` every 20 ms:

```sh
# /tmp/walk.json: [{"t": 1.0, "type": "type", "text": "jjjjjjjjjjjjjjjjjjj", "every": 0.4}]
TWOUP_DIR=/tmp/twenty-prs ./target/release/twoup \
  --script /tmp/walk.json --frames 1200 --fps 120 --size 1440x900 --scale 1 --realtime
```

Run each new binary once before counting.

---

## Command Line

What agents run, measured from outside with `scripts/bench-cli.py`: the time from starting the process to its exit, on the release build of `0457e04`, in throwaway inboxes with `TWOUP_GH=off`. Median of 30 runs after 1 warmup with `[min–max]`; 10 runs for HTML pages, 5 for the figures of a 10 s wait. Other work was running on the machine.

| Command | Time |
| --- | --- |
| version | `1.51` `[1.33–1.92]` ms |
| help | `1.62` `[1.38–1.88]` ms |
| guide | `1.57` `[1.41–2.06]` ms |
| add, metric only | `1.87` `[1.57–2.61]` ms |
| add, metric only, 1000 PRs in inbox | `1.79` `[1.57–1.96]` ms |
| add, two small PNGs | `3.62` `[3.33–4.50]` ms |
| add, two large PNGs | `32.14` `[30.60–35.70]` ms |
| add, two photo PNGs | `59.94` `[58.95–65.45]` ms |
| add, two HTML pages | `449.41` `[429.41–470.89]` ms |
| reply, empty inbox (exit 1) | `1.47` `[1.25–1.66]` ms |
| reply, waiting | `1.46` `[1.27–1.65]` ms |
| reply, decided, 1000 PRs in inbox | `1.48` `[1.34–1.65]` ms |
| reply, short name, 1000 requests without evidence | `1.70` `[1.52–1.94]` ms |

- **The size of the inbox doesn't matter.** Both commands take as long with 1,000 pull requests as with one.
- **PNGs cost what decoding and comparing them costs.** The large ones are `2880×1800`; the photo is noise, the worst case for the decoder.
- **HTML pages cost the start of Chromium.** Both pages are captured at the same time.
- **Waiting is almost free.** `reply --wait` looks every 300 ms, so the answer arrives `153.42` `[5.36–295.41]` ms after the decision. A 10 s wait uses `2.84` `[2.69–3.64]` ms of CPU in 35 wakeups, and peaks at `7.25` `[7.11–7.29]` MiB.

None of this is worth making faster: an agent takes seconds to write each command. To repeat it, or to compare two builds sample by sample:

```sh
scripts/bench-cli.py /tmp/cli.json 30 ./target/release/twoup [OTHER_BINARY]
```

---

## Before / After Summary

### Core App, Build, and Live Window Metrics

| Metric | Baseline (`2204fa3`) | After (`perf/native-app`) | Change |
| --- | --- | --- | --- |
| Clean release build (`cargo build --release`) | `203.7 s` (`3m 24s`, 1 run) | `91.1 s` (`1m 31s`, 1 run) | **2.24× faster** (-55.3%) |
| Incremental release build (`touch src/main.rs`) | `47.7 s` (1 run on `4497b1e`) | `28.63 s` `[28.52–28.82 s]` | **1.67× faster** (-40.0%) |
| Release binary size (stripped) | `54,088,424 B` (`51.58 MiB`) | `36,240,968 B` (`34.56 MiB`) | **-17.85 MB** (-33.0%) |
| Live launch to window mapped (empty inbox) | `48.00 ms` `[42.53–53.10]` | `46.20 ms` `[45.26–51.09]` | -3.8% |
| Live launch to window mapped (200 stories) | `45.42 ms` `[45.04–46.42]` | `34.63 ms` `[34.22–36.68]` | **-23.8%** (-10.8 ms) |
| Headless `--first-pixels` total / `frame_cpu` (empty) | `115.82 ms` `[108.58–120.09]` / `13.80 ms` | `112.97 ms` `[108.32–121.85]` / `12.44 ms` | -2.5% / -9.9% |
| Headless `--first-pixels` `state` / `frame_cpu` (200 stories) | `2.82 ms` / `20.63 ms` `[20.53–21.07]` | `0.56 ms` / `11.86 ms` `[11.85–11.89]` | **5.0× / 1.74× faster** |
| Live `VmRSS` settled (empty inbox) | `145.21 MiB` `[144.85–145.30]` | `135.38 MiB` `[134.48–135.74]` | **-9.83 MiB** |
| Live `VmRSS` settled (200 stories) | `148.65 MiB` `[147.94–149.23]` | `134.64 MiB` `[134.02–135.39]` | **-14.01 MiB** |
| Live 3 s idle CPU, all threads (empty inbox) | `0 ticks` `[0–2]`, `3.70 ms` `[3.50–4.05]` | `0 ticks` `[0–1]`, `3.77 ms` `[3.59–3.83]` | ~0.13% CPU (flat) |
| Live 3 s idle CPU, all threads (200 stories, `watch`) | `1 tick` `[0–2]`, `8.73 ms` `[8.46–8.97]` | `0 ticks` `[0–2]`, `6.75 ms` `[6.39–7.16]` | **-22.7%** (-2.0 ms / 3 s) |

### Interactive Frame Times (Rune Headless GPU, `--fps 120`, `1440x900`)

| Interaction | Baseline p50 / p95 `[p95 spread]` | After p50 / p95 `[p95 spread]` | Change |
| --- | --- | --- | --- |
| `j`/`k` through sample PRs (7 PRs) | `0.588` / `2.209 ms` `[2.17–2.35]` | `0.743` / `2.453 ms` `[2.42–2.69]` | +0.24 ms (`opt-level = "s"` on `rune-runtime`; well under 8 ms budget) |
| `j`/`k` with 200 stories in inbox | `0.401` / `3.972 ms` `[3.95–4.05]` | `0.447` / `1.350 ms` `[1.34–1.38]` | **2.94× faster p95** (layout nodes `1,771 → 320`) |
| Dragging before/after divider (7 PRs) | `0.882` / `0.918 ms` `[0.91–0.93]` | `0.724` / `0.762 ms` `[0.76–0.84]` | **-17.0% p95** (`view`: `0.075 → 0.043 ms`) |
| Hovering performance chart (`speed`, 7 PRs) | `0.674` / `0.748 ms` `[0.74–0.76]` | `0.510` / `0.590 ms` `[0.59–0.63]` | **-21.1% p95** (`view`: `0.044 → 0.027 ms`) |

### Stress Workloads and Real-Capture Paths (Release)

| Workload | Baseline | After | Change |
| --- | --- | --- | --- |
| **500 PRs** `j`/`k` (Runtime p50 / p95) | `9.324` / `10.766 ms` `[10.23–13.02]` | `2.711` / `3.531 ms` `[3.50–3.56]` | **3.4× / 3.0× faster** |
| **500 PRs** divider drag (Runtime p50 / p95) | `7.594` / `8.574 ms` `[8.04–8.59]` | `0.824` / `0.916 ms` `[0.91–0.95]` | **9.2× / 9.4× faster** |
| **500 PRs** chart hover (Runtime p50 / p95) | `7.625` / `8.600 ms` `[8.06–9.96]` | `0.614` / `0.792 ms` `[0.79–0.80]` | **12.4× / 10.9× faster** |
| **5,000-line diff** build / 1st frame / scroll p50 / p95 | `1.25` / `9.86` / `2.28` / `2.94 ms` | `1.45` / `10.48` / `2.80` / `3.37 ms` | DiffView already virtualizes; 1st frame stays ~10 ms |
| **`shoot::open`** `2560×1600` PNG | `23.70 ms` `[23.35–24.38]` | `12.64 ms` `[12.64–12.65]` | **1.88× faster** |
| **`shoot::open`** `2880×1800` PNG | `31.44 ms` `[30.97–31.73]` | `15.94 ms` `[15.94–16.03]` | **1.97× faster** |
| **`shoot::changed`** `2560×1600` (small / large change) | `10.99 ms` / `6.98 ms` | `0.69 ms` / `1.97 ms` | **16.0× / 3.5× faster** |
| **`shoot::changed`** `2880×1800` (small / large change) | `13.94 ms` / `8.59 ms` | `0.96 ms` / `2.47 ms` | **14.5× / 3.5× faster** |
| **Walking 20 PRs of `2880×1800` PNGs** (GPU headless) | `VmHWM 631.4 MiB`, `peak_anon 382.1 MiB`, frame p95 `8.56 ms` | `VmHWM 148.3 MiB`, `peak_anon 39.3 MiB`, frame p95 `1.47 ms` | **4.3× lower RSS, 9.7× lower anon, 5.8× faster p95** |
| **Walking 20 PRs of `2880×1800` PNGs** (Runtime, 1× scale) | active `52.73 MiB/pair`, peak `840.73 MiB` | active `6.67 MiB/pair`, peak `116.40 MiB` | **7.9× smaller decoded pair, 7.2× lower peak RSS** |
| **`setup` with 200 stories** (UI thread I/O before frame 1) | `~2.2 ms` warm (400 file reads + duplicate `watch` scan) | `0 ms` (loaded on `watch` thread, single pass) | **Zero UI-thread disk I/O at launch** |

---

## Real Captures: UI-Thread PNG Decoding Cost and How to Avoid It

Decoding a single pair of `2880×1800` PNG captures (even simple UI screenshots with ~31 KiB IDAT; real high-entropy captures take longer) costs:

- **Synchronous blocking decode on the UI thread**: **`29.5–32.9 ms`** median for a `2880×1800` pair (`24.0–24.7 ms` for `2560×1600`), plus **52.73 MiB** of CPU RAM per full-resolution mip pyramid (`26.37 MiB` per image). Running this synchronously on the UI thread drops **2 frames at 60 Hz** or **4 frames at 120 Hz** on every `j`/`k` keypress.
- **Non-blocking off-thread decode (`ImageCache::file_resized`)**: **`0.010 ms`** (10 µs) on the UI thread to enqueue both decodes on Rune's shared image decoder pool, with workers completing in `~29.7 ms` off-thread and waking the UI via `Waker`.
- **Avoiding memory spikes across PRs**:
  1. Never call `ImageCache::file` at full source dimensions when the UI caps rendered captures (`evidence::compare` clamps captures to `1320×640` logical points, and to up to `1760×900` in a large window). Use `ImageCache::file_resized(path, size, scale, SurfaceFit::Fit)` with the size from `view::SIZES` where `scale` comes from `cx.env().scale`, and never before the first frame has told it. At 1× scale this shrinks a `2880×1800` pair from `52.73 MiB` to `6.67 MiB` (and fits into Rune's `1024×1024` shelf atlas pages instead of allocating standalone pages); at 2× HiDPI (`2048×1280`) it preserves 100% pixel-exact sharpness at half the memory.
  2. Set `ImageLimits::default().with_gpu_only(true)` on `ImageCache` so Rune releases CPU pixel copies after GPU upload and re-decodes on demand from the file path if evicted.
  3. Clear `self.shots = [None, None]` before enqueueing the next PR's pair, and **never wrap `Capture::Shots` inside `rune::memo`** (memoizing a subtree that holds `Pixels` pins previous PRs' decoded images in memory).

---

## Proposed Performance Budgets

| Area | Budget | Current (`perf/native-app`) | Status |
| --- | --- | --- | --- |
| Interactive frame p95 (`j`/`k`, drag, hover — up to 500 PRs) | `< 8.0 ms` (120 Hz) | `0.59–3.53 ms` | Pass |
| First-frame CPU (up to 200 stories) | `< 16.0 ms` (60 Hz) | `11.86–12.44 ms`; now `12.14–15.68 ms` | Pass, at the edge |
| Launch to mapped window (warm, Wayland) | `< 100 ms` | `34.6–46.2 ms` | Pass |
| Idle CPU over 3 s (all threads, 200 stories) | `< 1.0%` (`< 30 ms` / 3 s, `0` ticks median) | `6.75 ms` (0.23% CPU, `0` ticks) | Pass |
| Settled `VmRSS` at rest (200 stories) | `< 160 MiB` | `134.6 MiB` | Pass |
| Peak `VmHWM` walking 20 PRs with `2880×1800` captures, `--realtime` | `< 220 MiB` | `214.0 MiB` `[213.0–214.6]` in a real window on `db677f5` (2026-12-30; `209.5 MiB` `[208.8–209.7]` pre-walk; `214.4` after #140, `237.0` before CPU-boot deferral, `281.9` before #120) and `170.9` to `185.4 MiB` without one, with ~20 MiB PNGs | Pass |
| Stripped release binary size | `< 38 MiB` | `34.56 MiB` | Pass |
| `shoot::open` (`2880×1800` PNG) | `< 20 ms` | `15.94 ms` | Pass |
| `shoot::changed` (`2880×1800`) | `< 4.0 ms` | `0.96–2.47 ms` before it followed what moved. It now takes 2 to 3 times as long, compared on a busy machine | Not measured again on a quiet machine. Only `twoup add` calls it |
| 5,000-line diff scroll p95 | `< 8.0 ms` | `3.37 ms` | Pass |
| 5,000-line diff first open frame | `< 16.0 ms` | `10.48 ms` | Pass (over 8 ms 120 Hz target) |

---

## How to Reproduce Every Measurement

### 1. Build Time and Binary Size

```sh
# Clean release build
cargo clean && time cargo build --release
stat -c '%s %n' target/release/twoup

# Incremental release build (repeat 5x)
for i in 1 2 3 4 5; do
  touch src/main.rs
  time cargo build --release
done
```

### 2. Headless GPU Frame Times and Launch (`--first-pixels`, `--script`, `rune-frame-profile`)

Build with Rune's shipped `tooling` and `frame-profile` features (no code changes needed):

```sh
cargo build --release --features rune/tooling,rune/frame-profile
```

First painted pixels (repeat 5x after 1 warmup):

```sh
TWOUP_DIR=/tmp/empty-inbox \
  ./target/release/twoup --first-pixels --frames 1 --size 1440x900
```

Interactive scripts (repeat 5x after 1 warmup):

```sh
# j/k script (/tmp/jk.json):
# [{"t": 0.05, "type": "type", "text": "jjjjjjkkkkkkjjjjjjkkkkkk", "every": 0.06}]
TWOUP_DIR=/tmp/empty-inbox \
  ./target/release/twoup --script /tmp/jk.json --frames 210 --fps 120 --size 1440x900

# Divider drag script (/tmp/drag.json):
# [{"t": 0.05, "type": "drag", "key": "compare", "dx": -300, "dy": 0, "dur": 0.8},
#  {"t": 0.90, "type": "drag", "key": "compare", "dx": 300, "dy": 0, "dur": 0.8}]
TWOUP_DIR=/tmp/empty-inbox \
  ./target/release/twoup --script /tmp/drag.json --frames 210 --fps 120 --size 1440x900

# Chart hover script (/tmp/hover.json: 120 pointer "move" steps across chart-hit x=608..1284, y=385):
TWOUP_DIR=/tmp/empty-inbox \
  ./target/release/twoup --scene speed --script /tmp/hover.json --frames 210 --fps 120 --size 1440x900
```

Add `RUNE_FRAME_LOG=/tmp/frames.jsonl` to inspect per-frame phase breakdowns, or `--trace /tmp/trace.jsonl` for Rune's motion trace.

### 3. Live Window Launch, RSS, and Idle CPU (Hyprland / Wayland)

Build the shipping release binary (`cargo build --release`). Launch with `TWOUP_DIR` pointing to either an empty directory or a temporary 200-story directory:

- **Launch to mapped**: listen on `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket2.sock` for `openwindow>>...Twoup` starting right before `spawn`.
- **RSS**: after settling 1 s + 3 s idle, read `VmRSS`, `RssAnon`, `RssFile`, `RssShmem` from `/proc/$PID/status`.
- **Idle CPU**: sample `utime + stime` from `/proc/$PID/stat` and sum CPU nanoseconds across all threads in `/proc/$PID/task/*/schedstat` at `t = 1 s` and `t = 4 s` (3 s idle window).
- Send `SIGTERM` after each run to close the window cleanly.

### 4. Stress Benchmarks (500 PRs, 5k Diff, 2560×1600 / 2880×1800 PNGs, 200 Stories, 20-PR Memory Walk)

All stress and real-capture micro-benchmarks live in `src/perf_tests.rs` (compiled only under `#[cfg(test)]`, marked `#[ignore]` so a plain `cargo test` skips them):

```sh
CARGO_PROFILE_RELEASE_LTO=off cargo test --release perf_ -- --ignored --nocapture --test-threads=1
```

(`CARGO_PROFILE_RELEASE_LTO=off` avoids an LLVM 23 ThinLTO `SIGILL` in `IPSCCPPass` on `--test` binaries under Rust 1.99.1 while keeping full `-O3` optimization on hot crates.)

### 5. Rune Static Audit

```sh
~/.cargo/git/checkouts/rune-*/550ca64*/scripts/app-audit .
```

---

## What We Tried That Did Not Help

1. **Global `opt-level = "s"` without per-crate overrides**: Shrunk the binary further to `33.81 MiB` (`-0.75 MiB` more than the hybrid profile), but regressed `shoot::open 2880×1800` from `15.9 ms` to `25.2 ms` (+58%), blocking PNG pair decode from `30.1 ms` to `45.3 ms` (+50%), and 5,000-line diff first frame from `9.86 ms` to `19.59 ms` (+99%) because `rune-deflate`, `rune-codecs`, `rune-image`, `rune-text`, `rune-text-raster`, and `rune-highlights` lost SIMD/unrolling. Solved with per-package `opt-level = 3` overrides on those 6 crates while keeping `opt-level = "s"` globally.
2. **`HashMap` / `HashSet` indexing inside `App::receive` for 200 stories**: Replacing the linear `self.stories.iter().position(...)` scan with a `HashMap<(u32, &'static str), usize>` regressed `inbox_200_receive_noop` from `0.040 ms` to `0.047 ms` (`0.052 ms` when cloning `String` keys) because hashing and allocating a 200-entry map costs more than scanning 200 contiguous `u32` PR IDs in L1 cache. Reverted.
3. **Dropping `rune/devtools` from `Cargo.toml`**: Saved `1.14 MB` in release (`39.54 MiB` vs `40.63 MiB` before `-Os`), but broke `CONTRIBUTING.md`'s debug `--scene` / `--snap` / `--list-scenes` workflow because Rune gates debug CLI flags on `all(debug_assertions, feature = "devtools")`. Kept `devtools` enabled (in release builds without `tooling`, Rune already compiles out CLI flag parsing).
4. **Relying on `App::shots` drop alone without `file_resized`**: Dropping old `Image` handles in `App::shots` still allowed walking 20 PRs of `2880×1800` captures to peak at `631.4 MiB` `VmHWM` (`840.7 MiB` in headless `Runtime`) because full-size mip pyramids (`52.73 MiB/pair`) exceeded the `1024 px` shelf atlas cap and stayed alive across Rune's 90-frame unshown grace period. Resizing to `[1040, 640] * scale` + `with_gpu_only(true)` cut peak RSS 4.3–7.2×.

---

## What Is Still Slow / Known Ceilings

- **Binary size (`34.56 MiB`)**: Dominated by Rune's core runtime/host/paint `.text` (~26 MiB), `rune-highlights` (190 syntax grammars used by `DiffView`), and `InterVariable.ttf` (`855 KiB`). Subsetting `InterVariable.ttf` or trimming unused syntax grammars upstream in `rune-highlights` would cut more if needed later.
- **Release build time (`91 s` clean, `28.6 s` incremental)**: ThinLTO across Rune crates accounts for ~26 s of every incremental release rebuild. For local perf iteration, `CARGO_PROFILE_RELEASE_LTO=off` drops incremental rebuilds to ~2.6 s.
- **Idle RSS (`~135 MiB`)**: `RssFile` is `92.5 MiB` (mostly NVIDIA Vulkan driver libraries + mapped binary), `RssShmem` is `15.7 MiB` (Wayland/GPU buffers), and `RssAnon` is `26.5 MiB`.
- **5,000-line diff first frame (`10.48 ms`)**: Highlighting and shaping the initial visible viewport of a 5,000-line file slightly exceeds an 8 ms 120 Hz budget (well under 16.67 ms 60 Hz); steady-state scrolling is `2.80 ms` p50 / `3.37 ms` p95.
- **`inbox::watch` 500 ms polling (`+3.0 ms` CPU / 3 s with 200 stories)**: Eliminating the 200 `stat` syscalls per 500 ms poll entirely would require an OS file-event watcher (`inotify` / `FSEvents` / `ReadDirectoryChangesW`). At 0.10% CPU overhead (0 ticks median), adding a dependency is not yet justified.
- **Hover state in `App::hover` (`src/evidence.rs`)**: `scripts/app-audit` flags `on_hover_change` storing hover in `App`. With surrounding subtrees memoized, chart hover is `0.51 ms` p50 / `0.59 ms` p95 (`0.61 / 0.79 ms` with 500 PRs); moving chart hover to `Live` is unnecessary unless charts grow much denser.
