// The bytes are the program, and the corpus is the only way to know that every
// shape the surface can write survives them. This is a text-side test: it starts
// from `.score` files, so it lives here rather than in the engine's own tests.

use score_core::{Graph, codec};
use score_lang::{parse, render};

fn build(src: &str) -> Graph {
    parse(src).expect("parse")
}

/// Every program in the corpus is a program after a trip through the bytes: the
/// same fingerprint, the same graph field for field, and the same text when it is
/// exported again.
#[test]
fn every_example_round_trips_through_bytes() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).expect("the examples directory") {
        let path = entry.expect("an entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("score") {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("read");
        let g = match parse(&src) {
            Ok(g) => g,
            Err(e) => panic!("{}: {e}", path.display()),
        };
        let bytes = g.encode();
        let back = match Graph::decode(&bytes) {
            Ok(b) => b,
            Err(e) => panic!("{}: {e}", path.display()),
        };
        assert_eq!(
            g.fingerprint(),
            back.fingerprint(),
            "{}: the fingerprint changed",
            path.display()
        );
        assert_eq!(g, back, "{}: the graph came back different", path.display());
        assert_eq!(
            render::source(&g),
            render::source(&back),
            "{}: it exports differently",
            path.display()
        );
        seen += 1;
    }
    assert!(seen >= 44, "the corpus went missing: {seen} examples");
}

/// The bytes say what the program is, not how it was laid out — and the types the
/// checker worked out are not in them, because reading works them out again (the
/// same reason they are not in the fingerprint).
#[test]
fn the_bytes_carry_the_program_and_the_lines() {
    let g = build("x = lit(value: 1)\n");
    let bytes = g.encode();
    assert_eq!(&bytes[..4], codec::MAGIC);
    assert_eq!(
        u16::from_le_bytes([bytes[4], bytes[5]]),
        codec::VERSION
    );

    // A line is metadata: moving a node changes the bytes, not the program.
    let moved = build("\n\n# a comment\nx = lit(value: 1)\n");
    assert_eq!(moved.fingerprint(), g.fingerprint());
    assert_ne!(moved.encode(), bytes, "the line is not in the bytes");

    // A changed value is the program.
    let changed = build("x = lit(value: 2)\n");
    assert_ne!(changed.fingerprint(), g.fingerprint());
    assert_ne!(changed.encode(), bytes);

    // What the checker derived is not written: it is not part of what the program
    // says, and a file should not decide it.
    let typed = build(include_str!("../../../examples/capture.score"));
    assert!(
        !typed.node_tys.is_empty(),
        "this example is supposed to have derived types"
    );
    let mut naked = typed.clone();
    naked.node_tys.clear();
    assert_eq!(
        typed.encode(),
        naked.encode(),
        "a derived type reached the bytes"
    );
}

/// A file that is cut short, or is not a graph at all, is refused — never
/// half-read. Every prefix of a real graph is a file someone could hold.
#[test]
fn a_broken_file_is_refused_and_never_half_read() {
    let g = build(include_str!("../../../examples/containers.score"));
    let bytes = g.encode();
    for cut in 0..bytes.len() {
        match Graph::decode(&bytes[..cut]) {
            Ok(_) => panic!("a file cut at {cut} of {} was read as a graph", bytes.len()),
            Err(e) => assert!(!e.is_empty(), "a refusal with nothing to say"),
        }
    }

    let mut wrong = bytes.clone();
    wrong[0] = b'X';
    assert!(
        Graph::decode(&wrong)
            .unwrap_err()
            .contains("not a score graph"),
        "a text file was read as a graph"
    );

    let mut newer = bytes.clone();
    newer[4..6].copy_from_slice(&(codec::VERSION + 1).to_le_bytes());
    assert!(
        Graph::decode(&newer).unwrap_err().contains("version"),
        "a newer file was half-read"
    );

    // A count that promises more than the file holds is refused before anything
    // is allocated for it.
    let mut liar = bytes.clone();
    let at = liar.len() - 4;
    liar[at..].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Graph::decode(&liar).is_err());
}