@ Flash images with two blocks in their block loop (datasheet §5.9). A block that does not describe
@ the image holds an IGNORED item. Reports 1 from the entry point.
@ DEFECT 13: RP2350-E13 (D.2.2), an IMAGE_DEF for the RP2040 before the one for the RP2350.
@ DEFECT 22: RP2350-E22 (D.2.9), the last block does not link to the first.

.syntax unified
.cpu cortex-m33
.thumb

.equ COUNT, 0x20010000
.equ STACK, 0x20020000
.equ MARKER_START, 0xFFFFDED3
.equ MARKER_END, 0xAB123579
.equ IGNORED, 0x000001FE
.equ IMAGE_TYPE_RP2040, 0x00110142
.equ IMAGE_TYPE_RP2350, 0x10210142

.macro image_def                    @ IMAGE_TYPE and ENTRY_POINT: 4 words
    .word IMAGE_TYPE_RP2350, 0x344, entry + 1, STACK
.endm

.macro block_end words, this, next
    .word 0xFF | \words << 8
    .word \next - \this
    .word MARKER_END
.endm

first:
    .word MARKER_START
.if DEFECT == 13
.if WORKAROUND
    .word IGNORED
.else
    .word IMAGE_TYPE_RP2040
.endif
    block_end 1, first, second
second:
    .word MARKER_START
    image_def
    block_end 4, second, first
.else
    image_def
    block_end 4, first, second
second:
    .word MARKER_START, IGNORED
.if WORKAROUND
    block_end 1, second, first
.else
    block_end 1, second, second
.endif
.endif

.thumb_func
entry:
    ldr r0, =COUNT
    movs r1, #1
    str r1, [r0, #4]
    str r1, [r0]
    b .
.ltorg
