// A journal another process writes, watched through the same channel a run in a thread
// would use: the window cannot tell which it is looking at (ADR-0002 §2).

use std::collections::BTreeMap;
use std::time::Duration;

use score_core::exec::Entry;
use score_core::journal::{self, Record, Recorder};
use score_core::value::Value;
use score_deck::follow::{Event, watch_journal};

fn fired(seq: usize, node: &str, v: i64) -> Record {
    Record::Fired(Entry {
        seq,
        frame: 0,
        node: node.to_string(),
        op: "add".to_string(),
        port: "out".to_string(),
        value: Value::Int(v),
    })
}

#[test]
fn a_journal_being_written_fills_the_window_as_it_goes() {
    let dir = std::env::temp_dir().join(format!("watch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a dir");
    let path = dir.join("watched.scj");
    let path = path.to_str().expect("a path");

    // The window opens first; the file is not there yet.
    let rx = watch_journal(path, Duration::from_millis(10));

    let mut w = journal::File::create(path).expect("a file");
    w.begin(0, &BTreeMap::new()).expect("a header");
    w.save(&[fired(0, "a", 1)]).expect("one firing");

    match rx.recv_timeout(Duration::from_secs(5)).expect("the first firing") {
        Event::Fired(e) => {
            assert_eq!(e.seq, 0);
            assert_eq!(e.node, "a");
        }
        other => panic!("a firing, not {other:?}"),
    }

    // A second firing arrives without the whole file being parsed again: the tail keeps
    // its place, and this is the same channel.
    w.save(&[fired(1, "b", 2)]).expect("another");
    match rx.recv_timeout(Duration::from_secs(5)).expect("the second firing") {
        Event::Fired(e) => assert_eq!(e.seq, 1),
        other => panic!("a firing, not {other:?}"),
    }

    // Nothing else is invented when nothing else happens.
    assert!(
        rx.recv_timeout(Duration::from_millis(120)).is_err(),
        "no firing means no event"
    );

    std::fs::remove_dir_all(&dir).ok();
}
