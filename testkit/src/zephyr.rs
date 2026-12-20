//! Build Zephyr applications from the pinned `third_party/zephyr` sources.
//!
//! Zephyr and the three modules the Arm boards need are git submodules
//! pinned to the revisions Zephyr's own `west.yml` names, so the build runs
//! plain CMake + Ninja with `ZEPHYR_MODULES` instead of a west workspace.
//! The toolchain is the Zephyr SDK that `scripts/zephyr-sdk.sh` installs.
//!
//! Same contract as [`crate::firmware`]: a missing submodule, SDK, Python
//! module or build tool skips (the caller gets the reason) unless
//! `ESSIUN_REQUIRE_ZEPHYR=1`, which panics; a present environment whose build
//! fails always panics with the command and the log tail.
//!
//! ELFs are cached under `<target>/zephyr/<slug>-<key>/`. Untracked
//! sources must be supplied explicitly through `extra_inputs`.

mod judge;
pub use judge::*;
#[cfg(test)]
mod tests_judge;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Modules the supported Arm boards use, as named in Zephyr's `west.yml`.
pub const MODULES: [&str; 3] = ["cmsis_6", "hal_rpi_pico", "hal_stm32"];

/// Python modules Zephyr's CMake scripts import.
const PYTHON_MODULES: [&str; 4] = ["elftools", "yaml", "jsonschema", "packaging"];

/// A detected, usable Zephyr build environment.
#[derive(Debug, Clone)]
pub struct ZephyrEnv {
    pub workspace: PathBuf,
    pub zephyr_base: PathBuf,
    pub modules: Vec<PathBuf>,
    pub sdk: PathBuf,
    pub python: PathBuf,
    target_root: PathBuf,
    identity: String,
}

/// One application build.
#[derive(Debug, Clone)]
pub struct ZephyrBuild<'a> {
    /// Zephyr board target, e.g. `nucleo_f446re` or `rpi_pico2/rp2350a/m33`.
    pub board: &'a str,
    /// Application directory relative to `third_party/zephyr`.
    pub app: &'a str,
    /// Extra CMake arguments (`-DCONFIG_...=y`, `-DEXTRA_CONF_FILE=...`).
    pub cmake_args: &'a [String],
    /// Files whose contents the build reads besides the pinned sources.
    pub extra_inputs: &'a [PathBuf],
}

fn required() -> bool {
    std::env::var("ESSIUN_REQUIRE_ZEPHYR").as_deref() == Ok("1")
}

/// Workspace root from a crate's `CARGO_MANIFEST_DIR`.
pub fn workspace_root(manifest_dir: &str) -> PathBuf {
    let mut dir = PathBuf::from(manifest_dir);
    while !dir.join("third_party").is_dir() {
        assert!(dir.pop(), "no workspace root above {manifest_dir}");
    }
    dir
}

fn git_head(dir: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn tool_output(cmd: &mut Command) -> Option<String> {
    let out = cmd.output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

impl ZephyrEnv {
    /// Detect the environment. `Err` carries the reason the build is not
    /// possible here; under `ESSIUN_REQUIRE_ZEPHYR=1` this panics instead.
    pub fn detect(manifest_dir: &str) -> Result<Self, String> {
        Self::detect_inner(manifest_dir).map_err(|reason| {
            let reason = format!(
                "{reason}; see DESIGN.md (Zephyr test layer): git submodule update --init \
                 third_party/zephyr third_party/zephyr-modules, scripts/zephyr-sdk.sh, \
                 ESSIUN_ZEPHYR_SDK and ESSIUN_ZEPHYR_PYTHON"
            );
            if required() {
                panic!("ESSIUN_REQUIRE_ZEPHYR=1 but {reason}");
            }
            reason
        })
    }

    fn detect_inner(manifest_dir: &str) -> Result<Self, String> {
        let workspace = workspace_root(manifest_dir);
        let zephyr_base = workspace.join("third_party/zephyr");
        if !zephyr_base.join("VERSION").is_file() {
            return Err("third_party/zephyr submodule is not initialised".into());
        }
        let modules: Vec<PathBuf> = MODULES
            .iter()
            .map(|m| workspace.join("third_party/zephyr-modules").join(m))
            .collect();
        if let Some(missing) = modules.iter().find(|m| !m.join("zephyr").is_dir()) {
            return Err(format!("{} is not initialised", missing.display()));
        }
        let sdk = std::env::var_os("ESSIUN_ZEPHYR_SDK")
            .or_else(|| std::env::var_os("ZEPHYR_SDK_INSTALL_DIR"))
            .map(PathBuf::from)
            .ok_or("ESSIUN_ZEPHYR_SDK (Zephyr SDK 1.0.1) is not set")?;
        let gcc = sdk.join("gnu/arm-zephyr-eabi/bin/arm-zephyr-eabi-gcc");
        let gcc_version = tool_output(Command::new(&gcc).arg("--version"))
            .ok_or_else(|| format!("{} does not run", gcc.display()))?;
        let sdk_version = std::fs::read_to_string(sdk.join("sdk_version"))
            .map_err(|e| format!("{}: {e}", sdk.join("sdk_version").display()))?;
        let python = std::env::var_os("ESSIUN_ZEPHYR_PYTHON")
            .map(PathBuf::from)
            .unwrap_or_else(|| "python3".into());
        let probe = format!("import {}", PYTHON_MODULES.join(", "));
        if tool_output(Command::new(&python).args(["-c", &probe])).is_none() {
            return Err(format!(
                "{} cannot import {} (pip install -r scripts/zephyr-requirements.txt)",
                python.display(),
                PYTHON_MODULES.join(", ")
            ));
        }
        let mut identity = format!(
            "host={}-{}\nsdk={}\ngcc={}\n",
            std::env::consts::ARCH,
            std::env::consts::OS,
            sdk_version.trim(),
            gcc_version.lines().next().unwrap_or_default()
        );
        for tool in [Path::new("cmake"), Path::new("ninja"), &python] {
            let version = tool_output(Command::new(tool).arg("--version"))
                .ok_or_else(|| format!("{} does not run", tool.display()))?;
            identity.push_str(&version);
        }
        for dir in std::iter::once(&zephyr_base).chain(&modules) {
            let head =
                git_head(dir).ok_or_else(|| format!("{}: not a git checkout", dir.display()))?;
            // A single diff covers staged and unstaged tracked edits, including binary inputs.
            let diff = Command::new("git")
                .current_dir(dir)
                .args(["diff", "--binary", "--no-ext-diff", "HEAD", "--"])
                .output()
                .map_err(|e| e.to_string())?;
            if !diff.status.success() {
                return Err(String::from_utf8_lossy(&diff.stderr).into_owned());
            }
            identity.push_str(&format!("{:?}", Sha256::digest(diff.stdout)));
            identity.push_str(&format!("{}={head}\n", dir.display()));
        }
        let target_root = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| workspace.join("target"))
            .join("zephyr");
        Ok(Self {
            workspace,
            zephyr_base,
            modules,
            sdk,
            python,
            target_root,
            identity,
        })
    }

    fn cache_key(&self, build: &ZephyrBuild<'_>) -> String {
        let mut hash = Sha256::new();
        hash.update(self.identity.as_bytes());
        hash.update(format!(
            "board={}\napp={}\nbuild_version={}\n",
            build.board,
            build.app,
            self.build_version()
        ));
        for arg in build.cmake_args {
            hash.update(format!("arg={arg}\n"));
        }
        for input in build.extra_inputs {
            let bytes = std::fs::read(input)
                .unwrap_or_else(|e| panic!("zephyr build input {}: {e}", input.display()));
            hash.update(format!("input={}\n", input.display()));
            hash.update(&bytes);
        }
        hash.finalize()[..12]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// The boot banner's version, taken from the pinned tree's `VERSION`
    /// file. Without it Zephyr falls back to `git describe`, which prints a
    /// bare commit hash in CI's tagless depth-1 submodule checkout.
    fn build_version(&self) -> String {
        let text = std::fs::read_to_string(self.zephyr_base.join("VERSION"))
            .unwrap_or_else(|e| panic!("zephyr VERSION: {e}"));
        let field = |name: &str| {
            text.lines()
                .find_map(|l| {
                    let (k, v) = l.split_once('=')?;
                    (k.trim() == name).then(|| v.trim().to_string())
                })
                .unwrap_or_else(|| panic!("zephyr VERSION has no {name}"))
        };
        let extra = field("EXTRAVERSION");
        let mut version = format!(
            "v{}.{}.{}",
            field("VERSION_MAJOR"),
            field("VERSION_MINOR"),
            field("PATCHLEVEL")
        );
        if !extra.is_empty() {
            version.push('-');
            version.push_str(&extra);
        }
        version
    }

    /// Build (or reuse) the application's `zephyr.elf` and return its path.
    pub fn build(&self, build: &ZephyrBuild<'_>) -> PathBuf {
        let key = self.cache_key(build);
        let slug: String = format!("{}-{}", build.board, build.app)
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let out = self.target_root.join(format!("{slug}-{key}"));
        let elf = out.join("zephyr.elf");
        let stamp = out.join("stamp");
        if std::fs::read_to_string(&stamp).is_ok_and(|s| s == key) && elf.is_file() {
            return elf;
        }
        std::fs::create_dir_all(&self.target_root).unwrap();
        // Concurrent trials may build the same key; each builds in its own
        // directory and the first rename wins.
        let staging = tempfile::Builder::new()
            .prefix(&format!("{slug}-"))
            .tempdir_in(&self.target_root)
            .unwrap();
        let build_dir = staging.path().join("build");
        let log = staging.path().join("build.log");
        let modules = self
            .modules
            .iter()
            .map(|m| m.display().to_string())
            .collect::<Vec<_>>()
            .join(";");
        let python_dir = self
            .python
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf);
        let path = match (&python_dir, std::env::var_os("PATH")) {
            (Some(dir), Some(path)) => std::env::join_paths(
                std::iter::once(dir.clone()).chain(std::env::split_paths(&path)),
            )
            .unwrap(),
            (_, path) => path.unwrap_or_default(),
        };
        let mut configure = Command::new("cmake");
        configure
            .env("ZEPHYR_BASE", &self.zephyr_base)
            .env("ZEPHYR_SDK_INSTALL_DIR", &self.sdk)
            .env("ZEPHYR_TOOLCHAIN_VARIANT", "zephyr")
            .env("PATH", &path)
            .arg("-GNinja")
            .arg("-S")
            .arg(self.zephyr_base.join(build.app))
            .arg("-B")
            .arg(&build_dir)
            .arg(format!("-DBOARD={}", build.board))
            .arg(format!("-DZEPHYR_MODULES={modules}"))
            .arg(format!("-DPython3_EXECUTABLE={}", self.python.display()))
            .arg(format!("-DBUILD_VERSION={}", self.build_version()))
            .arg(format!(
                "-DUSER_CACHE_DIR={}",
                self.target_root.join("cache").display()
            ))
            .args(build.cmake_args);
        let mut compile = Command::new("ninja");
        compile.env("PATH", &path).arg("-C").arg(&build_dir);
        for cmd in [&mut configure, &mut compile] {
            run_logged(cmd, &log);
        }
        std::fs::copy(
            build_dir.join("zephyr/zephyr.elf"),
            staging.path().join("zephyr.elf"),
        )
        .unwrap();
        std::fs::write(staging.path().join("stamp"), &key).unwrap();
        std::fs::remove_dir_all(&build_dir).unwrap();
        let staged = staging.keep();
        if std::fs::rename(&staged, &out).is_err() {
            // Another trial installed the same key first.
            let _ = std::fs::remove_dir_all(&staged);
        }
        assert!(
            elf.is_file(),
            "zephyr build did not produce {}",
            elf.display()
        );
        elf
    }
}

fn run_logged(cmd: &mut Command, log: &Path) {
    let out = cmd
        .output()
        .unwrap_or_else(|e| panic!("zephyr build: failed to run {cmd:?}: {e}"));
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::write(log, &text);
    if !out.status.success() {
        let tail: Vec<&str> = text.lines().rev().take(40).collect();
        panic!(
            "zephyr build failed ({}): {cmd:?}\n{}",
            out.status,
            tail.into_iter().rev().collect::<Vec<_>>().join("\n")
        );
    }
}

/// Revisions Zephyr's `west.yml` pins for `names`, in that order.
pub fn west_revisions(west_yml: &str, names: &[&str]) -> Vec<Option<String>> {
    // west.yml lists projects as `- name: X` followed by indented keys; the
    // pins are plain 40-hex `revision:` values, so a line scan suffices.
    let mut pins = std::collections::HashMap::new();
    let mut current: Option<String> = None;
    for line in west_yml.lines() {
        let trimmed = line.trim();
        if let Some(name) = trimmed.strip_prefix("- name:") {
            current = Some(name.trim().to_owned());
        } else if let Some(rev) = trimmed.strip_prefix("revision:")
            && let Some(name) = current.take()
        {
            pins.insert(name, rev.trim().to_owned());
        }
    }
    names.iter().map(|n| pins.get(*n).cloned()).collect()
}

/// Check that each module submodule is checked out at Zephyr's pin.
pub fn check_module_pins(env: &ZephyrEnv) -> Result<(), String> {
    let west = std::fs::read_to_string(env.zephyr_base.join("west.yml"))
        .map_err(|e| format!("west.yml: {e}"))?;
    let pins = west_revisions(&west, &MODULES);
    for ((name, dir), pin) in MODULES.iter().zip(&env.modules).zip(pins) {
        let pin = pin.ok_or_else(|| format!("west.yml has no revision for {name}"))?;
        let head = git_head(dir).ok_or_else(|| format!("{}: not a git checkout", dir.display()))?;
        if head != pin {
            return Err(format!("{name} is at {head}, west.yml pins {pin}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::west_revisions;

    #[test]
    fn west_revisions_reads_project_pins() {
        let yml = "manifest:\n  projects:\n    - name: cmsis\n      revision: aaa\n      path: x\n    - name: cmsis_6\n      repo-path: CMSIS_6\n      revision: bbb\n    - name: hal_stm32\n      revision: ccc\n";
        assert_eq!(
            west_revisions(yml, &["cmsis_6", "hal_stm32", "missing"]),
            vec![Some("bbb".into()), Some("ccc".into()), None]
        );
    }
}
