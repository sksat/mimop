use mimop::project::parse;

const BASE: &str =
    "format_version=1\nname='demo'\n[[boards]]\nid='main'\ntype='pico'\nfirmware='fw.elf'\n";
const COMPONENT: &str = "[[components]]\nid='key'\ntype='button'\nname='Key'\npins={pin='GP2'}\n";

const OTHER: &str = "[[boards]]\nid='two'\ntype='arduino-uno'\nfirmware='b'\n";

#[test]
fn boards_and_wires() {
    let text = format!(
        "{BASE}{OTHER}{COMPONENT}board='two'\n{}board='main'
[[wires]]
connect=['main.GP0','two.P0.13']
[[wires]]
connect=['main.GP1','two.D2','main.GP2']",
        COMPONENT.replace("'key'", "'key2'")
    );
    let p = parse::<_, String>(&text, |_, path| Ok(path.to_owned())).unwrap();
    let boards: Vec<_> = p
        .boards
        .iter()
        .map(|b| {
            (
                b.config.id.as_str(),
                b.firmware.as_str(),
                b.components[0].0.as_str(),
            )
        })
        .collect();
    assert_eq!(boards, [("main", "fw.elf", "key2"), ("two", "b", "key")]);
    let end = |board: &str, pin: &str| (board.to_owned(), pin.to_owned());
    assert_eq!(
        p.wires,
        [
            vec![end("main", "GP0"), end("two", "P0.13")],
            vec![end("main", "GP1"), end("two", "D2"), end("main", "GP2")],
        ]
    );
    let error = p.single_board().unwrap_err().to_string();
    assert!(error.contains("2 boards"), "{error}");
}

#[test]
fn ethernet_cables() {
    use std::time::Duration;
    let cable = |keys: &str| {
        let text = format!("{BASE}{OTHER}[[cables]]\nethernet=['main','two']\n{keys}");
        parse::<_, String>(&text, |_, _| Ok(())).map_err(|e| e.to_string())
    };
    let project = cable("").unwrap();
    assert!(project.is_network());
    let (boards, delay) = &project.ethernet[0];
    assert_eq!(boards, &["main", "two"]);
    assert_eq!(delay, &mimop::network::Delay::default());
    let project = cable("latency='2us'\njitter='1.5ms'\nseed=7").unwrap();
    let delay = &project.ethernet[0].1;
    assert_eq!(delay.latency, Duration::from_micros(2));
    assert_eq!(delay.jitter, Duration::from_micros(1500));
    assert_eq!(delay.seed, 7);
    for (keys, message) in [
        ("latency='0ns'", "line 12: cables: expected a latency"),
        ("latency='3'", "line 12: cables: missing unit"),
        ("jitter='2000000s'", "line 12: cables: expected a latency"),
        ("jiter='2us'", "unknown field"),
    ] {
        let error = cable(keys).unwrap_err();
        assert!(error.contains(message), "{error}");
    }
    let text = format!("{BASE}{OTHER}[[cables]]\nethernet=['main','three']");
    let error = parse::<_, String>(&text, |_, _| Ok(())).unwrap_err();
    assert!(
        error.to_string().contains("unknown board 'three'"),
        "{error}"
    );
}

#[test]
fn in_memory_files_and_wiring() {
    let text = format!(
        "{BASE}position={{x=-50,y=0}}
{COMPONENT}position={{x=1,y=2.5}}
[[components]]
id='mem'
board='main'
type='24c02'
address=0x50
bus=1
pins={{sda='PB9',scl='PB8'}}
[[components]]
id='status'
type='led'
name='D'
pins={{pin='GP2'}}
[scenario]
file='test.ts'
seed=9"
    );
    let p = parse::<_, String>(&text, |_, path| match path {
        "fw.elf" => Ok(1),
        "test.ts" => Ok(2),
        _ => Err(path.into()),
    })
    .unwrap();
    assert_eq!(p.boards[0].firmware, 1);
    assert_eq!(p.scenario.unwrap(), (2, Some(9)));
    assert_eq!(
        p.boards[0].components[0].1,
        "button,pin=GP2,name=Key".parse().unwrap()
    );
    assert_eq!(
        p.boards[0].components[1].1,
        "24c02@0x50,scl=PB8,sda=PB9,i2c=1".parse().unwrap()
    );
    assert_eq!(
        p.boards[0].components[2].1.to_string(),
        "led,pin=GP2,name=D"
    );
    assert_eq!(p.positions["main"].x, -50.0);
    assert_eq!(p.positions["key"].y, 2.5);
    let at = p.arrangement(p.single_board().unwrap());
    assert_eq!(at.len(), 2);
    assert_eq!(at["board"].x, -50.0);
    assert_eq!(at[&p.boards[0].components[0].1.to_string()].y, 2.5);
}

#[test]
fn diagnostics() {
    for (input, key) in [
        (
            format!("{BASE}{COMPONENT}").replace("pins={pin='GP2'}", ""),
            "component 'key'",
        ),
        (
            "format_version=1\nname='demo'\nboards=[]".to_owned(),
            "boards requires an entry",
        ),
        (
            format!(
                "{BASE}{}",
                BASE.split_once('\n').unwrap().1.split_once('\n').unwrap().1
            ),
            "duplicate boards.id 'main'",
        ),
        (BASE.replace("version=1", "version=2"), "format_version"),
        (format!("{BASE}typo=true"), "typo"),
        (
            format!("{BASE}[[wires]]\nconnect=['GP0','main.GP1']"),
            "line 8: wires: 'GP0' is not board.pin",
        ),
        (
            format!("{BASE}[[wires]]\nconnect=['main.GP0','two.GP1']"),
            "unknown board 'two'",
        ),
        (
            format!("{BASE}{}", OTHER.replace("'two'", "'a.b'")),
            "contains a dot",
        ),
        (format!("{BASE}{COMPONENT}{COMPONENT}"), "duplicate id"),
        (
            format!("{BASE}{OTHER}{COMPONENT}"),
            "component 'key': board is required",
        ),
        (format!("{BASE}{COMPONENT}").replace("pin=", "bad="), "key"),
        (
            format!("{BASE}{COMPONENT}").replace("GP2", "GP2,active=high"),
            "key",
        ),
        (format!("{BASE}{COMPONENT}board='absent'"), "absent"),
        (format!("{BASE}position={{x=nan,y=0}}"), "finite"),
        (
            format!("{BASE}{COMPONENT}{}", COMPONENT.replace("key", "other")),
            "duplicate name",
        ),
        (format!("{BASE}[layout.unknown]\nx=1\ny=2"), "unknown"),
    ] {
        let e = parse::<_, String>(&input, |_, _| Ok(()))
            .unwrap_err()
            .to_string();
        assert!(e.contains("mimop.toml") && e.contains(key), "{e}");
        if matches!(key, "typo" | "format_version" | "duplicate id") {
            assert!(e.contains("line"), "{e}");
        }
    }
}
#[test]
fn no_escape_before_lookup() {
    for path in ["/fw", "../fw", "sub/../fw", r"C:\fw", r"..\fw"] {
        let e = parse::<(), String>(&BASE.replace("fw.elf", path), |_, _| panic!())
            .unwrap_err()
            .to_string();
        assert!(e.contains("firmware"), "{e}");
    }
}

#[test]
fn audio_manifest_and_component_flag_share_the_i2s_instance() {
    let text = format!(
        "{}[[components]]
id='codec'
type='audio'
bus=1
pins={{ck='PA5',ws='PA4',sdout='PA7',sdin='PA6',mck='PC4'}}",
        BASE.replace("pico", "nucleo-h743zi2")
    );
    let p = parse::<_, String>(&text, |_, _| Ok(())).unwrap();
    assert_eq!(
        p.boards[0].components[0].1,
        "audio,ck=PA5,ws=PA4,sdout=PA7,sdin=PA6,mck=PC4,i2s=1"
            .parse()
            .unwrap()
    );
}

#[test]
fn audio_clock_source_and_sai_block_are_component_fields() {
    for (keys, flag) in [
        ("source=1\nbus=2", "source=1,i2s=2"),
        ("sai='1B'", "sai=1B"),
    ] {
        let text = format!(
            "{BASE}[[components]]\nid='codec'\ntype='audio'\n{keys}\npins={{ck='PB13',ws='PB12',sdin='PB15'}}"
        );
        let p = parse::<_, String>(&text, |_, _| Ok(())).unwrap();
        assert_eq!(
            p.boards[0].components[0].1,
            format!("audio,ck=PB13,ws=PB12,sdin=PB15,{flag}")
                .parse()
                .unwrap()
        );
        let misplaced = text.replace(keys, "").replace(
            "pins={",
            &format!("pins={{{},", keys.lines().next().unwrap()),
        );
        assert!(parse::<_, String>(&misplaced, |_, _| Ok(())).is_err());
    }
}
