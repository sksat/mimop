//! The WS2812 on the board. The firmware is `soc/rp2350/tests/firmware/board_pixel.c`.

use mimop::{
    board::Board,
    board_io::{BoardInput, BoardSignals},
    state::SaveState,
    time::Tick,
};
use mimop_testkit::firmware::build_m33_c;
use mimop_xiao_rp2350::XiaoRp2350;

fn colour(board: &XiaoRp2350) -> Vec<u8> {
    board.board_pixels().unwrap().rgb888.to_vec()
}

#[test]
fn firmware_lights_the_rgb_led() {
    let soc = concat!(env!("CARGO_MANIFEST_DIR"), "/../../soc/rp2350");
    let Some(elf) = build_m33_c(soc, "board_pixel") else {
        return;
    };
    let mut board = XiaoRp2350::new();
    Board::load_elf(&mut board, &elf).unwrap();
    assert!(board.strip_frame().is_none());
    Board::run_until(&mut board, Tick(2_000));
    assert_eq!(colour(&board), [0; 3]);
    let state = board.save_state().unwrap();
    let mut restored = XiaoRp2350::new();
    restored.restore_state(&state).unwrap();
    for mut board in [board, restored] {
        Board::run_until(&mut board, Tick(60_000));
        assert!(
            !Board::is_halted(&board),
            "{}",
            Board::debug_summary(&board)
        );
        assert_eq!(colour(&board), [0, 0, 255]);

        // The reset releases the pin that supplies the LED.
        board.reset().unwrap();
        Board::step_one(&mut board);
        assert_eq!(colour(&board), [0; 3]);
        let end = Tick(Board::current_tick(&board).0 + 60_000);
        Board::run_until(&mut board, end);
        assert_eq!(colour(&board), [0, 0, 255]);
    }
}
