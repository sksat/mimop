use super::*;
use mimop::time::Tick;

// pico-sdk hardware/regs/{intctrl,io_bank0,io_qspi}.h
const GPIO_INTE: u32 = 0x40028248;

fn gpio_sleep() -> Rp2350System {
    let mut s = f3_boot();
    enable_pads(&mut s, &[0, 25, 47]);
    let pc = 0x20000000;
    let vtor = F3_VTOR;
    let handler = F3_HANDLER;
    s.bus.sram_mut().load(pc, &[0x30, 0xbf, 0xfd, 0xe7]); // WFI, B back
    s.bus.sram_mut().load(handler, &[0x70, 0x47]);
    s.bus
        .sram_mut()
        .load(vtor + 4 * (16 + 21), &(handler | 1).to_le_bytes());
    s.launch_core1(pc | 1, 0x20030000, vtor);
    for n in [&mut s.nvic0, &mut s.nvic1] {
        n.write_reg(0x100, (1 << 21) | 1);
        n.write_reg(0x100 + 0x300, 0x80); // IRQ0 lower priority
    }
    s
}

#[test]
fn gpio_irq_wfi_priority_and_level_reentry() {
    for core in 0..2 {
        let mut s = gpio_sleep();
        sysbus_write32(&mut s, GPIO_INTE + core as u32 * 0x48, 2);
        s.run_until(Tick(4));
        assert!(s.is_wfi_sleeping(0) && s.is_wfi_sleeping(1));
        s.set_external_gpio_input(1);
        [&mut s.nvic0, &mut s.nvic1][core].set_pending(0);
        s.run_until(Tick(5));
        assert_eq!([s.scs0.vectactive(), s.scs1.vectactive()][core], 37);
        assert!(s.is_wfi_sleeping(1 - core));
        s.run_until(Tick(8));
        assert_eq!([s.scs0.vectactive(), s.scs1.vectactive()][core], 37);
    }
}

#[test]
fn gpio_irq_qspi_policy() {
    for lenient in [false, true] {
        let mut s = gpio_sleep();
        if lenient {
            s.set_mmio_policy(mimop::board::MmioPolicy::Lenient);
        }
        s.bus.sram_mut().load(0x20000000, &[8, 0x60]);
        f3_state_mut(&mut s, 0).reg.r[0] = 1 << 8;
        f3_state_mut(&mut s, 0).reg.r[1] = 0x4003021c;
        s.step_one();
        if lenient {
            assert!(!s.is_halted());
            assert!(!s.lenient_mmio_warnings().is_empty());
        } else {
            assert!(s.halt_reason().unwrap_or_default().contains("IO_QSPI"));
        }
    }
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(12))]
    #[test]
    fn gpio_irq_batch(events in proptest::collection::vec((1u64..30, proptest::bool::ANY, 0u32..4, 0u32..512), 1..12)) {
        use mimop::state::SaveState;
        let mut slow = gpio_sleep();
        sysbus_write32(&mut slow, GPIO_INTE, 12);
        let mut fast = slow.fork().unwrap();
        let mut end = 0;
        for (delta, high, ack, cfg) in events {
            end += delta;
            for _ in 0..delta {
                slow.step_one();
            }
            fast.run_until(Tick(end));
            for s in [&mut slow, &mut fast] {
                sysbus_write32(s,0x4003_8004,cfg);
                s.set_gpio_drive(high.into(),high.into());
                s.periph.io_bank0.write(0x4002_8230, ack << 2);
            }
        }
        slow.step_one();
        fast.run_until(Tick(end + 1));
        proptest::prop_assert!(!slow.is_halted());
        proptest::prop_assert!(slow.save_state().unwrap() == fast.save_state().unwrap());
    }
}

#[test]
fn gpio_irq_sleeping_output_edges() {
    use mimop::state::SaveState;
    for pio in [true, false] {
        let mut s = gpio_sleep();
        sysbus_write32(&mut s, GPIO_INTE, 12);
        if pio {
            let p = &mut s.periph.pio0;
            p.instr_mem[..3].copy_from_slice(&[0xe000, 0xe001, 0]);
            p.sm_config[0].set_count = 1;
            p.sm_config[0].set_base = 0;
            p.set_ctrl(1, Tick(0));
            sysbus_write32(&mut s, IO_BANK0_BASE + 4, 6 | (3 << 14));
        } else {
            s.periph.mark_apb_active();
            s.periph.pwm.write(0x10, 5);
            s.periph.pwm.write(0x0c, 3);
            s.periph.pwm.write(0, 1);
            sysbus_write32(&mut s, IO_BANK0_BASE + 4, 4);
        }
        let mut b = s.fork().unwrap();
        for _ in 0..20 {
            s.step_one();
        }
        b.run_until(Tick(20));
        assert_eq!(s.periph.io_bank0.read(GPIO_INTE + 48) & 12, 12);
        assert!(!s.is_wfi_sleeping(0));
        assert!(s.save_state().unwrap() == b.save_state().unwrap());
    }
}

// pico-sdk hardware/regs/accessctrl.h GPIO_NSMASK0/1 and intctrl.h IO_IRQ_BANK0_NS.

#[test]
fn gpio_irq_nonsecure_summary_and_line() {
    let mut s = gpio_sleep();
    sysbus_write32(&mut s, 0x4006_000c, 1 << 25);
    sysbus_write32(&mut s, 0x4006_0010, 1 << 15);
    sysbus_write32(&mut s, GPIO_INTE + 12, 8 << 4);
    sysbus_write32(&mut s, GPIO_INTE + 20, 8 << 28);
    s.set_external_gpio_input((1 << 25) | (1 << 47));
    s.step_one();
    assert_eq!(s.periph.read_io(IO_BANK0_BASE + 0x200), 0);
    assert_eq!(s.periph.read_io(IO_BANK0_BASE + 0x208), 1 << 25);
    assert_eq!(s.periph.read_io(IO_BANK0_BASE + 0x20c), 1 << 15);
    assert!(s.nvic0.is_pending(22));
    assert!(!s.nvic1.is_pending(22));
}

#[test]
fn intr_w1c_ignores_atomic_alias() {
    for alias in [0x2000, 0x3000, 0x1000] {
        // SET, CLR, XOR
        const INTR: u32 = 0x4002_8230;
        let mut s = f3_boot();
        enable_pads(&mut s, &[0, 1]);
        sysbus_write32(&mut s, GPIO_INTE, 0x88);
        s.set_external_gpio_input(3);
        assert_eq!(s.periph.io_bank0.read(INTR) & 0xcc, 0x88);
        sysbus_write32(&mut s, INTR + alias, 8);
        assert_eq!(
            s.periph.io_bank0.read(INTR) & 0xcc,
            0x80,
            "alias {alias:#x}"
        );
    }
}

#[test]
fn gpio_irq_same_tick_ack_and_output() {
    let mut s = gpio_sleep();
    sysbus_write32(&mut s, GPIO_INTE, 8);
    sysbus_write32(&mut s, IO_BANK0_BASE + 4, 5);
    sysbus_write32(&mut s, 0xd0000030, 1);
    sysbus_write32(&mut s, 0xd0000010, 1);
    sysbus_write32(&mut s, IO_BANK0_BASE + 0x230, 8);
    s.gpio_dirty = true;
    s.step_one();
    // The output settles after the acknowledgement on the writing tick.
    assert_eq!(s.periph.io_bank0.read(GPIO_INTE + 48), 8);
}

#[test]
fn gpio_irq_ack_before_enable_with_high_input() {
    let mut s = gpio_sleep();
    s.set_external_gpio_input(1);
    sysbus_write32(&mut s, IO_BANK0_BASE + 0x230, 12);
    sysbus_write32(&mut s, GPIO_INTE, 12);
    s.run_until(Tick(4));
    assert!(s.is_wfi_sleeping(0));
    s.set_external_gpio_input(0);
    s.step_one();
    assert_eq!(s.scs0.vectactive(), 37);
}

#[test]
fn gpio_irq_wfe_restores_latch_and_previous_level() {
    use mimop::state::SaveState;
    let mut s = gpio_sleep();
    s.bus.sram_mut().load(0x2000_0000, &[0x20, 0xbf]); // WFE
    sysbus_write32(&mut s, GPIO_INTE, 12);
    s.run_until(Tick(5));
    assert!(s.is_wfe_sleeping(0));
    s.set_external_gpio_input(1);
    let mut restored = s.fork().unwrap();
    s.step_one();
    restored.run_until(Tick(6));
    assert!(!restored.is_wfe_sleeping(0));
    assert!(s.save_state().unwrap() == restored.save_state().unwrap());
    restored.set_external_gpio_input(0);
    assert_eq!(restored.periph.io_bank0.read(GPIO_INTE + 48), 12);
}

#[test]
fn pull_up_and_isolation_high_bank() {
    let mut s = f3_boot();
    let addr = 0x4003_80c0;
    let bit = 1 << 47;
    s.set_gpio_drive(bit, bit);
    assert_eq!(pad_levels(&s.periph), 0);
    sysbus_write32(&mut s, addr, 0x48);
    s.set_gpio_drive(bit, 0);
    assert_eq!(pad_levels(&s.periph), 0);
    s.set_gpio_drive(0, 0);
    assert_eq!(pad_levels(&s.periph), bit);
    sysbus_write32(&mut s, addr, 0x100);
    let mut s = s.fork().unwrap();
    assert_eq!(pad_levels(&s.periph), bit);
    sysbus_write32(&mut s, addr, 0x44);
    assert_eq!(pad_levels(&s.periph), 0);
}

#[test]
fn pad_store_reaches_pio_spi_and_irq_in_the_writing_tick() {
    let mut s = f3_boot();
    s.periph
        .spi_bus
        .attach(
            &"st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP0,width=2,height=2"
                .parse()
                .unwrap(),
        )
        .unwrap();
    s.bus.sram_mut().load(0x2000_0000, &[8, 0x60, 0xfe, 0xe7]);
    f3_state_mut(&mut s, 0).reg.r[0] = 0x48;
    f3_state_mut(&mut s, 0).reg.r[1] = 0x4003_8004;
    sysbus_write32(&mut s, GPIO_INTE, 8);
    sysbus_write32(&mut s, 0x4002_8004, 3);
    sysbus_write32(&mut s, PIO0_BASE + 0x38, 1); // §11.5.6.3 bypasses the two input stages.
    s.periph.pio0.instr_mem[0] = 0x2080; // WAIT 1 GPIO 0
    s.periph.pio0.set_ctrl(1, Tick::ZERO);
    assert!(s.step_one());
    assert_eq!(s.periph.pio0.sm[0].pc, 1);
    assert!(s.periph.spi_bus.framebuffer().unwrap().backlight);
    assert_eq!(s.periph.i2c_pins() & 1, 1);
    assert_eq!(s.periph.io_bank0.read(GPIO_INTE + 48), 8);
}

#[test]
fn e9_pull_down_after_release() {
    use mimop_rp_common::errata::ErrataConfig;
    // D.5.1. A2 can source more current than PDE sinks after a high
    // input starts falling. Strong low and disabling IE both clear it.
    for step in ["A2", "A3"] {
        let variant = crate::errata::REGISTRY.variant(step, "QFN60").unwrap();
        let mut s = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
        sysbus_write32(&mut s, 0x4003_8004, 0x44);
        assert_eq!(pad_levels(&s.periph), 0);
        for strong_low in [true, false] {
            s.set_gpio_drive(1, 1);
            s.set_gpio_drive(0, 0);
            assert_eq!(pad_levels(&s.periph), u64::from(step == "A2"));
            if strong_low {
                s.set_gpio_drive(1, 0);
                s.set_gpio_drive(0, 0);
            } else {
                sysbus_write32(&mut s, 0x4003_8004, 4);
                sysbus_write32(&mut s, 0x4003_8004, 0x44);
            }
            assert_eq!(pad_levels(&s.periph), 0);
        }
    }
}

#[test]
fn sio_reset_preserves_released_pull_up() {
    let mut s = f3_boot();
    sysbus_write32(&mut s, 0x4003_8004, 0x48);
    s.apply_reset_domains(1 << 21, 0);
    assert_eq!(pad_levels(&s.periph), 1);
}

fn display_window(pwm: bool) {
    use mimop::state::SaveState;
    let make = || {
        let func = if pwm { 4 } else { 6 };
        let mut s = f3_boot();
        enable_pads(&mut s, &[0]);
        sysbus_write32(&mut s, 0x40028004, func);
        let pins = if pwm {
            "cs=GP1,bl=GP0"
        } else {
            "cs=GP0,bl=GP1"
        };
        let spec = format!("st7789,sck=GP18,mosi=GP19,dc=GP16,rst=GP20,{pins},width=2,height=2");
        s.periph.spi_bus.attach(&spec.parse().unwrap()).unwrap();
        if pwm {
            let pwm = s.periph.pwm_mut();
            pwm.write(4, 16);
            pwm.write(0xc, 3);
            pwm.write(0x10, 7);
            pwm.write(0, 1);
        } else {
            let pio = &mut s.periph.pio0;
            // SET PINDIRS,1 / SET PINS,1 / SET PINS,0 / JMP 1
            pio.instr_mem[..4].copy_from_slice(&[0xe081, 0xe001, 0xe000, 1]);
            pio.sm_config[0].set_count = 1;
            pio.set_ctrl(1, Tick::ZERO);
        }
        s
    };
    let mut slow = make();
    let mut fast = make();
    for end in [9, 17, 23, 32] {
        for _ in slow.current_tick.0..end {
            slow.step_one();
        }
        fast.run_until(Tick(end));
        assert!(
            slow.save_state().unwrap() == fast.save_state().unwrap(),
            "tick {end}"
        );
    }
    if pwm {
        assert!(fast.batched_ticks() > 0);
    } else {
        assert_eq!(fast.batched_ticks(), 0);
    }
}

#[test]
fn spi_display_pio_cs() {
    display_window(false);
}
#[test]
fn spi_display_pwm_bl() {
    display_window(true);
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(12))]
    #[test]
    fn qspi_irq_batch(events in proptest::collection::vec((1u64..30, proptest::bool::ANY, 0u32..4), 1..12)) {
        use mimop::state::SaveState;
        let mut slow = gpio_sleep();
        sysbus_write32(&mut slow,0x4003_001c,5);
        sysbus_write32(&mut slow,0x4003_221c,0xc000);
        let mut fast = slow.fork().unwrap();
        let mut end = 0;
        for (delta, pressed, ack) in events {
            for s in [&mut slow, &mut fast] {
                s.set_bootsel(pressed);
                sysbus_write32(s,0x4003_3218,ack<<14);
            }
            end += delta;
            for _ in 0..delta { slow.step_one(); }
            fast.run_until(Tick(end));
            proptest::prop_assert_eq!(&slow.periph.sysctrl.io_qspi.pins, &fast.periph.sysctrl.io_qspi.pins);
        }
        proptest::prop_assert!(!slow.is_halted());
        proptest::prop_assert!(slow.save_state().unwrap() == fast.save_state().unwrap());
    }
}

// third_party/pico-sdk/src/rp2350/hardware_regs/RP2350.svd and
// include/hardware/regs/{intctrl,io_qspi,pads_qspi,sio,accessctrl,resets}.h
#[test]
fn qspi_dma_aliases_usb_and_security() {
    let mut s = gpio_sleep();
    // RP2350 §12.7.5 USB_MUXING routes the PHY pins to IO_QSPI.
    sysbus_write32(&mut s, 0x5011_0074, 1 << 4);
    sysbus_write32(&mut s, 0x4006_0010, 1 << 24);
    let mut dma = s.make_dma_bus();
    assert_eq!(dma.read32(0x4003_0004), Some(31));
    assert!(dma.write32(0x4003_0004, 5));
    assert!(dma.write32(0x4003_0218, u32::MAX));
    assert!(dma.write32(0x4003_221c, 8));
    assert!(dma.write32(0x4003_222c, 0x10));
    assert!(dma.write32(0x4003_2238, 0x11));
    sysbus_write32(&mut s, 0xd000_003c, 1 << 24);
    sysbus_write32(&mut s, 0xd000_001c, 1 << 24);
    assert_ne!(sysbus_read32(&mut s, 0xd000_0008) & (1 << 24), 0);
    s.step_one();
    assert!(s.nvic0.is_pending(24));
    assert!(!s.nvic0.is_pending(23));
    assert!(s.nvic1.is_pending(23));
    assert!(!s.nvic1.is_pending(24));
    let mut dma = s.make_dma_bus();
    for (i, v) in [0, 1, 2, 0, 2, 1].into_iter().enumerate() {
        assert_eq!(dma.read32(0x4003_0200 + i as u32 * 4), Some(v));
    }
    assert!(dma.write32(0x4003_1218, 8));
    assert_eq!(dma.read32(0x4003_0224), Some(0));
    assert!(dma.write32(0x4002_2000, (1 << 7) | (1 << 10)));
    assert_eq!(dma.read32(0x4003_001c), Some(31));
    assert_eq!(dma.read32(0x4003_022c), Some(0));
    assert_eq!(dma.read32(0x4004_0008), Some(0x156));
    assert_eq!(dma.read32(0x4004_0018), Some(0x15a));
}

// pico-sdk hardware/regs/{intctrl,io_qspi,dma}.h. A forced IRQ survives exception return.
#[test]
fn qspi_dma_force_wakes_and_repends() {
    let mut s = gpio_sleep();
    s.bus
        .sram_mut()
        .load(F3_VTOR + 4 * (16 + 23), &(F3_HANDLER | 1).to_le_bytes());
    s.nvic0.write_reg(0x100, 1 << 23);
    s.run_until(Tick(4));
    assert!(s.is_wfi_sleeping(0));
    s.bus.sram_mut().load(0x2000_1000, &1u32.to_le_bytes());
    for (off, value) in [
        (0, 0x2000_1000),
        (4, 0x4003_2220),
        (8, 1),
        (12, 9 | (63 << 17)),
    ] {
        s.dma.write_reg(off, value, WriteKind::Normal);
    }
    s.run_until(Tick(8));
    assert_eq!(s.scs0.vectactive(), 39);
    assert!(s.is_wfi_sleeping(1));
    s.run_until(Tick(12));
    assert_eq!(s.scs0.vectactive(), 39);
}

// RP2350 D.1.1 and §10.6. Non-granted pad registers are read-only zero.
#[test]
fn e3_nonsecure_pads() {
    use crate::errata::*;
    for (rev, pkg, affected) in [
        ("A2", "QFN60", true),
        ("A3", "QFN60", false),
        ("A2", "QFN80", false),
    ] {
        for off in [false, true] {
            let mut c = ErrataConfig::new(REGISTRY.variant(rev, pkg).unwrap());
            if off {
                c = c.with_override("RP2350-E3", Override::ForceOff);
            }
            let mut s = Rp2350System::with_errata(c).unwrap();
            sysbus_write32(&mut s, 0x40060004, 0xacce0002);
            let mut effects = BusEffects::default();
            let mut b = super::super::host_input_contract_tests::test_bus(&mut s, &mut effects);
            b.local.core_id = 1;
            for (pin, bit) in (0..30).zip(
                (8..16)
                    .chain(17..25)
                    .chain(28..31)
                    .chain(33..40)
                    .chain(44..48),
            ) {
                let addr = 0x40038004 + pin * 4;
                assert_eq!(b.read32(&(), addr).unwrap(), 0);
                b.write32(&(), addr, 0).unwrap();
                let mask = 1u64 << if affected && !off { bit } else { pin };
                b.periph
                    .sysctrl
                    .rom
                    .accessctrl
                    .write(12, mask as u32, WriteKind::Normal);
                b.periph
                    .sysctrl
                    .rom
                    .accessctrl
                    .write(16, (mask >> 32) as u32, WriteKind::Normal);
                assert_eq!(b.read32(&(), addr).unwrap(), 0x116);
                b.periph
                    .sysctrl
                    .rom
                    .accessctrl
                    .write(12, 0, WriteKind::Normal);
                b.periph
                    .sysctrl
                    .rom
                    .accessctrl
                    .write(16, 0, WriteKind::Normal);
            }
        }
    }
}

/// RP2350 §10.6.2.1 GPIO_NSMASK filters the DMA as it filters the processors.
#[test]
fn nonsecure_dma_pads() {
    use crate::errata::*;
    for (rev, bit) in [("A2", 8), ("A3", 0)] {
        let config = ErrataConfig::new(REGISTRY.variant(rev, "QFN60").unwrap());
        let mut s = Rp2350System::with_errata(config).unwrap();
        sysbus_write32(&mut s, 0x4006_0068, 0xacce_00ff); // IO_BANK0
        sysbus_write32(&mut s, 0x4006_0070, 0xacce_00ff); // PADS_BANK0
        s.dma.write_reg(0x480, 1, WriteKind::Normal);
        sysbus_write32(&mut s, 0x4006_000c, 1 << bit);
        let pins = [0, 8].map(|pin| 0x4003_8004 + 4 * pin);
        let mut dma = s.make_dma_bus();
        assert_eq!(pins.map(|a| dma.read32(a)), [Some(0x116), Some(0)], "{rev}");
        assert!(pins.iter().all(|&a| dma.write32(a, 0x42)), "{rev}");
        let seen = pins.map(|a| sysbus_read32(&mut s, a));
        assert_eq!(seen, [0x42, 0x116], "{rev}");
        // IO_BANK0 uses the numbers of the package on every revision.
        let ctrl = [0, 8].map(|pin| 0x4002_8004 + 8 * pin);
        let mut dma = s.make_dma_bus();
        assert!(ctrl.iter().all(|&a| dma.write32(a, 5)), "{rev}");
        let open = if bit == 0 { [5, 0x1f] } else { [0x1f, 5] };
        assert_eq!(ctrl.map(|a| sysbus_read32(&mut s, a)), open, "{rev}");
    }
}

/// RP2350 §10.6.2.1: interrupt control and status bits of pins that are not granted to
/// Non-secure code are read-only zero for it. Pins of both banks.
#[test]
fn nonsecure_gpio_interrupt_bits() {
    let mut s = Rp2350System::new();
    for offset in [0x68, 0x6c, 0x74] {
        sysbus_write32(&mut s, 0x4006_0000 + offset, 0xacce_00ff); // IO and pads
    }
    s.dma.write_reg(0x480, 1, WriteKind::Normal);
    sysbus_write32(&mut s, 0x4006_000c, 1 << 1 | 1 << 31); // GPIO1, GPIO31
    sysbus_write32(&mut s, 0x4006_0010, 1 << 27); // QSPI SS
    // INTE0, INTE3, INTF0 and DORMANT_WAKE_INTE of IO_BANK0, PROC0_INTF of IO_QSPI
    for (address, open) in [
        (0x4002_8248, 0xf0),
        (0x4002_8254, 0xf000_0000),
        (0x4002_8260, 0xf0),
        (0x4002_82d8, 0xf0),
        (0x4003_0220, 0xf000),
    ] {
        sysbus_write32(&mut s, address, 0x1111_1111);
        let mut dma = s.make_dma_bus();
        assert_eq!(
            dma.read32(address),
            Some(0x1111_1111 & open),
            "{address:#x}"
        );
        assert!(dma.write32(address, 0x2222_2222));
        let value = 0x1111_1111 & !open | 0x2222_2222 & open;
        assert_eq!(sysbus_read32(&mut s, address), value, "{address:#x}");
        let mut dma = s.make_dma_bus();
        assert!(dma.write32(address | 0x3000, u32::MAX)); // CLR alias
        assert_eq!(sysbus_read32(&mut s, address), 0x1111_1111 & !open);
    }
    // PADS_QSPI: SCLK is Secure, SS is granted.
    let mut dma = s.make_dma_bus();
    assert_eq!(dma.read32(0x4004_0004), Some(0));
    assert_ne!(dma.read32(0x4004_0018), Some(0));
    assert_ne!(sysbus_read32(&mut s, 0x4004_0004), 0);
}

// RP2350 §9.11 IO_QSPI.DORMANT_WAKE_INTE and §12.7.5 USB_MUXING.
#[test]
fn usb_dm_dormant_wake() {
    let mut s = gpio_sleep();
    sysbus_write32(&mut s, 0x5011_0074, 16);
    sysbus_write32(&mut s, 0x4003_000c, 5);
    sysbus_write32(&mut s, 0x4003_0234, 1 << 7);
    s.periph.sysctrl.xosc.power = mimop_rp_common::Dormant::Rosc;
    s.run_until(Tick(50));
    assert!(s.is_dormant());
    s.set_usb_gpio_input(false, true).unwrap();
    s.run_until(Tick(100));
    assert!(!s.is_dormant());
    assert_ne!(sysbus_read32(&mut s, 0xd000_0008) & (1 << 25), 0);
}

// RP2350 §§9.5, 12.7.3.10. VBUS_DETECT is a level source.
#[test]
fn usb_vbus_override_and_interrupt() {
    let mut s = gpio_sleep();
    enable_pads(&mut s, &[1]);
    sysbus_write32(&mut s, 0x4002_800c, 10);
    sysbus_write32(&mut s, 0x5011_0090, 1 << 11);
    s.set_external_gpio_input(2);
    assert_eq!(sysbus_read32(&mut s, 0x5011_0098), 1 << 11);
    sysbus_write32(&mut s, 0x5011_0078, 8);
    assert_eq!(sysbus_read32(&mut s, 0x5011_0098), 0);
    sysbus_write32(&mut s, 0x5011_0078, 0);
    assert_eq!(sysbus_read32(&mut s, 0x5011_0098), 1 << 11);
    s.set_external_gpio_input(0);
    assert_eq!(sysbus_read32(&mut s, 0x5011_0098), 0);
}

// RP2350 §§9.5 and 12.7.5. USBCTRL_IRQ (14) wakes WFI through the NVIC.
#[test]
fn usb_vbus_wakes_sleep() {
    let mut s = gpio_sleep();
    enable_pads(&mut s, &[1]);
    sysbus_write32(&mut s, 0x4002_800c, 10);
    sysbus_write32(&mut s, 0x5011_0090, 1 << 11);
    s.bus
        .sram_mut()
        .load(F3_VTOR + 4 * (16 + 14), &(F3_HANDLER | 1).to_le_bytes());
    s.nvic0.write_reg(0x100, 1 << 14);
    s.run_until(Tick(4));
    assert!(s.is_wfi_sleeping(0));
    s.set_external_gpio_input(2);
    s.run_until(Tick(5));
    assert_eq!(s.scs0.vectactive(), 30);
}
