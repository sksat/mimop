use mimop_stm32h743::adc::Pad::{self, *};

/// One host channel per LQFP144 pad, shared by both MB1364 variants.
/// Channels 2–19 follow ADC1_INPn. PC2_C and PC3_C feed ADC3_INP0/1
/// directly and reach ADC1 through the SYSCFG switches. Channels 22–29
/// are 20 + ADC3 input number. PF13 and PF14 use ADC2_INP2 and INP6.
pub const ADC_PADS: [(u8, Pad); 28] = [
    (2, Pf11),
    (3, Pa6),
    (4, Pc4),
    (5, Pb1),
    (6, Pf12),
    (7, Pa7),
    (8, Pc5),
    (9, Pb0),
    (10, Pc0),
    (11, Pc1),
    (12, Pc2C),
    (13, Pc3C),
    (14, Pa2),
    (15, Pa3),
    (16, Pa0),
    (17, Pa1),
    (18, Pa4),
    (19, Pa5),
    (22, Pf9),
    (23, Pf7),
    (24, Pf5),
    (25, Pf3),
    (26, Pf10),
    (27, Pf8),
    (28, Pf6),
    (29, Pf4),
    (30, Pf13),
    (31, Pf14),
];

pub(super) fn index(channel: u8) -> Option<usize> {
    ADC_PADS.iter().position(|&(ch, _)| ch == channel)
}
