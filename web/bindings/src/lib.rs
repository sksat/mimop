//! WebAssembly / browser bindings for the mimop microcontroller emulator.

use mimop_cli::web_json as bridge;
#[cfg(test)]
mod ethernet_tests;
mod network;
mod project;
#[cfg(feature = "scenario")]
mod scenario;

use bridge::{Emulator, RttState};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::prelude::*;

/// `JsValue::from_str` calls into the JS host and aborts on native targets,
/// so native unit tests only observe that an error was returned.
fn input_js_error(message: &str) -> JsValue {
    #[cfg(target_arch = "wasm32")]
    {
        JsValue::from_str(message)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = message;
        JsValue::NULL
    }
}

fn ethernet_records(
    frames: impl IntoIterator<Item = mimop::record::session::CableFrame>,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    for frame in frames {
        bytes.extend(frame.ns.to_le_bytes());
        bytes.push(u8::from(
            frame.source == mimop::record::session::FrameSource::Host,
        ));
        bytes.extend((frame.data.len() as u16).to_le_bytes());
        bytes.extend(frame.data);
    }
    bytes
}

/// Browser-facing emulator bridge.
///
/// Thin `#[wasm_bindgen]` wrapper over `Emulator` (pure Rust).
/// All logic lives in `bridge.rs`; this file only handles JS type conversion.
///
/// RTT state is held alongside `Emulator` (RTT polling needs split borrows
/// of the board and the poller).
#[wasm_bindgen]
pub struct EmulatorBridge {
    system: Rc<RefCell<Emulator>>,
    rtt_state: Option<RttState>,
    #[cfg(feature = "scenario")]
    scenario: scenario::ScenarioState,
    #[cfg(feature = "scenario")]
    firmware: Option<Vec<u8>>,
}

#[wasm_bindgen]
impl EmulatorBridge {
    /// Compile TypeScript with the same diagnostics as the CLI executor.
    #[cfg(feature = "scenario")]
    pub fn scenario_compile(source: &str) -> String {
        scenario::compile(source)
    }

    /// Reset the loaded firmware and begin a scenario.
    ///
    /// While active, `load_elf` returns an error; `step_one`, `step_batch`, and
    /// `run_slice` make no progress; single-byte RX calls do nothing; bulk RX
    /// rejects its input; and the baud override returns false.
    #[cfg(feature = "scenario")]
    pub fn scenario_start(
        &mut self,
        source: &str,
        seed: &str,
        limit_ticks: Option<f64>,
    ) -> Result<String, JsValue> {
        if self.scenario.active() {
            return Err(JsValue::from_str("scenario is running"));
        }
        let seed = seed
            .parse::<u64>()
            .map_err(|_| JsValue::from_str("invalid decimal u64 seed"))?;
        let limit_ticks = limit_ticks
            .map(|n| {
                if !n.is_finite() || n < 0.0 || n.fract() != 0.0 {
                    Err(JsValue::from_str(
                        "limit_ticks must be a nonnegative integer",
                    ))
                } else {
                    Ok(n as u64)
                }
            })
            .transpose()?;
        let firmware = self
            .firmware
            .clone()
            .ok_or_else(|| JsValue::from_str("no firmware loaded"))?;
        // Compile before the reset: a rejected script must leave the board
        // where the user left it.
        let compiled = match scenario::compile_script(source) {
            Ok(compiled) => compiled,
            Err(rejected) => return Ok(rejected),
        };
        // The same reset as `load_elf`, so RTT/defmt output works again once
        // the run has ended (it is not polled while the run is active).
        self.load_elf(&firmware)?;
        Ok(self
            .scenario
            .start(&mut self.system.borrow_mut(), compiled, seed, limit_ticks))
    }

    #[cfg(feature = "scenario")]
    pub fn scenario_resume(&mut self, max_ticks: f64) -> String {
        self.scenario
            .resume(&mut self.system.borrow_mut(), max_ticks as u64)
    }

    #[cfg(feature = "scenario")]
    pub fn scenario_stop(&mut self) -> String {
        self.scenario.stop(&mut self.system.borrow_mut())
    }

    #[cfg(feature = "scenario")]
    pub fn scenario_active(&self) -> bool {
        self.scenario.active()
    }
    /// Create a new emulator for the given board.
    ///
    /// Accepted board names: `"pico"`, `"pico2"`, `"xiao-rp2040"`,
    /// `"xiao-rp2350"`, `"arduino-uno"`, `"nucleo-f411re"`, `"nucleo-f446re"`,
    /// `"nucleo-g071rb"`, `"nucleo-l476rg"`, `"nucleo-h743zi2"`, `"nucleo-h753zi"`, `"blue-pill"`, `"xiao-ch32x035"`, `"nrf52840-dk"`, `"nrf52840-dongle"`, `"xiao-nrf52840"`.
    #[wasm_bindgen(constructor)]
    pub fn new(board: &str) -> Result<EmulatorBridge, JsValue> {
        console_error_panic_hook::set_once();
        Emulator::new(board)
            .map(|system| EmulatorBridge {
                system: Rc::new(RefCell::new(system)),
                rtt_state: None,
                #[cfg(feature = "scenario")]
                scenario: scenario::ScenarioState::default(),
                #[cfg(feature = "scenario")]
                firmware: None,
            })
            .map_err(|e| JsValue::from_str(&e))
    }

    /// Load ELF firmware with full reset.
    ///
    /// Reconstructs the board (preserving board type), clearing all SoC state,
    /// tick counter, UART buffers, halt status, and RTT state before loading.
    /// For RP2040 boards, initializes RTT poller and optional defmt decoder.
    pub fn load_elf(&mut self, data: &[u8]) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(JsValue::from_str("scenario is running"));
        }
        // Reset RTT state before board reconstruction.
        self.rtt_state = None;

        self.system
            .borrow_mut()
            .load_elf(data)
            .map_err(|e| JsValue::from_str(&e))?;
        #[cfg(feature = "scenario")]
        {
            self.scenario = Default::default();
            self.firmware = Some(data.to_vec());
        }

        // Initialize RTT state if the ELF has RTT/defmt markers. Hand
        // `from_elf` the board's SoC-specific SRAM window so the poller no
        // longer silently drops RTT buffers placed in the RP2350 upper SRAM
        // half. The window is an `RttScanRange`, so the
        // `_SEGGER_RTT` address stays `from_elf`'s business.
        //
        // the window comes from the board's single RTT
        // capability, so "the board says it has RTT but we skipped the
        // poller anyway" is no longer reachable. `scan_range` is `Copy`,
        // so the capability's `&mut` borrow of `self.system.borrow_mut()` ends on this
        // statement and the accessor half (unused at load time) is dropped.
        let scan_range = self
            .system
            .borrow_mut()
            .rtt_capability()
            .map(|cap| cap.scan_range);
        if let Some(range) = scan_range {
            self.rtt_state = RttState::from_elf(data, range);
        }

        Ok(())
    }

    /// The pins that stop the chip, such as `run`, and that are low now.
    pub fn held_pins(&self) -> Vec<String> {
        self.system
            .borrow()
            .held_pins()
            .into_iter()
            .map(Into::into)
            .collect()
    }

    /// The name of the USB drive that the board shows in BOOTSEL mode.
    pub fn boot_drive(&self) -> Option<String> {
        self.system.borrow().boot_drive().map(Into::into)
    }

    /// Copies a UF2 file to that drive, which restarts the board. Returns whether the file has a
    /// program, which is then the firmware that `scenario_start` runs.
    pub fn copy_uf2(&mut self, file: &[u8]) -> Result<bool, JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(JsValue::from_str("scenario is running"));
        }
        let program = self
            .system
            .borrow_mut()
            .copy_uf2(file)
            .map_err(|e| JsValue::from_str(&e))?;
        if program {
            self.rtt_state = None;
            #[cfg(feature = "scenario")]
            {
                self.firmware = Some(file.to_vec());
            }
        }
        Ok(program)
    }

    pub fn set_boot_rom(&mut self, data: &[u8]) -> Result<String, JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        self.system
            .borrow_mut()
            .set_boot_rom(data.to_vec())
            .map(|info| info.to_json())
            .map_err(|e| input_js_error(&e))
    }

    pub fn clear_boot_rom(&mut self) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        self.system.borrow_mut().clear_boot_rom();
        Ok(())
    }

    pub fn set_fixed_sys_clock(&mut self, fixed: bool) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        self.system
            .borrow_mut()
            .set_fixed_sys_clock(fixed)
            .map_err(|e| input_js_error(&e))
    }

    pub fn set_mmio_policy(&mut self, policy: &str) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        let policy = match policy {
            "strict" => mimop::board::MmioPolicy::Strict,
            "lenient" => mimop::board::MmioPolicy::Lenient,
            _ => return Err(input_js_error("MMIO policy must be strict or lenient")),
        };
        self.system
            .borrow_mut()
            .set_mmio_policy(policy)
            .map_err(|e| input_js_error(&e))
    }

    pub fn spi_transfer(&mut self, transfer: &str) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        let x = serde_json::from_str(transfer).map_err(|e| input_js_error(&e.to_string()))?;
        self.system
            .borrow_mut()
            .spi_transfer(x)
            .map_err(|e| input_js_error(&e))
    }
    pub fn take_spi_result(&mut self) -> String {
        serde_json::to_string(&self.system.borrow_mut().take_spi_result()).unwrap()
    }
    pub fn i2c_transfer(&mut self, transfer: &str) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        let x = serde_json::from_str(transfer).map_err(|e| input_js_error(&e.to_string()))?;
        self.system
            .borrow_mut()
            .i2c_transfer(x)
            .map_err(|e| input_js_error(&e))
    }
    pub fn take_i2c_result(&mut self) -> String {
        serde_json::to_string(&self.system.borrow_mut().take_i2c_result()).unwrap()
    }

    pub fn bus_component_support(&self) -> bool {
        self.system.borrow().bus_component_support()
    }

    pub fn set_components(&mut self, specs: &str) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        self.system
            .borrow_mut()
            .set_components(specs)
            .map_err(|e| input_js_error(&e))
    }

    pub fn set_components_with_image(&mut self, specs: &str, bytes: &[u8]) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        self.system
            .borrow_mut()
            .set_components_with_image(specs, bytes)
            .map_err(|e| input_js_error(&e))
    }

    pub fn changed_frame(&mut self) -> Option<Vec<u8>> {
        self.system.borrow_mut().changed_frame()
    }
    pub fn bus_components_json(&self) -> String {
        self.system.borrow().bus_components_json()
    }

    pub fn boot_info_json(&self) -> String {
        self.system.borrow().boot_info_json()
    }

    pub fn mmio_policy(&self) -> Option<String> {
        self.system
            .borrow()
            .mmio_policy_live()
            .map(|policy| match policy {
                mimop::board::MmioPolicy::Strict => "strict".to_owned(),
                mimop::board::MmioPolicy::Lenient => "lenient".to_owned(),
            })
    }

    pub fn config_json(&self) -> String {
        self.system.borrow().config_json()
    }

    pub fn lenient_mmio_warning_count(&self) -> u32 {
        self.system
            .borrow()
            .lenient_mmio_warning_count()
            .try_into()
            .unwrap_or(u32::MAX)
    }

    pub fn lenient_mmio_warnings_json(&self, start: u32) -> String {
        self.system
            .borrow()
            .lenient_mmio_warnings_json(start as usize)
    }

    pub fn state_requirements_json(&self, data: &[u8]) -> Result<String, JsValue> {
        self.system
            .borrow()
            .state_requirements_json(data)
            .map_err(|e| input_js_error(&e))
    }

    /// Browser deflate needs raw postcard bytes; downloaded files retain zstd.
    pub fn save_state(&self, compressed: bool) -> Result<Vec<u8>, JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        self.system
            .borrow()
            .save_state(compressed)
            .map_err(|e| input_js_error(&e))
    }

    pub fn restore_state(&mut self, data: &[u8]) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        self.system
            .borrow_mut()
            .restore_state(data)
            .map_err(|e| input_js_error(&e))?;
        self.rtt_state = None;
        #[cfg(feature = "scenario")]
        {
            self.scenario = Default::default();
            self.firmware = None;
        }
        Ok(())
    }

    /// The fingerprint prevents Reset, scenario, or RTT from using a different image.
    pub fn attach_firmware(&mut self, data: &[u8]) -> bool {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return false;
        }
        if !self.system.borrow_mut().state_fingerprint_matches(data) {
            return false;
        }
        let scan_range = self
            .system
            .borrow_mut()
            .rtt_capability()
            .map(|cap| cap.scan_range);
        self.rtt_state = scan_range.and_then(|range| RttState::from_elf(data, range));
        #[cfg(feature = "scenario")]
        {
            self.firmware = Some(data.to_vec());
        }
        true
    }

    pub fn usb_peer(&mut self, spec: &str, bytes: &[u8]) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        self.system
            .borrow_mut()
            .usb_input(mimop::record::input::UsbInput::Peer {
                spec: spec.into(),
                bytes: bytes.into(),
            })
            .map(|_| ())
            .map_err(|e| input_js_error(&e))
    }
    pub fn usb_cable(&mut self, plugged: bool) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        self.system
            .borrow_mut()
            .usb_cable(plugged)
            .map_err(|e| input_js_error(&e))
    }
    pub fn usb_dtr(&mut self, high: bool) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        self.system
            .borrow_mut()
            .usb_dtr(high)
            .map_err(|e| input_js_error(&e))
    }
    pub fn usb_serial(&mut self, data: &[u8]) -> Result<usize, JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        self.system
            .borrow_mut()
            .usb_serial(data)
            .map_err(|e| input_js_error(&e))
    }
    pub fn usb_state_json(&mut self) -> Option<String> {
        self.system.borrow_mut().usb_state_json()
    }
    pub fn drain_usb_tx_bytes(&mut self) -> Vec<u8> {
        self.system.borrow_mut().drain_usb_tx()
    }
    pub fn drain_usb_recording(&mut self) -> Result<String, JsValue> {
        self.system
            .borrow_mut()
            .drain_usb_recording()
            .map_err(|e| input_js_error(&e))
    }
    pub fn ethernet_cable(&mut self) -> Option<bool> {
        self.system
            .borrow_mut()
            .ethernet()
            .map(|host| host.cable_plugged())
    }

    pub fn set_ethernet_cable(&mut self, plugged: bool) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        self.system
            .borrow_mut()
            .ethernet()
            .ok_or_else(|| input_js_error("Ethernet unsupported"))?
            .set_cable(plugged);
        Ok(())
    }

    /// Little-endian records: ns (u64), source (0 firmware, 1 host), length (u16), data.
    pub fn drain_ethernet_frames(&mut self) -> Vec<u8> {
        #[cfg(feature = "scenario")]
        let frames = self.scenario.take_frames();
        #[cfg(not(feature = "scenario"))]
        let frames = Vec::new();
        ethernet_records(
            frames
                .into_iter()
                .chain(self.system.borrow_mut().take_frames()),
        )
    }

    pub fn input_capabilities_json(&self) -> String {
        self.system.borrow().input_capabilities_json()
    }

    pub fn host_gpio_drives_json(&self) -> String {
        self.system.borrow().host_gpio_drives_json()
    }

    pub fn host_adc_inputs_json(&self) -> String {
        self.system.borrow().host_adc_inputs_json()
    }

    pub fn set_adc_millivolts(&mut self, channel: u32, mv: u32) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        let channel =
            u8::try_from(channel).map_err(|_| input_js_error("ADC channel exceeds 255"))?;
        self.system
            .borrow_mut()
            .set_adc_millivolts(channel, mv)
            .map_err(|e| input_js_error(&e))
    }

    pub fn drive_gpio(&mut self, pin: u32, level: i32) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        let pin = u8::try_from(pin).map_err(|_| input_js_error("GPIO pin exceeds 255"))?;
        let level = match level {
            1 => Some(true),
            0 => Some(false),
            -1 => None,
            _ => return Err(input_js_error("GPIO level must be -1, 0, or 1")),
        };
        self.system
            .borrow_mut()
            .drive_gpio(pin, level)
            .map_err(|e| input_js_error(&e))
    }

    pub fn set_button(&mut self, name: &str, pressed: bool) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        self.system
            .borrow_mut()
            .set_button(name, pressed)
            .map_err(|e| input_js_error(&e))
    }

    pub fn board_reset(&mut self) -> Result<(), JsValue> {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return Err(input_js_error("scenario is running"));
        }
        self.system
            .borrow_mut()
            .board_reset()
            .map_err(|e| input_js_error(&e))
    }

    /// Execute one scheduler step.
    ///
    /// Returns `true` if a step was executed, `false` if halted or no progress.
    pub fn step_one(&mut self) -> bool {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return false;
        }
        self.system.borrow_mut().step_one()
    }

    /// Execute up to `n` steps, stopping early on halt.
    ///
    /// Returns the number of steps actually executed.
    pub fn step_batch(&mut self, n: u32) -> u32 {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return 0;
        }
        self.system.borrow_mut().step_batch(n)
    }

    /// Run emulation for up to `max_ticks` virtual ticks using the board's
    /// optimized loop. Returns the current tick after execution (as f64).
    ///
    /// When RTT is active, the batch is split at RTT_POLL_INTERVAL boundaries
    /// to poll RTT data at regular virtual-time intervals (tick-based, not
    /// wall-clock). This ensures RTT ring buffers don't overflow at high speed.
    pub fn run_slice(&mut self, max_ticks: f64) -> f64 {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return self.system.borrow_mut().current_tick() as f64;
        }
        let max_ticks = max_ticks as u64;
        let end_tick = self.system.borrow_mut().current_tick() + max_ticks;

        if self.rtt_state.is_some() {
            // RTT active: split into sub-slices at poll boundaries.
            loop {
                let next_poll = self
                    .rtt_state
                    .as_ref()
                    .map(|r| r.next_poll_tick)
                    .unwrap_or(end_tick);
                let next_stop = end_tick.min(next_poll);
                let sub_ticks = next_stop.saturating_sub(self.system.borrow_mut().current_tick());
                if sub_ticks > 0 {
                    self.system.borrow_mut().run_slice(sub_ticks);
                }

                // Poll RTT if due.
                let current = self.system.borrow_mut().current_tick();
                if let Some(ref mut rtt) = self.rtt_state
                    && current >= rtt.next_poll_tick
                {
                    if let Some(mem) = self.system.borrow_mut().rtt_memory() {
                        rtt.poll(mem);
                    }
                    rtt.next_poll_tick = current + bridge::RTT_POLL_INTERVAL;
                }

                if self.system.borrow_mut().current_tick() >= end_tick
                    || self.system.borrow_mut().is_halted()
                {
                    break;
                }
            }
            // Final poll: capture RTT data written just before halt or end-of-slice.
            if let Some(ref mut rtt) = self.rtt_state
                && let Some(mem) = self.system.borrow_mut().rtt_memory()
            {
                rtt.poll(mem);
            }
        } else {
            // No RTT: single slice (no overhead).
            self.system.borrow_mut().run_slice(max_ticks);
        }

        self.system.borrow_mut().current_tick() as f64
    }

    /// Whether the CPU has halted (BKPT, undefined instruction, etc.).
    pub fn is_halted(&self) -> bool {
        self.system.borrow().is_halted()
    }

    /// Reason for halt, if halted.
    pub fn halt_reason(&self) -> Option<String> {
        self.system.borrow().halt_reason()
    }

    /// Current virtual tick count (as f64 for JS Number compatibility).
    ///
    /// The internal tick is u64 but returned as f64 since JS Number can
    /// represent integers up to 2^53 exactly, which is sufficient for
    /// practical emulation durations.
    pub fn current_tick(&self) -> f64 {
        self.system.borrow().current_tick() as f64
    }

    /// Inject a byte into UART0 RX (for terminal input).
    ///
    /// Kept as a back-compat wrapper on top of the general
    /// [`Self::push_uart_rx`] so existing callers keep
    /// working while new consumers can address UART1 (and future ports).
    pub fn push_uart0_rx(&mut self, byte: u8) {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return;
        }
        self.system.borrow_mut().push_uart_rx(0, byte);
    }

    /// Inject a byte into the specified UART's RX FIFO.
    ///
    /// `port` is a u8 (Rust) exposed as `u32` on the JS boundary because
    /// wasm-bindgen prefers 32-bit ints. Out-of-`u8`-range values from
    /// JS are silently ignored so the worker layer stays authoritative
    /// about validation/warning surfacing. Board-level dispatch (see
    /// `BoardInput::push_uart_rx`) also silently drops unknown ports
    /// — matches the "no-panic, no-crash" contract for external input.
    pub fn push_uart_rx(&mut self, port: u32, byte: u8) {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return;
        }
        if let Ok(p) = u8::try_from(port) {
            self.system.borrow_mut().push_uart_rx(p, byte);
        }
    }

    /// WF-E: push a chunk of RX bytes, paced at the emulated line rate.
    ///
    /// The bytes are queued on the UART's virtual wire and arrive in the RX
    /// FIFO one frame time apart, derived from the baud divisors the
    /// firmware programmed. This is the path interactive hosts should use:
    /// the whole paste crosses the boundary once and the arrival cadence is
    /// a property of the emulated system (virtual time, fully replayable)
    /// rather than of how the worker sliced execution.
    ///
    /// Returns a JSON summary so the caller can surface silent drops:
    /// `{"accepted":N,"rejected":M,"reason":null|"...","retryTick":null|N,
    /// "retryable":bool}`. `retryable` is true only when the wire queue is
    /// momentarily full, telling the host it may re-offer the tail later;
    /// every other rejection is permanent and the tail must be dropped.
    /// An out-of-range `port` rejects the whole chunk rather than being
    /// silently swallowed — a bulk push is worth a diagnostic.
    pub fn push_uart_rx_bytes(&mut self, port: u32, data: &[u8]) -> String {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return serde_json::json!({"accepted":0,"rejected":data.len(),"reason":"scenario is running","retryTick":null,"retryable":false}).to_string();
        }
        let Ok(p) = u8::try_from(port) else {
            // Shared constructor, not a second copy of the literal: this
            // path is unreachable from a native test (it sits behind
            // `#[wasm_bindgen]`), so a hand-written string here would be
            // the one rejection reason nothing pins.
            return crate::bridge::UartRxPushSummary::unknown_port(data.len()).to_json();
        };
        self.system
            .borrow_mut()
            .push_uart_rx_bytes(p, data)
            .to_json()
    }

    /// WF-E: pin a UART's paced RX arrival rate to `baud`, independently of
    /// what the firmware programs. Pass `0` to restore register-derived
    /// pacing. Intended for fixtures and deterministic replay.
    ///
    /// Returns whether the port index was in range. Like
    /// [`Self::push_uart_rx_bytes`], an out-of-range `port` is reported
    /// rather than swallowed: a fixture that pins the wrong port would
    /// otherwise run at the firmware's cadence and fail somewhere far from
    /// the cause. (A *known* port with no paced model still returns `true`
    /// and is ignored board-side — that is the trait default's business.)
    pub fn set_uart_rx_baud_override(&mut self, port: u32, baud: u32) -> bool {
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return false;
        }
        let Ok(p) = u8::try_from(port) else {
            return false;
        };
        self.system
            .borrow_mut()
            .set_uart_rx_baud_override(p, (baud > 0).then_some(baud));
        true
    }

    /// Drain as lossy UTF-8 for callers consuming complete messages.
    pub fn drain_uart_tx_string(&mut self, port: u32) -> String {
        String::from_utf8_lossy(&self.drain_uart_tx_bytes(port)).into_owned()
    }

    /// Preserve binary output and UTF-8 sequences split across polls.
    ///
    /// `port` is required, not defaulted: a TX drain that silently fell
    /// back to UART0 would misroute another port's output into the
    /// UART0 terminal with no error anywhere.
    ///
    /// The boundary type mirrors [`Self::push_uart_rx`]: `u32` on the JS
    /// side, narrowed with `u8::try_from`. A bare `u8` parameter would
    /// let a JS `256` wrap to port `0` — silent misrouting, exactly what
    /// the required-port rule exists to prevent — whereas `u32` catches
    /// everything in `256..=u32::MAX` and drains nothing. It is not a
    /// full validation layer: the JS→wasm call converts the argument
    /// with `ToInt32` before Rust sees it, so values outside the i32
    /// range (`2^32`), `NaN`, and fractions still land on some port.
    /// The worker layer therefore stays authoritative about validating
    /// port numbers; in-tree it only ever passes literals from the
    /// board's port table.
    ///
    /// Ports the board does not have (UART1 on Arduino UNO) return an
    /// empty buffer — see `Board::drain_uart_tx`.
    pub fn drain_uart_tx_bytes(&mut self, port: u32) -> Vec<u8> {
        let Ok(p) = u8::try_from(port) else {
            return Vec::new();
        };
        #[cfg(feature = "scenario")]
        return self.scenario.drain_uart(&mut self.system.borrow_mut(), p);
        #[cfg(not(feature = "scenario"))]
        self.system.borrow_mut().drain_uart_tx(p)
    }

    /// Explicitly poll RTT. Call after step_one() / step_batch() to capture
    /// RTT data written during the step (run_slice polls automatically).
    pub fn poll_rtt(&mut self) {
        // Polling writes the RTT read offset back into target RAM. The CLI
        // rejects --rtt with --scenario, so a run must not see host writes.
        #[cfg(feature = "scenario")]
        if self.scenario.active() {
            return;
        }
        if let Some(ref mut rtt) = self.rtt_state
            && let Some(mem) = self.system.borrow_mut().rtt_memory()
        {
            rtt.poll(mem);
        }
    }

    /// Drain buffered RTT output as a string.
    ///
    /// Returns empty string if no RTT data available.
    /// RTT polling happens automatically inside `run_slice()` at tick-based
    /// intervals, so this only drains the buffer.
    pub fn drain_rtt_string(&mut self) -> String {
        String::from_utf8_lossy(&self.drain_rtt_bytes()).into_owned()
    }

    /// Drain raw channel data without decoding at poll boundaries.
    pub fn drain_rtt_bytes(&mut self) -> Vec<u8> {
        self.rtt_state
            .as_mut()
            .map(|r| r.drain_output())
            .unwrap_or_default()
    }

    /// Whether RTT is active (RP2040 board with firmware loaded).
    pub fn has_rtt(&self) -> bool {
        self.rtt_state.is_some()
    }

    /// Whether this is an RP2040 board (RTT-capable).
    pub fn is_rp2040(&self) -> bool {
        self.system.borrow().has_rtt()
    }

    /// Whether defmt decoding is active (ELF had defmt metadata).
    pub fn has_defmt(&self) -> bool {
        self.rtt_state
            .as_ref()
            .map(|r| r.has_defmt())
            .unwrap_or(false)
    }

    /// Query LED state. Returns `Some(true/false)` for Pico,
    /// `undefined` for boards without a single LED concept.
    pub fn led_on(&self) -> Option<bool> {
        self.system.borrow().led_on()
    }

    /// Low byte: board LEDs. High byte: PHY speed in Mbps (0 for link down).
    pub fn led_mask(&mut self) -> Option<u16> {
        let mask = self.system.borrow_mut().led_mask()?;
        let mbps = self
            .system
            .borrow_mut()
            .ethernet()
            .and_then(|host| host.link())
            .map_or(0, |link| link.mbps);
        Some(u16::from(mask) | (mbps << 8))
    }

    /// Query red LED state (XIAO RP2040, active-low GPIO17).
    pub fn led_red_on(&self) -> Option<bool> {
        self.system.borrow().led_rgb().map(|(r, _, _)| r)
    }

    /// Query green LED state (XIAO RP2040, active-low GPIO16).
    pub fn led_green_on(&self) -> Option<bool> {
        self.system.borrow().led_rgb().map(|(_, g, _)| g)
    }

    /// Query blue LED state (XIAO RP2040, active-low GPIO25).
    pub fn led_blue_on(&self) -> Option<bool> {
        self.system.borrow().led_rgb().map(|(_, _, b)| b)
    }

    /// System clock frequency in Hz (as f64 for JS).
    pub fn sys_clk_hz(&self) -> f64 {
        self.system.borrow().sys_clk_hz() as f64
    }

    /// Debug summary of current SoC state (PC, tick, halt, UART).
    pub fn debug_summary(&self) -> String {
        self.system.borrow().debug_summary()
    }

    /// Profiling counters as JSON string.
    pub fn profile_json(&self) -> String {
        self.system.borrow().profile_json()
    }

    /// DMA controller state as a JSON string. Default `"{}"` for boards
    /// without a DMA exporter (AVR, RP2040 today). RP2350 boards return
    /// the 16-channel + IRQ schema; consumers parse with `JSON.parse`.
    pub fn dma_snapshot_json(&self) -> String {
        self.system.borrow().dma_snapshot_json()
    }

    /// PIO state as a JSON string. Default `"{}"` for boards without a
    /// PIO exporter. RP2350 boards return the 3 blocks × 4 SM schema;
    /// `instr_mem` is intentionally not included.
    pub fn pio_snapshot_json(&self) -> String {
        self.system.borrow().pio_snapshot_json()
    }

    /// The worker subscribes only while the debug panel is open.
    pub fn snapshot_all_json(&self) -> String {
        self.system.borrow().snapshot_all_json()
    }

    /// GPIO output snapshot as a JSON string. See
    /// `crate::bridge::Emulator::gpio_snapshot_json` for the schema.
    ///
    /// Split-word (`outputLo` / `outputHi`) because JS bitwise operators
    /// are 32-bit. The worker calls this only when it's about to post a
    /// `state` / `step_done` event (~20 Hz max), so the JSON build cost
    /// stays negligible even in unlimited speed mode.
    pub fn gpio_snapshot_json(&self) -> String {
        self.system.borrow().gpio_snapshot_json()
    }
}

#[cfg(feature = "scenario")]
#[wasm_bindgen]
pub fn scenario_types(board: &str) -> Result<String, JsValue> {
    scenario::types(board).map_err(|e| JsValue::from_str(&e))
}

/// Host-side tests for the wasm-bindgen shim itself. `EmulatorBridge`
/// compiles natively (only the `JsValue` error path is wasm-only), so
/// the JS-facing signatures can be exercised without a browser.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attached_firmware_requires_restored_fingerprint() {
        let Some(elf) =
            mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "rtt_counter")
        else {
            return;
        };
        let mut bridge = EmulatorBridge::new("pico").unwrap();
        bridge.load_elf(&elf).unwrap();
        let state = bridge.save_state(false).unwrap();
        bridge.restore_state(&state).unwrap();
        assert!(!bridge.has_rtt());
        assert!(!bridge.attach_firmware(b"wrong"));
        assert!(!bridge.has_rtt());
        assert!(bridge.attach_firmware(&elf));
        assert!(bridge.has_rtt());
    }

    #[test]
    fn input_methods_validate_js_arguments() {
        let mut bridge = EmulatorBridge::new("pico").unwrap();
        assert!(bridge.input_capabilities_json().contains("\"gpioDriveLo\""));
        assert!(bridge.drive_gpio(2, 1).is_ok());
        assert!(bridge.drive_gpio(2, 0).is_ok());
        assert!(bridge.drive_gpio(2, -1).is_ok());
        assert!(bridge.drive_gpio(2, 2).is_err());
        assert!(bridge.drive_gpio(256, 1).is_err());
        assert!(bridge.set_button("bootsel", true).is_ok());
        assert!(bridge.set_button("no such button", true).is_err());
    }

    #[cfg(feature = "scenario")]
    #[test]
    fn host_adc_inputs_follow_injection() {
        let mut bridge = EmulatorBridge::new("pico").unwrap();
        assert_eq!(bridge.host_adc_inputs_json(), "{\"3\":1567}"); // VSYS
        bridge.set_adc_millivolts(0, 1650).unwrap();
        bridge.set_adc_millivolts(2, 3300).unwrap();
        assert_eq!(
            bridge.host_adc_inputs_json(),
            "{\"0\":1650,\"2\":3300,\"3\":1567}"
        );
    }

    #[cfg(feature = "scenario")]
    #[test]
    fn host_gpio_drives_follow_drive_and_release() {
        let mut bridge = EmulatorBridge::new("pico").unwrap();
        bridge.drive_gpio(2, 1).unwrap();
        bridge.drive_gpio(3, 0).unwrap();
        assert_eq!(
            bridge.host_gpio_drives_json(),
            "{\"2\":\"high\",\"3\":\"low\"}"
        );
        bridge.drive_gpio(2, -1).unwrap();
        assert_eq!(bridge.host_gpio_drives_json(), "{\"3\":\"low\"}");
    }

    #[cfg(feature = "scenario")]
    #[test]
    fn normal_mutations_are_refused_during_scenario() {
        let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "dma_uart_tx")
        else {
            return;
        };
        let mut bridge = EmulatorBridge::new("pico").unwrap();
        bridge.load_elf(&elf).unwrap();
        let saved = bridge.save_state(false).unwrap();
        let started: serde_json::Value = serde_json::from_str(
            &bridge
                .scenario_start(
                    "export default async function(s) { await s.sleep('1s'); }",
                    "0",
                    None,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(started["status"], "running");
        assert!(bridge.save_state(false).is_err());
        assert!(bridge.restore_state(&saved).is_err());
        assert!(!bridge.attach_firmware(&elf));
        let tick = bridge.current_tick();
        assert!(!bridge.step_one());
        assert_eq!(bridge.step_batch(5), 0);
        assert_eq!(bridge.run_slice(100.0), tick);
        bridge.push_uart_rx(0, 65);
        bridge.push_uart0_rx(65);
        let summary: serde_json::Value =
            serde_json::from_str(&bridge.push_uart_rx_bytes(0, b"hello")).unwrap();
        assert_eq!(summary["rejected"], 5);
        assert!(!bridge.set_uart_rx_baud_override(0, 9600));
        assert!(bridge.drive_gpio(2, 1).is_err());
        assert!(bridge.set_adc_millivolts(0, 1650).is_err());
        assert!(bridge.set_button("bootsel", true).is_err());
        assert!(bridge.board_reset().is_err());
        assert_eq!(bridge.current_tick(), tick);
        bridge.scenario_stop();
        assert!(bridge.step_one());
    }

    #[cfg(feature = "scenario")]
    #[test]
    fn rejected_script_leaves_the_board_untouched() {
        let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "dma_uart_tx")
        else {
            return;
        };
        let mut bridge = EmulatorBridge::new("pico").unwrap();
        bridge.load_elf(&elf).unwrap();
        bridge.run_slice(1000.0);
        let tick = bridge.current_tick();
        let result: serde_json::Value =
            serde_json::from_str(&bridge.scenario_start("enum X { A }", "0", None).unwrap())
                .unwrap();
        assert_eq!(result["status"], "compile_error");
        assert_eq!(bridge.current_tick(), tick);
        assert!(!bridge.scenario_active());
    }

    #[cfg(feature = "scenario")]
    #[test]
    fn scenario_start_keeps_rtt_and_does_not_poll_during_the_run() {
        let Some(elf) =
            mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "rtt_counter")
        else {
            return;
        };
        let mut bridge = EmulatorBridge::new("pico").unwrap();
        bridge.load_elf(&elf).unwrap();
        assert!(bridge.has_rtt());
        bridge
            .scenario_start(
                "export default async function(s) { await s.sleep('1ms'); }",
                "0",
                None,
            )
            .unwrap();
        assert!(
            bridge.has_rtt(),
            "the scenario reset must re-create RTT state"
        );
        bridge.scenario_resume(50_000.0);
        bridge.poll_rtt();
        assert_eq!(bridge.drain_rtt_string(), "");
        bridge.scenario_stop();
        bridge.run_slice(200_000.0);
        bridge.poll_rtt();
        assert!(!bridge.drain_rtt_string().is_empty());
    }

    #[test]
    fn drain_uart_tx_string_accepts_both_rp_ports() {
        // WF-D: the shim must reach UART1, not just UART0. Nothing has
        // run, so both ports are empty — this pins the signature and the
        // port routing; `bridge::tests` covers byte-level isolation once
        // firmware has produced output.
        let mut bridge = EmulatorBridge::new("pico").unwrap();
        assert_eq!(bridge.drain_uart_tx_string(0), "");
        assert_eq!(bridge.drain_uart_tx_string(1), "");
    }

    #[test]
    fn uno_i2c_result_survives_a_browser_snapshot() {
        let mut bridge = EmulatorBridge::new("arduino-uno").unwrap();
        bridge
            .set_components("i2c-regs@0x08,sda=A4,scl=A5")
            .unwrap();
        bridge.load_elf(b":02000000FFCF30\n:00000001FF\n").unwrap();
        bridge
            .i2c_transfer(r#"{"bus":0,"address":8,"write":[0,42],"hz":100000}"#)
            .unwrap();
        bridge.run_slice(5000.0);
        let snapshot = bridge.save_state(true).unwrap();
        let mut restored = EmulatorBridge::new("arduino-uno").unwrap();
        restored.restore_state(&snapshot).unwrap();
        assert_eq!(
            restored.take_i2c_result(),
            r#"{"bus":0,"acks":[true,true,true],"bytes":[]}"#
        );
        restored
            .i2c_transfer(
                r#"{"bus":0,"address":8,"write":[0],"restart":true,"read":1,"hz":100000}"#,
            )
            .unwrap();
        assert_eq!(restored.take_i2c_result(), "null");
        restored.run_slice(7000.0);
        assert_eq!(
            restored.take_i2c_result(),
            r#"{"bus":0,"acks":[true,true,true],"bytes":[42]}"#
        );
    }

    #[test]
    fn drain_uart_tx_string_arduino_uno_port1_is_empty() {
        let mut bridge = EmulatorBridge::new("arduino-uno").unwrap();
        assert_eq!(bridge.drain_uart_tx_string(0), "");
        assert_eq!(bridge.drain_uart_tx_string(1), "");
    }

    #[test]
    fn blue_pill_console_is_port_zero() {
        let Some(elf) = mimop_testkit::firmware::build_m3_asm(env!("CARGO_MANIFEST_DIR"), "hello")
        else {
            return;
        };
        let mut bridge = EmulatorBridge::new("blue-pill").unwrap();
        bridge.load_elf(&elf).unwrap();
        bridge.run_slice(20_000.0);
        assert_eq!(bridge.drain_uart_tx_bytes(0), b"hello, blue pill\r\n");
        for port in 1..=3 {
            assert_eq!(bridge.drain_uart_tx_string(port), "");
        }
    }

    #[test]
    fn drain_uart_tx_string_nucleo_port1_is_empty() {
        for name in [
            "nucleo-f411re",
            "nucleo-f446re",
            "nucleo-g071rb",
            "nucleo-l476rg",
            "nucleo-h743zi2",
            "nucleo-h753zi",
        ] {
            let mut bridge = EmulatorBridge::new(name).unwrap();
            assert_eq!(bridge.drain_uart_tx_string(0), "");
            assert_eq!(bridge.drain_uart_tx_string(1), "");
        }
    }

    #[test]
    fn drain_uart_tx_string_out_of_u8_range_port_drains_nothing() {
        // A JS caller passing 256 must not wrap onto port 0 and steal
        // UART0's output — that is why the boundary type is u32.
        let mut bridge = EmulatorBridge::new("pico").unwrap();
        assert_eq!(bridge.drain_uart_tx_bytes(256), b"");
        assert_eq!(bridge.drain_uart_tx_string(u32::MAX), "");
    }
}

#[test]
fn usb_actions_and_recording() {
    for name in [
        "nrf52840-dk",
        "nrf52840-dongle",
        "xiao-nrf52840",
        "xiao-ch32x035",
    ] {
        let mut b = EmulatorBridge::new(name).unwrap();
        assert!(b.input_capabilities_json().contains("\"usb\":true"));
        b.usb_cable(true).unwrap();
        b.usb_dtr(true).unwrap();
        assert_eq!(b.usb_serial(b"abc").unwrap(), 3);
        assert!(b.usb_state_json().unwrap().contains("\"cable\":true"));
    }
    let mut b = EmulatorBridge::new("pico").unwrap();
    assert!(b.input_capabilities_json().contains("\"usb\":true"));
    assert!(b.usb_state_json().unwrap().contains("detached"));
    b.usb_cable(true).unwrap();
    b.usb_dtr(false).unwrap();
    assert_eq!(b.usb_serial(&[1; 4095]).unwrap(), 4095);
    assert_eq!(b.usb_serial(&[2, 3]).unwrap(), 1);
    assert_eq!(b.usb_serial(&[3]).unwrap(), 0);
    assert!(b.drain_usb_tx_bytes().is_empty());
    let log =
        mimop::record::input::InputScript::from_jsonl(&b.drain_usb_recording().unwrap()).unwrap();
    assert_eq!(log.events.len(), 4);
    assert!(b.drain_usb_recording().unwrap().is_empty());
    b.system.borrow_mut().board_reset().unwrap();
    assert!(b.usb_state_json().unwrap().contains("\"cable\":true"));
    for name in ["nucleo-f411re", "nucleo-f446re", "nucleo-l476rg"] {
        let mut other = EmulatorBridge::new(name).unwrap();
        assert!(other.usb_state_json().is_none());
        assert!(other.usb_cable(true).is_err());
    }
}

/// A scenario cable independent of the single-board UI.
#[wasm_bindgen]
#[derive(Default)]
pub struct CanBridge {
    session: mimop::can::CanSession,
}

#[wasm_bindgen]
impl CanBridge {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_board(
        &mut self,
        board: &str,
        controllers: &[u8],
        firmware: &[u8],
    ) -> Result<(), JsValue> {
        let indices: Vec<_> = controllers.iter().copied().map(usize::from).collect();
        bridge::can::add(&mut self.session, board, &indices, firmware)
            .map_err(|e| input_js_error(&e))
    }

    pub fn run_scenario(&mut self, json: &str, with_vcd: bool) -> Result<String, JsValue> {
        let events = bridge::can::run(&mut self.session, json).map_err(|e| input_js_error(&e))?;
        let trace = with_vcd.then(|| mimop::can::vcd(&events));
        Ok(serde_json::json!({"events": events,"vcd":trace}).to_string())
    }
}
