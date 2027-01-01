use clap::Args;
use mimop::board_io::BoardInput;

use crate::run::Board;

#[derive(Args)]
pub struct FaultsArgs {
    #[arg(long, value_parser=crate::run::parse_board, default_value="pico")]
    pub board: Board,
    #[arg(long)]
    pub json: bool,
}

pub fn cmd_faults(args: &FaultsArgs) -> i32 {
    let caps = match args.board {
        Board::Custom(name) => crate::cli::create(name).fault_capabilities(),
        Board::Pico => mimop_pico::Pico::new().fault_capabilities(),
        Board::XiaoRp2040 => mimop_xiao_rp2040::XiaoRp2040::new().fault_capabilities(),
        Board::Pico2 => mimop_pico2::Pico2::new().fault_capabilities(),
        Board::XiaoRp2350 => mimop_xiao_rp2350::XiaoRp2350::new().fault_capabilities(),
        Board::ArduinoNano => mimop_arduino_nano::ArduinoNano::new().fault_capabilities(),
        Board::ArduinoUno => mimop_arduino_uno::ArduinoUno::new().fault_capabilities(),
        Board::NucleoF411re => mimop_nucleo_f411re::NucleoF411re::new().fault_capabilities(),
        Board::NucleoF446re => mimop_nucleo_f446re::NucleoF446re::new().fault_capabilities(),
        Board::NucleoH743zi2 => mimop_nucleo_h743zi2::NucleoH743zi2::new().fault_capabilities(),
        Board::NucleoH753zi => mimop_nucleo_h753zi::NucleoH753zi::new().fault_capabilities(),
        Board::NucleoG071rb => mimop_nucleo_g071rb::NucleoG071rb::new().fault_capabilities(),
        Board::NucleoL476rg => mimop_nucleo_l476rg::NucleoL476rg::new().fault_capabilities(),
        Board::Nrf52840Dk | Board::Nrf52840Dongle | Board::XiaoNrf52840 => Default::default(),
        Board::XiaoCh32x035 => mimop_xiao_ch32x035::XiaoCh32x035::new().fault_capabilities(),
        Board::BluePill => mimop_blue_pill::BluePill::new().fault_capabilities(),
    };
    if args.json {
        println!("{}", serde_json::to_string_pretty(&caps).unwrap());
    } else {
        if caps.dma_channels != 0 {
            println!(
                "dma-bus-error channels 0..{}: read, write",
                caps.dma_channels - 1
            );
        }
        for region in caps.sram {
            println!(
                "{}: {:#x}..{:#x}",
                region.name,
                region.base,
                region.base + region.len
            );
        }
        for (core, names) in caps.registers {
            println!("reg-xor core {core}: {}", names.join(", "));
        }
        for region in caps.flash {
            println!(
                "flash-xor {}: {:#x}..{:#x}",
                region.name,
                region.base,
                region.base + region.len
            );
        }
        if caps.watchdog_reset {
            println!("watchdog-reset");
        }
        for (port, errors) in caps.uart_rx_errors {
            println!(
                "uart-rx-error UART{port}: {}",
                errors
                    .iter()
                    .map(|e| format!("{e:?}").to_ascii_lowercase())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    0
}
