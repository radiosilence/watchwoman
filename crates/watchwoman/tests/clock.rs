use std::time::{Duration, Instant};

use indexmap::IndexMap;
use watchwoman_protocol::Value;
use watchwoman_tests::{Client, Harness, Scratch};

#[test]
fn clock_monotonic_under_writes() {
    let h = Harness::spawn().expect("spawn daemon");
    let scratch = Scratch::new().unwrap();
    let mut c = h.client().unwrap();

    let root = Value::String(scratch.path().to_string_lossy().into());
    c.call("watch-project", [root.clone()]).unwrap();

    let first = c.call("clock", [root.clone()]).unwrap();
    let first_clock = first
        .as_object()
        .and_then(|o| o.get("clock"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .expect("no clock");

    scratch.write("poke.txt", b"first").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(250));

    let second = c.call("clock", [root]).unwrap();
    let second_clock = second
        .as_object()
        .and_then(|o| o.get("clock"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .expect("no clock");

    assert!(
        first_clock != second_clock,
        "clock unchanged after write: {first_clock}"
    );
}

/// Regression test for #37: a sweep dropped a deletion as soon as it
/// ran, so a client holding an older clock was never told of it.
#[test]
fn a_sweep_keeps_deletions_for_older_clocks() {
    let h = Harness::spawn().expect("spawn daemon");
    let scratch = Scratch::new().unwrap();
    scratch.write("gone.txt", b"x").unwrap();
    let mut c = h.client().unwrap();
    let root = watch(&mut c, &scratch);
    let clock = settled_clock(&mut c, &root, &scratch);
    delete_and_wait(&mut c, &root, &scratch, "gone.txt", &clock);

    c.call("debug-gc-tick", []).unwrap();

    let answer = since(&mut c, &root, &clock);
    assert!(!answer.fresh);
    assert_eq!(answer.exists("gone.txt"), Some(false));
}

/// Once a deletion has been dropped, a clock from before it can only be
/// answered with everything that exists.
#[test]
fn a_clock_older_than_a_dropped_deletion_is_answered_afresh() {
    let h = Harness::spawn().expect("spawn daemon");
    let scratch = Scratch::new().unwrap();
    scratch.write("gone.txt", b"x").unwrap();
    scratch.write("unchanged.txt", b"x").unwrap();
    let mut c = h.client().unwrap();
    let root = watch(&mut c, &scratch);
    let clock = settled_clock(&mut c, &root, &scratch);
    delete_and_wait(&mut c, &root, &scratch, "gone.txt", &clock);

    c.call("debug-ageout", [root.clone(), Value::Int(0)])
        .unwrap();

    let answer = since(&mut c, &root, &clock);
    assert!(answer.fresh);
    assert_eq!(answer.exists("unchanged.txt"), Some(true));
    assert_eq!(answer.exists("gone.txt"), None);

    let next = since(&mut c, &root, &answer.clock);
    assert!(!next.fresh, "the clock of a fresh answer is current");
}

/// A deletion leaves the index only through a sweep, but it must not be
/// listed as a file until then.
#[test]
fn a_query_without_a_clock_lists_only_files_that_exist() {
    let h = Harness::spawn().expect("spawn daemon");
    let scratch = Scratch::new().unwrap();
    scratch.write("gone.txt", b"x").unwrap();
    scratch.write("unchanged.txt", b"x").unwrap();
    let mut c = h.client().unwrap();
    let root = watch(&mut c, &scratch);
    let clock = settled_clock(&mut c, &root, &scratch);
    delete_and_wait(&mut c, &root, &scratch, "gone.txt", &clock);

    let answer = query(&mut c, &root, None);
    assert!(answer.fresh);
    assert_eq!(answer.exists("unchanged.txt"), Some(true));
    assert_eq!(answer.exists("gone.txt"), None);
}

/// A file deleted while no daemon was running is in no index, so a clock
/// or cursor from the earlier daemon must not be answered as a delta.
#[test]
fn clocks_from_an_earlier_daemon_are_answered_afresh() {
    let scratch = Scratch::new().unwrap();
    scratch.write("gone.txt", b"x").unwrap();
    scratch.write("unchanged.txt", b"x").unwrap();
    let clock = {
        let h = Harness::spawn().expect("spawn daemon");
        let mut c = h.client().unwrap();
        let root = watch(&mut c, &scratch);
        since(&mut c, &root, "n:reader");
        settled_clock(&mut c, &root, &scratch)
    };
    std::fs::remove_file(scratch.path().join("gone.txt")).unwrap();

    let h = Harness::spawn().expect("spawn daemon");
    let mut c = h.client().unwrap();
    let root = watch(&mut c, &scratch);
    for earlier in [clock.as_str(), "n:reader"] {
        let answer = since(&mut c, &root, earlier);
        assert!(answer.fresh, "{earlier}");
        assert_eq!(answer.exists("unchanged.txt"), Some(true), "{earlier}");
        assert_eq!(answer.exists("gone.txt"), None, "{earlier}");
    }
    assert!(
        !since(&mut c, &root, "n:reader").fresh,
        "a cursor that has been read has a history"
    );
}

struct Answer {
    clock: String,
    fresh: bool,
    files: Vec<(String, bool)>,
}

impl Answer {
    fn exists(&self, name: &str) -> Option<bool> {
        self.files
            .iter()
            .find_map(|(n, exists)| (n == name).then_some(*exists))
    }
}

fn watch(c: &mut Client, scratch: &Scratch) -> Value {
    let root = Value::String(scratch.path().to_string_lossy().into());
    c.call("watch-project", [root.clone()]).unwrap();
    root
}

fn since(c: &mut Client, root: &Value, clock: &str) -> Answer {
    query(c, root, Some(clock))
}

fn query(c: &mut Client, root: &Value, since: Option<&str>) -> Answer {
    let mut spec = IndexMap::new();
    spec.insert(
        "fields".into(),
        Value::Array(vec![
            Value::String("name".into()),
            Value::String("exists".into()),
        ]),
    );
    if let Some(clock) = since {
        spec.insert("since".into(), Value::String(clock.into()));
    }
    let response = c
        .call("query", [root.clone(), Value::Object(spec)])
        .unwrap();
    let response = response.as_object().unwrap();
    Answer {
        clock: response["clock"].as_str().unwrap().to_owned(),
        fresh: response["is_fresh_instance"].as_bool().unwrap(),
        files: response["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_object)
            .map(|f| {
                (
                    f["name"].as_str().unwrap().to_owned(),
                    f["exists"].as_bool().unwrap(),
                )
            })
            .collect(),
    }
}

/// A clock taken once the events for files written so far have arrived.
fn settled_clock(c: &mut Client, root: &Value, scratch: &Scratch) -> String {
    let start = query(c, root, None).clock;
    scratch.write("settled.txt", b"").unwrap();
    wait_for(c, root, &start, "settled.txt", true)
}

fn delete_and_wait(c: &mut Client, root: &Value, scratch: &Scratch, name: &str, clock: &str) {
    std::fs::remove_file(scratch.path().join(name)).unwrap();
    wait_for(c, root, clock, name, false);
}

fn wait_for(c: &mut Client, root: &Value, clock: &str, name: &str, exists: bool) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let answer = since(c, root, clock);
        if answer.exists(name) == Some(exists) {
            return answer.clock;
        }
        assert!(
            Instant::now() < deadline,
            "{name} was not reported with exists: {exists}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}
