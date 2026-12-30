//! Diagnostic counters for the `run_until` execution paths.

#[derive(Default)]
pub struct PathCounters {
    pub batched_ticks: u64,
    pub batch_exits: u64,
    pub sleep_ff_ticks: u64,
    pub poll_ff_ticks: u64,
    pub poll_proof_attempts: u64,
}

impl PathCounters {
    pub fn record_batch(&mut self, instructions: u64) {
        self.batch_exits += 1;
        if instructions > 1 {
            self.batched_ticks += instructions;
        }
    }

    pub fn record_sleep(&mut self, elapsed: u64) {
        if elapsed > 1 {
            self.sleep_ff_ticks += elapsed;
        }
    }
}
