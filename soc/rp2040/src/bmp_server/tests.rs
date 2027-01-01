use super::*;
use std::io::Cursor;

use mimop_bmp::BmpServer;
fn make_server(input: &[u8]) -> BmpServer<Target, Cursor<Vec<u8>>, Vec<u8>> {
    BmpServer::new(
        Target {
            sys: Rp2040System::new(),
            running: false,
            dfsr: [0; 2],
            core1_fpb: Rp2040FpbUnit::new(),
            selected: 0,
            limit: u64::MAX,
        },
        Cursor::new(input.to_vec()),
        vec![],
    )
}
#[test]
fn handshake() {
    let mut server = make_server(b"");
    let resp = server.handle_command(b"GA");
    assert!(resp.starts_with(b"mimop"));
}

#[test]
fn high_level_check() {
    let mut server = make_server(b"");
    let resp = server.handle_command(b"HC");
    assert_eq!(resp, b"3"); // Protocol V3 (ADIv5 always available)
}

#[test]
fn dp_read_dpidr() {
    let mut server = make_server(b"");
    // Hd00ff0000 — index=00, ff, addr=0000 (DPIDR)
    let resp = server.handle_command(b"Hd00ff0000");
    assert_eq!(
        std::str::from_utf8(&resp).unwrap(),
        format!("{:08x}", DP_DPIDR)
    );
}

#[test]
fn ap_read_idr() {
    let mut server = make_server(b"");
    // Ha0000<addr> — V0P style: apsel=00, addr=01FC (IDR at 0xFC with 0x100 flag)
    let resp = server.handle_command(b"Ha0001fc");
    assert_eq!(
        std::str::from_utf8(&resp).unwrap(),
        format!("{:08x}", MEM_AP_IDR)
    );
}

#[test]
fn memory_read_write() {
    let mut server = make_server(b"");

    // Write 4 bytes to SRAM
    // Hm + index(2) + apsel(2) + csw(8) + align(2) + offset(8) + count(8) + hex_data
    //      00         00         23000052   02         20000000     00000004   deadbeef
    let write_cmd = b"Hm000023000052022000000000000004deadbeef";
    let resp = server.handle_command(write_cmd);
    assert_eq!(resp, b"0"); // 0 = success

    // Read back 4 bytes
    // HM + index(2) + apsel(2) + csw(8) + offset(8) + count(8)
    //      00         00         23000052   20000000     00000004
    let read_cmd = b"HM0000230000522000000000000004";
    let resp = server.handle_command(read_cmd);
    assert_eq!(std::str::from_utf8(&resp).unwrap(), "deadbeef");
}

#[test]
fn get_voltage() {
    let mut server = make_server(b"");
    let resp = server.handle_command(b"GV");
    assert_eq!(resp, b"3300");
}

#[test]
fn firmware_bkpt() {
    let mut t = Target {
        dfsr: [0; 2],
        core1_fpb: Rp2040FpbUnit::new(),
        selected: 0,
        sys: Rp2040System::new(),
        running: false,
        limit: 50,
    };
    t.write_debug_reg(core_debug::DHCSR_ADDR, 0xa05f0003);
    t.sys
        .write_memory(0x20000000, &[0, 0xbe, 42, 0x20, 1, 0xbe]);
    for pc in [0x20000000, 0x20000002] {
        assert!(t.sys.write_register(0, 15, pc));
        t.write_debug_reg(core_debug::DFSR_ADDR, u32::MAX);
        t.write_debug_reg(core_debug::DHCSR_ADDR, 0xa05f0001);
        assert!(!t.poll());
        assert_ne!(
            t.read_debug_reg(core_debug::DHCSR_ADDR) & core_debug::dhcsr::S_HALT,
            0
        );
        assert_eq!(
            t.read_debug_reg(core_debug::DFSR_ADDR),
            core_debug::DFSR_BKPT
        );
        assert_eq!(
            t.sys.core0.cpu.pc,
            if pc == 0x20000000 { pc } else { pc + 2 }
        );
    }
    assert_eq!(t.sys.core0.cpu.r[0], 42);
}

#[test]
fn targetsel_routes_bkpt_to_core1() {
    let mut sys = Rp2040System::new();
    sys.core0.cpu.pc = 0x20000000;
    sys.write_memory(0x20000000, &[0xfe, 0xe7, 0x42, 0xbe]);
    sys.launch_core1(0x20000003, 0x20030000, 0x20000000);
    let mut s = BmpServer::new(
        Target {
            sys,
            running: false,
            limit: 32,
            dfsr: [0; 2],
            core1_fpb: Rp2040FpbUnit::new(),
            selected: 0,
        },
        Cursor::new(vec![]),
        vec![],
    );
    s.handle_command(b"HL0000000c11002927");
    s.handle_command(b"Hm00002300005202e000edf00000000403005fa0");
    s.handle_command(b"Hm00002300005202e000ed3000000004ffffffff");
    s.handle_command(b"Hm00002300005202e000edf00000000401005fa0");
    s.poll();
    assert_eq!(
        s.handle_command(b"HM000023000052e000ed3000000004"),
        b"02000000"
    );
    s.handle_command(b"Hm00002300005202e000edf4000000040f000000");
    assert_eq!(
        s.handle_command(b"HM000023000052e000edf800000004"),
        b"02000020"
    );
    s.handle_command(b"HL0000000c01002927");
    assert_eq!(
        s.handle_command(b"HM000023000052e000ed3000000004"),
        b"00000000"
    );
    assert_eq!(
        s.handle_command(b"HM000023000052e000edf000000004"),
        b"00000000"
    );
}

#[test]
fn hardware_breakpoint_only_stops_its_own_core() {
    let mut t = Target {
        sys: Rp2040System::new(),
        running: true,
        dfsr: [0; 2],
        core1_fpb: Rp2040FpbUnit::new(),
        selected: 0,
        limit: 32,
    };
    t.sys.core0.cpu.pc = 0x20000000;
    t.sys.write_memory(0x20000000, &[0xfe, 0xe7]);
    t.sys.launch_core1(0x20000001, 0x20030000, 0x20000000);
    t.write_debug_reg(core_debug::DHCSR_ADDR, 0xa05f0001);
    t.select_dp(1);
    t.write_debug_reg(core_debug::DHCSR_ADDR, 0xa05f0001);
    t.write_debug_reg(core_debug::FP_CTRL_ADDR, 3);
    t.write_debug_reg(core_debug::FP_COMP_BASE, 0x40000001);
    t.select_dp(0);
    t.poll();
    assert_eq!(t.dfsr, [0, core_debug::DFSR_BKPT]);
    assert!(DebugTarget::is_halted(&t.sys, 1));
    assert!(!DebugTarget::is_halted(&t.sys, 0));
    assert_eq!(t.read_debug_reg(core_debug::FP_COMP_BASE), 0);
    t.select_dp(1);
    assert_eq!(t.read_debug_reg(core_debug::FP_COMP_BASE), 0x40000001);
}

#[test]
fn deadline_limits_debug_steps() {
    let mut target = Target {
        sys: Rp2040System::new(),
        running: true,
        limit: 0,
        dfsr: [0; 2],
        core1_fpb: Rp2040FpbUnit::new(),
        selected: 0,
    };
    target.write_debug_reg(core_debug::DHCSR_ADDR, 0xa05f0003);
    target.write_debug_reg(core_debug::DHCSR_ADDR, 0xa05f0005);
    assert_eq!(target.sys.current_tick.0, 0);
    assert!(!target.poll());
}

#[test]
fn sio_identifies_selected_core() {
    let mut target = Target::new(Rp2040System::new(), false, u64::MAX);
    for id in [1, 0] {
        target.select_dp(id);
        let mut data = [0; 4];
        assert!(target.read(0, 0xd0000000, &mut data));
        assert_eq!(u32::from_le_bytes(data), id as u32);
    }
}

#[test]
fn reset_follows_programmed_vectors() {
    let mut t = Target::new(Rp2040System::new(), false, u64::MAX);
    t.sys
        .load_flash_bytes(0x10000000, &[0, 64, 0, 32, 65, 0, 0, 16])
        .unwrap();
    t.write_debug_reg(0xe000ed0c, 0x05fa0004);
    assert_eq!(t.sys.core0.cpu.pc, 0x10000040);
}

#[test]
fn an_unlaunched_core1_reports_sleep() {
    use core_debug::dhcsr;
    let mut t = Target::new(Rp2040System::new(), false, u64::MAX);
    let status = |t: &mut Target| {
        t.read_debug_reg(core_debug::DHCSR_ADDR) & (dhcsr::S_SLEEP | dhcsr::S_HALT)
    };
    t.select_dp(1);
    assert_eq!(status(&mut t), dhcsr::S_SLEEP);
    t.write_debug_reg(core_debug::DHCSR_ADDR, 0xa05f_0003);
    assert_eq!(status(&mut t), dhcsr::S_HALT);
}

// RP2040 §2.1.4. MEM-AP passes one transfer at its requested width.
#[test]
fn narrow_mem_ap() {
    let mut t = Target::new(Rp2040System::new(), false, u64::MAX);
    let a = 0x4005_800c;
    assert!(t.write(0, a + 1, &[0x3c]));
    let mut buf = [0; 4];
    assert!(t.read(0, a, &mut buf));
    assert_eq!(buf, [0x3c; 4]);
    assert!(!t.write(0, 0xe000_e400, &[1]));
    let mut block = [0; 8];
    assert!(t.write(0, a, &[1, 2, 3, 4, 5, 6, 7, 8]));
    assert!(t.read(0, a, &mut block));
    assert_eq!(block, [1, 2, 3, 4, 5, 6, 7, 8]);
}

// RP2040 §2.3.1. MEM-AP observes the same SIO latch as GDB.
#[test]
fn probe_sio_write() {
    let mut server = make_server(b"");
    assert_eq!(
        server.handle_command(b"Hm00002300005202d00000140000000405000000"),
        b"0"
    );
    assert_eq!(
        server.handle_command(b"HM000023000052d000001000000004"),
        b"05000000"
    );
}

#[test]
fn dbgforce_disconnects_only_the_selected_dap() {
    // RP2040 §§2.3.4, 2.21.
    use crate::bus::WriteKind;
    let mut t = Target::new(Rp2040System::new(), false, u64::MAX);
    t.sys.periph.syscfg.write(8, 0x30000000, WriteKind::Normal);
    let mut word = [0; 4];
    t.select_dp(3);
    assert!(t.read(0, 0xd0000000, &mut word));
    assert_eq!(word[0], 1);
    t.sys.periph.syscfg.write(20, 0x80, WriteKind::Normal);
    assert!(!t.read(0, 0xd0000000, &mut word));
    t.select_dp(0);
    assert!(t.read(0, 0xd0000000, &mut word));
}

#[test]
fn rescue_reset_clears_run_cause_and_leaves_direct_boot_halted() {
    // RP2040 §§2.3.4.2, 2.12.6–7. Direct boot acknowledges the restart flag.
    let mut target = Target::new(Rp2040System::new(), true, u64::MAX);
    target.sys.run_pin_reset();
    target.rescue_request(true);
    assert_eq!(target.sys.periph.vreg.read(8), (1 << 20) | (1 << 24));
    assert!(!target.poll());
    target.rescue_request(false);
    assert_eq!(target.sys.periph.vreg.read(8), 1 << 20);
    assert!(DebugTarget::is_halted(&target.sys, 0));
}
