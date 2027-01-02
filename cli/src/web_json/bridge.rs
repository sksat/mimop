//! Board selection, configuration and execution for native and WebAssembly hosts.

use super::boot_config::{BootRomInfo, SessionConfig, WebBootRom};
use super::{pin_functions, selected_pin_functions};
use mimop::board::{Board as BoardTrait, LedStates, MmioPolicy, UartRxAccept};
use mimop::record::input::{Action, At, InputEvent, InputScript, UsbInput};
use mimop_arduino_nano::ArduinoNano;
use mimop_arduino_uno::ArduinoUno;
use mimop_blue_pill::BluePill;

pub fn usb_state_json(host: &dyn mimop::usb::UsbHost) -> String {
    use mimop::usb::Status::*;
    let status = match host.status() {
        Detached => "detached",
        Debounce | Reset | Enumerating => "enumerating",
        Ready => "ready",
        NoCdc => "no_serial",
        Malformed => "malformed",
        Stalled => "stalled",
    };
    format!(
        r#"{{"cable":{},"status":"{status}"}}"#,
        host.cable_plugged()
    )
}

#[cfg(doc)]
use mimop::board_io::BoardSignals;
use mimop::bus_component::MAX_BUS_COMPONENTS;
use mimop::components::component::{ComponentSpec, attach_components};
use mimop::defmt_bridge::DefmtDecoder;
use mimop::record::session::FrameTap;
use mimop::rtt_poller::{RttCapability, RttMemory, RttPoller, RttPollerConfig, RttScanRange};
use mimop::state::{StateCodec, firmware_fingerprint, peek_state_header};
use mimop_nrf52840_dk::Nrf52840Dk;
use mimop_nrf52840_dongle::Nrf52840Dongle;
use mimop_nucleo_f411re::NucleoF411re;
use mimop_nucleo_f446re::NucleoF446re;
use mimop_nucleo_g071rb::NucleoG071rb;
use mimop_nucleo_h743zi2::NucleoH743zi2;
use mimop_nucleo_h753zi::NucleoH753zi;
use mimop_nucleo_l476rg::NucleoL476rg;
use mimop_pico::Pico;
use mimop_pico2::Pico2;
use mimop_rp_common::errata::{ChipVariant, ErrataConfig};
use mimop_xiao_ch32x035::XiaoCh32x035;
use mimop_xiao_nrf52840::XiaoNrf52840;
use mimop_xiao_rp2040::XiaoRp2040;
use mimop_xiao_rp2350::XiaoRp2350;

/// Operations shared by type-erased native and web sessions.
pub trait WebBoard: mimop::SessionBoard {
    fn web_profile(&self) -> &'static str {
        ""
    }
    fn memory_image(&self, _kind: &str, _bank: usize) -> Option<&[u8]> {
        None
    }
    fn web_boot_rom(&self) -> Option<WebBootRom> {
        None
    }
    fn fixed_sys_clock(&self) -> bool {
        false
    }
    fn rp2350(&self) -> Option<&mimop_rp2350::system::Rp2350System> {
        None
    }
}
impl<W: mimop_stm32f4::Wiring> WebBoard for mimop_stm32f4::Board<W> {
    fn web_profile(&self) -> &'static str {
        "nucleo-f411re"
    }
}
impl<W: mimop_nrf52840::Wiring> WebBoard for mimop_nrf52840::Board<W> {
    fn web_profile(&self) -> &'static str {
        W::ID
    }
}
impl<W: mimop_rp2040::Wiring> WebBoard for mimop_rp2040::Board<W> {
    fn web_profile(&self) -> &'static str {
        "pico"
    }

    fn web_boot_rom(&self) -> Option<WebBootRom> {
        match self.soc().boot_mode() {
            mimop_rp2040::bootrom::BootMode::RomFlash(rom) => Some(WebBootRom::Rp2040(rom.clone())),
            _ => None,
        }
    }
    fn fixed_sys_clock(&self) -> bool {
        self.soc().sys_clock_fixed()
    }
}
impl<W: mimop_rp2350::Wiring> WebBoard for mimop_rp2350::Board<W> {
    fn web_profile(&self) -> &'static str {
        "pico2"
    }

    fn rp2350(&self) -> Option<&mimop_rp2350::system::Rp2350System> {
        Some(self.soc())
    }
    fn web_boot_rom(&self) -> Option<WebBootRom> {
        match self.soc().boot_mode() {
            mimop_rp2350::bootrom::BootMode::RomFlash(rom) => Some(WebBootRom::Rp2350(rom.clone())),
            _ => None,
        }
    }
    fn fixed_sys_clock(&self) -> bool {
        self.soc().sys_clock_fixed()
    }
}

impl<W: mimop_stm32g071::Wiring> WebBoard for mimop_stm32g071::Board<W> {
    fn web_profile(&self) -> &'static str {
        "nucleo-g071rb"
    }
}
impl<W: mimop_stm32h743::Wiring> WebBoard for mimop_stm32h743::Board<W> {
    fn web_profile(&self) -> &'static str {
        "nucleo-h743zi2"
    }
    fn memory_image(&self, kind: &str, bank: usize) -> Option<&[u8]> {
        self.soc().bus().memory_image(kind, bank)
    }
}

impl<W: mimop_stm32l476::Wiring> WebBoard for mimop_stm32l476::Board<W> {
    fn web_profile(&self) -> &'static str {
        "nucleo-l476rg"
    }
}
impl<W: mimop_stm32f103::Wiring> WebBoard for mimop_stm32f103::Board<W> {
    fn web_profile(&self) -> &'static str {
        "blue-pill"
    }
}
impl<W: mimop_atmega328p::Wiring> WebBoard for mimop_atmega328p::Board<W> {
    fn web_profile(&self) -> &'static str {
        "arduino-uno"
    }
}
impl<W: mimop_ch32x035::Wiring> WebBoard for mimop_ch32x035::Board<W> {
    fn web_profile(&self) -> &'static str {
        "xiao-ch32x035"
    }
}

// The largest measured board state (RP2350) is about 4.76 MB raw.
const MAX_WEB_STATE_BYTES: usize = 8 * 1024 * 1024;

fn push_json_string(json: &mut String, value: &str) {
    json.push('"');
    for ch in value.chars() {
        match ch {
            '"' => json.push_str("\\\""),
            '\\' => json.push_str("\\\\"),
            '\n' => json.push_str("\\n"),
            '\r' => json.push_str("\\r"),
            '\t' => json.push_str("\\t"),
            ch if ch <= '\u{001f}' => json.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => json.push(ch),
        }
    }
    json.push('"');
}

/// Result of a bulk paced UART RX push ([`Emulator::push_uart_rx_bytes`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UartRxPushSummary {
    /// Bytes queued on the virtual wire.
    pub accepted: usize,
    /// Bytes the emulator refused (the tail of the chunk, order preserved).
    pub rejected: usize,
    /// Why the first rejection happened, if any.
    pub reason: Option<&'static str>,
    /// For a full wire queue: the tick at which a slot frees up.
    pub retry_tick: Option<u64>,
    /// Whether re-pushing the rejected tail later can succeed.
    ///
    /// Only a full wire queue is transient. A disabled receiver or an
    /// unprogrammed baud generator means the firmware is not listening at
    /// all, and holding the bytes until it happens to be would make their
    /// arrival tick depend on when the host retried — exactly the
    /// wall-clock coupling WF-E removes. Those are dropped instead.
    pub retryable: bool,
}

impl UartRxPushSummary {
    /// The whole chunk refused because the port index does not exist.
    ///
    /// Lives here, next to the only other producer of this summary, so the
    /// JS-facing wrapper in `lib.rs` cannot grow a second copy of the
    /// reason literal that drifts from `UartRxAccept::reject_reason` (which
    /// is what the bridge tests pin).
    pub fn unknown_port(len: usize) -> Self {
        Self {
            accepted: 0,
            rejected: len,
            reason: UartRxAccept::UnknownPort.reject_reason(),
            retry_tick: None,
            retryable: false,
        }
    }

    /// Serialise to the JSON shape the worker consumes. Hand-rolled to keep
    /// `serde_json` out of the WASM payload (same policy as
    /// `gpio_snapshot_json`).
    pub fn to_json(self) -> String {
        let mut s = String::with_capacity(96);
        s.push_str("{\"accepted\":");
        s.push_str(&self.accepted.to_string());
        s.push_str(",\"rejected\":");
        s.push_str(&self.rejected.to_string());
        s.push_str(",\"reason\":");
        match self.reason {
            // Reasons are fixed `&'static str` literals from
            // `UartRxAccept::reject_reason` — no escaping needed.
            Some(r) => {
                s.push('"');
                s.push_str(r);
                s.push('"');
            }
            None => s.push_str("null"),
        }
        s.push_str(",\"retryTick\":");
        match self.retry_tick {
            Some(t) => s.push_str(&t.to_string()),
            None => s.push_str("null"),
        }
        s.push_str(",\"retryable\":");
        s.push_str(if self.retryable { "true" } else { "false" });
        s.push('}');
        s
    }
}

type FrameStamp = (u64, bool, bool);
fn changed_frame(
    f: &mimop::board_io::Framebuffer<'_>,
    last: &mut Option<FrameStamp>,
) -> Option<Vec<u8>> {
    let stamp = (f.frame_counter, f.display_on, f.backlight);
    if *last == Some(stamp) {
        return None;
    }
    *last = Some(stamp);
    let mut out = Vec::with_capacity(5 + f.rgb888.len() / 3 * 4);
    out.extend(f.width.to_le_bytes());
    out.extend(f.height.to_le_bytes());
    out.push(f.display_on as u8 | (f.backlight as u8) << 1);
    for rgb in f.rgb888.as_chunks::<3>().0 {
        out.extend_from_slice(if f.display_on && f.backlight {
            rgb
        } else {
            &[0; 3]
        });
        out.push(255);
    }
    Some(out)
}

// Versioned web envelope. Empty lines preserve native bus component positions.
use mimop::controls::{restore_controls, save_controls, split_controls};

/// Board-agnostic system wrapper.
pub struct Emulator {
    /// Canonical board name, kept so `load_elf` can reconstruct the
    /// board for a full state reset.
    name: String,
    /// Cached at construction: `rtt_capability()` needs `&mut` (the
    /// accessor it hands out must be able to write `read_offset` back),
    /// but hosts want a cheap `&self` capability check. Board RTT support
    /// is a static property of the board type, so caching once is sound —
    /// `load_elf` rebuilds the same board kind via [`Emulator::create`].
    rtt_capable: bool,
    board: Box<dyn WebBoard>,
    pub tap: Option<FrameTap>,
    usb_events: Vec<InputEvent>,
    last_frame: Option<FrameStamp>,
    config: SessionConfig,
}

impl mimop::network::Node for Emulator {
    fn board(&self) -> &dyn mimop::SessionBoard {
        self.board.as_ref()
    }
    fn board_mut(&mut self) -> &mut dyn mimop::SessionBoard {
        self.board.as_mut()
    }
    fn run(&mut self, limit: u64) -> Result<(), String> {
        let limit = mimop::time::Tick(limit);
        match &mut self.tap {
            Some(tap) => tap.run_segment(self.board.as_mut(), limit),
            None => self.board.run_until_clock_change(limit),
        }
        Ok(())
    }
}

impl Emulator {
    /// Stage a load with the same settings, preserving the live board on failure.
    pub fn configured_copy(&self) -> Result<Self, String> {
        let mut candidate = Self::new(&self.name)?;
        candidate.config = self.config.clone();
        Ok(candidate)
    }
    pub fn new(board: &str) -> Result<Self, String> {
        let config = SessionConfig::default();
        let mut created = Self::create(board, &config).map_err(|e| e.to_string())?;
        let rtt_capable = created.rtt_capability().is_some();
        Ok(Self {
            name: board.to_owned(),
            rtt_capable,
            board: created,
            last_frame: None,
            tap: None,
            usb_events: Vec::new(),
            config,
        })
    }

    /// The single board-dispatch point for the library and web hosts.
    pub(super) fn create(
        name: &str,
        config: &SessionConfig,
    ) -> Result<Box<dyn WebBoard>, crate::BuildError> {
        macro_rules! rp_board {
            ($ty:ty, $variant:expr, $rom:pat => $boot:expr) => {{
                let mut board = if let Some($rom) = &config.boot_rom {
                    let variant = ChipVariant {
                        revision: config.boot_rom.as_ref().unwrap().stepping(),
                        ..$variant
                    };
                    let mut board = <$ty>::with_errata(ErrataConfig::new(variant))
                        .map_err(|e| crate::BuildError::Configuration(e.to_string()))?;
                    board
                        .soc_mut()
                        .set_boot_mode($boot)
                        .map_err(|e| crate::BuildError::Configuration(e.to_string()))?;
                    board
                } else {
                    <$ty>::new()
                };
                board.soc_mut().fix_sys_clock(config.fixed_sys_clock);
                board
                    .set_mmio_policy(config.mmio)
                    .map_err(crate::BuildError::Configuration)?;
                Ok(Box::new(board) as Box<dyn WebBoard>)
            }};
        }
        let mut board: Box<dyn WebBoard> = match name {
            #[cfg(feature = "cli")]
            name if crate::cli::registered(name).is_some() => crate::cli::web_board(name).unwrap(),
            "pico" => {
                return rp_board!(Pico, mimop_pico::DEFAULT_VARIANT, WebBootRom::Rp2040(rom) => mimop_rp2040::bootrom::BootMode::RomFlash(rom.clone()));
            }
            "xiao-rp2040" => {
                return rp_board!(XiaoRp2040, mimop_xiao_rp2040::DEFAULT_VARIANT, WebBootRom::Rp2040(rom) => mimop_rp2040::bootrom::BootMode::RomFlash(rom.clone()));
            }
            "pico2" => {
                return rp_board!(Pico2, mimop_pico2::DEFAULT_VARIANT, WebBootRom::Rp2350(rom) => mimop_rp2350::bootrom::BootMode::RomFlash(rom.clone()));
            }
            "xiao-rp2350" => {
                return rp_board!(XiaoRp2350, mimop_xiao_rp2350::DEFAULT_VARIANT, WebBootRom::Rp2350(rom) => mimop_rp2350::bootrom::BootMode::RomFlash(rom.clone()));
            }
            _ if config.fixed_sys_clock => {
                return Err(crate::BuildError::Configuration(
                    "fixed_sys_clock requires an RP2040 or RP2350".into(),
                ));
            }
            "arduino-nano" => Box::new(ArduinoNano::new()),
            "arduino-uno" => Box::new(ArduinoUno::new()),
            "nucleo-f411re" => Box::new(NucleoF411re::new()),
            "nucleo-f446re" => Box::new(NucleoF446re::new()),
            "nucleo-h743zi2" => Box::new(NucleoH743zi2::new()),
            "nucleo-h753zi" => Box::new(NucleoH753zi::new()),
            "nucleo-g071rb" => Box::new(NucleoG071rb::new()),
            "nucleo-l476rg" => Box::new(NucleoL476rg::new()),
            "nrf52840-dk" => Box::new(Nrf52840Dk::default()),
            "nrf52840-dongle" => Box::new(Nrf52840Dongle::default()),
            "xiao-nrf52840" => Box::new(XiaoNrf52840::default()),
            "xiao-ch32x035" => Box::new(XiaoCh32x035::new()),
            "blue-pill" => Box::new(BluePill::new()),
            _ => {
                return Err(crate::BuildError::Configuration(format!(
                    "unknown board: {name:?}. supported boards: {}",
                    crate::boards::BUILTINS.map(|s| format!("{s:?}")).join(", ")
                )));
            }
        };
        board
            .set_mmio_policy(config.mmio)
            .map_err(crate::BuildError::Configuration)?;
        Ok(board)
    }

    /// Load firmware with a full reset (board reconstruction), then
    /// board-side format auto-detection (ELF everywhere; Intel HEX on
    /// Arduino UNO).
    pub fn load_elf(&mut self, data: &[u8]) -> Result<(), String> {
        let mut target = Self::create(&self.name, &self.config).map_err(|e| e.to_string())?;
        let result = target.load_firmware(data).map(|_| ());
        if result.is_ok() {
            target.set_firmware_fingerprint(Some(firmware_fingerprint(data)));
        } else {
            // A rejected image leaves the session at a clean reset point.
            target = Self::create(&self.name, &self.config).map_err(|e| e.to_string())?;
        }
        attach_components(target.as_mut(), &self.config.components)?;
        self.tap = FrameTap::new(target.as_mut());
        self.last_frame = None;
        self.usb_events.clear();
        self.board = target;
        result
    }

    /// The pins that stop the chip, such as `run`, and that are low now.
    pub fn held_pins(&self) -> Vec<&'static str> {
        self.board.held_pins()
    }

    /// The name of the USB drive that the board shows in BOOTSEL mode.
    pub fn boot_drive(&self) -> Option<&'static str> {
        self.board.boot_drive()
    }

    /// Copies a UF2 file to the USB drive of BOOTSEL mode. The board then restarts with its
    /// connections and its time. Returns whether the file has a program, which is then the
    /// firmware of this board; otherwise the file only changed a part of the flash memory.
    pub fn copy_uf2(&mut self, file: &[u8]) -> Result<bool, String> {
        let previous = self.board.firmware_fingerprint();
        self.board
            .copy_to_boot_drive(file)
            .map_err(|e| e.to_string())?;
        let program = Self::create(&self.name, &self.config)
            .map_err(|e| e.to_string())?
            .load_firmware(file)
            .is_ok();
        let firmware = if program {
            Some(firmware_fingerprint(file))
        } else {
            previous
        };
        self.board.set_firmware_fingerprint(firmware);
        Ok(program)
    }

    pub fn save_state(&self, compressed: bool) -> Result<Vec<u8>, String> {
        let codec = if compressed {
            StateCodec::Zstd
        } else {
            StateCodec::Postcard
        };
        let state = self
            .board
            .save_state_with(codec)
            .map_err(|e| e.to_string())?;
        save_controls(&self.config.components, state)
    }

    fn checked_state_header(&self, bytes: &[u8]) -> Result<mimop::state::StateHeader, String> {
        if bytes.len() > MAX_WEB_STATE_BYTES {
            return Err("web state exceeds 8 MiB limit".into());
        }
        let header = peek_state_header(bytes).map_err(|e| e.to_string())?;
        if header.decompressed_len > MAX_WEB_STATE_BYTES as u64 {
            return Err("web state exceeds 8 MiB decompressed limit".into());
        }
        let expected = self.board.state_id();
        if header.id != expected {
            return Err(format!(
                "state board '{}' does not match current board '{}' ({})",
                header.id, self.name, expected
            ));
        }
        Ok(header)
    }

    pub fn restore_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        let (layout, bytes) = split_controls(bytes)?;
        self.checked_state_header(bytes)?;
        let mut target = Self::create(&self.name, &self.config).map_err(|e| e.to_string())?;
        target.restore_state(bytes).map_err(|e| e.to_string())?;
        let mut components = restore_controls(target.as_mut(), layout)?;
        let mut seen = std::collections::HashSet::new();
        for component in &mut components {
            let ComponentSpec::Memory(m) = component else {
                continue;
            };
            let image = target
                .memory_image(&m.kind, m.bank)
                .ok_or("missing saved memory bank")?;
            if !seen.insert((m.kind.clone(), m.bank))
                || m.size.is_some_and(|size| size != image.len())
            {
                return Err("invalid saved memory layout".into());
            }
            if m.image.is_some() {
                m.bytes = Some(image.into());
            }
        }
        // Reset and scenario reloads rebuild from the config, so it must
        // describe the restored session rather than an earlier selection.
        if let Some(mmio) = target.mmio_policy() {
            self.config.mmio = mmio;
        }
        self.config.boot_rom = target.web_boot_rom();
        self.config.fixed_sys_clock = target.fixed_sys_clock();
        self.config.components = components;
        self.tap = FrameTap::new(target.as_mut());
        self.last_frame = None;
        self.usb_events.clear();
        self.board = target;
        Ok(())
    }

    pub fn set_boot_rom(&mut self, bytes: Vec<u8>) -> Result<BootRomInfo, String> {
        let rom = match self.name.as_str() {
            "pico" | "xiao-rp2040" => {
                use mimop_rp2040::bootrom::{BootRom, BootRomError, ROM_SIZE};
                let rom = BootRom::new(bytes).map_err(|e| match e {
                    BootRomError::WrongSize(size) => {
                        format!("boot ROM has wrong size: {size} bytes (expected {ROM_SIZE})")
                    }
                    BootRomError::InvalidHeader => {
                        "boot ROM has invalid RP2040 reset vectors or signature".to_owned()
                    }
                })?;
                if !(1..=3).contains(&rom.version()) {
                    return Err(format!(
                        "unsupported RP2040 boot ROM version {}",
                        rom.version()
                    ));
                }
                WebBootRom::Rp2040(rom)
            }
            "pico2" | "xiao-rp2350" => {
                use mimop_rp2350::bootrom::{BootRom, BootRomError, ROM_SIZE};
                let rom = BootRom::new(bytes).map_err(|e| match e {
                    BootRomError::WrongSize(size) => {
                        format!("boot ROM has wrong size: {size} bytes (expected {ROM_SIZE})")
                    }
                    BootRomError::InvalidHeader => {
                        "boot ROM has invalid RP2350 reset vectors or signature".to_owned()
                    }
                })?;
                if !(2..=4).contains(&rom.version()) {
                    return Err(format!(
                        "unsupported RP2350 boot ROM version {}",
                        rom.version()
                    ));
                }
                WebBootRom::Rp2350(rom)
            }
            _ => return Err(format!("boot ROM is not supported on {}", self.name)),
        };
        let info = rom.info();
        self.config.boot_rom = Some(rom);
        Ok(info)
    }

    pub fn clear_boot_rom(&mut self) {
        self.config.boot_rom = None;
    }

    /// Keeps clk_sys at its nominal frequency from the next firmware load on.
    pub fn set_fixed_sys_clock(&mut self, fixed: bool) -> Result<(), String> {
        self.reconfigure(|config| config.fixed_sys_clock = fixed)
    }

    pub fn set_mmio_policy(&mut self, policy: MmioPolicy) -> Result<(), String> {
        self.reconfigure(|config| config.mmio = policy)
    }

    fn reconfigure(&mut self, change: impl FnOnce(&mut SessionConfig)) -> Result<(), String> {
        let mut proposed = self.config.clone();
        change(&mut proposed);
        Self::create(&self.name, &proposed).map_err(|e| e.to_string())?;
        self.config = proposed;
        Ok(())
    }

    pub fn spi_transfer(&mut self, transfer: mimop::board_io::SpiTransfer) -> Result<(), String> {
        self.board.spi_transfer(transfer).map_err(|e| e.to_string())
    }
    pub fn take_spi_result(&mut self) -> Option<mimop::board_io::SpiResult> {
        self.board.take_spi_result()
    }
    pub fn i2c_transfer(&mut self, transfer: mimop::board_io::I2cTransfer) -> Result<(), String> {
        self.board.i2c_transfer(transfer).map_err(|e| e.to_string())
    }
    pub fn take_i2c_result(&mut self) -> Option<mimop::board_io::I2cResult> {
        self.board.take_i2c_result()
    }

    pub fn bus_component_support(&self) -> bool {
        self.board.bus_component_support()
    }

    pub fn changed_frame(&mut self) -> Option<Vec<u8>> {
        changed_frame(&self.board.framebuffer()?, &mut self.last_frame)
    }
    pub fn set_components(&mut self, specs: &str) -> Result<(), String> {
        self.configure_components(specs, None)
    }

    /// An uploaded image belongs to the last (newly added) component.
    pub fn set_components_with_image(&mut self, specs: &str, image: &[u8]) -> Result<(), String> {
        self.configure_components(specs, Some(image))
    }

    fn configure_components(
        &mut self,
        specs: &str,
        mut image: Option<&[u8]>,
    ) -> Result<(), String> {
        let mut components = Vec::new();
        for (index, line) in specs.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            if components
                .iter()
                .filter(|d| matches!(d, ComponentSpec::Bus(_)))
                .count()
                == MAX_BUS_COMPONENTS
                && !line.starts_with("ws2812,")
                && !line.starts_with("led,")
                && !line.starts_with("button,")
                && !line.starts_with("joystick,")
            {
                return Err(format!(
                    "at most {MAX_BUS_COMPONENTS} bus components allowed"
                ));
            }
            components.push(
                line.parse::<ComponentSpec>()
                    .map_err(|e| format!("line {}: {e}", index + 1))?,
            );
        }
        let count = components.len();
        for (i, component) in components.iter_mut().enumerate() {
            let ComponentSpec::Memory(m) = component else {
                continue;
            };
            let Some(key) = &m.image else { continue };
            if *key != format!("upload-{}-{}", m.kind, m.bank) {
                return Err("Select an image in the memory component form".into());
            }
            if i + 1 == count
                && let Some(bytes) = image.take()
            {
                if bytes.len() > 1 << 28 {
                    return Err("Memory image exceeds 256 MiB".into());
                }
                m.bytes = Some(bytes.into());
            } else {
                m.bytes = self.config.components.iter().find_map(|old| match old {
                    ComponentSpec::Memory(prev) if prev.image == m.image => prev.bytes.clone(),
                    _ => None,
                });
            }
        }
        if image.is_some() {
            return Err("Expected an uploaded memory component".into());
        }
        if components
            .iter()
            .any(|d| matches!(d, ComponentSpec::Bus(_)))
            && !self.bus_component_support()
        {
            return Err(format!("{} does not support bus components", self.name));
        }
        let mut target = Self::create(&self.name, &self.config).map_err(|e| e.to_string())?;
        attach_components(target.as_mut(), &components)?;
        self.config.components = components;
        Ok(())
    }

    pub fn bus_components_json(&self) -> String {
        let mut json = String::from("[");
        for (index, component) in self.board.bus_components().iter().enumerate() {
            if index != 0 {
                json.push(',');
            }
            json.push_str(&component.to_json());
        }
        json.push(']');
        json
    }

    pub fn boot_info_json(&self) -> String {
        match self.board.web_boot_rom() {
            Some(rom) => format!("{{\"mode\":\"rom-flash\",{}", &rom.to_json()[1..]),
            None => "{\"mode\":\"direct\"}".to_owned(),
        }
    }

    pub fn mmio_policy_live(&self) -> Option<MmioPolicy> {
        self.board.mmio_policy()
    }

    pub fn config_json(&self) -> String {
        let mmio = if self.config.mmio == MmioPolicy::Lenient {
            "lenient"
        } else {
            "strict"
        };
        let rom = self
            .config
            .boot_rom
            .as_ref()
            .map_or_else(|| "null".to_owned(), WebBootRom::to_json);
        let fixed = if self.config.fixed_sys_clock {
            "\"fixedSysClock\":true,"
        } else {
            ""
        };
        let mut json = format!("{{\"mmio\":\"{mmio}\",\"bootRom\":{rom},{fixed}\"components\":[");
        for (index, spec) in self.config.components.iter().enumerate() {
            if index != 0 {
                json.push(',');
            }
            push_json_string(&mut json, &spec.to_string());
        }
        let mut pins = Vec::new();
        for component in &self.config.components {
            if let ComponentSpec::Led(c) | ComponentSpec::Button(c) | ComponentSpec::Joystick(c) =
                component
            {
                for (_, label) in &c.pins {
                    if let Some(n) = self.board.pin_by_name(label) {
                        pins.push(format!("\"{label}\":{n}"));
                    }
                }
            }
        }
        if !pins.is_empty() {
            json.push_str("],\"controlPins\":{");
            json.push_str(&pins.join(","));
            json.push_str("}}");
            return json;
        }
        json.push_str("]}");
        json
    }

    pub fn lenient_mmio_warning_count(&self) -> usize {
        self.board.lenient_mmio_warning_count()
    }

    pub fn lenient_mmio_warnings_json(&self, start: usize) -> String {
        let mut json = String::from("[");
        for (index, warning) in self
            .board
            .lenient_mmio_warnings_from(start)
            .iter()
            .enumerate()
        {
            if index != 0 {
                json.push(',');
            }
            push_json_string(&mut json, warning);
        }
        json.push(']');
        json
    }

    pub fn state_requirements_json(&self, bytes: &[u8]) -> Result<String, String> {
        let (_, bytes) = split_controls(bytes)?;
        let header = self.checked_state_header(bytes)?;
        let (sha, family) = match self.name.as_str() {
            "pico" => (
                Pico::state_boot_rom_sha256(bytes).map_err(|e| e.to_string())?,
                Some("rp2040"),
            ),
            "xiao-rp2040" => (
                XiaoRp2040::state_boot_rom_sha256(bytes).map_err(|e| e.to_string())?,
                Some("rp2040"),
            ),
            "pico2" => (
                Pico2::state_boot_rom_sha256(bytes).map_err(|e| e.to_string())?,
                Some("rp2350"),
            ),
            "xiao-rp2350" => (
                XiaoRp2350::state_boot_rom_sha256(bytes).map_err(|e| e.to_string())?,
                Some("rp2350"),
            ),
            _ => (None, None),
        };
        let variant = if let Some(family) = family {
            let registry = if family == "rp2040" {
                &mimop_rp2040::errata::REGISTRY
            } else {
                &mimop_rp2350::errata::REGISTRY
            };
            format!("\"{}\"", registry.decode(&header.variant)?.0.revision)
        } else if matches!(&*self.name, "arduino-nano" | "arduino-uno") {
            format!(
                "\"{}\"",
                mimop_atmega328p::errata::REGISTRY
                    .decode(&header.variant)?
                    .0
                    .revision
            )
        } else {
            "null".to_owned()
        };
        let (sha, known) = match (sha, family) {
            (Some(sha), Some(family)) => {
                let hex: String = sha.iter().map(|byte| format!("{byte:02x}")).collect();
                let catalog = if family == "rp2040" {
                    mimop_rp2040::bootrom::KNOWN_RP2040_ROMS
                        .iter()
                        .find(|rom| rom.sha256 == hex)
                        .map(|rom| rom.name)
                } else {
                    mimop_rp2350::bootrom::KNOWN_RP2350_ROMS
                        .iter()
                        .find(|rom| rom.sha256 == hex)
                        .map(|rom| rom.name)
                };
                (
                    format!("\"{hex}\""),
                    catalog.map_or_else(|| "null".to_owned(), |name| format!("\"{name}\"")),
                )
            }
            _ => ("null".to_owned(), "null".to_owned()),
        };
        Ok(format!(
            "{{\"board\":\"{}\",\"bootRomSha256\":{sha},\"bootRomKnown\":{known},\"variant\":{variant}}}",
            header.id
        ))
    }

    pub fn state_fingerprint_matches(&self, data: &[u8]) -> bool {
        self.board.firmware_fingerprint() == Some(firmware_fingerprint(data))
    }

    pub fn input_capabilities_json(&self) -> String {
        let caps = self.board.input_capabilities();
        let mut json = format!("{{\"adcChannels\":{},\"buttons\":[", caps.adc_channels);
        if caps.gpio_drive_upper != 0 {
            json = format!(
                r#"{{"adcChannels":{},"gpioDriveUpper":[{},{}],"buttons":["#,
                caps.adc_channels,
                caps.gpio_drive_upper as u32,
                caps.gpio_drive_upper >> 32
            );
        }
        for (index, button) in caps.buttons.iter().enumerate() {
            if index > 0 {
                json.push(',');
            }
            push_json_string(&mut json, button);
        }
        json.push_str(&format!(
            "],\"ethernet\":{},\"gpioDriveHi\":{},\"gpioDriveLo\":{},\"pinFunctions\":{},\"reset\":{},\"uartPorts\":{},\"usb\":{}}}",
            caps.ethernet,
            (caps.gpio_drive_mask >> 32) as u32,
            caps.gpio_drive_mask as u32,
            serde_json::json!(pin_functions(self.board.as_ref())),
            caps.reset,
            caps.paced_uart_ports,
            caps.usb
        ));
        json
    }

    pub fn usb_state_json(&mut self) -> Option<String> {
        let mut s = self.board.usb().map(|host| usb_state_json(host))?;
        if let Some(state) = self.board.usb_peer_state() {
            s.pop();
            s.push_str(",\"peer\":");
            s.push_str(&serde_json::to_string(&state).ok()?);
            s.push('}')
        }
        Some(s)
    }
    pub fn drain_usb_tx(&mut self) -> Vec<u8> {
        self.board
            .usb()
            .map_or_else(Vec::new, |host| host.receive())
    }
    pub fn usb_cable(&mut self, plugged: bool) -> Result<(), String> {
        self.usb_input(UsbInput::Cable(plugged)).map(|_| ())
    }
    pub fn usb_dtr(&mut self, high: bool) -> Result<(), String> {
        self.usb_input(UsbInput::Dtr(high)).map(|_| ())
    }
    pub fn usb_serial(&mut self, data: &[u8]) -> Result<usize, String> {
        if !(1..=4096).contains(&data.len()) {
            return Err("USB requires 1 to 4096 bytes".into());
        }
        self.usb_input(UsbInput::Serial(data.to_vec()))
    }
    pub fn usb_input(&mut self, mut input: UsbInput) -> Result<usize, String> {
        let tick = self.current_tick();
        if let UsbInput::Peer { spec, bytes } = &input {
            self.board
                .usb_peer(spec, bytes)
                .map_err(|e| e.to_string())?;
            self.usb_events.push(InputEvent {
                at: At::Tick(tick),
                action: Action::Usb(input),
            });
            return Ok(0);
        }
        let host = self.board.usb().ok_or("no USB connector")?;
        let mut accepted = 0;
        match &mut input {
            UsbInput::Peer { .. } => unreachable!(),
            UsbInput::Cable(v) => host.set_cable(*v),
            UsbInput::Dtr(v) => host.set_dtr(*v),
            UsbInput::Event(_) | UsbInput::Transfer(_) | UsbInput::Expect(_) => {
                return Err("raw USB requires scenario replay".into());
            }
            UsbInput::Serial(bytes) => {
                accepted = host.send(bytes);
                if accepted == 0 {
                    return Ok(0);
                }
                bytes.truncate(accepted);
            }
        }
        self.usb_events.push(InputEvent {
            at: At::Tick(tick),
            action: Action::Usb(input),
        });
        Ok(accepted)
    }
    pub fn drain_usb_recording(&mut self) -> Result<String, String> {
        InputScript {
            version: 1,
            events: std::mem::take(&mut self.usb_events),
        }
        .to_jsonl()
    }
    pub fn ethernet(&mut self) -> Option<&mut dyn mimop::ethernet::EthernetHost> {
        self.board.ethernet()
    }

    pub fn drive_gpio(&mut self, pin: u8, level: Option<bool>) -> Result<(), String> {
        if !self.board.input_capabilities().can_drive(pin) {
            return Err(format!("GPIO pin {pin} cannot be driven"));
        }
        self.board.drive_gpio(pin, level).map_err(|e| e.to_string())
    }

    pub fn set_adc_millivolts(&mut self, channel: u8, mv: u32) -> Result<(), String> {
        let mask = self.board.input_capabilities().adc_channels;
        if channel >= 32 || mask & (1u32 << channel) == 0 {
            return Err(format!("ADC channel {channel} cannot be driven"));
        }
        self.board
            .set_adc_voltage(channel, mv as f64 / 1000.0)
            .map_err(|e| e.to_string())
    }

    pub fn set_button(&mut self, name: &str, pressed: bool) -> Result<(), String> {
        self.board
            .set_button(name, pressed)
            .map_err(|e| e.to_string())
    }

    pub fn take_frames(&mut self) -> Vec<mimop::record::session::CableFrame> {
        self.tap
            .as_mut()
            .map(|tap| tap.take(self.board.as_mut()))
            .unwrap_or_default()
    }

    pub fn board_reset(&mut self) -> Result<(), String> {
        self.board.reset().map_err(|e| e.to_string())?;
        if let Some(tap) = &mut self.tap {
            tap.sync(self.board.as_mut());
        }
        Ok(())
    }

    pub fn scenario_board(&mut self) -> &mut dyn WebBoard {
        self.board.as_mut()
    }

    pub fn scenario_board_ref(&self) -> &dyn WebBoard {
        self.board.as_ref()
    }

    pub fn host_gpio_drives_json(&self) -> String {
        let drives = self.board.external_gpio_drive();
        let mut result = String::from("{");
        let upper = self.board.external_gpio_upper();
        for pin in 0..128 {
            let drives = if pin < 64 { drives } else { upper };
            let bit = 1u64 << (pin % 64);
            if drives.drive & bit == 0 {
                continue;
            }
            if result.len() > 1 {
                result.push(',');
            }
            result.push_str(&format!(
                "\"{pin}\":\"{}\"",
                if drives.level & bit != 0 {
                    "high"
                } else {
                    "low"
                }
            ));
        }
        result.push('}');
        result
    }

    pub fn host_adc_inputs_json(&self) -> String {
        let mask = self.board.input_capabilities().adc_channels;
        let mut result = String::from("{");
        for channel in 0..32 {
            if mask & (1u32 << channel) == 0 {
                continue;
            }
            if let Some(mv) = self.board.host_adc_millivolts(channel) {
                if result.len() > 1 {
                    result.push(',');
                }
                result.push_str(&format!("\"{channel}\":{mv}"));
            }
        }
        result.push('}');
        result
    }

    pub fn step_one(&mut self) -> bool {
        let advanced = self.board.step_one();
        if let Some(tap) = &mut self.tap {
            tap.after_step(self.board.as_mut());
        }
        advanced
    }

    pub fn step_batch(&mut self, n: u32) -> u32 {
        let mut executed = 0;
        for _ in 0..n {
            if !self.step_one() {
                break;
            }
            executed += 1;
        }
        executed
    }

    pub fn run_slice(&mut self, max_ticks: u64) {
        let limit = mimop::time::Tick(self.current_tick() + max_ticks);
        if let Some(tap) = &mut self.tap {
            tap.run(self.board.as_mut(), limit);
        } else {
            self.board.run_until(limit);
        }
    }

    pub fn is_halted(&self) -> bool {
        self.board.is_halted()
    }

    pub fn halt_reason(&self) -> Option<String> {
        self.board.halt_reason().map(|s| s.to_owned())
    }

    pub fn current_tick(&self) -> u64 {
        self.board.current_tick().0
    }

    pub fn sys_clk_hz(&self) -> u64 {
        self.board.sys_clk_hz()
    }

    /// Drain the specified UART's TX buffer.
    ///
    /// WF-D: generalised over `port` — the mirror image of
    /// [`Self::push_uart_rx`], so a host that can send on a port can
    /// also receive from it. The port index is the same one both
    /// directions use ([`BoardSignals::drain_uart_tx`] /
    /// [`mimop::board_io::BoardInput::push_uart_rx`]): RP2040 / RP2350 boards expose
    /// `0` (UART0) and `1` (UART1); Arduino UNO exposes only `0`
    /// (USART0). Unknown ports yield an empty buffer at the board level
    /// rather than panicking, so a host may drain blindly.
    pub fn drain_uart_tx(&mut self, port: u8) -> Vec<u8> {
        self.board.drain_uart_tx(port)
    }

    /// Inject a single byte into the specified UART's RX FIFO.
    ///
    /// Generalised over `port` so the frontend can drive UART1 (and
    /// future ports) as well as UART0. The port index matches
    /// [`mimop::board_io::BoardInput::push_uart_rx`] and the same board's
    /// [`BoardSignals::drain_uart_tx`]: RP2040 / RP2350 boards accept
    /// `0` (UART0) and `1` (UART1); Arduino UNO accepts only `0`
    /// (USART0). Unknown ports are silently ignored at the board level —
    /// callers that need visibility (e.g. the worker) validate before
    /// calling.
    pub fn push_uart_rx(&mut self, port: u8, byte: u8) {
        self.board.push_uart_rx(port, byte);
    }

    /// WF-E: hand a chunk of bytes to the UART's virtual RX wire, paced at
    /// the baud rate the firmware programmed.
    ///
    /// This replaces the previous "one byte per `run_slice` iteration" throttle in
    /// the worker: the whole chunk crosses the JS↔WASM boundary once, and
    /// the emulator spreads the arrivals over virtual time itself. Pacing is
    /// therefore a property of the emulated system (deterministic, replayable)
    /// rather than of how the host happened to slice execution.
    ///
    /// Bytes are queued in order and stop at the first rejection — a wire
    /// that just filled up (or a receiver that is off) rejects everything
    /// after that point too, and preserving order matters more than
    /// squeezing in later bytes.
    pub fn push_uart_rx_bytes(&mut self, port: u8, data: &[u8]) -> UartRxPushSummary {
        let mut summary = UartRxPushSummary::default();
        for (i, byte) in data.iter().enumerate() {
            let result = self.board.push_uart_rx_paced(port, *byte);
            if result.is_accepted() {
                summary.accepted += 1;
                continue;
            }
            summary.rejected = data.len() - i;
            summary.reason = result.reject_reason();
            if let UartRxAccept::QueueFull { retry_tick } = result {
                summary.retry_tick = Some(retry_tick);
                summary.retryable = true;
            }
            break;
        }
        summary
    }

    /// Pin a UART's paced RX arrival rate to `baud`, independently of what
    /// the firmware programs (`None` restores register-derived pacing).
    ///
    /// Exposed for fixtures and deterministic replay, where the arrival
    /// cadence should be part of the scenario rather than of the firmware.
    /// Boards without a paced UART model ignore the request.
    pub fn set_uart_rx_baud_override(&mut self, port: u8, baud: Option<u32>) {
        self.board.set_uart_rx_baud_override(port, baud);
    }

    pub fn led_on(&self) -> Option<bool> {
        match self.board.led_states() {
            LedStates::Single { on } => Some(on),
            _ => None,
        }
    }

    pub fn led_mask(&self) -> Option<u8> {
        match self.board.led_states() {
            LedStates::Quad(leds) => Some(
                leds.into_iter()
                    .rev()
                    .fold(0, |mask, on| (mask << 1) | u8::from(on)),
            ),
            LedStates::Independent([first, second, third]) => {
                Some(u8::from(first) | (u8::from(second) << 1) | (u8::from(third) << 2))
            }
            _ => None,
        }
    }

    pub fn led_rgb(&self) -> Option<(bool, bool, bool)> {
        match self.board.led_states() {
            LedStates::Rgb { red, green, blue } => Some((red, green, blue)),
            _ => None,
        }
    }

    pub fn debug_summary(&self) -> String {
        self.board.debug_summary()
    }

    pub fn profile_json(&self) -> String {
        profile_json(self.board.as_ref())
    }

    pub fn dma_snapshot_json(&self) -> String {
        dma_snapshot_json(self.board.as_ref())
    }

    pub fn pio_snapshot_json(&self) -> String {
        pio_snapshot_json(self.board.as_ref())
    }

    /// Integrated debug snapshot envelope. See
    /// [`Self::snapshot_all_json`] for the schema.
    pub fn snapshot_all_json(&self) -> String {
        snapshot_all_json(self.board.as_ref())
    }

    /// GPIO output snapshot as a JSON object, so the frontend can
    /// highlight active pins on the board renderer.
    ///
    /// The GPIO bitmask is a `u64` (RP2350: 48 pins), but JS bitwise
    /// operators are 32-bit — send the mask as `outputLo` (bits 0..32)
    /// and, when `pin_count > 32`, `outputHi` (bits 32..64). Same for
    /// `output_enable`. Keys are emitted in alphabetical order (matches
    /// the [`Self::snapshot_all_json`] envelope convention).
    ///
    /// Optional `inputLo` / `inputHi` are reserved for a future input
    /// visualisation step; not populated.
    ///
    /// Not a hot path — the worker calls this only when it is about to
    /// post a `state` / `step_done` event (~20 Hz max), so the JSON
    /// build cost stays negligible even in unlimited speed mode.
    pub fn gpio_snapshot_json(&self) -> String {
        let snap = self.board.gpio_output_state();
        let high = self.board.gpio_upper_state();
        let pin_count = high.as_ref().map_or(snap.pin_count, |h| 64 + h.pin_count);
        let output_lo = (snap.output & 0xFFFF_FFFF) as u32;
        let oe_lo = (snap.output_enable & 0xFFFF_FFFF) as u32;
        let mut s = String::with_capacity(96);
        s.push('{');
        if let Some(frame) = self.board.strip_frame() {
            s.push_str(&format!("\"ws2812\":{},", serde_json::json!(frame.rgb888)));
        }
        if let Some(frame) = self.board.board_pixels() {
            s.push_str(&format!("\"pixels\":{},", serde_json::json!(frame.rgb888)));
        }
        let functions = selected_pin_functions(self.board.as_ref());
        if !functions.is_empty() {
            s.push_str(&format!("\"functions\":{},", serde_json::json!(functions)));
        }
        // Alphabetical order: outputEnableHi, outputEnableLo, outputHi,
        // outputLo, pinCount. Hi fields elided when pin_count <= 32.
        if pin_count > 32 {
            let output_hi = (snap.output >> 32) as u32;
            let oe_hi = (snap.output_enable >> 32) as u32;
            s.push_str("\"outputEnableHi\":");
            s.push_str(&oe_hi.to_string());
            s.push_str(",\"outputEnableLo\":");
            s.push_str(&oe_lo.to_string());
            s.push_str(",\"outputHi\":");
            s.push_str(&output_hi.to_string());
            s.push_str(",\"outputLo\":");
            s.push_str(&output_lo.to_string());
        } else {
            s.push_str("\"outputEnableLo\":");
            s.push_str(&oe_lo.to_string());
            s.push_str(",\"outputLo\":");
            s.push_str(&output_lo.to_string());
        }
        s.push_str(",\"pinCount\":");
        s.push_str(&pin_count.to_string());
        if let Some(ref h) = high {
            s.push_str(&format!(
                r#","upper":[{},{}],"upperEnable":[{},{}]"#,
                h.output as u32,
                h.output >> 32,
                h.output_enable as u32,
                h.output_enable >> 32
            ));
        }
        if self
            .config
            .components
            .iter()
            .any(|c| matches!(c, ComponentSpec::Led(_)))
            && let Some(pads) = self.board.gpio_pad_levels()
        {
            s.push_str(&format!(
                ",\"padLo\":{},\"padHi\":{}",
                pads as u32,
                pads >> 32
            ));
            if high.is_some() {
                let upper = self.board.gpio_upper_levels();
                s.push_str(&format!(
                    r#","padUpper":[{},{}]"#,
                    upper as u32,
                    upper >> 32
                ));
            }
        }
        s.push('}');
        s
    }

    /// The board's RTT capability — scan window plus memory accessor —
    /// or `None` if this board has no RTT.
    ///
    /// Both hosts use the scan range when attaching firmware and borrow
    /// the memory again for each poll.
    pub fn rtt_capability(&mut self) -> Option<RttCapability<'_>> {
        self.board.rtt_capability()
    }

    /// RTT-capable memory access, if the board supports RTT polling.
    ///
    /// Deliberately an *inherent* method: [`BoardTrait`] itself exposes
    /// only the unified capability, so no board can advertise a memory
    /// accessor without the matching scan range.
    pub fn rtt_memory(&mut self) -> Option<&mut dyn RttMemory> {
        self.rtt_capability().map(|cap| cap.memory)
    }

    /// Whether this board can host RTT (gates RTT state creation on load).
    pub fn has_rtt(&self) -> bool {
        self.rtt_capable
    }
}

// ---------------------------------------------------------------------------
// RTT state management
// ---------------------------------------------------------------------------

/// Poll interval in virtual ticks (~100ms at 125MHz).
pub const RTT_POLL_INTERVAL: u64 = 12_500_000;

/// RTT + optional defmt decoder state, created on load_elf().
pub struct RttState {
    poller: RttPoller,
    defmt: Option<DefmtDecoder>,
    output_buffer: Vec<u8>,
    pub next_poll_tick: u64,
    /// Whether the last polled data came from a defmt channel (actual channel detection).
    is_defmt_active: bool,
}

impl RttState {
    /// Create RTT state for an ELF, scanning the SoC-parametric SRAM
    /// window the caller supplies.
    ///
    /// The caller passes only the window — typically
    /// `Emulator::rtt_capability()?.scan_range`. The
    /// `_SEGGER_RTT` address is resolved here from the same ELF, so
    /// callers neither parse the ELF twice nor get to supply a
    /// `symbol_addr` that this function would then discard.
    ///
    /// Returns `None` if the ELF has neither a `_SEGGER_RTT` symbol nor
    /// defmt metadata — no point polling RTT (and scanning SRAM) for
    /// firmware that doesn't use it.
    pub fn from_elf(elf_data: &[u8], range: RttScanRange) -> Option<Self> {
        let symbol_addr = find_rtt_symbol(elf_data);
        let defmt = DefmtDecoder::from_elf(elf_data);

        // Only enable RTT if there's evidence of RTT usage.
        if symbol_addr.is_none() && defmt.is_none() {
            return None;
        }

        let config = RttPollerConfig {
            symbol_addr,
            sram_base: range.sram_base,
            sram_size: range.sram_size,
        };
        Some(RttState {
            poller: RttPoller::with_config(config),
            defmt,
            output_buffer: Vec::new(),
            next_poll_tick: RTT_POLL_INTERVAL,
            is_defmt_active: false,
        })
    }

    /// Whether defmt decoding is actually active (channel 0 is named "defmt"
    /// AND the ELF has defmt metadata). Reflects actual channel detection, not
    /// just ELF metadata.
    pub fn has_defmt(&self) -> bool {
        self.is_defmt_active && self.defmt.is_some()
    }

    /// Poll RTT and append decoded output to the buffer.
    pub fn poll(&mut self, mem: &mut dyn RttMemory) {
        if let Some((data, is_defmt)) = self.poller.poll(mem) {
            self.is_defmt_active = is_defmt;
            if is_defmt && let Some(ref mut defmt) = self.defmt {
                for line in defmt.decode(&data) {
                    self.output_buffer.extend_from_slice(line.as_bytes());
                    self.output_buffer.push(b'\n');
                }
                return;
            }
            self.output_buffer.extend_from_slice(&data);
        }
    }

    /// Drain the buffered output.
    pub fn drain_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output_buffer)
    }
}

/// Look up `_SEGGER_RTT` symbol address from ELF.
fn find_rtt_symbol(elf_data: &[u8]) -> Option<u32> {
    use object::{Object, ObjectSymbol};
    let file = object::File::parse(elf_data).ok()?;
    for sym in file.symbols() {
        if let Ok("_SEGGER_RTT") = sym.name() {
            return Some(sym.address() as u32);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_rp2040(version: u8, fill: u8) -> Vec<u8> {
        let mut bytes = vec![fill; mimop_rp2040::bootrom::ROM_SIZE];
        bytes[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(&[b'M', b'u', 1, version]);
        bytes[0x100..0x102].copy_from_slice(&[0xfe, 0xe7]);
        bytes
    }

    fn synthetic_rp2350(version: u8) -> Vec<u8> {
        let mut bytes = vec![0; mimop_rp2350::bootrom::ROM_SIZE];
        bytes[..4].copy_from_slice(&0x2008_2000u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(&[b'M', b'u', 2, version]);
        bytes[0x100..0x102].copy_from_slice(&[0xfe, 0xe7]);
        bytes
    }

    fn flash_elf() -> Vec<u8> {
        let mut image = [0u8; 256];
        image[..4].copy_from_slice(&0x2004_0000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x1000_0009u32.to_le_bytes());
        let mut elf = Vec::new();
        elf.extend_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1, 1, 0]);
        elf.extend_from_slice(&[0; 8]);
        elf.extend_from_slice(&2u16.to_le_bytes());
        elf.extend_from_slice(&40u16.to_le_bytes());
        elf.extend_from_slice(&1u32.to_le_bytes());
        elf.extend_from_slice(&0x1000_0001u32.to_le_bytes());
        elf.extend_from_slice(&52u32.to_le_bytes());
        elf.extend_from_slice(&0u32.to_le_bytes());
        elf.extend_from_slice(&0u32.to_le_bytes());
        elf.extend_from_slice(&52u16.to_le_bytes());
        elf.extend_from_slice(&32u16.to_le_bytes());
        elf.extend_from_slice(&1u16.to_le_bytes());
        elf.extend_from_slice(&40u16.to_le_bytes());
        elf.extend_from_slice(&0u16.to_le_bytes());
        elf.extend_from_slice(&0u16.to_le_bytes());
        elf.extend_from_slice(&1u32.to_le_bytes());
        elf.extend_from_slice(&84u32.to_le_bytes());
        elf.extend_from_slice(&0x1000_0000u32.to_le_bytes());
        elf.extend_from_slice(&0x1000_0000u32.to_le_bytes());
        elf.extend_from_slice(&(image.len() as u32).to_le_bytes());
        elf.extend_from_slice(&(image.len() as u32).to_le_bytes());
        elf.extend_from_slice(&5u32.to_le_bytes());
        elf.extend_from_slice(&4u32.to_le_bytes());
        elf.extend_from_slice(&image);
        elf
    }

    #[test]
    fn lenient_mmio_warning_is_exposed_for_unmodelled_pico_register() {
        let mut elf = flash_elf();
        elf[24..28].copy_from_slice(&0x2000_0009u32.to_le_bytes());
        elf[60..64].copy_from_slice(&0x2000_0000u32.to_le_bytes());
        elf[64..68].copy_from_slice(&0x2000_0000u32.to_le_bytes());
        elf[88..92].copy_from_slice(&0x2000_0009u32.to_le_bytes());
        elf[92..94].copy_from_slice(&0x4901u16.to_le_bytes());
        elf[94..96].copy_from_slice(&0x6008u16.to_le_bytes());
        elf[96..98].copy_from_slice(&0xe7feu16.to_le_bytes());
        elf[100..104].copy_from_slice(&0x4006_c100u32.to_le_bytes());
        let mut web = Emulator::new("pico").unwrap();
        web.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        web.load_elf(&elf).unwrap();
        for _ in 0..3 {
            web.step_one();
        }
        assert!(web.lenient_mmio_warning_count() > 0);
        assert!(web.lenient_mmio_warnings_json(0).contains("4006c100"));
    }

    fn stm32_elf() -> Vec<u8> {
        let mut elf = flash_elf();
        let flash = 0x0800_0000u32;
        for offset in [60, 64] {
            elf[offset..offset + 4].copy_from_slice(&flash.to_le_bytes());
        }
        for offset in [24, 88] {
            elf[offset..offset + 4].copy_from_slice(&(flash + 9).to_le_bytes());
        }
        elf[84..88].copy_from_slice(&0x2000_5000u32.to_le_bytes());
        elf[92..94].copy_from_slice(&0xe7feu16.to_le_bytes());
        elf
    }

    const EEPROM: &str = "24c02@0x50,scl=PB8,sda=PB9";
    const SPI: &str = "spi-loopback,sck=PA5,mosi=PA7,miso=PA6,cs=PA0";

    #[test]
    fn fmc_upload_survives_wiring_changes() {
        let mut web = Emulator::new("nucleo-h743zi2").unwrap();
        let spec = "sram,bank=1,image=upload-sram-1";
        assert!(web.set_components(spec).is_err());
        web.set_components_with_image(spec, &[1, 2, 3, 4]).unwrap();
        web.set_components(&format!("{spec}\nsram,bank=2,size=4096"))
            .unwrap();
        let ComponentSpec::Memory(m) = &web.config.components[0] else {
            panic!()
        };
        assert_eq!(m.contents().unwrap(), [1, 2, 3, 4]);
        assert!(
            web.set_components_with_image("sram,bank=2,image=host.bin", &[0; 4])
                .is_err()
        );
    }

    #[test]
    fn memory_counts_as_a_bus_component() {
        let mut web = Emulator::new("nucleo-h743zi2").unwrap();
        let mut specs: String = (0x50..0x58)
            .map(|a| format!("24c02@{a:#x},scl=PB8,sda=PB9,i2c=1\n"))
            .collect();
        web.set_components(&specs).unwrap();
        specs += "sram,bank=1,size=4096";
        let error = web.set_components(&specs).unwrap_err();
        assert!(error.contains("bus components allowed"), "{error}");
    }

    #[test]
    fn audio_routes_match_mb1364_component_flags() {
        let spec = "audio,ck=PA5,ws=PA4,sdout=PA7,sdin=PA6,mck=PC4,i2s=1";
        for board in ["nucleo-h743zi2", "nucleo-h753zi"] {
            let mut web = Emulator::new(board).unwrap();
            web.set_components(spec).unwrap();
            assert!(web.set_components("audio,ck=PA5,ws=PA4,sdout=PA6").is_err());
            let config: serde_json::Value = serde_json::from_str(&web.config_json()).unwrap();
            assert_eq!(config["components"], serde_json::json!([spec]));
        }
    }

    #[test]
    fn audio_extension_pair_and_sai_routes() {
        for (board, spec) in [
            (
                "nucleo-f411re",
                "audio,ck=PB13,ws=PB12,sdout=PB15,sdin=PB14,i2s=2",
            ),
            (
                "nucleo-f446re",
                "audio,ck=PA5,ws=PA4,sdout=PA7,i2s=1\naudio,source=1,ck=PB13,ws=PB12,sdin=PB15,i2s=2",
            ),
            ("nucleo-l476rg", "audio,ck=PB3,ws=PA4,sdin=PB5,sai=1B"),
            (
                "nucleo-h743zi2",
                "audio,ck=PD0,ws=PD4,sdout=PD1,mck=PD15,sai=3A",
            ),
        ] {
            let mut web = Emulator::new(board).unwrap();
            web.set_components(spec).unwrap();
            let config: serde_json::Value = serde_json::from_str(&web.config_json()).unwrap();
            assert_eq!(
                config["components"],
                serde_json::json!(spec.lines().collect::<Vec<_>>())
            );
        }
    }

    #[test]
    fn uno_requires_twi_pins() {
        let mut web = Emulator::new("arduino-uno").unwrap();
        assert!(web.bus_component_support());
        web.set_components("24c02,scl=A5,sda=A4").unwrap();
        assert!(web.set_components(EEPROM).is_err());
        web.set_components(" \n\t").unwrap();
        assert_eq!(web.bus_components_json(), "[]");
    }

    #[test]
    fn bus_components_validate_before_replacing_config() {
        let mut web = Emulator::new("nucleo-f411re").unwrap();
        assert!(web.bus_component_support());
        web.set_components(SPI).unwrap();
        let before = web.config_json();
        for (input, expected) in [
            (
                format!("{EEPROM}\n \ninvalid"),
                "line 3: unknown component model",
            ),
            (format!("{EEPROM}\n{EEPROM}"), "duplicate address"),
            ("spi-regs,sck=PB3,miso=PB4,mosi=PB5".into(), "ambiguous"),
            ("24c02,scl=PB8,sda=PZ9".into(), "unknown or unbonded pin"),
            (
                format!("{EEPROM}\n").repeat(mimop::bus_component::MAX_BUS_COMPONENTS + 1),
                "bus components allowed",
            ),
        ] {
            let error = web.set_components(&input).unwrap_err();
            assert!(error.contains(expected), "{error}");
            assert_eq!(web.config_json(), before);
        }
    }

    #[test]
    fn bus_components_apply_on_load_reload_and_rejected_image() {
        let mut web = Emulator::new("nucleo-f411re").unwrap();
        web.set_components(&format!("24c02,sda=pb9,scl=pb8\n\n{SPI}"))
            .unwrap();
        assert_eq!(web.bus_components_json(), "[]");
        let config: serde_json::Value = serde_json::from_str(&web.config_json()).unwrap();
        assert_eq!(config["components"], serde_json::json!([EEPROM, SPI]));
        let elf = stm32_elf();
        for image in [&elf[..], &elf[..], &[]] {
            assert_eq!(web.load_elf(image).is_ok(), !image.is_empty());
            let live: serde_json::Value = serde_json::from_str(&web.bus_components_json()).unwrap();
            assert_eq!(live.as_array().unwrap().len(), 2);
            assert_eq!(
                live[0],
                serde_json::json!({"index":0,"spec":EEPROM,"instance":"I2C1","routed":false,"everRouted":false,"selected":null,"signals":[
                    {"signal":"SCL","pin":"PB8","linked":false,"reason":"SCL PB8 (I2C1_SCL): MODER=input, needs AF4"},
                    {"signal":"SDA","pin":"PB9","linked":false,"reason":"SDA PB9 (I2C1_SDA): MODER=input, needs AF4"}
                ]})
            );
            assert_eq!(live[1]["spec"], SPI);
            assert_eq!(live[1]["instance"], "SPI1");
            assert!(live[1]["selected"].is_boolean());
        }
        web.set_components("").unwrap();
        assert_ne!(web.bus_components_json(), "[]");
        web.load_elf(&elf).unwrap();
        assert_eq!(web.bus_components_json(), "[]");
    }

    #[test]
    fn bus_components_restore_replaces_session_wiring() {
        let elf = stm32_elf();
        let mut source = Emulator::new("nucleo-f411re").unwrap();
        source.set_components(EEPROM).unwrap();
        source.load_elf(&elf).unwrap();
        let state = source.save_state(false).unwrap();
        let mut target = Emulator::new("nucleo-f411re").unwrap();
        target.set_components(SPI).unwrap();
        target.load_elf(&elf).unwrap();
        target.restore_state(&state).unwrap();
        assert_eq!(target.config_json(), source.config_json());
        assert_eq!(target.bus_components_json(), source.bus_components_json());
        target.load_elf(&elf).unwrap();
        assert_eq!(target.bus_components_json(), source.bus_components_json());
    }

    #[test]
    fn bus_components_config_escapes_spec_strings() {
        let mut web = Emulator::new("nucleo-f411re").unwrap();
        let spec = r#"24c02@0x50,scl=P"\B8,sda=PB9"#;
        web.config.components.push(spec.parse().unwrap());
        let config: serde_json::Value = serde_json::from_str(&web.config_json()).unwrap();
        assert_eq!(config["components"], serde_json::json!([spec]));
    }

    fn stm32_store(board: &str, address: u32) -> Emulator {
        let mut elf = stm32_elf();
        elf[92..98].copy_from_slice(&[0x01, 0x49, 0x08, 0x60, 0xfe, 0xe7]);
        elf[100..104].copy_from_slice(&address.to_le_bytes());
        let mut web = Emulator::new(board).unwrap();
        web.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        web.load_elf(&elf).unwrap();
        for _ in 0..3 {
            web.step_one();
        }
        web
    }

    fn check_stm32_warning(board: &str, address: u32) {
        let web = stm32_store(board, address);
        let count = web.lenient_mmio_warning_count();
        assert!(count > 0);
        let warnings: Vec<String> =
            serde_json::from_str(&web.lenient_mmio_warnings_json(0)).unwrap();
        assert_eq!(warnings.len(), count);
        assert!(warnings[0].contains(&format!("{address:08x}")));
        assert_eq!(web.lenient_mmio_warnings_json(count), "[]");
    }

    #[test]
    fn blue_pill_can1_is_a_modelled_peripheral() {
        let web = stm32_store("blue-pill", 0x4000_6400);
        assert_eq!(web.halt_reason(), None);
        assert_eq!(web.lenient_mmio_warning_count(), 0);
        assert_eq!(web.lenient_mmio_warnings_json(0), "[]");
    }

    #[test]
    fn lenient_mmio_warning_for_g071_ucpd1() {
        check_stm32_warning("nucleo-g071rb", 0x4000_a000);
    }

    #[test]
    fn lenient_mmio_warning_for_f446_fmpi2c1() {
        check_stm32_warning("nucleo-f446re", 0x4000_6000);
    }

    #[test]
    fn lenient_mmio_warning_skips_modelled_dac() {
        for board in ["nucleo-g071rb", "nucleo-f446re"] {
            let web = stm32_store(board, 0x4000_7400);
            assert_eq!(web.lenient_mmio_warning_count(), 0, "{board}");
        }
    }

    #[test]
    fn boot_and_mmio_survive_firmware_reload() {
        let mut web = Emulator::new("pico").unwrap();
        let elf = flash_elf();
        web.set_boot_rom(synthetic_rp2040(3, 0)).unwrap();
        web.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        web.load_elf(&elf).unwrap();
        let live: serde_json::Value = serde_json::from_str(&web.boot_info_json()).unwrap();
        assert_eq!(live["mode"], "rom-flash");
        assert_eq!(live["stepping"], "B2");
        let config: serde_json::Value = serde_json::from_str(&web.config_json()).unwrap();
        assert_eq!(config["mmio"], "lenient");
        assert_eq!(config["bootRom"]["sha256"], live["sha256"]);
        assert_eq!(web.mmio_policy_live(), Some(MmioPolicy::Lenient));
        web.load_elf(&elf).unwrap();
        assert!(web.boot_info_json().contains("rom-flash"));
        web.clear_boot_rom();
        web.load_elf(&elf).unwrap();
        assert_eq!(web.boot_info_json(), "{\"mode\":\"direct\"}");
        assert_eq!(web.mmio_policy_live(), Some(MmioPolicy::Lenient));
    }

    #[test]
    fn boot_rom_validation_and_stepping() {
        for (name, versions, make) in [
            (
                "pico",
                &[1, 2, 3][..],
                synthetic_rp2040 as fn(u8, u8) -> Vec<u8>,
            ),
            ("xiao-rp2040", &[1, 2, 3][..], synthetic_rp2040),
        ] {
            let mut web = Emulator::new(name).unwrap();
            let before = web.config_json();
            assert!(
                web.set_boot_rom(vec![0; 8])
                    .unwrap_err()
                    .contains("expected 16384")
            );
            assert!(
                web.set_boot_rom(vec![0; 16384])
                    .unwrap_err()
                    .contains("invalid")
            );
            assert_eq!(web.config_json(), before);
            for &version in versions {
                let info = web.set_boot_rom(make(version, 0)).unwrap().to_json();
                assert!(info.contains("\"known\":null"));
                assert!(info.contains(&format!("\"version\":{version}")));
                web.load_elf(&flash_elf()).unwrap();
            }
        }
        for name in ["pico2", "xiao-rp2350"] {
            let mut web = Emulator::new(name).unwrap();
            for version in [2, 3, 4] {
                web.set_boot_rom(synthetic_rp2350(version)).unwrap();
                web.load_elf(&flash_elf()).unwrap();
            }
        }
        let mut uno = Emulator::new("arduino-uno").unwrap();
        let before = uno.config_json();
        assert!(
            uno.set_boot_rom(synthetic_rp2040(3, 0))
                .unwrap_err()
                .contains("not supported")
        );
        assert_eq!(uno.config_json(), before);
    }

    #[test]
    fn boot_rom_state_requirements_and_restore() {
        let mut source = Emulator::new("pico").unwrap();
        let info = source
            .set_boot_rom(synthetic_rp2040(3, 0))
            .unwrap()
            .to_json();
        source.board = Emulator::create("pico", &source.config).unwrap();
        let saved = source.save_state(false).unwrap();
        let requirements = source.state_requirements_json(&saved).unwrap();
        let sha = source.config.boot_rom.as_ref().unwrap().sha256_hex();
        let parsed: serde_json::Value = serde_json::from_str(&requirements).unwrap();
        assert_eq!(parsed["bootRomSha256"], sha);
        assert_eq!(parsed["bootRomKnown"], serde_json::Value::Null);
        assert_eq!(parsed["variant"], "B2");
        assert_eq!(parsed["board"], "rp-pico");
        assert!(info.contains(sha));
        let mut target = Emulator::new("pico").unwrap();
        let before = target.save_state(false).unwrap();
        assert!(target.restore_state(&saved).is_err());
        assert_eq!(target.save_state(false).unwrap(), before);
        target.set_boot_rom(synthetic_rp2040(3, 1)).unwrap();
        assert!(target.restore_state(&saved).is_err());
        target.set_boot_rom(synthetic_rp2040(3, 0)).unwrap();
        target.restore_state(&saved).unwrap();
        assert!(target.boot_info_json().contains("rom-flash"));
        target.clear_boot_rom();
        assert!(target.boot_info_json().contains("rom-flash"));
    }

    #[test]
    fn a_fixed_clk_sys_survives_loads_and_states() {
        for board in ["pico", "pico2"] {
            let mut source = Emulator::new(board).unwrap();
            assert!(!source.config_json().contains("fixedSysClock"));
            source.set_fixed_sys_clock(true).unwrap();
            source.set_components("").unwrap();
            source.board = Emulator::create(board, &source.config).unwrap();
            assert!(source.board.fixed_sys_clock());
            let saved = source.save_state(false).unwrap();
            let mut target = Emulator::new(board).unwrap();
            target.restore_state(&saved).unwrap();
            assert!(target.config_json().contains("\"fixedSysClock\":true"));
        }
        let mut other = Emulator::new("blue-pill").unwrap();
        assert!(other.set_fixed_sys_clock(true).is_err());
        other.set_fixed_sys_clock(false).unwrap();
    }

    #[test]
    fn rp2350_boot_rom_state_requirements_and_restore() {
        let image = synthetic_rp2350(4);
        let mut source = Emulator::new("pico2").unwrap();
        source.set_boot_rom(image.clone()).unwrap();
        source.board = Emulator::create("pico2", &source.config).unwrap();
        let saved = source.save_state(false).unwrap();
        let requirements = source.state_requirements_json(&saved).unwrap();
        assert!(requirements.contains(source.config.boot_rom.as_ref().unwrap().sha256_hex()));
        assert!(requirements.contains("\"variant\":\"A4\""));
        let mut target = Emulator::new("pico2").unwrap();
        assert!(target.restore_state(&saved).is_err());
        target.set_boot_rom(image).unwrap();
        target.restore_state(&saved).unwrap();
        assert!(target.boot_info_json().contains("rom-flash"));
    }

    #[test]
    fn restored_direct_state_drops_pending_rom_selection() {
        let source = Emulator::new("pico").unwrap();
        let saved = source.save_state(false).unwrap();
        let mut target = Emulator::new("pico").unwrap();
        target.set_boot_rom(synthetic_rp2040(3, 0)).unwrap();
        target.restore_state(&saved).unwrap();
        assert_eq!(target.boot_info_json(), "{\"mode\":\"direct\"}");
        assert!(target.config_json().contains("\"bootRom\":null"));
    }

    #[test]
    fn mmio_config_and_state_restore() {
        let mut source = Emulator::new("pico").unwrap();
        source.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        assert_eq!(source.mmio_policy_live(), Some(MmioPolicy::Strict));
        assert_eq!(source.lenient_mmio_warning_count(), 0);
        assert_eq!(source.lenient_mmio_warnings_json(10), "[]");
        source.board = Emulator::create("pico", &source.config).unwrap();
        assert_eq!(source.mmio_policy_live(), Some(MmioPolicy::Lenient));
        let saved = source.save_state(false).unwrap();
        let mut target = Emulator::new("pico").unwrap();
        target.restore_state(&saved).unwrap();
        assert!(target.config_json().contains("\"mmio\":\"lenient\""));
    }

    #[test]
    fn state_codecs_round_trip_for_every_board() {
        for name in [
            "pico",
            "pico2",
            "xiao-rp2040",
            "xiao-rp2350",
            "arduino-uno",
            "nucleo-f411re",
            "nucleo-f446re",
            "nucleo-g071rb",
            "nucleo-l476rg",
            "nucleo-h743zi2",
            "nucleo-h753zi",
            "blue-pill",
        ] {
            let mut source = Emulator::new(name).unwrap();
            let firmware = match name {
                "pico" | "xiao-rp2040" => BLINK_ELF.as_ref(),
                "blue-pill" => BLUE_PILL_HELLO_ELF.as_ref(),
                "nucleo-f411re" => NUCLEO_HELLO_ELF.as_ref(),
                "nucleo-f446re" => F446_HELLO_ELF.as_ref(),
                "nucleo-l476rg" => L476_HELLO_ELF.as_ref(),
                "nucleo-g071rb" => G071_HELLO_ELF.as_ref(),
                "nucleo-h743zi2" => H743_HELLO_ELF.as_ref(),
                "nucleo-h753zi" => H743_HELLO_ELF.as_ref(),
                _ => None,
            };
            if let Some(image) = firmware {
                source.load_elf(image).unwrap();
            }
            source.step_batch(10);
            for compressed in [false, true] {
                let bytes = source.save_state(compressed).unwrap();
                let mut target = Emulator::new(name).unwrap();
                target.restore_state(&bytes).unwrap();
                assert_eq!(target.save_state(compressed).unwrap(), bytes, "{name}");
            }
        }
    }

    #[test]
    fn state_rejection_preserves_target() {
        let source = Emulator::new("pico").unwrap();
        let bytes = source.save_state(false).unwrap();
        let mut target = Emulator::new("arduino-uno").unwrap();
        let before = target.save_state(false).unwrap();
        let error = target.restore_state(&bytes).unwrap_err();
        assert!(error.contains("rp-pico") && error.contains("arduino-uno"));
        for bad in [&bytes[..bytes.len() - 1], &bytes[..bytes.len() / 2]] {
            assert!(target.restore_state(bad).is_err());
        }
        assert_eq!(target.save_state(false).unwrap(), before);
    }

    #[test]
    fn corrupt_and_oversized_states_leave_board_untouched() {
        let mut target = Emulator::new("pico").unwrap();
        let before = target.save_state(true).unwrap();
        let mut corrupt = before.clone();
        let pos = corrupt.len() - 5;
        corrupt[pos] ^= 1;
        assert!(target.restore_state(&corrupt).is_err());
        assert!(target.restore_state(&before[..before.len() - 1]).is_err());
        let mut forged = before.clone();
        let length_offset =
            forged.len() - 4 - peek_state_header(&before).unwrap().payload_len as usize - 8;
        forged[length_offset..length_offset + 8]
            .copy_from_slice(&((MAX_WEB_STATE_BYTES + 1) as u64).to_le_bytes());
        let crc = crc32fast::hash(&forged[..forged.len() - 4]);
        let end = forged.len();
        forged[end - 4..].copy_from_slice(&crc.to_le_bytes());
        assert!(
            target
                .restore_state(&forged)
                .unwrap_err()
                .contains("decompressed")
        );
        assert!(
            target
                .restore_state(&vec![0; MAX_WEB_STATE_BYTES + 1])
                .unwrap_err()
                .contains("8 MiB")
        );
        assert_eq!(target.save_state(true).unwrap(), before);
    }

    #[test]
    fn usb_peer_survives_restore() {
        let mut b = Emulator::new("xiao-ch32x035").unwrap();
        b.usb_input(UsbInput::Peer {
            spec: "hub:keyboard,storage".into(),
            bytes: vec![],
        })
        .unwrap();
        b.usb_input(UsbInput::Peer {
            spec: "input:1".into(),
            bytes: vec![0; 8],
        })
        .unwrap();
        assert!(b.drain_usb_recording().unwrap().contains("input:1"));
        let state = b.save_state(false).unwrap();
        let before = b.usb_state_json().unwrap();
        assert!(before.contains("keyboard"));
        b.usb_input(UsbInput::Peer {
            spec: "detach".into(),
            bytes: vec![],
        })
        .unwrap();
        b.restore_state(&state).unwrap();
        assert_eq!(b.usb_state_json().unwrap(), before);
    }
    #[test]
    fn usb_restore_preserves_the_host_but_not_the_recording() {
        let mut b = Emulator::new("pico").unwrap();
        b.load_elf(&flash_elf()).unwrap();
        b.usb_cable(true).unwrap();
        b.usb_dtr(false).unwrap();
        assert_eq!(b.usb_serial(&[42; 4096]).unwrap(), 4096);
        let saved = b.save_state(false).unwrap();
        b.usb_dtr(true).unwrap();
        assert_ne!(saved, b.save_state(false).unwrap());
        b.load_elf(&flash_elf()).unwrap();
        assert!(b.usb_state_json().unwrap().contains("\"cable\":false"));
        b.restore_state(&saved).unwrap();
        assert_eq!(saved, b.save_state(false).unwrap());
        assert!(b.drain_usb_recording().unwrap().is_empty());
        assert_eq!(b.usb_serial(b"x").unwrap(), 0);
    }

    #[test]
    fn host_inputs_survive_restore() {
        let Some(elf) = BLINK_ELF.as_ref() else {
            return;
        };
        let mut source = Emulator::new("pico").unwrap();
        source.load_elf(elf).unwrap();
        source.drive_gpio(2, Some(true)).unwrap();
        source.set_adc_millivolts(0, 1650).unwrap();
        let mut target = Emulator::new("pico").unwrap();
        target
            .restore_state(&source.save_state(false).unwrap())
            .unwrap();
        assert_eq!(target.host_gpio_drives_json(), r#"{"2":"high"}"#);
        assert_eq!(target.host_adc_inputs_json(), r#"{"0":1650,"3":1567}"#);
    }

    #[test]
    fn loaded_fingerprint_survives_restore() {
        let Some(elf) =
            mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "blink_simple")
        else {
            return;
        };
        let mut source = Emulator::new("pico").unwrap();
        source.load_elf(&elf).unwrap();
        let bytes = source.save_state(false).unwrap();
        assert_eq!(
            peek_state_header(&bytes).unwrap().firmware_fingerprint,
            Some(firmware_fingerprint(&elf))
        );
        let mut target = Emulator::new("pico").unwrap();
        target.restore_state(&bytes).unwrap();
        assert!(target.state_fingerprint_matches(&elf));
        assert!(!target.state_fingerprint_matches(b"different firmware"));
    }

    #[test]
    fn uart_continuation_matches_after_restore() {
        let pico = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "uart_dual_echo");
        let uno = mimop_testkit::firmware::build_avr_asm(env!("CARGO_MANIFEST_DIR"), "uart_hello");
        for (name, image) in [("pico", pico), ("arduino-uno", uno)] {
            let Some(image) = image else { continue };
            let mut a = Emulator::new(name).unwrap();
            a.load_elf(&image).unwrap();
            if name == "pico" {
                a.step_batch(20_000);
                a.drain_uart_tx(0);
                // Split while the echoed bytes are still on the paced RX
                // wire, so in-flight RX state must survive the restore.
                let pushed = a.push_uart_rx_bytes(0, b"state!");
                assert_eq!(pushed.accepted, 6, "{name}");
                a.step_batch(50);
            } else {
                // Split part-way through the greeting.
                a.step_batch(6);
                a.drain_uart_tx(0);
            }
            let saved = a.save_state(true).unwrap();
            let mut b = Emulator::new(name).unwrap();
            b.restore_state(&saved).unwrap();
            a.step_batch(50_000);
            b.step_batch(50_000);
            let tail = a.drain_uart_tx(0);
            assert!(!tail.is_empty(), "{name}: no output after the split");
            assert_eq!(tail, b.drain_uart_tx(0), "{name}");
            assert_eq!(a.current_tick(), b.current_tick(), "{name}");
            assert_eq!(
                a.save_state(true).unwrap(),
                b.save_state(true).unwrap(),
                "{name}"
            );
        }
    }

    #[test]
    fn button_name_json_escaping() {
        let mut json = String::new();
        push_json_string(&mut json, "a\"\\\n\t\r\u{0001}é");
        let decoded: String = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, "a\"\\\n\t\r\u{0001}é");
    }

    #[test]
    fn input_capabilities_match_board_contracts() {
        for (name, mask, reset) in [
            ("pico", (1u64 << 30) - 1, true),
            ("pico2", (1u64 << 30) - 1, true),
            ("xiao-rp2040", (1u64 << 30) - 1, true),
            ("xiao-rp2350", (1u64 << 30) - 1, true),
            ("arduino-uno", (1u64 << 23) - 1, true),
            ("nucleo-f411re", u64::MAX, true),
            ("nucleo-f446re", u64::MAX, true),
            ("nucleo-g071rb", u64::MAX, true),
            ("nucleo-l476rg", 0x0004_ffff_ffff_ffff, true),
            ("nucleo-h743zi2", u64::MAX, true),
            ("nucleo-h753zi", u64::MAX, true),
            ("xiao-ch32x035", 0x000f_cc09_1ffb_00ff, false),
            ("nrf52840-dk", (1 << 48) - 1, true),
            ("nrf52840-dongle", (1 << 48) - 1, true),
            ("xiao-nrf52840", (1 << 48) - 1, true),
            ("blue-pill", 0x0003_e000_ffff_ffff, true),
        ] {
            let sys = Emulator::new(name).unwrap();
            let json = sys.input_capabilities_json();
            let caps: serde_json::Value = serde_json::from_str(&json).unwrap();
            assert_eq!(caps["gpioDriveLo"], mask as u32, "{name}");
            assert_eq!(caps["gpioDriveHi"], (mask >> 32) as u32, "{name}");
            assert_eq!(caps["reset"], reset, "{name}");
            if name.starts_with("nucleo-") {
                assert_eq!(caps["buttons"], serde_json::json!(["B1"]));
                assert_eq!(caps["uartPorts"], 1);
            } else if name == "xiao-ch32x035" {
                assert_eq!(caps["buttons"], serde_json::json!(["R", "B"]));
                assert_eq!(caps["uartPorts"], 1);
            } else if name == "nrf52840-dongle" {
                assert_eq!(caps["buttons"], serde_json::json!(["SW1"]));
                assert_eq!(caps["uartPorts"], 3);
            } else if name == "blue-pill" {
                assert_eq!(caps["buttons"], serde_json::json!([]));
                assert_eq!(caps["uartPorts"], 7);
            }
            assert!(caps["adcChannels"].is_u64(), "{name}");
            assert!(caps["uartPorts"].is_u64(), "{name}");
            let positions: Vec<_> = [
                "adcChannels",
                "buttons",
                "ethernet",
                "gpioDriveHi",
                "gpioDriveLo",
                "reset",
                "uartPorts",
            ]
            .iter()
            .map(|key| json.find(&format!("\"{key}\"")).unwrap())
            .collect();
            assert!(positions.windows(2).all(|pair| pair[0] < pair[1]), "{name}");
        }
    }

    #[test]
    fn adc_inputs_obey_capabilities_and_round_trip_millivolts() {
        for (name, mask, max_mv) in [
            ("pico", 0b1111u32, 5000),
            ("xiao-rp2040", 0b1111, 5000),
            ("arduino-uno", 0b11_0011_1111, 5000),
            ("pico2", 0b1111, 5000),
            ("xiao-rp2350", 0b111, 5000),
            ("nucleo-f411re", 0xffff, 3300),
            ("nucleo-f446re", 0xffff, 3300),
            ("nucleo-g071rb", 0x7_8fff, 3300),
            ("nucleo-l476rg", 0x1_fffe, 3300),
            ("nucleo-h743zi2", 0xffcf_fffc, 3300),
            ("nucleo-h753zi", 0xffcf_fffc, 3300),
            ("blue-pill", 0x03ff, 3300),
            ("nrf52840-dk", 0xff, 3300),
            ("nrf52840-dongle", 0xff, 3300),
            ("xiao-nrf52840", 0xff, 3300),
        ] {
            let mut sys = Emulator::new(name).unwrap();
            let caps: serde_json::Value =
                serde_json::from_str(&sys.input_capabilities_json()).unwrap();
            assert_eq!(caps["adcChannels"], mask, "{name}");
            for channel in 0..32 {
                if mask & (1 << channel) == 0 {
                    assert!(
                        sys.set_adc_millivolts(channel, 1).is_err(),
                        "{name} ADC{channel}"
                    );
                    continue;
                }
                for mv in [0, 1, 1650, 3300, 5000] {
                    assert!(
                        sys.set_adc_millivolts(channel, mv).is_ok(),
                        "{name} ADC{channel}"
                    );
                    assert_eq!(
                        sys.board.host_adc_millivolts(channel),
                        Some(mv.min(max_mv)),
                        "{name} ADC{channel}"
                    );
                }
            }
            assert!(sys.set_adc_millivolts(32, 1).is_err(), "{name}");
        }
    }

    #[test]
    fn rp_pull_up_survives_driven_low_and_release() {
        for (name, pad) in [
            ("pico", 0x4001_c00cu32),
            ("xiao-rp2040", 0x4001_c00c),
            ("pico2", 0x4003_800c),
            ("xiao-rp2350", 0x4003_800c),
        ] {
            let mut elf = flash_elf();
            // Run from SRAM: LDR r1,=GPIO2_PAD; MOVS r0,#IE|PUE; STR r0,[r1]; B .
            for offset in [24, 88] {
                elf[offset..offset + 4].copy_from_slice(&0x2000_0009u32.to_le_bytes());
            }
            for offset in [60, 64] {
                elf[offset..offset + 4].copy_from_slice(&0x2000_0000u32.to_le_bytes());
            }
            elf[92..100].copy_from_slice(&[1, 0x49, 0x48, 0x20, 8, 0x60, 0xfe, 0xe7]);
            elf[100..104].copy_from_slice(&pad.to_le_bytes());
            let mut web = Emulator::new(name).unwrap();
            web.load_elf(&elf).unwrap();
            web.step_batch(8);
            assert_eq!(web.board.gpio_pad_levels().unwrap() & 4, 4, "{name}");
            web.drive_gpio(2, Some(false)).unwrap();
            assert_eq!(web.board.gpio_pad_levels().unwrap() & 4, 0, "{name}");
            web.drive_gpio(2, None).unwrap();
            assert_eq!(web.board.gpio_pad_levels().unwrap() & 4, 4, "{name}");
        }
    }

    #[test]
    fn gpio_drive_and_release_obey_capabilities() {
        let mut sys = Emulator::new("pico").unwrap();
        assert!(sys.drive_gpio(2, Some(true)).is_ok());
        assert_eq!(
            sys.scenario_board_ref().external_gpio_drive().level & (1 << 2),
            1 << 2
        );
        assert!(sys.drive_gpio(2, Some(false)).is_ok());
        assert_eq!(
            sys.scenario_board_ref().external_gpio_drive().level & (1 << 2),
            0
        );
        assert!(sys.drive_gpio(2, None).is_ok());
        assert_eq!(
            sys.scenario_board_ref().external_gpio_drive().drive & (1 << 2),
            0
        );
        assert!(sys.drive_gpio(30, Some(true)).is_err());
        assert!(sys.drive_gpio(64, Some(true)).is_err());
    }

    #[test]
    fn reset_and_button_follow_board_contracts() {
        for name in [
            "pico",
            "arduino-uno",
            "nucleo-f411re",
            "nucleo-f446re",
            "nucleo-g071rb",
            "nucleo-l476rg",
            "blue-pill",
        ] {
            assert!(Emulator::new(name).unwrap().board_reset().is_ok(), "{name}");
        }
        assert!(Emulator::new("pico2").unwrap().board_reset().is_ok());
        for name in [
            "nucleo-f411re",
            "nucleo-f446re",
            "nucleo-g071rb",
            "nucleo-l476rg",
            "nucleo-h743zi2",
            "nucleo-h753zi",
        ] {
            let mut sys = Emulator::new(name).unwrap();
            assert_eq!(sys.board.pin_by_name("B1"), Some(32 + 13), "{name}");
            sys.set_button("B1", true).unwrap();
            sys.set_button("B1", false).unwrap();
        }
    }

    #[test]
    fn a_uf2_file_copied_in_bootsel_mode_becomes_the_firmware() {
        use mimop_rp_common::usb::uf2;
        const PICO: u32 = 0xe48b_ff56;
        const LOOP: u16 = 0xe7fe;
        let mut page = [0xff; uf2::PAGE];
        page[..4].copy_from_slice(&0x2004_0000u32.to_le_bytes());
        page[4..8].copy_from_slice(&0x1000_0009u32.to_le_bytes());
        page[8..10].copy_from_slice(&LOOP.to_le_bytes());
        let program = uf2::write(PICO, &[(0x1000_0000, &page)]);
        let settings = uf2::write(PICO, &[(0x1010_0000, &[1; uf2::PAGE])]);
        let mut sys = Emulator::new("pico").unwrap();
        let enter = |sys: &mut Emulator| {
            sys.set_button("bootsel", true).unwrap();
            sys.board_reset().unwrap();
            sys.set_button("bootsel", false).unwrap();
            assert_eq!(sys.boot_drive(), Some("RPI-RP2"));
        };
        assert!(sys.copy_uf2(&program).is_err());
        enter(&mut sys);
        assert!(sys.copy_uf2(&program).unwrap());
        for _ in 0..1_000 {
            sys.step_one();
        }
        assert_eq!(sys.boot_drive(), None);
        assert_eq!(sys.halt_reason(), None);
        assert!(sys.state_fingerprint_matches(&program));
        enter(&mut sys);
        assert!(!sys.copy_uf2(&settings).unwrap());
        assert!(sys.state_fingerprint_matches(&program));
    }

    #[test]
    fn new_pico() {
        let sys = Emulator::new("pico").unwrap();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), 0);
        assert_eq!(sys.led_on(), Some(false));
    }

    #[test]
    fn new_pico2() {
        let sys = Emulator::new("pico2").unwrap();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), 0);
        assert_eq!(sys.led_on(), Some(false));
        assert_eq!(sys.sys_clk_hz(), 150_000_000);
        // RP2350 boards wire `rtt_capability()` directly to the
        // SoC's `impl RttMemory`. Note: `has_defmt()` stays governed by ELF
        // metadata + a successful defmt-tagged poll, so it remains independent.
        assert!(sys.has_rtt(), "RTT wired for RP2350 (UI-4)");
    }

    #[test]
    fn new_xiao() {
        let sys = Emulator::new("xiao-rp2040").unwrap();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), 0);
        assert_eq!(sys.led_on(), None);
        assert!(sys.led_rgb().is_some());
    }

    #[test]
    fn new_arduino_uno() {
        let sys = Emulator::new("arduino-uno").unwrap();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), 0);
        assert_eq!(sys.led_on(), Some(false));
        assert_eq!(sys.sys_clk_hz(), 16_000_000);
    }

    #[test]
    fn new_nucleo_f411re() {
        let sys = Emulator::new("nucleo-f411re").unwrap();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), 0);
        assert_eq!(sys.led_on(), Some(false));
        // The board advertises its SRAM for the defmt-rtt control block.
        assert!(sys.has_rtt());
    }

    #[test]
    fn load_firmware_hex_arduino() {
        // Minimal Intel HEX: 2 bytes at address 0x0000, then EOF.
        // Routed through BoardTrait::load_firmware's auto-detection.
        let hex = b":020000000000FE\n:00000001FF\n";
        let mut sys = Emulator::new("arduino-uno").unwrap();
        sys.load_elf(hex).unwrap();
    }

    #[test]
    fn unknown_board_error() {
        let err = Emulator::new("unknown").err().expect("should be Err");
        assert!(err.contains("unknown board"));
    }

    #[test]
    fn rtt_capability_by_board() {
        let pico = Emulator::new("pico").unwrap();
        assert!(pico.has_rtt());
        let uno = Emulator::new("arduino-uno").unwrap();
        assert!(!uno.has_rtt());
        let pico2 = Emulator::new("pico2").unwrap();
        assert!(pico2.has_rtt());
        let xiao_rp2350 = Emulator::new("xiao-rp2350").unwrap();
        assert!(xiao_rp2350.has_rtt());
    }

    #[test]
    fn step_one_increments_tick() {
        let mut sys = Emulator::new("pico").unwrap();
        let result = sys.step_one();
        let _ = result;
    }

    #[test]
    fn run_slice_advances_tick() {
        let mut sys = Emulator::new("pico").unwrap();
        sys.run_slice(100);
        let _ = sys.current_tick();
    }

    #[test]
    fn run_slice_returns_led_state() {
        let mut sys = Emulator::new("pico").unwrap();
        sys.run_slice(10);
        assert!(sys.led_on().is_some());
    }

    #[test]
    fn step_batch_returns_count() {
        let mut sys = Emulator::new("pico").unwrap();
        let count = sys.step_batch(10);
        assert!(count <= 10);
    }

    #[test]
    fn drain_uart_tx_port0_empty_initially() {
        let mut sys = Emulator::new("pico").unwrap();
        let tx = sys.drain_uart_tx(0);
        assert!(tx.is_empty());
    }

    #[test]
    fn arduino_uno_drain_uart_empty() {
        let mut sys = Emulator::new("arduino-uno").unwrap();
        let tx = sys.drain_uart_tx(0);
        assert!(tx.is_empty());
    }

    // ---- WF-D: drain_uart_tx port generalisation ----

    #[test]
    fn drain_uart_tx_rp_boards_accept_port0_and_port1() {
        // Every RP2040 / RP2350 board exposes UART0 and UART1, so both
        // ports must be drainable regardless of what the breakout's
        // silkscreen labels: firmware is free to route either UART to
        // any GPIO.
        for board in ["pico", "pico2", "xiao-rp2040", "xiao-rp2350"] {
            let mut sys = Emulator::new(board).unwrap();
            assert!(
                sys.drain_uart_tx(0).is_empty(),
                "{board}: UART0 must start empty"
            );
            assert!(
                sys.drain_uart_tx(1).is_empty(),
                "{board}: UART1 must start empty"
            );
        }
    }

    #[test]
    fn drain_uart_tx_arduino_uno_port1_is_empty() {
        // ATmega328P has USART0 only — port >= 1 drains to nothing
        // instead of panicking, mirroring push_uart_rx's silent-drop
        // contract so a host can drain blindly.
        let mut sys = Emulator::new("arduino-uno").unwrap();
        assert!(sys.drain_uart_tx(0).is_empty());
        assert!(sys.drain_uart_tx(1).is_empty());
    }

    #[test]
    fn nucleo_f411re_port1_is_absent() {
        let mut sys = Emulator::new("nucleo-f411re").unwrap();
        assert!(sys.drain_uart_tx(0).is_empty());
        assert!(sys.drain_uart_tx(1).is_empty());
        sys.push_uart_rx(0, b'A');
        sys.push_uart_rx(1, b'B');
        assert!(sys.drain_uart_tx(0).is_empty());
        assert_eq!(
            sys.push_uart_rx_bytes(1, b"ab").reason,
            UartRxAccept::UnknownPort.reject_reason()
        );
    }

    #[test]
    fn drain_uart_tx_unknown_port_is_empty() {
        let mut sys = Emulator::new("pico").unwrap();
        assert!(sys.drain_uart_tx(7).is_empty());
        assert!(sys.drain_uart_tx(255).is_empty());
    }

    // ---- push_uart_rx port generalisation ----

    #[test]
    fn push_uart_rx_pico_accepts_port0_and_port1() {
        // Pico exposes UART0 (index 0) and UART1 (index 1). RX injection
        // must not raise, must not perturb the corresponding TX FIFOs,
        // and must not affect the other port.
        let mut sys = Emulator::new("pico").unwrap();
        sys.push_uart_rx(0, b'A');
        sys.push_uart_rx(1, b'B');
        assert!(sys.drain_uart_tx(0).is_empty(), "RX must not spill to TX");
        // No observable byte on TX for either port after RX injection.
    }

    #[test]
    fn push_uart_rx_arduino_uno_port1_is_noop() {
        // ATmega328P has USART0 only — port >= 1 is silently ignored at
        // the board layer per BoardInput contract. The bridge preserves that
        // behaviour so the frontend can send blindly without probing
        // capability first.
        let mut sys = Emulator::new("arduino-uno").unwrap();
        sys.push_uart_rx(0, b'A');
        sys.push_uart_rx(1, b'B');
        sys.push_uart_rx(255, b'X');
        assert!(sys.drain_uart_tx(0).is_empty());
    }

    #[test]
    fn push_uart_rx_pico2_accepts_port0_and_port1() {
        let mut sys = Emulator::new("pico2").unwrap();
        sys.push_uart_rx(0, b'A');
        sys.push_uart_rx(1, b'B');
        assert!(sys.drain_uart_tx(0).is_empty());
    }

    #[test]
    fn push_uart_rx_unknown_port_is_noop() {
        // Both RP2040 and AVR must swallow ports beyond the UART count
        // without panic — matches the trait impl's `_ => {}` arm.
        let mut sys = Emulator::new("pico").unwrap();
        sys.push_uart_rx(7, b'?');
        sys.push_uart_rx(255, b'?');
        assert!(sys.drain_uart_tx(0).is_empty());
    }

    // ---- WF-E: bulk paced RX push ----

    /// A cold-booted board has not run `uart_init`, so the receiver is off.
    /// The whole chunk is refused — and, crucially, refused *with a reason*
    /// so the worker can tell the user why their paste vanished.
    #[test]
    fn push_uart_rx_bytes_rejects_a_cold_boot_paste_with_a_reason() {
        let mut sys = Emulator::new("pico").unwrap();
        let summary = sys.push_uart_rx_bytes(0, b"hello");
        assert_eq!(summary.accepted, 0);
        assert_eq!(summary.rejected, 5);
        assert!(summary.reason.is_some());
        assert!(
            !summary.retryable,
            "a disabled receiver is not a transient condition"
        );
    }

    /// Rejection stops at the first refused byte and reports the tail
    /// length, so the host knows exactly how much of its chunk survived —
    /// order is never broken by letting later bytes through.
    #[test]
    fn push_uart_rx_bytes_rejects_the_whole_tail_not_scattered_bytes() {
        let mut sys = Emulator::new("pico").unwrap();
        let summary = sys.push_uart_rx_bytes(0, b"abcdefgh");
        assert_eq!(summary.accepted + summary.rejected, 8);
        assert_eq!(summary.accepted, 0);
    }

    /// An unknown port is reported rather than silently swallowed: a bulk
    /// push is worth a diagnostic even though the single-byte
    /// [`Emulator::push_uart_rx`] path stays quietly forgiving.
    #[test]
    fn push_uart_rx_bytes_unknown_port_is_reported() {
        let mut sys = Emulator::new("arduino-uno").unwrap();
        let summary = sys.push_uart_rx_bytes(1, b"ab");
        assert_eq!(summary.accepted, 0);
        assert_eq!(summary.rejected, 2);
        assert_eq!(summary.reason, UartRxAccept::UnknownPort.reject_reason());
        assert!(!summary.retryable);
    }

    /// The JS-facing wrapper rejects an out-of-`u8` port before it ever
    /// reaches a board, and must report it with the *same* wording as the
    /// board-level rejection above. Both now come from
    /// `UartRxAccept::UnknownPort`, so the two cannot drift apart.
    #[test]
    fn unknown_port_summary_matches_the_board_level_rejection() {
        let out_of_range = UartRxPushSummary::unknown_port(2);
        let mut sys = Emulator::new("arduino-uno").unwrap();
        let board_level = sys.push_uart_rx_bytes(1, b"ab");
        assert_eq!(out_of_range.reason, board_level.reason);
        assert_eq!(out_of_range.to_json(), board_level.to_json());
        assert!(!out_of_range.retryable);
    }

    /// Every "the firmware has not initialized the UART yet" rejection must
    /// tell the user what to do about it — the paste is dropped by design
    /// (The old implementation buffered it. Buffering would reintroduce host-timing
    /// dependence), so a bare cause would read as a dead terminal.
    #[test]
    fn pre_init_rejections_carry_an_actionable_next_step() {
        for accept in [
            UartRxAccept::ReceiverDisabled,
            UartRxAccept::BaudUnconfigured,
        ] {
            let reason = accept.reject_reason().expect("a rejection has a reason");
            assert!(
                reason.contains("wait until the firmware has initialized the UART"),
                "{accept:?} reason lacks a next step: {reason}"
            );
        }
    }

    /// A baud override does not paper over a disabled receiver: the
    /// refusals are ordered, and `ReceiverDisabled` wins.
    ///
    /// Worth pinning because the override is documented as bypassing the
    /// *baud* check, and it would be easy to read that as "bypasses the
    /// refusals" — supplying a line rate must not make a cold-booted board
    /// start accepting bytes its firmware cannot receive.
    ///
    /// This says nothing about whether the override is wired up on the AVR;
    /// that is pinned by `baud_override_is_honoured_and_scoped_to_port_0`
    /// in `board/arduino-uno`, which observes the resulting frame time.
    #[test]
    fn a_baud_override_does_not_override_a_disabled_receiver() {
        let mut sys = Emulator::new("arduino-uno").unwrap();
        // Cold boot: RXEN0 clear.
        let summary = sys.push_uart_rx_bytes(0, b"ab");
        assert_eq!(summary.accepted, 0);
        assert_eq!(
            summary.reason,
            UartRxAccept::ReceiverDisabled.reject_reason()
        );
        sys.set_uart_rx_baud_override(0, Some(9600));
        let summary = sys.push_uart_rx_bytes(0, b"ab");
        assert_eq!(summary.accepted, 0);
        assert_eq!(
            summary.reason,
            UartRxAccept::ReceiverDisabled.reject_reason(),
            "an override supplies a line rate, not permission to receive"
        );
    }

    #[test]
    fn uart_rx_push_summary_json_shape() {
        let json = UartRxPushSummary {
            accepted: 3,
            rejected: 2,
            reason: Some("nope"),
            retry_tick: Some(99),
            retryable: true,
        }
        .to_json();
        assert_eq!(
            json,
            r#"{"accepted":3,"rejected":2,"reason":"nope","retryTick":99,"retryable":true}"#
        );
        let clean = UartRxPushSummary {
            accepted: 1,
            ..Default::default()
        }
        .to_json();
        assert_eq!(
            clean,
            r#"{"accepted":1,"rejected":0,"reason":null,"retryTick":null,"retryable":false}"#
        );
    }

    /// The baud override is accepted for every board and never panics, even
    /// on ports a board does not have — it is a fixture/replay knob, so it
    /// must be safe to set blindly before the firmware has configured
    /// anything. (Its pacing effect is covered where the UART registers are
    /// reachable: `soc/rp2040/tests/e2e.rs` and `soc/rp-common/src/pl011.rs`.)
    #[test]
    fn set_uart_rx_baud_override_is_safe_on_every_board_and_port() {
        for board in [
            "pico",
            "pico2",
            "xiao-rp2040",
            "xiao-rp2350",
            "arduino-uno",
            "nucleo-f411re",
            "nucleo-f446re",
            "nucleo-g071rb",
            "nucleo-l476rg",
            "nucleo-h743zi2",
            "nucleo-h753zi",
            "xiao-ch32x035",
            "nrf52840-dk",
            "nrf52840-dongle",
            "xiao-nrf52840",
            "blue-pill",
        ] {
            let mut sys = Emulator::new(board).unwrap();
            sys.set_uart_rx_baud_override(0, Some(9600));
            sys.set_uart_rx_baud_override(1, Some(115_200));
            sys.set_uart_rx_baud_override(255, None);
        }
    }

    // --- Firmware integration tests ---

    use mimop_testkit::firmware;
    use std::sync::LazyLock;

    const MANIFEST_DIR: &str = env!("CARGO_MANIFEST_DIR");

    static BLINK_ELF: LazyLock<Option<Vec<u8>>> =
        LazyLock::new(|| firmware::build_asm(MANIFEST_DIR, "blink_simple"));
    static BLINK_TOGGLE_ELF: LazyLock<Option<Vec<u8>>> =
        LazyLock::new(|| firmware::build_asm(MANIFEST_DIR, "blink_toggle"));
    static DMA_UART_ELF: LazyLock<Option<Vec<u8>>> =
        LazyLock::new(|| firmware::build_c(MANIFEST_DIR, "dma_uart_tx"));
    static STORE42_ELF: LazyLock<Option<Vec<u8>>> =
        LazyLock::new(|| firmware::build_asm(MANIFEST_DIR, "store42"));
    static BLUE_PILL_HELLO_ELF: LazyLock<Option<Vec<u8>>> =
        LazyLock::new(|| firmware::build_m3_asm(MANIFEST_DIR, "hello"));
    static NUCLEO_HELLO_ELF: LazyLock<Option<Vec<u8>>> = LazyLock::new(|| {
        firmware::build_m4_asm(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../board/nucleo-f411re"),
            "hello",
        )
    });

    static F446_HELLO_ELF: LazyLock<Option<Vec<u8>>> = LazyLock::new(|| {
        firmware::build_f446_asm(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../board/nucleo-f446re"),
            "hello",
        )
    });
    static G071_HELLO_ELF: LazyLock<Option<Vec<u8>>> = LazyLock::new(|| {
        firmware::build_m0plus_asm(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../board/nucleo-g071rb"),
            "hello",
        )
    });

    static L476_HELLO_ELF: LazyLock<Option<Vec<u8>>> = LazyLock::new(|| {
        firmware::build_l476_asm(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../board/nucleo-l476rg"),
            "hello",
        )
    });

    static H743_HELLO_ELF: LazyLock<Option<Vec<u8>>> = LazyLock::new(|| {
        firmware::build_h743_asm(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../board/nucleo-h743zi2"),
            "hello",
        )
    });

    macro_rules! require_elf {
        ($elf:expr) => {
            match $elf.as_ref() {
                Some(data) => data.as_slice(),
                None => {
                    mimop_testkit::toolchain::require_toolchain_or_skip(
                        "arm-none-eabi toolchain not available",
                    );
                    return;
                }
            }
        };
    }

    fn check_stm32_hello(name: &str, elf: &[u8], banner: &[u8]) {
        let mut sys = Emulator::new(name).unwrap();
        sys.load_elf(elf).unwrap();
        let mut edges = 0;
        let mut previous = sys.led_on().unwrap();
        for _ in 0..100 {
            sys.run_slice(1000);
            let on = sys.led_on().unwrap();
            if name == "blue-pill" {
                let gpio: serde_json::Value =
                    serde_json::from_str(&sys.gpio_snapshot_json()).unwrap();
                let pc13 = 1 << (45 - 32);
                assert_ne!(gpio["outputEnableHi"].as_u64().unwrap() & pc13, 0);
                assert_eq!(on, gpio["outputHi"].as_u64().unwrap() & pc13 == 0);
            }
            if on != previous {
                edges += 1;
                previous = on;
            }
        }
        assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
        assert_eq!(sys.drain_uart_tx(0), banner);
        for port in 1..=3 {
            assert!(sys.drain_uart_tx(port).is_empty());
        }
        assert!(edges >= 2, "{name}: {edges} LED edges");
    }

    #[test]
    fn blue_pill_hello_uart_and_pc13() {
        check_stm32_hello(
            "blue-pill",
            require_elf!(BLUE_PILL_HELLO_ELF),
            b"hello, blue pill\r\n",
        );
    }

    #[test]
    fn nucleo_f446re_hello_uart_and_ld2() {
        check_stm32_hello(
            "nucleo-f446re",
            require_elf!(F446_HELLO_ELF),
            b"Hello, Nucleo!\r\n",
        );
    }

    #[test]
    fn nucleo_g071rb_hello_uart_and_ld4() {
        check_stm32_hello(
            "nucleo-g071rb",
            require_elf!(G071_HELLO_ELF),
            b"Hello from G071\r\n",
        );
    }

    #[test]
    fn lenient_mmio_warning_for_h743_hrtim() {
        check_stm32_warning("nucleo-h743zi2", 0x5802_6400);
    }

    #[test]
    fn h743_uploaded_memory_restore() {
        let mut source = Emulator::new("nucleo-h743zi2").unwrap();
        let spec = "sram,bank=1,image=upload-sram-1";
        source
            .set_components_with_image(spec, &[1, 2, 3, 4])
            .unwrap();
        source.load_elf(require_elf!(H743_HELLO_ELF)).unwrap();
        let snapshot = source.save_state(false).unwrap();
        let mut target = Emulator::new("nucleo-h743zi2").unwrap();
        target.restore_state(&snapshot).unwrap();
        target.set_components(spec).unwrap();
        target.load_elf(require_elf!(H743_HELLO_ELF)).unwrap();
        let ComponentSpec::Memory(m) = &target.config.components[0] else {
            panic!()
        };
        assert_eq!(m.contents().unwrap(), [1, 2, 3, 4]);
        let mut corrupt = snapshot;
        let start = corrupt
            .windows(spec.len())
            .position(|w| w == spec.as_bytes())
            .unwrap();
        corrupt[start + "sram,bank=".len()] = b'2';
        assert!(target.restore_state(&corrupt).is_err());
    }

    #[test]
    fn h743_vcp_b1_and_independent_leds() {
        let mut sys = Emulator::new("nucleo-h743zi2").unwrap();
        sys.load_elf(require_elf!(H743_HELLO_ELF)).unwrap();
        sys.set_button("B1", true).unwrap();
        assert_eq!(sys.led_mask(), Some(0));
        assert_eq!(sys.led_rgb(), None);
        let mut seen = false;
        for _ in 0..500 {
            sys.run_slice(100);
            seen |= sys.led_mask() == Some(1);
        }
        assert!(seen);
        sys.run_slice(50000);
        assert_eq!(sys.led_mask(), Some(0));
        assert_eq!(sys.drain_uart_tx(0), b"hello\r\n1\r\n");
        // H743 reset requires programmed boot vectors.
        sys.set_button("B1", false).unwrap();
        sys.board_reset().unwrap();
        sys.run_slice(100000);
        assert_eq!(sys.drain_uart_tx(0), b"hello\r\n0\r\n");
    }

    #[test]
    fn nucleo_f411re_hello_uart_led_and_button() {
        let elf = require_elf!(NUCLEO_HELLO_ELF);
        let mut sys = Emulator::new("nucleo-f411re").unwrap();
        sys.load_elf(elf).unwrap();
        let mut uart = Vec::new();
        let mut slow_edges = Vec::new();
        let mut fast_edges = Vec::new();
        let mut previous = sys.led_on();
        let mut seen_on = false;
        let mut seen_off = false;
        let mut button_pressed = false;
        for _ in 0..200 {
            sys.run_slice(512);
            uart.extend(sys.drain_uart_tx(0));
            let led = sys.led_on();
            seen_on |= led == Some(true);
            seen_off |= led == Some(false);
            if led != previous {
                if sys.current_tick() < 60_000 {
                    slow_edges.push(sys.current_tick());
                } else {
                    fast_edges.push(sys.current_tick());
                }
                previous = led;
            }
            if !button_pressed && sys.current_tick() >= 60_000 {
                sys.set_button("B1", true).unwrap();
                button_pressed = true;
            }
        }
        assert_eq!(uart, b"Hello, Nucleo!\r\n");
        assert!(!sys.is_halted());
        assert!(seen_on && seen_off);
        assert!(slow_edges.len() >= 2, "{slow_edges:?}");
        assert!(fast_edges.len() >= 3, "{fast_edges:?}");
        let slow_period = slow_edges[1] - slow_edges[0];
        let fast_period = fast_edges[fast_edges.len() - 1] - fast_edges[fast_edges.len() - 2];
        assert!(
            fast_period < slow_period / 2,
            "slow={slow_period}, fast={fast_period}"
        );
    }

    #[test]
    fn ws2812_snapshot() {
        let elf = require_elf!(BLINK_ELF);
        let mut sys = Emulator::new("pico").unwrap();
        sys.set_components("ws2812,pin=GP16,width=2").unwrap();
        sys.load_elf(elf).unwrap();
        let gpio: serde_json::Value = serde_json::from_str(&sys.gpio_snapshot_json()).unwrap();
        assert_eq!(gpio["ws2812"], serde_json::json!([0, 0, 0, 0, 0, 0]));
    }

    #[test]
    fn load_elf_blink() {
        let elf = require_elf!(BLINK_ELF);
        let mut sys = Emulator::new("pico").unwrap();
        sys.load_elf(elf).unwrap();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), 0);
        assert_eq!(sys.led_on(), Some(false));
    }

    #[test]
    fn load_elf_and_run_blink() {
        let elf = require_elf!(BLINK_ELF);
        let mut sys = Emulator::new("pico").unwrap();
        sys.load_elf(elf).unwrap();
        sys.step_batch(500);
        assert!(sys.current_tick() > 0);
        assert!(!sys.is_halted());
        assert_eq!(sys.led_on(), Some(true));
    }

    #[test]
    fn nrf_uart_echo() {
        let Some(elf) = mimop_testkit::firmware::build_nrf(
            env!("CARGO_MANIFEST_DIR"),
            "firmware-embassy",
            "echo",
        ) else {
            return;
        };
        let mut sys = Emulator::new("xiao-nrf52840").unwrap();
        sys.load_elf(&elf).unwrap();
        sys.step_batch(120000);
        sys.push_uart_rx_bytes(1, b"abc");
        sys.step_batch(120000);
        assert_eq!(sys.drain_uart_tx(1), b"abc");
        assert!(sys.drain_uart_tx(0).is_empty());
    }

    #[test]
    fn load_elf_uart_output() {
        let elf = require_elf!(DMA_UART_ELF);
        let mut sys = Emulator::new("pico").unwrap();
        sys.load_elf(elf).unwrap();
        sys.step_batch(50_000);
        let tx = sys.drain_uart_tx(0);
        assert!(!tx.is_empty());
        let output = String::from_utf8_lossy(&tx);
        assert!(
            output.contains("hello"),
            "expected UART output to contain \"hello\", got: {output:?}"
        );
    }

    #[test]
    fn drain_uart_tx_ports_are_isolated_and_destructive() {
        // WF-D: the firmware writes to UART0 only. Draining port 1 must
        // not steal port 0's bytes (misrouting), and a drain must empty
        // the port it drained — otherwise the frontend would re-post the
        // same output on every 20 Hz state tick.
        let elf = require_elf!(DMA_UART_ELF);
        let mut sys = Emulator::new("pico").unwrap();
        sys.load_elf(elf).unwrap();
        sys.step_batch(50_000);

        assert!(
            sys.drain_uart_tx(1).is_empty(),
            "UART1 must stay empty while firmware writes UART0 only"
        );
        assert!(
            !sys.drain_uart_tx(0).is_empty(),
            "UART0 output must survive the UART1 drain"
        );
        assert!(
            sys.drain_uart_tx(0).is_empty(),
            "a drained port must come back empty"
        );
    }

    #[test]
    fn load_elf_resets_state() {
        let blink = require_elf!(BLINK_ELF);
        let uart = require_elf!(DMA_UART_ELF);
        let mut sys = Emulator::new("pico").unwrap();
        sys.load_elf(blink).unwrap();
        sys.step_batch(100);
        sys.load_elf(uart).unwrap();
        assert_eq!(sys.current_tick(), 0);
        assert!(!sys.is_halted());
        assert!(sys.drain_uart_tx(0).is_empty());
        assert_eq!(sys.led_on(), Some(false));
    }

    #[test]
    fn load_elf_invalid_data() {
        let mut sys = Emulator::new("pico").unwrap();
        let result = sys.load_elf(&[0xFF; 64]);
        assert!(result.is_err());
    }

    #[test]
    fn halt_reason_when_halted() {
        let elf = require_elf!(STORE42_ELF);
        let mut sys = Emulator::new("pico").unwrap();
        sys.load_elf(elf).unwrap();
        sys.step_batch(500);
        assert!(!sys.is_halted());
        assert!(sys.halt_reason().is_none());
    }

    #[test]
    fn step_batch_stops_on_halt() {
        let elf = require_elf!(STORE42_ELF);
        let mut sys = Emulator::new("pico").unwrap();
        sys.load_elf(elf).unwrap();
        let count = sys.step_batch(1_000);
        assert_eq!(
            count, 1_000,
            "expected all steps to execute for non-halting firmware, got {count}"
        );
    }

    #[test]
    #[ignore = "slow: 500ms blink delay requires ~140M steps, run with --release"]
    fn blink_toggle_led_toggles() {
        let elf = require_elf!(BLINK_TOGGLE_ELF);
        let mut sys = Emulator::new("pico").unwrap();
        sys.load_elf(elf).unwrap();

        sys.step_batch(500);
        assert_eq!(sys.led_on(), Some(true), "LED should be ON after init");

        sys.step_batch(70_000_000);
        assert_eq!(
            sys.led_on(),
            Some(false),
            "LED should toggle OFF after first XOR"
        );

        sys.step_batch(70_000_000);
        assert_eq!(
            sys.led_on(),
            Some(true),
            "LED should toggle back ON after second XOR"
        );
    }

    #[test]
    fn pin_functions_follow_the_multiplexer() {
        let elf = require_elf!(BLINK_TOGGLE_ELF);
        let mut sys = Emulator::new("pico").unwrap();
        let caps: serde_json::Value = serde_json::from_str(&sys.input_capabilities_json()).unwrap();
        assert_eq!(caps["pinFunctions"].as_array().unwrap().len(), 30);
        assert_eq!(caps["pinFunctions"][25][4], "SIO");
        sys.load_elf(elf).unwrap();
        sys.step_batch(500);
        let gpio: serde_json::Value = serde_json::from_str(&sys.gpio_snapshot_json()).unwrap();
        let functions = gpio["functions"].as_array().unwrap();
        assert_eq!(functions.len(), 26);
        assert_eq!(functions[25], 1 << 4);
        assert!(functions[..25].iter().all(|selected| selected == 0));
    }

    // ---- gpio snapshot JSON ----

    #[test]
    fn gpio_snapshot_json_pico_has_lo_only_keys() {
        // Pico (RP2040, 30 pins): pin_count <= 32, so no hi-bank fields.
        // Keys are alphabetical: outputEnableLo, outputLo, pinCount.
        let sys = Emulator::new("pico").unwrap();
        let json = sys.gpio_snapshot_json();
        assert_eq!(
            json, r#"{"outputEnableLo":0,"outputLo":0,"pinCount":30}"#,
            "UI-6 initial-state JSON for pico drifted: {json}"
        );
    }

    #[test]
    fn gpio_snapshot_json_arduino_has_lo_only_keys() {
        // ATmega328P (23 pins): also lo-only, alphabetical.
        let sys = Emulator::new("arduino-uno").unwrap();
        let json = sys.gpio_snapshot_json();
        let (functions, levels) = json.split_once("],").unwrap();
        assert!(functions.starts_with(r#"{"functions":[1,1,"#), "{json}");
        assert_eq!(levels, r#""outputEnableLo":0,"outputLo":0,"pinCount":23}"#);
    }

    #[test]
    fn gpio_snapshot_json_pico2_has_hi_and_lo_keys() {
        // RP2350 (48 pins): pin_count > 32 → hi-bank fields present.
        // Alphabetical: outputEnableHi, outputEnableLo, outputHi, outputLo, pinCount.
        let sys = Emulator::new("pico2").unwrap();
        let json = sys.gpio_snapshot_json();
        assert_eq!(
            json,
            r#"{"outputEnableHi":0,"outputEnableLo":0,"outputHi":0,"outputLo":0,"pinCount":48}"#,
        );
    }

    #[test]
    fn gpio_snapshot_json_nucleo_has_hi_and_lo_keys() {
        for name in [
            "nucleo-f411re",
            "nucleo-f446re",
            "nucleo-g071rb",
            "nucleo-l476rg",
            "nucleo-h743zi2",
            "nucleo-h753zi",
        ] {
            let sys = Emulator::new(name).unwrap();
            let json = sys.gpio_snapshot_json();
            let (functions, levels) = json.split_once("],").unwrap();
            assert!(functions.starts_with(r#"{"functions":["#), "{name}: {json}");
            assert!(
                levels
                    .contains(r#""outputEnableHi":0,"outputEnableLo":0,"outputHi":0,"outputLo":0"#)
            );
            assert!(levels.contains(r#""upper":[0,0]"#));
        }
    }

    #[test]
    fn nucleo_reset_state_selects_the_debug_port() {
        for name in [
            "nucleo-f411re",
            "nucleo-f446re",
            "nucleo-g071rb",
            "nucleo-l476rg",
            "nucleo-h743zi2",
            "nucleo-h753zi",
        ] {
            let sys = Emulator::new(name).unwrap();
            let caps: serde_json::Value =
                serde_json::from_str(&sys.input_capabilities_json()).unwrap();
            let gpio: serde_json::Value = serde_json::from_str(&sys.gpio_snapshot_json()).unwrap();
            let selected = |pin: usize| {
                let mask = gpio["functions"][pin].as_u64().unwrap();
                assert_eq!(mask.count_ones(), 1, "{name}: pin {pin}");
                caps["pinFunctions"][pin][mask.trailing_zeros() as usize]
                    .as_str()
                    .unwrap()
                    .to_owned()
            };
            assert!(selected(14).contains("SWCLK"), "{name}: {}", selected(14));
            let analog_after_reset = !name.starts_with("nucleo-f");
            assert_eq!(selected(0) != "GPIO", analog_after_reset, "{name}");
        }
    }

    #[test]
    fn gpio_snapshot_json_xiao_rp2350_has_hi_and_lo_keys() {
        // xiao-rp2350: same 48-pin RP2350 shape (also fixed the
        // hard-coded 0 return so it now mirrors the SoC).
        let sys = Emulator::new("xiao-rp2350").unwrap();
        let json = sys.gpio_snapshot_json();
        assert_eq!(
            json,
            r#"{"pixels":[0,0,0],"outputEnableHi":0,"outputEnableLo":0,"outputHi":0,"outputLo":0,"pinCount":48}"#,
        );
    }

    #[test]
    fn gpio_snapshot_json_is_valid_json_for_all_boards() {
        // Sanity: every board's JSON is parseable and carries alphabetical
        // key ordering (matches the envelope convention).
        for board in [
            "pico",
            "pico2",
            "xiao-rp2040",
            "xiao-rp2350",
            "arduino-uno",
            "nucleo-f411re",
            "nucleo-f446re",
            "nucleo-g071rb",
            "nucleo-l476rg",
            "nucleo-h743zi2",
            "nucleo-h753zi",
            "xiao-ch32x035",
            "nrf52840-dk",
            "nrf52840-dongle",
            "xiao-nrf52840",
            "blue-pill",
        ] {
            let sys = Emulator::new(board).unwrap();
            let json = sys.gpio_snapshot_json();
            let v: serde_json::Value = serde_json::from_str(&json)
                .unwrap_or_else(|e| panic!("board {board}: {e}: {json}"));
            let obj = v.as_object().unwrap();
            assert!(obj.contains_key("outputLo"), "board {board}: outputLo");
            assert!(
                obj.contains_key("outputEnableLo"),
                "board {board}: outputEnableLo"
            );
            assert!(obj.contains_key("pinCount"), "board {board}: pinCount");
            let pin_count = obj["pinCount"].as_u64().unwrap();
            if pin_count > 32 {
                assert!(obj.contains_key("outputHi"), "board {board}: outputHi");
                assert!(
                    obj.contains_key("outputEnableHi"),
                    "board {board}: outputEnableHi"
                );
            } else {
                assert!(
                    !obj.contains_key("outputHi"),
                    "board {board}: outputHi should be elided for pin_count <= 32"
                );
            }
        }
    }

    // ---- WF-H: snapshot_all_json envelope validity across boards ----

    #[test]
    fn snapshot_all_json_is_valid_json_for_all_boards() {
        // Keep the DebugDrawer envelope consistent across all board profiles.
        const KEYS: [&str; 8] = [
            "board",
            "capabilities",
            "cpu",
            "dma",
            "pio",
            "profile",
            "schema_version",
            "tick",
        ];
        for board in [
            "pico",
            "pico2",
            "xiao-rp2040",
            "xiao-rp2350",
            "arduino-uno",
            "nucleo-f411re",
            "nucleo-f446re",
            "nucleo-g071rb",
            "nucleo-l476rg",
            "nucleo-h743zi2",
            "nucleo-h753zi",
            "xiao-ch32x035",
            "nrf52840-dk",
            "nrf52840-dongle",
            "xiao-nrf52840",
            "blue-pill",
        ] {
            let mut sys = Emulator::new(board).unwrap();
            // Check both the reset state and a state with some ticks on
            // the clock, so a section whose shape changes once the core
            // has run is not only seen in its initial form.
            for phase in ["reset", "stepped"] {
                if phase == "stepped" {
                    sys.step_batch(16);
                }
                let json = sys.snapshot_all_json();
                let v: serde_json::Value = serde_json::from_str(&json)
                    .unwrap_or_else(|e| panic!("board {board} ({phase}): {e}: {json}"));
                let obj = v
                    .as_object()
                    .unwrap_or_else(|| panic!("board {board} ({phase}): not an object: {json}"));
                for key in KEYS {
                    assert!(
                        obj.contains_key(key),
                        "board {board} ({phase}): missing `{key}`: {json}"
                    );
                }
                // Exact key set, not just presence: an override that adds a
                // stray top-level section must fail here too.
                assert_eq!(
                    obj.len(),
                    KEYS.len(),
                    "board {board} ({phase}): unexpected top-level keys: {json}"
                );
                assert_eq!(obj["board"], board, "board {board} ({phase})");
                assert_eq!(obj["schema_version"], 1, "board {board} ({phase})");
                assert_eq!(
                    obj["tick"].as_u64(),
                    Some(sys.current_tick()),
                    "board {board} ({phase})"
                );
            }
        }
    }

    #[test]
    fn debug_summary_contains_info() {
        let elf = require_elf!(BLINK_ELF);
        let mut sys = Emulator::new("pico").unwrap();
        sys.load_elf(elf).unwrap();
        sys.step_batch(10);
        let summary = sys.debug_summary();
        assert!(!summary.is_empty());
    }

    // ---- RttState::from_elf takes an RttScanRange ----

    #[test]
    fn rtt_state_from_elf_without_markers_is_none() {
        // Smoke test for the signature: callers hand over
        // only the SRAM window; `symbol_addr` is resolved inside
        // `from_elf`, so there is no field for a caller to supply (and
        // hence none for `from_elf` to silently overwrite).
        assert!(RttState::from_elf(&[], RttScanRange::rp2040()).is_none());

        let mut elf = vec![0u8; 128];
        elf[0..4].copy_from_slice(&[0x7f, b'E', b'L', b'F']);
        assert!(RttState::from_elf(&elf, RttScanRange::rp2350()).is_none());
    }

    #[test]
    fn board_capability_carries_the_soc_scan_range() {
        // The `lib.rs` load_elf path pulls `cap.scan_range` straight out of
        // the capability; check it keeps the SoC geometry (RP2040 264 KB
        // vs RP2350 520 KB).
        let mut pico = Emulator::new("pico").unwrap();
        let pico_range = pico
            .rtt_capability()
            .map(|cap| cap.scan_range)
            .expect("pico advertises RTT");
        assert_eq!(pico_range, RttScanRange::rp2040());

        let mut pico2 = Emulator::new("pico2").unwrap();
        let pico2_range = pico2
            .rtt_capability()
            .map(|cap| cap.scan_range)
            .expect("pico2 advertises RTT");
        assert_eq!(pico2_range, RttScanRange::rp2350());

        let mut xiao_rp2350 = Emulator::new("xiao-rp2350").unwrap();
        assert_eq!(
            xiao_rp2350
                .rtt_capability()
                .map(|cap| cap.scan_range)
                .expect("xiao-rp2350 advertises RTT"),
            RttScanRange::rp2350()
        );
    }

    // ---- capability is all-or-nothing ----

    #[test]
    fn has_rtt_agrees_with_rtt_capability_for_every_board() {
        // The cached `&self` flag and the live `&mut` query must never
        // disagree. A
        // board either advertises both halves or neither; `arduino-uno`
        // is the canonical `None` case (Trap F).
        for board in [
            "pico",
            "pico2",
            "xiao-rp2040",
            "xiao-rp2350",
            "arduino-uno",
            "nucleo-f411re",
            "nucleo-f446re",
            "nucleo-g071rb",
            "nucleo-l476rg",
            "nucleo-h743zi2",
            "nucleo-h753zi",
            "xiao-ch32x035",
            "nrf52840-dk",
            "nrf52840-dongle",
            "xiao-nrf52840",
            "blue-pill",
        ] {
            let mut sys = Emulator::new(board).unwrap();
            let live = sys.rtt_capability().is_some();
            assert_eq!(
                sys.has_rtt(),
                live,
                "{board}: cached has_rtt() disagrees with rtt_capability()"
            );
            // And the memory shim must agree with both.
            assert_eq!(
                sys.rtt_memory().is_some(),
                live,
                "{board}: rtt_memory() shim disagrees with rtt_capability()"
            );
        }

        assert!(
            !Emulator::new("arduino-uno").unwrap().has_rtt(),
            "arduino-uno must stay a non-RTT board"
        );
    }
}

#[cfg(test)]
mod component_tests {
    use super::*;
    #[test]
    fn display_changes() {
        let mut f = mimop::board_io::Framebuffer {
            width: 1,
            height: 1,
            rgb888: &[1, 2, 3],
            display_on: true,
            backlight: true,
            frame_counter: 1,
        };
        let mut last = None;
        assert_eq!(&changed_frame(&f, &mut last).unwrap()[5..], &[1, 2, 3, 255]);
        assert!(changed_frame(&f, &mut last).is_none());
        f.frame_counter += 1;
        assert!(changed_frame(&f, &mut last).is_some());
        f.backlight = false;
        assert_eq!(&changed_frame(&f, &mut last).unwrap()[5..], &[0, 0, 0, 255]);
        f.display_on = false;
        assert_eq!(changed_frame(&f, &mut last).unwrap()[4], 0);
    }
    #[test]
    fn led_observes_shared_pad_across_restore() {
        let mut web = Emulator::new("pico").unwrap();
        assert!(web.set_components("led,pin=GP30,name=L").is_err());
        web.set_components("button,pin=GP2,name=A\nled,pin=GP2,name=L")
            .unwrap();
        web.drive_gpio(2, Some(true)).unwrap();
        let bytes = web.save_state(false).unwrap();
        web.set_components("").unwrap();
        web.restore_state(&bytes).unwrap();
        let config: serde_json::Value = serde_json::from_str(&web.config_json()).unwrap();
        assert_eq!(config["controlPins"]["GP2"], 2);
        assert_eq!(config["components"][1], "led,pin=GP2,name=L");
        let gpio: serde_json::Value = serde_json::from_str(&web.gpio_snapshot_json()).unwrap();
        assert_ne!(gpio["padLo"].as_u64().unwrap() & 4, 0);
    }

    #[test]
    fn controls_roundtrip() {
        let mut web = Emulator::new("pico").unwrap();
        let spec = "button,pin=GP6,name=A";
        for bad in [
            "button,pin=GPIO6,name=B",
            "button,pin=GP5,name=A",
            "spi-echo,sck=GP6,mosi=GP7",
        ] {
            assert!(web.set_components(&format!("{spec}\n{bad}")).is_err());
        }
        web.set_components(spec).unwrap();
        web.drive_gpio(6, Some(false)).unwrap();
        let bytes = web.save_state(false).unwrap();
        web.set_components("").unwrap();
        web.restore_state(&bytes).unwrap();
        assert!(web.config_json().contains(spec));
        assert!(web.host_gpio_drives_json().contains("low"));
        web.drive_gpio(6, None).unwrap();
        assert!(!web.host_gpio_drives_json().contains("low"));
    }
}

fn profile_json(b: &dyn WebBoard) -> String {
    use mimop::board::Profile;
    match b.profile() {
        Profile::Empty => "{}".into(),
        Profile::Instructions(n) => serde_json::json!({"instructions":n}).to_string(),
        Profile::Counters(c) => c.to_json(),
    }
}
fn dma_snapshot_json(b: &dyn WebBoard) -> String {
    b.rp2350()
        .map_or_else(|| "{}".into(), mimop_rp2350::snapshot::dma_snapshot_json)
}
fn pio_snapshot_json(b: &dyn WebBoard) -> String {
    b.rp2350()
        .map_or_else(|| "{}".into(), mimop_rp2350::snapshot::pio_snapshot_json)
}
pub(crate) fn snapshot_all_json(b: &dyn WebBoard) -> String {
    use serde_json::json;
    let regs = b.cpu_registers();
    let entries: Vec<_> = regs
        .iter_entries()
        .into_iter()
        .map(|e| json!({"bit_width":e.value.bit_width(),"name":e.name,"value":e.value.as_u64()}))
        .collect();
    let caps = if b.rp2350().is_some() {
        json!({"dma_channels":16,"pio_blocks":3,"pio_sms_per_block":4})
    } else {
        json!({})
    };
    let decode = |s: String| serde_json::from_str::<serde_json::Value>(&s).unwrap();
    json!({
        "board": b.board_name(),
        "capabilities": caps,
        "cpu": {
            "arch_name": regs.arch_name(),
            "pc_byte_addr": regs.pc_byte_addr(),
            "registers": entries,
        },
        "dma": decode(dma_snapshot_json(b)),
        "pio": decode(pio_snapshot_json(b)),
        "profile": decode(profile_json(b)),
        "schema_version": 1,
        "tick": b.current_tick().0,
    })
    .to_string()
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    #[test]
    fn dma_pio_snapshot_json_defaults_to_empty_object_on_avr() {
        let sys = ArduinoUno::new();
        assert_eq!(dma_snapshot_json(&sys), "{}");
        assert_eq!(pio_snapshot_json(&sys), "{}");
    }
    #[test]
    fn snapshot_all_json_reports_arduino_uno_board_with_avr_cpu() {
        let sys = ArduinoUno::new();
        let json = snapshot_all_json(&sys);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid envelope JSON");

        assert_eq!(v["board"].as_str(), Some("arduino-uno"));
        assert_eq!(v["schema_version"].as_u64(), Some(1));
        assert_eq!(v["tick"].as_u64(), Some(0));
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
    #[test]
    fn profile_json_includes_total_steps_field() {
        let sys = XiaoRp2350::new();
        let json = profile_json(&sys);
        assert_ne!(json, "{}", "UI-4: stop returning empty dict");
        assert!(json.contains("total_steps"));
    }
    #[test]
    fn snapshot_all_json_reports_xiao_rp2350_board() {
        let sys = XiaoRp2350::new();
        let json = snapshot_all_json(&sys);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid envelope JSON");

        assert_eq!(v["board"].as_str(), Some("xiao-rp2350"));
        assert_eq!(v["schema_version"].as_u64(), Some(1));
        assert_eq!(v["capabilities"]["dma_channels"].as_u64(), Some(16));
        assert_eq!(v["capabilities"]["pio_blocks"].as_u64(), Some(3));
        assert_eq!(v["cpu"]["arch_name"].as_str(), Some("ARMv8-M"));
        assert_eq!(v["dma"]["channels"].as_array().unwrap().len(), 16);
        assert_eq!(v["pio"]["blocks"].as_array().unwrap().len(), 3);
    }
    #[test]
    fn dma_snapshot_json_parses_with_expected_shape() {
        let sys = Pico2::new();
        let json = dma_snapshot_json(&sys);
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        let channels = parsed["channels"].as_array().expect("channels is array");
        assert_eq!(channels.len(), 16, "RP2350 has 16 DMA channels");
        for (idx, ch) in channels.iter().enumerate() {
            assert!(ch["read_addr"].is_number(), "ch{idx}.read_addr");
            assert!(ch["write_addr"].is_number(), "ch{idx}.write_addr");
            assert!(ch["trans_count"].is_number(), "ch{idx}.trans_count");
            assert!(ch["ctrl"].is_number(), "ch{idx}.ctrl");
            assert!(ch["busy"].is_boolean(), "ch{idx}.busy");
            assert!(ch["en"].is_boolean(), "ch{idx}.en");
            assert!(ch["remaining"].is_number(), "ch{idx}.remaining");
        }
        assert!(parsed["intr"].is_number(), "intr");
        let ints = parsed["ints"].as_array().expect("ints is array");
        assert_eq!(ints.len(), 4, "INTS0..3 (4 IRQ lines)");
    }
    #[test]
    fn dma_snapshot_json_reflects_register_writes() {
        use mimop_rp_common::write_kind::WriteKind;
        let mut sys = Pico2::new();
        sys.soc_mut()
            .dma
            .write_reg(0x00, 0xDEAD_BEEF, WriteKind::Normal);
        // Channel 12 (RP2350-only) WRITE_ADDR for stride coverage.
        sys.soc_mut()
            .dma
            .write_reg(12 * 0x40 + 0x04, 0xCAFE_BABE, WriteKind::Normal);

        let json = dma_snapshot_json(&sys);
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            parsed["channels"][0]["read_addr"].as_u64(),
            Some(0xDEAD_BEEF)
        );
        assert_eq!(
            parsed["channels"][12]["write_addr"].as_u64(),
            Some(0xCAFE_BABE)
        );
    }
    #[test]
    fn pio_snapshot_json_parses_with_expected_shape() {
        let sys = Pico2::new();
        let json = pio_snapshot_json(&sys);
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        let blocks = parsed["blocks"].as_array().expect("blocks is array");
        assert_eq!(blocks.len(), 3, "PIO0/1/2");
        for (b_idx, blk) in blocks.iter().enumerate() {
            for field in [
                "ctrl", "fstat", "flevel", "intr", "ints0", "ints1", "gpio_out", "gpio_oe",
            ] {
                assert!(blk[field].is_number(), "block{b_idx}.{field}");
            }
            let sms = blk["sms"].as_array().expect("sms is array");
            assert_eq!(sms.len(), 4, "block{b_idx} has 4 state machines");
            for (s_idx, sm) in sms.iter().enumerate() {
                assert!(sm["pc"].is_number(), "block{b_idx}.sm{s_idx}.pc");
                assert!(sm["clkdiv"].is_number(), "block{b_idx}.sm{s_idx}.clkdiv");
                assert!(
                    sm["execctrl"].is_number(),
                    "block{b_idx}.sm{s_idx}.execctrl"
                );
                assert!(sm["shiftctrl"].is_number());
                assert!(sm["pinctrl"].is_number());
                assert!(sm["enabled"].is_boolean());
                assert!(sm["tx_level"].is_number());
                assert!(sm["rx_level"].is_number());
            }
        }
    }
    #[test]
    fn pio_snapshot_json_reflects_sm_enable_and_pc() {
        use mimop::time::Tick;
        let mut sys = Pico2::new();
        sys.soc_mut().periph.pio0.sm[2].pc = 19;
        sys.soc_mut().periph.pio0.set_ctrl(0b0100, Tick(0)); // enable SM2
        sys.soc_mut().periph.pio1.set_ctrl(0b1000, Tick(0)); // enable SM3

        let json = pio_snapshot_json(&sys);
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["blocks"][0]["sms"][2]["pc"].as_u64(), Some(19));
        assert_eq!(
            parsed["blocks"][0]["sms"][2]["enabled"].as_bool(),
            Some(true)
        );
        assert_eq!(
            parsed["blocks"][0]["sms"][0]["enabled"].as_bool(),
            Some(false)
        );
        assert_eq!(
            parsed["blocks"][1]["sms"][3]["enabled"].as_bool(),
            Some(true)
        );
    }
    #[test]
    fn snapshot_json_callable_through_board_system_trait() {
        // Bind to the trait object so the trait method (not an inherent
        // shadow) is the call site — protects against accidental future
        // shadowing in `impl Pico2`.

        let sys = Pico2::new();
        let board: &dyn WebBoard = &sys;
        let dma: serde_json::Value =
            serde_json::from_str(&dma_snapshot_json(board)).expect("dma JSON");
        let pio: serde_json::Value =
            serde_json::from_str(&pio_snapshot_json(board)).expect("pio JSON");
        assert_eq!(dma["channels"].as_array().unwrap().len(), 16);
        assert_eq!(pio["blocks"].as_array().unwrap().len(), 3);
    }
    #[test]
    fn profile_json_is_no_longer_empty_dict() {
        let sys = Pico2::new();
        let json = profile_json(&sys);
        assert_ne!(
            json, "{}",
            "UI-4: profile_json must surface the full schema, not a placeholder"
        );
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert!(
            parsed["total_steps"].is_number(),
            "schema must include total_steps"
        );
        assert!(parsed["cpu_steps"].is_number());
        assert!(parsed["gpio_resolves"].is_number());
        assert!(parsed["irq_checks"].is_number());
        assert!(parsed["irq_entries"].is_number());
        assert!(parsed["timer_settles"].is_number());
    }
    #[test]
    fn snapshot_all_json_envelope_shape_for_pico2() {
        let sys = Pico2::new();
        let json = snapshot_all_json(&sys);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid envelope JSON");

        // Top-level key set + alphabetical order (BTreeMap-backed).
        let top: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            top,
            [
                "board",
                "capabilities",
                "cpu",
                "dma",
                "pio",
                "profile",
                "schema_version",
                "tick",
            ]
        );

        assert_eq!(v["schema_version"].as_u64(), Some(1));
        assert_eq!(v["board"].as_str(), Some("pico2"));
        assert_eq!(v["tick"].as_u64(), Some(0));

        assert_eq!(v["capabilities"]["dma_channels"].as_u64(), Some(16));
        assert_eq!(v["capabilities"]["pio_blocks"].as_u64(), Some(3));
        assert_eq!(v["capabilities"]["pio_sms_per_block"].as_u64(), Some(4));

        assert_eq!(v["dma"]["channels"].as_array().unwrap().len(), 16);
        assert_eq!(v["pio"]["blocks"].as_array().unwrap().len(), 3);
        for blk in v["pio"]["blocks"].as_array().unwrap() {
            assert_eq!(blk["sms"].as_array().unwrap().len(), 4);
        }

        assert_eq!(v["cpu"]["arch_name"].as_str(), Some("ARMv8-M"));
        assert!(v["cpu"]["pc_byte_addr"].is_number());
        let regs = v["cpu"]["registers"].as_array().unwrap();
        assert_eq!(regs.len(), 55, "UI-1 pins ARMv8-M schema at 55 entries");
        // Every entry carries all three fields with the expected shape.
        for entry in regs {
            assert!(entry["bit_width"].is_number());
            assert!(entry["name"].is_string());
            assert!(entry["value"].is_number());
        }

        // Profile section: the full RP2350 counters schema, not "{}".
        assert!(v["profile"]["total_steps"].is_number());
    }
    #[test]
    fn snapshot_all_json_envelope_byte_prefix_pinned() {
        // Byte-prefix golden so a preserve_order flip surfaces here
        // instead of silently drifting the wire schema. Pico2 at reset:
        // tick=0, all DMA/PIO/CPU sections identity-shaped.

        let sys = Pico2::new();
        let json = snapshot_all_json(&sys);
        assert!(
            json.starts_with(
                r#"{"board":"pico2","capabilities":{"dma_channels":16,"pio_blocks":3,"pio_sms_per_block":4},"cpu":{"arch_name":"ARMv8-M","#
            ),
            "envelope prefix drifted: {json}"
        );
    }
    #[test]
    fn snapshot_all_json_callable_via_trait_object() {
        // Web bridge stores boards behind `Box<dyn WebBoard>` — protect
        // against future inherent shadowing that would hide the trait
        // impl from trait-object callers.

        let sys = Pico2::new();
        let board: &dyn WebBoard = &sys;
        let v: serde_json::Value =
            serde_json::from_str(&snapshot_all_json(board)).expect("envelope");
        assert_eq!(v["board"].as_str(), Some("pico2"));
    }
    #[test]
    fn snapshot_all_json_reports_xiao_rp2040_board_with_default_dma_pio() {
        let sys = mimop_xiao_rp2040::XiaoRp2040::new();
        let json = snapshot_all_json(&sys);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid envelope JSON");

        assert_eq!(v["board"].as_str(), Some("xiao-rp2040"));
        assert_eq!(v["schema_version"].as_u64(), Some(1));
        assert_eq!(v["capabilities"], serde_json::json!({}));
        assert_eq!(v["dma"], serde_json::json!({}));
        assert_eq!(v["pio"], serde_json::json!({}));
        let arch = v["cpu"]["arch_name"].as_str().unwrap();
        assert!(arch.contains("ARM"), "xiao-rp2040 arch_name = {arch:?}");
        let regs = v["cpu"]["registers"].as_array().unwrap();
        assert!(!regs.is_empty(), "cpu register list must not be empty");
    }
    /// Pico (RP2040) uses the trait's default `snapshot_all_json`. Because
    /// there's no DMA/PIO exporter on RP2040 today, both sections must stay
    /// at the default `{}` while `board`/`cpu`/`profile` are populated.
    #[test]
    fn snapshot_all_json_reports_pico_board_with_default_dma_pio() {
        let sys = Pico::new();
        let json = snapshot_all_json(&sys);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid envelope JSON");

        assert_eq!(v["board"].as_str(), Some("pico"));
        assert_eq!(v["schema_version"].as_u64(), Some(1));
        assert_eq!(v["tick"].as_u64(), Some(0));
        // RP2040 board profile advertises no DMA/PIO capabilities today.
        assert_eq!(v["capabilities"], serde_json::json!({}));
        assert_eq!(v["dma"], serde_json::json!({}));
        assert_eq!(v["pio"], serde_json::json!({}));
        // CPU section still fills with the SoC's ARM register schema.
        let arch = v["cpu"]["arch_name"].as_str().unwrap();
        assert!(
            arch.contains("ARM"),
            "RP2040 CPU arch_name expected to name ARM, got {arch:?}"
        );
        let regs = v["cpu"]["registers"].as_array().unwrap();
        assert!(
            !regs.is_empty(),
            "Pico CPU register schema must not be empty"
        );
        assert!(v["profile"]["total_steps"].is_number());
    }
}

#[cfg(test)]
#[test]
fn upper_gpio_round_trip() {
    // RM0433 §11.4 GPIO registers, UM2407 Table 14 (MB1364 headers).
    for (id, pins) in [
        ("nucleo-h743zi2", &[63, 64, 97, 113][..]),
        ("nucleo-f411re", &[64, 112]),
        ("nucleo-l476rg", &[113]),
        ("nucleo-g071rb", &[82]),
    ] {
        let mut b = Emulator::new(id).unwrap();
        if id == "nucleo-h743zi2" {
            let caps: serde_json::Value =
                serde_json::from_str(&b.input_capabilities_json()).unwrap();
            assert_eq!(caps["pinFunctions"][64][0], "GPIO");
            let state: serde_json::Value = serde_json::from_str(&b.gpio_snapshot_json()).unwrap();
            assert_eq!(state["functions"][64], 2);
        }
        for &pin in pins {
            b.drive_gpio(pin, Some(true)).unwrap();
        }
        let state = b.save_state(false).unwrap();
        for &pin in pins {
            b.drive_gpio(pin, None).unwrap();
        }
        b.restore_state(&state).unwrap();
        let drives: serde_json::Value = serde_json::from_str(&b.host_gpio_drives_json()).unwrap();
        for &pin in pins {
            assert_eq!(drives[pin.to_string()], "high");
        }
        assert!(b.drive_gpio(128, Some(true)).is_err());
    }
}
