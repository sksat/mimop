//! nucleo-l476rg board profile.
pub use mimop_stm32l476::board::*;
pub struct NucleoL476rgWiring;
impl Wiring for NucleoL476rgWiring {
    const ID: &'static str = "nucleo-l476rg";
    const LED_PIN: u8 = 5;
}
pub type NucleoL476rgSystem = Board<NucleoL476rgWiring>;
#[cfg(test)]
mod tests {
    use super::*;
    use mimop_core::{
        board::Board as _,
        state::{SaveState, peek_state_header},
    };
    struct Custom;
    impl Wiring for Custom {
        const ID: &'static str = "custom";
        const LED_PIN: u8 = 1;
        fn connect(_: &mut Board<Self>) {
            CONNECTED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
    static CONNECTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    #[test]
    fn wiring_selects_constructor_and_state_identity() {
        let board = Board::<Custom>::new();
        assert!(CONNECTED.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(board.board_name(), Custom::ID);
        assert_eq!(
            peek_state_header(&board.save_state().unwrap()).unwrap().id,
            Custom::ID
        );
    }
}
