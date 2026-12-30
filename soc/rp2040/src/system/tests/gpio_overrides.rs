use super::*;
use mimop_core::state::SaveState;
use mimop_core::time::Tick;

#[test]
fn inverted_pwm_survives_splits_and_returns_to_normal() {
    let mut sys = Rp2040System::new();
    load_instructions(&mut sys, 0x2000_0000, &[0xe7fe]);
    const GPIO0_CTRL: u32 = 0x4001_4004;
    const FUNCSEL_PWM: u32 = 4;
    const OUTOVER_INVERT: u32 = 1 << 8;
    sys.periph.pwm.write(0x10, 9);
    sys.periph.pwm.write(0x0c, 5);
    sys.periph.pwm.write(0, 1);
    sys.write_io_bank0(GPIO0_CTRL, FUNCSEL_PWM | OUTOVER_INVERT);
    let mut batched = sys.fork().unwrap();
    for tick in [1, 6, 11, 21] {
        if tick == 21 {
            for board in [&mut sys, &mut batched] {
                board.write_io_bank0(GPIO0_CTRL, FUNCSEL_PWM);
            }
        }
        while sys.current_tick.0 < tick {
            sys.step_one();
            assert!(!sys.is_halted());
        }
        batched.run_until(Tick(tick));
        assert_eq!(sys.resolved_gpio.is_output_high(0), matches!(tick, 6 | 21));
        assert_eq!(sys.save_state().unwrap(), batched.save_state().unwrap());
        batched = batched.fork().unwrap();
    }
}
