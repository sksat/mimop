//! TIMER in the running chip (RP2040 datasheet §4.6).
use mimop::{debug::DebugTarget, state::SaveState, time::Tick};
use mimop_rp2040::system::Rp2040System as System;

const TIMER: u32 = 0x4005_4000;
const RAW: u32 = TIMER + 0x28;

fn peek(s: &mut System, address: u32) -> u32 {
    let mut word = [0; 4];
    assert_eq!(s.read_memory(address, &mut word), 4);
    u32::from_le_bytes(word)
}

fn running(code: &[u16]) -> System {
    let mut s = System::new();
    let bytes: Vec<u8> = code.iter().flat_map(|h| h.to_le_bytes()).collect();
    s.bus.sram_mut().load(0x2000_0000, &bytes);
    s.core0.cpu.pc = 0x2000_0000;
    s.core0.cpu.r[0] = TIMER;
    s
}

#[test]
fn firmware_pauses_the_timer_while_it_polls() {
    // movs r1, #1; str r1, [r0, #0x30]
    // 1: ldr r2, [r0, #0x28]; adds r3, #1; cmp r3, r4; bne 1b
    // movs r1, #0; str r1, [r0, #0x30]
    // 2: ldr r2, [r0, #0x28]; cmp r2, r5; blo 2b; b .
    let mut s = running(&[
        0x2101, 0x6301, 0x6a82, 0x3301, 0x42a3, 0xd1fb, 0x2100, 0x6301, 0x6a82, 0x42aa, 0xd3fc,
        0xe7fe,
    ]);
    s.core0.cpu.r[4] = 1_000;
    s.core0.cpu.r[5] = 20;
    let mut slow = s.fork().unwrap();
    for end in [700, 3_001, 4_100, 5_500] {
        s.run_until(Tick(end));
        while slow.current_tick.0 < end {
            slow.step_one();
        }
        assert!(s.save_state().unwrap() == slow.save_state().unwrap());
    }
    // The timer stood still for 1,000 laps of the first loop.
    assert!(s.core0.cpu.r[2] < 20);
    s.run_until(Tick(12_000));
    assert_eq!(s.core0.cpu.r[2], 20);
}

#[test]
fn a_halted_core_pauses_the_timer() {
    let mut s = running(&[0xe7fe]);
    s.run_until(Tick(1_250));
    assert_eq!(peek(&mut s, RAW), 10);
    s.halt(0);
    for _ in 0..1_000 {
        s.single_step(0);
    }
    assert!(s.current_tick.0 >= 2_250);
    assert_eq!(peek(&mut s, RAW), 10);
    // DBGPAUSE ignores both cores.
    assert_eq!(s.write_memory(TIMER + 0x2c, &[0; 4]), 4);
    let before = s.current_tick.0;
    for _ in 0..1_000 {
        s.single_step(0);
    }
    let counted = s.current_tick.0 / 125 - before / 125;
    assert_eq!(u64::from(peek(&mut s, RAW)), 10 + counted);
}
