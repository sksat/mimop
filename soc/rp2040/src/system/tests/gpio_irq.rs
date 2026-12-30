use super::*;
use mimop_core::time::Tick;

// pico-sdk hardware/regs/{intctrl,io_bank0,io_qspi}.h
const GPIO_INTE: u32 = 0x40014100;

fn gpio_sleep() -> Rp2040System {
    let mut s = Rp2040System::new();
    s.core0.cpu.pc = 0x20000100;
    s.core0.cpu.sp_main = 0x20040000;
    s.core0.scs.write(0xe000ed08, 0x20000000, 0);
    let pc = 0x20000100;
    let vtor = 0x20000000;
    let handler = 0x20000200u32;
    s.bus.sram_mut().load(pc, &[0x30, 0xbf, 0xfd, 0xe7]); // WFI, B back
    s.bus.sram_mut().load(handler, &[0x70, 0x47]);
    s.bus
        .sram_mut()
        .load(vtor + 4 * (16 + 13), &(handler | 1).to_le_bytes());
    s.launch_core1(pc | 1, 0x20030000, vtor);
    for n in [&mut s.core0.scs.nvic, &mut s.core1.scs.nvic] {
        n.write_reg(0xe000e100, (1 << 13) | 1);
        n.write_reg(0xe000e100 + 0x300, 0x80); // IRQ0 lower priority
    }
    s
}

#[test]
fn gpio_irq_wfi_priority_and_level_reentry() {
    for core in 0..2 {
        let mut s = gpio_sleep();
        s.write_io_bank0(GPIO_INTE + core as u32 * 0x30, 2);
        s.run_until(Tick(4));
        assert!(s.is_sleeping(0) && s.is_sleeping(1));
        s.set_gpio_input(1);
        [&mut s.core0.scs.nvic, &mut s.core1.scs.nvic][core].set_pending(0);
        s.run_until(Tick(5));
        assert_eq!([s.core0.cpu.ipsr, s.core1.cpu.ipsr][core], 29);
        assert!(s.is_sleeping(1 - core));
        s.run_until(Tick(8));
        assert_eq!([s.core0.cpu.ipsr, s.core1.cpu.ipsr][core], 29);
    }
}

#[test]
fn gpio_irq_qspi_policy() {
    for lenient in [false, true] {
        let mut s = gpio_sleep();
        if lenient {
            s.set_mmio_policy(mimop_core::board::MmioPolicy::Lenient);
        }
        s.bus.sram_mut().load(0x20000100, &[8, 0x60]);
        s.core0.cpu.r[0] = 1;
        s.core0.cpu.r[1] = 0x40018034;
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
        use mimop_core::state::SaveState;
        let mut slow = gpio_sleep();
        slow.write_io_bank0(GPIO_INTE, 12);
        let mut fast = slow.fork().unwrap();
        let mut end = 0;
        for (delta, high, ack, cfg) in events {
            end += delta;
            for _ in 0..delta {
                slow.step_one();
            }
            fast.run_until(Tick(end));
            for s in [&mut slow, &mut fast] {
                sysctrl::write(&mut s.periph,&mut s.bus,&mut s.effects,0x4001_c004,cfg,WriteKind::Normal,s.current_tick.0);
                s.set_gpio_drive(high.into(),high.into());
                s.periph.io_bank0.write(0x4001_40f0, ack << 2);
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
        s.write_io_bank0(GPIO_INTE, 12);
        if pio {
            let p = &mut s.periph.pio0;
            p.instr_mem[..3].copy_from_slice(&[0xe000, 0xe001, 0]);
            p.sm_config[0].set_count = 1;
            p.sm_config[0].set_base = 0;
            p.set_ctrl(1, Tick(0));
            s.write_io_bank0(0x40014004, 6 | (3 << 12));
        } else {
            s.periph.pwm.write(0x10, 5);
            s.periph.pwm.write(0x0c, 3);
            s.periph.pwm.write(0, 1);
            s.write_io_bank0(0x40014004, 4);
        }
        let mut b = s.fork().unwrap();
        for _ in 0..20 {
            s.step_one();
        }
        b.run_until(Tick(20));
        assert_eq!(s.periph.io_bank0.read(GPIO_INTE + 32) & 12, 12);
        assert!(!s.is_sleeping(0));
        assert!(s.save_state().unwrap() == b.save_state().unwrap());
    }
}

#[test]
fn gpio_irq_same_tick_ack_and_output() {
    let mut s = gpio_sleep();
    s.write_io_bank0(GPIO_INTE, 8);
    s.write_io_bank0(0x40014004, 5);
    s.write_sio(0x20, 1);
    s.write_sio(0x10, 1);
    s.write_io_bank0(0x400140f0, 8);
    s.step_one();
    // The output settles after the acknowledgement on the writing tick.
    assert_eq!(s.periph.io_bank0.read(GPIO_INTE + 32), 8);
}

#[test]
fn gpio_irq_ack_before_enable_with_high_input() {
    let mut s = gpio_sleep();
    s.set_gpio_input(1);
    s.write_io_bank0(0x400140f0, 12);
    s.write_io_bank0(GPIO_INTE, 12);
    s.run_until(Tick(4));
    assert!(s.is_sleeping(0));
    s.set_gpio_input(0);
    s.step_one();
    assert_eq!(s.core0.cpu.ipsr, 29);
}

#[test]
fn gpio_irq_wfe_restores_latch_and_previous_level() {
    use mimop_core::state::SaveState;
    let mut s = gpio_sleep();
    s.bus.sram_mut().load(0x2000_0100, &[0x20, 0xbf]); // WFE
    s.write_io_bank0(GPIO_INTE, 12);
    s.run_until(Tick(5));
    assert!(s.is_wfe_sleeping(0));
    s.set_gpio_input(1);
    let mut restored = s.fork().unwrap();
    s.step_one();
    restored.run_until(Tick(6));
    assert!(!restored.is_wfe_sleeping(0));
    assert!(s.save_state().unwrap() == restored.save_state().unwrap());
    restored.set_gpio_input(0);
    assert_eq!(restored.periph.io_bank0.read(GPIO_INTE + 32), 12);
}

#[test]
fn thumb_pull_up_button_and_gpio_irq() {
    let mut s = Rp2040System::new();
    // STR r0,[r1] sets GPIO2 IE + PUE, then LDR r3,[r2] three times.
    load_instructions(&mut s, 0x20000100, &[0x6008, 0x6813, 0x6813, 0x6813]);
    s.core0.cpu.r[0] = 0x48;
    s.core0.cpu.r[1] = 0x4001_c00c;
    s.core0.cpu.r[2] = 0xd000_0004;
    s.write_io_bank0(GPIO_INTE, 0xc00);
    s.step_one();
    assert_eq!(s.periph.io_bank0.read(GPIO_INTE + 32), 0x800);
    s.step_one();
    assert_eq!(s.core0.cpu.r[3], 4);
    s.set_gpio_drive(4, 0);
    let mut s = s.fork().unwrap();
    s.step_one();
    assert_eq!(s.core0.cpu.r[3], 0);
    s.set_gpio_drive(0, 0);
    s.step_one();
    assert_eq!(s.core0.cpu.r[3], 4);
}
