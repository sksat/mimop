//! ST Nucleo-F411RE board profile for the mimop STM32F411 emulator.
//!
//! Fixed wiring (UM1724): LD2 on PA5 (active high), B1 on PC13 (active low,
//! external pull-up), and the ST-LINK VCP on USART2 PA2 (TX) / PA3 (RX)
//! through the default solder bridges. `drain_uart_tx(0)` returns only the
//! frames that reached PA2 through its AF7 routing.
//!
//! GPIO snapshots use MCU pin numbering: PA0–15 = 0–15, PB = 16–31,
//! PC = 32–47, PD = 48–63. Ports E and H do not fit the `u64` snapshot and
//! are left out of the board input and signal APIs.
mod devices;
pub mod state;
use mimop_core::bus_device::{BusDeviceInfo, BusDeviceSpec};
use mimop_peripheral_ip::bus_wiring::PinWiring;

use mimop_core::assert_dsl::MemWidth;
use mimop_core::board::{
    BoardControl, BoardSystem, FaultPolicy, GpioSnapshot, LedStates, LoadResult, UartRxAccept,
};
use mimop_core::board_io::{
    BoardInput, BoardSignals, GpioDrive, InputCapabilities, InputError, UartLineConfig, UartParity,
};
use mimop_core::rtt_poller::{RttCapability, RttMemory, RttScanRange};
use mimop_core::time::Tick;
use mimop_stm32f411::chip::{F4Chip, Stm32f411};
use mimop_stm32f411::gpio::{PortId, reg as gpio_reg};
use mimop_stm32f411::usart::{UsartId, bit as usart_bit, reg as usart_reg};
use mimop_stm32f411::{
    i2c::{I2cDeviceModel, I2cId, I2cPort},
    spi::{SpiDeviceModel, SpiId, SpiPort},
    system::Stm32f4System,
};

const LED_PIN: u8 = 5;
const BUTTON_PIN: u8 = 32 + 13;
const PORTS: [PortId; 4] = [PortId::A, PortId::B, PortId::C, PortId::D];

/// Board identity and state schema are independent of the bare SoC.
pub trait NucleoProfile {
    type Chip: F4Chip;
    const ID: &'static str;
    const SCHEMA_VERSION: u32;
}

/// Nucleo-F411RE identity and saved-state schema.
pub struct NucleoF411re;
impl NucleoProfile for NucleoF411re {
    type Chip = Stm32f411;
    const ID: &'static str = "nucleo-f411re";
    const SCHEMA_VERSION: u32 = 10;
}

pub type NucleoF411reSystem = Nucleo64F4<NucleoF411re>;

const HSE_HZ: u32 = 8_000_000;

/// Board wrapper. GPIO snapshots expose only ports A–D (64 MCU pins).
/// UM1724 Rev 17 §7.9.1: MB1136 C-02 and later route the 8 MHz ST-LINK MCO to OSC_IN.
pub struct Nucleo64F4<B: NucleoProfile> {
    system: Stm32f4System<B::Chip>,
    devices: Vec<(BusDeviceSpec, u8)>,
    host_drive: GpioDrive,
    host_adc: [Option<u32>; 16],
    button_pressed: bool,
    next_rx_start: u64,
    firmware_fingerprint: Option<[u8; 32]>,
}

impl<B: NucleoProfile> Nucleo64F4<B> {
    /// Instance connection without AF checks. GPIO chip select is active low.
    pub fn attach_spi_device(
        &mut self,
        id: SpiId,
        model: SpiDeviceModel,
        cs: Option<(PortId, usize)>,
    ) -> usize {
        self.system.attach_spi_device(id, model, cs)
    }
    pub fn spi_port(&self, id: SpiId) -> &SpiPort {
        self.system.spi_port(id)
    }
    /// Instance connection without AF checks.
    pub fn attach_i2c_device(&mut self, id: I2cId, model: I2cDeviceModel) -> usize {
        self.system.attach_i2c_device(id, model)
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        self.system.i2c_port(id)
    }

    const RTT_RANGE: RttScanRange = RttScanRange {
        sram_base: mimop_stm32f411::memory_map::SRAM_BASE,
        sram_size: B::Chip::SRAM_SIZE,
    };

    /// SHA-256 of the exact firmware image bytes passed to the loader.
    pub fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        self.firmware_fingerprint
    }

    /// Record the firmware image provenance used in a saved-state header.
    pub fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        self.firmware_fingerprint = fingerprint;
    }

    /// Construct a reset board with released B1 pulled high.
    pub fn new() -> Self {
        Self::with_st_link_mco(true)
    }

    /// Connect the 8 MHz ST-LINK clock to OSC_IN. Restoring a state adopts its wiring.
    pub fn with_st_link_mco(enabled: bool) -> Self {
        let mut board = Self {
            system: Stm32f4System::new(enabled.then_some(HSE_HZ)),
            devices: Vec::new(),
            host_drive: GpioDrive::default(),
            host_adc: [None; 16],
            button_pressed: false,
            next_rx_start: 0,
            firmware_fingerprint: None,
        };
        board.apply_inputs();
        board
    }
    /// Connect an external full-speed receptacle to the Morpho headers.
    pub fn wire_usb_pa11_pa12(&mut self) {
        self.system.bus_mut().wire_usb_pa11_pa12();
    }
    /// Inspect the underlying STM32F4 machine.
    pub fn soc(&self) -> &Stm32f4System<B::Chip> {
        &self.system
    }
    /// Modify the underlying STM32F4 machine for setup and diagnostics.
    pub fn soc_mut(&mut self) -> &mut Stm32f4System<B::Chip> {
        &mut self.system
    }
    fn apply_inputs(&mut self) {
        for (channel, volts) in self.host_adc.iter().enumerate() {
            self.system
                .bus_mut()
                .set_analog_input(channel as u8, *volts);
        }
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
    pub fn snapshot(&self) -> mimop_stm32f411::snapshot::Stm32f4Snapshot<B::Chip> {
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
impl<B: NucleoProfile> Default for Nucleo64F4<B> {
    fn default() -> Self {
        Self::new()
    }
}

impl<B: NucleoProfile> BoardSystem for Nucleo64F4<B> {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        let policy = self.system.fault_policy();
        let mmio_policy = self.system.mmio_policy();
        let op_limit_policy = self.system.op_limit_policy();
        self.devices.clear();
        self.system.set_fault_policy(policy);
        self.system.set_mmio_policy(mmio_policy);
        self.system.set_op_limit_policy(op_limit_policy);
        self.next_rx_start = 0;
        let loaded = self.system.load_elf(data).map_err(|e| e.to_string())?;
        self.firmware_fingerprint = Some(mimop_core::state::firmware_fingerprint(data));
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

    fn step_one_observed(
        &mut self,
        obs: &mut dyn mimop_core::exec_observe::ExecObserver,
    ) -> Result<bool, String> {
        Ok(self.system.step_one_observed(obs))
    }
    fn stops_at_clock_changes(&self) -> bool {
        true
    }
    fn run_until_clock_change(&mut self, limit: Tick) {
        let hz = self.sys_clk_hz();
        while self.current_tick() < limit && self.sys_clk_hz() == hz && self.step_one() {}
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
        B::ID
    }
    fn cpu_registers(&self) -> Box<dyn mimop_core::board::Registers> {
        Box::new(self.system.cpu().reg.clone())
    }
    fn read_memory(&self, addr: u64, width: MemWidth) -> Option<u64> {
        self.system
            .peek(u32::try_from(addr).ok()?, width.byte_count() as usize)
            .map(u64::from)
    }
    fn fault_policy(&self) -> Option<FaultPolicy> {
        Some(self.system.fault_policy())
    }
    fn set_fault_policy(&mut self, policy: FaultPolicy) -> Result<(), String> {
        self.system.set_fault_policy(policy);
        Ok(())
    }
    fn set_mmio_policy(&mut self, policy: mimop_core::board::MmioPolicy) -> Result<(), String> {
        self.system.set_mmio_policy(policy);
        Ok(())
    }
    fn mmio_policy(&self) -> Option<mimop_core::board::MmioPolicy> {
        Some(self.system.mmio_policy())
    }
    fn set_op_limit_policy(
        &mut self,
        policy: mimop_core::board::OpLimitPolicy,
    ) -> Result<(), String> {
        self.system.set_op_limit_policy(policy);
        Ok(())
    }
    fn op_limit_policy(&self) -> Option<mimop_core::board::OpLimitPolicy> {
        Some(self.system.op_limit_policy())
    }
    fn op_limit_warnings(&self) -> Vec<String> {
        self.system.op_limit_warnings()
    }
    fn lenient_mmio_warning_count(&self) -> usize {
        self.system.lenient_mmio_warning_count()
    }

    fn lenient_mmio_warnings_from(&self, start: usize) -> Vec<String> {
        self.system.lenient_mmio_warnings_from(start)
    }

    fn lenient_mmio_warnings(&self) -> Vec<String> {
        self.system.lenient_mmio_warnings()
    }
    fn rtt_capability(&mut self) -> Option<RttCapability<'_>> {
        Some(RttCapability {
            scan_range: Self::RTT_RANGE,
            memory: self,
        })
    }
}
impl<B: NucleoProfile> RttMemory for Nucleo64F4<B> {
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        let range = Self::RTT_RANGE;
        let Some(offset) = addr.checked_sub(range.sram_base) else {
            return 0;
        };
        let count = buf
            .len()
            .min(range.sram_size.saturating_sub(offset) as usize);
        for (index, byte) in buf[..count].iter_mut().enumerate() {
            *byte = self.system.peek(addr + index as u32, 1).unwrap() as u8;
        }
        count
    }
    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
        let range = Self::RTT_RANGE;
        let Some(offset) = addr.checked_sub(range.sram_base) else {
            return 0;
        };
        let count = data
            .len()
            .min(range.sram_size.saturating_sub(offset) as usize);
        if count != 0 {
            self.system
                .bus_mut()
                .load_sram(offset as usize, &data[..count]);
        }
        count
    }
}
impl<B: NucleoProfile> BoardControl for Nucleo64F4<B> {
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        if index == 0 {
            self.system.inject_rx_on_pin(PortId::A, 3, u16::from(byte));
        }
    }
    fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> UartRxAccept {
        self.push_uart_rx_paced_with_error(index, byte, None)
    }
    fn push_uart_rx_paced_error(
        &mut self,
        index: u8,
        byte: u8,
        error: mimop_core::fault::UartLineError,
    ) -> UartRxAccept {
        self.push_uart_rx_paced_with_error(index, byte, Some(error))
    }
}
impl<B: NucleoProfile> Nucleo64F4<B> {
    fn push_uart_rx_paced_with_error(
        &mut self,
        index: u8,
        byte: u8,
        error: Option<mimop_core::fault::UartLineError>,
    ) -> UartRxAccept {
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
        let accepted = match error {
            Some(error) => {
                self.system
                    .push_rx_error_on_pin(PortId::A, 3, u16::from(byte), error, Tick(start))
            }
            None => self
                .system
                .push_rx_on_pin(PortId::A, 3, u16::from(byte), Tick(start)),
        };
        if accepted {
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
impl<B: NucleoProfile> BoardInput for Nucleo64F4<B> {
    fn usb(&mut self) -> Option<&mut dyn mimop_core::usb::UsbHost> {
        self.system.bus_mut().usb_connector()
    }
    fn bus_device_support(&self) -> bool {
        true
    }
    fn attach_bus_device(&mut self, spec: &BusDeviceSpec) -> Result<usize, InputError> {
        self.attach_wired(spec).map_err(InputError::InvalidArgument)
    }
    fn bus_devices(&self) -> Vec<BusDeviceInfo> {
        self.wired_info()
    }
    fn fault_capabilities(&self) -> mimop_core::fault::FaultCapabilities {
        use mimop_core::fault::UartLineError::{Break, Framing, Noise, Parity};
        mimop_core::fault::FaultCapabilities {
            registers: vec![(0, mimop_core::fault::arm_register_names())],
            flash: vec![mimop_core::fault::MemRegion {
                name: "FLASH".into(),
                base: 0x0800_0000,
                len: 512 * 1024,
            }],
            sram: vec![mimop_core::fault::MemRegion {
                name: "SRAM".into(),
                base: Stm32f4System::<B::Chip>::SRAM_FAULT_BASE,
                len: Stm32f4System::<B::Chip>::SRAM_FAULT_LEN,
            }],
            uart_rx_errors: vec![(0, vec![Framing, Parity, Break, Noise])],
            watchdog_reset: true,
            dma_channels: 0,
        }
    }
    fn inject_fault(
        &mut self,
        fault: &mimop_core::fault::Fault,
    ) -> Result<(), mimop_core::board_io::InputError> {
        match fault {
            mimop_core::fault::Fault::WatchdogReset => {
                self.system
                    .inject_watchdog_reset()
                    .map_err(InputError::InvalidArgument)?;
                self.apply_inputs();
                Ok(())
            }
            mimop_core::fault::Fault::RegXor { core, reg, xor } => {
                self.system.inject_reg_xor(*core, reg, *xor)
            }
            mimop_core::fault::Fault::FlashXor { addr, xor } => {
                self.system.inject_flash_xor(*addr, *xor)
            }
            mimop_core::fault::Fault::SramXor { addr, xor } => {
                self.system.inject_sram_xor(*addr, *xor)
            }
            _ => Err(mimop_core::board_io::InputError::Unsupported(
                fault.kind_name().into(),
            )),
        }
    }

    fn input_capabilities(&self) -> InputCapabilities {
        InputCapabilities {
            gpio_drive_mask: u64::MAX,
            buttons: vec!["B1".into()],
            adc_channels: 0xffff,
            paced_uart_ports: 1,
            ethernet: false,
            usb: false,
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
    fn button_gpio_mask(&self) -> u64 {
        1 << BUTTON_PIN
    }
    fn set_button(&mut self, name: &str, pressed: bool) -> Result<(), InputError> {
        if !name.eq_ignore_ascii_case("B1") && !name.eq_ignore_ascii_case("user") {
            return Err(InputError::InvalidArgument(format!("button {name}")));
        }
        self.button_pressed = pressed;
        self.apply_inputs();
        Ok(())
    }
    fn set_adc_voltage(&mut self, channel: u8, volts: f64) -> Result<(), InputError> {
        if channel >= 16 || !volts.is_finite() {
            return Err(InputError::InvalidArgument(format!(
                "ADC {channel} voltage {volts}"
            )));
        }
        let mv = (volts.clamp(0.0, 3.3) * 1000.0 + 0.5) as u32;
        self.host_adc[channel as usize] = Some(mv);
        self.system.bus_mut().set_analog_input(channel, Some(mv));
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
impl<B: NucleoProfile> BoardSignals for Nucleo64F4<B> {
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
    fn host_adc_millivolts(&self, channel: u8) -> Option<u32> {
        self.host_adc.get(channel as usize).copied().flatten()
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
            "A0" => return Some(0),
            "A1" => return Some(1),
            "A2" => return Some(4),
            "A3" => return Some(16),
            "A4" => return Some(33),
            "A5" => return Some(32),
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

#[cfg(test)]
mod rtt_tests {
    use super::*;

    #[test]
    fn rtt_capability_round_trips_entire_f411_sram_window() {
        let mut board = NucleoF411reSystem::new();
        let cap = board.rtt_capability().unwrap();
        assert_eq!(cap.scan_range, RttScanRange::stm32f411re());
        for addr in [0x2000_0000, 0x2001_fff8] {
            assert_eq!(cap.memory.write_memory(addr, b"defmt-cb"), 8);
            let mut out = [0; 8];
            assert_eq!(cap.memory.read_memory(addr, &mut out), 8);
            assert_eq!(&out, b"defmt-cb");
        }
        let mut out = [0; 8];
        assert_eq!(cap.memory.read_memory(0x1fff_ffff, &mut out), 0);
        assert_eq!(cap.memory.write_memory(0x2002_0000, b"x"), 0);
    }

    #[test]
    fn rtt_capability_is_available_via_board_trait_object() {
        let mut board: Box<dyn BoardSystem> = Box::new(NucleoF411reSystem::new());
        assert_eq!(
            board.rtt_capability().unwrap().scan_range,
            RttScanRange::stm32f411re()
        );
    }
}

#[cfg(test)]
mod mmio_tests {
    use super::*;
    use mimop_core::board::MmioPolicy;

    #[test]
    fn board_forwards_mmio_policy_and_warning_records() {
        let mut board = NucleoF411reSystem::new();
        assert_eq!(board.mmio_policy(), Some(MmioPolicy::Strict));
        board.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        assert_eq!(board.mmio_policy(), Some(MmioPolicy::Lenient));

        board
            .soc_mut()
            .cpu_write32(0x4000_2800, 0xcafe_babe)
            .unwrap();
        assert_eq!(board.soc_mut().cpu_read32(0x4000_2800), Ok(0xcafe_babe));
        assert!(board.lenient_mmio_warnings().is_empty());
    }
}
