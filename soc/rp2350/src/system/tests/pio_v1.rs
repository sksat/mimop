use super::*;
use mimop_core::state::SaveState;

fn parked() -> Rp2350System {
    let mut s = Rp2350System::new();
    park_core0_b_dot(&mut s);
    s
}

#[test]
fn forced_irq_and_ctrl_wrap_to_neighbours() {
    let mut s = parked();
    sysbus_write32(&mut s, PIO2_BASE + 0xd8, 0xc01f);
    assert_eq!(s.periph.pio0.irq_flags, 128);
    sysbus_write32(&mut s, PIO0_BASE, (1 << 24) | (1 << 16) | (1 << 20));
    assert_eq!(s.periph.pio1.ctrl(), 1);
    assert_eq!(s.periph.pio2.ctrl(), 1);
}

#[test]
fn linked_wait_observes_previous_cycle_in_both_paths() {
    for batch in [false, true] {
        let mut s = parked();
        s.periph.pio0.instr_mem[0] = 0xc018;
        s.periph.pio1.instr_mem[0] = 0x20c0;
        s.periph.pio1.instr_mem[1] = 0x0001;
        sysbus_write32(&mut s, PIO0_BASE, (1 << 24) | (1 << 20) | 1);
        if batch {
            s.run_until(Tick(2));
        } else {
            assert!(s.step_one());
            assert_eq!(s.periph.pio1.sm[0].pc, 0);
            assert!(s.step_one());
        }
        assert_eq!(s.periph.pio1.sm[0].pc, 1);
        assert_eq!(s.periph.pio1.irq_flags, 0);
    }
}

#[test]
fn irq_wait_resumes_after_restore_and_cpu_clear() {
    let mut s = parked();
    s.periph.pio2.instr_mem[0] = 0xc038;
    s.periph.pio2.set_ctrl(1, Tick(0));
    assert!(s.step_one());
    assert_eq!(s.periph.pio0.irq_flags, 1);
    s.restore_state(&s.save_state().unwrap()).unwrap();
    assert!(s.step_one());
    assert_eq!(s.periph.pio2.sm[0].pc, 0);
    sysbus_write32(&mut s, PIO0_BASE + 0x30, 1);
    assert!(s.step_one());
    assert_eq!(s.periph.pio2.sm[0].pc, 1);
}

#[test]
fn dma_storage_is_directional_and_escapes() {
    let mut s = parked();
    let addr = PIO2_BASE + 0x128;
    for (mode, value, expected) in [
        (0x4000, 123, 0),
        (0xc000, 456, 0),
        (0, 789, 0),
        (0x8000, 321, 123),
    ] {
        sysbus_write32(&mut s, PIO2_BASE + 0xd0, mode);
        let mut bus = Rp2350DmaBus {
            bus: &mut s.bus,
            periph: &mut s.periph,
            tick: Tick(0),
            dma_escape: false,
        };
        assert!(bus.write32(addr, value));
        assert!(bus.dma_escape);
        bus.dma_escape = false;
        assert_eq!(bus.read32(addr), Some(expected));
        assert!(bus.dma_escape);
    }
}

#[test]
fn relocated_pins_cross_banks_and_reset_independently() {
    for batch in [false, true] {
        let mut s = parked();
        for pin in [0, 16, 32, 47] {
            set_funcsel(&mut s, pin, FUNCSEL_PIO1);
        }
        sysbus_write32(&mut s, PIO1_BASE + 0x168, 16);
        s.set_external_gpio_input(1 << 47);
        let b = &mut s.periph.pio1;
        b.sm_config[0].set_base = 16;
        b.sm_config[0].set_count = 1;
        b.instr_mem[..4].copy_from_slice(&[0x209f, 0xe081, 0xe001, 3]);
        b.set_ctrl(1, Tick(0));
        if batch {
            s.run_until(Tick(12));
        } else {
            for _ in 0..12 {
                assert!(s.step_one());
            }
        }
        assert_eq!(s.resolved_gpio.oe(), 0);
        assert_eq!(s.resolved_gpio_hi.oe(), 1);
        assert_eq!(s.resolved_gpio_hi.out(), 1);
        assert_eq!(sio_pad_input(&s.periph, 8), Some(0x8001));
        assert!(crate::snapshot::pio_snapshot_json(&s).contains("\"gpiobase\":16"));
        assert_eq!(s.periph.pio1.last_gpio_in(), 0x8001_0000);
        s.apply_reset_domains(0, 1 << 12);
        assert_eq!(s.periph.pio1.gpiobase(), 0);
        assert_eq!(s.periph.pio1.ctrl(), 0);
    }
}
