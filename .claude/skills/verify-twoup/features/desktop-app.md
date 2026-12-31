# Desktop window

`twoup` with no command opens the review inbox: the list by repository, before and after captures,
metrics, code and checks, decisions with Undo, notifications and updates.

## Drive it

`cargo test` drives the window without a display (`src/tests.rs`), with stand-ins for `gh` and `t3`.
Add a test there for a change in behavior.

For what it looks like, a debug build saves a picture of a scene. It needs a GPU but no display:

```bash
E=~/.cache/agent-scratch/twoup-verify-${VERIFY_TASK:-$(basename "$PWD")}
export TWOUP_DIR=$E/inbox TWOUP_GH=off TWOUP_T3=off      # the inbox that `verify.sh cli` filled
$E/bin/twoup --list-scenes
$E/bin/twoup --scene story-1 --snap $E/story.png --size 1440x900 --theme light
$E/bin/twoup --scene story-1 --snap $E/story-small.png --size 960x600 --theme dark
```

Open the pictures and look at them. `story-1` to `story-4` are the pull requests in `TWOUP_DIR`,
in order; most other scenes use the samples. `github-new` is the first one on GitHub with only the
code that is new since the last look. The `github-*` scenes show nothing of GitHub with
`TWOUP_GH=off`: they exit 0 with a picture of the samples, which is not evidence. Cover those states
with `cargo test`. 960x600 is the smallest window. A visual change gets before and after pictures, in dark and light.

Scenes don't show typing or focus. For those, `window.sh` below runs the real window on a screen
nobody sees.

## Keys in the real window

On Linux with `sway`, `wtype` and `grim`, `window.sh` opens the binary that `verify.sh cli` built on a
headless screen, sends it keys and takes pictures. It works without a desktop and doesn't touch the one
there is. `TWOUP_DIR` is `$E/inbox`, and `TWOUP_GH` and `TWOUP_T3` are off, unless you set them.

For example, asking for changes on a pull request, with the stand-in `gh` of the next section:

```bash
E=~/.cache/agent-scratch/twoup-verify-${VERIFY_TASK:-$(basename "$PWD")}
W=.claude/skills/verify-twoup/window.sh
export TWOUP_GH=$(./.claude/skills/verify-twoup/github-scene.sh "$E/gh-scene") TWOUP_DIR=$E/gh-inbox
$W open                                  # also: --size 960x600 --theme light
$W key r                                 # opens the request
$W type "Make the button lighter"
$W key ctrl+Return                       # sends it, 10 seconds later
$W shot queued                           # $E/queued.png
sleep 15 && cat "$E/gh-scene/sent"       # what reached the stand-in
$W close
```

Keys have their XKB names (`Tab`, `Return`, `Escape`, `Down`, `question`), with `ctrl+`, `shift+` or
`alt+` in front. Links the window opens are written to `$E/window/opened`, and its output to
`$E/window/app.log`.

There is no pointer: clicks, hover, drag and scrolling are not covered, and neither are desktop
notifications, which this window can't reach. For those, run `$E/bin/twoup` in a desktop session with
the same three variables, in the background, work it with `cua-driver` or by hand, and close it. If you
can't, say that it was not checked. So on macOS, for keys too.

## GitHub list with the stand-in gh

The stand-in in `src/fixtures/github/gh` answers like `gh`. It reads `inbox.json` (the list) and
`files.json` (changed files) from the folder where the link to it lives, and falls back to the
recorded files next to the script for anything else. It logs every call in `calls` in that folder,
and `mode` with `signed-out` or `offline` makes it fail the way GitHub does.

```bash
E=~/.cache/agent-scratch/twoup-verify-${VERIFY_TASK:-$(basename "$PWD")}
SCENE=$E/gh-scene
TWOUP_GH=$(./.claude/skills/verify-twoup/github-scene.sh "$SCENE")
export TWOUP_DIR=$E/inbox TWOUP_GH TWOUP_T3=off
$E/bin/twoup
```

The script makes `$SCENE`, links `gh` to the stand-in there and copies the recorded `inbox.json`
and `files.json` into it. Edit those two files to change the list. With the window open, it reads
the list again by its own timer: with the window in front and nothing new, 1 minute after the
previous look, doubling after each look that brings nothing new up to 15 minutes (1, 2, 4, 8 and 15
minutes). While another window is in use it waits at least 5 minutes, with checks running on a pull
request in the list at most 2 minutes, and after a failed look at most 5 minutes; hidden, it doesn't
ask. Opening the window again shows the saved list and doesn't ask at once. `calls` shows when it
asked. To see an edited `inbox.json` in a scene right away, run the scene with an empty `TWOUP_DIR`:
the scene draws the saved list, and with none saved it reads the stand-in at once. Or copy the
scene's `inbox.json` into `$TWOUP_DIR/github/inbox.json` before running the scene.

## Also

- With the three variables set and an empty folder as `TWOUP_DIR`, `$E/bin/twoup` shows the samples,
  the first thing a new person sees. Without `TWOUP_GH=off` it loads the person's real PRs, and a
  bare `twoup` is the installed one, not your build.
- For `src/update.rs`, `src/update_view.rs` or `scripts/install.sh`, run the update test
  (Linux, needs a GPU; see `CONTRIBUTING.md`):
  `heavy twoup:update -- scripts/test-update.py`, or without `heavy` only the script, with `CARGO_BUILD_JOBS=4`.
