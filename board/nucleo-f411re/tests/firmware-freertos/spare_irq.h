/* Only software pends this IRQ so BASEPRI controls when the low handler runs. */
#define LOW_IRQ 85
#define LOW_HANDLER SPI5_IRQHandler
