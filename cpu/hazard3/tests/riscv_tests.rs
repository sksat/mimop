// Run with ESSIUN_RISCV_TESTS_DIR=<pinned checkout> cargo test -p essiun-hazard3 --test riscv_tests -- --ignored.
mod support;
use essiun_hazard3::{DecodeCache, Hart, Hazard3Config};
use std::{path::Path, process::Command};
const RISCV_TESTS_COMMIT: &str = "9117a35d5a906a1380d50d4d6b87be5e6d29be82";
const EXPECTED_SKIP: &[(&str, &str)] = &[
    ("rv32ui-ma_data", "Hazard3 traps misaligned data accesses"),
    (
        "rv32mi-breakpoint",
        "requires optional debug trigger CSRs (tcontrol/tselect/tdata*)",
    ),
    (
        "rv32mi-pmpaddr",
        "requires PMP CSRs; this configuration has no PMP",
    ),
];
struct TempDir(std::path::PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
#[ignore = "needs ESSIUN_RISCV_TESTS_DIR pointing at riscv-tests 9117a35d; see tests/riscv-tests/fetch-riscv-tests.sh"]
fn riscv_tests() {
    let Ok(root) = std::env::var("ESSIUN_RISCV_TESTS_DIR") else {
        panic!(
            "set ESSIUN_RISCV_TESTS_DIR to the riscv-tests 9117a35d checkout; see tests/riscv-tests/fetch-riscv-tests.sh"
        );
    };
    let root = Path::new(&root);
    assert!(
        root.join("isa/rv64ui/fence_i.S").exists() && root.join("env/p/riscv_test.h").exists(),
        "invalid riscv-tests checkout (expected {RISCV_TESTS_COMMIT})"
    );
    if root.join(".git").exists() {
        let env = root.join("env");
        for (directory, expected) in [
            (root, RISCV_TESTS_COMMIT),
            (env.as_path(), "6de71edb142be36319e380ce782c3d1830c65d68"),
        ] {
            let out = Command::new("git")
                .arg("-C")
                .arg(directory)
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap();
            assert!(out.status.success());
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                expected,
                "{} revision",
                directory.display()
            );
        }
    }
    let tool = Command::new("clang")
        .arg("--target=riscv32-unknown-elf")
        .arg("-c")
        .arg("-x")
        .arg("assembler")
        .arg("/dev/null")
        .arg("-o")
        .arg("/dev/null")
        .output();
    if !tool.as_ref().is_ok_and(|o| o.status.success())
        || Command::new("ld.lld").arg("--version").output().is_err()
    {
        println!("skipping riscv-tests: clang riscv32 target or ld.lld unavailable");
        return;
    }
    let temp = std::env::temp_dir().join(format!("essiun-riscv-{}", std::process::id()));
    std::fs::create_dir_all(&temp).unwrap();
    let _cleanup = TempDir(temp.clone());
    let mut passed = 0;
    let mut skipped = 0;
    let mut failed = Vec::new();
    for suite in ["rv32ui", "rv32um", "rv32ua", "rv32uc", "rv32mi"] {
        let mut tests: Vec<_> = std::fs::read_dir(root.join("isa").join(suite))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "S"))
            .collect();
        tests.sort();
        for source in tests {
            let name = format!("{suite}-{}", source.file_stem().unwrap().to_string_lossy());
            let out = temp.join(&name);
            let march = if suite == "rv32uc" {
                "rv32imac_zicsr_zifencei"
            } else {
                "rv32ima_zicsr_zifencei"
            };
            let build = Command::new("clang")
                .arg("--target=riscv32-unknown-elf")
                .arg(format!("-march={march}"))
                .args([
                    "-mabi=ilp32",
                    "-mno-relax",
                    "-nostdlib",
                    "-nostartfiles",
                    "-static",
                    "-fuse-ld=lld",
                ])
                .arg(format!("-I{}", root.join("env/p").display()))
                .arg(format!("-I{}", root.join("isa/macros/scalar").display()))
                .arg(format!("-T{}", root.join("env/p/link.ld").display()))
                .arg(&source)
                .arg("-o")
                .arg(&out)
                .output()
                .unwrap();
            assert!(
                build.status.success(),
                "{name}: build failed: {}",
                String::from_utf8_lossy(&build.stderr)
            );
            let bytes = std::fs::read(&out).unwrap();
            let (mut bus, entry, tohost) = support::elf::load(&bytes).unwrap();
            let mut hart = Hart::new(Hazard3Config::default());
            hart.set_pc(entry);
            let mut cache = DecodeCache::new();
            let mut result = 0;
            for _ in 0..1_000_000 {
                hart.step(&mut bus, &(), &mut cache);
                result = bus.word(tohost);
                if result != 0 {
                    break;
                }
            }
            if let Some((_, reason)) = EXPECTED_SKIP.iter().find(|(n, _)| *n == name) {
                assert_ne!(result, 1, "{name}: unexpectedly passed; remove skip");
                println!("SKIP {name}: {reason}");
                skipped += 1;
            } else if result == 1 {
                println!("PASS {name}");
                passed += 1;
            } else {
                println!(
                    "FAIL {name}: tohost={result:#x}, pc={:#x}, mcause={:?}",
                    hart.pc(),
                    hart.csr_read_debug(0x342)
                );
                failed.push(name);
            }
        }
    }
    println!("riscv-tests: {passed} pass, {skipped} skip");
    assert!(failed.is_empty(), "failed: {failed:?}");
}
