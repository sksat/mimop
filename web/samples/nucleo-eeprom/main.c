// Counts presses of the USER button in an I2C EEPROM, so that the count survives a reset.
#include <stdint.h>
#define REG(addr) (*(volatile uint32_t *)(addr))
#define RCC_AHB1ENR REG(0x40023830)
#define RCC_APB1ENR REG(0x40023840)
#define GPIOA_MODER REG(0x40020000)
#define GPIOA_AFRL REG(0x40020020)
#define GPIOB_MODER REG(0x40020400)
#define GPIOB_OTYPER REG(0x40020404)
#define GPIOB_AFRH REG(0x40020424)
#define GPIOC_IDR REG(0x40020810)
#define USART2_SR REG(0x40004400)
#define USART2_DR REG(0x40004404)
#define USART2_BRR REG(0x40004408)
#define USART2_CR1 REG(0x4000440C)
#define I2C1_CR1 REG(0x40005400)
#define I2C1_CR2 REG(0x40005404)
#define I2C1_DR REG(0x40005410)
#define I2C1_SR1 REG(0x40005414)
#define I2C1_SR2 REG(0x40005418)
#define I2C1_CCR REG(0x4000541C)
#define I2C1_TRISE REG(0x40005420)

#define EEPROM 0x50
#define COUNT_ADDRESS 0
#define ERASED 0xFF

void reset(void);
extern const uint32_t vectors[];
__attribute__((section(".vectors"), used)) const uint32_t vectors[] = {0x20020000, (uint32_t)reset};

static void put(char c) {
    while (!(USART2_SR & (1u << 7))) {}
    USART2_DR = (uint8_t)c;
}
static void print(const char *s) {
    while (*s) put(*s++);
}
static void print_number(unsigned n) {
    if (n >= 10) print_number(n / 10);
    put((char)('0' + n % 10));
}

static void stop(void) {
    I2C1_CR1 |= 1u << 9;
    while (I2C1_CR1 & (1u << 9)) {}
}
// Returns 0 if no device answers.
static int start(unsigned address, unsigned read) {
    I2C1_CR1 |= 1u << 8;
    while (!(I2C1_SR1 & 1u)) {}
    I2C1_DR = address << 1 | read;
    for (;;) {
        uint32_t sr1 = I2C1_SR1;
        if (sr1 & (1u << 1)) return 1;
        if (sr1 & (1u << 10)) {
            I2C1_SR1 = ~(1u << 10);
            stop();
            return 0;
        }
    }
}
static void send(uint8_t byte) {
    (void)I2C1_SR2;
    I2C1_DR = byte;
    while (!(I2C1_SR1 & (1u << 2))) {}
}
static int load_count(uint8_t *count) {
    if (!start(EEPROM, 0)) return 0;
    send(COUNT_ADDRESS);
    if (!start(EEPROM, 1)) return 0;
    I2C1_CR1 &= ~(1u << 10);
    (void)I2C1_SR2;
    I2C1_CR1 |= 1u << 9;
    while (!(I2C1_SR1 & (1u << 6))) {}
    *count = (uint8_t)I2C1_DR;
    return 1;
}
static void save_count(uint8_t count) {
    // The EEPROM does not answer while it still writes the previous count.
    while (!start(EEPROM, 0)) {}
    send(COUNT_ADDRESS);
    send(count);
    stop();
}

static int button_pressed(void) {
    return !(GPIOC_IDR & (1u << 13));
}
static void delay(void) {
    for (volatile unsigned n = 0; n < 20000; n++) {}
}

void reset(void) {
    RCC_AHB1ENR |= 7u;
    RCC_APB1ENR |= 1u << 17 | 1u << 21;
    GPIOA_AFRL |= 7u << 8;
    GPIOA_MODER |= 2u << 4;
    USART2_BRR = 139;
    USART2_CR1 = 1u << 13 | 1u << 3;
    GPIOB_OTYPER |= 3u << 8;
    GPIOB_AFRH |= 0x44;
    GPIOB_MODER |= 0xAu << 16;
    I2C1_CR2 = 16;
    I2C1_CCR = 80;
    I2C1_TRISE = 17;
    I2C1_CR1 = 1;

    uint8_t count;
    if (!load_count(&count)) {
        print("No EEPROM answers on I2C1 (PB8, PB9).\n");
        for (;;) {}
    }
    if (count == ERASED) count = 0;
    print("Count read from the EEPROM: ");
    print_number(count);
    print("\nPress the blue USER button to add 1, then RESET to read it again.\n");
    for (;;) {
        while (!button_pressed()) {}
        count = count >= 99 ? 1 : count + 1;
        save_count(count);
        print("Saved: ");
        print_number(count);
        put('\n');
        while (button_pressed()) {}
        delay();
    }
}
