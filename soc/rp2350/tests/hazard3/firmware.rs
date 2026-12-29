use mimop_testkit::{scratch::ScratchDir, toolchain::require_toolchain_or_skip};
use std::{fs, process::Command};

pub fn assemble(base: u32, code: &str) -> Option<Vec<u8>> {
    let mut clang = Command::new("clang");
    clang.args(["--target=riscv32-unknown-elf", "-c"]);
    if !clang
        .args(["-x", "assembler", "/dev/null", "-o", "/dev/null"])
        .output()
        .is_ok_and(|o| o.status.success())
        || !Command::new("ld.lld")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        require_toolchain_or_skip("missing clang riscv32 target or ld.lld");
        return None;
    }
    let dir = ScratchDir::new("hazard3");
    fs::write(
        dir.join("main.s"),
        format!(".text\n.global _start\n_start:\n{code}\n1: j 1b\n"),
    )
    .unwrap();
    fs::write(
        dir.join("map.ld"),
        format!("SECTIONS {{ . = {base:#x}; .text : {{ *(.text) }} }}"),
    )
    .unwrap();
    for (tool, args) in [
        (
            "clang",
            &[
                "--target=riscv32-unknown-elf",
                "-march=rv32imac_zicsr",
                "-c",
                "main.s",
                "-o",
                "main.o",
            ][..],
        ),
        ("ld.lld", &["-T", "map.ld", "main.o", "-o", "main.elf"][..]),
    ] {
        let o = Command::new(tool)
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{tool}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    Some(fs::read(dir.join("main.elf")).unwrap())
}
