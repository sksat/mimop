use crate::run::Board;
use clap::Args;
use mimop::errata::{ErrataConfig, ErratumInfo, ErratumOverride, ModelStatus, ResolvedErrata};

fn selection_help(revision: bool) -> String {
    let mut args = std::env::args_os();
    let mut board = Board::Pico;
    while let Some(arg) = args.next() {
        let arg = arg.to_string_lossy();
        let name = if arg == "--board" {
            args.next().and_then(|v| v.into_string().ok())
        } else {
            arg.strip_prefix("--board=").map(String::from)
        };
        if let Some(name) = name
            && let Ok(selected) = crate::run::parse_board(&name)
        {
            board = selected;
            break;
        }
    }
    let Some(info) = board.variants() else {
        return format!("{} has no errata registry", crate::run::board_id(board));
    };
    if revision {
        format!(
            "{} revision ({})",
            info.registry.mcu,
            info.registry.revisions.join(", ")
        )
    } else {
        format!(
            "{} package ({})",
            info.registry.mcu,
            info.packages.join(", ")
        )
    }
}

#[derive(Args, Clone, Default)]
pub struct VariantArgs {
    #[arg(long,help=selection_help(true))]
    pub revision: Option<String>,
    #[arg(long,help=selection_help(false))]
    pub package: Option<String>,
    /// Turn errata on or off, e.g. RP2350-E2=off,RP2350-E5=on (repeatable)
    #[arg(long = "errata", value_name = "ID=on|off", value_delimiter = ',')]
    pub overrides: Vec<ErratumOverride>,
}

#[derive(Args)]
pub struct ErrataArgs {
    /// Board whose silicon errata to list
    #[arg(long, value_parser=crate::run::parse_board, default_value="pico")]
    pub board: Board,
    #[command(flatten)]
    pub variant: VariantArgs,
}

fn table(board: Board) -> Option<&'static [ErratumInfo]> {
    Some(board.variants()?.registry.table)
}
pub fn resolve(board: Board, args: &VariantArgs) -> Result<Option<ResolvedErrata>, String> {
    let Some(info) = board.variants() else {
        return if args.revision.is_some() || args.package.is_some() || !args.overrides.is_empty() {
            Err(format!(
                "{} does not support --revision, --package, or --errata",
                crate::run::board_id(board)
            ))
        } else {
            Ok(None)
        };
    };
    if info.registry.mcu == "ATMEGA328P"
        && args
            .revision
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("c"))
    {
        return Err("ATmega328P revision C was never released".into());
    }
    let variant = info
        .registry
        .variant(
            args.revision.as_deref().unwrap_or(info.default.revision),
            args.package.as_deref().unwrap_or(info.default.package),
        )
        .map_err(|e| format!("{}: {e}", crate::run::board_id(board)))?;
    if !info.packages.contains(&variant.package) {
        return Err(format!(
            "{} supports packages {}",
            crate::run::board_id(board),
            info.packages.join(", ")
        ));
    }
    for item in &args.overrides {
        if !info.registry.table.iter().any(|e| e.id == item.id) {
            return Err(format!("unknown erratum {}", item.id));
        }
    }
    let config = ErrataConfig {
        variant,
        overrides: args.overrides.clone(),
    };
    let resolved = info
        .registry
        .configure(&config)
        .map_err(|e| e.to_string())?;
    Ok(Some(resolved))
}
pub fn print_active(board: Board, config: ResolvedErrata) {
    eprintln!(
        "variant: {} {} {}",
        config.variant().mcu,
        config.variant().revision,
        config.variant().package
    );
    eprintln!("active errata:");
    for (i, entry) in table(board).unwrap().iter().enumerate() {
        if config.set().has(mimop::errata::ErratumIndex(i as u8)) {
            eprintln!("  {} [{}]", entry.id, model_label(entry.model));
        }
    }
}

fn model_label(model: ModelStatus) -> &'static str {
    match model {
        ModelStatus::NeedsRom => "needs --boot rom-flash",
        ModelStatus::Modelled => "modelled",
        ModelStatus::Partial(_) => "partial",
        ModelStatus::NotModelled(_) => "not modelled",
    }
}

pub fn cmd_errata(args: &ErrataArgs) -> i32 {
    let Some(config) = (match resolve(args.board, &args.variant) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("error: {error}");
            return 2;
        }
    }) else {
        eprintln!(
            "error: {} has no errata registry",
            crate::run::board_id(args.board)
        );
        return 2;
    };
    println!(
        "variant: {} {} {}",
        config.variant().mcu,
        config.variant().revision,
        config.variant().package
    );
    let info = args.board.variants().unwrap();
    println!(
        "revisions: {} | packages: {}",
        info.registry.revisions.join(", "),
        info.packages.join(", ")
    );
    println!("ID | applies | model | summary | source");
    for entry in table(args.board).unwrap() {
        println!(
            "{} | {} | {} | {} | {}",
            entry.id,
            if entry.applies_to(config.variant()) {
                "yes"
            } else {
                "no"
            },
            model_label(entry.model),
            entry.summary,
            match entry.model {
                ModelStatus::Partial(why) | ModelStatus::NotModelled(why) =>
                    format!("{} ({why})", entry.source),
                _ => entry.source.to_owned(),
            }
        );
    }
    0
}

#[test]
fn registries_are_consistent() {
    use clap::ValueEnum;
    for board in Board::value_variants() {
        let Some(info) = board.variants() else {
            continue;
        };
        let r = info.registry;
        let config = r.configure(&ErrataConfig::new(info.default)).unwrap();
        assert_eq!(config.for_registry(r).unwrap().0, info.default);
        for other in [
            &mimop_rp2040::errata::REGISTRY,
            &mimop_atmega328p::errata::REGISTRY,
        ] {
            if other.mcu != r.mcu {
                assert!(config.for_registry(other).is_err());
            }
        }
        assert!(r.table.len() <= 64);
        assert!(info.packages.contains(&info.default.package));
        assert!(info.packages.iter().all(|p| r.packages.contains(p)));
        for v in [r.default, info.default] {
            assert_eq!(r.variant(v.revision, v.package).unwrap(), v)
        }
        let mut ids = std::collections::HashSet::new();
        for e in r.table {
            assert!(ids.insert(e.id));
            assert!(e.affects.package.is_none_or(|p| r.packages.contains(&p)));
            assert!(e.affects.revisions.iter().all(|v| r.revisions.contains(v)));
        }
    }
}

// CH32X035 RM §19 identifies capacity and UID only. QingKe's generic
// version field does not establish a set of revisions for this chip.
#[test]
fn ch32_has_no_documented_silicon_selection() {
    let board = Board::XiaoCh32x035;
    assert!(resolve(board, &VariantArgs::default()).unwrap().is_none());
    for args in [
        VariantArgs {
            revision: Some("A".into()),
            ..Default::default()
        },
        VariantArgs {
            overrides: vec!["unknown=on".parse().unwrap()],
            ..Default::default()
        },
    ] {
        assert!(resolve(board, &args).is_err());
    }
}
