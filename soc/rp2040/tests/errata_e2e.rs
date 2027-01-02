//! Firmware that provokes the errata of the RP2040 and firmware that works around them
//! (datasheet, appendix B). The sources are `firmware/errata_*.s`. Each reports words, which are
//! compared on every revision, with and without the erratum.

use mimop::{debug::DebugTarget, time::Tick};
use mimop_rp_common::usb::Pair;
use mimop_rp2040::{
    errata::{ErrataConfig, REGISTRY},
    leniency::Leniency,
    system::Rp2040System,
};
use mimop_testkit::errata::{Coverage, Coverage::Tested, assert_coverage, variants};
use mimop_testkit::firmware::build_asm_with;

const COVERAGE: &[(&str, Coverage)] = &[
    ("RP2040-E1", Tested),
    ("RP2040-E2", Tested),
    ("RP2040-E3", Tested),
    ("RP2040-E4", Tested),
    ("RP2040-E5", Tested),
    ("RP2040-E6", Tested),
    ("RP2040-E7", Tested),
    ("RP2040-E10", Tested),
    ("RP2040-E15", Tested),
    ("RP2040-E16", Tested),
];

#[test]
fn every_reproduced_erratum_has_an_entry() {
    assert_coverage(&REGISTRY, COVERAGE);
}

/// Number of reported words, set at the end, and the words (`errata.inc`).
const COUNT: u32 = 0x2001_0000;
/// Set when the firmware is ready for an event from the test.
const READY: u32 = 0x2000_8000;
const LIMIT: u64 = 4_000_000;

fn build(name: &str, symbols: &[&str]) -> Option<Vec<u8>> {
    let manifest = env!("CARGO_MANIFEST_DIR");
    build_asm_with(manifest, &format!("errata_{name}"), symbols)
}

/// The firmware without and with the workaround.
fn both(name: &str) -> Option<[Vec<u8>; 2]> {
    let plain = build(name, &["WORKAROUND=0"])?;
    Some([plain, build(name, &["WORKAROUND=1"])?])
}

fn start(config: &ErrataConfig, elf: &[u8]) -> Rp2040System {
    let mut sys = Rp2040System::with_errata(config.clone()).unwrap();
    sys.load_elf(elf).unwrap();
    sys
}

fn word(sys: &Rp2040System, address: u32) -> u32 {
    sys.bus.sram().read32(address).unwrap()
}

fn wait_for(sys: &mut Rp2040System, address: u32) {
    while word(sys, address) == 0 {
        let now = sys.current_tick.0;
        assert!(now < LIMIT, "{}", sys.debug_summary());
        // Shorter than a USB transaction.
        sys.run_until(Tick(now + 20));
        assert!(!sys.is_halted(), "{}", sys.debug_summary());
    }
}

fn reported(sys: &Rp2040System) -> Vec<u32> {
    let count = word(sys, COUNT);
    (1..=count).map(|i| word(sys, COUNT + 4 * i)).collect()
}

fn report(sys: &mut Rp2040System) -> Vec<u32> {
    wait_for(sys, COUNT);
    reported(sys)
}

/// `run` gives `symptom` with the erratum and `correct` without it. The firmware with the
/// workaround gives `correct` in spite of the erratum.
fn check<T: PartialEq + std::fmt::Debug>(
    id: &str,
    name: &str,
    run: impl Fn(&ErrataConfig, &[u8]) -> T,
    symptom: T,
    correct: T,
) {
    let Some([plain, workaround]) = both(name) else {
        return;
    };
    for (config, present) in variants(&REGISTRY, id) {
        let expected = if present { &symptom } else { &correct };
        assert_eq!(&run(&config, &plain), expected, "{config:?}");
        if present {
            let result = run(&config, &workaround);
            assert_eq!(result, correct, "workaround: {config:?}");
        }
    }
}

#[test]
fn e1_watchdog_counts_twice() {
    let run = |config: &_, elf: &_| report(&mut start(config, elf));
    check("RP2040-E1", "e1", run, vec![8], vec![16]);
}

/// Runs the host and the device on a USB cable until the host has reported.
fn connect(
    config: &ErrataConfig,
    host: &[u8],
    device: &[u8],
    mut between: impl FnMut(&mut Rp2040System),
) -> Vec<u32> {
    let host = start(&ErrataConfig::new(REGISTRY.default), host);
    let mut pair = Pair::new(host, start(config, device)).unwrap();
    while word(&pair.host, COUNT) == 0 {
        pair.step_one().unwrap();
        between(&mut pair.port.device);
        assert!(pair.host.current_tick.0 < LIMIT);
    }
    reported(&pair.host)
}

#[test]
fn e2_endpoint_abort() {
    const FRESH: u32 = 0x22;
    let Some(host) = build("usb_reader", &["PACKETS=1"]) else {
        return;
    };
    let run = |config: &_, elf: &_| connect(config, &host, elf, |_| {});
    check("RP2040-E2", "e2_device", run, vec![0], vec![FRESH]);
}

#[test]
fn e3_buffer_select_of_interrupt_endpoints() {
    let run = |config: &_, elf: &_| {
        let mut sys = start(config, elf);
        sys.usb_peer_input("keyboard", &[]).unwrap();
        wait_for(&mut sys, READY);
        let key = [0, 0, 4, 0, 0, 0, 0, 0];
        sys.usb_peer_input("input", &key).unwrap();
        report(&mut sys)
    };
    check("RP2040-E3", "e3", run, vec![0], vec![8]);
}

#[test]
fn e4_buffer_status_of_the_second_packet() {
    let run = |config: &_, elf: &_| {
        let mut sys = start(config, elf);
        sys.usb_peer_input("cdc", &[]).unwrap();
        report(&mut sys)
    };
    check("RP2040-E4", "e4", run, vec![0], vec![8]);
}

#[test]
fn e5_bus_reset_on_a_busy_bus() {
    let Some(host) = build("e5_host", &[]) else {
        return;
    };
    let run = |config: &_, elf: &_| connect(config, &host, elf, |_| {});
    check("RP2040-E5", "e5_device", run, vec![0], vec![1]);
}

#[test]
fn e6_digital_inputs_of_the_adc_pins() {
    let run = |config: &_, elf: &_| {
        let mut sys = start(config, elf);
        sys.set_gpio_input(0xF << 26);
        report(&mut sys)
    };
    check("RP2040-E6", "e6", run, vec![0xF, 0xF], vec![0, 0]);
}

/// The datasheet does not say which value the registers give, so firmware sees the right one.
/// mimop reports the read.
fn check_diagnosis(id: &str, name: &str, diagnosis: Leniency) {
    let run = |config: &_, elf: &_| {
        let mut sys = start(config, elf);
        assert_eq!(report(&mut sys), [1]);
        sys.periph.leniency.has(diagnosis)
    };
    check(id, name, run, true, false);
}

#[test]
fn e7_oscillator_count() {
    check_diagnosis("RP2040-E7", "e7", Leniency::UnreliableCount);
}

#[test]
fn e10_rosc_badwrite() {
    check_diagnosis("RP2040-E10", "e10", Leniency::UnreliableBadwrite);
}

#[test]
fn e15_corrupted_acknowledgement() {
    const SOF_RD: u32 = 0x5011_0048;
    // Ticks of 12 MHz.
    const FRAME: u64 = 12_000;
    const VULNERABLE: u64 = 800 * 12;
    let Some(host) = build("usb_reader", &["PACKETS=3"]) else {
        return;
    };
    let run = |config: &_, elf: &_| {
        let mut first_frame = None;
        connect(config, &host, elf, |device| {
            let now = device.current_tick.0;
            if let Some(start) = first_frame {
                if (now - start) % FRAME > VULNERABLE {
                    device.corrupt_usb_in_ack();
                }
            } else {
                let mut number = [0; 4];
                assert_eq!(device.read_memory(SOF_RD, &mut number), 4);
                first_frame = (number != [0; 4]).then_some(now);
            }
        })
    };
    check(
        "RP2040-E15",
        "e15_device",
        run,
        vec![1, 0, 0],
        vec![1, 2, 3],
    );
}

/// The clock phase that loses the status is not simulated, so the test picks the moment.
#[test]
fn e16_lost_usb_host_status() {
    const DESCRIPTOR: u32 = 0x0112;
    let run = |config: &_, elf: &_| {
        let mut sys = start(config, elf);
        sys.usb_peer_input("cdc", &[]).unwrap();
        wait_for(&mut sys, READY);
        sys.lose_usb_host_status();
        report(&mut sys)
    };
    check("RP2040-E16", "e16", run, vec![0], vec![DESCRIPTOR]);
}
