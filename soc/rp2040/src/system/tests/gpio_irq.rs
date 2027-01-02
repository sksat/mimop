use super::*;
use mimop::time::Tick;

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
            s.set_mmio_policy(mimop::board::MmioPolicy::Lenient);
        }
        s.bus.sram_mut().load(0x20000100, &[8, 0x60]);
        s.periph
            .qspi
            .write(0x4001_8004, 0, WriteKind::Normal, 0, 0, &mut []);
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
        use mimop::state::SaveState;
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
    use mimop::state::SaveState;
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
fn intr_w1c_ignores_atomic_alias() {
    for alias in [0x2000, 0x3000, 0x1000] {
        // SET, CLR, XOR
        const INTR: u32 = 0x4001_40f0;
        let mut s = Rp2040System::new();
        s.write_io_bank0(GPIO_INTE, 0x88);
        s.set_gpio_input(3);
        assert_eq!(s.periph.io_bank0.read(INTR) & 0xcc, 0x88);
        load_instructions(&mut s, 0x20000100, &[0x6008]); // STR r0,[r1]
        s.core0.cpu.r[0] = 8;
        s.core0.cpu.r[1] = INTR + alias;
        s.step_one();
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
    use mimop::state::SaveState;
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
    // STR r0,[r1] sets GPIO2 IE + PUE, then poll GPIO_IN through the two-stage synchronizer.
    load_instructions(
        &mut s,
        0x20000100,
        &[
            0x6008, 0x6813, 0x6813, 0x6813, 0x6813, 0x6813, 0x6813, 0x6813,
        ],
    );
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
    assert_eq!(s.core0.cpu.r[3], 4);
    s.step_one();
    s.step_one();
    assert_eq!(s.core0.cpu.r[3], 0);
    s.set_gpio_drive(0, 0);
    s.step_one();
    s.step_one();
    s.step_one();
    assert_eq!(s.core0.cpu.r[3], 4);
}

#[test]
fn pad_store_reaches_pio_spi_and_debugger_in_the_writing_tick() {
    let mut s = Rp2040System::new();
    s.periph
        .spi_bus
        .attach(
            &"st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP0,width=2,height=2"
                .parse()
                .unwrap(),
        )
        .unwrap();
    load_instructions(&mut s, 0x20000100, &[0xbf00, 0x6008, 0xe7fe]);
    s.core0.cpu.r[0] = 0x48;
    s.core0.cpu.r[1] = 0x4001_c004;
    s.write_io_bank0(0x4001_4004, 3);
    s.periph.pio0.instr_mem[0] = 0x2080; // WAIT 1 GPIO 0
    s.periph.pio0.set_ctrl(1, Tick::ZERO);
    s.step_one(); // First PIO instruction is due at tick 1.
    s.step_one();
    assert_eq!(s.periph.pio0.sm[0].pc, 1);
    assert!(s.periph.spi_bus.framebuffer().unwrap().backlight);
    assert_eq!(s.periph.i2c_pins() & 1, 1);
    assert_eq!(s.debug_read_peripheral(0xd000_0004), Some(1));
}

#[test]
fn debugger_pad_writes_settle_before_the_next_peek() {
    let mut s = Rp2040System::new();
    assert_eq!(s.debug_read_peripheral(0x4001_c004), Some(0x56));
    assert_eq!(
        DebugTarget::write_memory(&mut s, 0x4001_c004, &0x48u32.to_le_bytes()),
        4
    );
    for (mask, expected) in [(0, 1), (1, 0), (0, 1)] {
        s.set_gpio_drive(mask, 0);
        let mut bytes = [0; 4];
        assert_eq!(DebugTarget::read_memory(&s, 0xd000_0004, &mut bytes), 4);
        assert_eq!(u32::from_le_bytes(bytes), expected);
    }
}

#[test]
fn pad_reset_restores_pull_down_without_releasing_external_drive() {
    let mut s = Rp2040System::new();
    load_instructions(&mut s, 0x20000100, &[0x6008, 0x601a, 0x6022]);
    // Clear RESET, then assert PADS_BANK0 (RP2040 RESETS.RESET bit 8).
    s.core0.cpu.r[..5].copy_from_slice(&[0, 0x4000_c000, 1 << 8, 0x4000_e000, 0x4000_f000]);
    s.step_one();
    assert_eq!(
        DebugTarget::write_memory(&mut s, 0x4001_c004, &0x48u32.to_le_bytes()),
        4
    );
    s.set_gpio_drive(2, 2);
    assert_eq!(s.debug_read_peripheral(0xd000_0004), Some(3));
    s.step_one();
    s.step_one();
    assert_eq!(s.debug_read_peripheral(0x4001_c004), Some(0x56));
    assert_eq!(s.debug_read_peripheral(0xd000_0004), Some(2));
}

fn display_window(pwm: bool) {
    use mimop::state::SaveState;
    let make = || {
        let func = if pwm { 4 } else { 6 };
        let mut s = Rp2040System::new();
        s.core0.cpu.pc = 0x20000100;
        s.bus.sram_mut().load(0x20000100, &[0xfe, 0xe7]);
        s.write_io_bank0(0x40014004, func);
        let pins = if pwm {
            "cs=GP1,bl=GP0"
        } else {
            "cs=GP0,bl=GP1"
        };
        let spec = format!("st7789,sck=GP18,mosi=GP19,dc=GP16,rst=GP20,{pins},width=2,height=2");
        s.periph.spi_bus.attach(&spec.parse().unwrap()).unwrap();
        if pwm {
            let pwm = &mut s.periph.pwm;
            pwm.write(4, 16);
            pwm.write(0xc, 3);
            pwm.write(0x10, 7);
            pwm.write(0, 1);
            s.periph.pio0.set_ctrl(1, Tick::ZERO);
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
        sysctrl::write(&mut slow.periph,&mut slow.bus,&mut slow.effects,0x4001_800c,5,WriteKind::Normal,0);
        sysctrl::write(&mut slow.periph,&mut slow.bus,&mut slow.effects,0x4001_8034,0xc0,WriteKind::Set,0);
        slow.refresh_system_deadline();
        let mut fast = slow.fork().unwrap();
        let mut end = 0;
        for (delta, pressed, ack) in events {
            for s in [&mut slow, &mut fast] {
                s.set_bootsel(pressed);
                sysctrl::write(&mut s.periph,&mut s.bus,&mut s.effects,0x4001_8030,ack<<6,WriteKind::Clr,end);
            }
            end += delta;
            for _ in 0..delta { slow.step_one(); }
            fast.run_until(Tick(end));
            proptest::prop_assert_eq!(&slow.periph.qspi.io, &fast.periph.qspi.io);
        }
        proptest::prop_assert!(!slow.is_halted());
        proptest::prop_assert!(slow.save_state().unwrap() == fast.save_state().unwrap());
    }
}

// third_party/pico-sdk/src/rp2040/hardware_regs/RP2040.svd and
// include/hardware/regs/{intctrl,io_qspi,pads_qspi,sio,resets}.h
#[test]
fn qspi_dma_aliases_sio_and_core1() {
    let mut s = gpio_sleep();
    let mut dma = s.make_dma_bus();
    assert_eq!(dma.read32(0x4001_800c), Some(31));
    assert_eq!(dma.read32(0x4002_0018), Some(0x5a));
    assert_eq!(dma.read32(0x4002_0008), Some(0x52));
    assert!(dma.write32(0x4001_8014, 5));
    assert!(dma.write32(0x4001_8030, u32::MAX));
    assert!(dma.write32(0x4001_a040, 0x800));
    s.write_sio(0x44, 4);
    s.write_sio(0x34, 4);
    assert_eq!(s.periph.sio.read(0, 8) & 4, 4);
    assert_eq!(s.make_dma_bus().read32(0x4001_8048), Some(0x800));
    s.consume_step_effects();
    s.step_one();
    assert_ne!(s.core1.scs.nvic.pending() & (1 << 14), 0);
    assert_eq!(s.core0.scs.nvic.pending() & (1 << 14), 0);
    let mut dma = s.make_dma_bus();
    assert!(dma.write32(0x4001_b030, 0x800));
    assert_eq!(dma.read32(0x4001_8048), Some(0));
    assert!(dma.write32(0x4001_a014, 1 << 28));
    assert_eq!(dma.read32(0x4001_8010), Some(0x010a_3300));
    assert!(dma.write32(0x4000_e000, 1 << 6));
    assert_eq!(dma.read32(0x4001_8040), Some(0));
    assert_eq!(dma.read32(0x4001_8014), Some(31));
}

// pico-sdk hardware/regs/{intctrl,io_qspi,dma}.h. A forced IRQ survives exception return.
#[test]
fn qspi_dma_force_wakes_and_repends() {
    let mut s = gpio_sleep();
    s.bus.sram_mut().load(
        0x2000_0000 + 4 * (16 + 14),
        &(0x2000_0200u32 | 1).to_le_bytes(),
    );
    s.core0.scs.nvic.write_reg(0xe000_e100, 1 << 14);
    s.run_until(Tick(4));
    assert!(s.is_sleeping(0));
    s.bus.sram_mut().load(0x2000_1000, &1u32.to_le_bytes());
    for (off, value) in [
        (0, 0x2000_1000),
        (4, 0x4001_a038),
        (8, 1),
        (12, 9 | (63 << 15)),
    ] {
        s.dma.write_reg(off, value, WriteKind::Normal);
    }
    s.run_until(Tick(8));
    assert_eq!(s.core0.cpu.ipsr, 30);
    assert!(s.is_sleeping(1));
    s.run_until(Tick(12));
    assert_eq!(s.core0.cpu.ipsr, 30);
}

// RP2040 §§2.1.4, 2.3.1. SIO writes from either debugger reach the latch.
#[test]
fn debugger_sio_writes() {
    let mut sys = Rp2040System::new();
    assert_eq!(
        DebugTarget::write_memory(&mut sys, 0xd0000014, &[5, 0, 0, 0]),
        4
    );
    assert_eq!(sys.debug_read_peripheral(0xd0000010), Some(5));
    assert_eq!(
        DebugTarget::write_memory(&mut sys, 0xd000001c, &[1, 0, 0, 0]),
        4
    );
    assert_eq!(sys.debug_read_peripheral(0xd0000010), Some(4));
}
