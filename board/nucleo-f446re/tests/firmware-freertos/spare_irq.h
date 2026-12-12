/* F446 lacks SPI5. I2C3_EV shares ISPR2 with SPI4 and has no modelled source. */
#define LOW_IRQ 72
#define LOW_HANDLER I2C3_EV_IRQHandler
