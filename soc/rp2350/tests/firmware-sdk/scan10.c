#include <stdio.h>
#include "pico/stdlib.h"
#include "hardware/i2c.h"

int main(void) {
    stdio_init_all();
    for (unsigned pin = 4; pin <= 7; ++pin) {
        gpio_set_function(pin, GPIO_FUNC_I2C);
        gpio_pull_up(pin);
    }
    i2c_init(i2c0, 1000000);
    i2c_init(i2c1, 1000000);
    i2c_set_slave_mode(i2c1, true, 0x55);
    i2c_hw_t *t = i2c_get_hw(i2c1);
    t->enable = 0;
    t->con |= I2C_IC_CON_IC_10BITADDR_SLAVE_BITS;
    t->sar = 0x255;
    t->enable = 1;

    // The SDK's blocking helpers accept only seven address bits.
    i2c_hw_t *m = i2c_get_hw(i2c0);
    for (unsigned addr = 0; addr < 1024; ++addr) {
        m->enable = 0;
        m->con |= I2C_IC_CON_IC_10BITADDR_MASTER_BITS;
        m->tar = addr;
        m->enable = 1;
        m->data_cmd = I2C_IC_DATA_CMD_STOP_BITS | 42;
        while (!(m->raw_intr_stat & I2C_IC_RAW_INTR_STAT_STOP_DET_BITS))
            tight_loop_contents();
        (void)m->clr_stop_det;
        unsigned reason = m->tx_abrt_source;
        (void)m->clr_tx_abrt;
        if (reason != (addr == 0x255 ? 0 : (addr >> 8) == 2 ? 4 : 2))
            return 1;
    }
    if (t->rxflr == 1 && (t->data_cmd & 255) == 42)
        puts("found 255 only");
    while (true) tight_loop_contents();
}
