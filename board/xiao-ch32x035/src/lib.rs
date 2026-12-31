//! xiao-ch32x035 board profile.
pub use mimop_ch32x035::board::*;
pub struct XiaoCh32x035Wiring;
impl Wiring for XiaoCh32x035Wiring {
    const USB: bool = true;
    const ID: &'static str = "xiao-ch32x035";
    const LED_PIN: u8 = 4;
}
pub type XiaoCh32x035 = Board<XiaoCh32x035Wiring>;
#[cfg(test)]
mod tests {
    use super::*;
    use mimop::{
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
