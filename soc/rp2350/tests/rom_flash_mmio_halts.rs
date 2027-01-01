use mimop::time::Tick;
use mimop_rp2350::bootrom::{BootMode, BootRom, ROM_SIZE};
use mimop_rp2350::system::{CpuCore, Rp2350System};

fn system_with_store(address: u32, value: u32) -> Rp2350System {
    let mut rom = vec![0; ROM_SIZE];
    rom[..4].copy_from_slice(&0x2008_0000u32.to_le_bytes());
    rom[4..8].copy_from_slice(&0x101u32.to_le_bytes());
    rom[0x10..0x14].copy_from_slice(b"Mu\x02\x04");
    for (offset, instruction) in [
        (0x100, 0x4801u16),
        (0x102, 0x4902),
        (0x104, 0x6001),
        (0x106, 0xe7fe),
        (0x120, 0xe7fe),
    ] {
        rom[offset..offset + 2].copy_from_slice(&instruction.to_le_bytes());
    }
    rom[0x108..0x10c].copy_from_slice(&address.to_le_bytes());
    rom[0x10c..0x110].copy_from_slice(&value.to_le_bytes());
    let mut system = Rp2350System::new();
    system
        .set_boot_mode(BootMode::RomFlash(BootRom::new(rom).unwrap()))
        .unwrap();
    let CpuCore::Arm(core1) = &mut system.core1 else {
        panic!("Arm core required")
    };
    core1.reg.set_pc(0x120);
    system
}

#[test]
fn programming_halts_are_visible_in_step_and_batch() {
    for (address, value, expected) in [
        (0x4012_0100, 0x6000_0000, "OTP programming is not modelled"),
        (0x4013_0000, 1, "OTP programming is not modelled"),
        (0x4013_4000, 1, "OTP programming is not modelled"),
    ] {
        let mut stepped = system_with_store(address, value);
        for _ in 0..10 {
            if !stepped.step_one() {
                break;
            }
        }
        assert_eq!(stepped.halt_reason(), Some(expected));

        let mut batched = system_with_store(address, value);
        batched.run_until(Tick(10));
        assert_eq!(batched.halt_reason(), Some(expected));
    }
}

// RP2350 §§6.4, 10.9. TRIG_FORCE is sampled at instruction retirement.
#[test]
fn glitch_restarts_psm() {
    use mimop::state::SaveState;
    let mut s = system_with_store(0x40158014, 9);
    s.periph
        .sysctrl
        .rom
        .glitch
        .write(0, 0, mimop_rp_common::write_kind::WriteKind::Normal);
    s.step_one();
    let mut other = system_with_store(0x40158014, 9);
    other.restore_state(&s.save_state().unwrap()).unwrap();
    for _ in 1..3 {
        s.step_one();
    }
    other.run_until(Tick(3));
    for m in [&s, &other] {
        assert!(!m.is_halted());
        assert_eq!(m.periph.sysctrl.rom.powman.read(0x2c), 1 << 26);
        assert_eq!(m.periph.sysctrl.rom.glitch.read(16), 9);
    }
}
