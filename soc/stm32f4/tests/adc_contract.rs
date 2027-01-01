use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32f4::bus::Stm32f411Bus;
use mimop_stm32f4::system::Stm32f411System;
use mimop_stm32f4::{
    gpio::{PortId, reg as gpio},
    memory_map as m,
    tim::reg as tim,
};

const ADC: u32 = 0x4001_2000;
const RCC: u32 = 0x4002_3800;

#[test]
fn factory_adc_calibration_is_read_only_and_byte_addressable() {
    let mut bus = Stm32f411Bus::new(None);
    for (address, sample) in [(0x1fff_7a2a, 1502), (0x1fff_7a2c, 959), (0x1fff_7a2e, 1207)] {
        assert_eq!(
            <Stm32f411Bus as BusAccessor<()>>::read16(&mut bus, &(), address).unwrap(),
            sample
        );
        <Stm32f411Bus as BusAccessor<()>>::write16(&mut bus, &(), address, 0).unwrap();
        assert_eq!(
            <Stm32f411Bus as BusAccessor<()>>::read16(&mut bus, &(), address).unwrap(),
            sample
        );
    }
    assert_eq!(
        <Stm32f411Bus as BusAccessor<()>>::read8(&mut bus, &(), 0x1fff_7a2b).unwrap(),
        5
    );
}

fn read(bus: &mut Stm32f411Bus, address: u32) -> u32 {
    <Stm32f411Bus as BusAccessor<()>>::read32(bus, &(), address).unwrap()
}
fn write(bus: &mut Stm32f411Bus, address: u32, value: u32) {
    <Stm32f411Bus as BusAccessor<()>>::write32(bus, &(), address, value).unwrap();
}
fn start(bus: &mut Stm32f411Bus, cr2: u32) {
    write(bus, ADC + 8, cr2 & !(1 << 30));
    write(bus, ADC + 8, cr2 | 1 << 30);
}

fn gpio_adc_bus(output: bool) -> Stm32f411Bus {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x30, 1);
    write(&mut bus, RCC + 0x44, 1 << 8);
    if output {
        write(&mut bus, m::GPIOA_BASE + gpio::ODR, 1);
        write(&mut bus, m::GPIOA_BASE + gpio::MODER, 1);
    } else {
        bus.gpio_mut(PortId::A).set_external(0, Some(true));
    }
    write(&mut bus, ADC + 0x10, 7);
    start(&mut bus, 1 | (1 << 30));
    bus
}

fn advance_to(bus: &mut Stm32f411Bus, tick: u64, every_tick: bool) {
    if every_tick {
        for t in 1..=tick {
            bus.set_now(Tick(t));
        }
    } else {
        bus.set_now(Tick(tick));
    }
}

#[test]
fn gpio_output_change_after_sample_keeps_latched_adc_value() {
    for every_tick in [false, true] {
        let mut bus = gpio_adc_bus(true);
        advance_to(&mut bus, 970, every_tick);
        write(&mut bus, m::GPIOA_BASE + gpio::BSRR, 1 << 16);
        bus.set_now(Tick(984));
        assert_eq!(read(&mut bus, ADC + 0x4c), 4095);
    }
}

#[test]
fn host_input_change_after_sample_keeps_latched_adc_value() {
    for every_tick in [false, true] {
        let mut bus = gpio_adc_bus(false);
        advance_to(&mut bus, 970, every_tick);
        bus.gpio_mut(PortId::A).set_external(0, Some(false));
        bus.set_now(Tick(984));
        assert_eq!(read(&mut bus, ADC + 0x4c), 4095);
    }
}

#[test]
fn gpio_change_before_sample_uses_new_adc_level() {
    for every_tick in [false, true] {
        let mut bus = gpio_adc_bus(true);
        advance_to(&mut bus, 950, every_tick);
        write(&mut bus, m::GPIOA_BASE + gpio::BSRR, 1 << 16);
        bus.set_now(Tick(984));
        assert_eq!(read(&mut bus, ADC + 0x4c), 0);
    }
}

fn pwm_adc_dma_bus() -> Stm32f411Bus {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x30, 1 | (1 << 22));
    write(&mut bus, RCC + 0x40, 1);
    write(&mut bus, RCC + 0x44, 1 << 8);
    write(&mut bus, m::GPIOA_BASE + gpio::AFRL, 1);
    write(&mut bus, m::GPIOA_BASE + gpio::MODER, 2);
    write(&mut bus, m::TIM2_BASE + tim::ARR, 8);
    write(&mut bus, m::TIM2_BASE + tim::CCR1, 4);
    write(&mut bus, m::TIM2_BASE + tim::CCMR1, 6 << 4);
    write(&mut bus, m::TIM2_BASE + tim::CCER, 1);
    write(&mut bus, m::TIM2_BASE + tim::CR1, 1);
    write(&mut bus, 0x4002_6418, ADC + 0x4c);
    write(&mut bus, 0x4002_641c, 0x2000_0000);
    write(&mut bus, 0x4002_6414, 8);
    write(&mut bus, 0x4002_6410, 1 | (1 << 8) | (1 << 10) | (1 << 11));
    start(&mut bus, 1 | 2 | (1 << 8) | (1 << 9) | (1 << 30));
    bus
}

fn pwm_adc_trace(bus: &Stm32f411Bus) -> Vec<(u64, u32)> {
    (0..8)
        .map(|i| {
            (
                30 * (i + 1),
                bus.peek(0x2000_0000 + 2 * i as u32, 2).unwrap(),
            )
        })
        .collect()
}

#[test]
fn pwm_adc_dma_trace_is_independent_of_one_long_jump() {
    let mut every = pwm_adc_dma_bus();
    let mut whole = pwm_adc_dma_bus();
    for t in 1..=240 {
        every.set_now(Tick(t));
    }
    whole.set_now(Tick(240));
    let expected = pwm_adc_trace(&every);
    assert!(expected.iter().any(|(_, value)| *value == 0));
    assert!(expected.iter().any(|(_, value)| *value == 4095));
    assert_eq!(pwm_adc_trace(&whole), expected);
}

proptest::proptest! {
    #[test]
    fn pwm_adc_dma_trace_survives_random_splits(parts in proptest::collection::vec(1u64..80, 1..20)) {
        let mut every = pwm_adc_dma_bus();
        let mut split = pwm_adc_dma_bus();
        for t in 1..=240 { every.set_now(Tick(t)); }
        let mut t = 0;
        for part in parts {
            t = (t + part).min(240);
            split.set_now(Tick(t));
        }
        split.set_now(Tick(240));
        proptest::prop_assert_eq!(pwm_adc_trace(&split), pwm_adc_trace(&every));
    }
}

#[test]
fn reset_gate_and_single_conversion_deadline() {
    let mut bus = Stm32f411Bus::new(None);
    assert_eq!(read(&mut bus, ADC + 0x24), 0);
    write(&mut bus, RCC + 0x44, 1 << 8);
    assert_eq!(read(&mut bus, ADC + 0x24), 0xfff);
    bus.set_analog_input(0, Some(1650));
    start(&mut bus, 1 | 1 << 30);
    assert_eq!(bus.next_event(), Some(Tick(30)));
    bus.set_now(Tick(29));
    assert_eq!(read(&mut bus, ADC), 1 << 4);
    bus.set_now(Tick(30));
    assert_eq!(read(&mut bus, ADC) & 2, 2);
    assert_eq!(read(&mut bus, ADC + 0x4c), 2048);
    assert_eq!(read(&mut bus, ADC) & 2, 0);
}

#[test]
fn resolution_alignment_and_watchdog() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    bus.set_analog_input(4, Some(3300));
    write(&mut bus, ADC + 0x34, 4);
    write(&mut bus, ADC + 0x24, 0x200);
    write(&mut bus, ADC + 4, (3 << 24) | (1 << 23) | (1 << 9) | 4);
    start(&mut bus, 1 | (1 << 11) | (1 << 30));
    bus.set_now(Tick(18));
    assert_eq!(read(&mut bus, ADC + 0x4c), 0xfc); // RM0383 figure 37, byte alignment at six bits.
    assert_ne!(read(&mut bus, ADC) & 1, 0);
    write(&mut bus, ADC, 0);
    assert_eq!(read(&mut bus, ADC) & 1, 0);
}

#[test]
fn reduced_resolution_watchdog_compares_converted_code() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    bus.set_analog_input(0, Some(1653));
    write(&mut bus, ADC + 0x24, 0x801);
    write(&mut bus, ADC + 4, (1 << 24) | (1 << 23));
    start(&mut bus, 1 | (1 << 30));
    bus.set_now(Tick(26));
    assert_eq!(read(&mut bus, ADC + 0x4c), 0x200);
    assert_eq!(read(&mut bus, ADC) & 1, 0);
}

#[test]
fn discontinuous_groups_advance_three_three_two_then_wrap() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    for ch in 0..8 {
        bus.set_analog_input(ch, Some((ch as u32 + 1) * 330));
    }
    write(&mut bus, ADC + 0x2c, 7 << 20);
    write(
        &mut bus,
        ADC + 0x34,
        (0..6).fold(0, |v, ch| v | ch << (ch * 5)),
    );
    write(&mut bus, ADC + 0x30, 6 | (7 << 5));
    write(&mut bus, ADC + 4, (1 << 8) | (1 << 11) | (2 << 13));
    for (start_tick, expected, count) in [(0, 3, 3), (90, 6, 3), (180, 8, 2), (240, 3, 3)] {
        start(&mut bus, 1);
        for tick in (start_tick + 30..=start_tick + count * 30).step_by(30) {
            bus.set_now(Tick(tick));
            assert_eq!(
                read(&mut bus, ADC) & 2 != 0,
                tick == start_tick + count * 30
            );
        }
        assert_eq!(
            read(&mut bus, ADC + 0x4c),
            ((expected as u64 * 330 * 4095 + 1650) / 3300) as u32
        );
        assert_eq!(bus.next_event(), None);
    }
}

#[test]
fn discontinuous_eocs_sets_eoc_on_each_conversion_and_resets_position() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    bus.set_analog_input(0, Some(825));
    bus.set_analog_input(1, Some(1650));
    write(&mut bus, ADC + 0x2c, 1 << 20);
    write(&mut bus, ADC + 0x34, 1 << 5);
    write(&mut bus, ADC + 4, (1 << 8) | (1 << 11) | (1 << 13));
    start(&mut bus, 1 | (1 << 10));
    bus.set_now(Tick(30));
    assert_eq!(read(&mut bus, ADC) & 2, 2);
    assert_eq!(read(&mut bus, ADC + 0x4c), 1024);
    bus.set_now(Tick(60));
    assert_eq!(read(&mut bus, ADC) & 2, 2);
    assert_eq!(read(&mut bus, ADC + 0x4c), 2048);
    write(&mut bus, ADC + 0x34, 0);
    start(&mut bus, 1 | (1 << 10));
    bus.set_now(Tick(90));
    assert_eq!(read(&mut bus, ADC + 0x4c), 1024);
    write(&mut bus, ADC + 8, 0);
    start(&mut bus, 1 | (1 << 10));
    bus.set_now(Tick(120));
    assert_eq!(read(&mut bus, ADC + 0x4c), 1024);
}

#[test]
fn discontinuous_rank_resets_on_sqr_write_and_adon_off() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    bus.set_analog_input(0, Some(825));
    bus.set_analog_input(1, Some(1650));
    write(&mut bus, ADC + 0x2c, 1 << 20);
    write(&mut bus, ADC + 0x34, 1 << 5);
    write(&mut bus, ADC + 4, (1 << 8) | (1 << 11));
    start(&mut bus, 1);
    bus.set_now(Tick(30));
    assert_eq!(read(&mut bus, ADC + 0x4c), 1024);
    write(&mut bus, ADC + 0x34, 1 << 5);
    start(&mut bus, 1);
    bus.set_now(Tick(60));
    assert_eq!(read(&mut bus, ADC + 0x4c), 1024);
    write(&mut bus, ADC + 8, 0);
    start(&mut bus, 1);
    bus.set_now(Tick(90));
    assert_eq!(read(&mut bus, ADC + 0x4c), 1024);
    start(&mut bus, 1);
    bus.set_now(Tick(120));
    assert_eq!(read(&mut bus, ADC + 0x4c), 2048);
}

#[test]
fn discontinuous_and_continuous_combination_is_reported() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    write(&mut bus, ADC + 4, 1 << 11);
    write(&mut bus, ADC + 8, 1 | 2);
    assert!(bus.take_unsupported().unwrap().contains("discontinuous"));
}

#[test]
fn discontinuous_eocs_dma_and_save_restore_mid_subgroup() {
    use mimop::state::SaveState;
    let setup = || {
        let mut system = Stm32f411System::new(None);
        system.cpu_write32(RCC + 0x44, 1 << 8).unwrap();
        system.cpu_write32(RCC + 0x30, 1 << 22).unwrap();
        for ch in 0..4 {
            system
                .bus_mut()
                .set_analog_input(ch, Some((u32::from(ch) + 1) * 660));
        }
        system.cpu_write32(ADC + 0x2c, 3 << 20).unwrap();
        system
            .cpu_write32(ADC + 0x34, (1 << 5) | (2 << 10) | (3 << 15))
            .unwrap();
        system
            .cpu_write32(ADC + 4, (1 << 8) | (1 << 11) | (1 << 13))
            .unwrap();
        system.cpu_write32(0x4002_6418, ADC + 0x4c).unwrap();
        system.cpu_write32(0x4002_641c, 0x2000_0000).unwrap();
        system.cpu_write32(0x4002_6414, 4).unwrap();
        system
            .cpu_write32(0x4002_6410, 1 | (1 << 8) | (1 << 10) | (1 << 11))
            .unwrap();
        system
            .cpu_write32(ADC + 8, 1 | (1 << 8) | (1 << 10))
            .unwrap();
        system
            .cpu_write32(ADC + 8, 1 | (1 << 8) | (1 << 10) | (1 << 30))
            .unwrap();
        system
    };
    let mut whole = setup();
    let mut split = setup();
    split.bus_mut().set_now(Tick(45));
    assert_eq!(split.bus().adc().peek(0) & 2, 0);
    let bytes = split.save_state().unwrap();
    let mut restored = Stm32f411System::new(None);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    for system in [&mut whole, &mut restored] {
        system.bus_mut().set_now(Tick(60));
        assert_eq!(system.bus().adc().peek(0) & 2, 0);
        system
            .cpu_write32(ADC + 8, 1 | (1 << 8) | (1 << 10))
            .unwrap();
        system
            .cpu_write32(ADC + 8, 1 | (1 << 8) | (1 << 10) | (1 << 30))
            .unwrap();
        system.bus_mut().set_now(Tick(120));
    }
    assert_eq!(restored.save_state().unwrap(), whole.save_state().unwrap());
    for (ch, expected) in [819, 1638, 2457, 3276].into_iter().enumerate() {
        assert_eq!(
            restored.bus().peek(0x2000_0000 + ch as u32 * 2, 2),
            Some(expected)
        );
    }
}

#[test]
fn scan_continuous_and_overrun_stops_without_read() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    bus.set_analog_input(0, Some(0));
    bus.set_analog_input(1, Some(3300));
    write(&mut bus, ADC + 0x2c, 1 << 20);
    write(&mut bus, ADC + 0x34, 1 << 5);
    write(&mut bus, ADC + 4, 1 << 8);
    start(&mut bus, 1 | 2 | (1 << 10) | (1 << 30));
    bus.set_now(Tick(90));
    assert_eq!(read(&mut bus, ADC) & (2 | 32), 2 | 32);
    assert_eq!(read(&mut bus, ADC + 0x4c), 4095);
    assert_eq!(bus.next_event(), None);
}

#[test]
fn internal_channels_and_host_precedence() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    write(&mut bus, ADC + 0x34, 17);
    start(&mut bus, 1 | (1 << 30));
    bus.set_now(Tick(30));
    assert_eq!(read(&mut bus, ADC + 0x4c), 0);
    write(&mut bus, ADC + 0x304, 1 << 23);
    start(&mut bus, 1 | (1 << 30));
    bus.set_now(Tick(60));
    assert_eq!(read(&mut bus, ADC + 0x4c), 1502);
    bus.set_analog_input(0, Some(1650));
    write(&mut bus, ADC + 0x34, 0);
    start(&mut bus, 1 | (1 << 30));
    bus.set_now(Tick(90));
    assert_eq!(read(&mut bus, ADC + 0x4c), 2048);
}

proptest::proptest! {
    #[test]
    fn split_intervals_preserve_adc_result_and_flags(parts in proptest::collection::vec(1u64..80,1..20)) {
        let setup=|| {let mut bus=Stm32f411Bus::new(None);
            write(&mut bus,RCC+0x44,1<<8);
            bus.set_analog_input(0,Some(1234));
            start(&mut bus,1|2|(1<<10)|(1<<30));
            bus};
        let mut whole=setup();let mut split=setup();
        let end=parts.iter().sum::<u64>();whole.set_now(Tick(end));
        let mut t=0;for part in parts {t+=part;split.set_now(Tick(t));}
        proptest::prop_assert_eq!(read(&mut whole,ADC),read(&mut split,ADC));
        proptest::prop_assert_eq!(read(&mut whole,ADC+0x4c),read(&mut split,ADC+0x4c));
        proptest::prop_assert_eq!(whole.next_event(),split.next_event());
    }
    #[test]
    fn randomized_adc_completion_trace_matches_tick_service(
        smp in 0u32..4, res in 0u32..4, pre in 0u32..4,
        apb in 0u32..4, scan_len in 1u32..4, cont in proptest::bool::ANY,
        voltages in proptest::collection::vec(0u32..3301, 3),
        splits in proptest::collection::vec(1u64..40, 1..20),
    ) {
        let setup = || {
            let mut bus = Stm32f411Bus::new(None);
            write(&mut bus, RCC + 0x44, 1 << 8);
            write(&mut bus, RCC + 8, (apb + 4) << 13);
            write(&mut bus, ADC + 0x304, pre << 16);
            let mut smpr2 = 0;
            for (ch, mv) in voltages.iter().enumerate() {
                bus.set_analog_input(ch as u8, Some(*mv));
                smpr2 |= smp << (3 * ch);
            }
            write(&mut bus, ADC + 0x10, smpr2);
            write(&mut bus, ADC + 0x2c, (scan_len - 1) << 20);
            write(&mut bus, ADC + 0x34, (2 << 10) | (1 << 5));
            write(&mut bus, ADC + 4, (res << 24) | if scan_len > 1 { 1 << 8 } else { 0 });
            start(&mut bus, 1 | (u32::from(cont) << 1) | (1 << 10) | (1 << 30));
            bus
        };
        let mut every = setup();
        let mut split = setup();
        let mut trace_every = Vec::new();
        let mut trace_split = Vec::new();
        let horizon = 1200;
        for t in 1..=horizon {
            every.set_now(Tick(t));
            if every.adc().peek(0) & 2 != 0 {
                let sr = every.adc().peek(0);
                let dr = read(&mut every, ADC + 0x4c);
                trace_every.push((t, dr, sr));
            }
        }
        let mut t = 0;
        let mut i = 0;
        while t < horizon {
            let due = split.next_event().map(|tick| tick.0).unwrap_or(horizon);
            let step = splits[i % splits.len()];
            i += 1;
            let target = (t + step).min(due).min(horizon);
            split.set_now(Tick(target));
            t = target;
            if split.adc().peek(0) & 2 != 0 {
                let sr = split.adc().peek(0);
                let dr = read(&mut split, ADC + 0x4c);
                trace_split.push((t, dr, sr));
            }
        }
        proptest::prop_assert_eq!(trace_every, trace_split);
    }
}

#[test]
fn dma2_stream0_circular_and_dds() {
    for dds in [false, true] {
        let mut bus = Stm32f411Bus::new(None);
        write(&mut bus, RCC + 0x44, 1 << 8);
        write(&mut bus, RCC + 0x30, 1 << 22);
        bus.set_analog_input(0, Some(825));
        write(&mut bus, 0x4002_6418, 0x4001_204c);
        write(&mut bus, 0x4002_641c, 0x2000_0000);
        write(&mut bus, 0x4002_6414, 2);
        write(&mut bus, 0x4002_6410, 1 | (1 << 8) | (1 << 10) | (1 << 11));
        start(&mut bus, 1 | 2 | (1 << 8) | ((dds as u32) << 9) | (1 << 30));
        bus.set_now(Tick(60));
        assert_eq!(bus.peek(0x2000_0000, 2), Some(1024));
        assert_eq!(bus.peek(0x2000_0002, 2), Some(1024));
        bus.set_analog_input(0, Some(1650));
        bus.set_now(Tick(120));
        if dds {
            assert!(bus.next_event().is_some());
            assert_eq!(bus.peek(0x2000_0000, 2), Some(2048));
            assert_eq!(bus.peek(0x2000_0002, 2), Some(2048));
        } else {
            assert_eq!(read(&mut bus, ADC) & 32, 0);
            assert_eq!(bus.peek(0x2000_0000, 2), Some(1024));
            assert_eq!(bus.peek(0x2000_0002, 2), Some(1024));
        }
    }
}

#[test]
fn rcc_reset_and_reserved_injected_trigger() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    write(&mut bus, ADC + 0x24, 123);
    write(&mut bus, RCC + 0x24, 1 << 8);
    assert_eq!(read(&mut bus, ADC + 0x24), 0);
    write(&mut bus, RCC + 0x24, 0);
    assert_eq!(read(&mut bus, ADC + 0x24), 0xfff);
    write(&mut bus, ADC + 8, 1 << 20 | 12 << 16);
    assert!(bus.take_unsupported().unwrap().contains("injected"));
}

#[test]
fn apb_adc_prescaler_sampling_and_resolution_timing() {
    for (apb, pre, smp, res, expected) in [
        (0, 0, 0, 0, 30),
        (0b100, 1, 1, 1, 200),
        (0b101, 2, 2, 2, 864),
        (0b110, 3, 3, 3, 3968),
    ] {
        let mut bus = Stm32f411Bus::new(None);
        write(&mut bus, RCC + 0x44, 1 << 8);
        write(&mut bus, RCC + 8, apb << 13);
        write(&mut bus, ADC + 0x304, pre << 16);
        write(&mut bus, ADC + 0x10, smp);
        write(&mut bus, ADC + 4, res << 24);
        start(&mut bus, 1 | 1 << 30);
        assert_eq!(
            bus.next_event(),
            Some(Tick(expected)),
            "{apb}/{pre}/{smp}/{res}"
        );
        bus.set_now(Tick(expected - 1));
        assert_eq!(read(&mut bus, ADC) & 2, 0);
        bus.set_now(Tick(expected));
        assert_eq!(read(&mut bus, ADC) & 2, 2);
    }
}

#[test]
fn sample_is_latched_before_late_host_change_and_irq_is_level() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    bus.set_analog_input(0, Some(0));
    write(&mut bus, ADC + 4, 1 << 5);
    start(&mut bus, 1 | 1 << 30);
    bus.set_now(Tick(7));
    bus.set_analog_input(0, Some(3300));
    bus.set_now(Tick(30));
    assert!(bus.adc().irq());
    assert_eq!(read(&mut bus, ADC + 0x4c), 0);
    assert!(!bus.adc().irq());
    start(&mut bus, 1 | 1 << 30);
    bus.set_now(Tick(60));
    assert_eq!(read(&mut bus, ADC + 0x4c), 4095);
}

#[test]
fn dma_overrun_uses_unserved_request_even_without_eocs() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    write(&mut bus, ADC + 0x2c, 2 << 20);
    write(&mut bus, ADC + 4, 1 << 8);
    start(&mut bus, 1 | (1 << 8) | (1 << 30));
    bus.set_now(Tick(30));
    assert_eq!(read(&mut bus, ADC) & (2 | 32), 0);
    assert!(bus.adc().dma_request());
    bus.set_now(Tick(60));
    assert_ne!(read(&mut bus, ADC) & 32, 0);
    assert_eq!(bus.next_event(), None);
}

#[test]
fn dds_stop_continues_without_overrun_and_dma_toggle_rearms() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    write(&mut bus, RCC + 0x30, 1 << 22);
    bus.set_analog_input(0, Some(825));
    write(&mut bus, 0x4002_6418, ADC + 0x4c);
    write(&mut bus, 0x4002_641c, 0x2000_0000);
    write(&mut bus, 0x4002_6414, 1);
    write(&mut bus, 0x4002_6410, 1 | (1 << 10) | (1 << 11));
    start(&mut bus, 1 | 2 | (1 << 8) | (1 << 30));
    bus.set_now(Tick(120));
    assert_eq!(bus.peek(0x2000_0000, 2), Some(1024));
    assert_eq!(read(&mut bus, ADC) & 32, 0);
    assert!(bus.next_event().is_some());
    assert!(!bus.adc().dma_request());
    write(&mut bus, ADC + 8, 1 | 2);
    write(&mut bus, ADC + 8, 1 | 2 | (1 << 8));
    bus.set_now(Tick(150));
    assert!(bus.adc().dma_request());
}

#[test]
fn simultaneous_adon_and_swstart_requires_second_start() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    write(&mut bus, ADC + 8, 1 | 1 << 30);
    assert_eq!(bus.next_event(), None);
    write(&mut bus, ADC + 8, 1 | 1 << 30);
    assert_eq!(bus.next_event(), Some(Tick(30)));
}

#[test]
fn pull_and_internal_channel_mapping() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    write(&mut bus, RCC + 0x30, 1);
    write(&mut bus, 0x4002_000c, 1);
    start(&mut bus, 1 | 1 << 30);
    bus.set_now(Tick(30));
    assert_eq!(read(&mut bus, ADC + 0x4c), 4095);
    write(&mut bus, 0x4002_000c, 2);
    start(&mut bus, 1 | 1 << 30);
    bus.set_now(Tick(60));
    assert_eq!(read(&mut bus, ADC + 0x4c), 0);
    for (ch, ccr, expected) in [(16, 1 << 23, 0), (18, 1 << 23, 943), (18, 3 << 22, 1024)] {
        write(&mut bus, ADC + 0x34, ch);
        write(&mut bus, ADC + 0x304, ccr);
        start(&mut bus, 1 | 1 << 30);
        let due = bus.next_event().unwrap();
        bus.set_now(due);
        assert_eq!(read(&mut bus, ADC + 0x4c), expected);
    }
}

#[test]
fn unsupported_adc_modes_are_reported() {
    for (reg, bit) in [
        (4, 1 << 10 | 1 << 12),
        (4, 1 << 11 | 1 << 12),
        (8, 1 << 20 | 13 << 16),
        (8, 1 << 28 | 13 << 24),
        (8, 1 << 28 | 14 << 24),
        (8, 1 << 20 | 14 << 16),
    ] {
        let mut bus = Stm32f411Bus::new(None);
        write(&mut bus, RCC + 0x44, 1 << 8);
        write(&mut bus, ADC + reg, bit);
        assert!(
            bus.take_unsupported().is_some(),
            "offset={reg:#x} bit={bit:#x}"
        );
    }
}

#[test]
fn mid_conversion_registers_latch_and_apb_change_syncs() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, RCC + 0x44, 1 << 8);
    bus.set_analog_input(0, Some(1650));
    bus.set_analog_input(1, Some(3300));
    start(&mut bus, 1 | 1 << 30);
    bus.set_now(Tick(5));
    write(&mut bus, ADC + 4, 3 << 24);
    write(&mut bus, ADC + 0x10, 7);
    write(&mut bus, RCC + 8, 0b100 << 13);
    assert_eq!(bus.next_event(), Some(Tick(57)));
    bus.set_now(Tick(57));
    assert_eq!(read(&mut bus, ADC + 0x4c), 2048);
}

#[test]
fn irq18_handler_dr_read_has_same_entry_time_in_batches() {
    let mut image = vec![0xff; 0x120];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    image[8..10].copy_from_slice(&0xe7feu16.to_le_bytes());
    image[0x88..0x8c].copy_from_slice(&0x0800_0101u32.to_le_bytes());
    for (i, op) in [0x4803u16, 0x6801, 0x4803, 0x6801, 0x4803, 0x6001, 0x4770]
        .iter()
        .enumerate()
    {
        image[0x100 + i * 2..0x102 + i * 2].copy_from_slice(&op.to_le_bytes());
    }
    for (i, address) in [ADC + 0x4c, 0xe000_e018, 0x2000_0000u32].iter().enumerate() {
        image[0x110 + i * 4..0x114 + i * 4].copy_from_slice(&address.to_le_bytes());
    }
    let setup = || {
        let mut sys = Stm32f411System::new(None);
        sys.bus_mut().load_flash(0, &image);
        sys.reset().unwrap();
        sys.cpu_write32(RCC + 0x44, 1 << 8).unwrap();
        sys.cpu_write32(0xe000_e100, 1 << 18).unwrap();
        sys.cpu_write32(0xe000_e014, 0x00ff_ffff).unwrap();
        sys.cpu_write32(0xe000_e018, 0).unwrap();
        sys.cpu_write32(0xe000_e010, 5).unwrap();
        sys.cpu_write32(ADC + 4, 1 << 5).unwrap();
        sys.cpu_write32(ADC + 8, 1).unwrap();
        sys.cpu_write32(ADC + 8, 1 | 1 << 30).unwrap();
        sys
    };
    let mut stepped = setup();
    for _ in 0..100 {
        assert!(stepped.step_one());
    }
    let expected = stepped.bus().peek(0x2000_0000, 4);
    assert!(expected.is_some_and(|v| v != 0));
    assert_eq!(stepped.bus().adc().peek(0) & 2, 0);
    for chunk in [1, 3, 11, 100] {
        let mut batched = setup();
        while batched.current_tick().0 < 100 {
            batched.run_until(Tick((batched.current_tick().0 + chunk).min(100)));
        }
        assert_eq!(
            batched.bus().peek(0x2000_0000, 4),
            expected,
            "chunk={chunk}"
        );
        assert_eq!(batched.bus().adc().peek(0) & 2, 0);
    }
}

#[test]
fn adc_irq_line_deasserts_after_dr_read_and_handler_runs_once() {
    let mut image = vec![0xff; 0x120];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    image[8..10].copy_from_slice(&0xe7feu16.to_le_bytes());
    image[0x88..0x8c].copy_from_slice(&0x0800_0101u32.to_le_bytes());
    for (i, op) in [0x4804u16, 0x6801, 0x4a04, 0x6813, 0x3301, 0x6013, 0x4770]
        .iter()
        .enumerate()
    {
        image[0x100 + i * 2..0x102 + i * 2].copy_from_slice(&op.to_le_bytes());
    }
    image[0x114..0x118].copy_from_slice(&(ADC + 0x4c).to_le_bytes());
    image[0x118..0x11c].copy_from_slice(&0x2000_0000u32.to_le_bytes());
    let setup = || {
        let mut sys = Stm32f411System::new(None);
        sys.bus_mut().load_flash(0, &image);
        sys.reset().unwrap();
        sys.cpu_write32(RCC + 0x44, 1 << 8).unwrap();
        sys.cpu_write32(0xe000_e100, 1 << 18).unwrap();
        sys.cpu_write32(ADC + 4, 1 << 5).unwrap();
        sys.cpu_write32(ADC + 8, 1).unwrap();
        sys.cpu_write32(ADC + 8, 1 | 1 << 30).unwrap();
        sys
    };
    let mut stepped = setup();
    for _ in 0..100 {
        assert!(stepped.step_one());
    }
    assert_eq!(stepped.bus().peek(0x2000_0000, 4), Some(1));
    assert!(!stepped.scs().nvic.line_level(18));
    let mut batched = setup();
    batched.run_until(Tick(100));
    assert_eq!(batched.bus().peek(0x2000_0000, 4), Some(1));
    assert!(!batched.scs().nvic.line_level(18));
}

#[test]
fn hardware_start_keeps_unserved_dma_request_until_overrun() {
    let mut b = Stm32f411Bus::new(None);
    write(&mut b, RCC + 0x44, 256);
    write(&mut b, RCC + 0x40, 1);
    write(&mut b, ADC + 8, 1 << 28 | 6 << 24 | 769);
    for t in [30, 60] {
        write(&mut b, m::TIM2_BASE + tim::EGR, 1);
        b.set_now(Tick(t));
    }
    assert_eq!(read(&mut b, ADC) & 32, 32);
}

// RM0383 §§11.3.9–10, 11.12.6 and RM0390 §§13.3.10–11.
#[test]
fn injected_scan_restarts_interrupted_regular_sample() {
    let mut b = Stm32f411Bus::new(None);
    write(&mut b, RCC + 0x44, 1 << 8);
    b.set_analog_input(0, Some(0));
    b.set_analog_input(1, Some(1650));
    write(&mut b, ADC + 4, 1 << 8 | 1 << 7 | 1 << 22);
    write(&mut b, ADC + 0x24, 2000);
    write(&mut b, ADC + 0x38, 1 << 20 | 1 << 10);
    write(&mut b, ADC + 0x14, 2050);
    start(&mut b, 1);
    b.set_now(Tick(10));
    write(&mut b, ADC + 8, 1 | 1 << 22);
    assert_eq!(b.take_unsupported(), None);
    assert_eq!(read(&mut b, ADC) & 24, 24);
    b.set_now(Tick(40));
    assert_eq!(read(&mut b, ADC + 60), 0xfffe);
    assert_eq!(read(&mut b, ADC) & 7, 1);
    b.set_now(Tick(70));
    assert_eq!(read(&mut b, ADC) & 7, 5);
    b.set_analog_input(0, Some(3300));
    b.set_now(Tick(99));
    assert_eq!(read(&mut b, ADC) & 2, 0);
    b.set_now(Tick(100));
    assert_eq!(read(&mut b, ADC + 76), 4095);
    assert_eq!(b.next_event(), None);
}

// RM0383 §11.3.3: the conversion in progress is reset and the new group starts.
#[test]
fn a_changed_sequence_restarts_its_group() {
    let mut b = Stm32f411Bus::new(None);
    write(&mut b, RCC + 0x44, 1 << 8);
    b.set_analog_input(0, Some(1650));
    b.set_analog_input(1, Some(3300));
    write(&mut b, ADC + 4, 1 << 8);
    write(&mut b, ADC + 0x2c, 1 << 20);
    start(&mut b, 1 | 1 << 30);
    b.set_now(Tick(40));
    write(&mut b, ADC + 0x34, 1);
    b.set_now(Tick(69));
    assert_eq!(read(&mut b, ADC) & 2, 0);
    assert_eq!(read(&mut b, ADC + 0x4c), 2048);
    b.set_now(Tick(70));
    assert_eq!(read(&mut b, ADC + 0x4c), 4095);
    b.set_now(Tick(100));
    assert_eq!(read(&mut b, ADC + 0x4c), 2048);
    assert_eq!(b.next_event(), None);

    write(&mut b, ADC + 8, 1 | 1 << 22);
    b.set_now(Tick(110));
    write(&mut b, ADC + 0x38, 1 << 15);
    b.set_now(Tick(139));
    assert_eq!(read(&mut b, ADC) & 4, 0);
    b.set_now(Tick(140));
    assert_eq!(read(&mut b, ADC + 0x3c), 4095);
    assert_eq!(b.take_unsupported(), None);
}

// RM0383 §§11.3.9–10 and RM0390 §§13.3.10–11.
#[test]
fn automatic_and_discontinuous_injection_have_distinct_boundaries() {
    for auto in [true, false] {
        let mut b = Stm32f411Bus::new(None);
        write(&mut b, RCC + 0x44, 1 << 8);
        b.set_analog_input(0, Some(1650));
        write(&mut b, ADC + 4, 256 | if auto { 1 << 10 } else { 1 << 12 });
        write(&mut b, ADC + 56, 1 << 20);
        write(&mut b, ADC + 8, 1);
        write(&mut b, ADC + 8, 1 | if auto { 1 << 30 } else { 1 << 22 });
        assert_eq!(b.take_unsupported(), None);
        let t = if auto { 60 } else { 30 };
        b.set_now(Tick(t));
        assert_eq!(read(&mut b, ADC + 60), 2048);
        assert_eq!(read(&mut b, ADC) & 6, if auto { 2 } else { 0 });
        if !auto {
            assert_eq!(b.next_event(), None);
            write(&mut b, ADC + 8, 1 | 1 << 22);
        }
        b.set_now(Tick(t + 30));
        assert_eq!(read(&mut b, ADC + 64), 2048);
        assert_ne!(read(&mut b, ADC) & 4, 0);
        assert_eq!(b.next_event(), None);
    }
}

// RM0383 §11.12.3 and figures 35–37. RM0390 §13.3, injected trigger selection.
#[test]
fn tim2_trgo_injects_and_defers_regular_start() {
    let mut b = Stm32f411Bus::new(None);
    write(&mut b, RCC + 0x44, 256);
    write(&mut b, RCC + 0x40, 1);
    b.set_analog_input(0, Some(3300));
    write(&mut b, ADC + 4, 3 << 24);
    let cr = 1 | 1 << 11 | 3 << 16 | 1 << 20;
    write(&mut b, ADC + 8, cr);
    write(&mut b, m::TIM2_BASE + tim::EGR, 1);
    assert_eq!(b.take_unsupported(), None);
    b.set_now(Tick(5));
    write(&mut b, ADC + 8, cr | 1 << 30);
    b.set_now(Tick(18));
    assert_eq!(read(&mut b, ADC + 60), 126);
    assert_eq!(read(&mut b, ADC) & 6, 4);
    b.set_now(Tick(36));
    assert_eq!(read(&mut b, ADC + 76), 252);
}

// RM0383 §11.3.9. A preempted conversion resamples even after restore.
#[test]
fn injected_restore_matches_step_one() {
    use mimop::state::SaveState;
    let mut seed = 4723u32;
    for _ in 0..8 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut s = Stm32f411System::new(None);
        s.bus_mut().load_flash(0, &0x20020000u32.to_le_bytes());
        s.bus_mut().load_flash(4, &0x08000009u32.to_le_bytes());
        s.bus_mut().load_flash(8, &[0xfe, 0xe7]);
        s.reset().unwrap();
        s.cpu_write32(RCC + 0x44, 256).unwrap();
        s.cpu_write32(ADC + 8, 1).unwrap();
        s.cpu_write32(ADC + 8, 1 | 1 << 30).unwrap();
        s.run_until(Tick(10));
        s.cpu_write32(ADC + 8, 1 | 1 << 22).unwrap();
        s.run_until(Tick(11 + u64::from(seed % 28)));
        let mut slow = s.fork().unwrap();
        s.run_until(Tick(70));
        while slow.current_tick() < Tick(70) {
            assert!(slow.step_one());
        }
        assert_eq!(s.bus().adc().peek(0) & 6, 6);
        assert_eq!(s.save_state().unwrap(), slow.save_state().unwrap());
    }
}

// RM0383 §§11.10–11.11. VBAT/4 takes priority over temperature on IN18.
#[test]
fn configurable_battery() {
    let mut b = Stm32f411Bus::new(None);
    write(&mut b, RCC + 0x44, 1 << 8);
    b.set_analog_input(252, Some(2640));
    write(&mut b, ADC + 0x304, 3 << 22);
    write(&mut b, ADC + 0x34, 18);
    start(&mut b, 1 | 1 << 30);
    b.set_now(Tick(30));
    assert_eq!(read(&mut b, ADC + 76), 819);
}

// RM0383 §11.12.3. JEXTSEL selects the EXTI15 edge independently of EXTSEL.
#[test]
fn injected_exti15_arms_after_adon() {
    let mut s = Stm32f411System::new(None);
    s.bus_mut().load_flash(0, &0x20020000u32.to_le_bytes());
    s.bus_mut().load_flash(4, &0x08000009u32.to_le_bytes());
    s.bus_mut().load_flash(8, &[0xfe, 0xe7]);
    s.reset().unwrap();
    s.cpu_write32(RCC + 0x30, 1).unwrap();
    s.cpu_write32(RCC + 0x44, 256).unwrap();
    s.cpu_write32(m::GPIOA_BASE + gpio::MODER, 0).unwrap();
    s.bus_mut()
        .gpio_mut(PortId::A)
        .set_external(15, Some(false));
    s.step_one();
    s.cpu_write32(ADC + 8, 1).unwrap();
    s.cpu_write32(ADC + 8, 1 | 15 << 16 | 1 << 20).unwrap();
    s.bus_mut().gpio_mut(PortId::A).set_external(15, Some(true));
    s.step_one();
    s.run_until(Tick(80));
    assert_eq!(read(s.bus_mut(), ADC) & 4, 4);
}
