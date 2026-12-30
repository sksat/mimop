use crate::pace::{Pacer, Speed};
use crate::run::{CliBoard, RunArgs};
use crate::serial_link::{Link, Spec};
use mimop::record::session::Session;
use std::time::{Duration, Instant};

pub fn validate(
    args: &RunArgs,
    check: bool,
    board: Option<(&dyn CliBoard, &str)>,
) -> Result<(), String> {
    #[cfg(feature = "scenario")]
    if args.web.is_some() && args.scenario.is_some() {
        return Err("--web cannot be combined with --scenario".into());
    }
    let mut ports = 0u8;
    for spec in &args.uart {
        let port = spec.port;
        if let Some((board, name)) = board {
            let mask = board.input_capabilities().paced_uart_ports;
            if mask & (1 << port) == 0 {
                let available = (0..8)
                    .filter(|p| mask & (1 << p) != 0)
                    .map(|p| format!("uart{p}"))
                    .collect::<Vec<_>>();
                return Err(format!(
                    "--uart: {name} has no uart{port}; available ports: {}",
                    available.join(", ")
                ));
            }
        }
        if spec.interactive() {
            if check {
                return Err("check runs without a peer; use --uart PORT=file:PATH".into());
            }
            if ports & (1 << port) != 0 {
                return Err(format!("--uart: use only one pty or tcp for uart{port}"));
            }
            ports |= 1 << port;
        }
    }
    if let Some(spec) = &args.usb {
        if let Some((board, name)) = board
            && !board.input_capabilities().usb
        {
            return Err(format!("--usb: {name} has no USB connector"));
        }
        if check && spec.interactive() {
            return Err("check runs without a peer; use --usb file:PATH".into());
        }
    }
    let uart = !args.uart.is_empty();
    if uart || args.usb.is_some() || matches!(args.speed, Some(Speed::Factor(_))) {
        let option = if uart {
            "--uart"
        } else if args.usb.is_some() {
            "--usb"
        } else {
            "--speed"
        };
        for (flag, present) in [
            ("--load-state", uart && args.load_state.is_some()),
            ("--save-state", uart && args.save_state.is_some()),
            ("--gdb", args.gdb.is_some()),
            ("--bmp", args.bmp.or(args.probe_port).is_some()),
            ("--semihosting", args.semihosting),
            #[cfg(feature = "scenario")]
            ("--scenario", args.scenario.is_some()),
        ] {
            if present {
                return Err(format!("{option} cannot be combined with {flag}"));
            }
        }
    }
    Ok(())
}

pub struct Live {
    pub web: Option<crate::web::Web>,
    pub rtt: [Vec<u8>; 2],
    pub single_step: bool,
    interactive: bool,
    verbose: bool,
    links: Vec<Link>,
    start: Instant,
    pacer: Option<Pacer>,
    next: u64,
    error: Option<String>,
}

fn slice(pacer: Option<&Pacer>, hz: u64) -> u64 {
    pacer.map_or((hz / 1000).max(1), |p| p.slice(hz))
}

impl Live {
    pub fn new(
        args: &RunArgs,
        board: &mut dyn CliBoard,
        session: &mut Session<'_>,
        name: &str,
    ) -> Result<Self, String> {
        let interactive = args.uart.iter().chain(&args.usb).any(Spec::interactive);
        let speed = args.speed.unwrap_or(if args.web.is_some() || interactive {
            Speed::Factor(1.)
        } else {
            Speed::Max
        });
        let specs = args.uart.iter().chain(&args.usb);
        let mut links = Link::open(specs, args.web.is_some(), session)?;
        if args.usb.is_some() {
            use mimop::record::input::{Action, UsbInput};
            session.push_host_input(board, Action::Usb(UsbInput::Cable(true)))?;
            for l in &mut links {
                l.sync_dtr(session, board)?;
            }
        }
        let tick = board.current_tick().0;
        let hz = board.sys_clk_hz();
        let pacer = match speed {
            Speed::Factor(factor) => Some(Pacer::new(factor, tick, hz, Duration::ZERO)),
            Speed::Max => None,
        };
        let web = crate::web::Web::start(args, name, board, speed)?;
        let next = if web.is_some() || !links.is_empty() || pacer.is_some() {
            tick.saturating_add(slice(pacer.as_ref(), hz))
        } else {
            u64::MAX
        };
        Ok(Self {
            web,
            rtt: Default::default(),
            single_step: false,
            interactive,
            verbose: args.verbose,
            links,
            start: Instant::now(),
            pacer,
            next,
            error: None,
        })
    }

    pub fn next_stop(&self) -> u64 {
        self.next
    }

    pub fn service(&mut self, session: &mut Session<'_>, board: &mut dyn CliBoard) -> bool {
        if let Err(error) = self.try_service(session, board) {
            self.error = Some(error);
            return false;
        }
        !session.interrupted()
    }

    fn try_service(
        &mut self,
        session: &mut Session<'_>,
        board: &mut dyn CliBoard,
    ) -> Result<(), String> {
        let tick = board.current_tick().0;
        if tick >= self.next && !session.interrupted() && !board.is_halted() {
            for l in &mut self.links {
                l.transmit(session)?;
            }
            // A check has no peer and needs the whole output at the end.
            if self.interactive && session.usb_tx().len() > 2 * crate::web::TAIL {
                let n = session.usb_tx().len() - crate::web::TAIL;
                if let Some(web) = &mut self.web {
                    web.pruned(crate::web::USB, n);
                }
                if self.verbose {
                    eprintln!("USB: {}", String::from_utf8_lossy(&session.usb_tx()[..n]));
                }
                session.prune_usb(n);
                for l in &mut self.links {
                    l.pruned(crate::serial_link::USB, n);
                }
            }
            // The browser needs only the tail, and such a run has no end.
            if let Some(web) = &mut self.web {
                for i in 0..self.links.len() {
                    let Some(port) = self.links[i].kept_uart() else {
                        continue;
                    };
                    let n = session.uart_tx(port).len();
                    if n > 2 * crate::web::TAIL {
                        let n = n - crate::web::TAIL;
                        web.pruned(port as usize, n);
                        session.prune_uart(port, n);
                        for l in &mut self.links {
                            l.pruned(port, n);
                        }
                    }
                }
            }
            for l in &mut self.links {
                l.observe()?;
            }
            self.wait(session, tick, board.sys_clk_hz());
            if !session.interrupted() {
                for l in &mut self.links {
                    l.read(session, board)?;
                }
                if let Some(web) = &mut self.web {
                    let (step, target) = web.service(session, board, &self.rtt)?;
                    self.single_step = step;
                    let hz = board.sys_clk_hz();
                    if let Some(speed) = target {
                        self.pacer = match speed {
                            Speed::Max => None,
                            Speed::Factor(f) => Some(Pacer::new(f, tick, hz, self.start.elapsed())),
                        };
                        self.next = tick.saturating_add(slice(self.pacer.as_ref(), hz));
                    }
                    if step {
                        self.next = tick.saturating_add(1)
                    }
                }
            }
        }
        Ok(())
    }

    fn wait(&mut self, session: &Session<'_>, tick: u64, hz: u64) {
        self.next = tick.saturating_add(slice(self.pacer.as_ref(), hz));
        let Some(pacer) = &mut self.pacer else { return };
        let before = pacer.slipped;
        let now = self.start.elapsed();
        let delay = pacer.delay(tick, hz, now);
        if before <= Duration::from_secs(1) && pacer.slipped > Duration::from_secs(1) {
            eprintln!("warning: emulation is slower than --speed; virtual time falls behind");
        }
        let mut remaining = delay;
        while !remaining.is_zero() && !session.interrupted() {
            std::thread::sleep(remaining.min(Duration::from_millis(20)));
            remaining = delay.saturating_sub(self.start.elapsed() - now);
        }
    }

    pub fn flush(mut self, tx: &[Vec<u8>; 8], usb: &[u8]) -> Result<[usize; 2], String> {
        if let Some(error) = self.error {
            return Err(error);
        }
        Link::finish(&mut self.links, tx, usb)
    }

    pub fn finish(&mut self, session: &Session<'_>, board: &dyn CliBoard, verbose: bool) {
        if self.error.is_some() {
            return;
        }
        // The final slice can be shorter than a service interval.
        self.wait(session, board.current_tick().0, board.sys_clk_hz());
        if verbose && let Some(pacer) = &self.pacer {
            eprintln!("Total slip: {:?}", pacer.slipped);
        }
    }
}
