/* I2C3 has no modelled source, so only software pends these two lines. */
#define HIGH_IRQ 72
#define LOW_IRQ 73
#define SPI4_IRQHandler I2C3_EV_IRQHandler
#define LOW_HANDLER I2C3_ER_IRQHandler
