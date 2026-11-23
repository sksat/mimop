; Arduino-style periodic timers with a CPU-bound SRAM fill and CRC loop.
; SRAM 0x0200: Timer0 millis, 0x0204: Timer0 overflow fraction,
; 0x0205: Timer1 compare interrupt count,
; 0x0220..0x025f: work buffer.
.section .text
.global __start
    jmp __start
    .rept 10
    reti
    nop
    .endr
    jmp timer1_compa_isr      ; vector 11
    .rept 4
    reti
    nop
    .endr
    jmp timer0_ovf_isr        ; vector 16
    .rept 9
    reti
    nop
    .endr
__start:
    ldi r16, 0x20
    out 0x04, r16             ; DDRB: PB5 output
    ; Arduino Timer0 fast PWM, prescaler 64, overflow every 16384 cycles.
    ldi r16, 0x03
    sts 0x0044, r16           ; TCCR0A: WGM01:0
    ldi r16, 0x03
    sts 0x0045, r16           ; TCCR0B: CS02
    ldi r16, 0x01
    sts 0x006e, r16           ; TIMSK0: TOIE0
    ; Timer1 CTC, OCR1A=249, prescaler 64: compare every 16000 cycles.
    clr r16
    sts 0x0080, r16           ; TCCR1A
    sts 0x0089, r16           ; OCR1AH first
    ldi r16, 249
    sts 0x0088, r16           ; OCR1AL
    ldi r16, 0x02
    sts 0x006f, r16           ; TIMSK1: OCIE1A
    ldi r16, 0x0b
    sts 0x0081, r16           ; TCCR1B: WGM12 | CS11:10
    ldi r20, 0x5a            ; LCG state
    sei
outer:
    ldi r30, 0x20
    ldi r31, 0x02            ; Z = 0x0220
    ldi r21, 64
fill:
    ldi r22, 37
    mul r20, r22
    mov r20, r0
    clr r1
    subi r20, -17
    st Z+, r20
    dec r21
    brne fill
    ldi r30, 0x20
    ldi r31, 0x02
    ldi r21, 64
    ldi r24, 0xff            ; CRC-16/CCITT seed
    ldi r25, 0xff
crc_byte:
    ld r22, Z+
    eor r25, r22
    ldi r23, 8
crc_bit:
    lsl r24
    rol r25
    brcc crc_next
    ldi r22, 0x21
    eor r24, r22
    ldi r22, 0x10
    eor r25, r22
crc_next:
    dec r23
    brne crc_bit
    dec r21
    brne crc_byte
    sts 0x0210, r24
    sts 0x0211, r25
    sbi 0x03, 5              ; toggle PB5
    rjmp outer

; Preserve every register used and SREG; four-byte millis add with
; Arduino's 24/3 fractional overflow compensation (1024 us per overflow).
timer0_ovf_isr:
    push r16
    in r16, 0x3f
    push r16
    push r17
    push r18
    push r19
    push r20
    lds r16, 0x0204
    subi r16, -3
    ldi r17, 1
    cpi r16, 125
    brlo millis_add
    subi r16, 125
    inc r17
millis_add:
    sts 0x0204, r16
    lds r18, 0x0200
    lds r19, 0x0201
    lds r20, 0x0202
    add r18, r17
    clr r17
    adc r19, r17
    adc r20, r17
    lds r16, 0x0203
    adc r16, r17
    sts 0x0200, r18
    sts 0x0201, r19
    sts 0x0202, r20
    sts 0x0203, r16
    pop r20
    pop r19
    pop r18
    pop r17
    pop r16
    out 0x3f, r16
    pop r16
    reti

timer1_compa_isr:
    push r16
    in r16, 0x3f
    push r16
    lds r16, 0x0205
    inc r16
    sts 0x0205, r16
    pop r16
    out 0x3f, r16
    pop r16
    reti
