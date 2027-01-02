//! Shared Nucleo-64 wiring for STM32F4 boards.
//!
//! Fixed wiring (UM1724): LD2 on PA5 (active high), B1 on PC13 (active low,
//! external pull-up), and the ST-LINK VCP on USART2 PA2 (TX) / PA3 (RX)
//! through the default solder bridges. `drain_uart_tx(0)` returns only the
//! frames that reached PA2 through its AF7 routing.
//!
//! GPIO snapshots use MCU pin numbering: PA0–15 = 0–15, PB = 16–31,
//! PC = 32–47, PD = 48–63. Ports E and H do not fit the `u64` snapshot and
//! are left out of the board input and signal APIs.
mod components;
mod state;
use mimop::bus_component::{BusComponentInfo, BusComponentSpec};
use mimop::components::bus_wiring::PinWiring;

use crate::chip::F4Chip;
use crate::gpio::{PortId, reg as gpio_reg};
use crate::usart::{UsartId, bit as usart_bit, reg as usart_reg};
use crate::{
    i2c::{I2cComponent, I2cId, I2cPort},
    spi::{SpiComponent, SpiId, SpiPort},
    system::Stm32f4System,
};
use mimop::assert_dsl::MemWidth;
use mimop::board::{
    Board as BoardTrait, FaultPolicy, GpioSnapshot, LedStates, LoadResult, UartRxAccept,
};
use mimop::board_io::{
    BoardInput, BoardSignals, GpioDrive, InputCapabilities, InputError, UartLineConfig, UartParity,
};
use mimop::rtt_poller::{RttCapability, RttMemory, RttScanRange};
use mimop::time::Tick;

const UPPER: u64 = 0x0003_0000_0000_ffff;
const LOW_PORTS: &[(usize, PortId)] = &[
    (0, PortId::A),
    (1, PortId::B),
    (2, PortId::C),
    (3, PortId::D),
];
const HIGH_PORTS: &[(usize, PortId)] = &[(4, PortId::E), (7, PortId::H)];
fn port_at(index: usize) -> Option<PortId> {
    PORTS.get(index).copied().or_else(|| {
        HIGH_PORTS
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, p)| *p)
    })
}
const PORTS: [PortId; 4] = [PortId::A, PortId::B, PortId::C, PortId::D];

/// Board identity and state schema are independent of the bare SoC.
pub trait NucleoProfile: Sized {
    const LED_PIN: u8 = 5;
    const BUTTON_PIN: u8 = 45;
    fn connect(_board: &mut Nucleo64F4<Self>) {}
    type Chip: F4Chip;
    const SIGNALS: &'static [(&'static str, u8)] = &[];
    const ID: &'static str;
    const SCHEMA_VERSION: u32;
}

const HSE_HZ: u32 = 8_000_000;

/// Board wrapper. GPIO snapshots expose only ports A–D (64 MCU pins).
/// UM1724 Rev 17 §7.9.1: MB1136 C-02 and later route the 8 MHz ST-LINK MCO to OSC_IN.
pub struct Nucleo64F4<B: NucleoProfile> {
    system: Stm32f4System<B::Chip>,
    components: Vec<(BusComponentSpec, u8)>,
    host_drive: GpioDrive,
    upper_drive: GpioDrive,
    host_adc: [Option<u32>; 16],
    button_pressed: bool,
    next_rx_start: u64,
    firmware_fingerprint: Option<[u8; 32]>,
}

impl<B: NucleoProfile> Nucleo64F4<B> {
    /// Instance connection without AF checks. GPIO chip select is active low.
    pub fn attach_spi_component(
        &mut self,
        id: SpiId,
        model: SpiComponent,
        cs: Option<(PortId, usize)>,
    ) -> usize {
        self.system.attach_spi_component(id, model, cs)
    }
    pub fn spi_port(&self, id: SpiId) -> &SpiPort {
        self.system.spi_port(id)
    }
    /// Instance connection without AF checks.
    pub fn attach_i2c_component(&mut self, id: I2cId, model: I2cComponent) -> usize {
        self.system.attach_i2c_component(id, model)
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        self.system.i2c_port(id)
    }

    const RTT_RANGE: RttScanRange = RttScanRange {
        sram_base: crate::memory_map::SRAM_BASE,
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
            components: Vec::new(),
            host_drive: GpioDrive::default(),
            upper_drive: GpioDrive::default(),
            host_adc: [None; 16],
            button_pressed: false,
            next_rx_start: 0,
            firmware_fingerprint: None,
        };
        board.apply_inputs();
        B::connect(&mut board);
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
        for &(index, port) in HIGH_PORTS {
            for pin in 0..16 {
                let bit = 1u64 << ((index - 4) * 16 + pin);
                if UPPER & bit == 0 {
                    continue;
                }
                let level = (self.upper_drive.drive & bit != 0)
                    .then_some(self.upper_drive.level & bit != 0);
                self.system
                    .bus_mut()
                    .gpio_mut(port)
                    .set_external(pin, level);
            }
        }
        for (port_index, port) in PORTS.into_iter().enumerate() {
            for pin in 0..16 {
                let linear = port_index * 16 + pin;
                let bit = 1u64 << linear;
                let level = if linear == usize::from(B::BUTTON_PIN) && self.button_pressed {
                    Some(false)
                } else if self.host_drive.drive & bit != 0 {
                    Some(self.host_drive.level & bit != 0)
                } else if linear == usize::from(B::BUTTON_PIN) {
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
    pub fn snapshot(&self) -> crate::snapshot::Stm32f4Snapshot<B::Chip> {
        self.system.snapshot()
    }
    /// LD2 is active high on PA5 (UM1724).
    pub fn led_on(&self) -> bool {
        let gpio = self
            .system
            .bus()
            .gpio(port_at(usize::from(B::LED_PIN / 16)).expect("LED port"));
        (gpio.config(gpio_reg::MODER) >> ((B::LED_PIN % 16) * 2)) & 3 == 1
            && gpio.pad_levels() & (1 << (B::LED_PIN % 16)) != 0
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

impl<B: NucleoProfile> mimop::board::BoardDebug for Nucleo64F4<B> {
    fn profile(&self) -> mimop::board::Profile<'_> {
        mimop::board::Profile::Instructions(self.system.executed_instructions())
    }
    fn cpu_registers(&self) -> Box<dyn mimop::board::Registers> {
        Box::new(self.system.cpu().reg.clone())
    }
    fn read_memory(&self, addr: u64, width: MemWidth) -> Option<u64> {
        self.system
            .peek(u32::try_from(addr).ok()?, width.byte_count() as usize)
            .map(u64::from)
    }
}
impl<B: NucleoProfile> BoardTrait for Nucleo64F4<B> {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        let policy = self.system.fault_policy();
        let mmio_policy = self.system.mmio_policy();
        let op_limit_policy = self.system.op_limit_policy();
        self.components.clear();
        self.system.set_fault_policy(policy);
        self.system.set_mmio_policy(mmio_policy);
        self.system.set_op_limit_policy(op_limit_policy);
        self.next_rx_start = 0;
        let loaded = self.system.load_elf(data).map_err(|e| e.to_string())?;
        B::connect(self);
        self.firmware_fingerprint = Some(mimop::state::firmware_fingerprint(data));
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
        obs: &mut dyn mimop::exec_observe::ExecObserver,
    ) -> Result<bool, String> {
        Ok(self.system.step_one_observed(obs))
    }
    fn stops_at_clock_changes(&self) -> bool {
        true
    }
    fn run_until_clock_change(&mut self, limit: Tick) {
        self.system.run_until_clock_change(limit);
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

    fn debug_summary(&self) -> String {
        format!(
            "{:?} PC={:#010x} tick={} halt={:?}",
            self.system.cpu().reg,
            self.system.cpu().pc(),
            self.system.current_tick().0,
            self.system.halt_reason()
        )
    }

    fn set_firmware_fingerprint(&mut self, value: Option<[u8; 32]>) {
        Self::set_firmware_fingerprint(self, value)
    }
    fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        Self::firmware_fingerprint(self)
    }
    fn board_name(&self) -> &'static str {
        B::ID
    }

    fn fault_policy(&self) -> Option<FaultPolicy> {
        Some(self.system.fault_policy())
    }
    fn set_fault_policy(&mut self, policy: FaultPolicy) -> Result<(), String> {
        self.system.set_fault_policy(policy);
        Ok(())
    }
    fn set_mmio_policy(&mut self, policy: mimop::board::MmioPolicy) -> Result<(), String> {
        self.system.set_mmio_policy(policy);
        Ok(())
    }
    fn mmio_policy(&self) -> Option<mimop::board::MmioPolicy> {
        Some(self.system.mmio_policy())
    }
    fn set_op_limit_policy(&mut self, policy: mimop::board::OpLimitPolicy) -> Result<(), String> {
        self.system.set_op_limit_policy(policy);
        Ok(())
    }
    fn op_limit_policy(&self) -> Option<mimop::board::OpLimitPolicy> {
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

impl<B: NucleoProfile> Nucleo64F4<B> {
    fn push_uart_rx_paced_with_error(
        &mut self,
        index: u8,
        byte: u8,
        error: Option<mimop::fault::UartLineError>,
    ) -> UartRxAccept {
        if index != 0 {
            return UartRxAccept::UnknownPort;
        }
        let gpio = self.system.bus().gpio(PortId::A);
        let u = self.system.bus().usart(UsartId::Two);
        let pin = if u.single_wire() { 2 } else { 3 };
        if (gpio.config(gpio_reg::MODER) >> (2 * pin)) & 3 != 2
            || (gpio.config(gpio_reg::AFRL) >> (4 * pin)) & 15 != 7
            || !u.rx_enabled()
        {
            return UartRxAccept::ReceiverDisabled;
        }
        let now = self.system.current_tick().0;
        if u.config(usart_reg::CR3).unwrap_or(0) & (1 << 8) != 0
            && (u.rts_high() == Some(true) || self.next_rx_start > now)
        {
            return UartRxAccept::QueueFull {
                retry_tick: self.next_rx_start.max(now.saturating_add(1)),
            };
        }
        let Some(duration) = u.rx_frame_ticks() else {
            return UartRxAccept::BaudUnconfigured;
        };
        let now = self.system.current_tick().0;
        let start = now.max(self.next_rx_start);
        let accepted = match error {
            Some(error) => self.system.push_rx_error_on_pin(
                PortId::A,
                pin,
                u16::from(byte),
                error,
                Tick(start),
            ),
            None => self
                .system
                .push_rx_on_pin(PortId::A, pin, u16::from(byte), Tick(start)),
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
    fn i2c_transfer(
        &mut self,
        x: mimop::board_io::I2cTransfer,
    ) -> Result<(), mimop::board_io::InputError> {
        let hz = mimop::board::Board::sys_clk_hz(self);
        self.system.bus_mut().i2c_transfer(x, hz)
    }
    fn take_i2c_result(&mut self) -> Option<mimop::board_io::I2cResult> {
        self.system.bus_mut().take_i2c_result()
    }
    fn spi_transfer(
        &mut self,
        x: mimop::board_io::SpiTransfer,
    ) -> Result<(), mimop::board_io::InputError> {
        let hz = mimop::board::Board::sys_clk_hz(self);
        self.system.bus_mut().spi_transfer(x, hz)
    }
    fn take_spi_result(&mut self) -> Option<mimop::board_io::SpiResult> {
        self.system.bus_mut().take_spi_result()
    }

    fn set_uart_rx_baud_override(&mut self, index: u8, baud: Option<u32>) {
        if index != 0 {
            return;
        }
        let hz = self.system.sys_clk_hz();
        self.system
            .bus_mut()
            .usart_mut(UsartId::Two)
            .set_rx_baud(hz, baud);
    }
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        if index == 0 {
            let pin = if self.system.bus().usart(UsartId::Two).single_wire() {
                2
            } else {
                3
            };
            self.system
                .inject_rx_on_pin(PortId::A, pin, u16::from(byte));
        }
    }
    fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> UartRxAccept {
        self.push_uart_rx_paced_with_error(index, byte, None)
    }
    fn push_uart_rx_paced_error(
        &mut self,
        index: u8,
        byte: u8,
        error: mimop::fault::UartLineError,
    ) -> UartRxAccept {
        self.push_uart_rx_paced_with_error(index, byte, Some(error))
    }

    fn can(&mut self) -> Option<&mut dyn mimop::can::CanHost> {
        if B::Chip::NAME != "Stm32f446" {
            return None;
        }
        Some(self.system.bus_mut().can_connector())
    }
    fn usb(&mut self) -> Option<&mut dyn mimop::usb::UsbHost> {
        self.system.bus_mut().usb_connector()
    }
    fn bus_component_support(&self) -> bool {
        true
    }
    fn attach_bus_component(&mut self, spec: &BusComponentSpec) -> Result<usize, InputError> {
        self.attach_wired(spec).map_err(InputError::InvalidArgument)
    }

    fn fault_capabilities(&self) -> mimop::fault::FaultCapabilities {
        use mimop::fault::UartLineError::{Break, Framing, Noise, Parity};
        mimop::fault::FaultCapabilities {
            registers: vec![(0, mimop::fault::arm_register_names())],
            flash: vec![mimop::fault::MemRegion {
                name: "FLASH".into(),
                base: 0x0800_0000,
                len: 512 * 1024,
            }],
            sram: vec![mimop::fault::MemRegion {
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
        fault: &mimop::fault::Fault,
    ) -> Result<(), mimop::board_io::InputError> {
        match fault {
            mimop::fault::Fault::WatchdogReset => {
                self.system
                    .inject_watchdog_reset()
                    .map_err(InputError::InvalidArgument)?;
                self.apply_inputs();
                Ok(())
            }
            mimop::fault::Fault::RegXor { core, reg, xor } => {
                self.system.inject_reg_xor(*core, reg, *xor)
            }
            mimop::fault::Fault::FlashXor { addr, xor } => {
                self.system.inject_flash_xor(*addr, *xor)
            }
            mimop::fault::Fault::SramXor { addr, xor } => self.system.inject_sram_xor(*addr, *xor),
            _ => Err(mimop::board_io::InputError::Unsupported(
                fault.kind_name().into(),
            )),
        }
    }

    fn input_capabilities(&self) -> InputCapabilities {
        InputCapabilities {
            gpio_drive_mask: u64::MAX,
            gpio_drive_upper: UPPER,
            buttons: vec!["B1".into()],
            adc_channels: 0xffff,
            paced_uart_ports: 1,
            ethernet: false,
            usb: false,
            can: if B::Chip::NAME == "Stm32f446" { 2 } else { 0 },
            reset: true,
            supplies: Vec::new(),
        }
    }
    fn drive_gpio(&mut self, pin: u8, level: Option<bool>) -> Result<(), InputError> {
        if !self.input_capabilities().can_drive(pin) {
            return Err(InputError::InvalidArgument(format!("GPIO {pin}")));
        }
        let drive = if pin < 64 {
            &mut self.host_drive
        } else {
            &mut self.upper_drive
        };
        let bit = 1u64 << (pin % 64);
        match level {
            Some(high) => {
                drive.drive |= bit;
                if high {
                    drive.level |= bit;
                } else {
                    drive.level &= !bit;
                }
            }
            None => {
                drive.drive &= !bit;
                drive.level &= !bit;
            }
        }
        self.apply_inputs();
        Ok(())
    }
    fn button_gpio_mask(&self) -> u64 {
        1 << B::BUTTON_PIN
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
        if (250..=252).contains(&channel) && volts.is_finite() {
            self.system
                .bus_mut()
                .set_analog_input(channel, Some((volts.clamp(0., 3.3) * 1000.).round() as u32));
            return Ok(());
        }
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
impl<B: NucleoProfile> Nucleo64F4<B> {
    fn pad_bank(&self, ports: &[(usize, PortId)]) -> u64 {
        let bus = self.system.bus();
        let mut levels = 0;
        for &(index, port) in ports {
            let pads = bus
                .gpio(port)
                .pad_levels_with(|pin| bus.serial_output(port, pin));
            levels |= u64::from(pads) << ((index % 4) * 16);
        }
        levels
    }
    fn bank(&self, upper: bool) -> GpioSnapshot {
        let mut output = 0u64;
        let mut output_enable = 0u64;
        let ports = if upper { HIGH_PORTS } else { LOW_PORTS };
        for &(index, port) in ports {
            let gpio = self.system.bus().gpio(port);
            let moder = gpio.config(gpio_reg::MODER);
            let odr = gpio.config(gpio_reg::ODR);
            for pin in 0..16 {
                let mode = moder >> (pin * 2) & 3;
                let high = match mode {
                    1 => Some(odr & (1 << pin) != 0),
                    2 => self
                        .system
                        .bus()
                        .serial_output(port, pin)
                        .or_else(|| gpio.af_output(pin)),
                    _ => None,
                };
                if let Some(high) = high {
                    let bit = 1u64 << ((index % 4) * 16 + pin);
                    if mode == 1 || !high || gpio.config(gpio_reg::OTYPER) & (1 << pin) == 0 {
                        output_enable |= bit;
                    }
                    if high {
                        output |= bit;
                    }
                }
            }
        }
        let mask = if upper { UPPER } else { u64::MAX };
        GpioSnapshot {
            output: output & mask,
            output_enable: output_enable & mask,
            pin_count: if upper {
                (64 - UPPER.leading_zeros()) as u8
            } else {
                64
            },
        }
    }
}
impl<B: NucleoProfile> BoardSignals for Nucleo64F4<B> {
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
    fn pin_functions(&self, pin: u8) -> Vec<mimop::board_io::PinFunction> {
        mimop_stm32_common::pin_functions::functions(B::Chip::PIN_SIGNALS, pin)
    }
    fn selected_pin_functions(&self, pin: u8) -> u32 {
        port_at(usize::from(pin / 16)).map_or(0, |port| {
            mimop_stm32_common::pin_functions::selected(
                B::Chip::PIN_SIGNALS,
                self.system.bus().gpio(port),
                pin,
            )
        })
    }
    fn external_gpio_upper(&self) -> GpioDrive {
        self.upper_drive
    }
    fn gpio_output_state(&self) -> GpioSnapshot {
        self.bank(false)
    }
    fn gpio_upper_state(&self) -> Option<GpioSnapshot> {
        Some(self.bank(true))
    }

    fn bus_components(&self) -> Vec<BusComponentInfo> {
        self.wired_info()
    }

    fn gpio_pad_levels(&self) -> Option<u64> {
        Some(self.pad_bank(LOW_PORTS))
    }
    fn gpio_upper_levels(&self) -> u64 {
        self.pad_bank(HIGH_PORTS) & UPPER
    }
    fn external_gpio_drive(&self) -> GpioDrive {
        self.host_drive
    }
    fn analog_output_millivolts(&self, pin: u8) -> Option<u32> {
        self.system.bus().analog_output_millivolts(pin)
    }
    fn host_adc_millivolts(&self, channel: u8) -> Option<u32> {
        if channel >= 200 {
            return self.system.bus().auxiliary_voltage(channel);
        }
        self.host_adc.get(channel as usize).copied().flatten()
    }
    fn uart_tx_line_config(&self, port: u8) -> Option<UartLineConfig> {
        (port == 0).then(|| self.uart_config()).flatten()
    }
    fn uart_rx_line_config(&self, port: u8) -> Option<UartLineConfig> {
        (port == 0).then(|| self.uart_config()).flatten()
    }
    fn signal_names(&self) -> Vec<(&str, u8)> {
        B::SIGNALS.to_vec()
    }
    fn pin_by_name(&self, name: &str) -> Option<u8> {
        if let Some((_, pin)) = B::SIGNALS
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name.trim()))
        {
            return Some(*pin);
        }
        let n = name.trim().to_ascii_uppercase();
        if B::SIGNALS.is_empty() {
            match n.as_str() {
                "LD2" | "LED" => return Some(B::LED_PIN),
                "A0" => return Some(0),
                "A1" => return Some(1),
                "A2" => return Some(4),
                "A3" => return Some(16),
                "A4" => return Some(33),
                "A5" => return Some(32),
                "B1" | "USER" => return Some(B::BUTTON_PIN),
                "TX" | "VCP_TX" => return Some(2),
                "RX" | "VCP_RX" => return Some(3),
                _ => {}
            }
        }
        let lower = name.trim().to_ascii_lowercase();
        let digits = lower
            .strip_prefix("gpio_")
            .or_else(|| lower.strip_prefix("gpio"))
            .unwrap_or(&lower);
        if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return digits
                .parse::<u8>()
                .ok()
                .filter(|pin| *pin < 64 || *pin < 128 && UPPER & (1 << (*pin - 64)) != 0);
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
            b'E' => 64,
            b'H' => 112,
            _ => return None,
        };
        let pin = n.get(2..)?.parse::<u8>().ok()?;
        (pin < 16 && (base < 64 || UPPER & (1 << (base + pin - 64)) != 0)).then_some(base + pin)
    }
    fn pin_label(&self, pin: u8) -> String {
        if pin < 64 || pin < 128 && UPPER & (1 << (pin - 64)) != 0 {
            format!("P{}{}", (b'A' + pin / 16) as char, pin % 16)
        } else {
            format!("gpio{pin}")
        }
    }
}

impl<B: NucleoProfile> mimop::components::spi_target::SpiHost for Nucleo64F4<B> {
    fn attach_spi(
        &mut self,
        target: Box<dyn mimop::components::spi_target::SpiTarget>,
    ) -> Result<usize, String> {
        mimop::components::bus_wiring::PinWiring::attach_spi_target(self, target)
    }
}

impl<B: NucleoProfile> mimop::components::i2c_target::I2cHost for Nucleo64F4<B> {
    fn attach_i2c(
        &mut self,
        target: Box<dyn mimop::components::i2c_target::I2cTarget>,
    ) -> Result<usize, String> {
        mimop::components::bus_wiring::PinWiring::attach_i2c_target(self, target)
    }
}
