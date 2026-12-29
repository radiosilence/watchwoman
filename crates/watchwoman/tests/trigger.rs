use std::time::{Duration, Instant};

use indexmap::IndexMap;
use nix::errno::Errno;
use nix::sys::signal::kill;
use nix::unistd::Pid;
use watchwoman_protocol::Value;
use watchwoman_tests::{Harness, Scratch};

fn obj(entries: &[(&str, Value)]) -> Value {
    let mut m = IndexMap::with_capacity(entries.len());
    for (k, v) in entries {
        m.insert((*k).to_owned(), v.clone());
    }
    Value::Object(m)
}

#[test]
fn trigger_fires_on_change() {
    let h = Harness::spawn().expect("spawn daemon");
    let scratch = Scratch::new().unwrap();
    let mut c = h.client().unwrap();

    let root = Value::String(scratch.path().to_string_lossy().into());
    c.call("watch-project", [root.clone()]).unwrap();

    let marker = scratch.path().join("trigger-fired");
    let spec = obj(&[
        ("name", Value::String("rs-touch".into())),
        (
            "command",
            Value::Array(vec![
                Value::String("/bin/sh".into()),
                Value::String("-c".into()),
                Value::String(format!("touch {}", marker.display())),
            ]),
        ),
        (
            "expression",
            Value::Array(vec![
                Value::String("suffix".into()),
                Value::String("rs".into()),
            ]),
        ),
    ]);
    let resp = c.call("trigger", [root.clone(), spec]).unwrap();
    assert_eq!(
        resp.as_object()
            .and_then(|o| o.get("trigger"))
            .and_then(Value::as_str),
        Some("rs-touch")
    );

    scratch.write("main.rs", b"fn main() {}").unwrap();

    // CI runners (especially the linux-arm ones) routinely take
    // 5–10 s to wake the trigger task — fork + `/bin/sh -c touch`
    // + watcher debounce all stack up and the 50 ms poll loop misses
    // narrowly.  A genuine regression keeps
    // the marker absent forever, so a generous deadline doesn't hide
    // bugs, only cuts the false-positive rate.
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut fired = false;
    while Instant::now() < deadline {
        if marker.exists() {
            fired = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(fired, "trigger did not execute; marker not created");
}

#[test]
fn trigger_reaps_completed_child() {
    let h = Harness::spawn().expect("spawn daemon");
    let scratch = Scratch::new().unwrap();
    let mut c = h.client().unwrap();

    let root = Value::String(scratch.path().to_string_lossy().into());
    c.call("watch-project", [root.clone()]).unwrap();

    let marker = scratch.path().join("trigger.pid");
    let spec = obj(&[
        ("name", Value::String("record-pid".into())),
        (
            "command",
            Value::Array(vec![
                Value::String("/bin/sh".into()),
                Value::String("-c".into()),
                Value::String(format!("echo $$ > {}", marker.display())),
            ]),
        ),
        (
            "expression",
            Value::Array(vec![
                Value::String("suffix".into()),
                Value::String("rs".into()),
            ]),
        ),
    ]);
    c.call("trigger", [root, spec]).unwrap();
    scratch.write("main.rs", b"fn main() {}").unwrap();

    let deadline = Instant::now() + Duration::from_secs(30);
    // The shell creates the file before writing to it, so wait for a PID.
    let pid = loop {
        let written = std::fs::read_to_string(&marker)
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok());
        if let Some(pid) = written {
            break Pid::from_raw(pid);
        }
        assert!(Instant::now() < deadline, "trigger did not write its PID");
        std::thread::sleep(Duration::from_millis(50));
    };

    while kill(pid, None) != Err(Errno::ESRCH) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        kill(pid, None),
        Err(Errno::ESRCH),
        "trigger child was not reaped"
    );
}

#[test]
fn trigger_list_and_del() {
    let h = Harness::spawn().expect("spawn daemon");
    let scratch = Scratch::new().unwrap();
    let mut c = h.client().unwrap();

    let root = Value::String(scratch.path().to_string_lossy().into());
    c.call("watch-project", [root.clone()]).unwrap();
    let spec = obj(&[
        ("name", Value::String("t1".into())),
        (
            "command",
            Value::Array(vec![Value::String("/bin/true".into())]),
        ),
    ]);
    c.call("trigger", [root.clone(), spec]).unwrap();

    let list = c.call("trigger-list", [root.clone()]).unwrap();
    let triggers = list
        .as_object()
        .and_then(|o| o.get("triggers"))
        .and_then(Value::as_array)
        .expect("triggers");
    assert_eq!(triggers.len(), 1);

    let del = c
        .call("trigger-del", [root.clone(), Value::String("t1".into())])
        .unwrap();
    assert_eq!(
        del.as_object().and_then(|o| o.get("deleted")),
        Some(&Value::Bool(true))
    );
    let list2 = c.call("trigger-list", [root]).unwrap();
    let triggers2 = list2
        .as_object()
        .and_then(|o| o.get("triggers"))
        .and_then(Value::as_array)
        .expect("triggers");
    assert!(triggers2.is_empty());
}

/// `clock` advances the clock without a change to deliver, so a trigger
/// can be behind it and still have missed nothing.
#[test]
fn dropping_a_delivered_deletion_keeps_a_trigger_incremental() {
    let h = Harness::spawn().expect("spawn daemon");
    let scratch = Scratch::new().unwrap();
    scratch.write("gone.rs", b"x").unwrap();
    scratch.write("unchanged.rs", b"x").unwrap();
    let mut c = h.client().unwrap();

    let root = Value::String(scratch.path().to_string_lossy().into());
    c.call("watch-project", [root.clone()]).unwrap();
    // Files written before the watch can still be reported after it.
    scratch.write("settled.txt", b"").unwrap();
    std::thread::sleep(Duration::from_millis(500));

    let log = scratch.path().join("fired.log");
    let spec = obj(&[
        ("name", Value::String("log-names".into())),
        (
            "command",
            Value::Array(vec![
                Value::String("/bin/sh".into()),
                Value::String("-c".into()),
                Value::String(format!("echo \"$@\" >> {}", log.display())),
                Value::String("sh".into()),
            ]),
        ),
        ("append_files", Value::Bool(true)),
        (
            "expression",
            Value::Array(vec![
                Value::String("suffix".into()),
                Value::String("rs".into()),
            ]),
        ),
    ]);
    c.call("trigger", [root.clone(), spec]).unwrap();
    let wait_for = |name: &str| {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let fired = std::fs::read_to_string(&log).unwrap_or_default();
            if fired.contains(name) {
                return fired;
            }
            assert!(Instant::now() < deadline, "no run for {name}: {fired:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    std::fs::remove_file(scratch.path().join("gone.rs")).unwrap();
    wait_for("gone.rs");
    // Let the log's own event through before moving the clock on.
    std::thread::sleep(Duration::from_millis(500));

    c.call("clock", [root.clone()]).unwrap();
    let swept = c.call("debug-ageout", [root, Value::Int(0)]).unwrap();
    assert_eq!(swept.as_object().unwrap()["files"], Value::Int(1));

    scratch.write("next.rs", b"").unwrap();
    let fired = wait_for("next.rs");
    assert!(!fired.contains("unchanged.rs"), "{fired:?}");
}
