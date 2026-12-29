use super::*;

const SUMMARY: &str = "------ TESTSUITE SUMMARY START ------
SUITE PASS - 100.00% [s]: pass = 1, fail = 0, skip = 0, total = 1 duration = 0.001 seconds
 - PASS - [s.t] duration = 0.001 seconds
------ TESTSUITE SUMMARY END ------
PROJECT EXECUTION SUCCESSFUL";

fn fixture() -> (Case, Board, Run) {
    let case = toml::from_str("name='example'\napp='app'\nseconds=1.0").unwrap();
    let board = toml::from_str("hello='a.b'\nzephyr='b'\ntick_hz=1\nled_pin=5").unwrap();
    (
        case,
        board,
        Run {
            code: Some(0),
            ..Default::default()
        },
    )
}

#[test]
fn sample() {
    let (mut c, mut b, mut r) = fixture();
    assert!(judge(&c, "b", &b, &r).is_ok());
    for code in [None, Some(1)] {
        r.code = code;
        assert!(judge(&c, "b", &b, &r).is_err());
    }
    r.code = Some(0);
    r.stderr = "other\rHALTED: fault".into();
    assert!(judge(&c, "b", &b, &r).is_err());
    r.stderr.clear();
    r.stdout = "*** ZEPHYR FATAL ERROR 1".into();
    assert!(judge(&c, "b", &b, &r).is_err());
    c.expect = vec!["{hello}".into(), "end".into()];
    for line in ["a.b end", "axb\rend", "end\na.b"] {
        r.stdout = line.into();
        assert!(judge(&c, "b", &b, &r).is_err());
    }
    r.stdout = "a.b\r\nend".into();
    assert!(judge(&c, "b", &b, &r).is_ok());
    c.forbid.push("end".into());
    assert!(judge(&c, "b", &b, &r).is_err());
    c.forbid.clear();
    b.op_limits.push("clock".into());
    assert!(judge(&c, "b", &b, &r).is_err());
    r.stderr = "warning: operating condition: clock high".into();
    assert!(judge(&c, "b", &b, &r).is_ok());
    b.op_limits.clear();
    assert!(judge(&c, "b", &b, &r).is_err());
}

#[test]
fn known_requires_failure_and_signature() {
    let (mut c, b, mut r) = fixture();
    r.stdout = "expected".into();
    for pattern in ["expected", "detail", "exit"] {
        c.known_failure.insert(
            "b".into(),
            KnownFailure {
                reason: "bug".into(),
                matches: pattern.into(),
            },
        );
        r.code = Some(0);
        assert!(
            judge(&c, "b", &b, &r)
                .unwrap_err()
                .contains("remove known_failure")
        );
        r.code = Some(1);
        r.stderr = "detail".into();
        assert!(judge(&c, "b", &b, &r).is_ok());
    }
    r.code = Some(0);
    r.stderr = "HALTED: other".into();
    assert!(
        judge(&c, "b", &b, &r)
            .unwrap_err()
            .contains("HALTED: other")
    );
}

#[test]
fn summary_rules() {
    let (mut c, b, mut r) = fixture();
    c.ztest = true;
    r.stdout = format!("ZEPHYR FATAL ERROR\n{SUMMARY}");
    assert!(judge(&c, "b", &b, &r).is_ok());
    for part in ["START", "END", "SUITE PASS", " - PASS", "SUCCESSFUL"] {
        r.stdout = SUMMARY.replace(part, "");
        assert!(judge(&c, "b", &b, &r).is_err(), "{part}");
    }
    for part in ["SUITE PASS", " - PASS"] {
        r.stdout = SUMMARY.replace(part, &part.replace("PASS", "FAIL"));
        assert!(judge(&c, "b", &b, &r).is_err());
    }
    r.stdout = SUMMARY
        .replace("PASS", "SKIP")
        .replace("pass = 1", "pass = 0")
        .replace("skip = 0", "skip = 1");
    assert!(judge(&c, "b", &b, &r).is_err());
    c.skip.push("s.t".into());
    assert!(judge(&c, "b", &b, &r).is_ok());
    r.stdout = SUMMARY.into();
    assert!(judge(&c, "b", &b, &r).is_err());
}

#[test]
fn empty_suites_do_not_count_as_tests() {
    let (mut case, board, mut run) = fixture();
    case.ztest = true;
    let empty = "SUITE SKIP -   0.00% [empty]: pass = 0, fail = 0, skip = 0, total = 0 duration = 0.000 seconds";
    run.stdout = SUMMARY.replace("SUITE PASS", &format!("{empty}\nSUITE PASS"));
    assert!(judge(&case, "b", &board, &run).is_ok());
    for body in ["", empty, " - PASS - [s.t] duration = 0.001 seconds"] {
        run.stdout = format!(
            "------ TESTSUITE SUMMARY START ------\n{body}\n------ TESTSUITE SUMMARY END ------\nPROJECT EXECUTION SUCCESSFUL"
        );
        assert!(judge(&case, "b", &board, &run).is_err());
    }
}

#[test]
fn success_cannot_hide_other_failures() {
    let (mut case, board, mut run) = fixture();
    case.ztest = true;
    for failure in [
        " FAIL - test_x",
        "PROJECT EXECUTION FAILED",
        "HALTED: fault",
    ] {
        run.stdout = format!("{failure}\n{SUMMARY}");
        assert!(judge(&case, "b", &board, &run).is_err());
    }
    for broken in [
        SUMMARY.replace("s.t", "other.t"),
        SUMMARY.replace("total = 1", "total = 2"),
    ] {
        run.stdout = broken;
        assert!(judge(&case, "b", &board, &run).is_err());
    }
}

#[test]
fn board_skips_are_local() {
    let (mut case, board, mut run) = fixture();
    case.ztest = true;
    case.skip_on.push(BoardSkips {
        boards: vec!["b".into()],
        tests: vec!["s.t".into()],
    });
    run.stdout = SUMMARY
        .replace("PASS", "SKIP")
        .replace("pass = 1", "pass = 0")
        .replace("skip = 0", "skip = 1");
    assert!(judge(&case, "b", &board, &run).is_ok());
    assert!(judge(&case, "other", &board, &run).is_err());
    run.stdout = SUMMARY.into();
    assert!(judge(&case, "b", &board, &run).is_err());
}

#[test]
fn known_summary_failure_cannot_hide_skip_drift() {
    let (mut case, board, mut run) = fixture();
    case.ztest = true;
    case.known_failure.insert(
        "b".into(),
        KnownFailure {
            reason: "one assertion".into(),
            matches: r"^1 failed: s\.t\n".into(),
        },
    );
    run.stdout = SUMMARY
        .replace("PASS", "FAIL")
        .replace("pass = 1, fail = 0", "pass = 0, fail = 1")
        .replace("SUCCESSFUL", "FAILED");
    assert!(judge(&case, "b", &board, &run).is_ok());
    case.skip.push("s.other".into());
    assert!(judge(&case, "b", &board, &run).is_err());
}

#[test]
fn board_overlay() {
    let c: Case =
        toml::from_str("name='flash'\napp='app'\nseconds=1.0\noverlay_on.a='storage.overlay'")
            .unwrap();
    assert_eq!(c.overlay_for("a"), Some("storage.overlay"));
    assert_eq!(c.overlay_for("b"), None);
    let c: Case =
        toml::from_str("name='crypto'\napp='app'\nseconds=1.0\noverlay='crypto.overlay'").unwrap();
    assert_eq!(c.overlay_for("b"), Some("crypto.overlay"));
}
