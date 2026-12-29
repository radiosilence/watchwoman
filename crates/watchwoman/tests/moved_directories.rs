//! The OS reports a directory that is moved as one event for the
//! directory, and nothing for what it contains.

use std::time::{Duration, Instant};

use indexmap::IndexMap;
use watchwoman_protocol::Value;
use watchwoman_tests::{Client, Harness, Scratch};

#[test]
fn contents_of_a_directory_moved_out_are_gone() {
    let outside = Scratch::new().unwrap();
    let mut w = Watched::new(&["sub/a.txt", "sub/deep/b.txt", "sub.txt", "subway/c.txt"]);
    std::fs::rename(w.path("sub"), outside.path().join("sub")).unwrap();
    w.expect(&[
        ("sub", false),
        ("sub/a.txt", false),
        ("sub/deep", false),
        ("sub/deep/b.txt", false),
    ]);
    w.expect_kept(&["sub.txt", "subway/c.txt"]);
}

#[test]
fn contents_of_a_renamed_directory_follow_it() {
    let mut w = Watched::new(&["old/a.txt", "old/deep/b.txt"]);
    std::fs::rename(w.path("old"), w.path("new")).unwrap();
    w.expect(&[
        ("old/a.txt", false),
        ("old/deep/b.txt", false),
        ("new", true),
        ("new/a.txt", true),
        ("new/deep", true),
        ("new/deep/b.txt", true),
    ]);
}

#[test]
fn contents_of_a_directory_moved_in_are_indexed() {
    let outside = Scratch::new().unwrap();
    outside.write("sub/deep/b.txt", b"x").unwrap();
    let mut w = Watched::new(&[]);
    std::fs::rename(outside.path().join("sub"), w.path("sub")).unwrap();
    w.expect(&[("sub", true), ("sub/deep", true), ("sub/deep/b.txt", true)]);
}

/// The way build tools replace an output directory in one step.  Both
/// directories exist under a name the index already knows.
#[test]
fn contents_of_a_replaced_directory_are_those_on_disk() {
    let mut w = Watched::new(&["dist/both.txt", "dist/before.txt"]);
    let outside = Scratch::new().unwrap();
    outside.write("dist/both.txt", b"changed").unwrap();
    outside.write("dist/after.txt", b"x").unwrap();
    std::fs::rename(w.path("dist"), outside.path().join("previous")).unwrap();
    std::fs::rename(outside.path().join("dist"), w.path("dist")).unwrap();
    w.expect(&[
        ("dist", true),
        ("dist/both.txt", true),
        ("dist/before.txt", false),
        ("dist/after.txt", true),
    ]);
}

/// A watched root holding `files`, and a clock from before the test
/// moves anything.
struct Watched {
    _daemon: Harness,
    scratch: Scratch,
    client: Client,
    clock: String,
}

impl Watched {
    fn new(files: &[&str]) -> Self {
        let scratch = Scratch::new().unwrap();
        for file in files {
            scratch.write(file, b"x").unwrap();
        }
        let daemon = Harness::spawn().expect("spawn daemon");
        let mut client = daemon.client().unwrap();
        let root = Value::String(scratch.path().to_string_lossy().into());
        client.call("watch-project", [root]).unwrap();
        let mut watched = Self {
            _daemon: daemon,
            scratch,
            client,
            clock: "c:0:0:0:0".into(),
        };
        // Files written before the watch can still be reported after it.
        watched.scratch.write("settled.txt", b"").unwrap();
        watched.expect(&[("settled.txt", true)]);
        std::thread::sleep(Duration::from_millis(200));
        watched.clock = watched.since().0;
        watched
    }

    fn path(&self, rel: &str) -> std::path::PathBuf {
        self.scratch.path().join(rel)
    }

    fn since(&mut self) -> (String, Vec<(String, bool)>) {
        let mut spec = IndexMap::new();
        spec.insert(
            "fields".into(),
            Value::Array(vec![
                Value::String("name".into()),
                Value::String("exists".into()),
            ]),
        );
        spec.insert("since".into(), Value::String(self.clock.clone()));
        let root = Value::String(self.scratch.path().to_string_lossy().into());
        let response = self
            .client
            .call("query", [root, Value::Object(spec)])
            .unwrap();
        let response = response.as_object().unwrap();
        let files = response["files"].as_array().unwrap().iter();
        (
            response["clock"].as_str().unwrap().to_owned(),
            files
                .filter_map(Value::as_object)
                .map(|f| {
                    (
                        f["name"].as_str().unwrap().to_owned(),
                        f["exists"].as_bool().unwrap(),
                    )
                })
                .collect(),
        )
    }

    /// Wait until each path is reported as changed and existing or not.
    fn expect(&mut self, expected: &[(&str, bool)]) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let (_, files) = self.since();
            let missing: Vec<_> = expected
                .iter()
                .filter(|(name, exists)| !files.iter().any(|(n, e)| n == name && e == exists))
                .collect();
            if missing.is_empty() {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "not reported: {missing:?}\nreported: {files:?}"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn expect_kept(&mut self, names: &[&str]) {
        let (_, files) = self.since();
        assert!(
            !files
                .iter()
                .any(|(n, exists)| !exists && names.contains(&n.as_str())),
            "{files:?}"
        );
    }
}
