use super::*;
use serde_json::json;

#[test]
fn pins() {
    for key in ["fprime_sha", "zephyr_sha"] {
        let sha = pin(SCRIPT, key, "=").unwrap();
        assert_eq!(sha.len(), 40);
        assert!(sha.bytes().all(|b| b.is_ascii_hexdigit()));
    }
    for key in ["fprime-tools", "fprime-fpp"] {
        assert!(pin(REQUIREMENTS, key, "==").is_ok());
    }
    assert!(pin("# foo=bar\nfoobar=x", "foo", "=").is_err());
}

#[test]
fn python_pins_ignore_comments_and_includes() {
    let source = "# ignored==1\n-r zephyr-requirements.txt\n\nJinja2==3.1.6\nrpds-py==2026.12.2\n";
    assert_eq!(
        python_pins(source).collect::<Vec<_>>(),
        [("Jinja2", "3.1.6"), ("rpds-py", "2026.12.2")]
    );
}

#[test]
fn framing() {
    assert_eq!(crc32fast::hash(b"123456789"), 0xcbf43926);
    let frame = wire::encode(b"abc");
    assert_eq!(&frame[11..], &0x688ee8cc_u32.to_be_bytes());
    for n in 0..=frame.len() {
        let bytes = [&frame[..], &frame[..n]].concat();
        let capture = wire::decode(&bytes).unwrap();
        assert_eq!(capture.frames.len(), 1 + usize::from(n == frame.len()));
        assert_eq!(capture.frames[0].payload, b"abc");
        assert_eq!(capture.frames[0].end, 15);
        assert_eq!(
            capture.tail,
            if n == frame.len() {
                &[][..]
            } else {
                &frame[..n]
            }
        );
    }
    for bad in [&b"x"[..], &[0xde, 1], &[0xde, 0xad, 0xbe, 0xef, 255]] {
        let err = wire::decode(&[&frame[..], bad].concat()).unwrap_err();
        assert!(err.contains("15"), "{err}");
    }
    let mut bad = frame;
    bad[8] ^= 1;
    for n in 12..=15 {
        assert!(wire::decode(&bad[..n]).unwrap_err().contains("CRC"));
    }
}

fn fixture() -> Dictionary {
    let byte = json!({"kind": "integer", "size": 8, "signed": false});
    let params = json!([
        {"type": {"kind": "integer", "signed": true, "size": 16}},
        {"type": {"kind": "float", "size": 32}},
        {"type": {"kind": "float", "size": 64}},
        {"type": {"kind": "bool"}},
        {"type": {"kind": "string", "size": 3}},
        {"type": {"kind": "qualifiedIdentifier", "name": "Mode"}},
        {"type": {"kind": "qualifiedIdentifier", "name": "Pair"}}
    ]);
    let dictionary = json!({
        "commands": [{"name": "set", "opcode": 7, "formalParams": params}],
        "events": [{"name": "result", "id": 7, "severity": "ACTIVITY_HI", "formalParams": params}],
        "telemetryChannels": [
            {"name": "count", "id": 3, "type": byte},
            {"name": "flag", "id": 4, "type": {"kind": "bool"}}
        ],
        "typeDefinitions": [
            {"kind": "alias", "qualifiedName": "FwSizeStoreType",
             "type": {"kind": "integer", "size": 64, "signed": false}},
            {"kind": "alias", "qualifiedName": "FwOpcodeType", "type": byte},
            {"kind": "alias", "qualifiedName": "FwEventIdType", "type": byte},
            {"kind": "alias", "qualifiedName": "FwChanIdType", "type": byte},
            {"kind": "enum", "qualifiedName": "Mode", "representationType": byte,
             "enumeratedConstants": [{"name": "ON", "value": 2}]},
            {"kind": "array", "qualifiedName": "Bytes", "size": 2, "elementType": byte},
            {"kind": "struct", "qualifiedName": "Pair", "members": {
                "z": {"index": 0, "type": byte},
                "a": {"index": 1, "type": {"kind": "qualifiedIdentifier", "name": "Bytes"}}
            }}
        ]
    });
    Dictionary::parse(&dictionary.to_string()).unwrap()
}

const TIME: [u8; 11] = [0, 1, 2, 0, 0, 0, 3, 0, 0, 0, 4];

#[test]
fn arguments() {
    let d = fixture();
    let manifest: Value =
        toml::from_str(r#"args = [-2, 2.5, 1.0, true, "abc", "ON", { a = [4, 5], z = 3 }]"#)
            .unwrap();
    let args = manifest["args"].as_array().unwrap();
    let cmd = d.encode_command("set", args).unwrap();
    assert_eq!(
        cmd,
        [
            0, 0, 7, 255, 254, 64, 32, 0, 0, 63, 240, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0,
            3, 97, 98, 99, 2, 3, 4, 5
        ]
    );
    let mut log = [&[0, 2, 7][..], &TIME, &cmd[3..]].concat();
    let Downlink::Event(e) = d.decode(&log).unwrap() else {
        panic!()
    };
    assert_eq!(e.name, "result");
    assert_eq!(e.severity, "ACTIVITY_HI");
    assert_eq!(&e.args, args);
    assert_eq!(
        e.time,
        Time {
            base: 1,
            context: 2,
            seconds: 3,
            microseconds: 4
        }
    );
    for i in 0..log.len() {
        assert!(d.decode(&log[..i]).is_err());
    }
    log.push(0);
    assert!(d.decode(&log).is_err());
    log.pop();
    let boolean = 3 + TIME.len() + 2 + 4 + 8;
    let length_low_byte = boolean + 8;
    log[length_low_byte] = 4;
    assert!(d.decode(&log).is_err());
    log[length_low_byte] = 3;
    log[boolean] = 1;
    assert!(d.decode(&log).is_err());
    assert!(d.encode_command("set", &[]).is_err());
    for (i, value) in [
        (0, json!(-32769)),
        (0, json!(32768)),
        (3, json!(1)),
        (4, json!("abcd")),
        (5, json!("OFF")),
        (6, json!({"z":256,"a":[0,1]})),
        (6, json!({"z":1,"a":[0]})),
    ] {
        let mut invalid = args.clone();
        invalid[i] = value;
        assert!(d.encode_command("set", &invalid).is_err());
    }
}

#[test]
fn packed_telemetry() {
    let d = fixture();
    let mut packet = [&[0, 1, 3][..], &TIME, &[12, 4], &TIME, &[0]].concat();
    let Downlink::Telemetry(samples) = d.decode(&packet).unwrap() else {
        panic!()
    };
    assert_eq!(samples.len(), 2);
    assert_eq!(samples[0].name, "count");
    assert_eq!(samples[0].value, 12);
    assert_eq!(samples[1].value, false);
    assert_eq!(samples[1].time.seconds, 3);
    packet.push(3);
    assert!(d.decode(&packet).is_err());
    for bad in [&[0, 1][..], &[0, 1, 9], &[0, 2, 9], &[0, 3]] {
        assert!(d.decode(bad).is_err());
    }
}
