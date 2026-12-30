use super::*;
use mimop::state::SaveState;
use mimop_rp2040::bootrom::BootMode;
const SCHEMA_VERSION: u32 = <XiaoRp2040Wiring as Wiring>::SCHEMA_VERSION;
include!("state_tests.rs");
