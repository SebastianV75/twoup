//! What agents run: `add` puts a PR in the inbox with its captures, `reply` reads the answer.

use crate::answer::{Got, Known};
use crate::github::{self, State};
use crate::here::{self, Found};
use crate::inbox::{self, Decision, Number, Region, Shot, Story, Verdict};
use crate::{link, service, setup, shoot, wake};
use serde_json::json;
use std::io::{self, ErrorKind, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};
use std::{env, fs};

const HELP: &str = "\
Twoup shows a person what a pull request changed, before and after.

twoup                 Open the window, for the person. It stays open; agents don't need it
twoup add             Put a PR in the inbox, or a new revision of it
twoup reply           Read what the person decided
twoup setup           Connect a project: write the instructions for agents in it
twoup guide           Print those instructions, to put them somewhere yourself
twoup --version       Which version this is
";

const ADD: &str = "\
add
  --after SOURCE              A PNG, an HTML file, or an http(s) address
  --before SOURCE             The same page as it is on the base branch; leave it out for a new page
  --ask TEXT                  The person's request, in their own words
  --metric NAME,BEFORE,AFTER,UNIT   A measured number where lower is better; repeatable
  --metric-up NAME,BEFORE,AFTER,UNIT
                              The same, where higher is better
  --mark X,Y,W,H,LABEL        Names a part, in page pixels; repeatable. Seldom needed: without marks,
                              the parts that changed are found by comparing. Don't guess the numbers.
  --size WIDTHxHEIGHT         Window size for HTML and addresses; 1280x800 if left out
  --repo OWNER/NAME --pr NUMBER --title TEXT
                              Which PR; --pr also takes its address. Left out, they come from the
                              branch you are on, with gh. NAME without its OWNER only works in a
                              checkout of it on GitHub.
  --agent NAME                Who made the PR; most agents are recognized
  --json                      Print the result as JSON

It needs --after, a --metric, or both. Twoup keeps its own copy of the captures. Sending again makes a
new revision, which asks the person again: what you leave out of --title, --ask, --agent and --before
stays as it was (--before \"\" removes it). --after, --metric and --mark are not kept, since a new commit
may have changed them: send again those that still count, in one add. It says which ones it left out.
Sending the same twice before an answer changes nothing.
While a request for changes is unread, add sends nothing and prints it: read it with reply first.
";

const REPLY: &str = "\
reply
  --wait SECONDS              Wait for an answer up to this long
  --repo OWNER/NAME --pr NUMBER   Which PR; --pr also takes its address. Left out, they come from the
                              branch you are on, with gh.
  --json                      Print {\"repo\", \"pr\", \"answer\", \"requests\", \"revision\"} as JSON; an answer
                              names its revision; \"waiting\", \"closed\" and a merge found on GitHub
                              do not

reply prints \"waiting\", \"approved\", \"merged\", \"closed\", or \"changes\" followed by one request per
line. A request that takes several lines goes on with two spaces in front. \"merged\" and \"closed\" mean
the pull request is no longer open on GitHub. The answer is about the last
revision you sent. It also prints what was decided about a pull request on GitHub that nobody
sent evidence for. On somebody else's pull request, a new commit after approving clears it here too.
";

const SETUP: &str = "\
setup
  [FOLDER]                    The project; without it, the one you are in
  --file NAME                 Where to write, or to undo, instead of the files it finds
  --yes                       Write it without asking
  --undo                      Take the instructions out again

setup shows what it will write and asks first. Running it again updates its part and nothing else.
";

const CODES: &str = "\
Exit codes: 0 done or answered, 2 still waiting or, for setup, nothing was written, 1 error, with the
reason on stderr.";

pub const GUIDE: &str = "\
## Show visual changes in Twoup

When a pull request changes what people see, or how fast something is, show it to the person. On the
branch of the pull request, after opening it:

1. twoup add --ask \"THEIR REQUEST, IN THEIR WORDS\" --before SOURCE --after SOURCE
   SOURCE is a page address, an HTML file or a PNG, with the same page and state both times. \"Before\"
   is always the base branch: another worktree, or git show main:FILE > before.html beside FILE. For a new
   page, leave it out. A page behind a login needs a PNG. What changed is outlined by itself.
   Numbers, only if you measured them: --metric \"Page load,840,310,ms\"
   If it prints a warning, fix that and run it again.
2. twoup reply --wait 600
   If your tool stops commands sooner, wait less and run it again while it says \"waiting\".
   \"changes\": make them, push, and run add with --after and any --metric, measured again; it keeps
   --ask and --before, and says what else it left out.
   \"approved\": it is still open; merging is up to the person. \"merged\": they merged it.
   \"closed\": it was closed without merging; stop there.

Without gh, add --repo OWNER/NAME --pr NUMBER --title TITLE. reply also works for a pull request
you sent nothing for; there, a request stays until Twoup reads your push, about a minute: do it once.";

/// What there is to read about one command, or about all of them.
fn help(about: Option<&str>) -> String {
    match about {
        Some("add") => format!("twoup {ADD}\n{CODES}"),
        Some("reply") => format!("twoup {REPLY}\n{CODES}"),
        Some("setup") => format!("twoup {SETUP}\n{CODES}"),
        _ => format!("{HELP}\n{ADD}\n{REPLY}\n{SETUP}\n{CODES}"),
    }
}

/// Runs a command if the arguments name one. `None` means the window should open.
pub fn run(args: &[String]) -> Option<i32> {
    let (first, rest) = args.split_first()?;
    let asks = wants_help(rest);
    let done = match first.as_str() {
        word @ ("add" | "reply" | "setup") if asks => Ok((0, help(Some(word)))),
        "add" => add_here(rest, &inbox::root(), Path::new("."), &mut io::stderr()).map(|s| (0, s)),
        "reply" => return Some(reply_here(rest, &inbox::root(), Path::new("."), &mut io::stdout().lock(), &mut io::stderr()).unwrap_or_else(failed)),
        "setup" => env::current_dir().map_err(|e| format!("can't tell which folder this is: {e}")).and_then(|at| setup::run(rest, &at, &mut ask)),
        "guide" => Ok((0, GUIDE.into())),
        // What windows run, not people. They print nothing of their own.
        "serve" => return Some(quiet(service::run(&inbox::root()).map_err(|e| format!("can't serve the inbox: {e}")))),
        "connect" => return Some(quiet(link::connect(&inbox::root()))),
        "help" | "--help" | "-h" => Ok((0, help(rest.first().map(String::as_str)))),
        "version" | "--version" | "-V" => Ok((0, format!("twoup {}", env!("CARGO_PKG_VERSION")))),
        // A mistyped command must not open a window and leave an agent waiting on it.
        word if !word.starts_with('-') => Err(format!("unknown command {word}; see twoup help")),
        _ => match window_takes(args) {
            Ok(()) => return None,
            Err(e) => Err(e),
        },
    };
    Some(done.and_then(|(code, said)| say(&mut io::stdout().lock(), &said).map(|_| code)).unwrap_or_else(failed))
}

/// Where `--keys` can draw.
const CORNERS: [&str; 6] = ["bottom-left", "bottom", "bottom-right", "top-left", "top", "top-right"];

/// Refuses what the window would ignore. Its options are Rune's, and a release build has none.
fn window_takes(args: &[String]) -> Result<(), String> {
    use rune::tooling::{FlagValue, flags};
    let mut rest = args.iter().peekable();
    while let Some(arg) = rest.next() {
        match flags().iter().find(|f| f.name == arg || f.short == Some(arg)).map(|f| f.value) {
            Some(FlagValue::Required(_)) => {
                rest.next();
            }
            // Rune takes only a corner here, and opens the window over anything else.
            Some(FlagValue::Optional(_)) if arg == "--keys" => {
                if let Some(v) = rest.next_if(|v| !v.starts_with("--"))
                    && !CORNERS.contains(&v.as_str())
                {
                    return Err(format!("--keys takes {}, not {v}", CORNERS.join(", ")));
                }
            }
            Some(FlagValue::Optional(_)) => {
                rest.next_if(|v| !v.starts_with("--"));
            }
            Some(_) => {}
            // Finder on macOS adds this one when it opens an app.
            None if arg.starts_with("-psn_") => {}
            None => return Err(format!("unknown {} {arg}; see twoup help", if arg.starts_with('-') { "option" } else { "command" })),
        }
    }
    Ok(())
}

fn failed(e: String) -> i32 {
    eprintln!("twoup: {e}");
    1
}

/// Shows a text and waits for a yes. With nobody at the terminal there is no answer.
fn ask(shown: &str) -> Option<bool> {
    let (mut out, input) = (io::stdout(), io::stdin());
    let question = shown.ends_with("[y/N] ");
    if question && !(input.is_terminal() && out.is_terminal()) {
        return None;
    }
    let shown = if question { shown.to_owned() } else { format!("{shown}\n\n") };
    out.write_all(shown.as_bytes()).and_then(|()| out.flush()).ok()?;
    if !question {
        return None;
    }
    let mut said = String::new();
    input.read_line(&mut said).ok()?;
    Some(matches!(said.trim().to_lowercase().as_str(), "y" | "yes"))
}

fn quiet(done: Result<(), String>) -> i32 {
    done.map_or_else(failed, |()| 0)
}

#[cfg(test)]
pub fn hand_over(args: &[String], root: &Path, out: &mut impl Write) -> Result<i32, String> {
    hand_over_from(args, root, None, out, &mut io::sink())
}

/// Prints the answer. Only once it is out has the agent got it, and needn't be told. `at` is the
/// repository of the folder this runs in, and `err` takes what isn't the answer.
pub fn hand_over_from(args: &[String], root: &Path, at: Option<&str>, out: &mut impl Write, err: &mut impl Write) -> Result<i32, String> {
    let (code, said, read) = read_reply(args, root, at, err)?;
    // Looked up before it is out: what the agent pushes once it has it comes after.
    let read = read.map(|(dir, d)| (wake::commit(root, &dir, &d), dir, d));
    if say(out, &said)?
        && let Some((commit, dir, d)) = read
    {
        wake::heard(&dir, &d, commit);
    }
    Ok(code)
}

/// Prints a line, and says if it got there. Whoever reads it may stop early, as `head` does, and that is
/// not a failure.
fn say(out: &mut impl Write, said: &str) -> Result<bool, String> {
    match writeln!(out, "{said}").and_then(|()| out.flush()) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(format!("can't print the answer: {e}")),
        done => Ok(done.is_ok()),
    }
}

/// Options that take no value.
const FLAGS: &[&str] = &["json", "yes", "undo"];

/// Whether `-h` or `--help` appears in option position, rather than as an option's value.
fn wants_help(args: &[String]) -> bool {
    let mut it = args.iter().map(String::as_str);
    while let Some(a) = it.next() {
        if matches!(a, "--help" | "-h") {
            return true;
        }
        if let Some(name) = a.strip_prefix("--")
            && !name.contains('=')
            && !FLAGS.contains(&name)
        {
            let _ = it.next();
        }
    }
    false
}

/// `--name value` or `--name=value` pairs, in order.
fn pairs<'a>(args: &'a [String], known: &[&str]) -> Result<Vec<(&'a str, &'a str)>, String> {
    let opt = |a: &str| a.strip_prefix("--").is_some_and(|n| known.contains(&n));
    let is = |a: &str| opt(a.split_once('=').map_or(a, |(n, _)| n));
    let mut out = Vec::new();
    let mut rest = args.iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        let (name, given) = arg.split_once('=').map_or((arg, None), |(n, v)| (n, Some(v)));
        if !opt(name) {
            return Err(format!("unknown option {name}; it takes --{}", known.join(", --")));
        }
        let name = &name[2..];
        let value = match given {
            Some(_) if FLAGS.contains(&name) => return Err(format!("--{name} takes no value")),
            None if FLAGS.contains(&name) => "yes",
            Some(v) => v,
            // The next option is not the value of this one.
            None => rest.next().filter(|v| !is(v)).ok_or_else(|| format!("--{name} needs a value"))?,
        };
        out.push((name, value));
    }
    Ok(out)
}

fn one<'a>(p: &[(&str, &'a str)], name: &str) -> Option<&'a str> {
    p.iter().rev().find(|(n, _)| *n == name).map(|(_, v)| v.trim()).filter(|v| !v.is_empty())
}

/// The repository and number that were given, each if it was.
fn given(p: &[(&str, &str)]) -> Result<(Option<String>, Option<u32>), String> {
    let repo = match one(p, "repo") {
        Some(r) if here::address(r) => Some(here::name(r).ok_or("--repo takes OWNER/NAME, such as --repo acme/shop")?),
        r => r.map(str::to_owned),
    };
    let Some(v) = one(p, "pr") else { return Ok((repo, None)) };
    if let Some((r, n)) = here::link(v) {
        return match repo {
            Some(repo) if !here::same(&repo, &r) => Err(format!("--pr is in {r}, and --repo says {repo}; leave --repo out")),
            // The address has the owner that the name may lack.
            _ => Ok((Some(r), Some(n))),
        };
    }
    let s = v.strip_prefix('#').unwrap_or(v);
    let n = (!s.starts_with('+'))
        .then(|| s.parse::<u32>().ok())
        .flatten()
        .filter(|&n| n > 0)
        .ok_or_else(|| format!("--pr takes a number or the address of a pull request, such as --pr 12, not {v}"))?;
    Ok((repo, Some(n)))
}

/// Which pull request is meant: what was given, or else the one of the branch the agent is on.
fn which(p: &[(&str, &str)]) -> Result<(String, u32, Option<Found>), String> {
    let at = Path::new(".");
    match given(p)? {
        (Some(repo), Some(pr)) => Ok((repo, pr, None)),
        (None, Some(pr)) => match here::repo(at) {
            Some(repo) => Ok((repo, pr, None)),
            None => Err("--repo is missing, and no git remote here says which one it is; add --repo OWNER/NAME".into()),
        },
        (repo, None) => {
            let found = here::pull(at, None, None).map_err(|why| format!("--pr is missing, and {why}. Add --pr NUMBER{}", if repo.is_none() { " --repo OWNER/NAME" } else { "" }))?;
            match repo {
                Some(repo) if !here::same(&repo, &found.repo) => Err(format!("--pr is missing, and this branch is of {}, not {repo}; add --pr NUMBER", found.repo)),
                _ => Ok((found.repo.clone(), found.pr, Some(found))),
            }
        }
    }
}

/// Makes sure that a name without its owner, or none, means one repository in the folder `at`. Gives the
/// arguments to go on with and the whole name of the repository of that folder. The error says what to add.
fn settle(args: &[String], root: &Path, at: &Path, (folder, fork): (Option<String>, Option<String>), adding: bool) -> Result<(Vec<String>, Option<String>), String> {
    let known: &[&str] = if adding { ADDS } else { REPLIES };
    // What is wrong with them is said later, and without a number GitHub CLI tells the whole name.
    let Ok((repo, Some(pr))) = pairs(args, known).and_then(|p| given(&p)) else { return Ok((args.to_vec(), folder)) };
    if repo.as_ref().is_some_and(|r| r.contains('/') || !here::possible(r)) {
        return Ok((args.to_vec(), folder));
    }
    let is = |whole: &String| repo.as_ref().is_none_or(|r| here::same(r, whole));
    let which_of = |original: &str, mine: &str| format!("#{pr} could be of {original} or of {mine}, the fork this folder is of. Say which with --repo {original} or --repo {mine}");
    // A fork that is not `origin` only matters if it has that number too.
    if adding && let Some(original) = folder.as_ref().filter(|o| is(o)) {
        let has = |other: &String| github::numbered(root, pr).iter().any(|p| p.repo.eq_ignore_ascii_case(other)) || inbox::has_whole(root, other, pr) || here::open_in(at, other, pr) != Ok(false);
        if let Some(other) = here::others(at).iter().find(|other| has(other)) {
            return Err(which_of(original, other));
        }
    }
    let Some((mine, original)) = fork.as_ref().zip(folder.as_ref()).filter(|(mine, original)| is(mine) && is(original)) else {
        // A fork with another name than its original is told by that name.
        let folder = fork.filter(is).or(folder);
        return match &repo {
            Some(r) if adding && !folder.as_ref().is_some_and(is) => {
                Err(format!("--repo {r} doesn't say whose it is, and neither does this folder, which is not a checkout of it on GitHub. Add its owner: --repo OWNER/{r}"))
            }
            _ => Ok((args.to_vec(), folder)),
        };
    };
    let named_alike = here::same(mine.rsplit('/').next().unwrap_or(mine), original);
    let side = if adding { sent_to(root, at, mine, original, pr).filter(|&side| named_alike || side == original) } else { asked_about(root, mine, original, pr, repo.is_some()) };
    let Some(side) = side else {
        return Err(which_of(original, mine));
    };
    let mut args = args.to_vec();
    if repo.is_none() {
        // Its short name still joins the original if the pull request turns out to be there, made from this fork.
        let name = if side == mine && named_alike { mine.rsplit('/').next().unwrap_or(mine) } else { side };
        args.push(format!("--repo={name}"));
    }
    Ok((args, Some(side.to_owned())))
}

/// Whose pull request evidence from a fork is sent as: of the original only if GitHub says that one was made
/// from this fork. Nothing if it can't be told. The list may be old, so GitHub is asked about the one it lacks.
fn sent_to<'a>(root: &Path, at: &Path, mine: &'a str, original: &'a str, pr: u32) -> Option<&'a str> {
    let lacks = |repo: &str| here::open_in(at, repo, pr) == Ok(false);
    let all = github::numbered(root, pr);
    let of = |repo: &str| all.iter().find(|p| p.repo.eq_ignore_ascii_case(repo));
    match (of(mine), of(original)) {
        // This fork may have just opened its own with that number.
        (None, Some(p)) => (p.from.as_ref().is_some_and(|f| f.eq_ignore_ascii_case(mine)) && lacks(mine)).then_some(original),
        // One just opened in the original from this fork may not be in the list yet.
        (Some(_), _) => None,
        // What the inbox has of either by its whole name may be about the other pull request. What this fork
        // sent by the short one isn't of either until GitHub says so, and goes on.
        (None, None) if inbox::has_whole(root, mine, pr) || inbox::has_whole(root, original, pr) => None,
        (None, None) => ((inbox::sent_as_short(root, mine, pr) || !inbox::sent_as_short(root, original, pr)) && (lacks(original) || lacks(mine))).then_some(mine),
    }
}

/// Whose pull request `reply` is about in a fork: the one the inbox has. Nothing if it has both, unless
/// `short` says that the short name was given and there is evidence by that name.
fn asked_about<'a>(root: &Path, mine: &'a str, original: &'a str, pr: u32, short: bool) -> Option<&'a str> {
    if inbox::sent_as_short(root, mine, pr) {
        return Some(mine);
    }
    // One of nobody known goes by its short name in any folder.
    if short && (inbox::sent_as_short(root, original, pr) || inbox::nobodys(root, original, pr)) {
        return Some(original);
    }
    match (inbox::has(root, mine, pr), inbox::has(root, original, pr)) {
        (true, true) => None,
        (true, false) => Some(mine),
        (false, true) => Some(original),
        (false, false) => {
            let all = github::numbered(root, pr);
            let listed = |repo: &str| all.iter().any(|p| p.repo.eq_ignore_ascii_case(repo));
            match (listed(mine), listed(original)) {
                (true, true) => None,
                (true, false) => Some(mine),
                _ => Some(original),
            }
        }
    }
}

/// `add` in the folder `at`.
pub fn add_here(args: &[String], root: &Path, at: &Path, err: &mut impl Write) -> Result<String, String> {
    let whose = here::whose(at);
    let (args, folder) = settle(args, root, at, whose.clone(), true)?;
    let said = add_from(&args, root, folder.as_deref(), err)?;
    if let (Some(original), Some(_)) = whose {
        // Its pull requests are there too, and a request about one has to find this folder.
        let _ = env::current_dir().and_then(|now| wake::learn(root, &original, &now.join(at)));
    }
    Ok(said)
}

/// `reply` in the folder `at`.
pub fn reply_here(args: &[String], root: &Path, at: &Path, out: &mut impl Write, err: &mut impl Write) -> Result<i32, String> {
    let whose = here::whose(at);
    let (args, folder) = settle(args, root, at, whose.clone(), false)?;
    if let (Some(original), Some(mine)) = whose
        && let Ok((Some(repo), Some(pr))) = pairs(&args, REPLIES).and_then(|p| given(&p))
        && !repo.contains('/')
        && here::same(&repo, &original)
        && inbox::nobodys(root, &original, pr)
    {
        let _ = writeln!(err, "twoup: note: nobody knows whether {repo} #{pr} is of {original} or of {mine}: it was saved without its owner");
    }
    hand_over_from(&args, root, folder.as_deref(), out, err)
}

const ADDS: &[&str] = &["repo", "pr", "title", "ask", "agent", "after", "before", "size", "mark", "metric", "metric-up", "json"];
const REPLIES: &[&str] = &["repo", "pr", "wait", "json"];

#[cfg(test)]
pub fn add(args: &[String], root: &Path) -> Result<String, String> {
    add_from(args, root, None, &mut io::sink())
}

pub fn add_from(args: &[String], root: &Path, at: Option<&str>, err: &mut impl Write) -> Result<String, String> {
    let p = pairs(args, ADDS)?;
    let size = match one(&p, "size") {
        None => [1280, 800],
        Some(s) => s
            .split_once('x')
            .and_then(|(w, h)| Some([w.parse().ok()?, h.parse().ok()?]))
            .filter(|s: &[u32; 2]| s.iter().all(|v| (200..=4000).contains(v)))
            .ok_or("--size takes WIDTHxHEIGHT, from 200 to 4000 each")?,
    };
    let mut regions = Vec::new();
    for (_, v) in p.iter().filter(|(n, _)| *n == "mark") {
        regions.push(mark(v).ok_or_else(|| format!("--mark takes X,Y,W,H,LABEL, such as \"40,300,200,60,Pay button\", not {v}"))?);
    }
    let mut metrics = Vec::new();
    for (n, v) in p.iter().filter(|(n, _)| n.starts_with("metric")) {
        let m = metric(v).ok_or_else(|| format!("--{n} takes NAME,BEFORE,AFTER,UNIT with plain numbers without thousands separators and a point for decimals, such as \"Page load,1234,310,ms\", not {v}"))?;
        metrics.push(Number { up: *n == "metric-up", ..m });
    }
    let (before, after) = (one(&p, "before"), one(&p, "after"));
    if after.is_none() && (before.is_some() || metrics.is_empty()) {
        return Err("--after is missing: a PNG, an HTML file or a page address. Without captures, send a --metric".into());
    }
    if let Some(r) = one(&p, "repo").filter(|r| !here::address(r) && !here::possible(r)) {
        return Err(format!("--repo takes OWNER/NAME, such as --repo acme/shop, not {r}"));
    }
    let (given, pr, found) = which(&p)?;
    if let Some(f) = found.as_ref().filter(|f| !f.open) {
        return Err(format!("{} #{}, the pull request of this branch, is closed. Open another one, or say which with --pr NUMBER", f.repo, f.pr));
    }
    // Held until the end: another add of this pull request takes its revision and file names from this one.
    let _turn = turn(root, &given, pr).map_err(|e| format!("can't wait for other adds of {given} #{pr}: {e}"))?;
    let place = inbox::place(root, &given, pr, at)?;
    let repo = place.new.as_deref().unwrap_or(&place.repo);
    let old = Story::load(root, repo, pr);
    // What was said before still counts.
    let title = match (one(&p, "title"), &old, found) {
        (Some(t), ..) => t.to_owned(),
        (_, Some(s), _) => s.title.clone(),
        (.., Some(f)) => f.title,
        _ => here::pull(Path::new("."), Some(repo), Some(pr))
            .and_then(|f| if f.pr == pr && here::same(&f.repo, repo) { Ok(f.title) } else { Err("this folder is of another repository".into()) })
            .map_err(|why| format!("--title is missing, and {why}. Add --title TEXT"))?,
    };
    let ask = one(&p, "ask").map(str::to_owned).or_else(|| Some(old.as_ref()?.ask.clone())).unwrap_or_default();
    let agent = one(&p, "agent")
        .map(str::to_owned)
        .or_else(|| Some(old.as_ref()?.agent.clone()))
        .or_else(|| here::agent().map(str::to_owned))
        .unwrap_or_else(|| inbox::UNNAMED.into());

    let dir = inbox::room(root, repo, pr);
    fs::create_dir_all(&dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    let removed = before.is_none() && p.iter().any(|(n, _)| *n == "before");
    let had = old.as_ref().and_then(|s| s.before.as_ref()).filter(|_| before.is_none() && !removed);
    let was = had.map(|s| (dir.join(Path::new(&s.file).file_name().unwrap_or_default()), s.size)).filter(|(f, _)| f.is_file());
    let from = was.as_ref().map(|(f, _)| f.display().to_string());
    // Without a capture to compare it with, it is only kept for the next one.
    let before = before.or(from.as_deref()).filter(|_| after.is_some());
    let revision = old.as_ref().map_or(1, |s| s.revision + 1);
    // New names each time, so the window never shows a file while it is being replaced.
    let take = |from: Option<&str>, side: &str| -> Result<Option<(Shot, shoot::Pixels, f32)>, String> {
        let Some(from) = from else { return Ok(None) };
        let file = format!("{side}-{revision}.png");
        let to = dir.join(&file);
        match shoot::capture(from, &to, size).and_then(|scale| Ok((shoot::open(&to).map_err(|_| match shoot::too_large(&to) {
            Some(why) => format!("{from} is too large: {why}"),
            None => format!("{from} is not an image; pass a PNG, an .html file or an http(s) address"),
        })?, scale))) {
            Ok((px, scale)) => Ok(Some((Shot { file, size: px.size }, px, scale))),
            Err(e) => {
                let _ = fs::remove_file(&to);
                Err(e)
            }
        }
    };
    let (b, a) = thread::scope(|s| {
        let b = s.spawn(|| take(before, "before"));
        let a = take(after, "after");
        (b.join().unwrap_or_else(|_| Err("the capture failed".into())), a)
    });
    let (b, a) = (b?, a?);
    let mut kept = b.as_ref().map(|b| b.0.clone());
    if let Some((from, size)) = was.as_ref().filter(|_| after.is_none()) {
        let file = format!("before-{revision}.png");
        fs::copy(from, dir.join(&file)).map_err(|e| format!("can't keep the capture from before: {e}"))?;
        kept = Some(Shot { file, size: *size });
    }

    let named = !regions.is_empty();
    let mut notes = Vec::new();
    let mut changed = None;
    if let Some((shot, px, scale)) = &a {
        for r in &mut regions {
            let [w, h] = shot.size.map(|v| v as f32);
            r.rect = r.rect.map(|v| v * scale);
            let [x, y, rw, rh] = r.rect;
            if x + rw > w || y + rh > h {
                for s in b.iter().map(|b| &b.0).chain(a.iter().map(|a| &a.0)) {
                    let _ = fs::remove_file(dir.join(&s.file));
                }
                return Err(format!("the mark \"{}\" is outside the {}x{} capture", r.label, w / scale, h / scale));
            }
        }
        if let Some((_, old, _)) = &b {
            let parts = shoot::changed(old, px, *scale);
            let meets = |a: &[f32; 4], b: &[f32; 4]| a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3];
            let page = |r: &[f32; 4]| r.map(|v| (v / scale).round() as u32);
            if !parts.is_empty() {
                // A mark can't go past the end of the new page, where what is gone was.
                let [w, h] = shot.size.map(|v| v as f32);
                let inside = parts.iter().filter(|p| p[0] < w && p[1] < h).map(|&[x, y, pw, ph]| page(&[x, y, pw.min(w - x), ph.min(h - y)]));
                let list = inside.map(|r| r.map(|v| v.to_string()).join(",")).collect::<Vec<_>>().join(" and ");
                let fix = if list.is_empty() {
                    "What changed is gone from the end of the page, where a mark can't go. Leave the mark out.".to_owned()
                } else {
                    format!("What changed is at {list} (X,Y,W,H). Fix the mark or leave it out.")
                };
                for r in regions.iter().filter(|r| !parts.iter().any(|p| meets(p, &r.rect))) {
                    notes.push(format!("Warning: nothing changed at the mark \"{}\". {fix}", r.label));
                }
            }
            changed = Some(parts.iter().map(page).collect::<Vec<_>>());
            if !named {
                regions = parts.into_iter().map(|rect| Region { rect, label: "Changed".into() }).collect();
            }
        }
    }
    let mut story = Story {
        repo: repo.into(),
        // Only known when it is first sent: later the same name may come from the folder of another one.
        owner: match &old {
            Some(s) => s.owner.clone(),
            None => at.filter(|o| !repo.contains('/') && here::same(o, repo)).map(str::to_owned),
        },
        pr,
        title,
        ask,
        agent,
        revision,
        added: inbox::now(),
        before: kept,
        after: a.map(|a| a.0),
        regions,
        named,
        metrics,
    };
    let left = old.as_ref().and_then(|o| left_out(o, &story, removed));
    // Read the files before taking the answers lock, so the window never waits on disk reads of captures.
    let same = old.as_ref().is_some_and(|o| repeats(&dir, o, &story));
    let (again, dir) = {
        // Same lock as the window, held only for the final check and save, never during the captures.
        let _answers = inbox::answering(root).map_err(|e| format!("can't wait for answers: {e}"))?;
        // Looked at last: the person may have answered while the captures were taken, or the pull request
        // may have another place by now.
        match free(root, &given, pr, at, old.as_ref()) {
            Ok(repo) => story.repo = repo,
            Err(e) => {
                for s in story.before.iter().chain(&story.after) {
                    let _ = fs::remove_file(dir.join(&s.file));
                }
                let _ = fs::remove_dir(&dir);
                return Err(e);
            }
        }
        // Sent again because the first time seemed to fail, perhaps. The person is not asked twice.
        let again = old.filter(|o| same && o.decision(root).is_none());
        if again.is_some() {
            (again, dir)
        } else {
            // A request about another repository, or the same one in other capitals, may have taken a folder while the captures were taken.
            let (from, dir) = (dir, inbox::room(root, &story.repo, pr));
            if from != dir {
                let mut shots = story.before.iter().chain(&story.after).map(|s| &s.file);
                fs::create_dir_all(&dir).and_then(|()| shots.try_for_each(|f| fs::rename(from.join(f), dir.join(f)))).map_err(|e| format!("can't move the captures to {}: {e}", dir.display()))?;
                let _ = fs::remove_dir(&from);
            }
            #[cfg(test)]
            BEFORE_KEEP.with(|f| if let Some(f) = f.borrow_mut().as_mut() { f(); });
            inbox::keep(&dir, "story.json", &story).map_err(|e| format!("can't save the story: {e}"))?;
            // It may have been opened again since. If not, the next look at GitHub says so.
            if let Some(t) = inbox::over(root, &story.repo, pr).filter(|t| t.state == State::Closed) {
                let _ = inbox::keep_there(&dir, &inbox::There { state: State::Open, ..t });
            }
            (None, dir)
        }
    };
    let repo = story.repo.as_str();
    let revision = again.as_ref().map_or(revision, |o| o.revision);
    if again.is_some() {
        for s in story.before.iter().chain(&story.after) {
            let _ = fs::remove_file(dir.join(&s.file));
        }
    } else {
        // The window may still be showing the last revision, but not the one before it.
        for side in ["before", "after"] {
            let _ = fs::remove_file(dir.join(format!("{side}-{}.png", revision.saturating_sub(2))));
        }
        if was.is_some() {
            let said = if after.is_some() { "Before is still the page from the first time you sent it." } else { "The capture from before is kept for the next --after." };
            notes.insert(0, said.to_owned());
        }
        notes.extend(left);
    }
    if story.owner.is_none() && !repo.contains('/') {
        let whole = at.filter(|o| here::same(o, repo)).map_or_else(|| format!("OWNER/{repo}"), str::to_owned);
        notes.push(format!("Warning: nobody knows whose {repo} #{pr} is, so it is shown apart from any pull request on GitHub. Send it with --repo {whole} to put it with its own."));
    }
    others(root, &given, pr, at, None, err);
    // It only helps to find the agent again, so sending doesn't fail for it.
    let whole = if given.contains('/') { &given } else { repo };
    let _ = env::current_dir().and_then(|at| wake::learn(root, whole, &at));
    if changed.as_ref().is_some_and(Vec::is_empty) {
        notes.push("Warning: before and after look the same. Check that both captures show the change.".into());
    }
    if one(&p, "json").is_some() {
        return Ok(json!({ "repo": repo, "pr": pr, "revision": revision, "new": again.is_none(), "changed": changed, "notes": notes }).to_string());
    }
    let mut said = match again {
        Some(_) => format!("{repo} #{pr} already has this, as revision {revision}. Nothing new was sent."),
        None => format!("Added {repo} #{pr}, revision {revision}."),
    };
    match changed.map_or(0, |c| c.len()) {
        0 => {}
        1 => said += " 1 part changed.",
        n => said += &format!(" {n} parts changed."),
    }
    for n in notes {
        said += &format!("\n{n}");
    }
    Ok(format!("{said}\nRead the answer with: twoup reply --repo {} --pr {pr} --wait 600", inbox::callable(root, repo, pr, at)))
}

/// The name to save the next revision under, or why it can't be saved. A new revision would drop a request
/// the agent doesn't have yet. `old` is the story it was made from.
fn free(root: &Path, given: &str, pr: u32, at: Option<&str>, old: Option<&Story>) -> Result<String, String> {
    let place = inbox::place(root, given, pr, at)?;
    // Without a story of its own, the only repository called that may be another one: just what was asked
    // of it before there was any evidence stops this one.
    let mine = |d: &Decision| place.new.is_none() || d.revision == 0;
    if let Some((repo, d)) = unread(root, &place.repo, pr).filter(|(_, d)| mine(d)).or_else(|| unread(root, place.other.as_deref()?, pr)) {
        let dir = inbox::folder(root, &repo, pr);
        wake::shown(&dir, &d, wake::commit(root, &dir, &d));
        let requests = d.requests.iter().map(|r| format!("\n  {}", r.replace('\n', "\n  "))).collect::<String>();
        let call = inbox::callable(root, &repo, pr, at);
        return Err(format!("{repo} #{pr} has a request you haven't read, so nothing was sent:{requests}\nRead it with: twoup reply --repo {call} --pr {pr}\nThen make the changes and run add again"));
    }
    let repo = place.new.unwrap_or(place.repo);
    let is = |s: &Story| (s.repo.clone(), s.revision);
    if Story::load(root, &repo, pr).as_ref().map(is) != old.map(is) {
        return Err(format!("{repo} #{pr} changed while the captures were taken, so nothing was sent. Run add again"));
    }
    Ok(repo)
}

/// Tells about the unread requests of repositories called the same, which may be the one the agent means.
/// `told` is the one it is getting now.
fn others(root: &Path, given: &str, pr: u32, at: Option<&str>, told: Option<&str>, err: &mut impl Write) {
    for repo in inbox::alike(root, given, pr) {
        if told.is_none_or(|t| !t.eq_ignore_ascii_case(&repo)) && pending(root, &repo, pr).is_some() {
            let _ = writeln!(err, "twoup: note: {repo} #{pr} has an unread request; read it with: twoup reply --repo {} --pr {pr}", inbox::callable(root, &repo, pr, at));
        }
    }
}

/// What `old` showed and `new` doesn't, and how to send it. Only what the agent sent, not what was found
/// by comparing. `removed` is that it took the capture from before out itself.
fn left_out(old: &Story, new: &Story, removed: bool) -> Option<String> {
    let (mut what, mut with) = (Vec::new(), Vec::new());
    let mut lost = |name: String, option: &'static str| {
        what.push(name);
        if !with.contains(&option) {
            with.push(option);
        }
    };
    if old.before.is_some() && new.before.is_none() && !removed {
        lost("the capture from before, whose file is gone".into(), "--before");
    }
    if old.after.is_some() && new.after.is_none() {
        lost("the capture from after".into(), "--after");
    }
    for m in old.metrics.iter().filter(|m| !new.metrics.iter().any(|n| n.name == m.name)) {
        lost(format!("the measurement \"{}\"", m.name), if m.up { "--metric-up" } else { "--metric" });
    }
    for r in old.regions.iter().filter(|r| old.named && !new.regions.iter().any(|n| n.label == r.label)) {
        lost(format!("the mark \"{}\"", r.label), "--mark");
    }
    (!what.is_empty()).then(|| {
        format!(
            "Left out from revision {}, since it may no longer be true: {}. To show it, take it again and run add with {} and all you sent now.",
            old.revision,
            what.join(", "),
            with.join(", ")
        )
    })
}

/// Waits until no other `add` is working on this pull request, under its whole name or its short one. The
/// locks are next to its folder, which may not exist yet or be renamed, and ignore capitals, as the search
/// for the folder does.
fn turn(root: &Path, repo: &str, pr: u32) -> io::Result<Vec<fs::File>> {
    // Repositories whose names lead to the same folder share the lock, so only one of them takes it.
    let mut names = [repo, repo.rsplit('/').next().unwrap_or(repo)].map(|r| inbox::usual(root, r, pr).file_name().unwrap_or_default().to_string_lossy().to_lowercase()).to_vec();
    // Always in the same order, so two of them never wait for each other.
    names.sort();
    names.dedup();
    names.iter().map(|n| inbox::lock(root, &format!(".{n}.lock"))).collect()
}

#[cfg(test)]
thread_local! {
    /// Runs right before `add` writes `story.json`, so tests can race the window without sleeps.
    pub static BEFORE_KEEP: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
}

/// The request for changes that `reply` would give now and the agent doesn't have.
fn pending(root: &Path, repo: &str, pr: u32) -> Option<Decision> {
    // An error only says that nobody asked for anything.
    look(root, repo, pr, None).ok().flatten().filter(|(d, known)| known.missing(d)).map(|(d, _)| d)
}

/// The same, with the name of the repository it is about.
fn unread(root: &Path, repo: &str, pr: u32) -> Option<(String, Decision)> {
    pending(root, repo, pr).map(|d| (d.repo.clone().unwrap_or_else(|| repo.to_owned()), d))
}

/// Whether `new` says and shows the same as `old`.
fn repeats(dir: &Path, old: &Story, new: &Story) -> bool {
    let bare = |s: &Story| {
        let mut s = Story { revision: 0, added: 0, ..s.clone() };
        s.before.iter_mut().chain(&mut s.after).for_each(|shot| shot.file.clear());
        s
    };
    let file = |s: &Shot| fs::read(dir.join(Path::new(&s.file).file_name().unwrap_or_default())).ok();
    let shots = |s: &Story| [s.before.as_ref().map(file), s.after.as_ref().map(file)];
    bare(old) == bare(new) && shots(old) == shots(new)
}

fn mark(v: &str) -> Option<Region> {
    let mut it = v.splitn(5, ',');
    let mut n = || it.next()?.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0);
    let rect = [n()?, n()?, n()?, n()?];
    let label = it.next()?.trim();
    (rect[2] > 0.0 && rect[3] > 0.0 && !label.is_empty()).then(|| Region { rect, label: label.into() })
}

fn metric(v: &str) -> Option<Number> {
    let mut it = v.rsplitn(4, ',');
    let unit = it.next()?.trim().to_owned();
    let mut n = || it.next()?.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0);
    let (after, before) = (n()?, n()?);
    let name = it.next()?.trim();
    // Fields are split from the right so names can have commas. A thousands separator then shifts them:
    // one in BEFORE leaves a number ("1", "$1", "900ms") at the end of the name, one in AFTER leaves one
    // ("200", "200ms", "5 s") in the unit.
    let (head, tail) = name.rsplit_once(',').map_or((None, name), |(head, tail)| (Some(head), tail.trim()));
    let digit = |c: char| c.is_ascii_digit();
    let number_left = tail.parse::<f32>().is_ok()
        || head.is_some() && !tail.contains(char::is_whitespace) && tail.trim_start_matches(|c: char| !c.is_alphanumeric()).starts_with(digit);
    let rest = unit.trim_start_matches(digit);
    let digits = unit.len() - rest.len();
    let shifted = number_left || digits == 3 || digits > 0 && (rest.is_empty() || rest.starts_with(char::is_whitespace));
    (!name.is_empty() && !shifted).then(|| Number { name: name.into(), before, after, unit, up: false })
}

/// The answer that was written, and what tells whether it still counts. `at` is the repository of the
/// folder this runs in, for the names in the error.
pub fn look(root: &Path, repo: &str, pr: u32, at: Option<&str>) -> Result<Option<(Decision, Known)>, String> {
    let story = Story::load(root, repo, pr);
    // A person can also ask for a fix on a pull request nobody sent evidence for.
    let Some(d) = story.as_ref().map_or_else(|| inbox::asked(root, repo, pr), |s| s.decision(root)) else {
        if story.is_none() && github::numbered(root, pr).iter().filter(|p| p.named(repo, None, pr) || p.called(repo)).count() != 1 {
            return Err(format!("{repo} #{pr} is not in the inbox{}", inbox::near(root, repo, pr, at)));
        }
        return Ok(None);
    };
    // By its whole name: another repository could be called the same.
    let whole = story.as_ref().map(|s| s.repo.as_str()).or(d.repo.as_deref()).unwrap_or(repo);
    let dir = inbox::folder(root, whole, pr);
    let listed = github::known(root, whole, story.as_ref().and_then(|s| s.owner.as_deref()), pr);
    let got = match &listed {
        // Only its approval goes with new commits. A request that no agent read here is still given, and
        // `add` still waits for it.
        Ok(Some(g)) if !g.mine && d.verdict == Verdict::Approved => Got::OnGitHub,
        _ => wake::got(&dir, &d),
    };
    let known = Known {
        revision: story.as_ref().map_or(0, |s| s.revision),
        head: listed.map(|g| g.map(|g| g.head_sha)),
        ended: inbox::over(root, whole, pr).is_some(),
        got,
        since: wake::got_at(&dir, &d),
    };
    Ok(Some((d, known)))
}

#[cfg(test)]
pub fn reply(args: &[String], root: &Path) -> Result<(i32, String), String> {
    read_reply(args, root, None, &mut io::sink()).map(|(code, said, _)| (code, said))
}

/// The answer in words, and which one it is.
type Reply = (i32, String, Option<(PathBuf, Decision)>);

fn read_reply(args: &[String], root: &Path, at: Option<&str>, err: &mut impl Write) -> Result<Reply, String> {
    let p = pairs(args, REPLIES)?;
    let wait = one(&p, "wait").map_or(Ok(0), |s| s.parse().map_err(|_| "--wait takes seconds, such as --wait 600"))?;
    let (given, pr, _) = which(&p)?;
    // Nobody waits longer than a year, and a larger number would overflow the clock.
    let end = Instant::now() + Duration::from_secs(u64::min(wait, 31_536_000));
    let json = one(&p, "json").is_some();
    let word = |repo: &str, answer: &str, of: Option<&Decision>| match of {
        _ if !json => answer.to_owned(),
        None => json!({ "repo": repo, "pr": pr, "answer": answer, "requests": [] }).to_string(),
        Some(d) => json!({ "repo": repo, "pr": pr, "answer": answer, "requests": d.requests, "revision": d.revision }).to_string(),
    };
    let mut place = inbox::place(root, &given, pr, at)?;
    loop {
        let repo = &place.repo;
        let mine = look(root, repo, pr, at).inspect_err(|_| others(root, &given, pr, at, None, err))?.filter(|(d, known)| known.gives(d));
        // A request that wasn't read goes before any other answer, wherever it is.
        let missed = || unread(root, place.other.as_deref()?, pr);
        let answer = match mine {
            Some((d, known)) if known.missing(&d) => Some((repo.clone(), d)),
            mine => missed().or_else(|| mine.map(|(d, _)| (repo.clone(), d))),
        };
        if let Some((name, d)) = answer {
            let canonical = d.repo.as_deref().unwrap_or(&name);
            others(root, &given, pr, at, Some(canonical), err);
            let said = match d.verdict {
                _ if d.merged => word(canonical, "merged", Some(&d)),
                Verdict::Approved => word(canonical, "approved", Some(&d)),
                Verdict::Changes if json => word(canonical, "changes", Some(&d)),
                Verdict::Changes => format!("changes\n{}", d.requests.iter().map(|r| r.replace('\n', "\n  ")).collect::<Vec<_>>().join("\n")),
            };
            let dir = inbox::folder(root, canonical, pr);
            return Ok((0, said, Some((dir, d))));
        }
        // Nobody will answer it anymore.
        if let Some(t) = inbox::over(root, repo, pr) {
            others(root, &given, pr, at, None, err);
            return Ok((0, word(repo, if t.state == State::Merged { "merged" } else { "closed" }, None), None));
        }
        if Instant::now() >= end {
            others(root, &given, pr, at, None, err);
            return Ok((2, word(repo, "waiting", None), None));
        }
        thread::sleep(Duration::from_millis(300));
        // Another repository called the same may arrive meanwhile. This goes on with the one it had.
        place = inbox::place(root, &given, pr, at).unwrap_or(place);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Out(Option<ErrorKind>, Vec<u8>);

    impl Write for Out {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if let Some(e) = self.0 {
                return Err(e.into());
            }
            self.1.extend(b);
            Ok(b.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_reader_that_leaves_early_is_not_a_failure() {
        assert_eq!(say(&mut Out(Some(ErrorKind::BrokenPipe), Vec::new()), GUIDE), Ok(false));
        // A full disk is: an agent must not take an empty file for an answer.
        assert!(say(&mut Out(Some(ErrorKind::StorageFull), Vec::new()), GUIDE).is_err());
        let mut out = Out(None, Vec::new());
        assert_eq!((say(&mut out, "approved"), out.1.as_slice()), (Ok(true), &b"approved\n"[..]));
    }

    #[test]
    fn asking_for_the_version_never_opens_the_window() {
        assert_eq!(run(&[]), None);
        for word in ["--version", "-V", "version", "--help", "-h", "help", "guide"] {
            assert_eq!(run(&[word.into()]), Some(0), "{word}");
        }
        // What the framework takes still reaches it.
        assert_eq!(run(&["--list-scenes".into()]), None);
    }

    #[test]
    fn a_mistyped_option_never_opens_the_window() {
        let run = |line: &str| run(&line.split(' ').map(String::from).collect::<Vec<_>>());
        for line in ["--hlep", "-x", "--hlep add", "--theme dark --bogus", "--size=960x600", "--keys typo", "--keys -x"] {
            assert_eq!(run(line), Some(1), "{line}");
        }
        // The window's options keep their values, even one that looks like a mistake.
        for line in ["--scene story-1 --snap -out.png --size 960x600 --theme light", "--list-stories --json", "--list-stories -stories.json", "--keys top-left --snap a.png", "--keys --snap a.png"] {
            assert_eq!(run(line), None, "{line}");
        }
    }
}
