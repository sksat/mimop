AS = arm-none-eabi-as
CC = arm-none-eabi-gcc
LD = arm-none-eabi-ld
ASFLAGS = -mcpu=cortex-m0plus -mthumb
CFLAGS = -mcpu=cortex-m0plus -mthumb -nostdlib -ffreestanding -Os
LDSCRIPT = minimal.ld

# Assembly-only firmware (each .s file that is NOT a *_startup.s produces an ELF)
ASM_SRCS := $(filter-out %_startup.s, $(wildcard *.s))
ASM_ELFS := $(ASM_SRCS:.s=.elf)

# C firmware with startup assembly (each .c file has a matching *_startup.s)
C_SRCS := $(wildcard *.c)
C_ELFS := $(C_SRCS:.c=.elf)

all: $(ASM_ELFS) $(C_ELFS)

# Assembly-only: .s → .o → .elf
%.o: %.s
	$(AS) $(ASFLAGS) $< -o $@

$(ASM_ELFS): %.elf: %.o $(LDSCRIPT)
	$(LD) -T $(LDSCRIPT) $< -o $@

# C firmware: *_startup.o + *.o → .elf
$(C_ELFS): %.elf: %_startup.o %.o $(LDSCRIPT)
	$(LD) -T $(LDSCRIPT) $*_startup.o $*.o -o $@

%.o: %.c
	$(CC) $(CFLAGS) -c $< -o $@

clean:
	rm -f *.o *.elf

.PHONY: all clean
