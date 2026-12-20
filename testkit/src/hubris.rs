//! Hubris dist images need both git metadata and a private ./target.
use crate::os_layer::*;
use std::collections::BTreeSet;
use std::path::PathBuf;

pub struct HubrisEnv {
    tree: RustTree,
    root: PathBuf,
}

impl HubrisEnv {
    pub fn detect(dir: &str) -> Result<Self, String> {
        let workspace = workspace_root(dir);
        let tree = RustTree::detect(&workspace, "hubris", &["thumbv7em-none-eabihf"]).inspect_err(
            |reason| {
                if std::env::var("ESSIUN_REQUIRE_HUBRIS").as_deref() == Ok("1") {
                    panic!("ESSIUN_REQUIRE_HUBRIS=1 but {reason}")
                }
            },
        )?;
        Ok(Self {
            tree,
            root: os_target(&workspace, "hubris"),
        })
    }

    pub fn build(&self, app_toml: &str, output_name: &str) -> PathBuf {
        let key = recipe_key(
            include_str!("hubris.rs"),
            (
                &self.tree.identity,
                app_toml,
                output_name,
                // With path checks disabled, final.elf can embed the builder’s home directory.
                std::env::var_os("HOME"),
            ),
        );
        BuildCache {
            root: &self.root,
            prefix: "Hubris",
        }
        .get_or_build(output_name, &key, &["final.elf"], |stage| {
            let tree = self.tree.checkout(stage);
            run_logged(
                "Hubris",
                nested("cargo").current_dir(&tree).args([
                    "xtask",
                    "dist",
                    "--dangerously-skip-path-check",
                    app_toml,
                ]),
                &stage.join("dist.log"),
            );
            std::fs::copy(
                tree.join("target")
                    .join(output_name)
                    .join("dist/default/final.elf"),
                stage.join("final.elf"),
            )
            .unwrap();
        })
        .join("final.elf")
    }
}

pub fn check_mmio(stderr: &str, expected: &[String]) -> Result<(), String> {
    let expected: BTreeSet<_> = expected.iter().map(String::as_str).collect();
    let mut seen = BTreeSet::new();
    for warning in stderr
        .lines()
        .filter_map(|l| l.strip_prefix("warning: lenient MMIO: "))
    {
        let (block, _) = warning
            .strip_prefix("unmodelled register ")
            .and_then(|s| s.split_once(" in "))
            .and_then(|(_, s)| s.split_once(" ("))
            .ok_or_else(|| format!("unexpected MMIO warning: {warning}"))?;
        seen.insert(block);
    }
    if seen != expected {
        return Err(format!(
            "lenient MMIO blocks: expected {expected:?}, saw {seen:?}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str =
        "warning: lenient MMIO: unmodelled register 0x10 in A (0x10) treated as a plain register\n";
    const B: &str =
        "warning: lenient MMIO: unmodelled register 0x20 in B (0x20) treated as a plain register\n";

    #[test]
    fn missing_block() {
        assert!(check_mmio(A, &["A".into(), "B".into()]).is_err());
    }

    #[test]
    fn extra_block() {
        assert!(check_mmio(&format!("{A}{B}"), &["A".into()]).is_err());
    }

    #[test]
    fn exact_set() {
        check_mmio(&format!("{B}{A}{B}"), &["A".into(), "B".into()]).unwrap();
    }

    #[test]
    fn malformed_warning() {
        assert!(check_mmio("warning: lenient MMIO: unmodelled register unknown", &[]).is_err());
    }
}
