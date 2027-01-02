#include <stdint.h>

typedef uint8_t byte;
typedef uint32_t u32;
#define REG(a) (*(volatile u32 *)(a))
#define barrier() __asm volatile("dmb sy" ::: "memory")

void reset(void);
__attribute__((section(".vectors")))
const uintptr_t vectors[] = {0x20020000, (uintptr_t)reset};

/* RM0433 §§8, 10, 11, 48: reset HSI, HCLK and PCLK1 at 64 MHz. */
#define RCC_AHB1ENR REG(0x580244d8)
#define RCC_AHB4ENR REG(0x580244e0)
#define RCC_APB1LENR REG(0x580244e8)
#define RCC_APB4ENR REG(0x580244f4)
#define SYSCFG_PMCR REG(0x58000404)
#define GPIO_MODER(base) REG(base)
#define GPIO_OSPEEDR(base) REG(base + 8)
#define GPIO_AFR(base, n) REG(base + 32 + n / 8 * 4)
#define GPIOB_BSRR REG(0x58020418)
#define USART3_CR1 REG(0x40004800)
#define USART3_BRR REG(0x4000480c)
#define USART3_ISR REG(0x4000481c)
#define USART3_TDR REG(0x40004828)
#define SYST_CSR REG(0xe000e010)
#define SYST_RVR REG(0xe000e014)
#define SYST_CVR REG(0xe000e018)

/* RM0433 §58.11.2–4 */
#define ETH(off) REG(0x40028000 + (off))
#define MACCR ETH(0)
#define MACMDIOAR ETH(0x200)
#define MACMDIODR ETH(0x204)
#define MACA0HR ETH(0x300)
#define MACA0LR ETH(0x304)
#define MTLTXQOMR ETH(0xd00)
#define MTLRXQOMR ETH(0xd30)
#define DMAMR ETH(0x1000)
#define DMACTXCR ETH(0x1104)
#define DMACRXCR ETH(0x1108)
#define DMACTXDLAR ETH(0x1114)
#define DMACRXDLAR ETH(0x111c)
#define DMACTXDTPR ETH(0x1120)
#define DMACRXDTPR ETH(0x1128)
#define DMACTXRLR ETH(0x112c)
#define DMACRXRLR ETH(0x1130)

static void pin(char port, unsigned n, unsigned af) {
    u32 base = 0x58020000 + (port - 'A') * 1024;
    unsigned shift = n % 8 * 4;
    volatile u32 *afr = &GPIO_AFR(base, n);
    *afr = (*afr & ~(15u << shift)) | af << shift;
    GPIO_OSPEEDR(base) |= 3u << (2 * n);
    GPIO_MODER(base) = (GPIO_MODER(base) & ~(3u << (2 * n))) | (af ? 2u : 1u) << (2 * n);
}

static void emit(byte c) {
    while (!(USART3_ISR & 128)) {}
    USART3_TDR = c;
}

static void print(const char *s) {
    while (*s) emit(*s++);
}

static unsigned phy(unsigned reg) {
    MACMDIOAR = reg << 16 | 0xd; /* PHY 0, Clause 22 read, MDC = HCLK/42 */
    while (MACMDIOAR & 1) {}
    return MACMDIODR & 0xffff;
}

/* AXI SRAM, D-cache off. ETH DMA cannot reach h743.ld's DTCM. */
typedef struct { u32 addr, reserved, size; volatile u32 status; } Desc;
static struct {
    Desc rx[4], tx[4];
    byte in[4][1536], out[1536];
} *const dma = (void *)0x24000000;
#define OWN (1u << 31)
static unsigned tx, rx, stage; /* 0 ARP, 1..3 ping, 4 echo only */
static byte peer[6];
#ifdef REPEAT
/* Sends a ping every 500 ms, numbered from 1 to 9 over and over. */
static unsigned waited;
#define LAST 9
#else
#define LAST 3
#endif

static void arm(unsigned i) {
    Desc *d = &dma->rx[i];
    d->addr = (u32)dma->in[i];
    d->reserved = d->size = 0;
    barrier();
    d->status = OWN | (1 << 24);
}

#ifdef ANSWER
/* The other end: answers each "ping" on UDP port 4001 with a "pong". */
static const byte mac[] = {2, 0, 0, 0, 0, 2}, ip[] = {192, 168, 1, 1}, host[] = {192, 168, 1, 2};
#else
static const byte mac[] = {2, 0, 0, 0, 0, 1}, ip[] = {192, 168, 1, 2}, host[] = {192, 168, 1, 1};
#endif

static void init(void) {
    RCC_AHB4ENR |= 0x4f;
    RCC_APB1LENR |= 1 << 18;
    RCC_APB4ENR |= 2;
    (void)RCC_APB4ENR;
    SYSCFG_PMCR = (SYSCFG_PMCR & ~(7 << 21)) | (4 << 21);
    pin('B', 0, 0);
    pin('D', 8, 7); pin('D', 9, 7);
    USART3_BRR = 556;
    USART3_CR1 = 13;
    pin('A', 1, 11); pin('A', 2, 11); pin('A', 7, 11);
    pin('C', 1, 11); pin('C', 4, 11); pin('C', 5, 11);
    pin('G', 11, 11); pin('G', 13, 11); pin('B', 13, 11);
    RCC_AHB1ENR |= 7 << 15;
    (void)RCC_AHB1ENR;
    DMAMR = 1;
    while (DMAMR & 1) {}
    while (phy(0) & 0x8000) {}
    MACA0HR = mac[5] << 8;
    MACA0LR = 2;
    MTLTXQOMR |= 2;
    MTLRXQOMR |= 32;
    tx = rx = stage = 0;
#ifdef REPEAT
    waited = 0;
#endif
    for (unsigned i = 0; i < 4; i++) {
        dma->tx[i].status = 0;
        arm(i);
    }
    barrier();
    DMACTXDLAR = (u32)dma->tx;
    DMACRXDLAR = (u32)dma->rx;
    DMACTXRLR = DMACRXRLR = 3;
    DMACTXDTPR = (u32)dma->tx;
    DMACRXDTPR = (u32)&dma->rx[3];
    SYST_RVR = 6400000 - 1;
    SYST_CSR = 5;
}

static void copy(byte *d, const byte *s, unsigned n) {
    while (n--) *d++ = *s++;
}
static int same(const byte *a, const byte *b, unsigned n) {
    while (n--) if (*a++ != *b++) return 0;
    return 1;
}
static unsigned get(const byte *p) { return p[0]*256 + p[1]; }
static void put(byte *p, unsigned v) { p[0] = v >> 8; p[1] = v; }

static void send(const byte *dst, unsigned type, unsigned len) {
    byte *p = dma->out;
    copy(p, dst, 6); copy(p + 6, mac, 6); put(p + 12, type);
    Desc *d = &dma->tx[tx];
    d->addr = (u32)p;
    d->reserved = 0;
    d->size = len;
    barrier();
    d->status = OWN | 0x30000000 | len;
    barrier();
    tx = (tx + 1) % 4;
    DMACTXDTPR = (u32)&dma->tx[tx];
    while (d->status & OWN) {}
    barrier(); /* All descriptors share one Tx buffer. */
}

static const byte arp_header[] = {0, 1, 8, 0, 6, 4};
static void arp(const byte *dst, const byte *target) {
    byte *p = dma->out;
    copy(p + 14, arp_header, 6); put(p + 20, dst ? 2 : 1);
    copy(p + 22, mac, 6); copy(p + 28, ip, 4);
    copy(p + 32, dst ? dst : (const byte[6]){0}, 6); copy(p + 38, target, 4);
    send(dst ? dst : (const byte[6]){255, 255, 255, 255, 255, 255}, 0x806, 42);
}

static unsigned checksum(const byte *p, unsigned n, unsigned sum) {
    for (; n >= 2; n -= 2, p += 2) sum += get(p);
    if (n) sum += *p << 8;
    while (sum >> 16) sum = (sum & 65535) + (sum >> 16);
    return sum ^ 65535;
}

static void udp(const byte *dst, const byte *addr, unsigned src, unsigned port,
                const byte *data, unsigned n) {
    byte *p = dma->out;
    put(p + 14, 0x4500); put(p + 16, 28 + n); put(p + 18, 0); put(p + 20, 0);
    put(p + 22, 0x4011); put(p + 24, 0);
    copy(p + 26, ip, 4); copy(p + 30, addr, 4);
    put(p + 24, checksum(p + 14, 20, 0));
    put(p + 34, src); put(p + 36, port); put(p + 38, n + 8); put(p + 40, 0);
    copy(p + 42, data, n);
    /* RFC 768 pseudo-header: addresses immediately precede UDP. */
    unsigned sum = checksum(p + 26, n + 16, 17 + n + 8);
    put(p + 40, sum ? sum : 65535);
    send(dst, 0x800, 42 + n);
}

static void receive(const byte *p, unsigned len) {
    if (len < 42 || len > 1514) return;
    if (get(p + 12) == 0x806) {
        if (!same(p + 14, arp_header, 6) || !same(p + 38, ip, 4) || !same(p + 6, p + 22, 6)) return;
        if (get(p + 20) == 1) arp(p + 22, p + 28);
        if (!stage && get(p + 20) == 2 && same(p + 28, host, 4) && same(p + 32, mac, 6)) {
            static const char hex[] = "0123456789abcdef";
            copy(peer, p + 22, 6);
            print("arp 192.168.1.1 is ");
            for (unsigned i = 0; i < 6; i++) {
                if (i) emit(':');
                emit(hex[peer[i] >> 4]); emit(hex[peer[i] & 15]);
            }
            print("\r\n");
            stage = 1;
        }
        return;
    }
    unsigned n = get(p + 38);
    if (get(p + 12) != 0x800 || p[14] != 0x45 || p[23] != 17 || !same(p + 30, ip, 4)
        || (get(p + 20) & 0xbfff) || n < 8 || 34 + n > len || get(p + 16) != 20 + n
        || checksum(p + 14, 20, 0) || (get(p + 40) && checksum(p + 26, 8 + n, 17 + n))) return;
    if (get(p + 36) == 7) udp(p + 6, p + 26, 7, get(p + 34), p + 42, n-8);
#ifdef ANSWER
    if (get(p + 36) == 4001 && n >= 12) {
        byte pong[6];
        copy(pong, p + 42, 6);
        pong[1] = 'o';
        print("received: ");
        for (unsigned i = 0; i < 6; i++) emit(p[42 + i]);
        print("\r\n");
        udp(p + 6, p + 26, 4001, get(p + 34), pong, 6);
    }
#endif
    if (get(p + 36) == 4000 && stage && stage <= LAST) {
        print("reply: ");
        for (unsigned i = 8; i < n; i++) emit(p[34 + i]);
        print("\r\n");
        while (!(USART3_ISR & 64)) {}
#ifdef REPEAT
        stage = stage % LAST + 1;
#else
        if (++stage == 4) print("done\r\n");
#endif
    }
}

/* Whether to send the packet of this stage, for the first time or again. */
static int due(unsigned previous) {
#ifdef REPEAT
    waited += SYST_CSR >> 16 & 1;
    if (previous && stage ? waited < 5 : stage == previous && !waited) return 0;
    waited = 0;
    return 1;
#else
    return stage != previous || (SYST_CSR & (1 << 16));
#endif
}

void reset(void) {
#ifdef DIVIDE_HSI
    /* RCC_CR.HSIDIV: 8 MHz, so that a system reset changes the clock. */
    REG(0x58024400) |= 3 << 3;
#endif
    init();
    print("ready\r\n");
    unsigned up = 0;
    for (;;) {
        unsigned link = phy(1) & 4;
        unsigned previous = stage;
        if (link != up) {
            up = link;
            GPIOB_BSRR = up ? 1 : 1 << 16;
            if (!up) {
                MACCR = 0;
                print("link down\r\n");
                continue;
            }
            unsigned mode = phy(31); /* LAN8742A PHYSCSR HCDSPEED */
            unsigned speed = (mode & 8) ? 1 << 14 : 0;
            unsigned duplex = (mode & 16) ? 1 << 13 : 0;
            MACCR = (1 << 21) | speed | duplex | 3; /* CST: lengths exclude FCS */
            DMACTXCR = (1 << 16) | 1;
            DMACRXCR = (1 << 16) | (1536 << 1) | 1;
            print("link up\r\n");
#ifndef ANSWER
            stage = 0;
            previous = 4;
#else
            stage = previous = 4;
#endif
        }
        if (!up) continue;
        u32 status = dma->rx[rx].status;
        if (!(status & OWN)) {
            barrier();
            if ((status & 0x30008000) == 0x30000000)
                receive(dma->in[rx], status & 0x7fff);
            arm(rx);
            barrier();
            DMACRXDTPR = (u32)&dma->rx[rx];
            rx = (rx + 1) % 4;
        }
        if (stage <= LAST && due(previous)) {
            if (!stage) arp(0, host);
            else {
                byte ping[] = "ping 0";
                ping[5] += stage;
                udp(peer, host, 4000, 4001, ping, 6);
            }
            SYST_CVR = 0;
        }
    }
}
