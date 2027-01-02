use super::*;
impl Controller {
    pub(super) fn needs_warning(&self) -> bool {
        self.registers[USB_MUXING] & (USB_MUXING_TO_DIGITAL_PAD | USB_MUXING_TO_EXTPHY) != 0
            || !self.hosting() && self.registers[USB_PWR] & USB_PWR_VBUS_EN_OVERRIDE_EN != 0
            || !self.hosting() && self.registers[MAIN_CTRL] & MAIN_CTRL_SIM_TIMING != 0
            || self.registers[USBPHY_TRIM]
                != USBPHY_TRIM_DM_PULLDN_TRIM | USBPHY_TRIM_DP_PULLDN_TRIM
            || self.registers[SIE_CTRL] & SIE_CTRL_RPU_OPT != 0
            || self.registers[USBPHY_DIRECT_OVERRIDE]
                & (USBPHY_DIRECT_OVERRIDE_DM_PULLDN_EN_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_DP_PULLDN_EN_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_DM_PULLUP_HISEL_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_DP_PULLUP_HISEL_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_TX_FSSLEW_OVERRIDE_EN)
                != 0
            || self.is_rp2350()
                && !self.hosting()
                && self.registers[LINESTATE_TUNING] & !LINESTATE_TUNING_DEV_LS_WAKE_FIX != 0x78
    }
    pub(super) fn signal(&self, enable: u32, value: u32, normal: bool) -> bool {
        if self.registers[USBPHY_DIRECT_OVERRIDE] & enable != 0 {
            self.registers[USBPHY_DIRECT] & value != 0
        } else {
            normal
        }
    }
    /// The pads of GPIO15 and GPIO16 replace the PHY as the input of the controller. The PHY can
    /// still drive the pull-up of DP.
    pub(super) fn on_digital_pads(&self) -> bool {
        self.registers[USB_MUXING] & (USB_MUXING_TO_DIGITAL_PAD | USB_MUXING_TO_PHY)
            == USB_MUXING_TO_DIGITAL_PAD
    }
    /// The levels of both pads at the controller, DP in bit 0.
    pub(super) fn set_digital_pads(&mut self, levels: u32) {
        self.registers[SIE_STATUS] &= !LINE_STATE;
        if self.on_digital_pads() {
            self.registers[SIE_STATUS] |= levels << 2;
        }
    }
    pub(super) fn line_state(&self, at: u64) -> u32 {
        if self.on_digital_pads() {
            self.registers[SIE_STATUS] & LINE_STATE
        } else if self
            .reset_until()
            .is_some_and(|t| t.saturating_sub(at) > RESET_IDLE)
        {
            0 // SE0 of the host
        } else {
            (self.rx() & 6) << 1
        }
    }
    pub(super) fn attached(&self) -> bool {
        let mux = self.registers[USB_MUXING];
        let sie = self.registers[SIE_CTRL];
        self.cable
            && self.clock
            && self.registers[MAIN_CTRL] & (HOST_ENABLED | MAIN_CTRL_PHY_ISO)
                == MAIN_CTRL_CONTROLLER_EN
            && (self.on_digital_pads()
                || mux & (USB_MUXING_TO_PHY | USB_MUXING_SWAP_DPDM | USB_MUXING_USBPHY_AS_GPIO)
                    == USB_MUXING_TO_PHY)
            && sie & SIE_CTRL_DIRECT_EN == 0
            && self.signal(
                USBPHY_DIRECT_OVERRIDE_DP_PULLUP_EN_OVERRIDE_EN,
                USBPHY_DIRECT_DP_PULLUP_EN,
                sie & SIE_CTRL_PULLUP_EN != 0 && !self.on_digital_pads(),
            )
            && !self.signal(
                USBPHY_DIRECT_OVERRIDE_RX_PD_OVERRIDE_EN,
                USBPHY_DIRECT_RX_PD,
                sie & SIE_CTRL_TRANSCEIVER_PD != 0,
            )
            && !self.signal(
                USBPHY_DIRECT_OVERRIDE_TX_PD_OVERRIDE_EN,
                USBPHY_DIRECT_TX_PD,
                sie & SIE_CTRL_TRANSCEIVER_PD != 0,
            )
    }
    pub(super) fn rx(&self) -> u32 {
        self.sample_lines(self.registers[SIE_STATUS] & SPEED)
    }
    pub(super) fn sample_lines(&self, speed: u32) -> u32 {
        let sie = self.registers[SIE_CTRL];
        let direct = sie & SIE_CTRL_DIRECT_EN != 0;
        let pd = sie & SIE_CTRL_TRANSCEIVER_PD != 0;
        let tx = !self.signal(
            USBPHY_DIRECT_OVERRIDE_TX_PD_OVERRIDE_EN,
            USBPHY_DIRECT_TX_PD,
            pd,
        );
        let diff = self.signal(
            USBPHY_DIRECT_OVERRIDE_TX_DIFFMODE_OVERRIDE_EN,
            USBPHY_DIRECT_TX_DIFFMODE,
            false,
        );
        let dp_oe = self.signal(
            USBPHY_DIRECT_OVERRIDE_TX_DP_OE_OVERRIDE_EN,
            USBPHY_DIRECT_TX_DP_OE,
            direct,
        );
        let dp = if tx && dp_oe {
            self.signal(
                USBPHY_DIRECT_OVERRIDE_TX_DP_OVERRIDE_EN,
                USBPHY_DIRECT_TX_DP,
                sie & SIE_CTRL_DIRECT_DP != 0,
            )
        } else {
            self.signal(
                USBPHY_DIRECT_OVERRIDE_DP_PULLUP_EN_OVERRIDE_EN,
                USBPHY_DIRECT_DP_PULLUP_EN,
                sie & SIE_CTRL_PULLUP_EN != 0,
            ) || speed == 512
        };
        let dm = if diff && tx && dp_oe {
            !dp
        } else if !diff
            && tx
            && self.signal(
                USBPHY_DIRECT_OVERRIDE_TX_DM_OE_OVERRIDE_EN,
                USBPHY_DIRECT_TX_DM_OE,
                direct,
            )
        {
            self.signal(
                USBPHY_DIRECT_OVERRIDE_TX_DM_OVERRIDE_EN,
                USBPHY_DIRECT_TX_DM,
                sie & SIE_CTRL_DIRECT_DM != 0,
            )
        } else {
            self.signal(
                USBPHY_DIRECT_OVERRIDE_DM_PULLUP_OVERRIDE_EN,
                USBPHY_DIRECT_DM_PULLUP_EN,
                false,
            ) || speed == 256
        };
        let rx = !self.signal(
            USBPHY_DIRECT_OVERRIDE_RX_PD_OVERRIDE_EN,
            USBPHY_DIRECT_RX_PD,
            pd,
        ) && self.registers[MAIN_CTRL] & MAIN_CTRL_PHY_ISO == 0
            && self.registers[USB_MUXING] & (USB_MUXING_USBPHY_AS_GPIO | USB_MUXING_TO_PHY)
                == USB_MUXING_TO_PHY;
        let dd = self.signal(
            USBPHY_DIRECT_OVERRIDE_RX_DD_OVERRIDE_EN,
            USBPHY_DIRECT_RX_DD_OVERRIDE,
            rx && dp && !dm,
        );
        let dp = self.signal(
            USBPHY_DIRECT_OVERRIDE_RX_DP_OVERRIDE_EN,
            USBPHY_DIRECT_RX_DP_OVERRIDE,
            rx && dp,
        );
        let dm = self.signal(
            USBPHY_DIRECT_OVERRIDE_RX_DM_OVERRIDE_EN,
            USBPHY_DIRECT_RX_DM_OVERRIDE,
            rx && dm,
        );
        u32::from(dd) | u32::from(dp) << 1 | u32::from(dm) << 2
    }
}
