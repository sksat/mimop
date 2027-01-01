/// RM0444 USART/LPUART register offsets.
pub mod reg {
    pub const CR1: u32 = 0;
    pub const CR2: u32 = 4;
    pub const CR3: u32 = 8;
    pub const BRR: u32 = 12;
    pub const GTPR: u32 = 16;
    pub const RTOR: u32 = 20;
    pub const RQR: u32 = 24;
    pub const ISR: u32 = 28;
    pub const ICR: u32 = 32;
    pub const RDR: u32 = 36;
    pub const TDR: u32 = 40;
    pub const PRESC: u32 = 44;
}
/// RM0444 USART/LPUART control and status bits.
pub mod bit {
    pub const CR2_SLVEN: u32 = 1;
    pub const CR2_DIS_NSS: u32 = 8;
    pub const ISR_UDR: u32 = 1 << 13;
    pub const CR3_TCBGTIE: u32 = 1 << 24;
    pub const ISR_TCBGT: u32 = 1 << 25;
    pub const ICR_TCBGTCF: u32 = 1 << 7;
    pub const CR3_SCARCNT: u32 = 7 << 17;
    pub const CR3_NACK: u32 = 1 << 4;
    pub const CR3_DEP: u32 = 1 << 15;
    pub const CR3_IRLP: u32 = 1 << 2;
    pub const CR3_ONEBIT: u32 = 1 << 11;
    pub const CR2_LBDIE: u32 = 1 << 6;
    pub const CR2_CPOL: u32 = 1 << 10;
    pub const CR2_CPHA: u32 = 1 << 9;
    pub const CR2_LBCL: u32 = 1 << 8;
    pub const CR2_TXINV: u32 = 1 << 17;
    pub const CR2_SWAP: u32 = 1 << 15;
    pub const CR2_MSBFIRST: u32 = 1 << 19;
    pub const CR2_ADDM7: u32 = 1 << 4;
    pub const RQR_MMRQ: u32 = 1 << 2;
    pub const RQR_SBKRQ: u32 = 1 << 1;
    pub const RQR_ABRRQ: u32 = 1;

    pub const ISR_SBKF: u32 = 1 << 18;
    pub const ISR_ABRF: u32 = 1 << 15;
    pub const ISR_ABRE: u32 = 1 << 14;
    pub const ISR_RTOF: u32 = 1 << 11;
    pub const ISR_EOBF: u32 = 1 << 12;
    pub const ISR_LBDF: u32 = 1 << 8;
    pub const CR1_MME: u32 = 1 << 13;
    pub const CR1_WAKE: u32 = 1 << 11;
    pub const CR3_DDRE: u32 = 1 << 13;
    pub const ISR_CMF: u32 = 1 << 17;
    pub const ISR_RWU: u32 = 1 << 19;
    pub const CR1_UE: u32 = 1;
    pub const CR1_UESM: u32 = 1 << 1;
    pub const CR1_RE: u32 = 1 << 2;
    pub const CR1_TE: u32 = 1 << 3;
    pub const CR1_IDLEIE: u32 = 1 << 4;
    pub const CR1_RXNEIE: u32 = 1 << 5;
    pub const CR1_TCIE: u32 = 1 << 6;
    pub const CR1_TXEIE: u32 = 1 << 7;
    pub const CR1_PEIE: u32 = 1 << 8;
    pub const CR1_PCE: u32 = 1 << 10;
    pub const CR1_M0: u32 = 1 << 12;
    pub const CR1_CMIE: u32 = 1 << 14;
    pub const CR1_OVER8: u32 = 1 << 15;
    pub const CR1_M1: u32 = 1 << 28;
    pub const CR1_FIFOEN: u32 = 1 << 29;
    pub const CR1_TXFEIE: u32 = 1 << 30;
    pub const CR1_RXFFIE: u32 = 1 << 31;
    pub const CR2_CLKEN: u32 = 1 << 11;
    pub const CR2_STOP: u32 = 3 << 12;
    pub const CR2_LINEN: u32 = 1 << 14;
    pub const CR2_ABREN: u32 = 1 << 20;
    pub const CR2_RTOEN: u32 = 1 << 23;
    pub const CR3_EIE: u32 = 1;
    pub const CR3_IREN: u32 = 1 << 1;
    pub const CR3_HDSEL: u32 = 1 << 3;
    pub const CR3_SCEN: u32 = 1 << 5;
    pub const CR3_DMAR: u32 = 1 << 6;
    pub const CR3_DMAT: u32 = 1 << 7;
    pub const CR3_RTSE: u32 = 1 << 8;
    pub const CR3_CTSE: u32 = 1 << 9;
    pub const CR3_CTSIE: u32 = 1 << 10;
    pub const CR3_OVRDIS: u32 = 1 << 12;
    pub const CR3_DEM: u32 = 1 << 14;
    pub const CR3_WUS: u32 = 3 << 20;
    pub const WUS_START: u32 = 2 << 20;
    pub const WUS_RXNE: u32 = 3 << 20;
    pub const CR3_WUFIE: u32 = 1 << 22;
    pub const ISR_WUF: u32 = 1 << 20;
    pub const ICR_WUCF: u32 = 1 << 20;
    pub const CR3_TXFTIE: u32 = 1 << 23;
    pub const CR3_RXFTIE: u32 = 1 << 28;
    pub const ISR_PE: u32 = 1;
    pub const ISR_FE: u32 = 1 << 1;
    pub const ISR_NE: u32 = 1 << 2;
    pub const ISR_ORE: u32 = 1 << 3;
    pub const ISR_IDLE: u32 = 1 << 4;
    pub const ISR_RXFNE: u32 = 1 << 5;
    pub const ISR_RXNE: u32 = ISR_RXFNE;
    pub const ISR_TC: u32 = 1 << 6;
    pub const ISR_TXFNF: u32 = 1 << 7;
    pub const ISR_TXE: u32 = ISR_TXFNF;
    pub const ISR_CTSIF: u32 = 1 << 9;
    pub const ISR_CTS: u32 = 1 << 10;
    pub const ISR_BUSY: u32 = 1 << 16;
    pub const ISR_TEACK: u32 = 1 << 21;
    pub const ISR_REACK: u32 = 1 << 22;
    pub const ISR_TXFE: u32 = 1 << 23;
    pub const ISR_RXFF: u32 = 1 << 24;
    pub const ISR_RXFT: u32 = 1 << 26;
    pub const ISR_TXFT: u32 = 1 << 27;
    pub const ICR_PECF: u32 = 1;
    pub const ICR_FECF: u32 = 1 << 1;
    pub const ICR_NCF: u32 = 1 << 2;
    pub const ICR_ORECF: u32 = 1 << 3;
    pub const ICR_IDLECF: u32 = 1 << 4;
    pub const ICR_TCCF: u32 = 1 << 6;
    pub const ICR_CTSCF: u32 = 1 << 9;
    pub const RQR_RXFRQ: u32 = 1 << 3;
    pub const RQR_TXFRQ: u32 = 1 << 4;
}
/// Register masks and implementation class from RM0444's USART implementation table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsartV2Capabilities {
    pub flow_control: bool,
    pub fifo: bool,
    pub lp: bool,
    pub cr1: u32,
    pub cr2: u32,
    pub cr3: u32,
    pub brr: u32,
    pub gtpr: u32,
    pub rtor: u32,
    pub rqr: u32,
    pub icr: u32,
    pub presc: u32,
}
impl UsartV2Capabilities {
    pub const FULL: Self = Self {
        flow_control: false,
        fifo: true,
        lp: false,
        cr1: 0xffff_ffff,
        cr2: 0xffff_ff79,
        cr3: 0xfffe_ffff,
        brr: 0xffff,
        gtpr: 0xffff,
        rtor: 0xffff_ffff,
        rqr: 0x1f,
        icr: 0x123bff,
        presc: 0xf,
    };
    // USART3/4 have the reduced RM0444 implementation despite SVD derivedFrom USART1.
    pub const BASIC: Self = Self {
        flow_control: false,
        fifo: false,
        lp: false,
        cr1: 0x13ff_fffd,
        cr2: 0xff0f_bf19,
        cr3: 0x0000_ffc9,
        brr: 0xffff,
        gtpr: 0,
        rtor: 0,
        rqr: 0x1e,
        icr: 0x23ff,
        presc: 0,
    };
    pub const LP: Self = Self {
        flow_control: false,
        fifo: true,
        lp: true,
        cr1: 0xf3ff_7fff,
        cr2: 0xff0f_b010,
        cr3: 0xfef0_f7c9,
        brr: 0xfffff,
        gtpr: 0,
        rtor: 0,
        rqr: 0x1f,
        icr: 0x12025f,
        presc: 0xf,
    };
    pub(super) fn mask(self, offset: u32) -> u32 {
        match offset {
            reg::CR1 => self.cr1,
            reg::CR2 => self.cr2,
            reg::CR3 => self.cr3,
            reg::BRR => self.brr,
            reg::GTPR => self.gtpr,
            reg::RTOR => self.rtor,
            reg::RQR => self.rqr,
            reg::ICR => self.icr,
            reg::TDR => 0x1ff,
            reg::PRESC => self.presc,
            _ => 0,
        }
    }
}
