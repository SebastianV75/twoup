//! The folder agents and the app share. Each PR is a folder with `story.json` and its captures,
//! written by `twoup add`; the app answers in `decision.json`. An answer that also goes to GitHub is
//! written once GitHub has it.

use crate::data::{Capture, Evidence, Mark, Metric, Perf, Pr, Shots, Spot};
use crate::flow::{Fault, Seen};
use crate::github::{self, Pull, State};
use crate::wake;
use crate::wire::Inbox;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{env, fs, io, thread};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shot {
    /// File name inside the PR's folder.
    pub file: String,
    pub size: [u32; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Region {
    /// `[x, y, w, h]` in pixels of the "after" capture.
    pub rect: [f32; 4],
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Number {
    pub name: String,
    pub before: f32,
    pub after: f32,
    pub unit: String,
    /// Higher is better, as with frames per second.
    #[serde(default)]
    pub up: bool,
}

/// The name kept for an agent Twoup doesn't know.
pub const UNNAMED: &str = "An agent";

/// An agent's name where it doesn't start the sentence.
pub fn mid_sentence(agent: &'static str) -> &'static str {
    if agent == UNNAMED { "an agent" } else { agent }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Story {
    pub repo: String,
    /// The whole name of the repository, if the agent left the owner out and the folder it was sent from
    /// told it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub pr: u32,
    pub title: String,
    pub ask: String,
    pub agent: String,
    pub revision: u32,
    /// Seconds since 1970.
    pub added: u64,
    /// Missing when the page is new.
    pub before: Option<Shot>,
    pub after: Option<Shot>,
    #[serde(default)]
    pub regions: Vec<Region>,
    /// The agent named the regions itself, instead of them being found by comparing.
    #[serde(default)]
    pub named: bool,
    #[serde(default)]
    pub metrics: Vec<Number>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Approved,
    Changes,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    /// The revision that was looked at; an answer to an older one no longer counts.
    pub revision: u32,
    pub verdict: Verdict,
    #[serde(default)]
    pub requests: Vec<String>,
    /// The commit that was looked at, for a pull request on GitHub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// `owner/name`, when nobody sent evidence and the folder has only this file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// It was merged on GitHub from here. The list there may take a while to say so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub merged: bool,
    /// All that was asked for is that these are gone, so GitHub can tell when it is done. Empty when the
    /// person asked for anything else, and for answers from before Twoup wrote this down.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub only: Vec<Fault>,
}

impl Decision {
    /// GitHub says that all it asked for is done, on that commit or on a later one.
    pub fn solved(&self, g: &Pull) -> bool {
        self.verdict == Verdict::Changes && self.head.is_some() && !self.only.is_empty() && self.only.iter().all(|f| f.gone(g))
    }
}

/// What GitHub says about a pull request that isn't in the list there, kept in its folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct There {
    /// `owner/name`: the agent may have left the owner out.
    pub repo: String,
    pub state: State,
    /// When Twoup found out, in seconds since 1970.
    pub since: u64,
}

const THERE: &str = "there.json";

pub fn there(dir: &Path) -> Option<There> {
    read(&dir.join(THERE))
}

/// How this pull request ended there, if it did.
pub fn over(root: &Path, repo: &str, pr: u32) -> Option<There> {
    ended(&folder(root, repo, pr)).filter(|t| wake::same_repo(&t.repo, repo))
}

pub fn keep_there(dir: &Path, t: &There) -> io::Result<()> {
    keep(dir, THERE, t)
}

/// The same, if it was merged or closed there.
fn ended(dir: &Path) -> Option<There> {
    there(dir).filter(|t| t.state != State::Open)
}

/// Records an answer in a pull request's folder, or takes it back.
pub fn answer(dir: &Path, d: Option<&Decision>) -> io::Result<()> {
    // An answer is worth more than its turn: it is written also where the disk can't lock.
    let _turn = answering(dir.parent().unwrap_or(dir));
    let dir = target(dir, d);
    if let Some(d) = d && newer_story(&dir, d) {
        return Err(io::Error::other("this pull request changed in the meantime. Look at it again"));
    }
    write_answer(&dir, d, wake::WAIT)
}

/// Seconds in which the window surely read a story that arrived.
const READ: u64 = 60;

/// Whether a story newer than `d` already arrived for the same pull request, including one sent with
/// the short name of the repository (without its owner) before the window read it.
fn newer_story(dir: &Path, d: &Decision) -> bool {
    if read::<Story>(&dir.join("story.json")).is_some_and(|s| s.revision > d.revision && d.repo.as_deref().is_none_or(|r| s.repo.eq_ignore_ascii_case(r))) {
        return true;
    }
    let Some(repo) = d.repo.as_deref().filter(|r| d.revision == 0 && r.contains('/')) else { return false };
    let Some(short) = repo.rsplit('/').next().filter(|s| !s.is_empty()) else { return false };
    let (Some(root), Some(pr)) = (dir.parent(), pr_number(dir)) else { return false };
    // An older one was read and is shown apart, so looking again would change nothing.
    let Some(s) = Story::load(root, short, pr).filter(|s| s.revision > d.revision && now().saturating_sub(s.added) <= READ) else { return false };
    // The window only attaches a short-name story to the only open pull request on GitHub it can be about.
    let Some(i) = read::<crate::github::Inbox>(&root.join("github/inbox.json")) else { return true };
    let about = |p: &&Pull| p.named(short, s.owner.as_deref(), pr);
    i.pulls.iter().filter(about).count() < 2 && i.pulls.iter().filter(|p| p.named(repo, None, pr)).all(|p| about(&p))
}

fn pr_number(dir: &Path) -> Option<u32> {
    dir.file_name()?.to_str()?.rsplit_once('-')?.1.parse().ok()
}

/// Takes back `d` because what it asked for is done, unless there is another answer by now.
pub fn retire(dir: &Path, d: &Decision) -> io::Result<()> {
    let _turn = answering(dir.parent().unwrap_or(dir))?;
    if read::<Decision>(&dir.join("decision.json")).as_ref() == Some(d) { write_answer(dir, None, wake::WAIT) } else { Ok(()) }
}

/// Waits until no other window is writing an answer, nor `add` is saving a story.
pub fn answering(root: &Path) -> io::Result<fs::File> {
    lock(root, "answers.lock")
}

/// Where an answer belongs now, inside the lock: `add` may have taken the usual folder since the
/// window chose it.
fn target(dir: &Path, d: Option<&Decision>) -> PathBuf {
    let Some(repo) = d.and_then(|d| d.repo.as_deref()) else { return dir.to_path_buf() };
    let (Some(root), Some(pr)) = (dir.parent(), pr_number(dir)) else { return dir.to_path_buf() };
    folder(root, repo, pr)
}

fn write_answer(dir: &Path, d: Option<&Decision>, wait: u64) -> io::Result<()> {
    let new = d.filter(|d| d.verdict == Verdict::Changes && wake::state(dir, d).is_none());
    if let Some(d) = new {
        if d.repo.is_some() {
            fs::create_dir_all(dir)?;
        }
        // Before the answer, so an agent that reads it right away is known to have it. What waited stays
        // until this one is saved.
        let _ = wake::expect(dir, d, wait);
    }
    if let Err(e) = put_answer(dir, d) {
        new.map(|d| wake::withdraw(dir, d));
        return Err(e);
    }
    // The answer is saved, which is what counts: `twoup reply` gives it even if telling can't be noted.
    let _ = wake::note(dir, d, wait);
    Ok(())
}

fn put_answer(dir: &Path, d: Option<&Decision>) -> io::Result<()> {
    match d {
        Some(d) => {
            if d.repo.is_some() {
                fs::create_dir_all(dir)?;
            }
            keep(dir, "decision.json", d)
        }
        None => match fs::remove_file(dir.join("decision.json")) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

/// The same for one that comes back from GitHub: it may be late, and then a newer answer stays.
pub fn answer_late(dir: &Path, d: &Decision) -> io::Result<()> {
    let _turn = answering(dir.parent().unwrap_or(dir));
    let dir = target(dir, Some(d));
    if read::<Decision>(&dir.join("decision.json")).is_some_and(|now| now.revision > d.revision) { Ok(()) } else { write_answer(&dir, Some(d), 2) }
}

/// The request made about a pull request nobody sent evidence for. An agent may leave the owner out,
/// as long as only one repository can be meant.
pub fn asked(root: &Path, repo: &str, pr: u32) -> Option<Decision> {
    let of = |dir: &Path| read::<Decision>(&dir.join("decision.json")).filter(|d| d.revision == 0);
    let is = |d: &Decision, whole: bool| d.repo.as_deref().is_some_and(|r| r.eq_ignore_ascii_case(repo) || !whole && r.rsplit('/').next().unwrap_or(r).eq_ignore_ascii_case(repo));
    if repo.contains('/') {
        return of(&folder(root, repo, pr)).filter(|d| is(d, true));
    }
    let end = format!("-{pr}");
    let dirs = fs::read_dir(root).ok()?.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(&end));
    let mut found = dirs.filter_map(|e| of(&e.path())).filter(|d| is(d, false));
    found.next().filter(|_| found.next().is_none())
}

/// The whole name of the repository meant by `repo`, which may lack its owner or its capitals. The same
/// name if nothing in the inbox is called that. An error if it could be more than one.
pub fn whole(root: &Path, repo: &str, pr: u32) -> Result<String, String> {
    // By its name, not its folder: a disk that ignores capitals opens it under any spelling.
    if let Some(s) = Story::load(root, repo, pr).filter(|s| s.repo.eq_ignore_ascii_case(repo)) {
        return Ok(s.repo);
    }
    let is = |r: &str| r.eq_ignore_ascii_case(repo) || !repo.contains('/') && r.rsplit('/').next().is_some_and(|r| r.eq_ignore_ascii_case(repo));
    let mut all: Vec<String> = names(root, pr).into_iter().filter(|r| is(r)).collect();
    all.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    match all.len() {
        0 => Ok(repo.to_owned()),
        1 => Ok(all.remove(0)),
        _ => Err(format!("{repo} #{pr} could be {}; say which with --repo", all.join(" or "))),
    }
}

/// Where a command goes on with a pull request.
#[derive(Debug, PartialEq)]
pub struct Place {
    /// The repository, by the name it has in the inbox.
    pub repo: String,
    /// The other name the same repository has there, if its evidence was sent under both.
    pub other: Option<String>,
    /// The name for a new story, while there is nothing to go on with.
    pub new: Option<String>,
}

/// Where the pull request `repo` is, which may lack its owner. `here` is the whole name of the repository
/// of the folder the command runs in. It tells what a short name means there, never whose a story that was
/// already saved is.
pub fn place(root: &Path, repo: &str, pr: u32, here: Option<&str>) -> Result<Place, String> {
    let short = short(repo);
    let story = Story::load(root, short, pr).map(|s| s.repo);
    // By its short name, a story is of the folder it was sent from whatever GitHub said since: a fork can't
    // tell where its pull requests go.
    let owner = owner(root, short, pr, here.filter(|_| !repo.contains('/')));
    // A story that nobody knows whose it is goes by its short name everywhere.
    let here = here.filter(|h| self::short(h).eq_ignore_ascii_case(short) && (story.is_none() || owner.is_some()));
    let Some(meant) = Some(repo).filter(|r| r.contains('/')).or(here).or(owner.as_deref()) else {
        let new = story.is_none().then(|| repo.to_owned());
        return Ok(Place { repo: whole(root, repo, pr)?, other: None, new });
    };
    let mine = story.clone().filter(|_| owner.as_deref().is_some_and(|o| o.eq_ignore_ascii_case(meant)));
    let full = whole(root, meant, pr)?;
    let there = names(root, pr).iter().any(|r| r.eq_ignore_ascii_case(&full));
    Ok(match mine {
        // Evidence goes on where it is, also if there is only a request under the whole name.
        Some(mine) if Story::load(root, &full, pr).is_none() => Place { repo: mine, other: there.then_some(full), new: None },
        other => {
            // The short name would write over the story of another repository.
            let new = if story.is_some() { meant } else { repo };
            Place { repo: full, other, new: (!there).then(|| new.to_owned()) }
        }
    })
}

fn short(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo)
}

/// The whole name of the repository of the story sent under a short one: `here` if it was sent from there,
/// or else what GitHub said, or else what the folder it was sent from did. Nothing if it could be about two
/// pull requests: one in the fork it was sent from and one made from it.
fn owner(root: &Path, short: &str, pr: u32, here: Option<&str>) -> Option<String> {
    let story = Story::load(root, short, pr)?;
    let whole = |r: &String| r.contains('/') && self::short(r).eq_ignore_ascii_case(short);
    let sent = story.owner.filter(whole);
    if sent.as_deref().zip(here).is_some_and(|(s, h)| s.eq_ignore_ascii_case(h)) {
        return sent;
    }
    if let Some(said) = there(&folder(root, short, pr)).map(|t| t.repo).filter(whole) {
        return Some(said);
    }
    let sent = sent?;
    let mut about = github::numbered(root, pr).into_iter().filter(|p| p.named(short, Some(&sent), pr));
    match (about.next(), about.next()) {
        (Some(_), Some(_)) => None,
        (Some(p), None) => Some(p.repo),
        _ => Some(sent),
    }
}

/// Whether the story sent under the short name of `whole` is of that repository.
pub fn sent_as_short(root: &Path, whole: &str, pr: u32) -> bool {
    owner(root, short(whole), pr, Some(whole)).is_some_and(|o| o.eq_ignore_ascii_case(whole))
}

/// Whether there is a story under the short name of `whole` that nobody knows whose it is.
pub fn nobodys(root: &Path, whole: &str, pr: u32) -> bool {
    Story::load(root, short(whole), pr).is_some_and(|s| s.owner.is_none()) && owner(root, short(whole), pr, None).is_none()
}

/// Whether the inbox has something about `pr` of the repository `whole`, by that name.
pub fn has_whole(root: &Path, whole: &str, pr: u32) -> bool {
    names(root, pr).iter().any(|r| r.eq_ignore_ascii_case(whole))
}

/// The same, under either name.
pub fn has(root: &Path, whole: &str, pr: u32) -> bool {
    sent_as_short(root, whole, pr) || has_whole(root, whole, pr)
}

/// How to call `repo` in a command that runs in a folder of `here`, where a short name may be another one.
pub fn callable(root: &Path, repo: &str, pr: u32, here: Option<&str>) -> String {
    let owner = if repo.contains('/') { None } else { owner(root, repo, pr, here) };
    owner.filter(|o| here.is_some_and(|h| !h.eq_ignore_ascii_case(o))).unwrap_or_else(|| repo.to_owned())
}

/// The names in the inbox that `repo` could be written as, or be mistaken for.
pub fn alike(root: &Path, repo: &str, pr: u32) -> Vec<String> {
    let mut all = names(root, pr);
    all.retain(|r| short(r).eq_ignore_ascii_case(short(repo)));
    all.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    all
}

/// The repositories with a pull request `pr` in the inbox, in order.
fn names(root: &Path, pr: u32) -> Vec<String> {
    let end = format!("-{pr}");
    let dirs = fs::read_dir(root).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(&end)).map(|e| e.path());
    let of = |d: PathBuf| read::<Story>(&d.join("story.json")).map(|s| s.repo).or_else(|| read::<Decision>(&d.join("decision.json"))?.repo);
    let mut all: Vec<String> = dirs.filter_map(of).collect();
    all.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
    all
}

/// What to say after "not in the inbox": the same number in other repositories, or how to send it.
pub fn near(root: &Path, repo: &str, pr: u32, here: Option<&str>) -> String {
    let mut others: Vec<String> = names(root, pr).into_iter().filter(|r| !r.eq_ignore_ascii_case(repo)).map(|r| callable(root, &r, pr, here)).collect();
    others.sort_by_key(|r| r.to_lowercase());
    others.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    let others: Vec<String> = others.into_iter().take(3).map(|r| format!("{r} #{pr}")).collect();
    if others.is_empty() { "; send it first with twoup add".into() } else { format!("; there is {}. Say which with --repo", others.join(", ")) }
}

pub fn root() -> PathBuf {
    let set = |k: &str| env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("TWOUP_DIR").unwrap_or_else(|| {
        set("XDG_DATA_HOME")
            .or_else(|| env::home_dir().map(|h| h.join(".local/share")))
            .unwrap_or_else(env::temp_dir)
            .join("twoup/inbox")
    })
}

/// The name of a PR's folder. Anything in the repository name that could leave `root` is replaced, so
/// `acme/my.app` and `acme/my_app` have the same one: see [`folder`].
pub fn usual(root: &Path, repo: &str, pr: u32) -> PathBuf {
    let safe: String = repo.chars().map(|c| if c.is_ascii_alphanumeric() || "-_".contains(c) { c } else { '_' }).collect();
    root.join(format!("{safe}-{pr}"))
}

/// The name that only this repository can have. A usual one has no commas.
fn own(root: &Path, repo: &str, pr: u32) -> PathBuf {
    let safe: String = repo.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { ',' }).collect();
    root.join(format!("{safe},-{pr}"))
}

/// Whether `dir` holds a story, an answer or how a pull request ended.
fn used(dir: &Path) -> bool {
    dir.is_dir() && ["story.json", "decision.json", THERE].iter().any(|f| dir.join(f).is_file())
}

/// Whether `dir`, a usual folder, belongs to `repo` rather than another repository whose name maps to
/// the same folder.
fn belongs(dir: &Path, repo: &str) -> bool {
    let is = |file: &str| whose(dir, file).map(|r| r.eq_ignore_ascii_case(repo));
    match is("story.json") {
        Some(true) => true,
        // Before each had its own, an answer about one could end up next to the story of the other.
        story => match is("decision.json") {
            Some(mine) => mine,
            None => story.is_none() && whose(dir, THERE).is_none_or(|r| wake::same_repo(&r, repo)),
        },
    }
}

/// The PR's folder: the usual one, or its own if another repository has that. An existing folder in
/// other capitals is used as is, since GitHub ignores them.
pub fn folder(root: &Path, repo: &str, pr: u32) -> PathBuf {
    let (usual, own) = (usual(root, repo, pr), own(root, repo, pr));
    let (Some(u_name), Some(o_name)) = (usual.file_name(), own.file_name()) else { return usual };
    let (mut usuals, mut owns) = (Vec::new(), Vec::new());
    for e in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = e.file_name();
        if name.eq_ignore_ascii_case(o_name) {
            let d = e.path();
            if used(&d) {
                owns.push(d);
            }
        } else if name.eq_ignore_ascii_case(u_name) {
            let d = e.path();
            if used(&d) {
                usuals.push(d);
            }
        }
    }
    let order = |v: &mut Vec<PathBuf>, wanted: &Path| {
        v.sort_by(|a, b| (a != wanted).cmp(&(b != wanted)).then_with(|| a.file_name().cmp(&b.file_name())));
    };
    order(&mut owns, &own);
    if let Some(d) = owns.into_iter().next() {
        return d;
    }
    order(&mut usuals, &usual);
    if usuals.is_empty() {
        usual
    } else if let Some(d) = usuals.into_iter().find(|d| belongs(d, repo)) {
        d
    } else {
        own
    }
}

/// Where `add` writes: the same folder, unless the story there is of another repository.
pub fn room(root: &Path, repo: &str, pr: u32) -> PathBuf {
    let dir = folder(root, repo, pr);
    if whose(&dir, "story.json").is_some_and(|r| !r.eq_ignore_ascii_case(repo)) { own(root, repo, pr) } else { dir }
}

/// The repository a file in a PR's folder is about, if it says so.
fn whose(dir: &Path, file: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Whose {
        repo: Option<String>,
    }
    read::<Whose>(&dir.join(file))?.repo
}

pub fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    #[cfg(test)]
    let now = now + LATER.get();
    now
}

#[cfg(test)]
thread_local! {
    /// Seconds a test has moved the clock ahead.
    pub static LATER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub fn keep<T: Serialize>(dir: &Path, name: &str, v: &T) -> io::Result<()> {
    put(dir, name, v, false)
}

/// The same, for what has to be there after a power cut too.
pub fn keep_firmly<T: Serialize>(dir: &Path, name: &str, v: &T) -> io::Result<()> {
    put(dir, name, v, true)?;
    File::open(dir)?.sync_all()
}

fn put<T: Serialize>(dir: &Path, name: &str, v: &T, firmly: bool) -> io::Result<()> {
    // Two threads may be writing the same file.
    static TURN: AtomicU64 = AtomicU64::new(0);
    let tmp = dir.join(format!(".{name}.{}.{}", std::process::id(), TURN.fetch_add(1, Ordering::Relaxed)));
    let v = serde_json::to_vec_pretty(v)?;
    let done = File::create(&tmp).and_then(|mut f| {
        f.write_all(&v)?;
        if firmly { f.sync_all() } else { Ok(()) }
    });
    // Readers see the old file or the new one, never half of it.
    let done = done.and_then(|()| fs::rename(&tmp, dir.join(name)));
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

/// Waits until no other window has `name`. The system lets go of it if Twoup ends halfway.
pub fn lock(dir: &Path, name: &str) -> io::Result<fs::File> {
    fs::create_dir_all(dir)?;
    let f = fs::File::options().create(true).truncate(false).write(true).open(dir.join(name))?;
    f.lock()?;
    Ok(f)
}

pub fn read<T: for<'a> Deserialize<'a>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// What was chosen in the window, kept next to the stories.
#[derive(Serialize, Deserialize)]
struct Settings {
    dark: bool,
}

/// The theme chosen last, or nothing if none ever was.
pub fn theme(root: &Path) -> Option<bool> {
    read::<Settings>(&root.join("settings.json")).map(|s| s.dark)
}

pub fn keep_theme(root: &Path, dark: bool) -> io::Result<()> {
    fs::create_dir_all(root)?;
    keep(root, "settings.json", &Settings { dark })
}

/// What each pull request was like when it was last looked at, by its key.
pub fn seen(root: &Path) -> HashMap<String, Seen> {
    read(&root.join("seen.json")).unwrap_or_default()
}

/// Writes down what `key` was like. Another window may have written the others since they were read.
/// Forgets what nobody has looked at in two months.
pub fn keep_seen(root: &Path, key: &str, seen: &mut HashMap<String, Seen>) -> io::Result<()> {
    for (k, there) in self::seen(root) {
        if k != key {
            seen.insert(k, there);
        }
    }
    let old = now().saturating_sub(60 * 86_400);
    seen.retain(|_, s| s.at >= old);
    fs::create_dir_all(root)?;
    keep(root, "seen.json", seen)
}

impl Story {
    #[cfg(test)]
    pub fn save(&self, root: &Path) -> io::Result<()> {
        keep(&folder(root, &self.repo, self.pr), "story.json", self)
    }

    pub fn load(root: &Path, repo: &str, pr: u32) -> Option<Story> {
        read(&folder(root, repo, pr).join("story.json")).filter(|s: &Story| s.repo.eq_ignore_ascii_case(repo))
    }

    /// A number too large to be one can't be told to a window, and would take the other stories with it.
    fn finite(&self) -> bool {
        self.metrics.iter().flat_map(|m| [m.before, m.after]).chain(self.regions.iter().flat_map(|r| r.rect)).all(f32::is_finite)
    }

    pub fn decision(&self, root: &Path) -> Option<Decision> {
        read(&folder(root, &self.repo, self.pr).join("decision.json")).filter(|d: &Decision| d.revision == self.revision)
    }

    /// The story as the window draws it. The text in it is leaked because sample PRs are static: a few
    /// kilobytes for each revision that arrives while the app is open.
    pub fn to_pr(&self, root: &Path) -> Pr {
        let dir = folder(root, &self.repo, self.pr);
        let mut evidence = Vec::new();
        if let Some(after) = &self.after {
            // A file name only: a story can't point the app at something outside its folder.
            let at = |s: &Shot| (dir.join(Path::new(&s.file).file_name().unwrap_or_default()), s.size);
            let marks = self
                .regions
                .iter()
                .map(|r| Mark { spot: Spot::Changed, rect: r.rect, label: r.label.clone().leak() })
                .collect();
            evidence.push(Evidence::Interface(Capture::Shots(Box::leak(Box::new(Shots { before: self.before.as_ref().map(at), after: at(after), marks, published: false })))));
        }
        if !self.metrics.is_empty() {
            let metrics: Vec<Metric> = self
                .metrics
                .iter()
                .map(|m| Metric { name: m.name.clone().leak(), before: m.before, after: m.after, unit: m.unit.clone().leak(), finding: None, up: m.up })
                .collect();
            evidence.push(Evidence::Performance(Box::leak(Box::new(Perf {
                title: "Measured by the agent",
                unit: "",
                x_label: "",
                xs: &[],
                before: &[],
                after: &[],
                top: 0.0,
                budget: None,
                source: "",
                metrics: metrics.leak(),
            }))));
        }
        let note = match (&self.before, &self.after, self.regions.len()) {
            (_, None, _) => "New measurements",
            (None, _, _) => "A new page",
            (_, _, 0) => "Before and after look the same",
            (_, _, 1) if self.named => self.regions[0].label.clone().leak(),
            (_, _, 1) => "1 part changed",
            (_, _, n) => format!("{n} parts changed").leak(),
        };
        Pr {
            id: self.pr,
            repo: self.repo.clone().leak(),
            agent: self.agent.clone().leak(),
            age: "",
            added: Some(self.added),
            title: self.title.clone().leak(),
            prompt: if self.ask.is_empty() { &[] } else { vec![(&*self.ask.clone().leak(), true)].leak() },
            findings: &[],
            results: &[],
            checks: &[],
            undo: "",
            evidence: evidence.leak(),
            code: &[],
            notes: &[],
            working_on: None,
            note: Some(note),
            github: None,
        }
    }
}

/// Every story in the folder, oldest first. Unreadable ones are skipped.
pub fn load_all(root: &Path) -> Vec<Story> {
    let Ok(dir) = fs::read_dir(root) else { return Vec::new() };
    let mut v: Vec<Story> = dir
        .flatten()
        .filter_map(|e| read::<Story>(&e.path().join("story.json")))
        .filter(|s| s.after.is_some() || !s.metrics.is_empty())
        .collect();
    v.sort_by_key(|s| (s.added, s.pr));
    v
}

/// Order-independent fingerprint of every one of `files` in the folders of `root`, reusing `buf` to avoid
/// per-poll heap allocations.
fn stamps(root: &Path, files: &[&str], buf: &mut PathBuf) -> (u64, u64, usize) {
    let Ok(dir) = fs::read_dir(root) else { return (0, 0, 0) };
    let (mut h1, mut h2, mut count) = (0u64, 0u64, 0usize);
    for entry in dir.flatten() {
        let name = entry.file_name();
        for (i, file) in files.iter().enumerate() {
            buf.clear();
            buf.push(root);
            buf.push(&name);
            buf.push(file);
            let Ok(meta) = fs::metadata(&*buf) else { continue };
            let Ok(mtime) = meta.modified() else { continue };
            let dur = mtime.duration_since(UNIX_EPOCH).unwrap_or_default();
            let mut a: u64 = 0xcbf29ce484222325;
            let mut b: u64 = 0x9e3779b97f4a7c15;
            for &byte in name.as_encoded_bytes() {
                a = (a ^ u64::from(byte)).wrapping_mul(0x100000001b3);
                b = b.rotate_left(7) ^ u64::from(byte).wrapping_mul(0x517cc1b727220a95);
            }
            for v in [dur.as_secs(), u64::from(dur.subsec_nanos()), meta.len(), i as u64] {
                a = (a ^ v).wrapping_mul(0x100000001b3);
                b = (b ^ v.rotate_left(19)).wrapping_mul(0x94d049bb133111eb);
            }
            h1 = h1.wrapping_add(a);
            h2 ^= b;
            count += 1;
        }
    }
    (h1, h2, count)
}

/// Every story with its answer, and the answers about pull requests nobody sent evidence for.
pub fn everything(root: &Path) -> Inbox {
    let stories: Vec<_> = load_all(root).into_iter().filter(Story::finite).map(|s| (s.decision(root), s)).map(|(d, s)| (s, d)).collect();
    let mut asked: Vec<(u32, Decision)> = Vec::new();
    for e in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = e.file_name();
        let Some(pr) = name.to_str().and_then(|n| n.rsplit_once('-')?.1.parse::<u32>().ok()) else { continue };
        let Some(d) = read::<Decision>(&e.path().join("decision.json")).filter(|d| d.revision == 0) else { continue };
        // Where it would be looked for, and nowhere else.
        if d.repo.as_deref().is_some_and(|r| folder(root, r, pr) == e.path()) {
            asked.push((pr, d));
        }
    }
    asked.sort_by(|a, b| (&a.1.repo, a.0).cmp(&(&b.1.repo, b.0)));
    Inbox { stories, asked }
}

/// Calls `on` with every story whenever one arrives or changes, until it returns false.
pub fn watch(root: PathBuf, mut on: impl FnMut(Vec<Story>) -> bool + Send + 'static) {
    changes(root.clone(), &["story.json"], move || on(load_all(&root)));
}

/// Calls `on` whenever a story or an answer changes, until it returns false.
pub fn watch_all(root: PathBuf, on: impl FnMut() -> bool + Send + 'static) {
    changes(root, &["story.json", "decision.json"], on);
}

fn changes(root: PathBuf, files: &'static [&'static str], mut on: impl FnMut() -> bool + Send + 'static) {
    thread::spawn(move || {
        let mut buf = PathBuf::with_capacity(root.as_os_str().len() + 64);
        let mut last = None;
        loop {
            let s = stamps(&root, files, &mut buf);
            if last != Some(s) {
                last = Some(s);
                if !on() {
                    return;
                }
            }
            thread::sleep(Duration::from_millis(500));
        }
    });
}
