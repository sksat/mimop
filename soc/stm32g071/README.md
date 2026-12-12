# essiun-stm32g071

STM32G071RB Cortex-M0+ emulator. Register addresses and reset references are based on RM0444 and `third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd`.

The model has 128 KiB main flash and 36 KiB SRAM. Address zero always aliases main flash. Option byte boot selection, flash empty check, SRAM parity, flash programming and erase, clock start and PLL lock delays, and flash wait state timing are outside this model. Flash writes leave the bytes intact and set `FLASH_SR.PGSERR`. One executed Thumb instruction is one HCLK tick. USART frame timing and SysTick use that tick; SysTick's external reference is HCLK/8. `SYST_CALIB.TENMS` is assumed to be 19,999 for reset HSI16, since the pinned SVD has no Cortex-M integration registers. The model uses RM0444's `RCC.CR` reset value `0x500`; the pinned SVD's `0x63` sets reserved bits. `DBGMCU.IDCODE` reports DEV_ID `0x460`; REV_ID is zero pending a verified revision source.

The STM32G071RB LQFP64 bonds PA0–15, PB0–15, PC0–15, PD0–6, PD8–9, and PF0–2. USART TX routes are PA9 AF1 or PB6 AF0 for USART1, PA2 AF1 for USART2, and PA2 AF6 for LPUART1. RX injection requires PA10 AF1 or PB7 AF0 for USART1, PA3 AF1 for USART2, or PA3 AF6 for LPUART1. DMAMUX IDs follow RM0444's assignment of multiplexer inputs to resources table.

Implemented peripherals are GPIOA–D/F, EXTI GPIO lines 0–15, USART1/2, LPUART1, TIM1/2/3/6/7/14/15/16/17, DMA1 channels 1–7, DMAMUX pass-through, RCC, FLASH interface registers needed for latency and locking, PWR voltage range registers, SYSCFG memory mode, and DBGMCU IDCODE. System reset keeps flash, SRAM, host RX frames, external pad levels, and virtual time. The Cortex-M0+ PPB includes NVIC, SysTick, SCB, and a register-level eight-region MPU; enabling MPU halts with `unsupported STM32G071 MPU ENABLE`. `SCR.SLEEPDEEP` and `SLEEPONEXIT` halt when set.

ADC, I2C, SPI, RTC, watchdogs, CRC, LPTIM, UCPD, COMP, DAC, VREFBUF, TAMP, CEC, USART3/4, DMA2, and the rest of the SVD peripheral blocks are decoded as `unimplemented STM32G071 peripheral <NAME>` and halt the system. Unsupported clock selections, memory remapping, flash programming, voltage/latency combinations, DMA requests, and USART features also halt with a named reason. Addresses outside known blocks return `BusError::Unmapped` and CPU accesses route to HardFault.

Timer DMA request bits are unsupported by the shared timer engine and halt; DMAMUX timer request IDs remain unsupported. Unsupported G0 timer features and kernel clock selections halt with a named diagnostic.
