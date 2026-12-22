use super::Eth;
use serde::{Deserialize, Serialize};
use std::ops::{Index, IndexMut};

macro_rules! registers {
    ($($name:ident $off:literal $reset:literal $mask:literal;)*) => {
        $(pub const $name: u32 = $off;)*
        const RESET: &[u32] = &[$($reset,)*];

        fn index(off: u32) -> Option<usize> {
            #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
            enum Slot { $($name,)* }
            match off {
                $($off => Some(Slot::$name as usize),)*
                _ => None,
            }
        }

        const OFFSETS: &[u32] = &[$($off,)*];

        impl Eth {
            pub fn implemented(off: u32) -> bool {
                index(off).is_some()
            }
            pub fn writable_mask(off: u32) -> u32 {
                match off {
                    $($off => $mask,)*
                    _ => 0,
                }
            }
        }
    };
}

// RM0433 §58.11.2–4 pp.2918–3001. Offset, reset, writable bits.
registers! {
    MACCR 0x0000 0x00008000 0xfffb7f7f;
    MACECR 0x0004 0x00000000 0x3f073fff;
    MACPFR 0x0008 0x00000000 0x803107ff;
    MACWTR 0x000c 0x00000000 0x0000010f;
    MACHT0R 0x0010 0x00000000 0xffffffff;
    MACHT1R 0x0014 0x00000000 0xffffffff;
    MACVTR 0x0050 0x00000000 0xbf7fffff;
    MACVHTR 0x0058 0x00000000 0x0000ffff;
    MACVIR 0x0060 0x00000000 0x001fffff;
    MACIVIR 0x0064 0x00000000 0x001fffff;
    MACQTXFCR 0x0070 0x00000000 0xffff00f3;
    MACRXFCR 0x0090 0x00000000 0x00000003;
    MACISR 0x00b0 0x00000000 0x00000000;
    MACIER 0x00b4 0x00000000 0x00007038;
    MACRXTXSR 0x00b8 0x00000000 0x00000000;
    MACPCSR 0x00c0 0x00000000 0x80000607;
    MACLCSR 0x00d0 0x00000000 0x003b0000;
    MAC1USTCR 0x00dc 0x00000063 0x00000fff;
    MACVR 0x0110 0x00003142 0x00000000;
    MACDR 0x0114 0x00000000 0x00000000;
    MACHWF0R 0x011c 0x0a0d73f5 0x00000000;
    MACHWF1R 0x0120 0x11041904 0x00000000;
    MACHWF2R 0x0124 0x41000000 0x00000000;
    MACHWF3R 0x0128 0x00000020 0x00000000;
    MACMDIOAR 0x0200 0x00000000 0x0fff7f1f;
    MACMDIODR 0x0204 0x00000000 0xffffffff;
    MACA0HR 0x0300 0x8000ffff 0x0000ffff;
    MACA0LR 0x0304 0xffffffff 0xffffffff;
    MACA1HR 0x0308 0x0000ffff 0xff00ffff;
    MACA1LR 0x030c 0xffffffff 0xffffffff;
    MACA2HR 0x0310 0x0000ffff 0xff00ffff;
    MACA2LR 0x0314 0xffffffff 0xffffffff;
    MACA3HR 0x0318 0x0000ffff 0xff00ffff;
    MACA3LR 0x031c 0xffffffff 0xffffffff;
    MMC_CONTROL 0x0700 0x00000000 0x0000013f;
    MMC_RX_INTERRUPT 0x0704 0x00000000 0x00000000;
    MMC_TX_INTERRUPT 0x0708 0x00000000 0x00000000;
    MMC_RX_INTERRUPT_MASK 0x070c 0x00000000 0x0c020060;
    MMC_TX_INTERRUPT_MASK 0x0710 0x00000000 0x0c20c000;
    TX_PACKET_COUNT_GOOD 0x0768 0x00000000 0x00000000;
    RX_CRC_ERROR_PACKETS 0x0794 0x00000000 0x00000000;
    RX_UNICAST_PACKETS_GOOD 0x07c4 0x00000000 0x00000000;
    MACTSCR 0x0b00 0x00002000 0x00000000;
    MTLOMR 0x0c00 0x00000000 0x00000302;
    MTLISR 0x0c20 0x00000000 0x00000000;
    MTLTXQOMR 0x0d00 0x00070008 0x00070073;
    MTLTXQUR 0x0d04 0x00000000 0x00000000;
    MTLTXQDR 0x0d08 0x00000000 0x00000000;
    MTLQICSR 0x0d2c 0x00000000 0x01010101;
    MTLRXQOMR 0x0d30 0x00700000 0x0000007b;
    MTLRXQMPOCR 0x0d34 0x00000000 0x00000000;
    MTLRXQDR 0x0d38 0x00000000 0x00000000;
    DMAMR 0x1000 0x00000000 0x00037803;
    DMASBMR 0x1004 0x00000000 0x00005001;
    DMAISR 0x1008 0x00000000 0x00000000;
    DMADSR 0x100c 0x00000000 0x00000000;
    DMACCR 0x1100 0x00000000 0x001d3fff;
    DMACTXCR 0x1104 0x00000000 0x003f1011;
    DMACRXCR 0x1108 0x00000000 0x803f7ff9;
    DMACTXDLAR 0x1114 0x00000000 0xfffffffc;
    DMACRXDLAR 0x111c 0x00000000 0xfffffffc;
    DMACTXDTPR 0x1120 0x00000000 0xfffffffc;
    DMACRXDTPR 0x1128 0x00000000 0xfffffffc;
    DMACTXRLR 0x112c 0x00000000 0x000003ff;
    DMACRXRLR 0x1130 0x00000000 0x00ff03ff;
    DMACIER 0x1134 0x00000000 0x0000ffc7;
    DMACRXIWTR 0x1138 0x00000000 0x000300ff;
    DMACCATXDR 0x1144 0x00000000 0x00000000;
    DMACCARXDR 0x114c 0x00000000 0x00000000;
    DMACCATXBR 0x1154 0x00000000 0x00000000;
    DMACCARXBR 0x115c 0x00000000 0x00000000;
    DMACSR 0x1160 0x00000000 0x0000ffc7;
    DMACMFCR 0x116c 0x00000000 0x00000000;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Registers(#[serde(with = "essiun_core::state::array")] [u32; RESET.len()]);
impl Registers {
    pub(super) fn valid(&self) -> bool {
        OFFSETS
            .iter()
            .copied()
            .zip(&self.0)
            .zip(RESET)
            .all(|((off, &value), reset)| {
                let mutable = match off {
                    MACRXTXSR => 0x101,
                    MMC_RX_INTERRUPT => 0x20020,
                    MMC_TX_INTERRUPT => 1 << 21,
                    RX_UNICAST_PACKETS_GOOD
                    | TX_PACKET_COUNT_GOOD
                    | RX_CRC_ERROR_PACKETS
                    | DMACCATXDR
                    | DMACCARXDR
                    | DMACCATXBR
                    | DMACCARXBR => !0,
                    MTLRXQMPOCR => 0x0fff0fff,
                    MTLTXQUR => 0xfff,
                    DMACSR => 0x3fffc7,
                    DMACMFCR => 0x87ff,
                    _ => Eth::writable_mask(off),
                };
                (value ^ reset) & !mutable == 0 && check(off, value).is_ok()
            })
    }
}

impl Default for Registers {
    fn default() -> Self {
        Self(RESET.try_into().unwrap())
    }
}

impl Index<u32> for Registers {
    type Output = u32;
    fn index(&self, offset: u32) -> &u32 {
        &self.0[index(offset).unwrap()]
    }
}

impl IndexMut<u32> for Registers {
    fn index_mut(&mut self, offset: u32) -> &mut u32 {
        &mut self.0[index(offset).unwrap()]
    }
}

pub(super) fn check(off: u32, v: u32) -> Result<(), &'static str> {
    match off {
        MACQTXFCR if v & 3 != 0 => Err("ETH transmit flow control"),
        MACRXFCR if v & 1 != 0 => Err("ETH receive flow control"),
        MACCR if v & 0x07000000 != 0 => Err("ETH interpacket gap"),
        MACCR if v & (1 << 11) != 0 => Err("ETH full-duplex carrier sense"),
        MACCR if v & 12 != 0 => Err("ETH preamble length"),
        MACECR if v & (1 << 24) != 0 => Err("ETH extended interpacket gap"),
        MACECR if v & (1 << 17) != 0 => Err("ETH slow protocol detection"),
        MACVTR if v & 0x140000 != 0 => Err("ETH VLAN type selection"),
        MACPCSR if v >> 31 != 0 => Err("ETH wake-up filter reset"),
        MACIER if v & 8 != 0 => Err("ETH PHY interrupt"),
        MMC_CONTROL if v & 256 != 0 => Err("ETH dropped broadcast counters"),
        MTLOMR if v & 2 != 0 => Err("ETH drop transmit status"),
        DMACTXCR if v & 16 != 0 => Err("ETH second packet operation"),
        MACCR if v & 0x2002 == 2 => Err("ETH half duplex transmission"),
        MACCR if v & 0x70000000 != 0 => Err("ETH source address insertion"),
        MACCR if v >> 31 != 0 => Err("ETH ARP offload"),
        MACPFR if v & 0x300000 != 0 => Err("ETH L3/L4 filtering"),
        MACPFR if v & 0x10000 != 0 => Err("ETH VLAN filtering"),
        MACVTR if v & (1 << 25) != 0 => Err("ETH VLAN hash filtering"),
        MACVTR if v & 0x30600000 != 0 => Err("ETH VLAN stripping"),
        MACVIR | MACIVIR if v & 0x130000 != 0 => Err("ETH VLAN insertion"),
        MACPCSR if v & 0x607 != 0 => Err("ETH power management"),
        MACLCSR if v & 0x390000 != 0 => Err("ETH LPI"),
        MACMDIOAR if v & 2 != 0 => Err("ETH Clause 45 MDIO"),
        DMAMR if v >> 16 == 3 => Err("ETH reserved interrupt mode"),
        DMACTXCR if v & 4096 != 0 => Err("ETH segmentation offload"),
        MMC_CONTROL if v & 17 == 16 => Err("ETH MMC preset"),
        _ => Ok(()),
    }
}
