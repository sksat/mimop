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
fn swd_read_dpidr() {
    let mut s = BmpServer::new(Mock, &[][..], vec![]);
    assert_eq!(s.handle_command(b"So08a5"), b"1");
    assert_eq!(s.handle_command(b"Si03"), b"1");
    assert_eq!(s.handle_command(b"Si20"), b"1");
    assert_eq!(s.handle_command(b"Si01"), b"1");
}
