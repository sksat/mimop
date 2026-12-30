//! Locate or build the workspace CLI for integration tests.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// Return the mimop CLI in the same target profile as the running test binary.
/// Cargo serializes builds across test processes; `OnceLock` avoids repeating
/// the lookup and build for every test thread in this process.
pub fn mimop_cli() -> PathBuf {
    static CLI: OnceLock<PathBuf> = OnceLock::new();
    CLI.get_or_init(locate_or_build).clone()
}

fn locate_or_build() -> PathBuf {
    let test_exe = std::env::current_exe().expect("cannot locate running test binary");
    let target_dir =
        profile_dir(&test_exe).expect("test binary is not in a Cargo target directory");
    let mimop = target_dir.join(format!("mimop{}", std::env::consts::EXE_SUFFIX));
    if !mimop.exists() {
        // A bare `cargo build -p mimop-cli` writes target/debug/mimop, which
        // misses tests built with --release or a custom --profile.
        let profile = target_dir
            .file_name()
            .expect("target profile directory has no name");
        let args = mimop_build_args(profile).expect("target profile directory name is not UTF-8");
        // Derive the workspace root from testkit itself, independent of the
        // calling crate and the test harness's current working directory.
        let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("testkit has no workspace parent");
        let output = Command::new("cargo")
            .args(&args)
            .current_dir(workspace_root)
            .output()
            .expect("failed to start mimop CLI build");
        assert!(
            output.status.success(),
            "mimop CLI build failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            mimop.exists(),
            "mimop CLI build succeeded but binary is missing at {}",
            mimop.display()
        );
    }
    mimop
}

/// `target/<profile>/` of a test binary: Cargo puts it below `deps/`, or in
/// its newer layout below `build/<package>/<hash>/`.
fn profile_dir(test_exe: &Path) -> Option<&Path> {
    test_exe
        .ancestors()
        .find(|dir| dir.ends_with("deps") || dir.ends_with("build"))?
        .parent()
}

/// `cargo` arguments that build `mimop` into `target/<profile_dir>/`,
/// where `profile_dir` is the directory this test binary was built into.
///
/// Cargo names each profile's output directory after the profile, except
/// that `dev` (and `test`, which inherits from it) write to `debug/`. So
/// the directory name maps back to a profile name for every profile,
/// custom ones (`--profile ci` → `target/ci/`) included. Returns `None`
/// for a non-UTF-8 directory name, which no cargo profile can produce.
fn mimop_build_args(profile_dir: &OsStr) -> Option<Vec<String>> {
    let profile = match profile_dir.to_str()? {
        "debug" => "dev",
        other => other,
    };
    Some(
        ["build", "-p", "mimop-cli", "--profile", profile]
            .map(String::from)
            .to_vec(),
    )
}

#[cfg(test)]
mod tests {
    use super::{mimop_build_args, profile_dir};
    use std::ffi::OsStr;
    use std::path::Path;

    #[test]
    fn profile_dir_covers_both_cargo_layouts() {
        for exe in [
            "/w/target/ci/deps/e2e-0123",
            "/w/target/ci/build/mimop/0123/out/e2e-0123",
        ] {
            assert_eq!(profile_dir(Path::new(exe)), Some(Path::new("/w/target/ci")));
        }
        assert_eq!(profile_dir(Path::new("/usr/bin/e2e")), None);
    }

    /// WF-H: the fallback `mimop` build targets the profile this test binary
    /// was built with, so the binary lands in the directory we look in.
    #[test]
    fn mimop_build_args_follow_the_test_profile_dir() {
        let args = |dir: &str| mimop_build_args(OsStr::new(dir));
        let expected = |profile: &str| {
            Some(
                ["build", "-p", "mimop-cli", "--profile", profile]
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
