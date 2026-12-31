use mimop::board::Board;
use mimop::board_io::BoardInput;
use mimop::time::Tick;
use mimop_arduino_uno::ArduinoUno;
use mimop_testkit::board_diff::require_firmware_or_skip;

type Sample = (u64, u64, u64, Vec<u8>);

fn advance(board: &mut ArduinoUno, limit: u64, fast: bool) {
    if fast {
        board.run_until(Tick(limit));
    } else {
        while board.current_tick().0 < limit {
            assert!(board.step_one());
        }
    }
}

fn trace(board: &mut ArduinoUno, origin: u64, fast: bool) -> Vec<Sample> {
    let mut samples = Vec::new();
    while board.current_tick().0 - origin < 3_000 {
        let next = board.current_tick().0 + 1;
        advance(board, next, fast);
        let gpio = board.gpio_output_state();
        samples.push((
            board.current_tick().0 - origin,
            gpio.output,
            gpio.output_enable,
            board.drain_uart_tx(0),
        ));
    }
    samples
}

#[test]
fn reset_translates_firmware_uart_and_gpio_traces() {
    let dir = env!("CARGO_MANIFEST_DIR");
    for firmware in ["timer0_irq", "uart_hello"] {
        let Some(elf) = mimop_testkit::firmware::build_avr_asm(dir, firmware) else {
            require_firmware_or_skip("arduino-uno firmware toolchain unavailable");
            return;
        };
        for fast in [false, true] {
            for target in [127, 311] {
                let mut restarted = ArduinoUno::new();
                restarted.load_elf(&elf).unwrap();
                advance(&mut restarted, target, fast);
                while restarted.current_tick().0.is_multiple_of(8) {
                    let next = restarted.current_tick().0 + 1;
                    advance(&mut restarted, next, fast);
                }
                let origin = restarted.current_tick().0;
                restarted.reset().unwrap();
                let origin = origin + 1_056_398;
                advance(&mut restarted, origin, fast);
                restarted.drain_uart_tx(0);

                let mut fresh = ArduinoUno::new();
                fresh.load_elf(&elf).unwrap();
                let restarted_trace = trace(&mut restarted, origin, fast);
                let fresh_trace = trace(&mut fresh, 0, fast);
                if firmware == "uart_hello" {
                    assert!(fresh_trace.iter().any(|sample| !sample.3.is_empty()));
                } else {
                    assert!(fresh_trace.windows(2).any(|pair| pair[0].1 != pair[1].1));
                }
                assert_eq!(
                    restarted_trace, fresh_trace,
                    "{firmware} fast={fast} origin={origin}"
                );
            }
        }
    }
}

use mimop::board::BoardSignals as _;
