use mimop_core::{board::Board as BoardTrait, time::Tick};
use mimop_nucleo_h743zi2::NucleoH743zi2 as Board;

#[test]
fn system_init_cache_and_fp64() {
    let Some(elf) = mimop_testkit::firmware::build_h743_cmsis(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let mut b = Board::new();
    b.load_elf(&elf).unwrap();
    b.run_until(Tick(2_000_000));
    assert!(!b.is_halted(), "{}", b.debug_summary());
    let (x, y, z) = (1.1f64, 3.25f64, -3.575f64);
    let values = [
        -37.,
        (z as i32) as f64,
        0.3f32 as f64,
        (x as f32) as f64,
        x + y,
        x - y,
        x * y,
        x / y,
        x.mul_add(y, z),
        y.sqrt(),
        (x < y) as u8 as f64,
        (x + y) / (x - y),
        std::f64::consts::E,
    ];
    let expected: String = values
        .iter()
        .map(|v| format!("{:016x}\n", v.to_bits()))
        .collect();
    assert_eq!(String::from_utf8(b.drain_uart_tx(0)).unwrap(), expected);
    assert_eq!(b.soc_mut().cpu_read32(0xe000ed94), Ok(5));
    assert_eq!(b.snapshot().scs.ccr & 0x30000, 0x30000);
    assert_eq!(b.sys_clk_hz(), 64000000);
    b.soc_mut().cpu_write32(0x580244d4, 4096).unwrap();
    assert_eq!(b.soc_mut().cpu_read32(0x52004000), Ok(0x30d2));
}

use mimop_core::board::BoardSignals as _;
