declare module "mimop-scenario" {
  /**
   * On boards supporting pin-routed components, the CLI attaches `export const components: ComponentSpec[]` after firmware load.
   * Use model[@0xNN],key=PIN,... with optional spi=N or i2c=N.
   * SPI (spi-loopback, spi-echo, spi-regs, w25q16) uses sck, mosi and/or miso, optional cs.
   * I2C uses scl and sda. The address is required for i2c-regs and defaults to 0x50
   * for 24c01, 24c02, 24c32, 24c64, 24c128, 24c256 and 24c512.
   */
  export type ComponentSpec = string;
  export type Duration = `${number}${"s"|"ms"|"us"|"ns"|"ps"|"fs"}`;
  export type BoardName = "arduino-nano" | "arduino-uno" | "blue-pill" | "nrf52840-dk" | "nrf52840-dongle" | "nucleo-f411re" | "nucleo-f446re" | "nucleo-g071rb" |
      "nucleo-h743zi2" | "nucleo-h753zi" | "nucleo-l476rg" | "pico" | "pico2" | "xiao-ch32x035" | "xiao-nrf52840" | "xiao-rp2040" |
      "xiao-rp2350";
  export interface PinMap {
    "arduino-nano": "D0" | "D1" | "D2" | "D3" | "D4" | "D5" | "D6" | "D7" |
      "D8" | "D9" | "D10" | "D11" | "D12" | "D13" | "D14" | "D15" |
      "D16" | "D17" | "D18" | "D19" | "A0" | "A1" | "A2" | "A3" |
      "A4" | "A5" | "PB0" | "PB1" | "PB2" | "PB3" | "PB4" | "PB5" |
      "PB6" | "PB7" | "PC0" | "PC1" | "PC2" | "PC3" | "PC4" | "PC5" |
      "PC6" | "PD0" | "PD1" | "PD2" | "PD3" | "PD4" | "PD5" | "PD6" |
      "PD7" | "SS" | "MOSI" | "MISO" | "SCK" | "SDA" | "SCL" | "RX" |
      "TX";
    "arduino-uno": "D0" | "D1" | "D2" | "D3" | "D4" | "D5" | "D6" | "D7" |
      "D8" | "D9" | "D10" | "D11" | "D12" | "D13" | "A0" | "A1" |
      "A2" | "A3" | "A4" | "A5" | "PB0" | "PB1" | "PB2" | "PB3" |
      "PB4" | "PB5" | "PB6" | "PB7" | "PC0" | "PC1" | "PC2" | "PC3" |
      "PC4" | "PC5" | "PC6" | "PD0" | "PD1" | "PD2" | "PD3" | "PD4" |
      "PD5" | "PD6" | "PD7" | "SS" | "MOSI" | "MISO" | "SCK" | "SDA" |
      "SCL" | "RX" | "TX";
    "blue-pill": "gpio0" | "gpio1" | "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" |
      "gpio8" | "gpio9" | "gpio10" | "gpio11" | "gpio12" | "gpio13" | "gpio14" | "gpio15" |
      "gpio16" | "gpio17" | "gpio18" | "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" |
      "gpio24" | "gpio25" | "gpio26" | "gpio27" | "gpio28" | "gpio29" | "gpio30" | "gpio31" |
      "gpio45" | "gpio46" | "gpio47" | "gpio48" | "gpio49" | "A0" | "A1" | "A2" |
      "A3" | "A4" | "A5" | "A6" | "A7" | "A8" | "A9" | "A10" |
      "A11" | "A12" | "A15" | "PA0" | "PA1" | "PA2" | "PA3" | "PA4" |
      "PA5" | "PA6" | "PA7" | "PA8" | "PA9" | "PA10" | "PA11" | "PA12" |
      "PA13" | "PA14" | "PA15" | "PB0" | "PB1" | "PB2" | "PB3" | "PB4" |
      "PB5" | "PB6" | "PB7" | "PB8" | "PB9" | "PB10" | "PB11" | "PB12" |
      "PB13" | "PB14" | "PB15" | "PC13" | "PC14" | "PC15" | "PD0" | "PD1" |
      "TX2" | "RX2" | "TX1" | "TX" | "RX1" | "RX" | "IO" | "CLK" |
      "B0" | "B1" | "B3" | "B4" | "B5" | "B6" | "B7" | "B8" |
      "B9" | "B10" | "TX3" | "B11" | "RX3" | "B12" | "B13" | "B14" |
      "B15" | "C13" | "LED" | "C14" | "C15";
    "nrf52840-dk": "GP0" | "GP1" | "GP2" | "GP3" | "GP4" | "GP5" | "GP6" | "GP7" |
      "GP8" | "GP9" | "GP10" | "GP11" | "GP12" | "GP13" | "GP14" | "GP15" |
      "GP16" | "GP17" | "GP18" | "GP19" | "GP20" | "GP21" | "GP22" | "GP23" |
      "GP24" | "GP25" | "GP26" | "GP27" | "GP28" | "GP29" | "GP30" | "GP31" |
      "GP32" | "GP33" | "GP34" | "GP35" | "GP36" | "GP37" | "GP38" | "GP39" |
      "GP40" | "GP41" | "GP42" | "GP43" | "GP44" | "GP45" | "GP46" | "GP47" |
      "gpio0" | "gpio1" | "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" |
      "gpio8" | "gpio9" | "gpio10" | "gpio11" | "gpio12" | "gpio13" | "gpio14" | "gpio15" |
      "gpio16" | "gpio17" | "gpio18" | "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" |
      "gpio24" | "gpio25" | "gpio26" | "gpio27" | "gpio28" | "gpio29" | "gpio30" | "gpio31" |
      "gpio32" | "gpio33" | "gpio34" | "gpio35" | "gpio36" | "gpio37" | "gpio38" | "gpio39" |
      "gpio40" | "gpio41" | "gpio42" | "gpio43" | "gpio44" | "gpio45" | "gpio46" | "gpio47" |
      "D0" | "D1" | "D2" | "D3" | "D4" | "D5" | "D6" | "D7" |
      "D8" | "D9" | "D10" | "D11" | "D12" | "D13" | "D14" | "D15" |
      "A0" | "A1" | "A2" | "A3" | "A4" | "A5" | "AREF" | "P0.00" |
      "P0.01" | "P0.02" | "P0.03" | "P0.04" | "P0.05" | "P0.06" | "P0.07" | "P0.08" |
      "P0.09" | "P0.10" | "P0.11" | "B1" | "P0.12" | "B2" | "P0.13" | "LED1" |
      "P0.14" | "LED2" | "P0.15" | "LED3" | "P0.16" | "LED4" | "P0.17" | "P0.18" |
      "P0.19" | "P0.20" | "P0.21" | "P0.22" | "P0.23" | "P0.24" | "B3" | "P0.25" |
      "B4" | "P0.26" | "P0.27" | "P0.28" | "P0.29" | "P0.30" | "P0.31" | "P1.00" |
      "P1.01" | "P1.02" | "P1.03" | "P1.04" | "P1.05" | "P1.06" | "P1.07" | "P1.08" |
      "P1.09" | "P1.10" | "P1.11" | "P1.12" | "P1.13" | "P1.14" | "P1.15" | "P0_00" |
      "P0_01" | "P0_02" | "P0_03" | "P0_04" | "P0_05" | "P0_06" | "P0_07" | "P0_08" |
      "P0_09" | "P0_10" | "P0_11" | "P0_12" | "P0_13" | "P0_14" | "P0_15" | "P0_16" |
      "P0_17" | "P0_18" | "P0_19" | "P0_20" | "P0_21" | "P0_22" | "P0_23" | "P0_24" |
      "P0_25" | "P0_26" | "P0_27" | "P0_28" | "P0_29" | "P0_30" | "P0_31" | "P1_00" |
      "P1_01" | "P1_02" | "P1_03" | "P1_04" | "P1_05" | "P1_06" | "P1_07" | "P1_08" |
      "P1_09" | "P1_10" | "P1_11" | "P1_12" | "P1_13" | "P1_14" | "P1_15";
    "nrf52840-dongle": "GP0" | "GP1" | "GP2" | "GP3" | "GP4" | "GP5" | "GP6" | "GP7" |
      "GP8" | "GP9" | "GP10" | "GP11" | "GP12" | "GP13" | "GP14" | "GP15" |
      "GP16" | "GP17" | "GP18" | "GP19" | "GP20" | "GP21" | "GP22" | "GP23" |
      "GP24" | "GP25" | "GP26" | "GP27" | "GP28" | "GP29" | "GP30" | "GP31" |
      "GP32" | "GP33" | "GP34" | "GP35" | "GP36" | "GP37" | "GP38" | "GP39" |
      "GP40" | "GP41" | "GP42" | "GP43" | "GP44" | "GP45" | "GP46" | "GP47" |
      "gpio0" | "gpio1" | "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" |
      "gpio8" | "gpio9" | "gpio10" | "gpio11" | "gpio12" | "gpio13" | "gpio14" | "gpio15" |
      "gpio16" | "gpio17" | "gpio18" | "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" |
      "gpio24" | "gpio25" | "gpio26" | "gpio27" | "gpio28" | "gpio29" | "gpio30" | "gpio31" |
      "gpio32" | "gpio33" | "gpio34" | "gpio35" | "gpio36" | "gpio37" | "gpio38" | "gpio39" |
      "gpio40" | "gpio41" | "gpio42" | "gpio43" | "gpio44" | "gpio45" | "gpio46" | "gpio47" |
      "P0.02" | "P0.06" | "LD1" | "P0.08" | "LD2_RED" | "P0.09" | "P0.10" | "P0.12" |
      "LD2_BLUE" | "P0.13" | "P0.15" | "P0.17" | "P0.18" | "RESET" | "P0.20" | "P0.22" |
      "P0.24" | "P0.29" | "P0.31" | "P1.00" | "P1.06" | "SW1" | "P1.09" | "LD2_GREEN" |
      "P1.10" | "P1.13" | "P1.15" | "P0_00" | "P0_01" | "P0_02" | "P0_03" | "P0_04" |
      "P0_05" | "P0_06" | "P0_07" | "P0_08" | "P0_09" | "P0_10" | "P0_11" | "P0_12" |
      "P0_13" | "P0_14" | "P0_15" | "P0_16" | "P0_17" | "P0_18" | "P0_19" | "P0_20" |
      "P0_21" | "P0_22" | "P0_23" | "P0_24" | "P0_25" | "P0_26" | "P0_27" | "P0_28" |
      "P0_29" | "P0_30" | "P0_31" | "P1_00" | "P1_01" | "P1_02" | "P1_03" | "P1_04" |
      "P1_05" | "P1_06" | "P1_07" | "P1_08" | "P1_09" | "P1_10" | "P1_11" | "P1_12" |
      "P1_13" | "P1_14" | "P1_15";
    "nucleo-f411re": "gpio0" | "gpio1" | "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" |
      "gpio8" | "gpio9" | "gpio10" | "gpio11" | "gpio12" | "gpio13" | "gpio14" | "gpio15" |
      "gpio16" | "gpio17" | "gpio18" | "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" |
      "gpio24" | "gpio25" | "gpio26" | "gpio27" | "gpio28" | "gpio29" | "gpio30" | "gpio31" |
      "gpio32" | "gpio33" | "gpio34" | "gpio35" | "gpio36" | "gpio37" | "gpio38" | "gpio39" |
      "gpio40" | "gpio41" | "gpio42" | "gpio43" | "gpio44" | "gpio45" | "gpio46" | "gpio47" |
      "gpio48" | "gpio49" | "gpio50" | "gpio51" | "gpio52" | "gpio53" | "gpio54" | "gpio55" |
      "gpio56" | "gpio57" | "gpio58" | "gpio59" | "gpio60" | "gpio61" | "gpio62" | "gpio63" |
      "D2" | "D3" | "D4" | "D5" | "D6" | "D7" | "D8" | "D9" |
      "D10" | "D11" | "D12" | "D13" | "D14" | "D15" | "A0" | "A1" |
      "A2" | "A3" | "A4" | "A5" | "PA0" | "PA1" | "PA2" | "PA3" |
      "PA4" | "PA5" | "PA6" | "PA7" | "PA8" | "PA9" | "PA10" | "PA11" |
      "PA12" | "PA13" | "PA14" | "PA15" | "PB0" | "PB1" | "PB2" | "PB3" |
      "PB4" | "PB5" | "PB6" | "PB7" | "PB8" | "PB9" | "PB10" | "PB11" |
      "PB12" | "PB13" | "PB14" | "PB15" | "PC0" | "PC1" | "PC2" | "PC3" |
      "PC4" | "PC5" | "PC6" | "PC7" | "PC8" | "PC9" | "PC10" | "PC11" |
      "PC12" | "PC13" | "PC14" | "PC15" | "PD0" | "PD1" | "PD2" | "PD3" |
      "PD4" | "PD5" | "PD6" | "PD7" | "PD8" | "PD9" | "PD10" | "PD11" |
      "PD12" | "PD13" | "PD14" | "PD15" | "PE0" | "PE1" | "PE2" | "PE3" |
      "PE4" | "PE5" | "PE6" | "PE7" | "PE8" | "PE9" | "PE10" | "PE11" |
      "PE12" | "PE13" | "PE14" | "PE15" | "PH0" | "PH1" | "TX" | "VCP_TX" |
      "RX" | "VCP_RX" | "LD2" | "LED" | "B1" | "USER";
    "nucleo-f446re": "gpio0" | "gpio1" | "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" |
      "gpio8" | "gpio9" | "gpio10" | "gpio11" | "gpio12" | "gpio13" | "gpio14" | "gpio15" |
      "gpio16" | "gpio17" | "gpio18" | "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" |
      "gpio24" | "gpio25" | "gpio26" | "gpio27" | "gpio28" | "gpio29" | "gpio30" | "gpio31" |
      "gpio32" | "gpio33" | "gpio34" | "gpio35" | "gpio36" | "gpio37" | "gpio38" | "gpio39" |
      "gpio40" | "gpio41" | "gpio42" | "gpio43" | "gpio44" | "gpio45" | "gpio46" | "gpio47" |
      "gpio48" | "gpio49" | "gpio50" | "gpio51" | "gpio52" | "gpio53" | "gpio54" | "gpio55" |
      "gpio56" | "gpio57" | "gpio58" | "gpio59" | "gpio60" | "gpio61" | "gpio62" | "gpio63" |
      "D2" | "D3" | "D4" | "D5" | "D6" | "D7" | "D8" | "D9" |
      "D10" | "D11" | "D12" | "D13" | "D14" | "D15" | "A0" | "A1" |
      "A2" | "A3" | "A4" | "A5" | "PA0" | "PA1" | "PA2" | "PA3" |
      "PA4" | "PA5" | "PA6" | "PA7" | "PA8" | "PA9" | "PA10" | "PA11" |
      "PA12" | "PA13" | "PA14" | "PA15" | "PB0" | "PB1" | "PB2" | "PB3" |
      "PB4" | "PB5" | "PB6" | "PB7" | "PB8" | "PB9" | "PB10" | "PB11" |
      "PB12" | "PB13" | "PB14" | "PB15" | "PC0" | "PC1" | "PC2" | "PC3" |
      "PC4" | "PC5" | "PC6" | "PC7" | "PC8" | "PC9" | "PC10" | "PC11" |
      "PC12" | "PC13" | "PC14" | "PC15" | "PD0" | "PD1" | "PD2" | "PD3" |
      "PD4" | "PD5" | "PD6" | "PD7" | "PD8" | "PD9" | "PD10" | "PD11" |
      "PD12" | "PD13" | "PD14" | "PD15" | "PE0" | "PE1" | "PE2" | "PE3" |
      "PE4" | "PE5" | "PE6" | "PE7" | "PE8" | "PE9" | "PE10" | "PE11" |
      "PE12" | "PE13" | "PE14" | "PE15" | "PH0" | "PH1" | "TX" | "VCP_TX" |
      "RX" | "VCP_RX" | "LD2" | "LED" | "B1" | "USER";
    "nucleo-g071rb": "gpio0" | "gpio1" | "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" |
      "gpio8" | "gpio9" | "gpio10" | "gpio11" | "gpio12" | "gpio13" | "gpio14" | "gpio15" |
      "gpio16" | "gpio17" | "gpio18" | "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" |
      "gpio24" | "gpio25" | "gpio26" | "gpio27" | "gpio28" | "gpio29" | "gpio30" | "gpio31" |
      "gpio32" | "gpio33" | "gpio34" | "gpio35" | "gpio36" | "gpio37" | "gpio38" | "gpio39" |
      "gpio40" | "gpio41" | "gpio42" | "gpio43" | "gpio44" | "gpio45" | "gpio46" | "gpio47" |
      "gpio48" | "gpio49" | "gpio50" | "gpio51" | "gpio52" | "gpio53" | "gpio54" | "gpio56" |
      "gpio57" | "D0" | "D1" | "D2" | "D3" | "D4" | "D5" | "D6" |
      "D7" | "D8" | "D9" | "D10" | "D11" | "D12" | "D13" | "D14" |
      "D15" | "A0" | "A1" | "A2" | "A3" | "A4" | "A5" | "PA0" |
      "PA1" | "PA2" | "PA3" | "PA4" | "PA5" | "PA6" | "PA7" | "PA8" |
      "PA9" | "PA10" | "PA11" | "PA12" | "PA13" | "PA14" | "PA15" | "PB0" |
      "PB1" | "PB2" | "PB3" | "PB4" | "PB5" | "PB6" | "PB7" | "PB8" |
      "PB9" | "PB10" | "PB11" | "PB12" | "PB13" | "PB14" | "PB15" | "PC0" |
      "PC1" | "PC2" | "PC3" | "PC4" | "PC5" | "PC6" | "PC7" | "PC8" |
      "PC9" | "PC10" | "PC11" | "PC12" | "PC13" | "PC14" | "PC15" | "PD0" |
      "PD1" | "PD2" | "PD3" | "PD4" | "PD5" | "PD6" | "PD8" | "PD9" |
      "PF0" | "PF1" | "PF2" | "TX" | "VCP_TX" | "RX" | "VCP_RX" | "LD4" |
      "LED" | "B1" | "USER";
    "nucleo-h743zi2": "gpio0" | "gpio1" | "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" |
      "gpio8" | "gpio9" | "gpio10" | "gpio11" | "gpio12" | "gpio13" | "gpio14" | "gpio15" |
      "gpio16" | "gpio17" | "gpio18" | "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" |
      "gpio24" | "gpio25" | "gpio26" | "gpio27" | "gpio28" | "gpio29" | "gpio30" | "gpio31" |
      "gpio32" | "gpio33" | "gpio34" | "gpio35" | "gpio36" | "gpio37" | "gpio38" | "gpio39" |
      "gpio40" | "gpio41" | "gpio42" | "gpio43" | "gpio44" | "gpio45" | "gpio46" | "gpio47" |
      "gpio48" | "gpio49" | "gpio50" | "gpio51" | "gpio52" | "gpio53" | "gpio54" | "gpio55" |
      "gpio56" | "gpio57" | "gpio58" | "gpio59" | "gpio60" | "gpio61" | "gpio62" | "gpio63" |
      "D0" | "D1" | "D2" | "D3" | "D4" | "D5" | "D6" | "D7" |
      "D8" | "D9" | "D10" | "D11" | "D12" | "D13" | "D14" | "D15" |
      "D16" | "D17" | "D18" | "D19" | "D20" | "D21" | "D22" | "D23" |
      "D24" | "D25" | "D26" | "D27" | "D28" | "D29" | "D30" | "D31" |
      "D32" | "D33" | "D34" | "D35" | "D36" | "D37" | "D38" | "D39" |
      "D40" | "D41" | "D42" | "D43" | "D44" | "D45" | "D46" | "D47" |
      "D48" | "D49" | "D50" | "D51" | "D52" | "D53" | "D54" | "D55" |
      "D56" | "D57" | "D58" | "D59" | "D60" | "D61" | "D62" | "D63" |
      "D64" | "D65" | "D66" | "D67" | "D68" | "D69" | "D70" | "D71" |
      "D72" | "A0" | "A1" | "A2" | "A3" | "A4" | "A5" | "A6" |
      "A7" | "A8" | "PA0" | "PA1" | "PA2" | "PA3" | "PA4" | "PA5" |
      "PA6" | "PA7" | "PA8" | "PA9" | "PA10" | "PA11" | "PA12" | "PA13" |
      "PA14" | "PA15" | "PB0" | "PB1" | "PB2" | "PB3" | "PB4" | "PB5" |
      "PB6" | "PB7" | "PB8" | "PB9" | "PB10" | "PB11" | "PB12" | "PB13" |
      "PB14" | "PB15" | "PC0" | "PC1" | "PC2" | "PC3" | "PC4" | "PC5" |
      "PC6" | "PC7" | "PC8" | "PC9" | "PC10" | "PC11" | "PC12" | "PC13" |
      "PC14" | "PC15" | "PD0" | "PD1" | "PD2" | "PD3" | "PD4" | "PD5" |
      "PD6" | "PD7" | "PD8" | "PD9" | "PD10" | "PD11" | "PD12" | "PD13" |
      "PD14" | "PD15" | "PE0" | "PE1" | "PE2" | "PE3" | "PE4" | "PE5" |
      "PE6" | "PE7" | "PE8" | "PE9" | "PE10" | "PE11" | "PE12" | "PE13" |
      "PE14" | "PE15" | "PF0" | "PF1" | "PF2" | "PF3" | "PF4" | "PF5" |
      "PF6" | "PF7" | "PF8" | "PF9" | "PF10" | "PF11" | "PF12" | "PF13" |
      "PF14" | "PF15" | "PG0" | "PG1" | "PG2" | "PG3" | "PG4" | "PG5" |
      "PG6" | "PG7" | "PG8" | "PG9" | "PG10" | "PG11" | "PG12" | "PG13" |
      "PG14" | "PG15" | "PH0" | "PH1" | "LD1" | "LED" | "LD3" | "B1" |
      "USER" | "TX" | "VCP_TX" | "RX" | "VCP_RX" | "LD2";
    "nucleo-h753zi": "gpio0" | "gpio1" | "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" |
      "gpio8" | "gpio9" | "gpio10" | "gpio11" | "gpio12" | "gpio13" | "gpio14" | "gpio15" |
      "gpio16" | "gpio17" | "gpio18" | "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" |
      "gpio24" | "gpio25" | "gpio26" | "gpio27" | "gpio28" | "gpio29" | "gpio30" | "gpio31" |
      "gpio32" | "gpio33" | "gpio34" | "gpio35" | "gpio36" | "gpio37" | "gpio38" | "gpio39" |
      "gpio40" | "gpio41" | "gpio42" | "gpio43" | "gpio44" | "gpio45" | "gpio46" | "gpio47" |
      "gpio48" | "gpio49" | "gpio50" | "gpio51" | "gpio52" | "gpio53" | "gpio54" | "gpio55" |
      "gpio56" | "gpio57" | "gpio58" | "gpio59" | "gpio60" | "gpio61" | "gpio62" | "gpio63" |
      "D0" | "D1" | "D2" | "D3" | "D4" | "D5" | "D6" | "D7" |
      "D8" | "D9" | "D10" | "D11" | "D12" | "D13" | "D14" | "D15" |
      "D16" | "D17" | "D18" | "D19" | "D20" | "D21" | "D22" | "D23" |
      "D24" | "D25" | "D26" | "D27" | "D28" | "D29" | "D30" | "D31" |
      "D32" | "D33" | "D34" | "D35" | "D36" | "D37" | "D38" | "D39" |
      "D40" | "D41" | "D42" | "D43" | "D44" | "D45" | "D46" | "D47" |
      "D48" | "D49" | "D50" | "D51" | "D52" | "D53" | "D54" | "D55" |
      "D56" | "D57" | "D58" | "D59" | "D60" | "D61" | "D62" | "D63" |
      "D64" | "D65" | "D66" | "D67" | "D68" | "D69" | "D70" | "D71" |
      "D72" | "A0" | "A1" | "A2" | "A3" | "A4" | "A5" | "A6" |
      "A7" | "A8" | "PA0" | "PA1" | "PA2" | "PA3" | "PA4" | "PA5" |
      "PA6" | "PA7" | "PA8" | "PA9" | "PA10" | "PA11" | "PA12" | "PA13" |
      "PA14" | "PA15" | "PB0" | "PB1" | "PB2" | "PB3" | "PB4" | "PB5" |
      "PB6" | "PB7" | "PB8" | "PB9" | "PB10" | "PB11" | "PB12" | "PB13" |
      "PB14" | "PB15" | "PC0" | "PC1" | "PC2" | "PC3" | "PC4" | "PC5" |
      "PC6" | "PC7" | "PC8" | "PC9" | "PC10" | "PC11" | "PC12" | "PC13" |
      "PC14" | "PC15" | "PD0" | "PD1" | "PD2" | "PD3" | "PD4" | "PD5" |
      "PD6" | "PD7" | "PD8" | "PD9" | "PD10" | "PD11" | "PD12" | "PD13" |
      "PD14" | "PD15" | "PE0" | "PE1" | "PE2" | "PE3" | "PE4" | "PE5" |
      "PE6" | "PE7" | "PE8" | "PE9" | "PE10" | "PE11" | "PE12" | "PE13" |
      "PE14" | "PE15" | "PF0" | "PF1" | "PF2" | "PF3" | "PF4" | "PF5" |
      "PF6" | "PF7" | "PF8" | "PF9" | "PF10" | "PF11" | "PF12" | "PF13" |
      "PF14" | "PF15" | "PG0" | "PG1" | "PG2" | "PG3" | "PG4" | "PG5" |
      "PG6" | "PG7" | "PG8" | "PG9" | "PG10" | "PG11" | "PG12" | "PG13" |
      "PG14" | "PG15" | "PH0" | "PH1" | "LD1" | "LED" | "LD3" | "B1" |
      "USER" | "TX" | "VCP_TX" | "RX" | "VCP_RX" | "LD2";
    "nucleo-l476rg": "gpio0" | "gpio1" | "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" |
      "gpio8" | "gpio9" | "gpio10" | "gpio11" | "gpio12" | "gpio13" | "gpio14" | "gpio15" |
      "gpio16" | "gpio17" | "gpio18" | "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" |
      "gpio24" | "gpio25" | "gpio26" | "gpio27" | "gpio28" | "gpio29" | "gpio30" | "gpio31" |
      "gpio32" | "gpio33" | "gpio34" | "gpio35" | "gpio36" | "gpio37" | "gpio38" | "gpio39" |
      "gpio40" | "gpio41" | "gpio42" | "gpio43" | "gpio44" | "gpio45" | "gpio46" | "gpio47" |
      "gpio50" | "D2" | "D3" | "D4" | "D5" | "D6" | "D7" | "D8" |
      "D9" | "D10" | "D11" | "D12" | "D13" | "D14" | "D15" | "A0" |
      "A1" | "A2" | "A3" | "A4" | "A5" | "PA0" | "PA1" | "PA2" |
      "PA3" | "PA4" | "PA5" | "PA6" | "PA7" | "PA8" | "PA9" | "PA10" |
      "PA11" | "PA12" | "PA13" | "PA14" | "PA15" | "PB0" | "PB1" | "PB2" |
      "PB3" | "PB4" | "PB5" | "PB6" | "PB7" | "PB8" | "PB9" | "PB10" |
      "PB11" | "PB12" | "PB13" | "PB14" | "PB15" | "PC0" | "PC1" | "PC2" |
      "PC3" | "PC4" | "PC5" | "PC6" | "PC7" | "PC8" | "PC9" | "PC10" |
      "PC11" | "PC12" | "PC13" | "PC14" | "PC15" | "PD2" | "PH0" | "PH1" |
      "TX" | "VCP_TX" | "RX" | "VCP_RX" | "LD2" | "LED" | "B1" | "USER";
    "pico": "GP0" | "GP1" | "GP2" | "GP3" | "GP4" | "GP5" | "GP6" | "GP7" |
      "GP8" | "GP9" | "GP10" | "GP11" | "GP12" | "GP13" | "GP14" | "GP15" |
      "GP16" | "GP17" | "GP18" | "GP19" | "GP20" | "GP21" | "GP22" | "GP23" |
      "GP24" | "GP25" | "GP26" | "GP27" | "GP28" | "GP29" | "gpio0" | "gpio1" |
      "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" | "gpio8" | "gpio9" |
      "gpio10" | "gpio11" | "gpio12" | "gpio13" | "gpio14" | "gpio15" | "gpio16" | "gpio17" |
      "gpio18" | "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" | "gpio24" | "gpio25" |
      "gpio26" | "gpio27" | "gpio28" | "gpio29";
    "pico2": "GP0" | "GP1" | "GP2" | "GP3" | "GP4" | "GP5" | "GP6" | "GP7" |
      "GP8" | "GP9" | "GP10" | "GP11" | "GP12" | "GP13" | "GP14" | "GP15" |
      "GP16" | "GP17" | "GP18" | "GP19" | "GP20" | "GP21" | "GP22" | "GP23" |
      "GP24" | "GP25" | "GP26" | "GP27" | "GP28" | "GP29" | "gpio0" | "gpio1" |
      "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" | "gpio8" | "gpio9" |
      "gpio10" | "gpio11" | "gpio12" | "gpio13" | "gpio14" | "gpio15" | "gpio16" | "gpio17" |
      "gpio18" | "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" | "gpio24" | "gpio25" |
      "gpio26" | "gpio27" | "gpio28" | "gpio29";
    "xiao-ch32x035": "GP0" | "GP1" | "GP2" | "GP3" | "GP4" | "GP5" | "GP6" | "GP7" |
      "GP16" | "GP17" | "GP19" | "GP20" | "GP21" | "GP22" | "GP23" | "GP24" |
      "GP25" | "GP26" | "GP27" | "GP28" | "GP32" | "GP35" | "GP42" | "GP43" |
      "GP46" | "GP47" | "GP48" | "GP49" | "GP50" | "GP51" | "gpio0" | "gpio1" |
      "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" | "gpio16" | "gpio17" |
      "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" | "gpio24" | "gpio25" | "gpio26" |
      "gpio27" | "gpio28" | "gpio32" | "gpio35" | "gpio42" | "gpio43" | "gpio46" | "gpio47" |
      "gpio48" | "gpio49" | "gpio50" | "gpio51" | "D0" | "D1" | "D2" | "D3" |
      "D4" | "D5" | "D6" | "D7" | "D8" | "D9" | "D10" | "D11" |
      "D12" | "D13" | "D14" | "D15" | "D16" | "D17" | "A0" | "A1" |
      "A2" | "A3" | "PA0" | "PA1" | "PA2" | "PA3" | "PA4" | "PA5" |
      "PA6" | "PA7" | "PB0" | "PB1" | "PB3" | "PB4" | "PB5" | "PB6" |
      "PB7" | "PB8" | "PB9" | "PB10" | "PB11" | "PB12" | "PC0" | "PC3" |
      "PC10" | "PC11" | "PC14" | "PC15" | "PC16" | "PC17" | "PC18" | "PC19" |
      "SCK" | "MISO" | "MOSI" | "TX" | "RX" | "R" | "B" | "SCL" |
      "SDA";
    "xiao-nrf52840": "GP0" | "GP1" | "GP2" | "GP3" | "GP4" | "GP5" | "GP6" | "GP7" |
      "GP8" | "GP9" | "GP10" | "GP11" | "GP12" | "GP13" | "GP14" | "GP15" |
      "GP16" | "GP17" | "GP18" | "GP19" | "GP20" | "GP21" | "GP22" | "GP23" |
      "GP24" | "GP25" | "GP26" | "GP27" | "GP28" | "GP29" | "GP30" | "GP31" |
      "GP32" | "GP33" | "GP34" | "GP35" | "GP36" | "GP37" | "GP38" | "GP39" |
      "GP40" | "GP41" | "GP42" | "GP43" | "GP44" | "GP45" | "GP46" | "GP47" |
      "gpio0" | "gpio1" | "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" |
      "gpio8" | "gpio9" | "gpio10" | "gpio11" | "gpio12" | "gpio13" | "gpio14" | "gpio15" |
      "gpio16" | "gpio17" | "gpio18" | "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" |
      "gpio24" | "gpio25" | "gpio26" | "gpio27" | "gpio28" | "gpio29" | "gpio30" | "gpio31" |
      "gpio32" | "gpio33" | "gpio34" | "gpio35" | "gpio36" | "gpio37" | "gpio38" | "gpio39" |
      "gpio40" | "gpio41" | "gpio42" | "gpio43" | "gpio44" | "gpio45" | "gpio46" | "gpio47" |
      "D0" | "D1" | "D2" | "D3" | "D4" | "D5" | "D6" | "D7" |
      "D8" | "D9" | "D10" | "A0" | "A1" | "A2" | "A3" | "A4" |
      "A5" | "P0.02" | "P0.03" | "P0.04" | "SDA" | "P0.05" | "SCL" | "P0.06" |
      "BLUE" | "P0.26" | "RED" | "P0.28" | "P0.29" | "P0.30" | "GREEN" | "P1.11" |
      "TX" | "P1.12" | "RX" | "P1.13" | "SCK" | "P1.14" | "MISO" | "P1.15" |
      "MOSI" | "P0_00" | "P0_01" | "P0_02" | "P0_03" | "P0_04" | "P0_05" | "P0_06" |
      "P0_07" | "P0_08" | "P0_09" | "P0_10" | "P0_11" | "P0_12" | "P0_13" | "P0_14" |
      "P0_15" | "P0_16" | "P0_17" | "P0_18" | "P0_19" | "P0_20" | "P0_21" | "P0_22" |
      "P0_23" | "P0_24" | "P0_25" | "P0_26" | "P0_27" | "P0_28" | "P0_29" | "P0_30" |
      "P0_31" | "P1_00" | "P1_01" | "P1_02" | "P1_03" | "P1_04" | "P1_05" | "P1_06" |
      "P1_07" | "P1_08" | "P1_09" | "P1_10" | "P1_11" | "P1_12" | "P1_13" | "P1_14" |
      "P1_15";
    "xiao-rp2040": "GP0" | "GP1" | "GP2" | "GP3" | "GP4" | "GP5" | "GP6" | "GP7" |
      "GP8" | "GP9" | "GP10" | "GP11" | "GP12" | "GP13" | "GP14" | "GP15" |
      "GP16" | "GP17" | "GP18" | "GP19" | "GP20" | "GP21" | "GP22" | "GP23" |
      "GP24" | "GP25" | "GP26" | "GP27" | "GP28" | "GP29" | "gpio0" | "gpio1" |
      "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" | "gpio8" | "gpio9" |
      "gpio10" | "gpio11" | "gpio12" | "gpio13" | "gpio14" | "gpio15" | "gpio16" | "gpio17" |
      "gpio18" | "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" | "gpio24" | "gpio25" |
      "gpio26" | "gpio27" | "gpio28" | "gpio29" | "D0" | "D1" | "D2" | "D3" |
      "D4" | "D5" | "D6" | "D7" | "D8" | "D9" | "D10" | "A0" |
      "A1" | "A2" | "A3" | "TX" | "RX" | "SCK" | "MOSI" | "MISO" |
      "SDA" | "SCL";
    "xiao-rp2350": "GP0" | "GP1" | "GP2" | "GP3" | "GP4" | "GP5" | "GP6" | "GP7" |
      "GP8" | "GP9" | "GP10" | "GP11" | "GP12" | "GP13" | "GP14" | "GP15" |
      "GP16" | "GP17" | "GP18" | "GP19" | "GP20" | "GP21" | "GP22" | "GP23" |
      "GP24" | "GP25" | "GP26" | "GP27" | "GP28" | "GP29" | "gpio0" | "gpio1" |
      "gpio2" | "gpio3" | "gpio4" | "gpio5" | "gpio6" | "gpio7" | "gpio8" | "gpio9" |
      "gpio10" | "gpio11" | "gpio12" | "gpio13" | "gpio14" | "gpio15" | "gpio16" | "gpio17" |
      "gpio18" | "gpio19" | "gpio20" | "gpio21" | "gpio22" | "gpio23" | "gpio24" | "gpio25" |
      "gpio26" | "gpio27" | "gpio28" | "gpio29" | "D0" | "D1" | "D2" | "D3" |
      "D4" | "D5" | "D6" | "D7" | "D8" | "D9" | "D10" | "A0" |
      "A1" | "A2" | "A3" | "TX" | "RX" | "SCK" | "MOSI" | "MISO" |
      "SDA" | "SCL";
  }
  export interface AdcMap {
    "arduino-nano": 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | "AREF" | "VCC";
    "arduino-uno": 0 | 1 | 2 | 3 | 4 | 5 | 8 | 9 | "AREF" | "VCC";
    "blue-pill": 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9;
    "nrf52840-dk": 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7;
    "nrf52840-dongle": 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7;
    "nucleo-f411re": 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15;
    "nucleo-f446re": 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15;
    "nucleo-g071rb": 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 15 | 16 | 17 | 18;
    "nucleo-h743zi2": 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 | 19 | 22 | 23 | 24 | 25 | 26 | 27 | 28 | 29 | 30 | 31;
    "nucleo-h753zi": 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 | 19 | 22 | 23 | 24 | 25 | 26 | 27 | 28 | 29 | 30 | 31;
    "nucleo-l476rg": 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16;
    "pico": 0 | 1 | 2 | 3 | "VSYS";
    "pico2": 0 | 1 | 2 | 3 | "VSYS";
    "xiao-ch32x035": 0 | 1 | 2 | 3 | 5 | 6 | 7 | 8 | 9 | 10 | 12 | 13;
    "xiao-nrf52840": 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7;
    "xiao-rp2040": 0 | 1 | 2 | 3;
    "xiao-rp2350": 0 | 1 | 2;
  }
  export interface UartMap {
    "arduino-nano": 0;
    "arduino-uno": 0;
    "blue-pill": 0 | 1 | 2;
    "nrf52840-dk": 0 | 1;
    "nrf52840-dongle": 0 | 1;
    "nucleo-f411re": 0;
    "nucleo-f446re": 0;
    "nucleo-g071rb": 0;
    "nucleo-h743zi2": 0;
    "nucleo-h753zi": 0;
    "nucleo-l476rg": 0;
    "pico": 0 | 1;
    "pico2": 0 | 1;
    "xiao-ch32x035": 0;
    "xiao-nrf52840": 0 | 1;
    "xiao-rp2040": 0 | 1;
    "xiao-rp2350": 0 | 1;
  }
  export interface ButtonMap {
    "arduino-nano": never;
    "arduino-uno": never;
    "blue-pill": never;
    "nrf52840-dk": "B1" | "B2" | "B3" | "B4";
    "nrf52840-dongle": "SW1";
    "nucleo-f411re": "B1";
    "nucleo-f446re": "B1";
    "nucleo-g071rb": "B1";
    "nucleo-h743zi2": "B1";
    "nucleo-h753zi": "B1";
    "nucleo-l476rg": "B1";
    "pico": "3v3_en" | "bootsel" | "run";
    "pico2": "3v3_en" | "bootsel" | "run";
    "xiao-ch32x035": "B" | "R";
    "xiao-nrf52840": never;
    "xiao-rp2040": "bootsel" | "run";
    "xiao-rp2350": "bootsel" | "run";
  }
  export interface CanMap {
    "arduino-nano": never;
    "arduino-uno": never;
    "blue-pill": 0;
    "nrf52840-dk": never;
    "nrf52840-dongle": never;
    "nucleo-f411re": never;
    "nucleo-f446re": 0 | 1;
    "nucleo-g071rb": never;
    "nucleo-h743zi2": 0 | 1;
    "nucleo-h753zi": 0 | 1;
    "nucleo-l476rg": 0;
    "pico": never;
    "pico2": never;
    "xiao-ch32x035": never;
    "xiao-nrf52840": never;
    "xiao-rp2040": never;
    "xiao-rp2350": never;
  }
  export interface EthernetMap {
    "arduino-nano": NoEthernet;
    "arduino-uno": NoEthernet;
    "blue-pill": NoEthernet;
    "nrf52840-dk": NoEthernet;
    "nrf52840-dongle": NoEthernet;
    "nucleo-f411re": NoEthernet;
    "nucleo-f446re": NoEthernet;
    "nucleo-g071rb": NoEthernet;
    "nucleo-h743zi2": Ethernet;
    "nucleo-h753zi": Ethernet;
    "nucleo-l476rg": NoEthernet;
    "pico": NoEthernet;
    "pico2": NoEthernet;
    "xiao-ch32x035": NoEthernet;
    "xiao-nrf52840": NoEthernet;
    "xiao-rp2040": NoEthernet;
    "xiao-rp2350": NoEthernet;
  }
  export interface FaultMap {
    "arduino-nano": {
      /** Flips SRAM bits at the next input boundary, once. */
      sramXor(addr: number, xor: number): void;
      /** Flips architectural register bits at the next input boundary, once. */
      regXor(core: 0, reg: "pc" | "r0" | "r1" | "r10" | "r11" | "r12" | "r13" | "r14" |
      "r15" | "r16" | "r17" | "r18" | "r19" | "r2" | "r20" | "r21" |
      "r22" | "r23" | "r24" | "r25" | "r26" | "r27" | "r28" | "r29" |
      "r3" | "r30" | "r31" | "r4" | "r5" | "r6" | "r7" | "r8" |
      "r9" | "sp" | "sreg", xor: number): void;
      /** Flips one persistent flash array byte at the next input boundary, once. */
      flashXor(addr: number, xor: number): void;
      /** Triggers a watchdog-cause reset at the next input boundary, once. */
      watchdogReset(): void;
      /** Injects a one-shot break frame with no payload at the next input boundary. */
      uartRxError(port: 0, error: "break"): void;
      /** Injects one-shot UART RX frames at the next input boundary; framing, parity, and noise set their respective receive error flags. */
      uartRxError(port: 0, data: string | Uint8Array | number[], error: "framing" | "parity"): void;
    };
    "arduino-uno": {
      /** Flips SRAM bits at the next input boundary, once. */
      sramXor(addr: number, xor: number): void;
      /** Flips architectural register bits at the next input boundary, once. */
      regXor(core: 0, reg: "pc" | "r0" | "r1" | "r10" | "r11" | "r12" | "r13" | "r14" |
      "r15" | "r16" | "r17" | "r18" | "r19" | "r2" | "r20" | "r21" |
      "r22" | "r23" | "r24" | "r25" | "r26" | "r27" | "r28" | "r29" |
      "r3" | "r30" | "r31" | "r4" | "r5" | "r6" | "r7" | "r8" |
      "r9" | "sp" | "sreg", xor: number): void;
      /** Flips one persistent flash array byte at the next input boundary, once. */
      flashXor(addr: number, xor: number): void;
      /** Triggers a watchdog-cause reset at the next input boundary, once. */
      watchdogReset(): void;
      /** Injects a one-shot break frame with no payload at the next input boundary. */
      uartRxError(port: 0, error: "break"): void;
      /** Injects one-shot UART RX frames at the next input boundary; framing, parity, and noise set their respective receive error flags. */
      uartRxError(port: 0, data: string | Uint8Array | number[], error: "framing" | "parity"): void;
    };
    "blue-pill": {
      /** Flips SRAM bits at the next input boundary, once. */
      sramXor(addr: number, xor: number): void;
      /** Flips architectural register bits at the next input boundary, once. */
      regXor(core: 0, reg: "lr" | "pc" | "r0" | "r1" | "r10" | "r11" | "r12" | "r2" |
      "r3" | "r4" | "r5" | "r6" | "r7" | "r8" | "r9" | "sp" |
      "xpsr", xor: number): void;
      /** Flips one persistent flash array byte at the next input boundary, once. */
      flashXor(addr: number, xor: number): void;
      /** Triggers a watchdog-cause reset at the next input boundary, once. */
      watchdogReset(): void;
      /** Injects a one-shot break frame with no payload at the next input boundary. */
      uartRxError(port: 0 | 1 | 2, error: "break"): void;
      /** Injects one-shot UART RX frames at the next input boundary; framing, parity, and noise set their respective receive error flags. */
      uartRxError(port: 0 | 1 | 2, data: string | Uint8Array | number[], error: "framing" | "noise" | "parity"): void;
    };
    "nrf52840-dk": {
    };
    "nrf52840-dongle": {
    };
    "nucleo-f411re": {
      /** Flips SRAM bits at the next input boundary, once. */
      sramXor(addr: number, xor: number): void;
      /** Flips architectural register bits at the next input boundary, once. */
      regXor(core: 0, reg: "lr" | "pc" | "r0" | "r1" | "r10" | "r11" | "r12" | "r2" |
      "r3" | "r4" | "r5" | "r6" | "r7" | "r8" | "r9" | "sp" |
      "xpsr", xor: number): void;
      /** Flips one persistent flash array byte at the next input boundary, once. */
      flashXor(addr: number, xor: number): void;
      /** Triggers a watchdog-cause reset at the next input boundary, once. */
      watchdogReset(): void;
      /** Injects a one-shot break frame with no payload at the next input boundary. */
      uartRxError(port: 0, error: "break"): void;
      /** Injects one-shot UART RX frames at the next input boundary; framing, parity, and noise set their respective receive error flags. */
      uartRxError(port: 0, data: string | Uint8Array | number[], error: "framing" | "noise" | "parity"): void;
    };
    "nucleo-f446re": {
      /** Flips SRAM bits at the next input boundary, once. */
      sramXor(addr: number, xor: number): void;
      /** Flips architectural register bits at the next input boundary, once. */
      regXor(core: 0, reg: "lr" | "pc" | "r0" | "r1" | "r10" | "r11" | "r12" | "r2" |
      "r3" | "r4" | "r5" | "r6" | "r7" | "r8" | "r9" | "sp" |
      "xpsr", xor: number): void;
      /** Flips one persistent flash array byte at the next input boundary, once. */
      flashXor(addr: number, xor: number): void;
      /** Triggers a watchdog-cause reset at the next input boundary, once. */
      watchdogReset(): void;
      /** Injects a one-shot break frame with no payload at the next input boundary. */
      uartRxError(port: 0, error: "break"): void;
      /** Injects one-shot UART RX frames at the next input boundary; framing, parity, and noise set their respective receive error flags. */
      uartRxError(port: 0, data: string | Uint8Array | number[], error: "framing" | "noise" | "parity"): void;
    };
    "nucleo-g071rb": {
      /** Flips SRAM bits at the next input boundary, once. */
      sramXor(addr: number, xor: number): void;
      /** Flips architectural register bits at the next input boundary, once. */
      regXor(core: 0, reg: "lr" | "pc" | "r0" | "r1" | "r10" | "r11" | "r12" | "r2" |
      "r3" | "r4" | "r5" | "r6" | "r7" | "r8" | "r9" | "sp" |
      "xpsr", xor: number): void;
      /** Flips one persistent flash array byte at the next input boundary, once. */
      flashXor(addr: number, xor: number): void;
      /** Triggers a watchdog-cause reset at the next input boundary, once. */
      watchdogReset(): void;
      /** Injects a one-shot break frame with no payload at the next input boundary. */
      uartRxError(port: 0, error: "break"): void;
      /** Injects one-shot UART RX frames at the next input boundary; framing, parity, and noise set their respective receive error flags. */
      uartRxError(port: 0, data: string | Uint8Array | number[], error: "framing" | "noise" | "parity"): void;
    };
    "nucleo-h743zi2": {
      /** Flips SRAM bits at the next input boundary, once. */
      sramXor(addr: number, xor: number): void;
      /** Flips architectural register bits at the next input boundary, once. */
      regXor(core: 0, reg: "lr" | "pc" | "r0" | "r1" | "r10" | "r11" | "r12" | "r2" |
      "r3" | "r4" | "r5" | "r6" | "r7" | "r8" | "r9" | "sp" |
      "xpsr", xor: number): void;
      /** Flips one persistent flash array byte at the next input boundary, once. */
      flashXor(addr: number, xor: number): void;
      /** Triggers a watchdog-cause reset at the next input boundary, once. */
      watchdogReset(): void;
      /** Injects a one-shot break frame with no payload at the next input boundary. */
      uartRxError(port: 0, error: "break"): void;
      /** Injects one-shot UART RX frames at the next input boundary; framing, parity, and noise set their respective receive error flags. */
      uartRxError(port: 0, data: string | Uint8Array | number[], error: "framing" | "noise" | "parity"): void;
    };
    "nucleo-h753zi": {
      /** Flips SRAM bits at the next input boundary, once. */
      sramXor(addr: number, xor: number): void;
      /** Flips architectural register bits at the next input boundary, once. */
      regXor(core: 0, reg: "lr" | "pc" | "r0" | "r1" | "r10" | "r11" | "r12" | "r2" |
      "r3" | "r4" | "r5" | "r6" | "r7" | "r8" | "r9" | "sp" |
      "xpsr", xor: number): void;
      /** Flips one persistent flash array byte at the next input boundary, once. */
      flashXor(addr: number, xor: number): void;
      /** Triggers a watchdog-cause reset at the next input boundary, once. */
      watchdogReset(): void;
      /** Injects a one-shot break frame with no payload at the next input boundary. */
      uartRxError(port: 0, error: "break"): void;
      /** Injects one-shot UART RX frames at the next input boundary; framing, parity, and noise set their respective receive error flags. */
      uartRxError(port: 0, data: string | Uint8Array | number[], error: "framing" | "noise" | "parity"): void;
    };
    "nucleo-l476rg": {
      /** Flips SRAM bits at the next input boundary, once. */
      sramXor(addr: number, xor: number): void;
      /** Flips architectural register bits at the next input boundary, once. */
      regXor(core: 0, reg: "lr" | "pc" | "r0" | "r1" | "r10" | "r11" | "r12" | "r2" |
      "r3" | "r4" | "r5" | "r6" | "r7" | "r8" | "r9" | "sp" |
      "xpsr", xor: number): void;
      /** Flips one persistent flash array byte at the next input boundary, once. */
      flashXor(addr: number, xor: number): void;
      /** Triggers a watchdog-cause reset at the next input boundary, once. */
      watchdogReset(): void;
      /** Injects a one-shot break frame with no payload at the next input boundary. */
      uartRxError(port: 0, error: "break"): void;
      /** Injects one-shot UART RX frames at the next input boundary; framing, parity, and noise set their respective receive error flags. */
      uartRxError(port: 0, data: string | Uint8Array | number[], error: "framing" | "noise" | "parity"): void;
    };
    "pico": {
      /** Flips SRAM bits at the next input boundary, once. */
      sramXor(addr: number, xor: number): void;
      /** Flips architectural register bits at the next input boundary, once. */
      regXor(core: 0 | 1, reg: "lr" | "pc" | "r0" | "r1" | "r10" | "r11" | "r12" | "r2" |
      "r3" | "r4" | "r5" | "r6" | "r7" | "r8" | "r9" | "sp" |
      "xpsr", xor: number): void;
      /** Flips one persistent flash array byte at the next input boundary, once. */
      flashXor(addr: number, xor: number): void;
      /** Triggers a watchdog-cause reset at the next input boundary, once. */
      watchdogReset(): void;
      /** Injects a one-shot break frame with no payload at the next input boundary. */
      uartRxError(port: 0 | 1, error: "break"): void;
      /** Injects one-shot UART RX frames at the next input boundary; framing, parity, and noise set their respective receive error flags. */
      uartRxError(port: 0 | 1, data: string | Uint8Array | number[], error: "framing" | "parity"): void;
      /** Halts a BUSY DMA channel at the next input boundary, once; an idle channel fails the run with InputRejected at apply time. */
      dmaBusError(channel: 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11, access: "read" | "write"): void;
    };
    "pico2": {
      /** Flips SRAM bits at the next input boundary, once. */
      sramXor(addr: number, xor: number): void;
      /** Flips architectural register bits at the next input boundary, once. */
      regXor(core: 0 | 1, reg: "lr" | "pc" | "r0" | "r1" | "r10" | "r11" | "r12" | "r2" |
      "r3" | "r4" | "r5" | "r6" | "r7" | "r8" | "r9" | "sp" |
      "xpsr", xor: number): void;
      /** Flips one persistent flash array byte at the next input boundary, once. */
      flashXor(addr: number, xor: number): void;
      /** Triggers a watchdog-cause reset at the next input boundary, once. */
      watchdogReset(): void;
      /** Injects a one-shot break frame with no payload at the next input boundary. */
      uartRxError(port: 0 | 1, error: "break"): void;
      /** Injects one-shot UART RX frames at the next input boundary; framing, parity, and noise set their respective receive error flags. */
      uartRxError(port: 0 | 1, data: string | Uint8Array | number[], error: "framing" | "parity"): void;
      /** Halts a BUSY DMA channel at the next input boundary, once; an idle channel fails the run with InputRejected at apply time. */
      dmaBusError(channel: 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15, access: "read" | "write"): void;
    };
    "xiao-ch32x035": {
    };
    "xiao-nrf52840": {
    };
    "xiao-rp2040": {
      /** Flips SRAM bits at the next input boundary, once. */
      sramXor(addr: number, xor: number): void;
      /** Flips architectural register bits at the next input boundary, once. */
      regXor(core: 0 | 1, reg: "lr" | "pc" | "r0" | "r1" | "r10" | "r11" | "r12" | "r2" |
      "r3" | "r4" | "r5" | "r6" | "r7" | "r8" | "r9" | "sp" |
      "xpsr", xor: number): void;
      /** Flips one persistent flash array byte at the next input boundary, once. */
      flashXor(addr: number, xor: number): void;
      /** Triggers a watchdog-cause reset at the next input boundary, once. */
      watchdogReset(): void;
      /** Injects a one-shot break frame with no payload at the next input boundary. */
      uartRxError(port: 0 | 1, error: "break"): void;
      /** Injects one-shot UART RX frames at the next input boundary; framing, parity, and noise set their respective receive error flags. */
      uartRxError(port: 0 | 1, data: string | Uint8Array | number[], error: "framing" | "parity"): void;
      /** Halts a BUSY DMA channel at the next input boundary, once; an idle channel fails the run with InputRejected at apply time. */
      dmaBusError(channel: 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11, access: "read" | "write"): void;
    };
    "xiao-rp2350": {
      /** Flips SRAM bits at the next input boundary, once. */
      sramXor(addr: number, xor: number): void;
      /** Flips architectural register bits at the next input boundary, once. */
      regXor(core: 0 | 1, reg: "lr" | "pc" | "r0" | "r1" | "r10" | "r11" | "r12" | "r2" |
      "r3" | "r4" | "r5" | "r6" | "r7" | "r8" | "r9" | "sp" |
      "xpsr", xor: number): void;
      /** Flips one persistent flash array byte at the next input boundary, once. */
      flashXor(addr: number, xor: number): void;
      /** Triggers a watchdog-cause reset at the next input boundary, once. */
      watchdogReset(): void;
      /** Injects a one-shot break frame with no payload at the next input boundary. */
      uartRxError(port: 0 | 1, error: "break"): void;
      /** Injects one-shot UART RX frames at the next input boundary; framing, parity, and noise set their respective receive error flags. */
      uartRxError(port: 0 | 1, data: string | Uint8Array | number[], error: "framing" | "parity"): void;
      /** Halts a BUSY DMA channel at the next input boundary, once; an idle channel fails the run with InputRejected at apply time. */
      dmaBusError(channel: 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15, access: "read" | "write"): void;
    };
  }
  export type PinOf<B extends BoardName> = PinMap[B];
  export type AdcOf<B extends BoardName> = AdcMap[B];
  export type UartOf<B extends BoardName> = UartMap[B];
  export type ButtonOf<B extends BoardName> = ButtonMap[B];
  /** Boards without an Ethernet port. `never` would be accepted wherever `Ethernet` is. */
  export interface NoEthernet { readonly __noEthernet: unique symbol }
  export type CanOf<B extends BoardName> = CanMap[B];
  export interface CanFrame {
    /** 11 bits, or 29 bits if extended. */
    id: number; extended?: boolean; data?: Bytes;
    /** A remote frame has no data and asks for dlc bytes. */
    remote?: boolean; dlc?: number;
    /** A CAN FD frame has up to 64 bytes: 0 to 8, 12, 16, 20, 24, 32, 48 or 64. */
    fd?: boolean;
    /** Sends the data of a CAN FD frame at the data bit rate of the firmware. */
    brs?: boolean;
    /** Marks the sender of a CAN FD frame as error passive. */
    esi?: boolean;
  }
  export interface CanEvent extends ScenarioEvent { readonly kind: "can"; readonly controller: number; readonly id: number; readonly extended: boolean; readonly remote: boolean; readonly fd: boolean; readonly brs: boolean; readonly esi: boolean; readonly dlc: number; readonly data: Uint8Array }
  /** The other node on the cable of a CAN controller. */
  export interface Can {
    /** Starts off. Without a node that acknowledges, the firmware gets an error and retries. */
    acknowledge(on?: boolean): void;
    /** Needs a firmware that has set up its bit timing and pins. */
    send(frame: CanFrame): void;
    /** Matches only acknowledged firmware frames that finish after registration. */
    frame(match?: { id?: number; extended?: boolean; remote?: boolean; fd?: boolean; brs?: boolean; data?: Bytes }): Cond<CanEvent>;
  }
  export type EthernetOf<B extends BoardName> = EthernetMap[B];
  export type Bytes = Uint8Array | number[];
  export interface FrameMatch {
    /** Colon-separated hex octets, e.g. 02:00:00:00:00:01. */
    dst?: string; src?: string;
    /** EtherType at byte 12. */
    type?: number;
    /**
     * Checks EtherType 0x0800, byte 14 = 0x45 (20-byte IPv4 header), protocol 17
     * and any specified ports at offsets 34 and 36. Fragment flags and offset
     * are ignored, so first fragments match and later fragments can match by chance.
     */
    udp?: { srcPort?: number; dstPort?: number };
    bytes?: { at: number; data: Bytes }[];
  }
  export interface FrameEvent extends ScenarioEvent { readonly kind: "frame"; readonly data: Uint8Array }
  /** The cable starts unplugged unless the CLI received --ethernet. */
  export interface Ethernet {
    /**
     * Idempotent. The PHY needs 100 ms of virtual time after plugging in.
     * Firmware takes longer to notice. Earlier frames are lost with only a warning.
     */
    plug(): void;
    unplug(): void;
    /**
     * Sending while unplugged fails the run. Supply 14..1518 bytes without FCS.
     * Short frames are padded to 60 bytes on the wire. Keep the scenario running
     * until the firmware reacts. Frames still in flight when the scenario ends
     * never reach the firmware and produce no warning.
     */
    send(frame: Bytes): void;
    /** Matches only firmware frames that finish after registration. */
    frame(match?: FrameMatch): Cond<FrameEvent>;
  }
  export interface Endpoint { mac: string; ip: string; port: number }
  export interface Net {
    /** Broadcast requests default to a zero target MAC. Replies require target.mac. */
    arp(p: { op: "request" | "reply"; sender: { mac: string; ip: string }; target: { mac?: string; ip: string } }): Uint8Array;
    udp(p: { src: Endpoint; dst: Endpoint; payload: string | Bytes }): Uint8Array;
    /** Checks lengths and, unless verify is false, IPv4 and nonzero UDP checksums. Fragments omit udp. */
    parse(frame: Bytes, options?: { verify?: boolean }): ParsedFrame;
    /** Decodes UTF-8. Throws on invalid input. */
    text(bytes: Bytes): string;
  }
  export interface ParsedFrame {
    dst: string; src: string; type: number; payload: Uint8Array;
    arp?: { op: number; sender: { mac: string; ip: string }; target: { mac: string; ip: string } };
    ipv4?: { src: string; dst: string; protocol: number; ttl: number; payload: Uint8Array };
    udp?: { srcPort: number; dstPort: number; payload: Uint8Array };
  }
  export interface ScenarioEvent { readonly tick: bigint; readonly at: string; readonly kind: string; readonly pin?: number; readonly level?: boolean; readonly port?: number; readonly line?: string }
  export interface Cond<E extends ScenarioEvent = ScenarioEvent> { readonly __condition: "condition"; readonly __event?: E }
  export interface State { readonly __state: "state" }
  /** Counts later matching events; expect throws CountMismatch if the value differs. */
  export interface Counter { readonly value: number; expect(n: number): void }
  export interface MonitorHandle { stop(): void }
  export interface Rng { nextU64(): bigint; int(lo: number, hi: number): number; float(): number; bool(p?: number): boolean; pick<T>(items: readonly T[]): T }
  export interface ScenarioError extends Error { readonly kind: string; readonly detail: unknown }
  export interface Gpio {
    /** Matches only edges observed after registration. */
    rise(): Cond; fall(): Cond; edge(): Cond;
    /** True immediately if the current boundary sample already matches. */
    level(high: boolean): Cond; high(): Cond; low(): Cond;
    isHigh(): State; isLow(): State;
    /** Input is applied before the next instruction. */
    set(high: boolean): void; release(): void;
  }
  export interface Uart {
    /** Exact string match, or a Rust-regex RegExp (no lookaround/backrefs; flags i, m, s, u). */
    line(pattern: string | RegExp): Cond;
    /** Applied before the next instruction. Success means accepted for pacing; baud persists per port. */
    send(data: string | Uint8Array | number[], options?: { baud?: number }): void;
  }
  /** Input is applied before the next instruction. */
  export interface Button { press(): void; release(): void }
  /** Input is applied before the next instruction. */
  export interface Adc { setVolts(volts: number): void; setMillivolts(mv: number): void }
  export interface Scenario<B extends BoardName> {
    /** Counts from 0: CAN1 is 0. */
    can(controller: CanOf<B>): Can;
    ethernet: EthernetOf<B>;
    net: Net;
    fault: FaultMap[B];
    /** Drives RUN/RESET before the next instruction on boards with a reset contract. */
    reset(): void;
    usb(action: {cable: boolean} | {event: "suspend" | "resume" | "reset" | "crc" | "bit_stuff" | "timeout" | "sequence"} | {expect: number[]} | {transfer:
      {control: {setup: number[], data: number[]}} |
      {in: {endpoint: number, size: number, length: number}} |
      {out: {endpoint: number, size: number, data: number[]}} |
      {iso: {endpoint: number, data: number[]}} |
      {sector: {input: number, output: number, lba: number, write?: number[]}}
    }): void;
    spi(transfer: {bus: number, words: number[], hz: number}): void;
    i2c(transfer: {bus: number, address: number, write?: number[], read?: number, restart?: boolean, hz: number}): void;
    gpio(pin: PinOf<B> | number): Gpio;
    uart(port: UartOf<B>): Uart;
    setTemperature(celsius: number): void;
    adc(channel: AdcOf<B>): Adc;
    button(name: ButtonOf<B>): Button;
    /** Deadline is inclusive; from anchors it to an event tick, otherwise now. */
    wait<E extends ScenarioEvent>(condition: Cond<E>, options?: { within?: Duration; from?: ScenarioEvent }): Promise<E>;
    /** Resumes at the first boundary at or after the duration. */
    sleep(duration: Duration): Promise<void>;
    ms(n: number): Duration;
    us(n: number): Duration;
    ns(n: number): Duration;
    sec(n: number): Duration;
    count(condition: Cond): Counter;
    monitor: {
      /** Checks now and at every later boundary. */
      always(state: State, description?: string): MonitorHandle;
      /** Rejects matching events observed after registration. */
      never(event: Cond, description?: string): MonitorHandle;
      /** Each trigger creates a deadline-bound obligation; pending obligations are inconclusive at run end. */
      implies(trigger: Cond, response: Cond, within: Duration, description?: string): MonitorHandle;
    };
    all(...states: State[]): State;
    any(...states: State[]): State;
    not(state: State): State;
    /** Independent named stream; each name may be requested once. */
    rng(name: string): Rng;
    /** The run waits for every spawned task. */
    spawn(task: () => Promise<unknown>): void;
    log(...args: unknown[]): void;
    pixel(index: number): [number, number, number] | null;
    now(): { tick: bigint; at: string };
  }
}
