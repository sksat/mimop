#[path = "pico_boot/build.rs"]
mod build;
use mimop::{
    state::SaveState,
    time::Tick,
    usb::{Status, UsbHost},
};
use mimop_rp2040::{system::Rp2040System as Pico, timer::SYS_CLK_HZ};
use sha2::{Digest, Sha512};

const HELLO: u8 = 1;
const DATA: u8 = 2;
const FINISH: u8 = 3;
const INFO: u8 = 5;
const SET_MODE: u8 = 6;
const SET_HANG: u8 = 9;
const HELLO_ACK: u8 = 0x81;
const DATA_ACK: u8 = 0x82;
const DONE: u8 = 0x83;
const AUTH_OK: u8 = 0x85;
const INFO_ACK: u8 = 0x86;

const STAY: u32 = 0xb007_10ad;
const FLASH: u32 = 0x1000_0000;
const A: u32 = FLASH + 448 * 1024 + 256;
const B: u32 = A + 800 * 1024;

fn advance(s: &mut Pico, t: u64) {
    s.run_until(Tick(s.current_tick.0 + t));
    assert!(!s.is_halted(), "{}", s.debug_summary());
}

fn word(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}

fn reply(s: &mut Pico, kind: u8) -> Vec<u8> {
    let mut bytes = vec![];
    for _ in 0..130 {
        advance(s, 500_000);
        bytes.extend(s.receive());
        if bytes.len() >= 5 && bytes.len() >= 5 + word(&bytes[1..]) as usize {
            assert_eq!(bytes[0], kind, "{bytes:x?}");
            assert_eq!(bytes.len(), 5 + word(&bytes[1..]) as usize);
            return bytes.split_off(5);
        }
    }
    panic!(
        "waiting for {kind:x}: {bytes:x?} {:?} {}",
        s.status(),
        s.debug_summary()
    )
}

fn request(s: &mut Pico, k: u8, p: &[u8], expected: u8) -> Vec<u8> {
    let frame = [&[k][..], &(p.len() as u32).to_le_bytes(), p].concat();
    assert_eq!(s.send(&frame), frame.len());
    reply(s, expected)
}

fn connect(s: &mut Pico, mode: u8, active: u8, target: u32) {
    s.set_cable(true);
    s.set_dtr(true);
    assert!(reply(s, AUTH_OK).is_empty());
    assert_eq!(s.status(), Status::Ready);
    let info = request(s, INFO, &[], INFO_ACK);
    assert_eq!(info[..3], [mode, active, 1]);
    assert_eq!(word(&info[3..]), target);
}

fn start(s: &mut Pico, addr: u32, image: &[u8]) {
    // Protocol v1, manifest v1, SHA-512, no authentication (DESIGN §6).
    let mut hello = b"\x01\0PBMF\x01\0\x01\0".to_vec();
    for n in [0x50425731, 0, addr, image.len() as u32] {
        hello.extend(n.to_le_bytes());
    }
    hello.extend(Sha512::digest(image));
    hello.extend([0; 64]);
    assert_eq!(word(&request(s, HELLO, &hello, HELLO_ACK)), 4096);
}

fn data(s: &mut Pico, image: &[u8]) {
    // Leave room for the frame header in the 4096-byte USB host queue.
    let mut sent = 0;
    for chunk in image.chunks(4000) {
        sent += chunk.len();
        assert_eq!(word(&request(s, DATA, chunk, DATA_ACK)), sent as u32);
    }
}

fn slot(s: &Pico, addr: u32) -> &[u8] {
    &s.bus.flash().as_slice()[(addr - FLASH - 256) as usize..]
}

fn upload(s: &mut Pico, addr: u32, image: &[u8]) {
    start(s, addr, image);
    data(s, image);
    finish(s, addr, image);
}

fn finish(s: &mut Pico, addr: u32, image: &[u8]) {
    assert!(request(s, FINISH, &[], DONE).is_empty());
    let f = slot(s, addr);
    assert_eq!(&f[..8], b"PBFW\x01\0\0\0");
    assert_eq!(word(&f[8..]), image.len() as u32);
    assert_eq!(word(&f[12..]), crc32fast::hash(image));
    assert_eq!(word(&f[16..]), crc32fast::hash(&f[..16]));
    assert_eq!(&f[20..256], &[255; 236]);
    assert_eq!(&f[256..256 + image.len()], image);
}

fn upload_with_replay(s: &mut Pico, image: &[u8]) {
    start(s, B, image);
    let (prefix, tail) = image.split_at(image.len() - 128);
    data(s, prefix);
    let saved = s.save_state().unwrap();
    let mut restored = Pico::new();
    restored.restore_state(&saved).unwrap();
    for system in [&mut *s, &mut restored] {
        assert_eq!(
            word(&request(system, DATA, tail, DATA_ACK)),
            image.len() as u32
        );
        finish(system, B, image);
    }
    assert_eq!(s.current_tick, restored.current_tick);
    assert_eq!(s.bus.flash().as_slice(), restored.bus.flash().as_slice());
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release-only: minutes in debug")]
fn usb_update() {
    let Some((elf, reboot, heartbeat)) = build::firmware() else {
        return;
    };
    let mut s = Pico::new();
    s.load_flash_bytes(FLASH, &vec![255; 2 << 20]).unwrap();
    s.load_elf(&elf).unwrap();
    connect(&mut s, 0, 0, A);
    check_quarantine(s.fork().unwrap(), &reboot);

    upload(&mut s, A, &reboot);
    // Let the firmware reset itself and observe the guest's request before it is consumed.
    advance(&mut s, 37_000_000);
    let limit = s.current_tick.0 + 1_000_000;
    while s.periph.watchdog.scratch(4) != STAY {
        assert!(
            s.current_tick.0 < limit && !s.is_halted(),
            "{}",
            s.debug_summary()
        );
        s.step_one();
    }
    assert!((A..A + reboot.len() as u32).contains(&s.core0.cpu.pc));
    connect(&mut s, 0, 0, A);
    assert_eq!(s.periph.watchdog.scratch(4), 0);
    assert!(request(&mut s, SET_MODE, &[1], DONE).is_empty());
    // Once Done is on the wire, SYSRESETREQ can cut short the USB drain delay.
    reset(&mut s);
    connect(&mut s, 1, 0, B);
    upload_with_replay(&mut s, &heartbeat);
    assert_eq!(config(&s)[6..9], [1, 1, 0]);
    reset(&mut s);
    advance(&mut s, 5_000_000);
    check_b(&s);
    assert_eq!(s.periph.watchdog.scratch(5), 0x7b10_0001);
    assert_eq!(config(&s)[6..9], [1, 1, 1]);
    reset(&mut s);
    advance(&mut s, 5_000_000);
    check_b(&s);
    assert_eq!(s.periph.watchdog.scratch(5), 0);

    // heartbeat has no upload button. Issue the same stay request as the A guest.
    s.periph.watchdog.set_scratch(4, STAY);
    reset(&mut s);
    connect(&mut s, 1, 1, A);
    assert!(request(&mut s, SET_HANG, &1000u32.to_le_bytes(), DONE).is_empty());
    s.periph.watchdog.set_scratch(4, STAY);
    reset(&mut s);
    connect(&mut s, 1, 1, A);
    check_revert(s);
}

fn check_revert(mut s: Pico) {
    let mut hang = 0x2004_2000u32.to_le_bytes().to_vec();
    hang.extend((A + 9).to_le_bytes());
    hang.extend([0x30, 0xbf, 0xfd, 0xe7]); // WFI; branch back if an interrupt wakes us.
    upload(&mut s, A, &hang);
    // RUN clears scratch, so every subsequent attempt must come from the watchdog.
    s.run_pin_reset();
    advance(&mut s, 5_000_000);
    for attempt in 1..=3 {
        assert!(
            s.is_sleeping(0) && (A..A + hang.len() as u32).contains(&s.core0.cpu.pc),
            "{}",
            s.debug_summary()
        );
        assert_eq!(s.periph.watchdog.scratch(5), 0x7b10_0000 | attempt);
        let deadline = s.periph.watchdog.deadline();
        let delta = deadline - s.current_tick.0;
        // SET_HANG selects the minimum of a million watchdog ticks. This path counts 12 cycles of
        // the 6.5 MHz ring oscillator for each. Up to 5M ticks have elapsed since boot.
        let timeout = 12_000_000 * SYS_CLK_HZ / 6_500_000;
        assert!(
            (timeout - 5_000_000..=timeout).contains(&delta),
            "attempt {attempt}: {delta}"
        );
        advance(&mut s, delta + 5_000_000);
        assert_eq!(s.periph.watchdog.read(8, s.current_tick.0), 1);
    }
    // Only heartbeat starts the crystal after the RUN reset.
    advance(&mut s, 20_000_000);
    check_b(&s);
    advance(&mut s, SYS_CLK_HZ);
    assert_eq!(s.pin_levels() & (1 << 15), 0);
    assert_eq!(s.periph.watchdog.scratch(5), 0);
    assert_eq!(config(&s)[6..9], [1, 1, 1]);
}

fn config(s: &Pico) -> &[u8] {
    s.bus.flash().as_slice()[0x6e000..0x70000]
        .as_chunks::<256>()
        .0
        .iter()
        .filter(|r| &r[..4] == b"PBCF" && word(&r[121..]) == crc32fast::hash(&r[..121]))
        .max_by_key(|r| word(&r[117..]))
        .unwrap()
}

fn reset(s: &mut Pico) {
    assert!(s.write_ppb(0, 0xe000_ed0c, 0x05fa_0004));
}

fn check_b(s: &Pico) {
    assert!(
        (B..B + 800 * 1024).contains(&s.core0.cpu.pc),
        "{}",
        s.debug_summary()
    );
    assert_ne!(s.pin_levels() & (1 << 15), 0, "{}", s.debug_summary());
    assert_eq!(s.periph.watchdog.deadline(), u64::MAX);
}

fn check_quarantine(mut torn: Pico, reboot: &[u8]) {
    // DESIGN §5.3: quarantine only the first sector of a torn Single upload.
    let mut partial = reboot[..8].to_vec();
    partial.resize(5000, 0x55);
    start(&mut torn, A, &partial);
    data(&mut torn, &partial[..4352]);
    assert_eq!(&slot(&torn, A)[..512], &[255; 512]);
    assert_eq!(&slot(&torn, A)[512..4608], &[0x55; 4096]);
    assert_eq!(config(&torn)[112], 0);
    reset(&mut torn);
    connect(&mut torn, 0, 0, A);
    assert_eq!(&slot(&torn, A)[..4096], &[255; 4096]);
    assert_eq!(&slot(&torn, A)[4096..4608], &[0x55; 512]);
    assert_eq!(config(&torn)[112], 255);
}
