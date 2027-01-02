//! USB boot (BOOTSEL) through the mask ROM: RP2350 datasheet §§5.5 and 5.6. Most of this ROM code
//! runs in the Non-secure state.
use mimop::{
    state::SaveState,
    time::Tick,
    usb::{Status, Transfer, UsbHost},
};
use mimop_rp2350::{
    bootrom::{BootMode, BootRom},
    errata::{ErrataConfig, REGISTRY},
    system::{Arch, Rp2350System},
};
use mimop_testkit::firmware::{
    PICO_SDK_HELLO_SERIAL_LINE, UF2_RP2350_ARM_S, UF2_RP2350_RISCV, build_pico_sdk_rp2350,
    elf_to_uf2_family,
};

const FLASH: u32 = 0x1000_0000;

fn advance(s: &mut Rp2350System, ticks: u64) {
    s.run_until(Tick(s.current_tick.0 + ticks));
    assert!(
        !s.is_halted(),
        "{:?} {}",
        s.halt_reason(),
        s.debug_summary()
    );
}

/// An empty board with the mask ROM.
fn board() -> Option<Rp2350System> {
    let path = mimop_testkit::bootrom::supplied_rp2350_rom()?;
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut variant = REGISTRY.default;
    variant.revision = match rom.version() {
        2 => "A2",
        3 => "A3",
        _ => "A4",
    };
    let mut s = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
    s.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    Some(s)
}

/// An empty board, and the contents of the flash and the UF2 file of a firmware.
fn board_and_image() -> Option<(Rp2350System, Vec<u8>, Vec<u8>)> {
    let (s, fw) = (board()?, build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR"))?);
    let mut loaded = board()?;
    loaded.load_elf(&fw.hello_serial).unwrap();
    let uf2 = elf_to_uf2_family(&fw.hello_serial, UF2_RP2350_ARM_S).unwrap();
    Some((s, loaded.bus.xip().as_slice().to_vec(), uf2))
}

fn attach(s: &mut Rp2350System) {
    s.set_cable(true);
    for _ in 0..200 {
        advance(s, 1_000_000);
        if matches!(s.status(), Status::Ready | Status::NoCdc) {
            return;
        }
    }
    panic!("{:?} {}", s.status(), s.debug_summary());
}

fn transfer(s: &mut Rp2350System, t: Transfer) -> Vec<u8> {
    s.submit(t).unwrap();
    for _ in 0..800 {
        advance(s, 160_000);
        if let Some(r) = s.result() {
            return r.unwrap();
        }
    }
    panic!("{:?} {}", s.status(), s.debug_summary());
}

fn sector(lba: u32, write: Option<Vec<u8>>) -> Transfer {
    Transfer::Sector {
        input: 0x81,
        output: 2,
        lba,
        write,
    }
}

/// The ROM resets into the application that is in the flash.
fn hello(s: &mut Rp2350System) {
    let mut output = Vec::new();
    for _ in 0..400 {
        advance(s, 1_000_000);
        output.extend(s.periph.uart0.drain_tx());
        if output.len() >= PICO_SDK_HELLO_SERIAL_LINE.len() {
            break;
        }
    }
    assert!(output.starts_with(PICO_SDK_HELLO_SERIAL_LINE), "{output:?}");
}

/// PICOBOOT command (§5.6.4). The result holds the data of a read.
fn command(s: &mut Rp2350System, id: u8, args: &[u8], data: Data) -> Vec<u8> {
    let length = match data {
        Data::None => 0,
        Data::In(length) => length,
        Data::Out(data) => data.len() as u32,
    };
    let words = [
        0x431f_d10b,
        7,
        u32::from(id) | (args.len() as u32) << 8,
        length,
    ];
    let mut packet: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    packet.extend(args);
    packet.resize(32, 0);
    let out = |data: Vec<u8>| Transfer::Out {
        endpoint: 3,
        size: 64,
        data,
    };
    let input = |length| Transfer::In {
        endpoint: 0x84,
        size: 64,
        length,
    };
    transfer(s, out(packet));
    match data {
        Data::In(length) => {
            let result = transfer(s, input(length as u16));
            transfer(s, out(vec![]));
            return result;
        }
        Data::Out(data) => {
            transfer(s, out(data.to_vec()));
        }
        Data::None => {}
    }
    assert!(transfer(s, input(0)).is_empty());
    vec![]
}

#[derive(Clone, Copy)]
enum Data<'a> {
    None,
    In(u32),
    Out(&'a [u8]),
}

/// dToken, dStatusCode, bCmdId, bInProgress of the last command.
fn status(s: &mut Rp2350System) -> (u32, u8) {
    let status = transfer(
        s,
        Transfer::control([0xc1, 0x42, 0, 0, 1, 0, 16, 0], vec![]),
    );
    assert_eq!(status[..4], [7, 0, 0, 0]);
    assert_eq!(status[9], 0);
    (
        u32::from_le_bytes(status[4..8].try_into().unwrap()),
        status[8],
    )
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|w| w.to_le_bytes()).collect()
}

const EXCLUSIVE: u8 = 1;
const ERASE: u8 = 3;
const READ: u8 = 0x84;
const WRITE: u8 = 5;
const EXIT_XIP: u8 = 6;
const REBOOT2: u8 = 0xa;
const GET_INFO: u8 = 0x8b;
const OTP_READ: u8 = 0x8c;
const OTP_WRITE: u8 = 0xd;

#[test]
fn uf2_drive_programs_flash_and_starts_it() {
    let Some((mut s, image, uf2)) = board_and_image() else {
        return;
    };
    let mut without_rom = Rp2350System::new();
    without_rom.boot_from_usb_drive(&uf2).unwrap();
    hello(&mut without_rom);
    assert!(without_rom.bus.xip().as_slice() == image);
    assert!(s.boot_from_usb_drive(&image).is_err(), "not a UF2 file");
    s.boot_from_usb_drive(&uf2).unwrap();
    hello(&mut s);
    assert!(s.bus.xip().as_slice() == image);
}

/// The family of the file selects the cores that the ROM starts (§5.5.3).
#[test]
fn uf2_drive_starts_a_riscv_image() {
    let Some(elf) = mimop_testkit::hazard3::assemble(
        FLASH,
        ".word 0xffffded3,0x11010142,0x344,_start+32,0x20080100,0x4ff,0,0xab123579
         .option norvc
         li t0,0x20000800
         li t1,42
         sw t1,0(t0)
         1: j 1b",
    ) else {
        return;
    };
    let Some(mut s) = board() else { return };
    s.boot_from_usb_drive(&elf_to_uf2_family(&elf, UF2_RP2350_RISCV).unwrap())
        .unwrap();
    for _ in 0..200 {
        advance(&mut s, 1_000_000);
        if s.bus.sram().read32(0x2000_0800) == Some(42) {
            break;
        }
    }
    assert_eq!(s.bus.sram().read32(0x2000_0800), Some(42));
    assert_eq!(s.arch_sel().core0, Arch::RiscV);
}

#[test]
fn picoboot_programs_flash_and_otp_and_reboots() {
    let Some((mut s, image, _)) = board_and_image() else {
        return;
    };
    attach(&mut s);
    command(&mut s, EXCLUSIVE, &[1], Data::None);
    command(&mut s, EXIT_XIP, &[], Data::None);
    let used = image.iter().rposition(|&b| b != 0xff).unwrap() + 1;
    let used = used.next_multiple_of(256);
    let sectors = used.next_multiple_of(4096) as u32;
    command(&mut s, ERASE, &words(&[FLASH, sectors]), Data::None);
    for (n, page) in image[..used].chunks(4096).enumerate() {
        let range = words(&[FLASH + n as u32 * 4096, page.len() as u32]);
        command(&mut s, WRITE, &range, Data::Out(page));
        let read = command(&mut s, READ, &range, Data::In(page.len() as u32));
        assert!(read == page);
    }
    assert_eq!(status(&mut s), (0, READ));

    // SYS_INFO_CHIP_INFO: word count, flags, package and the device ID of the OTP.
    let info = command(
        &mut s,
        GET_INFO,
        &[1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        Data::In(20),
    );
    assert_eq!(info[..8], words(&[4, 1])[..]);

    // One row with ECC, then the same row without it.
    let row = |ecc| [0x00, 0x0c, 1, 0, ecc];
    command(&mut s, OTP_WRITE, &row(1), Data::Out(&[0x34, 0x12]));
    assert_eq!(
        command(&mut s, OTP_READ, &row(1), Data::In(2)),
        [0x34, 0x12]
    );
    let raw = command(&mut s, OTP_READ, &row(0), Data::In(4));
    assert_eq!(raw[..2], [0x34, 0x12]);

    command(&mut s, REBOOT2, &words(&[0, 10, 0, 0]), Data::None);
    hello(&mut s);
    assert!(s.bus.xip().as_slice() == image);
}

/// The ROM refuses what the boot key's permissions do not allow, without a halt of the chip.
#[test]
fn picoboot_refuses_secure_memory() {
    let Some(mut s) = board() else { return };
    attach(&mut s);
    command(&mut s, EXCLUSIVE, &[1], Data::None);
    let mut packet = words(&[
        0x431f_d10b,
        7,
        0x0800 | u32::from(READ),
        64,
        0x4000_0000,
        64,
    ]);
    packet.resize(32, 0);
    s.submit(Transfer::Out {
        endpoint: 3,
        size: 64,
        data: packet,
    })
    .unwrap();
    advance(&mut s, 2_000_000);
    assert!(matches!(s.result(), Some(Ok(_))));
    assert_eq!(status(&mut s), (4, READ));
}

#[test]
fn bootsel_button_selects_usb_boot_at_reset() {
    let Some((mut s, image, _)) = board_and_image() else {
        return;
    };
    s.load_flash_bytes(FLASH, &image).unwrap();
    s.set_cable(false);
    s.run_pin_reset();
    hello(&mut s);
    s.set_bootsel(true);
    s.run_pin_reset();
    attach(&mut s);
    s.set_bootsel(false);
    let mbr = transfer(&mut s, sector(0, None));
    assert_eq!(mbr[510..], [0x55, 0xaa]);
    s.run_pin_reset();
    hello(&mut s);
}

#[test]
fn usb_boot_state_continues_in_the_middle_of_a_write() {
    let Some((mut s, _, uf2)) = board_and_image() else {
        return;
    };
    attach(&mut s);
    let blocks: Vec<_> = uf2.chunks(512).collect();
    transfer(&mut s, sector(1000, Some(blocks[0].to_vec())));
    s.submit(sector(1001, Some(blocks[1].to_vec()))).unwrap();
    for cut in [1_000, 77_777, 300_001] {
        advance(&mut s, cut);
        let mut other = s.fork().unwrap();
        let end = s.current_tick.0 + 50_000;
        s.run_until(Tick(end));
        while other.current_tick.0 < end {
            other.step_one();
        }
        assert!(s.save_state().unwrap() == other.save_state().unwrap());
    }
}
