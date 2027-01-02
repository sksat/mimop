//! Firmware that provokes the errata of the ATmega328P and firmware that avoids them
//! (DS80000855). The sources are `firmware/errata_*.S`.

use mimop::{board_io::I2cTransfer, errata::ErrataConfig, time::Tick};
use mimop_atmega328p::{
    errata::{ACME_MUX, OSC32K, REGISTRY, TWI_SETUP},
    system::Atmega328pSystem,
};
use mimop_testkit::errata::{Coverage, Coverage::Tested, assert_coverage, variants};
use mimop_testkit::firmware::build_avr_asm_with;

const COVERAGE: &[(&str, Coverage)] = &[
    ("ATMEGA328P-OSC32K", Tested),
    ("ATMEGA328P-TWI-SETUP", Tested),
    ("ATMEGA328P-ACME-MUX", Tested),
];

#[test]
fn every_reproduced_erratum_has_an_entry() {
    assert_coverage(&REGISTRY, COVERAGE);
}

const REPORT: u32 = 0x100;
const GPIOR0: u32 = 0x3E;
const LIMIT: u64 = 1_000_000;

/// The firmware without and with the workaround.
fn both(name: &str) -> Option<[Vec<u8>; 2]> {
    let build = |macros| build_avr_asm_with(env!("CARGO_MANIFEST_DIR"), name, &[macros]);
    Some([build("WORKAROUND=0")?, build("WORKAROUND=1")?])
}

fn start(config: &ErrataConfig, elf: &[u8]) -> Atmega328pSystem {
    let mut sys = Atmega328pSystem::with_errata(config.clone()).unwrap();
    sys.load_elf(elf).unwrap();
    sys
}

fn report(sys: &mut Atmega328pSystem) -> Vec<u8> {
    let peek = |sys: &Atmega328pSystem, address| sys.bus.peek_u8(address).unwrap();
    while peek(sys, GPIOR0) == 0 {
        assert!(sys.current_tick.0 < LIMIT, "{}", sys.debug_summary());
        sys.run_until(Tick(sys.current_tick.0 + 1_000));
    }
    let count = u32::from(peek(sys, GPIOR0));
    (0..count).map(|i| peek(sys, REPORT + i)).collect()
}

/// Microchip gives no magnitude for the error of Timer2, so the measured time is the nominal one
/// and mimop warns.
#[test]
fn osc32k_asynchronous_timer() {
    let Some(elfs) = both("errata_osc32k") else {
        return;
    };
    for (config, present) in variants(&REGISTRY, "ATMEGA328P-OSC32K") {
        for (elf, workaround) in elfs.iter().zip([false, true]) {
            let mut sys = start(&config, elf);
            if workaround {
                sys.timer2.connect_external_clock(32_768).unwrap();
            } else {
                sys.timer2.connect_crystal();
            }
            let time = report(&mut sys);
            let time = u32::from(u16::from_le_bytes(time.try_into().unwrap()));
            assert!(time.abs_diff(128 * 2_000_000 / 32_768) < 10, "{time}");
            assert_eq!(
                sys.erratum_warned(OSC32K),
                present && !workaround,
                "{config:?}"
            );
        }
    }
}

/// The UNO has no crystal for these fuses. Without the erratum the chip stops for that reason.
#[test]
fn osc32k_system_clock() {
    const LOW_FREQUENCY_CRYSTAL: u8 = 0xE4;
    const INTERNAL_RC: u8 = 0xE2;
    let Some([elf, _]) = both("errata_acme_mux") else {
        return;
    };
    for (config, present) in variants(&REGISTRY, "ATMEGA328P-OSC32K") {
        let run = |fuse| {
            let mut sys = start(&config, &elf);
            sys.flash_controller.fuses.low = fuse;
            sys.external_reset();
            sys
        };
        let sys = run(LOW_FREQUENCY_CRYSTAL);
        let reason = sys.halt_reason().unwrap();
        assert_eq!(reason.contains("OSC32K"), present, "{config:?}: {reason}");
        assert_eq!(report(&mut run(INTERNAL_RC)).len(), 3);
    }
}

/// Whether the short setup time becomes a false START or STOP depends on the board, so the master
/// reads the right bytes and mimop warns.
#[test]
fn twi_setup_of_the_first_bit() {
    let Some(elfs) = both("errata_twi_setup") else {
        return;
    };
    for (config, present) in variants(&REGISTRY, "ATMEGA328P-TWI-SETUP") {
        for (elf, workaround) in elfs.iter().zip([false, true]) {
            let mut sys = start(&config, elf);
            sys.run_until(Tick(1_000));
            let read = I2cTransfer {
                bus: 0,
                address: 0x32,
                write: vec![],
                read: 3,
                restart: false,
                hz: 100_000,
            };
            sys.twi.i2c_transfer(read).unwrap();
            sys.run_until(Tick(20_000));
            let result = sys.twi.take_i2c_result().unwrap();
            assert_eq!(result.bytes, [1, 2, 3]);
            assert_eq!(
                sys.erratum_warned(TWI_SETUP),
                present && !workaround,
                "{config:?}"
            );
        }
    }
}

/// AIN0 has 1 V and ADC2 2 V, so ACO is 0. mimop takes the disconnected multiplexer as 0 V.
#[test]
fn acme_disconnects_the_multiplexer() {
    const CORRECT: u16 = (2_000_u32 * 1024 / 5_000) as u16;
    let Some(elfs) = both("errata_acme_mux") else {
        return;
    };
    for (config, present) in variants(&REGISTRY, "ATMEGA328P-ACME-MUX") {
        for (elf, workaround) in elfs.iter().zip([false, true]) {
            let mut sys = start(&config, elf);
            sys.ac.set_ain0_mv(1_000);
            sys.adc.set_channel_input_mv(2, 2_000);
            let symptom = present && !workaround;
            let [low, high] = if symptom { 0 } else { CORRECT }.to_le_bytes();
            assert_eq!(
                report(&mut sys),
                [u8::from(symptom), low, high],
                "{config:?}"
            );
            assert_eq!(sys.erratum_warned(ACME_MUX), symptom);
        }
    }
}
