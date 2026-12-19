pub use essiun_core::{board::BoardSystem, time::Tick};
pub use essiun_nucleo_h743zi2::NucleoH743zi2System as Board;
pub fn boot(name: &str) -> Option<Board> {
    let elf = essiun_testkit::firmware::build_h743_asm(env!("CARGO_MANIFEST_DIR"), name)?;
    let mut b = Board::new();
    b.load_elf(&elf).unwrap();
    Some(b)
}
#[allow(dead_code)]
pub fn run(b: &mut Board, t: u64) {
    b.run_until(Tick(t));
    assert!(!b.is_halted(), "{}", b.debug_summary());
}
