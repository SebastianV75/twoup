use super::*;
use rune::{Env, Runtime};
use rune::a11y::{Action, ActionData};

type Rt = Runtime<App>;

fn start_at(size: (f32, f32)) -> Rt {
    let mut rt = Runtime::new(App::new(), view::view, size, Env::new(true, 1.0));
    rt.on_key = Some(on_key);
    settle(&mut rt);
    rt
}

fn start() -> Rt {
    start_at((1440.0, 900.0))
}

fn settle(rt: &mut Rt) {
    for _ in 0..90 {
        rt.frame(1.0 / 60.0);
    }
}

fn press(rt: &mut Rt, k: &str) {
    rt.key(KeyEvent::from(Key::Text(k.into())));
    settle(rt);
}

fn click(rt: &mut Rt, key: &str) {
    rt.click(key);
    settle(rt);
}

fn rect(rt: &Rt, key: &str) -> [f32; 4] {
    rt.presented(key).unwrap_or_else(|| panic!("{key} is not on screen")).0
}

fn id(rt: &Rt) -> u32 {
    rt.state.pr().id
}

#[test]
fn keys_walk_the_list_in_the_order_it_is_drawn() {
    let mut rt = start();
    press(&mut rt, "w");
    let mut seen = vec![id(&rt)];
    for _ in 0..PRS.len() {
        press(&mut rt, "j");
        if seen.last() != Some(&id(&rt)) {
            seen.push(id(&rt));
        }
    }
    assert_eq!(seen.len(), PRS.len());
    let ys: Vec<f32> = seen.iter().map(|i| rect(&rt, &format!("pr-{i}"))[1]).collect();
    assert!(ys.is_sorted(), "{ys:?}");
    press(&mut rt, "k");
    assert_eq!(id(&rt), seen[seen.len() - 2]);
}

#[test]
fn every_finding_points_somewhere_visible() {
    for (i, p) in PRS.iter().enumerate() {
        for (f, finding) in p.findings.iter().enumerate() {
            let mut s = App::new();
            s.open(i);
            s.point(f);
            assert_eq!((s.focus, s.tab), (f, finding.evidence));
            if let Evidence::Interface(c) = s.evidence() {
                let m = capture::marks(c).iter().find(|m| m.spot == Spot::Finding(f)).expect("a mark on the capture");
                assert!(s.split <= m.rect[0] / capture::W, "#{} finding {f} is behind the before side", p.id);
            }
        }
        for &(file, line, f) in p.notes {
            assert!(f < p.findings.len() && file < p.code.len());
            assert!((line as usize) <= p.code[file].2.lines().count(), "#{} note is past the end of the file", p.id);
        }
    }
}

#[test]
fn clicking_a_finding_moves_the_focus_to_its_evidence() {
    let mut rt = start();
    click(&mut rt, "pr-317");
    click(&mut rt, "finding-1");
    assert_eq!(rt.state.focus, 1);
    assert!(matches!(rt.state.evidence(), Evidence::Code));
    press(&mut rt, "n");
    assert!(matches!(rt.state.evidence(), Evidence::Performance(_)));
}

#[test]
fn the_divider_follows_the_pointer() {
    let mut rt = start();
    let [x, y, w, h] = rect(&rt, "compare");
    rt.pointer_down(x + w * 0.5, y + h * 0.5);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x + w * 0.2, y + h * 0.5);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(x + w * 0.2, y + h * 0.5);
    settle(&mut rt);
    assert!((rt.state.split - 0.2).abs() < 0.01, "{}", rt.state.split);
}

#[test]
fn merging_with_findings_asks_first_and_can_be_undone() {
    let mut rt = start();
    press(&mut rt, "m");
    assert!(rt.state.confirming);
    assert_eq!(rt.state.count(None), PRS.len());
    press(&mut rt, "m");
    assert_eq!(rt.state.count(None), PRS.len() - 1);
    assert_ne!(id(&rt), 482);
    press(&mut rt, "z");
    assert_eq!((id(&rt), rt.state.count(None)), (482, PRS.len()));
}

#[test]
fn a_ready_pr_merges_at_once() {
    let mut rt = start();
    click(&mut rt, "pr-322");
    click(&mut rt, "merge");
    assert_eq!(rt.state.status[4], Status::Merged);
}

#[test]
fn a_request_carries_only_what_was_ticked() {
    let mut rt = start();
    press(&mut rt, "r");
    assert!(rt.state.composing);
    // Letters go to the note now, not to the shortcuts.
    press(&mut rt, "m");
    assert!(!rt.state.confirming);
    click(&mut rt, "include-1");
    rt.state.note = TextEdit::new("Add a test.");
    click(&mut rt, "send");
    assert_eq!(rt.state.status[0], Status::Agent);
    assert_eq!(rt.state.asked[0], [PRS[0].findings[0].request, "Add a test."]);
}

#[test]
fn an_empty_request_cannot_be_sent() {
    let mut s = App::new();
    s.open(4);
    s.composing = true;
    s.send();
    assert_eq!(s.status[4], Status::Ready);
}

#[test]
fn clearing_the_inbox_leaves_a_calm_window() {
    let mut rt = start();
    for i in 0..PRS.len() {
        rt.state.status[i] = Status::Ready;
    }
    for _ in 0..PRS.len() {
        press(&mut rt, "m");
    }
    assert_eq!(rt.state.count(None), 0);
    for k in ["j", "k", "n", "r", "m"] {
        press(&mut rt, k);
    }
    assert!(!rt.state.composing);
    press(&mut rt, "z");
    assert_eq!(rt.state.count(None), 1);
}

#[test]
fn everything_fits_the_smallest_window() {
    let (w, h) = (960.0, 600.0);
    let mut rt = start_at((w, h));
    for (i, p) in PRS.iter().enumerate() {
        rt.update(|s, _| s.open(i));
        for tab in 0..p.evidence.len() {
            rt.update(|s, _| s.show(tab));
            settle(&mut rt);
            for key in ["request", "merge", "compare", "sides", "chart", &format!("tab-{tab}")] {
                if let Some(([x, _, ew, _], _)) = rt.presented(key) {
                    assert!(x >= 0.0 && x + ew <= w, "{key} leaves the window on #{}", p.id);
                }
            }
        }
    }
    rt.state.open(0);
    press(&mut rt, "r");
    let [_, y, _, sh] = rect(&rt, "send");
    assert!(y + sh <= h);
}

#[test]
fn the_evidence_is_the_largest_thing_in_the_window() {
    // All of the capture without scrolling in the window it opens with, and most of it in the smallest.
    let [_, y, _, h] = rect(&start(), "compare");
    assert!(y < 330.0 && y + h <= 900.0, "{y} {h}");
    let mut rt = start_at((960.0, 600.0));
    let y = rect(&rt, "compare")[1];
    assert!(y < 360.0, "{y}");
    press(&mut rt, "r");
    assert!(rect(&rt, "mark-0")[1] < rect(&rt, "composer")[1], "the spot is under the composer");
}

#[test]
fn the_sidebar_toggle_always_does_something() {
    for size in [(1440.0, 900.0), (960.0, 600.0)] {
        let mut rt = start_at(size);
        for shown in [false, true] {
            press(&mut rt, "[");
            assert_eq!(rt.presented("list-rows").is_some(), shown);
            assert!(rt.presented("toggle-side").is_some(), "what brings it back is always there");
        }
        // The keyboard stays on the button, wherever it is drawn.
        tab_to(&mut rt, "toggle-side");
        for shown in [false, true] {
            rt.key(KeyEvent::from(Key::Enter));
            settle(&mut rt);
            assert_eq!((rt.state.sidebar, focused(&rt)), (shown, "toggle-side".into()));
        }
    }
}

/// A folder of its own for a test, removed at the end.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("twoup-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    fn add(&self, more: &[&str]) -> Result<String, String> {
        cli::add(&strings(&[&["--repo", "acme/shop", "--pr", "7", "--title", "Bigger button"], more].concat()), &self.0)
    }

    fn reply(&self) -> (i32, String) {
        // As the command does it, which also notes that the agent has it.
        let mut out = Vec::new();
        let code = cli::hand_over(&strings(&["--repo", "acme/shop", "--pr", "7"]), &self.0, &mut out).unwrap();
        (code, String::from_utf8(out).unwrap().trim_end().to_owned())
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn page(w: u32, h: u32, boxes: &[[u32; 4]]) -> shoot::Pixels {
    let mut rgba = vec![255; (w * h * 4) as usize];
    for &[x, y, bw, bh] in boxes {
        for yy in y..y + bh {
            for xx in x..x + bw {
                let i = ((yy * w + xx) * 4) as usize;
                rgba[i..i + 3].fill(30);
            }
        }
    }
    shoot::Pixels { size: [w, h], rgba }
}

#[test]
fn comparing_finds_each_part_that_changed() {
    let a = page(400, 300, &[[10, 10, 40, 20]]);
    assert!(shoot::changed(&a, &a, 1.0).is_empty());
    let b = page(400, 300, &[[10, 10, 40, 20], [200, 100, 80, 40], [20, 250, 16, 16]]);
    assert_eq!(shoot::changed(&a, &b, 1.0), [[200.0, 96.0, 80.0, 48.0], [16.0, 248.0, 24.0, 24.0]]);
    // A page that grew changed where it grew.
    let c = page(400, 400, &[[10, 10, 40, 20], [100, 340, 50, 30]]);
    assert_eq!(shoot::changed(&a, &c, 1.0).len(), 1);
}

#[test]
fn comparing_finds_what_is_gone_from_the_end_of_the_page() {
    let top = [10, 10, 40, 20];
    // Shorter, narrower and both: the part is where it was before, outside the new page.
    let tall = page(400, 600, &[top, [96, 448, 200, 80]]);
    assert_eq!(shoot::changed(&tall, &page(400, 300, &[top]), 1.0), [[96.0, 448.0, 200.0, 80.0]]);
    let wide = page(600, 300, &[top, [448, 96, 80, 120]]);
    assert_eq!(shoot::changed(&wide, &page(400, 300, &[top]), 1.0), [[448.0, 96.0, 80.0, 120.0]]);
    let corner = page(600, 600, &[top, [448, 448, 80, 80]]);
    assert_eq!(shoot::changed(&corner, &page(400, 300, &[top]), 1.0), [[448.0, 448.0, 80.0, 80.0]]);
    // One side shorter and the other longer.
    assert_eq!(shoot::changed(&tall, &page(600, 300, &[top]), 1.0), [[96.0, 448.0, 200.0, 80.0]]);
    // Cut through the middle of a block, and a plain band that was the end of the page.
    assert_eq!(shoot::changed(&tall, &page(400, 480, &[top, [96, 448, 200, 32]]), 1.0), [[96.0, 480.0, 200.0, 48.0]]);
    assert_eq!(shoot::changed(&page(400, 600, &[top, [0, 520, 400, 80]]), &page(400, 300, &[top]), 1.0), [[0.0, 520.0, 400.0, 80.0]]);
}

#[test]
fn what_is_gone_and_what_changed_in_the_page_that_is_left_both_get_a_mark() {
    // Five large blocks are gone, and a small button that is still there changed.
    let blocks: Vec<[u32; 4]> = (0..5).map(|i| [48, 400 + i * 120, 300, 60]).collect();
    let button = [16, 16, 80, 32];
    let marks = shoot::changed(&page(400, 1000, &[&blocks[..], &[button]].concat()), &page(400, 300, &[]), 1.0);
    assert_eq!((marks.len(), marks[0]), (5, [16.0, 16.0, 80.0, 32.0]), "{marks:?}");
    assert!(marks[1..].iter().all(|m| m[1] >= 300.0), "{marks:?}");
    // Six changes in what is left, all larger than the part that is gone.
    let left: Vec<[u32; 4]> = (0..6).map(|i| [16, 16 + i * 80, 200 + i * 8, 40]).collect();
    let marks = shoot::changed(&page(400, 800, &[&left[..], &[[160, 640, 40, 40]]].concat()), &page(400, 500, &[]), 1.0);
    assert_eq!((marks.len(), marks[4]), (5, [160.0, 640.0, 40.0, 40.0]), "{marks:?}");
    assert!(marks[..4].iter().all(|m| m[1] < 500.0), "{marks:?}");
}

/// A page of `rows` lines of text, each one different. A line is 40 pixels high.
fn written(rows: &[u32]) -> shoot::Pixels {
    let word = |i: usize, line: u32, x: u32| [x, i as u32 * 40 + 12 + (x / 24 + line) % 7, 6 + (line * 7 + x) % 11, 9];
    let boxes: Vec<[u32; 4]> = rows.iter().enumerate().filter(|(_, line)| **line > 0).flat_map(|(i, &line)| (1..12).map(move |k| word(i, line * k, 24 * k))).collect();
    page(400, rows.len() as u32 * 40, &boxes)
}

#[test]
fn what_only_moved_is_not_a_change() {
    let within = |marks: &[[f32; 4]], top: f32, end: f32| !marks.is_empty() && marks.iter().all(|m| m[1] >= top - 8.0 && m[1] + m[3] <= end + 8.0);
    let old = written(&[1, 2, 3, 4, 5, 6, 7, 8]);
    // A new line pushes the rest down: in a page that grows, and in a window that does not.
    let marks = shoot::changed(&old, &written(&[1, 2, 9, 3, 4, 5, 6, 7, 8]), 1.0);
    assert!(within(&marks, 80.0, 120.0), "{marks:?}");
    let marks = shoot::changed(&old, &written(&[1, 2, 9, 3, 4, 5, 6, 7]), 1.0);
    assert!(within(&marks, 80.0, 120.0), "{marks:?}");
    // A line that is gone leaves a mark where it was, as wide as it.
    let marks = shoot::changed(&old, &written(&[1, 2, 4, 5, 6, 7, 8]), 1.0);
    assert!(within(&marks, 80.0, 88.0) && marks[0][0] < 40.0 && marks[0][2] < 320.0, "{marks:?}");
    // More space, or less, is a change too.
    let marks = shoot::changed(&old, &written(&[1, 2, 0, 3, 4, 5, 6, 7, 8]), 1.0);
    assert!(within(&marks, 80.0, 120.0), "{marks:?}");
    let marks = shoot::changed(&written(&[1, 2, 0, 3, 4, 5, 6, 7, 8]), &old, 1.0);
    assert!(within(&marks, 80.0, 88.0), "{marks:?}");
    // Out of a window that keeps its height, and what comes in at the bottom is blank.
    let marks = shoot::changed(&written(&[1, 2, 9, 3, 4, 5, 0, 0]), &written(&[1, 2, 3, 4, 5, 0, 0, 0]), 1.0);
    assert!(within(&marks, 80.0, 88.0), "{marks:?}");
    // The same on a dark page, and next to a sidebar that stayed.
    let more = written(&[1, 2, 9, 3, 4, 5, 6, 7, 8]);
    let dark = |p: &shoot::Pixels| shoot::Pixels { size: p.size, rgba: p.rgba.as_chunks::<4>().0.iter().flat_map(|p| [255 - p[0], 255 - p[1], 255 - p[2], 255]).collect() };
    let marks = shoot::changed(&dark(&old), &dark(&more), 1.0);
    assert!(within(&marks, 80.0, 120.0), "{marks:?}");
    let aside = |p: &shoot::Pixels| {
        let (menu, [w, h]) = (written(&[21, 22, 23, 24, 25, 26, 27, 28, 0]), p.size);
        let line = |p: &shoot::Pixels, y: u32| p.rgba[(y * w * 4) as usize..((y + 1) * w * 4) as usize].to_vec();
        shoot::Pixels { size: [w * 2, h], rgba: (0..h).flat_map(|y| [line(&menu, y), line(p, y)].concat()).collect() }
    };
    let marks = shoot::changed(&aside(&old), &aside(&more), 1.0);
    assert!(within(&marks, 80.0, 120.0) && marks.iter().all(|m| m[0] >= 400.0), "{marks:?}");
    // What moved and also changed is still found.
    let marks = shoot::changed(&old, &written(&[1, 9, 2, 3, 4, 5, 10, 7, 8]), 1.0);
    assert_eq!(marks.len(), 2, "{marks:?}");
    assert!(marks.iter().any(|m| m[1] >= 32.0 && m[1] < 80.0) && marks.iter().any(|m| m[1] >= 232.0 && m[1] < 280.0), "{marks:?}");
}

#[test]
fn a_mark_is_only_sent_where_it_can_go() {
    let dir = Dir::new("mark-gone");
    let save = |name: &str, h: u32, boxes: &[[u32; 4]]| {
        let p = dir.0.join(name);
        std::fs::write(&p, rune::encode_png_rgba8(400, h, &page(400, h, boxes).rgba).unwrap()).unwrap();
        p.to_str().unwrap().to_owned()
    };
    let short = save("short.png", 300, &[]);
    let add = |before: &str, mark: &str| dir.add(&["--before", before, "--after", &short, "--mark", mark]).unwrap();
    // All that changed is past the end of the new page.
    let said = add(&save("gone.png", 600, &[[96, 448, 200, 80]]), "10,10,20,20,Total");
    assert!(said.contains("nothing changed at the mark \"Total\"") && said.contains("Leave the mark out.") && !said.contains("X,Y,W,H"), "{said}");
    // Something else changed too, and a block that was cut has a part that is still there.
    let both = save("both.png", 600, &[[96, 448, 200, 80], [200, 96, 80, 40], [16, 240, 80, 120]]);
    let said = add(&both, "350,10,20,20,Total");
    assert!(said.contains("What changed is at 16,240,80,60 and 200,96,80,40 (X,Y,W,H)"), "{said}");
    for place in ["16,240,80,60", "200,96,80,40"] {
        let said = add(&both, &format!("{place},Total"));
        assert!(!said.contains("Warning"), "{said}");
    }
}

#[test]
fn comparing_ignores_empty_space_gone_from_the_end_of_the_page() {
    let dark = |mut p: shoot::Pixels| {
        p.rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|px| px[..3].iter_mut().for_each(|v| *v = 255 - *v));
        p
    };
    let top = [10, 10, 40, 20];
    for size in [[400, 300], [300, 600], [300, 300]] {
        let (a, b) = (page(400, 600, &[top]), page(size[0], size[1], &[top]));
        assert!(shoot::changed(&a, &b, 1.0).is_empty(), "{size:?}");
        assert!(shoot::changed(&dark(a), &dark(b), 1.0).is_empty(), "dark {size:?}");
    }
    // A sidebar that reaches the end of the page is as empty as what is next to it.
    assert!(shoot::changed(&page(400, 600, &[[0, 0, 80, 600]]), &page(400, 300, &[[0, 0, 80, 300]]), 1.0).is_empty());
    // On a dark page, what was there is still found.
    let gone = dark(page(400, 600, &[top, [96, 448, 200, 80]]));
    assert_eq!(shoot::changed(&gone, &dark(page(400, 300, &[top])), 1.0), [[96.0, 448.0, 200.0, 80.0]]);
}

#[test]
fn what_is_gone_from_the_end_of_the_page_is_said_and_outlined_inside_the_picture() {
    let dir = Dir::new("gone");
    let save = |name: &str, w: u32, h: u32, boxes: &[[u32; 4]]| {
        let p = dir.0.join(name);
        std::fs::write(&p, rune::encode_png_rgba8(w, h, &page(w, h, boxes).rgba).unwrap()).unwrap();
        p.to_str().unwrap().to_owned()
    };
    let top = [16, 16, 80, 40];
    let short = save("short.png", 400, 300, &[top]);
    for (name, w, h, gone) in [("tall.png", 400, 600, [96, 448, 200, 80]), ("wide.png", 600, 300, [448, 96, 80, 120])] {
        let old = save(name, w, h, &[top, gone]);
        let said = dir.add(&["--before", &old, "--after", &short]).unwrap();
        assert!(said.contains("1 part changed.") && !said.contains("look the same"), "{said}");

        let mut rt = start();
        rt.state.root = dir.0.clone();
        rt.state.receive(inbox::load_all(&dir.0));
        settle(&mut rt);
        click(&mut rt, "pr-acme/shop-7");
        for sides in [false, true] {
            rt.state.side_by_side = sides;
            for zoom in [1.0, 2.0] {
                rt.state.zoom = zoom;
                settle(&mut rt);
                let Evidence::Interface(c) = rt.state.evidence() else { panic!("the captures are open") };
                let (cw, ch) = capture::size(c);
                let r = capture::marks(c)[0].rect;
                assert_eq!(r, gone.map(|v| v as f32));
                assert!(r[0] + r[2] <= cw && r[1] + r[3] <= ch);
                assert!(rt.presented("mark-spot-0").is_some(), "{name} side by side {sides} at {zoom}");
            }
        }
    }
}

#[test]
fn a_repository_name_cannot_leave_the_folder() {
    let root = PathBuf::from("/data");
    for repo in ["../../etc", "/etc", "a/../..", ".."] {
        assert_eq!(inbox::folder(&root, repo, 1).parent(), Some(root.as_path()), "{repo}");
    }
}

#[test]
fn an_answer_reaches_the_agent_and_a_new_revision_asks_again() {
    let dir = Dir::new("answer");
    dir.add(&["--metric", "Load,900,300,ms", "--ask", "Make it faster"]).unwrap();
    assert_eq!(dir.reply(), (2, "waiting".into()));

    let mut rt = start();
    rt.state.root = dir.0.clone();
    assert!(rt.state.receive(inbox::load_all(&dir.0)));
    assert!(!rt.state.receive(inbox::load_all(&dir.0)));
    settle(&mut rt);
    click(&mut rt, "pr-acme/shop-7");
    assert!(rt.presented("metric-0").is_some() && rt.presented("chart").is_none());

    press(&mut rt, "a");
    assert_eq!(dir.reply(), (0, "approved".into()));
    press(&mut rt, "z");
    assert_eq!(dir.reply().0, 2);

    press(&mut rt, "r");
    rt.state.note = TextEdit::new("Try 200 ms.");
    click(&mut rt, "send");
    assert_eq!(dir.reply(), (0, "changes\nTry 200 ms.".into()));
    // Opening the app again remembers it.
    let mut again = App::new();
    again.root = dir.0.clone();
    again.receive(inbox::load_all(&dir.0));
    assert_eq!(again.status.last(), Some(&Status::Agent));
    assert_eq!(again.asked.last().unwrap(), &["Try 200 ms."]);

    dir.add(&["--metric", "Load,900,200,ms"]).unwrap();
    assert_eq!(dir.reply().0, 2);
    assert!(rt.state.receive(inbox::load_all(&dir.0)));
    assert_eq!((rt.state.stories.len(), rt.state.status.last()), (1, Some(&Status::New)));
}

#[test]
fn an_agent_with_no_name_reads_well_inside_a_sentence() {
    let dir = Dir::new("unnamed");
    dir.add(&["--agent", inbox::UNNAMED, "--metric", "Load,900,300,ms"]).unwrap();
    let mut rt = start_with(&dir);
    press(&mut rt, "r");
    rt.state.note = TextEdit::new("Try 200 ms.");
    click(&mut rt, "send");
    // The notice, and then the row under Waiting.
    let said = words(&mut rt);
    assert!(said.contains("Ready for an agent") && !said.contains("for An agent"), "{said}");
    click(&mut rt, "waiting");
    let said = words(&mut rt);
    assert!(said.contains("Waiting for an agent") && !said.contains("for An agent"), "{said}");
}

/// Everything the window says, for checking that nothing stale stays on screen.
fn words(rt: &mut Rt) -> String {
    settle(rt);
    rt.accessibility_json().to_string()
}

#[test]
fn a_story_never_shows_what_another_one_said() {
    let dir = Dir::new("stale");
    let send = |pr: &str, name: &str| {
        cli::add(&strings(&["--repo", "acme/shop", "--pr", pr, "--title", "Faster", "--agent", name, "--metric", &format!("{name} load,900,300,ms")]), &dir.0).unwrap();
    };
    send("7", "Ada");
    send("8", "Bob");
    let mut rt = start();
    rt.state.root = dir.0.clone();
    rt.state.receive(inbox::load_all(&dir.0));
    click(&mut rt, "pr-acme/shop-7");
    assert!(words(&mut rt).contains("Ada load"));
    click(&mut rt, "pr-acme/shop-8");
    let said = words(&mut rt);
    assert!(said.contains("Bob load") && !said.contains("Ada load"));

    // The same PR again, as a new revision with the same title.
    send("8", "Cleo");
    let (tx, rx) = channel();
    rt.state.arrivals = Some(rx);
    rt.poll = Some(poll);
    tx.send(inbox::load_all(&dir.0)).unwrap();
    let said = words(&mut rt);
    assert!(said.contains("Cleo load") && !said.contains("Bob"), "{said}");
}

#[test]
fn a_new_pr_never_takes_the_place_of_the_one_being_read() {
    let dir = Dir::new("arrive");
    let (tx, rx) = channel();
    let mut rt = start();
    rt.state.root = dir.0.clone();
    rt.state.arrivals = Some(rx);
    rt.poll = Some(poll);
    tx.send(inbox::load_all(&dir.0)).unwrap();
    settle(&mut rt);
    let reading = id(&rt);
    dir.add(&["--metric", "Load,900,300,ms"]).unwrap();
    tx.send(inbox::load_all(&dir.0)).unwrap();
    settle(&mut rt);
    assert_eq!((rt.state.stories.len(), id(&rt)), (1, reading));
}

#[test]
fn a_failed_save_keeps_the_pr_open() {
    let dir = Dir::new("failed");
    dir.add(&["--metric", "Load,900,300,ms"]).unwrap();
    let mut s = App::new();
    s.root = dir.0.clone();
    s.receive(inbox::load_all(&dir.0));
    s.open(PRS.len());
    s.root = dir.0.join("gone");
    s.merge();
    assert_eq!(s.status[PRS.len()], Status::New);
    assert!(s.problem.is_some());
}

#[test]
fn a_metric_with_thousands_separators_is_refused_not_misread() {
    let dir = Dir::new("thousands");
    for value in [
        "Page load,1,234,2,ms",
        "Page load,2,1,234,ms",
        "Load,1,234,1,100,ms",
        "Load,900,1,200",
        "Load,900,1,200 ms",
        "Load,900,1,200ms",
        "1,234,2,ms",
        "Load,1,5,0,3,s",
        "Load,$1,234,2,ms",
        "Load,900ms,1,200,ms",
        "Load,~900,1,200,ms",
        "Load,900,1,5 s",
        "Load,900,1,20",
    ] {
        for option in ["--metric", "--metric-up"] {
            let e = dir.add(&[option, value]).unwrap_err();
            assert!(e.contains("without thousands separators") && e.contains(value), "{value}: {e}");
        }
    }
    assert!(inbox::load_all(&dir.0).is_empty());
    // These commas and numbers in names and units are still fine.
    dir.add(&["--metric", "Load, cold,1234,2,ms", "--metric", "Top 10,9,3,5xx responses", "--metric", "p,95 latency,9,3,1/s", "--metric", "Latency, p95,9,3,ms"]).unwrap();
}

#[test]
fn wrong_input_is_refused_with_a_reason() {
    let dir = Dir::new("wrong");
    for (args, says) in [
        (&["--before", "a.png"][..], "--after is missing"),
        (&["--metric", "Load,fast"], "--metric takes"),
        (&["--after", "x.png", "--mark", "1,2,3,label"], "--mark takes"),
        (&["--after", "/no/such.png"], "can't read"),
        (&["--after", "x.html", "--size", "9x9"], "--size takes"),
        (&["--nope", "1"], "unknown option"),
        (&["--after", "localhost:3000"], "start it with http://"),
        (&["--after", "Cargo.toml"], "Cargo.toml is not an image; pass a PNG"),
    ] {
        let e = dir.add(args).unwrap_err();
        assert!(e.contains(says), "{e}");
    }
    assert!(inbox::load_all(&dir.0).is_empty());
}

#[test]
fn a_picture_that_is_too_large_says_its_size_and_the_most() {
    let dir = Dir::new("too-large");
    let add = |name: &str, bytes: &[u8]| {
        let p = dir.0.join(name);
        std::fs::write(&p, bytes).unwrap();
        dir.add(&["--after", p.to_str().unwrap()]).unwrap_err()
    };
    // Only the start of a PNG, which says its size, its bits per color and its kind of color.
    let png = |w: u32, h: u32, bits: u8, kind: u8| [b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", &w.to_be_bytes()[..], &h.to_be_bytes(), &[bits, kind, 0, 0, 0]].concat();
    for (bytes, size, most) in [
        (png(12000, 9000, 8, 2), "12000x9000", "67108864 pixels in all, such as 8192x8192"),
        (png(8192, 8193, 8, 6), "8192x8193", "67108864 pixels in all, such as 8192x8192"),
        // With 16 bits per color each pixel takes twice as much.
        (png(6000, 6000, 16, 6), "6000x6000", "33554432 pixels in all, such as 5792x5792"),
    ] {
        let e = add("huge.png", &bytes);
        assert!(e.contains(&format!("huge.png is too large: it is {size}, and the most is {most}")), "{e}");
    }
    // Few enough pixels, but longer than the window can show.
    for (w, h) in [(64, shoot::SIDE + 1), (shoot::SIDE + 1, 64)] {
        let e = add("long.png", &white_png(w, h));
        assert!(e.contains(&format!("long.png is too large: it is {w}x{h}, and the most is 32768 pixels on each side. Make it smaller")), "{e}");
    }
    // The same of a JPEG: its height, then its width.
    let e = add("wide.jpg", &[b"\xff\xd8\xff\xc0\x00\x11\x08", &8u16.to_be_bytes()[..], &9000u16.to_be_bytes(), &[3; 10]].concat());
    assert!(e.contains("wide.jpg is too large: it is 9000x8, and the most is 8192 pixels on each side"), "{e}");
    // One that fits but is cut short is still not an image.
    let e = add("cut.png", &png(8192, 8192, 8, 6));
    assert!(e.contains("cut.png is not an image; pass a PNG"), "{e}");
    assert!(inbox::load_all(&dir.0).is_empty());
}

#[test]
fn add_refuses_a_repository_that_cannot_exist() {
    let dir = Dir::new("impossible");
    let add = |repo: &str| cli::add(&strings(&["--repo", repo, "--pr", "7", "--title", "T", "--metric", "Load,2,1,ms"]), &dir.0);
    for repo in ["acme shop", "acme/shop/extra", "acme/", "/shop", "acme//shop", "acme/my shop", "acme/..", ".", "acme\\shop", "acme/caf\u{e9}"] {
        assert_eq!(add(repo).unwrap_err(), format!("--repo takes OWNER/NAME, such as --repo acme/shop, not {repo}"));
    }
    assert!(!dir.0.read_dir().unwrap().any(|e| e.unwrap().path().is_dir()), "nothing was made for them");
    for repo in ["shop", "acme/shop", "acme/my.app_2-x", "Acme/-x", "https://github.com/acme/web"] {
        assert!(add(repo).is_ok(), "{repo}");
    }
}

fn key(rt: &mut Rt, k: Key) {
    rt.key(KeyEvent::from(k));
    settle(rt);
}

/// The key of the element with the focus, as a screen reader is told.
fn focused(rt: &Rt) -> String {
    fn find(v: &serde_json::Value) -> Option<String> {
        if v["states"].as_array().is_some_and(|s| s.iter().any(|s| s == "focused")) {
            return Some(v["key"].as_str().unwrap_or_default().to_owned());
        }
        v["children"].as_array()?.iter().find_map(find)
    }
    find(&serde_json::from_str(&rt.accessibility_json().to_string()).unwrap()).unwrap_or_default()
}

/// Tab until `want` has the focus.
fn tab_to(rt: &mut Rt, want: &str) {
    let mut seen = Vec::new();
    for _ in 0..60 {
        key(rt, Key::Tab);
        let at = focused(rt);
        if at == want {
            return;
        }
        seen.push(at);
    }
    panic!("Tab never reached {want}: {seen:?}");
}

#[test]
fn return_presses_what_has_the_focus() {
    let mut rt = start();
    tab_to(&mut rt, "request");
    key(&mut rt, Key::Enter);
    assert!(rt.state.composing);
    // One Escape is enough, even from the note, and it goes back where it came from.
    key(&mut rt, Key::Escape);
    assert!(!rt.state.composing);
    assert_eq!(focused(&rt), "request");
}

#[test]
fn a_second_return_does_not_merge_over_the_findings() {
    let mut rt = start();
    tab_to(&mut rt, "merge");
    key(&mut rt, Key::Enter);
    assert!(rt.state.confirming);
    key(&mut rt, Key::Enter);
    assert!(!rt.state.confirming);
    assert_eq!(rt.state.count(None), PRS.len());
}

#[test]
fn the_list_and_the_findings_are_one_stop_each_with_arrows_inside() {
    let mut rt = start();
    tab_to(&mut rt, "pr-482");
    key(&mut rt, Key::Down);
    let second = id(&rt);
    assert_ne!(second, 482);
    assert_eq!(focused(&rt), format!("pr-{second}"));
    key(&mut rt, Key::Up);
    tab_to(&mut rt, "finding-0");
    key(&mut rt, Key::Down);
    assert_eq!((rt.state.focus, focused(&rt).as_str()), (1, "finding-1"));
}

#[test]
fn the_divider_moves_with_the_arrows() {
    let mut rt = start();
    tab_to(&mut rt, "compare");
    let at = rt.state.split;
    key(&mut rt, Key::Left);
    assert!((at - rt.state.split - 0.05).abs() < 0.001, "{} {}", at, rt.state.split);
    key(&mut rt, Key::Home);
    assert_eq!(rt.state.split, 0.0);
}

#[test]
fn the_divider_says_where_it_is_and_goes_where_it_is_told() {
    let mut rt = start();
    tab_to(&mut rt, "compare");
    // Where it is, as a number from 0 to 100 that moves by 5, and in words.
    let told_at = |rt: &Rt, at: f64| {
        let t = tree(rt);
        let all = told(&t);
        let e = by_key(&all, "compare");
        assert_eq!((e["role"].as_str(), e["name"].as_str()), (Some("slider"), Some("Compare before and after")));
        assert_eq!(e["range"], serde_json::json!([at, 0.0, 100.0, 5.0]));
        assert_eq!(e["value"], format!("{at:.0}% before"));
        assert!((rt.state.split as f64 * 100.0 - at).abs() < 0.01, "{}", rt.state.split);
    };
    told_at(&rt, 50.0);
    for (k, at) in [(Key::Right, 55.0), (Key::Left, 50.0), (Key::Up, 55.0), (Key::Down, 50.0), (Key::End, 100.0), (Key::Right, 100.0), (Key::Home, 0.0), (Key::Left, 0.0)] {
        key(&mut rt, k);
        told_at(&rt, at);
        assert_eq!((id(&rt), focused(&rt).as_str()), (482, "compare"), "the arrows stay on the divider");
    }
    assert!(rt.accessibility_action("compare", Action::Increment, None));
    settle(&mut rt);
    told_at(&rt, 5.0);
    assert!(rt.accessibility_action("compare", Action::SetValue, Some(ActionData::NumericValue(72.0))));
    settle(&mut rt);
    told_at(&rt, 72.0);
}

#[test]
fn a_chart_is_read_point_by_point_from_the_keyboard() {
    let mut rt = start();
    click(&mut rt, "pr-317");
    let Evidence::Performance(p) = rt.state.evidence() else { panic!("no chart") };
    let last = p.xs.len() - 1;
    let told_at = |rt: &Rt, at: usize| {
        assert_eq!(rt.state.hover, Some(at), "the point read out is the one marked");
        let t = tree(rt);
        let all = told(&t);
        let e = by_key(&all, "chart-hit");
        assert_eq!((e["role"].as_str(), e["name"].as_str()), (Some("slider"), Some(format!("{}, one point at a time", p.title).as_str())));
        assert_eq!(e["range"], serde_json::json!([at as f64, 0.0, last as f64, 1.0]));
        assert!(e["value"].as_str().unwrap().starts_with(&format!("{} {}: before ", p.xs[at], p.x_label)), "{}", e["value"]);
    };
    tab_to(&mut rt, "chart-hit");
    told_at(&rt, last);
    for (k, at) in [(Key::Left, last - 1), (Key::Right, last), (Key::Right, last), (Key::Home, 0), (Key::Left, 0), (Key::Up, 1), (Key::Down, 0), (Key::End, last), (Key::Left, last - 1)] {
        key(&mut rt, k);
        told_at(&rt, at);
        assert_eq!((id(&rt), focused(&rt).as_str()), (317, "chart-hit"), "the arrows stay on the chart");
    }
    assert!(rt.accessibility_action("chart-hit", Action::SetValue, Some(ActionData::NumericValue(1.0))));
    settle(&mut rt);
    told_at(&rt, 1);
    // Left behind, it goes back to the last values, as when the pointer leaves.
    key(&mut rt, Key::Tab);
    assert_ne!(focused(&rt), "chart-hit");
    assert_eq!(rt.state.hover, None);
}

#[test]
fn every_callout_and_flagged_metric_is_reached_with_tab_and_pressed() {
    let mut seen = std::collections::BTreeSet::new();
    for size in [(1440.0, 900.0), (960.0, 600.0)] {
        let mut rt = start_at(size);
        for (i, p) in PRS.iter().enumerate() {
            for (tab, e) in p.evidence.iter().enumerate() {
                let spots: Vec<(String, usize)> = match e {
                    Evidence::Interface(c) => capture::marks(*c).iter().filter_map(|m| if let Spot::Finding(f) = m.spot { Some((format!("chip-{f}"), f)) } else { None }).collect(),
                    Evidence::Performance(p) => p.metrics.iter().enumerate().filter_map(|(m, x)| x.finding.map(|f| (format!("metric-{m}"), f))).collect(),
                    _ => continue,
                };
                for (at, f) in spots {
                    for k in [Key::Enter, Key::Text(" ".into())] {
                        rt.update(|s, _| {
                            s.open(i);
                            s.show(tab);
                            // Nothing points at it yet, so pressing it has to.
                            s.focus = usize::MAX;
                        });
                        settle(&mut rt);
                        tab_to(&mut rt, &at);
                        let t = tree(&rt);
                        let n = by_key(&told(&t), &at).clone();
                        assert_eq!(n["role"], "button", "#{} {at}", p.id);
                        assert!(n["name"].as_str().is_some_and(|n| !n.is_empty()), "#{} {at}", p.id);
                        key(&mut rt, k);
                        assert_eq!(rt.state.focus, f, "#{} {at}", p.id);
                    }
                    seen.insert(at.split('-').next().unwrap().to_owned());
                }
            }
        }
    }
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), ["chip", "metric"]);
}

#[test]
fn the_repositories_are_a_menu_the_keyboard_can_use() {
    let mut rt = start_at((960.0, 600.0));
    tab_to(&mut rt, "repos");
    key(&mut rt, Key::Enter);
    assert_eq!(focused(&rt), "nav-all");
    let [x, y, w, h] = rect(&rt, "repos-menu");
    assert!(x >= 0.0 && y >= 0.0 && x + w <= 960.0 && y + h <= 600.0);
    // Nothing is decided under it.
    let was = id(&rt);
    press(&mut rt, "j");
    press(&mut rt, "m");
    assert_eq!((id(&rt), rt.state.confirming), (was, false));
    key(&mut rt, Key::Escape);
    assert_eq!((rt.presented("repos-menu").is_none(), focused(&rt)), (true, "repos".into()));
    key(&mut rt, Key::Enter);
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Enter);
    assert_eq!((rt.state.repo, focused(&rt)), (Some(rt.state.repos()[0]), "repos".into()));
}

#[test]
fn a_new_pr_moves_into_the_list_unless_motion_is_reduced() {
    for reduced in [false, true] {
        let dir = Dir::new(if reduced { "still" } else { "moves" });
        let (tx, rx) = channel();
        let mut rt = start();
        rt.set_system_reduced_motion(reduced);
        rt.state.root = dir.0.clone();
        rt.state.arrivals = Some(rx);
        rt.poll = Some(poll);
        tx.send(inbox::load_all(&dir.0)).unwrap();
        settle(&mut rt);
        let was = rect(&rt, "pr-482")[1];
        dir.add(&["--metric", "Load,900,300,ms"]).unwrap();
        tx.send(inbox::load_all(&dir.0)).unwrap();
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        let mid = rect(&rt, "pr-482")[1];
        settle(&mut rt);
        let end = rect(&rt, "pr-482")[1];
        assert!(end > was);
        assert_eq!(mid < end - 1.0, !reduced, "{was} {mid} {end}");
    }
}

#[test]
fn a_new_pr_does_not_move_a_list_scrolled_down() {
    let dir = Dir::new("below");
    let (tx, rx) = channel();
    let mut rt = start_at((960.0, 400.0));
    rt.state.root = dir.0.clone();
    rt.state.arrivals = Some(rx);
    rt.poll = Some(poll);
    tx.send(inbox::load_all(&dir.0)).unwrap();
    settle(&mut rt);
    let last = format!("pr-{}", rt.state.prs[*rt.state.visible().last().unwrap()].id);
    rt.update(|_, tx| tx.scroll_to_bottom("list"));
    settle(&mut rt);
    let was = rect(&rt, &last)[1];
    assert!(!rt.state.list_top.get());
    dir.add(&["--metric", "Load,900,300,ms"]).unwrap();
    tx.send(inbox::load_all(&dir.0)).unwrap();
    for _ in 0..40 {
        rt.frame(1.0 / 60.0);
        assert!((rect(&rt, &last)[1] - was).abs() < 1.0, "{was} {:?}", rect(&rt, &last));
    }
}

/// Whether the row of the open PR is whole inside its list.
fn row_in_sight(rt: &Rt) -> bool {
    let row = rt.presented(&format!("pr-{}", rt.state.pr().key())).map(|r| r.0);
    let list = rect(rt, "list");
    row.is_some_and(|r| r[1] >= list[1] - 0.5 && r[1] + r[3] <= list[1] + list[3] + 0.5)
}

#[test]
fn what_comes_back_is_shown_in_the_list() {
    let dir = Dir::new("back-in-sight");
    for size in [(960.0, 600.0), (1440.0, 900.0)] {
        for n in 1..=30 {
            cli::add(&strings(&["--repo", "acme/shop", "--pr", &n.to_string(), "--title", "Bigger button", "--metric", "Load,900,300,ms"]), &dir.0).unwrap();
        }
        let mut rt = start_at(size);
        rt.state.root = dir.0.clone();
        rt.state.receive(inbox::load_all(&dir.0));
        settle(&mut rt);
        let first = rt.state.visible()[0];
        rt.update(|s, _| s.open(first));
        settle(&mut rt);
        let was = id(&rt);
        for decide in ["h", "a"] {
            rt.update(|_, tx| tx.scroll_to_y("list", 0.0));
            settle(&mut rt);
            press(&mut rt, decide);
            assert_ne!(id(&rt), was, "{decide}");
            rt.update(|_, tx| tx.scroll_to_bottom_instant("list"));
            settle(&mut rt);
            press(&mut rt, "z");
            assert_eq!(id(&rt), was, "{decide}");
            assert!(row_in_sight(&rt), "{size:?}: #{was} is back after {decide}, and its row is out of sight");
        }
    }
}

#[test]
fn a_title_that_is_one_long_word_is_read_whole() {
    let dir = Dir::new("long-word");
    let long = "sinespacios".repeat(12);
    cli::add(&strings(&["--repo", "acme/shop", "--pr", "7", "--title", &long, "--metric", "Load,900,300,ms"]), &dir.0).unwrap();
    for size in [(960.0, 600.0), (1440.0, 900.0)] {
        let mut rt = start_at(size);
        rt.state.root = dir.0.clone();
        rt.state.receive(inbox::load_all(&dir.0));
        rt.update(|s, _| s.open(PRS.len()));
        settle(&mut rt);
        assert_eq!(rt.state.pr().title, long);
        let (title, page) = (rect(&rt, "page-title"), rect(&rt, "page-acme/shop-7"));
        assert!(title[3] > 42.0, "{size:?}: it takes more than one line: {title:?}");
        assert!(title[0] + title[2] <= page[0] + page[2] + 0.5, "{size:?}: {title:?} {page:?}");
        let cut: Vec<_> = rt.a11y_audit().into_iter().map(|f| format!("{f:?}")).filter(|f| f.contains("page-title")).collect();
        assert!(cut.is_empty(), "{cut:#?}");
    }
}

#[test]
fn every_text_can_be_read_in_both_themes() {
    let light = |c: rune::Color| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    let ratio = |a, b| {
        let (a, b) = (light(a), light(b));
        (f32::max(a, b) + 0.05) / (f32::min(a, b) + 0.05)
    };
    for t in [theme::theme(true), theme::theme(false)] {
        for under in [t.ground, t.panel, t.raised, t.popover, t.hover, t.active] {
            for (name, c, least) in [("text", t.text, 4.5), ("text_2", t.text_2, 4.5), ("text_3", t.text_3, 4.5), ("red", t.red, 4.5), ("green", t.green, 4.5), ("ring", t.ring, 3.0)] {
                let r = ratio(c, under);
                assert!(r >= least, "dark {}: {name} is {r:.2} on {under:?}", t.dark);
            }
        }
        assert!(ratio(t.on_button, t.button) >= 4.5);
    }
}

fn white_png(w: u32, h: u32) -> Vec<u8> {
    rune::encode_png_rgba8(w, h, &vec![255; (w * h * 4) as usize]).unwrap()
}

/// A window that reads `dir`, with its first story open.
fn start_with(dir: &Dir) -> Rt {
    let mut rt = start();
    rt.state.root = dir.0.clone();
    rt.state.receive(inbox::load_all(&dir.0));
    rt.update(|s, _| s.open(PRS.len()));
    settle(&mut rt);
    rt
}

#[test]
fn a_request_being_written_survives_leaving_and_coming_back() {
    let mut rt = start();
    press(&mut rt, "r");
    click(&mut rt, "include-1");
    rt.state.note = TextEdit::new("Add a test.");
    // Pressing the button or the open row again is not starting over.
    click(&mut rt, "request");
    click(&mut rt, "pr-482");
    assert!(rt.state.composing);
    assert_eq!(&*rt.state.note.text, "Add a test.");
    click(&mut rt, "pr-317");
    assert!(!rt.state.composing);
    press(&mut rt, "r");
    assert_eq!(&*rt.state.note.text, "");
    key(&mut rt, Key::Escape);
    click(&mut rt, "pr-482");
    press(&mut rt, "r");
    assert_eq!((&*rt.state.note.text, &rt.state.include[..]), ("Add a test.", &[true, false][..]));
    // Taking back a request that was sent gives it back too.
    click(&mut rt, "send");
    press(&mut rt, "z");
    press(&mut rt, "r");
    assert_eq!(&*rt.state.note.text, "Add a test.");
}

#[test]
fn stray_letters_do_not_decide_while_a_request_is_written() {
    let dir = Dir::new("stray");
    dir.add(&["--metric", "Load,900,300,ms", "--metric", "Size,9,3,kB"]).unwrap();
    let mut rt = start_with(&dir);
    press(&mut rt, "r");
    // Looking at the evidence takes the focus off the note.
    click(&mut rt, "tab-0");
    for k in ["a", "m", "z"] {
        press(&mut rt, k);
    }
    assert!(rt.state.composing);
    assert_eq!(dir.reply().0, 2);
}

#[test]
fn holding_a_key_or_a_modifier_does_not_decide() {
    let mut rt = start();
    click(&mut rt, "pr-322");
    let m = KeyEvent::from(Key::Text("m".into()));
    let mut alt = m.clone();
    alt.mods.alt = true;
    rt.key(alt.clone());
    // AltGr, which types text like Option does on macOS.
    (alt.mods.cmd, alt.mods.ctrl) = (true, true);
    rt.key(alt);
    rt.repeat_key(m.clone());
    settle(&mut rt);
    assert_eq!(rt.state.count(None), PRS.len());
    rt.key(m.clone());
    for _ in 0..5 {
        rt.repeat_key(m.clone());
    }
    settle(&mut rt);
    assert_eq!(rt.state.count(None), PRS.len() - 1);
}

#[test]
fn control_return_sends_from_anywhere_in_the_composer() {
    let mut rt = start();
    press(&mut rt, "r");
    click(&mut rt, "include-1");
    let mut send = KeyEvent::from(Key::Enter);
    (send.mods.cmd, send.mods.ctrl) = (true, true);
    rt.key(send);
    settle(&mut rt);
    assert_eq!(rt.state.asked[0], [PRS[0].findings[0].request]);
}

#[test]
fn a_request_that_could_not_be_saved_says_so() {
    let dir = Dir::new("unsent");
    dir.add(&["--metric", "Load,900,300,ms"]).unwrap();
    let mut rt = start_with(&dir);
    press(&mut rt, "r");
    rt.state.note = TextEdit::new("Faster.");
    rt.state.root = dir.0.join("gone");
    click(&mut rt, "send");
    assert!(rt.state.composing);
    assert!(rt.presented("send-problem").is_some());
}

#[test]
fn an_empty_list_says_what_is_left_and_where() {
    let mut rt = start();
    let n = rt.state.count(Some(Group::Decide));
    rt.update(|s, _| {
        for (i, p) in PRS.iter().enumerate() {
            if p.repo == "harbor-web" {
                s.status[i] = Status::Merged;
            }
        }
        s.repo = Some("harbor-web");
        s.settle_selection();
    });
    settle(&mut rt);
    let left = rt.state.count_in(Some(Group::Decide), None);
    assert!(left > 0 && left < n);
    assert!(words(&mut rt).contains("Nothing to decide in harbor-web"));
    for k in ["m", "r", "n", "1", "h"] {
        press(&mut rt, k);
    }
    assert!(!rt.state.composing && rt.state.count_in(Some(Group::Decide), None) == left);
    click(&mut rt, "show-all");
    assert!(rt.presented("merge").is_some());

    // All of it waits: one press shows it.
    rt.update(|s, _| {
        for st in s.status.iter_mut().filter(|st| **st != Status::Merged) {
            *st = Status::Agent;
        }
        s.toggle_waiting();
        s.toggle_waiting();
    });
    assert!(words(&mut rt).contains("Nothing to decide") && rt.presented("merge").is_none());
    click(&mut rt, "show-waiting");
    assert!(rt.state.waiting_open && rt.state.listed());
}

#[test]
fn a_repository_filter_shows_and_clears() {
    let mut rt = start_at((960.0, 600.0));
    click(&mut rt, "repos");
    click(&mut rt, "nav-harbor-api");
    let n = PRS.iter().zip(&rt.state.status).filter(|(p, st)| p.repo == "harbor-api" && **st != Status::Agent).count();
    assert_eq!((rt.state.visible().len(), rt.state.count(Some(Group::Decide))), (n, n));
    click(&mut rt, "repos");
    click(&mut rt, "nav-all");
    assert_eq!(rt.state.visible().len(), rt.state.count(Some(Group::Decide)));
}

#[test]
fn a_revision_keeps_the_evidence_being_read_and_says_it_changed() {
    let dir = Dir::new("live");
    let png = dir.0.join("x.png");
    std::fs::write(&png, white_png(1, 1)).unwrap();
    let args = ["--after", png.to_str().unwrap(), "--metric", "Load,900,300,ms"];
    dir.add(&args).unwrap();
    let mut rt = start_with(&dir);
    click(&mut rt, "tab-1");
    dir.add(&[&args[..3], &["Load,900,200,ms"]].concat()).unwrap();
    let now = inbox::load_all(&dir.0);
    rt.update(move |s, _| {
        s.receive(now);
    });
    settle(&mut rt);
    assert!(matches!(rt.state.evidence(), Evidence::Performance(_)));
    assert!(words(&mut rt).contains("revision 2"));
    // Damaged since it was sent: it says so instead of showing a blank page.
    std::fs::write(inbox::folder(&dir.0, "acme/shop", 7).join("after-2.png"), "junk").unwrap();
    rt.update(|s, _| {
        s.open(0);
        s.open(PRS.len());
    });
    let _ = rt.state.shots[1].as_ref().unwrap().wait();
    settle(&mut rt);
    assert!(rt.presented("no-capture").is_some());
}

#[test]
fn a_long_page_keeps_a_readable_width() {
    let shots = |w, h| Capture::Shots(Box::leak(Box::new(data::Shots { before: None, after: (PathBuf::new(), [w, h]), marks: Vec::new(), published: false })));
    for (w, h, width) in [(1280, 800, 1024.0), (1280, 5000, 480.0), (390, 1600, 390.0)] {
        let c = shots(w, h);
        assert!((capture::tallest(c, 640.0) / h as f32 * w as f32 - width).abs() < 1.0, "{w}x{h}");
    }
    assert!(capture::tallest(shots(1280, 90_000), 640.0) <= 4000.0);
}

#[test]
fn a_mistyped_command_is_refused_and_a_long_wait_is_fine() {
    assert_eq!(cli::run(&strings(&["replay"])), Some(1));
    assert_eq!(cli::run(&strings(&["--scene", "code"])), None);
    let dir = Dir::new("wait");
    dir.add(&["--metric", "Load,900,300,ms"]).unwrap();
    let s = inbox::load_all(&dir.0).remove(0);
    let d = Decision { revision: s.revision, verdict: Verdict::Changes, requests: vec!["One\ntwo".into(), "Three".into()], head: None, repo: None, merged: false, only: Vec::new() };
    inbox::answer(&inbox::folder(&dir.0, &s.repo, s.pr), Some(&d)).unwrap();
    let said = cli::reply(&strings(&["--repo", "acme/shop", "--pr", "7", "--wait", &u64::MAX.to_string()]), &dir.0).unwrap();
    assert_eq!(said.1, "changes\nOne\n  two\nThree");
}

#[test]
fn a_new_revision_keeps_what_was_not_said_again() {
    let dir = Dir::new("keeps");
    let file = |name: &str, side: u32| {
        let p = dir.0.join(name);
        std::fs::write(&p, white_png(side, side)).unwrap();
        p.to_str().unwrap().to_owned()
    };
    let (old, new) = (file("old.png", 100), file("new.png", 120));
    let add = |more: &[&str]| cli::add(&strings(&[&["--repo", "acme/shop", "--pr=7"], more].concat()), &dir.0).unwrap();
    let said = add(&["--title", "Bigger", "--ask", "Make it bigger", "--agent", "G", "--before", &old, "--after", &old]);
    assert!(said.contains("revision 1.") && said.contains("look the same") && said.ends_with("twoup reply --repo acme/shop --pr 7 --wait 600"), "{said}");
    let story = || inbox::load_all(&dir.0).remove(0);
    for revision in 2..5 {
        // Something new each time.
        let said = add(&["--after", if revision % 2 == 0 { &new } else { &old }]);
        assert!(said.contains(&format!("revision {revision}.")) && said.contains("Before is still the page from the first time you sent it."), "{said}");
        let s = story();
        assert_eq!((s.title.as_str(), s.ask.as_str(), s.agent.as_str(), s.revision), ("Bigger", "Make it bigger", "G", revision));
        let before = s.before.unwrap();
        assert!(before.size == [100, 100] && inbox::folder(&dir.0, "acme/shop", 7).join(before.file).is_file());
    }
    // Numbers alone don't bring the capture from after back. The one from before waits for the next one.
    for n in 1..4 {
        let said = add(&["--metric", &format!("Load,9,{n},ms")]);
        assert_eq!((said.contains("capture from before is kept"), said.contains("Before is still")), (true, false), "{said}");
        let s = story();
        assert!(s.after.is_none() && s.before.is_some_and(|b| b.size == [100, 100] && inbox::folder(&dir.0, "acme/shop", 7).join(b.file).is_file()));
    }
    assert!(add(&["--after", &new]).contains("Before is still the page from the first time you sent it."));
    assert_eq!(story().before.unwrap().size, [100, 100]);
    // A page that turned out to be new.
    let said = add(&["--after", &new, "--before", ""]);
    assert!(story().before.is_none() && !said.contains("Left out"), "{said}");
    add(&["--metric", "Load,2,1,ms"]);
    assert_eq!((story().before, story().after), (None, None));
}

#[test]
fn add_says_what_a_new_revision_leaves_out() {
    let dir = Dir::new("leaves-out");
    let file = |name: &str, side: u32| {
        let p = dir.0.join(name);
        std::fs::write(&p, white_png(side, side)).unwrap();
        p.to_str().unwrap().to_owned()
    };
    let (old, new) = (file("old.png", 100), file("new.png", 120));
    let left = |said: &str| said.lines().find(|l| l.starts_with("Left out")).unwrap_or_default().to_owned();
    let all = ["--before", &old, "--after", &new, "--metric", "Load,9,3,ms", "--metric-up", "Frames,30,60,fps", "--mark", "105,105,10,10,Pay button"];
    let said = dir.add(&all).unwrap();
    assert_eq!(left(&said), "", "the first time there is nothing to lose");
    assert_eq!(left(&dir.add(&all).unwrap()), "", "nor when it is the same again");

    // A new capture: the numbers and the names go.
    let said = left(&dir.add(&["--after", &old]).unwrap());
    for part in ["revision 1", "the measurement \"Load\"", "the measurement \"Frames\"", "the mark \"Pay button\"", "--metric", "--metric-up", "--mark"] {
        assert!(said.contains(part), "{part}: {said}");
    }
    assert!(!said.contains("--after") && !said.contains("the capture"), "{said}");
    let s = inbox::load_all(&dir.0).remove(0);
    assert!(s.metrics.is_empty() && !s.named);
    // What was found by comparing is found again: nobody named it.
    assert_eq!(left(&dir.add(&["--after", &new]).unwrap()), "");

    // Only a number: the capture goes. Then only what is missing is said.
    let said = left(&dir.add(&["--metric", "Load,9,2,ms", "--metric", "Size,9,2,kB"]).unwrap());
    assert!(said.contains("the capture from after") && said.contains("--after") && !said.contains("measurement"), "{said}");
    let said: serde_json::Value = serde_json::from_str(&dir.add(&["--metric", "Load,9,1,ms", "--json"]).unwrap()).unwrap();
    let notes = said["notes"].to_string();
    assert!(notes.contains("Size") && !notes.contains("Load") && !notes.contains("the capture from after"), "{notes}");

    // The file of the one from before is gone, so it can't be kept.
    let dir7 = inbox::folder(&dir.0, "acme/shop", 7);
    std::fs::remove_file(dir7.join(inbox::load_all(&dir.0)[0].before.clone().unwrap().file)).unwrap();
    let said = dir.add(&["--metric", "Load,9,0,ms"]).unwrap();
    assert!(left(&said).contains("the capture from before") && !said.contains("is kept"), "{said}");
}

#[test]
fn sending_the_same_twice_asks_once_until_it_is_answered() {
    let dir = Dir::new("twice");
    let png = dir.0.join("x.png");
    std::fs::write(&png, white_png(100, 100)).unwrap();
    let args = ["--before", png.to_str().unwrap(), "--after", png.to_str().unwrap(), "--mark", "1,1,9,9,Here"];
    dir.add(&args).unwrap();
    let files = || std::fs::read_dir(inbox::folder(&dir.0, "acme/shop", 7)).unwrap().count();
    let had = files();
    let said = dir.add(&args).unwrap();
    assert!(said.contains("already has this, as revision 1"), "{said}");
    assert_eq!((inbox::load_all(&dir.0)[0].revision, files()), (1, had));
    // After an answer it is a new question: the fix may be somewhere the captures don't show.
    let d = Decision { revision: 1, verdict: Verdict::Changes, requests: vec!["Fix it".into()], head: None, repo: None, merged: false, only: Vec::new() };
    inbox::answer(&inbox::folder(&dir.0, "acme/shop", 7), Some(&d)).unwrap();
    assert_eq!(dir.reply().0, 0);
    assert!(dir.add(&args).unwrap().contains("revision 2."));
    assert_eq!(dir.reply().0, 2);
}

#[test]
fn adds_at_the_same_time_each_get_their_own_revision() {
    let dir = Dir::new("at-once");
    let count = 8;
    let start = std::sync::Barrier::new(count);
    let mut sent: Vec<(u64, u32)> = std::thread::scope(|s| {
        let adds: Vec<_> = (0..count as u32)
            .map(|i| {
                let (dir, start) = (&dir, &start);
                s.spawn(move || {
                    let side = 100 + i;
                    let png = dir.0.join(format!("{side}.png"));
                    std::fs::write(&png, white_png(side, side)).unwrap();
                    // However each one writes the name, it is the same pull request.
                    let repo = if i % 2 == 0 { "acme/shop" } else { "Acme/Shop" };
                    let args = strings(&["--repo", repo, "--pr", "7", "--title", "T", "--after", png.to_str().unwrap(), "--json"]);
                    start.wait();
                    let said: serde_json::Value = serde_json::from_str(&cli::add(&args, &dir.0).unwrap()).unwrap();
                    (said["revision"].as_u64().unwrap(), side)
                })
            })
            .collect();
        adds.into_iter().map(|a| a.join().unwrap()).collect()
    });
    sent.sort();
    assert_eq!(sent.iter().map(|s| s.0).collect::<Vec<_>>(), (1..=count as u64).collect::<Vec<_>>());

    // What is kept is what the last one sent, with its own picture.
    let stories = inbox::load_all(&dir.0);
    let (last, side) = sent[count - 1];
    assert_eq!((stories.len(), u64::from(stories[0].revision)), (1, last));
    let shot = stories[0].after.as_ref().unwrap();
    assert_eq!(shot.size, [side, side]);
    let kept = shoot::open(&inbox::folder(&dir.0, &stories[0].repo, 7).join(&shot.file)).unwrap();
    assert_eq!(kept.size, shot.size);
}

#[test]
fn a_request_nobody_read_is_not_replaced_by_a_new_revision() {
    let dir = Dir::new("unread");
    dir.add(&["--metric", "Load,900,300,ms"]).unwrap();
    let mut rt = start();
    rt.state.root = dir.0.clone();
    rt.state.receive(inbox::load_all(&dir.0));
    settle(&mut rt);
    click(&mut rt, "pr-acme/shop-7");
    press(&mut rt, "r");
    rt.state.note = TextEdit::new("Try 200 ms.");
    click(&mut rt, "send");

    let refused = dir.add(&["--metric", "Load,900,200,ms"]).unwrap_err();
    assert!(refused.contains("Try 200 ms.") && refused.contains("twoup reply --repo acme/shop --pr 7"), "{refused}");
    rt.state.receive(inbox::load_all(&dir.0));
    assert_eq!((inbox::load_all(&dir.0)[0].revision, rt.state.status.last()), (1, Some(&Status::Agent)));
    assert_eq!(rt.state.asked.last().unwrap(), &["Try 200 ms."]);

    // Read it, and the next revision goes.
    assert_eq!(dir.reply().0, 0);
    assert!(dir.add(&["--metric", "Load,900,200,ms"]).unwrap().contains("revision 2."));
}

#[test]
fn a_request_made_before_any_evidence_is_not_replaced_either() {
    let dir = Dir::new("unread-asked");
    let d = Decision { revision: 0, verdict: Verdict::Changes, requests: vec!["Fix the checks".into()], head: None, repo: Some("acme/shop".into()), merged: false, only: Vec::new() };
    inbox::answer(&inbox::folder(&dir.0, "acme/shop", 7), Some(&d)).unwrap();
    let refused = dir.add(&["--metric", "Load,2,1,ms"]).unwrap_err();
    assert!(refused.contains("Fix the checks"), "{refused}");
    assert!(inbox::load_all(&dir.0).is_empty());
    assert_eq!(dir.reply(), (0, "changes\nFix the checks".into()));
    assert!(dir.add(&["--metric", "Load,2,1,ms"]).unwrap().contains("revision 1."));
}

#[test]
fn a_mark_where_nothing_changed_is_pointed_out() {
    let dir = Dir::new("mark");
    let save = |name: &str, boxes: &[[u32; 4]]| {
        let p = dir.0.join(name);
        std::fs::write(&p, rune::encode_png_rgba8(400, 400, &page(400, 400, boxes).rgba).unwrap()).unwrap();
        p.to_str().unwrap().to_owned()
    };
    let (old, new) = (save("a.png", &[]), save("b.png", &[[200, 200, 80, 80]]));
    let said = dir.add(&["--before", &old, "--after", &new, "--mark", "210,210,20,20,Button"]).unwrap();
    assert!(said.contains("1 part changed.") && !said.contains("Warning"), "{said}");
    let said = dir.add(&["--before", &old, "--after", &new, "--mark", "10,10,50,50,Button"]).unwrap();
    assert!(said.contains("nothing changed at the mark \"Button\". What changed is at 200,200,80,80 (X,Y,W,H)"), "{said}");
    let json = |after: &str| serde_json::from_str::<serde_json::Value>(&dir.add(&["--json", "--before", &old, "--after", after]).unwrap()).unwrap();
    let left = "Left out from revision 2, since it may no longer be true: the mark \"Button\". To show it, take it again and run add with --mark and all you sent now.";
    assert_eq!(json(&new), serde_json::json!({ "repo": "acme/shop", "pr": 7, "revision": 3, "new": true, "changed": [[200, 200, 80, 80]], "notes": [left] }));
    let same = json(&old);
    assert!(same["changed"] == serde_json::json!([]) && same["notes"][0].as_str().unwrap().contains("look the same"), "{same}");
}

#[test]
fn an_answer_is_found_by_the_short_name_only_if_it_is_clear() {
    let dir = Dir::new("short");
    let send = |repo: &str| cli::add(&strings(&["--repo", repo, "--pr", "7", "--title", "T", "--metric", "Load,2,1,ms"]), &dir.0).unwrap();
    let reply = |args: &[&str]| cli::reply(&strings(args), &dir.0);
    send("acme/shop");
    for args in [&["--repo", "shop", "--pr", "7"][..], &["--repo=ACME/Shop", "--pr=#7"], &["--pr", "https://github.com/acme/shop/pull/7"]] {
        assert_eq!(reply(args), Ok((2, "waiting".into())), "{args:?}");
    }
    // Never the answer about somebody else's.
    let e = reply(&["--repo", "other/shop", "--pr", "7"]).unwrap_err();
    assert!(e.contains("not in the inbox") && e.contains("acme/shop #7"), "{e}");
    assert!(reply(&["--repo", "other/shop", "--pr", "https://github.com/acme/shop/pull/7"]).is_err());
    send("other/shop");
    let e = reply(&["--repo", "shop", "--pr", "7"]).unwrap_err();
    assert!(e.contains("acme/shop or other/shop"), "{e}");
    let d = Decision { revision: 1, verdict: Verdict::Changes, requests: vec!["One\ntwo".into()], head: None, repo: None, merged: false, only: Vec::new() };
    inbox::answer(&inbox::folder(&dir.0, "acme/shop", 7), Some(&d)).unwrap();
    let (code, said) = reply(&["--json", "--repo", "acme/shop", "--pr", "7"]).unwrap();
    let v: serde_json::Value = serde_json::from_str(&said).unwrap();
    assert_eq!((code, v), (0, serde_json::json!({ "repo": "acme/shop", "pr": 7, "answer": "changes", "requests": ["One\ntwo"], "revision": 1 })));
    let (code, said) = reply(&["--repo", "other/shop", "--pr", "7", "--json"]).unwrap();
    assert!(code == 2 && said.contains(r#""answer":"waiting""#));
}

#[test]
fn an_option_without_its_value_does_not_take_the_next_one() {
    let dir = Dir::new("value");
    let e = cli::add(&strings(&["--repo", "acme/shop", "--pr", "7", "--title", "--ask", "Bigger", "--metric", "Load,2,1,ms"]), &dir.0).unwrap_err();
    assert_eq!(e, "--title needs a value");
    let e = cli::add(&strings(&["--repo", "acme/shop", "--pr", "7", "--title", "--ask=Bigger", "--metric", "Load,2,1,ms"]), &dir.0).unwrap_err();
    assert_eq!(e, "--title needs a value");
    let e = cli::add(&strings(&["--repo", "acme/shop", "--pr", "7", "--title", "T", "--metric", "Load,2,1,ms", "--json=false"]), &dir.0).unwrap_err();
    assert_eq!(e, "--json takes no value");
    assert!(cli::add(&strings(&["--repo", "acme/shop", "--pr", "0", "--title", "T", "--metric", "Load,2,1,ms"]), &dir.0).is_err());
    assert!(cli::add(&strings(&["--repo", "acme/shop", "--pr", "##7", "--title", "T", "--metric", "Load,2,1,ms"]), &dir.0).is_err());
    dir.add(&["--metric=Load,2,1,ms", "--ask=a=b"]).unwrap();
    assert_eq!(inbox::load_all(&dir.0)[0].ask, "a=b");
    // `-h` / `--help` as an option value is not treated as asking for help.
    assert_eq!(cli::run(&strings(&["add", "--title", "-h", "--repo", "acme/shop", "--pr", "0"])), Some(1));
    assert_eq!(cli::run(&strings(&["add", "--title", "--help", "--repo", "acme/shop", "--pr", "0"])), Some(1));
    for args in [&["add", "--help"][..], &["reply", "-h"], &["help", "add"], &["add", "--json", "--help"]] {
        assert_eq!(cli::run(&strings(args)), Some(0), "{args:?}");
    }
    // Case-insensitive owner/name on rev 2 updates the existing folder instead of making a second one.
    let said = cli::add(&strings(&["--repo", "ACME/Shop", "--pr", "7", "--metric", "Load,2,1,ms"]), &dir.0).unwrap();
    assert!(said.contains("acme/shop #7") && inbox::load_all(&dir.0).len() == 1, "{said}");
    // Where the disk ignores capitals, as on macOS, the other spelling opens the same folder: the name stays.
    let dir3 = Dir::new("same-folder");
    dir3.add(&["--metric=Load,2,1,ms"]).unwrap();
    std::fs::rename(inbox::folder(&dir3.0, "acme/shop", 7), inbox::folder(&dir3.0, "ACME/Shop", 7)).unwrap();
    assert_eq!(inbox::whole(&dir3.0, "ACME/Shop", 7), Ok("acme/shop".into()));
    // Wait resolves canonical repo when a decision arrives mid-wait.
    let dir2 = Dir::new("wait-case");
    let d_dir = inbox::folder(&dir2.0, "Acme/Shop", 9);
    let d = Decision { revision: 0, verdict: Verdict::Approved, requests: vec![], head: None, repo: Some("Acme/Shop".into()), merged: false, only: Vec::new() };
    inbox::answer(&d_dir, Some(&d)).unwrap();
    let (code, said) = cli::reply(&strings(&["--repo", "shop", "--pr", "9", "--json"]), &dir2.0).unwrap();
    let v: serde_json::Value = serde_json::from_str(&said).unwrap();
    assert_eq!((code, v["repo"].as_str(), v["answer"].as_str()), (0, Some("Acme/Shop"), Some("approved")));
}

#[test]
fn a_short_name_in_other_capitals_is_the_story_its_folder_has() {
    let dir = Dir::new("short-case");
    let send = |repo: &str| cli::add(&strings(&["--repo", repo, "--pr", "7", "--title", "T", "--metric", "Load,2,1,ms"]), &dir.0).unwrap();
    send("shop");
    send("other/shop");
    // As a disk that ignores capitals opens it.
    std::fs::rename(inbox::usual(&dir.0, "shop", 7), inbox::usual(&dir.0, "SHOP", 7)).unwrap();
    assert_eq!(inbox::whole(&dir.0, "SHOP", 7), Ok("shop".into()));
    let (code, said) = cli::reply(&strings(&["--repo", "SHOP", "--pr", "7", "--json"]), &dir.0).unwrap();
    assert!(code == 2 && said.contains(r#""repo":"shop""#), "{said}");
}

#[test]
fn a_folder_in_other_capitals_keeps_its_story_and_its_answer() {
    // An inbox copied from a disk that ignores capitals to one that doesn't.
    for (repo, other, asked) in [("acme/shop", "ACME/Shop", "acme/shop"), ("acme/shop", "ACME/Shop", "ACME/Shop"), ("SHOP", "shop", "SHOP")] {
        let dir = Dir::new("moved");
        let args = |asked: &str| strings(&["--repo", asked, "--pr", "7", "--title", "T", "--metric", "Load,2,1,ms"]);
        cli::add(&args(repo), &dir.0).unwrap();
        let d = Decision { revision: 1, verdict: Verdict::Approved, requests: vec![], head: None, repo: None, merged: false, only: Vec::new() };
        inbox::answer(&inbox::folder(&dir.0, repo, 7), Some(&d)).unwrap();
        std::fs::rename(inbox::usual(&dir.0, repo, 7), inbox::usual(&dir.0, other, 7)).unwrap();
        assert_eq!(cli::reply(&strings(&["--repo", asked, "--pr", "7"]), &dir.0), Ok((0, "approved".into())), "{asked}");
        let said = cli::add(&args(asked), &dir.0).unwrap();
        assert!(said.contains("revision 2."), "{said}");
        let all = inbox::load_all(&dir.0);
        assert_eq!((all.len(), all[0].repo.as_str(), all[0].revision), (1, repo, 2), "{asked}");
        assert!(inbox::folder(&dir.0, repo, 7).join("story.json").is_file());
    }
}

/// Sends evidence about #5 of `repo`.
fn send_five(dir: &Dir, repo: &str, title: &str) -> Result<String, String> {
    cli::add(&strings(&["--repo", repo, "--pr", "5", "--title", title, "--metric", "Load,2,1,ms"]), &dir.0)
}

/// What an agent reads about #5 of `repo`, which also notes that it has it.
fn read_five(dir: &Dir, repo: &str) -> String {
    let mut out = Vec::new();
    cli::hand_over(&strings(&["--repo", repo, "--pr", "5"]), &dir.0, &mut out).unwrap();
    String::from_utf8(out).unwrap().trim_end().to_owned()
}

fn about_five(repo: Option<&str>, revision: u32, asks: &[&str]) -> Decision {
    let verdict = if asks.is_empty() { Verdict::Approved } else { Verdict::Changes };
    Decision { revision, verdict, requests: strings(asks), head: None, repo: repo.map(str::to_owned), merged: false, only: Vec::new() }
}

const ALIKE: [[&str; 2]; 3] = [["acme/my.app", "acme/my_app"], ["acme/my_app", "acme/my.app"], ["acme_my_app", "acme/my.app"]];

#[test]
fn repositories_with_names_alike_keep_their_own_story_and_answer() {
    for [first, second] in ALIKE {
        let dir = Dir::new("alike");
        assert!(send_five(&dir, first, "First").unwrap().contains("revision 1."));
        inbox::answer(&inbox::folder(&dir.0, first, 5), Some(&about_five(None, 1, &[]))).unwrap();
        // The other one isn't there, and must not be given this answer.
        assert!(cli::reply(&strings(&["--repo", second, "--pr", "5"]), &dir.0).unwrap_err().contains("not in the inbox"), "{second}");
        let said = send_five(&dir, second, "Second").unwrap();
        assert!(said.contains(&format!("Added {second} #5, revision 1.")), "{said}");
        assert_eq!((read_five(&dir, first), read_five(&dir, second)), ("approved".into(), "waiting".into()), "{first}");
        inbox::answer(&inbox::folder(&dir.0, second, 5), Some(&about_five(None, 1, &["Bigger"]))).unwrap();
        assert_eq!((read_five(&dir, first), read_five(&dir, second)), ("approved".into(), "changes\nBigger".into()), "{first}");
        // Each goes on where it was, also when it is written in other capitals.
        for (repo, title) in [(first.to_owned(), "First"), (second.to_uppercase(), "Second")] {
            let said = send_five(&dir, &repo, title).unwrap();
            // Nothing new to say about the approved one would be the same story again.
            assert!(said.contains("revision 2."), "{said}");
        }
        assert!(inbox::usual(&dir.0, first, 5).join("story.json").is_file(), "the first one stays where it was");
        let rt = start_with(&dir);
        let mut shown: Vec<_> = rt.state.prs.iter().filter(|p| p.id == 5).map(|p| (p.repo, p.title)).collect();
        shown.sort_by_key(|p| p.1);
        assert_eq!(shown, [(first, "First"), (second, "Second")]);
        // Deleting the first one's folder leaves the other where it is.
        std::fs::remove_dir_all(inbox::usual(&dir.0, first, 5)).unwrap();
        assert!(send_five(&dir, second, "Second, again").unwrap().contains("revision 3."));
    }
}

#[test]
fn a_request_without_evidence_does_not_touch_a_repository_with_a_name_alike() {
    for [first, second] in ALIKE {
        let dir = Dir::new("alike-asked");
        send_five(&dir, first, "First").unwrap();
        inbox::answer(&inbox::folder(&dir.0, first, 5), Some(&about_five(None, 1, &[]))).unwrap();
        let d = about_five(Some(second), 0, &["Bigger"]);
        inbox::answer(&inbox::folder(&dir.0, second, 5), Some(&d)).unwrap();
        assert_eq!(inbox::everything(&dir.0).asked, [(5, d)]);
        assert_eq!((read_five(&dir, first), read_five(&dir, second)), ("approved".into(), "changes\nBigger".into()));
        // The other way around: the request was there first.
        let dir = Dir::new("alike-asked-first");
        inbox::answer(&inbox::folder(&dir.0, second, 5), Some(&about_five(Some(second), 0, &["Bigger"]))).unwrap();
        send_five(&dir, first, "First").unwrap();
        assert_eq!((read_five(&dir, first), read_five(&dir, second)), ("waiting".into(), "changes\nBigger".into()));
        // How one ended says nothing about the other.
        let ended = inbox::There { repo: second.into(), state: crate::github::State::Merged, since: 0 };
        let at = inbox::folder(&dir.0, second, 5);
        inbox::answer(&at, None).unwrap();
        inbox::keep_there(&at, &ended).unwrap();
        assert_eq!(read_five(&dir, first), "waiting");
    }
}

#[test]
fn a_folder_from_before_that_two_repositories_shared_is_still_read() {
    let dir = Dir::new("alike-before");
    // As the version before left it: the story of one, and a request about the other.
    let (story, asked) = ("acme/my.app", "acme/my_app");
    send_five(&dir, story, "Story").unwrap();
    let at = dir.0.join("acme_my_app-5");
    let d = about_five(Some(asked), 0, &["Bigger"]);
    inbox::keep(&at, "decision.json", &d).unwrap();
    inbox::keep_there(&at, &inbox::There { repo: story.into(), state: crate::github::State::Merged, since: 0 }).unwrap();
    assert_eq!(inbox::everything(&dir.0).asked, [(5, d)]);
    assert_eq!(inbox::folder(&dir.0, asked, 5), at);
    // It has to be read before there is new evidence, and only once.
    assert!(send_five(&dir, asked, "Asked").unwrap_err().contains("has a request you haven't read"));
    assert_eq!(read_five(&dir, asked), "changes\nBigger");
    assert!(send_five(&dir, asked, "Asked").unwrap().contains("revision 1."));
    let all = inbox::load_all(&dir.0);
    assert_eq!(all.len(), 2, "the story that was there is not replaced");
    assert_eq!((read_five(&dir, asked), read_five(&dir, story)), ("waiting".into(), "merged".into()));
}

#[test]
fn the_window_does_not_take_how_another_repository_ended_for_this_one() {
    let dir = Dir::new("alike-ended");
    let (story, asked) = ("acme/my_app", "acme/my.app");
    send_five(&dir, story, "Story").unwrap();
    // A folder that both have, as the version before left it.
    let at = inbox::usual(&dir.0, story, 5);
    inbox::keep(&at, "decision.json", &about_five(Some(asked), 0, &["Bigger"])).unwrap();
    let ended = |repo: &str| {
        inbox::keep_there(&at, &inbox::There { repo: repo.into(), state: crate::github::State::Merged, since: 0 }).unwrap();
        start_with(&dir).state.ended(PRS.len()).map(|t| t.repo.clone())
    };
    assert_eq!(ended(asked), None);
    assert_eq!(ended(story).as_deref(), Some(story));
}

#[test]
fn a_request_that_arrives_right_before_add_saves_stays_in_its_own_folder() {
    let dir = Dir::new("alike-race");
    let (story, asked) = ("acme/my_app", "acme/my.app");
    let root = dir.0.clone();
    let (thread_tx, thread_rx) = std::sync::mpsc::channel();
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            cli::BEFORE_KEEP.with(|f| f.borrow_mut().take());
        }
    }
    let _clear = Clear;
    cli::BEFORE_KEEP.with(|f| {
        *f.borrow_mut() = Some(Box::new(move || {
            let held = {
                let lock = std::fs::File::options().create(true).truncate(false).write(true).open(root.join("answers.lock")).unwrap();
                lock.try_lock().is_err()
            };
            let (ready_tx, ready_rx) = std::sync::mpsc::channel();
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            let r = root.clone();
            let t = std::thread::spawn(move || {
                // As the window does: chooses the folder, then writes the answer.
                let at = inbox::folder(&r, asked, 5);
                ready_tx.send(()).unwrap();
                inbox::answer(&at, Some(&about_five(Some(asked), 0, &["Bigger"]))).unwrap();
                let _ = done_tx.send(());
            });
            ready_rx.recv().unwrap();
            // If `add` did not hold the lock, let the window finish before story.json is written.
            if !held {
                done_rx.recv().unwrap();
            }
            thread_tx.send(t).unwrap();
        }));
    });
    send_five(&dir, story, "Story").unwrap();
    drop(_clear);
    thread_rx.recv().unwrap().join().unwrap();
    assert_ne!(inbox::folder(&dir.0, story, 5), inbox::folder(&dir.0, asked, 5));
    // Answering the first pull request must not overwrite the request about the second.
    inbox::answer(&inbox::folder(&dir.0, story, 5), Some(&about_five(None, 1, &[]))).unwrap();
    assert_eq!((read_five(&dir, story), read_five(&dir, asked)), ("approved".into(), "changes\nBigger".into()));
    // Also when a review comes back late from GitHub after the folder was taken by `add`.
    let dir2 = Dir::new("alike-race-late");
    let stale = inbox::folder(&dir2.0, asked, 5);
    send_five(&dir2, story, "Story").unwrap();
    inbox::answer_late(&stale, &about_five(Some(asked), 0, &["Bigger"])).unwrap();
    assert_ne!(inbox::folder(&dir2.0, story, 5), inbox::folder(&dir2.0, asked, 5));
    assert_eq!(read_five(&dir2, asked), "changes\nBigger");
}

#[test]
fn a_request_for_the_same_pr_while_add_is_saving_is_never_lost() {
    let dir = Dir::new("same-pr-race");
    let repo = "acme/my_app";
    let root = dir.0.clone();
    let (thread_tx, thread_rx) = std::sync::mpsc::channel();
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            cli::BEFORE_KEEP.with(|f| f.borrow_mut().take());
        }
    }
    let _clear = Clear;
    cli::BEFORE_KEEP.with(|f| {
        *f.borrow_mut() = Some(Box::new(move || {
            let held = {
                let lock = std::fs::File::options().create(true).truncate(false).write(true).open(root.join("answers.lock")).unwrap();
                lock.try_lock().is_err()
            };
            let (ready_tx, ready_rx) = std::sync::mpsc::channel();
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            let r = root.clone();
            let t = std::thread::spawn(move || {
                let at = inbox::folder(&r, repo, 5);
                ready_tx.send(()).unwrap();
                let res = inbox::answer(&at, Some(&about_five(Some(repo), 0, &["Bigger"])));
                let _ = done_tx.send(());
                res
            });
            ready_rx.recv().unwrap();
            if !held {
                done_rx.recv().unwrap();
            }
            thread_tx.send(t).unwrap();
        }));
    });
    let added = send_five(&dir, repo, "Story");
    let answered = thread_rx.recv().unwrap().join().unwrap();
    // Either the request landed first and `add` refused, or `add` saved first and the stale answer was refused:
    // both must never succeed together and hide a revision-0 request behind revision 1.
    match (added, answered) {
        (Ok(_), Err(e)) => assert!(e.to_string().contains("changed in the meantime"), "{e}"),
        (Err(e), Ok(())) => {
            assert!(e.contains("has a request you haven't read"), "{e}");
            assert_eq!(read_five(&dir, repo), "changes\nBigger");
        }
        (Ok(_), Ok(())) => panic!("both add and the rev-0 request succeeded; reply says {:?}", read_five(&dir, repo)),
        (Err(a), Err(b)) => panic!("both failed: add={a}, answer={b}"),
    }
}

#[test]
fn a_request_in_other_capitals_or_short_name_while_add_is_saving_is_never_lost() {
    for (sent, asked) in [("acme/app", "Acme/App"), ("app", "Acme/App")] {
        // Concurrent race: either the request lands first and `add` refuses, or `add` saves first
        // and the stale rev-0 answer is refused.
        let dir = Dir::new("case-race");
        let root = dir.0.clone();
        let (thread_tx, thread_rx) = std::sync::mpsc::channel();
        struct Clear;
        impl Drop for Clear {
            fn drop(&mut self) {
                cli::BEFORE_KEEP.with(|f| f.borrow_mut().take());
            }
        }
        let _clear = Clear;
        let asked_owned = asked.to_owned();
        cli::BEFORE_KEEP.with(|f| {
            *f.borrow_mut() = Some(Box::new(move || {
                let held = {
                    let lock = std::fs::File::options().create(true).truncate(false).write(true).open(root.join("answers.lock")).unwrap();
                    lock.try_lock().is_err()
                };
                let (ready_tx, ready_rx) = std::sync::mpsc::channel();
                let (done_tx, done_rx) = std::sync::mpsc::channel();
                let (r, asked) = (root.clone(), asked_owned.clone());
                let t = std::thread::spawn(move || {
                    let at = inbox::folder(&r, &asked, 5);
                    ready_tx.send(()).unwrap();
                    let res = inbox::answer(&at, Some(&about_five(Some(&asked), 0, &["Bigger"])));
                    let _ = done_tx.send(());
                    res
                });
                ready_rx.recv().unwrap();
                if !held {
                    done_rx.recv().unwrap();
                }
                thread_tx.send(t).unwrap();
            }));
        });
        let added = send_five(&dir, sent, "Story");
        let answered = thread_rx.recv().unwrap().join().unwrap();
        drop(_clear);
        match (added, answered) {
            (Ok(_), Err(e)) => assert!(e.to_string().contains("changed in the meantime"), "{sent}/{asked}: {e}"),
            (Err(e), Ok(())) => {
                assert!(e.contains("has a request you haven't read"), "{sent}/{asked}: {e}");
                assert_eq!((read_five(&dir, sent), read_five(&dir, asked)), ("changes\nBigger".into(), "changes\nBigger".into()), "{sent}/{asked}");
            }
            (Ok(_), Ok(())) => panic!("{sent}/{asked}: both add and the rev-0 request succeeded"),
            (Err(a), Err(b)) => panic!("{sent}/{asked}: both failed: add={a}, answer={b}"),
        }

        // Deterministic sequential check: `add` finished just before the window answered rev 0.
        let dir2 = Dir::new("case-seq");
        send_five(&dir2, sent, "Story").unwrap();
        let err = inbox::answer(&inbox::usual(&dir2.0, asked, 5), Some(&about_five(Some(asked), 0, &["Bigger"]))).unwrap_err();
        assert!(err.to_string().contains("changed in the meantime"), "{sent}/{asked}: {err}");
        let folders = std::fs::read_dir(&dir2.0).unwrap().flatten().filter(|e| e.path().is_dir()).count();
        assert_eq!(folders, 1, "{sent}/{asked}: stale answer must not create a second folder");
    }

    // One that the window had time to read, and still shows apart, doesn't block the answer for good.
    let dir = Dir::new("short-apart");
    send_five(&dir, "app", "Story").unwrap();
    let old = inbox::Story::load(&dir.0, "app", 5).unwrap();
    inbox::Story { added: old.added - 120, ..old }.save(&dir.0).unwrap();
    inbox::answer(&inbox::folder(&dir.0, "Acme/App", 5), Some(&about_five(Some("Acme/App"), 0, &["Bigger"]))).unwrap();
    assert_eq!(read_five(&dir, "Acme/App"), "changes\nBigger");

    // When two open pull requests on GitHub share the short name, an unrelated short-name story
    // will not attach to either and must not block answering them.
    let dir = Dir::new("short-ambiguous");
    send_five(&dir, "app", "Story").unwrap();
    let pull = |repo: &str| crate::github::Pull {
        repo: repo.into(),
        from: Some(repo.into()),
        number: 5,
        head_sha: "abc".into(),
        base_sha: String::new(),
        base: "main".into(),
        title: "T".into(),
        body: String::new(),
        author: "me".into(),
        mine: true,
        draft: false,
        url: format!("https://github.com/{repo}/pull/5"),
        opened: 0,
        updated: 0,
        additions: 0,
        deletions: 0,
        files: 0,
        touched: Default::default(),
        ci: crate::github::Ci::Pass,
        fits: crate::github::Fits::Yes,
        review: crate::github::Review::None,
    };
    let gh = dir.0.join("github");
    std::fs::create_dir_all(&gh).unwrap();
    inbox::keep(
        &gh,
        "inbox.json",
        &crate::github::Inbox { login: "me".into(), read: 0, pulls: vec![pull("Acme/App"), pull("Beta/App")], more: 0, refused: None, forks: true },
    )
    .unwrap();
    inbox::answer(&inbox::folder(&dir.0, "Acme/App", 5), Some(&about_five(Some("Acme/App"), 0, &["Bigger"]))).unwrap();
    assert_eq!(read_five(&dir, "Acme/App"), "changes\nBigger");

    // One sent from another owner blocks nobody else, and one from the same still does.
    for (owner, blocks) in [("Acme/App", false), ("beta/app", true)] {
        let dir = Dir::new(&format!("short-owned-{blocks}"));
        send_five(&dir, "app", "Story").unwrap();
        inbox::Story { owner: Some(owner.into()), ..inbox::Story::load(&dir.0, "app", 5).unwrap() }.save(&dir.0).unwrap();
        let gh = dir.0.join("github");
        std::fs::create_dir_all(&gh).unwrap();
        inbox::keep(&gh, "inbox.json", &crate::github::Inbox { pulls: vec![pull("Beta/App")], ..Default::default() }).unwrap();
        let done = inbox::answer(&inbox::folder(&dir.0, "Beta/App", 5), Some(&about_five(Some("Beta/App"), 0, &["Bigger"])));
        assert_eq!(done.is_err(), blocks, "{owner}");
    }
}

#[test]
fn existing_folders_in_other_capitals_are_read_and_kept_apart() {
    // 1. An existing story folder in other capitals is found by `folder`, `reply`, `add` and the window.
    let dir = Dir::new("other-case-story");
    send_five(&dir, "acme/shop", "First").unwrap();
    let d = about_five(None, 1, &["Bigger"]);
    inbox::answer(&inbox::folder(&dir.0, "acme/shop", 5), Some(&d)).unwrap();
    std::fs::rename(inbox::usual(&dir.0, "acme/shop", 5), inbox::usual(&dir.0, "ACME/Shop", 5)).unwrap();
    assert_eq!(inbox::folder(&dir.0, "acme/shop", 5), inbox::folder(&dir.0, "ACME/Shop", 5));
    assert_eq!(inbox::everything(&dir.0).stories.len(), 1);
    assert_eq!(inbox::everything(&dir.0).stories[0].1.as_ref(), Some(&d));
    assert_eq!((read_five(&dir, "acme/shop"), read_five(&dir, "ACME/Shop")), ("changes\nBigger".into(), "changes\nBigger".into()));
    assert!(send_five(&dir, "ACME/Shop", "Second").unwrap().contains("revision 2."));
    assert_eq!(inbox::load_all(&dir.0).len(), 1);
    let rt = start_with(&dir);
    assert!(rt.state.prs.iter().any(|p| p.id == 5 && p.repo == "acme/shop" && p.title == "Second"));

    // 2. An existing rev-0 request in other capitals is found by both spellings.
    let dir2 = Dir::new("other-case-asked");
    let asked = about_five(Some("Acme/Shop"), 0, &["Bigger"]);
    inbox::answer(&inbox::folder(&dir2.0, "Acme/Shop", 5), Some(&asked)).unwrap();
    assert_eq!(inbox::asked(&dir2.0, "acme/shop", 5), Some(asked.clone()));
    assert_eq!(inbox::asked(&dir2.0, "Acme/Shop", 5), Some(asked));
    assert_eq!((read_five(&dir2, "acme/shop"), read_five(&dir2, "Acme/Shop")), ("changes\nBigger".into(), "changes\nBigger".into()));

    // 3. `Acme/My.App` and `acme/my_app` stay separate across case differences.
    let dir3 = Dir::new("other-case-alike");
    send_five(&dir3, "Acme/My.App", "Dot").unwrap();
    send_five(&dir3, "acme/my_app", "Under").unwrap();
    assert_ne!(inbox::folder(&dir3.0, "Acme/My.App", 5), inbox::folder(&dir3.0, "acme/my_app", 5));
    assert_eq!(inbox::folder(&dir3.0, "acme/my.app", 5), inbox::folder(&dir3.0, "Acme/My.App", 5));
    assert_eq!(inbox::folder(&dir3.0, "ACME/MY_APP", 5), inbox::folder(&dir3.0, "acme/my_app", 5));
    assert!(send_five(&dir3, "ACME/MY_APP", "Under 2").unwrap().contains("revision 2."));
    assert_eq!(inbox::load_all(&dir3.0).len(), 2);

    // 4. A legacy shared folder in other capitals still lets the second repo read its request and move to its own folder.
    let dir4 = Dir::new("other-case-shared");
    send_five(&dir4, "Acme/My.App", "Dot").unwrap();
    let shared = inbox::folder(&dir4.0, "Acme/My.App", 5);
    inbox::keep(&shared, "decision.json", &about_five(Some("acme/my_app"), 0, &["Bigger"])).unwrap();
    assert!(send_five(&dir4, "acme/my_app", "Under").unwrap_err().contains("has a request you haven't read"));
    assert_eq!(read_five(&dir4, "acme/my_app"), "changes\nBigger");
    assert!(send_five(&dir4, "acme/my_app", "Under").unwrap().contains("revision 1."));
    assert_eq!(inbox::load_all(&dir4.0).len(), 2);

    // 5. On case-sensitive disks, pre-existing split folders are still read without deleting or mixing them.
    let probe_a = dir.0.join("case_probe_a");
    let probe_b = dir.0.join("CASE_PROBE_A");
    std::fs::create_dir(&probe_a).unwrap();
    let case_sensitive = std::fs::create_dir(&probe_b).is_ok();
    if case_sensitive {
        // Two different alike repos that happened to have different-case usual folders.
        let dir5 = Dir::new("legacy-two-alike");
        let a = inbox::usual(&dir5.0, "Acme/My.App", 5);
        let b = inbox::usual(&dir5.0, "acme/my_app", 5);
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let story = |repo: &str| inbox::Story {
            owner: None,
            repo: repo.into(),
            pr: 5,
            title: repo.into(),
            ask: String::new(),
            agent: "a".into(),
            revision: 1,
            added: 1,
            before: None,
            after: None,
            regions: Vec::new(),
            named: false,
            metrics: vec![inbox::Number { name: "Load".into(), before: 2.0, after: 1.0, unit: "ms".into(), up: false }],
        };
        inbox::keep(&a, "story.json", &story("Acme/My.App")).unwrap();
        inbox::keep(&b, "story.json", &story("acme/my_app")).unwrap();
        assert_eq!(inbox::folder(&dir5.0, "acme/my.app", 5), a);
        assert_eq!(inbox::folder(&dir5.0, "ACME/MY_APP", 5), b);

        // Same repo already split before this fix: neither folder is deleted, and `whole` does not error.
        let dir6 = Dir::new("legacy-split");
        send_five(&dir6, "acme/app", "Story").unwrap();
        let other = inbox::usual(&dir6.0, "Acme/App", 5);
        std::fs::create_dir_all(&other).unwrap();
        inbox::keep(&other, "decision.json", &about_five(Some("Acme/App"), 0, &["Bigger"])).unwrap();
        assert!(inbox::whole(&dir6.0, "Acme/App", 5).is_ok());
        assert_eq!(read_five(&dir6, "Acme/App"), "changes\nBigger");
        assert_eq!(read_five(&dir6, "acme/app"), "waiting");
    }
}

#[test]
fn concurrent_adds_with_proof_leave_one_story_and_keep_requests() {
    let dir = Dir::new("concurrent-proven");
    let count = 6;
    let start = std::sync::Barrier::new(count);
    let mut revs: Vec<u64> = std::thread::scope(|s| {
        let adds: Vec<_> = (0..count as u32)
            .map(|i| {
                let (dir, start) = (&dir, &start);
                s.spawn(move || {
                    let repo = match i % 3 {
                        0 => "acme/app",
                        1 => "app",
                        _ => "Acme/App",
                    };
                    let args = strings(&["--repo", repo, "--pr", "5", "--title", &format!("Rev {i}"), "--metric", &format!("Load,10,{i},ms"), "--json"]);
                    start.wait();
                    let mut err = Vec::new();
                    let said: serde_json::Value = serde_json::from_str(&cli::add_from(&args, &dir.0, Some("acme/app"), &mut err).unwrap()).unwrap();
                    said["revision"].as_u64().unwrap()
                })
            })
            .collect();
        adds.into_iter().map(|a| a.join().unwrap()).collect()
    });
    revs.sort();
    assert_eq!(revs, (1..=count as u64).collect::<Vec<_>>());
    let stories = inbox::load_all(&dir.0);
    assert_eq!((stories.len(), u64::from(stories[0].revision)), (1, count as u64));

    // Concurrent rev-1 request vs `add` with the other name (the folder is of `acme/app`).
    for (first, second) in [("acme/app", "app"), ("app", "acme/app")] {
        let dir = Dir::new("race-proven-rev1");
        let mut err = Vec::new();
        cli::add_from(&strings(&["--repo", first, "--pr", "5", "--title", "First", "--metric", "Load,2,1,ms"]), &dir.0, Some("acme/app"), &mut err).unwrap();
        let root = dir.0.clone();
        let (thread_tx, thread_rx) = std::sync::mpsc::channel();
        struct Clear;
        impl Drop for Clear {
            fn drop(&mut self) {
                cli::BEFORE_KEEP.with(|f| f.borrow_mut().take());
            }
        }
        let _clear = Clear;
        let first_owned = first.to_owned();
        cli::BEFORE_KEEP.with(|f| {
            *f.borrow_mut() = Some(Box::new(move || {
                let (ready_tx, ready_rx) = std::sync::mpsc::channel();
                let (r, first) = (root.clone(), first_owned.clone());
                let t = std::thread::spawn(move || {
                    let at = inbox::folder(&r, &first, 5);
                    ready_tx.send(()).unwrap();
                    inbox::answer(&at, Some(&about_five(None, 1, &["Bigger"])))
                });
                ready_rx.recv().unwrap();
                thread_tx.send(t).unwrap();
            }));
        });
        let added = cli::add_from(&strings(&["--repo", second, "--pr", "5", "--title", "Second", "--metric", "Load,2,0.5,ms"]), &dir.0, Some("acme/app"), &mut err);
        let answered = thread_rx.recv().unwrap().join().unwrap();
        drop(_clear);
        match (added, answered) {
            (Ok(_), Err(e)) => {
                assert!(e.to_string().contains("changed in the meantime"), "{first}/{second}: {e}");
                assert_eq!(inbox::load_all(&dir.0).len(), 1);
            }
            (Err(e), Ok(())) => {
                assert!(e.contains("has a request you haven't read"), "{first}/{second}: {e}");
                let (mut out, mut err2) = (Vec::new(), Vec::new());
                cli::hand_over_from(&strings(&["--repo", second, "--pr", "5"]), &dir.0, Some("acme/app"), &mut out, &mut err2).unwrap();
                assert_eq!(String::from_utf8(out).unwrap().trim_end(), "changes\nBigger");
                assert_eq!(inbox::load_all(&dir.0).len(), 1);
            }
            (Ok(_), Ok(())) => panic!("{first}/{second}: both add and rev-1 request succeeded"),
            (Err(a), Err(b)) => panic!("{first}/{second}: both failed: add={a}, answer={b}"),
        }
    }
}

#[test]
fn add_does_not_reopen_how_another_repository_ended_in_a_shared_folder() {
    let dir = Dir::new("alike-add-ended");
    let (story, asked) = ("acme/my_app", "acme/my.app");
    send_five(&dir, story, "Story").unwrap();
    // A folder that both share, as the version before left it, where the other repo was closed.
    let at = inbox::usual(&dir.0, story, 5);
    inbox::keep(&at, "decision.json", &about_five(Some(asked), 0, &["Bigger"])).unwrap();
    inbox::keep_there(&at, &inbox::There { repo: asked.into(), state: crate::github::State::Closed, since: 0 }).unwrap();
    assert_eq!(read_five(&dir, asked), "closed");
    // A new revision for the first repo must not mark the second repo as open again.
    assert!(send_five(&dir, story, "Story 2").unwrap().contains("revision 2."));
    assert_eq!(inbox::there(&at).map(|t| (t.repo, t.state)), Some((asked.into(), crate::github::State::Closed)));
    assert_eq!(read_five(&dir, asked), "closed");
    // Its own closed ending is still reopened when new evidence arrives.
    inbox::keep_there(&at, &inbox::There { repo: story.into(), state: crate::github::State::Closed, since: 0 }).unwrap();
    assert!(send_five(&dir, story, "Story 3").unwrap().contains("revision 3."));
    assert_eq!(inbox::there(&at).map(|t| (t.repo, t.state)), Some((story.into(), crate::github::State::Open)));
}

#[test]
fn a_repository_nobody_clashes_with_keeps_the_name_of_its_folder() {
    let dir = Dir::new("alone");
    for (repo, name) in [("acme/my.app", "acme_my_app-5"), ("acme/shop", "acme_shop-5"), ("shop", "shop-5"), ("Acme/Web-x_y", "Acme_Web-x_y-5")] {
        let at = dir.0.join(name);
        assert_eq!(inbox::folder(&dir.0, repo, 5), at);
        send_five(&dir, repo, "T").unwrap();
        inbox::answer(&at, Some(&about_five(None, 1, &["Bigger"]))).unwrap();
        inbox::keep_there(&at, &inbox::There { repo: repo.into(), state: crate::github::State::Open, since: 0 }).unwrap();
        assert_eq!((inbox::folder(&dir.0, repo, 5), read_five(&dir, repo)), (at.clone(), "changes\nBigger".into()));
        assert!(send_five(&dir, repo, "T").unwrap().contains("revision 2.") && at.join("story.json").is_file());
    }
    let folders = dir.0.read_dir().unwrap().flatten().filter(|e| e.path().is_dir()).count();
    assert_eq!(folders, 4);
}

#[test]
fn a_capture_taller_than_the_decoder_takes_by_default_opens() {
    let dir = Dir::new("tall");
    let png = dir.0.join("tall.png");
    std::fs::write(&png, white_png(64, 9000)).unwrap();
    dir.add(&["--after", png.to_str().unwrap(), "--mark", "0,8800,60,60,Footer"]).unwrap();
    let mut rt = start_with(&dir);
    assert!(rt.state.shots[1].as_ref().unwrap().wait().is_ok());
    settle(&mut rt);
    assert!(rt.presented("mark-spot-0").is_none_or(|r| r.0[1] > 900.0), "it is far below");
    press(&mut rt, "n");
    let [_, y, _, h] = rect(&rt, "mark-spot-0");
    assert!(y > 48.0 && y + h < 900.0, "{y}");
}

#[test]
fn the_longest_capture_that_add_takes_opens_in_the_window() {
    let dir = Dir::new("longest");
    let png = dir.0.join("longest.png");
    for (w, h) in [(64, shoot::SIDE), (shoot::SIDE, 64)] {
        std::fs::write(&png, white_png(w, h)).unwrap();
        dir.add(&["--after", png.to_str().unwrap()]).unwrap();
        let rt = start_with(&dir);
        assert!(rt.state.shots[1].as_ref().unwrap().wait().is_ok(), "{w}x{h}");
    }
}

#[test]
fn looking_closer_keeps_the_place_in_every_mode() {
    let mut rt = start();
    let fitted = rect(&rt, "frame-after");
    press(&mut rt, "+");
    press(&mut rt, "+");
    assert_eq!(rt.state.zoom, 2.0);
    // It starts at the finding pointed at, inside the same room.
    let (at, spot, frame) = (rt.state.at, rect(&rt, "mark-0"), rect(&rt, "frame-after"));
    assert!(frame[2] <= fitted[2] + 0.5, "{frame:?}");
    assert!(overlaps(spot, frame), "{spot:?} {frame:?}");
    press(&mut rt, "b");
    press(&mut rt, "b");
    assert_eq!((rt.state.at, rt.state.zoom), (at, 2.0));
    assert_eq!(rect(&rt, "mark-0")[..2], spot[..2]);
    // Next to each other, both sides show the same part.
    press(&mut rt, "s");
    assert_eq!(rt.state.at, at);
    let from = |rt: &Rt, side: &str, mark: &str| rect(rt, mark)[0] - rect(rt, side)[0];
    assert!((from(&rt, "frame-before", "ghost") - from(&rt, "frame-after", "mark-0") - 3.0).abs() < 0.6);
    press(&mut rt, "0");
    assert_eq!(rt.state.zoom, 1.0);
    assert!(rt.presented("pan").is_none());
    press(&mut rt, "-");
    assert_eq!(rt.state.zoom, 1.0);
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

#[test]
fn a_close_capture_moves_with_the_hand_the_wheel_and_the_keys() {
    let mut rt = start();
    for _ in 0..3 {
        click(&mut rt, "zoom-in");
    }
    assert_eq!(rt.state.zoom, 3.0);
    let [x, y, w, h] = rect(&rt, "frame-after");
    let (cx, cy) = (x + w * 0.25, y + h * 0.3);
    let (at, split) = (rt.state.at, rt.state.split);
    rt.pointer_down(cx, cy);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(cx + 90.0, cy + 40.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(cx + 90.0, cy + 40.0);
    settle(&mut rt);
    let dragged = rt.state.at;
    assert!(dragged[0] < at[0] && dragged[1] < at[1], "{at:?} {dragged:?}");
    assert_eq!(rt.state.split, split, "the divider stays");

    let page = rect(&rt, "compare");
    rt.wheel(cx, cy, -60.0);
    settle(&mut rt);
    let up = rt.state.at[1];
    rt.wheel(cx, cy, 60.0);
    settle(&mut rt);
    assert!((rt.state.at[1] - up).abs() > 0.01, "the wheel moves the capture");
    assert_eq!(rect(&rt, "compare"), page, "not the page");

    let before = rt.state.at[0];
    let mut ev = KeyEvent::from(Key::Left);
    ev.mods.shift = true;
    rt.key(ev);
    settle(&mut rt);
    assert!(rt.state.at[0] < before);
    // The divider still answers where it is.
    rt.update(|s, _| s.split = 0.5);
    settle(&mut rt);
    rt.pointer_down(x + w * 0.5, cy);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x + w * 0.7, cy);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(x + w * 0.7, cy);
    settle(&mut rt);
    assert!((rt.state.split - 0.7).abs() < 0.02, "{}", rt.state.split);
}

#[test]
fn a_finding_can_be_pressed_and_reached_up_close() {
    let mut rt = start();
    press(&mut rt, "+");
    press(&mut rt, "+");
    press(&mut rt, "+");
    press(&mut rt, "n");
    assert_eq!(rt.state.focus, 1);
    assert!(overlaps(rect(&rt, "mark-1"), rect(&rt, "frame-after")));
    rt.update(|s, _| s.focus = 0);
    settle(&mut rt);
    click(&mut rt, "chip-1");
    assert_eq!(rt.state.focus, 1);
}

#[test]
fn zoom_keys_are_text_in_the_composer_and_every_capture_starts_whole() {
    let mut rt = start();
    press(&mut rt, "r");
    press(&mut rt, "+");
    press(&mut rt, "0");
    assert_eq!((rt.state.zoom, &*rt.state.note.text), (1.0, "+0"));
    key(&mut rt, Key::Escape);
    press(&mut rt, "=");
    assert_eq!(rt.state.zoom, 1.5);
    press(&mut rt, "j");
    assert_eq!(rt.state.zoom, 1.0);
}

#[test]
fn a_long_page_comes_back_to_where_it_was() {
    let dir = Dir::new("long-zoom");
    let png = dir.0.join("long.png");
    std::fs::write(&png, white_png(320, 2400)).unwrap();
    let png = png.to_str().unwrap();
    dir.add(&["--before", png, "--after", png, "--mark", "20,2000,60,60,Footer"]).unwrap();
    let mut rt = start_with(&dir);
    press(&mut rt, "n");
    let was = rect(&rt, "mark-spot-0");
    press(&mut rt, "+");
    press(&mut rt, "+");
    let [_, y, _, h] = rect(&rt, "mark-spot-0");
    assert!(y > 48.0 && y + h < 900.0, "{y}");
    press(&mut rt, "0");
    let now = rect(&rt, "mark-spot-0");
    assert!(now[1] > 48.0 && now[1] + now[3] < 900.0, "{was:?} {now:?}");
}

#[test]
fn the_chosen_theme_is_kept_and_the_system_decides_until_then() {
    let dir = Dir::new("theme");
    assert_eq!(inbox::theme(&dir.0), None);
    let mut rt = start();
    rt.state.prefs = Some(dir.0.clone());
    assert_eq!(rt.state.dark, None);
    click(&mut rt, "theme");
    let chosen = rt.state.dark;
    assert!(chosen.is_some());
    assert_eq!(inbox::theme(&dir.0), chosen);
    // It is not taken for a story, and a damaged file is as good as none.
    assert!(inbox::load_all(&dir.0).is_empty());
    std::fs::write(dir.0.join("settings.json"), "{").unwrap();
    assert_eq!(inbox::theme(&dir.0), None);
    // Without a place to keep it, the theme still changes and says so.
    let file = dir.0.join("file");
    std::fs::write(&file, "").unwrap();
    rt.state.prefs = Some(file);
    click(&mut rt, "theme");
    assert_ne!(rt.state.dark, chosen);
    assert!(rt.state.problem.is_some());
}

#[test]
fn ages_move_on_by_themselves_and_rest_in_between() {
    assert_eq!([0, 59, 60, 3599, 3600, 86399, 86400].map(data::next_age), [60, 1, 60, 1, 3600, 1, 86400]);
    let dir = Dir::new("ages");
    let png = dir.0.join("a.png");
    std::fs::write(&png, white_png(64, 64)).unwrap();
    dir.add(&["--after", png.to_str().unwrap()]).unwrap();
    let mut rt = start_with(&dir);
    rt.poll = Some(poll);
    settle(&mut rt);
    let due = rt.state.age_due;
    assert!(due > inbox::now() && due <= inbox::now() + 60);
    assert!(words(&mut rt).contains("just now"));
    // Between two changes nothing is asked for.
    settle(&mut rt);
    assert_eq!(rt.state.age_due, due);
    inbox::LATER.set(4 * 60);
    rt.advance_wall_time(Duration::from_secs(4 * 60));
    settle(&mut rt);
    let said = words(&mut rt);
    assert!(said.contains("4m ago"), "{said}");
    assert!(rt.state.age_due > due);
}

#[test]
fn the_notice_goes_by_itself_and_undo_still_works() {
    let mut rt = start();
    rt.poll = Some(poll);
    let wait = |rt: &mut Rt, secs: usize| {
        for _ in 0..secs * 60 {
            rt.frame(1.0 / 60.0);
        }
    };
    click(&mut rt, "pr-322");
    press(&mut rt, "m");
    wait(&mut rt, 7);
    assert!(rt.presented("toast").is_some(), "there is time to read it");
    wait(&mut rt, 4);
    assert!(rt.presented("toast").is_none());
    press(&mut rt, "z");
    assert_eq!(id(&rt), 322);
    assert_ne!(rt.state.status[4], Status::Merged);

    // Under the pointer or the keyboard it waits.
    press(&mut rt, "m");
    let [x, y, w, h] = rect(&rt, "toast");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    wait(&mut rt, 12);
    assert!(rt.presented("toast").is_some());
    rt.pointer_move(5.0, 5.0);
    // Walking there takes longer here than for a person.
    rt.state.notice_due = Some(f64::MAX);
    tab_to(&mut rt, "undo");
    rt.state.notice_due = Some(0.0);
    wait(&mut rt, 12);
    assert_eq!(focused(&rt), "undo");
    // Closing it by hand leaves the keyboard on the list.
    tab_to(&mut rt, "dismiss");
    key(&mut rt, Key::Enter);
    assert!(rt.presented("toast").is_none());
    assert_eq!(focused(&rt), format!("pr-{}", id(&rt)));
    assert_eq!(rt.state.status[4], Status::Merged);
}

#[test]
fn a_label_without_room_says_its_words_when_pointed_at() {
    let dir = Dir::new("labels");
    let png = dir.0.join("a.png");
    std::fs::write(&png, white_png(1000, 500)).unwrap();
    let png = png.to_str().unwrap();
    let (one, two) = ("60,200,120,30,The total now includes the tax", "60,240,120,30,Shipping is worked out before paying");
    let (three, four) = ("60,280,120,30,Coupons moved here", "60,320,120,30,The button says what it does");
    dir.add(&["--before", png, "--after", png, "--mark", one, "--mark", two, "--mark", three, "--mark", four]).unwrap();
    let mut rt = start_with(&dir);
    let chips: Vec<_> = (0..4).map(|i| rect(&rt, &format!("chip-spot-{i}"))).collect();
    for i in 0..4 {
        for j in 0..4 {
            assert!(i == j || !overlaps(chips[i], chips[j]), "labels {i} and {j}: {chips:?}");
            let mark = rect(&rt, &format!("mark-spot-{j}"));
            assert!(i == j || chips[i][2] < 30.0 || !overlaps(chips[i], mark), "label {i} on mark {j}: {chips:?}");
        }
    }
    let small = (0..4).find(|&i| chips[i][2] < 30.0).expect("one without room");
    let [x, y, w, h] = chips[small];
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    settle(&mut rt);
    assert!(rect(&rt, &format!("chip-spot-{small}"))[2] > 100.0);
    rt.pointer_move(5.0, 5.0);
    settle(&mut rt);
    assert!(rect(&rt, &format!("chip-spot-{small}"))[2] < 30.0);
    // The keyboard gets there too.
    for _ in 0..=small {
        press(&mut rt, "n");
    }
    assert!(rect(&rt, &format!("chip-spot-{small}"))[2] > 100.0);
}

type Json = serde_json::Value;

fn tree(rt: &Rt) -> Json {
    serde_json::from_str(&rt.accessibility_json().to_string()).unwrap()
}

/// Every element a screen reader is told about, in order.
fn told(v: &Json) -> Vec<&Json> {
    let mut out = vec![v];
    for c in v["children"].as_array().into_iter().flatten() {
        out.extend(told(c));
    }
    out
}

fn by_key<'a>(all: &[&'a Json], key: &str) -> &'a Json {
    all.iter().find(|n| n["key"] == key).unwrap_or_else(|| panic!("{key} is not in the tree"))
}

fn has(n: &Json, state: &str) -> bool {
    n["states"].as_array().is_some_and(|s| s.iter().any(|s| s == state))
}

#[test]
fn the_audit_finds_nothing_on_any_page() {
    use rune::{A11yAuditOptions, A11yAuditRule};
    let options = A11yAuditOptions::default().enable(A11yAuditRule::DanglingControls);
    let check = |rt: &Rt, at: &str| {
        let found: Vec<String> = rt.a11y_audit_with(&options).iter().map(|i| format!("{:?} {:?} {}", i.rule, i.key, i.detail)).collect();
        assert!(found.is_empty(), "{at}: {found:#?}");
    };
    for size in [(1440.0, 900.0), (960.0, 600.0)] {
        let mut rt = start_at(size);
        for (i, p) in PRS.iter().enumerate() {
            for tab in 0..p.evidence.len() {
                for sides in [false, true] {
                    rt.update(|s, _| {
                        s.open(i);
                        s.show(tab);
                        s.side_by_side = sides;
                    });
                    settle(&mut rt);
                    check(&rt, &format!("#{} tab {tab} sides {sides} at {size:?}", p.id));
                }
            }
        }
        for sides in [false, true] {
            rt.update(|s, _| {
                s.open(0);
                s.side_by_side = sides;
            });
            press(&mut rt, "+");
            assert!(rt.state.zoom > 1.0);
            check(&rt, &format!("zoomed, sides {sides} at {size:?}"));
        }
        rt.update(|s, _| {
            for (st, p) in s.status.iter_mut().zip(PRS) {
                if p.repo == "harbor-web" {
                    *st = Status::Merged;
                }
            }
            s.repo = Some("harbor-web");
            s.settle_selection();
        });
        settle(&mut rt);
        check(&rt, "an empty view");
        let t = tree(&rt);
        assert!(told(&t).iter().any(|n| n["role"] == "main" && n["name"] == "Nothing to decide in harbor-web"));
        rt.update(|s, _| {
            s.repo = None;
            s.status = PRS.iter().map(sample_status).collect();
            s.open(0);
        });
        press(&mut rt, "w");
        check(&rt, "what waits");
        press(&mut rt, "1");
        assert!(rt.state.shut);
        check(&rt, "no evidence open");
        press(&mut rt, "1");
        press(&mut rt, "[");
        check(&rt, "no sidebar");
        press(&mut rt, "[");
        click(&mut rt, "repos");
        check(&rt, "the repositories");
        rt.key(KeyEvent::from(Key::Escape));
        settle(&mut rt);
        press(&mut rt, "m");
        check(&rt, "confirming");
        press(&mut rt, "m");
        check(&rt, "merged");
        press(&mut rt, "z");
        press(&mut rt, "r");
        check(&rt, "composing");
    }
}

#[test]
fn figures_say_in_words_what_they_draw() {
    let mut rt = start();
    let figure = |rt: &mut Rt, pr: usize, key: &str| {
        rt.update(|s, _| s.open(pr));
        settle(rt);
        let t = tree(rt);
        let all = told(&t);
        let f = by_key(&all, key);
        assert_eq!(f["role"], "figure", "{key}");
        // What is drawn inside is not read out piece by piece.
        assert!(told(f).iter().all(|n| n["role"] != "image" && n["role"] != "label"), "{f:#}");
        f["description"].as_str().unwrap_or_default().to_owned()
    };
    let said = figure(&mut rt, 0, "interface");
    assert!(said.contains("Finding 1: All 1,284 rows") && said.contains("Finding 2: Nobody asked"), "{said}");
    let said = figure(&mut rt, 4, "chart");
    assert!(said.contains("Before: ") && said.contains("After: "), "{said}");
    assert!(figure(&mut rt, 2, "lane-before").contains("Nothing is sent again"));
    assert!(figure(&mut rt, 2, "lane-after").contains("charged twice"));
}

#[test]
fn names_carry_the_counts_and_shortcuts_that_are_seen() {
    let mut rt = start();
    let t = tree(&rt);
    let all = told(&t);
    let name = |k: &str| by_key(&all, k)["name"].as_str().unwrap().to_owned();
    assert_eq!(name("repos"), "All repositories");
    assert_eq!((name("waiting"), has(by_key(&all, "waiting"), "collapsed")), ("Waiting, 1".into(), true));
    assert!(name("tab-0").ends_with(", 2 findings"), "{}", name("tab-0"));
    assert_eq!((name("merge"), by_key(&all, "merge")["shortcut"].as_str()), ("Merge".into(), Some("M")));
    assert_eq!(by_key(&all, "finding-0")["description"], PRS[0].findings[0].place);
    assert_eq!(by_key(&all, "pr-482")["description"], format!("To decide, harbor-web #482, {} ago", PRS[0].age));
    assert_eq!(name("theme"), "Switch to light theme");
    assert!(has(by_key(&all, "toggle-side"), "expanded"));
    click(&mut rt, "theme");
    let t = tree(&rt);
    assert_eq!(by_key(&told(&t), "theme")["name"], "Switch to dark theme");
    press(&mut rt, "[");
    let t = tree(&rt);
    let all = told(&t);
    assert!(has(by_key(&all, "toggle-side"), "collapsed"));
    press(&mut rt, "[");
    click(&mut rt, "repos");
    let t = tree(&rt);
    assert_eq!(by_key(&told(&t), "nav-all")["name"], format!("All repositories, {} to decide", PRS.len() - 1));
}

#[test]
fn lists_and_tabs_have_their_own_roles() {
    let mut rt = start();
    press(&mut rt, "w");
    let t = tree(&rt);
    let all = told(&t);
    for (key, role) in [("list-rows", "list-box"), ("pr-482", "list-box-option"), ("finding-0", "list-box-option"), ("tab-0", "tab"), ("evidence-body", "tab-panel"), ("repos", "button")] {
        assert_eq!(by_key(&all, key)["role"], role, "{key}");
    }
    assert!(has(by_key(&all, "pr-482"), "selected") && has(by_key(&all, "finding-1"), "unselected"));
    assert!(by_key(&all, "tab-0")["controls"].as_array().is_some_and(|c| c.len() == 1));
    // Each list counts its own.
    let at: Vec<_> = all.iter().filter(|n| n["key"].as_str().is_some_and(|k| k.starts_with("pr-"))).map(|n| n["position"].as_u64()).collect();
    assert_eq!(at, (1..PRS.len() as u64).chain([1]).map(Some).collect::<Vec<_>>());
    assert_eq!((&by_key(&all, "list-rows")["setSize"], &by_key(&all, "waiting-rows")["setSize"]), (&(PRS.len() - 1).into(), &1.into()));
}

#[test]
fn letters_stay_shortcuts_while_a_list_has_the_focus() {
    let mut rt = start();
    tab_to(&mut rt, "pr-482");
    press(&mut rt, "j");
    let second = id(&rt);
    assert_ne!(second, 482);
    // Nothing is called this, and typing it must not go looking for a title either.
    press(&mut rt, "i");
    assert_eq!((id(&rt), focused(&rt)), (second, format!("pr-{second}")));
    press(&mut rt, "k");
    tab_to(&mut rt, "finding-0");
    press(&mut rt, "n");
    assert_eq!(rt.state.focus, 1);
    press(&mut rt, "m");
    assert!(rt.state.confirming);
}

#[test]
fn the_page_has_landmarks_and_headings() {
    let mut rt = start();
    press(&mut rt, "w");
    let t = tree(&rt);
    let all = told(&t);
    let named = |role: &str| all.iter().filter(|n| n["role"] == role).map(|n| n["name"].as_str().unwrap_or_default()).collect::<Vec<_>>();
    assert_eq!((named("region"), named("main")), (vec!["Pull requests"], vec![PRS[0].title]));
    let heads: Vec<_> = all.iter().filter(|n| n["role"] == "heading").map(|n| (n["name"].as_str().unwrap_or_default(), n["level"].as_u64())).collect();
    for h in [(PRS[0].title, Some(1)), ("To decide", Some(2))] {
        assert!(heads.contains(&h), "{h:?} in {heads:?}");
    }
    assert_eq!(heads.iter().filter(|h| h.1 == Some(1)).count(), 1);

    // F6 goes around them, and enters the list on the open PR.
    let mut stops = Vec::new();
    for _ in 0..2 {
        key(&mut rt, Key::Function(6));
        stops.push(focused(&rt));
    }
    stops.sort();
    assert_eq!(stops, ["later", "pr-482"]);

    press(&mut rt, "m");
    let t = tree(&rt);
    let q = told(&t).into_iter().find(|n| n["key"] == "merge-question").cloned().unwrap();
    assert_eq!(q["role"], "alert");
    assert!(has(&q, "live-assertive"));
    press(&mut rt, "m");
    let t = tree(&rt);
    assert!(has(by_key(&told(&t), "toast"), "live-polite"));
}

#[test]
fn captures_waiting_at_launch_are_decoded_at_the_size_of_the_window() {
    let dir = Dir::new("launch");
    let png = dir.0.join("wide.png");
    let (w, h) = (2880, 1800);
    std::fs::write(&png, rune::encode_png_rgba8(w, h, &page(w, h, &[]).rgba).unwrap()).unwrap();
    let png = png.to_str().unwrap();
    dir.add(&["--before", png, "--after", png]).unwrap();

    let mut app = App::new();
    app.root = dir.0.clone();
    let (tx, rx) = channel();
    app.arrivals = Some(rx);
    tx.send(inbox::load_all(&dir.0)).unwrap();
    // The folder is read before anything is drawn, so nobody knows the scale yet.
    let mut rt = Runtime::new(app, view::view, (1440.0, 900.0), Env::new(true, 1.0));
    rt.poll = Some(poll);
    settle(&mut rt);
    assert_eq!((rt.state.pr().id, rt.state.scale.get()), (7, 1.0));
    for i in rt.state.shots.iter().map(|i| i.as_ref().expect("a capture")) {
        i.wait().unwrap();
        assert_eq!(i.with_mip(0, |w, h, _| (w, h)), Some((1024, 640)));
    }
}

#[test]
fn captures_wait_for_cpu_boot_to_hand_over_or_settle() {
    let dir = Dir::new("cpu-boot-wait");
    let png = dir.0.join("shot.png");
    let (w, h) = (320, 200);
    std::fs::write(&png, rune::encode_png_rgba8(w, h, &page(w, h, &[[20, 20, 40, 40]]).rgba).unwrap()).unwrap();
    let png = png.to_str().unwrap();
    dir.add(&["--before", png, "--after", png]).unwrap();

    for settle_to_gpu in [true, false] {
        let mut app = App::new();
        app.root = dir.0.clone();
        let woke = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let w2 = woke.clone();
        app.wake = Some(Arc::new(move || w2.store(true, std::sync::atomic::Ordering::SeqCst)));
        let (tx, rx) = channel();
        app.arrivals = Some(rx);
        tx.send(inbox::load_all(&dir.0)).unwrap();

        let mut rt = Runtime::new(app, view::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.poll = Some(poll);
        rt.set_renderer_kind(rune::RendererKind::Cpu);
        settle(&mut rt);

        assert!(rt.state.cpu_boot.get(), "still booting on CPU");
        assert_eq!(rt.state.scale.get(), 0.0);
        assert!(rt.state.shots.iter().all(Option::is_none), "open captures wait for handover");
        assert!(rt.state.thumbs.borrow().is_empty(), "row thumbnails wait for handover");
        assert!(rt.state.files.borrow().is_empty(), "no PNG read during CPU boot");

        woke.store(false, std::sync::atomic::Ordering::SeqCst);
        if settle_to_gpu {
            rt.set_renderer_kind(rune::RendererKind::Gpu);
            rt.set_render_tier(Some(rune::RenderTier::HardwareGpu));
        } else {
            rt.set_render_tier(Some(rune::RenderTier::SoftwareCpu));
        }
        rt.frame(1.0 / 60.0);
        assert!(woke.load(std::sync::atomic::Ordering::SeqCst), "handover wakes poll to load shots");
        settle(&mut rt);
        wait_for_shots(&mut rt.state);
        settle(&mut rt);

        assert!(!rt.state.cpu_boot.get());
        assert_eq!(rt.state.scale.get(), 1.0);
        assert!(rt.state.shots.iter().all(Option::is_some), "captures load once settled");
        assert!(!rt.state.thumbs.borrow().is_empty(), "thumbnails load once settled");
    }
}

#[test]
fn every_row_shows_its_before_and_after_and_lets_go_of_what_left() {
    let dir = Dir::new("thumbs");
    let png = |name: &str, x: u32| {
        let at = dir.0.join(name);
        std::fs::write(&at, rune::encode_png_rgba8(320, 200, &page(320, 200, &[[x, 40, 60, 40]]).rgba).unwrap()).unwrap();
        at.to_string_lossy().into_owned()
    };
    let (a, b) = (png("a.png", 20), png("b.png", 200));
    for n in 0..60 {
        cli::add(&strings(&["--repo", "acme/shop", "--pr", &format!("{}", 100 + n), "--title", "Move the button", "--before", &a, "--after", &b]), &dir.0).unwrap();
    }
    let mut s = App::new();
    s.root = dir.0.clone();
    s.scale.set(1.0);
    s.receive(inbox::load_all(&dir.0));
    s.open(s.visible()[0]);
    let mut rt = Runtime::new(s, view::view, (1440.0, 900.0), Env::new(true, 1.0));
    rt.on_key = Some(on_key);
    settle(&mut rt);
    let first = format!("thumb-{}", rt.state.pr().key());
    let [x, _, w, h] = rect(&rt, &first);
    assert_eq!(([w, h], x < 340.0), (evidence::THUMB, true));
    for _ in 0..59 {
        rt.key(KeyEvent::from(Key::Text("j".into())));
        rt.frame(1.0 / 60.0);
    }
    // Going through the whole list keeps only what a window shows.
    assert!((1..=32).contains(&rt.state.thumbs.borrow().len()), "{}", rt.state.thumbs.borrow().len());

    // The smallest window needs the room for the words.
    let rt = start_at((960.0, 600.0));
    assert!(rt.presented(&format!("thumb-{}", rt.state.pr().key())).is_none());
}

#[test]
fn heavy_captures_are_read_one_at_a_time_and_all_get_there() {
    let dir = Dir::new("heavy");
    // Noise doesn't compress, like a photo: about 11 MB each.
    let mut x = 1u32;
    let noise: Vec<u8> = (0..2000 * 1400)
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            [x as u8, (x >> 8) as u8, (x >> 16) as u8, 255]
        })
        .collect();
    let png = rune::encode_png_rgba8(2000, 1400, &noise).unwrap();
    let most = 16 << 20;
    assert!(png.len() < most && png.len() * 2 > most, "{}", png.len());
    let at = |name: &str| dir.0.join(name).to_string_lossy().into_owned();
    std::fs::write(at("a.png"), &png).unwrap();
    std::fs::write(at("b.png"), &png).unwrap();
    for n in 0..3 {
        cli::add(&strings(&["--repo", "acme/shop", "--pr", &format!("{}", 100 + n), "--title", "Move the button", "--before", &at("a.png"), "--after", &at("b.png")]), &dir.0).unwrap();
    }
    let mut s = App::new();
    s.root = dir.0.clone();
    s.examples(false);
    s.receive(inbox::load_all(&dir.0));
    s.open(s.visible()[0]);
    s.hold_new.set(true);
    let mut rt = Runtime::new(s, view::view, (1440.0, 900.0), Env::new(true, 1.0));
    rt.poll = Some(poll);
    let asked = |rt: &Rt| {
        let mut all: Vec<Image> = rt.state.shots.iter().flatten().cloned().collect();
        all.extend(rt.state.thumbs.borrow().iter().flat_map(|t| t.shown.iter().flatten().cloned()));
        all
    };
    let thumbs_asked = |rt: &Rt| rt.state.thumbs.borrow().iter().flat_map(|t| t.shown.iter().flatten()).count();
    let finish_held = |rt: &Rt| {
        for i in asked(rt) {
            i.wait().unwrap();
        }
        rt.state.held_images.borrow_mut().clear();
    };

    // Frame 1 learns the window's scale; nothing heavy is read yet.
    rt.frame(1.0 / 60.0);
    assert!(asked(&rt).is_empty(), "scale was unknown before frame 1");
    let before_without_shot = rt.paint_subtree_at_scale("frame-before", 1.0).unwrap().instances.len();

    // Frame 2 asks for the open PR's after capture only: before waits, and row pictures wait too.
    rt.frame(1.0 / 60.0);
    assert!(rt.state.shots[1].is_some() && rt.state.shots[0].is_none(), "only one heavy capture at once");
    assert_eq!(thumbs_asked(&rt), 0, "open captures go before row pictures");
    finish_held(&rt);

    // Frame 3 asks for the open PR's before capture and redraws the view with it.
    rt.frame(1.0 / 60.0);
    assert!(rt.state.shots[0].is_some(), "the second capture is asked for once the first finishes");
    assert_eq!(thumbs_asked(&rt), 0, "row pictures still wait for the second open capture");
    finish_held(&rt);
    let before_with_shot = rt.paint_subtree_at_scale("frame-before", 1.0).unwrap().instances.len();
    assert!(before_with_shot > before_without_shot, "the second capture is drawn in frame-before ({before_without_shot} -> {before_with_shot})");

    // Each remaining frame asks for exactly one heavy row picture once the previous one finished.
    let mut had = asked(&rt).len();
    for _ in 0..10 {
        if had == 8 {
            break;
        }
        rt.frame(1.0 / 60.0);
        let now = asked(&rt).len();
        assert_eq!(now - had, 1, "asked for {} heavy files of {} bytes in one frame", now - had, png.len());
        had = now;
        finish_held(&rt);
    }
    let all = asked(&rt);
    assert_eq!(all.len(), 8, "all 2 open captures and 6 row pictures were read");
    assert!(all.iter().all(|i| i.is_ready() && i.error().is_none()));
}

#[test]
fn light_captures_are_read_at_most_two_at_a_time_and_all_get_there() {
    let dir = Dir::new("light-cap");
    let png = rune::encode_png_rgba8(320, 200, &page(320, 200, &[[40, 40, 80, 60]]).rgba).unwrap();
    assert!(png.len() < (1 << 20), "light capture: {} bytes", png.len());
    let at = |name: &str| dir.0.join(name).to_string_lossy().into_owned();
    std::fs::write(at("a.png"), &png).unwrap();
    std::fs::write(at("b.png"), &png).unwrap();
    for n in 0..3 {
        cli::add(&strings(&["--repo", "acme/shop", "--pr", &format!("{}", 100 + n), "--title", "Move the button", "--before", &at("a.png"), "--after", &at("b.png")]), &dir.0).unwrap();
    }
    let mut s = App::new();
    s.root = dir.0.clone();
    s.examples(false);
    s.receive(inbox::load_all(&dir.0));
    s.open(s.visible()[0]);
    // Hold newly requested images until the test releases them, so background decode speed
    // can never finish a file mid-frame and hide or break the concurrency cap.
    s.hold_new.set(true);
    let mut rt = Runtime::new(s, view::view, (1440.0, 900.0), Env::new(true, 1.0));
    rt.poll = Some(poll);
    let asked = |rt: &Rt| {
        let mut all: Vec<Image> = rt.state.shots.iter().flatten().cloned().collect();
        all.extend(rt.state.thumbs.borrow().iter().flat_map(|t| t.shown.iter().flatten().cloned()));
        all
    };
    let finish_held = |rt: &Rt| {
        for i in asked(rt) {
            i.wait().unwrap();
        }
        rt.state.held_images.borrow_mut().clear();
    };

    // Frame 1 learns the window's scale.
    rt.frame(1.0 / 60.0);
    assert!(asked(&rt).is_empty());

    // Frame 2 asks for both open captures together (under 16 MiB, at most 2), before any row pictures.
    rt.frame(1.0 / 60.0);
    assert!(rt.state.shots[0].is_some() && rt.state.shots[1].is_some(), "light open pair loads together");
    assert_eq!(rt.state.thumbs.borrow().iter().flat_map(|t| t.shown.iter().flatten()).count(), 0);
    finish_held(&rt);

    // Row pictures then arrive two per frame until all 8 are ready.
    let mut had = asked(&rt).len();
    for _ in 0..10 {
        if had == 8 {
            break;
        }
        rt.frame(1.0 / 60.0);
        let now = asked(&rt).len();
        assert_eq!(now - had, 2, "asked for {} light files in one frame", now - had);
        had = now;
        finish_held(&rt);
    }
    let all = asked(&rt);
    assert_eq!(all.len(), 8);
    assert!(all.iter().all(|i| i.is_ready() && i.error().is_none()));
}

#[test]
fn superseded_heavy_capture_still_counts_until_it_finishes() {
    let dir = Dir::new("superseded");
    let mut x = 7u32;
    let noise: Vec<u8> = (0..2000 * 1400)
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            [x as u8, (x >> 8) as u8, (x >> 16) as u8, 255]
        })
        .collect();
    let png = rune::encode_png_rgba8(2000, 1400, &noise).unwrap();
    let at = |name: &str| dir.0.join(name).to_string_lossy().into_owned();
    std::fs::write(at("a.png"), &png).unwrap();
    std::fs::write(at("b.png"), &png).unwrap();
    for n in 0..3 {
        cli::add(&strings(&["--repo", "acme/shop", "--pr", &format!("{}", 100 + n), "--title", "Move the button", "--before", &at("a.png"), "--after", &at("b.png")]), &dir.0).unwrap();
    }
    let mut s = App::new();
    s.root = dir.0.clone();
    s.examples(false);
    s.receive(inbox::load_all(&dir.0));
    s.open(s.visible()[0]);
    s.hold_new.set(true);
    let mut rt = Runtime::new(s, view::view, (1440.0, 900.0), Env::new(true, 1.0));
    rt.on_key = Some(on_key);
    rt.poll = Some(poll);

    // Frame 1 learns scale; Frame 2 starts PR #100's after capture.
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.shots[1].is_some() && rt.state.shots[0].is_none());
    let first_id = rt.state.shots[1].as_ref().unwrap().id();
    assert_eq!(rt.state.files.borrow().len(), 1);

    // Walk to PR #101 and #102 while PR #100's capture is still decoding: nothing new starts yet.
    for _ in 0..2 {
        rt.key(KeyEvent::from(Key::Text("j".into())));
        rt.frame(1.0 / 60.0);
        assert!(rt.state.shots[0].is_none() && rt.state.shots[1].is_none(), "superseded decode still holds the slot");
        assert_eq!(rt.state.files.borrow().len(), 1);
        assert_eq!(rt.state.files.borrow()[0].0.id(), first_id);
    }

    // Once PR #100's capture finishes, files drops it and PR #102's captures load one at a time.
    let in_flight: Vec<Image> = rt.state.files.borrow().iter().map(|(i, _)| i.clone()).collect();
    for i in in_flight {
        i.wait().unwrap();
    }
    rt.state.held_images.borrow_mut().clear();
    rt.frame(1.0 / 60.0);
    assert!(rt.state.shots[1].is_some() && rt.state.shots[0].is_none(), "PR #102's after capture starts once the old one finishes");
    assert_ne!(rt.state.shots[1].as_ref().unwrap().id(), first_id);
    rt.state.shots[1].as_ref().unwrap().wait().unwrap();
    rt.state.held_images.borrow_mut().clear();
    rt.frame(1.0 / 60.0);
    assert!(rt.state.shots[0].is_some(), "PR #102's before capture follows");
    rt.state.shots[0].as_ref().unwrap().wait().unwrap();
    rt.state.held_images.borrow_mut().clear();
    assert!(rt.state.shots.iter().flatten().all(|i| i.is_ready() && i.error().is_none()));
}

#[test]
fn row_pictures_load_when_an_update_switches_to_a_pr_without_captures() {
    let dir = Dir::new("switch-no-shots");
    let mut x = 11u32;
    let noise: Vec<u8> = (0..2000 * 1400)
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            [x as u8, (x >> 8) as u8, (x >> 16) as u8, 255]
        })
        .collect();
    let heavy = rune::encode_png_rgba8(2000, 1400, &noise).unwrap();
    let light = rune::encode_png_rgba8(320, 200, &page(320, 200, &[[40, 40, 80, 60]]).rgba).unwrap();
    let at = |name: &str| dir.0.join(name).to_string_lossy().into_owned();
    std::fs::write(at("ha.png"), &heavy).unwrap();
    std::fs::write(at("hb.png"), &heavy).unwrap();
    std::fs::write(at("la.png"), &light).unwrap();
    std::fs::write(at("lb.png"), &light).unwrap();

    // #100 has heavy captures, #101 and #102 have no captures (so when #100 leaves, #101 becomes
    // selected and #102's divider line changes, while #103's memo key stays completely unchanged).
    cli::add(&strings(&["--repo", "acme/shop", "--pr", "100", "--title", "Heavy open", "--before", &at("ha.png"), "--after", &at("hb.png")]), &dir.0).unwrap();
    cli::add(&strings(&["--repo", "acme/shop", "--pr", "101", "--title", "Metric one", "--metric", "Latency,20,10,ms"]), &dir.0).unwrap();
    cli::add(&strings(&["--repo", "acme/shop", "--pr", "102", "--title", "Metric two", "--metric", "Latency,20,10,ms"]), &dir.0).unwrap();
    cli::add(&strings(&["--repo", "acme/shop", "--pr", "103", "--title", "Light row", "--before", &at("la.png"), "--after", &at("lb.png")]), &dir.0).unwrap();

    let mut s = App::new();
    s.root = dir.0.clone();
    s.examples(false);
    s.loaded = true;
    let (tx, rx) = channel();
    s.arrivals = Some(rx);
    s.receive(inbox::load_all(&dir.0));
    let pr100 = s.visible().into_iter().find(|&i| s.prs[i].id == 100).unwrap();
    s.open(pr100);
    s.hold_new.set(true);
    let mut rt = Runtime::new(s, view::view, (1440.0, 900.0), Env::new(true, 1.0));
    rt.poll = Some(poll);

    // Frame 1 learns scale; Frame 2 starts #100's after capture while #103 stays memoized empty.
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.shots[1].is_some() && rt.state.shots[0].is_none());
    assert!(rt.state.thumbs_wait.get());
    assert_eq!(rt.state.thumbs.borrow().iter().flat_map(|t| t.shown.iter().flatten()).count(), 0);

    // Finish #100's after capture without stepping another frame: #100 still misses before, and
    // nothing is currently decoding. Then an arrival removes #100 and switches selection to #101
    // (no captures). Row #103's memo key didn't change, so its pictures only load if poll
    // invalidates row memos after the arrival.
    rt.state.shots[1].as_ref().unwrap().wait().unwrap();
    rt.state.held_images.borrow_mut().clear();
    rt.state.hold_new.set(false);
    let mut next = inbox::load_all(&dir.0);
    next.retain(|st| st.pr != 100);
    tx.send(next).unwrap();

    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.pr().id, 101);
    assert!(rt.state.captures().is_none());
    let loaded: Vec<Image> = rt.state.thumbs.borrow().iter().flat_map(|t| t.shown.iter().flatten().cloned()).collect();
    assert_eq!(loaded.len(), 2, "pending row #103 pictures must load in the arrival frame");
    for i in &loaded {
        i.wait().unwrap();
    }
    assert!(loaded.iter().all(|i| i.is_ready() && i.error().is_none()));
}

#[test]
fn tall_window_with_more_than_32_rows_loads_every_thumbnail_and_settles() {
    let dir = Dir::new("tall-45");
    let png = |name: &str, x: u32| {
        let at = dir.0.join(name);
        std::fs::write(&at, rune::encode_png_rgba8(240, 160, &page(240, 160, &[[x, 30, 50, 40]]).rgba).unwrap()).unwrap();
        at.to_string_lossy().into_owned()
    };
    let (a, b) = (png("a.png", 20), png("b.png", 150));
    for n in 0..45 {
        cli::add(&strings(&["--repo", "acme/shop", "--pr", &format!("{}", 100 + n), "--title", "Move the button", "--before", &a, "--after", &b]), &dir.0).unwrap();
    }
    let mut s = App::new();
    s.root = dir.0.clone();
    s.examples(false);
    s.receive(inbox::load_all(&dir.0));
    let mid = s.visible()[22];
    s.open(mid);
    // Nothing counts as read until the empty rows are measured, however fast it is.
    s.hold_new.set(true);
    let mut rt = Runtime::new(s, view::view, (1440.0, 3200.0), Env::new(true, 1.0));
    rt.poll = Some(poll);

    // Frame 1 learns scale and centers the list on PR #22 so > 32 rows around the middle are mounted.
    rt.frame(1.0 / 60.0);
    rt.update(|s, tx| {
        tx.scroll_center_in_instant("list", format!("pr-{}", s.pr().key()));
    });
    rt.frame(1.0 / 60.0);
    let visible_thumbs: Vec<String> = rt
        .state
        .visible()
        .into_iter()
        .map(|i| format!("thumb-{}", rt.state.prs[i].key()))
        .filter(|k| rt.presented(k).is_some())
        .collect();
    assert!(visible_thumbs.len() > 32, "expected > 32 mounted rows, got {}", visible_thumbs.len());
    // While shots are loading, thumbnails have no image layers yet (only frame, seam and border).
    let empty_instances = rt.paint_subtree_at_scale(&visible_thumbs[0], 1.0).unwrap().instances.len();
    rt.state.hold_new.set(false);
    rt.state.held_images.borrow_mut().clear();

    // Step frames until the window settles, waiting for each in-flight batch between frames.
    // Mounted rows keep `Pixels` alive in `ImageCache`, so rows evicted from `KEPT` (32) hit cache
    // already ready on the next pass instead of looping.
    let mut frames = 0;
    for _ in 0..80 {
        let pending: Vec<Image> = rt.state.files.borrow().iter().map(|(i, _)| i.clone()).collect();
        for i in pending {
            i.wait().unwrap();
        }
        rt.frame(1.0 / 60.0);
        frames += 1;
        if !rt.state.thumbs_wait.get() && rt.state.files.borrow().is_empty() && rt.state.still() {
            break;
        }
    }
    assert!(frames < 80, "window did not settle after {frames} frames");
    assert!(!rt.state.thumbs_wait.get() && rt.state.files.borrow().is_empty());

    // One more frame at rest must stay completely quiet.
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.thumbs_wait.get() && rt.state.files.borrow().is_empty());

    // Every mounted visible row (> 32 of them) must paint both before and after thumbnails.
    for key in &visible_thumbs {
        let count = rt.paint_subtree_at_scale(key, 1.0).unwrap().instances.len();
        assert!(count >= empty_instances + 2, "{key} only painted {count} instances (empty was {empty_instances})");
    }
}

#[test]
fn the_shortcuts_are_all_on_their_panel_and_none_acts_under_it() {
    let mut rt = start_at((960.0, 600.0));
    press(&mut rt, "?");
    rt.repeat_key(KeyEvent::from(Key::Text("?".into())));
    let found = rt.a11y_audit_with(&rune::A11yAuditOptions::default().enable(rune::A11yAuditRule::DanglingControls));
    assert!(found.is_empty(), "{found:#?}");
    let [x, y, w, h] = rect(&rt, "keys-panel");
    assert!(x >= 0.0 && y >= 0.0 && x + w <= 960.0 && y + h <= 600.0, "it fits in the smallest window: {:?}", [x, y, w, h]);
    let (open, count) = (id(&rt), rt.state.count(None));
    for k in ["j", "m", "a", "r", "h", "w", "s", "[", "u"] {
        press(&mut rt, k);
    }
    assert_eq!((id(&rt), rt.state.count(None), rt.state.composing, rt.state.confirming, rt.state.updates.open, rt.state.keys), (open, count, false, false, false, true));
    press(&mut rt, "?");
    assert!(!rt.state.keys);
    click(&mut rt, "keys");
    rt.key(KeyEvent::from(Key::Escape));
    settle(&mut rt);
    assert!(!rt.state.keys);

    // The README and the panel name the same keys.
    let read = include_str!("../README.md").split("## Shortcuts").nth(1).unwrap().split("## ").next().unwrap();
    let there: std::collections::BTreeSet<String> = read.lines().filter(|l| l.starts_with("| `")).flat_map(|l| l.split('|').nth(1).unwrap().split('`').skip(1).step_by(2).map(str::to_lowercase).collect::<Vec<_>>()).filter(|k| k != "⌘").collect();
    let here: std::collections::BTreeSet<String> = keys::KEYS.iter().flat_map(|g| g.1).flat_map(|k| k.0).filter(|k| **k != "arrows").map(|k| if *k == "⌘" { "ctrl".into() } else { k.to_lowercase() }).collect();
    assert_eq!(there, here);
}

#[test]
fn a_large_window_shows_larger_captures_read_at_that_size() {
    let dir = Dir::new("large");
    let png = |name: &str, there: &[[u32; 4]]| {
        let at = dir.0.join(name);
        std::fs::write(&at, rune::encode_png_rgba8(2560, 1600, &page(2560, 1600, there).rgba).unwrap()).unwrap();
        at.to_string_lossy().into_owned()
    };
    let (a, b) = (png("a.png", &[]), png("b.png", &[[1500, 40, 600, 400]]));
    cli::add(&strings(&["--repo", "acme/shop", "--pr", "1", "--title", "Move the button", "--before", &a, "--after", &b]), &dir.0).unwrap();
    let start = |size: (f32, f32)| {
        let mut s = App::new();
        s.root = dir.0.clone();
        s.scale.set(1.0);
        s.receive(inbox::load_all(&dir.0));
        s.open(PRS.len());
        let mut rt = Runtime::new(s, view::view, size, Env::new(true, 1.0));
        rt.poll = Some(poll);
        settle(&mut rt);
        rt
    };
    let read = |rt: &mut Rt| {
        while let Some(l) = rt.state.larger.clone() {
            assert!(rt.state.shots[1].is_some(), "what was there stays until the larger one is ready");
            for i in l.iter().flatten() {
                i.wait().unwrap();
            }
            settle(rt);
        }
        let shot = rt.state.shots[1].clone().unwrap();
        shot.wait().unwrap();
        (rect(rt, "frame-after")[2], shot.with_mip(0, |w, _, _| w as f32).unwrap())
    };
    let seen = |size: (f32, f32)| {
        let mut rt = start(size);
        let [_, y, _, h] = rect(&rt, "frame-after");
        assert!(y + h <= size.1, "all of it is in sight: {y} + {h} in {size:?}");
        read(&mut rt)
    };
    let (usual, large) = (seen((1440.0, 900.0)), seen((2400.0, 1350.0)));
    assert!(large.0 > usual.0 * 1.3, "{usual:?} {large:?}");
    assert!(usual.1 >= usual.0 && large.1 >= large.0 && usual.1 <= 1100.0, "no blurry capture, and no more pixels than needed: {usual:?} {large:?}");
    let between = seen((1920.0, 1080.0));
    assert!(between.1 >= between.0 && between.1 < large.1, "a window a little larger doesn't pay for the largest: {between:?}");

    // Growing while looking closer keeps every pixel, and reads the fitted ones once.
    let mut rt = start((1440.0, 900.0));
    read(&mut rt);
    // Near the top edge, where the change is.
    rt.update(|s, _| {
        s.zoom(1);
    });
    let (at, sharp) = (rt.state.at, rt.state.sharp[1].as_ref().map(Image::id));
    rt.set_viewport((2400.0, 1350.0), 1.0);
    settle(&mut rt);
    assert_eq!(read(&mut rt).1, large.1);
    assert!(sharp.is_some() && rt.state.sharp[1].as_ref().map(Image::id) == sharp);
    let mut wide = start((2400.0, 1350.0));
    wide.update(|s, _| {
        s.zoom(1);
    });
    assert!(at != [0.5, 0.5] && wide.state.at == at, "looking closer starts at the change in any window");

    // Maximized in one step, the frame that learns the new size asks for the one that reads it.
    let mut rt = start((1440.0, 900.0));
    read(&mut rt);
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = asked.clone();
    rt.state.wake = Some(std::sync::Arc::new(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }));
    rt.set_viewport((2400.0, 1350.0), 1.0);
    rt.frame(1.0 / 60.0);
    assert!(asked.load(std::sync::atomic::Ordering::Relaxed) > 0);
    settle(&mut rt);
    asked.store(0, std::sync::atomic::Ordering::Relaxed);
    settle(&mut rt);
    assert_eq!(asked.load(std::sync::atomic::Ordering::Relaxed), 0, "and only once");
}

#[test]
fn a_capture_on_screen_stays_when_its_file_is_gone_and_the_window_grows() {
    let dir = Dir::new("large-gone");
    let at = dir.0.join("after.png");
    std::fs::write(&at, rune::encode_png_rgba8(2560, 1600, &page(2560, 1600, &[]).rgba).unwrap()).unwrap();
    cli::add(&strings(&["--repo", "acme/shop", "--pr", "1", "--title", "Move the button", "--after", &at.to_string_lossy()]), &dir.0).unwrap();
    let mut s = App::new();
    s.root = dir.0.clone();
    s.scale.set(1.0);
    s.receive(inbox::load_all(&dir.0));
    s.open(PRS.len());
    let mut rt = Runtime::new(s, view::view, (1440.0, 900.0), Env::new(true, 1.0));
    rt.poll = Some(poll);
    settle(&mut rt);
    let shown = rt.state.shots[1].clone().unwrap();
    shown.wait().unwrap();
    // Also the copy kept with the story.
    let files = |d: &std::path::Path| std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()).collect::<Vec<_>>();
    let mut there = files(&dir.0);
    while let Some(p) = there.pop() {
        if p.is_dir() {
            there.extend(files(&p));
        } else if p.extension().is_some_and(|e| e == "png") {
            std::fs::remove_file(p).unwrap();
        }
    }
    rt.set_viewport((2400.0, 1350.0), 1.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.shots_size > 0, "it tries to read it larger");
    // It may have failed already.
    if let Some(l) = rt.state.larger.clone() {
        assert!(l[1].as_ref().unwrap().wait().is_err());
    }
    settle(&mut rt);
    assert!(rt.state.larger.is_none());
    assert_eq!(rt.state.shots[1].as_ref().map(Image::id), Some(shown.id()));
}

#[test]
fn the_repository_over_the_list_fits_in_the_sidebar() {
    for (size, long) in [(960.0, false), (1100.0, false), (1440.0, false), (960.0, true), (1100.0, true), (1440.0, true)] {
        let mut s = App::new();
        // A repository in another account with the same name shows both with the owner.
        let repo = "harbor-company/harbor-web-storefront";
        if long {
            for (at, repo) in [(0, repo), (1, "harbor/harbor-web-storefront")] {
                s.prs[at] = Box::leak(Box::new(data::Pr { repo, ..*s.prs[at] }));
            }
        }
        s.repo = Some(if long { repo } else { "harbor-web" });
        let mut rt = Runtime::new(s, view::view, (size, 600.0), Env::new(true, 1.0));
        settle(&mut rt);
        let ([sx, _, sw, _], [x, _, w, _]) = (rect(&rt, "sidebar"), rect(&rt, "repos"));
        assert!(w > 60.0 && x >= sx && x + w <= sx + sw, "{size} {long}: {x} + {w} in {sx} + {sw}");
        click(&mut rt, "repos");
        click(&mut rt, "nav-all");
        assert_eq!((rt.state.repo, rt.state.updates.open), (None, false));
    }
}

#[test]
fn a_row_picture_compares_a_change_at_the_edge_and_stays_small() {
    let dir = Dir::new("thumb-edge");
    let shot = |name: &str, [w, h]: [u32; 2]| {
        let at = dir.0.join(name);
        std::fs::write(&at, rune::encode_png_rgba8(w, h, &page(w, h, &[]).rgba).unwrap()).unwrap();
        (at, [w, h])
    };
    let capture = |before: Option<(std::path::PathBuf, [u32; 2])>, after, rect| {
        let marks = vec![data::Mark { spot: data::Spot::Changed, rect, label: "" }];
        Capture::Shots(Box::leak(Box::new(data::Shots { before, after, marks, published: false })))
    };
    let (wide, tall) = ([320, 200], [390, 8000]);
    for left in [0.0, 280.0] {
        let c = capture(Some(shot("a.png", wide)), shot("b.png", wide), [left, 80.0, 40.0, 40.0]);
        let k = evidence::thumb_width(c) / 320.0;
        assert!(((left + 20.0) * k - evidence::thumb_from(c)[0] - evidence::THUMB[0] / 2.0).abs() < 0.01, "the change is where before meets after");
    }
    // Without a before only the right half is there, so what is new has to be in it.
    let c = capture(None, shot("c.png", wide), [0.0, 80.0, 40.0, 40.0]);
    assert!(-evidence::thumb_from(c)[0] >= evidence::THUMB[0] / 2.0);
    // A published capture with no before is drawn whole and centered, never leaving blank space on the left.
    let published_alone = Capture::Shots(Box::leak(Box::new(data::Shots { before: None, after: shot("c.png", wide), marks: Vec::new(), published: true })));
    let k = evidence::thumb_width(published_alone) / 320.0;
    assert!((evidence::thumb_from(published_alone)[0] - (160.0 * k - evidence::THUMB[0] / 2.0)).abs() < 0.01);
    let published_edge = Capture::Shots(Box::leak(Box::new(data::Shots {
        before: None,
        after: shot("c.png", wide),
        marks: vec![data::Mark { spot: data::Spot::Changed, rect: [0.0, 80.0, 40.0, 40.0], label: "" }],
        published: true,
    })));
    assert_eq!(evidence::thumb_from(published_edge)[0], 0.0);

    let s = App::new();
    s.scale.set(2.0);
    for i in s.thumbs(capture(Some(shot("d.png", tall)), shot("e.png", tall), [0.0, 80.0, 40.0, 40.0])) {
        let i = i.expect("a picture");
        i.wait().unwrap();
        let (w, h) = i.with_mip(0, |w, h, _| (w, h)).unwrap();
        assert!(w * h <= 410_000, "{w}x{h}");
    }
}

#[test]
fn waiting_keeps_its_own_list_when_nothing_is_to_decide_and_returns_focus_on_close() {
    let mut rt = start();
    // Collapse Waiting while keyboard focus is inside waiting-list: focus moves to the open row.
    press(&mut rt, "w");
    let wait = rt.state.visible().into_iter().find(|&i| rt.state.group(i) == Some(Group::Waiting)).unwrap();
    let wait_key = format!("pr-{}", rt.state.prs[wait].key());
    tab_to(&mut rt, &wait_key);
    assert_eq!(focused(&rt), wait_key);
    // Waiting rows have no thumbnail even on a wide window.
    assert!(rt.presented(&format!("thumb-{}", rt.state.prs[wait].key())).is_none());
    press(&mut rt, "w");
    assert!(!rt.state.waiting_open);
    assert_eq!(focused(&rt), format!("pr-{}", rt.state.pr().key()));

    // When To decide is empty and Waiting is open, Waiting still uses waiting-rows and keeps F6 landmark entry.
    for i in 0..rt.state.prs.len() {
        if rt.state.group(i) == Some(Group::Decide) {
            rt.state.status[i] = Status::Merged;
        }
    }
    rt.state.settle_selection();
    press(&mut rt, "w");
    assert!(rt.state.waiting_open && rt.state.listed());
    assert!(rt.presented("waiting-rows").is_some() && rt.presented("list-rows").is_none());
    let found = rt.a11y_audit_with(&rune::A11yAuditOptions::default().enable(rune::A11yAuditRule::DanglingControls));
    assert!(found.is_empty(), "{found:#?}");
    // Collapsing Waiting when nothing else is listed returns focus to the Waiting toggle.
    tab_to(&mut rt, &wait_key);
    press(&mut rt, "w");
    assert_eq!(focused(&rt), "waiting");
}

#[test]
fn short_name_ignores_merged_samples_and_pr_number_never_truncates() {
    let dir = Dir::new("short-name");
    cli::add(&strings(&["--repo", "alice/harbor-web", "--pr", "10", "--title", "One", "--metric", "Load,9,3,ms"]), &dir.0).unwrap();
    let mut rt = start();
    rt.state.root = dir.0.clone();
    // Hide the built-in samples (they become Status::Merged, including "harbor-web").
    rt.state.examples(false);
    rt.state.receive(inbox::load_all(&dir.0));
    settle(&mut rt);
    // Hidden merged sample "harbor-web" must not force "alice/harbor-web" to show its owner.
    assert_eq!(view::short_name(&rt.state, "alice/harbor-web"), "harbor-web");
    // When an active colliding repository arrives, short_name includes the owner for both.
    cli::add(&strings(&["--repo", "bob/harbor-web", "--pr", "11", "--title", "Two", "--metric", "Load,9,3,ms"]), &dir.0).unwrap();
    rt.state.receive(inbox::load_all(&dir.0));
    settle(&mut rt);
    assert_eq!(view::short_name(&rt.state, "alice/harbor-web"), "alice/harbor-web");
    assert_eq!(view::short_name(&rt.state, "bob/harbor-web"), "bob/harbor-web");

    // In a narrow window with a long repository name, the PR number keeps its full width.
    let measure = |repo: &'static str| {
        let mut s = App::new();
        s.prs[0] = Box::leak(Box::new(data::Pr { id: 99999, repo, ..*s.prs[0] }));
        let mut rt = Runtime::new(s, view::view, (960.0, 600.0), Env::new(true, 1.0));
        settle(&mut rt);
        rect(&rt, &format!("id-{}", rt.state.prs[0].key()))[2]
    };
    let short_w = measure("a");
    let long_w = measure("harbor-company/very-long-harbor-web-storefront-repository");
    assert!((short_w - long_w).abs() < 0.5 && short_w > 30.0, "{short_w} vs {long_w}");
}

/// `count` stories in the list, the first of them long enough to scroll, and that one open.
fn a_long_list(dir: &Dir, count: usize, size: (f32, f32)) -> Rt {
    for n in 1..=count {
        cli::add(&strings(&["--repo", "acme/shop", "--pr", &n.to_string(), "--title", "Bigger button", "--metric", "Load,900,300,ms"]), &dir.0).unwrap();
    }
    let mut rt = start_at(size);
    rt.state.root = dir.0.clone();
    rt.state.receive(inbox::load_all(&dir.0));
    // The samples have the long pages.
    rt.update(|s, _| s.open(0));
    settle(&mut rt);
    rt
}

fn page_top(rt: &Rt) -> f32 {
    rect(rt, &format!("page-{}", rt.state.pr().key()))[1]
}

/// Page Down, End, Page Up and Home, each of which has to move the page and nothing else.
fn reads_the_page(rt: &mut Rt, from: &str) {
    let (open, finding, tab, list) = (id(rt), rt.state.focus, rt.state.tab, rect(rt, "list-rows")[1]);
    key(rt, Key::Home);
    let top = page_top(rt);
    key(rt, Key::PageDown);
    let down = page_top(rt);
    assert!(down < top - 100.0, "{from}: Page Down reads on, {top} {down}");
    key(rt, Key::PageUp);
    assert_eq!(page_top(rt), top, "{from}: Page Up goes back");
    key(rt, Key::End);
    let end = page_top(rt);
    assert!(end <= down, "{from}: End is the end of the page, {down} {end}");
    key(rt, Key::PageDown);
    assert_eq!(page_top(rt), end, "{from}: there is nothing after End");
    key(rt, Key::Home);
    assert_eq!(page_top(rt), top, "{from}: Home is its start");
    assert_eq!((id(rt), rt.state.focus, rt.state.tab, rect(rt, "list-rows")[1]), (open, finding, tab, list), "{from}: nothing else moves");
}

#[test]
fn the_page_keys_read_the_open_pr_and_not_the_list() {
    let dir = Dir::new("page-keys");
    for size in [(960.0, 600.0), (1440.0, 700.0)] {
        let mut rt = a_long_list(&dir, 30, size);
        reads_the_page(&mut rt, "nothing focused");
        let row = rt.state.pr().key();
        // A click on the row leaves the focus in the list, and so does getting there with Tab.
        rt.update(|_, tx| tx.scroll_into_view_in("list", format!("pr-{row}")));
        settle(&mut rt);
        click(&mut rt, &format!("pr-{row}"));
        assert_eq!(focused(&rt), format!("pr-{row}"));
        reads_the_page(&mut rt, "the row");
        tab_to(&mut rt, "finding-0");
        key(&mut rt, Key::Home);
        reads_the_page(&mut rt, "a finding");
        tab_to(&mut rt, "repos");
        reads_the_page(&mut rt, "a button of the sidebar");
    }
}

#[test]
fn the_page_keys_keep_what_they_mean_in_a_control() {
    let dir = Dir::new("page-keys-controls");
    let mut rt = a_long_list(&dir, 30, (960.0, 600.0));
    let list = rect(&rt, "list-rows")[1];
    // The comparison: from one side to the other.
    tab_to(&mut rt, "compare");
    key(&mut rt, Key::End);
    assert_eq!(rt.state.split, 1.0);
    key(&mut rt, Key::Home);
    assert_eq!(rt.state.split, 0.0);
    // The tabs: the first and the last.
    let first = format!("tab-{}", rt.state.tab);
    tab_to(&mut rt, &first);
    key(&mut rt, Key::End);
    let last = focused(&rt);
    assert_ne!(last, first);
    key(&mut rt, Key::Home);
    assert_eq!(focused(&rt), "tab-0");
    // A request: the ends of the line, while the pages are still the PR's.
    press(&mut rt, "r");
    for k in ["o", "k"] {
        press(&mut rt, k);
    }
    key(&mut rt, Key::PageUp);
    let up = page_top(&rt);
    key(&mut rt, Key::PageDown);
    assert!(page_top(&rt) < up, "the PR can be read while writing: {up} {}", page_top(&rt));
    let at = page_top(&rt);
    key(&mut rt, Key::Home);
    press(&mut rt, "x");
    key(&mut rt, Key::End);
    press(&mut rt, "y");
    assert_eq!((rt.state.note.text.as_str(), page_top(&rt)), ("xoky", at));
    // One that doesn't fit in its field is what the pages move.
    for _ in 0..30 {
        rt.key(KeyEvent::from(Key::Enter));
    }
    settle(&mut rt);
    let (words, page) = (rect(&rt, "input")[1], page_top(&rt));
    key(&mut rt, Key::PageDown);
    let down = rect(&rt, "input")[1];
    key(&mut rt, Key::PageUp);
    assert!(down != words || rect(&rt, "input")[1] != words, "{words} {down}");
    assert_eq!(page_top(&rt), page);
    key(&mut rt, Key::Escape);
    // The shortcuts cover the page, so nothing under them moves.
    let page = page_top(&rt);
    press(&mut rt, "?");
    for k in [Key::PageDown, Key::End, Key::PageUp, Key::Home] {
        key(&mut rt, k);
        assert_eq!((page_top(&rt), rect(&rt, "list-rows")[1]), (page, list));
    }
}

mod delicate {
    use super::*;
    use crate::github::zones::{self, Reading, Touched};
    use crate::github::{Ci, Detail, Fits, Inbox, Missed, News, Pull, Review, Trouble, Unseen};
    use rune_kit::diff::FileDiff;

    fn pull(number: u32, files: u32, paths: &[&str], reading: Reading) -> Pull {
        Pull {
            repo: "acme/shop".into(),
            from: Some("acme/shop".into()),
            number,
            head_sha: "abc".into(),
            base_sha: String::new(),
            base: "main".into(),
            title: format!("Change {number}"),
            body: String::new(),
            author: "octocat".into(),
            mine: true,
            draft: false,
            url: format!("https://github.com/acme/shop/pull/{number}"),
            opened: 0,
            updated: 0,
            additions: 1,
            deletions: 1,
            files,
            touched: Touched { zones: zones::touched(paths.iter().copied()), reading },
            ci: Ci::Pass,
            fits: Fits::Yes,
            review: Review::None,
        }
    }

    fn list(pulls: Vec<Pull>, read: u64) -> News {
        News::Inbox(Inbox { login: "me".into(), read, pulls, more: 0, refused: None, forks: true })
    }

    fn at(s: &App, number: u32) -> usize {
        (0..s.prs.len()).find(|&i| s.prs[i].id == number && s.on_github(i).is_some()).unwrap()
    }

    /// The window with these on GitHub, the first one open.
    fn with(pulls: Vec<Pull>) -> Rt {
        let number = pulls[0].number;
        let mut rt = start();
        rt.state.hear(list(pulls, 10));
        rt.update(move |s, _| s.open(at(s, number)));
        settle(&mut rt);
        rt
    }

    /// What reading the open PR brings: its files, as new name and old name.
    fn opened(rt: &mut Rt, p: &Pull, files: &[(&str, &str)], trouble: Option<Trouble>) {
        let files = files
            .iter()
            .map(|(new, old)| {
                let mut f = FileDiff::from_texts(*new, "a\n", "b\n");
                f.old_path = Some((*old).into());
                f
            })
            .collect();
        let detail = Detail { head: p.head_sha.clone(), checked: p.head_sha.clone(), files, checks: Vec::new(), notes: Vec::new(), unseen: Unseen::Nothing, missed: Missed::Nothing };
        let news = News::Pull { pull: Box::new(p.clone()), detail: Some(detail), trouble };
        rt.state.hear(news);
        rt.update(|_, _| {});
        settle(rt);
    }

    /// The label of a row, the row as a screen reader hears it, and the lines of the open page.
    fn said(rt: &mut Rt, number: u32) -> (Option<String>, String, String, Vec<String>) {
        settle(rt);
        let i = at(&rt.state, number);
        let key = rt.state.prs[i].key();
        let label = view::mark(&rt.state, i).map(|m| m.0);
        assert_eq!(rt.presented(&format!("zone-{key}")).is_some(), label.is_some(), "{number}");
        let t = tree(rt);
        let all = told(&t);
        let row = by_key(&all, &format!("pr-{key}"));
        let page = all.iter().filter(|n| n["key"].as_str().is_some_and(|k| k.starts_with("touched-"))).map(|n| n["name"].as_str().or(n["value"].as_str()).unwrap().to_owned()).collect();
        (label, row["name"].as_str().unwrap().to_owned(), row["description"].as_str().unwrap().to_owned(), page)
    }

    const ALL: &str = "auth, database, payments and infrastructure";

    #[test]
    fn one_zone_is_on_the_row_on_the_page_and_heard() {
        let mut rt = with(vec![pull(1, 3, &["models/auth/oauth2.go", "modules/setting/oauth2.go", "README.md"], Reading::All)]);
        // Under the pointer the label says where it comes from, and what its absence doesn't mean.
        let [x, y, w, h] = rect(&rt, "zone-acme/shop-1");
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        for _ in 0..3 {
            settle(&mut rt);
        }
        let shown = rt.help_tooltip().map(|t| t.0.to_owned());
        assert_eq!(shown.as_deref(), Some("Found by file path. A pull request without this label can still touch auth, data, payments or infrastructure."));
        let (label, name, description, page) = said(&mut rt, 1);
        assert_eq!(label.as_deref(), Some("Auth"));
        assert_eq!(name, "#1 Change 1. Checks pass. Changes oauth2.go and 1 more.");
        assert!(description.starts_with("To decide, touches auth, acme/shop #1, "), "{description}");
        assert_eq!(page, ["Touches auth: models/auth/oauth2.go and modules/setting/oauth2.go"]);
    }

    #[test]
    fn several_zones_have_a_line_each_and_the_first_names_the_row() {
        let paths = ["billing.ex", "invoice.ex", "a/billing.ex", "b/billing.ex", "c/billing.ex", "d/billing.ex", "e/billing.ex", "f/billing.ex", "db/1.sql"];
        let mut rt = with(vec![pull(1, 9, &paths, Reading::All)]);
        let (label, name, description, page) = said(&mut rt, 1);
        assert_eq!(label.as_deref(), Some("Database +1"));
        assert!(name.ends_with("Checks pass. Changes 1.sql."), "{name}");
        assert!(description.contains("touches database and payments"), "{description}");
        assert_eq!(page, ["Touches database: db/1.sql", "Touches payments: billing.ex, invoice.ex and 6 more"]);
    }

    #[test]
    fn files_that_were_not_all_read_are_said_and_never_taken_for_safe() {
        let part = pull(1, 128, &["src/code.rs"], Reading::Part { read: 100, of: 128 });
        let marked = pull(2, 128, &["src/login.rs"], Reading::Part { read: 100, of: 128 });
        let renamed = pull(3, 1, &["src/code.rs"], Reading::Renamed);
        let unread = pull(4, 5, &[], Reading::Unread);
        let mut rt = with(vec![part, marked, renamed.clone(), unread]);
        let only = format!("Only 100 of 128 files were checked for {ALL}");

        let (label, name, description, page) = said(&mut rt, 1);
        assert_eq!((label.as_deref(), page), (Some("100 of 128 files"), vec![only.clone()]));
        assert!(name.ends_with("Checks pass. Only code.") && description.contains("only 100 of 128 files checked"), "{name} {description}");

        rt.update(|s, _| s.open(at(s, 2)));
        let (label, _, _, page) = said(&mut rt, 2);
        assert_eq!((label.as_deref(), page), (Some("Auth"), vec!["Touches auth: src/login.rs".into(), only]));

        rt.update(|s, _| s.open(at(s, 3)));
        let (label, _, description, page) = said(&mut rt, 3);
        assert_eq!((label.as_deref(), page), (Some("Renames not checked"), Vec::<String>::new()));
        assert!(description.contains("renames not checked"), "{description}");
        // It could not be read.
        let lost = News::Pull { pull: Box::new(renamed.clone()), detail: None, trouble: Some(Trouble::Other("no".into())) };
        rt.state.hear(lost);
        rt.update(|_, _| {});
        assert_eq!(said(&mut rt, 3).3, ["The old paths of renamed files were not checked"]);
        // Once it is, the old name counts too, and the row is drawn again.
        opened(&mut rt, &renamed, &[("src/code.rs", "src/login.rs")], None);
        let (label, name, _, page) = said(&mut rt, 3);
        // The name that says so is the one it had.
        assert_eq!((label.as_deref(), page), (Some("Auth"), vec!["Touches auth: src/login.rs".into()]));
        assert!(name.ends_with("Changes login.rs."), "{name}");

        rt.update(|s, _| s.open(at(s, 4)));
        let (label, _, description, page) = said(&mut rt, 4);
        assert_eq!((label.as_deref(), page), (Some("Files not read"), vec![format!("The files could not be checked for {ALL}")]));
        assert!(description.contains("files not read"), "{description}");
    }

    #[test]
    fn a_renamed_file_in_a_long_list_counts_for_one_zone() {
        let p = pull(1, 128, &["db/schema.sql"], Reading::Part { read: 1, of: 128 });
        let mut rt = with(vec![p.clone()]);
        opened(&mut rt, &p, &[("db/schema.sql", "src/login.rs")], None);
        let (label, _, _, page) = said(&mut rt, 1);
        assert_eq!(label.as_deref(), Some("Auth"));
        assert_eq!(page, ["Touches auth: src/login.rs".to_owned(), format!("Only 1 of 128 files were checked for {ALL}")]);
    }

    #[test]
    fn what_was_read_against_another_base_is_not_used() {
        let p = pull(1, 1, &["src/login.rs"], Reading::All);
        let mut rt = with(vec![p.clone()]);
        opened(&mut rt, &p, &[("src/code.rs", "src/code.rs")], None);
        assert_eq!(said(&mut rt, 1).0, None);
        // Aimed at another branch, with the same commit.
        let mut moved = p;
        moved.base = "release".into();
        rt.state.hear(list(vec![moved], 20));
        rt.update(|_, _| {});
        assert_eq!(said(&mut rt, 1).0.as_deref(), Some("Auth"));
    }

    #[test]
    fn a_pull_request_without_a_mark_says_nothing_reassuring() {
        let p = pull(1, 1, &["src/code.rs"], Reading::All);
        let mut rt = with(vec![p.clone()]);
        opened(&mut rt, &p, &[("src/code.rs", "src/code.rs")], None);
        let (label, name, description, page) = said(&mut rt, 1);
        assert_eq!((label, page), (None, Vec::<String>::new()));
        assert_eq!(name, "#1 Change 1. Checks pass. Only code.");
        let all = format!("{description} {}", rt.accessibility_json()).to_lowercase();
        for word in ["safe", "no risk", "touches", "not delicate", "✓"] {
            assert!(!all.contains(word), "{word}");
        }
    }

    #[test]
    fn a_mark_changes_neither_the_order_nor_what_can_be_done_and_failing_checks_come_first() {
        let mut plain = [pull(1, 1, &["src/code.rs"], Reading::All), pull(2, 1, &["src/code.rs"], Reading::All), pull(3, 1, &["src/code.rs"], Reading::All)];
        plain[1].ci = Ci::Fail;
        let mut marked = plain.clone();
        for p in &mut marked {
            p.touched.zones = zones::touched(["src/login.rs"]);
        }
        let seen = |pulls: &[Pull]| {
            let mut rt = with(pulls.to_vec());
            let order: Vec<u32> = rt.state.visible().into_iter().map(|i| rt.state.prs[i].id).collect();
            let how: Vec<_> = order
                .iter()
                .map(|&n| {
                    rt.update(move |s, _| s.open(at(s, n)));
                    (rt.state.group(at(&rt.state, n)), rt.state.steps())
                })
                .collect();
            let row = said(&mut rt, 2);
            (order, format!("{how:?}"), row)
        };
        let (a, b) = (seen(&plain), seen(&marked));
        assert_eq!((&a.0, &a.1), (&b.0, &b.1));
        let (label, name, _, _) = b.2;
        assert_eq!(label.as_deref(), Some("Auth"));
        assert_eq!(name, "#2 Change 2. Checks fail");
    }

    #[test]
    fn the_row_is_drawn_again_when_only_its_mark_changes() {
        // With failing checks the line under the title stays the same, so only the mark tells.
        let mut p = pull(1, 1, &["src/code.rs"], Reading::Renamed);
        p.ci = Ci::Fail;
        let mut rt = with(vec![p.clone()]);
        let (_, before, description, _) = said(&mut rt, 1);
        assert!(description.contains("renames not checked"), "{description}");
        opened(&mut rt, &p, &[("src/code.rs", "src/login.rs")], None);
        let (label, after, description, _) = said(&mut rt, 1);
        assert_eq!((label.as_deref(), &after), (Some("Auth"), &before));
        assert!(description.contains("touches auth"), "{description}");
    }

    #[test]
    fn what_an_older_version_kept_says_nothing_until_the_list_is_read() {
        let p = pull(1, 4, &[], Reading::Unread);
        let mut rt = start();
        rt.state.github.kept = Some(10);
        rt.state.hear(list(vec![p.clone()], 10));
        rt.update(|s, _| s.open(at(s, 1)));
        let (label, _, description, page) = said(&mut rt, 1);
        assert_eq!((label, page), (None, Vec::<String>::new()));
        assert!(!description.contains("files"), "{description}");
        // The same list, now from GitHub.
        let news = list(vec![p], 20);
        rt.state.hear(news);
        rt.update(|_, _| {});
        let (label, _, _, page) = said(&mut rt, 1);
        assert_eq!((label.as_deref(), page.len()), (Some("Files not read"), 1));
    }

    #[test]
    fn one_that_only_an_agent_added_says_on_its_page_alone_that_it_was_not_checked() {
        let dir = Dir::new("delicate-added");
        dir.add(&["--metric", "Load,900,300,ms"]).unwrap();
        let mut rt = start_with(&dir);
        let key = rt.state.pr().key();
        assert!(rt.presented(&format!("zone-{key}")).is_none());
        let t = tree(&rt);
        let all = told(&t);
        let line = by_key(&all, "touched-0");
        assert_eq!(line["name"].as_str().or(line["value"].as_str()), Some(&*format!("The files could not be checked for {ALL}")));
        assert!(!by_key(&all, &format!("pr-{key}"))["description"].as_str().unwrap().contains("files"));
        // A sample is made up, so there is nothing to say about it.
        rt.update(|s, _| s.open(0));
        settle(&mut rt);
        assert!(!rt.accessibility_json().to_string().contains("could not be checked"));
    }
}
