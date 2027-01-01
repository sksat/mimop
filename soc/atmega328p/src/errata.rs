//! Microchip DS80000855, ATmega328P silicon errata.
use mimop::errata::*;

pub const OSC32K: ErratumIndex = ErratumIndex(0);
pub const TWI_SETUP: ErratumIndex = ErratumIndex(1);
pub const ACME_MUX: ErratumIndex = ErratumIndex(2);
const ALL: &[&str] = &["A", "B", "D"];
pub static REGISTRY: ErrataRegistry = ErrataRegistry {
    mcu: "ATMEGA328P",
    revisions: ALL,
    packages: &["PDIP28", "TQFP32", "VQFN28", "VQFN32"],
    default: ChipVariant {
        mcu: "ATMEGA328P",
        revision: "D",
        package: "PDIP28",
    },
    table: &[
        ErratumInfo {
            id: "ATMEGA328P-OSC32K",
            summary: "32 kHz crystal fails as system clock and is inaccurate for asynchronous Timer2",
            affects: Affects {
                revisions: &["A", "B"],
                package: None,
                kind: DefectKind::Silicon,
            },
            source: "DS80000855 ATmega328P oscillator",
            fixed_by: "D",
            model: ModelStatus::Partial("Timer2 warns and retains nominal frequency"),
        },
        ErratumInfo {
            id: "ATMEGA328P-TWI-SETUP",
            summary: "Slave transmitter first-bit setup after ACK can be too short above 2 MHz",
            affects: Affects {
                revisions: &["D"],
                package: None,
                kind: DefectKind::Silicon,
            },
            source: "DS80000855 ATmega328P TWI",
            fixed_by: "Delay between TWDR and TWCR writes",
            model: ModelStatus::Partial(
                "warn on consecutive writes without injecting START or STOP",
            ),
        },
        ErratumInfo {
            id: "ATMEGA328P-ACME-MUX",
            summary: "Setting ACME with MUX3 set disconnects ADC and comparator mux until ACME clears",
            affects: Affects {
                revisions: ALL,
                package: None,
                kind: DefectKind::Silicon,
            },
            source: "DS80000855 ATmega328P analog comparator",
            fixed_by: "Clear MUX3 before setting ACME",
            model: ModelStatus::Partial("floating input reads as 0 mV"),
        },
    ],
};

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(crate) struct Silicon {
    #[serde(deserialize_with = "deserialize_variant")]
    pub variant: ChipVariant,
    pub set: ErrataSet,
    pub twdr_tick: Option<u64>,
    pub warned: bool,
}
fn deserialize_variant<'de, D: serde::Deserializer<'de>>(d: D) -> Result<ChipVariant, D::Error> {
    REGISTRY.deserialize(d)
}
impl Silicon {
    pub fn header(self) -> Result<Vec<u8>, mimop::state::StateError> {
        mimop::state::variant_bytes(&(self.variant, self.set))
    }
    pub fn twi_write(&mut self, addr: u32, value: u8, status: u8, now: u64, hz: u32) {
        if !self.set.has(TWI_SETUP) || self.warned {
            return;
        }
        if addr == 0xbb {
            self.twdr_tick = matches!(status, 0xa8 | 0xb0 | 0xb8).then_some(now);
        } else if addr == 0xbc
            && value & 0xb4 == 0x84
            && matches!(status, 0xa8 | 0xb0 | 0xb8)
            && self
                .twdr_tick
                .take()
                .is_some_and(|t| t.checked_add(2) == Some(now))
            && hz > 2_000_000
        {
            eprintln!("warning: ATMEGA328P-TWI-SETUP: insert a delay between TWDR and TWCR writes");
            self.warned = true;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::Atmega328pSystem;
    use mimop::state::SaveState;
    use mimop::time::Tick;

    // DS80000855, ATmega328P silicon revisions and oscillator, TWI and comparator issues.
    #[test]
    fn defaults_and_overrides() {
        for rev in ["A", "B", "D"] {
            let v = REGISTRY.variant(rev, "pdip28").unwrap();
            for (index, expected) in [
                (OSC32K, rev != "D"),
                (TWI_SETUP, rev == "D"),
                (ACME_MUX, true),
            ] {
                assert_eq!(
                    REGISTRY.resolve(&ErrataConfig::new(v)).unwrap().has(index),
                    expected
                );
                for on in [true, false] {
                    let c = ErrataConfig::new(v).with_override(
                        REGISTRY.table[index.0 as usize].id,
                        if on {
                            Override::ForceOn
                        } else {
                            Override::ForceOff
                        },
                    );
                    let mut s = Atmega328pSystem::with_errata(c).unwrap();
                    assert_eq!(s.silicon.set.has(index), on);
                    if index == OSC32K {
                        s.flash_controller.fuses.low = 0xe4;
                        s.external_reset();
                        assert_eq!(s.halt_reason().unwrap().contains("OSC32K"), on);
                    }
                    if index == ACME_MUX {
                        s.adc.io_write(0x7c, 14);
                        s.adc.io_write(0x7b, 64);
                        s.adc.io_write(0x7c, 14);
                        assert_eq!(s.adc.selected_channel_mv(), Some(if on { 0 } else { 1100 }));
                        s.adc.io_write(0x7b, 0);
                        assert_eq!(s.adc.selected_channel_mv(), Some(1100));
                    }
                }
            }
        }
    }

    // DS80000855 ACME issue and DS40002061B ADC conversion timing.
    #[test]
    fn mux_disconnect_survives_mid_conversion_restore() {
        for on in [false, true] {
            let mut s =
                Atmega328pSystem::with_errata(ErrataConfig::new(REGISTRY.default).with_override(
                    "ATMEGA328P-ACME-MUX",
                    if on {
                        Override::ForceOn
                    } else {
                        Override::ForceOff
                    },
                ))
                .unwrap();
            s.load_flash(0, &[0xff, 0xcf]);
            s.adc.set_channel_voltage_mv(0, 2500, 5000);
            s.adc.io_write(0x7c, 8);
            s.adc.io_write(0x7b, 64);
            s.adc.io_write(0x7c, 0);
            s.adc.io_write(0x7a, 0xc0);
            s.step_one();
            let mut batch = Atmega328pSystem::new();
            batch.restore_state(&s.save_state().unwrap()).unwrap();
            let mut seed = 42u32;
            for _ in 0..16 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let limit = Tick(s.current_tick.0 + u64::from(seed % 27 + 1));
                while s.current_tick < limit {
                    s.step_one();
                }
                batch.run_until(limit);
                assert_eq!(s.save_state().unwrap(), batch.save_state().unwrap());
            }
            assert_eq!(s.adc.io_read(0x79).unwrap() == 0, on);
        }
    }
}

// DS80000855 oscillator issue, DS40002061B asynchronous Timer2 clock selection.
#[test]
fn crystal_only() {
    use crate::{system::Atmega328pSystem, timer::TimerBase};
    for rev in ["A", "D"] {
        for external in [false, true] {
            let mut s = Atmega328pSystem::with_errata(ErrataConfig::new(
                REGISTRY.variant(rev, "pdip28").unwrap(),
            ))
            .unwrap();
            let t = &mut s.timer2;
            t.connect_crystal();
            t.connect_external_clock(32768).unwrap();
            t.io_write(TimerBase::Timer2, 0xb6, if external { 96 } else { 32 });
            t.io_write(TimerBase::Timer2, 0xb1, 1);
            t.advance(5000);
            assert_eq!(t.warned_osc, rev == "A" && !external);
        }
    }
}
