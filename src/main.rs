//! Twoup: review pull requests written by agents from their evidence.

#![forbid(unsafe_code)]

mod answer;
mod artifacts;
mod capture;
mod cli;
mod data;
mod evidence;
mod flow;
mod github;
mod here;
mod inbox;
mod journal;
mod keys;
mod link;
mod notify;
mod outbox;
mod published;
mod request;
mod reread;
mod service;
mod setup;
mod shoot;
mod theme;
mod ui;
mod update;
mod update_view;
mod view;
mod wake;
mod wire;

use answer::{Got, Known};
use artifacts::{Gallery, Told, Want};
use data::{Capture, Evidence, PRS, Pr, Spot, Status};
use flow::{Group, Seen, Step, Tone};
use github::zones::{self, Reading, Touched};
use github::{Ci, Line, Look, News, Pull, Trouble};
use inbox::{Decision, Story, There, Verdict};
use outbox::{Act, Doubt, Outbox, Yes};
use request::Request;
use reread::{Code, New};
use rune::tok::motion;
use rune::{App as RuneApp, AppSpec, Image, ImageCache, ImageLimits, Key, KeyEvent, SurfaceFit, TextEdit, Tx, WakeKey, Waker};
use rune_kit::Kit;
use rune_kit::diff::{Annotation, DiffMode, DiffState, FileDiff, LineRef, Side};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, UNIX_EPOCH};
use update::Stuck;
use update_view::Phase;
use wake::State;

const APP_ID: &str = "dev.sebasval.twoup";

/// How much larger than fitted a capture can be seen.
const ZOOMS: [f32; 7] = [1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0];
/// Seconds the notice with Undo stays up, and how long it waits again if it was in use.
const NOTICE: f64 = 10.0;
const NOTICE_AGAIN: f64 = 4.0;
const NOTICE_WAKE: WakeKey = WakeKey::new(1);
const AGE_WAKE: WakeKey = WakeKey::new(2);
/// The least seconds between two refreshes of the ages, however many stories there are.
const AGE_REST: u64 = 30;
/// Seconds a PR has to be open, with the window in use, to count as looked at.
const LOOK: f64 = 1.0;
const LOOK_WAKE: WakeKey = WakeKey::new(3);
const OUTBOX_WAKE: WakeKey = WakeKey::new(4);
const CODE_WAKE: WakeKey = WakeKey::new(6);
/// Seconds after a decision or a question in which a second press is taken for the same one.
const CALM: f64 = 0.6;

#[derive(Default)]
pub struct ListCache {
    fingerprint: u64,
    valid: bool,
    /// The PRs in view: what is to be decided, then what waits.
    entries: Vec<usize>,
    /// How many of them are to be decided.
    decide: usize,
}

/// What is known from GitHub besides the pull requests themselves.
#[derive(Default)]
pub struct Github {
    line: Option<Line>,
    /// The same, for what is published on them.
    published: Option<artifacts::Line>,
    /// And another for the issues they come from.
    asked: Option<request::Line>,
    /// Another window is being used.
    aside: bool,
    /// How the window was looked at when the background was last told.
    look: Look,
    /// It is being read for the first time.
    pub connecting: bool,
    /// The list as it was read last, without its PRs: those are in the window.
    pub inbox: Option<github::Inbox>,
    /// When the list on disk had been read, as the window opened.
    pub kept: Option<u64>,
    /// GitHub has given the list since then.
    read_now: bool,
    /// Why the last read failed.
    pub trouble: Option<Trouble>,
    /// The person asked to read it again, and there is no answer yet.
    pub trying: bool,
    /// The same, for a PR that could not be read: the list answers first.
    trying_pull: Option<usize>,
    /// And for the issues it comes from.
    trying_asked: Option<usize>,
    /// The person asked for the samples, having nothing of their own.
    pub examples: bool,
    /// What only an open PR needs, for each one opened. The code is in `App::diffs`.
    pub details: HashMap<usize, Details>,
    /// Rows whose PR is no longer open there.
    closed: HashSet<usize>,
    /// Goes up with every change, for what is drawn from here.
    pub version: u32,
}

/// What is new in the code of the open PR since it was last looked at.
pub struct Reread {
    pub added: usize,
    pub removed: usize,
    pub gone: usize,
    /// Only that is on screen.
    pub only: bool,
    diff: DiffState,
}

#[derive(Default)]
pub struct Details {
    /// The commit the code shown is from. Nothing until it is read.
    pub head: Option<String>,
    /// What those files touch.
    touched: Option<ReadTouches>,
    pub checks: Vec<github::Check>,
    /// The commit the checks are about.
    pub checked: String,
    pub notes: Vec<github::Note>,
    pub unseen: github::Unseen,
    pub missed: github::Missed,
    pub trouble: Option<Trouble>,
    /// The issues it comes from. Nothing until they are read.
    pub request: Option<Request>,
    /// Why they could not be read the last time.
    pub unasked: Option<Trouble>,
    /// What is published on it. Nothing until it is read.
    pub published: Option<&'static Gallery>,
    /// Why that could not be read.
    pub unread: Option<Trouble>,
}

/// The zones of the files read on opening a PR.
struct ReadTouches {
    /// The commit they are from, and the branch they were compared with: on another one they are
    /// other files.
    head: String,
    base: String,
    /// How many came.
    read: u32,
    zones: Vec<zones::Touch>,
}

/// What the last answer or postponement was, to take it back.
pub struct Undo {
    at: usize,
    /// Only for the samples: the rest is known from what is on disk and on GitHub.
    status: Status,
    pub said: String,
    /// The answer it replaced.
    was: Option<Decision>,
    /// The answer that was given.
    gave: Option<Decision>,
    later: bool,
}

/// The repository, the commit and the branch it goes into, and the revision of its evidence.
type Version = (Option<[String; 3]>, u32);

/// A request left unfinished when the window closed: each finding by its title, whether it
/// was ticked, and what was written.
type Left = (Vec<(String, bool)>, String);

/// What is in the composer, or was when it closed.
#[derive(Clone, Default)]
struct Draft {
    /// What is ticked.
    include: Vec<bool>,
    note: String,
    /// The note is what Twoup wrote by itself, and is written again from what is known by then. Not
    /// once it was sent: from there on it has to stay as it was.
    offered: bool,
    /// The request was made: it is on GitHub, or where the agent reads it. Wherever its PR goes, it is
    /// only here to start from another time, and never written down as unfinished.
    arrived: bool,
}

pub struct App {
    /// The samples, then what agents sent and what is on GitHub, in the order it came. A PR keeps
    /// its place, so an index is good for as long as the window is open.
    pub prs: Vec<&'static Pr>,
    pub stories: Vec<Story>,
    /// Where each story is in `prs`.
    places: Vec<usize>,
    pub github: Github,
    /// The samples are in the list. They leave it once there are real PRs.
    pub samples: bool,
    /// The folder shared with agents.
    pub root: PathBuf,
    arrivals: Option<Receiver<Vec<Story>>>,
    /// What came of telling agents, by the folder of each pull request.
    told: wake::Told,
    tellings: Option<Receiver<wake::Told>>,
    /// What didn't arrive and was said, or was so before the window opened. Nothing until that is known.
    told_off: Option<HashSet<(PathBuf, (State, u64))>>,
    pub notices: notify::Notices,
    /// The folder has been read once.
    loaded: bool,
    images: ImageCache,
    /// What keeps the pictures of the list decoded.
    thumbs: RefCell<VecDeque<Thumbs>>,
    /// A row's pictures were left for later: there was too much being read.
    thumbs_wait: Cell<bool>,
    /// What was asked of `images` and is still being read, with the size of its file.
    /// Holding the handle keeps Rune from silently cancelling it without waking `poll`,
    /// and ensures a dropped capture still counts toward the limit until it finishes.
    files: RefCell<Vec<(Image, u64)>>,
    #[cfg(test)]
    held_images: RefCell<HashSet<rune::ImageId>>,
    #[cfg(test)]
    hold_new: Cell<bool>,
    /// The open PR's captures, before and after. Letting go of one frees it.
    pub shots: [Option<Image>; 2],
    /// The same captures with all their pixels, once they are looked at up close.
    pub sharp: [Option<Image>; 2],
    /// Which captures those are.
    drawn: Option<&'static data::Shots>,
    /// The captures wait for the first frame, which tells the scale to decode them at.
    shots_wait: bool,
    /// Which of `view::SIZES` they were read for.
    shots_size: usize,
    /// The same ones on their way for a larger window. The ones there stay until these are ready.
    larger: Option<[Option<Image>; 2]>,
    /// Something that went wrong, said once.
    pub problem: Option<String>,
    /// The open PR changed while it was being read.
    pub news: Option<String>,
    /// The changed part `n` went to last, on a capture nobody has judged.
    pub spot: Option<usize>,
    pub status: Vec<Status>,
    /// What was asked of the agent, per PR.
    pub asked: Vec<Vec<String>>,
    /// What waits is listed too, under what is to be decided.
    pub waiting_open: bool,
    /// The open PR keeps its row when it starts waiting, so news never takes it away while it is read.
    reading: bool,
    /// What each PR was like when it was last looked at, by its key.
    pub known: HashMap<String, Seen>,
    /// What the open one was like the time before this one.
    base: Option<Seen>,
    /// Which version of the open PR has been looked at, and which one is being looked at since when.
    looked: usize,
    looking: Option<(usize, f64)>,
    /// The code of the open one as it was the time before, and what is new in it since.
    code_base: Option<Code>,
    pub reread: Option<Reread>,
    /// Which PR's code is being looked at since when, and the commit whose code has been.
    code_looking: Option<(usize, f64)>,
    code_looked: Option<String>,
    /// Rows with an agent's evidence whose PR was merged or closed on GitHub.
    ended: HashMap<usize, There>,
    /// Rows put away, and until when, in seconds since 1970.
    pub later: HashMap<usize, u64>,
    pub repo: Option<&'static str>,
    pub sel: usize,
    pub tab: usize,
    /// Which of the published captures is open.
    pub picture: usize,
    /// The evidence was closed.
    pub shut: bool,
    /// The kind that is open was chosen, not opened by the app.
    pub picked: bool,
    /// The finding pointed at, in the list and on the evidence.
    pub focus: usize,
    /// Where the before/after divider sits, 0 to 1.
    pub split: f32,
    pub side_by_side: bool,
    /// How much larger than fitted the capture is drawn.
    pub zoom: f32,
    /// The point of the capture in the middle of its frame, 0 to 1 each way. Before and after share it.
    pub at: [f32; 2],
    /// Where `at` was when a drag began, or nothing if the drag moves the divider.
    pub grab: Option<[f32; 2]>,
    /// The room the last frame had for captures: width, height when zoomed in, and the height that
    /// shows a whole one without scrolling.
    pub room: Cell<[f32; 3]>,
    /// Asks for a frame from where there is no `Tx`.
    wake: Option<Waker>,
    /// How far down the capture the middle of the window is, 0 to 1.
    pub seen: Cell<f32>,
    /// The mark under the pointer, whose label shows whole.
    pub lit: Option<usize>,
    pub hover: Option<usize>,
    pub diffs: Vec<DiffState>,
    pub composing: bool,
    pub include: Vec<bool>,
    pub note: TextEdit,
    /// Requests left unfinished or just sent, per PR.
    drafts: HashMap<usize, Draft>,
    /// What the composer opened with.
    opened: Draft,
    /// Merge was pressed on a PR there is something to say about first.
    pub confirming: bool,
    /// What the question says, for a PR on GitHub.
    pub doubts: Vec<Doubt>,
    /// The security warnings that were known when the question came up.
    warned: Vec<github::Warning>,
    /// Decisions on their way to GitHub.
    pub outbox: Outbox,
    pub updates: update_view::Updates,
    /// No decision is taken before this moment: it would be the end of a double press, or about
    /// something that changed under the finger.
    pub calm: f64,
    /// The same, for taking one back.
    pub undo_calm: f64,
    /// What the PR was like when its request was started.
    asking: Version,
    pub undo: Option<Undo>,
    /// The notice that offers it is up. `z` works after it goes.
    pub notice: bool,
    /// When the notice goes. Unset until `poll` sees it.
    notice_due: Option<f64>,
    /// The pointer is on the notice.
    pub held: bool,
    /// When an age in the list next reads differently, in seconds since 1970. 0 finds out.
    age_due: u64,
    /// `None` follows the system.
    pub dark: Option<bool>,
    /// Where choices are kept. Unset outside the real window, so pictures and tests leave no trace.
    prefs: Option<PathBuf>,
    /// The list is at the left of the open PR.
    pub sidebar: bool,
    /// The menu that is open.
    pub menu: Option<view::Menu>,
    /// The shortcuts are up, over everything else.
    pub keys: bool,
    /// A long description or request is open in full.
    pub whole: bool,
    /// The list is scrolled to its start.
    pub list_top: Cell<bool>,
    /// The words being written don't fit in their field, which scrolls.
    pub note_scrolls: Cell<bool>,
    /// Came in while the window was open and hasn't been opened yet.
    pub arrived: HashSet<usize>,
    /// Last observed window scale factor, used to decode captures at display resolution. Zero
    /// until the first frame, and held at zero while Rune is still handing over from `CpuPainter`.
    pub scale: Cell<f32>,
    /// The window is drawing its first frames on the CPU while waiting for the GPU to attach.
    pub cpu_boot: Cell<bool>,
    pub list_cache: RefCell<ListCache>,
    pub kits: [Kit; 2],
}

impl App {
    fn new() -> App {
        let mut s = App {
            prs: PRS.iter().collect(),
            stories: Vec::new(),
            places: Vec::new(),
            github: Github::default(),
            samples: true,
            root: inbox::root(),
            arrivals: None,
            told: wake::Told::new(),
            tellings: None,
            told_off: None,
            notices: notify::Notices::default(),
            loaded: false,
            thumbs: RefCell::default(),
            thumbs_wait: Cell::new(false),
            files: RefCell::default(),
            #[cfg(test)]
            held_images: RefCell::default(),
            #[cfg(test)]
            hold_new: Cell::new(false),
            images: ImageCache::new(Arc::new(|| {})).with_default_limits(image_limits()),
            shots: [None, None],
            sharp: [None, None],
            drawn: None,
            shots_wait: false,
            shots_size: 0,
            larger: None,
            problem: None,
            news: None,
            spot: None,
            status: PRS.iter().map(sample_status).collect(),
            asked: PRS.iter().map(|p| p.working_on.iter().map(|w| w.to_string()).collect()).collect(),
            waiting_open: false,
            reading: true,
            known: HashMap::new(),
            base: None,
            looked: 0,
            looking: None,
            code_base: None,
            reread: None,
            code_looking: None,
            code_looked: None,
            ended: HashMap::new(),
            later: HashMap::new(),
            repo: None,
            sel: 0,
            tab: 0,
            picture: 0,
            shut: false,
            picked: false,
            focus: 0,
            split: 0.5,
            side_by_side: false,
            zoom: 1.0,
            at: [0.5, 0.5],
            grab: None,
            room: Cell::new([1040.0, 640.0, 640.0]),
            wake: None,
            seen: Cell::new(0.5),
            lit: None,
            hover: None,
            diffs: PRS.iter().map(diff_of).collect(),
            composing: false,
            include: Vec::new(),
            note: TextEdit::new(""),
            drafts: HashMap::new(),
            opened: Draft::default(),
            confirming: false,
            doubts: Vec::new(),
            warned: Vec::new(),
            outbox: Outbox::default(),
            updates: update_view::Updates::default(),
            calm: 0.0,
            undo_calm: 0.0,
            asking: Version::default(),
            undo: None,
            notice: false,
            notice_due: None,
            held: false,
            age_due: 0,
            dark: None,
            prefs: None,
            sidebar: true,
            menu: None,
            keys: false,
            whole: false,
            list_top: Cell::new(true),
            note_scrolls: Cell::new(false),
            arrived: HashSet::new(),
            scale: Cell::new(0.0),
            cpu_boot: Cell::new(false),
            list_cache: RefCell::new(ListCache::default()),
            kits: [theme::kit(false), theme::kit(true)],
        };
        s.open(0);
        s
    }

    pub fn pr(&self) -> &'static Pr {
        self.prs[self.sel]
    }

    /// The evidence that is open. A published capture is looked at like any other.
    pub fn evidence(&self) -> Evidence {
        let e = self.pr().evidence[self.tab];
        self.gallery().and_then(|(g, at)| g.capture(at)).map_or(e, Evidence::Interface)
    }

    /// What is published, if that is what is open, and which of its captures.
    pub fn gallery(&self) -> Option<(&'static Gallery, usize)> {
        if let Evidence::Artifacts(g) = self.pr().evidence[self.tab] { Some((g, self.picture)) } else { None }
    }

    /// Goes to another of the published captures. Returns whether there was one.
    pub fn step_picture(&mut self, by: i32) -> bool {
        let Some((g, at)) = self.gallery().filter(|_| self.listed() && !self.shut) else { return false };
        let Some(to) = at.checked_add_signed(by as isize).filter(|&i| i < g.all.len()) else { return false };
        self.picture = to;
        self.show(self.tab);
        true
    }

    /// Whether what is published on GitHub is read at all.
    pub fn reads_published(&self) -> bool {
        self.github.published.is_some()
    }

    /// Adds what is published on a pull request to its evidence, after what an agent sent here.
    fn with_published(&self, at: usize, mut p: Pr) -> Pr {
        if let Some(g) = self.github.details.get(&at).and_then(|d| d.published).filter(|g| p.github.is_some() && !g.documents.is_empty()) {
            let mut e = p.evidence.to_vec();
            e.insert(e.iter().position(|e| matches!(e, Evidence::Code)).unwrap_or(e.len()), Evidence::Artifacts(g));
            p.evidence = e.leak();
        }
        p
    }

    /// Fast fingerprint of the list's inputs so cached entries stay exact even if tests mutate `status`.
    pub fn list_fingerprint(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x100000001b3);
        };
        let status_tag = |st: Status| match st {
            Status::New => 1u64,
            Status::Decision => 2,
            Status::Ready => 3,
            Status::Agent => 4,
            Status::Merged => 5,
        };
        mix(self.waiting_open as u64);
        mix(self.later.keys().fold(self.later.len() as u64, |h, &at| h ^ (at as u64 + 1).wrapping_mul(0x9e3779b97f4a7c15)));
        mix((0..if self.ended.is_empty() { 0 } else { self.prs.len() }).filter(|&at| self.group(at).is_some() && self.ended.contains_key(&at)).fold(0, |h, at| h ^ (at as u64 + 1).wrapping_mul(0x9e3779b97f4a7c15)));
        // Only a row that is there because it is open: any other one would draw the list again at each step.
        mix(if self.kept() { self.sel as u64 + 1 } else { 0 });
        if let Some(r) = self.repo {
            mix(r.len() as u64);
            for &b in r.as_bytes() {
                mix(b as u64);
            }
        } else {
            mix(0xff);
        }
        for o in &self.outbox.orders {
            mix(if self.outbox.of(o.at).is_some() { o.at as u64 + 1 } else { 0 });
        }
        mix(self.prs.len() as u64);
        mix(self.mixed() as u64);
        // What the list says about the files arrives with it, and then each row is another. What an
        // open one adds, and when nothing is said yet, doesn't change the row by itself.
        mix(self.checked_yet() as u64);
        mix(self.github.details.iter().filter_map(|(&at, d)| Some((at, d.touched.as_ref()?))).fold(0, |h, (at, found)| {
            let zones = found.zones.iter().fold(0, |b, t| b | 1u64 << t.zone as u64);
            h ^ (at as u64 + 1).wrapping_mul(0x9e3779b97f4a7c15).wrapping_add(zones | u64::from(found.read) << 4)
        }));
        for (&st, &p) in self.status.iter().zip(&self.prs) {
            mix(status_tag(st));
            mix(p.uid() as u64);
        }
        h
    }

    pub fn ensure_list_cache(&self) -> (u64, usize) {
        let fp = self.list_fingerprint();
        let mut cache = self.list_cache.borrow_mut();
        if !cache.valid || cache.fingerprint != fp {
            cache.entries.clear();
            let here = |i: usize| self.repo.is_none_or(|r| self.prs[i].repo == r);
            let groups: Vec<Option<Group>> = (0..self.prs.len()).map(|i| self.group(i).filter(|_| here(i))).collect();
            for st in [Status::New, Status::Decision, Status::Ready] {
                cache.entries.extend((0..groups.len()).filter(|&i| groups[i] == Some(Group::Decide) && self.status[i] == st));
            }
            // Among PRs from agents, the samples go last, in each of the two parts.
            let last = self.mixed();
            cache.entries.sort_by_key(|&i| last && self.sample(i));
            cache.decide = cache.entries.len();
            let kept = self.kept();
            cache.entries.extend((0..groups.len()).filter(|&i| groups[i] == Some(Group::Waiting) && (self.waiting_open || kept && i == self.sel)));
            let decide = cache.decide;
            cache.entries[decide..].sort_by_key(|&i| last && self.sample(i));
            cache.fingerprint = fp;
            cache.valid = true;
        }
        (fp, cache.entries.len())
    }

    /// Before the first read of the list, one kept by an older version would say of every PR that
    /// its files were not read.
    fn checked_yet(&self) -> bool {
        self.github.read_now || self.github.inbox.is_none() && !self.github.connecting
    }

    /// What a PR touches, as far as anything can be said: the paths of the list, and those of the
    /// code read for the same commit. Nothing for a sample.
    pub fn touched(&self, at: usize) -> Option<Touched> {
        let Some(g) = self.on_github(at) else {
            let added = self.story(at).is_some() && self.ended(at).is_none();
            return (added && self.checked_yet()).then(Touched::default);
        };
        let mut t = g.touched.clone();
        let found = self.github.details.get(&at).and_then(|d| d.touched.as_ref()).filter(|f| f.head == g.head_sha && f.base == g.base);
        if let Some(found) = found {
            if found.read >= g.files {
                return Some(Touched { zones: found.zones.clone(), reading: Reading::All });
            }
            // Both reads go through the files in the same order, so one that got as far as the
            // list did has all of its files, with their old names too. Adding the two up would
            // count a renamed file once for each of its names.
            let listed = match t.reading {
                Reading::Part { read, .. } => read,
                _ => 0,
            };
            if found.read > 0 && found.read >= listed {
                t.zones = found.zones.clone();
                t.reading = Reading::Part { read: found.read, of: g.files };
            }
        }
        (t.reading != Reading::Unread || self.checked_yet()).then_some(t)
    }

    /// How many rows are to be decided, and how many wait.
    pub fn list_split(&self) -> (usize, usize) {
        let (_, all) = self.ensure_list_cache();
        let decide = self.list_cache.borrow().decide;
        (decide, all - decide)
    }

    pub fn list_entry(&self, idx: usize) -> usize {
        self.list_cache.borrow().entries[idx]
    }

    pub fn list_entry_key(&self, idx: usize) -> String {
        format!("pr-{}", self.prs[self.list_entry(idx)].key())
    }

    /// Where a PR is shown, if it is open at all. An agent's evidence is to be judged whatever its
    /// checks do.
    pub fn group(&self, at: usize) -> Option<Group> {
        match self.status[at] {
            Status::Merged => None,
            _ if self.outbox.of(at).is_some() => Some(Group::Waiting),
            _ if let Some(t) = self.ended.get(&at) => (t.since + flow::ENDED > inbox::now()).then_some(Group::Waiting),
            Status::Agent => Some(Group::Waiting),
            _ if self.later.contains_key(&at) => Some(Group::Waiting),
            st => Some(match self.on_github(at) {
                Some(g) if st != Status::New || self.story(at).is_none() => flow::group(g),
                _ => Group::Decide,
            }),
        }
    }

    /// The open PR waits, and is only in the list because it is being read.
    fn kept(&self) -> bool {
        self.reading && !self.waiting_open && self.group(self.sel) == Some(Group::Waiting)
    }

    /// Shows what waits under what is to be decided, or puts it away.
    pub fn toggle_waiting(&mut self) {
        self.waiting_open = !self.waiting_open;
        if !self.waiting_open && self.group(self.sel) == Some(Group::Waiting) {
            self.reading = false;
        }
        self.settle_selection();
    }

    /// The PRs in view, in the order the list shows them.
    pub fn visible(&self) -> Vec<usize> {
        self.ensure_list_cache();
        self.list_cache.borrow().entries.clone()
    }

    /// Whether the open PR is in the list. It isn't when the view is empty.
    pub fn listed(&self) -> bool {
        self.ensure_list_cache();
        self.list_cache.borrow().entries.contains(&self.sel)
    }

    /// How many PRs are in a group, or open at all, in the repository the list is held to.
    pub fn count(&self, g: Option<Group>) -> usize {
        self.count_in(g, self.repo)
    }

    pub fn count_in(&self, g: Option<Group>, repo: Option<&str>) -> usize {
        (0..self.prs.len()).filter(|&i| repo.is_none_or(|r| self.prs[i].repo == r) && self.group(i).is_some_and(|is| g.is_none_or(|g| g == is))).count()
    }

    /// The samples share the list with PRs from agents, as when GitHub is off or signed out.
    pub fn mixed(&self) -> bool {
        self.samples && self.stories.iter().any(|s| s.revision > 0)
    }

    /// A row of the samples, not of anyone's work.
    pub fn sample(&self, at: usize) -> bool {
        at < PRS.len()
    }

    /// The count the window says. Over every repository, samples don't add to real PRs.
    pub fn shown(&self, g: Option<Group>, repo: Option<&str>) -> usize {
        let all = self.count_in(g, repo);
        if repo.is_some() || !self.mixed() {
            return all;
        }
        all - (0..PRS.len()).filter(|&i| self.group(i).is_some_and(|is| g.is_none_or(|g| g == is))).count()
    }

    /// Repositories with something open, and the one picked even if it has nothing left.
    pub fn repos(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        for (p, &st) in self.prs.iter().zip(&self.status) {
            if (st != Status::Merged || self.repo == Some(p.repo)) && !v.contains(&p.repo) {
                v.push(p.repo);
            }
        }
        v
    }

    /// Takes in what the shared folder holds now. Returns whether anything changed.
    pub fn receive(&mut self, now: Vec<Story>) -> bool {
        // After its folder is deleted, the short name may come back from another repository.
        let same = |a: &Story, b: &Story| (a.pr, &a.repo, &a.owner) == (b.pr, &b.repo, &b.owner);
        let mut changed = false;
        for i in 0..self.stories.len() {
            let old = &self.stories[i];
            let at = self.places[i];
            if old.revision > 0 && !now.iter().any(|n| same(n, old)) {
                // Its folder is gone. Revision 0 lets it come back later.
                self.stories[i].revision = 0;
                match self.on_github(at) {
                    Some(g) => self.place(at, Some(g)),
                    None => {
                        self.status[at] = Status::Merged;
                        self.forget_made(at);
                        self.later.remove(&at);
                        self.ended.remove(&at);
                    }
                }
                self.undo.take_if(|u| u.at == at);
                changed = true;
            }
        }
        for n in now {
            let known = self.stories.iter().position(|o| same(o, &n));
            if known.is_some_and(|i| self.stories[i] == n) {
                continue;
            }
            changed = true;
            let row = known.map(|i| self.places[i]).or_else(|| self.row_named(&n));
            let on_github = row.and_then(|at| self.on_github(at));
            let pr = n.to_pr(&self.root);
            let pr = if let Some(g) = on_github { g.dress(pr) } else { pr };
            let pr: &'static Pr = Box::leak(Box::new(if let Some(at) = row { self.with_published(at, pr) } else { pr }));
            let decision = self.answered(Some(&n), on_github);
            let status = standing(true, decision.as_ref(), on_github);
            let asked = decision.map(|d| d.requests).unwrap_or_default();
            if let Some(at) = row {
                if self.status[at] == Status::Agent {
                    // That request was answered.
                    self.drafts.remove(&at);
                }
                let revision = n.revision;
                if let Some(i) = known {
                    self.stories[i] = n;
                } else {
                    self.stories.push(n);
                    self.places.push(at);
                }
                let open = self.open_tab();
                self.prs[at] = pr;
                self.status[at] = status;
                self.asked[at] = asked;
                self.put_off(at);
                self.undo.take_if(|u| u.at == at);
                if self.sel != at {
                    self.arrived.insert(at);
                }
                if self.sel == at {
                    // The question was about the evidence before.
                    self.confirming = false;
                    // A note being written stays, and so does the kind of evidence being read.
                    self.load_shots();
                    let open = open.filter(|_| status == Status::New);
                    self.show_again(open);
                    self.news = (status == Status::New).then(|| if known.is_some() { format!("Updated just now to revision {revision}") } else { format!("{} sent its evidence", pr.agent) });
                }
                self.end(at);
            } else {
                let bare = self.unsure_row(&n);
                self.arrived.insert(self.prs.len());
                self.stories.push(n);
                self.places.push(self.prs.len());
                self.add(pr, status, asked);
                let at = self.prs.len() - 1;
                self.end(at);
                if let Some(bare) = bare {
                    self.github.details.remove(&bare);
                    self.place(bare, None);
                    if self.sel == bare {
                        self.open(at);
                    }
                }
            }
        }
        if self.github.examples && self.stories.iter().any(|s| s.revision > 0) {
            // As when a pull request comes from GitHub: there is something real to look at.
            self.examples(false);
        }
        if changed {
            self.check_orders();
            self.age_due = 0;
            self.settle_selection();
        }
        changed
    }

    fn add(&mut self, pr: &'static Pr, status: Status, asked: Vec<String>) {
        self.prs.push(pr);
        self.status.push(status);
        self.asked.push(asked);
        self.diffs.push(diff_of(pr));
        self.put_off(self.prs.len() - 1);
    }

    /// The story the row shows, if an agent sent one and its folder is still there.
    pub fn story(&self, at: usize) -> Option<&Story> {
        self.places.iter().zip(&self.stories).find(|(p, s)| **p == at && s.revision > 0).map(|(_, s)| s)
    }

    /// The row's pull request, if it is open on GitHub.
    pub fn on_github(&self, at: usize) -> Option<&'static Pull> {
        self.prs[at].github.filter(|_| !self.github.closed.contains(&at))
    }

    /// What became of a PR with evidence on GitHub, if it isn't open there.
    pub fn ended(&self, at: usize) -> Option<&There> {
        self.ended.get(&at)
    }

    /// The same, as the folder says it now. An answer that took it out of the list goes first.
    fn ended_now(&self, at: usize) -> Option<There> {
        let s = self.story(at).filter(|_| self.on_github(at).is_none() && self.status[at] != Status::Merged)?;
        inbox::over(&self.root, &s.repo, s.pr)
    }

    /// Leaves nothing to decide about a PR that was merged or closed on GitHub.
    fn end(&mut self, at: usize) {
        let was = self.ended.remove(&at);
        let Some(now) = self.ended_now(at) else { return };
        self.forget_made(at);
        (self.status[at], self.asked[at]) = (Status::New, Vec::new());
        self.later.remove(&at);
        self.undo.take_if(|u| u.at == at);
        if self.sel == at && was.as_ref() != Some(&now) {
            self.put_away();
            self.confirming = false;
            self.news = Some(format!("#{} was {} on GitHub", self.prs[at].id, if now.state == github::State::Merged { "merged" } else { "closed" }));
        }
        self.ended.insert(at, now);
    }

    /// What the open PR asks for first, and the other way to go if there is one.
    pub fn steps(&self) -> (Step, Option<Step>) {
        let (at, st) = (self.sel, self.status[self.sel]);
        let g = self.on_github(at);
        if let Some(o) = self.outbox.of(at) {
            return (if o.stage == outbox::Stage::Waiting { Step::Undo } else { Step::Open }, None);
        }
        if self.ended.contains_key(&at) {
            return (Step::Open, None);
        }
        if self.later.contains_key(&at) {
            return (Step::Resume, None);
        }
        if st == Status::Agent {
            return (Step::Copy, None);
        }
        let yes = match self.yes(at) {
            Ok(Yes::Merge | Yes::Sample) => Step::Merge,
            Ok(Yes::Approve | Yes::Here) => Step::Approve,
            Err(_) => Step::Open,
        };
        if g.is_some_and(|g| if g.mine { flow::trouble(g) } else { flow::broken(g) }) {
            (Step::Fix, Some(yes))
        } else if self.pr().findings.is_empty() {
            (yes, Some(Step::Request))
        } else {
            (Step::Request, Some(yes))
        }
    }

    /// How a row looks at a glance.
    pub fn tone(&self, at: usize) -> Tone {
        let p = self.prs[at];
        if self.group(at) == Some(Group::Waiting) {
            Tone::Waiting
        } else if !p.findings.is_empty() || p.checks.iter().any(|c| !c.2) || self.on_github(at).is_some_and(flow::trouble) || self.outbox.returned.contains_key(&at) {
            Tone::Problem
        } else if self.status[at] == Status::Ready {
            Tone::Good
        } else {
            Tone::Plain
        }
    }

    /// The checks that failed on the commit a PR is at, if their names have been read.
    pub fn failed(&self, at: usize) -> Vec<&str> {
        let Some(g) = self.on_github(at) else { return self.prs[at].checks.iter().filter(|c| !c.2).map(|c| c.0).collect() };
        let there = self.github.details.get(&at).filter(|d| d.checked == g.head_sha);
        there.iter().flat_map(|d| &d.checks).filter(|c| c.passed == Some(false)).map(|c| c.name.as_str()).collect()
    }

    /// Who a request goes to, as named inside a sentence.
    pub fn worker(&self, at: usize) -> &'static str {
        if self.on_github(at).is_some_and(|g| g.mine) && self.story(at).is_none() { "your agent" } else { inbox::mid_sentence(self.prs[at].agent) }
    }

    /// What a PR is like now, to compare with the next time. The samples never change.
    fn snapshot(&self, at: usize) -> Option<Seen> {
        let (g, story) = (self.on_github(at), self.story(at));
        (g.is_some() || story.is_some()).then(|| Seen::new(g, story.map_or(0, |s| s.revision), inbox::now()))
    }

    /// What is different in a PR since it was last looked at. For the open one, since the time before.
    pub fn since(&self, at: usize) -> Vec<String> {
        let was = if at == self.sel { self.base.as_ref() } else { self.known.get(&self.prs[at].key()) };
        was.and_then(|was| Some(was.since(&self.snapshot(at)?))).unwrap_or_default()
    }

    /// Remembers what a PR is like now, and until when it was put away.
    fn mark(&mut self, at: usize) -> std::io::Result<()> {
        let Some(mut now) = self.snapshot(at) else { return Ok(()) };
        now.later = self.later.get(&at).copied();
        if at == self.sel {
            self.looked = self.prs[at].uid();
            self.base.get_or_insert_with(|| now.clone());
        }
        let key = self.prs[at].key();
        // The day only matters for forgetting it, months from now.
        if self.known.get(&key).is_some_and(|was| (&was.facts, was.revision, was.later) == (&now.facts, now.revision, now.later) && now.at < was.at + 86_400) {
            return Ok(());
        }
        self.known.insert(key.clone(), now);
        match &self.prefs {
            Some(root) => inbox::keep_seen(root, &key, &mut self.known),
            None => Ok(()),
        }
    }

    /// The open PR was asked for changes. It may come back without a push, and has to say what changed
    /// since now, also if it stays open.
    fn compare_from_now(&mut self) {
        self.base = None;
        let _ = self.mark(self.sel);
        // Unless its code hasn't been looked at since it changed.
        let head = self.github.details.get(&self.sel).and_then(|d| d.head.as_ref());
        if head.is_some() && head == self.code_looked.as_ref() {
            self.code_base = None;
            let _ = self.mark_code();
            self.compare_code();
        }
    }

    /// The code of the open PR, with the commit it is from. Nothing until it is read.
    fn code_now(&self) -> Option<(&'static Pull, Code)> {
        let p = self.on_github(self.sel)?;
        let head = self.github.details.get(&self.sel)?.head.as_deref()?;
        Some((p, Code::new(p, head, self.diffs[self.sel].files())))
    }

    /// Remembers the code of the open PR, for the next time.
    fn mark_code(&mut self) -> std::io::Result<()> {
        let Some((p, now)) = self.code_now() else { return Ok(()) };
        self.code_looked = Some(now.head.clone());
        let kept = self.prefs.as_ref().map_or(Ok(()), |root| now.save(root, p));
        self.code_base.get_or_insert(now);
        kept
    }

    /// Finds what is new in the open PR's code since the time before.
    fn compare_code(&mut self) {
        let only = self.reread.take().is_some_and(|r| r.only);
        let Some((base, (_, now))) = self.code_base.as_ref().zip(self.code_now()) else { return };
        if base.head == now.head {
            return;
        }
        self.reread = base.to(&now, self.diffs[self.sel].files()).map(|New { added, removed, gone, files }| {
            let any = added + removed > 0;
            Reread { added, removed, gone, only: only && any, diff: diff_with(files) }
        });
    }

    /// Shows only what is new in the code, or all of it. Returns whether there was anything to choose.
    pub fn toggle_new_code(&mut self) -> bool {
        let there = self.listed() && !self.shut && matches!(self.evidence(), Evidence::Code);
        let Some(r) = self.reread.as_mut().filter(|r| there && r.added + r.removed > 0) else { return false };
        r.only = !r.only;
        true
    }

    /// The code on screen: all of it, or what is new.
    pub fn code(&self) -> &DiffState {
        self.reread.as_ref().filter(|r| r.only).map_or(&self.diffs[self.sel], |r| &r.diff)
    }

    pub fn code_mut(&mut self) -> &mut DiffState {
        match &mut self.reread {
            Some(r) if r.only => &mut r.diff,
            _ => &mut self.diffs[self.sel],
        }
    }

    /// Keeps a row put away if it still is the same work, or takes it back.
    fn put_off(&mut self, at: usize) {
        self.later.remove(&at);
        let Some(until) = self.known.get(&self.prs[at].key()).and_then(|s| s.later).filter(|&t| t > inbox::now()) else { return };
        let same = self.snapshot(at).is_some_and(|now| self.known[&self.prs[at].key()].same_work(&now));
        if same {
            self.later.insert(at, until);
        }
    }

    /// Puts the open PR away until tomorrow or until there is something new in it, or takes it back.
    pub fn postpone(&mut self) {
        let at = self.sel;
        if !self.listed() {
            return;
        }
        if self.later.contains_key(&at) {
            self.resume(at);
        } else if self.group(at) == Some(Group::Decide) {
            self.leave_with(self.status[at], Some(inbox::now() + flow::LATER), format!("Postponed #{} until tomorrow", self.prs[at].id));
            let kept = self.mark(at);
            self.problem = kept.err().map(|e| format!("It comes back when Twoup restarts: {e}"));
            self.age_due = 0;
        }
    }

    fn resume(&mut self, at: usize) {
        if self.later.remove(&at).is_some() {
            let _ = self.mark(at);
            // Taking it back is the undo.
            self.undo.take_if(|u| u.at == at);
        }
    }

    /// Takes back the answer to the open PR, to give another one.
    pub fn decide_again(&mut self) {
        let at = self.sel;
        if self.status[at] != Status::Agent || self.snapshot(at).is_none() || !self.record(at, None) {
            return;
        }
        self.undo.take_if(|u| u.at == at);
        let draft = self.drafts.remove(&at);
        let g = self.on_github(at);
        self.place(at, g);
        if g.is_some_and(|g| !g.mine) {
            self.news = Some("Your review stays on GitHub until you send another".into());
        }
        // It is still there to start from.
        self.drafts.extend(draft.map(|d| (at, d)));
    }

    /// The row on GitHub an agent's story belongs to. Nothing if two could be meant.
    fn row_named(&self, s: &Story) -> Option<usize> {
        let mut rows = (0..self.prs.len()).filter(|&at| self.on_github(at).is_some_and(|g| g.named(&s.repo, s.owner.as_deref(), s.pr)));
        rows.next().filter(|&at| rows.next().is_none() && self.story(at).is_none())
    }

    /// The row on GitHub that a story may be about, while the list doesn't say which fork each comes from.
    /// Not one the person is already answering.
    fn unsure_row(&self, s: &Story) -> Option<usize> {
        self.github.inbox.as_ref().filter(|i| !i.forks)?;
        let busy = |at: usize| self.drafts.contains_key(&at) || self.composing && self.sel == at || self.outbox.of(at).is_some() || self.status[at] == Status::Agent;
        (0..self.prs.len()).find(|&at| self.on_github(at).is_some_and(|g| g.unsure(&s.repo, s.owner.as_deref(), s.pr)) && self.story(at).is_none() && !busy(at))
    }

    /// Draws a row again from what is known now: its story, and `g` if it is open on GitHub.
    fn place(&mut self, at: usize, g: Option<&Pull>) {
        let story = self.story(at);
        let pr = match (story, g) {
            (Some(s), Some(g)) => g.dress(s.to_pr(&self.root)),
            (Some(s), None) => s.to_pr(&self.root),
            (None, Some(g)) => g.dress(g.blank()),
            // Closed there, and nobody here has it: only its row stays, out of the list.
            (None, None) => {
                self.status[at] = Status::Merged;
                self.forget_made(at);
                self.github.closed.insert(at);
                self.later.remove(&at);
                self.ended.remove(&at);
                self.undo.take_if(|u| u.at == at);
                self.outbox.returned.remove(&at);
                return;
            }
        };
        let (told, decision) = (story.is_some(), self.answered(story, g));
        if decision.is_none() && self.status[at] == Status::Agent {
            // That request was answered.
            self.drafts.remove(&at);
            self.undo.take_if(|u| u.at == at);
        }
        // New commits didn't answer it, so it still goes out and can still be taken back.
        let stands = self.undo.as_ref().is_some_and(|u| u.at == at && !u.later && u.gave == decision && self.status[at] == Status::Agent);
        let open = self.open_tab();
        let named = self.prs[at].evidence.get(self.tab).map(Evidence::name);
        let kinds = |p: &Pr| p.evidence.iter().map(|e| (e.name(), e.on_demand())).collect::<Vec<_>>();
        let had = kinds(self.prs[at]);
        self.status[at] = standing(told, decision.as_ref(), g);
        self.asked[at] = decision.map(|d| d.requests).unwrap_or_default();
        let was = (self.prs[at].repo, self.on_github(at).map(|g| &g.head_sha));
        let moved = self.on_github(at).zip(g).filter(|(old, new)| old.same(new) && !old.base.is_empty() && old.base != new.base).map(|(old, _)| old.base.clone());
        self.prs[at] = Box::leak(Box::new(self.with_published(at, pr)));
        self.github.closed.remove(&at);
        self.put_off(at);
        if was.1 != g.map(|g| &g.head_sha) {
            // What could be taken back was about something else, and so was what came back.
            self.undo.take_if(|u| u.at == at && !stands);
            // One that may have arrived is still not known.
            self.outbox.returned.retain(|i, f| *i != at || f.unsure());
            if self.sel == at {
                self.confirming = false;
            }
        }
        if let Some(old) = moved {
            // The same commits are other changes there.
            self.outbox.moved.entry(at).or_insert(old);
            if self.sel == at {
                self.confirming = false;
                self.news = g.map(|g| format!("#{} goes into {} now", g.number, g.base));
            }
        }
        if self.repo == Some(was.0) && was.0 != self.prs[at].repo && !self.prs.iter().any(|p| p.repo == was.0) {
            // The same repository, now by its whole name.
            self.repo = Some(self.prs[at].repo);
        }
        if self.sel == at {
            // The same kind may be in another place now.
            if self.shut && kinds(self.pr()) != had {
                // It stays closed, and still points at something there is.
                self.tab = self.pr().evidence.iter().position(|e| Some(e.name()) == named).unwrap_or_else(|| self.start());
            } else if kinds(self.pr()) != had && (open.is_none() || self.pr().evidence.get(self.tab).map(Evidence::name) != open) {
                self.show_again(open);
            }
            if was.1.is_some() && g.is_some() && g.map(|g| &g.head_sha) != was.1 {
                self.news = Some(format!("New commits on #{}", self.prs[at].id));
            }
        }
        self.end(at);
    }

    /// The answer that still counts for a PR: to its story, or to what GitHub has if nobody sent one.
    fn answered(&self, story: Option<&Story>, g: Option<&Pull>) -> Option<Decision> {
        let d = match (story, g) {
            (Some(s), _) => s.decision(&self.root),
            (None, Some(g)) => inbox::asked(&self.root, &g.repo, g.number),
            _ => None,
        };
        d.filter(|d| self.counts(story, g, d))
    }

    /// Whether this answer still counts, by what the window knows of the PR.
    fn counts(&self, story: Option<&Story>, g: Option<&Pull>, d: &Decision) -> bool {
        let dir = match (story, g) {
            (Some(s), _) => Some(inbox::folder(&self.root, &s.repo, s.pr)),
            (None, g) => g.map(|g| inbox::folder(&self.root, &g.repo, g.number)),
        };
        let got = match g {
            Some(g) if !g.mine => Got::OnGitHub,
            _ => dir.as_ref().map_or(Got::No, |dir| wake::got(dir, d)),
        };
        let since = dir.and_then(|dir| wake::got_at(&dir, d));
        // Out of the list the answer stays, until `end` hears that it was merged or closed.
        Known { revision: story.map_or(0, |s| s.revision), head: g.map(|g| Some(g.head_sha.clone())).ok_or(()), ended: false, got, since }.counts(d)
    }

    /// The kind of evidence being read. Code or checks that opened by themselves, because there was
    /// nothing better, give way to what comes later.
    fn open_tab(&self) -> Option<&'static str> {
        let e = self.pr().evidence[self.tab];
        (!self.shut && (self.picked || !e.on_demand())).then(|| e.name())
    }

    /// Opens the kind that was open, or what a PR starts with.
    fn show_again(&mut self, kind: Option<&str>) {
        let e = self.pr().evidence;
        let was = e.iter().position(|e| Some(e.name()) == kind);
        self.picked &= was.is_some();
        self.show(was.unwrap_or_else(|| self.start()));
    }

    /// What tells the most about the PR: what an agent sent, the checks if they fail, or the code.
    fn start(&self) -> usize {
        let p = self.pr();
        let failing = p.github.is_some_and(|g| g.ci == Ci::Fail) && p.evidence.first().is_some_and(|e| e.on_demand());
        let find = |want: fn(&Evidence) -> bool| p.evidence.iter().position(want);
        let best = if failing { find(|e| matches!(e, Evidence::Checks)) } else { None };
        // Without a capture, what is published is only more to read.
        best.or_else(|| find(|e| !matches!(e, Evidence::Artifacts(g) if g.all.is_empty()))).unwrap_or(0)
    }

    /// The kinds of evidence there is something of, as places in the PR's own list.
    pub fn tabs(&self) -> Vec<usize> {
        let (p, d) = (self.pr(), self.github.details.get(&self.sel));
        let any = |e: &Evidence| match e {
            // They fail, so there are some, even if their names aren't here.
            Evidence::Checks => p.github.is_some_and(|g| g.ci == Ci::Fail) || !p.checks.is_empty() || d.is_some_and(|d| !d.checks.is_empty()),
            Evidence::Comments => d.is_some_and(|d| !d.notes.is_empty() || d.unseen != github::Unseen::Nothing),
            _ => true,
        };
        (0..p.evidence.len()).filter(|&i| any(&p.evidence[i]) || i == self.tab && !self.shut).collect()
    }

    /// Asks for the open PR's code, checks and comments. Only what changed since is read.
    fn want(&self) {
        if let (Some(g), Some(line)) = (self.on_github(self.sel), &self.github.line) {
            let _ = line.want.send(g.clone());
        }
        if let (Some(g), Some(line)) = (self.on_github(self.sel), &self.github.published) {
            let _ = line.want.send(Want::Open(g.clone()));
        }
        if let (Some(g), Some(line)) = (self.on_github(self.sel), &self.github.asked) {
            let _ = line.want.send(g.clone());
        }
    }

    /// Tells the background how the window is looked at, so it only reads GitHub for someone.
    pub fn look(&mut self, visible: bool, aside: bool) {
        let look = match (visible, aside) {
            (false, _) if !self.notices.watching() => Look::Away,
            (false, _) => Look::Aside,
            (true, true) => Look::Aside,
            (true, false) => Look::Here,
        };
        self.github.aside = aside;
        if std::mem::replace(&mut self.github.look, look) != look {
            self.say_look();
        }
    }

    fn say_look(&self) {
        if let Some(line) = &self.github.line {
            let _ = line.look.send(self.github.look);
        }
    }

    /// Reads GitHub now, because the person asked.
    pub fn try_again(&mut self) {
        if self.trying() {
            return;
        }
        if let Some(limited @ Trouble::Limited(_)) = &self.github.trouble {
            // Nothing is read until then, so there would be no answer.
            self.news = Some(limited.say());
            return;
        }
        let Some(line) = &self.github.line else { return };
        self.github.trying = line.look.send(Look::Again).is_ok();
        if let Some(line) = &self.github.published {
            let _ = line.want.send(Want::Again);
        }
        self.github.trying_pull = self.github.details.get(&self.sel).is_some_and(|d| d.trouble.is_some()).then_some(self.sel);
        self.github.trying_asked = self.github.details.get(&self.sel).is_some_and(|d| d.unasked.is_some()).then_some(self.sel);
        self.github.version += 1;
    }

    /// The person asked to read GitHub again, and what they are looking at has no answer yet.
    pub fn trying(&self) -> bool {
        self.github.trying || [self.github.trying_pull, self.github.trying_asked].contains(&Some(self.sel))
    }

    /// The samples, for someone who has nothing of their own to look at yet.
    pub fn examples(&mut self, on: bool) {
        self.github.examples = on;
        if on {
            // They are from repositories of their own.
            self.repo = None;
        }
        self.show_samples(on);
        self.settle_selection();
    }

    /// The samples leave the list, or come back if there is nothing real to show.
    fn show_samples(&mut self, on: bool) {
        if std::mem::replace(&mut self.samples, on) == on {
            return;
        }
        for (i, p) in PRS.iter().enumerate() {
            self.status[i] = if on { sample_status(p) } else { Status::Merged };
        }
        self.undo.take_if(|u| u.at < PRS.len());
    }

    /// Takes in what came from GitHub. Returns whether anything on screen changed.
    pub fn hear(&mut self, news: News) -> bool {
        self.github.version += 1;
        match news {
            News::Trouble(t) => {
                self.github.connecting = false;
                // The same words as before would look as if nothing had been tried.
                if std::mem::take(&mut self.github.trying) | self.github.trying_pull.take().is_some() | self.github.trying_asked.take().is_some() {
                    self.news = Some(format!("Tried again. {}", t.say()));
                }
                self.github.trouble = Some(t);
                if self.github.inbox.is_none() {
                    self.show_samples(true);
                    self.settle_selection();
                }
            }
            News::Inbox(i) => {
                self.take_inbox(i);
                self.check_orders();
            }
            News::Pull { pull, detail, trouble } => {
                let Some(at) = (0..self.prs.len()).find(|&at| self.on_github(at).is_some_and(|g| g.same(&pull))) else { return false };
                let d = self.github.details.entry(at).or_default();
                let asked = self.github.trying_pull.take_if(|p| *p == at).is_some();
                if let Some(t) = trouble.as_ref().filter(|_| asked && at == self.sel) {
                    self.news = Some(format!("Tried again. {}", t.say()));
                }
                let same = !asked && d.trouble == trouble && detail.is_none();
                d.trouble = trouble;
                if let Some(new) = detail {
                    (d.checks, d.checked, d.missed, d.notes, d.unseen) = (new.checks, new.checked, new.missed, new.notes, new.unseen);
                    d.head = Some(new.head).filter(|h| !h.is_empty());
                    let names = new.files.iter().map(|f| [f.new_path.as_deref(), f.old_path.as_deref()]);
                    d.touched = d.head.clone().map(|head| ReadTouches { head, base: pull.base.clone(), read: new.files.len() as u32, zones: zones::touched_either(names) });
                    // Setting the same code again would scroll it back to the start.
                    if self.diffs[at].files() != new.files {
                        self.diffs[at] = diff_with(new.files);
                    }
                }
                if at == self.sel && !same {
                    self.compare_code();
                }
                self.check_orders();
                return !same;
            }
        }
        true
    }

    /// Takes in the issues a pull request comes from. Returns whether anything on screen changed.
    fn take_asked(&mut self, t: request::Told) -> bool {
        let Some(at) = (0..self.prs.len()).find(|&at| self.on_github(at).is_some_and(|g| g.same(&t.pull))) else { return false };
        let d = self.github.details.entry(at).or_default();
        let mut changed = false;
        if !t.old {
            changed = std::mem::replace(&mut d.unasked, t.trouble.clone()) != t.trouble;
            if self.github.trying_asked.take_if(|p| *p == at).is_some() {
                changed = true;
                if let Some(why) = t.trouble.as_ref().filter(|_| at == self.sel) {
                    self.news = Some(format!("Tried again. {}", why.say()));
                }
            }
        }
        if t.request.is_some() && d.request != t.request {
            // What was read before stays when the last time failed.
            d.request = t.request;
            changed = true;
        }
        self.github.version += u32::from(changed);
        changed
    }

    /// Takes in what is published on a pull request. Returns whether anything on screen changed.
    fn take_published(&mut self, t: Told) -> bool {
        let Some(at) = (0..self.prs.len()).find(|&at| self.on_github(at).is_some_and(|g| g.same(&t.pull))) else { return false };
        self.github.version += 1;
        let d = self.github.details.entry(at).or_default();
        let mut changed = std::mem::replace(&mut d.unread, t.trouble.clone()) != t.trouble;
        if let Some(new) = t.found
            && d.published.is_none_or(|was| !was.same(&new))
        {
            let first = d.published.is_none();
            let nothing = first && new.documents.is_empty();
            // The one being looked at can be in another place now.
            let seen = d.published.and_then(|g| g.all.get(self.picture)).filter(|_| self.sel == at).and_then(|p| new.find(p.2));
            d.published = Some(Box::leak(Box::new(new)));
            changed = true;
            if !nothing {
                let g = self.prs[at].github;
                if self.sel == at {
                    self.picture = seen.unwrap_or(0);
                }
                let looking = self.sel == at && !self.shut && self.gallery().is_some() && seen.is_some();
                let was = (self.zoom, self.at, self.split, self.side_by_side);
                self.place(at, g);
                if self.sel == at && !self.shut && self.gallery().is_some() {
                    // The same kind is still open, with other captures. If this one is still there,
                    // it is seen as it was.
                    self.show(self.tab);
                    if looking {
                        (self.zoom, self.at, self.split, self.side_by_side) = was;
                        if self.zoom > 1.0 {
                            self.load_sharp();
                        }
                    }
                }
            }
        }
        changed
    }

    fn take_inbox(&mut self, mut now: github::Inbox) {
        let first = self.github.inbox.is_none();
        self.github.read_now |= self.github.kept != Some(now.read);
        self.github.connecting = false;
        self.github.trouble = None;
        if std::mem::take(&mut self.github.trying) && now.pulls.is_empty() {
            self.news = Some(now.refused.as_ref().map_or("Still nothing for you on GitHub".into(), |r| format!("Tried again. GitHub left some out: {r}")));
        }
        let read = (self.sel, self.listed());
        self.github.examples &= now.pulls.is_empty();
        self.show_samples(self.github.examples);
        for at in PRS.len()..self.prs.len() {
            if self.on_github(at).is_some_and(|g| !now.pulls.iter().any(|n| n.same(g))) {
                self.github.details.remove(&at);
                self.place(at, None);
            }
        }
        let pulls = std::mem::take(&mut now.pulls);
        for p in &pulls {
            let of = |s: &App, closed: bool| (0..s.prs.len()).find(|&at| s.prs[at].github.is_some_and(|g| g.same(p)) && s.github.closed.contains(&at) == closed);
            let told = |s: &App| {
                // One that leaves the owner out could be about two of these.
                let about = |t: &Story, p: &Pull| p.named(&t.repo, t.owner.as_deref(), t.pr);
                let row = (PRS.len()..s.prs.len()).find(|&at| s.on_github(at).is_none() && s.story(at).is_some_and(|t| about(t, p)))?;
                let t = s.story(row)?;
                (pulls.iter().filter(|o| about(t, o)).count() == 1).then_some(row)
            };
            // Its evidence may be apart until the next list. Two rows for the same one would take two answers.
            if !now.forks && of(self, false).is_none() && told(self).is_none() && self.stories.iter().any(|t| t.revision > 0 && p.unsure(&t.repo, t.owner.as_deref(), t.pr)) {
                continue;
            }
            if let Some(at) = of(self, false).or_else(|| told(self)).or_else(|| of(self, true)) {
                // What was asked may be done without anything else being new.
                let done = self.status[at] == Status::Agent && self.answered(self.story(at), Some(p)).is_none();
                if done || self.on_github(at) != Some(p) {
                    self.place(at, Some(p));
                }
                continue;
            }
            if !first {
                self.arrived.insert(self.prs.len());
            }
            let pr = Box::leak(Box::new(p.dress(p.blank())));
            let d = self.answered(None, Some(p));
            self.add(pr, standing(false, d.as_ref(), Some(p)), d.map(|d| d.requests).unwrap_or_default());
        }
        if let Some(line) = &self.github.published {
            // The rows have a picture of what was published, if it was read before.
            for p in pulls.iter().filter(|_| first) {
                let _ = line.want.send(Want::Kept(p.clone()));
            }
        }
        for at in self.places.clone() {
            // Found out later than when it left the list, or open again without coming back to it.
            if self.on_github(at).is_none() && self.ended_now(at).as_ref() != self.ended(at) {
                self.place(at, None);
            }
        }
        self.github.inbox = Some(now);
        self.age_due = 0;
        self.settle_selection();
        if self.github.trying_pull.is_some_and(|at| self.on_github(at).is_none()) {
            // It is gone, so nothing about it will come.
            self.github.trying_pull = None;
        }
        if self.github.trying_asked.is_some_and(|at| self.on_github(at).is_none()) {
            self.github.trying_asked = None;
        }
        self.want();
        if read.1 && read.0 != self.sel && !first && read.0 >= PRS.len() {
            self.news = Some(format!("#{} left your GitHub list", self.prs[read.0].id));
        }
    }

    /// What the window says about GitHub under the list, when there is something to say.
    pub fn github_note(&self) -> Option<String> {
        let g = &self.github;
        let read = g.inbox.as_ref();
        if let Some(t) = &g.trouble {
            let old = read.map(|i| format!(". Read {}", view::ago(&data::age(i.read))));
            return Some(t.say() + &old.unwrap_or_default());
        }
        let i = read?;
        i.refused.as_ref().map(|r| format!("GitHub left some out: {r}")).or_else(|| (i.more > 0).then(|| format!("{} more on GitHub", i.more)))
    }

    /// Writes the answer where the agent reads it. Samples have nowhere to write it.
    fn record(&mut self, i: usize, answer: Option<(Verdict, Vec<String>)>) -> bool {
        let (story, g) = (self.story(i), self.on_github(i));
        let (dir, revision, repo) = match (story, g) {
            (Some(s), _) => (inbox::folder(&self.root, &s.repo, s.pr), s.revision, None),
            (None, Some(g)) => (inbox::folder(&self.root, &g.repo, g.number), 0, Some(g.repo.clone())),
            (None, None) => return true,
        };
        let d = answer.map(|(verdict, requests)| {
            let only = g.map(|g| flow::only(g, &self.failed(i), &requests)).unwrap_or_default();
            Decision { revision, verdict, requests, head: g.map(|g| g.head_sha.clone()), repo, merged: false, only }
        });
        self.write(&dir, d)
    }

    fn write(&mut self, dir: &Path, d: Option<Decision>) -> bool {
        let done = inbox::answer(dir, d.as_ref());
        self.problem = done.as_ref().err().map(|e| format!("Your answer was not saved: {e}"));
        done.is_ok()
    }

    pub fn open(&mut self, i: usize) {
        self.put_away();
        self.sel = i;
        (self.tab, self.picture) = (0, 0);
        self.whole = false;
        self.arrived.remove(&i);
        (self.problem, self.news) = (None, None);
        self.load_shots();
        self.focus = 0;
        self.show_again(None);
        self.confirming = false;
        self.base = self.known.get(&self.prs[i].key()).cloned();
        (self.reading, self.looked, self.looking) = (true, 0, None);
        self.code_base = self.on_github(i).and_then(|p| Code::load(&self.root, p));
        (self.reread, self.code_looking, self.code_looked) = (None, None, None);
        self.compare_code();
        self.want();
        self.say_look();
    }

    /// Closes the composer and keeps what was in it, for when it opens again on this PR.
    pub fn put_away(&mut self) {
        if std::mem::take(&mut self.composing) {
            let (include, note, was) = (std::mem::take(&mut self.include), self.note.text.to_string(), std::mem::take(&mut self.opened));
            let same = note == was.note;
            self.drafts.insert(self.sel, Draft { offered: was.offered && same, arrived: was.arrived && same && include == was.include, include, note });
        }
    }

    /// Writes words of Twoup's in the empty composer.
    pub fn offer(&mut self, words: &str) {
        self.note = TextEdit::new(words);
        (self.opened.note, self.opened.offered) = (words.to_owned(), true);
    }

    /// A request that was made is over, and its PR went somewhere else.
    fn forget_made(&mut self, at: usize) {
        if self.drafts.get(&at).is_some_and(|d| d.arrived) {
            self.drafts.remove(&at);
        }
    }

    /// The app ends. What still waits is not sent, and its words stay with the ones left unfinished.
    fn closing(&mut self) {
        self.put_away();
        self.outbox.close();
        self.await_requests();
        if let Err(e) = self.keep_drafts() {
            eprintln!("twoup: what you were writing could not be kept: {e}");
        }
    }

    /// Writes down the requests left unfinished, for the window that opens next. They are no longer here.
    fn keep_drafts(&mut self) -> std::io::Result<()> {
        // What Twoup offers is written again from what is known by then.
        let own = |d: &Draft| if d.offered { String::new() } else { d.note.clone() };
        let left = |d: &Draft| !d.arrived && !(own(d).trim().is_empty() && d.include.iter().all(|on| *on));
        let mine: Vec<usize> = self.drafts.iter().filter(|(_, d)| left(d)).map(|(at, _)| *at).collect();
        if mine.is_empty() {
            return Ok(());
        }
        let _lock = inbox::lock(&self.root, "drafts.lock")?;
        let mut all = self.drafts_there();
        for at in &mine {
            let (p, d) = (self.prs[*at], &self.drafts[at]);
            let note = own(d);
            // Opened and closed here without a word: what another window wrote is worth more.
            if note.trim().is_empty() && all.contains_key(&p.key()) {
                continue;
            }
            let ticked = p.findings.iter().map(|f| f.title.to_string()).zip(d.include.iter().copied()).collect();
            all.insert(p.key(), (ticked, note));
        }
        inbox::keep(&self.root, "drafts.json", &all)?;
        self.drafts.retain(|at, _| !mine.contains(at));
        Ok(())
    }

    fn drafts_there(&self) -> HashMap<String, Left> {
        inbox::read(&self.root.join("drafts.json")).unwrap_or_default()
    }

    /// The one for the open PR, which from here on is in the composer. It is looked up when it is
    /// needed: another window may have opened it, or written a newer one.
    fn take_draft(&self) -> Option<Draft> {
        let (at, key) = (self.root.join("drafts.json"), self.pr().key());
        if !at.exists() {
            return None;
        }
        let _lock = inbox::lock(&self.root, "drafts.lock").ok()?;
        let mut all = self.drafts_there();
        // It may have been written before the list said whose the evidence is.
        let apart = || self.story(self.sel).map(|s| format!("{}-{}", s.repo, s.pr));
        let (ticked, note) = all.remove(&key).or_else(|| all.remove(&apart()?))?;
        // If it can't be changed, it only offers the same words again another day.
        let _ = if all.is_empty() { std::fs::remove_file(at) } else { inbox::keep(&self.root, "drafts.json", &all) };
        // By name: there may be others since. A new one starts ticked, as always.
        let include = self.pr().findings.iter().map(|f| ticked.iter().find(|(t, _)| t == f.title).is_none_or(|(_, on)| *on)).collect();
        Some(Draft { include, note, ..Draft::default() })
    }

    fn load_shots(&mut self) {
        // Drop the previous PR's handles first so their buffers are free before decoding the next.
        (self.shots, self.sharp, self.larger) = ([None, None], [None, None], None);
        // Guessing it would decode a big capture at up to four times the pixels it shows.
        self.drawn = self.captures();
        self.shots_wait = self.drawn.is_some() && self.scale.get() == 0.0;
        if !self.shots_wait {
            self.shots_size = self.size_shown();
            self.shots = self.fitted([None, None]);
        }
    }

    /// The open PR's captures as large as `shots_size` draws them, or the ones in `kept` and as many
    /// more as there is room to read. Only a large window pays for the pixels.
    fn fitted(&self, mut kept: [Option<Image>; 2]) -> [Option<Image>; 2] {
        let Some(s) = self.captures() else { return kept };
        let [wide, whole] = view::SIZES[self.shots_size];
        let tall = capture::tallest(Capture::Shots(s), whole);
        for side in [1, 0] {
            if let (None, Some((path, _))) = (&kept[side], shot(s, side)) {
                kept[side] = self.read(path, [wide, tall], self.scale.get().clamp(1.0, 4.0));
            }
        }
        kept
    }

    /// Whether `i` has finished decoding (unless held back by a test).
    fn ready(&self, i: &Image) -> bool {
        #[cfg(test)]
        if self.held_images.borrow().contains(&i.id()) {
            return false;
        }
        i.is_ready()
    }

    /// Drops finished images from `files` so superseded decodes release their pixels right away.
    fn prune_files(&self) {
        self.files.borrow_mut().retain(|(i, _)| !self.ready(i));
    }

    /// Whether `kept` has every capture of the open PR.
    fn all_there(&self, kept: &[Option<Image>; 2]) -> bool {
        self.captures().is_none_or(|s| (0..2).all(|side| kept[side].is_some() || shot(s, side).is_none()))
    }

    /// Asks for what didn't fit when the open PR's captures were first asked for. True if it asked
    /// for any, so the page has to be drawn with it.
    fn read_on(&mut self) -> bool {
        if self.shots_wait || self.all_there(&self.shots) {
            return false;
        }
        let there = |shots: &[Option<Image>; 2]| shots.iter().flatten().count();
        let had = there(&self.shots);
        self.shots = self.fitted(self.shots.clone());
        there(&self.shots) > had
    }

    /// Asks for a capture, unless too much is being read already. Rune holds a whole file while it
    /// decodes it, and decodes up to four at once: with captures of 20 MB that is 80 MB, and even
    /// four light ones at once push a large window over 200 MiB.
    fn read(&self, path: &Path, size: [f32; 2], scale: f32) -> Option<Image> {
        const AT_ONCE: u64 = 16 << 20;
        const MOST: usize = 2;
        let mut reading = self.files.borrow_mut();
        reading.retain(|(i, _)| !self.ready(i));
        if reading.len() >= MOST {
            return None;
        }
        let now: u64 = reading.iter().map(|r| r.1).sum();
        if now > AT_ONCE {
            return None;
        }
        let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
        if now > 0 && now + bytes > AT_ONCE {
            return None;
        }
        let image = self.images.file_resized(path, size, scale, SurfaceFit::Fit);
        #[cfg(test)]
        if self.hold_new.get() {
            self.held_images.borrow_mut().insert(image.id());
        }
        if !self.ready(&image) && !reading.iter().any(|(i, _)| i.id() == image.id()) {
            reading.push((image.clone(), bytes));
        }
        Some(image)
    }

    /// The first of `view::SIZES` that holds the open PR's captures as this window draws them.
    fn size_shown(&self) -> usize {
        let Some(s) = self.captures() else { return 0 };
        let tall = |[wide, whole]: [f32; 2]| evidence::Fit::new(Capture::Shots(s), [wide, whole, whole], 1.0, false).h;
        let [wide, _, whole] = self.room.get();
        view::SIZES.iter().position(|&size| tall(size) + 0.5 >= tall([wide, whole])).unwrap_or(view::SIZES.len() - 1)
    }

    /// Reads the captures again when the window grew past the size they were read for. One that
    /// shrank keeps them: they look the same, and the next PR is read for the new size.
    fn grow_shots(&mut self) -> bool {
        if self.outgrown() {
            self.shots_size = self.size_shown();
            self.larger = Some([None, None]);
        }
        if let Some(l) = self.larger.clone().filter(|l| !self.all_there(l)) {
            self.larger = Some(self.fitted(l));
        }
        if !self.larger.as_ref().is_some_and(|l| self.all_there(l) && l.iter().flatten().all(|i| self.ready(i))) {
            return false;
        }
        let Some(ready) = self.larger.take() else { return false };
        // The file may be gone by now. What is on screen is still good.
        if ready.iter().flatten().any(|i| i.error().is_some()) {
            return false;
        }
        self.shots = ready;
        true
    }

    /// The window draws the captures larger than they were read.
    fn outgrown(&self) -> bool {
        self.shots[1].is_some() && self.size_shown() > self.shots_size
    }

    /// Records the window's scale once the renderer has handed over from CPU boot (or settled on
    /// CPU). While CPU boot is in progress, holding off capture decoding avoids overlapping a
    /// large PNG decode with the software painter's threads, framebuffer and GPU handover.
    pub fn observe_renderer(&self, scale: f32, cpu_boot: bool) {
        self.cpu_boot.set(cpu_boot);
        if cpu_boot {
            return;
        }
        let was = self.scale.replace(scale);
        if was == 0.0 && self.shots_wait && let Some(wake) = self.wake.as_ref() {
            wake();
        }
    }

    /// `poll` runs before the frame that learns how large the window is. This asks for another one:
    /// a window that is maximized in one step may not get it otherwise.
    pub fn ask_to_grow(&self) {
        if let Some(wake) = self.wake.as_ref().filter(|_| self.outgrown()) {
            wake();
        }
    }

    /// Nothing that was asked for is still being read.
    fn still(&self) -> bool {
        self.prune_files();
        self.all_there(&self.shots)
            && self.shots.iter().flatten().all(|i| self.ready(i))
            && self.larger.is_none()
            && self.files.borrow().is_empty()
            && self.thumbs.borrow().iter().flat_map(|t| t.shown.iter().flatten()).all(|i| self.ready(i))
    }

    /// Small versions of a capture, before and after, for its row in the list. They are read in the
    /// background, and only the last ones on screen are kept.
    pub fn thumbs(&self, c: Capture) -> [Option<Image>; 2] {
        const KEPT: usize = 32;
        /// 1.6 MB each. Only a page many times as tall as it is wide gets there, and it is read
        /// smaller instead.
        const PIXELS: f32 = 400_000.0;
        let scale = self.scale.get();
        let Capture::Shots(s) = c else { return [None, None] };
        if scale == 0.0 {
            return [None, None];
        }
        let w = evidence::thumb_width(c);
        let scale = scale.clamp(1.0, 4.0);
        let size = |[iw, ih]: [u32; 2]| {
            let h = w * ih as f32 / iw.max(1) as f32;
            let less = (PIXELS / (w * h * scale * scale)).sqrt().min(1.0);
            [w * less, h * less]
        };
        let of = [0, 1].map(|side| shot(s, side).map(|(path, px)| (path.clone(), size(*px))));
        let mut kept = self.thumbs.borrow_mut();
        let was = kept.iter().position(|k| k.of == of && k.scale == scale).and_then(|at| kept.remove(at));
        drop(kept);
        let mut shown = was.map_or([None, None], |k| k.shown);
        // The open PR's captures go first.
        let busy = !self.all_there(&self.shots) || self.shots.iter().flatten().any(|i| !self.ready(i)) || self.larger.is_some();
        for side in [1, 0] {
            if let (None, Some((path, size))) = (&shown[side], &of[side]) {
                shown[side] = if busy { None } else { self.read(path, *size, scale) };
                if shown[side].is_none() {
                    self.thumbs_wait.set(true);
                }
            }
        }
        let mut kept = self.thumbs.borrow_mut();
        if kept.len() == KEPT {
            kept.pop_front();
        }
        kept.push_back(Thumbs { of, scale, shown: shown.clone() });
        shown
    }

    /// The lines a PR adds and takes away.
    pub fn lines(&self, at: usize) -> (usize, usize) {
        // The code may still be on its way, or not be all of it.
        self.prs[at].github.map_or_else(|| self.diffs[at].files().iter().fold((0, 0), |(a, r), f| (a + f.additions(), r + f.deletions())), |g| (g.additions as usize, g.deletions as usize))
    }

    fn captures(&self) -> Option<&'static data::Shots> {
        // What is open, or what opening it would show, so it is ready by then.
        let all = self.pr().evidence;
        all.get(self.tab).into_iter().chain(all).find_map(|e| match e {
            Evidence::Interface(Capture::Shots(s)) => Some(*s),
            Evidence::Artifacts(g) => g.all.get(self.picture).map(|p| p.2),
            _ => None,
        })
    }

    /// Decodes the captures at their own size, for looking up close. Fitted ones show until then.
    fn load_sharp(&mut self) {
        /// A side the decoder and every graphics card take, and 96 MB.
        const SIDE: f32 = 8192.0;
        const PIXELS: f32 = 24e6;
        if self.sharp[1].is_some() {
            return;
        }
        let Some(s) = self.captures() else { return };
        let load = |(path, [w, h]): &(PathBuf, [u32; 2])| {
            let (w, h) = ((*w).max(1) as f32, (*h).max(1) as f32);
            let less = (SIDE / w.max(h)).min((PIXELS / (w * h)).sqrt()).min(1.0);
            self.images.file_resized(path, [w * less, h * less], 1.0, SurfaceFit::Fit)
        };
        self.sharp = [s.before.as_ref().map(load), Some(load(&s.after))];
    }

    /// The capture on screen, if there is one to look closer at.
    pub fn zoomable(&self) -> Option<Capture> {
        match self.evidence() {
            Evidence::Interface(c) if self.listed() && !self.shut && !self.broken(1) => Some(c),
            _ => None,
        }
    }

    /// How the capture on screen is laid out.
    pub fn fit(&self, c: Capture) -> evidence::Fit {
        evidence::Fit::new(c, self.room.get(), self.zoom, self.side_by_side && capture::has_before(c))
    }

    /// The next zoom in (1) or out (-1), if there is one.
    pub fn next_zoom(&self, by: i32) -> Option<f32> {
        let most = evidence::most_zoom(self.zoomable()?, self.room.get());
        if by > 0 { ZOOMS.into_iter().find(|&z| z > self.zoom && z <= most) } else { ZOOMS.into_iter().rev().find(|&z| z < self.zoom) }
    }

    /// Looks closer (1), from further away (-1) or at the whole capture (0). Returns whether it could.
    pub fn zoom(&mut self, by: i32) -> bool {
        let Some(c) = self.zoomable() else { return false };
        let to = if by == 0 { Some(1.0) } else { self.next_zoom(by) };
        let Some(to) = to.filter(|&z| z != self.zoom) else { return false };
        if self.zoom == 1.0 {
            self.at = self.of_interest(c);
            self.load_sharp();
        }
        self.zoom = to;
        true
    }

    /// Where looking closer starts: the part pointed at if it is in view, or the middle of the view.
    fn of_interest(&self, c: Capture) -> [f32; 2] {
        let marks = capture::marks(c);
        let m = marks.iter().enumerate().find(|(i, m)| marks.len() == 1 || self.spot == Some(*i) || m.spot == Spot::Finding(self.focus));
        let (_, h) = capture::size(c);
        let shown = self.fit(c).h;
        m.map(|(_, m)| middle(c, m.rect)).filter(|at| (at[1] - self.seen.get()).abs() * shown <= self.room.get()[2] / 2.0 && h > 0.0).unwrap_or([0.5, self.seen.get()])
    }

    /// Moves the capture under its frame, by a part of what the frame shows.
    pub fn pan(&mut self, by: [f32; 2]) {
        let Some(c) = self.zoomable() else { return };
        let f = self.fit(c);
        self.at = f.held([self.at[0] + by[0] * f.vw / f.w, self.at[1] + by[1] * f.vh / f.h]);
    }

    /// Brings `rect` of the capture into its frame and out from under the "before" side.
    fn uncover(&mut self, c: Capture, rect: [f32; 4]) {
        if self.zoom > 1.0 {
            self.at = self.fit(c).held(middle(c, rect));
        }
        let f = self.fit(c);
        let x = (rect[0] / capture::size(c).0 * f.w - f.offset(self.at)[0]) / f.vw;
        self.split = self.split.min((x - 0.04).max(0.0));
    }

    /// The open PR's capture, before (0) or after (1), could not be read.
    pub fn broken(&self, side: usize) -> bool {
        self.shots[side].as_ref().is_some_and(|i| i.error().is_some())
    }

    pub fn show(&mut self, tab: usize) {
        self.tab = tab;
        self.shut = false;
        if self.captures().map(std::ptr::from_ref) != self.drawn.map(std::ptr::from_ref) {
            self.load_shots();
        }
        self.hover = None;
        self.spot = None;
        self.lit = None;
        self.split = 0.5;
        (self.zoom, self.at, self.grab) = (1.0, [0.5, 0.5], None);
        if let Evidence::Interface(c @ Capture::Shots(_)) = self.evidence() {
            // Every change starts uncovered; dragging right brings the old page back over it.
            let first = capture::marks(c).iter().map(|m| m.rect[0]).fold(f32::MAX, f32::min);
            self.split = self.split.min((first / capture::size(c).0 - 0.03).max(0.0));
        }
        self.side_by_side = match self.evidence() {
            Evidence::Interface(Capture::DatePicker) => true,
            // Portrait captures fit next to each other.
            Evidence::Interface(c) => capture::size(c).0 < capture::size(c).1,
            _ => false,
        };
    }

    /// Opens a kind of evidence, or closes it if it is the open one.
    pub fn flip_tab(&mut self, tab: usize) {
        if self.tab == tab && !self.shut {
            self.shut = true;
        } else {
            self.show(tab);
            self.picked = true;
        }
    }

    /// Points at a finding, opening the evidence that shows it.
    pub fn point(&mut self, f: usize) {
        let at = self.pr().findings[f].evidence;
        if at != self.tab || self.shut {
            self.show(at);
        }
        self.focus = f;
        // Uncover the spot if the "before" side is over it.
        if let Evidence::Interface(c) = self.evidence()
            && let Some(m) = capture::marks(c).iter().find(|m| m.spot == Spot::Finding(f))
        {
            self.uncover(c, m.rect);
        }
    }

    /// Uncovers the next part that changed, on a PR without findings. Returns which one.
    pub fn next_change(&mut self) -> Option<usize> {
        let c = self.pr().evidence.iter().position(|e| matches!(e, Evidence::Interface(Capture::Shots(_))))?;
        let Evidence::Interface(shots) = self.pr().evidence[c] else { return None };
        let marks = capture::marks(shots);
        if marks.is_empty() {
            return None;
        }
        let last = self.spot;
        if c != self.tab || self.shut {
            self.show(c);
        }
        let at = last.map_or(0, |i| (i + 1) % marks.len());
        self.spot = Some(at);
        self.uncover(shots, marks[at].rect);
        Some(at)
    }

    pub fn step(&mut self, by: i32) {
        let v = self.visible();
        let Some(at) = v.iter().position(|&i| i == self.sel) else {
            if let Some(&first) = v.first() {
                self.open(first);
            }
            return;
        };
        let to = (at as i32 + by).clamp(0, v.len() as i32 - 1) as usize;
        if to != at {
            self.open(v[to]);
        }
    }

    /// Keeps the open PR if the list still has it, and opens the first one if not.
    pub fn settle_selection(&mut self) {
        let v = self.visible();
        if v.contains(&self.sel) {
            return;
        }
        if let Some(&first) = v.first() {
            self.open(first);
        } else {
            self.put_away();
            self.confirming = false;
        }
    }

    /// The open PR was decided or put away. What comes after it opens.
    fn leave_with(&mut self, to: Status, later: Option<u64>, said: String) {
        self.leave(|s| {
            s.undo = Some(Undo { at: s.sel, status: s.status[s.sel], said, was: None, gave: s.answer_to(s.sel), later: later.is_some() });
            (s.notice, s.notice_due, s.held) = (true, None, false);
            s.status[s.sel] = to;
            if let Some(until) = later {
                s.later.insert(s.sel, until);
            } else {
                s.outbox.returned.remove(&s.sel);
                s.settle_orders();
            }
        });
    }

    /// Makes a change to the open PR, and opens what comes after it if that took it out of the way.
    fn leave(&mut self, change: impl FnOnce(&mut App)) {
        let decide = |s: &App| -> Vec<usize> { s.visible().into_iter().filter(|&i| s.group(i) == Some(Group::Decide)).collect() };
        let at = decide(self).iter().position(|&i| i == self.sel).unwrap_or(0);
        change(self);
        self.put_away();
        self.confirming = false;
        if self.group(self.sel) == Some(Group::Decide) {
            return;
        }
        // Whatever took its place in the list is next.
        self.reading = false;
        let v = decide(self);
        if let Some(&next) = v.get(at).or(v.last()) {
            self.open(next);
        }
    }

    /// The open PR can be decided: it is in the list and nothing about it is on its way.
    pub fn decidable(&self) -> bool {
        self.listed() && self.outbox.of(self.sel).is_none() && !self.ended.contains_key(&self.sel) && matches!(self.status[self.sel], Status::New | Status::Decision | Status::Ready)
    }

    /// Says yes to the open PR, whatever that is for it. Asks first if there is a reason to.
    pub fn merge(&mut self) {
        if !self.decidable() {
            return;
        }
        let at = self.sel;
        match self.yes(at) {
            Err(why) => self.news = Some(why),
            Ok(yes @ (Yes::Merge | Yes::Approve)) => {
                let act = if yes == Yes::Merge { Act::Merge } else { Act::Approve };
                let mut doubts = self.doubts(at);
                if act == Act::Approve {
                    // The rest is for whoever merges it. But nobody can approve what wasn't here to read.
                    doubts.retain(|d| matches!(d, Doubt::Unread | Doubt::Base));
                }
                // What appeared while the question was up has to be asked too.
                let known = self.confirming && doubts.iter().all(|d| self.doubts.contains(d));
                if known || doubts.is_empty() && (act == Act::Approve || self.outbox.rules.one_key) {
                    let warned = if self.confirming { std::mem::take(&mut self.warned) } else { Vec::new() };
                    self.queue(act, doubts, warned);
                } else {
                    self.put_away();
                    (self.confirming, self.doubts, self.warned) = (true, doubts, self.warnings(at));
                }
            }
            Ok(Yes::Sample) if self.status[at] == Status::Decision && !self.confirming => {
                self.put_away();
                (self.confirming, self.doubts) = (true, Vec::new());
            }
            Ok(yes) => {
                let was = self.answer_to(at);
                if self.record(at, Some((Verdict::Approved, Vec::new()))) {
                    self.resume(at);
                    let g = self.on_github(at);
                    let did = if yes == Yes::Sample { "Merged sample" } else { "Approved" };
                    let only = if g.is_some() { " here, not on GitHub" } else { "" };
                    self.leave_with(approved(g), None, format!("{did} #{}{only}", self.prs[at].id));
                    self.undo.iter_mut().for_each(|u| u.was = was.clone());
                }
            }
        }
    }

    /// `a` or `m` was pressed. Returns whether it is the one for the open PR; if not, says which is.
    fn right_key(&mut self, merge: bool) -> bool {
        let Some(g) = self.on_github(self.sel).filter(|_| self.decidable()) else {
            return merge == (self.status[self.sel] != Status::New);
        };
        match (self.yes(self.sel), merge) {
            (Ok(Yes::Merge), false) => self.news = Some("GitHub doesn't let you approve your own pull request. Press M to merge it".into()),
            (Ok(Yes::Approve), true) => self.news = Some(format!("Merging it is up to {}. Press A to approve it", g.author)),
            (Ok(Yes::Here), true) => self.news = Some("It can't be merged yet. Press A to tell the agent its evidence is fine".into()),
            _ => return true,
        }
        false
    }

    pub fn compose(&mut self, tx: &mut Tx) {
        if self.decidable() {
            self.start_request();
            tx.focus_when_shown_in("note", "input", true);
        }
    }

    /// Whether what is asked for on the open PR goes to GitHub, and not only to the agent.
    pub fn asks_there(&self) -> bool {
        self.on_github(self.sel).is_some_and(|g| !g.mine || self.outbox.rules.own_requests_there)
    }

    /// Opens the composer with what was being written, or with what is known to be wrong.
    fn start_request(&mut self) {
        if !self.composing {
            self.composing = true;
            self.confirming = false;
            self.asking = self.version();
            let mut d = self.drafts.remove(&self.sel).or_else(|| self.take_draft()).unwrap_or_default();
            let known = self.on_github(self.sel).map(|g| flow::fix(g, &self.failed(self.sel)));
            if d.offered || d.note.trim().is_empty() {
                let note = known.unwrap_or_default();
                (d.arrived, d.offered) = (d.arrived && d.note == note, true);
                d.note = note;
            }
            let n = self.pr().findings.len();
            if d.include.len() != n {
                d.include = vec![true; n];
            }
            self.include = d.include.clone();
            self.note = TextEdit::new(d.note.clone());
            self.opened = d;
        }
    }

    /// Which work the open PR shows.
    fn version(&self) -> Version {
        (self.on_github(self.sel).map(|g| [g.repo.clone(), g.head_sha.clone(), g.base.clone()]), self.story(self.sel).map_or(0, |s| s.revision))
    }

    pub fn can_send(&self) -> bool {
        self.include.iter().any(|&b| b) || !self.note.text.trim().is_empty()
    }

    pub fn send(&mut self) {
        if !self.composing || !self.can_send() {
            return;
        }
        let now = self.version();
        if std::mem::replace(&mut self.asking, now.clone()) != now {
            self.news = Some("This changed while you were writing. Look at it first, or send again".into());
            return;
        }
        let pr = self.pr();
        let mut said: Vec<String> =
            pr.findings.iter().zip(&self.include).filter(|(_, on)| **on).map(|(f, _)| f.request.to_owned()).collect();
        let note = self.note.text.trim().to_owned();
        if !note.is_empty() {
            said.push(note);
        }
        if self.asks_there() {
            self.queue(Act::Request(said), Vec::new(), Vec::new());
            return;
        }
        let was = self.answer_to(self.sel);
        if !self.record(self.sel, Some((Verdict::Changes, said.clone()))) {
            return;
        }
        self.asked[self.sel] = said;
        self.compare_from_now();
        self.resume(self.sel);
        let to = if pr.added.is_some() { "Ready for" } else { "Sent to" };
        let only = if self.on_github(self.sel).is_some() { ", not on GitHub" } else { "" };
        let at = self.sel;
        self.leave_with(Status::Agent, None, format!("{to} {}{only}", self.worker(at)));
        self.drafts.entry(at).and_modify(|d| d.arrived = true);
        self.undo.iter_mut().for_each(|u| u.was = was.clone());
    }

    pub fn undo(&mut self) {
        let Some(u) = self.undo.take() else {
            match self.outbox.last_waiting() {
                Some(id) => _ = self.recall(id),
                None => self.news = self.too_late().or(self.news.take()),
            }
            return;
        };
        let i = u.at;
        if u.later {
            self.resume(i);
            self.come_back(i);
            return;
        }
        let now = self.answer_to(i);
        if u.gave.is_some() && now.is_some() && now != u.gave {
            self.news = Some(format!("#{} was answered again somewhere else, so this can't be undone here", self.prs[i].id));
            return;
        }
        let asked = self.home(i).zip(now);
        let told = asked.as_ref().and_then(|(dir, d)| wake::withdraw(dir, d));
        // An answer given before this one counts again.
        let kept = match (&u.was, self.home(i)) {
            (Some(was), Some(dir)) => self.write(&dir, Some(was.clone())),
            _ => self.record(i, None),
        };
        if !kept {
            if let Some((dir, d)) = asked.filter(|_| told == Some(State::Waiting)) {
                let _ = wake::note(&dir, Some(&d), wake::WAIT);
            }
            self.undo = Some(u);
            return;
        }
        if u.gave.as_ref().is_none_or(|d| d.verdict == Verdict::Changes) {
            self.drafts.entry(i).and_modify(|d| d.arrived = false);
        }
        // GitHub may say something else by now than when it was answered.
        let now = self.answer_to(i);
        self.status[i] = if self.snapshot(i).is_some() { standing(self.story(i).is_some(), now.as_ref(), self.on_github(i)) } else { u.status };
        self.asked[i] = now.map(|d| d.requests).unwrap_or_default();
        self.come_back(i);
        if matches!(told, Some(State::Sending | State::Sent | State::Read | State::Unsure)) {
            self.news = Some(format!("Undone here, but {} may already have the request. Tell it if it should stop", self.worker(i)));
        }
    }

    /// Takes in what came of telling agents. By now the PR is under Waiting and another one is open, so
    /// a request that didn't arrive has to say so by itself.
    pub fn hear_told(&mut self, new: wake::Told) {
        self.told = new;
        let wrong = self.told.iter().filter(|(_, came)| matches!(came.state, State::Failed(_) | State::Unsure));
        let wrong: HashSet<_> = wrong.map(|(dir, came)| (dir.clone(), (came.state.clone(), came.due))).collect();
        // What went wrong before the window opened is on its page.
        let old = self.told_off.clone().unwrap_or_else(|| wrong.clone());
        self.told_off.get_or_insert_default().extend(wrong);
        self.github.version += 1;
        for i in 0..self.prs.len() {
            // The agent has the request by now, and there were new commits already.
            if self.status[i] == Status::Agent && let g @ Some(_) = self.on_github(i) && self.outbox.of(i).is_none() && self.answer_to(i).is_none() {
                self.place(i, g);
            }
        }
        let mut lost = Vec::new();
        for i in 0..self.prs.len() {
            let Some(now @ (State::Failed(_) | State::Unsure)) = self.told(i) else { continue };
            if self.home(i).is_some_and(|dir| self.told.get(&dir).is_some_and(|came| old.contains(&(dir, (came.state.clone(), came.due))))) {
                continue;
            }
            let (who, id) = (self.worker(i), self.prs[i].id);
            lost.push(if *now == State::Unsure { format!("Not sure your request on #{id} reached {who}. Its page says more") } else { format!("Your request on #{id} was not sent to {who}. Its page says why") });
        }
        // There is room for one line.
        match lost.len() {
            0 => {}
            1 => self.news = lost.pop(),
            n => self.news = Some(format!("{n} requests may not have reached their agents. The page of each one says why")),
        }
    }

    /// The same as the background said last. Nothing for an answer nobody had to be told.
    pub fn told(&self, at: usize) -> Option<&State> {
        self.told.get(&self.home(at)?).map(|came| &came.state)
    }

    /// There are new commits on a PR that waits for its agent, which doesn't have the request.
    pub fn unread(&self, at: usize) -> bool {
        let Some(g) = self.on_github(at).filter(|_| self.status[at] == Status::Agent) else { return false };
        self.home(at).and_then(|dir| self.told.get(&dir)).is_some_and(|came| came.owed && came.head.as_ref().is_some_and(|h| *h != g.head_sha))
    }

    /// The person copied the request of the open PR for its agent, so the next push answers it.
    pub fn copied(&self) {
        if let Some((dir, d)) = self.home(self.sel).zip(self.answer_to(self.sel)) {
            wake::copied(&dir, &d);
        }
    }

    /// Where the answer to a PR is kept. Samples have nowhere.
    fn home(&self, at: usize) -> Option<PathBuf> {
        match (self.story(at), self.on_github(at)) {
            (Some(s), _) => Some(inbox::folder(&self.root, &s.repo, s.pr)),
            (None, g) => g.map(|g| inbox::folder(&self.root, &g.repo, g.number)),
        }
    }

    fn answer_to(&self, at: usize) -> Option<Decision> {
        self.answered(self.story(at), self.on_github(at))
    }

    /// Opens a PR that is in the list again.
    fn come_back(&mut self, i: usize) {
        self.age_due = 0;
        self.repo.take_if(|r| *r != self.prs[i].repo);
        self.open(i);
    }

    fn flip(&mut self) {
        if matches!(self.evidence(), Evidence::Interface(c) if capture::has_before(c)) {
            self.side_by_side = false;
            self.split = if self.split < 0.5 { 1.0 } else { 0.0 };
        }
    }
}

/// The pictures of a row, and what they were read from.
struct Thumbs {
    of: [Option<(PathBuf, [f32; 2])>; 2],
    scale: f32,
    shown: [Option<Image>; 2],
}

/// The capture from before (0) or after (1).
fn shot(s: &data::Shots, side: usize) -> Option<&(PathBuf, [u32; 2])> {
    if side == 1 { Some(&s.after) } else { s.before.as_ref() }
}

/// The middle of a part of the capture, 0 to 1 each way.
fn middle(c: Capture, [x, y, w, h]: [f32; 4]) -> [f32; 2] {
    let (cw, ch) = capture::size(c);
    [((x + w / 2.0) / cw).clamp(0.0, 1.0), ((y + h / 2.0) / ch).clamp(0.0, 1.0)]
}

/// Full page captures pass the 8192 pixels a side the decoder takes by default. They are read row by
/// row into the size they are shown at, so the memory they end up taking is the same.
fn image_limits() -> ImageLimits {
    ImageLimits::default().with_gpu_only(true).with_max_source_side(shoot::SIDE).with_max_source_pixels(1 << 28)
}

fn sample_status(p: &Pr) -> Status {
    match (p.working_on, p.findings.is_empty()) {
        (Some(_), _) => Status::Agent,
        (_, true) => Status::Ready,
        _ => Status::Decision,
    }
}

/// Where a PR belongs: by the answer to it, if there is one that still counts, and by what GitHub
/// says if not. `told` is whether an agent sent evidence.
fn standing(told: bool, d: Option<&Decision>, g: Option<&Pull>) -> Status {
    match (d, g) {
        (Some(d), _) if d.merged => Status::Merged,
        (Some(d), _) if d.verdict == Verdict::Changes => Status::Agent,
        (Some(_), g) => approved(g),
        (None, _) if told => Status::New,
        (None, Some(g)) if !g.mine => Status::New,
        (None, g) => approved(g),
    }
}

/// Where a PR goes after its evidence was approved. Yours is still open and has to be merged.
fn approved(g: Option<&Pull>) -> Status {
    match g.filter(|g| g.mine) {
        Some(g) if g.green() => Status::Ready,
        Some(_) => Status::Decision,
        None => Status::Merged,
    }
}

fn diff_with(files: Vec<FileDiff>) -> DiffState {
    let mut d = DiffState::new(files);
    d.set_mode(DiffMode::Unified);
    d
}

fn diff_of(p: &Pr) -> DiffState {
    let files = p
        .code
        .iter()
        .map(|(path, old, new)| {
            if old.is_empty() { FileDiff::between(None, Some((*path).into()), "", new) } else { FileDiff::from_texts(*path, old, new) }
        })
        .collect();
    let mut d = diff_with(files);
    d.set_annotations(p.notes.iter().map(|&(f, line, i)| Annotation::new(f, LineRef::new(Side::New, line), i.to_string())).collect());
    d
}

fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.keys {
        // It covers what they are about, so none of them may act.
        let done = ev.key == Key::Escape || matches!(&ev.key, Key::Text(k) if k == "?");
        // Held down it would open and close, over and over.
        if done && !tx.key_repeat() {
            keys::close(s, tx);
        }
        return done;
    }
    if s.menu.is_some() {
        // It takes the arrows, Return and Escape itself. No letter acts on what is behind it.
        return matches!(ev.key, Key::Text(_)) && !ev.is_command_chord();
    }
    // It covers what the shortcuts are about.
    if s.updates.open {
        // Except a decision that is about to leave: there are only seconds to take it back.
        let z = matches!(&ev.key, Key::Text(k) if k.eq_ignore_ascii_case("z"));
        let plain = !(ev.is_command_chord() || ev.mods.alt || ev.mods.logo || tx.key_repeat());
        if z && plain && !s.composing && s.outbox.last_waiting().is_some() {
            s.updates.open = false;
            tx.motion(motion::SNAPPY);
            view::undo(s, tx);
            return true;
        }
        return false;
    }
    if ev.key == Key::Escape {
        let notice = s.notice && s.undo.is_some();
        let had = s.composing || s.confirming || notice || s.problem.is_some();
        let had = had || s.news.is_some() || s.updates.said.is_some();
        view::leave_toast(s, tx);
        (s.problem, s.news, s.updates.said) = (None, None, None);
        if s.composing || s.confirming {
            view::cancel(s, tx);
        } else {
            s.notice = false;
        }
        return had;
    }
    if s.composing && ev.key == Key::Enter && ev.mods.cmd {
        view::send_it(s, tx);
        return true;
    }
    if view::turn_page(s, ev, tx) {
        return true;
    }
    if tx.text_focused() || ev.is_command_chord() || ev.mods.logo {
        return false;
    }
    if let Key::Text(k) = &ev.key {
        // Option on macOS and AltGr elsewhere type text, so they are not command chords. They are
        // needed for "[" on some keyboards, but a letter with them is not one of the shortcuts.
        if ev.mods.alt && k.chars().all(char::is_alphanumeric) {
            return false;
        }
        let k = k.to_lowercase();
        // One press, one answer: holding a key down must not decide the PRs that follow. And a
        // stray letter must not decide while a request is being written.
        if tx.key_repeat() && !matches!(k.as_str(), "j" | "k" | "+" | "=" | "-") || s.composing && matches!(k.as_str(), "a" | "m" | "z" | "h" | "w") {
            return true;
        }
    }
    if ev.mods.shift && s.zoom > 1.0 {
        let by = match ev.key {
            Key::Left => [-0.2, 0.0],
            Key::Right => [0.2, 0.0],
            Key::Up => [0.0, -0.2],
            Key::Down => [0.0, 0.2],
            _ => [0.0, 0.0],
        };
        if by != [0.0, 0.0] {
            view::pan(s, by, tx);
            return true;
        }
    }
    tx.motion(motion::SNAPPY);
    match &ev.key {
        Key::Down => view::walk(s, 1, tx),
        Key::Up => view::walk(s, -1, tx),
        Key::Left if s.gallery().is_some() => published::walk(s, -1, tx),
        Key::Right if s.gallery().is_some() => published::walk(s, 1, tx),
        Key::Text(k) => match k.to_lowercase().as_str() {
            "j" => view::walk(s, 1, tx),
            "k" => view::walk(s, -1, tx),
            "b" => s.flip(),
            "s" => s.side_by_side = !s.side_by_side,
            "+" | "=" => view::zoom(s, 1, tx),
            "-" => view::zoom(s, -1, tx),
            "0" => view::zoom(s, 0, tx),
            "a" | "m" => {
                if s.listed() && s.right_key(k.eq_ignore_ascii_case("m")) {
                    view::merge(s, tx);
                }
            }
            "r" => view::compose(s, tx),
            "o" if s.listed() && s.on_github(s.sel).is_some() => view::open_there(s, tx),
            "h" => view::postpone(s, tx),
            "l" => return s.toggle_new_code(),
            "w" => view::toggle_waiting(s, tx),
            "z" => view::undo(s, tx),
            "u" => update_view::show(s, tx),
            "[" => view::toggle_sidebar(s, tx),
            "?" => keys::show(s, tx),
            "n" => {
                let n = s.pr().findings.len();
                if n > 0 && s.listed() {
                    view::point(s, (s.focus + 1) % n, tx);
                } else if n == 0 {
                    view::next_change(s, tx);
                }
            }
            d if d.len() == 1 && ("1"..="9").contains(&d) => {
                let i = d.parse::<usize>().unwrap_or(1) - 1;
                if let Some(&tab) = s.tabs().get(i).filter(|_| s.listed()) {
                    s.flip_tab(tab);
                }
            }
            _ => return false,
        },
        _ => return false,
    }
    true
}

/// Starts watching the shared folder off the UI thread so frame 1 does no disk I/O.
fn setup(s: &mut App, wake: Waker) {
    s.wake = Some(wake.clone());
    s.images = ImageCache::new(wake.clone()).with_default_limits(image_limits());
    s.prefs = Some(s.root.clone());
    s.dark = inbox::theme(&s.root).or(s.dark);
    s.known = inbox::seen(&s.root);
    update_view::setup(s, wake.clone());
    if !github::off() {
        // Until it is known whether there is anything real to show, no samples to take away again.
        s.github.connecting = github::find().is_some();
        s.show_samples(!s.github.connecting);
        s.github.kept = github::kept(&s.root, usize::MAX).into_iter().find_map(|n| match n {
            News::Inbox(i) => Some(i.read),
            _ => None,
        });
        s.github.line = Some(github::watch(&s.root, github::find, wake.clone()));
        s.github.published = Some(artifacts::watch(&s.root, github::find, wake.clone()));
        s.github.asked = Some(request::watch(&s.root, github::find, wake.clone()));
        s.outbox.line = Some(outbox::watch(&s.root, github::find, wake.clone()));
    }
    s.tellings = Some(wake::watch(&s.root, wake::find, wake.clone()));
    notify::start(s, wake.clone());
    let (tx, rx) = channel();
    s.arrivals = Some(rx);
    inbox::watch(s.root.clone(), move |v| {
        let sent = tx.send(v).is_ok();
        wake();
        sent
    });
}

fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    s.look(tx.window_visible(), s.github.aside);
    s.prune_files();
    let was = (s.sel, s.version(), s.confirming);
    let arrived = take_arrivals(s, tx) | take_news(s, tx);
    // Also when the open PR left and the next one took its place.
    if arrived && was != (s.sel, s.version(), s.confirming) {
        s.calm = s.calm.max(clock + LOOK);
    }
    let was = (s.sel, s.version());
    let sent = send_orders(s, clock, tx);
    if was != (s.sel, s.version()) {
        s.calm = s.calm.max(clock + LOOK);
    }
    let late = s.scale.get() > 0.0 && s.shots_wait;
    if late {
        s.load_shots();
    }
    let asked = s.read_on();
    let grown = s.grow_shots();
    if s.shots_wait && !s.cpu_boot.get() {
        tx.wake_after(Duration::ZERO);
    }
    // The rows are only drawn again when something in them changes. Checked after arrivals, news
    // and sent orders in case they switched to a PR without captures while captures were reading.
    let more = s.thumbs_wait.get() && s.still();
    if more {
        s.thumbs_wait.set(false);
        tx.invalidate_memos_by_prefix("pr-");
    }
    let closed = close_notice(s, clock, tx);
    // Last, so a story that just came in is counted.
    let aged = refresh_ages(s, tx);
    let looked = notice_look(s, clock, tx) | notice_code(s, clock, tx);
    let updated = update_view::poll(s, tx);
    let told = take_told(s);
    let noticed = notify::tick(s, clock, tx);
    late || asked || more || grown || arrived || sent || closed || aged || looked || updated || told || noticed
}

/// What came of telling agents since the last frame.
fn take_told(s: &mut App) -> bool {
    let Some(v) = s.tellings.as_ref().and_then(|r| r.try_iter().last()) else { return false };
    s.hear_told(v);
    true
}

/// Counts down what waits to be sent, and takes in how the rest went.
fn send_orders(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    if s.outbox.orders.is_empty() {
        return false;
    }
    let (rows, cards) = (s.list_fingerprint(), s.outbox.orders.len());
    let done = s.take_sent();
    let (ticked, next) = s.outbox.tick(clock, inbox::now(), s.outbox.held || s.keys || tx.focus_visible() && tx.focus_within("outbox"));
    if ticked {
        s.settle_orders();
    }
    match next {
        Some(due) => tx.wake_at_key(OUTBOX_WAKE, due),
        None => tx.cancel_wake(OUTBOX_WAKE),
    }
    if s.outbox.orders.is_empty() {
        s.outbox.held = false;
    }
    if rows != s.list_fingerprint() || cards != s.outbox.orders.len() {
        s.settle_selection();
        tx.animated();
        tx.motion(motion::SETTLE);
    }
    done || ticked
}

/// Remembers what the open PR is like once it has been in front of someone for a moment.
fn notice_look(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let now = s.pr().uid();
    if s.looked == now || s.sel < PRS.len() || !s.listed() {
        return false;
    }
    if s.github.look != Look::Here {
        s.looking = None;
        return false;
    }
    let from = match s.looking {
        Some((uid, from)) if uid == now => from,
        _ => s.looking.insert((now, clock)).1,
    };
    if clock < from + LOOK {
        tx.wake_at_key(LOOK_WAKE, from + LOOK);
        return false;
    }
    // Nothing on screen says it was remembered, so there is nothing to say if it can't be.
    let _ = s.mark(s.sel);
    false
}

/// Remembers the code of the open PR once it has been in front of someone for a moment. What was
/// there before the last push doesn't count: it is about to be replaced.
fn notice_code(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let there = s.listed() && !s.shut && s.github.look == Look::Here && matches!(s.evidence(), Evidence::Code);
    let head = s.github.details.get(&s.sel).and_then(|d| d.head.as_ref());
    let current = s.on_github(s.sel).is_some_and(|g| head == Some(&g.head_sha));
    if !there || !current {
        s.code_looking = None;
        return false;
    }
    if head == s.code_looked.as_ref() {
        return false;
    }
    let now = s.pr().uid();
    let from = match s.code_looking {
        Some((uid, from)) if uid == now => from,
        _ => s.code_looking.insert((now, clock)).1,
    };
    if clock < from + LOOK {
        tx.wake_at_key(CODE_WAKE, from + LOOK);
        return false;
    }
    // If it can't be kept, the next time says nothing about what is new.
    let _ = s.mark_code();
    false
}

/// Takes the notice with Undo away once it has been up long enough, unless it is in use.
fn close_notice(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    if !s.notice {
        return false;
    }
    if s.undo.is_none() {
        s.notice = false;
        return false;
    }
    let due = *s.notice_due.get_or_insert(clock + NOTICE);
    if clock < due {
        tx.wake_at_key(NOTICE_WAKE, due);
        return false;
    }
    if s.held || s.keys || tx.focus_within("toast") {
        s.notice_due = Some(clock + NOTICE_AGAIN);
        // Nor does its request leave while it can be taken back here.
        if let Some(dir) = s.undo.as_ref().and_then(|u| s.home(u.at)) {
            wake::hold(&dir);
        }
        tx.wake_at_key(NOTICE_WAKE, clock + NOTICE_AGAIN);
        return false;
    }
    s.notice = false;
    tx.animated();
    true
}

/// Draws the ages again when one of them reads differently, and sleeps until the next one does.
fn refresh_ages(s: &mut App, tx: &mut Tx) -> bool {
    let now = inbox::now();
    if now < s.age_due {
        return false;
    }
    let first = s.age_due == 0;
    s.later.retain(|_, until| *until > now);
    let later = &s.later;
    s.undo.take_if(|u| u.later && !later.contains_key(&u.at));
    let stories = s.stories.iter().filter(|p| p.revision > 0).map(|p| p.added);
    let open = (0..s.prs.len()).filter(|&at| s.status[at] != Status::Merged).filter_map(|at| s.on_github(at)).map(|g| g.opened);
    let next = stories.chain(open).map(|added| data::next_age(now.saturating_sub(added)));
    let next = next.chain(s.later.values().map(|until| (until - now) % 3600 + 1)).min();
    let Some(next) = next else {
        s.age_due = u64::MAX;
        tx.cancel_wake(AGE_WAKE);
        return false;
    };
    s.age_due = now + next.max(AGE_REST);
    tx.wake_at_wall_time_key(AGE_WAKE, UNIX_EPOCH + Duration::from_secs(s.age_due));
    !first
}

/// What came from GitHub since the last frame.
fn take_news(s: &mut App, tx: &mut Tx) -> bool {
    let news: Vec<News> = s.github.line.iter().flat_map(|l| l.news.try_iter()).collect();
    let first = s.github.inbox.is_none();
    let rows = s.list_fingerprint();
    let changed = news.into_iter().fold(false, |c, n| s.hear(n) | c);
    let told: Vec<Told> = s.github.published.iter().flat_map(|l| l.told.try_iter()).collect();
    let changed = told.into_iter().fold(changed, |c, t| s.take_published(t) | c);
    let asked: Vec<request::Told> = s.github.asked.iter().flat_map(|l| l.told.try_iter()).collect();
    let changed = asked.into_iter().fold(changed, |c, t| s.take_asked(t) | c);
    if changed && first {
        tx.instant();
    } else if changed && rows != s.list_fingerprint() {
        tx.animated();
        tx.motion(motion::SETTLE);
        if s.list_top.get() {
            tx.keep_on_screen("list-rows");
        }
    }
    changed
}

/// What the watcher found since the last frame.
fn take_arrivals(s: &mut App, tx: &mut Tx) -> bool {
    let Some(v) = s.arrivals.as_ref().and_then(|r| r.try_iter().last()) else { return false };
    // Only what was already waiting at launch opens by itself. Later arrivals wait in the list.
    let fresh = !std::mem::replace(&mut s.loaded, true) && s.stories.is_empty();
    let changed = s.receive(v);
    if fresh
        && s.status.contains(&Status::New)
        && let Some(&first) = s.visible().first()
    {
        tx.instant();
        s.open(first);
    } else if changed && !fresh {
        // Nobody pressed anything, so the list has to show what it did.
        tx.animated();
        tx.motion(motion::SETTLE);
        // At the start the rows open a gap for it. Further down, what is being read stays put.
        if s.list_top.get() {
            tx.keep_on_screen("list-rows");
        }
    }
    changed
}

/// For pictures: opens a story without waiting for the folder to be read.
fn story(s: &mut App, n: usize) {
    s.scale.set(2.0);
    s.receive(inbox::load_all(&s.root));
    if PRS.len() + n < s.prs.len() {
        s.open(PRS.len() + n);
        wait_for_shots(s);
    }
}

/// For pictures: opens the nth PR of the list GitHub gave last.
fn on_github(s: &mut App, n: usize) {
    if github::off() {
        return;
    }
    s.known = inbox::seen(&s.root);
    s.receive(inbox::load_all(&s.root));
    for news in github::kept(&s.root.clone(), n) {
        s.hear(news);
    }
    s.hear_told(wake::told(&s.root));
    let pulls: Vec<Pull> = (0..s.prs.len()).filter_map(|at| s.on_github(at).cloned()).collect();
    for p in pulls {
        s.take_asked(request::kept(&s.root, &p));
        let found = artifacts::kept(&s.root, &p);
        s.take_published(Told { pull: Box::new(p), found, trouble: None });
    }
    if PRS.len() + n < s.prs.len() {
        s.open(PRS.len() + n);
    }
    // The picture is of what is there, not of it on its way.
    if s.shots_wait {
        s.scale.set(2.0);
        s.load_shots();
    }
    wait_for_shots(s);
}

fn wait_for_shots(s: &mut App) {
    loop {
        let pending: Vec<Image> = s.shots.iter().flatten().cloned().chain(s.files.borrow().iter().map(|(i, _)| i.clone())).collect();
        for i in pending {
            let _ = i.wait();
        }
        s.prune_files();
        if s.shots_wait || s.all_there(&s.shots) || !s.read_on() {
            return;
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }
    let spec = AppSpec {
        min_size: Some((960.0, 600.0)),
        fonts: &[
            include_bytes!("../assets/fonts/InterVariable.ttf"),
            include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf"),
        ],
        families: ("Inter", "IBM Plex Mono"),
        on_key: Some(on_key),
        setup: Some(setup),
        poll: Some(poll),
        scenes: &[
            // The nth story in the inbox folder.
            ("story-1", |s| story(s, 0)),
            ("story-2", |s| story(s, 1)),
            ("story-3", |s| story(s, 2)),
            ("story-4", |s| story(s, 3)),
            ("story-3-speed", |s| {
                story(s, 2);
                s.show(1);
            }),
            ("story-1-speed", |s| {
                story(s, 0);
                s.show(1);
            }),
            // The nth PR on GitHub, as the window kept it.
            ("github-1", |s| on_github(s, 0)),
            ("github-2", |s| on_github(s, 1)),
            ("github-3", |s| on_github(s, 2)),
            ("github-4", |s| on_github(s, 3)),
            ("github-5", |s| on_github(s, 4)),
            ("github-fix", |s| {
                on_github(s, 1);
                s.start_request();
            }),
            ("github-new", |s| {
                on_github(s, 0);
                s.toggle_new_code();
            }),
            ("github-waiting", |s| {
                on_github(s, 0);
                s.toggle_waiting();
            }),
            ("empty-view", |s| {
                s.repo = Some("harbor-web");
                for (st, p) in s.status.iter_mut().zip(&s.prs) {
                    if p.repo == "harbor-web" {
                        *st = Status::Merged;
                    }
                }
                s.settle_selection();
            }),
            ("sides", |s| s.side_by_side = true),
            ("zoom", |s| {
                s.zoom(1);
                s.zoom(1);
            }),
            ("zoom-sides", |s| {
                s.side_by_side = true;
                s.zoom(1);
                s.zoom(1);
            }),
            ("story-1-zoom", |s| {
                story(s, 0);
                s.zoom(1);
                s.zoom(1);
                for i in s.sharp.iter().flatten() {
                    let _ = i.wait();
                }
            }),
            ("code", |s| s.show(1)),
            ("sessions", |s| s.open(1)),
            ("webhooks", |s| s.open(2)),
            ("missing", |s| s.open(3)),
            ("speed", |s| s.open(4)),
            ("picker", |s| s.open(5)),
            ("agent", |s| s.open(6)),
            ("bundle", |s| {
                s.open(6);
                s.point(1);
            }),
            ("update-checking", |s| update_view::picture(s, Phase::Checking)),
            ("update-current", |s| update_view::picture(s, Phase::Current)),
            ("update-none", |s| update_view::picture(s, Phase::NoReleases)),
            ("update-found", |s| update_view::picture(s, Phase::Found(None))),
            ("update-notice", |s| {
                update_view::picture(s, Phase::Found(None));
                s.updates.open = false;
            }),
            ("update-stuck", |s| update_view::picture(s, Phase::Found(Some(Stuck::Folder("/usr/local/bin".into()))))),
            ("update-downloading", |s| update_view::picture(s, Phase::Getting(update::Step::Download(0.45)))),
            ("update-ready", |s| update_view::picture(s, Phase::Ready)),
            ("update-offline", |s| update_view::picture(s, Phase::Failed { installing: false, why: update::Trouble::Offline })),
            ("update-failed", |s| update_view::picture(s, Phase::Failed { installing: true, why: update::Trouble::Damaged })),
            ("compose", |s| {
                s.composing = true;
                s.include = vec![true, false];
            }),
            ("keys", |s| s.keys = true),
            ("confirm", |s| s.merge()),
            ("merged", |s| {
                s.open(4);
                s.merge();
            }),
        ],
        ..AppSpec::new("Twoup", (1440.0, 900.0), App::new, view::view)
    };
    // Same id as the launcher entry, so Linux desktops show its icon for the window.
    rune::set_app_id(APP_ID);
    // Some systems keep the app running without its window.
    let app = RuneApp::new(spec).on_close(|s: &mut App, _| s.outbox.close()).on_quit(|s: &mut App, _| s.closing());
    notify::listen(app.handle(), &rune_notify::Identity::new(APP_ID, "Twoup"));
    app.run();
}

#[cfg(test)]
mod perf_tests;
#[cfg(test)]
mod tests;
