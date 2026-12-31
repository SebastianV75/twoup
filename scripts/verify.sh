#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SCRATCH_ROOT="${HOME}/.cache/agent-scratch"
# One evidence folder per task, so parallel checkouts don't overwrite or delete each other's.
TASK="${VERIFY_TASK:-$(basename "$ROOT")}"
EVIDENCE="${SCRATCH_ROOT}/twoup-verify-${TASK}"

usage() {
  cat <<'EOT'
verify.sh - Verification helper for Twoup

Usage:
  scripts/verify.sh <command> [options]

Commands:
  doctor              Check required tools and repo files
  cli                 Build twoup and drive add, reply and setup in throwaway folders
  site                Build the website, then run its tests
  clean [--dry-run]   Remove this task's evidence folder; --dry-run lists all of them

The evidence goes to ~/.cache/agent-scratch/twoup-verify-<task>/. <task> is VERIFY_TASK,
or the name of this checkout's folder. Each command has its own --help, with examples.

Where `heavy` is installed, it decides when there is room for the heavy parts.
EOT
}

# help_for COMMAND : what it does, with calls that can be copied.
help_for() {
  case "$1" in
    doctor)
      cat <<'EOT'
Usage: scripts/verify.sh doctor
Checks the required tools and repo files. Changes nothing.

Examples:
  scripts/verify.sh doctor
EOT
      ;;
    cli)
      cat <<'EOT'
Usage: scripts/verify.sh cli
Builds twoup and drives add, reply and setup in throwaway folders. Never reaches GitHub or your inbox.

Examples:
  scripts/verify.sh cli
  VERIFY_TASK=reply-fix scripts/verify.sh cli
EOT
      ;;
    site)
      cat <<'EOT'
Usage: scripts/verify.sh site
Builds the website, then runs its tests. Needs Chrome or Chromium.

Examples:
  scripts/verify.sh site
  CHROME=/usr/bin/chromium scripts/verify.sh site
EOT
      ;;
    clean)
      cat <<'EOT'
Usage: scripts/verify.sh clean [--dry-run]
Removes this task's evidence folder. --dry-run only lists what it would remove and keep.

Examples:
  scripts/verify.sh clean --dry-run
  scripts/verify.sh clean
EOT
      ;;
  esac
}

die() {
  printf 'status: failed: %s\n' "$1" >&2
  exit 1
}

cmd_doctor() {
  local ok=1 bin path
  cd "$ROOT"
  for bin in rustc cargo node npm; do
    if command -v "$bin" >/dev/null 2>&1; then
      printf 'ok: %s (%s)\n' "$bin" "$("$bin" --version 2>&1 | head -n1)"
    else
      printf 'missing: %s\n' "$bin" >&2
      ok=0
    fi
  done
  # The oldest Node that site/package.json allows.
  if command -v node >/dev/null 2>&1 &&
    ! node -e 'const [a, b, c] = process.versions.node.split(".").map(Number); process.exit((a - 22 || b - 23 || c - 4) >= 0 ? 0 : 1)'; then
    printf 'too old: node, site/ needs 22.23.4 or newer\n' >&2
    ok=0
  fi
  for path in Cargo.toml src/cli.rs site/package.json site/tests/browser.mjs; do
    if [[ -f "$path" ]]; then
      printf 'ok: %s\n' "$path"
    else
      printf 'missing: %s\n' "$path" >&2
      ok=0
    fi
  done
  local chrome=""
  for path in "${CHROME:-}" /usr/bin/chromium /usr/bin/google-chrome "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"; do
    if [[ -n "$path" && -x "$path" ]]; then
      chrome="$path"
      break
    fi
  done
  if [[ -n "$chrome" ]]; then
    printf 'ok: browser (%s)\n' "$chrome"
  else
    printf 'warning: no Chrome or Chromium; "site" needs one (set CHROME)\n'
  fi
  [[ "$ok" -eq 1 ]] || die "see above"
  printf 'status: ok\n'
}

# run_heavy KIND COMMAND... : runs it through `heavy`, which waits until this computer has room for it.
# Without `heavy`, it just runs.
run_heavy() {
  local kind=$1
  shift
  if command -v heavy >/dev/null 2>&1; then
    heavy "twoup:$kind" -- "$@"
  else
    "$@"
  fi
}

# Builds this checkout and keeps a copy of the binary in the evidence folder. Cargo's target
# folder may be shared between checkouts (build.target-dir), so target/debug/twoup may not
# exist here, or may be another branch's by the time it runs.
build() {
  mkdir -p "$EVIDENCE/bin"
  local target lock jobs=()
  target=$(cd "$ROOT" && cargo metadata --locked --no-deps --format-version 1 |
    node -p 'JSON.parse(require("fs").readFileSync(0, "utf8")).target_directory') || die "cargo metadata failed"
  if command -v heavy >/dev/null 2>&1; then
    # Only builds into the same folder take turns: another one could replace the binary before it is copied.
    mkdir -p "$target"
    lock="$target/.twoup-verify.lock"
  else
    lock="${SCRATCH_ROOT}/heavy-build-twoup.lock"
    jobs=(-j4)
  fi
  if command -v flock >/dev/null 2>&1; then
    exec 9>"$lock"
    flock -n 9 || { printf 'waiting for another build of Twoup...\n'; flock 9; }
  fi
  # In a shared target folder, another checkout's newer build would pass for this one's.
  touch "${ROOT}/src/main.rs"
  (cd "$ROOT" && run_heavy build cargo build --locked ${jobs[@]+"${jobs[@]}"} --message-format=json-render-diagnostics) >"$EVIDENCE/build.json" || die "cargo build failed"
  local built
  built=$(node -e '
    for (const line of require("fs").readFileSync(process.argv[1], "utf8").split("\n")) {
      if (!line.startsWith("{")) continue;
      const m = JSON.parse(line);
      if (m.reason === "compiler-artifact" && m.target.name === "twoup" && m.target.kind.includes("bin") && m.executable) console.log(m.executable);
    }' "$EVIDENCE/build.json")
  [[ -x "$built" ]] || die "cargo reported no twoup binary"
  cp -f "$built" "$EVIDENCE/bin/twoup"
  exec 9>&-
  printf 'binary: %s (copy of %s)\n' "$EVIDENCE/bin/twoup" "$built"
}

# Two 400x300 PNGs that differ in one block.
captures() {
  node -e '
    const fs = require("fs"), zlib = require("zlib");
    const chunk = (type, data) => {
      const body = Buffer.concat([Buffer.from(type), data]), out = Buffer.alloc(body.length + 8);
      out.writeUInt32BE(data.length, 0);
      body.copy(out, 4);
      out.writeUInt32BE(zlib.crc32(body), body.length + 4);
      return out;
    };
    for (const [name, shade] of [["before", 60], ["after", 200]]) {
      const w = 400, h = 300, raw = Buffer.alloc((w * 3 + 1) * h, 240);
      for (let y = 0; y < h; y++) {
        raw[y * (w * 3 + 1)] = 0;
        if (y >= 100 && y < 160) raw.fill(shade, y * (w * 3 + 1) + 1 + 80 * 3, y * (w * 3 + 1) + 1 + 240 * 3);
      }
      const head = Buffer.alloc(13);
      head.writeUInt32BE(w, 0);
      head.writeUInt32BE(h, 4);
      head.set([8, 2, 0, 0, 0], 8);
      fs.writeFileSync(`${process.argv[1]}/${name}.png`, Buffer.concat([
        Buffer.from("89504e470d0a1a0a", "hex"), chunk("IHDR", head), chunk("IDAT", zlib.deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]));
    }' "$1"
}

# expect CODE TEXT ARGS... : runs twoup, and checks its exit code and that it says TEXT.
expect() {
  local code=$1 text=$2 said got=0
  shift 2
  said=$("$EVIDENCE/bin/twoup" "$@" 2>&1) || got=$?
  printf '$ twoup %s\n%s\n[exit %d]\n' "$*" "$said" "$got"
  [[ "$got" -eq "$code" ]] || die "twoup $1 exited $got, expected $code"
  [[ "$said" == *"$text"* ]] || die "twoup $1 did not say: $text"
}

smoke() {
  local version inbox="$EVIDENCE/inbox" shots="$EVIDENCE/captures"
  version=$(sed -n 's/^version = "\(.*\)"/\1/p' "${ROOT}/Cargo.toml" | head -n1)
  rm -rf "$inbox" "$shots"
  mkdir -p "$inbox" "$shots"
  captures "$shots"
  # Nothing here reaches GitHub, T3 Code or the person's own inbox.
  export TWOUP_DIR="$inbox" TWOUP_GH=off TWOUP_T3=off
  local pr=(--repo acme/shop --pr 7)
  local send=(add "${pr[@]}" --title "Verify run" --ask "Make the button lighter" --agent verify
    --before "$shots/before.png" --after "$shots/after.png" --metric "Page load,840,310,ms")

  expect 0 "twoup $version" --version
  expect 0 "twoup add" help
  expect 0 "## Show visual changes in Twoup" guide
  expect 1 "unknown command" nonsense
  expect 0 "Added acme/shop #7, revision 1. 1 part changed." "${send[@]}"
  expect 0 "Nothing new was sent" "${send[@]}"
  expect 2 "waiting" reply "${pr[@]}"
  expect 2 '"answer":"waiting"' reply "${pr[@]}" --json --wait 1
  expect 1 "is not in the inbox" reply --repo acme/shop --pr 8

  # A new repository, so no project of the person is written to.
  local project="$EVIDENCE/project"
  rm -rf "$project"
  git init -q "$project"
  expect 0 "Take the instructions out again" setup --yes --help
  expect 2 "Nothing was written yet" setup "$project" </dev/null
  expect 0 "Connected. Changed AGENTS.md" setup "$project" --yes
  expect 0 "Already connected" setup "$project" --yes
  expect 0 "Disconnected. Changed AGENTS.md" setup "$project" --undo --yes
  [[ ! -e "$project/AGENTS.md" ]] || die "setup --undo left AGENTS.md behind"
}

cmd_cli() {
  local start=$SECONDS
  build
  (smoke) 2>&1 | tee "$EVIDENCE/cli.log" || die "smoke test failed, see $EVIDENCE/cli.log"
  printf 'status: ok\nevidence: %s\nduration: %ds\n' "$EVIDENCE" "$((SECONDS - start))"
}

cmd_site() {
  local start=$SECONDS
  mkdir -p "$EVIDENCE"
  cd "${ROOT}/site"
  # npm writes node_modules/.package-lock.json last: missing or older means install again.
  if [[ ! -f node_modules/.package-lock.json || package-lock.json -nt node_modules/.package-lock.json ]]; then
    npm ci
  fi
  # The tests open the built pages in dist/, so the build comes first.
  run_heavy site bash -c 'npm run build && npm test' 2>&1 | tee "$EVIDENCE/site.log" || die "see $EVIDENCE/site.log"
  printf 'status: ok\nevidence: %s\nduration: %ds\n' "$EVIDENCE" "$((SECONDS - start))"
}

cmd_clean() {
  local dry_run=0 dir found=0
  case "${1:-}" in
    "") ;;
    --dry-run) dry_run=1 ;;
    *) die "unknown option '$1'; use scripts/verify.sh clean [--dry-run]" ;;
  esac

  if [[ "$dry_run" -eq 1 ]]; then
    for dir in "${SCRATCH_ROOT}"/twoup-verify-*; do
      [[ -d "$dir" ]] || continue
      found=1
      if [[ "$dir" == "$EVIDENCE" ]]; then
        printf 'would-remove: %s\n' "$dir"
      else
        printf 'kept (another task): %s\n' "$dir"
      fi
    done
  elif [[ -d "$EVIDENCE" ]]; then
    found=1
    # A window left open would lose the files that say which processes it is.
    [[ ! -d "$EVIDENCE/window" ]] || VERIFY_TASK="$TASK" "$ROOT/.claude/skills/verify-twoup/window.sh" close >/dev/null
    rm -rf -- "$EVIDENCE"
    printf 'removed: %s\n' "$EVIDENCE"
  fi
  [[ "$found" -eq 1 ]] || printf 'nothing to remove\n'
  printf 'status: ok\ndry_run: %d\n' "$dry_run"
}

cmd="${1:-}"
shift || true

case "$cmd" in
  doctor | cli | site | clean)
    case "${1:-}" in
      -h | --help) help_for "$cmd"; exit 0 ;;
    esac
    ;;
esac
case "$cmd" in
  doctor | cli | site)
    [[ $# -eq 0 ]] || die "'$cmd' takes no arguments, got '$1'; try scripts/verify.sh $cmd --help"
    ;;
esac

case "$cmd" in
  cli | site | clean)
    [[ "$TASK" =~ ^[A-Za-z0-9._-]+$ ]] ||
      die "the task name '$TASK' may only have letters, digits, '.', '_' and '-'; set VERIFY_TASK"
    ;;
esac

case "$cmd" in
  -h | --help | help | "") usage ;;
  doctor) cmd_doctor ;;
  cli) cmd_cli ;;
  site) cmd_site ;;
  clean) cmd_clean "$@" ;;
  *) die "unknown command '$cmd'; run scripts/verify.sh --help" ;;
esac
