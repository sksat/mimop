//! F Prime command and telemetry over the board's binary console UART.
use essiun_core::{assert_dsl::MemWidth, board::*, board_io::*};
use essiun_testkit::fprime::{judge::*, *};
use essiun_wave::{
    input::InputScript,
    replay::InputSchedule,
    session::{Session, SessionOptions},
};
use libtest_mimic::{Arguments, Failed, Trial};
use object::{Object, ObjectSegment, ObjectSymbol, SymbolKind};
use std::{
    path::Path,
    sync::{Arc, OnceLock},
    time::Instant,
};

#[cfg(unix)]
#[path = "fprime/gds.rs"]
mod gds;

type Capture = (Vec<u8>, Vec<u64>);

struct Run<'a> {
    elf: &'a [u8],
    dictionary: &'a Dictionary,
    versions: &'a [String; 2],
    case: &'a Case,
    script: &'a str,
}

impl Run<'_> {
    fn drive<B: BoardSystem + BoardControl + BoardInput + BoardSignals>(
        &self,
        mut board: B,
        hz: u64,
        slice: u64,
        baseline: Option<&Capture>,
    ) -> Result<Capture, String> {
        board.load_elf(self.elf).map_err(|e| format!("{e:?}"))?;
        let mut session = Session::new(SessionOptions::default());
        let input = InputScript::from_toml(self.script).map_err(|e| e.to_string())?;
        let count = input.events.len();
        session.set_schedule(
            InputSchedule::new(vec![input.events], board.sys_clk_hz(), &|_| None)
                .map_err(|e| e.to_string())?,
        );
        let mut bytes = vec![];
        let mut packets = vec![];
        let result = (|| {
            let mut counts = vec![];
            let end = (self.case.seconds * 1000 + 250) * hz / 1000;
            let mut stop = 0;
            while stop < end {
                stop = (stop + slice * hz / 1000).min(end);
                session.run_until(&mut board, stop)?;
                bytes.extend(session.take_uart_tx(0));
                if baseline.is_none() {
                    counts.push(bytes.len());
                }
                if board.is_halted() {
                    break;
                }
            }
            if board.is_halted() {
                return Err(format!("halt: {:?}", board.halt_reason()));
            }
            let log = session.applied_log();
            if session.next_stop().is_some()
                || log.entries.len() != count
                || log.events.len() != count
                || log
                    .entries
                    .iter()
                    .zip(&log.events)
                    .any(|(entry, event)| entry.action != event.action)
                || !log.warnings.is_empty()
                || log.entries.iter().any(|e| {
                    e.continuation.is_some()
                        || e.delivered
                            .iter()
                            .any(|(_, tick)| tick.is_some_and(|t| t > end))
                })
            {
                return Err(format!("incomplete input: {log:?}"));
            }
            if baseline.is_none() {
                let capture = wire::decode(&bytes)?;
                if !capture.tail.is_empty() {
                    return Err("partial frame".into());
                }
                for frame in capture.frames {
                    let ms = counts.partition_point(|&count| count < frame.end) + 1;
                    packets.push((ms as u64 * 1000, self.dictionary.decode(frame.payload)?));
                }
                self.case.check(self.dictionary, self.versions, &packets)?;
            }
            let capture = (bytes, log.entries.iter().map(|e| e.applied_tick).collect());
            if baseline.is_some_and(|first| first != &capture) {
                return Err(format!("UART or applied ticks changed at {slice} ms"));
            }
            Ok(capture)
        })();
        result.map_err(|reason| {
            let file = object::File::parse(self.elf).unwrap();
            let mut console = vec![];
            if let Some(sym) = file.symbol_by_name("ram_console_buf") {
                for i in 0..sym.size() {
                    console.push(
                        board
                            .read_memory(sym.address() + i, MemWidth::U8)
                            .unwrap_or_default() as u8,
                    );
                }
            }
            format!(
                "{reason}\n{packets:?}\nRAM console\n{}\n{}",
                String::from_utf8_lossy(&console).trim_end_matches('\0'),
                self.script
            )
        })
    }

    fn execute(&self, id: &str, replay: bool) -> Result<(), String> {
        let run = |slice, baseline| match id {
            "pico2" => self.drive(
                essiun_rp_pico2::Pico2System::new(),
                150_000_000,
                slice,
                baseline,
            ),
            "pico" => self.drive(
                essiun_rp_pico::PicoSystem::new(),
                125_000_000,
                slice,
                baseline,
            ),
            "nucleo-h743zi2" => self.drive(
                essiun_nucleo_h743zi2::Mb1364::<essiun_nucleo_h743zi2::H743zi2>::new(),
                480_000_000,
                slice,
                baseline,
            ),
            _ => Err(format!("unknown board {id}")),
        };
        let first = run(1, None)?;
        if replay {
            for slice in [10, 37] {
                run(slice, Some(&first))?;
            }
        }
        Ok(())
    }
}

fn mute_pings(elf: &mut [u8]) -> Result<(), Failed> {
    let file = object::File::parse(&*elf)?;
    let mut offsets = vec![];
    for symbol in file.symbols() {
        if symbol.kind() != SymbolKind::Text || !symbol.is_definition() {
            continue;
        }
        let name = symbol.name()?;
        if !name.contains("14pingIn_handlerE") && !name.contains("14PingIn_handlerE") {
            continue;
        }
        let address = symbol.address() & !1;
        let offset = file
            .segments()
            .find_map(|segment| {
                let (start, size) = segment.file_range();
                let delta = address.checked_sub(segment.address())?;
                (delta + 2 <= size).then_some(start + delta)
            })
            .ok_or_else(|| format!("no loadable code for {name}"))?;
        offsets.push(offset as usize);
    }
    if offsets.len() != 4 {
        return Err(format!("expected four ping handlers, got {}", offsets.len()).into());
    }
    for offset in offsets {
        // Thumb bx lr suppresses the reply without blocking the component.
        elf[offset..offset + 2].copy_from_slice(&0x4770u16.to_le_bytes());
    }
    Ok(())
}

fn image(env: &FprimeEnv, files: &Artifacts) -> Result<(), Failed> {
    let bytes = std::fs::read(&files.elf)?;
    let file = object::File::parse(&*bytes)?;
    let [root, workspace] = env.source_roots();
    let workspace = workspace.canonicalize()?;
    let target = files.elf.ancestors().nth(3).unwrap().canonicalize()?;
    let paths = [root, &target, &workspace].map(|p| p.as_os_str().as_encoded_bytes());
    let mut leaks = vec![];
    'segments: for segment in file.segments() {
        for string in segment.data()?.split(|b| *b == 0) {
            if paths
                .iter()
                .any(|p| string.windows(p.len()).any(|w| w == *p))
            {
                leaks.push(String::from_utf8_lossy(string));
                if leaks.len() == 4 {
                    break 'segments;
                }
            }
        }
    }
    if !leaks.is_empty() {
        return Err(format!("build paths in image: {leaks:?}").into());
    }
    Ok(())
}

fn main() {
    let args = Arguments::from_args();
    let manifest: Manifest = toml::from_str(include_str!("fprime/cases.toml")).unwrap();
    let cases = Arc::new(manifest.case);
    let env = FprimeEnv::detect(env!("CARGO_MANIFEST_DIR")).map(Arc::new);
    if let Err(reason) = &env {
        eprintln!("fprime cases ignored: {reason}");
    }
    let names = std::env::var("ESSIUN_FPRIME_CASES").ok();
    let selected: Vec<_> = names
        .iter()
        .flat_map(|s| s.split(',').map(str::trim))
        .collect();
    for name in &selected {
        assert!(
            (cfg!(unix) && *name == "gds") || cases.iter().any(|c| c.name == *name),
            "unknown F Prime case {name}"
        );
    }
    let mut trials = vec![];
    for (id, board) in manifest.boards {
        let artifacts = Arc::new(OnceLock::new());
        for (i, case) in cases.iter().enumerate() {
            if !selected.is_empty() && !selected.contains(&case.name.as_str()) {
                continue;
            }
            let name = format!("{}::{id}", case.name);
            let ignored = env.is_err();
            let (env, id, board, cases, artifacts) = (
                env.clone(),
                id.clone(),
                board.clone(),
                cases.clone(),
                artifacts.clone(),
            );
            trials.push(
                Trial::test(name.clone(), move || {
                    let env = env.map_err(Failed::from)?;
                    let files = artifacts
                        .get_or_init(|| env.build(&board, Path::new("tests/fprime/deployment")));
                    if cases[i].name == "image" {
                        return image(&env, files);
                    }
                    let dictionary =
                        Dictionary::parse(&std::fs::read_to_string(&files.dictionary)?)?;
                    let mut elf = std::fs::read(&files.elf)?;
                    let replay = &cases[i].replay;
                    let case = match replay {
                        Some(source) => cases.iter().find(|c| c.name == *source).unwrap(),
                        None => &cases[i],
                    };
                    if case.mute_pings {
                        mute_pings(&mut elf)?;
                    }
                    let script = case.script(&dictionary)?;
                    let start = Instant::now();
                    let result = Run {
                        elf: &elf,
                        dictionary: &dictionary,
                        versions: &env.versions,
                        case,
                        script: &script,
                    }
                    .execute(&id, replay.is_some());
                    eprintln!("{name} {:?}", start.elapsed());
                    result.map_err(Failed::from)
                })
                .with_ignored_flag(ignored),
            );
        }
        #[cfg(unix)]
        if selected.is_empty() || selected.contains(&"gds") {
            trials.push(gds::trial(id, board, env.clone(), artifacts));
        }
    }
    libtest_mimic::run(&args, trials).exit();
}
