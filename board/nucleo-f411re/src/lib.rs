//! Nucleo-F411RE board profile.
#[cfg(test)]
use mimop_core::{board::BoardSystem, rtt_poller::RttScanRange};
use mimop_stm32f4::nucleo::{Nucleo64F4, NucleoF411re};
pub type NucleoF411reSystem = Nucleo64F4<NucleoF411re>;

#[cfg(test)]
mod rtt_tests {
    use super::*;

    #[test]
    fn rtt_capability_round_trips_entire_f411_sram_window() {
        let mut board = NucleoF411reSystem::new();
        let cap = board.rtt_capability().unwrap();
        assert_eq!(cap.scan_range, RttScanRange::stm32f411re());
        for addr in [0x2000_0000, 0x2001_fff8] {
            assert_eq!(cap.memory.write_memory(addr, b"defmt-cb"), 8);
            let mut out = [0; 8];
            assert_eq!(cap.memory.read_memory(addr, &mut out), 8);
            assert_eq!(&out, b"defmt-cb");
        }
        let mut out = [0; 8];
        assert_eq!(cap.memory.read_memory(0x1fff_ffff, &mut out), 0);
        assert_eq!(cap.memory.write_memory(0x2002_0000, b"x"), 0);
    }

    #[test]
    fn rtt_capability_is_available_via_board_trait_object() {
        let mut board: Box<dyn BoardSystem> = Box::new(NucleoF411reSystem::new());
        assert_eq!(
            board.rtt_capability().unwrap().scan_range,
            RttScanRange::stm32f411re()
        );
    }
}

#[cfg(test)]
mod mmio_tests {
    use super::*;
    use mimop_core::board::MmioPolicy;

    #[test]
    fn board_forwards_mmio_policy_and_warning_records() {
        let mut board = NucleoF411reSystem::new();
        assert_eq!(board.mmio_policy(), Some(MmioPolicy::Strict));
        board.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        assert_eq!(board.mmio_policy(), Some(MmioPolicy::Lenient));

        board
            .soc_mut()
            .cpu_write32(0x4000_2800, 0xcafe_babe)
            .unwrap();
        assert_eq!(board.soc_mut().cpu_read32(0x4000_2800), Ok(0xcafe_babe));
        assert!(board.lenient_mmio_warnings().is_empty());
    }
}
