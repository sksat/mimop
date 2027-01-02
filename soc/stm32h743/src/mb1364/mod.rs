//! Shared MB1364 wiring (UM2407 §§6–7).
mod adc;
pub use adc::ADC_PADS;
mod components;
mod serial_link;
use crate::{Package, Part, PinWiring};
use crate::{
    i2c::{I2cComponent, I2cId, I2cPort},
    spi::{SpiComponent, SpiId, SpiPort},
};
use mimop::assert_dsl::MemWidth;
use mimop::board::{Board, FaultPolicy, GpioSnapshot, LedStates, LoadResult, UartRxAccept};
use mimop::board_io::{
    BoardInput, BoardSignals, GpioDrive, InputCapabilities, InputError, UartLineConfig, UartParity,
};
use mimop::bus_component::{BusComponentInfo, BusComponentSpec};
use mimop::rtt_poller::{RttCapability, RttMemory, RttScanRange};
use mimop::time::Tick;
pub(crate) use serial_link::SerialPads;
mod state;
use crate::gpio::{PortId, reg as gpio_reg};
use crate::memory_map::{FLASH_BASE, FLASH_SIZE};
use crate::system::Stm32h743System;
use crate::usart::{UsartId, bit as usart_bit, reg as usart_reg};

use crate::bus::eth::Rmii;
pub use crate::bus::eth::{EthernetFrame, PushError};
use mimop::ethernet::{EthernetHost, LostFrames};

// UM2407 Table 13 p.30. MDIO/MDC, TX_EN/TXD0/TXD1 and CRS_DV/RXD0/RXD1.
pub const RMII: Rmii = Rmii {
    ref_clk: (PortId::A, 1),
    mdio: [(PortId::A, 2), (PortId::C, 1)],
    tx: [(PortId::G, 11), (PortId::G, 13), (PortId::B, 13)],
    rx: [(PortId::A, 7), (PortId::C, 4), (PortId::C, 5)],
};

const UPPER: u64 = 0x0003_ffff_ffff_ffff;
const LOW_PORTS: &[(usize, PortId)] = &[
    (0, PortId::A),
    (1, PortId::B),
    (2, PortId::C),
    (3, PortId::D),
];
const HIGH_PORTS: &[(usize, PortId)] = &[
    (4, PortId::E),
    (5, PortId::F),
    (6, PortId::G),
    (7, PortId::H),
];
fn port_at(index: usize) -> Option<PortId> {
    PORTS.get(index).copied().or_else(|| {
        HIGH_PORTS
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, p)| *p)
    })
}
const PORTS: [PortId; 4] = [PortId::A, PortId::B, PortId::C, PortId::D];
pub const LSE_HZ: u32 = 32_768;
pub const HSE_HZ: u32 = 8_000_000;
pub const BUTTON_PIN: u8 = 45;
pub const LED_PIN: u8 = 16;
pub const VCP_TX_PIN: u8 = 56;
pub const VCP_RX_PIN: u8 = 57;
/// GPIO, LQFP144 position, signal and MB1364 label.
pub const FIXED_PINS: &[(&str, u8, &str, &str)] = &[
    ("PB0", 46, "GPIO_Output", "LD1 [Green Led]"),
    ("PE1", 142, "GPIO_Output", "LD2 [Yellow Led]"),
    ("PB14", 75, "GPIO_Output", "LD3 [Red Led]"),
    ("PC13", 7, "GPIO_Input", "B1 [Blue PushButton]"),
    ("PD8", 77, "USART3_TX", "STLINK_RX"),
    ("PD9", 78, "USART3_RX", "STLINK_TX"),
];

pub trait Model: Sized + Send + Sync + 'static {
    const PART: Part;
    const LEDS: [u8; 3] = [16, 65, 30];
    const BUTTON: u8 = BUTTON_PIN;
    const SIGNALS: &'static [(&'static str, u8)] = &[];
    const BOARD_ID: &'static str;
    fn connect(_board: &mut Mb1364<Self>) {}
}
pub struct Mb1364<M: Model> {
    model: std::marker::PhantomData<M>,
    components: Vec<(BusComponentSpec, u8)>,
    system: Stm32h743System,
    host_drive: GpioDrive,
    upper_drive: GpioDrive,
    host_adc: [Option<u32>; ADC_PADS.len()],
    button_pressed: bool,
    next_rx_start: u64,
    firmware_fingerprint: Option<[u8; 32]>,
}
pub use crate::bus::RamError;
impl<M: Model> Mb1364<M> {
    /// Feed already clocked samples at the current board tick.
    pub fn dfsdm_parallel(&mut self, ch: u8, samples: &[i16]) -> Result<(), &'static str> {
        self.system.bus_mut().dfsdm_parallel(ch, samples)
    }
    /// Feed already clocked samples at the current board tick.
    pub fn dfsdm_serial(&mut self, ch: u8, samples: &[bool]) -> Result<(), &'static str> {
        self.system.bus_mut().dfsdm_serial(ch, samples)
    }
    /// Drive CKIN and DATIN at the current tick. Use this instead of decoded samples for wire timing.
    pub fn dfsdm_pins(&mut self, ch: u8, clock: bool, data: bool) -> Result<(), &'static str> {
        self.system.bus_mut().dfsdm_pins(ch, clock, data)
    }
    /// Flip data and check bits at the current virtual tick.
    pub fn inject_ram_fault(&mut self, address: u32, data: u64, check: u8) -> bool {
        self.system.bus_mut().inject_ram_fault(address, data, check)
    }

    /// Latch an ECC diagnostic for mapped RAM without modifying its contents.
    pub fn report_ram_error(&mut self, address: u32, error: RamError) -> bool {
        self.system.bus_mut().report_ram_error(address, error)
    }

    fn bonded(pin: u8) -> bool {
        let Some(port) = port_at((pin / 16) as usize) else {
            return false;
        };
        Package::Lqfp144.pads(port) & (1 << (pin % 16)) != 0
    }
    pub fn new() -> Self {
        Self::with_st_link_mco(true)
    }

    /// Connect the 8 MHz ST-LINK clock to OSC_IN. Restoring a state adopts its wiring.
    pub fn with_st_link_mco(enabled: bool) -> Self {
        let mut board = Self {
            model: std::marker::PhantomData,
            components: Vec::new(),
            system: Stm32h743System::for_part_with_oscillators(
                M::PART,
                enabled.then_some(HSE_HZ),
                true,
                LSE_HZ,
            ),
            host_drive: GpioDrive::default(),
            upper_drive: GpioDrive::default(),
            host_adc: [None; ADC_PADS.len()],
            button_pressed: false,
            next_rx_start: 0,
            firmware_fingerprint: None,
        };
        board.apply_inputs();
        M::connect(&mut board);
        board
    }
    /// The PHY survives a firmware reload, but the UART observer belongs to the new bus.
    pub fn connect_mb1364(&mut self) {
        if self.system.bus().ethernet_pads().is_none() {
            self.system.bus_mut().attach_ethernet(RMII, 0);
        }
        self.system.bus_mut().observe_pd8();
    }
    pub fn plug_ethernet(&mut self) {
        self.system.bus_mut().plug_ethernet();
    }
    pub fn unplug_ethernet(&mut self) {
        self.system.bus_mut().unplug_ethernet();
    }
    pub fn push_ethernet_frame(&mut self, data: Vec<u8>) -> Result<(), PushError> {
        self.system.bus_mut().push_ethernet_frame(data)
    }
    pub fn take_ethernet_frames(&mut self) -> Vec<EthernetFrame> {
        self.system.bus_mut().take_ethernet_frames()
    }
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
    /// Instance connection bypasses the SCL and SDA pads.
    pub fn attach_i2c_component(&mut self, id: I2cId, model: I2cComponent) -> usize {
        self.system.attach_i2c_component(id, model)
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        self.system.i2c_port(id)
    }
    pub fn soc(&self) -> &Stm32h743System {
        &self.system
    }
    pub fn soc_mut(&mut self) -> &mut Stm32h743System {
        &mut self.system
    }
    pub fn take_vcp_tx(&mut self) -> Vec<crate::usart::TxFrame> {
        self.system.bus_mut().take_pd8_tx()
    }
    pub fn snapshot(&self) -> crate::snapshot::Stm32h743Snapshot {
        self.system.snapshot()
    }
    pub fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        self.firmware_fingerprint
    }
    pub fn set_firmware_fingerprint(&mut self, value: Option<[u8; 32]>) {
        self.firmware_fingerprint = value;
    }
    fn apply_inputs(&mut self) {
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
        for (index, port) in PORTS.into_iter().enumerate() {
            for pin in 0..16 {
                let linear = index * 16 + pin;
                let bit = 1u64 << linear;
                let level = if linear == usize::from(M::BUTTON) && self.button_pressed {
                    Some(true)
                } else if self.host_drive.drive & bit != 0 {
                    Some(self.host_drive.level & bit != 0)
                } else if linear == usize::from(M::BUTTON) {
                    Some(false)
                } else {
                    None
                };
                self.system
                    .bus_mut()
                    .gpio_mut(port)
                    .set_external(pin, level);
            }
        }
        self.system.sample_gpio_inputs();
    }
    /// LD1 green, LD2 yellow and LD3 red.
    pub fn leds(&self) -> [bool; 3] {
        M::LEDS.map(|gpio| {
            let port = port_at(usize::from(gpio / 16)).expect("LED port");
            let pin = gpio % 16;
            let gpio = self.system.bus().gpio(port);
            gpio.config(gpio_reg::MODER) >> (pin * 2) & 3 == 1
                && gpio.pad_levels() & (1 << pin) != 0
        })
    }
    pub fn led_on(&self) -> bool {
        self.leds()[0]
    }
    fn uart_config(&self, pin: usize) -> Option<UartLineConfig> {
        let bus = self.system.bus();
        if !bus.usart3_routed(pin) {
            return None;
        }
        let (cpu, kernel) = bus.rcc().usart_ratio(UsartId::Usart3).ok()??;
        let u = bus.usart(UsartId::Usart3);
        let cr1 = u.config(usart_reg::CR1)?;
        let cr2 = u.config(usart_reg::CR2)?;
        let brr = u.config(usart_reg::BRR)?;
        let presc = u.config(usart_reg::PRESC)? & 15;
        const DIV: [u64; 12] = [1, 2, 4, 6, 8, 10, 12, 16, 32, 64, 128, 256];
        let div = *DIV.get(presc as usize)?;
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
            _ => return None,
        };
        let width = if cr1 & usart_bit::CR1_M1 != 0 {
            7
        } else if cr1 & usart_bit::CR1_M0 != 0 {
            9
        } else {
            8
        };
        Some(UartLineConfig {
            bit_ticks_num: u64::from(bit) * div * cpu,
            bit_ticks_den: kernel,
            data_bits: width - u8::from(cr1 & usart_bit::CR1_PCE != 0),
            parity: if cr1 & usart_bit::CR1_PCE == 0 {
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
impl<M: Model> Default for Mb1364<M> {
    fn default() -> Self {
        Self::new()
    }
}
impl<M: Model> mimop::board::BoardDebug for Mb1364<M> {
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
impl<M: Model> Board for Mb1364<M> {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        // The SoC carries its ports over a load; the board drops them so a
        // reload starts unwired, as on the boards that rebuild their SoC.
        self.system.detach_bus_components();
        self.system.bus_mut().detach_memory();
        self.components.clear();
        let loaded = self.system.load_elf(data).map_err(|e| e.to_string())?;
        M::connect(self);
        self.next_rx_start = 0;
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
    fn run_until(&mut self, limit: Tick) {
        self.system.run_until(limit);
    }
    fn stops_at_clock_changes(&self) -> bool {
        true
    }
    fn run_until_clock_change(&mut self, limit: Tick) {
        self.system.run_until_clock_change(limit);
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
    fn sys_clk_hz(&self) -> u64 {
        u64::from(self.system.sys_clk_hz())
    }

    fn rtt_capability(&mut self) -> Option<RttCapability<'_>> {
        Some(RttCapability {
            scan_range: RttScanRange::stm32h743zi(),
            memory: self,
        })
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
        M::BOARD_ID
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
}

const EXTRA_SRAM: [RttScanRange; 3] = [
    RttScanRange {
        sram_base: crate::memory_map::AXI_SRAM_BASE,
        sram_size: 512 * 1024,
    },
    RttScanRange {
        sram_base: crate::memory_map::SRAM1_BASE,
        sram_size: 288 * 1024,
    },
    RttScanRange {
        sram_base: crate::memory_map::SRAM4_BASE,
        sram_size: 64 * 1024,
    },
];

fn rtt_span(addr: u32, len: usize) -> usize {
    std::iter::once(RttScanRange::stm32h743zi())
        .chain(EXTRA_SRAM)
        .find_map(|range| {
            let offset = addr.checked_sub(range.sram_base)?;
            Some(len.min(range.sram_size.checked_sub(offset)? as usize))
        })
        .unwrap_or(0)
}

impl<M: Model> RttMemory for Mb1364<M> {
    fn additional_scan_ranges(&self) -> &[RttScanRange] {
        &EXTRA_SRAM
    }

    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        let count = rtt_span(addr, buf.len());
        if count != 0 {
            buf[..count].copy_from_slice(self.system.bus().memory_slice(addr, count).unwrap());
        }
        count
    }

    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
        let count = rtt_span(addr, data.len());
        use mimop::bus::BusAccessor;
        let bus = self.system.bus_mut();
        for (i, byte) in data[..count].iter().enumerate() {
            bus.write8(&(), addr + i as u32, *byte).unwrap();
        }
        count
    }
}

impl<M: Model> Mb1364<M> {
    fn push_uart_rx_paced_with_error(
        &mut self,
        index: u8,
        byte: u8,
        error: Option<mimop::fault::UartLineError>,
    ) -> UartRxAccept {
        if index != 0 {
            return UartRxAccept::UnknownPort;
        }
        let routed = self.system.bus().usart3_routed(9);
        let u = self.system.bus().usart(UsartId::Usart3);
        if !routed || !u.rx_enabled() {
            return UartRxAccept::ReceiverDisabled;
        }
        let now = self.system.current_tick().0;
        if u.config(crate::usart::reg::CR3).unwrap_or(0) & (1 << 8) != 0
            && (u.rts_high() == Some(true) || self.next_rx_start > now)
        {
            return UartRxAccept::QueueFull {
                retry_tick: self.next_rx_start.max(now.saturating_add(1)),
            };
        }
        let Some(duration) = u.rx_frame_ticks() else {
            return UartRxAccept::BaudUnconfigured;
        };
        let start = self.system.current_tick().0.max(self.next_rx_start);
        let accepted = match error {
            Some(e) => self
                .system
                .push_rx_error(UsartId::Usart3, byte.into(), e, Tick(start)),
            None => self
                .system
                .push_rx(UsartId::Usart3, byte.into(), Tick(start)),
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
impl<M: Model> EthernetHost for Mb1364<M> {
    fn link(&self) -> Option<mimop::ethernet::Link> {
        self.system.bus().ethernet_link()
    }
    fn cable_plugged(&self) -> bool {
        self.system.bus().ethernet_plugged()
    }
    fn set_cable(&mut self, plugged: bool) {
        if plugged {
            self.plug_ethernet();
        } else {
            self.unplug_ethernet();
        }
    }
    fn push_frame(&mut self, data: Vec<u8>) -> Result<(), PushError> {
        self.push_ethernet_frame(data)
    }
    fn take_lost_frames(&mut self) -> Option<LostFrames> {
        self.system.bus_mut().take_lost_frames()
    }
    fn take_frames(&mut self) -> Vec<EthernetFrame> {
        self.take_ethernet_frames()
    }
}

impl<M: Model> BoardInput for Mb1364<M> {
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
            .usart_mut(UsartId::Usart3)
            .set_rx_baud(hz, baud);
    }
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        if index == 0 && self.system.bus().usart3_routed(9) {
            self.system.inject_rx(UsartId::Usart3, byte.into());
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
    fn ethernet(&mut self) -> Option<&mut dyn EthernetHost> {
        self.system.bus().ethernet_pads()?;
        Some(self)
    }
    fn fault_capabilities(&self) -> mimop::fault::FaultCapabilities {
        use mimop::fault::{FaultCapabilities, MemRegion, UartLineError::*};
        FaultCapabilities {
            registers: vec![(0, mimop::fault::arm_register_names())],
            flash: vec![MemRegion {
                name: "FLASH".into(),
                base: FLASH_BASE.into(),
                len: FLASH_SIZE.into(),
            }],
            sram: Stm32h743System::sram_fault_regions(),
            uart_rx_errors: vec![(0, vec![Framing, Parity, Noise, Break])],
            watchdog_reset: true,
            dma_channels: 0,
        }
    }
    fn inject_fault(&mut self, fault: &mimop::fault::Fault) -> Result<(), InputError> {
        use mimop::fault::Fault;
        match fault {
            mimop::fault::Fault::WatchdogReset => {
                self.system
                    .inject_watchdog_reset()
                    .map_err(InputError::InvalidArgument)?;
                self.apply_inputs();
                Ok(())
            }
            Fault::RegXor { core, reg, xor } => self.system.inject_reg_xor(*core, reg, *xor),
            Fault::FlashXor { addr, xor } => self.system.inject_flash_xor(*addr, *xor),
            Fault::SramXor { addr, xor } => self.system.inject_sram_xor(*addr, *xor),
            _ => Err(InputError::Unsupported(fault.kind_name().into())),
        }
    }
    fn input_capabilities(&self) -> InputCapabilities {
        InputCapabilities {
            gpio_drive_mask: u64::MAX,
            gpio_drive_upper: UPPER,
            buttons: vec!["B1".into()],
            adc_channels: ADC_PADS.iter().fold(0, |mask, &(ch, _)| mask | (1 << ch)),
            paced_uart_ports: 1,
            ethernet: self.system.bus().ethernet_pads().is_some(),
            usb: true,
            can: 2,
            supplies: Vec::new(),
            reset: true,
        }
    }
    fn set_adc_voltage(&mut self, channel: u8, volts: f64) -> Result<(), InputError> {
        if ((250..=252).contains(&channel) || (200..207).contains(&channel)) && volts.is_finite() {
            self.system
                .bus_mut()
                .set_analog_internal(channel, Some((volts.clamp(0., 3.3) * 1000.).round() as u32));
            return Ok(());
        }
        let i = adc::index(channel)
            .filter(|_| volts.is_finite())
            .ok_or_else(|| InputError::InvalidArgument(format!("ADC {channel} voltage {volts}")))?;
        let mv = Some((volts.clamp(0., 3.3) * 1000.).round() as u32);
        self.system
            .set_adc_pad(ADC_PADS[i].1, mv)
            .map_err(|e| InputError::InvalidArgument(e.into()))?;
        self.host_adc[i] = mv;
        Ok(())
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
        1 << M::BUTTON
    }
    fn set_button(&mut self, name: &str, pressed: bool) -> Result<(), InputError> {
        if !name.eq_ignore_ascii_case("B1") && !name.eq_ignore_ascii_case("user") {
            return Err(InputError::InvalidArgument(format!("button {name}")));
        }
        self.button_pressed = pressed;
        self.apply_inputs();
        Ok(())
    }
    fn attach_memory(
        &mut self,
        m: &mimop::components::component::MemorySpec,
    ) -> Result<(), InputError> {
        use crate::bus::ExternalMemory;
        let image = m.contents().map_err(InputError::InvalidArgument)?;
        let bus = self.system.bus_mut();
        match m.kind.as_str() {
            "sram" => bus.attach_fmc(m.bank, ExternalMemory::sram(image)),
            "nor" => bus.attach_fmc(m.bank, ExternalMemory::nor(image)),
            "nand" if m.bank == 1 => bus.attach_nand(image),
            "sdram" => bus.attach_sdram(m.bank, image),
            _ => Err("unsupported external memory or bank"),
        }
        .map_err(|e| InputError::InvalidArgument(e.into()))
    }
    fn bus_component_support(&self) -> bool {
        true
    }
    fn attach_bus_component(&mut self, spec: &BusComponentSpec) -> Result<usize, InputError> {
        self.attach_wired(spec).map_err(InputError::InvalidArgument)
    }

    fn reset(&mut self) -> Result<(), InputError> {
        self.system.reset().map_err(InputError::InvalidArgument)?;
        self.apply_inputs();
        Ok(())
    }
}
impl<M: Model> Mb1364<M> {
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
        let mut output = 0;
        let mut output_enable = 0;
        let ports = if upper { HIGH_PORTS } else { LOW_PORTS };
        for &(index, port) in ports {
            let gpio = &self.system.bus().gpio(port);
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
impl<M: Model> BoardSignals for Mb1364<M> {
    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        if index != 0 {
            return Vec::new();
        }
        self.take_vcp_tx()
            .into_iter()
            .filter_map(|f| u8::try_from(f.data).ok())
            .collect()
    }
    fn led_states(&self) -> LedStates {
        LedStates::Independent(self.leds())
    }
    fn pin_functions(&self, pin: u8) -> Vec<mimop::board_io::PinFunction> {
        mimop_stm32_common::pin_functions::functions(crate::pin_functions::SIGNALS, pin)
    }
    fn selected_pin_functions(&self, pin: u8) -> u32 {
        port_at(usize::from(pin / 16)).map_or(0, |port| {
            mimop_stm32_common::pin_functions::selected(
                crate::pin_functions::SIGNALS,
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

    fn analog_output_millivolts(&self, pin: u8) -> Option<u32> {
        self.system.bus().analog_output_millivolts(pin)
    }
    fn host_adc_millivolts(&self, channel: u8) -> Option<u32> {
        if channel >= 200 {
            return self.system.bus().auxiliary_voltage(channel);
        }
        self.host_adc[adc::index(channel)?]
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
    fn uart_tx_line_config(&self, port: u8) -> Option<UartLineConfig> {
        (port == 0).then(|| self.uart_config(8)).flatten()
    }
    fn uart_rx_line_config(&self, port: u8) -> Option<UartLineConfig> {
        (port == 0).then(|| self.uart_config(9)).flatten()
    }
    fn signal_names(&self) -> Vec<(&str, u8)> {
        M::SIGNALS.to_vec()
    }
    fn pin_by_name(&self, name: &str) -> Option<u8> {
        if let Some((_, pin)) = M::SIGNALS
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name.trim()))
        {
            return Some(*pin);
        }
        let n = name.trim().to_ascii_uppercase();
        if M::SIGNALS.is_empty() {
            match n.as_str() {
                "LD1" | "LED" => return Some(M::LEDS[0]),
                "LD3" => return Some(M::LEDS[2]),
                "B1" | "USER" => return Some(M::BUTTON),
                "TX" | "VCP_TX" => return Some(VCP_TX_PIN),
                "RX" | "VCP_RX" => return Some(VCP_RX_PIN),
                _ => {}
            }
        }
        let lower = name.trim().to_ascii_lowercase();
        let digits = lower
            .strip_prefix("gpio_")
            .or_else(|| lower.strip_prefix("gpio"))
            .unwrap_or(&lower);
        if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return digits.parse::<u8>().ok().filter(|pin| Self::bonded(*pin));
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
            b'F' => 80,
            b'G' => 96,
            b'H' => 112,
            _ => return None,
        };
        let pin = n.get(2..)?.parse::<u8>().ok()?;
        (pin < 16 && Self::bonded(base + pin)).then_some(base + pin)
    }
    fn pin_label(&self, pin: u8) -> String {
        if pin < 64 || pin < 128 && UPPER & (1 << (pin - 64)) != 0 {
            format!("P{}{}", (b'A' + pin / 16) as char, pin % 16)
        } else {
            format!("gpio{pin}")
        }
    }
}

impl<M: Model> mimop::components::spi_target::SpiHost for Mb1364<M> {
    fn attach_spi(
        &mut self,
        target: Box<dyn mimop::components::spi_target::SpiTarget>,
    ) -> Result<usize, String> {
        mimop::components::bus_wiring::PinWiring::attach_spi_target(self, target)
    }
}

impl<M: Model> mimop::components::i2c_target::I2cHost for Mb1364<M> {
    fn attach_i2c(
        &mut self,
        target: Box<dyn mimop::components::i2c_target::I2cTarget>,
    ) -> Result<usize, String> {
        mimop::components::bus_wiring::PinWiring::attach_i2c_target(self, target)
    }
}
