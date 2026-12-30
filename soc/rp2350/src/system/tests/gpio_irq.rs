use super::*;
use mimop_core::time::Tick;

// pico-sdk hardware/regs/{intctrl,io_bank0,io_qspi}.h
const GPIO_INTE: u32 = 0x40028248;

fn gpio_sleep() -> Rp2350System {
    let mut s = f3_boot();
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
            s.set_mmio_policy(mimop_core::board::MmioPolicy::Lenient);
        }
        s.bus.sram_mut().load(0x20000000, &[8, 0x60]);
        f3_state_mut(&mut s, 0).reg.r[0] = 1;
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
    fn gpio_irq_batch(events in proptest::collection::vec((1u64..30, proptest::bool::ANY, 0u32..4), 1..12)) {
        use mimop_core::state::SaveState;
        let mut slow = gpio_sleep();
        sysbus_write32(&mut slow, GPIO_INTE, 12);
        let mut fast = slow.fork().unwrap();
        let mut end = 0;
        for (delta, high, ack) in events {
            end += delta;
            for _ in 0..delta {
                slow.step_one();
            }
            fast.run_until(Tick(end));
            for s in [&mut slow, &mut fast] {
                s.set_external_gpio_input(high.into());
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
    use mimop_core::state::SaveState;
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
    use mimop_core::state::SaveState;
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
