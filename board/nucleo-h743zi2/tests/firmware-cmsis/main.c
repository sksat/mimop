#include "stm32h7xx.h"
#include <math.h>

/* Newlib's __libc_init_array calls _init even without crt0. */
void _init(void) {}

static volatile double inputs[] = {1.1, 3.25, -3.575, 1.0};
static volatile int integer = -37;
static volatile float single = 0.3f;

static void send(char c) {
    while (!(USART3->ISR & USART_ISR_TXE_TXFNF)) {}
    USART3->TDR = c;
}

__attribute__((noinline)) static uint64_t bits(double value) {
    union { double d; uint64_t bits; } u = { .d = value };
    return u.bits;
}

static void print_bits(double value) {
    uint64_t word = bits(value);
    for (int shift = 60; shift >= 0; shift -= 4)
        send("0123456789abcdef"[(word >> shift) & 15]);
    send('\n');
}

__attribute__((noinline)) static double ratio(double a, double b) {
    return (a + b) / (a - b);
}

static void MPU_Config(void) {
    ARM_MPU_Disable();
    ARM_MPU_SetRegion(ARM_MPU_RBAR(0, 0),
        ARM_MPU_RASR(1, ARM_MPU_AP_NONE, 0, 1, 0, 0, 0x87, ARM_MPU_REGION_SIZE_4GB));
    ARM_MPU_SetRegion(ARM_MPU_RBAR(1, 0x24000000),
        ARM_MPU_RASR(1, ARM_MPU_AP_FULL, 1, 1, 0, 0, 0, ARM_MPU_REGION_SIZE_512KB));
    ARM_MPU_Enable(MPU_CTRL_PRIVDEFENA_Msk);
}

int main(void) {
    MPU_Config();
    SCB_EnableICache();
    SCB_EnableDCache();
    SCB_CleanInvalidateDCache();
    SCB_DisableDCache();
    SCB_EnableDCache();

    RCC->AHB4ENR |= RCC_AHB4ENR_GPIODEN;
    RCC->APB1LENR |= RCC_APB1LENR_USART3EN;
    GPIOD->MODER = (GPIOD->MODER & ~(15u << 16)) | (10u << 16);
    GPIOD->AFR[1] = (GPIOD->AFR[1] & ~255u) | 0x77;
    USART3->BRR = (64000000 + 57600) / 115200;
    USART3->CR1 = USART_CR1_UE | USART_CR1_TE | USART_CR1_RE;

    double x = inputs[0], y = inputs[1], z = inputs[2];
    print_bits(integer);
    print_bits((int)z);
    print_bits(single);
    print_bits((float)x);
    print_bits(x + y);
    print_bits(x - y);
    print_bits(x * y);
    print_bits(x / y);
    print_bits(fma(x, y, z));
    print_bits(sqrt(y));
    print_bits(x < y);
    print_bits(ratio(x, y));
    print_bits(exp(inputs[3]));
    for (;;) __WFI();
}
