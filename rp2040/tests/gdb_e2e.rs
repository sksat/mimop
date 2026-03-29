//! GDB RSP server E2E tests.
//!
//! Tests the full GDB RSP protocol stack in-process using a mock connection.
//! No TCP, no external GDB client required.
//!
//! Approach: pre-load a sequence of RSP commands into a buffer, then run
//! `GdbStub::run_blocking` with a BlockingEventLoop that feeds them.
//! After the GDB client "disconnects" (sends qRcmd kill or depletes input),
//! we verify the collected responses and target state.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use essiun_core::debug::DebugTarget;
use essiun_rp2040::gdb::GdbTarget;
use essiun_rp2040::system::Rp2040System;
use gdbstub::common::Signal;
use gdbstub::conn::{Connection, ConnectionExt};
use gdbstub::stub::{GdbStub, MultiThreadStopReason, run_blocking};
use gdbstub::target::Target;

// ---------------------------------------------------------------------------
// Mock Connection
// ---------------------------------------------------------------------------

/// Shared state between the connection and test harness.
struct MockState {
    /// Bytes to feed to gdbstub (from "GDB client").
    input: VecDeque<u8>,
    /// Bytes written by gdbstub (to "GDB client").
    output: Vec<u8>,
}

/// In-memory GDB connection for testing.
#[derive(Clone)]
struct MockConn {
    state: Rc<RefCell<MockState>>,
}

impl MockConn {
    fn new() -> Self {
        Self {
            state: Rc::new(RefCell::new(MockState {
                input: VecDeque::new(),
                output: Vec::new(),
            })),
        }
    }

    /// Queue a raw RSP packet (adds framing: +$..#checksum).
    /// The leading + is the ACK for the previous server response.
    fn send_packet(&self, payload: &str) {
        let checksum: u8 = payload.bytes().fold(0u8, |acc, b| acc.wrapping_add(b));
        let packet = format!("+${}#{:02x}", payload, checksum);
        self.state.borrow_mut().input.extend(packet.bytes());
    }

    /// Extract response payloads from output (strips $, #xx, and + acks).
    fn responses(&self) -> Vec<String> {
        let s = self.state.borrow();
        let raw = String::from_utf8_lossy(&s.output);
        let mut responses = Vec::new();
        let mut i = 0;
        let bytes = raw.as_bytes();
        while i < bytes.len() {
            if bytes[i] == b'+' {
                i += 1;
                continue;
            }
            if bytes[i] == b'$' {
                if let Some(hash_pos) = raw[i..].find('#') {
                    let payload = &raw[i + 1..i + hash_pos];
                    responses.push(payload.to_string());
                    i += hash_pos + 3; // skip #xx
                } else {
                    break;
                }
            } else {
                i += 1;
            }
        }
        responses
    }
}

impl Connection for MockConn {
    type Error = std::io::Error;

    fn write(&mut self, byte: u8) -> Result<(), Self::Error> {
        self.state.borrow_mut().output.push(byte);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl ConnectionExt for MockConn {
    fn read(&mut self) -> Result<u8, Self::Error> {
        self.state
            .borrow_mut()
            .input
            .pop_front()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "no more input"))
    }

    fn peek(&mut self) -> Result<Option<u8>, Self::Error> {
        Ok(self.state.borrow().input.front().copied())
    }
}

// ---------------------------------------------------------------------------
// Test helpers
// ---------------------------------------------------------------------------

fn load_instructions(sys: &mut Rp2040System, pc: u32, instructions: &[u16]) {
    for (i, &hw) in instructions.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(pc + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = pc;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.set_boot_params(pc, 0x20042000, 0);
}

/// Run a GDB session with pre-loaded commands.
/// Returns (responses, target) after the session ends.
fn run_gdb_session(mut target: GdbTarget, conn: MockConn) -> (Vec<String>, GdbTarget) {
    let gdb = GdbStub::new(conn.clone());

    enum TestEventLoop {}
    impl run_blocking::BlockingEventLoop for TestEventLoop {
        type Target = GdbTarget;
        type Connection = MockConn;
        type StopReason = MultiThreadStopReason<u32>;

        fn wait_for_stop_reason(
            target: &mut GdbTarget,
            conn: &mut Self::Connection,
        ) -> Result<
            run_blocking::Event<Self::StopReason>,
            run_blocking::WaitForStopReasonError<
                <Self::Target as Target>::Error,
                <Self::Connection as Connection>::Error,
            >,
        > {
            use essiun_rp2040::gdb::RunEvent;
            let poll_incoming = || conn.peek().map(|b| b.is_some()).unwrap_or(true);
            match target.run_until_event(poll_incoming) {
                RunEvent::Stop(reason) => Ok(run_blocking::Event::TargetStopped(reason)),
                RunEvent::IncomingData => {
                    let byte = conn
                        .read()
                        .map_err(run_blocking::WaitForStopReasonError::Connection)?;
                    Ok(run_blocking::Event::IncomingData(byte))
                }
            }
        }

        fn on_interrupt(
            _target: &mut GdbTarget,
        ) -> Result<Option<MultiThreadStopReason<u32>>, <GdbTarget as Target>::Error> {
            Ok(Some(MultiThreadStopReason::Signal(Signal::SIGINT)))
        }
    }

    // run_blocking will eventually fail with connection EOF when input depletes
    let _ = gdb.run_blocking::<TestEventLoop>(&mut target);
    let responses = conn.responses();
    (responses, target)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn gdb_qsupported_responds() {
    let sys = Rp2040System::new();
    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    let (responses, _) = run_gdb_session(target, conn);

    assert!(
        !responses.is_empty(),
        "should receive response to qSupported"
    );
    assert!(
        responses[0].contains("PacketSize="),
        "qSupported response should include PacketSize, got: {}",
        responses[0]
    );
}

#[test]
fn gdb_read_registers() {
    let mut sys = Rp2040System::new();
    sys.core0.cpu.r[0] = 0x42;
    sys.core0.cpu.pc = 0x20000100;
    sys.core0.cpu.sp_main = 0x20042000;

    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    conn.send_packet("Hg1"); // set thread for register ops
    conn.send_packet("g"); // read all registers

    let (responses, _) = run_gdb_session(target, conn);

    // gdbstub uses RLE encoding in responses, so we can't easily parse the
    // register hex directly. Instead verify that a non-trivial response was
    // sent (not empty, not an error).
    // The 3rd response should be the register data (after qSupported + Hg OK).
    assert!(
        responses.len() >= 3,
        "should have at least 3 responses (qSupported, Hg, registers)"
    );
    let reg_response = &responses[2];
    // Should not be an error packet
    assert!(
        !reg_response.starts_with('E'),
        "register read should not return error: {}",
        reg_response
    );
    // Should contain hex data (possibly with RLE encoding *)
    assert!(
        reg_response.len() > 20,
        "register response should be substantial: {}",
        reg_response
    );
    // Verify the first 8 chars decode to r0=0x42 (even with RLE, the first
    // register is unlikely to be RLE-compressed since it's non-zero)
    assert!(
        reg_response.starts_with("42000000") || reg_response.starts_with("420*"), // RLE: '0' repeated
        "r0 should start with 42, got: {}",
        &reg_response[..16.min(reg_response.len())]
    );
}

#[test]
fn gdb_read_memory() {
    let mut sys = Rp2040System::new();
    sys.bus
        .sram_mut()
        .load(0x20000000, &[0xDE, 0xAD, 0xBE, 0xEF]);

    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    conn.send_packet("m20000000,4");

    let (responses, _) = run_gdb_session(target, conn);

    let mem_response = responses
        .iter()
        .find(|r| r == &"deadbeef")
        .expect("should have memory data response");
    assert_eq!(mem_response, "deadbeef");
}

#[test]
fn gdb_write_memory_and_verify() {
    let sys = Rp2040System::new();
    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    conn.send_packet("M20000000,4:deadbeef");
    conn.send_packet("m20000000,4"); // read back

    let (responses, _) = run_gdb_session(target, conn);

    // Should have OK for write and data for read
    assert!(
        responses.iter().any(|r| r == "OK"),
        "memory write should return OK"
    );
    assert!(
        responses.iter().any(|r| r == "deadbeef"),
        "read-back should return written data"
    );
}

#[test]
fn gdb_set_breakpoint() {
    let sys = Rp2040System::new();
    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    conn.send_packet("Z0,20000100,2"); // software breakpoint

    let (responses, _) = run_gdb_session(target, conn);

    assert!(
        responses.iter().any(|r| r == "OK"),
        "breakpoint set should return OK"
    );
}

#[test]
fn gdb_thread_listing_single_core() {
    let sys = Rp2040System::new();
    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    conn.send_packet("qfThreadInfo");

    let (responses, _) = run_gdb_session(target, conn);

    let thread_response = responses
        .iter()
        .find(|r| r.starts_with('m'))
        .expect("should have thread info starting with 'm'");
    // Should contain thread 1 (core 0). Core 1 is not running.
    assert!(
        thread_response.contains('1'),
        "should list thread 1 (core 0): {}",
        thread_response
    );
}

#[test]
fn gdb_single_step_advances_pc() {
    let mut sys = Rp2040System::new();
    // MOVS R0, #42; MOVS R1, #7; B .-2
    load_instructions(&mut sys, 0x20000000, &[0x202A, 0x2107, 0xE7FE]);

    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    // Single step: use 's' (step) command directly
    conn.send_packet("s");

    let (responses, target) = run_gdb_session(target, conn);

    // After single step, the instruction at PC=0x20000000 (MOVS R0, #42)
    // should have been executed.
    assert_eq!(target.sys.read_register(0, 0), Some(42), "R0 = 42");
    assert_eq!(
        target.sys.read_register(0, 15),
        Some(0x20000002),
        "PC advanced"
    );

    // Stop reply should include SIGTRAP (S05)
    assert!(
        responses.iter().any(|r| r == "S05"),
        "should send SIGTRAP stop reply: {:?}",
        responses
    );
}

#[test]
fn gdb_continue_to_breakpoint() {
    let mut sys = Rp2040System::new();
    // MOVS R0, #1; MOVS R1, #2; MOVS R2, #3; B .-2
    load_instructions(&mut sys, 0x20000000, &[0x2001, 0x2102, 0x2203, 0xE7FE]);

    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    conn.send_packet("Z0,20000004,2"); // breakpoint at third instruction
    conn.send_packet("Hc1");
    conn.send_packet("vCont;c"); // continue
    // After breakpoint hit, read registers
    conn.send_packet("g");

    let (responses, target) = run_gdb_session(target, conn);

    // Should have stopped at breakpoint — R0=1, R1=2, R2 still 0
    assert_eq!(target.sys.read_register(0, 0), Some(1), "R0 = 1");
    assert_eq!(target.sys.read_register(0, 1), Some(2), "R1 = 2");
    assert_eq!(
        target.sys.read_register(0, 2),
        Some(0),
        "R2 = 0 (not yet executed)"
    );
    assert_eq!(
        target.sys.read_register(0, 15),
        Some(0x20000004),
        "PC at breakpoint"
    );

    // Check that a stop reply was sent (contains "T05" for SIGTRAP)
    assert!(
        responses.iter().any(|r| r.starts_with("T05")),
        "should have SIGTRAP stop reply: {:?}",
        responses
    );
}
