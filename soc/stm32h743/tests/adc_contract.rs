use mimop::time::Tick;
use mimop_stm32h743::adc::{Block::*, *};
const ISR: u32 = 0x0;
const IER: u32 = 0x4;
const CR: u32 = 0x8;
const CFGR: u32 = 0xc;
const CFGR2: u32 = 0x10;
const SMPR1: u32 = 0x14;
const SMPR2: u32 = 0x18;
const PCSEL: u32 = 0x1c;
const LTR1: u32 = 0x20;
const HTR1: u32 = 0x24;
const SQR1: u32 = 0x30;
const SQR2: u32 = 0x34;
const SQR3: u32 = 0x38;
const SQR4: u32 = 0x3c;
const DR: u32 = 0x40;
const JSQR: u32 = 0x4c;
const OFR1: u32 = 0x60;
const OFR2: u32 = 0x64;
const OFR3: u32 = 0x68;
const OFR4: u32 = 0x6c;
const JDR1: u32 = 0x80;
const JDR2: u32 = 0x84;
const JDR3: u32 = 0x88;
const JDR4: u32 = 0x8c;
const AWD2CR: u32 = 0xa0;
const AWD3CR: u32 = 0xa4;
const LTR2: u32 = 0xb0;
const HTR2: u32 = 0xb4;
const LTR3: u32 = 0xb8;
const HTR3: u32 = 0xbc;
const DIFSEL: u32 = 0xc0;
const CALFACT: u32 = 0xc4;
const CALFACT2: u32 = 0xc8;
const CSR: u32 = 0x300;
const CCR: u32 = 0x308;
const CDR: u32 = 0x30c;
const ADC2: u32 = 0x100;

const ADRDY: u32 = 1;
const EOSMP: u32 = 1 << 1;
const EOC: u32 = 1 << 2;
const EOS: u32 = 1 << 3;
const OVR: u32 = 1 << 4;
const JEOC: u32 = 1 << 5;
const JEOS: u32 = 1 << 6;
const AWD1: u32 = 1 << 7;
const AWD2: u32 = 1 << 8;
const AWD3: u32 = 1 << 9;
const LDORDY: u32 = 1 << 12;

const ADEN: u32 = 1;
const ADDIS: u32 = 1 << 1;
const ADSTART: u32 = 1 << 2;
const JADSTART: u32 = 1 << 3;
const ADSTP: u32 = 1 << 4;
const JADSTP: u32 = 1 << 5;
const ADCALLIN: u32 = 1 << 16;
const LINCALRDYW: u32 = 63 << 22;
const ADVREGEN: u32 = 1 << 28;
const DEEPPWD: u32 = 1 << 29;
const ADCALDIF: u32 = 1 << 30;
const ADCAL: u32 = 1 << 31;

const OVRMOD: u32 = 1 << 12;
const CONT: u32 = 1 << 13;
const AUTDLY: u32 = 1 << 14;
const DISCEN: u32 = 1 << 16;
const JDISCEN: u32 = 1 << 20;
const JAUTO: u32 = 1 << 25;
const JQDIS: u32 = 1 << 31;

const ROVSE: u32 = 1;
const JOVSE: u32 = 1 << 1;
const TROVS: u32 = 1 << 9;
const ROVSM: u32 = 1 << 10;
const RSHIFT1: u32 = 1 << 11;

const VREFEN: u32 = 1 << 22;
const TSEN: u32 = 1 << 23;
const VBATEN: u32 = 1 << 24;

const LINCALRDYW1: u32 = 1 << 22;
const SSATE: u32 = 1 << 31;
const DMA_ONE_SHOT: u32 = 1;
const DMA_CIRCULAR: u32 = 3;
const RES_POS: u32 = 2;
const EXTSEL_POS: u32 = 5;
const EXTEN_RISING: u32 = 1 << 10;
const TWO_RANKS: u32 = 1 << 17;
const AWD1SGL: u32 = 1 << 22;
const AWD1EN: u32 = 1 << 23;
const JAWD1EN: u32 = 1 << 24;
const OVSS_POS: u32 = 5;
const OSVR_POS: u32 = 16;
const LSHIFT_POS: u32 = 28;
const SQ1_POS: u32 = 6;
const SQ2_POS: u32 = 12;
const SQ16_POS: u32 = 6;
const JEXTSEL_POS: u32 = 2;
const JEXTEN_FALLING: u32 = 2 << 7;
const JSQ1_POS: u32 = 9;
const JSQ2_POS: u32 = 15;
const JSQ4_POS: u32 = 27;
const DUAL_COMBINED: u32 = 1;
const CKMODE_POS: u32 = 16;
const CKMODE_SYNC: u32 = 1 << CKMODE_POS;
const PRESC_POS: u32 = 18;

const UNMAPPED_OFFSET: u32 = 0x2c;
const UNIT_CLOCKS: Clocks = Clocks {
    bus: true,
    kernel: Some((1, 1)),
    sclk: Some((1, 1)),
};
fn clocked_adc() -> Adc {
    let mut a = Adc::default();
    a.set_cpu_hz(10_000_000, Tick(0));
    for b in [Adc12, Adc3] {
        a.set_clocks(b, UNIT_CLOCKS, Tick(0));
    }
    a
}
fn write_adc12(a: &mut Adc, o: u32, v: u32, t: u64) {
    assert_eq!(a.write(Adc12, o, v, !0, Tick(t)), Ok(None), "offset {o:x}")
}
fn read_adc12(a: &mut Adc, o: u32, t: u64) -> u32 {
    a.read(Adc12, o, Tick(t)).unwrap()
}
fn regulator_ready() -> Adc {
    let mut a = clocked_adc();
    write_adc12(&mut a, CR, ADVREGEN, 0);
    a.sync(Tick(100));
    a
}
fn enabled_adc() -> Adc {
    let mut a = regulator_ready();
    write_adc12(&mut a, CR, ADVREGEN | ADEN, 100);
    a.sync(Tick(120));
    a
}

#[test]
fn all_three_converters_reset_to_manual_defaults() {
    let mut a = clocked_adc();
    for (b, base) in [(Adc12, 0), (Adc12, ADC2), (Adc3, 0)] {
        for o in [
            ISR, IER, CR, CFGR, CFGR2, SMPR1, SMPR2, PCSEL, LTR1, HTR1, SQR1, SQR2, SQR3, SQR4, DR,
            JSQR, OFR1, OFR2, OFR3, OFR4, JDR1, JDR2, JDR3, JDR4, AWD2CR, AWD3CR, LTR2, HTR2, LTR3,
            HTR3, DIFSEL, CALFACT, CALFACT2, CSR, CCR,
        ] {
            assert_eq!(
                a.read(b, if o >= CSR { o } else { base + o }, Tick(0)),
                Ok(match o {
                    CR => DEEPPWD,
                    CFGR => JQDIS,
                    HTR1 | HTR2 | HTR3 => 0x3ffffff,
                    _ => 0,
                })
            );
        }
    }
}

#[test]
fn calibration_loads_linearity_words_and_deep_power_down_clears_them() {
    let mut a = clocked_adc();
    write_adc12(&mut a, CR, 0, 0);
    write_adc12(&mut a, CR, ADVREGEN, 0);
    assert_eq!(read_adc12(&mut a, ISR, 99), 0);
    assert_eq!(read_adc12(&mut a, ISR, 100), LDORDY);
    write_adc12(&mut a, CR, ADVREGEN | ADCAL, 100);
    assert_eq!(a.next_event(), Some(Tick(2660)));
    write_adc12(&mut a, CR, ADVREGEN | ADCAL | ADCALLIN | ADCALDIF, 2660);
    let t = 332680;
    assert_eq!(read_adc12(&mut a, CR, t - 1) & ADCAL, ADCAL);
    assert_eq!(read_adc12(&mut a, CR, t) & (LINCALRDYW | ADCAL), LINCALRDYW);
    assert_ne!(read_adc12(&mut a, CALFACT, t) & 2047, 0);
    assert_ne!(read_adc12(&mut a, CALFACT, t) >> 16, 0);
    write_adc12(&mut a, CR, ADVREGEN | LINCALRDYW | ADEN, t);
    for i in (0..6).rev() {
        let bit = LINCALRDYW1 << i;
        write_adc12(&mut a, CR, ADVREGEN | ADEN | (LINCALRDYW ^ bit), t + 20);
        assert_ne!(read_adc12(&mut a, CALFACT2, t + 20), 0);
        write_adc12(&mut a, CALFACT2, !0, t + 20);
        write_adc12(&mut a, CR, ADVREGEN | ADEN | LINCALRDYW, t + 20);
        write_adc12(&mut a, CR, ADVREGEN | ADEN | (LINCALRDYW ^ bit), t + 20);
        assert_eq!(
            read_adc12(&mut a, CALFACT2, t + 20),
            if i == 5 { 1023 } else { 0x3fffffff }
        );
        write_adc12(&mut a, CR, ADVREGEN | ADEN | LINCALRDYW, t + 20);
    }
    write_adc12(&mut a, CR, ADVREGEN | LINCALRDYW | ADEN | ADDIS, t + 20);
    write_adc12(&mut a, CR, (DEEPPWD) | LINCALRDYW, t + 20);
    assert_eq!(read_adc12(&mut a, CALFACT, t + 20), 0);
    assert_eq!(read_adc12(&mut a, CR, t + 20), DEEPPWD);
}

#[test]
fn enable_delay_tracks_resolution_and_clock_ratio() {
    for (res, bits) in [(0, 16), (1, 14), (2, 12), (3, 10), (5, 14), (6, 12), (7, 8)] {
        let mut a = regulator_ready();
        write_adc12(&mut a, CFGR, JQDIS | res << RES_POS, 100);
        a.set_clocks(
            Adc12,
            Clocks {
                kernel: Some((5, 3)),
                ..UNIT_CLOCKS
            },
            Tick(100),
        );
        write_adc12(&mut a, CR, ADVREGEN | ADEN, 100);
        let end = 100 + ((bits + 4) * 5u64).div_ceil(3);
        assert_eq!(read_adc12(&mut a, ISR, end - 1) & ADRDY, 0);
        assert_eq!(read_adc12(&mut a, ISR, end) & ADRDY, ADRDY);
    }
}

#[test]
fn reports_clock_above_boost_limit() {
    let mut a = regulator_ready();
    a.set_cpu_hz(64_000_000, Tick(100));
    assert_eq!(
        a.write(Adc12, CR, ADVREGEN | ADEN, !0, Tick(100)),
        Ok(Some(Limit::Boost))
    );
}

#[test]
fn enabled_adc_rejects_clock_and_differential_changes() {
    let mut a = enabled_adc();
    for (o, v) in [(CCR, CKMODE_SYNC), (DIFSEL, 1)] {
        assert_eq!(a.write(Adc12, o, v, !0, Tick(120)), Ok(Some(Limit::Locked)));
        write_adc12(&mut a, o, 0, 120);
    }
}
macro_rules! write_halts {
    ($name:ident,$a:expr,$o:expr,$v:expr,$msg:literal) => {
        #[test]
        fn $name() {
            let mut a = $a;
            assert_eq!(a.write(Adc12, $o, $v, !0, Tick(120)), Err($msg));
        }
    };
}
write_halts!(
    cannot_enable_regulator_in_deep_power_down,
    clocked_adc(),
    CR,
    DEEPPWD | ADVREGEN,
    "ADC ADVREGEN requires DEEPPWD cleared"
);
write_halts!(
    enable_requires_ready_regulator,
    clocked_adc(),
    CR,
    ADVREGEN | ADEN,
    "ADC regulator not ready before ADCAL/ADEN"
);
write_halts!(
    calibration_requires_disabled_adc,
    enabled_adc(),
    CR,
    ADVREGEN | ADCAL,
    "ADCAL requires ADEN cleared"
);
write_halts!(
    cannot_enable_during_calibration,
    {
        let mut a = regulator_ready();
        write_adc12(&mut a, CR, ADVREGEN | ADCAL, 100);
        a
    },
    CR,
    ADVREGEN | ADEN,
    "ADEN during ADCAL"
);
write_halts!(
    cannot_toggle_multiple_linearity_words,
    enabled_adc(),
    CR,
    ADVREGEN | ADEN | LINCALRDYW,
    "multiple ADC LINCALRDYW toggles"
);
write_halts!(
    start_requires_ready_adc,
    regulator_ready(),
    CR,
    ADVREGEN | ADSTART,
    "ADC start before ADRDY"
);
write_halts!(
    reserved_resolution_halts,
    {
        let mut a = regulator_ready();
        write_adc12(&mut a, CFGR, JQDIS | 4 << RES_POS, 100);
        a
    },
    CR,
    ADVREGEN | ADEN,
    "reserved ADC RES"
);
write_halts!(
    reserved_prescaler_halts,
    {
        let mut a = regulator_ready();
        write_adc12(&mut a, CCR, 12 << PRESC_POS, 100);
        a
    },
    CR,
    ADVREGEN | ADEN,
    "reserved ADC PRESC"
);
#[test]
fn revision_v_ckmode_one_accepts_divided_sclk() {
    let mut a = regulator_ready();
    write_adc12(&mut a, CCR, CKMODE_SYNC, 100);
    a.set_clocks(
        Adc12,
        Clocks {
            sclk: Some((2, 1)),
            ..UNIT_CLOCKS
        },
        Tick(100),
    );
    write_adc12(&mut a, CR, ADVREGEN | ADEN, 100);
    assert_eq!(a.next_event(), Some(Tick(140)));
}
write_halts!(
    enable_requires_running_clock,
    {
        let mut a = regulator_ready();
        a.set_clocks(
            Adc12,
            Clocks {
                kernel: None,
                ..UNIT_CLOCKS
            },
            Tick(100),
        );
        a
    },
    CR,
    ADVREGEN | ADEN,
    "ADC clock stopped"
);
#[test]
fn dual_data_read_halts() {
    assert_eq!(
        clocked_adc().read(Adc12, CDR, Tick(0)),
        Err("unsupported ADC dual data")
    );
}
write_halts!(
    unmapped_write_halts,
    clocked_adc(),
    UNMAPPED_OFFSET,
    0,
    "unknown ADC register"
);
fn adc_with_half_scale_input(cfgr: u32, cfgr2: u32) -> Adc {
    let mut a = enabled_adc();
    write_adc12(&mut a, PCSEL, 0xfffff, 120);
    write_adc12(&mut a, CFGR, JQDIS | cfgr, 120);
    write_adc12(&mut a, CFGR2, cfgr2, 120);
    a.set_pad(Pad::Pa0C, Some(1650), Tick(120));
    a
}
fn start_regular(a: &mut Adc, t: u64) {
    write_adc12(a, CR, ADVREGEN | ADEN | ADSTART, t)
}

#[test]
fn offset_shift_and_saturation_table217() {
    for (off, rows) in [
        (
            0x8000,
            [[32767, 16383, 32767], [0, 0, 0], [-32768, -16384, -32768]],
        ),
        (
            0x8020,
            [
                [32735, 16367, 32735],
                [-32, -16, -32],
                [-32800, -16400, -32768],
            ],
        ),
        (
            0x7ff0,
            [[32783, 16391, 32767], [16, 8, 16], [-32752, -16376, -32752]],
        ),
    ] {
        for (mv, row) in [3300, 1650, 0].into_iter().zip(rows) {
            for (mode, expected) in row.into_iter().enumerate() {
                let mut a = adc_with_half_scale_input(0, if mode == 1 { RSHIFT1 } else { 0 });
                a.set_pad(Pad::Pa0C, Some(mv), Tick(120));
                write_adc12(&mut a, OFR1, off | if mode == 2 { SSATE } else { 0 }, 120);
                start_regular(&mut a, 120);
                assert_eq!(read_adc12(&mut a, DR, 144) as i32, expected);
            }
        }
    }
}

#[test]
// RM0433 Tables 218–219.
fn watchdogs_compare_before_offset_at_each_resolution() {
    for (res, step) in [(0, 1), (5, 4), (6, 16), (3, 64), (7, 256)] {
        for watchdogs in [0, AWD1EN, JAWD1EN, AWD1EN | JAWD1EN] {
            for single_channel in [0, AWD1SGL] {
                for (command, enable) in [(ADSTART, AWD1EN), (JADSTART, JAWD1EN)] {
                    let mut a =
                        adc_with_half_scale_input((res << RES_POS) | watchdogs | single_channel, 0);
                    for o in [HTR1, HTR2, HTR3] {
                        write_adc12(&mut a, o, 32768 - step, 120)
                    }
                    for o in [AWD2CR, AWD3CR] {
                        write_adc12(&mut a, o, 1, 120)
                    }
                    write_adc12(&mut a, OFR1, 32768, 120);
                    write_adc12(&mut a, IER, AWD1 | AWD2 | AWD3, 120);
                    write_adc12(&mut a, CR, ADVREGEN | ADEN | command, 120);
                    assert_eq!(
                        read_adc12(&mut a, ISR, 144) & (AWD1 | AWD2 | AWD3),
                        AWD2 | AWD3 | if watchdogs & enable != 0 { AWD1 } else { 0 }
                    );
                    assert!(a.irq(Adc12));
                }
            }
        }
    }
}

#[test]
fn oversampling_subtracts_offset_before_shifting() {
    // 1024 full-scale samples less a known offset give the accumulator in Figure 182.
    for (shift, expected) in [(0, 0x3ffe258), (10, 0xfff9)] {
        let mut a = adc_with_half_scale_input(0, ROVSE | (1023 << OSVR_POS) | (shift << OVSS_POS));
        a.set_pad(Pad::Pa0C, Some(3300), Tick(120));
        write_adc12(&mut a, OFR1, 65535 * 1024 - 0x3ffe258, 120);
        start_regular(&mut a, 120);
        assert_eq!(read_adc12(&mut a, ISR, 20603) & EOC, 0);
        assert_eq!(read_adc12(&mut a, DR, 20604), expected);
    }
}

#[test]
fn input_latched_at_end_of_sampling() {
    let mut a = adc_with_half_scale_input(0, 0);
    start_regular(&mut a, 120);
    a.set_pad(Pad::Pa0C, Some(3300), Tick(126));
    a.set_pad(Pad::Pa0C, None, Tick(127));
    assert_eq!(read_adc12(&mut a, ISR, 127) & (EOSMP | EOC), EOSMP);
    assert_eq!(read_adc12(&mut a, DR, 144), 65535);
}

#[test]
fn analog_switch_connects_negative_input() {
    let mut a = regulator_ready();
    a.set_pad(Pad::Pa0, Some(3300), Tick(100));
    a.set_switches(true, false, false, false, Tick(100));
    write_adc12(&mut a, DIFSEL, 2, 100);
    write_adc12(&mut a, PCSEL, 3, 100);
    write_adc12(&mut a, SQR1, 1 << SQ1_POS, 100);
    write_adc12(&mut a, CR, ADVREGEN | ADEN, 100);
    start_regular(&mut a, 120);
    assert_eq!(read_adc12(&mut a, DR, 144), 0);
    a.set_switches(false, false, false, false, Tick(144));
    start_regular(&mut a, 144);
    assert_eq!(read_adc12(&mut a, DR, 168), 32768);
}

#[test]
fn missing_preselection_reports_and_samples_zero() {
    let mut a = adc_with_half_scale_input(0, 0);
    write_adc12(&mut a, PCSEL, 0, 120);
    assert_eq!(
        a.write(Adc12, CR, ADVREGEN | ADEN | ADSTART, !0, Tick(120)),
        Ok(Some(Limit::MissingPcsel))
    );
    assert_eq!(read_adc12(&mut a, DR, 144), 0);
}

#[test]
fn eos_follows_the_fifo_head_on_reads_and_w1c() {
    for clear in [false, true] {
        let mut a = adc_with_half_scale_input(DMA_CIRCULAR, 0);
        write_adc12(&mut a, SQR1, 3 | 1 << SQ2_POS, 120);
        start_regular(&mut a, 120);
        assert_eq!(read_adc12(&mut a, CR, 204) & ADSTART, 0);
        for (rank, value) in [32768, 0, 32768, 32768].into_iter().enumerate() {
            assert_eq!(a.peek(Adc12, DR, Tick(204)), Ok(value));
            assert!(a.request(0));
            assert_eq!(
                read_adc12(&mut a, ISR, 204) & (EOC | EOS),
                if rank == 3 { EOC | EOS } else { EOC }
            );
            if clear {
                write_adc12(&mut a, ISR, EOC, 204);
            } else {
                assert_eq!(read_adc12(&mut a, DR, 204), value);
            }
        }
        assert!(!a.request(0));
        assert_eq!(read_adc12(&mut a, ISR, 204) & (EOC | EOS), EOS);
        // HAL polling acknowledges EOC before GetValue reads DR.
        assert_eq!(read_adc12(&mut a, DR, 204), 32768);
    }
}

#[test]
fn discarded_last_rank_cannot_raise_eos() {
    let mut a = adc_with_half_scale_input(DMA_CIRCULAR, 0);
    write_adc12(&mut a, SQR1, 8, 120);
    start_regular(&mut a, 120);
    assert_eq!(read_adc12(&mut a, ISR, 304) & (EOS | OVR), OVR);
    for _ in 0..8 {
        read_adc12(&mut a, DR, 304);
    }
    assert_eq!(read_adc12(&mut a, ISR, 304) & (EOS | EOC), 0);
}

#[test]
fn restart_preserves_unread_words_until_disable() {
    let mut a = adc_with_half_scale_input(DMA_CIRCULAR, 0);
    write_adc12(&mut a, SQR1, 1 | 1 << SQ2_POS, 120);
    start_regular(&mut a, 120);
    write_adc12(&mut a, ISR, EOC, 164);
    start_regular(&mut a, 164);
    assert_eq!(read_adc12(&mut a, DR, 208), 0);
    assert!(a.request(0));
    write_adc12(&mut a, CR, ADVREGEN | ADEN | ADDIS, 208);
    assert!(!a.request(0));
    assert_eq!(read_adc12(&mut a, ISR, 208) & EOC, 0);
}

#[test]
fn overrun_blocks_dma_until_cleared() {
    for mode in [0, OVRMOD] {
        let mut a = adc_with_half_scale_input(CONT | DMA_CIRCULAR | mode, 0);
        start_regular(&mut a, 120);
        a.set_pad(Pad::Pa0C, None, Tick(144));
        let end = if mode == 0 { 304 } else { 164 };
        assert_eq!(read_adc12(&mut a, ISR, end - 1) & OVR, 0);
        assert_ne!(read_adc12(&mut a, ISR, end) & OVR, 0);
        assert!(!a.request(0));
        assert_eq!(
            read_adc12(&mut a, DR, end),
            if mode == 0 { 32768 } else { 0 }
        );
        write_adc12(&mut a, ISR, OVR, end);
        assert_eq!(a.request(0), mode == 0);
    }
}

#[test]
fn one_shot_stops_requests_until_restart() {
    for cont in [0, CONT] {
        let mut a = adc_with_half_scale_input(cont | DMA_ONE_SHOT, 0);
        start_regular(&mut a, 120);
        a.sync(Tick(144));
        assert!(a.request(0));
        a.dma_done(0);
        assert_eq!(read_adc12(&mut a, ISR, 144) & (EOC | EOS), EOS);
        assert!(!a.request(0));
        assert_eq!(a.next_event(), None);
        assert_eq!(
            read_adc12(&mut a, CR, 200) & ADSTART,
            if cont != 0 { ADSTART } else { 0 }
        );
        if cont != 0 {
            write_adc12(&mut a, CR, ADVREGEN | ADEN | ADSTART | ADSTP, 200)
        }
        start_regular(&mut a, 200);
        a.sync(Tick(224));
        assert!(a.request(0));
    }
}

#[test]
fn discontinuous_scan_pauses_between_subgroups() {
    let mut a = adc_with_half_scale_input(DISCEN | TWO_RANKS, 0);
    write_adc12(&mut a, SQR1, 2, 120);
    start_regular(&mut a, 120);
    assert_eq!(read_adc12(&mut a, CR, 164) & ADSTART, 0);
    assert_eq!(read_adc12(&mut a, ISR, 164) & EOS, 0);
    start_regular(&mut a, 164);
    // The subgroup has finished, but two older words precede the EOS word.
    assert_eq!(read_adc12(&mut a, ISR, 188) & EOS, 0);
    read_adc12(&mut a, DR, 188);
    read_adc12(&mut a, DR, 188);
    assert_ne!(read_adc12(&mut a, ISR, 188) & EOS, 0);
}

#[test]
fn auto_delay_waits_for_eoc_clear() {
    let mut a = adc_with_half_scale_input(CONT | AUTDLY, 0);
    start_regular(&mut a, 120);
    a.sync(Tick(200));
    assert_eq!(a.next_event(), None);
    write_adc12(&mut a, ISR, EOC, 200);
    assert_eq!(read_adc12(&mut a, ISR, 220) & EOC, EOC);
    assert_eq!(read_adc12(&mut a, DR, 220), 32768);
    assert_eq!(a.next_event(), Some(Tick(223)));
}

#[test]
fn injected_preemption_resumes_or_restarts_oversampling() {
    for (os, end) in [
        (ROVSE, 236),
        (ROVSE | ROVSM, 256),
        (ROVSE | JOVSE | ROVSM, 316),
    ] {
        let mut a = adc_with_half_scale_input(0, os | 3 << OSVR_POS);
        start_regular(&mut a, 120);
        write_adc12(&mut a, CR, ADVREGEN | ADEN | ADSTART | JADSTART, 150);
        assert_eq!(read_adc12(&mut a, ISR, end - 1) & EOC, 0);
        assert_eq!(read_adc12(&mut a, DR, end), 4 * 32768);
        assert_eq!(
            read_adc12(&mut a, JDR1, end),
            if os & JOVSE != 0 { 4 * 32768 } else { 32768 }
        );
    }
}

#[test]
fn injected_ranks_fill_separate_data_registers() {
    let mut a = adc_with_half_scale_input(0, 0);
    write_adc12(&mut a, JSQR, 3 | 1 << JSQ2_POS | 1 << JSQ4_POS, 120);
    write_adc12(&mut a, CR, ADVREGEN | ADEN | JADSTART, 120);
    assert_eq!(
        read_adc12(&mut a, ISR, 204) & (EOSMP | JEOC | JEOS),
        JEOC | JEOS
    );
    for (o, v) in [(JDR1, 32768), (JDR2, 0), (JDR3, 32768), (JDR4, 0)] {
        assert_eq!(read_adc12(&mut a, o, 204), v)
    }
    assert_eq!(read_adc12(&mut a, ISR, 204) & (JEOC | JEOS), JEOS);
}
macro_rules! regular_start_halts {
    ($name:ident,$cfg:expr,$os:expr,$msg:literal) => {
        write_halts!(
            $name,
            adc_with_half_scale_input($cfg, $os),
            CR,
            ADVREGEN | ADEN | ADSTART,
            $msg
        );
    };
}

regular_start_halts!(reserved_ovss, 0, 12 << OVSS_POS, "unsupported ADC OVSS");
regular_start_halts!(
    joint_oversampling_requires_restart_mode,
    0,
    ROVSE | JOVSE,
    "unsupported ADC oversampling combination"
);
regular_start_halts!(
    offset_shift_rejects_twelve_bit_resolution,
    2 << RES_POS,
    RSHIFT1,
    "unsupported ADC offset format"
);
#[test]
fn discontinuous_mode_takes_priority_over_continuous() {
    let mut a = adc_with_half_scale_input(CONT | DISCEN | TWO_RANKS, 0);
    start_regular(&mut a, 120);
    assert_eq!(read_adc12(&mut a, CR, 144) & ADSTART, 0);
}
write_halts!(
    saturation_and_offset_shift_conflict,
    {
        let mut a = adc_with_half_scale_input(0, RSHIFT1);
        write_adc12(&mut a, OFR1, SSATE | 1, 120);
        a
    },
    CR,
    ADVREGEN | ADEN | ADSTART,
    "unsupported ADC offset format"
);
write_halts!(
    dual_mode_start_halts,
    {
        let mut a = regulator_ready();
        write_adc12(&mut a, CCR, DUAL_COMBINED, 100);
        write_adc12(&mut a, CR, ADVREGEN | ADEN, 100);
        a
    },
    CR,
    ADVREGEN | ADEN | ADSTART,
    "unsupported ADC dual mode"
);
write_halts!(
    out_of_range_channel_halts,
    {
        let mut a = enabled_adc();
        write_adc12(&mut a, SQR1, 20 << SQ1_POS, 120);
        a
    },
    CR,
    ADVREGEN | ADEN | ADSTART,
    "ADC channel out of range"
);
write_halts!(
    differential_requires_negative_pad,
    {
        let mut a = regulator_ready();
        write_adc12(&mut a, DIFSEL, 1, 100);
        write_adc12(&mut a, CR, ADVREGEN | ADEN, 100);
        a
    },
    CR,
    ADVREGEN | ADEN | ADSTART,
    "ADC channel without negative pad"
);
#[test]
fn adc2_disconnected_dac_reads_zero() {
    let mut a = clocked_adc();
    write_adc12(&mut a, ADC2 + CR, ADVREGEN, 0);
    write_adc12(&mut a, ADC2 + CR, ADVREGEN | ADEN, 100);
    write_adc12(&mut a, ADC2 + PCSEL, 1 << 16, 120);
    write_adc12(&mut a, ADC2 + SQR1, 16 << SQ1_POS, 120);
    write_adc12(&mut a, ADC2 + CR, ADVREGEN | ADEN | ADSTART, 120);
    assert_eq!(read_adc12(&mut a, ADC2 + DR, 160), 0);
}

#[test]
fn adc3_internal_channels_require_matching_enable() {
    for ch in 17..20 {
        for enabled in [false, true] {
            let mut a = clocked_adc();
            for (o, v, t) in [
                (
                    CCR,
                    if enabled {
                        [VBATEN, TSEN, VREFEN][ch as usize - 17]
                    } else {
                        0
                    },
                    0,
                ),
                (CR, ADVREGEN, 0),
                (CR, ADVREGEN | ADEN, 100),
                (SQR1, ch << SQ1_POS, 120),
            ] {
                assert_eq!(a.write(Adc3, o, v, !0, Tick(t)), Ok(None));
            }
            let result = a.write(Adc3, CR, ADVREGEN | ADEN | ADSTART, !0, Tick(120));
            if enabled {
                assert_eq!(result, Ok(None));
                assert_eq!(
                    a.read(Adc3, DR, Tick(144)),
                    Ok([825, 620, 1216][ch as usize - 17] * 65536 / 3300)
                )
            } else {
                assert_eq!(result, Err("ADC internal channel disabled"))
            }
        }
    }
}

#[test]
fn burst_requires_four_samples() {
    let mut a = adc_with_half_scale_input(CONT | DMA_CIRCULAR, 0);
    start_regular(&mut a, 120);
    a.sync(Tick(204));
    assert!(a.burst_request(0));
    read_adc12(&mut a, DR, 204);
    assert!(!a.burst_request(0));
}
// RM0433 tables 212–213. Regular groups see ADC1R/3R, injected groups ADC2R/4R.
#[test]
fn hrtim_regular_pulses() {
    for i in 0..2 {
        let mut a = adc_with_half_scale_input(EXTEN_RISING | (16 + i) << EXTSEL_POS, 0);
        start_regular(&mut a, 120);
        a.hrtim_edges(2 << (2 * i), Tick(121));
        assert_eq!(a.next_event(), None);
        a.hrtim_edges(1 << (2 * i), Tick(122));
        assert_eq!(read_adc12(&mut a, DR, 146), 32768);
    }
}
// RM0433 table 212. LPTIM1..3 can trigger conversions without a GPIO route.
#[test]
fn lptim_adc_selectors_are_independent() {
    for i in 0..3 {
        let mut a = adc_with_half_scale_input(EXTEN_RISING | (18 + i) << EXTSEL_POS, 0);
        start_regular(&mut a, 120);
        a.lptim_edge((i as usize + 1) % 3, 1, Tick(121));
        assert_eq!(a.next_event(), None);
        a.lptim_edge(i as usize, 1, Tick(122));
        assert_eq!(read_adc12(&mut a, DR, 146), 32768);
    }
}
regular_start_halts!(
    reserved,
    EXTEN_RISING | 21 << EXTSEL_POS,
    0,
    "reserved ADC trigger"
);
const EXTI11_RISING: u32 = EXTEN_RISING | (6 << EXTSEL_POS);
const EXTI15_FALLING: u32 = JEXTEN_FALLING | (6 << JEXTSEL_POS);
#[test]
fn auto_delay_gates_external_regular_and_injected_sequences() {
    for disc in [false, true] {
        let mut a = adc_with_half_scale_input(
            EXTI11_RISING
                | AUTDLY
                | if disc {
                    JDISCEN | DISCEN | TWO_RANKS
                } else {
                    0
                },
            0,
        );
        write_adc12(&mut a, SQR1, 2, 120);
        write_adc12(&mut a, JSQR, EXTI15_FALLING | 1, 120);
        write_adc12(&mut a, CR, ADVREGEN | ADEN | ADSTART | JADSTART, 120);
        a.exti_edge(11, 2, Tick(120));
        assert_eq!(a.next_event(), None);
        a.exti_edge(11, 1, Tick(120));
        a.sync(Tick(144));
        assert_eq!(a.next_event(), None);
        a.exti_edge(15, 2, Tick(144));
        a.sync(Tick(168));
        if disc {
            a.exti_edge(15, 2, Tick(168));
        }
        let t = if disc { 192 } else { 188 };
        assert_eq!(read_adc12(&mut a, ISR, t) & (EOC | JEOS), EOC | JEOS);
        a.exti_edge(15, 2, Tick(t));
        assert_eq!(a.next_event(), None);
        read_adc12(&mut a, DR, t);
        assert_eq!(a.next_event(), Some(Tick(t + 3)));
        assert_eq!(read_adc12(&mut a, ISR, t + 20) & EOC, EOC);
    }
}

#[test]
fn injected_preemption_restarts_triggered_oversampling() {
    let mut a = adc_with_half_scale_input(EXTI11_RISING, (3 << OSVR_POS) | ROVSE | ROVSM | TROVS);
    write_adc12(&mut a, JSQR, EXTI15_FALLING, 120);
    write_adc12(&mut a, CR, ADVREGEN | ADEN | ADSTART | JADSTART, 120);
    a.exti_edge(11, 1, Tick(120));
    a.exti_edge(11, 1, Tick(144));
    a.exti_edge(15, 2, Tick(150));
    a.sync(Tick(176));
    assert_eq!(a.next_event(), Some(Tick(179)));
    for t in [196, 220, 244] {
        assert_eq!(read_adc12(&mut a, ISR, t) & EOC, 0);
        a.exti_edge(11, 1, Tick(t))
    }
    assert_eq!(read_adc12(&mut a, DR, 268), 131072);
}

#[test]
fn tim3_trgo_starts_regular_conversion() {
    use mimop_stm32h743::tim::{Tim, TimId, reg::*};
    let mut timers = TimId::ALL.map(Tim::new);
    let i = TimId::Tim3 as usize;
    let mut a = adc_with_half_scale_input(EXTEN_RISING | 4 << EXTSEL_POS, 0);
    start_regular(&mut a, 120);
    assert!(a.watches(i));
    assert!(!a.watches(0));
    let t = &mut timers[i];
    t.set_clock(true, 1, Tick(120));
    for (o, v) in [(CR2, 32), (ARR, 9), (CR1, 1)] {
        assert_eq!(t.write(o, v, !0, Tick(120)), None)
    }
    let due = a.trigger_deadline(&timers).unwrap();
    let (_, e) = timers[i].sync_edges(due);
    a.timer_edges(i, e, due);
    assert_eq!(read_adc12(&mut a, DR, due.0 + 24), 32768);
}

#[test]
fn pending_trigger_waits_for_jeos() {
    let mut a = adc_with_half_scale_input(EXTI11_RISING | AUTDLY, 0);
    write_adc12(&mut a, JSQR, EXTI15_FALLING, 120);
    write_adc12(&mut a, CR, ADVREGEN | ADEN | ADSTART | JADSTART, 120);
    a.exti_edge(15, 2, Tick(120));
    a.exti_edge(11, 1, Tick(125));
    a.sync(Tick(160));
    assert_eq!(a.next_event(), None);
    write_adc12(&mut a, ISR, JEOS, 160);
    assert_eq!(read_adc12(&mut a, DR, 180), 32768);
}

#[test]
fn clock_stop_and_change() {
    let mut a = clocked_adc();
    write_adc12(&mut a, PCSEL, 1, 0);
    write_adc12(&mut a, CR, ADVREGEN, 0);
    a.set_cpu_hz(20_000_000, Tick(50));
    assert_eq!(a.next_event(), Some(Tick(150)));
    a.set_cpu_hz(10_000_000, Tick(150));
    for (cmd, len) in [
        (ADCAL, 2560),
        (ADEN, 20),
        (ADEN | ADSTART, 4),
        (0, 3),
        (0, 17),
    ] {
        let now = if cmd == ADCAL {
            150
        } else {
            a.next_event().unwrap().0
        };
        if cmd != 0 {
            write_adc12(&mut a, CR, ADVREGEN | cmd, now)
        } else {
            a.sync(Tick(now))
        }
        a.set_clocks(
            Adc12,
            Clocks {
                kernel: None,
                ..UNIT_CLOCKS
            },
            Tick(now + 1),
        );
        assert_eq!(a.next_event(), None);
        a.set_clocks(
            Adc12,
            Clocks {
                kernel: Some((2, 1)),
                ..UNIT_CLOCKS
            },
            Tick(now + 51),
        );
        assert_eq!(a.next_event(), Some(Tick(now + 51 + 2 * (len - 1))));
        let due = a.next_event().unwrap();
        a.set_clocks(Adc12, UNIT_CLOCKS, Tick(due.0 - 2));
    }
}

#[test]
fn fractional_clock_does_not_drift_over_100000_conversions() {
    let mut a = adc_with_half_scale_input(CONT, 0);
    a.set_clocks(
        Adc12,
        Clocks {
            kernel: Some((7, 3)),
            ..UNIT_CLOCKS
        },
        Tick(120),
    );
    start_regular(&mut a, 120);
    for n in 1..=100000 {
        for _ in 0..if n == 1 { 2 } else { 1 } {
            a.sync(a.next_event().unwrap())
        }
        let end = Tick(120 + ((4 + 20 * n) * 7u64).div_ceil(3));
        assert_eq!(a.next_event(), Some(end));
        a.sync(end);
    }
}

#[test]
fn next_event_does_not_wrap_at_tick_limit() {
    let mut a = adc_with_half_scale_input(CONT, 0);
    start_regular(&mut a, u64::MAX - 24);
    a.sync(Tick(u64::MAX));
    assert_eq!(a.next_event(), None);
    assert!(a.valid(Tick(u64::MAX), [UNIT_CLOCKS; 2]));
}

#[test]
fn validation_rejects_stale_time_wrong_clocks_and_invalid_phase_lengths() {
    let mut a = adc_with_half_scale_input(0, 0);
    start_regular(&mut a, 120);
    assert!(!a.valid(Tick(119), [UNIT_CLOCKS; 2]));
    assert!(!a.valid(Tick(120), [Clocks::default(); 2]));
    for (field, value) in [("remaining", 0), ("remaining", 330021)] {
        let mut v = serde_json::to_value(&a).unwrap();
        v["units"][0][field] = value.into();
        assert!(
            !serde_json::from_value::<Adc>(v)
                .unwrap()
                .valid(Tick(120), [UNIT_CLOCKS; 2])
        );
    }
}
use proptest::prelude::*;
fn continuous_dma_adc(n: u64, d: u64, os: u32) -> Adc {
    let mut a = adc_with_half_scale_input(CONT | DMA_CIRCULAR, os);
    a.set_cpu_hz(1_000_000, Tick(120));
    a.set_clocks(
        Adc12,
        Clocks {
            kernel: Some((n, d)),
            ..UNIT_CLOCKS
        },
        Tick(120),
    );
    start_regular(&mut a, 120);
    a
}
proptest! {
    #[test]
    fn tick_and_event_stepping_agree(n in 1..21u64, d in 1..12u64, os in 0..8u32, end in 150..1500u64) {
        let mut a = continuous_dma_adc(n, d, ROVSE | os << OSVR_POS);
        let mut b = a.clone();
        for t in 121..=end {
            a.sync(Tick(t))
        }
        while let Some(t) = b.next_event().filter(|t| t.0 <= end) {
            b.sync(t)
        }
        b.sync(Tick(end));
        prop_assert_eq!(
            serde_json::to_vec(&a).unwrap(),
            serde_json::to_vec(&b).unwrap()
        );
    }
    #[test]
    fn restored_scan_matches_uninterrupted_run(n in 1..11u64, d in 1..11u64, mid in 120..700u64) {
        let mut a = continuous_dma_adc(n, d, ROVSE|JOVSE|ROVSM | 3 << OSVR_POS);
        let mut b = a.clone();
        write_adc12(&mut a, CR, ADVREGEN | ADEN | ADSTART | JADSTART, 120);
        write_adc12(&mut b, CR, ADVREGEN | ADEN | ADSTART | JADSTART, 120);
        b.sync(Tick(mid));
        let mut b: Adc = serde_json::from_slice(&serde_json::to_vec(&b).unwrap()).unwrap();
        let clocks = [
            Clocks {
                kernel: Some((n, d)),
                ..UNIT_CLOCKS
            },
            UNIT_CLOCKS,
        ];
        prop_assert!(b.valid(Tick(mid), clocks));
        a.sync(Tick(1001));
        b.sync(Tick(1001));
        prop_assert_eq!(
            serde_json::to_vec(&a).unwrap(),
            serde_json::to_vec(&b).unwrap()
        );
    }
    #[test]
    fn reachable_states_validate(ops in prop::collection::vec((0..18usize, any::<u32>(), 0..50u64), 1..100)) {
        let mut a = adc_with_half_scale_input(CONT | DMA_CIRCULAR, 0);
        let mut t = 120;
        start_regular(&mut a, t);
        for (op, v, delta) in ops {
            t += delta;
            let now = Tick(t);
            match op {
                0..=6 => {
                    let _ = a.write(Adc12, CR, ADVREGEN | ADEN | [0, ADSTART, JADSTART, ADSTART|JADSTART, ADSTP, JADSTP, ADDIS][op], !0, now);
                }
                7 => {
                    a.sync(now);
                    a.dma_done(0)
                }
                8 => {
                    read_adc12(&mut a, DR, t);
                }
                9 => a.exti_edge(11, 1, now),
                10 => a.set_pad(Pad::Pa0C, Some(v), now),
                _ => {
                    let _ = a.write(Adc12, [ISR, CFGR, CFGR2, PCSEL, SQR1, JSQR, OFR1][op - 11], v, !0, now);
                }
            }
            prop_assert!(a.valid(now, [UNIT_CLOCKS; 2]));
        }
    }
}

#[test]
fn svd_reset_exceptions() {
    let xml = include_str!("../../../third_party/cmsis-svd-stm32/stm32h7/STM32H743.svd");
    let doc = roxmltree::Document::parse(xml).unwrap();
    let mut a = clocked_adc();
    let adc = doc
        .descendants()
        .find(|n| {
            n.has_tag_name("peripheral")
                && n.children()
                    .any(|c| c.has_tag_name("name") && c.text() == Some("ADC3"))
        })
        .unwrap();
    for reg in adc.descendants().filter(|n| n.has_tag_name("register")) {
        let field = |tag: &str| {
            u32::from_str_radix(
                reg.children()
                    .find(|c| c.has_tag_name(tag))
                    .unwrap()
                    .text()
                    .unwrap()
                    .trim_start_matches("0x"),
                16,
            )
            .unwrap()
        };
        let o = field("addressOffset");
        // RM0433 §25.6 overrides the SVD's older power, queue and threshold defaults.
        assert_eq!(
            a.read(Adc3, o, Tick(0)).unwrap() != field("resetValue"),
            matches!(o, CR | CFGR | LTR1 | HTR1 | HTR2 | HTR3)
        );
    }
}

#[test]
fn sixteen_rank_scan_sets_eos_only_on_final_rank() {
    let mut a = adc_with_half_scale_input(0, 0);
    write_adc12(&mut a, SQR1, 15, 120);
    write_adc12(&mut a, SQR4, 1 << SQ16_POS, 120);
    start_regular(&mut a, 120);
    for n in 0..16 {
        let t = 144 + 20 * n;
        assert_eq!(read_adc12(&mut a, DR, t), if n == 15 { 0 } else { 32768 });
        assert_eq!(
            read_adc12(&mut a, ISR, t) & EOS,
            if n == 15 { EOS } else { 0 }
        );
    }
}

#[test]
fn active_scan_locks_configuration_but_accepts_byte_stop_command() {
    let mut a = adc_with_half_scale_input(0, 0);
    start_regular(&mut a, 120);
    for o in [
        IER, CFGR, CFGR2, SMPR1, PCSEL, SQR1, OFR1, DIFSEL, CALFACT, CCR,
    ] {
        let v = read_adc12(&mut a, o, 121);
        write_adc12(&mut a, o, v, 121);
        let change = match o {
            IER => EOC,
            CFGR => 1 << RES_POS,
            CCR => CKMODE_SYNC,
            _ => 1,
        };
        assert_eq!(
            a.write(Adc12, o, v ^ change, !0, Tick(121)),
            Ok(Some(Limit::Locked))
        );
        assert_eq!(read_adc12(&mut a, o, 121), v);
    }
    assert_eq!(a.write(Adc12, CR, ADSTP, 255, Tick(122)), Ok(None));
    assert_eq!(read_adc12(&mut a, CR, 122), ADVREGEN | ADEN);
    assert_eq!(a.next_event(), None);
}

#[test]
fn signed_shift_and_priority() {
    let mut a = adc_with_half_scale_input(7 << RES_POS, 7 << LSHIFT_POS);
    write_adc12(&mut a, OFR2, 0xff00, 120);
    write_adc12(&mut a, OFR3, 0x100, 120);
    start_regular(&mut a, 120);
    assert_eq!(read_adc12(&mut a, DR, 136) as i32, -127 << 7);
}

#[test]
fn large_continuous_jump() {
    for cfg in [CONT, CONT | OVRMOD] {
        let mut a = adc_with_half_scale_input(cfg, 0);
        start_regular(&mut a, 120);
        a.sync(Tick(u64::MAX));
        assert!(a.valid(Tick(u64::MAX), [UNIT_CLOCKS; 2]));
        assert_eq!(
            read_adc12(&mut a, ISR, u64::MAX) & (EOC | EOS | OVR),
            EOC | EOS | OVR
        );
    }
}

#[test]
fn reconfigure_between_discontinuous_starts() {
    let mut a = adc_with_half_scale_input(DISCEN, 0);
    write_adc12(&mut a, SQR1, 1 | (1 << SQ2_POS), 120);
    start_regular(&mut a, 120);
    assert_eq!(read_adc12(&mut a, DR, 144), 32768);
    write_adc12(&mut a, SQR1, 1 | (1 << SQ2_POS) | (1 << SQ1_POS), 144);
    write_adc12(&mut a, SQR1, 1 | (1 << SQ2_POS), 144);
    start_regular(&mut a, 144);
    assert_eq!(read_adc12(&mut a, DR, 168), 32768);
}

#[test]
fn deep_power_down_disables_ldo() {
    let mut a = regulator_ready();
    write_adc12(&mut a, CR, DEEPPWD | ADVREGEN, 100);
    assert_eq!(read_adc12(&mut a, CR, 100), DEEPPWD);
    assert_eq!(read_adc12(&mut a, ISR, 100) & LDORDY, 0);
}

#[test]
fn invalid_injected_shift_write_preserves_previous_format() {
    let mut a = adc_with_half_scale_input(0, JOVSE);
    write_adc12(&mut a, CR, ADVREGEN | ADEN | JADSTART, 120);
    assert_eq!(
        a.write(Adc12, CFGR2, JOVSE | 15 << OVSS_POS, !0, Tick(121)),
        Err("unsupported ADC OVSS")
    );
    assert_eq!(read_adc12(&mut a, CFGR2, 121), JOVSE);
}

#[test]
fn adc2_common_status_and_reset() {
    let mut a = clocked_adc();
    a.set_pad(Pad::Pf13, Some(3300), Tick(0));
    a.reset(Adc12, Tick(0));
    for (o, v, t) in [
        (CR, ADVREGEN, 0),
        (CR, ADVREGEN | ADEN, 100),
        (PCSEL, 1 << 2, 120),
        (SQR1, 2 << SQ1_POS, 120),
        (IER, EOC, 120),
        (CR, ADVREGEN | ADEN | ADSTART, 120),
    ] {
        write_adc12(&mut a, ADC2 + o, v, t)
    }
    assert_eq!(
        read_adc12(&mut a, CSR, 144),
        (ADRDY | EOSMP | EOC | EOS) << 16
    );
    assert!(a.irq(Adc12));
    assert_eq!(read_adc12(&mut a, ADC2 + DR, 144), 65535);
    assert!(!a.irq(Adc12));
}

#[test]
fn synchronous_bringup_without_pll() {
    for (mode, div) in [(1, 1), (2, 2), (3, 4)] {
        let mut a = clocked_adc();
        a.set_clocks(
            Adc12,
            Clocks {
                kernel: None,
                ..UNIT_CLOCKS
            },
            Tick(0),
        );
        write_adc12(&mut a, CCR, mode << CKMODE_POS, 0);
        write_adc12(&mut a, CR, 0, 0);
        write_adc12(&mut a, CR, ADVREGEN, 0);
        write_adc12(&mut a, CFGR, JQDIS | 6 << RES_POS, 100);
        write_adc12(&mut a, CR, ADVREGEN | ADCAL, 100);
        let calibrated = 100 + 2560 * div;
        write_adc12(&mut a, ISR, ADRDY, calibrated);
        write_adc12(&mut a, CR, ADVREGEN | ADEN, calibrated);
        let ready_at = calibrated + 16 * div;
        assert_eq!(read_adc12(&mut a, ISR, ready_at) & ADRDY, ADRDY);
        write_adc12(&mut a, ISR, ADRDY, ready_at);
        write_adc12(&mut a, PCSEL, 1, ready_at);
        start_regular(&mut a, ready_at);
        assert_eq!(
            read_adc12(&mut a, ISR, ready_at + 20 * div) & (EOC | EOS),
            EOC | EOS
        );
    }
}

#[test]
fn factory_linear_load_and_injected_start() {
    let mut a = enabled_adc();
    let mut cr = ADVREGEN | ADEN;
    for i in (0..6).rev() {
        write_adc12(&mut a, CALFACT2, i + 20, 120);
        cr |= LINCALRDYW1 << i;
        write_adc12(&mut a, CR, cr, 120);
        assert_eq!(read_adc12(&mut a, CR, 120), cr);
    }
    write_adc12(&mut a, PCSEL, 1 << 3, 120);
    write_adc12(&mut a, JSQR, 3 << JSQ1_POS, 120);
    a.set_pad(Pad::Pa6, Some(3300), Tick(120));
    write_adc12(&mut a, CR, cr | JADSTART, 120);
    assert_eq!(read_adc12(&mut a, JDR1, 144), 65535);
    assert_eq!(read_adc12(&mut a, CR, 144), cr);
}

#[test]
fn asynchronous_prescalers() {
    for (code, div) in [1, 2, 4, 6, 8, 10, 12, 16, 32, 64, 128, 256]
        .into_iter()
        .enumerate()
    {
        let mut a = regulator_ready();
        write_adc12(&mut a, CCR, (code as u32) << PRESC_POS, 100);
        write_adc12(&mut a, CR, ADVREGEN | ADEN, 100);
        assert_eq!(a.next_event(), Some(Tick(100 + 20 * div)));
    }
}

#[test]
fn oversampling_shifts_right_eleven_bits() {
    let mut a = adc_with_half_scale_input(0, ROVSE | 11 << OVSS_POS | 1 << OSVR_POS);
    start_regular(&mut a, 120);
    assert_eq!(read_adc12(&mut a, DR, 164), 32);
}

#[test]
fn internal_sources_can_change_while_enabled_until_either_group_starts() {
    for command in [ADSTART, JADSTART] {
        let mut a = adc_with_half_scale_input(0, 0);
        let sources = VREFEN | TSEN | VBATEN;
        write_adc12(&mut a, CCR, sources, 120);
        assert_eq!(read_adc12(&mut a, CCR, 120), sources);
        write_adc12(&mut a, CR, ADVREGEN | ADEN | command, 120);
        assert_eq!(
            a.write(Adc12, CCR, 0, !0, Tick(120)),
            Ok(Some(Limit::Locked))
        );
        assert_eq!(read_adc12(&mut a, CCR, 120), sources);
        write_adc12(&mut a, CCR, 0, 144);
        assert_eq!(read_adc12(&mut a, CCR, 144), 0);
    }
}

#[test]
fn one_shot_discards_unread_samples_but_preserves_dr() {
    let mut a = adc_with_half_scale_input(CONT | DMA_ONE_SHOT, 0);
    start_regular(&mut a, 120);
    assert_eq!(read_adc12(&mut a, DR, 144), 32768);
    a.sync(Tick(184));
    assert!(a.request(0));
    a.dma_done(0);
    assert_eq!(read_adc12(&mut a, DR, 184), 32768);
    write_adc12(&mut a, CR, ADVREGEN | ADEN | ADSTART | ADSTP, 184);
    a.set_pad(Pad::Pa0C, None, Tick(184));
    start_regular(&mut a, 184);
    assert!(!a.request(0));
    assert_eq!(read_adc12(&mut a, DR, 208), 0);
}

#[test]
fn stopping_a_scan_preserves_only_completed_ranks() {
    let mut a = adc_with_half_scale_input(DMA_CIRCULAR, 0);
    write_adc12(&mut a, SQR1, 2 | 1 << SQ2_POS, 120);
    start_regular(&mut a, 120);
    write_adc12(&mut a, CR, ADVREGEN | ADEN | ADSTART | ADSTP, 165);
    assert_eq!(read_adc12(&mut a, DR, 200), 32768);
    assert_eq!(read_adc12(&mut a, ISR, 200) & (EOC | EOS), EOC);
    assert_eq!(read_adc12(&mut a, DR, 200), 0);
    assert_eq!(read_adc12(&mut a, ISR, 200) & (EOC | EOS), 0);
    assert!(!a.request(0));
}

// RM0433 §25.4.22. Overflow discards only the incoming context.
#[test]
fn injected_queue_retains_or_exhausts_contexts() {
    for empty in [false, true] {
        let mut a = adc_with_half_scale_input(0, 0);
        write_adc12(&mut a, CFGR, u32::from(empty) << 21, 120);
        write_adc12(&mut a, IER, 1 << 10, 120);
        let first = EXTI15_FALLING | 1;
        let second = EXTI15_FALLING;
        for v in [first, second, first] {
            write_adc12(&mut a, JSQR, v, 120);
        }
        assert!(a.irq(Adc12));
        write_adc12(&mut a, ISR, 1 << 10, 120);
        assert!(!a.irq(Adc12));
        write_adc12(&mut a, CR, ADVREGEN | ADEN | JADSTART, 120);
        a.exti_edge(15, 2, Tick(120));
        assert_eq!(read_adc12(&mut a, JSQR, 144), first);
        assert_eq!(read_adc12(&mut a, JSQR, 164), second);
        a.exti_edge(15, 2, Tick(164));
        assert_eq!(
            read_adc12(&mut a, JSQR, 188),
            if empty { 0 } else { second }
        );
        a.exti_edge(15, 2, Tick(188));
        assert_eq!(a.next_event().is_none(), empty);
    }
}

// RM0433 §25.4.20. The injected group follows the regular group without a second trigger.
#[test]
fn automatic_injection_follows_regular_end() {
    let mut a = adc_with_half_scale_input(JAUTO, 0);
    start_regular(&mut a, 120);
    assert_eq!(read_adc12(&mut a, ISR, 144) & (EOS | JEOS), EOS);
    assert_eq!(read_adc12(&mut a, JDR1, 164), 32768);
    assert_eq!(read_adc12(&mut a, ISR, 164) & JEOS, JEOS);
    assert_eq!(a.next_event(), None);
}

// RM0433 §25.4.32. A master software command also starts ADC2.
#[test]
fn regular_dual_common_data() {
    let mut a = clocked_adc();
    a.set_pad(Pad::Pa0C, Some(825), Tick(0));
    a.set_pad(Pad::Pa1C, Some(1650), Tick(0));
    for unit in [0, ADC2] {
        write_adc12(&mut a, unit + CR, ADVREGEN, 0);
    }
    write_adc12(&mut a, CCR, 6 | 2 << 14, 100);
    for (unit, ch) in [(0, 0), (ADC2, 1)] {
        write_adc12(&mut a, unit + PCSEL, 1 << ch, 100);
        write_adc12(&mut a, unit + SQR1, ch << 6, 100);
        write_adc12(&mut a, unit + CR, ADVREGEN | ADEN, 100);
    }
    write_adc12(&mut a, CR, ADVREGEN | ADEN | ADSTART, 120);
    assert_ne!(read_adc12(&mut a, ADC2 + CR, 120) & ADSTART, 0);
    assert_eq!(read_adc12(&mut a, CDR, 160), 0x80004000);
}

// RM0433 Table 222, minimum interleaving delay.
#[test]
fn interleaved_slave_starts_after_master_sampling() {
    let mut a = clocked_adc();
    a.set_pad(Pad::Pa0C, Some(825), Tick(0));
    a.set_pad(Pad::Pa1C, Some(1650), Tick(0));
    for unit in [0, ADC2] {
        write_adc12(&mut a, unit + CR, ADVREGEN, 0);
    }
    write_adc12(&mut a, CCR, 7 | 2 << 14, 100);
    for (unit, ch) in [(0, 0), (ADC2, 1)] {
        write_adc12(&mut a, unit + PCSEL, 1 << ch, 100);
        write_adc12(&mut a, unit + SQR1, ch << 6, 100);
        write_adc12(&mut a, unit + CR, ADVREGEN | ADEN, 100);
    }
    write_adc12(&mut a, CR, ADVREGEN | ADEN | ADSTART, 120);
    assert_ne!(read_adc12(&mut a, ADC2 + CR, 120) & ADSTART, 0);
    assert_eq!(read_adc12(&mut a, CDR, 149), 0x4000);
    assert_eq!(read_adc12(&mut a, CDR, 150), 0x80004000);
}

// RM0433 §25.4.32, alternate trigger mode.
#[test]
fn alternate_injected_triggers() {
    let mut a = clocked_adc();
    a.set_pad(Pad::Pa0C, Some(825), Tick(0));
    a.set_pad(Pad::Pa1C, Some(1650), Tick(0));
    for unit in [0, ADC2] {
        write_adc12(&mut a, unit + CR, ADVREGEN, 0);
    }
    write_adc12(&mut a, CCR, 9, 100);
    for (unit, ch) in [(0, 0), (ADC2, 1)] {
        write_adc12(&mut a, unit + PCSEL, 1 << ch, 100);
        write_adc12(&mut a, unit + SQR1, ch << 6, 100);
        write_adc12(&mut a, unit + CR, ADVREGEN | ADEN, 100);
    }

    write_adc12(&mut a, JSQR, EXTI15_FALLING, 120);
    write_adc12(&mut a, ADC2 + JSQR, 1 << 9, 120);
    write_adc12(&mut a, CR, ADVREGEN | ADEN | JADSTART, 120);
    for (t, target) in [(120, 0), (144, ADC2), (168, 0)] {
        a.exti_edge(15, 2, Tick(t));
        for unit in [0, ADC2] {
            assert_eq!(
                read_adc12(&mut a, unit + ISR, t + 24) & JEOS != 0,
                unit == target
            );
            write_adc12(&mut a, unit + ISR, JEOS, t + 24);
        }
    }
}

// RM0433 §25.4.32, one master DMA request per pair.
#[test]
fn packed_dma_waits_for_both_results() {
    let mut a = clocked_adc();
    a.set_pad(Pad::Pa0C, Some(825), Tick(0));
    a.set_pad(Pad::Pa1C, Some(1650), Tick(0));
    for unit in [0, ADC2] {
        write_adc12(&mut a, unit + CR, ADVREGEN, 0);
    }
    write_adc12(&mut a, CCR, 7 | 2 << 14, 100);
    write_adc12(&mut a, CFGR, DMA_ONE_SHOT, 100);
    for (unit, ch) in [(0, 0), (ADC2, 1)] {
        write_adc12(&mut a, unit + PCSEL, 1 << ch, 100);
        write_adc12(&mut a, unit + SQR1, ch << 6, 100);
        write_adc12(&mut a, unit + CR, ADVREGEN | ADEN, 100);
    }
    write_adc12(&mut a, CR, ADVREGEN | ADEN | ADSTART, 120);
    assert_ne!(read_adc12(&mut a, ADC2 + CR, 120) & ADSTART, 0);
    a.sync(Tick(149));
    assert!(!a.request(0));
    a.sync(Tick(150));
    assert!(a.request(0));
    assert!(!a.request(1));
    assert_eq!(read_adc12(&mut a, CDR, 150), 0x80004000);
    assert!(!a.request(0));
}
