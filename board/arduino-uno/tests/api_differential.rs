use essiun_arduino_uno::ArduinoUnoSystem;
use essiun_testkit::board_diff::{self, Config, Op};
use proptest::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Debug)]
enum Ext {
    Int0(bool),
    Adc(u16),
}

fn ext(b: &mut ArduinoUnoSystem, op: &Ext, _: &mut Vec<essiun_core::debug::BreakpointId>, _: bool) {
    match *op {
        Ext::Int0(high) => {
            let port = &mut b.soc_mut().gpio.portd;
            let pin = port.pin_input();
            port.set_pin_input(if high {
                pin | (1 << 2)
            } else {
                pin & !(1 << 2)
            });
        }
        Ext::Adc(raw) => b.soc_mut().adc.set_channel_raw(0, raw),
    }
}

fn ext_strategy() -> impl Strategy<Value = Ext> {
    prop_oneof![
        any::<bool>().prop_map(Ext::Int0),
        (0u16..1024).prop_map(Ext::Adc)
    ]
}

fn config() -> Option<Config<ArduinoUnoSystem, Ext>> {
    let dir = env!("CARGO_MANIFEST_DIR");
    let files = [
        essiun_testkit::firmware::build_avr_asm(dir, "uart_echo")?,
        essiun_testkit::firmware::build_avr_asm(dir, "timer0_irq")?,
        essiun_testkit::firmware::build_avr_asm(dir, "blink")?,
        essiun_testkit::firmware::build_avr_asm(dir, "int0_eeprom_counter")?,
        essiun_testkit::firmware::build_avr_asm(dir, "adc_uart")?,
    ];
    Some(Config {
        make: ArduinoUnoSystem::new,
        firmware: files.to_vec(),
        ports: 1,
        probes: (0..0x100).chain(0x800..0x900).collect(),
        final_ranges: vec![(0, 0x900)],
        extension: ext,
        extra: |_| String::new(),
        reference_step: |b| b.soc_mut().step_one_reference().is_some(),
    })
}

#[test]
fn public_api_sequences() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("AVR toolchain unavailable");
        return;
    };
    let mut runner = proptest::test_runner::TestRunner::new(board_diff::proptest_config());
    let covered = AtomicU64::new(0);
    let ticks = AtomicU64::new(0);
    let cases = AtomicU64::new(0);
    runner
        .run(
            &board_diff::strategy(ext_strategy()),
            |(start_fw, mut ops)| {
                ops.insert(0, Op::Run(1_000));
                ticks.fetch_add(
                    ops.iter()
                        .map(|op| match op {
                            Op::Run(n) | Op::RunSplit(n, _) => *n,
                            _ => 0,
                        })
                        .sum::<u64>(),
                    Ordering::Relaxed,
                );
                cases.fetch_add(1, Ordering::Relaxed);
                let r = board_diff::replay(&cfg, start_fw, &ops);
                covered.fetch_add(
                    u64::from(r.fast.soc().window_insns() > 0),
                    Ordering::Relaxed,
                );
                Ok(())
            },
        )
        .unwrap();
    eprintln!(
        "mean requested ticks/case={}",
        ticks.load(Ordering::Relaxed) / cases.load(Ordering::Relaxed)
    );
    let hits = covered.load(Ordering::Relaxed);
    let total = cases.load(Ordering::Relaxed);
    eprintln!("fast-path cases={hits}/{total}");
    assert!(
        hits * 2 >= total,
        "fast-path coverage {hits}/{total} below 50%"
    );
}

#[test]
fn fast_path_is_exercised() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("AVR toolchain unavailable");
        return;
    };
    let r = board_diff::replay(&cfg, 0, &[Op::Run(10_000)]);
    eprintln!("uno window_insns={}", r.fast.soc().window_insns());
    assert!(r.fast.soc().window_insns() > 0);
    assert_eq!(r.reference.soc().window_insns(), 0);
}

#[test]
fn uart_and_timer_reload_sequence() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("AVR toolchain unavailable");
        return;
    };
    board_diff::replay(
        &cfg,
        0,
        &[
            Op::Run(200),
            Op::PushUartRx {
                port: 0,
                byte: b'A',
            },
            Op::PushUartRxPaced {
                port: 0,
                bytes: vec![b'B', b'C'],
            },
            Op::RunSplit(1_000, vec![7, 100, 500]),
            Op::Reload(1),
            Op::Run(3_000),
        ],
    );
}

#[test]
fn external_inputs_drive_firmware() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("arduino-uno firmware toolchain unavailable");
        return;
    };
    board_diff::replay(
        &cfg,
        3,
        &[
            Op::Run(500),
            Op::Ext(Ext::Int0(true)),
            Op::RunSplit(2_000, vec![47, 511]),
            Op::Ext(Ext::Int0(false)),
            Op::Run(2_000),
        ],
    );
    board_diff::replay(
        &cfg,
        4,
        &[
            Op::Ext(Ext::Adc(100)),
            Op::RunSplit(2_000, vec![97, 999]),
            Op::Ext(Ext::Adc(900)),
            Op::Run(2_000),
        ],
    );
}

#[test]
fn every_firmware_starts_from_reset() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("arduino-uno firmware toolchain unavailable");
        return;
    };
    for start in 0..cfg.firmware.len() {
        board_diff::replay(&cfg, start, &[Op::Run(1_000)]);
    }
}
