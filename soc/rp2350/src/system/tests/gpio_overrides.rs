use super::*;
use mimop::state::SaveState;
use mimop::time::Tick;

#[test]
fn relocated_pio_and_hstx_overrides_survive_splits() {
    let mut sys = Rp2350System::new();
    park_core0_b_dot(&mut sys);
    enable_pads(&mut sys, &[12, 40]);
    const GPIOBASE: u32 = 0x168;
    const OUTOVER_INVERT: u32 = 1 << 12;
    const OEOVER_ENABLE: u32 = 3 << 14;
    const INOVER_INVERT: u32 = 1 << 16;
    sysbus_write32(&mut sys, PIO0_BASE + GPIOBASE, 16);
    arm_pio_set_pins_loop(&mut sys.periph.pio0, 24, 1, 1, Tick(0));
    sysbus_write32(
        &mut sys,
        IO_BANK0_BASE + 40 * 8 + 4,
        u32::from(FUNCSEL_PIO0) | OEOVER_ENABLE | OUTOVER_INVERT | INOVER_INVERT,
    );
    sysbus_write32(
        &mut sys,
        IO_BANK0_BASE + 12 * 8 + 4,
        u32::from(FUNCSEL_HSTX) | OUTOVER_INVERT,
    );
    start_clk_hstx(&mut sys, 1);
    sysbus_write32(&mut sys, hstx_bit(0), 8 << 8);
    sysbus_write32(&mut sys, HSTX_CSR, hstx_csr(true, 16, 2));
    sysbus_write32(&mut sys, HSTX_FIFO_WR, 0x100);
    sys.gpio_dirty = true;
    let mut batched = sys.fork().unwrap();
    for tick in [1, 2, 23] {
        while sys.current_tick.0 < tick {
            assert!(sys.step_one());
        }
        batched.run_until(Tick(tick));
        assert_eq!(sys.resolved_gpio_hi.oe() & 256, 256);
        assert_eq!(sys.resolved_gpio_hi.out() & 256, 0);
        assert_ne!(pad_levels(&sys.periph) & (1 << 40), 0);
        assert_eq!(sys.resolved_gpio.is_output_high(12), tick != 1);
        assert_eq!(sys.save_state().unwrap(), batched.save_state().unwrap());
        batched = batched.fork().unwrap();
    }
}
