//! The window: what to decide, what waits, and the open pull request.

use crate::capture;
use crate::data::{Capture, Evidence, Met, Status};
use crate::flow::{self, Group, Step};
use crate::github::zones::{Reading, Touched, Zone};
use crate::github::{self, Missed, Trouble, Unseen};
use crate::outbox::{Failure, Stage};
use crate::theme::*;
use crate::ui::*;
use crate::{App, Reread, evidence, published, request};
use rune::tok::motion;
use rune::{Align, Anim, Curve, Cx, Edge, Effect, El, FocusGroupAxis, FocusGroupMove, GrowthSpec, Key, KeyEvent, LiveRegion, ScrollSpec, Span, Spring, Transition, Tx, col, el, memo, rich, row, text};
use rune_kit::diff::{Annotation, DiffLabel, DiffView, LineRef, Side};
use rune_kit::{Kit, TextArea};

/// How wide the sidebar is, and in a small window, where the evidence needs the room more.
const SIDEBAR: f32 = 296.0;
const SIDEBAR_NARROW: f32 = 264.0;
const PAD: f32 = 24.0;
/// Every row of the list is this tall: where it is, what it is and why it needs you.
const ROW: f32 = 75.0;
const ROW_NARROW: f32 = 71.0;
/// The most room what waits takes from what is to be decided.
const WAITING: f32 = 236.0;
/// The widest the page of a pull request gets, and the tallest a whole capture does.
pub const WIDE: f32 = 1760.0;
pub const WHOLE: f32 = 900.0;
/// What they stay under in the window most people use. Larger captures take more memory.
pub const WIDE_USUAL: f32 = 1320.0;
pub const WHOLE_USUAL: f32 = 640.0;
/// The sizes captures are read at. The one between keeps a window a little larger than usual from
/// paying for the largest.
pub const SIZES: [[f32; 2]; 3] = [[WIDE_USUAL, WHOLE_USUAL], [1540.0, 770.0], [WIDE, WHOLE]];
/// From here on, what was asked and what came back fit next to each other.
const TWO_UP: f32 = 820.0;
/// A finding's row, and the step from one to the next.
const FINDING: f32 = 36.0;
const FINDING_STEP: f32 = FINDING + 2.0;

/// For what happens a hundred times a day: the change lands whole, in the next frame.
pub fn swap(tx: &mut Tx) {
    tx.instant();
    tx.color_motion(Spring::NONE);
}

/// Opens the next or previous PR, with no motion.
pub fn walk(s: &mut App, by: i32, tx: &mut Tx) {
    swap(tx);
    // Focus goes along if it was on a list, so Return never opens the row left behind.
    let along = tx.focus_within("list") || tx.focus_within("waiting-list");
    s.step(by);
    let row = open_row(s);
    if along {
        tx.focus_when_shown(row.clone(), tx.focus_visible());
    }
    tx.scroll_into_view_in(holder(s), row);
}

/// Page Up, Page Down, Home and End move the page of the open PR, wherever the focus is. Left to
/// the window, they would move the first thing that scrolls, which is the list.
pub fn turn_page(s: &App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let m = &ev.mods;
    if !s.listed() || m.ctrl || m.alt || m.cmd || m.logo {
        return false;
    }
    // In what is being written, Home and End are the ends of a line, and a long text has pages.
    let writing = tx.text_focused();
    let page = format!("detail-{}", s.pr().key());
    match ev.key {
        Key::PageUp | Key::PageDown if writing && s.note_scrolls.get() => return false,
        Key::PageUp => tx.scroll_page(page, -1),
        Key::PageDown => tx.scroll_page(page, 1),
        Key::Home if !writing => tx.scroll_to_y(page, 0.0),
        Key::End if !writing => tx.scroll_to_bottom_instant(page),
        _ => return false,
    }
    true
}

/// The list the open PR is in.
fn holder(s: &App) -> &'static str {
    if s.group(s.sel) == Some(Group::Waiting) { "waiting-list" } else { "list" }
}

/// Points at a finding and takes the view to the spot that shows it.
pub fn point(s: &mut App, f: usize, tx: &mut Tx) {
    s.point(f);
    tx.motion(motion::SNAP);
    // Faster than the outline moves: text is never caught between two colours.
    tx.color_motion(motion::INSTANT);
    aim(s, tx);
    travel(s, tx);
}

/// Puts the keyboard on `key` if the keyboard is what's in use. What it was on is about to go.
fn hand_focus(tx: &mut Tx, key: String) {
    if tx.focus_visible() || tx.text_focused() {
        tx.focus_when_shown(key, true);
    }
}

/// Shows the row of the open PR, which may have come back far from where the list is.
fn show_row(s: &App, tx: &mut Tx) {
    tx.scroll_into_view_in(holder(s), open_row(s));
}

fn open_row(s: &App) -> String {
    format!("pr-{}", s.pr().key())
}

/// Whether this press is the end of a double one. It would decide the next PR, or answer a question
/// nobody has read.
fn too_soon(s: &App, tx: &Tx) -> bool {
    tx.clock() < s.calm
}

pub fn merge(s: &mut App, tx: &mut Tx) {
    if too_soon(s, tx) {
        return;
    }
    let was = (s.confirming, s.sel, s.doubts.clone());
    let sent = s.outbox.orders.len();
    s.merge();
    if (s.confirming, s.sel, &s.doubts) != (was.0, was.1, &was.2) || s.outbox.orders.len() != sent {
        s.calm = tx.clock() + crate::CALM;
    }
    if s.confirming && !was.0 {
        // Never on "Merge anyway": a second press must be meant.
        hand_focus(tx, "cancel-merge".into());
    } else if !s.confirming {
        hand_focus(tx, open_row(s));
    }
}

pub fn send_it(s: &mut App, tx: &mut Tx) {
    if too_soon(s, tx) || tx.key_repeat() {
        return;
    }
    s.send();
    // Also when it was stopped: what it says has to be read before a second press counts.
    s.calm = tx.clock() + crate::CALM;
    if !s.composing {
        hand_focus(tx, open_row(s));
    }
}

/// Looks closer (1), from further away (-1) or at the whole capture (0), around the same point.
pub fn zoom(s: &mut App, by: i32, tx: &mut Tx) {
    let was = s.zoom;
    if !s.zoom(by) {
        return;
    }
    tx.motion(motion::SNAP);
    tx.announce(if s.zoom == 1.0 { "Whole capture".into() } else { zoom_label(s.zoom) }, LiveRegion::Polite);
    aim(s, tx);
    // A long page is scrolled by the window when fitted, and inside its frame up close.
    if s.zoomable().is_some_and(|c| capture::tallest(c, s.room.get()[2]) > s.room.get()[2]) {
        let page = format!("detail-{}", s.pr().key());
        if s.zoom == 1.0 {
            tx.scroll_center_in_instant(page, "here");
        } else if was == 1.0 {
            tx.scroll_center_in_instant(page, "compare");
        }
    }
}

pub fn pan(s: &mut App, by: [f32; 2], tx: &mut Tx) {
    tx.motion(motion::SNAP);
    s.pan(by);
    aim(s, tx);
}

/// Tells the wheel where the capture is now. What it scrolls has no picture of its own.
pub fn aim(s: &App, tx: &mut Tx) {
    if let Some(c) = s.zoomable().filter(|_| s.zoom > 1.0) {
        let [x, y] = s.fit(c).offset(s.at);
        tx.scroll_to_instant("pan", x, y);
    }
}

fn zoom_label(z: f32) -> String {
    if z == 1.0 { "Fit".into() } else { format!("{z}×") }
}

/// Goes to the next part that changed.
pub fn next_change(s: &mut App, tx: &mut Tx) {
    if s.listed()
        && let Some(i) = s.next_change()
    {
        tx.motion(motion::SNAP);
        aim(s, tx);
        tx.scroll_center_unless_visible_in(format!("detail-{}", s.pr().key()), format!("mark-spot-{i}"));
    }
}

/// Starts a request about captures that never came or can't be opened.
pub fn ask_captures(s: &mut App, tx: &mut Tx) {
    compose(s, tx);
    // A finding already asks for them. Without one, the words are here.
    if s.pr().findings.is_empty() && s.note.text.trim().is_empty() {
        s.offer("Send the captures again. The image can't be opened.");
    }
}

/// Opens the PR on GitHub, in the browser.
pub fn open_there(s: &mut App, tx: &mut Tx) {
    let ended = || s.ended(s.sel).map(|t| format!("{}{}/pull/{}", github::SITE, t.repo, s.pr().id));
    let Some(url) = s.pr().github.map(|g| g.url.clone()).or_else(ended).filter(|u| u.starts_with(github::SITE)) else { return };
    open_page(s, &url, tx);
}

pub fn open_page(s: &mut App, url: &str, tx: &mut Tx) {
    let to = url.to_owned();
    let failed = move |s: &mut App, e: String| s.problem = Some(format!("Can't open {to}: {e}"));
    let later = failed.clone();
    if let Err(e) = tx.open_url_then(url, move |s: &mut App, done, _| {
        if let Err(e) = done {
            later(s, e.to_string());
        }
    }) {
        failed(s, e.to_string());
    }
}

pub fn undo(s: &mut App, tx: &mut Tx) {
    if tx.clock() < s.undo_calm {
        // The end of a double press would take back another one.
        return;
    }
    let (some, orders) = (s.undo.is_some(), s.outbox.orders.len());
    s.undo();
    if s.outbox.orders.len() < orders {
        taken_back(s, tx);
    } else if some && s.undo.is_none() {
        s.undo_calm = tx.clock() + crate::CALM;
        tx.announce(format!("Restored #{}", s.pr().id), LiveRegion::Polite);
        hand_focus(tx, open_row(s));
        show_row(s, tx);
    }
}

/// Takes back one decision, before it is sent.
fn recall(s: &mut App, id: u32, tx: &mut Tx) {
    if s.recall(id) {
        taken_back(s, tx);
    }
}

fn taken_back(s: &mut App, tx: &mut Tx) {
    s.outbox.held = false;
    s.calm = tx.clock() + crate::CALM;
    s.undo_calm = s.calm;
    hand_focus(tx, open_row(s));
    show_row(s, tx);
}

/// Closes a card, and opens what it is about if asked to.
fn close_card(s: &mut App, id: u32, show: bool, tx: &mut Tx) {
    s.outbox.held = false;
    if tx.focus_within("outbox") {
        hand_focus(tx, open_row(s));
    }
    let Some(i) = s.outbox.orders.iter().position(|o| o.id() == id) else { return };
    let at = s.outbox.orders.remove(i).at;
    if show && s.group(at).is_some() {
        s.come_back(at);
        hand_focus(tx, open_row(s));
        show_row(s, tx);
    }
}

/// Puts the open PR away until tomorrow, or takes it back.
pub fn postpone(s: &mut App, tx: &mut Tx) {
    let was = s.later.len();
    s.postpone();
    if s.later.len() > was {
        hand_focus(tx, open_row(s));
    } else if s.later.len() < was {
        tx.announce(format!("#{} is back in the list", s.pr().id), LiveRegion::Polite);
        hand_focus(tx, "later".into());
        show_row(s, tx);
    }
}

/// Lists what waits, or folds it again.
pub fn toggle_waiting(s: &mut App, tx: &mut Tx) {
    if s.count(Some(Group::Waiting)) == 0 && !s.waiting_open {
        return;
    }
    swap(tx);
    let in_waiting = tx.focus_within("waiting-list");
    s.toggle_waiting();
    if s.waiting_open {
        tx.scroll_into_view_in("waiting-list", open_row(s));
    } else if in_waiting {
        hand_focus(tx, if s.listed() { open_row(s) } else { "waiting".into() });
    }
}

/// Copies what was asked, to give it to an agent that isn't reading the answers.
fn copy_request(s: &mut App, tx: &mut Tx) {
    let p = s.pr();
    let there = p.github.map(|g| format!("\n{}", g.url)).unwrap_or_default();
    let asked: Vec<String> = s.asked[s.sel].iter().map(|a| format!("- {}", a.replace('\n', "\n  "))).collect();
    tx.copy(format!("{} #{}: {}{there}\n\n{}\n", p.repo, p.id, p.title, asked.join("\n")));
    s.copied();
    s.news = Some("Request copied".into());
}

fn decide_again(s: &mut App, tx: &mut Tx) {
    s.decide_again();
    hand_focus(tx, open_row(s));
    show_row(s, tx);
}

/// Closes the notice that is up. Undo stays on `z`.
fn dismiss(s: &mut App, tx: &mut Tx) {
    leave_toast(s, tx);
    if s.problem.take().is_none() && s.news.take().is_none() && !std::mem::take(&mut s.notice) {
        s.updates.said = None;
    }
}

/// The notice is about to go: if the keyboard is on it, it moves to the list.
pub fn leave_toast(s: &mut App, tx: &mut Tx) {
    s.held = false;
    if tx.focus_within("toast") {
        hand_focus(tx, open_row(s));
    }
}

/// Backs out of writing or confirming, to the button it started from.
pub fn cancel(s: &mut App, tx: &mut Tx) {
    hand_focus(tx, if s.composing { "request" } else { "merge" }.into());
    s.put_away();
    s.confirming = false;
    s.problem = None;
}

pub fn toggle_sidebar(s: &mut App, tx: &mut Tx) {
    // Every line of the page would rewrap on the way.
    swap(tx);
    let along = tx.focus_within("sidebar") || tx.focus_within("top-bar");
    s.sidebar = !s.sidebar;
    if along {
        // The button is in both places, so the keyboard never loses it.
        tx.focus_when_shown("toggle-side", tx.focus_visible());
    }
}

pub fn compose(s: &mut App, tx: &mut Tx) {
    let was = s.composing;
    s.compose(tx);
    if s.composing && !was {
        // The composer takes the bottom of the window, so keep the spot above it.
        travel(s, tx);
    }
}

/// Scrolls the least it takes to see the focused finding on its evidence.
fn travel(s: &mut App, tx: &mut Tx) {
    let (p, f) = (s.pr(), s.focus);
    let page = format!("detail-{}", p.key());
    let spot = match s.evidence() {
        Evidence::Interface(_) => format!("mark-{f}"),
        Evidence::Performance(d) => match d.metrics.iter().position(|m| m.finding == Some(f)) {
            Some(i) => format!("metric-{i}"),
            None => return,
        },
        Evidence::Behavior => "lane-after".into(),
        Evidence::NoCapture(_) => "no-capture".into(),
        Evidence::Code => {
            if let Some(&(file, line, _)) = p.notes.iter().find(|n| n.2 == f) {
                let i = s.sel;
                s.diffs[i].scroll_to_line(file, LineRef::new(Side::New, line), tx);
            }
            "code".into()
        }
        Evidence::Checks | Evidence::Comments | Evidence::Results | Evidence::Artifacts(_) => return,
    };
    tx.scroll_center_unless_visible_in(page, spot);
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let dark = s.dark.unwrap_or(cx.system_dark());
    let t = theme(dark);
    let k = &s.kits[dark as usize];
    let (w, h) = cx.window_size();
    let cpu_boot = cx.renderer_kind().is_cpu() && cx.render_tier().is_none();
    s.observe_renderer(cx.env().scale, cpu_boot);
    cx.press_on_return();
    cx.focus_ring(2.0, 2.0, t.ring);
    let list_y = cx.window_layout_with("list", |r| r[1]).unwrap_or(0.0);
    s.list_top.set(cx.window_layout_with("list-rows", move |r| r[1] >= list_y).unwrap_or(true));
    let tall = |key| cx.layout_with(key, |r| r[3]).unwrap_or(0.0);
    s.note_scrolls.set(s.composing && tall("note/scroll/input") > tall("note/scroll") + 0.5);
    let small = w < 1100.0;
    let side_w = match (s.sidebar, small) {
        (false, _) => 8.0,
        (true, true) => SIDEBAR_NARROW,
        (true, false) => SIDEBAR,
    };
    let detail_w = w - side_w - 8.0;
    let pad = if small { 20.0 } else { PAD };
    let inner = (detail_w - pad * 2.0).min(((h - 360.0) * 2.0).clamp(1040.0, WIDE));

    // What is over the evidence takes about 330 points, and all of a capture has to be in sight.
    let whole = (h - 380.0).clamp(WHOLE_USUAL, WHOLE);
    s.room.set([inner, (h - 200.0).clamp(320.0, whole), whole]);
    s.ask_to_grow();
    if let Some(c) = s.zoomable().filter(|_| s.zoom == 1.0) {
        // In steps, so scrolling a long page doesn't draw the window again every frame.
        const STEPS: f32 = 48.0;
        let long = capture::tallest(c, s.room.get()[2]) > s.room.get()[2];
        let seen = long.then(|| cx.window_layout_with("compare", move |r| (((h * 0.5 - r[1]) / r[3].max(1.0)).clamp(0.0, 1.0) * STEPS).round() as u32)).flatten();
        s.seen.set(seen.map_or(0.5, |n| n as f32 / STEPS));
    }

    let panel = row()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(t.panel)
        .child(detail(s, &t, k, detail_w, inner));
    let framed = row().grow(1.0).min_w(0.0).h_full().radius(10.0).border(1.0, t.line).child(panel);
    let mut body = row().w_full().h_full().fill(t.ground).on_window_focus(|s: &mut App, on, tx| s.look(tx.window_visible(), !on));
    if s.sidebar {
        body = body.child(sidebar(s, &t, side_w, h));
    }
    body = body.child(row().key("panel").grow(1.0).min_w(0.0).h_full().py(8.0).pr(8.0).pl(if s.sidebar { 0.0 } else { 8.0 }).child(framed));
    if !s.composing || !s.listed() {
        // One on top of the other, so no notice covers the Undo of another.
        let (said, sent) = (toast(s, &t, inner), outbox(s, &t, inner));
        if said.is_some() || sent.is_some() {
            body = body.child(col().key("notices").pin(None, None, Some(8.0 + (detail_w - inner) / 2.0), Some(28.0)).items_end().gap(8.0).children(sent).children(said));
        }
    }
    if let Some(m) = s.menu {
        body = body.child(repos_menu(s, &t, m));
    }
    body.children(crate::keys::panel(s, &t)).children(crate::update_view::panel(s, &t))
}

/// Lists and tabs jump to the one whose name starts with what is typed. Here letters are the app's
/// shortcuts, wherever the focus is.
fn letters_are_shortcuts(list: El) -> El {
    list.on_key_preview(shortcut_letter)
}

/// The same for a list that decides what the page shows. A click leaves the focus in it, and then the
/// keys that move a page would open something else instead: the arrows are what walks it.
fn page_keys_are_the_page(list: El) -> El {
    list.on_key_preview(|s: &mut App, ev: &KeyEvent, tx: &mut Tx| turn_page(s, ev, tx) || shortcut_letter(s, ev, tx))
}

fn shortcut_letter(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let m = &ev.mods;
    let letter = matches!(&ev.key, Key::Text(t) if !t.trim().is_empty()) && !(m.ctrl || m.alt || m.cmd || m.logo);
    if letter {
        crate::on_key(s, ev, tx);
    }
    letter
}

/// A line of the sidebar that opens something: an icon, words, and what comes after them.
fn nav(t: &Theme, key: &str, d: &str, label: &str, after: El) -> El {
    row()
        .key(key.to_owned())
        .role("button")
        .label(label.to_owned())
        .focusable(true)
        .w_full()
        .h(30.0)
        .px(10.0)
        .gap(9.0)
        .items_center()
        .radius(7.0)
        .hover_fill(t.hover)
        .press_fill(t.active)
        .child(icon(d, 16.0, t.text_2))
        .child(text(label.to_owned()).font(MEDIUM).color(t.text_2).truncate().min_w(0.0).grow(1.0))
        .child(after)
}

const DOWN: &str = "M4.500 6.500 8 10l3.500-3.500";
const RIGHT: &str = "M6.500 4.500 10 8l-3.500 3.500";

/// Everything there is to decide, in sight at once, and what waits folded under it.
fn sidebar(s: &App, t: &Theme, w: f32, h: f32) -> El {
    let small = w < SIDEBAR;
    let waiting = s.count(Some(Group::Waiting));
    // The logo: before in outline, after raised and solid. Whole pixels at this size.
    let logo = el()
        .size(16.0, 16.0)
        .child(el().absolute(1.0, 6.0).size(6.0, 9.0).radius(2.0).border(1.4, t.text))
        .child(el().absolute(8.0, 1.0).size(6.0, 9.0).radius(2.0).fill(t.text));
    let brand = row()
        .w_full()
        .h(if small { 46.0 } else { 52.0 })
        .pl(18.0)
        .pr(10.0)
        .gap(9.0)
        .items_center()
        .child(logo)
        .child(text("Twoup").font(MEDIUM.tracking(-0.1)).color(t.text).grow(1.0))
        .child(side_button(s, t));
    let open = s.menu == Some(Menu::Repos);
    let repos = nav(t, "repos", "M3.500 3h9v10h-9zM3.500 10.500h9M6 3v7.500", s.repo.unwrap_or("All repositories"), icon(DOWN, 14.0, t.text_3)).has_popup(rune::HasPopup::Menu).expanded(open).on_press(show_repos);
    let (decide, _) = s.list_split();
    let head = row()
        .w_full()
        .px(18.0)
        .pt(if small { 12.0 } else { 18.0 })
        .pb(4.0)
        .gap(7.0)
        .child(text("To decide").role("heading").level(2).font(SMALL_MEDIUM).color(t.text_2).single_line())
        .children((!s.github.connecting).then(|| text(s.shown(Some(Group::Decide), s.repo).to_string()).font(SMALL).color(t.text_3)));
    let rows = if decide == 0 {
        col().w_full().px(18.0).pt(4.0).child(text(if s.github.connecting { "Reading GitHub" } else { "Nothing here" }).font(BODY).color(t.text_3))
    } else {
        rows(s, t, "To decide", 0, decide, small, false)
    };
    col()
        .key("sidebar")
        .role("region")
        .label("Pull requests")
        .w(w)
        .h_full()
        .child(brand)
        .child(row().w_full().px(8.0).child(repos))
        .child(head)
        .child(el().grow(1.0).min_h(0.0).w_full().child(col().key("list").w_full().h_full().scroll(ScrollSpec::default()).child(rows)))
        .children(s.github_note().map(|said| {
            let stuck = s.github.trouble.is_some();
            let said = text(said).key("github-note").role("status").live_region(LiveRegion::Polite).font(if stuck { BODY } else { SMALL }).color(if stuck { t.text } else { t.text_2 }).wrap().w_full();
            under(t).child(col().w_full().gap(10.0).px(10.0).pt(10.0).pb(if stuck { 14.0 } else { 10.0 }).child(said).children(ways_out(s, t)))
        }))
        .children((waiting > 0 || s.waiting_open).then(|| waiting_part(s, t, s.shown(Some(Group::Waiting), s.repo), small, h)))
        .children(crate::update_view::notice(s, t))
        .child(foot(s, t))
}

/// A part under the list, with the line that sets it apart.
fn under(t: &Theme) -> El {
    col().w_full().px(8.0).child(el().w_full().h(1.0).fill(t.line))
}

fn side_button(s: &App, t: &Theme) -> El {
    let b = icon_button(t, "toggle-side", if s.sidebar { "Hide the sidebar ([)" } else { "Show the sidebar ([)" }, "M2.500 3.500h11v9h-11zM6.500 3.500v9").shortcut_hint("[").expanded(s.sidebar).on_press(toggle_sidebar);
    if s.sidebar { b.controls("sidebar") } else { b }
}

/// Where the list comes from, and what is about the whole window.
fn foot(s: &App, t: &Theme) -> El {
    let said = match &s.github.inbox {
        _ if s.samples => Some(if s.stories.is_empty() { "Sample data".to_owned() } else { "Includes sample data".into() }),
        Some(i) => Some(format!("GitHub: {}", i.login)),
        None => None,
    };
    let hide = s.github.examples.then(|| button(t, "hide-examples", "Hide", None, false).label("Hide the examples").on_press(|s: &mut App, tx: &mut Tx| see_examples(s, false, tx)));
    let keys = icon_button(t, "keys", "Shortcuts (?)", "M5.800 6.200a2.200 2.200 0 1 1 3.300 1.900c-.700.400-1.100.800-1.100 1.600M8 12v.100").shortcut_hint("?").on_press(crate::keys::show);
    let dark = t.dark;
    let theme = icon_button(t, "theme", if dark { "Switch to light theme" } else { "Switch to dark theme" }, "M8 2.500a5.500 5.500 0 1 0 0 11zM8 2.500a5.500 5.500 0 0 1 0 11").on_press(move |s: &mut App, tx: &mut Tx| {
        swap(tx);
        s.dark = Some(!dark);
        if let Some(Err(e)) = s.prefs.as_ref().map(|at| crate::inbox::keep_theme(at, !dark)) {
            s.problem = Some(format!("The theme will not be remembered: {e}"));
        }
    });
    let (label, d) = if s.notices.on() { ("Turn notifications off", BELL) } else { ("Turn notifications on", BELL_OFF) };
    let notify = icon_button(t, "notify", label, d).on_press(|s: &mut App, _: &mut Tx| s.toggle_notices());
    under(t).child(row().w_full().h(44.0).pl(10.0).pr(2.0).gap(2.0).items_center().child(text(said.unwrap_or_default()).key("source").font(SMALL).color(t.text_3).truncate().min_w(0.0).grow(1.0)).children(hide).child(keys).child(crate::update_view::button_for(t)).child(notify).child(theme))
}

/// Rows `from..from + count` of the list, drawn only where they are seen.
fn rows(s: &App, t: &Theme, title: &'static str, from: usize, count: usize, small: bool, waiting: bool) -> El {
    let (list_fp, _) = s.ensure_list_cache();
    let dark = t.dark;
    let scale = s.scale.get();
    let mut e = page_keys_are_the_page(col()).key(if waiting { "waiting-rows" } else { "list-rows" }).role("listbox").label(title);
    if holder(s) == if waiting { "waiting-list" } else { "list" } {
        // F6 lands on the open PR, not on the buttons over the list.
        e = e.landmark_entry();
    }
    e.w_full()
        .px(8.0)
        .pt(3.0)
        .pb(8.0)
        .gap(1.0)
        .growth(GrowthSpec::default())
        .focus_group()
        .focus_group_axis(FocusGroupAxis::Vertical)
        .on_focus_group_move(|s: &mut App, to: FocusGroupMove, tx: &mut Tx| {
            if let Some(i) = to.key.and_then(|k| s.visible().into_iter().find(|&i| k == format!("pr-{}", s.prs[i].key()))) {
                swap(tx);
                s.open(i);
            }
        })
        .virtual_rows(
            count,
            if small { ROW_NARROW } else { ROW },
            move |s: &App, idx| s.list_entry_key(from + idx).into(),
            move |s: &App, idx| {
                let t = theme(dark);
                let i = s.list_entry(from + idx);
                let p = s.prs[i];
                let on = s.sel == i;
                // The line over a row gives way to the fill of the open one, on both sides of it.
                let line = idx > 0 && !on && s.list_entry(from + idx - 1) != s.sel;
                let (age, said, repo) = (p.age(), summary(s, i), short_name(s, p.repo));
                let key = format!("pr-{}", p.key());
                let mark = mark(s, i);
                memo(&key, (dark, (on, line, small, s.mixed()), s.status[i] as u8, (age.as_str(), said.as_str(), repo, &mark), p.uid(), s.arrived.contains(&i), scale.to_bits()), || {
                    list_row(s, &t, i, repo, &said, mark.as_ref(), line, small)
                })
            },
        )
        .virtual_rows_version(list_fp ^ (u64::from(scale.to_bits()) << 1 | u64::from(small)))
        .virtual_row_set_pos(move |i| Some((i + 1, Some(count))))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    Repos,
}

fn show_repos(s: &mut App, tx: &mut Tx) {
    s.menu = Some(Menu::Repos);
    tx.motion(motion::SNAP);
    let on = s.repo.map_or("nav-all".into(), |r| format!("nav-{r}"));
    tx.focus_when_shown(on, tx.focus_visible());
}

/// Every repository, or only one.
fn repos_menu(s: &App, t: &Theme, _: Menu) -> El {
    let item = |key: &str, label: &'static str, r: Option<&'static str>| {
        let (on, n) = (s.repo == r, s.shown(Some(Group::Decide), r));
        menu_item(t, &format!("nav-{key}"), "menuitemradio", if on { Some(CHECK) } else { None }, label, Some(&n.to_string()))
            .label(format!("{label}, {n} to decide"))
            .checked(on)
            .on_press(move |s: &mut App, tx: &mut Tx| {
                s.menu = None;
                only(s, r, tx);
                tx.focus_when_shown("repos", tx.focus_visible());
            })
    };
    let items = std::iter::once(item("all", "All repositories", None)).chain(s.repos().into_iter().map(|r| item(r, r, Some(r))));
    menu(t, "repos-menu", "Repositories", 280.0, items.collect()).anchored_fit("repos", rune::Side::Bottom, Align::Start, 4.0).modal_tx(true, |s: &mut App, tx: &mut Tx| {
        s.menu = None;
        tx.motion(motion::SNAP);
        tx.focus_when_shown("repos", tx.focus_visible());
    })
}

/// Holds the list to a repository, or to none.
fn only(s: &mut App, repo: Option<&'static str>, tx: &mut Tx) {
    swap(tx);
    s.repo = repo;
    s.settle_selection();
}

/// What can be done about GitHub not answering. It says why right over this.
fn ways_out(s: &App, t: &Theme) -> Option<El> {
    let first = match s.github.trouble.as_ref()? {
        // It says when it goes on by itself, and asking before that is what it avoids.
        Trouble::Limited(_) => return None,
        Trouble::Missing => Some(button(t, "get-gh", "Get GitHub CLI", None, false).on_press(|s: &mut App, tx: &mut Tx| open_page(s, "https://cli.github.com", tx))),
        Trouble::SignedOut => Some(button(t, "copy-login", "Copy command", None, false).label("Copy command: gh auth login").on_press(|s: &mut App, tx: &mut Tx| {
            tx.copy("gh auth login");
            s.news = Some("Copied. Run it in a terminal, then come back".into());
        })),
        _ => None,
    };
    Some(row().w_full().flex_wrap().gaps(8.0, 8.0).children(first).child(again(s, t, "try-again", "Try again")))
}

/// Reads GitHub now instead of when its turn comes.
pub fn again(s: &App, t: &Theme, key: &str, label: &str) -> El {
    button(t, key, if s.trying() { "Trying" } else { label }, None, false).on_press(|s: &mut App, _: &mut Tx| s.try_again())
}

fn see_examples(s: &mut App, on: bool, tx: &mut Tx) {
    s.examples(on);
    hand_focus(tx, if s.listed() { open_row(s) } else { "examples".into() });
}

/// What is nobody's turn here yet: folded, but never out of sight.
fn waiting_part(s: &App, t: &Theme, n: usize, small: bool, h: f32) -> El {
    let open = s.waiting_open;
    let after = row().gap(8.0).items_center().children((n > 0).then(|| text(n.to_string()).font(SMALL).color(t.text_3).single_line().a11y_hidden())).child(keycap(t, "W", false).a11y_hidden());
    let head = nav(t, "waiting", if open { DOWN } else { RIGHT }, "Waiting", after)
        .label(if n > 0 { format!("Waiting, {n}") } else { "Waiting".into() })
        .help("Checks running, drafts, requests on their way, what you postponed, and what was merged or closed on GitHub in the last day")
        .expanded(open)
        .shortcut_hint("W")
        .on_press(toggle_waiting);
    let (from, count) = s.list_split();
    // Also folded, the one being read stays in sight.
    let rows = (count > 0).then(|| {
        let all = 11.0 + count as f32 * (if small { ROW_NARROW } else { ROW } + 1.0);
        col().key("waiting-list").w_full().h(all.min(WAITING).min(h * 0.32)).scroll(ScrollSpec::default()).child(rows(s, t, "Waiting", from, count, small, true))
    });
    col().w_full().child(under(t).child(row().w_full().py(4.0).child(head))).children(rows)
}

/// Without the owner, unless another open repository in the list has the same name.
pub(crate) fn short_name(s: &App, repo: &'static str) -> &'static str {
    let name = |r: &'static str| r.rsplit('/').next().unwrap_or(r);
    if s.prs.iter().zip(&s.status).any(|(p, &st)| st != Status::Merged && p.repo != repo && name(p.repo) == name(repo)) { repo } else { name(repo) }
}

pub fn ago(age: &str) -> String {
    if age == "now" { "just now".into() } else { format!("{age} ago") }
}

/// Why a PR waits, or nothing if it doesn't.
fn waits(s: &App, i: usize) -> Option<String> {
    if let Some(t) = s.ended(i).filter(|_| s.outbox.of(i).is_none()) {
        return Some(if t.state == github::State::Merged { "Merged on GitHub" } else { "Closed on GitHub" }.into());
    }
    if let Some(until) = s.later.get(&i) {
        return Some(format!("Postponed, {}", flow::back_in(until.saturating_sub(crate::inbox::now()))));
    }
    if let Some(o) = s.outbox.of(i) {
        return Some(if o.stage == Stage::Waiting { "Decided. You can still undo it".into() } else { "On its way to GitHub".into() });
    }
    let who = s.worker(i);
    if s.unread(i) {
        return Some("New commits, request still unread".into());
    }
    if let Some(told) = s.told(i).filter(|_| s.status[i] == Status::Agent).and_then(|t| t.short(who)) {
        return Some(told);
    }
    (s.status[i] == Status::Agent).then(|| if s.prs[i].added.is_some() { format!("Waiting for {who}") } else { format!("{who} is working on it") })
}

/// What the list says about a PR: why it waits, or why it needs you. One reason, the most pressing.
fn summary(s: &App, i: usize) -> String {
    let p = s.prs[i];
    if let Some(why) = waits(s, i) {
        return why;
    }
    if let Some(f) = s.outbox.returned.get(&i) {
        return format!("{}. {}", f.what, github::brief(&f.why));
    }
    if let Some(f) = p.findings.first() {
        return f.title.into();
    }
    let mut v = s.since(i);
    v.truncate(1);
    // "Checks pass now. Checks pass." says it twice.
    let first = v.first().and_then(|n| n.split(' ').next()).unwrap_or_default().to_owned();
    v.extend(flow::why(p, &s.failed(i), s.touched(i).and_then(|t| changes(&t))).into_iter().filter(|f| first.is_empty() || !f.contains(&first)));
    flow::sentence(&v)
}

/// What a zone is called: in its label, and in a sentence.
fn zone_names(z: Zone) -> (&'static str, &'static str) {
    match z {
        Zone::Auth => ("Auth", "auth"),
        Zone::Database => ("Database", "database"),
        Zone::Payments => ("Payments", "payments"),
        Zone::Infra => ("Infra", "infrastructure"),
    }
}

/// The first delicate file of a PR, by its name alone, and how many more of that zone there are.
fn changes(t: &Touched) -> Option<String> {
    let first = t.zones.first()?;
    let name = first.files.first()?.rsplit('/').next()?;
    Some(match first.count - 1 {
        0 => format!("Changes {name}"),
        n => format!("Changes {name} and {n} more"),
    })
}

/// What the row of a PR says about its files: the label, and the same for a screen reader. Nothing
/// when all were read and none is delicate, which is not the same as being safe.
pub(crate) fn mark(s: &App, i: usize) -> Option<(String, String)> {
    // One that GitHub doesn't list says it on its page alone.
    s.on_github(i)?;
    let t = s.touched(i)?;
    if let Some(first) = t.zones.first() {
        let label = match t.zones.len() - 1 {
            0 => zone_names(first.zone).0.to_owned(),
            n => format!("{} +{n}", zone_names(first.zone).0),
        };
        let all: Vec<&str> = t.zones.iter().map(|t| zone_names(t.zone).1).collect();
        return Some((label, format!("touches {}", listed(&all))));
    }
    let said = match t.reading {
        Reading::All => return None,
        Reading::Part { read, of } => format!("{read} of {of} files"),
        Reading::Renamed => "Renames not checked".into(),
        Reading::Unread => "Files not read".into(),
    };
    let spoken = match t.reading {
        Reading::Part { .. } => format!("only {said} checked"),
        _ => said.to_lowercase(),
    };
    Some((said, spoken))
}

/// "a", "a and b" or "a, b and c".
fn listed(v: &[&str]) -> String {
    match v {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => v.concat(),
    }
}

/// What the page of the open PR says about its files, one line each.
fn delicate(s: &App) -> Vec<String> {
    let Some(t) = s.touched(s.sel) else { return Vec::new() };
    let mut v: Vec<String> = t
        .zones
        .iter()
        .map(|z| {
            let more = z.count as usize - z.files.len();
            let mut names: Vec<&str> = z.files.iter().map(String::as_str).collect();
            let rest = format!("{more} more");
            if more > 0 {
                names.push(&rest);
            }
            format!("Touches {}: {}", zone_names(z.zone).1, listed(&names))
        })
        .collect();
    const ALL: &str = "auth, database, payments and infrastructure";
    match t.reading {
        Reading::All => {}
        Reading::Part { read, of } => v.push(format!("Only {read} of {of} files were checked for {ALL}")),
        Reading::Unread => v.push(format!("The files could not be checked for {ALL}")),
        // Opening it reads the old paths, so there is nothing to say until that fails.
        Reading::Renamed if s.github.details.get(&s.sel).is_some_and(|d| d.trouble.is_some()) => v.push("The old paths of renamed files were not checked".into()),
        Reading::Renamed => {}
    }
    v
}

/// Where it is, what it is and why it needs you, with a glimpse of the change if there are captures.
#[allow(clippy::too_many_arguments)]
fn list_row(s: &App, t: &Theme, i: usize, repo: &'static str, said: &str, mark: Option<&(String, String)>, line: bool, small: bool) -> El {
    let p = s.prs[i];
    let on = s.sel == i;
    let waits = s.group(i) == Some(Group::Waiting);
    // Said on each row only when it could be taken for real work: alone, the foot says it.
    let sample = s.mixed() && s.sample(i);
    let quiet = |x: String| text(x).font(MONO).color(t.text_3).single_line().a11y_hidden();
    let tag = |key: &str, said: &str| text(said.to_owned()).key(format!("{key}-{}", p.key())).font(SMALL).color(t.text_2).single_line().px(5.0).radius(4.0).border(1.0, t.line).a11y_hidden();
    let zone = mark.map(|(label, spoken)| {
        let e = tag("zone", label);
        // Only a zone needs saying where it comes from. The others already say what was not looked at.
        if spoken.starts_with("touches") { e.help("Found by file path. A pull request without this label can still touch auth, data, payments or infrastructure.") } else { e }
    });
    let spoken = mark.map(|(_, spoken)| format!("{spoken}, ")).unwrap_or_default();
    let mut e = col()
        .key(format!("pr-{}", p.key()))
        .role("option")
        .label(format!("#{} {}. {said}", p.id, p.title))
        .description(format!("{}{}, {spoken}{} #{}, {}", if sample { "Sample, " } else { "" }, if waits { "Waiting" } else { "To decide" }, p.repo, p.id, ago(&p.age())))
        .checked(on)
        .focusable(true)
        .focus_selected(on)
        .w_full()
        .h(if small { ROW_NARROW } else { ROW })
        .px(10.0)
        .pt(if small { 7.0 } else { 9.0 })
        .radius(8.0)
        .hover_fill(if on { t.active } else { t.hover })
        .press_fill(t.active)
        // A decided PR leaves toward the decision, and Undo brings it back the same way. One from
        // an agent drops into the place the list opens for it.
        .transition(Transition {
            insertion: if s.arrived.contains(&i) { Transition::offset(0.0, -14.0) } else { Transition::offset(20.0, 0.0) }.combined(Transition::opacity()).insertion,
            ..Transition::offset(20.0, 0.0).combined(Transition::opacity())
        })
        .transition_motion(motion::SETTLE, motion::SNAP_EXIT)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.color_motion(Spring::NONE);
            // Pressing the open one again must not close what is being written or read.
            if s.sel != i {
                s.open(i);
            }
        })
        .children(line.then(|| el().pin(Some(10.0), Some(-1.0), Some(10.0), None).h(1.0).fill(t.line).a11y_hidden()))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                // The number is what a pull request is looked for by: first, and whole. The name of
                // the repository gives way.
                .child(text(format!("#{}", p.id)).key(format!("id-{}", p.key())).font(NUMBER).color(t.text).single_line().a11y_hidden())
                .child(quiet(repo.into()).truncate().min_w(0.0).grow(1.0))
                .children(sample.then(|| tag("sample", "Sample")))
                .children(zone)
                .child(text(p.age()).font(SMALL).color(t.text_3).single_line().a11y_hidden()),
        )
        .child(
            row().w_full().mt(2.0).gap(10.0).child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(3.0)
                    .child(text(p.title).font(MEDIUM).color(if waits && !on { t.text_2 } else { t.text }).truncate().w_full())
                    .child(row().w_full().gap(6.0).items_center().child(tone(t, s.tone(i), 14.0)).child(text(said.to_owned()).font(SMALL).color(t.text_2).truncate().min_w(0.0).grow(1.0))),
            )
            .children(if waits || small { None } else { evidence::thumb(s, t, i) }),
        );
    if on {
        e = e.fill(t.active);
    }
    e
}

/// Nothing is open: what is left, and the way to it.
fn empty(s: &App, t: &Theme) -> El {
    let page = |title: &str, said: String| {
        let open = (!s.sidebar).then(|| row().key("top-bar").pin(Some(8.0), Some(7.0), None, None).child(side_button(s, t)));
        col()
            .role("main")
            .children(open)
            .label(title.to_owned())
            .grow(1.0)
            .h_full()
            .center()
            .min_w(0.0)
            .px(24.0)
            .gap(6.0)
            .child(text(title.to_owned()).role("heading").level(1).font(TITLE).color(t.text))
            .child(text(said).key("empty-said").font(BODY).color(t.text_2).wrap().align(Align::Center).max_w(520.0))
            .child(el().h(10.0))
    };
    if s.github.connecting {
        return page("Reading GitHub", "Your open pull requests are on their way.".into());
    }
    let (elsewhere, waiting, any_elsewhere) = (s.shown(Some(Group::Decide), None), s.count(Some(Group::Waiting)), s.shown(None, None));
    // Samples are not counted among real PRs, but the way to them stays.
    if let Some(r) = s.repo.filter(|_| elsewhere > 0 || (waiting == 0 && s.count_in(None, None) > 0)) {
        let said = if any_elsewhere == 0 {
            "Only samples are left in other repositories.".to_owned()
        } else if elsewhere == 1 {
            "1 pull request is waiting for you in other repositories.".to_owned()
        } else if elsewhere > 1 {
            format!("{elsewhere} pull requests are waiting for you in other repositories.")
        } else if any_elsewhere == 1 {
            "1 pull request is waiting in another repository.".to_owned()
        } else {
            format!("{any_elsewhere} pull requests are waiting in other repositories.")
        };
        return page(&format!("Nothing to decide in {}", short_name(s, r)), said).child(button(t, "show-all", "Show every repository", None, true).on_press(|s: &mut App, tx: &mut Tx| {
            only(s, None, tx);
            hand_focus(tx, open_row(s));
        }));
    }
    if waiting > 0 {
        let said = match s.shown(Some(Group::Waiting), s.repo) {
            0 => "Only samples are waiting.".to_owned(),
            1 => "1 pull request is waiting for something else.".to_owned(),
            n => format!("{n} pull requests are waiting for something else."),
        };
        return page("Nothing to decide", said).child(button(t, "show-waiting", "Show waiting", Some("W"), false).on_press(|s: &mut App, tx: &mut Tx| {
            toggle_waiting(s, tx);
            hand_focus(tx, open_row(s));
        }));
    }
    let Some(i) = &s.github.inbox else { return page("Nothing to decide", "New pull requests show up here.".into()) };
    let said = format!("Pull requests you open on GitHub as {}, and the ones waiting for your review, show up here.", i.login);
    // Whoever has looked at one before knows how this goes.
    let new = s.known.is_empty() && s.stories.is_empty();
    let guide = || {
        button(t, "copy-guide", "Copy guide for agents", None, false).help("What to paste into AGENTS.md or CLAUDE.md, so your agent sends a before and after").on_press(|s: &mut App, tx: &mut Tx| {
            tx.copy(crate::cli::GUIDE);
            s.news = Some("Copied. Paste it into AGENTS.md or CLAUDE.md".into());
        })
    };
    let ways = row()
        .flex_wrap()
        .justify_center()
        .gaps(8.0, 8.0)
        .children(new.then(|| button(t, "examples", "See examples", None, true).on_press(|s: &mut App, tx: &mut Tx| see_examples(s, true, tx))))
        .children(new.then(guide))
        // With trouble it is under the list, next to why.
        .children(s.github.trouble.is_none().then(|| again(s, t, "check-now", "Check now")));
    page("Nothing to decide", said).child(ways)
}

/// The state of the open PR in one sentence, and what changed since the last look.
fn headline(s: &App, t: &Theme, meta: El) -> El {
    let i = s.sel;
    let mut v = flow::facts(s.pr(), &s.failed(i));
    v.splice(0..0, waits(s, i));
    let since = s.since(i);
    let touched = delicate(s);
    col()
        .key("headline")
        .w_full()
        .gap(4.0)
        .child(
            row()
                .w_full()
                .flex_wrap()
                .items_center()
                .gaps(4.0, 18.0)
                .child(row().gap(9.0).max_w_full().child(el().pt(3.0).child(tone(t, s.tone(i), 16.0))).child(text(flow::sentence(&v)).font(LEAD).color(t.text).wrap().min_w(0.0).shrink()))
                .child(meta),
        )
        .children((!since.is_empty()).then(|| text(format!("Since you last looked: {}", flow::sentence(&since))).key("since").font(BODY).color(t.text_2).wrap().pl(25.0)))
        .children(touched.into_iter().enumerate().map(|(n, line)| text(line).key(format!("touched-{n}")).font(BODY).color(t.text_2).wrap_anywhere().w_full().pl(25.0)))
}

/// Warnings about security are never left behind a tab.
fn alarms(s: &App, t: &Theme) -> Option<El> {
    const MOST: usize = 3;
    let all: Vec<_> = s.github.details.get(&s.sel)?.notes.iter().filter(|n| n.alarm).collect();
    if all.is_empty() {
        return None;
    }
    let mut e = col().key("alarms").role("group").label("Security").w_full().gap(6.0);
    for n in all.iter().take(MOST) {
        e = e.child(
            row()
                .w_full()
                .px(12.0)
                .py(9.0)
                .gap(10.0)
                .radius(8.0)
                .fill(t.red_soft)
                .child(text("Security").font(MEDIUM).color(t.red).single_line())
                .child(text(format!("{}: {}", n.who, n.said)).font(BODY).color(t.text).wrap().grow(1.0).min_w(0.0))
                .children((!n.place.is_empty()).then(|| text(n.place.clone()).font(MONO.lh(19.0)).color(t.text_2).truncate().max_w(240.0))),
        );
    }
    let more = all.len().saturating_sub(MOST);
    Some(e.children((more > 0).then(|| text(format!("{more} more under Comments")).font(SMALL).color(t.text_2).pl(12.0))))
}

/// Another PR takes the place of the last one: nearly whole from its first frame.
fn arrive() -> Transition {
    Transition { insertion: Effect::opacity(0.7), ..Transition::opacity() }
}

/// The last decision didn't get through: why, until there is another one.
fn came_back(t: &Theme, f: &Failure) -> El {
    row()
        .key("came-back")
        .role("group")
        .label("Your last decision")
        .w_full()
        .px(12.0)
        .py(9.0)
        .gap(10.0)
        .radius(8.0)
        .fill(t.red_soft)
        .child(text(f.what.clone()).font(MEDIUM).color(t.red).single_line())
        .child(text(f.why.clone()).font(BODY).color(t.text).wrap().grow(1.0).min_w(0.0))
}

/// What is on its way to GitHub, one card each, the last one at the bottom.
fn outbox(s: &App, t: &Theme, room: f32) -> Option<El> {
    if s.outbox.orders.is_empty() {
        return None;
    }
    let mut e = col().key("outbox").role("group").label("On its way to GitHub").items_end().gap(8.0).on_hover_change(|s: &mut App, over, _| s.outbox.held = over);
    // The letter does nothing while a request is being written, and an earlier Undo goes first.
    let z = s.outbox.last_waiting().filter(|_| !s.composing && s.undo.is_none());
    for o in &s.outbox.orders {
        let id = o.id();
        let mut card = row().key(format!("order-{id}")).min_h(38.0).pl(14.0).pr(5.0).py(4.0).gap(6.0).items_center().radius(10.0).fill(t.popover).border(1.0, t.line_strong);
        card = card.shadow(8.0, 24.0, rune::Color::BLACK.alpha(if t.dark { 0.5 } else { 0.12 })).max_w(room.min(460.0));
        // Only the words are read out, once for each step. The seconds would never let it finish.
        // One that came back says the rest on its page, and a long reason would cover it.
        let said = if matches!(o.stage, Stage::Failed(_)) { github::brief(&o.say()) } else { o.say() };
        let said = text(said).key("order-said").role("status").live_region(LiveRegion::Polite).font(MEDIUM).color(t.text).wrap().min_w(0.0).shrink();
        card = match &o.stage {
            Stage::Waiting => {
                let left = if s.outbox.paused { "paused".into() } else { format!("in {} s", o.seconds()) };
                let undo = button(t, &format!("undo-{id}"), "Undo", Some("Z").filter(|_| z == Some(id)), false).label(format!("Undo. {}", o.say()));
                card.child(said).child(text(left).key("order-left").font(MEDIUM).color(t.text_2).single_line().w(52.0).a11y_hidden()).child(undo.on_press(move |s: &mut App, tx: &mut Tx| recall(s, id, tx)))
            }
            Stage::Sending => card.pr(14.0).child(said),
            Stage::Sent(_) => card.child(icon(CHECK, 16.0, t.green)).child(said.pr(8.0)).child(icon_button(t, &format!("close-{id}"), "Dismiss", CROSS).on_press(move |s: &mut App, tx: &mut Tx| close_card(s, id, false, tx))),
            Stage::Failed(_) => card
                .child(icon("M5 5l6 6M11 5l-6 6", 16.0, t.red))
                .child(said.pr(8.0))
                .children(s.group(o.at).filter(|_| s.sel != o.at || !s.listed()).map(|_| button(t, &format!("show-{id}"), "Show", None, false).label(format!("Show #{}", s.prs[o.at].id)).on_press(move |s: &mut App, tx: &mut Tx| close_card(s, id, true, tx))))
                .child(icon_button(t, &format!("close-{id}"), "Dismiss", CROSS).on_press(move |s: &mut App, tx: &mut Tx| close_card(s, id, false, tx))),
        };
        e = e.child(card.transition(Transition::offset(0.0, 12.0).combined(Transition::opacity())).transition_motion(motion::SETTLE, motion::SNAP_EXIT));
    }
    Some(e)
}

fn detail(s: &App, t: &Theme, k: &Kit, w: f32, inner: f32) -> El {
    if !s.listed() {
        return empty(s, t);
    }
    let p = s.pr();
    let st = s.status[s.sel];
    let age = p.age();
    let mut page = col()
        .key(format!("page-{}", p.key()))
        .w(inner)
        .pt(20.0)
        .pb(if s.composing { 28.0 } else { 72.0 })
        .child(text(p.title).key("page-title").role("heading").level(1).font(TITLE).color(t.text).wrap_anywhere())
        .child(headline(s, t, memo("detail-meta", (t.dark, p.uid(), age.as_str(), s.github.version), || meta(s, t))).mt(6.0))
        .children(s.outbox.returned.get(&s.sel).map(|f| came_back(t, f).mt(16.0)))
        .children(alarms(s, t).map(|e| e.mt(16.0)));
    // Whoever opened it wrote the description, so it doesn't pass for the person's request.
    let described = p.github.filter(|g| p.prompt.is_empty() && !g.body.is_empty());
    let asked = !p.prompt.is_empty() || !s.asked[s.sel].is_empty();
    // The page is a before and after from its first lines: what was asked, against what came back.
    // Only what an agent wrote down is the request. What the person asked for later is not.
    let told = !p.prompt.is_empty();
    let mut from = request::panel(s, t, told);
    let cut = !told && request::body(s).is_some_and(|b| lines(b, inner) > LINES);
    let some = asked || described.is_some() || from.is_some();
    let two_up = inner >= TWO_UP && some && !p.findings.is_empty();
    let head = |said: &'static str| two_up.then(|| text(said).role("heading").level(2).font(SMALL).color(t.text_3).mb(6.0));
    let solves = s.github.details.get(&s.sel).and_then(|d| d.request.as_ref()).is_some_and(|r| !r.issues.is_empty());
    let mut request = col().key("asked").gap(12.0);
    if !told {
        // The person's words go before the ones of whoever did the work.
        request = request.children(from.take());
    }
    if let Some(g) = described {
        request = request.child(
            col().w_full().gap(4.0).child(text("Description").role("heading").level(2).font(SMALL).color(t.text_3)).child(long(s, t, "description", if solves { 2 } else { LINES }, lines(&g.body, inner), cut, |lines| text(g.body.as_str()).font(BODY).color(t.text_2).wrap().max_lines(lines))),
        );
    }
    if cut && described.is_none() {
        request = request.child(row().child(more(s, t, "issue")));
    }
    if asked {
        request = request.child(memo("detail-ask", (t.dark, p.uid(), st as u8, &s.asked[s.sel], s.told(s.sel), two_up, (s.whole, inner.to_bits())), || col().w_full().children(head("Asked").filter(|_| described.is_none())).child(ask(s, t, if two_up { inner / 2.0 } else { inner }))));
    }
    if told {
        request = request.children(from);
    }
    let found = (!p.findings.is_empty()).then(|| memo("detail-findings", (t.dark, p.uid(), s.focus, two_up), || col().w_full().children(head("Got").map(|h| h.pl(10.0))).child(findings(s, t, two_up))));
    if two_up {
        page = page.child(row().w_full().mt(16.0).gap(24.0).child(request.grow(1.0).flex_basis(0.0).min_w(0.0)).child(col().key("got").grow(1.0).flex_basis(0.0).min_w(0.0).children(found)));
    } else {
        page = page.children(some.then(|| request.w_full().mt(14.0))).children(found.map(|f| f.mt(14.0)));
    }
    page = page.child(evidence_panel(s, t, k, inner).mt(18.0));

    let scroll = col()
        .key(format!("detail-{}", p.key()))
        .w_full()
        .h_full()
        .items_center()
        .transition(arrive())
        .transition_motion(Curve::tween(0.1, OUT), Anim::INSTANT)
        .scroll(ScrollSpec::default())
        .child(page);
    let mut e = col()
        .role("main")
        .label(p.title)
        .w(w)
        .h_full()
        .child(top_bar(s, t, inner))
        .child(el().grow(1.0).min_h(0.0).w_full().child(scroll));
    if s.composing {
        // Over the composer it would cover the words.
        e = e.children(outbox(s, t, inner).map(|o| row().w_full().justify_center().pb(10.0).child(row().w(inner).justify_end().child(o))));
        e = e.child(composer(s, t, k, inner));
    }
    e
}

fn toast(s: &App, t: &Theme, room: f32) -> Option<El> {
    let said = s.problem.as_ref().or(s.news.as_ref()).or(s.undo.as_ref().filter(|_| s.notice).map(|u| &u.said)).or(s.updates.said.as_ref())?;
    let undo = (s.problem.is_none() && s.news.is_none() && s.notice && s.undo.is_some()).then(|| button(t, "undo", "Undo", Some("Z"), false).on_press(undo));
    Some(
        row().key("toast").role("status").live_region(LiveRegion::Polite).on_hover_change(|s: &mut App, over, _| s.held = over).transition(Transition::offset(0.0, 12.0).combined(Transition::opacity())).transition_motion(motion::SETTLE, motion::SNAP_EXIT).child(
            row()
                .h(38.0)
                .pl(14.0)
                .pr(5.0)
                .gap(6.0)
                .items_center()
                .radius(10.0)
                .fill(t.popover)
                .border(1.0, t.line_strong)
                .shadow(8.0, 24.0, rune::Color::BLACK.alpha(if t.dark { 0.5 } else { 0.12 }))
                .max_w(room)
                .child(text(said.clone()).font(MEDIUM).color(t.text).truncate().min_w(0.0).shrink().pr(8.0))
                .children(undo)
                .child(icon_button(t, "dismiss", "Dismiss", CROSS).on_press(dismiss)),
        ),
    )
}

/// Lined up with the page under it, however wide the window is.
fn top_bar(s: &App, t: &Theme, inner: f32) -> El {
    // With the sidebar away, what brings it back goes before everything else.
    let open = (!s.sidebar).then(|| side_button(s, t));
    row().key("top-bar").w_full().h(43.0).justify_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line).child(row().h_full().w(inner).gap(8.0).items_center().children(open).child(actions(s, t, inner).grow(1.0).min_w(0.0)))
}

fn actions(s: &App, t: &Theme, inner: f32) -> El {
    let p = s.pr();
    let mut e = row()
        .h_full()
        .gap(8.0)
        .items_center()
        // The question needs the room in a small window, and the number says enough.
        .children((!s.confirming || inner >= 640.0).then(|| swaps(text(p.repo).key("repo").font(MONO_BODY).color(t.text_2).truncate().min_w(0.0).shrink())))
        .children((!s.confirming || inner >= 640.0).then(|| swaps(icon("M6.500 4.500 10 8l-3.500 3.500", 12.0, t.text_3).key("repo-arrow"))))
        .child(text(format!("#{}", p.id)).key("number").font(MONO_BODY).color(t.text))
        .child(el().grow(1.0));
    let n = p.findings.len();
    if s.confirming {
        let there = s.on_github(s.sel).is_some();
        let yours = s.yes(s.sel) != Ok(crate::outbox::Yes::Approve);
        let (verb, key) = if yours { ("Merge", "M") } else { ("Approve", "A") };
        let (short, whole) = if there {
            crate::outbox::question(verb, &s.doubts, p.id)
        } else {
            let q = format!("Merge with {} open?", if n == 1 { "this finding".to_owned() } else { format!("{n} findings") });
            (q.clone(), q)
        };
        e = e
            .child(text(short).label(whole.clone()).help(whole).key("merge-question").role("alert").font(MEDIUM).color(t.text).pr(4.0).transition(Transition::offset(8.0, 0.0).combined(Transition::opacity())).transition_motion(motion::SNAP, Anim::INSTANT))
            .child(button(t, "cancel-merge", "Cancel", Some("Esc"), false).on_press(cancel).transition_motion(motion::SNAP, Anim::INSTANT))
            .child(button(t, "merge", &if there && s.doubts.is_empty() { verb.to_owned() } else { format!("{verb} anyway") }, Some(key), true).on_press(merge).transition_motion(motion::SNAP, Anim::INSTANT));
        return e;
    }
    if matches!(s.group(s.sel), Some(Group::Decide)) {
        e = e.child(icon_button(t, "later", "Postpone until tomorrow (H)", "M8 1.700A6.300 6.300 0 1 1 8 14.300A6.300 6.300 0 1 1 8 1.700ZM8 4.500V8l2.500 1.500").shortcut_hint("H").on_press(postpone));
    }
    // A sample an agent works on has nothing to take back or to give anyone.
    let answered = s.status[s.sel] == Status::Agent && p.added.is_some();
    let (first, other) = s.steps();
    let there = s.on_github(s.sel).is_some() && first != Step::Open && other != Some(Step::Open);
    e.children(there.then(|| icon_button(t, "open-there", "Open on GitHub (O)", "M6.500 3.500h-3v9h9v-3M9 3h4v4M13 3 7.500 8.500").shortcut_hint("O").on_press(open_there)))
        .children(answered.then(|| button(t, "again", "Decide again", None, false).on_press(decide_again)))
        .children(other.map(|o| step(t, o, false)))
        .children((first != Step::Copy || !s.asked[s.sel].is_empty()).then(|| step(t, first, true)))
}

/// A way to go on from the open PR. The one offered first is the filled one.
fn step(t: &Theme, what: Step, first: bool) -> El {
    let b = |key, label, shortcut| button(t, key, label, shortcut, first).transition_motion(motion::SNAP, Anim::INSTANT);
    match what {
        Step::Approve => b("merge", "Approve", Some("A")).on_press(merge),
        Step::Merge => b("merge", "Merge", Some("M")).on_press(merge),
        Step::Request => b("request", "Request changes", Some("R")).on_press(compose),
        Step::Fix => b("request", "Ask for a fix", Some("R")).on_press(compose),
        Step::Open => b("open-there", "Open on GitHub", Some("O")).on_press(open_there),
        Step::Copy => b("copy", "Copy request", None).on_press(copy_request),
        Step::Undo => b("take-back", "Undo", None).on_press(|s: &mut App, tx: &mut Tx| {
            if let Some(id) = s.outbox.of(s.sel).map(|o| o.id()) {
                recall(s, id, tx);
            }
        }),
        Step::Resume => b("later", "Bring it back", Some("H")).on_press(postpone),
    }
}

fn meta(s: &App, t: &Theme) -> El {
    let p = s.pr();
    let d = s.diffs[s.sel].files();
    let small = |x: String| text(x).font(SMALL).color(t.text_2).single_line();
    let mut e = row().flex_wrap().gap(16.0).max_w_full().min_w(0.0).items_center().child(small(format!("{}, {}", p.agent, ago(&p.age()))));
    if let Some(g) = p.github.filter(|g| !g.base.is_empty()) {
        e = e.child(text(format!("into {}", g.base)).font(SMALL).color(t.text_2).truncate().help_when_truncated(g.base.as_str()).max_w(260.0));
    }
    if let Some(r) = s.story(s.sel).map(|p| p.revision).filter(|r| *r > 1) {
        e = e.child(small(format!("Revision {r}")));
    }
    let (a, r) = s.lines(s.sel);
    if !d.is_empty() || p.github.is_some() {
        e = e.child(row().gap(6.0).child(small(format!("+{a}"))).child(small(format!("−{r}"))));
    }
    e
}

/// About how many lines some words take: each line they came with, and the ones it folds into.
fn lines(words: &str, w: f32) -> usize {
    let wide = |c: char| matches!(c, '\u{1100}'..='\u{115f}' | '\u{2e80}'..='\u{ffdc}' | '\u{1f300}'..);
    let one = |l: &str| l.chars().map(|c| if wide(c) { 13.2 } else { 6.6 }).sum::<f32>() / w.min(760.0);
    words.lines().map(|l| (one(l).ceil() as usize).max(1)).sum()
}

/// How many lines of somebody else's words are shown at first, so they never push the evidence out of sight.
pub const LINES: usize = 4;

/// Words held to `hold` lines. `cut` when others above them are held too: one button shows everything.
fn long(s: &App, t: &Theme, key: &str, hold: usize, lines: usize, cut: bool, words: impl FnOnce(usize) -> El) -> El {
    let e = col().w_full().max_w(760.0).gap(6.0).items_start().child(words(if lines > hold && !s.whole { hold } else { usize::MAX }));
    e.children((cut || lines > hold).then(|| more(s, t, key)))
}

fn more(s: &App, t: &Theme, key: &str) -> El {
    let label = if s.whole { "Show less" } else { "Show all" };
    button(t, &format!("{key}-more"), label, None, false).expanded(s.whole).on_press(|s: &mut App, _: &mut Tx| s.whole = !s.whole)
}

/// The request in the person's words, with the part that was missed marked.
fn ask(s: &App, t: &Theme, w: f32) -> El {
    let p = s.pr();
    let (mut full, mut spans) = (String::new(), Vec::new());
    for (part, met) in p.prompt {
        let from = full.len();
        full.push_str(part);
        if !met {
            spans.push(Span::new(from, full.len()).color(t.text).underline(t.red));
        }
    }
    let mut e = col().w_full().gap(8.0);
    if !full.is_empty() {
        e = e.child(long(s, t, "request", LINES, lines(&full, w), false, |lines| rich(full, spans).font(LEAD).color(t.text_2).max_lines(lines)));
    }
    if s.status[s.sel] == Status::Agent {
        for a in &s.asked[s.sel] {
            e = e.child(
                row()
                    .gap(10.0)
                    .pl(12.0)
                    .border_sides([0.0, 0.0, 0.0, 2.0], t.line_strong)
                    .child(text("You asked").font(BODY).color(t.text_3))
                    .child(text(a.clone()).font(BODY).color(t.text).wrap().shrink()),
            );
        }
        if let Some(told) = s.told(s.sel).and_then(crate::wake::State::say) {
            e = e.child(text(told).key("told").role("status").live_region(LiveRegion::Polite).font(SMALL).color(t.text_2).wrap().max_w(760.0));
        }
    }
    e
}

fn findings(s: &App, t: &Theme, half: bool) -> El {
    // One highlight that moves to the finding pointed at, in step with its mark on the evidence.
    let total = s.pr().findings.len();
    let mut e = page_keys_are_the_page(col()).role("listbox").label("Findings").w_full().gap(FINDING_STEP - FINDING).focus_group().focus_group_axis(FocusGroupAxis::Vertical).on_focus_group_move(|s: &mut App, to: FocusGroupMove, tx: &mut Tx| point(s, to.index, tx)).child(
        el().key("finding-focus")
            .pin(Some(0.0), Some(s.focus as f32 * FINDING_STEP), Some(0.0), None)
            .h(FINDING)
            .radius(8.0)
            .fill(t.red_soft)
            .a11y_hidden(),
    );
    for (i, f) in s.pr().findings.iter().enumerate() {
        let on = s.focus == i;
        let r = row()
            .key(format!("finding-{i}"))
            .role("option")
            .label(f.title)
            .description(f.place)
            .position_in_set(i + 1, total)
            .checked(on)
            .focusable(true)
            .focus_selected(on)
            .w_full()
            .h(FINDING)
            .px(10.0)
            .gap(10.0)
            .items_center()
            .radius(8.0)
            .hover_fill(if on { t.red.alpha(0.0) } else { t.hover })
            .on_press(move |s: &mut App, tx: &mut Tx| point(s, i, tx))
            .child(evidence::pin(t, i, on))
            .child(text(f.title).font(MEDIUM).color(t.text).truncate().help_when_truncated(f.title).min_w(0.0).grow(1.0))
            // Where it is gives way before what it is.
            .child(text(f.place).font(MONO).color(if on { t.text_2 } else { t.text_3 }).truncate().max_w(if half { 140.0 } else { 220.0 }).a11y_hidden());
        e = e.child(r);
    }
    e
}

fn evidence_panel(s: &App, t: &Theme, k: &Kit, w: f32) -> El {
    let p = s.pr();
    let mut tabs = letters_are_shortcuts(row()).role("tablist").label("Evidence").focus_group().focus_group_axis(FocusGroupAxis::Horizontal).gap(6.0).items_center();
    for (at, i) in s.tabs().into_iter().enumerate() {
        let ev = &p.evidence[i];
        let n = p.findings.iter().filter(|f| f.evidence == i).count();
        let on = s.tab == i && !s.shut;
        let e = tab(t, &format!("tabs-{}", p.key()), format!("tab-{i}"), ev.name(), on, Some(n)).shortcut_hint((at + 1).to_string()).on_press(move |s: &mut App| s.flip_tab(i));
        tabs = tabs.child(if on { e.controls("evidence-body") } else { e });
    }
    // In a small window the controls keep to icons, so the evidence starts on the next line.
    let narrow = w < 700.0;
    let mut tools = row().gap(8.0).items_center();
    if let Some(c) = s.zoomable() {
        if matches!(c, Capture::Shots(_)) && capture::tallest(c, s.room.get()[2]) > s.room.get()[2] && capture::has_before(c) && !capture::marks(c).is_empty() {
            // On a long page the change can be far below.
            tools = tools.child(button(t, "next-change", "Next change", Some("N"), false).on_press(next_change));
        }
        tools = tools.child(swaps(zoom_control(s, t)));
    }
    if let Evidence::Interface(c) = s.evidence()
        && capture::has_before(c)
        && !s.broken(1)
        && !s.shut
    {
        let group = format!("mode-{}", p.key());
        tools = tools.child(swaps(
            switch(t)
                .key("mode")
                .child(option(t, &group, "mode-slide", "Slider", narrow.then_some(SLIDER), !s.side_by_side).on_press(|s: &mut App, tx: &mut Tx| {
                    tx.motion(motion::SNAP);
                    s.side_by_side = false;
                }))
                .child(option(t, &group, "mode-sides", "Side by side", narrow.then_some(SIDES), s.side_by_side).on_press(|s: &mut App, tx: &mut Tx| {
                    tx.motion(motion::SNAP);
                    s.side_by_side = true;
                })),
        ));
    }
    let tabs = row().w_full().flex_wrap().gap(8.0).justify_between().items_center().child(tabs).children(published::note(s, t)).child(tools);
    if s.shut {
        return tabs;
    }
    let body = match p.evidence[s.tab] {
        Evidence::Artifacts(g) => published::panel(s, t, g, w),
        Evidence::Interface(c) => evidence::interface(s, t, c, w),
        Evidence::NoCapture(f) => evidence::no_capture(t, f),
        Evidence::Performance(d) => evidence::performance(s, t, d, w),
        Evidence::Behavior => evidence::behavior(s, t, w),
        Evidence::Code => code_there(s, t, k, w).unwrap_or_else(|| code(s, t, k, w)),
        Evidence::Checks => checks(s, t),
        Evidence::Comments => notes(s, t),
        Evidence::Results => results(t, s, w),
    };
    col().w_full().gap(12.0).child(tabs).child(
        col().key("evidence-body").role("tabpanel").labelled_by(format!("tab-{}", s.tab)).w_full().child(swaps(col().key(format!("evidence-{}", s.tab)).w_full().child(body))),
    ).children(published::sent(s, t))
}

fn zoom_control(s: &App, t: &Theme) -> El {
    // One with nowhere to go stays where it is and keeps the focus, only fainter.
    let step = |key: &str, label: &str, d: &str, by: i32| {
        icon_button(t, key, label, d).size(26.0, 26.0).opacity(if s.next_zoom(by).is_some() { 1.0 } else { 0.4 }).on_press(move |s: &mut App, tx: &mut Tx| zoom(s, by, tx))
    };
    row()
        .key("zoom")
        .role("group")
        .label("Zoom")
        .h(28.0)
        .items_center()
        .radius(8.0)
        .fill(t.raised)
        .border(1.0, t.line)
        .child(step("zoom-out", "Zoom out (−)", "M4 8h8", -1))
        .child(
            pressable(row())
                .key("zoom-fit")
                .role("button")
                .label(format!("Zoom {}. Fit the capture", zoom_label(s.zoom)))
                .help("Fit the capture (0)")
                .focusable(true)
                .size(36.0, 26.0)
                .center()
                .radius(6.0)
                .hover_fill(t.active)
                .on_press(|s: &mut App, tx: &mut Tx| zoom(s, 0, tx))
                .child(text(zoom_label(s.zoom)).font(SMALL_MEDIUM).color(if s.zoom > 1.0 { t.text } else { t.text_2 }).single_line()),
        )
        .child(step("zoom-in", "Zoom in (+)", "M8 4v8M4 8h8", 1))
}

/// Every check, the failed ones first.
fn checks(s: &App, t: &Theme) -> El {
    let p = s.pr();
    let d = s.github.details.get(&s.sel);
    let there = d.iter().flat_map(|d| &d.checks).map(|c| {
        let said = match c.passed {
            Some(true) => "passed",
            Some(false) => "failed",
            None => "running",
        };
        (c.name.as_str(), said, c.passed, c.url.as_deref())
    });
    let mut all: Vec<_> = p.checks.iter().map(|&(name, said, ok)| (name, said, Some(ok), None)).chain(there).collect();
    all.sort_by_key(|c| match c.2 {
        Some(false) => 0,
        None => 1,
        Some(true) => 2,
    });
    let old = !all.is_empty() && d.zip(p.github).is_some_and(|(d, g)| d.checked != g.head_sha);
    let said = match d {
        _ if old => Some("These are the checks before the last push".to_owned()),
        _ if !all.is_empty() => None,
        None => Some("Reading the checks from GitHub".into()),
        Some(d) => Some(match &d.trouble {
            Some(why) => format!("The checks aren't here. {}", why.say()),
            None => "GitHub didn't say which checks there are".into(),
        }),
    };
    let missed = match d.map(|d| d.missed) {
        _ if old => None,
        Some(Missed::Unread) => Some("Twoup couldn't read all the checks that fail. Look for the rest on GitHub".to_owned()),
        Some(Missed::Replaced) => Some("GitHub still counts a check that failed before and was run again. None fails in its last run".into()),
        _ => None,
    };
    let said = missed.or(said);
    let stuck = said.is_some() && d.is_some_and(|d| retry(d.trouble.as_ref()));
    let mut e = col().w_full().children(said.map(|w| text(w).key("checks-note").role("status").live_region(LiveRegion::Polite).font(BODY).color(t.text_2).wrap().pb(10.0)));
    e = e.children(stuck.then(|| row().mb(10.0).child(again(s, t, "checks-again", "Try again"))));
    for (name, said, passed, url) in all {
        let mark = match passed {
            Some(true) => icon(CHECK, 16.0, t.green),
            Some(false) => icon("M5 5l6 6M11 5l-6 6", 16.0, t.red),
            None => icon("M8 5v3l2 1.500", 16.0, t.text_3),
        };
        // The names say what failed. Why is a page away.
        let why = p.github.filter(|_| passed == Some(false)).map(|g| {
            let to = url.map_or_else(|| format!("{}/checks", g.url), str::to_owned);
            button(t, &format!("why-{name}"), "See why", None, false).label(format!("See why {name} failed")).my(-4.0).on_press(move |s: &mut App, tx: &mut Tx| {
                if to.starts_with(github::SITE) {
                    open_page(s, &to, tx);
                }
            })
        });
        e = e.child(
            row()
                .w_full()
                .min_h(36.0)
                .py(8.0)
                .gap(10.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
                .child(el().pt(1.500).child(mark))
                .child(text(name.to_owned()).font(BODY).color(t.text).wrap().grow(1.0).min_w(0.0))
                .child(text(said).font(BODY).color(if passed == Some(false) { t.red } else { t.text_2 }).single_line())
                .children(why),
        );
    }
    e
}

/// What people and bots wrote about it on GitHub, newest first.
fn notes(s: &App, t: &Theme) -> El {
    const MOST: usize = 8;
    let (all, unseen) = s.github.details.get(&s.sel).map_or((&[][..], Unseen::Nothing), |d| (&d.notes, d.unseen));
    let mut e = col().w_full();
    // The page sends people here for the warnings it has no room for.
    let shown: Vec<_> = all.iter().enumerate().filter(|(i, n)| *i < MOST || n.alarm).map(|(_, n)| n).collect();
    let more = all.len() - shown.len() + if let Unseen::Older(n) = unseen { n } else { 0 };
    for n in shown {
        e = e.child(
            row()
                .w_full()
                .min_h(38.0)
                .py(9.0)
                .gap(10.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
                .child(text(n.who.clone()).font(BODY).color(t.text_2).truncate().w(150.0))
                .child(text(n.said.clone()).font(BODY).color(t.text).wrap().grow(1.0).min_w(0.0))
                .children((!n.place.is_empty()).then(|| text(n.place.clone()).font(MONO.lh(19.0)).color(t.text_3).truncate().max_w(240.0))),
        );
    }
    e = e.children((more > 0).then(|| text(format!("{more} more on GitHub")).font(SMALL).color(t.text_3).pt(10.0)));
    let unread = match unseen {
        Unseen::Nothing => None,
        // A warning among those would not be on this page.
        Unseen::Older(n) => Some(format!("Twoup didn't read {n} of them, so look there for security warnings")),
        Unseen::Newest => Some("Twoup couldn't read the newest comments. Look for them on GitHub".into()),
    };
    e.children(unread.map(|said| text(said).key("notes-unseen").font(BODY).color(t.text_2).wrap().pt(4.0)))
}

/// Whether asking again may help.
fn retry(why: Option<&Trouble>) -> bool {
    why.is_some_and(|w| !matches!(w, Trouble::Limited(_)))
}

/// The code of a PR on GitHub, or why it isn't here.
fn code_there(s: &App, t: &Theme, k: &Kit, w: f32) -> Option<El> {
    let g = s.pr().github?;
    let d = s.github.details.get(&s.sel);
    let trouble = d.and_then(|d| d.trouble.as_ref());
    let files = s.diffs[s.sel].files().len();
    let head = d.and_then(|d| d.head.as_deref());
    let said = match (head, trouble) {
        (None, None) => Some("Reading the code from GitHub".to_owned()),
        (None, Some(why)) => Some(format!("The code isn't here. {}", why.say())),
        (Some(h), why) if h != g.head_sha => Some(format!("This is the code before the last push. {}", why.map_or("Reading the new one".into(), |w| w.say()))),
        (Some(_), Some(why)) => Some(format!("This may be out of date. {}", why.say())),
        _ if g.files as usize > files => Some(format!("{files} of {} files. The rest are on GitHub", g.files)),
        _ if files == 0 => Some("No files changed".into()),
        _ => None,
    };
    let said = said.map(|w| text(w).key("code-note").role("status").live_region(LiveRegion::Polite).font(BODY).color(t.text_2).wrap());
    let said = said.into_iter().chain(retry(trouble).then(|| again(s, t, "code-again", "Try again")));
    let new = s.reread.as_ref().filter(|_| files > 0).map(|r| new_code(t, r));
    Some(if files == 0 {
        col().key("code").w_full().h(150.0).px(16.0).gap(12.0).center().radius(9.0).fill(t.raised).border(1.0, t.line).children(said)
    } else {
        col().w_full().gap(10.0).children(said).children(new).child(code(s, t, k, w))
    })
}

/// What is new in the code since the last look at it, and the way to see only that.
fn new_code(t: &Theme, r: &Reread) -> El {
    let mut v = Vec::new();
    v.extend((r.added > 0).then(|| format!("{} added", count(r.added, "line"))));
    v.extend((r.removed > 0).then(|| if r.added > 0 { format!("{} removed", r.removed) } else { format!("{} removed", count(r.removed, "line")) }));
    let mut said = if v.is_empty() { "No line is new since you last looked at the code.".to_owned() } else { format!("New since you last looked at the code: {}.", v.join(", ")) };
    if r.gone > 0 {
        said.push_str(&format!(" {} you saw {} gone.", count(r.gone, "change"), if r.gone == 1 { "is" } else { "are" }));
    }
    let way = (!v.is_empty()).then(|| {
        button(t, "code-new", if r.only { "Show all the code" } else { "Show only what's new" }, Some("L"), false).on_press(|s: &mut App| {
            s.toggle_new_code();
        })
    });
    row()
        .w_full()
        .flex_wrap()
        .items_center()
        .gaps(8.0, 14.0)
        .child(text(said).key("code-since").role("status").live_region(LiveRegion::Polite).font(BODY).color(t.text_2).wrap().min_w(0.0).shrink())
        .children(way)
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn code(s: &App, t: &Theme, k: &Kit, w: f32) -> El {
    let t2 = *t;
    let there = || s.code().files().iter().map(|f| f.hunks.iter().map(|h| h.lines.len() + 1).sum::<usize>() + 3).sum();
    let lines: usize = if s.pr().github.is_some() { there() } else { s.pr().code.iter().map(|(_, a, b)| a.lines().count().max(b.lines().count()) + 5).sum() };
    let h = (lines as f32 * 21.0 + s.pr().notes.len() as f32 * 44.0).clamp(150.0, s.room.get()[1].max(460.0));
    let only = s.reread.as_ref().is_some_and(|r| r.only);
    let mut diff = DiffView::new(App::code, App::code_mut).key(format!("diff-{}{}", s.pr().key(), if only { "-new" } else { "" }));
    if only {
        // What is folded away may well be changed, only not since the last look.
        diff = diff.labels(|l| match l {
            DiffLabel::UnchangedLines(n) | DiffLabel::UnmodifiedLines(n) => Some(format!("{} with nothing new", count(n as usize, "line"))),
            DiffLabel::UnchangedLinesBefore { count: n, header } => Some(format!("{} with nothing new, then {header}", count(n as usize, "line"))),
            _ => None,
        });
    }
    let diff = diff
    .annotation(move |s: &App, a: &Annotation| {
        let i: usize = a.id.parse().unwrap_or(0);
        let f = &s.pr().findings[i];
        row()
            .w_full()
            .h(40.0)
            .px(12.0)
            .gap(10.0)
            .items_center()
            .fill(t2.red_soft)
            .child(evidence::pin(&t2, i, true))
            .child(text(f.title).font(MEDIUM).color(t2.text).truncate())
    })
    .build(s, k);
    el().key("code").w(w).h(h).clip_rounded(9.0).child(diff).child(el().absolute(0.0, 0.0).size(w, h).radius(9.0).border(1.0, t.line_strong))
}

fn results(t: &Theme, s: &App, w: f32) -> El {
    let p = s.pr();
    let ask_w = (w * 0.27).min(240.0);
    let mut e = col().w_full();
    for (met, asked, got, place) in p.results {
        let (d, c, said) = match met {
            Met::Yes => (CHECK, t.green, "Done"),
            Met::No => ("M5 5l6 6M11 5l-6 6", t.red, "Missed"),
            Met::Extra => ("M8 4.500v7M4.500 8h7", t.red, "Not asked for"),
        };
        e = e.child(
            row()
                .w_full()
                .min_h(38.0)
                .py(9.0)
                .gap(10.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
                // Nothing else in the row says how it went.
                .child(el().role("image").label(said).pt(1.500).child(icon(d, 16.0, c)))
                .child(text(*asked).font(BODY).color(if *met == Met::Extra { t.text_3 } else { t.text_2 }).wrap().w(ask_w))
                .child(text(*got).font(BODY).color(t.text).wrap().grow(1.0).min_w(0.0))
                .child(text(*place).font(MONO.lh(19.0)).color(t.text_3).align(Align::End).single_line()),
        );
    }
    e.child(
        row()
            .w_full()
            .pt(10.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
            .child(text(p.undo).font(SMALL).color(t.text_3)),
    )
}

fn composer(s: &App, t: &Theme, k: &Kit, w: f32) -> El {
    let p = s.pr();
    let mut c = col().w(w).gap(2.0);
    for (i, f) in p.findings.iter().enumerate() {
        let on = s.include.get(i).copied().unwrap_or(false);
        let mut box_ = el().size(16.0, 16.0).radius(5.0).center();
        box_ = if on { box_.fill(t.button).child(icon(CHECK, 16.0, t.on_button).key("tick").transition(Transition::scale(0.6).allow_small_scale()).transition_motion(Curve::tween(0.14, OUT), Curve::tween(0.1, OUT))) } else { box_.border(1.2, t.text_3) };
        c = c.child(
            row()
                .key(format!("include-{i}"))
                .role("checkbox")
                .checked(on)
                .label(f.request)
                .focusable(true)
                .w_full()
                .min_h(32.0)
                .py(6.0)
                .gap(10.0)
                .items_center()
                .on_press(move |s: &mut App| {
                    if let Some(b) = s.include.get_mut(i) {
                        *b = !*b;
                    }
                })
                .child(box_)
                .child(text(f.request).font(BODY).color(if on { t.text } else { t.text_3 }).wrap().shrink()),
        );
    }
    let send = button(t, "send", "Send", Some(if cfg!(target_os = "macos") { "⌘ ↵" } else { "Ctrl ↵" }), true);
    let send = if s.can_send() { send.on_press(send_it) } else { send.disabled(true).opacity(0.4) };
    // Where it goes, before it goes.
    let who = if s.story(s.sel).is_some() { p.agent } else { "Your agent" };
    let login = s.github.inbox.as_ref().map_or("you", |i| &i.login);
    let goes = if s.asks_there() { format!("Goes to GitHub as a review by {login}, 10 s after you send it") } else { format!("{who} gets it in its T3 Code thread, or with twoup reply. It is not on GitHub") };
    let reads = (p.added.is_some() && s.problem.is_none()).then(|| text(goes).key("send-where").font(SMALL).color(t.text_2).wrap().min_w(0.0).shrink());
    // The notice would be under the composer.
    let said = s.news.as_ref().filter(|_| s.problem.is_none()).map(|n| text(n.clone()).key("send-news").role("status").live_region(LiveRegion::Polite).font(BODY).color(t.text).wrap());
    let field = TextArea::new(&s.note)
        .plain()
        .auto_grow(1, 6)
        .width(None)
        .label("Add your own words")
        .placeholder(if p.findings.is_empty() { "What should change?" } else { "Add anything else" })
        .return_inserts_newline(true)
        .on_edit(|s: &mut App| &mut s.note)
        .on_submit(send_it)
        .build(k);
    c = c
        .child(el().key("note").w_full().mt(8.0).radius(8.0).fill(t.panel).border(1.0, t.line_strong).focus_within_ring(2.0, 0.0, t.ring).child(field))
        .child(
            row()
                .w_full()
                .mt(8.0)
                .gap(8.0)
                .items_center()
                .child(col().grow(1.0).min_w(0.0).gap(2.0).children(said).children(reads).children(s.problem.as_ref().map(|p| text(p.clone()).key("send-problem").role("alert").font(BODY).color(t.red).truncate())))
                .child(button(t, "cancel", "Cancel", Some("Esc"), false).on_press(cancel))
                .child(send),
        );
    col()
        .key("composer")
        // Before the field hears it: one Escape closes, not two.
        .on_key_preview(|s: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key == Key::Escape {
                cancel(s, tx);
            } else if ev.key == Key::Enter && ev.mods.cmd {
                // From the ticks and the buttons too, not only from the field.
                send_it(s, tx);
            } else {
                return false;
            }
            true
        })
        .w_full()
        .items_center()
        .py(14.0)
        .fill(t.raised)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line_strong)
        // A solid sheet from the bottom edge and back into it.
        .transition(Transition::move_edge(Edge::Bottom).fade_last(0.01))
        .transition_motion(motion::GLIDE, motion::SNAP)
        .child(c)
}
