# Custom board

This example adds a board called `panel` to the mimop command. The board has an STM32F411 and an LED on PA1. mimop itself is not changed: the example builds its own command that knows `panel` in addition to the boards of mimop.

## Run it

The example needs Rust 1.101 or later.

```sh
cd examples/custom-board
cargo test
cargo run --release -- run firmware.elf --board panel --timeout 1s
```

`firmware.elf` is your firmware for the STM32F411. Add `--vcd out.vcd` to record the pins. The other options of [`mimop run`](../../README.md#cli-usage) also work, as do `check`, `serve` and the other commands.

## Define the board

A board is a type that implements the `Wiring` trait of its MCU.

```rust
use mimop_cli::Cli;
use mimop_stm32f4::{Board, Wiring, f411::Stm32f411};

struct Panel;

impl Wiring for Panel {
    type Chip = Stm32f411;
    const ID: &'static str = "panel";
    const SCHEMA_VERSION: u32 = 1;
    const LED_PIN: u8 = 1;
}

fn main() {
    Cli::new().board(Panel::ID, Board::<Panel>::new).run()
}
```

| Item | Meaning |
|---|---|
| `ID` | The name for `--board`. Saved states carry it, so choose one that no other board uses |
| `SCHEMA_VERSION` | Increase it when a changed board can no longer load its older saved states |
| `LED_PIN` | The pin of the LED, high when lit |
| `BUTTON_PIN` | The pin of the user button, low when pressed |
| `connect` | Connects parts that are soldered to the board. It runs when the board is created and again when it loads firmware |

Pins are numbered across the ports: PA0 is 0, PB0 is 16 and PC0 is 32.

## Use another MCU

Each crate below has its own `Wiring` and `Board`. The items of the trait differ with the MCU.

| MCU | Crate |
|---|---|
| RP2040 | `mimop-rp2040` |
| RP2350 | `mimop-rp2350` |
| ATmega328P | `mimop-atmega328p` |
| STM32F103 | `mimop-stm32f103` |
| STM32F411, STM32F446 | `mimop-stm32f4` |
| STM32G071 | `mimop-stm32g071` |
| STM32L476 | `mimop-stm32l476` |
| STM32H743, STM32H753 | `mimop-stm32h743` |
| CH32X035 | `mimop-ch32x035` |
| nRF52840 | `mimop-nrf52840` |

The boards of mimop are made in the same way. [board/](../../board) has one crate for each of them.

## Test firmware on the board

Create an emulator from the board type and run the firmware in virtual time.

```rust
use mimop::{Emulator, Tick};

let mut emu = Emulator::new(Board::<Panel>::new)?;
emu.load_firmware(&std::fs::read("firmware.elf")?)?;
emu.run_until(Tick(1_000_000))?;
assert_eq!(emu.led_on(), Some(true));
```

[src/main.rs](src/main.rs) has a complete test. It connects an SPI and an I2C device written in Rust, saves the state halfway and compares the result with an uninterrupted run. [Components written in Rust](../../docs/connecting.md#components-written-in-rust) explains such devices.

## Use it in your own project

Copy `Cargo.toml` and `src/main.rs`, remove the tests, and take the crates from crates.io.

```toml
[dependencies]
mimop = "0.1"
mimop-cli = "0.1"
mimop-stm32f4 = "0.1"
```
