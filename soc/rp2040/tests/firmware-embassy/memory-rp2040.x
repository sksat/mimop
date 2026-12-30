/* Raspberry Pi Pico: 2 MiB flash with the 256-byte boot2 in front of the
   application, as on a real board (embassy-rp links its own boot2). */
MEMORY {
    BOOT2 : ORIGIN = 0x10000000, LENGTH = 0x100
    FLASH : ORIGIN = 0x10000100, LENGTH = 2048K - 0x100
    RAM   : ORIGIN = 0x20000000, LENGTH = 256K
}
