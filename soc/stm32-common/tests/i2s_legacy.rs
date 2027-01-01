use mimop::{components::audio::AudioSample, state::RestoreState, time::Tick};
use mimop_stm32_common::ip::{
    spi::{Controller, Generation, Spi, SpiBus, bit::*, reg::*},
    spi_v2::{SpiV2, SpiV2Capabilities},
};
use serde::{Serialize, de::DeserializeOwned};

// RM0383 §20.4.3 Figs.212,221 and §§20.4.5–8, RM0390 §26.6, RM0444 §35.7.
fn halfwords<I: Generation + Serialize + DeserializeOwned>(mut s: Controller<I>, standard: u32) {
    let cfg = 0xc00 | (2 << 8) | 3 | standard;
    s.write(I2SPR, 2, !0, Tick(0));
    s.write(CR2, CR2_TXDMAEN | CR2_TXEIE, !0, Tick(0));
    s.write(I2SCFGR, cfg, !0, Tick(0));
    assert_eq!(s.unsupported(), None);
    s.set_i2s_clock(1, 1, Tick(0));
    s.audio_port().unwrap();
    assert!(s.tx_dma_request() && s.irq_line());
    let (first, last) = if standard == 32 {
        (0x0081, 0x2345)
    } else {
        (0x8123, 0x4500)
    };
    s.write(DR, first, !0, Tick(0));
    assert!(!s.tx_dma_request());
    s.sync(Tick(4), &mut Disconnected);
    assert!(s.tx_dma_request());
    s.write(DR, last, !0, Tick(4));
    s.sync(Tick(43), &mut Disconnected);
    let mut s: Controller<I> = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    s.validate_restored().unwrap();
    s.sync(Tick(128), &mut Disconnected);
    let sample = s.audio_port().unwrap().take().unwrap();
    assert_eq!((sample.channel, sample.value), (0, 0xff812345u32 as i32));
    s.write(I2SCFGR, 0x800, !0, Tick(128));
    s.write(CR2, CR2_RXDMAEN | CR2_RXNEIE, !0, Tick(128));
    s.write(I2SCFGR, cfg | 256, !0, Tick(128));
    s.audio_port()
        .unwrap()
        .enqueue(AudioSample {
            tick: Tick(128),
            channel: 0,
            value: sample.value,
        })
        .unwrap();
    for (t, v) in [(192, first), (256, last)] {
        s.sync(Tick(t), &mut Disconnected);
        assert!(s.rx_dma_request() && s.irq_line());
        assert_eq!(s.read(DR, Tick(t)), v);
        assert!(!s.rx_dma_request());
    }
}
#[test]
fn split_audio_samples() {
    for std in [0, 16, 32, 48, 48 | 128] {
        halfwords(Spi::new(), std);
        halfwords(SpiV2::new(SpiV2Capabilities::I2S), std);
    }
}
struct Disconnected;
impl SpiBus for Disconnected {
    fn exchange(&mut self, _: u16, _: u8) -> u16 {
        panic!("unexpected SPI transfer")
    }
}
