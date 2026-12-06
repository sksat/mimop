//! ST Nucleo-F411RE board profile for the essiun STM32F411 emulator.
//!
//! Fixed wiring (UM1724): LD2 on PA5 (active high), B1 on PC13 (active low,
//! external pull-up), and the ST-LINK VCP on USART2 PA2 (TX) / PA3 (RX)
//! through the default solder bridges. `drain_uart_tx(0)` returns only the
//! frames that reached PA2 through its AF7 routing.
//!
//! GPIO snapshots use MCU pin numbering: PA0–15 = 0–15, PB = 16–31,
//! PC = 32–47, PD = 48–63. Ports E and H do not fit the `u64` snapshot and
//! are left out of the board input and signal APIs.
use essiun_core::assert_dsl::MemWidth;
use essiun_core::board::{
    BoardControl, BoardSystem, FaultPolicy, GpioSnapshot, LedStates, LoadResult, UartRxAccept,
};
use essiun_core::board_io::{
    BoardInput, BoardSignals, GpioDrive, InputCapabilities, InputError, UartLineConfig, UartParity,
};
use essiun_core::time::Tick;
use essiun_stm32f411::gpio::{PortId, reg as gpio_reg};
use essiun_stm32f411::system::Stm32f411System;
use essiun_stm32f411::usart::{UsartId, bit as usart_bit, reg as usart_reg};

const LED_PIN: u8 = 5;
const BUTTON_PIN: u8 = 32 + 13;
const PORTS: [PortId; 4] = [PortId::A, PortId::B, PortId::C, PortId::D];

/// Board wrapper. GPIO snapshots expose only ports A–D (64 MCU pins).
/// HSE is absent: UM1724 §6.7.1 makes ST-LINK MCO depend on board revision
/// and solder bridges, so the model does not assume an external oscillator.
pub struct NucleoF411reSystem {
    system: Stm32f411System,
    host_drive: GpioDrive,
    button_pressed: bool,
    next_rx_start: u64,
}

impl NucleoF411reSystem {
    /// Construct a reset board with released B1 pulled high.
    pub fn new() -> Self {
        let mut board = Self {
            system: Stm32f411System::new(None),
            host_drive: GpioDrive::default(),
            button_pressed: false,
            next_rx_start: 0,
        };
        board.apply_inputs();
        board
    }
    /// Inspect the underlying F411 machine.
    pub fn soc(&self) -> &Stm32f411System {
        &self.system
    }
    /// Modify the underlying F411 machine for setup and diagnostics.
    pub fn soc_mut(&mut self) -> &mut Stm32f411System {
        &mut self.system
    }
    fn apply_inputs(&mut self) {
        for (port_index, port) in PORTS.into_iter().enumerate() {
            for pin in 0..16 {
                let linear = port_index * 16 + pin;
                let bit = 1u64 << linear;
                let level = if linear == usize::from(BUTTON_PIN) && self.button_pressed {
                    Some(false)
                } else if self.host_drive.drive & bit != 0 {
                    Some(self.host_drive.level & bit != 0)
                } else if linear == usize::from(BUTTON_PIN) {
                    Some(true)
                } else {
                    None
                };
                self.system
                    .bus_mut()
                    .gpio_mut(port)
                    .set_external(pin, level);
            }
        }
    }
    /// Capture a side-effect-free SoC state view.
    pub fn snapshot(&self) -> essiun_stm32f411::snapshot::Stm32f411Snapshot {
        self.system.snapshot()
    }
    /// LD2 is active high on PA5 (UM1724).
    pub fn led_on(&self) -> bool {
        let gpio = self.system.bus().gpio(PortId::A);
        (gpio.config(gpio_reg::MODER) >> (LED_PIN * 2)) & 3 == 1
            && gpio.pad_levels() & (1 << LED_PIN) != 0
    }
    fn uart_config(&self) -> Option<UartLineConfig> {
        let u = self.system.bus().usart(UsartId::Two);
        let cr1 = u.config(usart_reg::CR1)?;
        let cr2 = u.config(usart_reg::CR2)?;
        let brr = u.config(usart_reg::BRR)?;
        let divider = self.system.bus().rcc().clocks().apb1_div;
        let bit = if cr1 & usart_bit::CR1_OVER8 != 0 {
            ((brr >> 4) << 3) | (brr & 7)
        } else {
            brr & 0xffff
        };
        if bit == 0 {
            return None;
        }
        let stop_bits = match (cr2 >> 12) & 3 {
            0 => 1,
            2 => 2,
            _ => return None, // The shared line descriptor has no half-stop representation.
        };
        Some(UartLineConfig {
            bit_ticks_num: u64::from(bit) * u64::from(divider),
            bit_ticks_den: 1,
            // RM0383 §19.6.4: CR1.M selects the word length including the parity bit.
            data_bits: if cr1 & usart_bit::CR1_M != 0 { 9 } else { 8 }
                - u8::from(cr1 & (1 << 10) != 0),
            parity: if cr1 & (1 << 10) == 0 {
                UartParity::None
            } else if cr1 & (1 << 9) != 0 {
                UartParity::Odd
            } else {
                UartParity::Even
            },
            stop_bits,
        })
    }
}
impl Default for NucleoF411reSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl BoardSystem for NucleoF411reSystem {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        self.system = Stm32f411System::new(None);
        self.next_rx_start = 0;
        let loaded = self.system.load_elf(data).map_err(|e| e.to_string())?;
        self.apply_inputs();
        Ok(LoadResult {
            segments_loaded: loaded.segments_loaded,
            bytes_loaded: loaded.bytes_loaded,
            entry_point: loaded.entry,
        })
    }
    fn step_one(&mut self) -> bool {
        self.system.step_one()
    }
    fn run_until(&mut self, limit: Tick) {
        self.system.run_until(limit);
    }
    fn is_halted(&self) -> bool {
        self.system.is_halted()
    }
    fn halt_reason(&self) -> Option<&str> {
        self.system.halt_reason()
    }
    fn current_tick(&self) -> Tick {
        self.system.current_tick()
    }
    /// Current HCLK, which changes if firmware switches RCC clocks.
    fn sys_clk_hz(&self) -> u64 {
        u64::from(self.system.sys_clk_hz())
    }
    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        if index != 0 {
            return Vec::new();
        }
        self.system
            .bus_mut()
            .take_tx_on_pin(PortId::A, 2)
            .into_iter()
            .filter_map(|frame| u8::try_from(frame.data).ok())
            .collect()
    }
    fn led_states(&self) -> LedStates {
        LedStates::Single { on: self.led_on() }
    }
    fn gpio_output_state(&self) -> GpioSnapshot {
        let mut output = 0u64;
        let mut output_enable = 0u64;
        for (index, port) in PORTS.into_iter().enumerate() {
            let gpio = self.system.bus().gpio(port);
            let moder = gpio.config(gpio_reg::MODER);
            let odr = gpio.config(gpio_reg::ODR);
            for pin in 0..16 {
                if (moder >> (pin * 2)) & 3 == 1 {
                    let bit = 1u64 << (index * 16 + pin);
                    output_enable |= bit;
                    if odr & (1 << pin) != 0 {
                        output |= bit;
                    }
                }
            }
        }
        GpioSnapshot {
            output,
            output_enable,
            pin_count: 64,
        }
    }
    fn debug_summary(&self) -> String {
        format!(
            "{:?} PC={:#010x} tick={} halt={:?}",
            self.system.cpu().reg,
            self.system.cpu().pc(),
            self.system.current_tick().0,
            self.system.halt_reason()
        )
    }
    fn profile_json(&self) -> String {
        format!(
            "{{\"instructions\":{}}}",
            self.system.executed_instructions()
        )
    }
    fn board_name(&self) -> &'static str {
        "nucleo-f411re"
    }
    fn cpu_registers(&self) -> Box<dyn essiun_core::board::Registers> {
        Box::new(self.system.cpu().reg.clone())
    }
    fn read_memory(&self, addr: u64, width: MemWidth) -> Option<u64> {
        self.system
            .peek(u32::try_from(addr).ok()?, width.byte_count() as usize)
            .map(u64::from)
    }
    fn fault_policy(&self) -> Option<FaultPolicy> {
        Some(FaultPolicy::HaltBeforeDelivery)
    }
    fn set_fault_policy(&mut self, policy: FaultPolicy) -> Result<(), String> {
        if policy == FaultPolicy::HaltBeforeDelivery {
            Ok(())
        } else {
            Err("STM32F411 fault delivery is not implemented yet".into())
        }
    }
}
impl BoardControl for NucleoF411reSystem {
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        if index == 0 {
            let at = self.system.current_tick();
            self.system
                .bus_mut()
                .inject_rx_on_pin(PortId::A, 3, u16::from(byte), at);
        }
    }
    fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> UartRxAccept {
        if index != 0 {
            return UartRxAccept::UnknownPort;
        }
        let gpio = self.system.bus().gpio(PortId::A);
        let pa3_routed = (gpio.config(gpio_reg::MODER) >> 6) & 3 == 2
            && (gpio.config(gpio_reg::AFRL) >> 12) & 15 == 7;
        if !pa3_routed || !self.system.bus().usart(UsartId::Two).rx_enabled() {
            return UartRxAccept::ReceiverDisabled;
        }
        let Some(duration) = self.system.bus().usart(UsartId::Two).frame_ticks() else {
            return UartRxAccept::BaudUnconfigured;
        };
        let now = self.system.current_tick().0;
        let start = now.max(self.next_rx_start);
        if self
            .system
            .bus_mut()
            .push_rx_on_pin(PortId::A, 3, u16::from(byte), Tick(start))
        {
            self.next_rx_start = start.saturating_add(duration);
            UartRxAccept::Accepted {
                due_tick: Some(self.next_rx_start),
            }
        } else {
            UartRxAccept::QueueFull {
                retry_tick: self.next_rx_start,
            }
        }
    }
}
impl BoardInput for NucleoF411reSystem {
    fn input_capabilities(&self) -> InputCapabilities {
        InputCapabilities {
            gpio_drive_mask: u64::MAX,
            buttons: vec!["B1".into()],
            adc_channels: 0,
            paced_uart_ports: 1,
            reset: true,
        }
    }
    fn drive_gpio(&mut self, pin: u8, level: Option<bool>) -> Result<(), InputError> {
        if pin >= 64 {
            return Err(InputError::InvalidArgument(format!("GPIO {pin}")));
        }
        let bit = 1u64 << pin;
        match level {
            Some(high) => {
                self.host_drive.drive |= bit;
                if high {
                    self.host_drive.level |= bit;
                } else {
                    self.host_drive.level &= !bit;
                }
            }
            None => {
                self.host_drive.drive &= !bit;
                self.host_drive.level &= !bit;
            }
        }
        self.apply_inputs();
        Ok(())
    }
    fn set_button(&mut self, name: &str, pressed: bool) -> Result<(), InputError> {
        if !name.eq_ignore_ascii_case("B1") && !name.eq_ignore_ascii_case("user") {
            return Err(InputError::InvalidArgument(format!("button {name}")));
        }
        self.button_pressed = pressed;
        self.apply_inputs();
        Ok(())
    }
    fn reset(&mut self) -> Result<(), InputError> {
        // The SoC keeps the queued wire input and virtual time across a
        // reset, so the paced-RX cursor must keep following that queue.
        self.system.reset().map_err(InputError::InvalidArgument)?;
        self.apply_inputs();
        Ok(())
    }
}
impl BoardSignals for NucleoF411reSystem {
    fn gpio_pad_levels(&self) -> Option<u64> {
        Some(
            PORTS
                .into_iter()
                .enumerate()
                .fold(0u64, |mask, (index, port)| {
                    mask | (u64::from(self.system.bus().gpio(port).pad_levels()) << (index * 16))
                }),
        )
    }
    fn external_gpio_drive(&self) -> GpioDrive {
        self.host_drive
    }
    fn uart_tx_line_config(&self, port: u8) -> Option<UartLineConfig> {
        (port == 0).then(|| self.uart_config()).flatten()
    }
    fn uart_rx_line_config(&self, port: u8) -> Option<UartLineConfig> {
        (port == 0).then(|| self.uart_config()).flatten()
    }
    fn pin_by_name(&self, name: &str) -> Option<u8> {
        let n = name.trim().to_ascii_uppercase();
        match n.as_str() {
            "LD2" | "LED" => return Some(LED_PIN),
            "B1" | "USER" => return Some(BUTTON_PIN),
            "TX" | "VCP_TX" => return Some(2),
            "RX" | "VCP_RX" => return Some(3),
            _ => {}
        }
        let lower = name.trim().to_ascii_lowercase();
        let digits = lower
            .strip_prefix("gpio_")
            .or_else(|| lower.strip_prefix("gpio"))
            .unwrap_or(&lower);
        if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return digits.parse::<u8>().ok().filter(|pin| *pin < 64);
        }
        let port = n.as_bytes().get(1).copied()?;
        if !n.starts_with('P') {
            return None;
        }
        let base = match port {
            b'A' => 0,
            b'B' => 16,
            b'C' => 32,
            b'D' => 48,
            _ => return None,
        };
        let pin = n.get(2..)?.parse::<u8>().ok()?;
        (pin < 16).then_some(base + pin)
    }
    fn pin_label(&self, pin: u8) -> String {
        if pin < 64 {
            format!("P{}{}", (b'A' + pin / 16) as char, pin % 16)
        } else {
            format!("gpio{pin}")
        }
    }
}
