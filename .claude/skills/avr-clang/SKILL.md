---
name: avr-clang
description: clang/LLVM で AVR (ATmega, ATtiny 等) のファームウェアをビルド・解析するスキル。avr-gcc は不要。「AVR」「ATmega」「ATtiny」「Arduino ファームウェア」「clang avr」「ベアメタル AVR」「AVR ビルド」「AVR アセンブリ」等のキーワードで発火する。AVR 開発で clang を使う際のハマりポイントと回避策を知っている。
---

# AVR Development with clang

avr-gcc を使わず `clang --target=avr` + `binutils-avr` で AVR ファームウェアをビルドできる。
このスキルは clang 固有のハマりポイントと回避策に特化している。

## 基本ビルドコマンド

```bash
# アセンブリ → ELF
clang --target=avr -mmcu=atmega328p -nostdlib -Wl,-e,__start -o out.elf src.S

# C → ELF
clang --target=avr -mmcu=atmega328p -nostdlib -ffreestanding -Os -Wl,-e,main -o out.elf src.c
```

必要パッケージ: `clang` (LLVM AVR backend 付き) + `binutils-avr`。
Apple clang は AVR 非対応。`brew install llvm` で LLVM 公式版を使う。

## clang 固有のハマりポイント

### .text が空になる (PT_LOAD FileSiz = 0)

clang の AVR リンカは、エントリポイントが未定義だと .text セクションを空にすることがある。

**対策**: `-Wl,-e,__start` を必ず付ける。ソース側は `.global __start` でエントリラベルを公開する。

```asm
.section .text
.global __start
__start:
    ; ここにコード
```

### `.org` が使えない

`.org 0x0000` は avr-as (avr-gcc) では動くが、clang 経由のリンクで .text が空になる。

**対策**: `.org` を使わず `.section .text` を使う。アドレス配置はリンカに任せる。

### lld は AVR 非対応

`ld.lld` を直接呼ぶと "unknown emulation: avr5" エラーになる。

**対策**: `clang --target=avr ...` 経由でリンクすれば avr-ld が自動選択される。リンカを直接呼ばない。

### AVR サポートのプローブ

CI や不明な環境では、clang が AVR をサポートしているかランタイムで確認する:

```bash
clang --target=avr -mmcu=atmega328p -x assembler -c /dev/null -o /dev/null 2>/dev/null
```

成功すればアセンブルは可能。リンクには別途 `avr-ld` が必要。

## 解析コマンド

```bash
avr-objdump -d out.elf          # 逆アセンブル
avr-readelf -l out.elf          # セグメント (FileSiz が 0 でないか確認)
avr-readelf -h out.elf          # Machine: AVR 確認
avr-size out.elf                # text/data/bss サイズ
avr-objcopy -O ihex out.elf out.hex  # 書き込み用 HEX
```

## CI (GitHub Actions)

```yaml
- run: sudo apt-get update && sudo apt-get install -y binutils-avr
# clang は ubuntu-latest にプリインストール済み
```