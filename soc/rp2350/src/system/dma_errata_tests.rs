use super::*;
use crate::errata::{ChipVariant, ErrataConfig, Override};
use mimop_rp_common::errata::{Package, Rp2350Stepping, Stepping};

const DMA: u32 = 0x5000_0000;
const SRC: u32 = 0x2000_0100;
const CTRL_BUSY: u32 = 1 << 26;

fn mmio_write(sys: &mut Rp2350System, offset: u32, value: u32) {
    let mut effects = BusEffects::default();
    let mut bus = SystemBus {
        bus: &mut sys.bus,
        periph: &mut sys.periph,
        dma: &mut sys.dma,
        monitor: &mut sys.global_monitor,
        tick: sys.current_tick,
        local: CoreBusBinding {
            arm_privileged: Some(true),
            nvic: &mut sys.nvic0,
            scs: &mut sys.scs0,
            irq_mask: crate::nvic::IrqMask::default(),
            core_id: 0,
        },
        effects: &mut effects,
    };
    bus.write32(&(), DMA + offset, value).unwrap();
}

fn mmio_read(sys: &mut Rp2350System, offset: u32) -> u32 {
    let mut effects = BusEffects::default();
    let mut bus = SystemBus {
        bus: &mut sys.bus,
        periph: &mut sys.periph,
        dma: &mut sys.dma,
        monitor: &mut sys.global_monitor,
        tick: sys.current_tick,
        local: CoreBusBinding {
            arm_privileged: Some(true),
            nvic: &mut sys.nvic0,
            scs: &mut sys.scs0,
            irq_mask: crate::nvic::IrqMask::default(),
            core_id: 0,
        },
        effects: &mut effects,
    };
    bus.read32(&(), DMA + offset).unwrap()
}

fn ctrl(target: u32) -> u32 {
    1 | (2 << 2) | (0x3f << 17) | (target << 13)
}

fn configure(sys: &mut Rp2350System, channel: u32, count: u32, target: u32) {
    let base = channel * 0x40;
    mmio_write(sys, base, SRC);
    mmio_write(sys, base + 4, 0x2000_0200 + channel * 4);
    mmio_write(sys, base + 8, count);
    mmio_write(sys, base + 0x10, ctrl(target));
}

fn system(step: Rp2350Stepping, erratum: &str, off: bool) -> Rp2350System {
    let variant = ChipVariant::new(Stepping::Rp2350(step), Package::Qfn80).unwrap();
    let mut config = ErrataConfig::new(variant);
    if off {
        config = config.with_override(erratum, Override::ForceOff);
    }
    let mut sys = Rp2350System::with_errata(config).unwrap();
    sys.bus
        .sram_mut()
        .load(0x2000_0000, &0xe7feu16.to_le_bytes());
    sys.bus.sram_mut().load(SRC, &0x1234_5678u32.to_le_bytes());
    let CpuCore::Arm(core) = &mut sys.core0 else {
        unreachable!()
    };
    core.reg.set_pc(0x2000_0000);
    core.reg.set_sp_main(0x2008_0000);
    sys
}

#[derive(Debug, PartialEq, Eq)]
struct DmaView {
    tick: u64,
    intr: u32,
    abort: u32,
    busy: [bool; 3],
}

fn view(sys: &mut Rp2350System) -> DmaView {
    DmaView {
        tick: sys.current_tick.0,
        intr: mmio_read(sys, 0x400),
        abort: mmio_read(sys, 0x464),
        busy: std::array::from_fn(|ch| mmio_read(sys, ch as u32 * 0x40 + 0xc) & CTRL_BUSY != 0),
    }
}

fn advance_equal(stepped: &mut Rp2350System, batched: &mut Rp2350System) -> DmaView {
    assert!(stepped.step_one());
    batched.run_until(Tick(stepped.current_tick.0));
    let a = view(stepped);
    assert_eq!(a, view(batched));
    a
}

#[test]
fn e8_system_table() {
    for step in [Rp2350Stepping::A2, Rp2350Stepping::A3, Rp2350Stepping::A4] {
        for (off, dummy, starts) in [
            (false, false, false),
            (true, false, true),
            (false, true, true),
        ] {
            let setup = || {
                let mut sys = system(step, "RP2350-E8", off);
                configure(&mut sys, 0, 1, 0);
                mmio_write(&mut sys, 0xc, ctrl(0));
                assert!(sys.step_one());
                assert_eq!(mmio_read(&mut sys, 0x400) & 1, 1);
                assert_eq!(sys.bus.sram().read32(0x2000_0200), Some(0x1234_5678));
                mmio_write(&mut sys, 0x400, 1);
                configure(&mut sys, 2, 1, 2);
                mmio_write(&mut sys, 0x8c, ctrl(2));
                assert!(sys.step_one());
                assert_eq!(mmio_read(&mut sys, 0x400) & 4, 4);
                assert_eq!(sys.bus.sram().read32(0x2000_0208), Some(0x1234_5678));
                mmio_write(&mut sys, 0x400, 4);
                configure(&mut sys, 1, 2, 1);
                configure(&mut sys, 0, u32::from(dummy), 1);
                mmio_write(&mut sys, 0xc, ctrl(1));
                sys
            };
            let (mut stepped, mut batched) = (setup(), setup());
            let first = advance_equal(&mut stepped, &mut batched);
            assert_eq!(
                first.busy[1],
                dummy && starts,
                "{step:?} off={off} dummy={dummy}"
            );
            let second = advance_equal(&mut stepped, &mut batched);
            assert_eq!(second.busy[1], starts, "{step:?} off={off} dummy={dummy}");
            assert_eq!(second.intr & 1, 1);
        }
    }
}

#[test]
fn e5_last_writer_abort_chains_to_idle_channel() {
    for step in [Rp2350Stepping::A2, Rp2350Stepping::A3, Rp2350Stepping::A4] {
        for (off, disable, starts) in [
            (false, false, true),
            (false, true, false),
            (true, false, false),
        ] {
            let setup = || {
                let mut sys = system(step, "RP2350-E5", off);
                configure(&mut sys, 1, 2, 1);
                configure(&mut sys, 0, 4, 1);
                mmio_write(&mut sys, 0xc, ctrl(1));
                assert!(sys.step_one());
                if disable {
                    mmio_write(&mut sys, 0x10, ctrl(1) & !1);
                    mmio_write(&mut sys, 0x50, ctrl(1) & !1);
                }
                mmio_write(&mut sys, 0x464, 1);
                sys
            };
            let (mut stepped, mut batched) = (setup(), setup());
            let first = advance_equal(&mut stepped, &mut batched);
            assert_eq!(first.abort, 1);
            assert!(!first.busy[1]);
            let second = advance_equal(&mut stepped, &mut batched);
            assert_eq!(second.abort, 0);
            assert_eq!(
                second.busy[1], starts,
                "{step:?} off={off} disable={disable}"
            );
            assert_eq!(second.intr & 1, 0);
        }
    }
}

#[test]
fn e5_mutual_abort_restart_table() {
    for step in [Rp2350Stepping::A2, Rp2350Stepping::A3, Rp2350Stepping::A4] {
        for (off, disable, restarts) in [
            (false, false, true),
            (false, true, false),
            (true, false, false),
        ] {
            let setup = || {
                let mut sys = system(step, "RP2350-E5", off);
                configure(&mut sys, 1, 5, 0);
                mmio_write(&mut sys, 0x4c, ctrl(0));
                assert!(sys.step_one());
                configure(&mut sys, 0, 5, 1);
                mmio_write(&mut sys, 0xc, ctrl(1));
                assert!(sys.step_one());
                assert_eq!(view(&mut sys).busy[..2], [true, true]);
                if disable {
                    mmio_write(&mut sys, 0x10, ctrl(1) & !1);
                    mmio_write(&mut sys, 0x50, ctrl(0) & !1);
                }
                mmio_write(&mut sys, 0x464, 0b11);
                sys
            };
            let (mut stepped, mut batched) = (setup(), setup());
            let first = advance_equal(&mut stepped, &mut batched);
            assert_eq!(first.abort, 0b11);
            let second = advance_equal(&mut stepped, &mut batched);
            assert_eq!(second.abort, 0);
            assert_eq!(second.tick, first.tick + 1);
            assert_eq!(second.intr & 0b11, 0);
            let third = advance_equal(&mut stepped, &mut batched);
            assert_eq!(
                third.intr & 0b10 != 0,
                restarts,
                "{step:?} off={off} disable={disable}"
            );
            assert_eq!(third.busy[0], restarts);
            assert_eq!(third.tick, first.tick + 2);
        }
    }
}
