mod decoder_match_full;
mod decoder_match_poc;
mod isa_spec;
mod isa_spec_runner;
#[path = "../support/secure_m33.rs"]
mod secure_m33;
mod toml_spec_coverage;

use secure_m33::SecureM33;

type CoreState = mimop_cortex_m::v7m::state::CpuState<SecureM33>;

#[derive(Clone, Debug, Default)]
pub struct CpuState(CoreState);

impl std::ops::Deref for CpuState {
    type Target = CoreState;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for CpuState {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl mimop_testkit::isa_spec::CpuSnapshot for CpuState {
    fn pc_byte_addr(&self) -> u64 {
        self.reg.pc() as u64
    }

    fn gpr(&self, index: usize) -> Option<u64> {
        if index < 13 {
            Some(self.reg.r[index] as u64)
        } else if index == 14 {
            Some(self.reg.lr() as u64)
        } else {
            None
        }
    }

    fn flag(&self, id: u8) -> Option<bool> {
        match id {
            0 => Some(self.reg.apsr.n),
            1 => Some(self.reg.apsr.z),
            2 => Some(self.reg.apsr.c),
            3 => Some(self.reg.apsr.v),
            _ => None,
        }
    }
}
