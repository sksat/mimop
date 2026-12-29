# mimop

[English](README.md) | 日本語

[![CI](https://github.com/sksat/mimop/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/sksat/mimop/actions/workflows/ci.yml)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](LICENSE)

mimop はマイコンのエミュレータです。
Raspberry Pi Pico、Arduino UNO、STM32 Nucleo などに書き込むファームウェアを、そのままコマンドラインやブラウザで動かせます。
CPU だけでなく、チップの周辺回路と、ボード上の LED やボタンもエミュレートします。

- **デバッグ**：UART の出力やデバッグログ (RTT、defmt) を読み、ピンの動きを波形に記録できます。GDB と probe-rs もつなげます。
- **自動テスト**：時間は仮想なので、同じファームウェアに同じ入力を与えれば、結果は毎回完全に一致します。CI でも変わりません。
- **外部との接続**：シリアル端末からファームウェアとやり取りしたり、Ethernet のフレームを送受信したりできます。
- **未対応の機能の明示**：エミュレートしていない機能をファームウェアが使うと、実行を止めて、どの機能かを表示します。

名前は *mimic* (まねる) と *operation* (動作) を組み合わせたものです。
まだ 0.x なので、コマンドラインとライブラリの API はバージョン間で変わることがあります。

## 使ってみる

Rust 1.90 以降が必要です。

```sh
git clone https://github.com/sksat/mimop
cd mimop
cargo install --path cli --locked

# Raspberry Pi Pico 用の小さなファームウェアをビルドして動かす
rustup target add thumbv6m-none-eabi
cd examples/rp2040-rtt-hello
cargo build --release
mimop run target/thumbv6m-none-eabi/release/rp2040-rtt-hello --rtt --timeout 20000000
```

```text
Hello from mimop!
```

ブラウザ版の動かし方は [web/README.md](web/README.md) にあります。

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

GPIO、UART、SPI、I2C と、割り込みと PWM を含むタイマーは、どのボードでも使えます。
それ以外はチップによって違います。

| | RP2040 | RP2350 | ATmega328P | F103 | F411 / F446 | L476 | G071 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|
| CPU | 2× M0+ | 2× M33 | AVR | M3 | M4F | M4F | M0+ | M7 |
| ADC | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| DMA | ✅ | ✅ | · | ✅ | ✅ | ✅ | ✅ | ✅ |
| MPU | ✅ | ✅ | · | · | ✅ | ✅ | ✅ | ✅ |
| PIO | ✅ | 🟡 | · | · | · | · | · | · |
| Ethernet | · | · | · | · | · | · | · | ✅ |
| ウォッチドッグ | ✅ | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Stop と Standby | · | · | ❌ | ❌ | ❌ | 🟡 | ❌ | 🟡 |
| USB デバイス | ❌ | ❌ | · | ❌ | ❌ | ❌ | · | ❌ |

✅ 対応、🟡 一部対応、❌ 未対応、· チップにその機能がない

細かい違いと制限は [Board support](docs/boards.md) にまとめています。
FreeRTOS、Zephyr、Tock、Hubris が動くボードは [Operating systems](docs/operating-systems.md) を見てください。

## 速度

| ファームウェアの動作 | ボード | ネイティブ | ブラウザ |
|---|---|--:|--:|
| スリープを挟みながら LED を点滅 | Nucleo-F411RE, 16 MHz | 360x | 190x |
| FreeRTOS のタスクを実行 | Pico 2, 150 MHz | 680x | 370x |
| Ethernet のフレームを待つ | Nucleo-H743ZI2, 64 MHz | 31x | 15x |
| 空ループで待ちながら LED を点滅 | Arduino UNO, 16 MHz | 28x | 14x |
| PIO と DMA で WS2812 の LED を駆動 | Pico, 125 MHz | 1.5x | 0.9x |
| 1 コアで休まず計算 | Pico, 125 MHz | 2.4x | 1.1x |
| | Nucleo-H743ZI2, 64 MHz | 3.5x | 2.0x |
| 2 コアで休まず計算 | Pico, 125 MHz | 1.1x | 0.6x |
| | Pico 2, 150 MHz | 0.7x | 0.5x |
| ループで UART を監視 | Pico, 125 MHz | 0.5x | 0.3x |

1x が実機と同じ速さです。
スリープするファームウェアは、次に何かが起きる時刻まで mimop が時間を飛ばすので、実機よりずっと速く動きます。
計算し続けるファームウェアでは、設定したクロックで倍率が決まり、クロックが 2 倍なら倍率は半分になります。

[`perf/speed.mjs`](perf/speed.mjs) を使い、Ryzen 7 7840U のノート PC と Chromium 145 で測りました。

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

# シリアル端末からファームウェアとやり取りする
mimop run fw.elf --uart 0=pty:/tmp/board
```

`--timeout` はチップのクロック数で指定します。
既定の 100,000 は Pico では 1 ミリ秒に満たないので、ほとんどの場合は指定が必要です。
ELF、UF2、Intel HEX、バイナリを読み込めます (STM32 のボードは ELF だけです)。

## ドキュメント

DESIGN.md 以外は英語です。

| | |
|---|---|
| [Inspect and debug](docs/debugging.md) | トレース、波形、GDB、probe-rs、カバレッジ、プロファイル、状態の保存 |
| [Test firmware](docs/testing.md) | 結果の検査、`cargo test`、時刻を指定した入力、故障の注入、TypeScript のシナリオ |
| [Connect to the outside](docs/connecting.md) | UART、SPI と I2C のデバイス、Ethernet |
| [Operating systems](docs/operating-systems.md) | FreeRTOS、Zephyr、F Prime、Tock、Hubris |
| [Board support](docs/boards.md) | ボードごとの対応範囲と制限 |
| [Contributing](CONTRIBUTING.md) | ビルド、テスト、リポジトリ内の crate |
| [DESIGN.md](DESIGN.md) | アーキテクチャと仕様 (日本語) |

セキュリティの問題は [SECURITY.md](SECURITY.md) の手順で報告してください。

## ライセンス

[Mozilla Public License 2.0](LICENSE) です。
ほかのプロジェクトに由来するものは [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) に記載しています。
