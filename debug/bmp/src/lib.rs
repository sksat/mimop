//! Black Magic Probe (BMP) remote protocol server.
//!
//! Implements the BMP remote wire protocol over TCP so that probe-rs can
//! connect to the emulator as if it were a real BMP debug probe.
//!
//! Protocol: `!<cmd><params>#` → `&<response>#`
//! Connection: TCP, specified as `--probe 1d50:6018:<host>:<port>` in probe-rs.
//!
//! References:
//! - probe-rs: probe-rs/src/probe/blackmagic/mod.rs (RemoteCommand, send/recv)
//! - BMP firmware: blackmagic-debug/blackmagic (src/remote.c)
//!
//! Phase G-7.

use std::io::{BufReader, BufWriter, Read, Write};
use std::net::TcpListener;
/// BMP remote protocol response start/end markers.
const RESPONSE_START: u8 = b'&';
const RESPONSE_END: u8 = b'#';

mod commands;
mod dap;
use dap::*;

const CSW_DEVICE_EN: u32 = 1 << 6;
const CSW_INCREMENT_SINGLE: u32 = 1 << 4;
const CSW_WORD: u32 = 2;
const CSW_RESET: u32 = CSW_DEVICE_EN | CSW_INCREMENT_SINGLE | CSW_WORD;
mod swd;
#[cfg(test)]
mod tests;
pub struct Ap {
    pub idr: u32,
    pub base: u32,
    pub cfg: u32,
}
/// A transfer stays within one aligned word. Returning false latches STICKYERR.
pub trait DapTarget: Sized {
    const DPIDR: u32;
    const TARGETID: u32;
    fn ap(index: u8) -> Option<Ap>;
    /// Route a transfer through the DP instance selected by SWD TARGETSEL.
    fn select_dp(&mut self, _instance: u8) {}
    fn memory(&mut self, _ap: u8) -> Option<&mut dyn mimop_core::debug::DebugTarget> {
        None
    }
    fn read(&mut self, ap: u8, addr: u32, data: &mut [u8]) -> bool {
        self.memory(ap)
            .is_some_and(|core| core.read_memory(addr, data) == data.len())
    }
    fn write(&mut self, ap: u8, addr: u32, data: &[u8]) -> bool {
        self.memory(ap)
            .is_some_and(|core| core.write_memory(addr, data) == data.len())
    }
    fn reset(&mut self);
    /// Advance a bounded batch. False allows the transport to sleep while halted.
    fn poll(&mut self) -> bool;
    fn warnings(&self) {}
}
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

/// Run a BMP remote server on the given port.
///
/// Blocks until the client disconnects or an error occurs.
/// Returns the final system state.
pub fn run_bmp_server<T: DapTarget>(sys: T, port: u16) -> Result<T, String> {
    listen(sys, port, false)
}

pub fn listen<T: DapTarget>(mut sys: T, port: u16, keep_alive: bool) -> Result<T, String> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("BMP bind: {e}"))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    eprintln!("BMP: waiting for connection on {addr}...");
    listener
        .set_nonblocking(keep_alive)
        .map_err(|e| e.to_string())?;
    loop {
        let (stream, peer) = match listener.accept() {
            Ok(pair) => pair,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if !sys.poll() {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("BMP accept: {e}")),
        };
        eprintln!("BMP: connected from {peer}");
        stream.set_nonblocking(true).map_err(|e| e.to_string())?;
        let reader = stream.try_clone().map_err(|e| e.to_string())?;
        if !keep_alive {
            return serve(sys, reader, stream);
        }
        // Transport faults belong to one probe session. Halt and FPB state belong to the target.
        let mut server = BmpServer::new(sys, reader, stream);
        if let Err(e) = server.run() {
            eprintln!("BMP: {e}")
        }
        sys = server.sys;
    }
}
pub fn serve<T: DapTarget, R: Read, W: Write>(sys: T, reader: R, writer: W) -> Result<T, String> {
    let mut server = BmpServer::new(sys, reader, writer);
    if let Err(e) = server.run() {
        server.sys.warnings();
        return Err(e);
    }
    Ok(server.sys)
}
pub struct BmpServer<T, R: Read, W: Write> {
    sys: T,
    reader: BufReader<R>,
    writer: BufWriter<W>,
    dap: DapState,
}

impl<T: DapTarget, R: Read, W: Write> BmpServer<T, R, W> {
    pub fn new(sys: T, reader: R, writer: W) -> Self {
        Self {
            sys,
            reader: BufReader::new(reader),
            writer: BufWriter::new(writer),
            dap: DapState::default(),
        }
    }
    pub fn poll(&mut self) -> bool {
        self.sys.poll()
    }
    fn run(&mut self) -> Result<(), String> {
        let mut rx_buf = Vec::new();
        let mut in_command = false;

        loop {
            // Try to read available bytes (non-blocking)
            let mut byte = [0u8; 1];
            loop {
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

            if !self.poll() {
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
