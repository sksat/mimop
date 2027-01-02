//! USB boot (BOOTSEL) through the mask ROM: RP2040 datasheet §§2.8.4 and 2.8.5.
use mimop::{
    bus::BusAccessor,
    state::SaveState,
    time::Tick,
    usb::{Status, Transfer, UsbHost},
};
use mimop_rp2040::{
    bootrom::{BootMode, BootRom},
    system::Rp2040System,
};
use mimop_testkit::firmware::{PICO_SDK_HELLO_SERIAL_LINE, build_pico_sdk_rp2040, elf_to_uf2};

fn advance(s: &mut Rp2040System, ticks: u64) {
    s.run_until(Tick(s.current_tick.0 + ticks));
    assert!(!s.is_halted(), "{}", s.debug_summary());
}

fn rom() -> Option<BootRom> {
    let path = mimop_testkit::bootrom::supplied_rp2040_rom()?;
    Some(BootRom::new(std::fs::read(path).unwrap()).unwrap())
}

fn attach(s: &mut Rp2040System) {
    s.set_cable(true);
    for _ in 0..100 {
        advance(s, 1_000_000);
        if matches!(s.status(), Status::Ready | Status::NoCdc) {
            return;
        }
    }
    panic!("{:?} {}", s.status(), s.debug_summary());
}

fn transfer(s: &mut Rp2040System, t: Transfer) -> Vec<u8> {
    s.submit(t).unwrap();
    for _ in 0..8_000 {
        // A reboot command resets the chip 5 ms after its status stage.
        advance(s, 8_000);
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

#[test]
fn uf2_drive_programs_flash_and_starts_it() {
    let Some((rom, image, uf2)) = rom_and_image() else {
        return;
    };
    let mut s = Rp2040System::new();
    s.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    s.boot_from_usb_drive(&uf2).unwrap();
    hello(&mut s);
    assert!(s.bus.flash().as_slice() == image);
}

/// The ROM resets into the application that is in the flash.
fn hello(s: &mut Rp2040System) {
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

/// The ROM, the contents of the flash and the UF2 file of the same firmware.
fn rom_and_image() -> Option<(BootRom, Vec<u8>, Vec<u8>)> {
    let (rom, fw) = (rom()?, build_pico_sdk_rp2040(env!("CARGO_MANIFEST_DIR"))?);
    let mut s = Rp2040System::new();
    s.set_boot_mode(BootMode::RomFlash(rom.clone())).unwrap();
    s.load_elf(&fw.hello_serial).unwrap();
    let uf2 = elf_to_uf2(&fw.hello_serial).unwrap();
    Some((rom, s.bus.flash().as_slice().to_vec(), uf2))
}

/// PICOBOOT command (§2.8.5.4). The result holds the data of a read.
fn command(s: &mut Rp2040System, id: u8, args: &[u32], data: Option<&[u8]>) -> Vec<u8> {
    let length = match id {
        READ => args[1],
        WRITE => args[1],
        _ => 0,
    };
    let size = if id == EXCLUSIVE { 1 } else { args.len() * 4 };
    let words = [0x431f_d10b, 7, u32::from(id) | (size as u32) << 8, length];
    let mut packet: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    packet.extend(args.iter().flat_map(|w| w.to_le_bytes()));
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
    if let Some(data) = data {
        transfer(s, out(data.to_vec()));
    }
    if id & 0x80 == 0 {
        assert!(transfer(s, input(0)).is_empty());
        return vec![];
    }
    let result = transfer(s, input(length as u16));
    transfer(s, out(vec![]));
    result
}

const EXCLUSIVE: u8 = 1;
const REBOOT: u8 = 2;
const ERASE: u8 = 3;
const READ: u8 = 0x84;
const WRITE: u8 = 5;
const EXIT_XIP: u8 = 6;
const EXEC: u8 = 8;

#[test]
fn picoboot_programs_flash_runs_code_and_reboots() {
    let Some((rom, image, _)) = rom_and_image() else {
        return;
    };
    let mut s = Rp2040System::new();
    s.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    attach(&mut s);
    command(&mut s, EXCLUSIVE, &[1], None);
    command(&mut s, EXIT_XIP, &[], None);
    let used = image.iter().rposition(|&b| b != 0xff).unwrap() + 1;
    let used = used.next_multiple_of(256);
    let sectors = used.next_multiple_of(4096) as u32;
    command(&mut s, ERASE, &[0x1000_0000, sectors], None);
    for (n, page) in image[..used].chunks(4096).enumerate() {
        let address = 0x1000_0000 + n as u32 * 4096;
        command(&mut s, WRITE, &[address, page.len() as u32], Some(page));
        let read = command(&mut s, READ, &[address, page.len() as u32], None);
        assert!(read == page);
    }
    assert!(s.bus.flash().as_slice() == image);

    // ldr r0, [pc, #4]; str r0, [r0]; bx lr; nop; .word 0x20000100
    let code: Vec<u8> = [0x4801u16, 0x6000, 0x4770, 0x46c0, 0x0100, 0x2000]
        .iter()
        .flat_map(|h| h.to_le_bytes())
        .collect();
    command(&mut s, WRITE, &[0x2000_0000, 12], Some(&code));
    command(&mut s, EXEC, &[0x2000_0000], None);
    let marker = s
        .bus
        .read32(&mimop_rp2040::bus::MasterId::Cpu0, 0x2000_0100);
    assert_eq!(marker, Ok(0x2000_0100));

    // dToken, dStatusCode, bCmdId, bInProgress
    let status = transfer(
        &mut s,
        Transfer::control([0xc1, 0x42, 0, 0, 1, 0, 16, 0], vec![]),
    );
    assert_eq!(status[..10], [7, 0, 0, 0, 0, 0, 0, 0, EXEC, 0]);

    command(&mut s, REBOOT, &[0, 0x2004_2000, 10], None);
    hello(&mut s);
}

#[test]
fn bootsel_button_selects_usb_boot_at_reset() {
    let Some((rom, image, _)) = rom_and_image() else {
        return;
    };
    let mut s = Rp2040System::new();
    s.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    assert!(s.boot_from_usb_drive(&image).is_err());
    s.load_flash_bytes(0x1000_0000, &image).unwrap();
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
    let Some((rom, _, uf2)) = rom_and_image() else {
        return;
    };
    let mut s = Rp2040System::new();
    s.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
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
