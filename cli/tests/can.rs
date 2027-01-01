//! RM0390 §30.7.1, RM0351 §46. Filtered receive and interrupt-driven reply.
use mimop::{Board, can::*};
use mimop_nucleo_f446re::NucleoF446re;
use mimop_nucleo_l476rg::NucleoL476rg;
use mimop_testkit::firmware::{build_f446_hal, build_l476_hal};

#[test]
fn two_clock_domains_and_interrupt() {
    let Some(tx) = build_f446_hal(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let Some(rx) = build_l476_hal(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let mut a = NucleoF446re::new();
    a.load_elf(&tx.can).unwrap();
    let mut b = NucleoL476rg::new();
    b.load_elf(&rx.can).unwrap();
    let mut session = CanSession::default();
    session.add(Box::new(a), &[0]).unwrap();
    session.add(Box::new(b), &[0]).unwrap();
    session.bus.fault_next(Fault::Ack);
    let trace = session.run_until(10_000_000_000).unwrap();
    assert!(trace.iter().any(|e| e.kind == Kind::Error(Fault::Ack)));
    let frames: Vec<_> = trace
        .iter()
        .filter(|e| e.kind == Kind::Delivered)
        .map(|e| (e.frame.id, e.frame.data.clone()))
        .collect();
    assert_eq!(frames, [(0x123, vec![42]), (0x456, vec![42])], "{trace:?}");
}

fn run(board: &str, elf: &[u8], scenario: &str, args: &[&str]) -> (bool, String) {
    let dir = mimop_testkit::scratch::ScratchDir::new("can-scenario");
    std::fs::write(dir.join("fw.elf"), elf).unwrap();
    std::fs::write(dir.join("test.ts"), scenario).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_mimop"))
        .current_dir(dir.path())
        .args(["run", "fw.elf", "--board", board])
        .args(args)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stderr).into_owned();
    (output.status.success(), text)
}

#[test]
fn scenario_exchanges_can_fd_frames() {
    let board = concat!(env!("CARGO_MANIFEST_DIR"), "/../board/nucleo-h743zi2");
    let Some(firmware) = mimop_testkit::firmware::build_h743_embassy(board) else {
        return;
    };
    let scenario = r#"
import type { Scenario } from "mimop-scenario";

export default async function (s: Scenario<"nucleo-h743zi2">) {
  const can = s.can(0);
  can.acknowledge();
  await s.sleep("1ms");
  const frame = { id: 0x12345678, extended: true, fd: true, brs: true };
  // Without the button pressed, the board answers odd numbers.
  can.send({ ...frame, data: new Uint8Array(64).fill(1) });
  const reply = await s.wait(can.frame({ fd: true, brs: true }), { within: "5ms" });
  if (reply.dlc !== 15 || reply.data.length !== 64 || reply.data[63] !== 2 || reply.esi)
    throw Error(`unexpected reply ${JSON.stringify(reply)}`);
  can.send({ ...frame, data: new Uint8Array(9) });
}
"#;
    let (ok, text) = run(
        "nucleo-h743zi2",
        &firmware.can_fd,
        scenario,
        &["--scenario", "test.ts"],
    );
    assert!(
        !ok && text.contains("no CAN frame has 9 bytes of data"),
        "{text}"
    );
}

#[test]
fn scenario_answers_as_the_other_node() {
    let Some(firmware) = build_l476_hal(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let run = |elf: &[u8], scenario: &str, args: &[&str]| run("nucleo-l476rg", elf, scenario, args);
    let example = include_str!("../../examples/scenarios/nucleo_can_reply.ts");
    let scenario = ["--scenario", "test.ts"];
    let (ok, text) = run(&firmware.can, example, &scenario);
    assert!(ok, "{text}");

    // Without an acknowledgement the reply never succeeds.
    let silent = example.replace("can.acknowledge();", "");
    let (ok, text) = run(&firmware.can, &silent, &scenario);
    assert!(!ok && text.contains("can0 frame 0x456"), "{text}");

    let second = example.replace("s.can(0)", "s.can(1 as 0)");
    let (ok, text) = run(&firmware.can, &second, &scenario);
    assert!(
        !ok && text.contains("unsupported CAN controller 1"),
        "{text}"
    );
}
