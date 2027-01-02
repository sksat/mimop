//! `--fixed-sys-clock` and `fixed_sys_clock` in `mimop.toml`.
use std::{fs, path::Path, process::Command};
#[path = "support/arm.rs"]
mod arm;

/// Divides clk_sys, which comes from the ring oscillator after a reset, and counts down from
/// 1000 in a loop of three cycles: more than 400 us then, 24 us at 125 MHz and 20 us at 150 MHz.
const CODE: [u16; 8] = [
    0x4803, // ldr  r0, =CLK_SYS_DIV
    0x4904, // ldr  r1, =0x10200   1 + 2/256 on the RP2350, 258 on the RP2040
    0x6001, // str  r1, [r0]
    0x4804, // ldr  r0, =1000
    0x3801, // subs r0, #1
    0xd1fd, // bne  .-2
    0xe7fe, // b    .
    0,
];

fn done(args: &[&str], target: &Path) -> bool {
    let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .arg("check")
        .arg(target)
        .args(["--timeout", "100us", "--assert", "r0 == 0"])
        .args(args)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.code() == Some(0) || out.status.code() == Some(1),
        "{text}"
    );
    out.status.success()
}

#[test]
fn the_option_and_the_project_keep_clk_sys_at_its_nominal_frequency() {
    let dir = mimop_testkit::scratch::ScratchDir::new("sys-clock");
    for (board, div) in [
        ("pico", 0x4000_8040u32),
        ("xiao-rp2040", 0x4000_8040),
        ("pico2", 0x4001_0040),
        ("xiao-rp2350", 0x4001_0040),
    ] {
        let fw = dir.path().join("clock.elf");
        let image = arm::arm_elf_image(0x2000_0000, 0x2004_0000, &CODE, &[div, 0x1_0200, 1000]);
        fs::write(&fw, image).unwrap();
        let board_arg = ["--board", board];
        assert!(!done(&board_arg, &fw), "{board}");
        assert!(
            done(&[&board_arg[..], &["--fixed-sys-clock"]].concat(), &fw),
            "{board}"
        );
        fs::write(
            dir.path().join("mimop.toml"),
            format!(
                "format_version = 1\nname = \"Clock\"\n[[boards]]\nid = \"main\"\n\
                 type = \"{board}\"\nfirmware = \"clock.elf\"\nfixed_sys_clock = true\n"
            ),
        )
        .unwrap();
        assert!(done(&[], dir.path()), "{board}");
    }
}

#[test]
fn other_boards_reject_the_option() {
    let dir = mimop_testkit::scratch::ScratchDir::new("sys-clock-other");
    let fw = dir.path().join("spin.elf");
    fs::write(
        &fw,
        arm::arm_elf_image(0x2000_0000, 0x2000_4000, &[0xe7fe, 0], &[]),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args(["run", "--board", "blue-pill", "--fixed-sys-clock"])
        .arg(&fw)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("require an RP2040 or RP2350"), "{text}");
}
