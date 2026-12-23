use essiun_core::{board::BoardSystem, time::Tick};
use essiun_nucleo_h743zi2::NucleoH753ziSystem;
use essiun_testkit::firmware::build_h753_embassy_crypto;

#[test]
fn embassy_crypto() {
    let Some(elf) = build_h753_embassy_crypto(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let mut board = NucleoH753ziSystem::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(7_000_000));
    let bytes: Vec<_> = board.take_vcp_tx().iter().map(|f| f.data as u8).collect();
    assert_eq!(
        String::from_utf8_lossy(&bytes),
        concat!(
            "SHA256 da75d7d31e2242578d303be2f1909d754c75c9d60e06df993143e0ff21bc1c54\r\n",
            "HMAC 3b2ef98085ce56a6bb4b5b620eb67088634c8eff2b7e3258dd65ebba4a7aaca5\r\n",
            "CBC 0505050505050505050505050505050505050505050505050505050505050505\r\n",
            "CTR 12d311f67cac309572ec5072f834c70f26888867fd979bf0d1dc032ef5fe7258\r\n",
            "GCM 56e11566c32b437992e50b31b7e47f5e5e484c3855f775\r\n",
            "TAG 06122f6e1a522ea19c5f1dbbdb9102dc\r\n",
        )
        .repeat(2),
        "{}",
        board.debug_summary()
    );
    assert!(!board.is_halted(), "{}", board.debug_summary());
}
