use super::{Hart, Pfic};

/// Finds a loop that returns the hart to an identical state.
///
/// Such a loop repeats until something outside the hart changes, so its caller
/// can skip whole periods. The caller must call [`Self::reset`] when an
/// instruction changed memory or accessed a peripheral, and when a peripheral
/// event ran.
///
/// The search follows Brent: the reference state stays for 1, 2, 4, ...
/// visits, so a loop is found wherever it starts and however many branches it
/// contains, up to `MAX_VISITS`.
#[derive(Default)]
pub struct RepeatDetector {
    reference: Option<Registers>,
    visits: u32,
    limit: u32,
    /// Cycle count and interrupt state when the registers first matched.
    matched: Option<(u64, Pfic)>,
}
const MAX_VISITS: u32 = 1024;

#[derive(PartialEq)]
struct Registers {
    pc: u32,
    x: [u32; 32],
    csr: [u32; 8],
}

impl Registers {
    fn csr(hart: &Hart) -> [u32; 8] {
        [
            hart.status,
            hart.epc,
            hart.cause,
            hart.tval,
            hart.vector,
            hart.intsyscr,
            hart.scratch,
            hart.corecfg,
        ]
    }
    fn matches(&self, hart: &Hart) -> bool {
        self.pc == hart.pc && self.x == hart.x && self.csr == Self::csr(hart)
    }
}

impl RepeatDetector {
    /// Forget the states seen so far.
    pub fn reset(&mut self) {
        self.reference = None;
        self.matched = None;
        self.limit = 0;
    }

    /// Compare the state after a backward jump and return the period in cycles
    /// once the state has repeated.
    pub fn visit(&mut self, hart: &Hart, cycles: u64) -> Option<u64> {
        if self.reference.as_ref().is_some_and(|r| r.matches(hart)) {
            if let Some((start, pfic)) = &self.matched
                && *pfic == hart.pfic
            {
                return Some(cycles - start);
            }
            self.matched = Some((cycles, hart.pfic.clone()));
            return None;
        }
        if self.reference.is_none() || self.visits == 0 {
            self.limit = (self.limit * 2).clamp(1, MAX_VISITS);
            self.visits = self.limit;
            self.matched = None;
            self.reference = Some(Registers {
                pc: hart.pc,
                x: hart.x,
                csr: Registers::csr(hart),
            });
        } else {
            self.visits -= 1;
        }
        None
    }
}
