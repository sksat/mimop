#[path = "../../scenario/tests/common/mod.rs"]
mod common;
#[path = "../../scenario/tests/common/fake.rs"]
mod fake;
use fake::Fake;
use mimop_scenario::{RunConfig, report::ScenarioOutcome};
use mimop_scenario_ts::ts::run_ts;

const CONFIG: RunConfig = RunConfig {
    seed: 1,
    limit_ticks: Some(20),
};

fn run(body: &str) -> ScenarioOutcome {
    run_ts(
        &mut Fake::default(),
        CONFIG,
        &format!("export default async function(s) {{\n{body}\n}}"),
        "net.ts",
    )
    .unwrap()
}

// README Ethernet example, with the UDP checksum filled in.
const UDP: &[u8] = &[
    2, 0, 0, 0, 0, 1, 2, 0, 0, 0, 0, 2, 8, 0, 0x45, 0, 0, 34, 0, 0, 0, 0, 64, 17, 0xf7, 0x77, 192,
    168, 1, 1, 192, 168, 1, 2, 0x12, 0x34, 0, 7, 0, 14, 0x26, 0x67, 104, 101, 108, 108, 111, 10,
];

#[test]
fn firmware_frames_and_reply() {
    let mut board = Fake {
        next_frames: vec![UDP.to_vec()],
        ..Default::default()
    };
    let out = run_ts(&mut board, CONFIG, r#"export default async function(s) {
        const e = s.ethernet;
        try { e.frame({dest:0}); throw Error('accepted typo'); }
        catch (err) { if (!(err instanceof TypeError)) throw err; }
        e.plug(); e.plug();
        const first = e.frame({dst:'02:00:00:00:00:01', src:'02:00:00:00:00:02', type:2048,
            udp:{srcPort:4660,dstPort:7},bytes:[{at:42,data:new Uint8Array([104,101])}]});
        const next = e.frame({type:0x0404});
        const count = s.count(e.frame());
        for (const m of [{udp:{dstPort:8}}, {udp:{srcPort:7}}, {dst:'02:00:00:00:00:02'},
            {src:'02:00:00:00:00:01'}, {bytes:[{at:42,data:[0]}]}]) s.monitor.never(e.frame(m));
        s.monitor.implies(first,next,s.us(2));
        const ev = await s.wait(first);
        if (ev.kind !== 'frame' || !(ev.data instanceof Uint8Array) || ev.data[42] !== 104) throw Error('data');
        e.send(ev.data);
        await s.wait(next,{from:ev,within:s.us(2)});
        count.expect(2);
        e.unplug();
    }"#, "net.ts").unwrap();
    assert!(out.passed, "{out}");
    assert_eq!(board.sent, [2]);
    assert!(!board.plugged);
}

#[test]
fn validation_sites() {
    for (call, msg) in [
        ("frame(null)", "object"),
        ("frame({udp:[]})", "object"),
        ("frame({bytes:1})", "array"),
        ("frame({bytes:[{offset:1}]})", "offset"),
        ("send('text')", "byte array"),
        ("send([1.5])", "byte"),
        ("frame({dest:'x'})", "dest"),
        ("frame({udp:{port:1}})", "port"),
        ("frame({src:'1:2:3:4:5:6'})", "MAC"),
        ("frame({dst:'gg:00:00:00:00:00'})", "MAC"),
        ("frame({type:65536})", "type"),
        ("frame({type:1.2})", "type"),
        ("frame({udp:{srcPort:-1}})", "srcPort"),
        ("frame({udp:{dstPort:65536}})", "dstPort"),
        ("frame({bytes:[{at:-1,data:[]}]})", "offset"),
        ("frame({bytes:[{at:1.5,data:[]}]})", "offset"),
        ("frame({bytes:[{at:0,data:[256]}]})", "byte"),
        ("send([-1])", "byte"),
        ("send(new Uint8Array(13))", "14"),
        ("send(new Uint8Array(1519))", "1518"),
        ("send(new Uint8Array(14))", "unplugged"),
    ] {
        let f = run(&format!("s.ethernet.{call}")).failure.unwrap();
        assert!(f.message.contains(msg), "{call}: {f:?}");
        assert_eq!(f.site.unwrap().line, 2, "{call}");
    }
}

#[test]
fn unsupported_methods() {
    for call in ["plug()", "unplug()", "frame()", "send([])"] {
        let out = run_ts(
            &mut common::pico(),
            CONFIG,
            &format!("export default s => s.ethernet.{call}"),
            "net.ts",
        )
        .unwrap();
        assert!(
            out.failure
                .unwrap()
                .message
                .contains("unsupported Ethernet")
        );
    }
}

#[test]
fn packets() {
    let body = r#"export default function(s) {
        const n = s.net;
        function check(ok, msg) { if (!ok) throw Error(msg); }
        function rejects(fn) { try { fn(); } catch { return; } throw Error('accepted '+fn); }
        const src = {mac:'02:00:00:00:00:02',ip:'192.168.1.1',port:4660};
        const dst = {mac:'02:00:00:00:00:01',ip:'192.168.1.2',port:7};
        const arp = n.arp({op:'request',sender:src,target:{ip:dst.ip}});
        check(String(arp) === String([255,255,255,255,255,255,2,0,0,0,0,2,8,6,0,1,8,0,6,4,0,1,
            2,0,0,0,0,2,192,168,1,1,0,0,0,0,0,0,192,168,1,2]), 'ARP request');
        const reply = n.parse(n.arp({op:'reply',sender:dst,target:src}));
        check(reply.dst === src.mac && reply.arp.op === 2 && reply.arp.sender.ip === dst.ip && reply.arp.target.mac === src.mac,'reply');
        rejects(()=>n.arp({op:'reply',sender:dst,target:{ip:src.ip}}));
        for (const ip of ['1.2.3','256.0.0.1','1.2.3.4x']) rejects(()=>n.udp({src:{...src,ip},dst,payload:''}));
        const udp = payload => n.udp({src,dst,payload});
        const u = udp('hello\n');
        check(u instanceof Uint8Array && String(u) === String(REFERENCE), 'UDP');
        check(udp('hello')[41] === 0x73 && udp('hello')[40] === 0x26,'odd checksum');
        check(n.parse(udp([0x6a,0x4b])).ipv4.payload.slice(6,8).join() === '255,255','zero checksum');
        check(n.text(n.parse(udp('é水🌊')).udp.payload) === 'é水🌊','UTF-8');
        rejects(()=>n.text([255]));
        const odd = new Uint8Array(1);
        odd[Symbol.iterator] = function*() { yield 256; };
        rejects(()=>udp(odd));
        for (const packet of [arp,u]) for (let i=0;i<packet.length;i++) rejects(()=>n.parse(packet.slice(0,i)));
        const padded = [...u,...new Uint8Array(12)];
        padded[40] = padded[41] = 0;
        const p = n.parse(padded);
        check(p.payload.length === 34 && p.ipv4.payload.length === 14 && p.udp.srcPort === 4660 &&
            p.udp.dstPort === 7 && n.text(p.udp.payload) === 'hello\n','padding');
        for (const at of [24,42]) {
            const bad = u.slice(); bad[at] ^= 1;
            rejects(()=>n.parse(bad));
            n.parse(bad,{verify:false});
        }
        for (const [at,v] of [[14,68],[14,79],[17,19],[17,35],[17,27],[39,7],[39,15]]) {
            const bad = u.slice(); bad[at]=v;
            rejects(()=>n.parse(bad,{verify:false}));
        }
        const opt = [...u]; opt.splice(34,0,1,1,0,0); opt[14]++; opt[17]+=4;
        opt[24]=0xf5; opt[25]=0x72;
        check(n.text(n.parse(opt).udp.payload)==='hello\n','options');
        for (const at of [20,21]) {
            const frag = u.slice(); frag[at] = at===20 ? 32 : 1;
            const parsed = n.parse(frag,{verify:false});
            check(parsed.ipv4 && !parsed.udp,'fragment');
        }
        check(!n.parse(new Uint8Array(14)).ipv4,'other');
    }"#.replace("REFERENCE",&format!("{UDP:?}"));
    let out = run_ts(&mut common::pico(), CONFIG, &body, "net.ts").unwrap();
    assert!(out.passed, "{out}");
}

#[test]
fn frame_monitors_reject_violations() {
    for monitor in [
        "never(e.frame())",
        "implies(e.frame(),e.frame({type:0}),s.us(1))",
    ] {
        let out = run(&format!(
            "const e = s.ethernet; e.plug(); s.monitor.{monitor}; await s.sleep(s.us(8));"
        ));
        assert_eq!(
            out.failure.unwrap().kind,
            mimop_scenario::report::FailureKind::MonitorViolation
        );
    }
}

#[test]
fn cable_log_includes_initial_and_final_sends() {
    use mimop_record::session::{FrameSource, Session};
    use mimop_scenario::runner::Progress;
    use mimop_scenario_ts::ts::{TsRun, compile};
    let mut b = Fake::default();
    let script = compile(
        r#"export default async function(s){
        const e = s.ethernet;
        e.plug();
        e.send(new Uint8Array(14));
        const f = await s.wait(e.frame());
        e.send(f.data);
    }"#,
        "net.ts",
    )
    .unwrap();
    let mut run = TsRun::start(
        &mut b,
        Session::new(Default::default()),
        CONFIG,
        script,
        |_, _| Ok(()),
    );
    run.keep_cable_frames();
    assert!(matches!(run.resume(&mut b, 0), Progress::Running));
    assert_eq!(run.take_cable_frames()[0].source, FrameSource::Host);
    assert!(run.take_cable_frames().is_empty());
    assert!(matches!(run.resume(&mut b,20),Progress::Done(out) if out.passed));
    let frames = run.take_cable_frames();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].source, FrameSource::Firmware);
    assert_eq!(frames[1].source, FrameSource::Host);
    assert_eq!(frames[0].data, frames[1].data);
    assert!(run.take_cable_frames().is_empty());
}

#[test]
fn two_frames_in_one_boundary() {
    let mut board = Fake {
        next_frames: vec![vec![1; 60], vec![2; 60]],
        ..Default::default()
    };
    let out = run_ts(
        &mut board,
        CONFIG,
        r#"export default async function(s) {
        s.ethernet.plug();
        const frame = s.ethernet.frame();
        const count = s.count(frame);
        const first = await s.wait(frame);
        if (first.data[0] !== 1) throw Error("wrong frame");
        count.expect(2);
        throw Error("inspect history");
    }"#,
        "net.ts",
    )
    .unwrap();
    let failure = out.failure.unwrap();
    assert!(failure.message.contains("inspect history"), "{failure:?}");
    let [first, second] = failure.recent_frames.as_slice() else {
        panic!("{failure:?}");
    };
    assert_eq!((first.tick, second.tick), (2, 2));
    assert_eq!(first.head, "01".repeat(60));
    assert_eq!(second.head, "02".repeat(60));
}

#[test]
fn wait_ignores_frame_during_sleep() {
    let out = run(r#"
        s.ethernet.plug();
        await s.sleep(s.us(2));
        await s.wait(s.ethernet.frame({type:0x0202}), {within:s.us(4)});
    "#);
    let failure = out.failure.unwrap();
    assert_eq!(
        failure.kind,
        mimop_scenario::report::FailureKind::WaitTimeout
    );
    assert_eq!(failure.recent_frames[0].tick, 2);
    assert_eq!(failure.recent_frames[0].head, "02".repeat(64));
}

#[test]
fn unplug_in_flight() {
    let sends = r#"
        const e = s.ethernet;
        e.plug();
        await s.wait(e.frame());
        e.send(new Uint8Array(60));
        e.send(new Uint8Array(60));
    "#;
    let out = run(sends);
    assert!(out.passed && out.warnings.is_empty(), "{out}");
    let out = run(&format!("{sends} e.unplug();"));
    assert!(out.passed, "{out}");
    assert_eq!(out.warnings.len(), 1);
    assert!(
        out.warnings[0]
            .starts_with("2 Ethernet frame(s) sent by the host did not reach the firmware")
    );
}
