use super::{Board, build};
use mimop::board::Board as BoardTrait;
use mimop::time::Tick;
use mimop_testkit::firmware::SdkElfs;
use std::sync::OnceLock;

fn firmware() -> Option<&'static SdkElfs> {
    static IMAGES: OnceLock<Option<SdkElfs>> = OnceLock::new();
    IMAGES
        .get_or_init(|| build(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}
fn output(elf: &[u8]) -> String {
    let mut board = Board::new();
    board.load_elf(elf).unwrap();
    board.run_until(Tick(5_000_000));
    assert!(
        board
            .halt_reason()
            .is_some_and(|s| s.contains("Breakpoint")),
        "{:?}",
        board.halt_reason()
    );
    // The SDK exits via BKPT. Flush the last UART frame after the CPU stops.
    board.soc_mut().periph.uart0.write(0x30, 0);
    String::from_utf8(board.drain_uart_tx(0))
        .unwrap()
        .replace("\r\n", "\n")
}
#[test]
fn hello_dma() {
    let Some(fw) = firmware() else { return };
    assert!(output(&fw.hello_dma).contains("Hello, world! (from DMA)\n"));
}
#[test]
fn sniff_crc() {
    let Some(fw) = firmware() else { return };
    let text = output(&fw.sniff_crc);
    assert!(text.contains("CRC32 check is good\n"), "{text:?}");
}
#[test]
fn control_blocks() {
    let Some(fw) = firmware() else { return };
    let text = output(&fw.control_blocks);
    assert!(
        text.contains("Transferring one word at a time.\nDMA finished.\n"),
        "{text:?}"
    );
}
#[test]
fn channel_irq() {
    let Some(fw) = firmware() else { return };
    let mut b = Board::new();
    b.load_elf(&fw.channel_irq).unwrap();
    b.run_until(Tick(1_500_000));
    let first = b.soc().dma.channel_snapshot(0);
    assert!(
        first.busy && first.remaining < 10000,
        "{first:?} {:?}",
        b.halt_reason()
    );
    // Only the completion handler advances the source to the next table word.
    b.run_until(Tick(4_700_000));
    assert!(!BoardTrait::is_halted(&b), "{:?}", b.halt_reason());
    let second = b.soc().dma.channel_snapshot(0);
    assert!(second.busy && second.remaining < 10000, "{second:?}");
    assert_eq!(second.read_addr, first.read_addr + 4);
    assert_eq!(b.soc().dma.intr_raw() & 1, 0);
}

use mimop::board::BoardSignals as _;

// RP2040 §2.5.3.1 and RP2350 §12.6.4.1.
#[test]
fn pwm_dma_fade() {
    let Some(fw) = firmware() else { return };
    let mut b = Board::new();
    b.load_elf(&fw.pwm_dma_fade).unwrap();
    let mut changes = Vec::new();
    let mut last = 0;
    for t in (1000..=2_000_000).step_by(1000) {
        b.run_until(Tick(t));
        let ch = b.soc().dma.channel_snapshot(0);
        if ch.read_addr != last && ch.busy {
            changes.push((t, ch.remaining));
            last = ch.read_addr;
        }
        if changes.len() == 4 {
            break;
        }
    }
    assert_eq!(changes.len(), 4, "{changes:?} {:?}", b.halt_reason());
    for pair in changes.windows(2) {
        assert_eq!(pair[0].1, pair[1].1 + 1);
        assert!((15000..=17000).contains(&(pair[1].0 - pair[0].0)));
    }
}
