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
        self.build_with_overlay(app_toml, output_name, &[])
    }

    /// Overlay paths are relative to the staged app manifest's directory.
    pub fn build_with_overlay(
        &self,
        app_toml: &str,
        output_name: &str,
        files: &[(&str, &str)],
    ) -> PathBuf {
        let archive = format!("build-{output_name}-image-default.zip");
        let key = recipe_key(
            include_str!("hubris.rs"),
            (
                &self.tree.identity,
                app_toml,
                output_name,
                files,
                // With path checks disabled, final.elf can embed the builder’s home directory.
                std::env::var_os("HOME"),
            ),
        );
        BuildCache {
            root: &self.root,
            prefix: "Hubris",
        }
        .get_or_build(
            output_name,
            &key,
            &["final.elf", "kernel.elf", "idle.elf", &archive],
            |stage| {
                let tree = self.tree.checkout(stage);
                let app = tree.join(app_toml);
                for (name, contents) in files {
                    let path = app.parent().unwrap().join(name);
                    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                    std::fs::write(path, contents).unwrap();
                }
                run_logged(
                    "Hubris",
                    nested("cargo")
                        .env("RUSTC_WRAPPER", "")
                        .env("CARGO_BUILD_JOBS", "4")
                        .current_dir(&tree)
                        .args(["xtask", "dist", "--dangerously-skip-path-check", app_toml]),
                    &stage.join("dist.log"),
                );
                let dist = tree.join("target").join(output_name).join("dist/default");
                std::fs::copy(dist.join(&archive), stage.join(&archive)).unwrap();
                for source in ["final.elf", "kernel", "idle"] {
                    std::fs::copy(dist.join(source), stage.join(source).with_extension("elf"))
                        .unwrap();
                }
            },
        )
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

pub fn check_coverage(
    kernel: &[u8],
    idle: &[u8],
    json: &str,
    task_starts: u64,
) -> Result<(), String> {
    use object::{Object, ObjectSymbol};
    use std::collections::BTreeMap;

    #[derive(serde::Deserialize)]
    struct Coverage {
        schema_version: u32,
        isa: String,
        instructions: Vec<Instruction>,
    }
    #[derive(serde::Deserialize)]
    struct Instruction {
        addr: u64,
        count: u64,
    }

    let coverage: Coverage =
        serde_json::from_str(json).map_err(|e| format!("coverage JSON: {e}"))?;
    if coverage.schema_version != 1 || coverage.isa != "thumb" {
        return Err("expected Thumb coverage schema 1".into());
    }
    let mut counts = BTreeMap::new();
    for Instruction { addr, count } in coverage.instructions {
        if count == 0 || counts.insert(addr, count).is_some() {
            return Err(format!("zero or duplicate coverage at {addr:#x}"));
        }
    }
    let kernel = object::File::parse(kernel).map_err(|e| format!("kernel ELF: {e}"))?;
    let idle = object::File::parse(idle).map_err(|e| format!("idle ELF: {e}"))?;
    let handlers = ["HardFault", "MemoryManagement", "BusFault", "UsageFault"];
    let mut missing = BTreeSet::from(handlers);
    missing.extend(["force_fault", "reinitialize"]);
    // Linker aliases share the same instruction counter.
    let mut entries = BTreeSet::new();
    for sym in kernel.symbols().filter(|s| !s.is_undefined()) {
        let Ok(name) = sym.name() else { continue };
        let start = sym.address() & !1;
        if handlers.contains(&name) {
            missing.remove(name);
        } else if sym.kind() != object::SymbolKind::Text {
            continue;
        } else if name.contains("force_fault") {
            missing.remove("force_fault");
        } else if name.contains("reinitialize") {
            missing.remove("reinitialize");
            entries.insert(start);
            continue;
        } else {
            continue;
        }
        let end = start
            .checked_add(sym.size().max(1))
            .ok_or("invalid symbol range")?;
        if let Some((addr, _)) = counts.range(start..end).next() {
            return Err(format!("executed {name} at {addr:#x}"));
        }
    }
    if !missing.is_empty() {
        return Err(format!("missing kernel symbols: {missing:?}"));
    }
    let starts: u64 = entries.iter().filter_map(|addr| counts.get(addr)).sum();
    if starts != task_starts {
        return Err(format!(
            "reinitialize: expected {task_starts} task starts, saw {starts}"
        ));
    }
    let entry = idle.entry() & !1;
    if !counts.contains_key(&entry) {
        return Err(format!("idle entry {entry:#x} never executed"));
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

    fn symbol_elf(names: &[&str]) -> Vec<u8> {
        let mut elf = b"\x7fELF\x01\x01\x01".to_vec();
        elf.resize(16, 0);
        // ELF32 ARM, Thumb entry, section headers immediately after the file header.
        for word in [
            2u32 | (40 << 16),
            1,
            0x201,
            0,
            52,
            0,
            52,
            40 << 16,
            3 | (2 << 16),
        ] {
            elf.extend(word.to_le_bytes());
        }
        let sym_offset = 52 + 3 * 40;
        let size = 16 * (names.len() as u32 + 1);
        let mut strings = vec![0];
        let mut symbols = vec![0; 16];
        for (i, name) in names.iter().enumerate() {
            let length = if i == 0 { 0 } else { 4 };
            for word in [
                strings.len() as u32,
                0x101 + 16 * i as u32,
                length,
                0xfff10012,
            ] {
                symbols.extend(word.to_le_bytes());
            }
            strings.extend(name.as_bytes());
            strings.push(0);
        }
        for section in [
            [0; 10],
            [0, 2, 0, 0, sym_offset, size, 2, 1, 4, 16],
            [
                0,
                3,
                0,
                0,
                sym_offset + size,
                strings.len() as u32,
                0,
                0,
                1,
                0,
            ],
        ] {
            for word in section {
                elf.extend(word.to_le_bytes());
            }
        }
        elf.extend(symbols);
        elf.extend(strings);
        elf
    }

    #[test]
    fn thumb_coverage() {
        let names = [
            "HardFault",
            "MemoryManagement",
            "BusFault",
            "UsageFault",
            "_force_faultX",
            "_reinitializeA",
            "_reinitializeB",
        ];
        let elf = symbol_elf(&names);
        let check = |kernel: &[u8], extra, starts| {
            let json = serde_json::json!({"schema_version":1,"isa":"thumb","instructions":[
                {"addr":0x150,"count":20},{"addr":0x160,"count":2},{"addr":extra,"count":1}
            ]});
            check_coverage(kernel, &elf, &json.to_string(), starts)
        };
        check(&elf, 0x200, 22).unwrap();
        assert!(check(&elf, 0x200, 21).unwrap_err().contains("saw 22"));
        for addr in [0x100, 0x112, 0x122, 0x132, 0x142] {
            assert!(check(&elf, addr, 22).unwrap_err().contains("executed "));
        }
        for addr in [0x102, 0x144, 0x202] {
            assert!(check(&elf, addr, 22).unwrap_err().contains("idle entry"));
        }
        for i in 0..6 {
            let mut renamed = names[..6].to_vec();
            renamed[i] = "renamed";
            assert!(
                check(&symbol_elf(&renamed), 0x200, 22)
                    .unwrap_err()
                    .contains("missing kernel")
            );
        }
    }
}
