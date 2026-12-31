# mimop-stm32l476

STM32L476RG Cortex-M4F emulator for mimop. The model follows RM0351 Rev 9,
DS10198 and the repository's STM32L476 SVD. It uses the LQFP64 pad map.

Create a `Stm32l476System` with `new(true)` for a board with a 32.768 kHz
LSE crystal, or `new(false)` without one. Use `with_oscillators(true, Some(8_000_000))`
for a board with LSE and an external 8 MHz HSE clock. Flash
boots at zero and the two SRAM2 windows share storage. ELF segments can
target either window.

One retired instruction costs one HCLK tick. Sleep and proven polling loops
can advance directly to peripheral or SysTick deadlines. The reset clock
is 4 MHz MSI. SysTick uses HCLK or HCLK/8 and models TENMS as 4999.
Oscillator startup and regulator settling use fixed virtual delays.
Clock transitions enforce the voltage and flash limits in RM0351 §3.3.3
Table 12. MSI calibration requires a ready LSE and leaves nominal rates
unchanged.

The model includes RCC, PWR, FLASH_ACR, GPIOA–H, GPIO EXTI, SYSCFG,
USART1–3 and LPUART1. Serial frames use the selected kernel clock and
the alternate function on the physical pin. Use `push_rx_on_pin` to
queue input and `bus_mut().take_tx_on_pin` to drain completed frames.

SPI1–3 and I2C1–3 support master transfers. On the SoC or board, use
`attach_spi_component` and `attach_i2c_component` to connect models directly to
an instance. Alternate-function pads are unchecked. Optional active-low
SPI chip select follows a GPIO pad. Inspect components through `spi_port`
and `i2c_port`. I2C uses PCLK1, SYSCLK or ready HSI16 as selected by
CCIPR. Stop suspends both buses, including active transfers. I2C cannot
wake the model from Stop.

DMA1 and DMA2 each have seven channels and an independent CSELR. The
request map connects SPI1–3, I2C1–3, USART1–3, LPUART1, TIM1–8 and TIM15–17. Each eligible channel
can move one item per HCLK. Timer update and capture/compare requests are
pulses, independent of sticky status flags. TIM2 and TIM5 count to 32 bits.
TIM1–5, TIM8 and TIM15–17 support alternate-function outputs and input
capture. APB2 timers support repetition counts and require BDTR.MOE for
output. TIM1 and TIM8 have separate break, update, trigger/commutation and
capture/compare vectors. TIM15–17 share the first three TIM1 vectors.

The timer engine stores OR1 on TIM1, TIM8, TIM16 and TIM17. Accesses to
CCMR3, CCR5, CCR6, OR2 and OR3 where present halt in strict mode. The
engine rejects complementary outputs, break enable, commutation preload
and trigger or commutation DMA requests.

Stop 0/1/2 retain the pre-Stop HCLK rate as the virtual time unit. SysTick,
APB timers, DMA and gated serial frames resume without counting stopped
ticks. GPIO EXTI and serial wake interrupts use the shared WFI/WFE rules.
UESM receivers can use LSE or request HSI16 in Stop 0/1. Only LPUART1 can
do so in Stop 2. WUS supports start bit and RXNE. Wake selects MSI at its
previous range or HSI16 per STOPWUCK. Wake latency is zero because the
model omits analog regulator and oscillator restart timing.

Standby and Shutdown restart on RTC events or WKUP1/2/4/5. SRAM2 can
survive Standby with RRS. Shutdown requires LSE for RTC wake.

Saved states include pending events, host inputs and transcripts.
The firmware fingerprint covers the complete flash image.

ADC1–3 support software-triggered regular sequences, continuous mode and
DMA on either controller. PLLSAI1R and PLLSAI2R share PLLSRC and PLLM
with the main PLL. The ADC latches its clock ratio at command start.
Stop 0/1/2 disable the auxiliary PLLs and freeze regulator, calibration,
enable and conversion deadlines until wake. Unset analog inputs read zero.
The nominal die temperature is 30 °C, VDDA and VBAT are 3.3 V, and VREFINT
is 1.212 V. Injected, differential, dual, watchdog, oversampling, delayed
and discontinuous conversions halt on use.

UART4/5 and other unimplemented device blocks halt
in strict mode. Lenient MMIO supplies SVD reset values and records access
warnings. Flash programming, SAI and CLK48 consumers and memory remapping
are outside this stage.
