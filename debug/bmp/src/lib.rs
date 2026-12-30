//! Black Magic Probe remote protocol over Rust streams for ARM debug targets.

//! [`serve`] reads Black Magic Probe commands from [`Read`], writes replies to
//! [`Write`] and returns the target on disconnect. Use [`BmpServer`] to recover
//! the target even after a write error.
//!
//! Each session tracks SWD frames and DP/AP registers. [`DapTarget`] supplies
//! the ports, memory routes and reset. [`DebugExecution`] advances the system
//! when a nonblocking reader would block. The caller accepts connections.
//! CoreDebug and FPB belong to the simulated hardware.
//!
//! References:
//! - probe-rs: probe-rs/src/probe/blackmagic/mod.rs (RemoteCommand, send/recv)
//! - BMP firmware: blackmagic-debug/blackmagic (src/remote.c)

use std::io::{BufReader, BufWriter, Read, Write};

/// BMP remote protocol response start/end markers.
const RESPONSE_START: u8 = b'&';
const RESPONSE_END: u8 = b'#';

mod commands;
mod dap;
mod glasgow;
use dap::*;

const CSW_DEVICE_EN: u32 = 1 << 6;
const CSW_INCREMENT_SINGLE: u32 = 1 << 4;
const CSW_WORD: u32 = 2;
const CSW_RESET: u32 = CSW_DEVICE_EN | CSW_INCREMENT_SINGLE | CSW_WORD;
mod swd;
#[cfg(test)]
mod tests;
pub use mimop_cortex_m::debug::{Ap, DapTarget, DebugExecution};
#[derive(Clone, Copy, Debug)]
struct Port {
    csw: u32,
    tar: u32,
}
/// Pending SWD write state — header parsed, awaiting data bits.
#[derive(Debug, Clone, Default)]
enum PendingSwd {
    #[default]
    None,
    /// Write header parsed, waiting for turnaround + 32 data bits + parity.
    AwaitWriteData { ap_ndp: bool, addr: u16 },
}

/// DAP register state.
#[derive(Debug)]
struct DapState {
    select: u32,
    select1: u32,
    ports: [Port; 256],
    ctrl: u32,
    rdbuff: u32,
    fault: bool,
    /// Currently selected DP (TARGETSEL value, 0 = default/core0).
    current_targetsel: u32,
    /// Accumulated SWD output bits (for reconstructing SWD frames).
    swd_bits: Vec<bool>,
    /// Pending SWD input bits to return on next Si command.
    swd_response: Vec<bool>,
    /// Pending SWD write (header parsed, data not yet received).
    pending_swd: PendingSwd,
}

impl Default for DapState {
    fn default() -> Self {
        Self {
            select: 0,
            select1: 0,
            ports: [Port {
                csw: CSW_RESET,
                tar: 0,
            }; 256],
            ctrl: 0,
            rdbuff: 0,
            fault: false,
            current_targetsel: 0,
            swd_bits: Vec::new(),
            swd_response: Vec::new(),
            pending_swd: PendingSwd::None,
        }
    }
}

pub fn serve<T: DapTarget + DebugExecution, R: Read, W: Write>(
    sys: T,
    reader: R,
    writer: W,
) -> Result<T, String> {
    let mut server = BmpServer::new(sys, reader, writer);
    if let Err(e) = server.run() {
        server.sys.warnings();
        return Err(e);
    }
    Ok(server.link.sys)
}
pub struct BmpServer<T, R: Read, W: Write> {
    link: Dap<T>,
    reader: BufReader<R>,
    writer: BufWriter<W>,
}
pub struct Dap<T> {
    sys: T,
    inactive: std::collections::BTreeMap<u32, DapState>,
    dap: DapState,
    target_low: Option<u32>,
}

impl<T: DapTarget + DebugExecution, R: Read, W: Write> BmpServer<T, R, W> {
    pub fn new(sys: T, reader: R, writer: W) -> Self {
        Self {
            reader: BufReader::new(reader),
            writer: BufWriter::new(writer),
            link: Dap {
                sys,
                inactive: Default::default(),
                dap: DapState::default(),
                target_low: None,
            },
        }
    }
    pub fn poll(&mut self) -> bool {
        self.sys.poll()
    }
    /// Preserve target state across reconnects, even after a stream error.
    pub fn into_target(self) -> T {
        self.link.sys
    }
    pub fn run(&mut self) -> Result<(), String> {
        let mut rx_buf = Vec::new();
        let mut in_command = false;

        loop {
            // Take one command at a time. A debugger that asks for the core status back to back would
            // otherwise keep the target from running, and its flash routine would time out.
            let mut handled = false;
            let mut byte = [0u8; 1];
            while !handled {
                match self.reader.read(&mut byte) {
                    Ok(0) => return Ok(()), // Connection closed
                    Ok(_) => {
                        match byte[0] {
                            b'+' | b'-' => continue, // ACK/NACK
                            b'!' => {
                                in_command = true;
                                rx_buf.clear();
                            }
                            b'#' if in_command => {
                                in_command = false;
                                handled = true;
                                let cmd = std::mem::take(&mut rx_buf);
                                if !cmd.is_empty() {
                                    let response = self.handle_command(&cmd);
                                    if let Err(e) = self.send_response(&response) {
                                        return Err(format!("write error: {}", e));
                                    }
                                }
                            }
                            _ if in_command => rx_buf.push(byte[0]),
                            _ => {} // Ignore bytes outside command frame
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        break; // No more data available, run emulation
                    }
                    Err(_) => return Ok(()), // Connection error
                }
            }

            if !self.poll() && !handled {
                // Target halted and no incoming data — sleep briefly to avoid busy-spin.
                // 1ms matches probe-rs' own polling interval for halted targets.
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }

    fn send_response(&mut self, data: &[u8]) -> Result<(), String> {
        self.writer
            .write_all(&[RESPONSE_START, if self.dap.fault { b'E' } else { b'K' }])
            .map_err(|e| e.to_string())?;
        self.writer
            .write_all(if self.dap.fault { b"1" } else { data })
            .map_err(|e| e.to_string())?;
        self.writer
            .write_all(&[RESPONSE_END])
            .map_err(|e| e.to_string())?;
        self.writer.flush().map_err(|e| e.to_string())
    }
}
fn parse_hex_u32(hex: &[u8]) -> Option<u32> {
    let s = std::str::from_utf8(hex).ok()?;
    u32::from_str_radix(s, 16).ok()
}

fn parse_hex_u64(hex: &[u8]) -> Option<u64> {
    let s = std::str::from_utf8(hex).ok()?;
    u64::from_str_radix(s, 16).ok()
}

fn parse_hex_u8(hex: &[u8]) -> Option<u8> {
    let s = std::str::from_utf8(hex).ok()?;
    u8::from_str_radix(s, 16).ok()
}

impl<T, R: Read, W: Write> std::ops::Deref for BmpServer<T, R, W> {
    type Target = Dap<T>;
    fn deref(&self) -> &Dap<T> {
        &self.link
    }
}
impl<T, R: Read, W: Write> std::ops::DerefMut for BmpServer<T, R, W> {
    fn deref_mut(&mut self) -> &mut Dap<T> {
        &mut self.link
    }
}
