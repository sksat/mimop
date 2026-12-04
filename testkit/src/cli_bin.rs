//! Locate or build the workspace CLI for integration tests.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// Return the essiun CLI in the same target profile as the running test binary.
/// Cargo serializes builds across test processes; `OnceLock` avoids repeating
/// the lookup and build for every test thread in this process.
pub fn essiun_cli() -> PathBuf {
    static CLI: OnceLock<PathBuf> = OnceLock::new();
    CLI.get_or_init(locate_or_build).clone()
}

fn locate_or_build() -> PathBuf {
    // The test binary lives in target/<profile>/deps/; the CLI is its sibling.
    let test_exe = std::env::current_exe().expect("cannot locate running test binary");
    let target_dir = test_exe
        .parent()
        .and_then(Path::parent)
        .expect("test binary is not in target/<profile>/deps/");
    let essiun = target_dir.join(format!("essiun{}", std::env::consts::EXE_SUFFIX));
    if !essiun.exists() {
        // A bare `cargo build -p essiun` writes target/debug/essiun, which
        // misses tests built with --release or a custom --profile.
        let profile_dir = target_dir
            .file_name()
            .expect("target profile directory has no name");
        let args =
            essiun_build_args(profile_dir).expect("target profile directory name is not UTF-8");
        // Derive the workspace root from testkit itself, independent of the
        // calling crate and the test harness's current working directory.
        let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("testkit has no workspace parent");
        let output = Command::new("cargo")
            .args(&args)
            .args(["-j", "4"])
            .current_dir(workspace_root)
            .output()
            .expect("failed to start essiun CLI build");
        assert!(
            output.status.success(),
            "essiun CLI build failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            essiun.exists(),
            "essiun CLI build succeeded but binary is missing at {}",
            essiun.display()
        );
    }
    essiun
}

/// `cargo` arguments that build `essiun` into `target/<profile_dir>/`,
/// where `profile_dir` is the directory this test binary was built into.
///
/// Cargo names each profile's output directory after the profile, except
/// that `dev` (and `test`, which inherits from it) write to `debug/`. So
/// the directory name maps back to a profile name for every profile,
/// custom ones (`--profile ci` → `target/ci/`) included. Returns `None`
/// for a non-UTF-8 directory name, which no cargo profile can produce.
fn essiun_build_args(profile_dir: &OsStr) -> Option<Vec<String>> {
    let profile = match profile_dir.to_str()? {
        "debug" => "dev",
        other => other,
    };
    Some(
        ["build", "-p", "essiun", "--profile", profile]
            .map(String::from)
            .to_vec(),
    )
}

#[cfg(test)]
mod tests {
    use super::essiun_build_args;
    use std::ffi::OsStr;

    /// WF-H: the fallback `essiun` build targets the profile this test binary
    /// was built with, so the binary lands in the directory we look in.
    #[test]
    fn essiun_build_args_follow_the_test_profile_dir() {
        let args = |dir: &str| essiun_build_args(OsStr::new(dir));
        let expected = |profile: &str| {
            Some(
                ["build", "-p", "essiun", "--profile", profile]
                    .map(String::from)
                    .to_vec(),
            )
        };
        // target/debug/ is the `dev` profile's output directory (and the
        // `test` profile's, which inherits from it).
        assert_eq!(args("debug"), expected("dev"));
        assert_eq!(args("release"), expected("release"));
        // A custom profile's directory is named after the profile itself;
        // this is the case the old debug/release switch got wrong.
        assert_eq!(args("ci"), expected("ci"));
    }
}
