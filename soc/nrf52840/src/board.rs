mod components;
use crate::{
    bus::{RAM, SIZE},
    system::System,
};
use mimop::{
    assert_dsl::MemWidth,
    board::{Board as BoardTrait, GpioSnapshot, LedStates, LoadResult, Registers},
    rtt_poller::{RttCapability, RttMemory, RttScanRange},
    time::Tick,
};
use mimop::{
    bus_component::{BusComponentInfo, BusComponentSpec},
    components::bus_wiring::PinWiring,
};
use mimop_cortex_m::v7m::{bus::PollBus, elf};
use std::marker::PhantomData;
pub trait Wiring: Sized {
    const QSPI: Option<[u8; 3]> = None;
    const USB: bool = false;
    fn connect(_board: &mut Board<Self>) {}
    const ID: &'static str;
    const BUTTONS: &'static [u8] = &[];
    const BUTTON_NAMES: &'static [(&'static str, u8)] = &[];
    const ALIASES: &'static [(&'static str, u8)] = &[];
    const VECTOR_FALLBACK: Option<u32> = None;
    const DIGITAL: &'static [u8] = &[];

    fn leds(low: u64) -> LedStates;
}
pub struct Board<W> {
    led_observer: Option<fn(u64, &str, bool)>,
    pub firmware_fingerprint: Option<[u8; 32]>,
    system: System,
    wiring: PhantomData<W>,
}
impl<W: Wiring> Default for Board<W> {
    fn default() -> Self {
        let mut system = System::default();
        system.bus.usb.wired = W::USB;
        if let Some(id) = W::QSPI {
            system.bus.attach_qspi(id)
        }
        system.bus.pullups = W::BUTTONS.iter().fold(0, |mask, p| mask | (1 << p));
        system.bus.inputs();
        let mut board = Self {
            system,
            wiring: PhantomData,
            firmware_fingerprint: None,
            led_observer: None,
        };
        W::connect(&mut board);
        board
    }
}
impl<W: Wiring> Board<W> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        self.firmware_fingerprint
    }
    pub fn set_firmware_fingerprint(&mut self, value: Option<[u8; 32]>) {
        self.firmware_fingerprint = value
    }
    pub fn observe_leds(&mut self, observer: fn(u64, &str, bool)) {
        self.led_observer = Some(observer)
    }
    /// Connect pairs of PSEL pins, in P0.00 through P1.15 order.
    pub fn wire_serial(&mut self, pairs: &[[u8; 2]]) -> Result<(), InputError> {
        let mut seen = 0u64;
        for &pin in pairs.iter().flatten() {
            if pin >= 48 || seen & (1 << pin) != 0 {
                return Err(InputError::InvalidArgument(
                    "invalid or repeated serial pin".into(),
                ));
            }
            seen |= 1 << pin;
        }
        self.system.bus.serial_wires = pairs.to_vec();
        self.system.bus.inputs();
        Ok(())
    }
    pub fn idle_deadline(&self) -> Option<u64> {
        self.system.idle_deadline()
    }
    pub fn soc_mut(&mut self) -> &mut System {
        &mut self.system
    }
    pub fn executed(&self) -> u64 {
        self.system.executed
    }
}
impl<W: Wiring> mimop::board::BoardDebug for Board<W> {
    fn cpu_registers(&self) -> Box<dyn Registers> {
        Box::new(self.system.cpu.reg.clone())
    }
    fn read_memory(&self, a: u64, w: MemWidth) -> Option<u64> {
        self.system
            .bus
            .peek(a.try_into().ok()?, w.byte_count() as usize)
            .map(u64::from)
    }
    fn profile(&self) -> mimop::board::Profile<'_> {
        mimop::board::Profile::Instructions(self.executed())
    }
}
impl<W: Wiring> BoardTrait for Board<W> {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        let mut system = System::default();
        let l = elf::load_elf_with_vector_fallback(&mut system.bus, data, W::VECTOR_FALLBACK)
            .map_err(|e| e.to_string())?;
        system.bus.analog = self.system.bus.analog;
        system.bus.identity = self.system.bus.identity;
        system.bus.supply = self.system.bus.supply;
        system.bus.regulated = self.system.bus.regulated;
        system.bus.temperature = self.system.bus.temperature;
        system.bus.pullups = self.system.bus.pullups;
        system.bus.inherit_usb(&mut self.system.bus);
        system.bus.keep_components(&mut self.system.bus);
        system.bus.keep_nor(&mut self.system.bus);
        system.bus.drive = self.system.bus.drive;
        system.bus.level = self.system.bus.level;
        system.bus.pressed = self.system.bus.pressed;
        system.bus.inputs();
        system.bus.boot_vectors = l.vector_base;
        system.boot();
        self.system = system;
        W::connect(self);
        self.firmware_fingerprint = Some(mimop::state::firmware_fingerprint(data));
        Ok(LoadResult {
            segments_loaded: l.segments_loaded,
            bytes_loaded: l.bytes_loaded,
            entry_point: l.entry,
        })
    }
    fn run_until(&mut self, end: Tick) {
        if let Some(observer) = self.led_observer {
            let mut last = active_low(&self.system);
            self.system.run(end, |s| {
                let current = active_low(s);
                report::<W>(observer, s.tick.0, last, current);
                last = current
            });
        } else {
            self.system.run(end, |_| {})
        }
    }
    fn step_one(&mut self) -> bool {
        self.run_until(Tick(self.system.tick.0.saturating_add(1)));
        !self.is_halted()
    }
    fn current_tick(&self) -> Tick {
        self.system.tick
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
    fn sys_clk_hz(&self) -> u64 {
        64_000_000
    }
    fn is_halted(&self) -> bool {
        self.system.halt.is_some()
    }
    fn halt_reason(&self) -> Option<&str> {
        self.system.halt.as_deref()
    }

    fn rtt_capability(&mut self) -> Option<RttCapability<'_>> {
        Some(RttCapability {
            scan_range: RttScanRange {
                sram_base: RAM,
                sram_size: SIZE,
            },
            memory: self,
        })
    }
    fn debug_summary(&self) -> String {
        format!(
            "nRF52840 tick={} pc={:#x} instructions={} {}",
            self.system.tick.0,
            self.system.cpu.pc(),
            self.executed(),
            self.halt_reason().unwrap_or("")
        )
    }
}

impl<W> RttMemory for Board<W> {
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        let Some(src) = self.system.bus.ram.get(addr.wrapping_sub(RAM) as usize..) else {
            return 0;
        };
        let n = src.len().min(buf.len());
        buf[..n].copy_from_slice(&src[..n]);
        n
    }
    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
        let Some(dst) = self
            .system
            .bus
            .ram
            .get_mut(addr.wrapping_sub(RAM) as usize..)
        else {
            return 0;
        };
        let n = dst.len().min(data.len());
        dst[..n].copy_from_slice(&data[..n]);
        n
    }
}

use mimop::board_io::{
    BoardInput, BoardSignals, GpioDrive, I2cResult, I2cTransfer, InputCapabilities, InputError,
    SpiResult, SpiTransfer, default_pin_by_name,
};
impl<W: Wiring> Board<W> {
    fn apply(&mut self) {
        let old = active_low(&self.system);
        self.system.bus.inputs();
        self.system.sync();
        if let Some(observer) = self.led_observer {
            report::<W>(observer, self.system.tick.0, old, active_low(&self.system))
        }
    }
    fn button(name: &str) -> Option<u8> {
        if let Some((_, pin)) = W::BUTTON_NAMES
            .iter()
            .find(|(button, _)| button.eq_ignore_ascii_case(name))
        {
            return Some(*pin);
        }
        let n = name
            .strip_prefix("BUTTON")
            .or_else(|| name.strip_prefix('B'))?
            .parse::<usize>()
            .ok()?;
        W::BUTTONS.get(n.checked_sub(1)?).copied()
    }
}
impl<W: Wiring> BoardInput for Board<W> {
    fn spi_transfer(&mut self, x: SpiTransfer) -> Result<(), InputError> {
        self.system.bus.spi_transfer(x)
    }
    fn take_spi_result(&mut self) -> Option<SpiResult> {
        self.system.bus.host.spi.pop_front()
    }
    fn i2c_transfer(&mut self, x: I2cTransfer) -> Result<(), InputError> {
        self.system.bus.i2c_transfer(x)
    }
    fn take_i2c_result(&mut self) -> Option<I2cResult> {
        self.system.bus.host.i2c.pop_front()
    }
    fn usb(&mut self) -> Option<&mut dyn mimop::usb::UsbHost> {
        W::USB.then_some(&mut self.system)
    }
    fn push_uart_rx(&mut self, i: u8, b: u8) {
        self.system.bus.receive(i, b, false);
        self.system.sync()
    }
    fn push_uart_rx_paced(&mut self, i: u8, b: u8) -> mimop::board::UartRxAccept {
        self.system.bus.receive(i, b, true)
    }
    fn set_uart_rx_baud_override(&mut self, i: u8, rate: Option<u32>) {
        if let Some(u) = self.system.bus.uart.get_mut(i as usize) {
            u.rate = rate.filter(|r| *r > 0)
        }
    }

    fn bus_component_support(&self) -> bool {
        true
    }
    fn attach_bus_component(&mut self, spec: &BusComponentSpec) -> Result<usize, InputError> {
        self.attach_wired(spec).map_err(InputError::InvalidArgument)
    }
    fn input_capabilities(&self) -> InputCapabilities {
        InputCapabilities {
            paced_uart_ports: 3,
            usb: W::USB,
            adc_channels: 255,
            gpio_drive_mask: (1 << 48) - 1,
            gpio_drive_upper: 0,
            buttons: if W::BUTTON_NAMES.is_empty() {
                (1..=W::BUTTONS.len()).map(|i| format!("B{i}")).collect()
            } else {
                W::BUTTON_NAMES
                    .iter()
                    .map(|(name, _)| (*name).to_owned())
                    .collect()
            },
            reset: true,
            ..Default::default()
        }
    }
    fn set_temperature(&mut self, celsius: f64) -> Result<(), InputError> {
        self.system.bus.set_temperature(celsius)
    }
    fn set_adc_voltage(&mut self, channel: u8, volts: f64) -> Result<(), InputError> {
        if channel >= 8 || !volts.is_finite() {
            return Err(InputError::InvalidArgument(format!(
                "ADC {channel} voltage {volts}"
            )));
        }
        self.system.bus.analog[channel as usize] =
            Some((volts.clamp(0., 3.3) * 1000.).round() as u32);
        self.system.bus.analog_changed();
        self.system.sync();
        Ok(())
    }
    fn drive_gpio(&mut self, pin: u8, level: Option<bool>) -> Result<(), InputError> {
        if pin >= 48 {
            return Err(InputError::InvalidArgument(format!("GPIO {pin}")));
        }
        let bit = 1 << pin;
        let bus = &mut self.system.bus;
        let held = bus.reset_held();
        bus.drive = (bus.drive & !bit) | (u64::from(level.is_some()) << pin);
        bus.level = (bus.level & !bit) | (u64::from(level == Some(true)) << pin);
        if !held && bus.reset_held() {
            return self.reset();
        }
        self.apply();
        Ok(())
    }
    fn button_gpio_mask(&self) -> u64 {
        W::BUTTONS.iter().fold(0, |mask, p| mask | (1 << p))
    }
    fn set_button(&mut self, name: &str, pressed: bool) -> Result<(), InputError> {
        let pin = Self::button(&name.to_ascii_uppercase())
            .ok_or_else(|| InputError::InvalidArgument(format!("button {name}")))?;
        let bus = &mut self.system.bus;
        bus.pressed = (bus.pressed & !(1 << pin)) | (u64::from(pressed) << pin);
        self.apply();
        Ok(())
    }
    fn reset(&mut self) -> Result<(), InputError> {
        self.system.bus.pin_reset();
        self.system.boot();
        self.system.halt = None;
        self.apply();
        Ok(())
    }
}
impl<W: Wiring> BoardSignals for Board<W> {
    fn host_adc_millivolts(&self, channel: u8) -> Option<u32> {
        self.system
            .bus
            .analog
            .get(channel as usize)
            .copied()
            .flatten()
    }
    fn uart_tx_line_config(&self, i: u8) -> Option<mimop::board_io::UartLineConfig> {
        let u = self.system.bus.uart.get(i as usize)?;
        (u.mode != 0 && u.pins[1] < 48).then(|| u.line())
    }
    fn uart_rx_line_config(&self, i: u8) -> Option<mimop::board_io::UartLineConfig> {
        let u = self.system.bus.uart.get(i as usize)?;
        u.accept().then(|| u.line())
    }
    fn drain_uart_tx(&mut self, i: u8) -> Vec<u8> {
        self.system
            .bus
            .uart
            .get_mut(i as usize)
            .map(|u| std::mem::take(&mut u.output))
            .unwrap_or_default()
    }
    fn bus_components(&self) -> Vec<BusComponentInfo> {
        self.wired_info()
    }
    fn framebuffer(&self) -> Option<mimop::board_io::Framebuffer<'_>> {
        self.system
            .bus
            .master
            .iter()
            .flat_map(|m| m.spi.components())
            .find_map(|a| match &a.model {
                mimop::components::spi_target::SpiComponent::St7789(d) => Some(d.frame()),
                _ => None,
            })
    }
    fn pin_functions(&self, pin: u8) -> Vec<mimop::board_io::PinFunction> {
        if pin >= 48 {
            return Vec::new();
        }
        crate::bus::pin_functions::functions(pin)
    }
    fn selected_pin_functions(&self, pin: u8) -> u32 {
        if pin >= 48 {
            return 0;
        }
        self.system.bus.selected_functions(pin)
    }
    fn gpio_output_state(&self) -> GpioSnapshot {
        let (output_enable, output) = self.system.bus.outputs();
        GpioSnapshot {
            output_enable,
            output,
            pin_count: 48,
        }
    }
    fn led_states(&self) -> LedStates {
        let g = self.gpio_output_state();
        W::leds(!g.output & g.output_enable)
    }

    fn gpio_pad_levels(&self) -> Option<u64> {
        Some(self.system.bus.pads)
    }
    fn external_gpio_drive(&self) -> GpioDrive {
        GpioDrive {
            drive: self.system.bus.drive,
            level: self.system.bus.level,
        }
    }
    fn signal_names(&self) -> Vec<(&str, u8)> {
        W::ALIASES.to_vec()
    }
    fn pin_by_name(&self, name: &str) -> Option<u8> {
        let s = name.trim().to_ascii_uppercase();
        if let Some((_, pin)) = W::ALIASES.iter().find(|(label, _)| *label == s) {
            return Some(*pin);
        }
        if let Some(idx) = s.strip_prefix('D') {
            return W::DIGITAL.get(idx.parse::<usize>().ok()?).copied();
        }
        if s.starts_with('P')
            && let Some((port, pin)) = s.split_once(['.', '_'])
        {
            let n = pin.parse::<u8>().ok()?;
            return match port {
                "P0" if n < 32 => Some(n),
                "P1" if n < 16 => Some(n + 32),
                _ => None,
            };
        }
        Self::button(&s).or_else(|| default_pin_by_name(&s).filter(|&p| p < 48))
    }
    fn pin_label(&self, pin: u8) -> String {
        format!("P{}_{:02}", pin / 32, pin % 32)
    }
}

use mimop::state::{SaveState, StateCodec, StateError, StateMeta, decode_state, encode_state_with};
const SCHEMA: u32 = 9;
impl<W: Wiring> SaveState for Board<W> {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        encode_state_with(
            StateMeta {
                id: W::ID,
                variant: &[],
                schema_version: SCHEMA,
                firmware_fingerprint: self.firmware_fingerprint,
            },
            &self.system,
            codec,
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, mut system) = decode_state::<System>(bytes, W::ID, SCHEMA)?;
        if system.bus.usb.wired != W::USB
            || system.bus.nor_id() != self.system.bus.nor_id()
            || !header.variant.is_empty()
            || system.bus.pullups != self.system.bus.pullups
            || (system.bus.boot_vectors != 0 && W::VECTOR_FALLBACK != Some(system.bus.boot_vectors))
        {
            return Err(StateError::InvalidState("nRF board wiring".into()));
        }
        mimop::state::RestoreState::validate_restored(&system.bus.usb.host)?;
        mimop::usb::link::Controller::schedule_usb(&mut system.bus);
        system.validate()?;
        for port in system.bus.master.iter() {
            use mimop::state::RestoreState;
            port.spi.validate_restored()?;
            port.i2c.validate_restored()?;
        }
        let candidate = Self {
            system,
            led_observer: None,
            firmware_fingerprint: None,
            wiring: PhantomData,
        };
        candidate
            .validate_wired()
            .map_err(|_| StateError::InvalidState("nRF component wiring".into()))?;
        let system = candidate.system;
        self.system = system;
        W::connect(self);
        self.firmware_fingerprint = header.firmware_fingerprint;
        Ok(())
    }
}

fn active_low(s: &System) -> u64 {
    let (dir, out) = s.bus.outputs();
    dir & !out
}
fn report<W: Wiring>(observer: fn(u64, &str, bool), tick: u64, old: u64, new: u64) {
    if old != new {
        for &(name, pin) in W::ALIASES {
            if (old ^ new) & (1 << pin) != 0 {
                observer(tick, name, new & (1 << pin) != 0)
            }
        }
    }
}

#[test]
fn connects_custom_wiring() {
    struct Panel;
    impl Wiring for Panel {
        const ID: &'static str = "panel";
        fn leds(_: u64) -> LedStates {
            LedStates::Quad([false; 4])
        }
        fn connect(board: &mut Board<Self>) {
            board.observe_leds(|_, _, _| {});
        }
    }
    assert!(Board::<Panel>::new().led_observer.is_some());
}

#[test]
fn replay_tied_device_deadlines_from_sleep() {
    use mimop::bus::BusAccessor;
    use mimop_cortex_m::v7m::elf::ElfTarget;
    struct TestBoard;
    impl Wiring for TestBoard {
        const ID: &'static str = "nrf52840-dk";
        fn leds(_: u64) -> LedStates {
            LedStates::Quad([false; 4])
        }
    }
    let mut a = Board::<TestBoard>::new();
    let bus = &mut a.system.bus;
    bus.load_flash(0, &[0x30, 0xbf]);
    for (address, value) in [
        (0x4001e504, 1),
        (0x8000, 0x55),
        (0x4000d000, 1),
        (0x4000c000, 1),
        (0x40010504, 15),
        (0x40010000, 1),
        (RAM, 0x8100),
        (0x4001c500, 1),
        (0x4001c508, 512),
        (0x4001c560, 13),
        (0x4001c520, RAM),
        (0x4001c524, 1),
        (0x4001c008, 1),
        (0x40007500, 1),
        (0x40007510, 1),
        (0x4000762c, RAM + 4),
        (0x40007630, 1),
        (0x40007000, 1),
        (0x40007004, 1),
    ] {
        bus.write32(&(), address, value).unwrap()
    }
    a.set_adc_voltage(0, 1.8).unwrap();
    a.run_until(Tick(100));
    let save = |b: &Board<TestBoard>| b.save_state_with(StateCodec::Postcard).unwrap();
    let mut b = Board::<TestBoard>::new();
    b.restore_state(&save(&a)).unwrap();
    for t in [2048, 2624, 10000] {
        while a.current_tick() < Tick(t) {
            assert!(a.step_one(), "{}", a.debug_summary());
        }
        b.run_until(Tick(t));
        assert!(save(&a) == save(&b));
    }
    assert_eq!(a.system.bus.peek(RAM + 4, 2), Some(512));
    assert_eq!(a.system.bus.peek(0x8000, 4), Some(0x55));
}

#[cfg(test)]
struct UsbBoard;
#[cfg(test)]
impl Wiring for UsbBoard {
    const ID: &'static str = "nrf52840-dk";
    const USB: bool = true;
    fn leds(_: u64) -> LedStates {
        LedStates::Quad([false; 4])
    }
}
#[test]
fn usb_ppi_across_restore() {
    use mimop::bus::BusAccessor;
    use mimop_cortex_m::v7m::elf::ElfTarget;
    const TIMER: u32 = 0x40008000;
    const USB: u32 = 0x40027000;
    const POWER: u32 = 0x40000000;
    const PPI: u32 = 0x4001f000;
    let mut a = Board::<UsbBoard>::new();
    let bus = &mut a.system.bus;
    bus.load_flash(0, &[0x30, 0xbf]);
    for (o, v) in [
        (TIMER + 0x504, 1),
        (TIMER, 1),
        (USB + 0x500, 1),
        (USB + 0x510, 3),
        (USB + 0x614, RAM),
        (USB + 0x618, 4),
    ] {
        bus.write32(&(), o, v).unwrap();
    }
    for (i, (event, task)) in [
        (POWER + 0x11c, TIMER + 8),
        (POWER + 0x120, TIMER + 8),
        (POWER + 0x124, USB + 8),
        (USB + 0x104, TIMER + 8),
        (USB + 0x10c, TIMER + 8),
    ]
    .into_iter()
    .enumerate()
    {
        let ch = PPI + 0x510 + 8 * i as u32;
        bus.write32(&(), ch, event).unwrap();
        bus.write32(&(), ch + 4, task).unwrap();
    }
    bus.write32(&(), PPI + 0x500, 31).unwrap();
    a.usb().unwrap().set_cable(true);
    let save = |b: &Board<UsbBoard>| b.save_state_with(StateCodec::Postcard).unwrap();
    for (tick, count) in [(100, 1), (641, 1), (648, 2), (658, 3)] {
        let mut b = Board::<UsbBoard>::new();
        b.restore_state(&save(&a)).unwrap();
        a.run_until(Tick(tick));
        while b.current_tick() < Tick(tick) {
            assert!(b.step_one());
        }
        assert!(save(&a) == save(&b));
        let bus = &mut a.system.bus;
        bus.write32(&(), TIMER + 0x40, 1).unwrap();
        assert_eq!(bus.read32(&(), TIMER + 0x540).unwrap(), count);
    }
    assert_eq!(a.system.bus.read32(&(), USB + 0x61c).unwrap(), 4);
    a.usb().unwrap().set_cable(false);
    a.usb().unwrap().set_cable(true);
    a.run_until(Tick(664));
    let bus = &mut a.system.bus;
    bus.write32(&(), TIMER + 0x40, 1).unwrap();
    assert_eq!(bus.read32(&(), TIMER + 0x540).unwrap(), 5);
}

// nRF52840 PS, SPIS — EasyDMA and TWIS — Clock stretching.
#[cfg(test)]
mod target_replay {
    use super::*;
    use mimop::bus::BusAccessor;
    use mimop_cortex_m::v7m::elf::ElfTarget;
    use proptest::prelude::*;
    struct TestBoard;
    impl Wiring for TestBoard {
        const ID: &'static str = "nrf52840-dk";
        fn leds(_: u64) -> LedStates {
            LedStates::Quad([false; 4])
        }
    }
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(8))]
        // PS §5.4.3.24, DDI0553B.n F1.2.10.
        #[test]
        fn swo_replay(cut in 1..99u64,word in any::<u32>()){
            let mut a=Board::<TestBoard>::new();
            a.system.bus.load_flash(0,&[0x30,0xbf]);
            for (addr,value) in [(0x4000055c,0x10000u32),(0xe000edfc,1<<24),(0xe00400f0,2),(0xe0000e80,1),(0xe0000e00,1),(0xe0000000,word)]{
                assert!(mimop_cortex_m::bmp::Machine::bus_write(&mut a.system,addr,&value.to_le_bytes()));
            }
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(100){assert!(a.step_one())}
            b.run_until(Tick(100));
            prop_assert!(save(&a)==save(&b));
            prop_assert_eq!(&b.system.bus.take_swo()[1..],&word.to_le_bytes());
        }
        // PS §4.8.5, Arm DDI0553B.n F1.2.2. Restore between SWO edges during a store loop.
        #[test]
        fn dwt_stream_replay(cut in 1..180u64, initial in any::<u32>()) {
            use mimop::debug::DebugTarget;
            use mimop_cortex_m::bmp::Machine;
            let mut a = Board::<TestBoard>::new();
            a.system.bus.load_flash(0, &[1, 0x60, 1, 0x31, 0xfc, 0xe7]);
            a.system.write_register(0, 0, RAM);
            a.system.write_register(0, 1, initial);
            for (addr, value) in [
                (0x4000055c, 0x10000u32), (0xe000edfc, 1 << 24), (0xe00400f0, 2),
                (0xe0001000, 0x401), (0xe0000e80, 0xd080f), (0xe0001020, RAM),
                (0xe0001028, 0x803),
            ] {
                assert!(a.system.bus_write(addr, &value.to_le_bytes()));
            }
            let save = |b: &Board<TestBoard>| b.save_state_with(StateCodec::Postcard).unwrap();
            a.run_until(Tick(cut));
            let mut b = Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick() < Tick(240) { assert!(a.step_one()) }
            b.run_until(Tick(240));
            prop_assert!(save(&a) == save(&b));
            let bytes = b.system.bus.take_swo();
            prop_assert_eq!(bytes[6], 0x8f);
            prop_assert_eq!(&bytes[7..11], &initial.to_le_bytes());
        }
        // PS §§4.8.2.1.2–3, 4.5. Use tERASEALL as the CTRL-AP recovery time.
        #[test]
        fn ctrl_erase_replay(left in 1..500u64){
            use mimop_cortex_m::bmp::Machine;
            let mut a=Board::<TestBoard>::new();
            a.system.ap_register(1,4,Some(1)).unwrap().unwrap();
            let end=Tick(169*64000);
            a.run_until(Tick(end.0-left));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<end {assert!(a.step_one())}
            b.run_until(end);
            prop_assert!(save(&a)==save(&b));
            prop_assert_eq!(b.system.ap_register(1,8,None),Some(Ok(0)));
        }
        // PS v1.1 §6.35.7.3.
        #[test]
        fn usb_suspend_replay(cut in 2..490u64,wait in 50..200u64){
            let mut a=Board::<UsbBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf]);
            bus.write32(&(),0x40000000,1).unwrap();
            a.usb().unwrap().set_cable(true);
            a.run_until(Tick(100000));
            let base=0x40027000;
            for o in [0x500,0x504]{a.system.bus.write32(&(),base+o,1).unwrap()}
            a.system.usb_suspend(wait,500).unwrap();
            for (o,v) in [(0x52c,1),(0x52c,0),(0x508,1),(0x58,1)]{a.system.bus.write32(&(),base+o,v).unwrap()}
            a.run_until(Tick(100000+cut));
            prop_assert_eq!(a.system.usb_wakeup_asserted(),cut>=wait);
            let save=|b:&Board<UsbBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<UsbBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(100800) {assert!(a.step_one())}
            b.run_until(Tick(100800));
            prop_assert!(!b.system.usb_wakeup_asserted());
            prop_assert!(save(&a)==save(&b));
        }
        // PS v1.1 §6.35.11.
        #[test]
        fn iso_replay(cut in 2..500u64,len in 501..1024u32){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf]);
            for (o,v) in [(0x500,1),(0x510,256),(0x6a0,RAM),(0x6a4,len),(0x24,1)]{bus.write32(&(),0x40027000+o,v).unwrap()}
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(1100) {assert!(a.step_one())}
            b.run_until(Tick(1100));
            prop_assert!(save(&a)==save(&b));
        }
        #[test]
        // PS v1.1 §§6.11.2–7.
        fn i2s_replay(cut in 20..500u64,word in any::<u32>()){
            let mut a=Board::<TestBoard>::new();
            a.attach_bus_component(&"audio,ck=P0.01,ws=P0.02,sdout=P0.03".parse().unwrap()).unwrap();
            prop_assert!(!a.bus_components()[0].routed);
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf]);
            bus.write32(&(),RAM,word).unwrap();
            for (o,v) in [(0x50c,1),(0x518,0),(0x540,RAM),(0x550,1),(0x564,1),(0x568,2),(0x570,3),(0x500,1),(0,1)]{bus.write32(&(),0x40025000+o,v).unwrap()}
            prop_assert!(a.bus_components()[0].routed);
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            prop_assert!(b.bus_components()[0].ever_routed);
            while a.current_tick()<Tick(1100) {assert!(a.step_one())}
            b.run_until(Tick(1100));
            prop_assert!(save(&a)==save(&b));
        }
        #[test]
        // PS v1.1 §6.19.
        fn qspi_replay(cut in 1..500u64,key in any::<u32>()){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.attach_qspi([0x85,0x60,0x15]);bus.load_flash(0,&[0x30,0xbf]);
            for (r,v) in [(RAM,key),(0x40029500,1),(0x40029000,1)]{bus.write32(&(),r,v).unwrap()}
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.system.bus.attach_qspi([0x85,0x60,0x15]);
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(600) {assert!(a.step_one())}
            b.run_until(Tick(600));
            prop_assert!(save(&a)==save(&b));
        }
        #[test]
        // PS v1.1 §6.15.
        fn pdm_replay(cut in 1..7800u64,key in any::<u32>()){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.push_pdm_frame(key as i16,(key>>16)as i16);bus.load_flash(0,&[0x30,0xbf]);
            for (r,v) in [(RAM,key),(0x4001d500,1),(0x4001d560,RAM),(0x4001d564,4),(0x4001d000,1)]{bus.write32(&(),r,v).unwrap()}
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(10000) {assert!(a.step_one())}
            b.run_until(Tick(10000));
            prop_assert!(save(&a)==save(&b));
        }
        #[test]
        // PS v1.1 §6.14.
        fn nfc_replay(cut in 1..31000u64,key in any::<u32>()){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.set_nfc_field(true);bus.load_flash(0,&[0x30,0xbf]);
            for (r,v) in [(RAM,key),(0x40005590,key),(0x40005000,1)]{bus.write32(&(),r,v).unwrap()}
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(35000) {assert!(a.step_one())}
            b.run_until(Tick(35000));
            prop_assert!(save(&a)==save(&b));
        }
        #[test]
        // PS v1.1 §6.6.
        fn cc310_replay(cut in 1..50u64,key in any::<u32>()){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf]);
            for (r,v) in [(RAM,key),(0x5002a500,1),(0x5002ba60,2),(0x5002ba50,key)]{bus.write32(&(),r,v).unwrap()}
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            for board in [&mut a,&mut b]{for i in 1..4{board.system.bus.write32(&(),0x5002ba50+i*4,key).unwrap()}}
            while a.current_tick()<Tick(100) {assert!(a.step_one())}
            b.run_until(Tick(100));
            prop_assert!(save(&a)==save(&b));
        }
        #[test]
        // PS v1.1 §6.28.
        fn temperature_replay(cut in 1..2300u64,key in -160i32..=340){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.set_temperature(f64::from(key)/4.).unwrap();bus.load_flash(0,&[0x30,0xbf]);
            bus.write32(&(),0x4000c000,1).unwrap();
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(10000) {assert!(a.step_one())}
            b.run_until(Tick(10000));
            prop_assert!(save(&a)==save(&b));
        }
        #[test]
        // PS v1.1 §6.20.
        fn radio_replay(cut in 10900..11800u64,key in any::<u32>()){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf]);
            for (r,v) in [(RAM,key),(0x40001504,RAM),(0x40001518,0x304ff),(0x40001200,3),(0x40001000,1)]{bus.write32(&(),r,v).unwrap()}
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(14000) {assert!(a.step_one())}
            b.run_until(Tick(14000));
            prop_assert!(save(&a)==save(&b));
        }
        #[test]
        // PS §6.4.4. Restore after the first byte and before the last.
        fn ccm_dma_replay(cut in 4737..8319u64, key in any::<u32>()) {
            let mut a = Board::<TestBoard>::new();
            let bus = &mut a.system.bus;
            bus.load_flash(0, &[0x30, 0xbf]);
            for (r, v) in [
                (RAM, key), (RAM+64, 0x0600080f),
                (0x4000f500, 2), (0x4000f504, 0), (0x4000f508, RAM), (0x4000f50c, RAM+64),
                (0x4000f510, RAM+128), (0x4000f514, RAM+256), (0x4000f200, 1), (0x4000f000, 1),
            ] { bus.write32(&(), r, v).unwrap() }
            a.run_until(Tick(cut));
            let save = |b: &Board<TestBoard>| b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b = Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick() < Tick(8400) { assert!(a.step_one()) }
            b.run_until(Tick(8400));
            prop_assert!(save(&a) == save(&b));
            prop_assert_eq!(b.system.bus.read32(&(), 0x4000f104).unwrap(), 1);
        }
        #[test]
        // PS v1.1 §6.4.5. Restore across READY, PPI, ADDRESS and ENDKSGEN.
        fn ccm_replay(cut in 8900..13600u64,key in any::<u32>()){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf]);
            for (r,v) in [
                (RAM,key),(RAM+64,0x0600010f),
                (0x4000f500,2),(0x4000f504,0),(0x4000f508,RAM),(0x4000f50c,RAM+64),
                (0x4000f510,RAM+128),(0x4000f514,RAM+256),(0x4000f200,1),
                (0x4001f500,1<<24),(0x40001504,RAM+128),(0x40001510,3),
                (0x40001514,0x100108),(0x40001518,0x300ff),(0x40001200,3),(0x40001000,1)
            ]{bus.write32(&(),r,v).unwrap()}
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(16000) {assert!(a.step_one())}
            b.run_until(Tick(16000));
            prop_assert!(save(&a)==save(&b));
        }
        #[test]
        // PS v1.1 §6.2.
        fn aar_replay(cut in 1..440u64,key in any::<u32>()){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf]);
            for (r,v) in [(RAM,key),(0x4000f500,3),(0x4000f508,RAM),(0x4000f510,RAM+32),(0x4000f514,RAM+64),(0x4000f000,1)]{bus.write32(&(),r,v).unwrap()}
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(500) {assert!(a.step_one())}
            b.run_until(Tick(500));
            prop_assert!(save(&a)==save(&b));
        }
        #[test]
        // PS v1.1 §6.7.
        fn ecb_replay(cut in 1..460u64,key in any::<u32>()){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf]);
            for (r,v) in [(RAM,key),(0x4000e504,RAM),(0x4000e000,1)]{bus.write32(&(),r,v).unwrap()}
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(500) {assert!(a.step_one())}
            b.run_until(Tick(500));
            prop_assert!(save(&a)==save(&b));
        }
        #[test]
        // PS v1.1 §§5.3.3, 6.12, 6.12.4.
        fn analog_wake_replay(delay in 1..320u64){
            use mimop::board_io::BoardInput;
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0xfe,0xe7]);
            for (o,v) in [(0x508,3),(0x520,1),(0x500,1),(0,1)]{
                bus.write32(&(),0x40013000+o,v).unwrap();
            }
            a.run_until(Tick(8960));
            a.system.bus.write32(&(),0x40000500,1).unwrap();
            a.system.sync();
            a.set_adc_voltage(0,2.0).unwrap();
            a.run_until(Tick(8960+delay));
            prop_assert_eq!(a.system.bus.read32(&(),0x40000400).unwrap(),0);
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(9280) {assert!(a.step_one())}
            b.run_until(Tick(9280));
            prop_assert!(save(&a)==save(&b));
            prop_assert_eq!(b.system.bus.read32(&(),0x40000400).unwrap(),1<<17);
            prop_assert_eq!(b.system.bus.read32(&(),0x40013500).unwrap(),0);
        }
        // PS v1.1 §6.18.3.
        #[test]
        fn encoder_replay(cut in 65..8000u64, phase in 0..4u64){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf]);
            for (o,v) in [(0x520,1),(0x524,0),(0x528,1),(0x500,1),(0,1)]{
                bus.write32(&(),0x40012000+o,v).unwrap();
            }
            a.run_until(Tick(cut));
            a.system.bus.drive=3;a.system.bus.level=phase;a.system.bus.inputs();
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(25000) {assert!(a.step_one())}
            b.run_until(Tick(25000));
            prop_assert!(save(&a)==save(&b));
        }
        // PS v1.1 §§6.8, 6.16. Replay a firmware trigger in flight from EGU0 to EGU5.
        #[test]
        fn egu_replay(channel in 0..16u32,cut in 1..4u64){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[1,0x60,0x30,0xbf]);
            a.system.cpu.write_reg(0,0x40014000+channel*4);
            a.system.cpu.write_reg(1,1);
            for (o,v) in [(0x510,0x40014100+channel*4),(0x514,0x4001903c),(0x500,1)]{
                bus.write32(&(),0x4001f000+o,v).unwrap();
            }
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(5) {assert!(a.step_one())}
            b.run_until(Tick(5));
            prop_assert!(save(&a)==save(&b));
            prop_assert_eq!(a.system.bus.read32(&(),0x4001913c).unwrap(),1);
        }
        // PS v1.1 §§4.3.3, 4.5.1.4, 5.3.6.2.
        #[test]
        fn reset_pin_replay(delay in 1..100u64){
            use mimop::board_io::BoardInput;
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0,0,4,32,9,0,0,0,0xfe,0xe7]);
            for addr in [0x10001200,0x10001204]{
                let bus=&mut a.system.bus;
                bus.write32(&(),0x4001e504,1).unwrap();
                bus.write32(&(),addr,18).unwrap();
                a.run_until(Tick(a.current_tick().0+2624));
                a.reset().unwrap();
                a.drive_gpio(18,Some(false)).unwrap();
                let count=a.system.executed;
                a.run_until(Tick(a.current_tick().0+1));
                prop_assert_eq!(a.system.executed==count,addr==0x10001204);
                if addr==0x10001200 {a.drive_gpio(18,None).unwrap();}
            }
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            let end=Tick(a.current_tick().0+delay);
            while a.current_tick()<end {assert!(a.step_one())}
            b.run_until(end);
            for board in [&mut a,&mut b]{board.drive_gpio(18,None).unwrap();prop_assert!(board.step_one());}
            prop_assert!(save(&a)==save(&b));
        }
        // PS v1.1 §§6.23.5–6.
        #[test]
        fn adc_scan_replay(cut in 390..700u64, burst in 0..2u32){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf]);
            for (o,v) in [(0x500,1),(0x510,1),(0x518,3|burst<<24),(0x520,2),(0x528,3|burst<<24),(0x5f4,1),(0x62c,RAM),(0x630,2),(0,1),(4,1)]{
                bus.write32(&(),0x40007000+o,v).unwrap();
            }
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(3500) {assert!(a.step_one())}
            b.run_until(Tick(3500));
            prop_assert!(save(&a)==save(&b));
            prop_assert_eq!(a.system.bus.peek(RAM,2),Some(469));
        }
        // PS v1.1 §§6.23.5–6.
        #[test]
        fn adc_timer_replay(cut in 400..630u64,cc in 80..250u32){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf]);
            for (o,v) in [(0x500,1),(0x510,1),(0x518,3),(0x5f4,2),(0x5f8,4096+cc),(0x62c,RAM),(0x630,1),(0,1)]{
                bus.write32(&(),0x40007000+o,v).unwrap();
            }
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(3500) {assert!(a.step_one())}
            b.run_until(Tick(3500));
            prop_assert!(save(&a)==save(&b));
            prop_assert_eq!(a.system.bus.peek(RAM,2),Some(469));
        }
        // PS v1.1 §6.17.2, table 72.
        #[test]
        fn pwm_clock_replay(div in 0..5u32, count in 1..10u64, cut in 1..90u64){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf]);
            bus.write32(&(),RAM,0x8005).unwrap();
            for (o,v) in [(0x560,13),(0x508,10),(0x520,RAM),(0x524,1),(0x500,1),(8,1)]{
                bus.write32(&(),0x4001c000+o,v).unwrap();
            }
            a.run_until(Tick(4*count));
            a.system.bus.write32(&(),0x4001c504,1).unwrap();
            a.system.bus.write32(&(),0x4001c50c,div).unwrap();
            a.run_until(Tick(4*count+cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(1500) {assert!(a.step_one())}
            b.run_until(Tick(1500));
            prop_assert!(save(&a)==save(&b));
        }
        // PS v1.1 §§4.3.1, 4.3.7.
        #[test]
        fn nvmc_replay(cut in 1..2500u64,erase in any::<bool>()){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0xfe,0xe7]);
            if erase {
                bus.load_flash(4096,&[0;4]);
                for (o,v) in [(0x504,2),(0x51c,85),(0x518,4096)]{bus.write32(&(),0x4001e000+o,v).unwrap();}
            }else{
                bus.write32(&(),0x4001e504,1).unwrap();
                bus.write32(&(),4096,42).unwrap();
                bus.write32(&(),4100,43).unwrap();
            }
            let end=Tick(if erase {85*67200}else{5248});
            a.run_until(Tick(end.0-cut-if erase {0}else{2624}));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<end {assert!(a.step_one())}
            b.run_until(end);
            prop_assert!(save(&a)==save(&b));
            prop_assert_eq!(a.system.executed,0);
        }
        // PS v1.1 §§6.36.2, 6.36.4.9.
        #[test]
        fn watchdog_replay(cut in 2..200u64, delay in 1..300u64, run_halted in any::<bool>()){
            use mimop::debug::DebugTarget;
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf,0xfe,0xe7]);
            for (o,v) in [(0x504,15),(0x50c,u32::from(run_halted)<<3),(0,1)]{
                bus.write32(&(),0x40010000+o,v).unwrap();
            }
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            for board in [&mut a,&mut b]{board.system.halt(0);}
            let end=Tick(cut+delay);
            while a.current_tick()<end {assert!(a.step_one())}
            b.run_until(end);
            prop_assert!(save(&a)==save(&b));
        }
        // PS v1.1 §§4.2.1, 5.3.3, 5.3.5, 6.10.2.
        #[test]
        fn off_replay(ticks in 5..500u64, small in 0..16usize, large in 0..6usize) {
            use mimop::board_io::BoardInput;
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[1,0x48,1,0x21,1,0x60,0xfe,0xe7,0,5,0,0x40]);
            bus.ram.fill(0xa5);
            bus.write32(&(),0x50000700,2<<16).unwrap();
            bus.write32(&(),0x40000904+16*(small/2) as u32,1<<(16+small%2)).unwrap();
            bus.write32(&(),0x40000984,1<<(16+large)).unwrap();
            a.run_until(Tick(4));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            while a.current_tick()<Tick(ticks) {assert!(a.step_one())}
            b.run_until(Tick(ticks));
            for board in [&mut a,&mut b] {
                prop_assert_eq!(board.system.executed,3);
                board.drive_gpio(0,Some(true)).unwrap();
                let bus=&mut board.system.bus;
                prop_assert_eq!(bus.read32(&(),0x40000400).unwrap(),1<<16);
                for i in 0..16 {prop_assert_eq!(bus.ram[4096*i],if i==small {0xa5}else{0});}
                for i in 0..6 {prop_assert_eq!(bus.ram[65536+32768*i],if i==large {0xa5}else{0});}
            }
            prop_assert!(save(&a)==save(&b));
        }
        // PS v1.1 §§5.4.4, 6.16, 6.21.4.1.
        #[test]
        fn oscillator_and_rng_replay(cut in 0..4u64, corrected in 0..2u32) {
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf]);
            for (addr,v) in [(0x40000000,1),(0x4000d504,corrected),(0x4001f510,0x4000d100),(0x4001f514,0x4000c000),(0x4001f500,1),(0x4000d000,1)]{
                bus.write32(&(),addr,v).unwrap();
            }
            let cut=64*(128+if corrected==0 {30}else{120})+cut;
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            let end=Tick(20000+cut);
            while a.current_tick()<end {assert!(a.step_one())}
            b.run_until(end);
            prop_assert!(save(&a)==save(&b));
        }
        #[test]
        fn replay(hz in 500_000..2_000_000u32, offset in 0..200u64, data in any::<[u8;4]>()){
            let mut a=Board::<TestBoard>::new();
            let bus=&mut a.system.bus;
            bus.load_flash(0,&[0x30,0xbf]);
            for (base,mode) in [(0x40003000,2),(0x40004000,9)]{
                for (o,v) in [(0x500,mode),(0x534,RAM+mode*4),(0x538,4)]{
                    bus.write32(&(),base+o,v).unwrap()
                }
            }
            bus.write32(&(), RAM+64, u32::from_le_bytes(data)).unwrap();
            for (base, regs) in [
                (0x40002000, &[(0x50c, 6), (0x524, 0x10000000), (0x500, 8), (0x544, RAM+64), (0x548, 4), (8, 1)][..]),
                (0x4002f000, &[(0x514, 4), (0x56c, 5), (0x570, 2), (0x500, 7), (0x544, RAM+64), (0x548, 4), (0x550, 1), (16, 1)][..]),
            ] {
                for &(o, v) in regs {
                    bus.write32(&(), base+o, v).unwrap();
                }
            }
            bus.write32(&(),0x40003028,1).unwrap();
            bus.write32(&(),0x40004588,17).unwrap();
            bus.write32(&(),0x40004594,1).unwrap();
            a.spi_transfer(SpiTransfer{bus:0,words:data.map(u16::from).to_vec(),hz}).unwrap();
            a.i2c_transfer(I2cTransfer{bus:1,address:17,write:data.to_vec(),read:0,restart:false,hz}).unwrap();
            let cut=576_000_000u64.div_ceil(hz.into())+offset;
            a.run_until(Tick(cut));
            let save=|b:&Board<TestBoard>|b.save_state_with(StateCodec::Postcard).unwrap();
            let mut b=Board::<TestBoard>::new();
            b.restore_state(&save(&a)).unwrap();
            for board in [&mut a,&mut b] {
                board.system.bus.write32(&(),0x40004030,1).unwrap();
            }
            let end=Tick(cut+5000);
            while a.current_tick()<end {assert!(a.step_one())}
            b.run_until(end);
            prop_assert!(save(&a)==save(&b));
            prop_assert_eq!(b.drain_uart_tx(0),data);
            for i in [8,36]{prop_assert_eq!(a.system.bus.peek(RAM+i,4),Some(u32::from_le_bytes(data)))}
        }
    }
}
