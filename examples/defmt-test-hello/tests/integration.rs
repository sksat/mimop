#![no_std]
#![no_main]
use cortex_m_rt as _;
use defmt_rtt as _;
use defmt_test_hello as _;

struct State {
    value: u32,
}

#[defmt_test::tests]
mod tests {
    #[init]
    fn init() -> super::State {
        super::State { value: 42 }
    }

    #[test]
    fn arithmetic() {
        assert_eq!(2 + 2, 4);
    }

    #[test]
    fn state_is_initialized(state: &mut super::State) {
        assert_eq!(state.value, 42);
    }

    #[cfg(feature = "fail")]
    #[test]
    fn intentional_failure() {
        panic!("intentional failure");
    }
}
