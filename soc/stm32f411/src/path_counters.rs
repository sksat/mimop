//! Diagnostic counters for the `run_until` execution paths.

#[derive(Default)]
pub(crate) struct PathCounters {
    pub(crate) batched_ticks: u64,
    pub(crate) batch_exits: u64,
    pub(crate) sleep_ff_ticks: u64,
    pub(crate) poll_ff_ticks: u64,
    pub(crate) poll_proof_attempts: u64,
}

impl PathCounters {
    pub(crate) fn record_batch(&mut self, instructions: u64) {
        self.batch_exits += 1;
        if instructions > 1 {
            self.batched_ticks += instructions;
        }
    }

    pub(crate) fn record_sleep(&mut self, elapsed: u64) {
        if elapsed > 1 {
            self.sleep_ff_ticks += elapsed;
        }
    }
}
