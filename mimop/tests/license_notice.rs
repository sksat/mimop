#![cfg(feature = "cli")]

use std::process::Command;

fn mimop() -> Command {
    Command::new(env!("CARGO_BIN_EXE_mimop"))
}

#[test]
fn license_option_matches_feature() {
    let help = mimop().arg("--help").output().unwrap();
    assert!(help.status.success());
    assert_eq!(
        String::from_utf8_lossy(&help.stdout).contains("--license-notice"),
        cfg!(feature = "license-notice")
    );
    #[cfg(not(feature = "license-notice"))]
    assert!(String::from_utf8_lossy(&help.stdout).contains("Usage: mimop <COMMAND>"));
    let output = mimop().arg("--license-notice").output().unwrap();
    assert_eq!(output.status.success(), cfg!(feature = "license-notice"));
    assert!(!mimop().output().unwrap().status.success());
    #[cfg(feature = "license-notice")]
    {
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("https://crates.io/crates/<name>/<version>"));
        assert_eq!(text.matches("Third-party licenses").count(), 1);
        assert_eq!(text.matches("  - clap ").count(), 1);
        assert_eq!(text.matches("  - notalawyer ").count(), 1);
        assert!(text.contains("Permission is hereby granted"));
        if let Ok(npm) = std::fs::read_to_string("web-ui/THIRD-PARTY-LICENSES.txt") {
            assert!(text.ends_with(&npm));
        }
    }
}

#[cfg(feature = "license-notice")]
#[test]
fn closed_pipe_is_success() {
    use std::process::Stdio;
    let mut child = mimop()
        .arg("--license-notice")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    assert!(child.wait().unwrap().success());
}
