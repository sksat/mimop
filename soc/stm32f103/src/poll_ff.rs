pub(crate) use mimop_cortex_m::mainline::poll_ff::{Backoff, fast_forward};

#[cfg(test)]
mod tests {
    use crate::{bus::Stm32f103Bus, scs::Scs};
    use mimop_core::{bus::AccessWidth, time::Tick};
    use mimop_cortex_m::mainline::poll_ff::poll_value;

    #[test]
    fn systick_countflag_one_is_not_pollable() {
        // PM0056 §4.5.1: an application CSR read clears COUNTFLAG.
        let bus = Stm32f103Bus::new(None);
        let mut scs = Scs::new();
        scs.write_at(0xe000_e014, 1, 0).unwrap();
        scs.write_at(0xe000_e010, 5, 0).unwrap();
        assert_eq!(
            poll_value(&bus, &scs, 0xe000_e010, AccessWidth::Word, Tick(0))
                .unwrap()
                .0,
            scs.read_at(0xe000_e010, 0).unwrap()
        );
        assert_eq!(
            poll_value(&bus, &scs, 0xe000_e010, AccessWidth::Word, Tick(0))
                .unwrap()
                .0
                & (1 << 16),
            0
        );
        assert!(poll_value(&bus, &scs, 0xe000_e010, AccessWidth::Word, Tick(2)).is_none());
        assert!(poll_value(&bus, &scs, 0xe000_e018, AccessWidth::Word, Tick(0)).is_none());
    }
}
