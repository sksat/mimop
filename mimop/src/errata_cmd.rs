use clap::Args;
use mimop_rp_common::errata::{
    ChipVariant, ErrataConfig, ErrataSet, ErratumInfo, ErratumOverride, ModelStatus, Package,
    Stepping,
};

use crate::run::Board;

#[derive(Args, Clone, Default)]
pub struct VariantArgs {
    /// Chip revision: B0, B1, B2 (RP2040) or A2, A3, A4 (RP2350)
    #[arg(long)]
    pub revision: Option<Stepping>,
    /// Chip package: qfn56, qfn60, or qfn80
    #[arg(long)]
    pub package: Option<Package>,
    /// Turn errata on or off, e.g. RP2350-E2=off,RP2350-E5=on (repeatable)
    #[arg(long = "errata", value_name = "ID=on|off", value_delimiter = ',')]
    pub overrides: Vec<ErratumOverride>,
}

#[derive(Args)]
pub struct ErrataArgs {
    /// Board whose silicon errata to list
    #[arg(long, value_enum, default_value_t = Board::Pico)]
    pub board: Board,
    #[command(flatten)]
    pub variant: VariantArgs,
}

fn board_name(board: Board) -> &'static str {
    match board {
        Board::ArduinoUno => "Arduino UNO",
        Board::NucleoF411re => "Nucleo-F411RE",
        Board::NucleoF446re => "Nucleo-F446RE",
        Board::NucleoH743zi2 => "Nucleo-H743ZI2",
        Board::NucleoH753zi => "Nucleo-H753ZI",
        Board::NucleoG071rb => "Nucleo-G071RB",
        Board::NucleoL476rg => "Nucleo-L476RG",
        Board::Nrf52840Dk => "nRF52840 DK",
        Board::XiaoNrf52840 => "XIAO nRF52840",
        Board::XiaoCh32x035 => "XIAO CH32X035",
        Board::Custom(name) => name,
        Board::BluePill => "Blue Pill",
        _ => unreachable!(),
    }
}

pub fn table(board: Board) -> Option<&'static [ErratumInfo]> {
    match board {
        Board::Pico | Board::XiaoRp2040 => Some(mimop_rp2040::errata::ERRATA),
        Board::Pico2 | Board::XiaoRp2350 => Some(mimop_rp2350::errata::ERRATA),
        Board::ArduinoUno
        | Board::NucleoF411re
        | Board::NucleoF446re
        | Board::NucleoH743zi2
        | Board::NucleoH753zi
        | Board::NucleoG071rb
        | Board::Nrf52840Dk
        | Board::XiaoNrf52840
        | Board::NucleoL476rg
        | Board::XiaoCh32x035
        | Board::Custom(_)
        | Board::BluePill => None,
    }
}

pub fn resolve(
    board: Board,
    args: &VariantArgs,
) -> Result<Option<(ErrataConfig, ErrataSet)>, String> {
    let Some(table) = table(board) else {
        return if args.revision.is_some() || args.package.is_some() || !args.overrides.is_empty() {
            Err(format!(
                "{} does not support --revision, --package, or --errata",
                board_name(board)
            ))
        } else {
            Ok(None)
        };
    };
    let default = match board {
        Board::Pico => mimop_pico::DEFAULT_VARIANT,
        Board::XiaoRp2040 => mimop_xiao_rp2040::DEFAULT_VARIANT,
        Board::Pico2 => mimop_pico2::DEFAULT_VARIANT,
        Board::XiaoRp2350 => mimop_xiao_rp2350::DEFAULT_VARIANT,
        Board::ArduinoUno
        | Board::NucleoF411re
        | Board::NucleoF446re
        | Board::NucleoH743zi2
        | Board::NucleoH753zi
        | Board::NucleoG071rb
        | Board::Nrf52840Dk
        | Board::XiaoNrf52840
        | Board::NucleoL476rg
        | Board::XiaoCh32x035
        | Board::Custom(_)
        | Board::BluePill => {
            unreachable!()
        }
    };
    let stepping = args.revision.unwrap_or(default.stepping);
    if std::mem::discriminant(&stepping) != std::mem::discriminant(&default.stepping) {
        return Err(format!(
            "--revision {stepping} is incompatible with this board ({})",
            default.stepping
        ));
    }
    let variant = ChipVariant::new(stepping, args.package.unwrap_or(default.package))
        .map_err(|e| e.to_string())?;
    for override_ in &args.overrides {
        if !mimop_rp2040::errata::ERRATA
            .iter()
            .chain(mimop_rp2350::errata::ERRATA.iter())
            .any(|entry| entry.id == override_.id)
        {
            return Err(format!("unknown erratum {}", override_.id));
        }
    }
    let config = ErrataConfig {
        variant,
        overrides: args.overrides.clone(),
    };
    let set = ErrataSet::resolve(&config, table).map_err(|e| e.to_string())?;
    Ok(Some((config, set)))
}

pub fn print_active(board: Board, config: &ErrataConfig, set: ErrataSet) {
    eprintln!(
        "variant: {} {}",
        config.variant.stepping, config.variant.package
    );
    eprintln!("active errata:");
    for (i, entry) in table(board).unwrap().iter().enumerate() {
        if set.has(mimop_rp_common::errata::ErratumIndex(i as u8)) {
            eprintln!("  {} [{}]", entry.id, model_label(entry.model));
        }
    }
}

fn model_label(model: ModelStatus) -> &'static str {
    match model {
        ModelStatus::Modelled => "modelled",
        ModelStatus::Partial(_) => "partial",
        ModelStatus::NotModelled(_) => "not modelled",
    }
}

pub fn cmd_errata(args: &ErrataArgs) -> i32 {
    let Some((config, _)) = (match resolve(args.board, &args.variant) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("error: {error}");
            return 2;
        }
    }) else {
        eprintln!(
            "error: {} has no RP errata registry",
            board_name(args.board)
        );
        return 2;
    };
    println!(
        "variant: {} {}",
        config.variant.stepping, config.variant.package
    );
    println!("ID | applies | model | summary | source");
    for entry in table(args.board).unwrap() {
        println!(
            "{} | {} | {} | {} | {}",
            entry.id,
            if entry.applies_to(config.variant) {
                "yes"
            } else {
                "no"
            },
            model_label(entry.model),
            entry.summary,
            entry.source
        );
    }
    0
}
