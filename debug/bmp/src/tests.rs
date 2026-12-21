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
