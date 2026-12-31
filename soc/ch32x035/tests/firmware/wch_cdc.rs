//! Poll WCH USBFS directly, using automatic toggles and one bidirectional data endpoint.
#![no_std]
#![no_main]

use ch32_hal::{
    pac::{
        self,
        usb::{regs::*, vals::UsbToken, Usbd},
    },
    rcc,
};
use panic_halt as _;

const DEVICE: [u8; 18] = [
    18, 1, 0, 2, 2, 0, 0, 64, 0xde, 0xc0, 0xfe, 0xca, 0, 1, 0, 0, 0, 1,
];
const CONFIG: [u8; 62] = [
    9, 2, 62, 0, 2, 1, 0, 128, 50, 9, 4, 0, 0, 1, 2, 2, 1, 0, 5, 36, 0, 16, 1, 4, 36, 2, 2, 5, 36,
    6, 0, 1, 7, 5, 130, 3, 8, 0, 16, 9, 4, 1, 0, 2, 10, 0, 0, 0, 7, 5, 1, 2, 64, 0, 0, 7, 5, 129,
    2, 64, 0, 0,
];

#[repr(align(4))]
struct Buffers([u8; 192]);

#[qingke_rt::entry]
fn main() -> ! {
    let _p = ch32_hal::init(ch32_hal::Config {
        rcc: rcc::Config::SYSCLK_FREQ_48MHZ_HSI,
        ..Default::default()
    });
    pac::RCC.ahbpcenr().modify(|w| w.set_usbfsen(true));
    pac::AFIO.ctlr().modify(|w| {
        w.set_udp_pue(3);
        w.set_udm_pue(0);
        w.set_usb_ioen(true)
    });
    let usb = unsafe { Usbd::from_ptr(pac::USBFS.as_ptr()) };
    let mut buf = Buffers([0; 192]);
    let base = buf.0.as_mut_ptr();
    usb.ctrl().write_value(UsbBaseCtrl(6));
    usb.ctrl().write_value(UsbBaseCtrl(0));
    for i in 0..2 {
        usb.uep0123_dma(i)
            .write(|w| w.set_buf_addr((base as u16) + 64 * i as u16));
    }
    usb.ctrl().write_value(UsbBaseCtrl(0x29));
    usb.udev_ctrl().write_value(UdevCtrl(0x81));
    let mut address = None;
    let ep0 = usb.uep01234_ctrl(0);
    let data = usb.uep01234_ctrl(1);
    loop {
        let f = usb.int_fg().read();
        if f.bus_rst() {
            usb.dev_ad().write_value(UsbDevAd(0));
            usb.uep4_1_mod().write_value(UepMod(0));
            ep0.write_value(UepCtrl(2));
            data.write_value(UepCtrl(0x1a));
            usb.int_fg().write_value(UsbIntFg(1));
            address = None;
        } else if f.transfer() {
            let s = usb.int_st().read();
            let read = |i| unsafe { base.add(i).read_volatile() };
            match (s.mask_uis_endp(), s.mask_token()) {
                (0, UsbToken::SETUP) => {
                    let mut reply: &[u8] = &[];
                    let req = read(1);
                    match req {
                        6 => reply = if read(3) == 1 { &DEVICE } else { &CONFIG },
                        5 => address = Some(read(2)),
                        9 => {
                            usb.uep4_1_mod().write_value(UepMod(0xc0));
                            usb.uep2_3_mod().write_value(UepMod(4));
                            usb.uep01234_ctrl(2).write_value(UepCtrl(10))
                        }
                        34 => data
                            .modify(|w| w.0 = (w.0 & 0xf0) | if read(2) & 1 == 1 { 2 } else { 10 }),
                        _ => {}
                    }
                    let n = reply.len().min(read(6) as usize);
                    for (i, &b) in reply[..n].iter().enumerate() {
                        unsafe { base.add(i).write_volatile(b) }
                    }
                    usb.uep01234_t_len(0).write_value(UepTLen(n as u8));
                    ep0.write_value(UepCtrl(if req == 32 { 0x82 } else { 0x48 }));
                }
                (0, UsbToken::IN) => {
                    if let Some(a) = address.take() {
                        usb.dev_ad().write_value(UsbDevAd(a))
                    }
                    ep0.write_value(UepCtrl(0x82));
                }
                (0, UsbToken::OUT) => {
                    usb.uep01234_t_len(0).write_value(UepTLen(0));
                    ep0.write_value(UepCtrl(0x48))
                }
                (1, UsbToken::OUT) if s.tog_ok() => {
                    let n = usb.rx_len().read().rx_len() as usize;
                    for i in 0..n {
                        unsafe { base.add(128 + i).write_volatile(read(64 + i)) }
                    }
                    usb.uep01234_t_len(1).write_value(UepTLen(n as u8));
                    data.modify(|w| w.0 = (w.0 & 0xf0) | 8);
                }
                (1, UsbToken::IN) => data.modify(|w| w.0 = (w.0 & 0xf0) | 2),
                _ => {}
            }
            usb.int_fg().write_value(UsbIntFg(2));
        }
    }
}
