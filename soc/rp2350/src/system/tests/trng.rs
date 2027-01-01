//! RP2350 §12.12: the TRNG interrupt and its clock.

use super::super::*;
use Rp2350System as System;
use mimop::state::SaveState;

const CODE: u32 = 0x2008_0000;
const HANDLER: u32 = CODE + 0x100;
const VTOR: u32 = CODE + 0x800;
const TRNG: u32 = 0x400f_0000;
const CLOCKS: u32 = 0x4001_0000;

fn poke(s: &mut System, address: u32, value: u32) {
    assert_eq!(s.probe_write(address, &value.to_le_bytes()), 4);
}

/// Core 0 runs `code` while the TRNG collects raw samples, one in ten cycles.
fn collecting(code: &[u16]) -> System {
    let mut s = System::new();
    let bytes: Vec<_> = code.iter().flat_map(|op| op.to_le_bytes()).collect();
    s.bus.sram_mut().load(CODE, &bytes);
    s.bus.sram_mut().load(HANDLER, &0xe7feu16.to_le_bytes());
    let vector = (HANDLER | 1).to_le_bytes();
    s.bus.sram_mut().load(VTOR + 4 * (16 + 39), &vector);
    s.scs0.write(0xd08, VTOR);
    let CpuCore::Arm(cpu) = &mut s.core0 else {
        unreachable!()
    };
    cpu.reg.set_pc(CODE);
    cpu.reg.set_sp_main(CODE + 0x800);
    assert!(s.nvic0.write_reg(0x104, 1 << 7));
    for (offset, value) in [(0x130, 10), (0x138, 14), (0x100, 14), (0x12c, 1)] {
        poke(&mut s, TRNG + offset, value);
    }
    s
}

fn pc(s: &System) -> u32 {
    let CpuCore::Arm(cpu) = &s.core0 else {
        unreachable!()
    };
    cpu.reg.pc()
}

#[test]
fn a_result_interrupts_a_busy_or_sleeping_core_on_its_tick() {
    for code in [[0xe7feu16, 0xe7fe], [0xbf30, 0xe7fd]] {
        let mut stepped = collecting(&code);
        while pc(&stepped) != HANDLER {
            assert!(stepped.step_one());
            assert!(stepped.current_tick() < Tick(2000));
        }
        let entry = stepped.current_tick();
        assert!((1920..1960).contains(&entry.0), "{entry:?}");

        let mut batched = collecting(&code);
        batched.run_until(Tick(entry.0 - 1));
        assert_ne!(pc(&batched), HANDLER);
        batched.run_until(entry);
        assert_eq!(pc(&batched), HANDLER);
        assert_eq!(batched.save_state().unwrap(), stepped.save_state().unwrap());
    }
}

#[test]
fn a_stopped_clock_holds_the_collection() {
    let run = |batched: bool| {
        let mut s = collecting(&[0xe7fe]);
        let to = |s: &mut System, end: u64| {
            if batched {
                s.run_until(Tick(end));
            } else {
                while s.current_tick() < Tick(end) {
                    s.step_one();
                }
            }
        };
        to(&mut s, 1000);
        poke(&mut s, CLOCKS + 0x3000 + 0xb0, 1 << 21);
        to(&mut s, 11_000);
        assert_eq!(pc(&s), CODE);
        poke(&mut s, CLOCKS + 0x2000 + 0xb0, 1 << 21);
        to(&mut s, 11_910);
        assert_eq!(pc(&s), CODE);
        to(&mut s, 11_960);
        assert_eq!(pc(&s), HANDLER);
        s.save_state().unwrap()
    };
    assert_eq!(run(true), run(false));
}
