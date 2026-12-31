<div align="center">

<img src="assets/icon/twoup.svg" width="96" alt="">

# Twoup

**See what your agents changed.**

A native review inbox for pull requests written by coding agents.<br>
Before and after, side by side, so you can decide without reading the whole diff.

[![CI](https://github.com/SebastianV75/twoup/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/SebastianV75/twoup/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Platforms: Linux and macOS](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS-lightgrey.svg)

[Install](#install) · [Connect your agent](#connect-your-agent) · [Shortcuts](#shortcuts) · [Roadmap](#roadmap) · [Contributing](CONTRIBUTING.md)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/review-dark.webp">
  <img src="docs/images/review-light.webp" alt="Twoup showing a sample pull request: the original request with its unmet part underlined, two findings, and a before and after slider with the same findings pinned on the page">
</picture>

<p align="center"><sub>One of the sample pull requests that come with the app.</sub></p>

## Why Twoup

Agents open pull requests faster than anyone can read them. A diff shows which lines moved, not whether the page looks right or the agent did what you asked.

Twoup puts the result first. Your agent sends the captures and numbers, you compare them, and your answer goes back to the agent.

- **See it, don't imagine it.** Drag a slider between before and after, flip them in place, or put them side by side. Zoom in up to 8× and both stay on the same spot.
- **Find the change.** Twoup compares the two captures and outlines what differs. Agents can also label the parts that matter.
- **Compare numbers too.** Load times, query counts, bundle size: each one with its before, its after and the difference.
- **Keep your request in view.** What you asked for sits above the evidence, in your own words.
- **Decide from the keyboard.** Merge, approve or ask for changes, with ten seconds to undo, and move to the next one.
- **Any agent.** If it can run a command, it can use Twoup: Claude Code, Codex, Cursor or your own script.
- **Private and native.** No account, no server, no telemetry. On its own, the app only asks GitHub for new versions, about once a day, and you can [turn that off](#update). With GitHub CLI signed in, it also reads your pull requests and sends your decisions. What agents send stays in a folder on your machine. Written in Rust, without Electron.

## What works today

Twoup is young. This is what to expect before you install it.

| | |
| --- | --- |
| **Works** | Agents send captures, marks and measurements. You approve or request changes, and they read your answer, or get it in their T3 Code thread. Your open GitHub PRs, and the ones waiting for your review, are sorted into what needs you and what can wait, each with its reason and its next step. You merge your own and review the others from the window. New versions install [from the app](#update). |
| **Samples only** | Findings, request against result and behavior timelines. Without GitHub, the app opens with seven sample PRs that show where it is going. |
| **Not yet** | Asking for changes on your own PR reaches your agent, not GitHub. Captures can be read from there, not published. Nobody has tried the window or an update by hand on a Mac: only the automated tests run there. |

## Install

**Linux** (x86_64, glibc 2.39 or newer) and **macOS 13 or newer** (Apple silicon and Intel). Downloads are on the [releases page](https://github.com/SebastianV75/twoup/releases), or you can [build from source](#build-from-source).

### Linux

Unpack the `.tar.gz` and run the installer. It adds the `twoup` command and a launcher entry, for your user only. If your terminal does not find `twoup` afterwards, sign out and back in.

```sh
tar -xzf twoup-0.2.0-linux-x86_64.tar.gz
cd twoup-0.2.0-linux-x86_64
./install.sh
```

`./install.sh --uninstall` removes both and keeps your inbox.

To check a download first, get the `.sha256` file next to it and run `sha256sum -c twoup-*.sha256` (`shasum -a 256 -c` on macOS).

### macOS

Open the `.dmg` and drag Twoup to Applications. It isn't notarized, so macOS blocks it the first time: allow it in System Settings › Privacy & Security › Open Anyway.

Then add the command that agents run:

```sh
sudo mkdir -p /usr/local/bin
sudo ln -s "/Applications/Twoup.app/Contents/MacOS/twoup" /usr/local/bin/twoup
```

### Update

Press `u`, or the arrow under the list. Twoup looks for a new version, shows its notes and installs it when you say so. Then it offers to restart. It never installs or restarts by itself, and what you decided and what you were writing is still there afterwards.

- **Once a day** it also looks by itself, and a row under the list says when there is something new. While a new version waits to be installed, it also looks each time you open the app. That sends GitHub a request for the latest release, with nothing about you or your pull requests. To turn it off, untick **Check once a day** in the same panel.
- **Before installing**, the download is compared with the checksum published next to it, and it has to start on your system. If anything fails, the version you have stays as it was. This catches a damaged download, not a malicious release published by somebody who took over the repository: releases are not signed.
- **When it can't replace itself** it says why and links the download: a copy built from source, a folder you can't write to, or an app opened from its disk image. Then update by hand: on Linux run `./install.sh` from the newer download, on macOS replace the app in Applications.

It downloads with `curl`, which macOS and most Linux systems have.

### Build from source

You need [`rustup`](https://rustup.rs), which installs the right Rust version by itself. The first build compiles the UI framework and takes a few minutes.

```sh
git clone https://github.com/SebastianV75/twoup.git
cd twoup
cargo install --locked --path .
twoup
```

## Connect your agent

**1. Connect your project, once.** Inside it, run:

```sh
twoup setup
```

It shows the instructions it will add to the `AGENTS.md` or `CLAUDE.md` your agent reads, and asks before writing. Without either file it makes an `AGENTS.md`; `--file CLAUDE.md` chooses another one. Run it again after updating Twoup: it only changes its own part. `twoup setup --undo` takes it out of those files, or of the one named with `--file`.

**2. It sends its work.** The agent runs this on the branch of the PR, when it opens or updates it:

```sh
twoup add --ask "Show the final total before people pay." \
  --before http://localhost:3000/cart --after http://localhost:3001/cart \
  --metric "Page load,840,310,ms"
```

**3. You decide.** The PR shows up in the window, with what changed already outlined:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/agent-dark.webp">
  <img src="docs/images/agent-light.webp" alt="The pull request sent by that command: a cart page before and after, with an outline around the new total and pay button">
</picture>

**4. It reads your answer.**

```sh
twoup reply --wait 600
```

If the agent works in T3 Code, it doesn't have to ask: what you requested is [sent to its thread](#agents-in-t3-code).

A few details:

- **Which PR.** The repository, the number and the title come from the branch, with [GitHub CLI](https://cli.github.com). Without it, or from another folder, say them: `--repo harbor/harbor-web --pr 512 --title "Show the total on the pay button"`. `--pr` also takes the address of the PR.
- **Captures.** `--before` and `--after` take a PNG the agent made, an HTML file, or a page address. For the last two the app takes the screenshot itself with an installed Chromium-based browser and an empty profile, so a page behind a login needs a PNG.
- **What changed.** The two captures are compared and the parts that differ get an outline. An agent can name them instead with `--mark X,Y,W,H,LABEL`. If the captures look the same, both the agent and you are told. The agent is also told when it marks a part where nothing changed.
- **Your answer.** `reply` prints `waiting`, `approved`, `merged`, `closed`, or `changes` followed by your requests, one per line (further lines of the same request are indented). `merged` means it was merged, from Twoup or on GitHub, and `closed` that it was closed on GitHub without merging: neither is open anymore. Twoup finds out while its window is open. After `approved` it is still to be merged. On somebody else's PR, a new commit after approving clears the approval in both the window and `reply` once Twoup reads it from GitHub (without a known commit, nothing is cleared). `reply` goes on giving a request for changes that the agent has not read, even if new commits arrive. New commits answer a request only if they arrive after the agent got it, by the list Twoup had then. Running `add` again sends a new revision and asks you again. The title, the request, the agent and the capture from before stay as they were unless they are sent again. The capture from after, the measurements and the named marks are not kept, because the new commit may have changed them: `add` says which ones it left out, so the agent can send them again. Sending exactly the same before you answer changes nothing, so a retry is safe. If you requested changes and the agent has not read them yet, `add` sends nothing and prints your request, so it is not lost.
- **For scripts.** `--json` makes `add` and `reply` print JSON. The exit code is 0 when it is done or answered, 2 while nobody has answered, and 1 for an error, with the reason on stderr.

`twoup help` lists every option.

Everything stays on this machine, in `~/.local/share/twoup/inbox` (or `TWOUP_DIR`). Delete a PR's folder to remove it. The theme you choose is remembered there too; until then, the app follows your system. The agent has to run on the same machine.

### Agents in T3 Code

When you request changes, Twoup sends your words to the T3 Code thread that created the PR, so the agent starts on them without being asked. The PR says how it went: sent, read by the agent, or not delivered and why.

- **What it needs.** The `t3` command on this machine with T3 Code running, and an agent that ran `twoup add` inside the project, which is how Twoup learns where that repository is.
- **When.** Only when you request changes, after the time to undo it. Approving and merging send nothing. Each answer is sent once, also if you close the window and open it again. If the agent was already waiting with `twoup reply --wait`, it gets the answer there and nothing is sent.
- **What is sent.** Your requests, the repository and number of the PR, the commit or revision you reviewed, and how to answer. Comments from GitHub are not included unless you put them in your request.
- **When it can't.** Without T3 Code, with no thread for that PR, or with more than one, nothing is sent and your answer stays where `twoup reply` reads it. The same goes for a PR made by a subagent, which T3 Code doesn't list, and for a thread that is waiting for you to answer a question. If it was due more than a minute ago because the window was closed or the computer slept, Twoup reads GitHub first, so a request that is already solved, or about a PR that was closed, doesn't go out. One with newer commits does: the agent had not read it when it pushed them. If sending is cut halfway, Twoup says it can't be sure and doesn't send it twice.
- **Turning it off.** Set `TWOUP_T3=off`. `TWOUP_T3` also takes the path of `t3` if it is somewhere unusual.

## Your GitHub pull requests

Install [GitHub CLI](https://cli.github.com) and sign in once with `gh auth login`. Twoup then lists your open PRs and the ones waiting for your review. `gh` keeps the login: Twoup never sees a token. The only things it writes to GitHub are the decisions you take in the window. The samples go away once your PRs are there. If you have none yet, *See examples* brings them back.

- **To decide.** PRs you can act on now. Each one opens with a sentence of facts, such as "Checks fail: lint. Has conflicts. No captures.", and one main button. One without captures or measurements opens on its code, or on its checks if they fail. Security warnings are always in sight.
- **What needs care.** A PR whose files are about sign-in and permissions, the database, payments or infrastructure is labeled in the list, and its page names the files. Only the paths are read, so a PR without a label can still touch any of these: a secret leaked from an ordinary file, or a library bumped in a lock file, goes unmarked. The first 100 files are read. When there are more, the page says so, and the list does too if none of those matched. PRs that only an agent added, and that GitHub doesn't list for you, are not checked.
- **Waiting.** Drafts, PRs whose checks are running, the ones your agent is working on and the ones you postponed. One with evidence that was merged or closed on GitHub says so here for a day. It is folded; `w` opens it.
- **Merge.** `m` merges your own PR, with your default way of merging in that repository. If checks fail, are running or are missing, changes were requested, there is a security warning, it goes into another branch than before, or part of the PR could not be read, it says so and asks first. A PR with conflicts, a draft, or one that still needs a review can't be merged from here.
- **Approve or request changes.** On somebody else's PR, `a` and `r` send your review to GitHub. If its code or comments could not be read yet, approving asks first. New commits after approving bring the PR back to decide and clear `approved` for `twoup reply` too, when Twoup sees them: GitHub only lists somebody else's PR while your review is requested. If you close the window with a request half written, or before it is sent, your words are there the next time you press `r` on that PR.
- **Ten seconds to undo.** What goes to GitHub waits ten seconds, with its Undo in sight. The countdown stops while the pointer is on it. Closing the window during that time sends nothing, then or later. The PR is back under To decide. After it is sent, Twoup can't undo it.
- **Only what you saw.** Right before sending, Twoup reads the PR again. If there are new commits, it goes into another branch, or there is a new reason not to merge, nothing is sent and the PR says why. If the connection drops while sending, Twoup looks at GitHub to find out what happened instead of sending it again.
- **When it comes back.** The row and the page of the PR say why GitHub said no, or that nobody could confirm it, also after you close Twoup and open it again. It goes away when you decide about that PR again, when it is merged or closed or otherwise leaves your list, and after 60 days. New commits take a no away; one that may have arrived stays until you decide. Opening Twoup never sends anything.
- **Ask for a fix.** For your own PR with conflicts, failing checks or requested changes, the request is already written. It stays off GitHub: your agent gets it in its T3 Code thread or reads it with `twoup reply`, and the PR waits until the agent has it and there are new commits after that. If you give it to the agent yourself with *Copy request*, that counts too. If you fix it yourself, press *Decide again*.
- **What changed.** A PR you already looked at says what is new since then. One you are reading stays open while others come and go; it only leaves if it is closed on GitHub.
- **Postpone.** `h` puts a PR off for a day, or until it has new commits. Press it again on that PR, under Waiting, to bring it back.
- **Evidence.** What an agent sends with `twoup add` joins the PR with the same repository and number. `--repo` takes `owner/name`, or just `name` in a checkout of that repository on GitHub. Anywhere else `twoup add` asks for the owner, because the PR of another owner's repository can have the same name and number. In a checkout with both a fork (`origin`) and its original, a number without the owner is of the original only if GitHub says that PR was made from the fork. Until GitHub lists it, the evidence stays apart, and if it could be either one, `twoup add` asks which. It also asks when another GitHub remote of the checkout, such as a fork added as `mine`, has that number. For a number the list doesn't have yet, `twoup add` asks GitHub. Evidence sent as `name` keeps whose it is, so both names find it. Evidence saved by an earlier version without saying whose it is stays apart from any PR, with its answer: send it again with `owner/name` to put it with its own. A note tells you when the same number under the other name has a request nobody read. In `twoup reply`, `name` means the repository of the folder, or the only one in the inbox called that. If it could be more than one, it asks which.
- **What was asked.** A PR linked to an issue shows it in the words of whoever wrote it, with its link. If the description links to Linear, you get the link: Twoup can't read Linear. Without either, it says that what you read is the PR's own description.
- **Captures published on GitHub.** The artifacts an agent published on the PR, as with `gh pr-artifact publish`, show up under *Artifacts* without running anything else, and you don't need that extension to see them. Two captures are compared only when the page says which one is from before; any other is shown on its own. Each document says who published it and for which commit, and tells you if that isn't the current one. What was sent with `twoup add` comes first.
- **What a page can do.** Nothing: Twoup takes its PNG, JPEG and WebP pictures and some of its words, never runs its scripts, and loads nothing from other servers. The rest is one *Open on GitHub* away. It reads up to 30 documents, 120 pictures and 160 MB per PR.
- **When something is in the way.** Without `gh`, without a session or without network, the list says so and offers what helps: get it, copy the command to sign in, or try again. A check that fails is named in the first line of the PR, and *See why* opens its log.
- **Offline.** What was read last is kept in the `github` folder of the inbox, readable only by you, so the window opens with it. It includes code from private repositories. Delete the folder to remove it.
- **Limits.** It looks at most once a minute while you use the window, less and less often when nothing changes, and at most every five minutes while the window is hidden or another one is in use. With [notifications](#notifications) off, it doesn't look at all while the window is hidden. A PR is only read again when something in it changed. It stops when a tenth of your hourly GitHub allowance is left.
- **Turning it off.** Set `TWOUP_GH=off` to use only the local inbox. `TWOUP_GH` also takes the path of `gh` if it is somewhere unusual.

## Notifications

While you are not using the window, Twoup tells you when a pull request needs you: an agent sent its evidence, its checks ended, or somebody asked for your review. The app has to be open.

- **Once for each revision.** And again if it had to wait and needs you once more, as when its checks run again or a postponement ends. Those that come together are a single notification. What you already had on screen is never announced, and coming back to the window takes the notification away.
- **What it says.** The repository, the number and the title. Code, comments and requests stay in the window.
- **Press it** to open that pull request.
- **Turning them off.** The bell under the list. Your choice is remembered, and turning them off in one window silences the others.
- **Where.** On Linux it uses the notifications of your desktop. A desktop that doesn't tell apps when they are hidden, such as Sway, may show the second one late and never announces the pull request that is open in the window. On macOS it needs `Twoup.app` (not `cargo run`), and the system asks you the first time.

## Shortcuts

| Key | Action |
| --- | --- |
| `j` / `k` | Next / previous PR |
| `PgUp` / `PgDn` | Read up / down the open PR, a page at a time |
| `Home` / `End` | Start / end of the open PR |
| `n` | Next finding, and the spot that shows it; without findings, the next part that changed |
| `l` | Only the code that is new since you last looked at it, or all of it |
| `←` / `→` | Previous / next capture published on GitHub |
| `b` | Flip between before and after |
| `s` | Slider or side by side |
| `+` / `-` / `0` | Zoom the captures in or out, or fit them again |
| `Shift` + arrows | Move a zoomed capture (dragging and the wheel work too) |
| `1` to `9` | Open or close a kind of evidence, in the order shown: interface, performance, behavior, artifacts, code, checks, comments |
| `r` | Request changes or ask for a fix, prefilled with what is wrong |
| `Ctrl` + `Enter` (`⌘` + `Enter` on macOS) | Send the request |
| `a` | Approve somebody else's PR on GitHub, or the evidence an agent sent |
| `m` | Merge your own PR on GitHub (asks first unless everything is green) |
| `o` | Open the PR on GitHub |
| `h` | Postpone the PR until tomorrow, or bring it back |
| `w` | Show or hide what is waiting |
| `z` | Undo the last answer or postponement, also after its notice is gone. What goes to GitHub, only until it is sent |
| `u` | Check for updates |
| `[` | Show or hide the sidebar |
| `?` | Show these shortcuts in the window |

## Roadmap

Charts by load and behavior timelines are samples today. The goal is to fill them from real pull requests.

| Performance | Behavior |
| --- | --- |
| <picture>  <source media="(prefers-color-scheme: dark)" srcset="docs/images/performance-dark.webp">  <img src="docs/images/performance-light.webp" alt="Sample performance view: a chart of response time by load, before and after, with a list of metrics"></picture> | <picture>  <source media="(prefers-color-scheme: dark)" srcset="docs/images/behavior-dark.webp">  <img src="docs/images/behavior-light.webp" alt="Sample behavior view: two timelines showing that a retry delivers the same event twice"></picture> |

1. **Verdicts you can check.** Compare the request with the result and link each claim to code, scored against merged PRs with known problems.

Later: a phone companion, the few diff lines behind each issue, a log of what the agent ran, and preview environments.

## Learn more

- [Concept](docs/CONCEPT.md): the four questions every PR should answer, and the research behind them.
- [Performance](docs/PERFORMANCE.md): measurements, budgets and how to reproduce them.
- [Accessibility](docs/ACCESSIBILITY.md): the audit, with notes on findings fixed since.
- [Review rules and test cases](docs/EVALS.md): the plan for verdicts, which no code runs yet.

## Contributing

Bug reports, ideas and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) covers the setup, the code and how to take a screenshot of a scene. To report a vulnerability, follow [SECURITY.md](SECURITY.md).

## License

[MIT](LICENSE). The bundled fonts, Inter and IBM Plex Mono, are under the [SIL Open Font License 1.1](assets/fonts/).

Built with [Rune](https://github.com/anomalyco/rune).
