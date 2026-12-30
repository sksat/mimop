use mimop::{board::Board, state::SaveState, time::Tick};
use mimop_nucleo_l476rg::NucleoL476rg;

fn compare<B: Board + SaveState>(make: impl Fn() -> B, limit: u64, change: Option<u64>) -> B {
    let mut reference = make();
    let mut run = make();
    let hz = reference.sys_clk_hz();
    while reference.current_tick() < Tick(limit) && reference.sys_clk_hz() == hz {
        assert!(reference.step_one());
    }
    assert_eq!(
        reference.current_tick(),
        Tick(change.unwrap_or(limit).min(limit))
    );
    assert_eq!(
        reference.sys_clk_hz() != hz,
        change.is_some_and(|t| t <= limit)
    );
    run.run_until_clock_change(Tick(limit));
    assert_eq!(run.current_tick(), reference.current_tick());
    let state = reference.save_state().unwrap();
    let actual = run.save_state().unwrap();
    assert_eq!(crc32fast::hash(&actual), crc32fast::hash(&state));
    assert!(actual == state);
    run
}

fn image(code: &[u32]) -> Vec<u8> {
    [0x2000_4000, 0x0800_0009]
        .iter()
        .chain(code)
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

macro_rules! clock_test {
    ($name:ident, $board:ty, $cfgr:expr, $div2:expr) => {
        #[test]
        fn $name() {
            let make = |code: &[u32]| {
                let mut board = <$board>::new();
                let s = board.soc_mut();
                s.bus_mut().load_flash(0, &image(code));
                s.reset().unwrap();
                board
            };
            // Load RCC_CFGR and HPRE, store, then spin.
            for limit in [2, 3, 4, 100] {
                compare(
                    || make(&[0x4902_4801, 0xe7fe_6001, $cfgr, $div2]),
                    limit,
                    Some(3),
                );
            }
            let run = compare(|| make(&[0xe7fe_bf30]), 100_000, None);
            assert_eq!(run.soc().sleep_ff_ticks(), 99_999);
        }
    };
}

clock_test!(f103, mimop_blue_pill::BluePill, 0x4002_1004, 8 << 4);
clock_test!(f411, mimop_nucleo_f411re::NucleoF411re, 0x4002_3808, 8 << 4);
clock_test!(f446, mimop_nucleo_f446re::NucleoF446re, 0x4002_3808, 8 << 4);
clock_test!(g071, mimop_nucleo_g071rb::NucleoG071rb, 0x4002_1008, 8 << 8);
clock_test!(l476, NucleoL476rg, 0x4002_1008, 8 << 4);

#[test]
fn stop_wake_changes_clock() {
    use mimop_stm32l476::{gpio::PortId, memory_map::*};
    let make = |host_edge: bool| {
        let mut board = NucleoL476rg::new();
        let s = board.soc_mut();
        s.bus_mut()
            .load_flash(0, &image(&[0x2001_bf30, 0xe7fe_e7fe]));
        s.reset().unwrap();
        s.cpu_mut().primask = true;
        // Wake on HSI16 from either EXTI0 or a USART2 start bit.
        for (address, value) in [
            (0xe000_ed10, 4),
            (RCC_BASE + 8, 1 << 15),
            (RCC_BASE + 0x4c, 1),
            (GPIOA_BASE, 2 << 6),
            (GPIOA_BASE + 32, 7 << 12),
            (EXTI_BASE, 1 | 1 << 27),
            (EXTI_BASE + 8, 1),
            (0xe000_e100, 1 << 6),
            (0xe000_e104, 1 << 6),
            (RCC_BASE + 0x58, 1 << 17),
            (RCC_BASE + 0x88, 2 << 2),
            (USART2_BASE + 12, 160),
            (USART2_BASE + 8, 2 << 20 | 1 << 22),
            (USART2_BASE, 7),
        ] {
            s.cpu_write32(address, value).unwrap();
        }
        s.run_until(Tick(9));
        assert!(s.is_sleeping());
        if host_edge {
            s.bus_mut().set_external(PortId::A, 0, Some(true));
        } else {
            assert!(s.push_rx_on_pin(PortId::A, 3, 43, Tick(200)));
        }
        board
    };
    for (host_edge, change) in [(true, 10), (false, 200)] {
        for limit in [change - 1, change, change + 1] {
            compare(|| make(host_edge), limit, Some(change));
        }
    }
}
