#include "pico/stdlib.h"
#include "hardware/sync.h"
#include "hardware/clocks.h"
#include "hardware/pll.h"
#include "hardware/structs/xosc.h"

int main(void) {
    gpio_init(2);
    gpio_pull_down(2);
    gpio_init(25);
    gpio_set_dir(25, GPIO_OUT);
    clock_configure(clk_ref, CLOCKS_CLK_REF_CTRL_SRC_VALUE_XOSC_CLKSRC, 0, XOSC_HZ, XOSC_HZ);
    clock_configure(clk_sys, CLOCKS_CLK_SYS_CTRL_SRC_VALUE_CLK_REF, 0, XOSC_HZ, XOSC_HZ);
    clock_stop(clk_usb);
    clock_stop(clk_adc);
    pll_deinit(pll_sys);
    pll_deinit(pll_usb);
    gpio_set_dormant_irq_enabled(2, GPIO_IRQ_EDGE_RISE, true);
    xosc_hw->dormant = XOSC_DORMANT_VALUE_DORMANT;
    while (!(xosc_hw->status & XOSC_STATUS_STABLE_BITS)) tight_loop_contents();
    gpio_acknowledge_irq(2, GPIO_IRQ_EDGE_RISE);
    gpio_put(25, true);
    while (true) __wfi();
}
