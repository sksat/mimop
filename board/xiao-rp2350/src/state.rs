use super::*;
use mimop::state::SaveState;
const SCHEMA_VERSION: u32 = <XiaoRp2350Wiring as Wiring>::SCHEMA_VERSION;
include!("state_tests.rs");
