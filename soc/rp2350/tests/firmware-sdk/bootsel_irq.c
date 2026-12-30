#include "pico/stdlib.h"
#include "hardware/sync.h"
#include "hardware/irq.h"
#include "hardware/structs/io_qspi.h"

#if PICO_RP2040
#define SS_INDEX 1
#else
#define SS_INDEX 3
#endif
#define FALL (GPIO_IRQ_EDGE_FALL << (4 * SS_INDEX))

static volatile bool pressed;

static void __not_in_flash_func(button_irq)(void) {
    if (io_qspi_hw->proc0_irq_ctrl.ints & FALL) {
        io_qspi_hw->intr = FALL;
        pressed = true;
    }
}

static void __not_in_flash_func(wait_button)(void) {
    uint32_t ctrl = io_qspi_hw->io[1].ctrl;
    io_qspi_hw->io[1].ctrl = GPIO_OVERRIDE_LOW << IO_QSPI_GPIO_QSPI_SS_CTRL_OEOVER_LSB;
    io_qspi_hw->intr = FALL;
    io_qspi_hw->proc0_irq_ctrl.inte = FALL;
    while (!pressed) __wfi();
    io_qspi_hw->proc0_irq_ctrl.inte = 0;
    io_qspi_hw->io[1].ctrl = ctrl;
}

int main(void) {
    gpio_init(25);
    gpio_set_dir(25, GPIO_OUT);
    irq_set_exclusive_handler(IO_IRQ_QSPI, button_irq);
    irq_set_enabled(IO_IRQ_QSPI, true);
    wait_button();
    gpio_put(25, true);
    while (true) __wfi();
}
