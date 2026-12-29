# mimop

[English](README.md) | 日本語

[![CI](https://github.com/sksat/mimop/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/sksat/mimop/actions/workflows/ci.yml)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](LICENSE)

mimop はマイコンのエミュレータです。
Raspberry Pi Pico、Arduino UNO、STM32 Nucleo などのファームウェアを、変更せずにコマンドラインやブラウザで実行できます。
CPU だけでなく、チップのペリフェラルと、ボード上の LED やボタンもエミュレートします。

- **デバッグ**：UART の出力やデバッグログ (RTT、defmt) を読み、ピンの変化を波形として記録できます。GDB と probe-rs も接続できます。
- **自動テスト**：仮想時間で実行するため、ファームウェアと入力が同じなら結果は常に一致します。CI でも同じ結果になります。
- **外部との接続**：シリアル端末からの UART の入出力と、Ethernet フレームの送受信に対応しています。
- **未対応の機能の明示**：ファームウェアが未対応の機能を使うと実行を停止し、その機能の名前を表示します。

名前の由来は *mimic* + *operation* です。
現在のバージョンは 0.x です。コマンドラインとライブラリの API には、互換性のない変更が入ることがあります。

## Quick start

Rust 1.90 以降が必要です。

```sh
git clone https://github.com/sksat/mimop
cd mimop
cargo install --path cli --locked

# Raspberry Pi Pico 用のサンプルをビルドして実行する
rustup target add thumbv6m-none-eabi
cd examples/rp2040-rtt-hello
cargo build --release
mimop run target/thumbv6m-none-eabi/release/rp2040-rtt-hello --rtt --timeout 20000000
```

```text
Hello from mimop!
```

ブラウザ版の起動方法は [web/README.md](web/README.md) を参照してください。

## 対応ボード

| MCU | ボード (`--board`) |
|---|---|
| RP2040 | `pico`, `xiao-rp2040` |
| RP2350 | `pico2`, `xiao-rp2350` |
| ATmega328P | `arduino-uno` |
| STM32F103 | `blue-pill` |
| STM32F411, F446, L476 | `nucleo-f411re`, `nucleo-f446re`, `nucleo-l476rg` |
| STM32G071 | `nucleo-g071rb` |
| STM32H743, H753 | `nucleo-h743zi2`, `nucleo-h753zi` |

すべてのボードで、GPIO、UART、SPI、I2C、タイマー (割り込みと PWM を含む) に対応しています。
そのほかの機能の対応状況は次のとおりです。

| | RP2040 | RP2350 | ATmega328P | F103 | F411 / F446 | L476 | G071 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|
| CPU | 2× M0+ | 2× M33 | AVR | M3 | M4F | M4F | M0+ | M7 |
| ADC | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| DMA | ✅ | ✅ | · | ✅ | ✅ | ✅ | ✅ | ✅ |
| MPU | ✅ | ✅ | · | · | ✅ | ✅ | ✅ | ✅ |
| PIO | ✅ | 🟡 | · | · | · | · | · | · |
| Ethernet | · | · | · | · | · | · | · | ✅ |
| Watchdog | ✅ | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Stop / Standby | · | · | ❌ | ❌ | ❌ | 🟡 | ❌ | 🟡 |
| USB device | ❌ | ❌ | · | ❌ | ❌ | ❌ | · | ❌ |

✅ 対応、🟡 一部対応、❌ 未対応、· チップに非搭載

詳細と制限は [Board support](docs/boards.md) を参照してください。
FreeRTOS、Zephyr、Tock、Hubris に対応するボードは [Operating systems](docs/operating-systems.md) に記載しています。

## 実行速度

| ファームウェアの動作 | ボード | ネイティブ | ブラウザ |
|---|---|--:|--:|
| LED の点滅 (スリープで待機) | Nucleo-F411RE, 16 MHz | 360x | 190x |
| FreeRTOS のタスク実行 | Pico 2, 150 MHz | 680x | 370x |
| Ethernet フレームの受信待ち | Nucleo-H743ZI2, 64 MHz | 31x | 15x |
| LED の点滅 (busy wait で待機) | Arduino UNO, 16 MHz | 28x | 14x |
| PIO と DMA による WS2812 の駆動 | Pico, 125 MHz | 1.5x | 0.9x |
| 1 コアでの連続計算 | Pico, 125 MHz | 2.4x | 1.1x |
| | Nucleo-H743ZI2, 64 MHz | 3.5x | 2.0x |
| 2 コアでの連続計算 | Pico, 125 MHz | 1.1x | 0.6x |
| | Pico 2, 150 MHz | 0.7x | 0.5x |
| UART のポーリング | Pico, 125 MHz | 0.5x | 0.3x |

1x は実機と同じ実行速度を表します。
スリープ中は次のイベントまで仮想時間を進めるため、待ち時間の長いファームウェアほど倍率が高くなります。
計算を続けるファームウェアの倍率は、設定したクロック周波数に反比例します。

測定には [`perf/speed.mjs`](perf/speed.mjs) を使用しました。環境は Ryzen 7 7840U のノート PC、ブラウザは Chromium 145 です。

## よく使うコマンド

```sh
# Pico (125 MHz) の仮想時間で 1 秒分の UART 出力を表示する
mimop run fw.elf --board pico --timeout 125000000

# "ready" が出力されなければ失敗にする
mimop check fw.elf --board pico --timeout 125000000 --expect-uart-contains ready

# ピンと UART 0 を波形に記録する
mimop run fw.elf --vcd out.vcd --vcd-signals 'gpio25,uart0.*' --timeout 12500000

# GDB の接続を待つ
mimop run fw.elf --gdb 1234 --timeout 12500000000

# UART をシリアル端末に接続する
mimop run fw.elf --uart 0=pty:/tmp/board
```

`--timeout` の単位はチップのクロック数です。
既定値は 100,000 で、Pico では 1 ミリ秒未満にあたるため、通常は指定が必要です。
対応するファイル形式は ELF、UF2、Intel HEX、バイナリです (STM32 のボードは ELF のみ)。

## ドキュメント

DESIGN.md を除き、英語で書かれています。

| | |
|---|---|
| [Inspect and debug](docs/debugging.md) | トレース、波形、GDB、probe-rs、カバレッジ、プロファイル、状態の保存 |
| [Test firmware](docs/testing.md) | assertion、`cargo test`、時刻を指定した入力、fault injection、TypeScript のシナリオ |
| [Connect to the outside](docs/connecting.md) | UART、SPI と I2C の device、Ethernet |
| [Operating systems](docs/operating-systems.md) | FreeRTOS、Zephyr、F Prime、Tock、Hubris |
| [Board support](docs/boards.md) | ボードごとの対応範囲と制限 |
| [Contributing](CONTRIBUTING.md) | ビルド、テスト、リポジトリ内の crate |
| [DESIGN.md](DESIGN.md) | アーキテクチャと仕様 (日本語) |

セキュリティ上の問題の報告方法は [SECURITY.md](SECURITY.md) を参照してください。

## ライセンス

[Mozilla Public License 2.0](LICENSE) です。
ほかのプロジェクトに由来するコードとデータは [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) に記載しています。
