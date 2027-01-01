use mimop_cli::Cli;
use mimop_stm32f4::{Board, Wiring, f411::Stm32f411};

struct Panel;
impl Wiring for Panel {
    type Chip = Stm32f411;
    const ID: &'static str = "panel";
    const SCHEMA_VERSION: u32 = 1;
    const LED_PIN: u8 = 1;
}
fn cli() -> Cli {
    let cli = Cli::new().board(Panel::ID, Board::<Panel>::new);
    #[cfg(feature = "view")]
    let cli = cli.view(include_str!("panel.toml"));
    cli
}
fn main() {
    cli().run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimop::{
        Tick,
        bus_component::BusSignal::{self, *},
        components::{external::Component, i2c_target::I2cTarget, spi_target::SpiTarget},
    };

    // RM0383 §8.4 and §19.6. Compare both execution paths during serial transfers.
    #[test]
    fn panel_steps() {
        use mimop::{Board as _, state::SaveState};
        let mut a = Board::<Panel>::new();
        let mut b = Board::<Panel>::new();
        for board in [&mut a, &mut b] {
            board.load_elf(&firmware()).unwrap();
        }
        let mut seed = 42u32;
        for _ in 0..12 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            for _ in 0..1 + seed % 31 {
                assert!(a.step_one());
            }
            b.run_until(a.current_tick());
            assert!(a.save_state().unwrap() == b.save_state().unwrap());
        }
    }

    #[test]
    fn resume() {
        assert_eq!(cli().emulator("panel").unwrap().board_name(), "panel");
        let mut emu = mimop::Emulator::new(Board::<Panel>::new).unwrap();
        emu.load_firmware(&firmware()).unwrap();
        emu.attach_spi_target(Box::new(Device::Spi(42))).unwrap();
        emu.attach_i2c_target(Box::new(Device::I2c(17))).unwrap();
        assert_eq!(emu.bus_components().len(), 2);
        emu.run_until(Tick(100)).unwrap();
        let state = emu.save_state().unwrap();
        emu.run_until(Tick(1000)).unwrap();
        assert_eq!(emu.led_on(), Some(true));
        let expected = emu.save_state().unwrap();
        emu.restore_state(&state).unwrap();
        assert_eq!(emu.current_tick(), Tick(100));
        emu.run_until(Tick(1000)).unwrap();
        assert_eq!(emu.led_on(), Some(true));
        assert!(emu.save_state().unwrap() == expected);
    }
    use crate::fixture::firmware;
    #[derive(Clone, Debug)]
    enum Device {
        Spi(u8),
        I2c(u8),
    }
    impl Device {
        fn value(&mut self) -> &mut u8 {
            match self {
                Self::Spi(v) | Self::I2c(v) => v,
            }
        }
    }
    impl Component for Device {
        fn id(&self) -> &str {
            match self {
                Self::Spi(_) => "shift",
                Self::I2c(_) => "counter",
            }
        }
        fn pins(&self) -> Vec<(BusSignal, String)> {
            match self {
                Self::Spi(_) => vec![
                    (Sck, "PA5".into()),
                    (Mosi, "PA7".into()),
                    (Miso, "PA6".into()),
                    (Cs, "PA4".into()),
                ],
                Self::I2c(_) => vec![(Scl, "PB8".into()), (Sda, "PB9".into())],
            }
        }
        fn save(&self) -> Option<Vec<u8>> {
            match self {
                Self::Spi(v) | Self::I2c(v) => Some(vec![*v]),
            }
        }
        fn restore(&mut self, bytes: &[u8]) -> Result<(), String> {
            let [v] = *bytes else {
                return Err("invalid byte".into());
            };
            *self.value() = v;
            Ok(())
        }
    }
    impl SpiTarget for Device {
        fn select(&mut self, _: bool) {}
        fn exchange(&mut self, v: u16, _: u8) -> u16 {
            std::mem::replace(self.value(), v as u8).into()
        }
    }
    impl I2cTarget for Device {
        fn address(&self) -> u8 {
            0x48
        }
        fn start(&mut self) {}
        fn stop(&mut self) {}
        fn write(&mut self, v: u8) -> bool {
            *self.value() = v;
            true
        }
        fn read(&mut self) -> u8 {
            *self.value()
        }
    }
}

#[cfg(test)]
#[path = "../tests/support/firmware.rs"]
mod fixture;
