use essiun_rp_common::write_kind::WriteKind;
use essiun_rp2350::errata::{ChipVariant, ErrataConfig, Override};
use essiun_rp2350::system::{CpuCore, Rp2350System};

fn system(overrides: &[(&str, Override)]) -> Rp2350System {
    let mut config = ErrataConfig::new(ChipVariant::rp2350_default());
    for &(id, override_value) in overrides {
        config = config.with_override(id, override_value);
    }
    let mut sys = Rp2350System::with_errata(config).unwrap();
    let pc = 0x2000_0000;
    sys.bus.sram_mut().load(pc, &0xe7feu16.to_le_bytes());
    let CpuCore::Arm(core) = &mut sys.core0 else {
        unreachable!()
    };
    core.reg.pc = pc;
    core.reg.sp_main = 0x2008_0000;
    sys
}

fn ctrl(target: u32) -> u32 {
    1 | (2 << 2) | (0x3f << 17) | (target << 13)
}

fn configure(sys: &mut Rp2350System, channel: u32, count: u32, target: u32) {
    let base = channel * 0x40;
    sys.dma.write_reg(base, 0x2000_0100, WriteKind::Normal);
    sys.dma
        .write_reg(base + 4, 0x2000_0200 + channel * 4, WriteKind::Normal);
    sys.dma.write_reg(base + 8, count, WriteKind::Normal);
    sys.dma
        .write_reg(base + 0x10, ctrl(target), WriteKind::Normal);
}

#[test]
fn e8_zero_length_and_dummy_transfer_table() {
    for (off, count, writer, expected) in [
        (false, 0, 2, false),
        (true, 0, 2, true),
        (false, 0, 0, true),
        (false, 1, 2, true),
    ] {
        let overrides = if off {
            vec![("RP2350-E8", Override::ForceOff)]
        } else {
            vec![]
        };
        let mut sys = system(&overrides);
        sys.bus
            .sram_mut()
            .load(0x2000_0100, &0x12345678u32.to_le_bytes());
        configure(&mut sys, 0, 1, 0);
        configure(&mut sys, 1, 1, 1);
        configure(&mut sys, 2, 1, 2);
        sys.dma
            .write_reg(writer * 0x40 + 0xc, ctrl(writer), WriteKind::Normal);
        sys.step_one();
        assert_eq!(sys.dma.last_writer(), Some(writer as u8));
        configure(&mut sys, 0, count, 1);
        sys.dma.write_reg(0xc, ctrl(1), WriteKind::Normal);
        if count == 0 {
            sys.step_one();
            assert!(!sys.dma.channel_snapshot(1).busy);
            sys.step_one();
        } else {
            sys.step_one();
        }
        assert_eq!(
            sys.dma.channel_snapshot(1).busy,
            expected,
            "off={off} count={count} writer={writer}"
        );
        assert_ne!(sys.dma.intr_raw() & 1, 0);
    }
}

#[test]
fn e5_abort_last_writer_chain_table() {
    for (off, expected) in [(false, true), (true, false)] {
        let overrides = if off {
            vec![("RP2350-E5", Override::ForceOff)]
        } else {
            vec![]
        };
        let mut sys = system(&overrides);
        sys.bus
            .sram_mut()
            .load(0x2000_0100, &0x12345678u32.to_le_bytes());
        configure(&mut sys, 0, 2, 1);
        configure(&mut sys, 1, 1, 1);
        sys.dma.write_reg(0xc, ctrl(1), WriteKind::Normal);
        sys.step_one();
        assert_eq!(sys.dma.last_writer(), Some(0));
        sys.dma.write_reg(0x464, 1, WriteKind::Normal);
        sys.step_one();
        assert!(!sys.dma.channel_snapshot(1).busy);
        sys.step_one();
        assert_eq!(sys.dma.channel_snapshot(1).busy, expected);
        assert_eq!(sys.dma.intr_raw() & 1, 0);
    }
}

#[test]
fn e5_mutual_abort_restart_and_workaround_table() {
    for (off, disable, restarts) in [
        (false, false, true),
        (false, true, false),
        (true, false, false),
    ] {
        let overrides = if off {
            vec![("RP2350-E5", Override::ForceOff)]
        } else {
            vec![]
        };
        let mut sys = system(&overrides);
        sys.bus
            .sram_mut()
            .load(0x2000_0100, &0x12345678u32.to_le_bytes());
        configure(&mut sys, 1, 3, 0);
        sys.dma.write_reg(0x4c, ctrl(0), WriteKind::Normal);
        sys.step_one();
        configure(&mut sys, 0, 3, 1);
        sys.dma.write_reg(0xc, ctrl(1), WriteKind::Normal);
        sys.step_one();
        assert_eq!(sys.dma.last_writer(), Some(0));
        if disable {
            sys.dma.write_reg(0x10, ctrl(1) & !1, WriteKind::Normal);
            sys.dma.write_reg(0x50, ctrl(0) & !1, WriteKind::Normal);
        }
        sys.dma.write_reg(0x464, 0b11, WriteKind::Normal);
        sys.step_one();
        assert_eq!(sys.dma.read_reg(0x464), 0b11);
        sys.step_one();
        assert_eq!(sys.dma.read_reg(0x464), 0);
        assert_eq!(sys.dma.intr_raw() & 0b11, 0);
        sys.step_one();
        assert_eq!(sys.dma.intr_raw() & 0b10 != 0, restarts);
        assert_eq!(sys.dma.channel_snapshot(0).busy, restarts);
    }
}
