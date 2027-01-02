//! Each RP board answers with the identity and the size of the flash that it carries.
//! The firmware is `flash_chip.s` of each SoC.

use mimop::assert_dsl::MemWidth;
use mimop::board::{Board, BoardDebug};
use mimop::time::Tick;
use mimop_testkit::firmware::{build_asm, build_m33_asm};

const RP2040: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../soc/rp2040");
const RP2350: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../soc/rp2350");

fn check<B: Board + BoardDebug>(mut board: B, elf: &[u8], id: u64, mib: u64) {
    board.load_elf(elf).unwrap();
    board.run_until(Tick(10_000_000));
    let word = |address| board.read_memory(address, MemWidth::U32).unwrap();
    assert_eq!(word(0x2001_0000), id, "{}", board.debug_summary());
    for (index, at) in [0, 1, 2, 4, 8].into_iter().enumerate() {
        let index = index as u64;
        for address in [
            0x2001_0004 + 4 * index,
            0x2001_0018 + 4 * index,
            0x1000_0000 + (at << 20), // as a debugger reads it
        ] {
            // The flash ignores the address bits above its size.
            assert_eq!(
                word(address) == 0xdead_beef,
                at == 0 || at >= mib,
                "{at} MiB, {address:#x}"
            );
        }
    }
}

#[test]
fn rp2040_boards() {
    let Some(elf) = build_asm(RP2040, "flash_chip") else {
        return;
    };
    check(mimop_pico::Pico::new(), &elf, 0xef4015, 2);
    check(mimop_xiao_rp2040::XiaoRp2040::new(), &elf, 0xc84015, 2);
}

#[test]
fn rp2350_boards() {
    let Some(elf) = build_m33_asm(RP2350, "flash_chip") else {
        return;
    };
    check(mimop_pico2::Pico2::new(), &elf, 0xef4016, 4);
    check(mimop_xiao_rp2350::XiaoRp2350::new(), &elf, 0x856015, 2);
}

/// A definition chooses the flash of a board.
#[test]
fn a_definition_names_the_flash() {
    let Some(elf) = build_asm(RP2040, "flash_chip") else {
        return;
    };
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("flash_chips");
    std::fs::create_dir_all(&dir).unwrap();
    let firmware = dir.join("flash_chip.elf");
    std::fs::write(&firmware, elf).unwrap();
    for (flash, id, two, eight) in [
        ("bytes = 8_388_608", "0xef4017", "!=", "=="),
        (
            "bytes = 1_048_576, jedec = [0xc8, 0x40, 0x14]",
            "0xc84014",
            "==",
            "==",
        ),
    ] {
        let board = dir.join("board.toml");
        std::fs::write(
            &board,
            format!(
                "version = 1\n[identity]\nid = \"big\"\nname = \"Big\"\nmcu = \"rp2040\"\n\
                 [electrical]\nflash = {{ {flash} }}\n"
            ),
        )
        .unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_mimop"))
            .arg("check")
            .arg(&firmware)
            .arg("--board")
            .arg(&board)
            .args(["--timeout", "80ms", "--assert"])
            .arg(format!("memory_u32[0x20010000] == {id}"))
            .arg("--assert")
            .arg(format!("memory_u32[0x2001000c] {two} 0xdeadbeef"))
            .arg("--assert")
            .arg(format!("memory_u32[0x20010014] {eight} 0xdeadbeef"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{flash}\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
