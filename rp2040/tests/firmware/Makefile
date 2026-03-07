AS = arm-none-eabi-as
LD = arm-none-eabi-ld
ASFLAGS = -mcpu=cortex-m0plus -mthumb

ELFS = store42.elf

all: $(ELFS)

%.o: %.s
	$(AS) $(ASFLAGS) $< -o $@

%.elf: %.o minimal.ld
	$(LD) -T minimal.ld $< -o $@

clean:
	rm -f *.o *.elf

.PHONY: all clean
