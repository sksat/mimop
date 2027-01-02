use super::*;

fn begin(kind: &str, len: usize, epoch: u32) -> Value {
    json!({"type":"begin","id":7,"epoch":epoch,"kind":kind,"name":"demo","length":len})
}
fn end(epoch: u32) -> Value {
    json!({"type":"end","id":7,"epoch":epoch})
}

#[test]
fn transfer_belongs_to_one_controller_and_generation() {
    let mut n = Native::new("pico").unwrap();
    let mut a = n.join(1);
    let mut b = n.join(2);
    n.publish();
    for rx in [&mut a, &mut b] {
        assert!(
            matches!(rx.try_recv().unwrap().last(),Some(Message::Text(t)) if t.contains("connect_snapshot"))
        )
    }
    let start = begin("load_elf", 4, 1);
    assert!(n.command(2, &start).is_err());
    assert!(n.command(1, &begin("set_boot_rom", 1000000, 1)).is_err());
    n.command(1, &start).unwrap();
    assert!(n.command(1, &start).is_err());
    n.chunk(1, b"data");
    n.command(2, &json!({"type":"take_control","epoch":1}))
        .unwrap();
    assert!(n.upload.is_none());
    assert!(n.command(1, &end(1)).is_err());
    assert!(
        n.command(2, &json!({"type":"scenario_run","epoch":1}))
            .is_err()
    );
    n.command(2, &json!({"type":"init","board":"blue-pill","epoch":1}))
        .unwrap();
    assert!(n.command(2, &start).is_err());
    n.publish();
    for rx in [&mut a, &mut b] {
        assert!(
            matches!(rx.try_recv().unwrap().last(),Some(Message::Text(t)) if t.contains("connect_snapshot") && t.contains("blue-pill"))
        )
    }
    n.command(2, &begin("load_elf", 3, 2)).unwrap();
    drop(b);
    n.expire();
    assert!(n.upload.is_none());
}

#[test]
fn ordered_inputs_replay_and_snapshot_round_trip() {
    let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "uart_dual_echo")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("ARM compiler");
        return;
    };
    let mut n = Native::new("pico").unwrap();
    let _rx = n.join(1);
    n.command(1, &begin("load_elf", elf.len(), 1)).unwrap();
    for part in elf.chunks(LIMIT) {
        n.chunk(1, part)
    }
    assert!(!n.loaded);
    n.command(1, &end(1)).unwrap();
    assert!(n.command(1, &end(1)).is_err());
    n.command(1,&json!({"epoch":2,"type":"set_components","specs":["button,pin=GP2,name=Press,active=high"]})).unwrap();
    assert!(n.emu.config_json().contains("Press"));
    n.command(1, &json!({"epoch":3,"type":"run"})).unwrap();
    while n.emu.current_tick() < 200000 {
        n.slice();
    }
    n.command(1, &json!({"epoch":3,"type":"pause"})).unwrap();
    let mut log = vec![];
    for level in ["high", "low"] {
        let result=n.command(1,&json!({"epoch":3,"type":"board_input","action":{"kind":"gpio","pin":3,"level":level}})).unwrap();
        log.push(result["event"]["entry"].clone());
    }
    let uart = n
        .command(
            1,
            &json!({"epoch":3,"type":"push_uart_rx","port":0,"data":[81]}),
        )
        .unwrap();
    log.push(uart["event"]["entry"].clone());
    n.emu.run_slice(100_000);
    let tick_end = n.emu.current_tick();
    let saved = n.emu.save_state(false).unwrap();
    n.command(1, &json!({"epoch":3,"type":"reset"})).unwrap();
    for entry in log {
        let tick = entry["tick"].as_u64().unwrap();
        if tick > n.emu.current_tick() {
            n.emu.run_slice(tick - n.emu.current_tick());
        }
        if entry["action"]["kind"] == "uart" {
            n.command(1,&json!({"epoch":4,"type":"push_uart_rx","port":entry["action"]["port"],"data":entry["action"]["bytes"]})).unwrap();
            continue;
        }
        n.command(
            1,
            &json!({"epoch":4,"type":"board_input","action":entry["action"]}),
        )
        .unwrap();
    }
    n.emu.run_slice(tick_end - n.emu.current_tick());
    assert!(
        saved == n.emu.save_state(false).unwrap(),
        "replay changed saved bytes"
    );
    assert!(n.emu.drain_uart_tx(0).ends_with(b"Q"));
    assert_eq!(n.emu.snapshot_all_json(), {
        let mut restored = Emulator::new("pico").unwrap();
        restored.restore_state(&saved).unwrap();
        restored.snapshot_all_json()
    });
    n.command(1, &begin("restore_state", saved.len(), 4))
        .unwrap();
    for part in saved.chunks(LIMIT) {
        n.chunk(1, part)
    }
    n.command(1, &end(4)).unwrap();
    assert_eq!(n.epoch, 5);
    assert!(n.emu.host_gpio_drives_json().contains("low"));
}

#[test]
fn project_starts_paused_and_download_has_one_end() {
    let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "uart_dual_echo")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("ARM compiler");
        return;
    };
    let root = mimop_testkit::scratch::ScratchDir::new("serve-project");
    std::fs::write(
        root.join("mimop.toml"),
        include_str!("../../../../examples/press/mimop.toml"),
    )
    .unwrap();
    std::fs::write(root.join("press.elf"), elf).unwrap();
    std::fs::write(root.join("press.ts"), "").unwrap();
    let mut n = startup(Some(&root.join(".")), None).unwrap();
    assert!(!n.running && n.loaded);
    assert_eq!(n.name(), Some("press.elf"));
    assert!(n.emu.config_json().contains("Press"));
    let _rx = n.join(1);
    let packet = n.reply(
        1,
        &json!({"epoch":n.epoch,"id":5,"type":"save_state","compressed":false}),
    );
    assert!(matches!(packet.first(),Some(Message::Text(t)) if t.contains("begin")));
    assert!(matches!(packet.last(),Some(Message::Text(t)) if t.contains("end")));
    assert!(
        packet[1..packet.len() - 1]
            .iter()
            .all(|m| matches!(m,Message::Binary(b) if b.len()<=LIMIT))
    );
}

#[test]
fn usb_tail_for_late_reader() {
    let mut n = Native::new("pico").unwrap();
    let _slow = n.join(1);
    n.publish();
    n.streams[11] = vec![42; 3 * TAIL];
    n.publish();
    let mut late = n.join(2);
    n.publish();
    let p = late.try_recv().unwrap();
    assert!(matches!(&p[0],Message::Binary(b) if b[0]==11 && b.len()==TAIL+13));
    assert!(
        matches!(p.last(),Some(Message::Text(t)) if t.contains("connect_snapshot")&&t.contains("detached"))
    );
    assert_eq!(n.streams[11].len(), TAIL);
}

#[test]
fn usb_control_release() {
    for board in [
        "pico",
        "xiao-nrf52840",
        "nrf52840-dk",
        "nrf52840-dongle",
        "xiao-ch32x035",
    ] {
        let mut n = Native::new(board).unwrap();
        assert_eq!(n.state()["inputs"]["usb"], true);
        assert_eq!(n.state()["usb"]["cable"], false);
        n.loaded = true;
        let _first = n.join(1);
        let _second = n.join(2);
        for cmd in [
            json!({"type":"usb_cable","plugged":true,"epoch":1}),
            json!({"type":"usb_dtr","high":true,"epoch":1}),
            json!({"type":"usb_serial","data":[42],"epoch":1}),
        ] {
            let result = n.command(1, &cmd).unwrap();
            assert_eq!(result["event"]["entry"]["tick"], 0);
        }
        n.command(2, &json!({"type":"take_control","epoch":1}))
            .unwrap();
        assert_eq!(n.state()["usb"]["cable"], true);
        assert!(!n.dtr);
        assert!(
            n.emu
                .drain_usb_recording()
                .unwrap()
                .contains("\"dtr\":false")
        );
    }
}

#[test]
fn uno_restores_in_flight_host_access() {
    let mut n = Native::new("arduino-uno").unwrap();
    let _rx = n.join(1);
    let hex = b":02000000FFCF30\n:00000001FF\n";
    n.command(1, &begin("load_elf", hex.len(), 1)).unwrap();
    n.chunk(1, hex);
    n.command(1, &end(1)).unwrap();
    n.command(
        1,
        &json!({"epoch":2,"type":"set_components","specs":["24c02,sda=A4,scl=A5"]}),
    )
    .unwrap();
    let request = json!({"epoch":3,"type":"board_input","action":{"kind":"i2c","transfer":{"bus":0,"address":80,"write":[0,42],"hz":100000}}});
    n.command(1, &request).unwrap();
    n.emu.run_slice(4500);
    let saved = n.emu.save_state(false).unwrap();
    n.emu.restore_state(&saved).unwrap();
    n.emu.run_slice(160);
    let take = json!({"epoch":3,"type":"take_i2c_result"});
    assert_eq!(
        n.command(1, &take).unwrap()["acks"],
        json!([true, true, true])
    );
    n.command(1,&json!({"epoch":3,"type":"board_input","action":{"kind":"i2c","transfer":{"bus":0,"address":80,"write":[0],"read":1,"restart":true,"hz":100000}}})).unwrap();
    n.emu.run_slice(7000);
    assert_eq!(n.command(1, &take).unwrap()["bytes"], json!([42]));
}

#[test]
fn dormant_pin_accepts_workbench_input() {
    for board in ["pico", "pico2"] {
        let Some(elf) = mimop_testkit::firmware::build_sdk_fixture(
            env!("CARGO_MANIFEST_DIR"),
            board,
            "dormant_pin",
        ) else {
            return;
        };
        let mut n = Native::new(board).unwrap();
        let _rx = n.join(1);
        n.command(1, &begin("load_elf", elf.len(), 1)).unwrap();
        for part in elf.chunks(LIMIT) {
            n.chunk(1, part);
        }
        n.command(1, &end(1)).unwrap();
        n.emu.run_slice(3_000_000);
        assert!(!n.emu.is_halted());
        assert!(n.emu.halt_reason().unwrap().contains("external input"));
        n.command(
            1,
            &json!({
                "epoch":2, "type":"board_input",
                "action":{"kind":"gpio","pin":2,"level":"high"}
            }),
        )
        .unwrap();
        n.emu.run_slice(2_000_000);
        assert_eq!(n.emu.led_on(), Some(true));
        assert_eq!(n.emu.halt_reason(), None);
    }
}

#[test]
fn uno_sleep_accepts_workbench_input() {
    let mut n = Native::new("arduino-uno").unwrap();
    let _rx = n.join(1);
    // Pull up D2 and wait for a low INT0 in Power-down with SREG.I clear.
    let hex = b":1000000004E00BB901E00DBB05E003BF8895FFCF0D\n:00000001FF\n";
    n.command(1, &begin("load_elf", hex.len(), 1)).unwrap();
    n.chunk(1, hex);
    n.command(1, &end(1)).unwrap();
    n.emu.run_slice(50000);
    assert!(!n.emu.is_halted());
    assert!(n.emu.halt_reason().unwrap().contains("external input"));
    n.command(
        1,
        &json!({
            "epoch":2, "type":"board_input",
            "action":{"kind":"gpio","pin":17,"level":"low"}
        }),
    )
    .unwrap();
    n.emu.run_slice(50000);
    assert_eq!(n.emu.halt_reason(), None);
}

#[test]
fn nrf_server_echo() {
    let Some(elf) =
        mimop_testkit::firmware::build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-embassy", "echo")
    else {
        return;
    };
    let mut n = Native::new("xiao-nrf52840").unwrap();
    let _rx = n.join(1);
    n.command(1, &begin("load_elf", elf.len(), 1)).unwrap();
    for part in elf.chunks(LIMIT) {
        n.chunk(1, part)
    }
    n.command(1, &end(1)).unwrap();
    n.emu.run_slice(120000);
    n.command(
        1,
        &json!({"epoch":2,"type":"push_uart_rx","port":1,"data":[65,66,67]}),
    )
    .unwrap();
    n.emu.run_slice(50000);
    assert_eq!(n.emu.drain_uart_tx(1), b"ABC");
}

#[test]
fn nrf_adc_matches_browser_bridge() {
    let Some(elf) = mimop_testkit::firmware::build_nrf(
        env!("CARGO_MANIFEST_DIR"),
        "firmware-embassy",
        "analog",
    ) else {
        return;
    };
    let mut n = Native::new("nrf52840-dk").unwrap();
    let _rx = n.join(1);
    n.command(1, &begin("load_elf", elf.len(), 1)).unwrap();
    for part in elf.chunks(LIMIT) {
        n.chunk(1, part)
    }
    n.command(1, &end(1)).unwrap();
    let mut browser = Emulator::new("nrf52840-dk").unwrap();
    browser.load_elf(&elf).unwrap();
    browser.run_slice(64000);
    n.emu.run_slice(64000);
    browser.set_adc_millivolts(0, 1800).unwrap();
    n.command(1,&json!({"epoch":2,"type":"board_input","action":{"kind":"adc","channel":0,"millivolts":1800}})).unwrap();
    for ticks in [656000, 8192, 8192] {
        browser.run_slice(ticks);
        n.emu.run_slice(ticks);
        assert_eq!(browser.halt_reason(), None);
        assert_eq!(n.emu.gpio_snapshot_json(), browser.gpio_snapshot_json());
        assert!(n.emu.save_state(false).unwrap() == browser.save_state(false).unwrap());
    }
}

#[path = "../../../tests/support/arm.rs"]
mod arm;
#[path = "../../../tests/support/stm32_reserved.rs"]
mod stm32_reserved;

#[test]
fn stm32_reserved_registers_stop_server_and_browser_at_the_same_tick() {
    for (elf, reason) in stm32_reserved::firmware() {
        let mut server = Native::new("nucleo-f411re").unwrap();
        let _rx = server.join(1);
        server.command(1, &begin("load_elf", elf.len(), 1)).unwrap();
        server.chunk(1, &elf);
        server.command(1, &end(1)).unwrap();
        server.emu.run_slice(10);
        let mut browser = Emulator::new("nucleo-f411re").unwrap();
        browser.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        browser.load_elf(&elf).unwrap();
        browser.run_slice(10);
        assert!(browser.halt_reason().unwrap().contains(reason));
        assert_eq!(browser.lenient_mmio_warning_count(), 0);
        assert_eq!(server.emu.halt_reason(), browser.halt_reason());
        assert_eq!(server.emu.current_tick(), browser.current_tick());
    }
}

#[test]
fn scenario_runs_in_slices_on_the_connected_board() {
    let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "uart_dual_echo")
    else {
        return;
    };
    let mut n = Native::new("pico").unwrap();
    let _rx = n.join(1);
    n.emu.load_elf(&elf).unwrap();
    n.loaded = true;
    n.firmware = Some(("echo.elf".into(), elf));
    let request = json!({"epoch":1,"type":"scenario_run","seed":"1","source":"export default async function(s) { s.gpio(2).set(true); }"});
    n.command(1, &request).unwrap();
    assert!(n.scenario.is_some());
    for _ in 0..10 {
        if n.scenario.is_none() {
            break;
        }
        n.scenario_slice();
    }
    assert_eq!(n.outcome["passed"], true, "{}", n.outcome);
}

#[test]
fn file_board_in_native_and_library_sessions() {
    // ATmega328P §14.3.1, PB2 and PB3 on port B.
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../examples/custom-board/board.toml"
    );
    let n = startup(None, Some(path)).unwrap();
    let b = n.emu.scenario_board_ref();
    assert_eq!(b.pin_by_name("lamp"), Some(3));
    assert!(b.input_capabilities().buttons.contains(&"Key".into()));
    let session = crate::cli::Cli::new().emulator(path).unwrap();
    assert_eq!(session.board_name(), "status-board");
}

#[test]
fn builtins_resolve_declared_signals() {
    for id in crate::boards::BUILTINS {
        let path = format!("../board/{id}/board.toml");
        let d = mimop::definition::Definition::parse(
            &path,
            &std::fs::read_to_string(&path).unwrap(),
            crate::chips::CHIPS,
        )
        .unwrap();
        let emu = Emulator::new(id).unwrap();
        let board = emu.scenario_board_ref();
        assert_eq!(
            board.state_id(),
            d.identity.state_id.as_deref().unwrap_or(id)
        );
        let declared = board.signal_names();
        for signal in d.electrical.unwrap().signals {
            for name in std::iter::once(signal.label).chain(signal.aliases) {
                assert!(
                    declared.contains(&(name.as_str(), signal.gpio)),
                    "{id} {name}"
                );
                assert_eq!(board.pin_by_name(&name), Some(signal.gpio), "{id} {name}");
            }
        }
    }
}

#[test]
fn uf2_file_reaches_a_running_board_in_bootsel_mode() {
    use mimop_rp_common::usb::uf2;
    const PICO: u32 = 0xe48b_ff56;
    // Stack, reset vector and `b .`
    let mut page = [0xff; uf2::PAGE];
    page[..10].copy_from_slice(&[0, 0, 4, 0x20, 9, 0, 0, 0x10, 0xfe, 0xe7]);
    let program = uf2::write(PICO, &[(0x1000_0000, &page)]);
    let upload = |n: &mut Native, kind, file: &[u8]| {
        let epoch = n.epoch;
        n.command(1, &begin(kind, file.len(), epoch)).unwrap();
        n.chunk(1, file);
        n.command(1, &end(epoch))
    };
    let mut n = Native::new("pico").unwrap();
    let _rx = n.join(1);
    upload(&mut n, "load_elf", &program).unwrap();
    let epoch = n.epoch;
    n.command(1, &json!({"type":"run","epoch":epoch})).unwrap();
    n.slice();
    assert!(upload(&mut n, "copy_uf2", &program).is_err());
    for action in [
        json!({"kind":"button","name":"bootsel","pressed":true}),
        json!({"kind":"reset"}),
        json!({"kind":"button","name":"bootsel","pressed":false}),
    ] {
        n.command(
            1,
            &json!({"type":"board_input","epoch":epoch,"action":action}),
        )
        .unwrap();
    }
    n.slice();
    assert_eq!(n.emu.boot_drive(), Some("RPI-RP2"));
    let answer = upload(&mut n, "copy_uf2", &program).unwrap();
    assert_eq!(answer["event"]["type"], "uf2_copied");
    assert_eq!(answer["event"]["firmware"], "demo");
    n.slice();
    assert!(n.running);
    assert_eq!(n.emu.boot_drive(), None);
}
