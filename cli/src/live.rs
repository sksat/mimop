use crate::pace::{Pacer, Speed};
use crate::run::{CliBoard, RunArgs};
use essiun_wave::session::Session;
use std::time::{Duration, Instant};

pub fn validate(args: &RunArgs) -> Result<(), String> {
    if matches!(args.speed, Speed::Factor(_)) {
        for (flag, present) in [
            ("--gdb", args.gdb.is_some()),
            ("--bmp", args.bmp.is_some()),
            ("--semihosting", args.semihosting),
            #[cfg(feature = "scenario")]
            ("--scenario", args.scenario.is_some()),
        ] {
            if present {
                return Err(format!("--speed cannot be combined with {flag}"));
            }
        }
    }
    Ok(())
}

pub struct Live {
    start: Instant,
    pacer: Option<Pacer>,
    next: u64,
}

impl Live {
    pub fn new(speed: Speed, board: &dyn CliBoard) -> Self {
        let mut live = Self {
            start: Instant::now(),
            pacer: None,
            next: u64::MAX,
        };
        if let Speed::Factor(factor) = speed {
            let tick = board.current_tick().0;
            let hz = board.sys_clk_hz();
            let pacer = Pacer::new(factor, tick, hz, Duration::ZERO);
            live.next = tick.saturating_add(pacer.slice(hz));
            live.pacer = Some(pacer);
        }
        live
    }

    pub fn next_stop(&self) -> u64 {
        self.next
    }

    pub fn service(
        &mut self,
        session: &mut Session<'_>,
        board: &mut dyn CliBoard,
    ) -> Result<(), String> {
        let tick = board.current_tick().0;
        if tick >= self.next {
            self.wait(session, tick, board.sys_clk_hz());
        }
        Ok(())
    }

    fn wait(&mut self, session: &Session<'_>, tick: u64, hz: u64) {
        let Some(pacer) = &mut self.pacer else { return };
        self.next = tick.saturating_add(pacer.slice(hz));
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

    pub fn finish(mut self, session: &Session<'_>, board: &dyn CliBoard, verbose: bool) {
        // The final slice can be shorter than a service interval.
        self.wait(session, board.current_tick().0, board.sys_clk_hz());
        if verbose && let Some(pacer) = self.pacer {
            eprintln!("Total slip: {:?}", pacer.slipped);
        }
    }
}
