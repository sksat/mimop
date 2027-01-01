use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32g071::adc::Adc;
use mimop_stm32g071::bus::Stm32g071Bus;
use mimop_stm32g071::memory_map::{ADC_BASE, RCC_BASE};
use roxmltree::Document;

const ADCEN: u32 = 1 << 20;

#[test]
fn rcc_adc_reset_preserves_host_analog_drive() {
    let mut bus = Stm32g071Bus::new(None);
    bus.set_analog_input(1, Some(1650));
    bus.write32(&(), RCC_BASE + 0x30, ADCEN).unwrap();
    assert_eq!(bus.adc.external_voltage(1), Some(1650));
}

#[test]
fn conversion_starts_after_adrdy_flag_is_cleared() {
    // RM0444 ADC_CR.ADEN is the enable state; ISR.ADRDY is a clearable notification.
    let mut adc = Adc::new();
    adc.set_voltage(1, Some(1650));
    adc.write(
        8,
        1 << 28,
        u32::MAX,
        0,
        16_000_000,
        16_000_000,
        16_000_000,
        0,
    );
    adc.write(
        8,
        1 | 1 << 28,
        u32::MAX,
        400,
        16_000_000,
        16_000_000,
        16_000_000,
        0,
    );
    adc.sync(500, 16_000_000, 16_000_000, 16_000_000, 0);
    adc.write(0, 1, u32::MAX, 500, 16_000_000, 16_000_000, 16_000_000, 0);
    adc.write(
        0x28,
        1 << 1,
        u32::MAX,
        500,
        16_000_000,
        16_000_000,
        16_000_000,
        0,
    );
    adc.write(
        8,
        1 | 4 | 1 << 28,
        u32::MAX,
        500,
        16_000_000,
        16_000_000,
        16_000_000,
        0,
    );
    assert_ne!(adc.peek(8) & 4, 0);
}

#[test]
fn adc_resets_and_write_masks_match_pinned_svd() {
    let xml = include_str!("../../../third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd");
    let doc = Document::parse(xml).unwrap();
    let peripheral = doc
        .descendants()
        .find(|n| {
            n.has_tag_name("peripheral")
                && n.children()
                    .any(|c| c.has_tag_name("name") && c.text() == Some("ADC"))
        })
        .unwrap();
    let mut bus = Stm32g071Bus::new(None);
    bus.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    for register in peripheral
        .descendants()
        .filter(|n| n.has_tag_name("register"))
    {
        let name = register
            .children()
            .find(|c| c.has_tag_name("name"))
            .unwrap()
            .text()
            .unwrap();
        let off = u32::from_str_radix(
            register
                .children()
                .find(|c| c.has_tag_name("addressOffset"))
                .unwrap()
                .text()
                .unwrap()
                .trim_start_matches("0x"),
            16,
        )
        .unwrap();
        let reset = register
            .children()
            .find(|c| c.has_tag_name("resetValue"))
            .and_then(|c| c.text())
            .map(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).unwrap())
            .unwrap_or(0);
        assert_eq!(bus.read32(&(), ADC_BASE + off).unwrap(), reset, "{name}");
        let fields = register
            .descendants()
            .filter(|n| n.has_tag_name("field"))
            .fold(0u32, |mask, field| {
                let number = |tag| {
                    field
                        .children()
                        .find(|c| c.has_tag_name(tag))
                        .unwrap()
                        .text()
                        .unwrap()
                        .parse::<u32>()
                        .unwrap()
                };
                mask | ((((1u64 << number("bitWidth")) - 1) << number("bitOffset")) as u32)
            });
        assert_eq!(
            Adc::writable_mask(off, name == "ADC_CHSELRMOD1") & !fields,
            0,
            "{name}"
        );
    }
}

#[test]
fn reset_registers_follow_g071_svd() {
    let mut bus = Stm32g071Bus::new(None);
    bus.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    for (offset, expected) in [
        (0, 0),
        (8, 0),
        (0x20, 0x0fff_0000),
        (0x24, 0x0fff_0000),
        (0x2c, 0x0fff_0000),
        (0x40, 0),
        (0x308, 0),
    ] {
        assert_eq!(
            bus.read32(&(), ADC_BASE + offset).unwrap(),
            expected,
            "offset {offset:#x}"
        );
    }
}

#[test]
fn calibration_enable_and_single_conversion_are_event_driven() {
    let mut bus = Stm32g071Bus::new(None);
    bus.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    bus.write32(&(), ADC_BASE + 8, 1 << 28).unwrap();
    bus.set_tick(Tick(321));
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | (1 << 31))
        .unwrap();
    assert!(bus.next_event().is_some());
    bus.set_tick(Tick(500));
    assert_ne!(bus.read32(&(), ADC_BASE).unwrap() & (1 << 11), 0);
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1).unwrap();
    bus.set_tick(Tick(501));
    assert_ne!(bus.read32(&(), ADC_BASE).unwrap() & 1, 0);
    bus.set_analog_input(0, Some(1650));
    bus.write32(&(), ADC_BASE + 0x28, 1).unwrap();
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1 | 4).unwrap();
    bus.set_tick(Tick(1000));
    assert_eq!(bus.read32(&(), ADC_BASE + 0x40).unwrap(), 2048);
    assert_ne!(bus.read32(&(), ADC_BASE).unwrap() & 0xc, 0);
}

#[test]
fn scan_direction_resolution_and_overrun_follow_register_rules() {
    let mut bus = Stm32g071Bus::new(None);
    bus.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    bus.write32(&(), ADC_BASE + 8, 1 << 28).unwrap();
    bus.set_tick(Tick(320));
    bus.set_analog_input(0, Some(825));
    bus.set_analog_input(1, Some(1650));
    bus.write32(&(), ADC_BASE + 0xc, 4 | (1 << 3)).unwrap();
    bus.write32(&(), ADC_BASE + 0x28, 3).unwrap();
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1).unwrap();
    bus.set_tick(Tick(321));
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1 | 4).unwrap();
    bus.set_tick(Tick(334));
    assert_eq!(bus.read32(&(), ADC_BASE + 0x40).unwrap(), 512);
    bus.set_tick(Tick(348));
    assert_eq!(bus.read32(&(), ADC_BASE + 0x40).unwrap(), 256);
    assert_ne!(bus.read32(&(), ADC_BASE).unwrap() & 8, 0);
    assert_eq!(bus.next_event(), None);

    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 2).unwrap();
    bus.write32(&(), ADC_BASE + 0xc, 1 << 13).unwrap();
    bus.write32(&(), ADC_BASE + 0x28, 1).unwrap();
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1).unwrap();
    bus.set_tick(Tick(349));
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1 | 4).unwrap();
    bus.set_tick(Tick(380));
    assert_ne!(bus.read32(&(), ADC_BASE).unwrap() & (1 << 4), 0);
}

#[test]
fn factory_words_are_read_only_and_internal_voltage_is_deterministic() {
    let mut bus = Stm32g071Bus::new(None);
    assert_eq!(bus.read16(&(), 0x1fff_75a8).unwrap(), 959);
    assert_eq!(bus.read16(&(), 0x1fff_75aa).unwrap(), 1504);
    assert_eq!(bus.read16(&(), 0x1fff_75ca).unwrap(), 1207);
    bus.write16(&(), 0x1fff_75aa, 0).unwrap();
    assert!(
        bus.halt_reason()
            .unwrap()
            .contains("factory calibration write")
    );
}

#[test]
fn sequence_mode_end_marker_and_sampling_flag_have_distinct_events() {
    let mut bus = Stm32g071Bus::new(None);
    bus.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    bus.write32(&(), ADC_BASE + 8, 1 << 28).unwrap();
    bus.set_tick(Tick(320));
    bus.set_analog_input(0, Some(825));
    bus.set_analog_input(1, Some(1650));
    bus.write32(&(), ADC_BASE + 0xc, 1 << 21).unwrap();
    bus.write32(&(), ADC_BASE + 0x28, 0xffff_ff10).unwrap();
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1).unwrap();
    bus.set_tick(Tick(321));
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1 | 4).unwrap();
    bus.set_tick(Tick(323));
    assert_eq!(bus.read32(&(), ADC_BASE).unwrap() & 0xe, 2);
    bus.set_tick(Tick(335));
    assert_eq!(bus.read32(&(), ADC_BASE + 0x40).unwrap(), 1024);
    bus.set_tick(Tick(349));
    assert_eq!(bus.read32(&(), ADC_BASE + 0x40).unwrap(), 2048);
    assert_ne!(bus.read32(&(), ADC_BASE).unwrap() & 8, 0);
}

#[test]
fn dma_one_shot_stops_requests_after_first_sequence() {
    let mut bus = Stm32g071Bus::new(None);
    bus.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    bus.write32(&(), ADC_BASE + 8, 1 << 28).unwrap();
    bus.set_tick(Tick(320));
    bus.write32(&(), ADC_BASE + 0xc, 0x2001).unwrap();
    bus.write32(&(), ADC_BASE + 0x28, 1).unwrap();
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1).unwrap();
    bus.set_tick(Tick(321));
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1 | 4).unwrap();
    bus.set_tick(Tick(335));
    assert!(bus.adc.dma_request());
    bus.read32(&(), ADC_BASE + 0x40).unwrap();
    bus.set_tick(Tick(349));
    assert!(!bus.adc.dma_request());
}

#[test]
fn oversampler_truncates_accumulator_to_sixteen_data_bits() {
    let mut bus = Stm32g071Bus::new(None);
    bus.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    bus.write32(&(), ADC_BASE + 8, 1 << 28).unwrap();
    bus.set_tick(Tick(320));
    bus.set_analog_input(0, Some(3300));
    bus.write32(&(), ADC_BASE + 0x10, 1 | (7 << 2)).unwrap();
    bus.write32(&(), ADC_BASE + 0x28, 1).unwrap();
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1).unwrap();
    bus.set_tick(Tick(321));
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1 | 4).unwrap();
    bus.set_tick(Tick(4000));
    assert_eq!(bus.read32(&(), ADC_BASE + 0x40).unwrap(), 0xff00);
}

#[test]
fn unsupported_trigger_and_clock_report_precise_reason() {
    let mut trigger = Stm32g071Bus::new(None);
    trigger.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    trigger
        .write32(&(), ADC_BASE + 0xc, 1 << 10 | 6 << 6)
        .unwrap();
    assert!(trigger.halt_reason().unwrap().contains("reserved TIM4"));
    let mut bus = Stm32g071Bus::new(None);
    bus.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    bus.write32(&(), RCC_BASE + 0x54, 1 << 30).unwrap();
    bus.write32(&(), ADC_BASE + 8, 1 << 28).unwrap();
    bus.set_tick(Tick(320));
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1).unwrap();
    assert!(bus.halt_reason().unwrap().contains("ADC clock selection"));
}

#[test]
fn tovs_uses_one_software_trigger_per_oversample() {
    let mut bus = Stm32g071Bus::new(None);
    bus.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    bus.write32(&(), ADC_BASE + 8, 1 << 28).unwrap();
    bus.set_tick(Tick(320));
    bus.set_analog_input(0, Some(825));
    bus.write32(&(), ADC_BASE + 0x10, 1 | (1 << 5) | (1 << 9))
        .unwrap();
    bus.write32(&(), ADC_BASE + 0x28, 1).unwrap();
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1).unwrap();
    bus.set_tick(Tick(321));
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1 | 4).unwrap();
    bus.set_tick(Tick(335));
    assert_eq!(bus.read32(&(), ADC_BASE).unwrap() & 0xc, 0);
    assert_eq!(bus.read32(&(), ADC_BASE + 8).unwrap() & 4, 0);
    bus.set_analog_input(0, Some(1650));
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1 | 4).unwrap();
    bus.set_tick(Tick(349));
    assert_eq!(bus.read32(&(), ADC_BASE + 0x40).unwrap(), 1536);
    assert_ne!(bus.read32(&(), ADC_BASE).unwrap() & 0xc, 0);
}

#[test]
fn ccrdy_irq_is_level_sensitive_and_w1c() {
    let mut bus = Stm32g071Bus::new(None);
    bus.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    bus.write32(&(), ADC_BASE + 4, 1 << 13).unwrap();
    bus.write32(&(), ADC_BASE + 0x28, 1).unwrap();
    assert!(bus.adc.irq());
    bus.write32(&(), ADC_BASE, 1 << 13).unwrap();
    assert!(!bus.adc.irq());
}

#[test]
fn wait_pauses_until_dr_read_and_autooff_disables_after_sequence() {
    let mut bus = Stm32g071Bus::new(None);
    bus.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    bus.write32(&(), ADC_BASE + 8, 1 << 28).unwrap();
    bus.set_tick(Tick(320));
    bus.write32(&(), ADC_BASE + 0xc, (1 << 13) | (1 << 14))
        .unwrap();
    bus.write32(&(), ADC_BASE + 0x28, 1).unwrap();
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1).unwrap();
    bus.set_tick(Tick(321));
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1 | 4).unwrap();
    bus.set_tick(Tick(335));
    assert_eq!(bus.adc.next_event(), None);
    bus.set_tick(Tick(400));
    bus.read32(&(), ADC_BASE + 0x40).unwrap();
    assert_eq!(bus.adc.next_event(), Some(402));
    bus.set_tick(Tick(414));
    assert_ne!(bus.read32(&(), ADC_BASE).unwrap() & 4, 0);
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 16).unwrap();
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 2).unwrap();
    bus.write32(&(), ADC_BASE + 0xc, 1 << 15).unwrap();
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1).unwrap();
    bus.set_tick(Tick(415));
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1 | 4).unwrap();
    bus.set_tick(Tick(429));
    assert_eq!(bus.read32(&(), ADC_BASE + 8).unwrap() & 1, 0);
}

#[test]
fn discontinuous_scan_resumes_at_next_channel_on_second_start() {
    let mut bus = Stm32g071Bus::new(None);
    bus.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    bus.write32(&(), ADC_BASE + 8, 1 << 28).unwrap();
    bus.set_tick(Tick(320));
    bus.set_analog_input(0, Some(825));
    bus.set_analog_input(1, Some(1650));
    bus.write32(&(), ADC_BASE + 0xc, 1 << 16).unwrap();
    bus.write32(&(), ADC_BASE + 0x28, 3).unwrap();
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1).unwrap();
    bus.set_tick(Tick(321));
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1 | 4).unwrap();
    bus.set_tick(Tick(335));
    assert_eq!(bus.read32(&(), ADC_BASE + 0x40).unwrap(), 1024);
    assert_eq!(bus.read32(&(), ADC_BASE + 8).unwrap() & 4, 0);
    assert_eq!(bus.read32(&(), ADC_BASE).unwrap() & 8, 0);
    bus.write32(&(), ADC_BASE + 8, (1 << 28) | 1 | 4).unwrap();
    bus.set_tick(Tick(349));
    assert_eq!(bus.read32(&(), ADC_BASE + 0x40).unwrap(), 2048);
    assert_ne!(bus.read32(&(), ADC_BASE).unwrap() & 8, 0);
}

#[test]
fn hardware_trigger_keeps_adstart_and_respects_wait_discen_and_dma_one_shot() {
    let mut b = Stm32g071Bus::new(None);
    let write = |b: &mut Stm32g071Bus, a, v| b.write32(&(), a, v).unwrap();
    write(&mut b, RCC_BASE + 0x40, ADCEN);
    write(&mut b, RCC_BASE + 0x3c, 2);
    write(&mut b, ADC_BASE + 8, 1 << 28);
    b.set_tick(Tick(320));
    b.set_analog_input(0, Some(825));
    b.set_analog_input(1, Some(1650));
    write(
        &mut b,
        ADC_BASE + 12,
        1 << 16 | 1 << 15 | 1 << 14 | 1 << 10 | 3 << 6 | 1,
    );
    write(&mut b, ADC_BASE + 40, 3);
    write(&mut b, ADC_BASE + 8, 1 << 28 | 1);
    b.set_tick(Tick(321));
    write(&mut b, ADC_BASE + 8, 1 << 28 | 5);
    let ug = 0x40000414;
    write(&mut b, ug, 1);
    b.set_tick(Tick(335));
    write(&mut b, ug, 1);
    assert!(b.adc.dma_request());
    assert_eq!(b.read32(&(), ADC_BASE + 64), Ok(1024));
    b.set_tick(Tick(349));
    assert_eq!(b.adc.peek(0) & 4, 0);
    write(&mut b, ug, 1);
    b.set_tick(Tick(363));
    assert!(b.adc.dma_request());
    assert_eq!(b.read32(&(), ADC_BASE + 64), Ok(2048));
    assert_eq!(b.adc.peek(8) & 5, 5);
    write(&mut b, ug, 1);
    b.set_tick(Tick(377));
    assert!(!b.adc.dma_request());
    assert_eq!(b.read32(&(), ADC_BASE + 64), Ok(1024));
}

// RM0444 §§15.7.1–4, 15.8.2. Thresholds use the raw left-aligned code or DR[15:4].
#[test]
fn watchdog_windows_masks_and_interrupts() {
    for (config, oversampling, code, ticks) in
        [(0, 0, 2048, 14), (3 << 3 | 32, 0, 2048, 8), (0, 1, 256, 28)]
    {
        let mut bus = Stm32g071Bus::new(None);
        bus.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
        bus.set_analog_input(0, Some(1650));
        for (offset, value) in [
            (8, 1 << 28),
            (4, 0x380),
            (12, config | 3 << 22),
            (16, oversampling),
            (0x28, 1),
            (0x20, code << 16 | code),
            (0x24, (code - 1) << 16),
            (0x2c, 4095 << 16 | (code + 1)),
            (0xa0, 1),
            (0xa4, 1),
        ] {
            bus.write32(&(), ADC_BASE + offset, value).unwrap();
        }
        assert_eq!(bus.halt_reason(), None);
        bus.set_tick(Tick(320));
        bus.write32(&(), ADC_BASE + 8, 1 << 28 | 1).unwrap();
        bus.set_tick(Tick(321));
        for i in 0..2 {
            let start = 321 + i * ticks;
            bus.write32(&(), ADC_BASE + 8, 1 << 28 | 5).unwrap();
            bus.set_tick(Tick(start + ticks - 1));
            assert!(!bus.adc.irq());
            if i == 0 {
                bus.write32(&(), ADC_BASE + 0x20, 0).unwrap();
            }
            bus.set_tick(Tick(start + ticks));
            assert_eq!(
                bus.read32(&(), ADC_BASE).unwrap() & 0x380,
                if i == 0 { 0x300 } else { 0x380 }
            );
            bus.write32(&(), ADC_BASE, 0x180).unwrap();
            assert!(bus.adc.irq());
            bus.write32(&(), ADC_BASE, 0x200).unwrap();
            assert!(!bus.adc.irq());
        }
    }
}

mod common;

// RM0444 §15.7.4. A saved threshold update must still suppress the current comparison.
#[test]
fn watchdog_mask_survives_restore_in_sleep() {
    use mimop::state::SaveState;
    let mut seed = 72691u32;
    for _ in 0..8 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut s = common::program(&[0xbf30, 0xe7fe]);
        s.cpu_write32(RCC_BASE + 0x40, ADCEN).unwrap();
        s.bus_mut().set_analog_input(0, Some(1650));
        for (off, v) in [
            (8, 1 << 28),
            (0xc, 1 << 23),
            (0x28, 1),
            (0xa0, 1),
            (0x24, 0),
        ] {
            s.cpu_write32(ADC_BASE + off, v).unwrap();
        }
        s.run_until(Tick(320));
        s.cpu_write32(ADC_BASE + 8, 1 << 28 | 1).unwrap();
        s.run_until(Tick(321));
        s.cpu_write32(ADC_BASE + 8, 1 << 28 | 5).unwrap();
        s.run_until(Tick(322 + u64::from(seed % 12)));
        s.cpu_write32(ADC_BASE + 0x20, 0).unwrap();
        let mut slow = s.fork().unwrap();
        s.run_until(Tick(336));
        while slow.current_tick() < Tick(336) {
            assert!(slow.step_one());
        }
        assert_eq!(s.bus().adc.peek(0) & 0x380, 0x100);
        assert_eq!(s.save_state().unwrap(), slow.save_state().unwrap());
    }
}

// RM0444 §§15.7.1–2, table 78. An unguarded channel must not trip any window.
#[test]
fn watchdog_channel_masks_are_independent() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    for ch in 0..3 {
        b.set_analog_input(ch, Some(3300));
    }
    for (off, v) in [
        (8, 1 << 28),
        (12, 3 << 22 | 1 << 26),
        (0x28, 7),
        (0x20, 0),
        (0x24, 0),
        (0x2c, 0),
        (0xa0, 6),
        (0xa4, 4),
    ] {
        b.write32(&(), ADC_BASE + off, v).unwrap();
    }
    b.set_tick(Tick(320));
    b.write32(&(), ADC_BASE + 8, 1 << 28 | 1).unwrap();
    b.set_tick(Tick(321));
    b.write32(&(), ADC_BASE + 8, 1 << 28 | 5).unwrap();
    for (tick, flags) in [(335, 0), (349, 0x180), (363, 0x300)] {
        b.set_tick(Tick(tick));
        assert_eq!(b.read32(&(), ADC_BASE).unwrap() & 0x380, flags);
        b.write32(&(), ADC_BASE, 0x380).unwrap();
    }
}

// RM0444 §15.7.3 and TIM1_AF1. AWDx_OUT follows the comparison by two ADC clocks.
#[test]
fn watchdog_timer_edges_are_independent_of_sticky_flags() {
    use mimop_stm32g071::memory_map::TIM1_BASE as T;
    for w in 0..3 {
        let mut b = Stm32g071Bus::new(None);
        b.write32(&(), RCC_BASE + 0x40, ADCEN | 1 << 11).unwrap();
        for (off, v) in [(0x60, (3 + w) << 14), (8, 1 << 14), (0, 1)] {
            b.write32(&(), T + off, v).unwrap();
        }
        assert_eq!(b.halt_reason(), None);
        for (off, v) in [
            (8, 1 << 28),
            (12, 1 << 23),
            (0x28, 1),
            (0x20, 0),
            (0x24, 0),
            (0x2c, 0),
            (0xa0, 1),
            (0xa4, 1),
        ] {
            b.write32(&(), ADC_BASE + off, v).unwrap();
        }
        b.set_tick(Tick(320));
        b.write32(&(), ADC_BASE + 8, 1 << 28 | 1).unwrap();
        for (i, mv, count) in [(0, 3300, 1), (1, 3300, 1), (2, 0, 1), (3, 3300, 2)] {
            let t = 321 + i * 20;
            b.set_tick(Tick(t));
            b.set_analog_input(0, Some(mv));
            b.write32(&(), ADC_BASE + 8, 1 << 28 | 5).unwrap();
            b.set_tick(Tick(t + 14));
            if i == 0 {
                b.write32(&(), ADC_BASE, 0x380).unwrap();
                b.set_tick(Tick(t + 15));
                assert_eq!(b.read32(&(), T + 0x24).unwrap(), 0);
            }
            b.set_tick(Tick(t + 16));
            assert_eq!(b.read32(&(), T + 0x24).unwrap(), count);
        }
    }
}

// RM0444 §17 table 91 and DS12232 table 63, typical startup with 1.1 µF.
#[test]
fn reference_buffer_readiness_hold_and_reset() {
    const V: u32 = 0x40010030;
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC_BASE + 0x40, ADCEN | 1).unwrap();
    assert_eq!(b.read32(&(), V), Ok(2));
    b.write32(&(), V + 4, 0xff).unwrap();
    assert_eq!(b.read32(&(), V + 4), Ok(63));
    b.write32(&(), V, 5).unwrap();
    b.write32(&(), ADC_BASE + 8, 1 << 28).unwrap();
    b.set_tick(Tick(7999));
    assert_eq!(b.read32(&(), V), Ok(5));
    b.set_tick(Tick(8000));
    assert_eq!(b.read32(&(), V), Ok(13));
    b.write32(&(), V, 7).unwrap();
    assert_eq!(b.read32(&(), V), Ok(15));
    b.set_analog_input(0, Some(1250));
    b.write32(&(), ADC_BASE + 0x28, 1).unwrap();
    b.write32(&(), ADC_BASE + 8, 1 << 28 | 1).unwrap();
    b.set_tick(Tick(8001));
    b.write32(&(), ADC_BASE + 8, 1 << 28 | 5).unwrap();
    b.set_tick(Tick(8015));
    assert_eq!(b.read32(&(), ADC_BASE + 64), Ok(2048));
    b.write32(&(), RCC_BASE + 0x30, 1).unwrap();
    b.write32(&(), RCC_BASE + 0x30, 0).unwrap();
    assert_eq!(b.read32(&(), V), Ok(2));
}

// RM0444 §15, ADC_CCR.VREFEN.
#[test]
fn configurable_reference_input() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC_BASE + 0x40, ADCEN).unwrap();
    b.set_analog_input(251, Some(1320));
    for (o, v) in [(8, 1 << 28), (0x308, 1 << 22), (0x28, 1 << 13)] {
        b.write32(&(), ADC_BASE + o, v).unwrap();
    }
    b.set_tick(Tick(320));
    b.write32(&(), ADC_BASE + 8, (1 << 28) | 1).unwrap();
    b.set_tick(Tick(321));
    b.write32(&(), ADC_BASE + 8, (1 << 28) | 5).unwrap();
    b.set_tick(Tick(350));
    assert_eq!(b.read32(&(), ADC_BASE + 0x40), Ok(1638));
}

// RM0444 §16.4. Dual holding registers share storage. SWTRIG transfers in one PCLK.
#[test]
fn dual_dac_software_and_direct_timing() {
    let mut b = Stm32g071Bus::new(None);
    const D: u32 = 0x40007400;
    b.write32(&(), RCC_BASE + 0x3c, 1 << 29).unwrap();
    b.write32(&(), D, 3 | 1 << 16).unwrap();
    b.write32(&(), D + 32, 0x4560123).unwrap();
    assert_eq!(b.read32(&(), D + 8).unwrap(), 0x123);
    assert_eq!(b.read32(&(), D + 48).unwrap(), 0);
    b.set_tick(Tick(1));
    assert_eq!(b.read32(&(), D + 48).unwrap(), 0x456);
    b.write32(&(), D + 4, 1).unwrap();
    assert_eq!(b.read32(&(), D + 44).unwrap(), 0);
    b.set_tick(Tick(2));
    assert_eq!(b.read32(&(), D + 44).unwrap(), 0x123);
}

// RM0444 §18.6.1, DS12232 comparator characteristics. Hysteresis lowers only the falling threshold.
#[test]
fn comparator_thresholds_and_exti() {
    const C: u32 = 0x40010200;
    const E: u32 = 0x40021800;
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC_BASE + 0x40, 1).unwrap();
    b.write32(&(), E, 1 << 17).unwrap();
    b.write32(&(), E + 4, 1 << 17).unwrap();
    b.set_analog_input(251, Some(1200));
    b.write32(&(), C, 1 | 2 << 8 | 1 << 4 | 1 << 16).unwrap();
    for (mv, on) in [(599, false), (601, true), (591, true), (589, false)] {
        b.set_analog_input(1, Some(mv));
        assert_eq!(b.read32(&(), C).unwrap() & 1 << 30 != 0, on);
    }
    for off in [12, 16] {
        assert_ne!(b.read32(&(), E + off).unwrap() & (1 << 17), 0);
    }
}

// RM0444 §16.4. A rising EXTI9 pad edge samples the holding register.
#[test]
fn exti9_dac() {
    use mimop_stm32g071::gpio::PortId;
    let mut b = Stm32g071Bus::new(None);
    let d = 0x40007400;
    b.gpio[PortId::A.index()].write(0, 0, u32::MAX);
    b.write32(&(), RCC_BASE + 0x3c, 1 << 29).unwrap();
    b.write32(&(), d, 55).unwrap();
    b.write32(&(), d + 8, 777).unwrap();
    for level in [false, true] {
        b.set_external(PortId::A, 9, Some(level));
        b.sample_exti_edges();
    }
    b.set_tick(Tick(3));
    assert_eq!(b.read32(&(), d + 44), Ok(777));
}

// RM0444 COMP_C1CSR.BLANKSEL. OC3REF blanks even without a timer pad.
#[test]
fn comparator_blank() {
    let mut b = Stm32g071Bus::new(None);
    let c = 0x40010200;
    b.write32(&(), RCC_BASE + 0x40, 1).unwrap();
    b.write32(&(), RCC_BASE + 0x3c, 1).unwrap();
    b.set_analog_input(1, Some(3100));
    b.write32(&(), c, 513 | 1 << 22).unwrap();
    for (mode, level) in [(4, 1), (5, 0), (4, 1)] {
        b.write32(&(), 0x4000001c, mode << 4).unwrap();
        assert_eq!(b.read32(&(), c).unwrap() >> 30 & 1, level);
    }
}

// RM0444 TIM1_AF1.BKCMP1E and TIM1_BDTR.BKP. Internal break needs no BKIN pad.
#[test]
fn comp_break_clears_moe() {
    let mut b = Stm32g071Bus::new(None);
    let t = 0x40012c00;
    for (a, v) in [
        (RCC_BASE + 0x40, 2049),
        (0x40010200, 513),
        (t + 0x60, 2),
        (t + 0x44, 0xb000),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    assert_eq!(b.read32(&(), t + 0x44).unwrap() & 0x8000, 0x8000);
    b.set_analog_input(1, Some(3100));
    assert_eq!(b.read32(&(), t + 0x44).unwrap() & 0x8000, 0);
    assert_ne!(b.read32(&(), t + 0x10).unwrap() & 128, 0);
}

// RM0444 §22.4.29, TIM3 TI1SEL.
#[test]
fn comp_capture() {
    let mut b = Stm32g071Bus::new(None);
    let tim = 0x40000400;
    for (a, v) in [
        (RCC_BASE + 0x40, 1),
        (RCC_BASE + 0x3c, 2),
        (tim + 0x68, 1),
        (tim + 24, 1),
        (tim + 32, 1),
        (0x40010200, 1 | 2 << 8 | 1 << 4),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    b.set_analog_input(1, Some(2000));
    assert_eq!(b.read32(&(), tim + 16).unwrap() & 2, 2);
}

// STM32G071x8/xB table 58, range 1.
#[test]
fn adc_clock_limit_stops_calibration() {
    for (hz, over) in [(35_000_000, false), (35_000_001, true)] {
        let mut a = Adc::new();
        for (t, cmd) in [(0, 1 << 28), (1000, 1 << 28 | 1 << 31)] {
            a.write(8, cmd, !0, t, hz, hz, hz, 0);
        }
        assert_eq!(a.unsupported().is_some(), over);
        assert_eq!(a.next_event().is_none(), over);
    }
}

// RM0444 §16.4. An update generated by EGR has the same three-cycle latency as overflow.
#[test]
fn dac_tim6_software_update() {
    let mut b = Stm32g071Bus::new(None);
    let d = 0x40007400;
    let t = 0x40001000;
    for (a, v) in [
        (RCC_BASE + 0x3c, 1 << 29 | 16),
        (t + 4, 32),
        (d, 23),
        (d + 8, 345),
        (t + 20, 1),
    ] {
        b.write32(&(), a, v).unwrap();
        assert_eq!(b.halt_reason(), None);
    }
    b.set_tick(Tick(2));
    assert_eq!(b.read32(&(), d + 44), Ok(0));
    b.set_tick(Tick(3));
    assert_eq!(b.read32(&(), d + 44), Ok(345));
}

// RM0444 §16, Sample and hold mode requires a continuous LSI clock.
#[test]
fn dac_sample_hold_clock_loss() {
    let mut b = Stm32g071Bus::new(None);
    const D: u32 = 0x40007400;
    b.write32(&(), RCC_BASE + 0x3c, 1 << 29).unwrap();
    b.write32(&(), RCC_BASE + 0x60, 1).unwrap();
    b.write32(&(), D + 60, 4 << 16).unwrap();
    b.write32(&(), D, 1 << 16).unwrap();
    assert_eq!(b.take_halt_reason(), None);
    b.write32(&(), RCC_BASE + 0x60, 0).unwrap();
    assert!(b.take_halt_reason().unwrap().contains("LSI"));
}
