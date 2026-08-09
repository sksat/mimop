//! Arduino UNO board profile for the essiun ATmega328P emulator.
//!
//! This crate provides `ArduinoUnoSystem`, a board-level wrapper around
//! `Atmega328pSystem` with UNO-specific fixed wiring: LED on D13 (PB5),
//! 16 MHz clock, and Arduino pin mapping.

use essiun_atmega328p::system::Atmega328pSystem;
use essiun_core::board::{
    BoardControl, BoardSystem, GpioSnapshot, LedStates, LoadResult, UartRxAccept,
};
use essiun_core::time::Tick;

/// Arduino UNO D13 LED pin: PB5 = linear pin 5.
const LED_PIN: u8 = 5;

/// Arduino UNO board system.
pub struct ArduinoUnoSystem {
    system: Atmega328pSystem,
}

impl ArduinoUnoSystem {
    pub fn new() -> Self {
        Self {
            system: Atmega328pSystem::new(),
        }
    }

    /// LED on D13 (PB5): true if output-enabled and high.
    pub fn led_on(&self) -> bool {
        let gpio = &self.system.gpio;
        gpio.portb.ddr & (1 << LED_PIN) != 0 && gpio.portb.port & (1 << LED_PIN) != 0
    }

    /// Read-only access to the underlying SoC system.
    pub fn soc(&self) -> &Atmega328pSystem {
        &self.system
    }

    /// Mutable access to the underlying SoC system.
    pub fn soc_mut(&mut self) -> &mut Atmega328pSystem {
        &mut self.system
    }
}

impl Default for ArduinoUnoSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl BoardSystem for ArduinoUnoSystem {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        self.system = Atmega328pSystem::new();
        let (segments_loaded, bytes_loaded) = self.system.load_elf(data)?;
        Ok(LoadResult {
            segments_loaded,
            bytes_loaded,
            entry_point: 0, // AVR always starts at reset vector (flash 0x0000)
        })
    }

    fn step_one(&mut self) -> bool {
        self.system.step_one().is_some()
    }

    fn run_until(&mut self, limit: Tick) {
        while self.system.current_tick < limit && !self.system.is_halted() {
            if self.system.step_one().is_none() {
                break;
            }
        }
    }

    fn is_halted(&self) -> bool {
        self.system.is_halted()
    }

    fn halt_reason(&self) -> Option<&str> {
        self.system.halt_reason()
    }

    fn current_tick(&self) -> Tick {
        self.system.current_tick
    }

    fn sys_clk_hz(&self) -> u64 {
        16_000_000 // 16 MHz
    }

    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.system.usart0.drain_tx(),
            _ => Vec::new(),
        }
    }

    fn led_states(&self) -> LedStates {
        LedStates::Single { on: self.led_on() }
    }

    fn gpio_output_state(&self) -> GpioSnapshot {
        GpioSnapshot::<u32> {
            output: self.system.gpio.output_bitmask(),
            output_enable: self.system.gpio.output_enable_bitmask(),
            pin_count: 23,
        }
        .into()
    }

    fn debug_summary(&self) -> String {
        self.system.debug_summary()
    }

    fn profile_json(&self) -> String {
        "{}".to_string()
    }

    fn board_name(&self) -> &'static str {
        // UI-5: canonical selector string matching WebSystem::create.
        "arduino-uno"
    }

    fn cpu_registers(&self) -> Box<dyn essiun_core::board::Registers> {
        Box::new(self.system.cpu.clone())
    }

    fn read_memory(&self, addr: u64, width: essiun_core::assert_dsl::MemWidth) -> Option<u64> {
        self.system.read_memory_u64(addr, width)
    }

    /// Arduino UNO firmware ships as Intel HEX at least as often as ELF
    /// (avrdude convention). Auto-detect: HEX records start with `:`.
    fn load_firmware(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        if data.first() == Some(&b':') {
            self.system = Atmega328pSystem::new();
            let bytes_loaded = load_ihex(&mut self.system, data)?;
            Ok(LoadResult {
                segments_loaded: 1,
                bytes_loaded,
                entry_point: 0, // AVR always starts at reset vector (flash 0x0000)
            })
        } else {
            self.load_elf(data)
        }
    }
}

/// Load Intel HEX records into AVR flash. Returns total data bytes loaded.
fn load_ihex(sys: &mut Atmega328pSystem, data: &[u8]) -> Result<usize, String> {
    let text =
        std::str::from_utf8(data).map_err(|e| format!("HEX file is not valid UTF-8: {}", e))?;
    let reader = ihex::Reader::new(text);
    let mut base_addr: u32 = 0;
    let mut bytes_loaded = 0;

    for result in reader {
        let record = result.map_err(|e| format!("HEX parse error: {}", e))?;
        match record {
            ihex::Record::Data { offset, value } => {
                let addr = base_addr + offset as u32;
                bytes_loaded += value.len();
                sys.load_flash(addr as usize, &value);
            }
            ihex::Record::ExtendedLinearAddress(upper) => {
                base_addr = (upper as u32) << 16;
            }
            ihex::Record::ExtendedSegmentAddress(segment) => {
                base_addr = (segment as u32) << 4;
            }
            ihex::Record::EndOfFile => break,
            _ => {}
        }
    }
    sys.cpu.pc = 0;
    Ok(bytes_loaded)
}

impl BoardControl for ArduinoUnoSystem {
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        if index == 0 {
            self.system.push_uart_rx(byte);
        }
    }

    fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> UartRxAccept {
        if index == 0 {
            self.system.push_uart_rx_timed(byte)
        } else {
            UartRxAccept::UnknownPort
        }
    }

    /// ATmega328P has a single USART, so only port 0 is addressable; a
    /// request for any other index is a no-op rather than a silent
    /// mis-application to USART0.
    fn set_uart_rx_baud_override(&mut self, index: u8, baud: Option<u32>) {
        if index == 0 {
            self.system.set_uart_rx_baud_override(baud);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UCSR0B (0xC1) bit 4 = RXEN0.
    fn enable_rx(sys: &mut ArduinoUnoSystem) {
        sys.system.usart0.io_write(0xC1, 1 << 4);
    }

    #[test]
    fn paced_rx_reports_why_a_cold_boot_paste_is_refused() {
        // [WF-E follow-up] Both refusals must be distinguishable, so the
        // host can tell "firmware has not enabled the receiver" from
        // "firmware has not programmed the baud generator".
        let mut sys = ArduinoUnoSystem::new();
        assert_eq!(
            sys.push_uart_rx_paced(0, b'A'),
            UartRxAccept::ReceiverDisabled
        );
        enable_rx(&mut sys);
        assert_eq!(
            sys.push_uart_rx_paced(0, b'A'),
            UartRxAccept::BaudUnconfigured
        );
        // UBRR0L = 103 → 9600 baud @ 16 MHz.
        sys.system.usart0.io_write(0xC4, 103);
        assert!(sys.push_uart_rx_paced(0, b'A').is_accepted());
        // Single-USART part: any other port is unknown, not USART0.
        assert_eq!(sys.push_uart_rx_paced(1, b'A'), UartRxAccept::UnknownPort);
    }

    #[test]
    fn baud_override_is_honoured_and_scoped_to_port_0() {
        // The AVR has a paced RX model, so the override must actually pin
        // the cadence rather than being silently ignored by the trait
        // default — including as the escape hatch for a firmware that has
        // not (yet) programmed UBRR0.
        let mut sys = ArduinoUnoSystem::new();
        enable_rx(&mut sys);
        sys.set_uart_rx_baud_override(0, Some(9600));
        assert_eq!(sys.system.usart0.rx_baud_override(), Some(9600));
        assert!(
            sys.push_uart_rx_paced(0, b'A').is_accepted(),
            "an override supplies the missing line rate"
        );
        assert_eq!(sys.system.usart0.rx_frame_cycles(), 16_000_000 * 10 / 9600);

        // A non-existent port must not be redirected onto USART0.
        sys.set_uart_rx_baud_override(1, Some(115_200));
        assert_eq!(sys.system.usart0.rx_baud_override(), Some(9600));

        sys.set_uart_rx_baud_override(0, None);
        assert_eq!(sys.system.usart0.rx_baud_override(), None);
    }

    #[test]
    fn rtt_capability_is_none_for_a_non_rtt_board() {
        // UI-4.5 (c): the AVR board has no RTT at all, so the single
        // capability method must stay `None` (the trait default). This is
        // the negative half of the "both-or-neither" invariant — the
        // positive half lives in the RP2040 / RP2350 board crates.
        let mut sys = ArduinoUnoSystem::new();
        assert!(sys.rtt_capability().is_none());

        // Also through a trait object, which is how the CLI / web bridge
        // hold boards.
        let board: &mut dyn BoardSystem = &mut sys;
        assert!(board.rtt_capability().is_none());
    }

    #[test]
    fn new_system() {
        let sys = ArduinoUnoSystem::new();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), Tick(0));
        assert!(!sys.led_on());
        assert_eq!(sys.sys_clk_hz(), 16_000_000);
    }

    #[test]
    fn led_on_when_pb5_output_high() {
        let mut sys = ArduinoUnoSystem::new();
        // LDI R16, 0x20 (bit 5) → 0xE200 ... let me compute:
        // LDI: 1110_KKKK_dddd_KKKK, d=0 (R16), K=0x20
        // K=0x20: K[7:4]=0010, K[3:0]=0000
        // 1110_0010_0000_0000 = 0xE200
        sys.soc_mut().load_flash(0, &0xE200u16.to_le_bytes()); // LDI R16, 0x20

        // OUT DDRB(0x04), R16: 1011_1_00_1_0000_0100 = 0xB904
        sys.soc_mut().load_flash(2, &0xB904u16.to_le_bytes()); // OUT DDRB, R16

        // OUT PORTB(0x05), R16: A=0x05 → A[5:4]=00, A[3:0]=0101
        // 1011_1_00_1_0000_0101 = 0xB905
        sys.soc_mut().load_flash(4, &0xB905u16.to_le_bytes()); // OUT PORTB, R16

        // RJMP -1 (loop)
        sys.soc_mut().load_flash(6, &0xCFFFu16.to_le_bytes());

        for _ in 0..3 {
            sys.step_one();
        }

        assert!(sys.led_on());
        assert_eq!(sys.led_states(), LedStates::Single { on: true });
    }

    #[test]
    fn uart_tx_via_board_system() {
        let mut sys = ArduinoUnoSystem::new();
        // Enable TXEN0 and send 'A' via STS
        sys.soc_mut().load_flash(0, &0xE008u16.to_le_bytes()); // LDI R16, 0x08
        sys.soc_mut().load_flash(2, &0x9300u16.to_le_bytes()); // STS word1
        sys.soc_mut().load_flash(4, &0x00C1u16.to_le_bytes()); // STS 0xC1 (UCSR0B)
        sys.soc_mut().load_flash(6, &0xE410u16.to_le_bytes()); // LDI R16, 0x41 ('A')
        // Wait, 0x41: K=0100_0001, K[7:4]=0100, K[3:0]=0001
        // 1110_0100_0000_0001 = 0xE401
        sys.soc_mut().load_flash(6, &0xE401u16.to_le_bytes()); // LDI R16, 0x41 ('A')
        sys.soc_mut().load_flash(8, &0x9300u16.to_le_bytes()); // STS word1
        sys.soc_mut().load_flash(10, &0x00C6u16.to_le_bytes()); // STS 0xC6 (UDR0)

        for _ in 0..4 {
            sys.step_one();
        }

        let tx = sys.drain_uart_tx(0);
        assert_eq!(tx, b"A");
    }

    // UI-3: BoardSystem default impls of dma_snapshot_json / pio_snapshot_json
    // return "{}" for non-RP2350 boards (AVR has no DMA / PIO surface).
    #[test]
    fn dma_pio_snapshot_json_defaults_to_empty_object_on_avr() {
        let sys = ArduinoUnoSystem::new();
        assert_eq!(sys.dma_snapshot_json(), "{}");
        assert_eq!(sys.pio_snapshot_json(), "{}");
    }

    // ---- UI-5: integrated debug snapshot envelope ----

    #[test]
    fn snapshot_all_json_reports_arduino_uno_board_with_avr_cpu() {
        let sys = ArduinoUnoSystem::new();
        let json = sys.snapshot_all_json();
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid envelope JSON");

        assert_eq!(v["board"].as_str(), Some("arduino-uno"));
        assert_eq!(v["schema_version"].as_u64(), Some(1));
        assert_eq!(v["tick"].as_u64(), Some(0));
        // AVR has no DMA / PIO — sections stay at the trait default `{}`.
        assert_eq!(v["dma"], serde_json::json!({}));
        assert_eq!(v["pio"], serde_json::json!({}));
        // Capabilities also default to `{}` (no advertised counts).
        assert_eq!(v["capabilities"], serde_json::json!({}));
        // CPU section: AVR arch_name + at least the r0..r31 GPR set.
        let arch = v["cpu"]["arch_name"].as_str().unwrap();
        assert!(arch.contains("AVR"), "expected AVR arch_name, got {arch:?}");
        let regs = v["cpu"]["registers"].as_array().unwrap();
        assert!(
            !regs.is_empty(),
            "AVR must expose at least r0..r31 through snapshot_all_json"
        );
        let names: Vec<&str> = regs.iter().map(|e| e["name"].as_str().unwrap()).collect();
        assert!(names.iter().any(|n| n.eq_ignore_ascii_case("r0")));
        // AVR GPRs are 8-bit; the envelope must preserve the width.
        let r0 = regs
            .iter()
            .find(|e| e["name"].as_str().unwrap().eq_ignore_ascii_case("r0"))
            .expect("r0 entry");
        assert_eq!(r0["bit_width"].as_u64(), Some(8));
    }
}
