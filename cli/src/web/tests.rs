use super::*;
use mimop::board::Board;
use mimop::record::{replay::InputSchedule, session::SessionOptions};

#[test]
fn reject_cross_origin_and_unbounded_input() {
    let host = "127.0.0.1:1234";
    assert!(allowed(host, host, Some("http://127.0.0.1:1234")));
    assert!(!allowed(host, "evil", Some("http://evil")));
    assert!(!allowed(host, host, Some("https://evil")));
    let secret = "a".repeat(64);
    assert!(auth(
        &secret,
        &json!({"type":"hello","token":secret}).to_string()
    ));
    assert!(!auth(
        &secret,
        &json!({"type":"hello","token":"b".repeat(64)}).to_string()
    ));
    assert!(parse(&" ".repeat(LIMIT + 1)).is_err());
    assert!(parse(&format!("{}0{}", "[".repeat(10), "]".repeat(10))).is_err());
}
#[test]
fn takeover_and_expiry_release_in_order() {
    let mut board = mimop_nucleo_f411re::NucleoF411re::new();
    let mut s = Session::new(SessionOptions::default());
    let mut hub = Hub::default();
    let _first = hub.join(1);
    let other = hub.join(2);
    let press = json!({"epoch":1,"type":"board_input","action":{"kind":"button","name":"B1","pressed":true}});
    assert!(hub.command(2, &press, &mut s, &mut board).is_err());
    hub.command(1, &press, &mut s, &mut board).unwrap();
    hub.command(
        2,
        &json!({"epoch":1,"type":"take_control"}),
        &mut s,
        &mut board,
    )
    .unwrap();
    hub.command(2, &press, &mut s, &mut board).unwrap();
    drop(other);
    let now = Instant::now();
    hub.expire(now, &mut s, &mut board).unwrap();
    assert_eq!(hub.owner, Some(2));
    hub.expire(now + Duration::from_secs(2), &mut s, &mut board)
        .unwrap();
    assert_eq!(hub.owner, None);
    assert_eq!(s.applied_log().events.len(), 4);
    for (i, e) in s.applied_log().events.iter().enumerate() {
        assert!(matches!(e.action,Action::Button{pressed,..} if pressed==(i%2==0)));
    }
}
#[test]
fn middle_join_and_slow_reader() {
    let mut cursor = Cursor::default();
    let a = cursor.cut(&[b"abc"], false);
    assert!(a.snapshot);
    assert_eq!(a.data[0], b"abc");
    let b = cursor.cut(&[b"abcde"], false);
    assert!(!b.snapshot);
    assert_eq!(b.data[0], b"de");
    assert!(cursor.cut(&[b"abcde"], false).data[0].is_empty());
    let tail = vec![7; TAIL + 6];
    let c = cursor.cut(&[&tail], false);
    assert!(c.snapshot && c.truncated[0]);
    assert_eq!(c.data[0].len(), TAIL);
}
#[test]
fn browser_replays_same_uart_and_pins() {
    let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "uart_dual_echo")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("ARM compiler");
        return;
    };
    let run = |events: Option<Vec<_>>| {
        let mut b = mimop_pico::Pico::new();
        b.load_elf(&elf).unwrap();
        let mut s = Session::new(SessionOptions::default());
        if let Some(events) = events {
            s.set_schedule(InputSchedule::new(vec![events], b.sys_clk_hz(), &|_| None).unwrap());
        } else {
            let mut hub = Hub::default();
            let _rx = hub.join(1);
            s.run_until(&mut b, 200000).unwrap();
            hub.command(
                1,
                &json!({"epoch":1,"type":"board_input","action":{"kind":"gpio","pin":3,"level":"high"}}),
                &mut s,
                &mut b,
            )
            .unwrap();
            hub.command(
                1,
                &json!({"epoch":1,"type":"push_uart_rx","port":0,"data":[81]}),
                &mut s,
                &mut b,
            )
            .unwrap();
        }
        s.run_until(&mut b, 400000).unwrap();
        (
            crate::web_json::snapshot_all_json(&b),
            s.finish(&mut b).unwrap(),
        )
    };
    let (state, a) = run(None);
    assert!(a.uart_tx[0].ends_with(b"Q"));
    let (again, b) = run(Some(a.applied.to_script().events));
    assert_eq!(state, again);
    assert_eq!(a.uart_tx, b.uart_tx);
}

fn web(rx: mpsc::Receiver<Request>) -> Web {
    Web {
        hub: Hub::default(),
        rx,
        meta: json!({"sessionId":"test","config":{},"live":{}}),
        target: Speed::Max,
        last: Instant::now(),
        tick: 0,
        shutdown: None,
    }
}
#[test]
fn queued_snapshot_is_consistent_and_backpressure_skips_only_display_states() {
    let mut web = web(mpsc::channel(1).1);
    let mut board = mimop_pico::Pico::new();
    let mut rx = web.hub.join(1);
    web.publish(&mut board, &[b"first"], None);
    web.publish(&mut board, &[b"first2"], None);
    let read = |packet: Packet, seq: u32, kind: &str, bytes: &[u8]| {
        let [
            axum::extract::ws::Message::Binary(data),
            axum::extract::ws::Message::Text(text),
        ] = packet.as_slice()
        else {
            panic!("missing terminal or state")
        };
        let v: Value = serde_json::from_str(text).unwrap();
        assert_eq!(v["sequence"], seq);
        assert_eq!(v["type"], kind);
        assert_eq!(data[5..9], seq.to_le_bytes());
        assert_eq!(&data[13..], bytes);
    };
    read(rx.try_recv().unwrap(), 1, "connect_snapshot", b"first");
    web.publish(&mut board, &[b"first23"], None);
    read(rx.try_recv().unwrap(), 2, "state", b"23");
    web.publish(&mut board, &[&vec![0; TAIL + 20]], None);
    read(
        rx.try_recv().unwrap(),
        3,
        "connect_snapshot",
        &vec![0; TAIL],
    );
}
#[test]
fn a_pruned_stream_stays_truncated_for_every_client() {
    let mut web = web(mpsc::channel(1).1);
    let mut board = mimop_pico::Pico::new();
    let mut first = web.hub.join(1);
    let mut rtt = vec![7; TAIL * 2 + 1];
    web.bound(0, &mut rtt);
    assert_eq!(rtt.len(), TAIL);
    let mut late = web.hub.join(2);
    let mut streams: [&[u8]; STREAMS] = [b""; STREAMS];
    streams[0] = b"uart";
    streams[RTT] = &rtt;
    web.publish(&mut board, &streams, None);
    for rx in [&mut first, &mut late] {
        let packet = rx.try_recv().unwrap();
        let axum::extract::ws::Message::Text(text) = packet.last().unwrap() else {
            panic!("missing state")
        };
        let v: Value = serde_json::from_str(text).unwrap();
        assert_eq!(v["truncated"][RTT], true);
        assert_eq!(v["truncated"][RTT + 1], false);
    }
}
#[test]
fn pruning_does_not_interrupt_a_client_that_keeps_up() {
    let mut cursor = Cursor::default();
    assert!(cursor.cut(&[b"uart", &[7; 100]], false).snapshot);
    cursor.pruned(1, 90);
    let next = cursor.cut(&[b"uart1", &[7; 12]], false);
    assert!(!next.snapshot);
    assert_eq!(next.data, [&b"1"[..], &[7; 2]]);
    cursor.pruned(1, 13);
    assert!(cursor.cut(&[b"uart1", b""], false).snapshot);
}
#[test]
fn a_project_brings_its_controls_and_positions() {
    use crate::cli::{Arguments as Cli, Commands};
    use clap::Parser;
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../examples/press");
    let Some(Commands::Run(mut args)) = Cli::try_parse_from(["mimop", "run", "--web", "x.elf"])
        .unwrap()
        .command
    else {
        unreachable!()
    };
    let text = std::fs::read_to_string(format!("{dir}/mimop.toml"))
        .unwrap()
        .replace("[scenario]", "position = { x = 9, y = -4 }\n[scenario]");
    let p = mimop::project::parse(&text, |_, f| Ok::<_, String>(f.to_owned())).unwrap();
    let b = p.single_board().unwrap();
    args.project_view = Some((p.name.clone(), p.arrangement(b)));
    args.component = b.components.iter().map(|(_, c)| c.clone()).collect();
    let board = mimop_pico::Pico::new();
    let v = metadata(&board, "id", "rp-pico", None, &args);
    let spec = "button,pin=GP2,name=Press";
    assert_eq!(v["config"]["controlPins"], json!({"GP2":2}));
    assert_eq!(v["project"]["name"], "Press a button on GP2");
    assert_eq!(v["project"]["at"][spec], json!({"x":9.0,"y":-4.0}));
}
#[test]
fn a_client_can_join_a_run_that_has_ended() {
    let (tx, rx) = mpsc::channel(4);
    let mut web = web(rx);
    let mut board = mimop_pico::Pico::new();
    let waiting = web.hub.join(1);
    let interrupt = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            web.finish(
                &mut board,
                &[],
                &Default::default(),
                &Default::default(),
                "timeout",
                &interrupt,
            )
        });
        std::thread::sleep(Duration::from_millis(60));
        let (reply, joined) = oneshot::channel();
        tx.blocking_send(Request::Join(2, reply)).unwrap();
        let mut late = joined.blocking_recv().unwrap();
        let packet = late.blocking_recv().unwrap();
        let axum::extract::ws::Message::Text(text) = packet.last().unwrap() else {
            panic!("missing state")
        };
        assert_eq!(
            serde_json::from_str::<Value>(text).unwrap()["end"],
            "timeout"
        );
        drop((waiting, late));
    });
}
#[test]
fn partial_uart_and_run_controls() {
    let mut s = Session::new(SessionOptions::default());
    let mut b = mimop_pico::Pico::new();
    let mut hub = Hub::default();
    let _peer = hub.join(1);
    let result = hub
        .command(
            1,
            &json!({"epoch":1,"type":"push_uart_rx","port":0,"data":vec![42;1024]}),
            &mut s,
            &mut b,
        )
        .unwrap();
    assert_eq!(result["total"], 1024);
    assert!(result["accepted"].as_u64().unwrap() < 1024);
    for cmd in ["pause", "run", "step"] {
        hub.command(1, &json!({"epoch":1,"type":cmd}), &mut s, &mut b)
            .unwrap();
        assert_eq!(hub.step, cmd == "step");
        assert_eq!(hub.paused, cmd != "run");
    }
    assert!(
        hub.command(1, &json!({"epoch":1,"type":"load_elf"}), &mut s, &mut b)
            .is_err()
    );
}

#[test]
fn web_defaults_and_conflicts() {
    use crate::cli::{Arguments as Cli, Commands};
    use clap::Parser;
    let Some(Commands::Run(args)) = Cli::try_parse_from(["mimop", "run", "--web", "fw.elf"])
        .unwrap()
        .command
    else {
        unreachable!()
    };
    assert_eq!(args.web.unwrap().to_string(), "127.0.0.1:0");
    for flag in ["--gdb", "--bmp"] {
        let error = Cli::try_parse_from(["mimop", "run", "fw.elf", "--web", flag, "1234"])
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("--web") && error.contains(flag), "{error}");
    }
}

#[test]
fn fixed_run_rejects_stale_or_missing_epoch() {
    let mut b = mimop_pico::Pico::new();
    let mut s = Session::new(SessionOptions::default());
    let mut hub = Hub::default();
    let _rx = hub.join(1);
    for epoch in [Value::Null, json!(2)] {
        assert!(
            hub.command(1, &json!({"type":"pause","epoch":epoch}), &mut s, &mut b)
                .is_err()
        );
        assert!(!hub.paused);
    }
    assert_eq!(capabilities(false)["firmware"], false);
    assert_eq!(capabilities(true)["scenarios"], false);
}

#[test]
fn usb_session_replay_and_restore() {
    use mimop::record::input::UsbInput::*;
    use mimop::state::SaveState;
    for elf in [
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../soc/rp2040/tests/firmware-embassy/target/thumbv6m-none-eabi/release/usb_serial"
        ))
        .ok(),
        mimop_testkit::firmware::build_rp2040_usb(env!("CARGO_MANIFEST_DIR")).map(|f| f.dual_ports),
    ]
    .into_iter()
    .flatten()
    {
        let mut b = mimop_pico::Pico::new();
        b.load_elf(&elf).unwrap();
        let mut s = Session::new(Default::default());
        for input in [Cable(true), Dtr(true), Serial(b"abc".to_vec())] {
            s.push_host_input(&mut b, Action::Usb(input)).unwrap();
        }
        let saved = b.save_state().unwrap();
        s.run_until(&mut b, 55_000_000).unwrap();
        for input in [Cable(false), Cable(true), Serial(b"xyz".to_vec())] {
            s.push_host_input(&mut b, Action::Usb(input)).unwrap();
        }
        s.run_until(&mut b, 110_000_000).unwrap();
        let report = s.finish(&mut b).unwrap();
        assert_eq!(report.usb_tx, b"abcxyz");
        for restored in [false, true] {
            let mut other = mimop_pico::Pico::new();
            other.load_elf(&elf).unwrap();
            let mut replay = Session::new(Default::default());
            let mut events = report.applied.events.clone();
            if restored {
                other.restore_state(&saved).unwrap();
                replay.resume_usb(&mut other);
                events.drain(..3);
            }
            replay.set_schedule(
                InputSchedule::new(vec![events.clone()], other.sys_clk_hz(), &|_| None).unwrap(),
            );
            replay.run_until(&mut other, 110_000_000).unwrap();
            let r = replay.finish(&mut other).unwrap();
            assert_eq!(r.applied.events, events);
            assert_eq!(r.usb_tx, report.usb_tx);
        }
    }
}
#[test]
fn usb_control_and_refusal() {
    use mimop::record::input::UsbInput;
    let mut b = mimop_pico::Pico::new();
    let mut s = Session::new(Default::default());
    let mut h = Hub::default();
    let _a = h.join(1);
    let _b = h.join(2);
    let plug = json!({"epoch":1,"type":"usb_cable","plugged":true});
    assert!(
        h.command(
            1,
            &plug,
            &mut s,
            &mut mimop_nucleo_f411re::NucleoF411re::new()
        )
        .unwrap_err()
        .contains("USB")
    );
    h.command(1, &plug, &mut s, &mut b).unwrap();
    h.command(
        1,
        &json!({"epoch":1,"type":"usb_dtr","high":true}),
        &mut s,
        &mut b,
    )
    .unwrap();
    h.command(2, &json!({"epoch":1,"type":"take_control"}), &mut s, &mut b)
        .unwrap();
    assert_eq!(
        s.applied_log().events[2].action,
        Action::Usb(UsbInput::Dtr(false))
    );
    assert!(b.usb_attached());
}

#[test]
fn usb_stream_and_backpressure() {
    let mut b = mimop_pico::Pico::new();
    let mut s = Session::new(Default::default());
    let mut w = web(mpsc::channel(1).1);
    let _slow = w.hub.join(1);
    let serial = json!({"type":"usb_serial","epoch":1,"data":vec![42;4096]});
    let a = w.hub.command(1, &serial, &mut s, &mut b).unwrap();
    assert_eq!(a["accepted"], 4096);
    let a = w.hub.command(1, &serial, &mut s, &mut b).unwrap();
    assert_eq!(a["accepted"], 0);
    assert_eq!(a["queued"], true);
    assert!(w.hub.command(1, &serial, &mut s, &mut b).is_err());
    assert_eq!(s.applied_log().events.len(), 1);
    let data = vec![33; TAIL + 1];
    let mut streams: [&[u8]; STREAMS] = [&[]; STREAMS];
    streams[USB] = &data;
    w.publish(&mut b, &streams, None);
    let mut late = w.hub.join(2);
    w.publish(&mut b, &streams, None);
    let packet = late.try_recv().unwrap();
    assert!(
        matches!(&packet[0],axum::extract::ws::Message::Binary(b) if b[0]==11 && b.len()==13+TAIL)
    );
    let axum::extract::ws::Message::Text(t) = packet.last().unwrap() else {
        panic!()
    };
    let v: Value = serde_json::from_str(t).unwrap();
    assert_eq!(v["usb"]["cable"], false);
    assert_eq!(v["inputs"]["usb"], true);
    assert_eq!(v["truncated"][11], true);
}

#[test]
fn usb_host_backpressure_is_enforced_by_session() {
    use mimop::record::input::UsbInput;
    let mut s = Session::new(Default::default());
    let mut b = mimop_pico::Pico::new();
    let data = Action::Usb(UsbInput::Serial(vec![1; 4096]));
    s.push_host_input(&mut b, data.clone()).unwrap();
    s.push_host_input(&mut b, data.clone()).unwrap();
    assert!(s.push_host_input(&mut b, data).is_err());
    assert_eq!(s.applied_log().events.len(), 1);
    assert_eq!(mimop::usb::UsbHost::send_capacity(&b), 0);
}

#[test]
fn usb_script_bytes_cannot_overtake_a_retry() {
    use mimop::record::input::{At, InputEvent};
    let mut s = Session::new(Default::default());
    let mut b = mimop_pico::Pico::new();
    let inputs = [vec![1; 4097], vec![2], vec![3]]
        .into_iter()
        .map(|bytes| InputEvent {
            at: At::Tick(0),
            action: Action::Usb(UsbInput::Serial(bytes)),
        })
        .collect();
    s.set_schedule(InputSchedule::new(vec![inputs], b.sys_clk_hz(), &|_| None).unwrap());
    s.apply_due_now(&mut b).unwrap();
    assert_eq!(s.applied_log().events.len(), 1);
    // A fresh host makes room at the next deadline without requiring firmware.
    let mut fresh = mimop_pico::Pico::new();
    fresh.soc_mut().current_tick = mimop::time::Tick(125_000);
    s.apply_due_now(&mut fresh).unwrap();
    let order: Vec<_> = s
        .applied_log()
        .entries
        .iter()
        .map(|e| e.delivered[0].0)
        .collect();
    assert_eq!(order, [1, 1, 2, 3]);
}

#[test]
fn uno_host_transfer_is_recorded() {
    let mut b = mimop_arduino_uno::ArduinoUno::new();
    b.soc_mut().load_flash(0, &0xcfffu16.to_le_bytes());
    let mut s = Session::new(SessionOptions::default());
    let mut hub = Hub::default();
    let _peer = hub.join(1);
    let input = json!({"epoch":1,"type":"board_input","action":{"kind":"i2c","transfer":{"bus":0,"address":0,"write":[7],"hz":100000}}});
    hub.command(1, &input, &mut s, &mut b).unwrap();
    assert!(matches!(s.applied_log().events[0].action, Action::I2c(_)));
    b.run_until(mimop::time::Tick(1760));
    assert_eq!(
        hub.command(
            1,
            &json!({"epoch":1,"type":"take_i2c_result"}),
            &mut s,
            &mut b
        )
        .unwrap(),
        json!({"bus":0,"acks":[false],"bytes":[]})
    );
}

#[test]
fn xiao_ch32_adc_inputs() {
    let b = mimop_xiao_ch32x035::XiaoCh32x035::new();
    let adc = |channel: u8| {
        action(
            &json!({"kind":"adc","channel":channel,"millivolts":3800}),
            &b,
        )
    };
    assert!(matches!(
        adc(10),
        Ok(Action::Adc {
            channel: 10,
            volts: 3.8
        })
    ));
    assert!(adc(15).is_err());
}
