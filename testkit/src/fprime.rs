//! F Prime deployments on Zephyr, pinned by scripts/fprime.sh.

mod dictionary;
pub mod judge;
pub mod wire;
pub use dictionary::*;

use crate::os_layer::{git_head, git_identity, tool_output};
use crate::zephyr::{ZephyrBuild, ZephyrEnv, ZephyrOptions};
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(test)]
mod tests;

const SCRIPT: &str = include_str!("../../scripts/fprime.sh");
const REQUIREMENTS: &str = include_str!("../../scripts/fprime-requirements.txt");

fn pin<'a>(source: &'a str, name: &str, separator: &str) -> Result<&'a str, String> {
    source
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(separator))
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("missing pin for {name}"))
}

#[derive(Debug)]
pub struct FprimeEnv {
    zephyr: ZephyrEnv,
    root: PathBuf,
    identity: String,
    pub versions: [String; 2],
}

#[derive(Debug)]
pub struct Artifacts {
    pub elf: PathBuf,
    pub dictionary: PathBuf,
}

impl FprimeEnv {
    pub fn detect(manifest_dir: &str) -> Result<Self, String> {
        Self::detect_inner(manifest_dir).map_err(|reason| {
            let reason = format!(
                "{reason}. Run scripts/fprime.sh, export ESSIUN_FPRIME and run \
                 $ESSIUN_ZEPHYR_PYTHON -m pip install -r scripts/fprime-requirements.txt"
            );
            if std::env::var("ESSIUN_REQUIRE_FPRIME").as_deref() == Ok("1") {
                panic!("ESSIUN_REQUIRE_FPRIME=1 but {reason}");
            }
            reason
        })
    }

    fn detect_inner(manifest_dir: &str) -> Result<Self, String> {
        let zephyr = ZephyrEnv::detect(manifest_dir)?;
        let root = std::env::var_os("ESSIUN_FPRIME")
            .filter(|s| !s.is_empty())
            .ok_or("ESSIUN_FPRIME is not set")?;
        let root = std::fs::canonicalize(root).map_err(|e| format!("ESSIUN_FPRIME: {e}"))?;
        let mut identity = format!("python={}\n", zephyr.python.display());
        let mut versions = vec![];
        for (name, key) in [("fprime", "fprime_sha"), ("fprime-zephyr", "zephyr_sha")] {
            let dir = root.join(name);
            let sha = pin(SCRIPT, key, "=")?;
            if !dir.join(".git").exists() || git_head(&dir).as_deref() != Some(sha) {
                return Err(format!("expected {} at {sha}", dir.display()));
            }
            let status = tool_output(Command::new("git").current_dir(&dir).args([
                "--no-optional-locks",
                "status",
                "--porcelain",
                "--ignored",
                "--untracked-files=all",
            ]))
            .ok_or_else(|| format!("git status failed in {}", dir.display()))?;
            if !status.is_empty() {
                return Err(format!("{} has local changes: {status}", dir.display()));
            }
            identity.push_str(&git_identity(&dir)?);
            // Tags and object-dependent abbreviations affect generate_version_info.py.
            let version = tool_output(
                Command::new("git")
                    .current_dir(&dir)
                    .args(["describe", "--tags", "--always", "--dirty", "--broken"]),
            )
            .ok_or_else(|| format!("git describe failed in {}", dir.display()))?;
            identity.push_str(&version);
            versions.push(version.trim().to_owned());
        }
        let bin = zephyr
            .python
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or("set ESSIUN_ZEPHYR_PYTHON to the venv python path")?;
        for tool in [
            "fpp-to-cpp",
            "fpp-depend",
            "fpp-locate-defs",
            "fpp-to-dict",
            "fprime-util",
        ] {
            let path = bin.join(tool);
            if !path.is_file() {
                return Err(format!("missing {}", path.display()));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let metadata = path.metadata().map_err(|e| e.to_string())?;
                if metadata.permissions().mode() & 0o111 == 0 {
                    return Err(format!("{} is not executable", path.display()));
                }
            }
        }
        for package in ["fprime-fpp", "fprime-tools"] {
            let version = pin(REQUIREMENTS, package, "==")?;
            let installed = tool_output(Command::new(&zephyr.python).args([
                "-c",
                "import importlib.metadata, sys; print(importlib.metadata.version(sys.argv[1]))",
                package,
            ]));
            if installed.as_deref().map(str::trim) != Some(version) {
                return Err(format!(
                    "expected {package}=={version} in {}",
                    zephyr.python.display()
                ));
            }
            identity.push_str(&format!("{package}={version}\n"));
        }
        Ok(Self {
            zephyr,
            root,
            identity,
            versions: versions.try_into().unwrap(),
        })
    }

    pub fn build(&self, board: &str, deployment_dir: &Path) -> Artifacts {
        let app = deployment_dir.canonicalize().unwrap();
        let framework = self.root.join("fprime");
        let library = self.root.join("fprime-zephyr");
        let mut inputs = Vec::new();
        collect_files(&app, &mut inputs);
        inputs.sort();
        let build = ZephyrBuild {
            board,
            app: app.to_str().unwrap(),
            extra_inputs: &inputs,
            cmake_args: &[
                format!(
                    "-DCMAKE_TOOLCHAIN_FILE={}/cmake/toolchain/zephyr.cmake",
                    library.display()
                ),
                format!("-DFPRIME_FRAMEWORK_PATH={}", framework.display()),
                format!("-DFPRIME_PROJECT_ROOT={}", app.display()),
                format!("-DFPRIME_LIBRARY_LOCATIONS={}", library.display()),
                "-DFPRIME_ENABLE_FRAMEWORK_UTS=OFF".into(),
                "-DFPRIME_ENABLE_AUTOCODER_UTS=OFF".into(),
                "-DCMAKE_BUILD_TYPE=Release".into(),
                "-DFPRIME_INSTALL_DEST=artifacts".into(),
                // Configure-time sub-builds invoke their own Ninja.
                "-DFPRIME_SUB_BUILD_JOBS=4".into(),
            ],
        };
        // Stop discovery before Git reaches the enclosing essiun worktree.
        let ceiling = app.parent().unwrap().to_str().unwrap();
        let options = ZephyrOptions {
            slug: Some(&format!("fprime-{board}")),
            identity: &self.identity,
            env: &[
                ("GIT_CEILING_DIRECTORIES", ceiling),
                ("PYTHONDONTWRITEBYTECODE", "1"),
            ],
            // The default build includes WasmSequencer, which fetches crates.
            targets: &["zephyr_final", "fprime-zephyr-deployment_dictionary"],
            outputs: &[
                ("zephyr/zephyr.elf", "zephyr.elf"),
                ("Top/DemoTopologyDictionary.json", "dictionary.json"),
            ],
        };
        let dir = self.zephyr.build_with_options(&build, &options);
        Artifacts {
            elf: dir.join("zephyr.elf"),
            dictionary: dir.join("dictionary.json"),
        }
    }
}

fn collect_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_files(&path, files);
        } else {
            files.push(path);
        }
    }
}
