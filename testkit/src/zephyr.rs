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
//! Build outputs are cached under `<target>/zephyr/<slug>-<key>/`. Untracked
//! sources must be supplied explicitly through `extra_inputs`.

mod judge;
pub use judge::*;
#[cfg(test)]
mod tests_judge;

pub use crate::os_layer::workspace_root;
use crate::os_layer::{BuildCache, git_head, git_identity, run_logged, tool_output};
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
    /// Application directory, absolute or relative to `third_party/zephyr`.
    pub app: &'a str,
    /// Extra CMake arguments (`-DCONFIG_...=y`, `-DEXTRA_CONF_FILE=...`).
    pub cmake_args: &'a [String],
    /// Files whose contents the build reads besides the pinned sources.
    pub extra_inputs: &'a [PathBuf],
}

/// Optional inputs for applications outside the Zephyr samples.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct ZephyrOptions<'a> {
    /// Cache directory prefix in place of the board and application path.
    pub slug: Option<&'a str>,
    /// Fingerprints of external source trees and tools.
    pub identity: &'a str,
    /// Additional environment shared by CMake and Ninja.
    pub env: &'a [(&'a str, &'a str)],
    /// Empty selects Ninja's default targets.
    pub targets: &'a [&'a str],
    /// (Build-relative path, cache filename). Empty selects zephyr.elf.
    pub outputs: &'a [(&'a str, &'a str)],
}

fn required() -> bool {
    std::env::var("ESSIUN_REQUIRE_ZEPHYR").as_deref() == Ok("1")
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
            identity.push_str(&git_identity(dir)?);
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

    fn cache_key(&self, build: &ZephyrBuild<'_>, options: &ZephyrOptions<'_>) -> String {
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
        // Preserve existing keys and keep boundaries unambiguous for multiline identities.
        if *options != ZephyrOptions::default() {
            hash.update(serde_json::to_vec(options).unwrap());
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
        self.build_with_options(build, &ZephyrOptions::default())
            .join("zephyr.elf")
    }

    /// Return the cache directory containing all requested outputs.
    pub fn build_with_options(
        &self,
        build: &ZephyrBuild<'_>,
        options: &ZephyrOptions<'_>,
    ) -> PathBuf {
        let key = self.cache_key(build, options);
        let default_slug = format!("{}-{}", build.board, build.app);
        let slug: String = options
            .slug
            .unwrap_or(&default_slug)
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();

        let cache = BuildCache {
            root: &self.target_root,
            prefix: "zephyr build",
        };
        let outputs = if options.outputs.is_empty() {
            &[("zephyr/zephyr.elf", "zephyr.elf")][..]
        } else {
            options.outputs
        };
        let files: Vec<_> = outputs.iter().map(|&(_, name)| name).collect();
        cache.get_or_build(&slug, &key, &files, |staging| {
            self.build_in(build, options, staging);
            for &(source, name) in outputs {
                std::fs::copy(staging.join("build").join(source), staging.join(name)).unwrap();
            }
        })
    }

    fn build_in(&self, build: &ZephyrBuild<'_>, options: &ZephyrOptions<'_>, staging: &Path) {
        let build_dir = staging.join("build");
        let log = staging.join("build.log");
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
        compile
            .env("PATH", &path)
            .arg("-C")
            .arg(&build_dir)
            .args(options.targets);
        for cmd in [&mut configure, &mut compile] {
            cmd.envs(options.env.iter().copied());
            run_logged("zephyr build", cmd, &log);
        }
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
    use super::*;

    #[test]
    fn cache_key_includes_application_options() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("VERSION"),
            "VERSION_MAJOR=1\nVERSION_MINOR=2\nPATCHLEVEL=3\nEXTRAVERSION=\n",
        )
        .unwrap();
        let env = ZephyrEnv {
            zephyr_base: root.path().into(),
            workspace: PathBuf::new(),
            modules: vec![],
            sdk: PathBuf::new(),
            python: PathBuf::new(),
            target_root: PathBuf::new(),
            identity: String::new(),
        };
        let build = ZephyrBuild {
            board: "board",
            app: "samples/demo",
            cmake_args: &[],
            extra_inputs: &[],
        };
        let defaults = ZephyrOptions::default();
        let key = env.cache_key(&build, &defaults);
        assert_eq!(key, "88688baa16f2d883a46250ed");
        for options in [
            ZephyrOptions {
                slug: Some("demo"),
                ..defaults
            },
            ZephyrOptions {
                identity: "revision",
                ..defaults
            },
            ZephyrOptions {
                env: &[("VAR", "value")],
                ..defaults
            },
            ZephyrOptions {
                targets: &["demo"],
                ..defaults
            },
            ZephyrOptions {
                outputs: &[("Top/demo.json", "dictionary.json")],
                ..defaults
            },
        ] {
            assert_ne!(key, env.cache_key(&build, &options));
        }
    }

    #[test]
    fn west_revisions_reads_project_pins() {
        let yml = "manifest:\n  projects:\n    - name: cmsis\n      revision: aaa\n      path: x\n    - name: cmsis_6\n      repo-path: CMSIS_6\n      revision: bbb\n    - name: hal_stm32\n      revision: ccc\n";
        assert_eq!(
            west_revisions(yml, &["cmsis_6", "hal_stm32", "missing"]),
            vec![Some("bbb".into()), Some("ccc".into()), None]
        );
    }
}
