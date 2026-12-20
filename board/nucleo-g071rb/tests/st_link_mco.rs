use essiun_nucleo_g071rb::NucleoG071rbSystem as Board;
const CR: u32 = 0x4002_1000;
#[test]
fn default_sb17_open() {
    let mut board = Board::new();
    let soc = board.soc_mut();
    let cr = soc.cpu_read32(CR).unwrap();
    soc.cpu_write32(CR, cr | (1 << 16)).unwrap();
    assert_eq!(soc.cpu_read32(CR).unwrap() & (1 << 17), 0);
}
