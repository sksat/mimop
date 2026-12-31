use super::*;
struct Mock;
impl DapTarget for Mock {
    const DPIDR: u32 = 1;
    const TARGETID: u32 = 3;
    fn ap(i: u8) -> Option<Ap> {
        (i < 2).then_some(Ap {
            idr: 10 + i as u32,
            base: 1,
            cfg: 0,
        })
    }
    fn read(&mut self, _: u8, a: u32, b: &mut [u8]) -> bool {
        b.copy_from_slice(&a.to_le_bytes()[..b.len()]);
        a != 0
    }
    fn write(&mut self, _: u8, _: u32, _: &[u8]) -> bool {
        false
    }
    fn reset(&mut self) {}
}
impl DebugExecution for Mock {
    fn poll(&mut self) -> bool {
        false
    }
}
#[test]
fn frames() {
    let mut out = vec![];
    serve(
        Mock,
        &b"!HC#!Aa000101fc#!Am0001000000520000000000000004#"[..],
        &mut out,
    )
    .unwrap();
    assert_eq!(out, b"&K3#&K0b000000#&E1#");
}
#[test]
fn banks() {
    let mut s = BmpServer::new(Mock, &[][..], vec![]);
    s.dp_write(8, 0x10000f0);
    assert_eq!(s.selected_read(12), 11);
    s.ap_write(1, 0, 0x11);
    s.ap_write(1, 4, 0x102);
    s.ap_write(0, 4, 0x400);
    assert_eq!(s.ap_read(1, 12), 0x1020000);
    assert_eq!(s.ap_read(1, 4), 0x104);
    assert_eq!(s.ap_read(0, 0) & 7, 2);
    assert_eq!(s.ap_read(0, 0x1c), 0x40c);
    assert_eq!(s.dp_read(12), 0x40c);
    s.dp_write(8, 0);
    s.ap_write(0, 12, 0);
    assert_ne!(s.dp_read(4) & 32, 0);
    s.dp_write(0, 4);
    assert_eq!(s.dp_read(4) & 32, 0);
}

#[test]
fn swd_read_dpidr() {
    let mut s = BmpServer::new(Mock, &[][..], vec![]);
    assert_eq!(s.handle_command(b"So08a5"), b"1");
    assert_eq!(s.handle_command(b"Si03"), b"1");
    assert_eq!(s.handle_command(b"Si20"), b"1");
    assert_eq!(s.handle_command(b"Si01"), b"1");
}

#[test]
fn reconnect_resets_transport() {
    let first = concat!(
        "!HL0000000801000000#!HL0000000450000000#",
        "!HA0001010000000011#!HA0001010400000400#",
        "!Hd00ff0008#!Hd00ff0004#!Ha00010100#!Ha00010104#",
        "!Am0001000000520000000000000004#",
    );
    let mut out = vec![];
    let target = serve(Mock, first.as_bytes(), &mut out).unwrap();
    assert!(out.ends_with(b"&K01000000#&Kf0000000#&K00000051#&K00000400#&E1#"));
    out.clear();
    serve(
        target,
        &b"!Hd00ff0008#!Hd00ff0004#!Aa00010100#!Aa00010104#!Am0001000000520000000400000004#"[..],
        &mut out,
    )
    .unwrap();
    assert_eq!(
        out,
        b"&K00000000#&K00000000#&K52000000#&K00000000#&K04000000#"
    );
}
#[test]
fn absent_ap_is_raz_wi() {
    let mut s = BmpServer::new(Mock, &[][..], vec![]);
    s.ap_write(5, 4, 0x1234);
    s.ap_write(5, 12, 0);
    assert_eq!(s.ap_read(5, 4), 0);
    assert_eq!(s.ap_read(5, 0xfc), 0);
    assert!(!s.dap.fault);
}

#[test]
fn recover_target_after_write_error() {
    let mut server = BmpServer::new(Mock, &b"!HC#"[..], &mut [][..]);
    assert!(server.run().unwrap_err().starts_with("write error"));
    let mut out = vec![];
    serve(server.into_target(), &b"!HC#"[..], &mut out).unwrap();
    assert_eq!(out, b"&K3#");
}

/// A debugger that asks for the core status back to back, so its input never runs dry.
struct Busy(std::iter::Take<std::iter::Cycle<std::slice::Iter<'static, u8>>>);
impl std::io::Read for Busy {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        Ok(match self.0.next() {
            Some(&b) => {
                buf[0] = b;
                1
            }
            None => 0,
        })
    }
}
struct Running(u32);
impl DapTarget for Running {
    const DPIDR: u32 = 0;
    const TARGETID: u32 = 0;
    fn ap(_: u8) -> Option<Ap> {
        None
    }
    fn write(&mut self, _: u8, _: u32, _: &[u8]) -> bool {
        false
    }
    fn reset(&mut self) {}
}
impl DebugExecution for Running {
    fn poll(&mut self) -> bool {
        self.0 += 1;
        true
    }
}
#[test]
fn target_runs_while_commands_keep_arriving() {
    const COMMAND: &[u8] = b"!Ad00ff0004#";
    let input = Busy(COMMAND.iter().cycle().take(COMMAND.len() * 100));
    let mut server = BmpServer::new(Running(0), input, vec![]);
    server.run().unwrap();
    assert!(server.into_target().0 >= 100);
}

#[test]
fn glasgow_stream() {
    let mut wire = vec![];
    for packet in [&[0, 0][..], &[1, 8, 0xf0], &[1, 0, 0, 0, 15, 14]] {
        wire.extend(glasgow::encode(packet));
    }
    let mut out = vec![];
    BmpServer::new(Mock, wire.as_slice(), &mut out)
        .run_glasgow()
        .unwrap();
    let mut expected = glasgow::encode(b"\0probe-rs,v01");
    expected.extend(glasgow::encode(&[1, 17, 1, 0, 0, 0, 0, 1, 10, 0, 0, 0]));
    assert_eq!(out, expected);
    assert!(glasgow::decode(&[3, 1]).is_err());
}

#[test]
fn multidrop_banks() {
    let mut s = BmpServer::new(Mock, &[][..], vec![]);
    for (dp, tar) in [(3, 0), (0x10000003, 0), (3, 4), (0x10000003, 0x10000004)] {
        s.dp_write(12, dp);
        assert_eq!(s.ap_read(0, 4), tar);
        s.ap_write(0, 4, dp + 1);
    }
}

#[test]
fn apv2_full_address() {
    struct V3;
    impl DapTarget for V3 {
        const DPIDR: u32 = 0x3000;
        const TARGETID: u32 = 0;
        fn ap(i: u8) -> Option<Ap> {
            Mock::ap(i)
        }
        fn mem_ap(base: u64) -> Option<u8> {
            (base == 0x4000).then_some(1)
        }
        fn reset(&mut self) {}
    }
    let mut dap = Dap {
        sys: V3,
        dap: Default::default(),
        inactive: Default::default(),
        target_low: None,
    };
    dap.dp_write(8, 0x4df5);
    assert_eq!(dap.selected_read(12), 11);
    dap.dp_write(4, 1);
    assert_eq!(dap.selected_read(12), 0);
    dap.dp_write(8, 2);
    assert_eq!(dap.dp_read(0), 1);
}

#[test]
fn glasgow_sticky_fault_and_abort() {
    // Invalid DRW at address zero: accepted, then RDBUFF and a TAR write fault
    // until ABORT clears the sticky error.
    let wire = glasgow::encode(&[
        1, 15, 14, 5, 4, 0, 0, 0, 0, 4, 0, 0, 0, 5, 4, 0, 0, 0, 15, 14,
    ]);
    let mut out = vec![];
    BmpServer::new(Mock, wire.as_slice(), &mut out)
        .run_glasgow()
        .unwrap();
    assert_eq!(
        out,
        glasgow::encode(&[
            1, 1, 0, 0, 0, 0, 0x14, 0x14, 0x11, 0x11, 1, 0, 0, 0, 0, 1, 4, 0, 0, 0
        ])
    );
}

#[test]
fn glasgow_rejects_incomplete_sequences() {
    for wire in [
        vec![2, 1],
        glasgow::encode(&[1, 5, 1]),
        glasgow::encode(&[1, 32, 0x99, 0x1f, 0, 0]),
        glasgow::encode(&[1, 32, 0x99, 0x7f, 0, 0, 48, 0, 0x20, 0, 0]),
    ] {
        assert!(
            BmpServer::new(Mock, wire.as_slice(), vec![])
                .run_glasgow()
                .is_err()
        );
    }
}

#[test]
fn glasgow_wait_retries_without_sticky_error() {
    struct Busy(bool);
    impl DapTarget for Busy {
        const DPIDR: u32 = 1;
        const TARGETID: u32 = 0;
        fn wait(&mut self) -> bool {
            std::mem::take(&mut self.0)
        }
        fn ap(i: u8) -> Option<Ap> {
            Mock::ap(i)
        }
        fn reset(&mut self) {}
    }
    impl DebugExecution for Busy {
        fn poll(&mut self) -> bool {
            false
        }
    }
    let wire = glasgow::encode(&[1, 3, 3, 6]);
    let mut out = vec![];
    BmpServer::new(Busy(true), wire.as_slice(), &mut out)
        .run_glasgow()
        .unwrap();
    assert_eq!(
        out,
        glasgow::encode(&[1, 0x12, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0])
    );
}
