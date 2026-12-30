#include <stdint.h>
#define REG(address) (*(volatile uint32_t *)(address))
#define RCC_CSR REG(0x40023874)
#define RCC_APB1ENR REG(0x40023840)
#define IWDGRSTF (1u << 29)
#define WWDGRSTF (1u << 30)
#define WWDGEN (1u << 11)
#define IWDG_KR REG(0x40003000)
#define IWDG_RLR REG(0x40003008)
#define IWDG_SR REG(0x4000300c)
#define WWDG_CR REG(0x40002c00)
#define WDGA (1u << 7)
#define T6 (1u << 6)
#define STAGE REG(0x20000000)

void reset(void);
__attribute__((section(".vectors"))) const uintptr_t vectors[] = {
    0x20020000, (uintptr_t)reset
};

void reset(void) {
    if (!(RCC_CSR & IWDGRSTF)) {
        STAGE = 1;
        IWDG_KR = 0xcccc;
        IWDG_KR = 0x5555;
        IWDG_RLR = 7;
        while (IWDG_SR) {}
        IWDG_KR = 0xaaaa;
    } else if (!(RCC_CSR & WWDGRSTF) && STAGE == 1) {
        STAGE = 2;
        RCC_APB1ENR |= WWDGEN;
        WWDG_CR = WDGA | T6 | 1;
    } else if ((RCC_CSR & WWDGRSTF) && STAGE == 2) {
        STAGE = 3;
    }
    for (;;) __asm volatile("wfi");
}
