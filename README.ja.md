<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/mimop-readme-dark.svg">
    <img src="assets/logo/mimop-readme-light.svg" alt="mimop" width="327">
  </picture>
</h1>

[![CI](https://github.com/sksat/mimop/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/sksat/mimop/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/mimop-cli.svg)](https://crates.io/crates/mimop-cli)
[![docs.rs](https://img.shields.io/docsrs/mimop)](https://docs.rs/mimop)
[![Browser: mimop.dev](https://img.shields.io/badge/browser-mimop.dev-blue.svg)](https://mimop.dev)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](LICENSE)

[English](README.md) | 日本語

mimop (*mimic* + *operation*) は、Raspberry Pi Pico、Arduino UNO、STM32 Nucleo などのファームウェアを、コマンドラインやブラウザで実行できるマイコンエミュレータです。
CPU だけでなく、チップのペリフェラルと、ボード上の LED やボタンもエミュレートします。

![ディスプレイとジョイスティックをつないだ Pico でゲームを遊んだ後、ボードを Nucleo に切り替え、Zephyr のシェルにコマンドを入力する様子](assets/demo/overview.gif)

- **デバッグ**：UART の出力やデバッグログ (RTT、defmt) を読み、ピンの変化を波形として記録できます。GDB と probe-rs も接続できます。
- **自動テスト**：仮想時間で実行するため、ファームウェアと入力が同じなら結果は常に一致します。CI でも同じ結果になります。
- **外部との接続**：シリアル端末からの UART の入出力と、Ethernet フレームの送受信に対応しています。
- **未対応の機能の明示**：ファームウェアが未対応の機能を使うと実行を停止し、その機能の名前を表示します。

現在のバージョンは 0.x です。コマンドラインとライブラリの API には、互換性のない変更が入ることがあります。

## Quick start

コマンド `mimop` をインストールします。Rust 1.101 以降が必要です。

```sh
cargo install mimop-cli
```

Linux、macOS (Apple silicon)、Windows にはビルド済みのバイナリもあります。`cargo binstall mimop-cli` を使うか、[Releases](https://github.com/sksat/mimop/releases) からダウンロードします。

次に、Raspberry Pi Pico 用の小さなファームウェアをビルドして実行します。

```sh
git clone https://github.com/sksat/mimop
cd mimop/examples/rp2040-rtt-hello
rustup target add thumbv6m-none-eabi
cargo build --release
mimop run target/thumbv6m-none-eabi/release/rp2040-rtt-hello --rtt --timeout 200ms
```

```text
Hello from mimop!
```

インストールせずに使う場合は <https://mimop.dev> を開きます。詳細は[ブラウザクライアント](#ブラウザクライアント)を参照してください。

## 対応ボード

| ボード | `--board` | MCU |
|---|---|---|
| Arduino UNO | `arduino-uno` | ATmega328P |
| Raspberry Pi Pico | `pico` | RP2040 |
| Raspberry Pi Pico 2 | `pico2` | RP2350 |
| Seeed Studio XIAO RP2040 | `xiao-rp2040` | RP2040 |
| Seeed Studio XIAO RP2350 | `xiao-rp2350` | RP2350 |
| Seeed Studio XIAO CH32X035 | `xiao-ch32x035` | CH32X035 |
| Seeed Studio XIAO nRF52840 | `xiao-nrf52840` | nRF52840 |
| ST Nucleo-G071RB | `nucleo-g071rb` | STM32G071 |
| Blue Pill | `blue-pill` | STM32F103 |
| ST Nucleo-F411RE | `nucleo-f411re` | STM32F411 |
| ST Nucleo-F446RE | `nucleo-f446re` | STM32F446 |
| ST Nucleo-L476RG | `nucleo-l476rg` | STM32L476 |
| ST Nucleo-H743ZI2 | `nucleo-h743zi2` | STM32H743 |
| ST Nucleo-H753ZI | `nucleo-h753zi` | STM32H753 |
| Nordic nRF52840 DK | `nrf52840-dk` | nRF52840 |

ピン配置、LED、ボタン、シリアルポートなどの詳細は[対応ボード](docs/boards.md)を参照してください。
Rust で定義したボードに [TOML で外観を指定](docs/boards.md#run-firmware-on-your-own-board)できます。省略するとポートごとに端子を描画します。

## MCU ごとの対応機能

<!-- support:begin matrix -->
| | ATmega328P | RP2040 | RP2350 | STM32 G071 | STM32 F103 | STM32 F411 / F446 | STM32 L476 | STM32 H743 / H753 | CH32X035 | nRF52840 |
|---|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|
| CPU | AVR | 2× Cortex-M0+ | 2× Cortex-M33<br>2× Hazard3 [🟡](docs/mcu.md#rp2350-risc-v) | Cortex-M0+ | Cortex-M3 | Cortex-M4F | Cortex-M4F | Cortex-M7 | QingKe V4C | Cortex-M4F |
| Instruction set | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| DSP instructions | · | · | ✅ | · | · | ✅ | ✅ | ✅ | · | ✅ |
| FPU | · | · | ✅ | · | · | ✅ | ✅ | ✅ | · | ✅ |
| Cycle counter (DWT) | · | · | ✅ | · | ✅ | ✅ | ✅ | ✅ | · | ✅ |
| MPU | · | ✅ | ✅ | ✅ | · | ✅ | ✅ | ✅ | · | ✅ |
| TrustZone | · | · | [🟡](docs/mcu.md#security-on-the-rp2350) | · | · | · | · | · | · | · |
| GPIO | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| UART | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| [SPI](docs/connecting.md#spi-and-i2c-components) | ✅ | ✅ | ✅ | [🟡](docs/mcu.md#serial-interfaces) | [🟡](docs/mcu.md#serial-interfaces) | [🟡](docs/mcu.md#serial-interfaces) | [🟡](docs/mcu.md#serial-interfaces) | [🟡](docs/mcu.md#serial-interfaces) | ✅ | ✅ |
| I2S | · | · | · | [❌](docs/mcu.md#serial-interfaces) | · | [❌](docs/mcu.md#serial-interfaces) | · | [❌](docs/mcu.md#serial-interfaces) | · | ✅ |
| [I2C](docs/connecting.md#spi-and-i2c-components) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Timer / PWM | ✅ | ✅ | ✅ | [🟡](docs/mcu.md#timers-and-watchdogs) | ✅ | [🟡](docs/mcu.md#timers-and-watchdogs) | [🟡](docs/mcu.md#timers-and-watchdogs) | [🟡](docs/mcu.md#timers-and-watchdogs) | ✅ | ✅ |
| ADC | ✅ | ✅ | ✅ | [🟡](docs/mcu.md#adc-and-dac) | [🟡](docs/mcu.md#adc-and-dac) | [🟡](docs/mcu.md#adc-and-dac) | [🟡](docs/mcu.md#adc-and-dac) | [🟡](docs/mcu.md#adc-and-dac) | ✅ | ✅ |
| DAC | · | · | · | [❌](docs/mcu.md#adc-and-dac) | · | [· / ❌](docs/mcu.md#adc-and-dac) | [❌](docs/mcu.md#adc-and-dac) | [🟡](docs/mcu.md#adc-and-dac) | · | · |
| コンパレータ、オペアンプ | ✅ | · | · | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | · | · | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | ✅ | ✅ |
| RAMECC | · | · | · | · | · | · | · | [🟡](docs/mcu.md#dma-memory-and-other-peripherals) | · | · |
| RTC | · | ✅ | · | [🟡](docs/mcu.md#dma-memory-and-other-peripherals) | [🟡](docs/mcu.md#dma-memory-and-other-peripherals) | [🟡](docs/mcu.md#dma-memory-and-other-peripherals) | [🟡](docs/mcu.md#dma-memory-and-other-peripherals) | [🟡](docs/mcu.md#dma-memory-and-other-peripherals) | · | · |
| RTC backup registers | · | · | · | ✅ | ✅ | ✅ | ✅ | ✅ | · | · |
| CRC unit | · | · | · | ✅ | ✅ | ✅ | ✅ | ✅ | · | · |
| DMA | · | ✅ | ✅ | [🟡](docs/mcu.md#dma-memory-and-other-peripherals) | ✅ | [🟡](docs/mcu.md#dma-memory-and-other-peripherals) | ✅ | [🟡](docs/mcu.md#dma-memory-and-other-peripherals) | ✅ | [🟡](docs/mcu.md#nrf52840) |
| PIO | · | ✅ | ✅ | · | · | · | · | · | ✅ | · |
| Ethernet | · | · | · | · | · | · | · | [🟡](docs/mcu.md#serial-interfaces) | · | · |
| CAN | · | · | · | · | [❌](docs/mcu.md#serial-interfaces) | [· / ❌](docs/mcu.md#serial-interfaces) | [❌](docs/mcu.md#serial-interfaces) | [❌](docs/mcu.md#serial-interfaces) | · | · |
| 外部メモリ (QUADSPI、FMC) | · | · | · | · | · | [· / ❌](docs/mcu.md#dma-memory-and-other-peripherals) | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | [🟡](docs/mcu.md#dma-memory-and-other-peripherals) | · | [🟡](docs/mcu.md#nrf52840) |
| SDIO / SDMMC | · | · | · | · | · | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | · | · |
| カメラとディスプレイ (DCMI、LTDC、LCD) | · | · | · | · | · | [· / ❌](docs/mcu.md#dma-memory-and-other-peripherals) | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | · | · |
| Radio (BLE, BLE Coded, Nordic, IEEE 802.15.4) | · | · | · | · | · | · | · | · | · | [🟡](docs/mcu.md#nrf52840) |
| Flash controller | ✅ | ✅ | ✅ | [🟡](docs/mcu.md#flash-on-the-stm32) | [🟡](docs/mcu.md#flash-on-the-stm32) | [🟡](docs/mcu.md#flash-on-the-stm32) | [🟡](docs/mcu.md#flash-on-the-stm32) | [🟡](docs/mcu.md#flash-on-the-stm32) | ✅ | ✅ |
| Watchdog | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Deep sleep | ✅ | [🟡](docs/mcu.md#deep-sleep-on-the-rp2040-and-rp2350) | [🟡](docs/mcu.md#deep-sleep-on-the-rp2040-and-rp2350) | [🟡](docs/mcu.md#sleep-modes) | [🟡](docs/mcu.md#sleep-modes) | [🟡](docs/mcu.md#sleep-modes) | [🟡](docs/mcu.md#sleep-modes) | [🟡](docs/mcu.md#sleep-modes) | ✅ | ✅ |
| USB device | · | [🟡](docs/mcu.md#usb-device) | [🟡](docs/mcu.md#usb-device) | · | [🟡](docs/mcu.md#serial-interfaces) | [🟡](docs/mcu.md#serial-interfaces) | [🟡](docs/mcu.md#serial-interfaces) | [🟡](docs/mcu.md#serial-interfaces) | ✅ | ✅ |
| USB host | · | [❌](docs/mcu.md#other-peripherals) | [❌](docs/mcu.md#other-peripherals) | · | · | [❌](docs/mcu.md#serial-interfaces) | [❌](docs/mcu.md#serial-interfaces) | [❌](docs/mcu.md#serial-interfaces) | [🟡](docs/mcu.md#ch32x035) | · |
| USB PD | · | · | · | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | · | · | · | · | ✅ | · |
| GDB | ✅ | ✅ | [🟡](docs/mcu.md#other-peripherals) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| probe-rs | · | ✅ | [🟡](docs/mcu.md#rp2350-risc-v) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | [🟡](docs/mcu.md#nrf52840) |
| トレース (ITM、ETM) | · | · | [🟡](docs/mcu.md#other-peripherals) | · | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | · | [🟡](docs/mcu.md#nrf52840) |
| Chip revision selection | ✅ | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | · | ❌ |
| Errata | ✅ | 🟡 | 🟡 | ❌ | ❌ | ❌ | ❌ | ❌ | · | ❌ |
| その他の機能 | ✅ | [🟡](docs/mcu.md#cores-and-boot) | [🟡](docs/mcu.md#cores-and-boot) | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | [❌](docs/mcu.md#dma-memory-and-other-peripherals) | [🟡](docs/mcu.md#dma-memory-and-other-peripherals) | ✅ | [🟡](docs/mcu.md#nrf52840) |
<!-- support:end -->

CH32X035 の PIO 行は [PIOC](docs/mcu.md#ch32x035) を示します。

STM32 のブレーク入力と USB フレーム信号の接続、未対応の経路は
[タイマごとの対応状況](docs/mcu.md#timer-gaps-by-instance)にまとめています。

RP2040 と RP2350 では [`--xip-cache-exact`](docs/mcu.md#flash-controller-and-xip) でフラッシュ転送時間とキャッシュカウンタを有効にできます。

✅ 対応、🟡 一部対応、❌ 未対応、· 非搭載

最後の行は、boot ROM、セキュリティ、電源の監視など、表に個別の行がない機能をまとめたものです。

probe-rs 自体が AVR に対応していないため、Arduino UNO では avr-gdb を使います。データメモリには `watch`、`rwatch`、`awatch` を設定できます。MCU ごとのコマンドは[デバッグ手順](docs/debugging.md)にあります。

Deep sleep は、クロックや電源を止める省電力モードです (STM32 の Stop や Standby、RP2040 と RP2350 の SLEEP や DORMANT など)。

MCU ごとの制限の詳細は [MCU support](docs/mcu.md) を参照してください。

### Chip revision と errata

`mimop errata --board pico2` でボードが対応する revision と package を確認できます。

| MCU | `--revision` | 既定 |
|---|---|---|
| ATmega328P | `a`, `b`, `d` | D (PDIP28) |
| RP2040 | `b0`, `b1`, `b2` | B2 |
| RP2350 | `a2`, `a3`, `a4` | A4 |

[再現する errata と対象 revision](docs/mcu.md#modelled-errata)

| MCU | 対応する errata |
|---|---|
| ATmega328P | OSC32K, TWI-SETUP, ACME-MUX |
| RP2040 | E1, E2, E5–E7, E10, E15 |
| RP2350 | E1–E3, E5–E9, E13, E17, E19, E22, E28, E29, E31 |

`mimop errata` は、そのチップの errata をすべて表示し、再現していない点も示します。`--errata` で再現済みの項目を個別に有効または無効にできます。`needs --boot rom-flash` の項目は ROM に依存するため変更できません。

```sh
mimop errata --board pico2
mimop run fw.elf --board pico2 --revision a2 --errata RP2350-E2=off
```

## 実用的なアプリケーションの実行

動作確認済み OS・フレームワーク：

| `--board` | Embassy | FreeRTOS | Zephyr 4.5 | Tock 2.3 | F Prime (Zephyr) | Hubris | C2A |
|---|:-:|:-:|:-:|:-:|:-:|:-:|:-:|
| `pico` | ✅ | ✅ | ✅ | ✅ | ✅ | ❔ | ❔ |
| `xiao-rp2040` | ❔ | ❔ | ✅ | ❔ | ❔ | ❔ | ❔ |
| `pico2` | ✅ | ✅ | ✅ | ✅ | ✅ | ❔ | ❔ |
| `xiao-rp2350` | ❔ | ❔ | ✅ | ❔ | ❔ | ❔ | ❔ |
| `blue-pill` | ✅ | ✅ | ✅ | ❔ | ❔ | ❔ | ❔ |
| `nucleo-g071rb` | ✅ | ✅ | ✅ | ❔ | ❔ | ❔ | ❔ |
| `nucleo-f411re` | ✅ | ✅ | ✅ | ❔ | ❔ | ❔ | ❔ |
| `nucleo-f446re` | ✅ | ✅ | ✅ | ✅ | ❔ | ❔ | ❔ |
| `nucleo-l476rg` | ✅ | ✅ | ✅ | ❔ | ❔ | ❔ | ❔ |
| `nucleo-h743zi2` | ✅ | ✅ | ✅ | ❔ | ✅ | ✅ | ❔ |
| `nucleo-h753zi` | ✅ | ❔ | ✅ | ❔ | ❔ | ✅ | ✅ |
| `xiao-ch32x035` | ✅ | ❔ | ❔ | ❔ | ❔ | ❔ | ❔ |
| `nrf52840-dk` | ✅ | ❔ | ❔ | ❔ | ❔ | ❔ | ❔ |
| `xiao-nrf52840` | ✅ | ❔ | ❔ | ❔ | ❔ | ❔ | ❔ |

✅ 動作確認済み、❔ 未確認

Pico では [pico-boot](https://github.com/sksat/pico-boot) による USB CDC 経由のファームウェア更新と、
A/B スロットの試行起動、確定、watchdog による切り戻しを確認しています。

Pico の Tock は、コンソールを USB から UART0 に変更して確認しています。

エミュレータ上の NUCLEO-H753ZI で動作する [C2A](https://github.com/arkedge/c2a-core) (人工衛星のフライトソフトウェアのフレームワーク) に、C2A DevTools からコマンドを送る様子。C2A が受信数 (`CMD: GS`) を数え、テレメトリーを返す：

![C2A DevTools と mimop の画面。コマンドを 2 つ送ると端末に表示された C2A の受信数が増え、DevTools にテレメトリーの値が表示される](assets/demo/c2a.gif)

エミュレータ上の Pico 2 で動作する F Prime に、地上局ソフトウェア (F Prime GDS) からコマンドを送る様子。右の mimop の画面には、UART を流れるバイト列が表示される：

![F Prime GDS と mimop の画面。送信したコマンドが端末に表示され、GDS にはイベントとテレメトリーの値が表示される](assets/demo/fprime.gif)

Zephyr、F Prime、C2A、Hubris のアプリケーションをビルドして実行する手順は [Running real-world applications](docs/running-applications.md) を参照してください。

## 実行速度

| ボード | ファームウェアの動作 | ネイティブ | ブラウザ |
|---|---|--:|--:|
| Arduino UNO (16 MHz) | LED の点滅 (busy wait で待機) | 29x | 15x |
| Pico (125 MHz) | Zephyr shell の入力待ち | 100x | 76x |
| | Zephyr のサンプル (dining philosophers) | 5.2x | 3.4x |
| | PIO と DMA による WS2812 の駆動 | 1.5x | 1.2x |
| | 2 コアでの連続計算 | 1.1x | 0.7x |
| | UART のポーリング | 0.5x | 0.3x |
| Pico 2 (150 MHz) | FreeRTOS のタスク実行 (CPU 使用率 10%) | 13x | 10x |
| | 2 コアでの連続計算 | 0.7x | 0.6x |
| Nucleo-F411RE (16 MHz) | LED の点滅 (スリープで待機) | 370x | 220x |
| Nucleo-H743ZI2 (64 MHz) | Ethernet フレームの受信待ち | 49x | 25x |
| | 1 コアでの連続計算 | 3.4x | 2.4x |
| Nucleo-H753ZI (400 MHz) | C2A の飛行ソフトウェアの実行 | 17x | 5.8x |

1x がリアルタイムです。
スリープ中は次のイベントまで仮想時間を進めるため、待ち時間の長いファームウェアほど倍率が高くなります。
計算を続けるファームウェアの倍率は、設定したクロック周波数に反比例します。

測定には [`perf/speed.mjs`](perf/speed.mjs) を使用しました。環境は Ryzen 7 7840U のノート PC、ブラウザは Chromium 145 です。

## ブラウザクライアント

<https://mimop.dev> のブラウザクライアントでは、ボードのボタンやピン、外付け部品を操作しながらファームウェアを実行し、端末の出力、レジスタ、メモリを確認できます。
対応ボードは CLI と同じです。
エミュレータは WebAssembly としてページ内で動作し、開いたファームウェアを外部に送信しません。

![ディスプレイとジョイスティックを配線した Pico で、メニューからゲームを選んで遊ぶ様子](assets/demo/browser.gif)

- **プロジェクト**：**Project → Sample projects** からゲーム機などのサンプルを選べます。
- **ファームウェア**：手元の ELF を開くか、サンプルを選びます。サンプルには Embassy、FreeRTOS、文字を入力して操作できる Zephyr のシェルなどがあります。
- **ボード**：LED の状態を表示します。ボタンやピンをクリックするとレベルが変わり、ADC の入力電圧はスライダーで設定できます。
- **外付け部品**：ディスプレイ、ボタン、ジョイスティック、メモリなどをピンに配線できます。使用できる部品は MCU によって異なります ([詳細](docs/connecting.md#spi-and-i2c-components))。
- **USB シリアル**：[対応ボード](docs/connecting.md#usb-serial-port)では、USB コネクタをクリックして仮想のケーブルを接続し、ファームウェアのシリアルポートを端末から操作できます。
- **Ethernet**：Ethernet を搭載したボードでは、コネクタをクリックしてケーブルを抜き差しし、フレームを pcap で保存できます。
- **シナリオ**：手動で行った入力をシナリオに変換し、CLI でも実行できます。
- **共有**：ボード、ファームウェア、シナリオ、一時停止した時点の状態を 1 つのリンクに含められます。手元の ELF は、リンクに収まる大きさのものに限ります。

GDB、probe-rs、波形ファイルは CLI でのみ使用できます。

`mimop serve` を使用すると、同じ画面のまま、エミュレータをネイティブで動作させられます。ページ内での実行より高速です。

```sh
mimop serve fw.elf --board pico
```

画面の使い方、`mimop serve`、`mimop run` の様子をブラウザで見る方法は [Browser client](docs/browser.md) を参照してください。

## CLI usage

```sh
# Pico (125 MHz) の仮想時間で 1 秒分の UART 出力を表示する
mimop run fw.elf --board pico --timeout 1s

# ピンと UART 0 を波形に記録する
mimop run fw.elf --vcd out.vcd --vcd-signals 'gpio25,uart0.*' --timeout 100ms

# UART をシリアル端末に接続する
mimop run fw.elf --uart 0=pty:/tmp/board

# 実行中のボードをブラウザで表示、操作する
mimop run fw.elf --board pico --web
```

`--timeout` は実行を終了する時刻です。次のどちらかの形で指定します。

| 指定 | 例 |
|---|---|
| 起動してからの仮想時間 | `200ms`、`1.5s` |
| 起動時からの通算クロック数 | `100000tick` |

既定値は `100000tick` です。Pico では 1 ミリ秒未満にあたるため、通常は指定が必要です。
対応するファイル形式は ELF、UF2、Intel HEX、バイナリです (STM32 のボードは ELF のみ)。

シリアル端末から Zephyr のシェルを操作：

![picocom でエミュレータの UART に接続し、Zephyr のシェルでコマンドを実行する](assets/demo/zephyr-shell.gif)

## デバッガの接続

`--gdb` で GDB の接続を待ちます。

```sh
mimop run fw.elf --gdb 1234

# 別の端末で実行
gdb-multiarch fw.elf -ex 'target remote :1234'
```

`--probe-port` で probe-rs の接続を待ちます。`probe-rs run` を実行すると、エミュレータ上の
ボードのフラッシュに書き込み、ファームウェアを実行して defmt のログを表示します。

```sh
mimop run fw.elf --board nucleo-h743zi2 --probe-port 2345

# 別の端末で実行
probe-rs run --probe 20b7:9db1:tcp:127.0.0.1:2345 --chip STM32H743ZITx fw.elf
```

![probe-rs がエミュレータ上のボードを消去して書き込み、ファームウェアの defmt のログを表示する](assets/demo/probe-rs.gif)

各ボードのチップ名、watchpoint、humility、カバレッジ、プロファイルは [Inspect and debug](docs/debugging.md) を参照してください。

## 状態の保存と復元

フラッシュ、RAM、ペリフェラルを含むボード全体の状態を保存し、後でその時点から再開できます。
起動に時間がかかるファームウェアも、起動直後の状態を保存しておけば、毎回そこから実行できます。

```sh
mimop run fw.elf --timeout 2s --save-state booted.state
mimop run --load-state booted.state --timeout 200ms
```

同じ状態から再開すると、必ず同じ動作になります。不具合が起きる直前の状態を保存しておけば、何度でも再現できます。
ブラウザクライアントでは、Share から状態を保存し、Firmware から開けます。リンクに含めて共有することもできます。
詳細は [Save and restore](docs/debugging.md#save-and-restore) を参照してください。

## シナリオ

TypeScript でテストのシナリオを記述できます。
UART の出力やピンの変化を待って次の入力を与え、結果を自動で検査します。
次の例は、UART に `ready` が出力されてからボタン (GPIO2) を押し、100 ms 以内に LED (GPIO25) が点灯して `pressed` が出力されることを検査します。

```ts
import type { Scenario } from "mimop-scenario";

export default async function (s: Scenario<"pico">) {
  await s.wait(s.uart(0).line("ready"), { within: "1s" });
  s.gpio(2).set(true);
  await s.wait(s.gpio(25).rise(), { within: "100ms" });
  await s.wait(s.uart(0).line("pressed"), { within: "100ms" });
}
```

```sh
mimop run fw.elf --scenario press.ts
```

条件が満たされないと終了コードが 1 になり、時刻、待っていた条件、直前の UART 出力とピンの変化を表示します。

意図的に障害を起こし、ファームウェアのエラー処理を確認することもできます (fault injection)。

```ts
s.fault.uartRxError(0, "A", "framing");  // UART の受信エラー
s.fault.sramXor(0x20000100, 0x04);       // RAM のビット反転
s.fault.dmaBusError(0, "read");          // 転送中の DMA チャネルのバスエラー
s.fault.watchdogReset();                 // watchdog によるリセット
```

使用できる障害の種類はボードによって異なります。`mimop faults --board pico` で一覧を表示します。
[fault_watchdog.ts](examples/scenarios/fault_watchdog.ts) は、Pico を watchdog でリセットし、ファームウェアが復帰することを確かめる例です。

書き方は [Test firmware](docs/testing.md#scenarios)、例は [examples/scenarios](examples/scenarios) を参照してください。
[ブラウザクライアント](#ブラウザクライアント) でも同じファイルを編集、実行できます。

## 波形の記録と表示

`--vcd` を指定すると、ピンや UART の信号を GTKWave や PulseView で開ける形式で記録します。
上のシナリオの波形：

```sh
mimop run fw.elf --scenario press.ts --vcd out.vcd --vcd-signals 'gpio2,gpio25,uart0.*'
gtkwave out.vcd
```

![GTKWave の画面。UART の 1 行目のあとに gpio2 と gpio25 が立ち上がり、2 行目が続く](assets/demo/waveform.png)

`uart0_tx` の `ready` が約 0.5 ms で終わるとボタン (`gpio2`) が押され、LED (`gpio25`) が点灯し、`pressed` が続きます。

## Rust ライブラリとしての利用

`mimop` と、使うボードの crate を依存関係に追加します。Raspberry Pi Pico の場合は次のとおりです。

```sh
cargo add mimop mimop-pico
```

テストに組み込む例を示します。

```rust
use mimop::{Emulator, scenario::uart};
use std::time::Duration;

let mut emu = Emulator::new(mimop_pico::Pico::new)?;
emu.load_firmware(&std::fs::read("fw.elf")?)?;
emu.run(|s| async move {
    s.wait(uart(0).line("ready")).within(Duration::from_millis(10)).await?;
    s.gpio(2)?.set(true)?;
    s.wait(uart(0).line("pressed")).within(Duration::from_millis(10)).await?;
    Ok(())
})?;
assert_eq!(emu.led_on(), Some(true));
```

`Cargo.toml` の設定とほかのメソッドは [Test from Rust](docs/testing.md#test-from-rust) を参照してください。
[Rust で記述した SPI / I2C 部品](docs/connecting.md#components-written-in-rust) も接続できます。

## プロジェクト

ファームウェア、ボード、配線した部品、シナリオを 1 つのディレクトリにまとめて、プロジェクトとして実行できます。
内容は `mimop.toml` に記述します。

```toml
format_version = 1
name = "Press a button on GP2"

[[boards]]
id = "main"
type = "pico"
firmware = "fw.elf"

[[components]]
id = "switch"
type = "button"
name = "Press"
active = "high"
pins = { pin = "GP2" }

[scenario]
file = "press.ts"
```

```sh
mimop run my-project
```

ブラウザクライアントでも、プロジェクトを保存し、開くことができます。
記述できる項目は [Projects](docs/projects.md) を参照してください。

## ドキュメント

[mimop.dev/docs](https://mimop.dev/docs/ja/) では検索もできます。

| | |
|---|---|
| [Browser client](docs/browser.md) | 画面の使い方、`mimop serve`、共有 |
| [Inspect and debug](docs/debugging.md) | トレース、GDB、probe-rs、カバレッジ、プロファイル、状態の保存、boot ROM |
| [Test firmware](docs/testing.md) | assertion、`cargo test`、Rust のプログラム、時刻を指定した入力、fault injection、TypeScript のシナリオ |
| [Connect to the outside](docs/connecting.md) | UART、外付け部品、I2C ターゲット、USB シリアル、Ethernet |
| [AI coding agents](docs/agents.md) | `AGENTS.md` に書く文面、目的ごとのコマンド、Markdown 版の文書 |
| [Projects](docs/projects.md) | `mimop.toml` に記述できる項目 |
| [Running real-world applications](docs/running-applications.md) | Zephyr、F Prime と地上局ソフトウェア、C2A、Hubris とデバッガ |
| [Boards](docs/boards.md) | ピン配置、LED、ボタン、シリアルポート |
| [MCU support](docs/mcu.md) | MCU とペリフェラルごとの制限 |
| [Contributing](CONTRIBUTING.md) | 開発方針、開発環境、CI と同じ検査の実行方法、pull request の出し方 |
| [DESIGN.md](DESIGN.md) | アーキテクチャと仕様 |
| [@sksat/mimop-component-view](https://www.npmjs.com/package/@sksat/mimop-component-view) | ボードと部品を描画する React コンポーネント |

脆弱性の報告方法は [SECURITY.md](SECURITY.md) を参照してください。

## ライセンス

[Mozilla Public License 2.0](LICENSE) です。
サードパーティのライセンスは [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) を参照してください。
ビルド済みのバイナリに含まれるソフトウェアのライセンスは、`mimop --license-notice` で表示できます。
