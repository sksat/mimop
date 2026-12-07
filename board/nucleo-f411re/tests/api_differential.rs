use essiun_core::board_io::BoardInput;
use essiun_core::state::SaveState;
use essiun_nucleo_f411re::NucleoF411reSystem;
use essiun_testkit::board_diff::{self, Config, Op};
use proptest::prelude::*;

#[derive(Clone, Debug)]
enum Ext {
    Button(bool),
    SaveRestore,
}

fn button(
    board: &mut NucleoF411reSystem,
    pressed: &Ext,
    _: &mut Vec<essiun_core::debug::BreakpointId>,
    fast: bool,
) {
    match pressed {
        Ext::Button(pressed) => board.set_button("B1", *pressed).unwrap(),
        Ext::SaveRestore if fast => {
            let bytes = board.save_state().unwrap();
            let mut fresh = NucleoF411reSystem::new();
            fresh.restore_state(&bytes).unwrap();
            *board = fresh;
        }
        Ext::SaveRestore => {}
    }
}

fn config() -> Option<Config<NucleoF411reSystem, Ext>> {
    let dir = env!("CARGO_MANIFEST_DIR");
    Some(Config {
        make: NucleoF411reSystem::new,
        firmware: vec![essiun_testkit::firmware::build_m4_asm(dir, "hello")?],
        ports: 1,
        probes: (0x2000_0000..0x2000_0020).collect(),
        final_ranges: vec![(0x2000_0000, 0x2000_0040)],
        extension: button,
        extra: |board| format!("{:?}", board.snapshot()),
        reference_step: board_diff::board_step,
    })
}

#[test]
fn public_api_sequences() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("Cortex-M4 toolchain unavailable");
        return;
    };
    let mut runner = proptest::test_runner::TestRunner::new(board_diff::proptest_config());
    runner
        .run(
            &board_diff::strategy(prop_oneof![
                any::<bool>().prop_map(Ext::Button),
                Just(Ext::SaveRestore)
            ]),
            |(start, mut ops)| {
                ops.insert(0, Op::Run(1_000));
                board_diff::replay(&cfg, start, &ops);
                Ok(())
            },
        )
        .unwrap();
}

#[test]
fn blink_and_button_across_slices() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("Cortex-M4 toolchain unavailable");
        return;
    };
    board_diff::replay(
        &cfg,
        0,
        &[
            Op::RunSplit(60_000, vec![1, 139, 4_096]),
            Op::Ext(Ext::Button(true)),
            Op::RunSplit(50_000, vec![1, 7, 1_000]),
            Op::Ext(Ext::Button(false)),
            Op::Run(70_000),
        ],
    );
}
