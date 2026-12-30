mod boot_config;
mod bridge;
pub use bridge::*;

pub(crate) fn builtin(name: &str) -> Result<Box<dyn crate::BuiltinBoard>, crate::BuildError> {
    Emulator::create(name, &Default::default()).map(|board| board as Box<dyn crate::BuiltinBoard>)
}
