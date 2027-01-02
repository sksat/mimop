//! Blue Pill (STM32F103C8T6) board profile.
//!
//! Only BOOT0 = 0 (main flash) is modelled. System-memory and SRAM boot
//! are unavailable. LSE readiness follows LSEON immediately.
//!
//! | Wiring or convention | Source |
//! | --- | --- |
//! | HSE 8 MHz on PD0/PD1, LSE 32.768 kHz on PC14/PC15 | Blue Pill STM32 minimum system schematic, crystal circuits |
//! | User LED and series resistor from 3V3 to PC13, lit when sinking current | Blue Pill schematic, PC13 LED circuit |
//! | NRST pushbutton resets the board, no user button or on-board VCP | Blue Pill schematic, reset and USB circuits |
//! | BOOT0 and BOOT1 jumpers low for main flash boot | Blue Pill schematic, boot headers and RM0008 §3.4 |
//! | PA0–15, PB0–15, PC13–15 and PD0–1, numbered in 16-pin banks | DS5319 Table 5, LQFP48 column and mimop STM32 numbering |
//! | Console port 0 uses an external USB-serial adapter on USART1 PA9 TX / PA10 RX | DS5319 Table 5, RM0008 §9.3 default routing and CLI port 0 convention |
//! | Ports 1 and 2 use USART2 PA2/PA3 and USART3 PB10/PB11 (TX/RX) | DS5319 Table 5 and RM0008 §9.3 default routing |
pub mod state;

mod components;
use crate::PinWiring;
use crate::gpio::{PinDrive, PinMode, PortId, reg as gpio_reg};
use crate::system::Stm32f103System;
use crate::usart::{UsartId, bit as usart_bit, reg as usart_reg};
use crate::{af, memory_map};
use crate::{
    i2c::{I2cComponent, I2cId, I2cPort},
    spi::{SpiComponent, SpiId, SpiPort},
};
use mimop::assert_dsl::MemWidth;
use mimop::board::{
    Board as BoardTrait, FaultPolicy, GpioSnapshot, LedStates, LoadResult, UartRxAccept,
};
use mimop::board_io::{
    BoardInput, BoardSignals, GpioDrive, InputCapabilities, InputError, UartLineConfig, UartParity,
};
use mimop::bus_component::{BusComponentInfo, BusComponentSpec};
use mimop::rtt_poller::{RttCapability, RttMemory, RttScanRange};
use mimop::time::Tick;

/// LQFP48 positions of the LED, oscillators, reset, boot straps and serial
/// headers in the wiring table (DS5319 Table 5). PB2 doubles as BOOT1.
pub const PACKAGE_PINS: &[(&str, u8)] = &[
    ("PC13", 2),
    ("PC14", 3),
    ("PC15", 4),
    ("PD0", 5),
    ("PD1", 6),
    ("NRST", 7),
    ("PA2", 12),
    ("PA3", 13),
    ("PB2", 20),
    ("PB10", 21),
    ("PB11", 22),
    ("PA9", 30),
    ("PA10", 31),
    ("BOOT0", 44),
];

const HSE_HZ: u32 = 8_000_000;
impl<W: Wiring> mimop::components::spi_target::SpiHost for Board<W> {
    fn attach_spi(
        &mut self,
        target: Box<dyn mimop::components::spi_target::SpiTarget>,
    ) -> Result<usize, String> {
        mimop::components::bus_wiring::PinWiring::attach_spi_target(self, target)
    }
}

impl<W: Wiring> mimop::components::i2c_target::I2cHost for Board<W> {
    fn attach_i2c(
        &mut self,
        target: Box<dyn mimop::components::i2c_target::I2cTarget>,
    ) -> Result<usize, String> {
        mimop::components::bus_wiring::PinWiring::attach_i2c_target(self, target)
    }
}

#[cfg(test)]
const LED_PIN: u8 = 32 + 13;
const PORTS: [PortId; 4] = [PortId::A, PortId::B, PortId::C, PortId::D];
const BONDED: u64 = (PortId::A.capabilities().pads as u64)
    | ((PortId::B.capabilities().pads as u64) << 16)
    | ((PortId::C.capabilities().pads as u64) << 32)
    | ((PortId::D.capabilities().pads as u64) << 48);
const SRAM: RttScanRange = RttScanRange {
    sram_base: memory_map::SRAM_BASE,
    sram_size: memory_map::SRAM_SIZE,
};

struct UartPins {
    id: UsartId,
    port: PortId,
    tx: usize,
    rx: usize,
}
const UARTS: [UartPins; 3] = [
    UartPins {
        id: UsartId::One,
        port: PortId::A,
        tx: 9,
        rx: 10,
    },
    UartPins {
        id: UsartId::Two,
        port: PortId::A,
        tx: 2,
        rx: 3,
    },
    UartPins {
        id: UsartId::Three,
        port: PortId::B,
        tx: 10,
        rx: 11,
    },
];

fn bonded(pin: u8) -> bool {
    pin < 64 && BONDED & (1 << pin) != 0
}

pub trait Wiring: Sized {
    const SIGNALS: &'static [(&'static str, u8)] = &[];
    const ID: &'static str;
    const LED_PIN: u8;
    const SCHEMA_VERSION: u32 = 24;
    fn connect(_board: &mut Board<Self>) {}
}

#[cfg(test)]
struct TestWiring;
#[cfg(test)]
impl Wiring for TestWiring {
    const ID: &'static str = "blue-pill";
    const LED_PIN: u8 = LED_PIN;
}
#[cfg(test)]
type BluePill = Board<TestWiring>;

/// STM32F103C8 with the Blue Pill crystal, LED and header connections.
pub struct Board<W> {
    wiring: std::marker::PhantomData<W>,
    components: Vec<(BusComponentSpec, u8)>,
    system: Stm32f103System,
    host_drive: GpioDrive,
    host_adc: [Option<u32>; 10],
    next_rx_start: [u64; 3],
    firmware_fingerprint: Option<[u8; 32]>,
}

impl<W: Wiring> Board<W> {
    /// Instance connection bypasses AF checks. Optional GPIO CS is active low.
    pub fn attach_spi_component(
        &mut self,
        id: SpiId,
        model: SpiComponent,
        cs: Option<(PortId, usize)>,
    ) -> usize {
        self.soc_mut().attach_spi_component(id, model, cs)
    }
    pub fn spi_port(&self, id: SpiId) -> &SpiPort {
        self.soc().spi_port(id)
    }
    /// Instance connection bypasses SCL/SDA pad checks.
    pub fn attach_i2c_component(&mut self, id: I2cId, model: I2cComponent) -> usize {
        self.soc_mut().attach_i2c_component(id, model)
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        self.soc().i2c_port(id)
    }

    /// SHA-256 of the exact firmware image bytes passed to the loader.
    pub fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        self.firmware_fingerprint
    }

    /// Record the firmware image provenance used in a saved-state header.
    pub fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        self.firmware_fingerprint = fingerprint;
    }

    /// Construct a reset board with all host inputs released.
    pub fn new() -> Self {
        let mut board = Self {
            wiring: std::marker::PhantomData,
            components: Vec::new(),
            system: Stm32f103System::new(Some(HSE_HZ)),
            host_drive: GpioDrive::default(),
            host_adc: [None; 10],
            next_rx_start: [0; 3],
            firmware_fingerprint: None,
        };
        W::connect(&mut board);
        board
    }
    /// Inspect the underlying F103 machine.
    pub fn soc(&self) -> &Stm32f103System {
        &self.system
    }
    /// Modify the underlying F103 machine for setup and diagnostics.
    pub fn soc_mut(&mut self) -> &mut Stm32f103System {
        &mut self.system
    }
    fn apply_inputs(&mut self) {
        for (channel, mv) in self.host_adc.iter().enumerate() {
            self.system.bus_mut().set_analog_input(channel as u8, *mv);
        }
        for port in PORTS {
            let mut gpio = self.system.bus_mut().gpio_mut(port);
            for pin in 0..16 {
                let bit = 1u64 << (port.index() * 16 + pin);
                if BONDED & bit != 0 {
                    gpio.set_external(
                        pin,
                        (self.host_drive.drive & bit != 0)
                            .then_some(self.host_drive.level & bit != 0),
                    );
                }
            }
        }
    }
    /// Capture a side-effect-free SoC state view.
    pub fn snapshot(&self) -> crate::snapshot::Stm32f103Snapshot {
        self.system.snapshot()
    }
    /// Floating PC13 reads low at reset but cannot sink LED current.
    pub fn led_on(&self) -> bool {
        self.system
            .bus()
            .gpio(PORTS[usize::from(W::LED_PIN / 16)])
            .drive()[usize::from(W::LED_PIN % 16)]
            == PinDrive::Low
    }
    fn uart_config(&self, index: u8) -> Option<UartLineConfig> {
        let id = UARTS.get(index as usize)?.id;
        let u = self.system.bus().usart(id);
        let cr1 = u.config(usart_reg::CR1)?;
        let cr2 = u.config(usart_reg::CR2)?;
        let brr = u.config(usart_reg::BRR)?;
        let clocks = self.system.bus().rcc().clocks();
        let divider = if id == UsartId::One {
            clocks.apb2_div
        } else {
            clocks.apb1_div
        };
        let bit = brr & 0xffff;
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
            // RM0008 §27.6: CR1.M selects the word length including the parity bit.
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
impl<W: Wiring> Default for Board<W> {
    fn default() -> Self {
        Self::new()
    }
}

impl<W: Wiring> mimop::board::BoardDebug for Board<W> {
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
impl<W: Wiring> BoardTrait for Board<W> {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        let loaded = self.system.load_elf(data).map_err(|e| e.to_string())?;
        self.components.clear();
        self.next_rx_start = [0; 3];
        self.firmware_fingerprint = Some(mimop::state::firmware_fingerprint(data));
        W::connect(self);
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
        W::ID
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
            scan_range: SRAM,
            memory: self,
        })
    }
}
impl<W: Wiring> RttMemory for Board<W> {
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        let range = SRAM;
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
        let range = SRAM;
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

impl<W: Wiring> Board<W> {
    fn push_uart_rx_paced_with_error(
        &mut self,
        index: u8,
        byte: u8,
        error: Option<mimop::fault::UartLineError>,
    ) -> UartRxAccept {
        let Some(pins) = UARTS.get(index as usize) else {
            return UartRxAccept::UnknownPort;
        };
        let bus = self.system.bus();
        let u = bus.usart(pins.id);
        let pin = if u.single_wire() { pins.tx } else { pins.rx };
        if !u.rx_enabled()
            || if u.single_wire() {
                af::route(pins.port, pin, af::Signal::Tx, bus.afio()) != Some(pins.id)
                    || !matches!(bus.gpio(pins.port).pin_mode(pin), PinMode::OutputAf { .. })
            } else {
                af::route(pins.port, pin, af::Signal::Rx, bus.afio()) != Some(pins.id)
                    || !matches!(
                        bus.gpio(pins.port).pin_mode(pin),
                        PinMode::InputFloating | PinMode::InputPull { .. }
                    )
            }
        {
            return UartRxAccept::ReceiverDisabled;
        }
        let now = self.system.current_tick().0;
        if u.config(usart_reg::CR3).unwrap_or(0) & (1 << 8) != 0
            && (u.rts_high() == Some(true) || self.next_rx_start[index as usize] > now)
        {
            return UartRxAccept::QueueFull {
                retry_tick: self.next_rx_start[index as usize].max(now.saturating_add(1)),
            };
        }
        let Some(duration) = u.rx_frame_ticks() else {
            return UartRxAccept::BaudUnconfigured;
        };
        let cursor = &mut self.next_rx_start[index as usize];
        let now = self.system.current_tick().0;
        let start = now.max(*cursor);
        let accepted = match error {
            Some(error) => self.system.push_rx_error_on_pin(
                pins.port,
                pin,
                u16::from(byte),
                error,
                Tick(start),
            ),
            None => self
                .system
                .push_rx_on_pin(pins.port, pin, u16::from(byte), Tick(start)),
        };
        if accepted {
            *cursor = start.saturating_add(duration);
            UartRxAccept::Accepted {
                due_tick: Some(*cursor),
            }
        } else {
            UartRxAccept::QueueFull {
                retry_tick: *cursor,
            }
        }
    }
}
impl<W: Wiring> BoardInput for Board<W> {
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
        let Some(pins) = UARTS.get(index as usize) else {
            return;
        };
        let hz = self.system.sys_clk_hz();
        self.system
            .bus_mut()
            .usart_mut(pins.id)
            .set_rx_baud(hz, baud);
    }
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        if let Some(pins) = UARTS.get(index as usize) {
            self.system.inject_rx_on_pin(
                pins.port,
                if self.system.bus().usart(pins.id).single_wire() {
                    pins.tx
                } else {
                    pins.rx
                },
                u16::from(byte),
            );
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
        Some(self.system.bus_mut().can_connector())
    }
    fn usb(&mut self) -> Option<&mut dyn mimop::usb::UsbHost> {
        Some(self.system.bus_mut())
    }
    fn fault_capabilities(&self) -> mimop::fault::FaultCapabilities {
        use mimop::fault::UartLineError::{Break, Framing, Noise, Parity};
        mimop::fault::FaultCapabilities {
            registers: vec![(0, mimop::fault::arm_register_names())],
            flash: vec![mimop::fault::MemRegion {
                name: "FLASH".into(),
                base: memory_map::FLASH_BASE.into(),
                len: memory_map::FLASH_SIZE.into(),
            }],
            sram: vec![mimop::fault::MemRegion {
                name: "SRAM".into(),
                base: Stm32f103System::SRAM_FAULT_BASE,
                len: Stm32f103System::SRAM_FAULT_LEN,
            }],
            uart_rx_errors: (0..3)
                .map(|i| (i, vec![Framing, Parity, Break, Noise]))
                .collect(),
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
            gpio_drive_mask: BONDED,
            gpio_drive_upper: 0,
            buttons: vec![],
            adc_channels: 0x3ff,
            paced_uart_ports: 0b111,
            ethernet: false,
            usb: true,
            can: 1,
            supplies: Vec::new(),
            reset: true,
        }
    }
    fn drive_gpio(&mut self, pin: u8, level: Option<bool>) -> Result<(), InputError> {
        if !bonded(pin) {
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
        self.system
            .bus_mut()
            .gpio_mut(PORTS[usize::from(pin / 16)])
            .set_external(usize::from(pin % 16), level);
        Ok(())
    }
    fn set_adc_voltage(&mut self, channel: u8, volts: f64) -> Result<(), InputError> {
        if (250..=251).contains(&channel) && volts.is_finite() {
            self.system
                .bus_mut()
                .set_analog_input(channel, Some((volts.clamp(0., 3.3) * 1000.).round() as u32));
            return Ok(());
        }
        if channel >= 10 || !volts.is_finite() {
            return Err(InputError::InvalidArgument(format!(
                "ADC {channel} voltage {volts}"
            )));
        }
        let mv = (volts.clamp(0.0, 3.3) * 1000.0 + 0.5) as u32;
        self.host_adc[channel as usize] = Some(mv);
        self.system.bus_mut().set_analog_input(channel, Some(mv));
        Ok(())
    }
    fn bus_component_support(&self) -> bool {
        true
    }
    fn attach_bus_component(&mut self, spec: &BusComponentSpec) -> Result<usize, InputError> {
        self.attach_wired(spec).map_err(InputError::InvalidArgument)
    }

    fn reset(&mut self) -> Result<(), InputError> {
        // The SoC keeps the queued wire input and virtual time across a
        // reset, so the paced-RX cursor must keep following that queue.
        self.system.reset().map_err(InputError::InvalidArgument)?;
        self.apply_inputs();
        Ok(())
    }
}
impl<W: Wiring> BoardSignals for Board<W> {
    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        let Some(pins) = UARTS.get(index as usize) else {
            return Vec::new();
        };
        self.system
            .bus_mut()
            .take_tx_on_pin(pins.port, pins.tx)
            .into_iter()
            .filter_map(|frame| u8::try_from(frame.data).ok())
            .collect()
    }
    fn led_states(&self) -> LedStates {
        LedStates::Single { on: self.led_on() }
    }
    fn pin_functions(&self, pin: u8) -> Vec<mimop::board_io::PinFunction> {
        if BONDED.checked_shr(pin.into()).unwrap_or(0) & 1 == 0 {
            return Vec::new();
        }
        crate::pin_functions::functions(pin)
    }
    fn selected_pin_functions(&self, pin: u8) -> u32 {
        if BONDED.checked_shr(pin.into()).unwrap_or(0) & 1 == 0 {
            return 0;
        }
        crate::pin_functions::selected(self.system.bus(), PORTS[usize::from(pin / 16)], pin)
    }
    fn gpio_output_state(&self) -> GpioSnapshot {
        let mut output = 0u64;
        let mut output_enable = 0u64;
        for (index, port) in PORTS.into_iter().enumerate() {
            let gpio = self.system.bus().gpio(port);
            let odr = gpio.config(gpio_reg::ODR);
            for pin in 0..16 {
                if port.capabilities().pads & (1 << pin) == 0 {
                    continue;
                }
                let (high, open) = match gpio.pin_mode(pin) {
                    PinMode::OutputGp { .. } => (Some(odr & (1 << pin) != 0), false),
                    PinMode::OutputAf { open_drain } => (
                        self.system
                            .bus()
                            .serial_output(port, pin)
                            .or_else(|| gpio.af_output(pin)),
                        open_drain,
                    ),
                    _ => continue,
                };
                if let Some(high) = high {
                    let bit = 1u64 << (index * 16 + pin);
                    if !high || !open {
                        output_enable |= bit;
                    }
                    if high {
                        output |= bit;
                    }
                }
            }
        }
        GpioSnapshot {
            output,
            output_enable,
            // The snapshot spans the holes between PB15 and PC13.
            pin_count: BONDED.ilog2() as u8 + 1,
        }
    }
    fn bus_components(&self) -> Vec<BusComponentInfo> {
        self.wired_info()
    }

    fn gpio_pad_levels(&self) -> Option<u64> {
        let bus = self.system.bus();
        let mut levels = 0;
        for (index, port) in PORTS.into_iter().enumerate() {
            let mut gpio = bus.gpio(port).clone();
            for pin in 0..16 {
                if let Some(high) = bus.serial_output(port, pin) {
                    gpio.set_af_output(pin, Some(high));
                }
            }
            levels |= u64::from(gpio.pad_levels()) << (index * 16);
        }
        Some(levels)
    }
    fn external_gpio_drive(&self) -> GpioDrive {
        self.host_drive
    }
    fn host_adc_millivolts(&self, channel: u8) -> Option<u32> {
        if channel >= 200 {
            return self.system.bus().auxiliary_voltage(channel);
        }
        self.host_adc.get(channel as usize).copied().flatten()
    }
    fn uart_tx_line_config(&self, port: u8) -> Option<UartLineConfig> {
        self.uart_config(port)
    }
    fn uart_rx_line_config(&self, port: u8) -> Option<UartLineConfig> {
        self.uart_config(port)
    }
    fn signal_names(&self) -> Vec<(&str, u8)> {
        W::SIGNALS.to_vec()
    }
    fn pin_by_name(&self, name: &str) -> Option<u8> {
        if let Some((_, pin)) = W::SIGNALS
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name.trim()))
        {
            return Some(*pin);
        }
        let n = name.trim().to_ascii_uppercase();
        if W::SIGNALS.is_empty() {
            match n.as_str() {
                "LED" => return Some(W::LED_PIN),
                "TX" => return Some(9),
                "RX" => return Some(10),
                _ => {}
            }
        }
        let digits = n
            .strip_prefix("GPIO_")
            .or_else(|| n.strip_prefix("GPIO"))
            .unwrap_or(&n);
        if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return digits.parse::<u8>().ok().filter(|pin| bonded(*pin));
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
        (pin < 16).then(|| base + pin).filter(|pin| bonded(*pin))
    }
    fn pin_label(&self, pin: u8) -> String {
        if bonded(pin) {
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
    fn rtt_capability_round_trips_entire_f103_sram_window() {
        let mut board = BluePill::new();
        let cap = board.rtt_capability().unwrap();
        assert_eq!(cap.scan_range, SRAM);
        for addr in [0x2000_0000, 0x2000_4ff8] {
            assert_eq!(cap.memory.write_memory(addr, b"defmt-cb"), 8);
            let mut out = [0; 8];
            assert_eq!(cap.memory.read_memory(addr, &mut out), 8);
            assert_eq!(&out, b"defmt-cb");
        }
        let mut out = [0; 8];
        assert_eq!(cap.memory.read_memory(0x1fff_ffff, &mut out), 0);
        assert_eq!(cap.memory.write_memory(0x2000_5000, b"x"), 0);
    }

    #[test]
    fn rtt_capability_is_available_via_board_trait_object() {
        let mut board: Box<dyn BoardTrait> = Box::new(BluePill::new());
        assert_eq!(board.rtt_capability().unwrap().scan_range, SRAM);
    }
}
