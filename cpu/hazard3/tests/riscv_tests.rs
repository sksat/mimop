mod support;
use essiun_hazard3::{DecodeCache, Hart, Hazard3Config};
use std::{path::Path, process::Command};
const RISCV_TESTS_COMMIT: &str = "9117a35d5a906a1380d50d4d6b87be5e6d29be82";
// Not toolchain-gated: these ISA cases need features this Hazard3 configuration lacks.
const EXPECTED_SKIP: &[(&str, &str)] = &[
    ("rv32ui-ma_data", "Hazard3 traps misaligned data accesses"),
    (
        "rv32mi-breakpoint",
        "requires optional debug trigger CSRs (tcontrol/tselect/tdata*)",
    ),
];
fn rtl_compatible_source(name: &str, source: &str) -> String {
    let bounds = match name {
        "rv32ui-fence" => Some((
            "  # fence iorw, iorw with rd = a4",
            "  # empty predecessor and successor sets",
        )),
        "rv32ui-fence_i" => Some(("TEST_CASE( 5, a4, 0x77", "TEST_PASSFAIL")),
        "rv32mi-instret_overflow" => Some(("#if __riscv_xlen == 32", "#endif")),
        _ => None,
    };
    if let Some((begin, end)) = bounds {
        let (before, rest) = source.split_once(begin).expect("pinned ISA test start");
        let (_, after) = rest.split_once(end).expect("pinned ISA test end");
        if name == "rv32mi-instret_overflow" {
            format!("{before}{after}")
        } else {
            format!("{before}{end}{after}")
        }
    } else {
        source.to_owned()
    }
}
struct TempDir(std::path::PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn riscv_tests() {
    let override_root = std::env::var("ESSIUN_RISCV_TESTS_DIR").ok();
    let root = Path::new(
        override_root
            .as_deref()
            .unwrap_or(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/riscv-tests")),
    );
    if !(root.join("isa/rv32ui/add.S").exists() && root.join("env/p/riscv_test.h").exists()) {
        essiun_testkit::toolchain::require_toolchain_or_skip(&format!(
            "riscv-tests checkout missing at {} (expected {RISCV_TESTS_COMMIT}); \
             run `git submodule update --init --recursive cpu/hazard3/tests/riscv-tests`",
            root.display()
        ));
        return;
    }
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
        || !Command::new("ld.lld")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "missing clang riscv32 target or ld.lld",
        );
        return;
    }
    let temp = std::env::temp_dir().join(format!("essiun-riscv-{}", std::process::id()));
    std::fs::create_dir_all(&temp).unwrap();
    let _cleanup = TempDir(temp.clone());
    let mut passed = 0;
    let mut skipped = 0;
    let mut failed = Vec::new();
    for suite in [
        "rv32ui",
        "rv32um",
        "rv32ua",
        "rv32uc",
        "rv32mi",
        "rv32uzba",
        "rv32uzbb",
        "rv32uzbs",
        "rv32uzbkb",
    ] {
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
            let build_source = if matches!(
                name.as_str(),
                "rv32ui-fence" | "rv32ui-fence_i" | "rv32mi-instret_overflow"
            ) {
                let included = source
                    .parent()
                    .unwrap()
                    .join(if suite == "rv32mi" {
                        "../rv64mi"
                    } else {
                        "../rv64ui"
                    })
                    .join(source.file_name().unwrap());
                let content = std::fs::read_to_string(&included).unwrap();
                let adapted = temp.join(format!("{name}.S"));
                std::fs::write(
                    &adapted,
                    format!("#define RVTEST_RV64U RVTEST_RV32U\n#define RVTEST_RV64M RVTEST_RV32M\n#define __MACHINE_MODE\n{}", rtl_compatible_source(&name, &content)),
                )
                .unwrap();
                adapted
            } else {
                source.clone()
            };
            let march = if suite.starts_with("rv32uzb") {
                "rv32ima_zicsr_zifencei_zba_zbb_zbs_zbkb"
            } else if suite == "rv32uc" {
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
                    // LLVM 18 (Ubuntu 24.04, the CI image) does not know the
                    // `tcontrol` CSR name used by rv32mi-breakpoint; spell it
                    // by number (CSR_TCONTROL in env/encoding.h).
                    "-Dtcontrol=0x7a5",
                ])
                .arg(format!("-I{}", root.join("env/p").display()))
                .arg(format!("-I{}", root.join("isa/macros/scalar").display()))
                .arg(format!("-T{}", root.join("env/p/link.ld").display()))
                .arg(&build_source)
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
    assert_eq!(
        (passed, skipped),
        (110, 2),
        "unexpected ISA suite inventory"
    );
}
