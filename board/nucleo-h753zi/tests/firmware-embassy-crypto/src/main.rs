#![no_std]
#![no_main]

use embassy_stm32::{
    bind_interrupts,
    cryp::{self, AesCbc, AesCtr, AesGcm, Cryp, Direction},
    dma,
    hash::{self, Algorithm, DataType, Hash},
    peripherals,
    usart::Uart,
};
use {defmt_rtt as _, panic_probe as _};

bind_interrupts!(struct Irqs {
    HASH_RNG => hash::InterruptHandler<peripherals::HASH>;
    CRYP => cryp::InterruptHandler<peripherals::CRYP>;
    DMA1_STREAM0 => dma::InterruptHandler<peripherals::DMA1_CH0>;
    DMA1_STREAM1 => dma::InterruptHandler<peripherals::DMA1_CH1>;
    DMA1_STREAM2 => dma::InterruptHandler<peripherals::DMA1_CH2>;
});

#[embassy_executor::main]
async fn main(_spawner: embassy_executor::Spawner) {
    let mut p = embassy_stm32::init(Default::default());
    let mut uart = Uart::new_blocking(p.USART3, p.PD9, p.PD8, Default::default()).unwrap();
    let mut hash = Hash::new_blocking(p.HASH, Irqs);
    let mut channel = dma::Channel::new(p.DMA1_CH0, Irqs);
    let mut report = |label: &[u8], bytes: &[u8]| {
        uart.blocking_write(label).unwrap();
        const HEX: &[u8] = b"0123456789abcdef";
        for &b in bytes {
            uart.blocking_write(&[HEX[(b >> 4) as usize], HEX[(b & 15) as usize]])
                .unwrap();
        }
        uart.blocking_write(b"\r\n").unwrap();
    };

    for dma in [false, true] {
        // Embassy 0.6.0 retains NPBLB after a partial GCM payload.
        let mut cryp = Cryp::new(
            p.CRYP.reborrow(),
            p.DMA1_CH1.reborrow(),
            p.DMA1_CH2.reborrow(),
            Irqs,
        );
        macro_rules! invoke {
            ($driver:ident,$blocking:ident,$async:ident,$($arg:expr),*) => {
                if dma { $driver.$async($($arg),*).await } else { $driver.$blocking($($arg),*) }
            };
        }
        let key = [1; 16];
        let iv = [2; 16];

        if dma {
            hash.start(Algorithm::SHA256, DataType::Width8, None);
            feed(&mut channel, &[3; 140]).await;
            report(b"SHA256 ", &dma_digest());
            hash.start(Algorithm::SHA256, DataType::Width8, Some(&key));
            feed(&mut channel, &key).await;
            feed(&mut channel, &[4; 140]).await;
            feed(&mut channel, &key).await;
            report(b"HMAC ", &dma_digest());
        } else {
            let mut digest = [0; 32];
            // Each saved context includes at least one hardware compression.
            let mut sha = hash.start(Algorithm::SHA256, DataType::Width8, None);
            let mut mac = hash.start(Algorithm::SHA256, DataType::Width8, Some(&key));
            hash.update_blocking(&mut sha, &[3; 140]);
            hash.update_blocking(&mut mac, &[4; 140]);
            hash.finish_blocking(sha, &mut digest);
            report(b"SHA256 ", &digest);
            hash.finish_blocking(mac, &mut digest);
            report(b"HMAC ", &digest);
        }
        let mut out = [0; 32];
        macro_rules! transform {
            ($cipher:expr,$direction:ident,$input:expr,$label:expr) => {{
                let cipher = $cipher;
                let mut ctx = invoke!(cryp, start_blocking, start, &cipher, Direction::$direction);
                invoke!(
                    cryp,
                    payload_blocking,
                    payload,
                    &mut ctx,
                    $input,
                    &mut out,
                    true
                );
                report($label, &out);
            }};
        }
        transform!(AesCtr::new(&key, &iv), Encrypt, &[5; 32], b"CTR ");
        // CCM in embassy-stm32 0.6.0 waits for IFEM with B0 queued and CRYPEN clear (RM0433 §35.4.15).
        let cipher = AesGcm::new(&key, &[2; 12]);
        let mut ctx = invoke!(cryp, start_blocking, start, &cipher, Direction::Encrypt);
        invoke!(cryp, aad_blocking, aad, &mut ctx, b"additional data", true);
        invoke!(
            cryp,
            payload_blocking,
            payload,
            &mut ctx,
            &[5; 23],
            &mut out[..23],
            true
        );
        let tag = invoke!(cryp, finish_blocking, finish, ctx);
        report(b"GCM ", &out[..23]);
        report(b"TAG ", &tag);
        // CBC after GCM: the driver changes ALGOMODE in two writes.
        // Embassy 0.6.0 unconditionally prepares the CBC decryption key, even for encryption.
        transform!(
            AesCbc::new(&key, &iv),
            Decrypt,
            &[
                47, 150, 24, 91, 109, 160, 222, 100, 9, 59, 38, 70, 201, 123, 13, 74, 79, 40, 133,
                144, 51, 190, 95, 24, 88, 10, 198, 12, 2, 118, 8, 168
            ],
            b"CBC "
        );
    }
    uart.blocking_flush().unwrap();
}

// Hash::accumulate in 0.6.0 passes a word count as a byte slice length.
// Channel::write_raw needs the full byte count to derive NDTR for PSIZE=32.
async fn feed(channel: &mut dma::Channel<'_>, bytes: &[u8]) {
    let h = embassy_stm32::pac::HASH;
    h.str().write(|w| w.set_nblw(0));
    // SAFETY: request 78 targets HASH_DIN. The immutable buffer lives through TC.
    let transfer = unsafe { channel.write_raw(78, bytes, h.din().as_ptr(), Default::default()) };
    h.cr().modify(|w| w.set_dmae(true));
    transfer.await;
    while !h.sr().read().dinis() {}
}

fn dma_digest() -> [u8; 32] {
    let h = embassy_stm32::pac::HASH;
    while !h.sr().read().dcis() {}
    let mut out = [0; 32];
    for (i, word) in out.chunks_exact_mut(4).enumerate() {
        word.copy_from_slice(&h.hr(i).read().to_be_bytes());
    }
    out
}
