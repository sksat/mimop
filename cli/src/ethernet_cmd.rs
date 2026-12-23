use std::{fs, io::BufWriter, path::PathBuf};

use clap::Args;
use essiun_wave::input::{Action, At, EthernetInput, InputEvent};
use essiun_wave::replay::InputSchedule;
use essiun_wave::session::{CaptureCounts, Session};
use essiun_wave::{pcap, time::parse_time_fs};

use crate::run::CliBoard;

#[derive(Args, Clone)]
pub struct EthernetArgs {
    /// Plug in the cable at startup, including after --load-state (Nucleo-H743ZI2/H753ZI, default unplugged)
    #[arg(long)]
    ethernet: bool,
    /// Capture both directions on the cable as pcap with virtual times from this run's start
    #[arg(long, value_name = "FILE", conflicts_with_all = ["gdb", "bmp"])]
    pcap: Option<PathBuf>,
    /// Send Ethernet pcap frames to the board (requires --pcap-in-at)
    #[arg(long, value_name = "FILE", requires = "pcap_in_at", conflicts_with_all = ["gdb", "bmp", "save_state"])]
    #[cfg_attr(feature = "scenario", arg(conflicts_with = "scenario"))]
    pcap_in: Option<PathBuf>,
    /// First frame's virtual time from this run's start (2s or 150ms), preserving spacing. Frames sent before firmware link-up are lost.
    #[arg(long, value_name = "TIME", requires = "pcap_in", value_parser = parse_time_fs)]
    pcap_in_at: Option<u128>,
}

impl EthernetArgs {
    pub fn flags(&self) -> Vec<&'static str> {
        let mut flags = Vec::new();
        if self.ethernet {
            flags.push("--ethernet");
        }
        if self.pcap.is_some() {
            flags.push("--pcap");
        }
        if self.pcap_in.is_some() {
            flags.extend(["--pcap-in", "--pcap-in-at"]);
        }
        flags
    }

    pub fn validate(&self, board: &dyn CliBoard, id: &str) -> Result<(), String> {
        if !board.input_capabilities().ethernet {
            let flags = self.flags();
            if !flags.is_empty() {
                return Err(format!("{id} has no Ethernet port ({})", flags.join(", ")));
            }
        }
        Ok(())
    }

    pub fn startup(&self) -> Option<InputEvent> {
        self.ethernet.then_some(InputEvent {
            at: At::Tick(0),
            action: Action::Ethernet(EthernetInput::Cable(true)),
        })
    }

    pub fn start(
        &self,
        session: &mut Session<'_>,
        board: &mut dyn CliBoard,
        schedule: &InputSchedule,
    ) -> Result<(), String> {
        if let (Some(path), Some(at)) = (&self.pcap_in, self.pcap_in_at) {
            let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let packets = pcap::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
            if packets.is_empty() {
                eprintln!("warning: {}: no packets to send", path.display());
            } else if !board.ethernet().is_some_and(|h| h.cable_plugged())
                && !schedule
                    .pending()
                    .any(|e| matches!(e.action, Action::Ethernet(EthernetInput::Cable(true))))
            {
                return Err(
                    "--pcap-in needs a plugged cable: use --ethernet or a plug event in --input"
                        .into(),
                );
            }
            session
                .start_packets(board, packets, at)
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        session.discard_uncaptured_frames();
        if let Some(path) = &self.pcap {
            let file = fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
            session
                .start_capture(board, BufWriter::new(file))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(())
    }
}

pub fn report(verbose: bool, capture: Option<CaptureCounts>) {
    if verbose && let Some(CaptureCounts { firmware, host }) = capture {
        eprintln!("pcap: {firmware} frames from the firmware, {host} from the host");
    }
}
