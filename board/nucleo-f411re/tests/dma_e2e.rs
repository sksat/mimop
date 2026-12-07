use essiun_core::{board::BoardSystem, bus::BusAccessor, time::Tick};
use essiun_nucleo_f411re::NucleoF411reSystem;
use essiun_stm32f411::{
    gpio::PortId, memory_map as m, snapshot::Stm32f411Snapshot, usart::TxFrame,
};

const END: u64 = 5_000;
const EXPECTED_COPY: [u32; 4] = [0x1122_3344, 0x5566_7788, 0xaabb_ccdd, 0xdead_beef];

#[derive(Debug, PartialEq, Eq)]
struct Trace {
    snapshot: Stm32f411Snapshot,
    frames: Vec<TxFrame>,
    copy: [u32; 4],
    counts: [u32; 3],
    clock_samples: [u32; 3],
    entries: Vec<(u32, u64)>,
}

fn run(elf: &[u8], chunks: &[u64]) -> Trace {
    let mut board = NucleoF411reSystem::new();
    board.load_elf(elf).unwrap();
    let handlers = [56u32, 17].map(|irq| {
        board
            .soc_mut()
            .bus_mut()
            .read32(&(), m::FLASH_BASE + 4 * (16 + irq))
            .unwrap()
            & !1
    });
    let mut entries = Vec::new();
    let mut partition = 0;
    while board.current_tick().0 < END {
        if chunks.is_empty() {
            assert!(board.step_one(), "{:?}", board.halt_reason());
            let pc = board.soc().cpu().pc();
            if let Some(&entry) = handlers
                .iter()
                .find(|&&entry| (entry..entry + 4).contains(&pc))
            {
                entries.push((entry, board.current_tick().0 - 1));
            }
        } else {
            let chunk = chunks[partition % chunks.len()];
            assert!(chunk > 0);
            let target = (board.current_tick().0 + chunk).min(END);
            board.run_until(Tick(target));
            assert!(!board.is_halted(), "{:?}", board.halt_reason());
            partition += 1;
        }
    }
    let read = |board: &mut NucleoF411reSystem, offset: u32| {
        board
            .soc_mut()
            .bus_mut()
            .read32(&(), m::SRAM_BASE + offset)
            .unwrap()
    };
    let copy = std::array::from_fn(|i| read(&mut board, 0x40 + (i as u32) * 4));
    let counts = [
        read(&mut board, 0),
        read(&mut board, 4),
        read(&mut board, 8),
    ];
    let clock_samples = [
        read(&mut board, 12),
        read(&mut board, 16),
        read(&mut board, 20),
    ];
    let snapshot = board.snapshot();
    let frames = board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2);
    Trace {
        snapshot,
        frames,
        copy,
        counts,
        clock_samples,
        entries,
    }
}

#[test]
fn bare_metal_dma_copy_uart_irqs_and_partitions() {
    let Some(elf) = essiun_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), "dma_demo")
    else {
        return;
    };
    let reference = run(&elf, &[]);
    assert_eq!(reference.copy, EXPECTED_COPY);
    assert_eq!(reference.counts, [1, 1, 1]);
    let bytes: Vec<u8> = reference.frames.iter().map(|f| f.data as u8).collect();
    assert_eq!(bytes, b"DMA OK");
    assert_eq!(reference.entries.len(), 3);
    for ((_, entry), sample) in reference.entries.iter().zip(reference.clock_samples) {
        assert_eq!(*entry - u64::from(0x00ff_ffff - sample), 32);
    }
    for (index, chunks) in [
        vec![1],
        vec![7],
        vec![64],
        vec![1000],
        vec![1, 13, 3, 79, 2, 131, 7, 997],
    ]
    .into_iter()
    .enumerate()
    {
        let actual = run(&elf, &chunks);
        assert_eq!(actual.snapshot, reference.snapshot, "partition {index}");
        assert_eq!(actual.frames, reference.frames, "partition {index}");
        assert_eq!(actual.counts, reference.counts, "partition {index}");
        assert_eq!(
            actual.clock_samples, reference.clock_samples,
            "partition {index}"
        );
    }
}
