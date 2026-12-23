//! Checks of the replay kit (`tests/replay`) with the vectors of `tests/vectors/replay`.
//!
//! `features.json` holds one case per runner feature (`data_json` decoding, typed `data_php` trees with objects, PHP
//! state and data diagnostics, `templates_b64`, error modes, setup/load/data/render failures, the sandbox policy,
//! globals, timezones, `load_all`, `dump()`, `template_from_string()`, composition, `lexer` options, sandbox source
//! policies) with the oracle's results; every case must replay identically. Each file is recorded from its `.gen.json`
//! batch with `research/php-oracle/tools/record-vectors.py`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use replay::case::Case;
use replay::diff::compare;
use replay::json::Json;
use replay::result::CaseResult;
use replay::run::{Outcome, run};
use replay::vectors::{KnownMismatch, ReplayStatus, VectorFile, replay, replay_files};

#[allow(dead_code)]
mod replay;

fn vectors_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors/replay")
}

const TIMEOUT: Duration = Duration::from_secs(60);

#[test]
fn every_feature_vector_replays_identically() {
    let replayed = replay_files(&[vectors_dir().join("features.json")], TIMEOUT);
    assert!(replayed.len() >= 20, "{} vectors", replayed.len());
    let failures: Vec<String> = replayed
        .iter()
        .filter(|r| {
            !matches!(
                r.status,
                ReplayStatus::Pass | ReplayStatus::PassWithDeviation(_)
            )
        })
        .map(|r| format!("{}: {:?}", r.id, r.status))
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// `deviations.json` (from `deviations.gen.json`): oracle results whose only
/// differences are listed deviations: closure names of compiled templates (scoped, nested, in
/// macros, blocks and embedded templates), `var_dump()` object handles through every escaping
/// strategy, case filters and output that is not valid UTF-8, the `string(N)` lengths of dumped
/// strings that hold dumped handles, and the compile-time warnings a filesystem cache silences
/// (raised once, in a loop, and thrown with `"errors": "throw"`).
#[test]
fn deviation_rule_vectors_need_exactly_their_rule() {
    let replayed = replay_files(&[vectors_dir().join("deviations.json")], TIMEOUT);
    assert_eq!(replayed.len(), 22);
    for r in &replayed {
        let ReplayStatus::PassWithDeviation(rules) = &r.status else {
            panic!("{}: {:?}", r.id, r.status);
        };
        // (`dump-length-*` need `dump-string-length` too unless twig-rs's handles, a counter of
        // the test process, happen to have as many digits as PHP's)
        let rule = if r.id.starts_with("closure-") {
            "closure-name"
        } else if r.id.starts_with("silenced-") {
            replay::diff::SILENCED_COMPILE_WARNING
        } else {
            "object-handle"
        };
        assert!(rules.contains(&rule), "{}: {rules:?}", r.id);
    }
}

/// `typed-data.json` (from `typed-data.gen.json`, a process-isolated batch): data the
/// runner rebuilds from the oracle's typed trees (the `props` of date objects included, the
/// wall-clock mode of `new DateInterval()` intervals across a DST end, `DatePeriod`s) and INF in
/// `data_json`, which the oracle must pass to its child process as written.
#[test]
fn typed_data_vectors_replay_identically() {
    let replayed = replay_files(&[vectors_dir().join("typed-data.json")], TIMEOUT);
    assert_eq!(replayed.len(), 17);
    for r in &replayed {
        assert_eq!(r.status, ReplayStatus::Pass, "{}", r.id);
    }
}

#[test]
fn the_known_mismatch_marker_is_a_ratchet() {
    let file = VectorFile::load(&vectors_dir().join("features.json")).unwrap();
    let vector = file
        .vectors
        .iter()
        .find(|v| v.id == "collect-warning")
        .expect("the collect-warning vector")
        .clone();

    // identical and unmarked: passes; marked: fails (the marker must go)
    assert_eq!(replay(&vector, TIMEOUT), ReplayStatus::Pass);
    let mut marked = vector.clone();
    marked.known_mismatch = Some(KnownMismatch {
        reason: "test".to_owned(),
        signature: None,
    });
    assert!(matches!(replay(&marked, TIMEOUT), ReplayStatus::Fail(_)));

    // a different recorded output: unmarked fails, marked passes
    let mut tampered = vector.clone();
    tampered.oracle.set("output", Json::str("something else"));
    assert!(matches!(replay(&tampered, TIMEOUT), ReplayStatus::Fail(_)));
    tampered.known_mismatch = Some(KnownMismatch {
        reason: "test".to_owned(),
        signature: Some("output:changed".to_owned()),
    });
    assert!(matches!(
        replay(&tampered, TIMEOUT),
        ReplayStatus::PassSignatureChanged { .. }
    ));
}

#[test]
fn results_round_trip_through_the_oracle_schema() {
    let file = VectorFile::load(&vectors_dir().join("features.json")).unwrap();
    for vector in &file.vectors {
        let case = Case::from_json(&vector.case).unwrap();
        let oracle = CaseResult::from_json(&vector.oracle);
        let Outcome::Ran(actual) = run(&case, Some(&oracle)) else {
            panic!("{}: unsupported", vector.id);
        };
        let again = CaseResult::from_json(&actual.to_json());
        assert_eq!(*actual, again, "{}", vector.id);
        assert_eq!(compare(&oracle, &again), compare(&oracle, &actual));
    }
}
