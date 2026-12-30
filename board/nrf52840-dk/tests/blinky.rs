fn logs(b: &mut dyn BoardSystem, elf: &[u8]) -> String {
    let range = b.rtt_capability().unwrap().scan_range;
    let mut poller = RttPoller::with_config(RttPollerConfig {
        symbol_addr: None,
        sram_base: range.sram_base,
        sram_size: range.sram_size,
    });
    let (bytes, defmt) = poller
        .poll(b.rtt_capability().unwrap().memory)
        .expect("RTT output");
    assert!(defmt);
    DefmtDecoder::from_elf(elf)
        .unwrap()
        .decode(&bytes)
        .join("\n")
}
use mimop_core::{
    board::BoardSystem,
    defmt_bridge::DefmtDecoder,
    rtt_poller::{RttPoller, RttPollerConfig},
    time::Tick,
};
use mimop_nrf52840_dk::Nrf52840Dk;
use mimop_testkit::firmware::build_nrf;
use mimop_xiao_nrf52840::XiaoNrf52840;
#[test]
fn embassy_blinky() {
    let mut dk = Nrf52840Dk::default();
    let mut xiao = XiaoNrf52840::default();
    for (b, bin, pin) in [
        (&mut dk as &mut dyn BoardSystem, "dk-blinky", 13),
        (&mut xiao, "xiao-blinky", 26),
    ] {
        let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-embassy", bin) else {
            return;
        };
        b.load_elf(&elf).unwrap();
        for n in 0..4 {
            for (tick, high) in [
                (n * 32_000_000 + 100_000, n % 2 == 0),
                ((n + 1) * 32_000_000 - 1000, n % 2 == 0),
            ] {
                b.run_until(Tick(tick));
                assert!(!b.is_halted(), "{}", b.debug_summary());
                let gpio = b.gpio_output_state();
                assert_eq!(gpio.pin_count, 48);
                assert_ne!(gpio.output_enable & (1 << pin), 0, "{}", b.debug_summary());
                assert_eq!(
                    gpio.output & (1 << pin) != 0,
                    high,
                    "{tick} {}",
                    b.debug_summary()
                );
            }
        }
        assert!(logs(b, &elf).contains("led on!"));
    }
    assert!(dk.executed() < 100_000);
}

#[test]
fn replay_sleep() {
    use mimop_core::state::{SaveState, StateCodec};
    let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-embassy", "dk-blinky") else {
        return;
    };
    let mut a = Nrf52840Dk::default();
    let mut b = Nrf52840Dk::default();
    a.load_elf(&elf).unwrap();
    b.load_elf(&elf).unwrap();
    let save = |b: &Nrf52840Dk| b.save_state_with(StateCodec::Postcard).unwrap();
    for _ in 0..10_000 {
        assert!(a.step_one())
    }
    b.run_until(Tick(10_000));
    assert!(save(&a) == save(&b));
    a.run_until(Tick(21_234_567));
    let state = a.save_state().unwrap();
    assert!(XiaoNrf52840::default().restore_state(&state).is_err());
    b.restore_state(&state).unwrap();
    a.run_until(Tick(31_999_000));
    b.run_until(Tick(32_020_000));
    for _ in 0..21_000 {
        assert!(a.step_one())
    }
    assert!(save(&a) == save(&b));
    assert_eq!(a.gpio_output_state().output & (1 << 13), 0);
}

use mimop_core::board::BoardSignals as _;
