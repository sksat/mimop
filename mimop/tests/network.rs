use mimop::{
    BoardRegistry,
    network::{Delay, Network},
    record::input::*,
    state::StateCodec,
};
use std::time::Duration;

/// An Arduino UNO whose D8 follows D2.
fn echo() -> Vec<u8> {
    let words: [u16; 6] = [
        0x9a20, // sbi DDRB, 0
        0x994a, // sbic PIND, 2
        0x9a28, // sbi PORTB, 0
        0x9b4a, // sbis PIND, 2
        0x9828, // cbi PORTB, 0
        0xcffb, // rjmp .-8
    ];
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let mut record = vec![bytes.len() as u8, 0, 0, 0];
    record.extend(bytes);
    record.push(record.iter().fold(0u8, |a, b| a.wrapping_sub(*b)));
    let hex: String = record.iter().map(|b| format!("{b:02X}")).collect();
    format!(":{hex}\n:00000001FF\n").into_bytes()
}

fn boards(order: [&str; 2]) -> Option<Network> {
    let ping = mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "link_ping")?;
    let mut registry = BoardRegistry::new();
    registry.register("pico", mimop_pico::Pico::new);
    registry.register("uno", mimop_arduino_uno::ArduinoUno::new);
    let mut network = Network::new();
    for id in order {
        let mut emulator = registry.create(id).unwrap();
        let firmware = if id == "pico" { ping.clone() } else { echo() };
        emulator.load_firmware(&firmware).unwrap();
        network.add(id, emulator).unwrap();
    }
    Some(network)
}

#[test]
fn boards_answer_each_other_over_wires() {
    let mut ticks = vec![];
    for order in [["pico", "uno"], ["uno", "pico"]] {
        let Some(mut network) = boards(order) else {
            return;
        };
        network.connect(&[("pico", "GP2"), ("uno", "D2")]).unwrap();
        network.connect(&[("uno", "D8"), ("pico", "GP3")]).unwrap();
        // Each of the 20 changes takes the UNO between two and nine cycles of 62.5 ns.
        network.run_for(Duration::from_micros(3)).unwrap();
        assert_eq!(network.take_uart_tx("pico", 0).unwrap(), b"");
        network.run_for(Duration::from_millis(3)).unwrap();
        assert_eq!(
            network.take_uart_tx("pico", 0).unwrap(),
            b"10 round trips\n"
        );
        assert!(network.take_conflicts().is_empty());
        ticks.push(["pico", "uno"].map(|id| network.board(id).unwrap().current_tick()));
    }
    assert_eq!(ticks[0], ticks[1]);
}

#[test]
fn an_open_wire_keeps_the_boards_apart() {
    let Some(mut network) = boards(["pico", "uno"]) else {
        return;
    };
    network.connect(&[("pico", "GP2"), ("uno", "D2")]).unwrap();
    network.run_for(Duration::from_millis(3)).unwrap();
    assert_eq!(network.take_uart_tx("pico", 0).unwrap(), b"");
    // The wire that is missing, by hand.
    for i in 0..20 {
        let level = if i % 2 == 0 { Level::High } else { Level::Low };
        let pin = PinRef::Name("GP3".into());
        network.input("pico", Action::Gpio { pin, level }).unwrap();
        network.run_for(Duration::from_micros(1)).unwrap();
    }
    network.run_for(Duration::from_millis(3)).unwrap();
    assert_eq!(
        network.take_uart_tx("pico", 0).unwrap(),
        b"10 round trips\n"
    );
}

#[test]
fn uarts_talk_over_wires() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let (Some(m0), Some(m33)) = (
        mimop_testkit::firmware::build_asm(dir, "link_uart"),
        mimop_testkit::firmware::build_m33_asm(dir, "link_uart"),
    ) else {
        return;
    };
    let mut registry = BoardRegistry::new();
    registry.register("pico", mimop_pico::Pico::new);
    registry.register("pico2", mimop_pico2::Pico2::new);
    for types in [["pico", "pico"], ["pico2", "pico"], ["pico2", "pico2"]] {
        let mut network = Network::new();
        for (id, board) in ["a", "b"].into_iter().zip(types) {
            let mut emulator = registry.create(board).unwrap();
            let firmware = if board == "pico" { &m0 } else { &m33 };
            emulator.load_firmware(firmware).unwrap();
            network.add(id, emulator).unwrap();
        }
        network.connect(&[("a", "GP4"), ("b", "GP5")]).unwrap();
        network.connect(&[("b", "GP4"), ("a", "GP5")]).unwrap();
        network.run_for(Duration::from_millis(2)).unwrap();
        for id in ["a", "b"] {
            let text = network.take_uart_tx(id, 0).unwrap();
            assert_eq!(text, b"hello\n", "{types:?}: {id}");
        }
        assert!(network.take_conflicts().is_empty());
    }
}

#[test]
fn ethernet_carries_frames_between_boards() {
    use mimop_testkit::firmware::build_h743_eth_ping_with_flags as build;
    let (Some(ping), Some(pong)) = (build(&[]), build(&["-DANSWER"])) else {
        return;
    };
    let mut registry = BoardRegistry::new();
    registry.register("nucleo-h743zi2", mimop_nucleo_h743zi2::NucleoH743zi2::new);
    let network = |order: [&str; 2], delay: &Delay| {
        let mut network = Network::new();
        for id in order {
            let mut emulator = registry.create("nucleo-h743zi2").unwrap();
            let firmware = if id == "ping" { &ping } else { &pong };
            emulator.load_firmware(firmware).unwrap();
            network.add(id, emulator).unwrap();
        }
        network
            .connect_ethernet(&["pong", "ping"], delay.clone())
            .unwrap();
        network
    };
    let run = |order, delay, slices: u32| {
        let mut network = network(order, delay);
        for _ in 0..slices {
            network
                .run_for(Duration::from_millis(204) / slices)
                .unwrap();
        }
        ["ping", "pong"].map(|id| {
            let output = String::from_utf8(network.take_uart_tx(id, 0).unwrap()).unwrap();
            (output, network.board(id).unwrap().debug_summary())
        })
    };
    // Two ARP and two UDP frames pass before this answer.
    let answered = |delay: &Delay| {
        let mut network = network(["ping", "pong"], delay);
        let mut output = vec![];
        while !output.ends_with(b"pong 1") {
            network.run_for(Duration::from_micros(20)).unwrap();
            output.extend(network.take_uart_tx("ping", 0).unwrap());
            assert!(network.time() < Duration::from_millis(150));
        }
        network.time()
    };
    let fixed = Delay::default();
    let random = |seed| Delay {
        jitter: Duration::from_micros(500),
        seed,
        ..Delay::default()
    };
    let results = run(["ping", "pong"], &fixed, 1);
    let reordered = run(["pong", "ping"], &fixed, 1);
    assert_eq!(results, reordered, "the order of the boards");
    let sliced = run(["ping", "pong"], &fixed, 3);
    assert_eq!(results, sliced, "the length of a run");
    assert_eq!(
        run(["ping", "pong"], &random(1), 1),
        run(["pong", "ping"], &random(1), 1)
    );

    let first = answered(&fixed);
    let slow = Delay {
        latency: Duration::from_micros(1010),
        ..fixed
    };
    let added = answered(&slow) - first;
    assert!(
        added.abs_diff(Duration::from_millis(4)) < Duration::from_micros(100),
        "{added:?}"
    );
    let jitter = [1, 2].map(|seed| answered(&random(seed)) - first);
    assert!(
        jitter
            .iter()
            .all(|&time| time < Duration::from_micros(2100)),
        "{jitter:?}"
    );
    assert!(
        jitter[0].abs_diff(jitter[1]) > Duration::from_micros(50),
        "{jitter:?}"
    );

    let [(ping, _), (pong, _)] = &results;
    assert_eq!(
        ping,
        "ready\r\nlink up\r\narp 192.168.1.1 is 02:00:00:00:00:02\r\n\
         reply: pong 1\r\nreply: pong 2\r\nreply: pong 3\r\ndone\r\n"
    );
    assert_eq!(
        pong,
        "ready\r\nlink up\r\n\
         received: ping 1\r\nreceived: ping 2\r\nreceived: ping 3\r\n"
    );
}

#[test]
fn a_cable_needs_two_free_connectors() {
    let mut registry = BoardRegistry::new();
    registry.register("nucleo", mimop_nucleo_h743zi2::NucleoH743zi2::new);
    registry.register("pico", mimop_pico::Pico::new);
    let mut network = Network::new();
    for (id, board) in [("a", "nucleo"), ("b", "nucleo"), ("pico", "pico")] {
        network.add(id, registry.create(board).unwrap()).unwrap();
    }
    let in_use = "the Ethernet connector of a is already in use";
    for (boards, error) in [
        (&["a"][..], "a cable needs at least two boards"),
        (&["a", "pico"], "pico has no Ethernet connector"),
        (&["a", "a"], in_use),
        (&["a", "c"], "no board named \"c\""),
    ] {
        let result = network.connect_ethernet(boards, Delay::default());
        assert_eq!(result.unwrap_err().to_string(), error);
    }
    network
        .connect_ethernet(&["a", "b"], Delay::default())
        .unwrap();
    let result = network.connect_ethernet(&["a", "b"], Delay::default());
    assert_eq!(result.unwrap_err().to_string(), in_use);
}

/// Two Picos with every pin of `wires` connected to the other board.
fn picos(firmware: [&[u8]; 2], wires: &[[&str; 2]]) -> Network {
    let mut registry = BoardRegistry::new();
    registry.register("pico", mimop_pico::Pico::new);
    let mut network = Network::new();
    for (id, firmware) in ["a", "b"].into_iter().zip(firmware) {
        let mut emulator = registry.create("pico").unwrap();
        emulator.load_firmware(firmware).unwrap();
        network.add(id, emulator).unwrap();
    }
    for &[a, b] in wires {
        network.connect(&[("a", a), ("b", b)]).unwrap();
    }
    network
}

/// Runs the boards ahead of each other and in step, and compares everything they hold.
fn compare_with_steps(make: impl Fn() -> Network, runs: u32, label: &str) {
    let (mut ahead, mut steps) = (make(), make());
    steps.run_in_step();
    for run in 1..=runs {
        let time = Duration::from_nanos(37_000 * u64::from(run % 7) + 1);
        for network in [&mut ahead, &mut steps] {
            network.run_for(time).unwrap();
        }
        for id in ["a", "b"] {
            let [x, y] = [&ahead, &steps].map(|network| network.board(id).unwrap());
            assert_eq!(x.current_tick(), y.current_tick(), "{label}: {id} {run}");
            let [p, q] = [x, y].map(|board| board.save_state_with(StateCodec::Postcard).unwrap());
            assert!(
                p == q,
                "{label}: {id} differs in run {run}\n{}\n{}",
                x.debug_summary(),
                y.debug_summary()
            );
        }
        for id in ["a", "b"] {
            let [x, y] = [&mut ahead, &mut steps].map(|n| n.take_uart_tx(id, 0).unwrap());
            assert_eq!(x, y, "{label}: {id} {run}");
        }
    }
}

/// `variant` selects what else looks at the pins, see `link_mix.c`.
fn running_ahead_gives_the_result_of_running_in_step(variant: u32) {
    for seed in [[1, 77], [2024, 9]] {
        let build = |seed: u32| {
            let flags = [format!("-DVARIANT={variant}"), format!("-DSEED={seed}")];
            mimop_testkit::firmware::build_rp2040_c(
                "mimop/tests/firmware/link_mix.c",
                &flags.each_ref().map(String::as_str),
            )
        };
        let (Some(a), Some(b)) = (build(seed[0]), build(seed[1])) else {
            return;
        };
        let wires = [
            ["GP4", "GP5"],
            ["GP5", "GP4"],
            ["GP6", "GP7"],
            ["GP7", "GP6"],
        ];
        let wires = wires.into_iter().chain([["GP8", "GP9"], ["GP9", "GP8"]]);
        let wires: Vec<_> = wires.take(if variant == 2 { 6 } else { 4 }).collect();
        compare_with_steps(
            || picos([&a, &b], &wires),
            40,
            &format!("{variant} {seed:?}"),
        );
    }
}
#[test]
fn running_ahead_with_uart_and_gpio() {
    running_ahead_gives_the_result_of_running_in_step(0);
}
#[test]
fn running_ahead_with_gpio_interrupts() {
    running_ahead_gives_the_result_of_running_in_step(1);
}
#[test]
fn running_ahead_with_pwm_input() {
    running_ahead_gives_the_result_of_running_in_step(2);
}
#[test]
fn running_ahead_with_changing_baud_rates() {
    running_ahead_gives_the_result_of_running_in_step(3);
}
#[test]
fn running_ahead_with_watchdog_resets() {
    running_ahead_gives_the_result_of_running_in_step(4);
}
