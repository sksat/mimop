#include "pico/stdlib.h"
#include "hardware/dma.h"
#include "hardware/pwm.h"

int main(void) {
    static const uint32_t levels[] = {1, 4, 16, 64, 256, 1024, 4095};
    const uint slice = pwm_gpio_to_slice_num(24);
    gpio_set_function(24, GPIO_FUNC_PWM);
    pwm_config pwm = pwm_get_default_config();
    pwm_config_set_wrap(&pwm, 4095);
    pwm_config_set_clkdiv_int(&pwm, 4);
    pwm_init(slice, &pwm, false);

    dma_channel_config dma = dma_channel_get_default_config(0);
    channel_config_set_dreq(&dma, pwm_get_dreq(slice));
    dma_channel_configure(0, &dma, &pwm_hw->slice[slice].cc, levels,
                          count_of(levels), true);
    pwm_set_enabled(slice, true);
    dma_channel_wait_for_finish_blocking(0);
    while (true) tight_loop_contents();
}
