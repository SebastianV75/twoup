//! The service as a program of its own: started, shared, replaced and left alone.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Home {
        // Short, because the address of a socket has to be: macOS has long temporary folders.
        let d = PathBuf::from(format!("/tmp/twoup-{}-{name}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        Home(d)
    }

    fn twoup(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_twoup"));
        c.args(args).env("TWOUP_DIR", &self.0).env("TWOUP_GH", "off").env("HOME", &self.0).env("TWOUP_IDLE_MS", "300");
        c
    }

    fn connect(&self) -> Child {
        self.twoup(&["connect"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()
    }

    fn socket(&self) -> PathBuf {
        self.0.join("service/socket")
    }

    fn rests(&self) {
        until(|| !self.socket().exists());
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        self.rests();
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn until(is: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !is() {
        assert!(Instant::now() < end, "it never happened");
        thread::sleep(Duration::from_millis(5));
    }
}

fn line(from: &mut impl Read) -> String {
    let (mut s, mut b) = (Vec::new(), [0]);
    while from.read_exact(&mut b).is_ok() && b[0] != b'\n' {
        s.push(b[0]);
    }
    String::from_utf8(s).unwrap()
}

/// Says hello through `twoup connect`, and returns the answer and the first message.
fn hello(c: &mut Child, id: &str) -> (String, String) {
    c.stdin.as_mut().unwrap().write_all(format!("twoup 1 0.1.0 window {id} beat\n").as_bytes()).unwrap();
    let out = c.stdout.as_mut().unwrap();
    let said = line(out);
    let mut head = [0; 5];
    out.read_exact(&mut head).unwrap();
    let mut v = vec![0; u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize];
    out.read_exact(&mut v).unwrap();
    (said, String::from_utf8(v).unwrap())
}

fn pid_of_lock(root: &Path) -> bool {
    let lock = fs::File::open(root.join("service/lock")).unwrap();
    lock.try_lock().is_err()
}

#[test]
fn connecting_starts_one_service_that_ends_by_itself() {
    let h = Home::new("one");
    let mut all: Vec<Child> = (0..6).map(|_| h.connect()).collect();
    for (i, c) in all.iter_mut().enumerate() {
        let (said, first) = hello(c, &format!("window-{i}"));
        assert_eq!(said, format!("twoup 1 {}", env!("CARGO_PKG_VERSION")));
        assert_eq!(first, r#"{"Start":{"github":"Off"}}"#);
    }
    assert!(pid_of_lock(&h.0));
    let mode = |p: &str| fs::metadata(h.0.join(p)).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode("service"), 0o700);
    // Closing its input is all a window that goes away does.
    for mut c in all {
        drop(c.stdin.take());
        assert!(c.wait().unwrap().success());
    }
    h.rests();
    until(|| !pid_of_lock(&h.0));
}

#[test]
fn a_second_service_leaves_the_first_one_alone() {
    let h = Home::new("two");
    let mut c = h.connect();
    hello(&mut c, "window-a");
    assert!(h.twoup(&["serve"]).status().unwrap().success());
    assert!(UnixStream::connect(h.socket()).is_ok());
    c.kill().unwrap();
    c.wait().unwrap();
}

#[test]
fn what_a_service_that_was_killed_left_behind_is_no_obstacle() {
    let h = Home::new("stale");
    let mut first = h.twoup(&["serve"]).spawn().unwrap();
    until(|| UnixStream::connect(h.socket()).is_ok());
    first.kill().unwrap();
    first.wait().unwrap();
    assert!(h.socket().exists());
    let mut c = h.connect();
    assert_eq!(hello(&mut c, "window-a").1, r#"{"Start":{"github":"Off"}}"#);
    c.kill().unwrap();
    c.wait().unwrap();
}

#[test]
fn a_newer_one_takes_the_place_of_an_older_one() {
    let h = Home::new("old");
    fs::create_dir_all(h.0.join("service")).unwrap();
    fs::set_permissions(h.0.join("service"), fs::Permissions::from_mode(0o700)).unwrap();
    // One from before that speaks another protocol, and leaves when it is asked to.
    let old = std::os::unix::net::UnixListener::bind(h.socket()).unwrap();
    let at = h.socket();
    let old = thread::spawn(move || {
        let mut asked = Vec::new();
        for s in old.incoming() {
            let mut s = s.unwrap();
            asked.push(line(&mut s));
            s.write_all(b"twoup 0 0.0.9\n").unwrap();
            if asked.last().unwrap().ends_with("retire") {
                fs::remove_file(&at).unwrap();
                return asked;
            }
        }
        asked
    });
    let mut c = h.connect();
    assert_eq!(hello(&mut c, "window-a").0, format!("twoup 1 {}", env!("CARGO_PKG_VERSION")));
    assert_eq!(old.join().unwrap().len(), 2);
    c.kill().unwrap();
    c.wait().unwrap();
}

#[test]
fn it_says_why_it_cannot_start() {
    let h = Home::new("long");
    let deep = h.0.join("x".repeat(120));
    let out = h.twoup(&["connect"]).env("TWOUP_DIR", &deep).stdin(Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("twoup: can't start the service: "), "{out:?}");
    assert!(out.stdout.is_empty());
}

#[test]
fn agents_need_no_service() {
    let h = Home::new("agent");
    let out = h.twoup(&["add", "--repo", "acme/shop", "--pr", "7", "--title", "T", "--metric", "Load,2,1,s"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(h.twoup(&["reply", "--repo", "acme/shop", "--pr", "7"]).output().unwrap().status.code(), Some(2));
    assert!(!h.0.join("service").exists());
}
