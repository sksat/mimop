use essiun_stm32f411::flash_interface::{FlashInterface, bit, reg};
#[test]
fn control_key_order_and_relock() {
    let mut f = FlashInterface::new();
    f.write(reg::CR, 0x1234, !0);
    assert_eq!(f.read(reg::CR), 0x8000_0000);
    f.write(reg::KEYR, 0x4567_0123, !0);
    f.write(reg::KEYR, 0xcdef_89ab, !0);
    assert_eq!(f.read(reg::CR) & (1 << 31), 0);
    f.write(reg::CR, 1 << 31, !0);
    assert_ne!(f.read(reg::CR) & (1 << 31), 0)
}
#[test]
fn wrong_key_poison_and_option_keys() {
    let mut f = FlashInterface::new();
    f.write(reg::KEYR, 0, !0);
    f.write(reg::KEYR, 0x4567_0123, !0);
    f.write(reg::KEYR, 0xcdef_89ab, !0);
    assert_ne!(f.read(reg::CR) & (1 << 31), 0);
    f.write(reg::OPTKEYR, 0x0819_2a3b, !0);
    f.write(reg::OPTKEYR, 0x4c5d_6e7f, !0);
    assert_eq!(f.read(reg::OPTCR) & 1, 0)
}
#[test]
fn status_w1c_and_acr_mask() {
    let mut f = FlashInterface::new();
    f.set_pgserr();
    f.write(reg::SR, 0, !0);
    assert_ne!(f.read(reg::SR) & 128, 0);
    f.write(reg::SR, 128, !0);
    assert_eq!(f.read(reg::SR) & 128, 0);
    f.write(reg::ACR, !0, !0);
    assert_eq!(f.read(reg::ACR), 0x1f0f)
}

#[test]
fn wrong_order_poison_for_both_key_sequences() {
    let mut f = FlashInterface::new();
    f.write(reg::KEYR, 0xcdef_89ab, !0);
    f.write(reg::KEYR, 0x4567_0123, !0);
    f.write(reg::KEYR, 0xcdef_89ab, !0);
    assert_ne!(f.read(reg::CR) & (1 << 31), 0);
    f.write(reg::OPTKEYR, 0x4c5d_6e7f, !0);
    f.write(reg::OPTKEYR, 0x0819_2a3b, !0);
    f.write(reg::OPTKEYR, 0x4c5d_6e7f, !0);
    assert_ne!(f.read(reg::OPTCR) & 1, 0);
}

#[test]
fn unlock_allows_control_fields_but_not_reserved_bits() {
    let mut f = FlashInterface::new();
    f.write(reg::KEYR, 0x4567_0123, !0);
    f.write(reg::KEYR, 0xcdef_89ab, !0);
    f.write(reg::CR, !0, !0);
    assert_eq!(f.read(reg::CR) & !FlashInterface::writable_mask(reg::CR), 0);
    let mut f = FlashInterface::new();
    f.write(reg::OPTKEYR, 0x0819_2a3b, !0);
    f.write(reg::OPTKEYR, 0x4c5d_6e7f, !0);
    f.write(reg::OPTCR, !0, !0);
    assert_eq!(
        f.read(reg::OPTCR) & !FlashInterface::writable_mask(reg::OPTCR),
        0x0fff_aaed & !FlashInterface::writable_mask(reg::OPTCR)
    );
}

#[test]
fn subword_key_write_poison_lock_sequence() {
    let mut f = FlashInterface::new();
    f.write(reg::KEYR, 0x0123, 0xffff);
    f.write(reg::KEYR, 0x4567_0123, !0);
    f.write(reg::KEYR, 0xcdef_89ab, !0);
    assert_ne!(f.read(reg::CR) & (1 << 31), 0);
    f.write(reg::OPTKEYR, 0x2a3b, 0xffff);
    f.write(reg::OPTKEYR, 0x0819_2a3b, !0);
    f.write(reg::OPTKEYR, 0x4c5d_6e7f, !0);
    assert_ne!(f.read(reg::OPTCR) & 1, 0);
}

#[test]
fn both_key_sequences_work_after_relock() {
    let mut flash = FlashInterface::new();
    for _ in 0..2 {
        flash.write(reg::KEYR, bit::KEY1, !0);
        flash.write(reg::KEYR, bit::KEY2, !0);
        assert_eq!(flash.read(reg::CR) & bit::CR_LOCK, 0);
        flash.write(reg::CR, bit::CR_LOCK, !0);
        assert_ne!(flash.read(reg::CR) & bit::CR_LOCK, 0);

        flash.write(reg::OPTKEYR, bit::OPTKEY1, !0);
        flash.write(reg::OPTKEYR, bit::OPTKEY2, !0);
        assert_eq!(flash.read(reg::OPTCR) & bit::OPTCR_OPTLOCK, 0);
        flash.write(reg::OPTCR, bit::OPTCR_OPTLOCK, !0);
        assert_ne!(flash.read(reg::OPTCR) & bit::OPTCR_OPTLOCK, 0);
    }
}

#[test]
fn writing_key_while_unlocked_poisons_interface_until_reset() {
    let mut flash = FlashInterface::new();
    flash.write(reg::KEYR, bit::KEY1, !0);
    flash.write(reg::KEYR, bit::KEY2, !0);
    flash.write(reg::KEYR, bit::KEY1, !0);
    flash.write(reg::CR, bit::CR_LOCK, !0);
    flash.write(reg::KEYR, bit::KEY1, !0);
    flash.write(reg::KEYR, bit::KEY2, !0);
    assert_ne!(flash.read(reg::CR) & bit::CR_LOCK, 0);

    flash.write(reg::OPTKEYR, bit::OPTKEY1, !0);
    flash.write(reg::OPTKEYR, bit::OPTKEY2, !0);
    flash.write(reg::OPTKEYR, bit::OPTKEY1, !0);
    flash.write(reg::OPTCR, bit::OPTCR_OPTLOCK, !0);
    flash.write(reg::OPTKEYR, bit::OPTKEY1, !0);
    flash.write(reg::OPTKEYR, bit::OPTKEY2, !0);
    assert_ne!(flash.read(reg::OPTCR) & bit::OPTCR_OPTLOCK, 0);
}

#[test]
fn optcr_f411_layout_preserves_reserved_reset_bits() {
    let mut f = FlashInterface::new();
    assert_eq!(f.read(reg::OPTCR), 0x0fff_aaed);
    assert_eq!(FlashInterface::writable_mask(reg::OPTCR), 0x80ff_ffef);
    f.write(reg::OPTKEYR, bit::OPTKEY1, !0);
    f.write(reg::OPTKEYR, bit::OPTKEY2, !0);
    f.write(reg::OPTCR, 0x8000_0000, !0);
    assert_eq!(f.read(reg::OPTCR), 0x8f00_0000);
}
