use std::time::{Duration, Instant};

use indexmap::IndexMap;
use watchwoman_protocol::Value;
use watchwoman_tests::{Client, Harness, Scratch};

fn obj(entries: &[(&str, Value)]) -> Value {
    let mut m = IndexMap::with_capacity(entries.len());
    for (k, v) in entries {
        m.insert((*k).to_owned(), v.clone());
    }
    Value::Object(m)
}

#[test]
fn subscribe_emits_changes() {
    let h = Harness::spawn().expect("spawn daemon");
    let scratch = Scratch::new().unwrap();
    let mut c = h.client().unwrap();

    let root = Value::String(scratch.path().to_string_lossy().into());
    c.call("watch-project", [root.clone()]).unwrap();

    let sub = obj(&[
        ("fields", Value::Array(vec![Value::String("name".into())])),
        ("empty_on_fresh_instance", Value::Bool(true)),
    ]);
    let resp = c
        .call("subscribe", [root.clone(), Value::String("t".into()), sub])
        .unwrap();
    assert!(
        resp.as_object()
            .is_some_and(|o| o.contains_key("subscribe"))
    );

    scratch.write("new.txt", b"hello").unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut got_name = false;
    while Instant::now() < deadline {
        let Some(pdu) = c.read_unilateral().unwrap() else {
            break;
        };
        if let Some(files) = pdu
            .as_object()
            .and_then(|o| o.get("files"))
            .and_then(Value::as_array)
        {
            for f in files {
                // `fields:["name"]` returns bare strings per watchman's shortcut.
                if let Some(name) = f.as_str()
                    && name == "new.txt"
                {
                    got_name = true;
                    break;
                }
            }
            if got_name {
                break;
            }
        }
    }
    assert!(got_name, "subscription did not surface new.txt");
}

/// `clock` advances the clock without a change to deliver, so a
/// subscription can be behind it and still have missed nothing.
#[test]
fn dropping_a_delivered_deletion_keeps_a_subscription_incremental() {
    let h = Harness::spawn().expect("spawn daemon");
    let scratch = Scratch::new().unwrap();
    scratch.write("gone.txt", b"x").unwrap();
    scratch.write("unchanged.txt", b"x").unwrap();
    let mut c = h.client().unwrap();
    let mut subscriber = h.client().unwrap();

    let root = Value::String(scratch.path().to_string_lossy().into());
    c.call("watch-project", [root.clone()]).unwrap();
    let sub = obj(&[("fields", Value::Array(vec![Value::String("name".into())]))]);
    subscriber
        .call("subscribe", [root.clone(), Value::String("t".into()), sub])
        .unwrap();
    scratch.write("settled.txt", b"").unwrap();
    updates_until(&mut subscriber, "settled.txt");
    std::fs::remove_file(scratch.path().join("gone.txt")).unwrap();
    updates_until(&mut subscriber, "gone.txt");

    c.call("clock", [root.clone()]).unwrap();
    let swept = c.call("debug-ageout", [root, Value::Int(0)]).unwrap();
    assert_eq!(swept.as_object().unwrap()["files"], Value::Int(1));

    scratch.write("next.txt", b"").unwrap();
    for (fresh, files) in updates_until(&mut subscriber, "next.txt") {
        assert!(!fresh, "{files:?}");
        assert!(!files.contains(&"unchanged.txt".to_owned()), "{files:?}");
    }
}

/// Every update up to the one naming `name`, as whether it was a fresh
/// instance and the files it listed.
fn updates_until(c: &mut Client, name: &str) -> Vec<(bool, Vec<String>)> {
    let mut updates = Vec::new();
    loop {
        let pdu = c.read_unilateral().unwrap().expect("connection closed");
        let pdu = pdu.as_object().unwrap();
        let files: Vec<_> = pdu["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f.as_str().map(str::to_owned))
            .collect();
        let found = files.iter().any(|f| f == name);
        updates.push((pdu["is_fresh_instance"].as_bool().unwrap(), files));
        if found {
            return updates;
        }
    }
}
