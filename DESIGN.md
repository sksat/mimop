# essiun: マルチアーキテクチャ マイコンエミュレータ Design Doc

*ブラウザベースのマイコンエミュレータ (RP2040, AVR/ATmega328P)、簡易回路 UI、実機連携、テスト戦略の設計*

## 1. 背景と問題設定

本プロジェクトの目的は、RP2040 を対象としたブラウザベースのエミュレーション環境を構築し、簡易的な回路 CAD ライクな UI、波形観測、ファームウェア実行、将来的な実機連携とデバッグまで一貫して扱える開発環境を実現することである。初期は Raspberry Pi Pico を対象とし、他の RP2040 ボードや将来的には他の SoC への拡張も視野に入れる。

RP2040 向けのエミュレーション環境に求められる再現度は、簡単なロジック確認から、CPU・ペリフェラル・PIO を含む SoC 全体の模擬、実機デバッグとの接続まで幅広い。本件ではエミュレーションの fidelity にグラデーションを持たせ、これらを一つの環境でカバーすることを目指す。

また、実装は Coding AI Agent 前提で進めたい。そのため、実装そのものよりも先に、仕様を固定し、実装の正しさを継続的に検証できるテスト基盤を整備する必要がある。

## 2. 目標と非目標

### 2.1 目標

- ブラウザから利用できる RP2040 エミュレーション環境を提供する。
- 初期は Raspberry Pi Pico を優先しつつ、Seeeduino XIAO RP2040 など他の RP2040 ボードにも対応できる構造にする。
- 将来的に RP2040 以外の SoC への拡張も視野に入れ、SoC 層とボード層を分離する。
- GPIO を自由に接続できる簡易回路 UI を持ち、ユーザーが外部デバイスを追加できるようにする。
- 性能と再現度を段階的に切り替えられる設計にし、通常動作とデバッグ観測の両方を成立させる。
- エミュレータに対して GDB/LLDB や probe-rs からデバッグ接続できるようにする。DebugTarget 内部 API を中心に、GDB RSP と probe-rs の双方をサポートする。
- AI Agent と TDD に相性のよい、仕様駆動のテスト基盤を先に整備する。

### 2.2 非目標

- 初期段階で、すべての RP2040 ペリフェラルとすべての未定義挙動を完全再現すること。
- 初期段階で、汎用的なフル回路シミュレータ UI を完全に実装すること。
- 初期段階で、GDB や probe-rs との連携をブラウザ内で完結させること。まずは CLI 経由で連携する。
- 初期段階で、ロジアナや波形表示を常時フル fidelity で有効にすること。

## 3. なぜこの構成にするのか

### 3.1 自前実装で実行モデルを制御する理由

RP2040 で性能ボトルネックになりやすいのは「回路規模」よりも「時間軸上のイベント密度」である。特に PWM、UART、PIO、頻繁な GPIO トグル、観測系のトレースは、部品数が少なくても大量の時刻付きイベントを生みやすい。

したがって、本件では「部品を減らす」よりも「実行モデルを制御し、イベント処理と観測を分離する」ことの方が重要である。また、Pico ボードとしての固定配線をビルド時に確定し、外部回路だけを動的に扱うことで、柔軟性を保ちつつ hot path の分岐を減らせる。

### 3.2 WebAssembly を使う理由

エミュレータ本体は WebAssembly ビルドを前提とする。理由は、CPU エミュレーション、メモリアクセス、イベントキュー走査など、細かい計算を大量に繰り返す処理をブラウザ上で比較的安定して高速化しやすいからである。

ただし、WebAssembly を使うからといって最初からゲスト命令の JIT to WebAssembly を採用する必要はない。初期フェーズでは「エミュレータ本体を WebAssembly 化したインタプリタ」で十分であり、JIT は将来の最適化フェーズとして扱う。

特に JS と WebAssembly の境界を頻繁にまたぐ設計は不利であるため、UI 更新や観測系はバッファリングし、命令実行ループや通常メモリアクセスはできるだけ WebAssembly 側に閉じ込める。

### 3.3 実装言語: Rust

実装言語は Rust を採用する。理由は以下の通りである。

- wasm-pack / wasm-bindgen により、WebAssembly ターゲットへのビルドが安定している。
- 型システムと所有権モデルにより、エミュレータの状態管理でのバグを早期に検出しやすい。
- proptest による Property Based Test が成熟しており、TDD ファーストの方針と相性がよい。
- embedded-hal / probe-rs など、組み込みエコシステムとの親和性が高い。

## 4. 全体アーキテクチャ

### 4.1 システム全体のレイヤ

- Frontend UI layer: ブラウザ上の回路 UI、波形表示、状態表示、設定管理。
- Emulation core: WebAssembly で動く SoC エミュレータ本体。RP2040 と ATmega328P (AVR) をサポートし、BoardSystem trait で統一的にアクセスする。
- Board profile layer: Pico、Seeeduino XIAO RP2040 など、固定配線と固定デバイスを定義する静的ボードプロファイル。ボードプロファイルを差し替えることで複数のボードに対応する。
- External circuit layer: ユーザーが UI で接続する GPIO 周辺デバイス群。
- Debug/logging backend: エミュレータに対するデバッグ・ログ接続層。GDB RSP server（GDB/LLDB/VSCode 接続）、direct RTT/defmt decode（ブラウザ内ログ表示）、probe-rs エコシステム接続（BMP remote / Plugin）を提供する。§9 参照。
- Hardware backend (将来): 実機を使う場合のバックエンド。別フェーズとして将来検討。
- CLI tool: ファームウェア（ELF / raw バイナリ / UF2）の実行・トレース・テスト自動化を行うコマンドラインツール。テスト補助および CI 連携に使用する。

### 4.2 JS-WebAssembly 境界の同期プロトコル

エミュレーションコア (WebAssembly) と UI (JS) の間のデータフローは、バッファリングによって境界をまたぐ頻度を最小化する。

- WebAssembly → JS: リングバッファに UI イベント (GPIO 変化、UART 出力等) を書き込む。仮想時間 1ms 区切り、または一定命令数ごとに JS 側がバッチで読み取る。
- JS → WebAssembly: ユーザー入力 (ボタン押下、UART 受信データ等) はコマンドキューに積み、WebAssembly 側が次のスケジューラティックで消費する。
- UI 描画は requestAnimationFrame に合わせ、エミュレーション速度とは独立させる。

Stage 1 (メインスレッド) ではリングバッファへの直接参照で済む。将来の worker 分離時に SharedArrayBuffer または postMessage ベースの転送に移行する。

### 4.3 Sim mode と Hardware mode

本システムは、同じ UI の上で 2 つのバックエンドを切り替える構成を取る。

- Sim mode: WebAssembly エミュレータ上で ELF / binary を実行する。外部回路は UI 上で接続し、そのままシミュレーションに反映される。defmt/RTT ログはブラウザ内で直接表示する。GDB RSP server 経由で GDB/LLDB/VSCode からのデバッグ接続にも対応する。§9 参照。
- Hardware mode (将来): 実機 Pico を使う。flash / reset / run / halt / step / memory access は probe-rs 側が担当する。別フェーズとして将来検討。

この分離により、UI の投資をシミュレータ専用にせず、将来の実機ワークフローにも再利用できる。外部回路 UI は、Hardware mode では配線メモ、ピンアサイン管理、観測設定の役割を持つ。

## 5. 実行モデルと段階的な実装方針

### 5.1 CPU 実行モデルの段階

- Stage 1: 1スレッド 1コア模擬。まず正しさと決定性を優先する。
- Stage 2: 1スレッド 2コア模擬。デュアルコアの順序モデルを単一の仮想時間で制御する。
- Stage 3: 2 worker 2コア模擬。必要性が明確になった段階で、shared memory を用いた並列化を検討する。

この順序を採用する理由は、最初から worker 分離に進むと同期、共有メモリ、アトミクス、割り込み注入、決定性の担保が一気に難しくなるからである。まずは単一スレッドで正しい順序モデルを作り、その後に並列化する。

### 5.2 グローバルスケジューラとローカルスケジューラ

本設計でいう「別スケジューラ」とは、別スレッドや別 worker ではなく、各サブシステムが自分の next_due_time を持ち、自身の内部進行規則で進む独立した時間管理ロジックを指す。

- グローバルスケジューラ: CPU0、CPU1、DMA、PIO0、PIO1、タイマ、UART などの next_due_time を比較し、最も早いものを起こす。
- ローカルスケジューラ: 各サブシステム内部の進行順序を決める。たとえば PIO0 内では 4 つの state machine の実行順を管理する。

グローバルスケジューラは同一 tick drain セマンティクスで動作する。すなわち、ある tick T で due な全サブシステムを SubsystemId 順 (CPU0 → CPU1 → DMA → PIO0 → PIO1 → Timer → UART0 → UART1) に step してから、tick を進める。これにより、§15 で定義した CPU → DMA の固定順タイブレークを全サブシステムに一般化する。全サブシステムの step が完了した後に、post-step settle (タイマ同期、IRQ チェック) を1回実行する。

この階層構造にしておくと、まずは 1 worker で決定的に動かし、必要になった段階でサブシステム単位の分離を検討しやすい。

## 6. RP2040 SoC モデル

### 6.1 CPU / メモリ / 割り込み

CPU コアは、最初はインタプリタ方式を前提とする。通常メモリアクセスと命令実行ループは WebAssembly 側に閉じ込め、MMIO や外部イベントだけをスケジューラ経由で扱う。

優先するのは、まず 1 命令ごとの正しさ、仮想時間の単調性、割り込み受付順序の一貫性であり、初期から cycle perfect な最適化を目指す必要はない。

#### ブートシーケンス

RP2040 のブートは多段階であり、内蔵 ROM ブートローダ → フラッシュ先頭 256B の CRC チェック → セカンドステージブートローダ実行 → XIP 設定 → 本体へジャンプという流れを取る。

本設計ではハイブリッド方式を採用する。通常は XIP 設定済み状態で ELF のエントリポイントに直接ジャンプし、ブートシーケンスをスキップする。ただし、オプションとして ROM からのフルブートもサポート可能な構造にしておく。

ROM のソースコードは Raspberry Pi 公式が公開しており (raspberrypi/pico-bootrom-rp2040)、セカンドステージブートローダも公式 SDK および rp-rs/rp2040-boot2 から入手可能であるため、再配布の問題はない。

#### 割り込みコントローラ (NVIC)

Cortex-M0+ は簡略化された NVIC を持つ。Cortex-M0+ の仕様上は外部割り込み最大 32 本だが、RP2040 の実装では 26 本 (IRQ0〜IRQ25) である。優先度は 2 ビット (4 レベル、`__NVIC_PRIO_BITS = 2`) で、8 ビットの優先度レジスタの上位 2 ビットのみが有効である。M3/M4 と異なり BASEPRI レジスタを持たず、割り込みの一括禁止は PRIMASK のみで行う (NMI と HardFault は PRIMASK の影響を受けない)。

Phase B で以下を実装する。

- 割り込みペンディング、優先度に基づくプリエンプション、PRIMASK による割り込み禁止。
- VTOR レジスタと RAM ベクタテーブル。SDK の `irq_set_exclusive_handler()` は RAM 上のベクタテーブルに関数ポインタを書き込むため、VTOR による再配置が必須である。
- SysTick、PendSV、SVCall の PPB レジスタはスタブ (read → 0、write → nop) として扱い、アクセス時にクラッシュしないことだけ保証する。これらのシステム例外の本格実装は RTOS 対応時に行う。

テイルチェイン (割り込み処理中に次の割り込みへ直接遷移する最適化) は初期段階では実装せず、割り込み復帰後に再エントリする形で動作させる。これにより、実機と比較してスタック使用量の増加および例外応答の遅延が生じる。この差異は既知の制約として扱い、テイルチェインの必要性が明確になった段階で追加する。

SDK の基本的な割り込み API (`irq_set_exclusive_handler()`、`irq_set_enabled()` 等) が正常に動作することが最低条件である。

#### メモリモデルとバスファブリック

RP2040 は AHB-Lite バスファブリックを持ち、CPU0、CPU1、DMA の各マスターからのアクセスを調停する。メモリマップの主要領域は以下の通りである。

- ROM (0x00000000): ブートローダ、浮動小数点ライブラリ等。16KB。
- SRAM (0x20000000): 6 バンク構成、計 264KB。ストライピングにより複数マスターの同時アクセスを許容する。
- XIP flash (0x10000000): 外付け QSPI フラッシュを Execute-in-Place でマッピング。Pico の場合 2MB。
- APB ペリフェラル (0x40000000): UART、SPI、I2C、PWM、Timer 等。
- SIO (0xd0000000): Single-cycle IO。コアごとに異なるビューを返す特殊領域。

バスファブリックは trait (`BusAccessor`) で抽象化する。Phase B (1コア) では `SimpleBus` (調停なし、直接ディスパッチ) を実装し、Phase F (2コア) で `ArbitratedBus` (複数マスター対応) に差し替える。trait を採用することで、テスト時に Mock Bus を差し込むことも容易になる。

ペリフェラルへのサブワード (byte/halfword) 書き込みについて: メモリ領域では自然にサブワードアクセスが可能だが、ペリフェラル MMIO では word 単位の read-modify-write フォールバックが FIFO、W1C、その他副作用レジスタに対して不適切な場合がある。DMA がペリフェラル FIFO に対してサブワード転送を行う場合に問題になるため、FIFO 系レジスタ (PIO TXF、UART DR 等) には native byte/halfword write パスを Phase C で追加する。

### 6.2 ペリフェラル

UART、PWM、タイマ、DMA などは、CPU に従属する if 文の集合としてではなく、独立した状態機械とイベント発生源として設計する。

- UART: byte 単位の処理を基本とし、表示更新はチャンク化して UI と分離する。
- PWM: edge 数が性能の主因になりやすいため、観測系と出力生成を分離する。
- Timer: 仮想時間ベースで次イベント時刻を持ち、壁時計に依存しない。
- DMA: RP2040 は 12 チャネルの DMA コントローラを持ち、PIO・SPI・UART 等の DREQ に連動してデータ転送を行う。Phase B では DMA レジスタ空間をスタブ (read → 0、write → nop) とし、DMA なしでも基本ファームウェアが動く状態にする。Phase C で PIO と同時に実装し、PIO・UART の DREQ 連携を含む基本的なチャネル制御を対象とする (SPI DREQ は SPI モジュール実装時まで延期)。チェイニング、リングバッファモード、sniff/CRC は必要になった段階で追加する。Phase C では DMA をグローバルスケジューラのサブシステムとして参加させ、CPU と仮想時間順に直列化する。同一時刻のタイブレークは CPU → DMA の固定順とし、決定性を保証する。SRAM バンクレベルの競合再現は Phase C の非目標とし、Phase F の ArbitratedBus で扱う。DMA はペリフェラル (MMIO レジスタ) かつバスマスターであるため、バスマスターとしてのアクセスには DMA 自身の MMIO を含まない専用バスアクセサ (`DmaBus`) を使用し、自己借用を回避する。DREQ の観測順序は同一 tick drain の SubsystemId 順に従う。DMA は PIO より先に step されるため、前 tick の PIO FIFO 状態を参照する。
- USB: RP2040 は USB 1.1 デバイスコントローラを持つが、初期段階では USB レジスタ空間をスタブ (read → 0、write → nop) として扱う。TinyUSB 等の USB スタックが初期化時にハングしないことだけ保証する。本格的な USB デバイスエミュレーション (CDC、HID 等) は専用の Phase として後日追加する。

### 6.3 PIO

PIO は「CPU の付属機能」ではなく、独立した小さな並列マシンとして扱う。初期段階では別 worker にはせず、同じ worker 内の独立スケジューラとして実装する。

理由は、同じ PIO ブロック内の 4 つの state machine が、共有命令メモリ、同時刻実行、GPIO 競合解決などで強く結合しているためである。

- PIO0 / PIO1 ごとにミニスケジューラを持つ。
- 各 state machine は next_due_time、stall reason、FIFO 状態、divider 状態を持つ。
- 同じ時刻に起きる state machine はまとめて処理し、GPIO 更新は最後に一括コミットする。
- WAIT や FIFO 待ちでは、関連イベントが来るまで停止する。
- PIO0 (0x50200000) / PIO1 (0x50300000) は APB エイリアス範囲 (0x40000000–0x50200000) 外のため、独自に +0x1000/+0x2000/+0x3000 の SET/CLR/XOR エイリアスを処理する。

#### GPIO 出力の解決 (ResolvedGpio)

RP2040 では各ペリフェラル (SIO, PIO0, PIO1 等) がそれぞれ独自の GPIO 出力意図 (gpio_out, gpio_oe) を保持し、IO_BANK0 の GPIOx_CTRL FUNCSEL フィールドがピンごとにどのペリフェラルの出力を物理パッドに接続するかを選択するマルチプレクサとして機能する。エミュレータでもこのハードウェアモデルに従う。

- 出力方向: 各ペリフェラルが自身の gpio_out/gpio_oe を保持する。system レベルのマージステップが、ピンごとに FUNCSEL に基づいて出力源を選択し、ResolvedGpio (物理ピン状態) を生成する。FUNCSEL 書き換え時は次の merge で自動的に切り替わり、各ペリフェラルの内部状態は変わらない。
- 入力方向: PIO の WAIT on GPIO / IN from pins、SIO の GPIO_IN は ResolvedGpio を参照する。これにより、SIO が駆動するピンの状態を PIO から読み取れるし、その逆も可能になる。
- Phase C では func 5 = SIO、func 6 = PIO0、func 7 = PIO1 のみ対応する。IO override (OUTOVER, OEOVER, INOVER, IRQOVER) および PADS_BANK0 の電気特性は対象外とし、FUNCSEL のみ使用する。

将来、PIO が本当にボトルネックになる場合に限り、PIO ブロック単位での worker 分離を検討する。ただし state machine 単位で分離するのは、共有状態の同期コストが高く不利である。

### 6.4 SIO (Single-cycle IO)

SIO (0xd0000000) は RP2040 固有の特殊ペリフェラルであり、コアごとに異なるビューを返す。通常のペリフェラルとは異なり、バスファブリックを経由せず CPU から直接アクセスされるため、1 サイクルでの読み書きが保証される。

SIO の主要機能と実装フェーズは以下の通りである。

- Phase B (1コア) で実装:
  - CPUID: 読み出すとコア番号 (0 or 1) を返す。SDK の `get_core_num()` が使用する。
  - ハードウェア除算器: 各コアに 1 つ。非同期除算の開始と結果読み出し。SDK が暗黙に使用するため、1 コアの段階でも必要。
  - GPIO 直接制御: `gpio_put()` 等の高速パス。SIO 経由での GPIO セット / クリア / トグル。

- Phase F (2コア) で追加:
  - コア間 FIFO: 4 エントリ × 2 方向。`multicore_fifo_push_blocking()` / `pop_blocking()` の基盤。
  - ハードウェアスピンロック: 32 本。read でアトミックに acquire (値が非ゼロなら成功)、write で release。SDK のミューテックスとクリティカルセクションの基盤。

SIO のアドレスデコードは、バスファブリック (`BusAccessor`) の外側で先に処理し、コア ID に基づいて適切なビューを返す構造にしておく。

### 6.5 クロックシステム

RP2040 は XOSC (12MHz)、ROSC (可変)、2 つの PLL (USB PLL: 48MHz、SYS PLL: 125MHz typ.)、および各ペリフェラルへのクロックジェネレータから成る複雑なクロックツリーを持つ。

初期段階では、すべてのペリフェラルが同一の仮想クロックで動作するものとして扱う。ペリフェラルの分周比はレジスタから読み取るが、クロックツリー自体のモデル化は簡略化する。

- PLL レジスタは「書いたら即ロック完了」のスタブとして実装する。
- クロックジェネレータのソース選択レジスタは受け付けるが、内部的には固定クロックを返す。
- SDK の初期化コード (`clocks_init()` 等) がハングせず通過できることが最低条件である。

将来的に、タイミングに敏感なペリフェラル (USB の 48MHz 要件等) の正確なエミュレーションが必要になった場合に、クロックドメインのモデル化を追加する余地を残す。

## 7. ボードモデル: SoC とボードの分離

### 7.1 ボードを静的プロファイルにする理由

Pico のようなボードは、SoC の上に載る「固定配線済みプラットフォーム」として扱う。これをビルド設定で確定し、WebAssembly に静的に焼き込むことで、実行時の条件分岐を減らし、高速化しやすくする。ボードプロファイルは差し替え可能な構造とし、複数の RP2040 ボードに対応する。

- SoC layer: RP2040 本体。
- Board profile: ボード固有の固定配線、固定デバイス、ピン alias。ボードごとに差し替え可能。
- External circuit: ユーザーが後から追加する回路。

### 7.2 Pico プロファイルの初期対象

- RP2040 SoC
- 2MB 外付け QSPI flash
- オンボード LED (GP25)
- BOOTSEL / RUN
- USB attach 状態
- Pico 物理ピンと GPIO 名の対応

こうしておくと、Pico 固有差分は hot path では「静的テーブル参照」になり、他の RP2040 ボード（Seeeduino XIAO RP2040 など）への展開もしやすい。例えば Seeeduino XIAO RP2040 では LED ピンが異なり、flash サイズも異なるが、ボードプロファイルの差し替えだけで対応できる。

## 8. 外部回路モデルと簡易回路 UI

外部回路は「バックエンド（回路モデル）」と「フロントエンド（回路 UI）」に分離する。

### 8.1 外部回路バックエンド

回路グラフモデル、接続テーブルコンパイラ、デバイスランタイムを essiun-circuit クレートとして実装する。SoC 層に依存しない純粋な回路モデルであり、PicoSystem や CLI から Web UI なしで利用可能。

- 回路はデバイスインスタンスと GPIO 接続のグラフとして定義する。
- グラフは実行時に高速な接続テーブル (GpioConnectionTable) にコンパイルする。
- シミュレーション時はこの接続テーブルを使い、各ピンがどのデバイスにどう伝播するかを素早く解決する。
- 初期デバイスは LED（出力観測）と押しボタン（入力駆動）。

### 8.2 簡易回路 UI

ブラウザ上に簡易的な回路 CAD ライク UI を提供する。アナログ回路シミュレータではなく、デジタル寄りの「接続グラフエディタ」として設計する。

- ユーザーは GPIO、UART、I2C、SPI、PWM などのピンを、簡易デバイスや配線に接続できる。
- 観測用のロジアナ的表示は、常時フル記録ではなく、必要に応じて段階的に有効化する。
- 回路 UI は外部回路バックエンドの上に構築される独立フェーズ (Phase W) で実装する。

この方針により、UI の柔軟性を維持しつつ、シミュレータ内部を「静的配線表 + 動的イベント」というシンプルなモデルに保ちやすい。

## 9. デバッグ連携

Phase G は「デバッグ体験」を実現するフェーズである。以下の3つの独立した目標を並列に追求する。

**目標1: ブラウザ内 defmt/RTT** — ファームウェアをブラウザで実行して、defmt ログがリアルタイムに表示される。実機不要、プローブ不要、CLI すら不要。essiun 固有の価値。

**目標2: GDB/LLDB デバッグ** — VSCode や GDB/LLDB からステップ実行、ブレークポイント、レジスタ/メモリ閲覧。

**目標3: probe-rs エコシステム接続** — `probe-rs run` / `cargo-embed` でエミュレータに繋がる。組込み開発者の既存ワークフローがそのまま使え、実機→エミュレータの切り替えコストを下げる。

3つの目標は独立しており、それぞれ異なる技術スタックで実現する。共通基盤として DebugTarget trait（§9.1）、ARM CoreSight レジスタ（§9.4）、RTT メモリ構造解釈（§9.5）を持つ。

### 9.1 DebugTarget: エミュレータのデバッグ制御 API

BoardSystem trait（§10.3）が外部からの**観測** API（UART、LED、GPIO、tick）を定義するのに対し、DebugTarget はデバッガからの**制御** API を定義する。両者は明確に責務を分離する。

```
DebugTarget（アーキ非依存の内部 API）
  │
  ├── 目標1: RTT/defmt 直接読み取り
  │   ├── RTT control block 解釈（core/、アーキ非依存）
  │   └── defmt-decoder によるデコード
  │
  ├── 目標2: GDB RSP server（汎用 transport）
  │   ├── ARM arch description（register map, XML target description）
  │   └── AVR arch description（将来）
  │
  └── 目標3: probe-rs エコシステム接続
      ├── essiun-probe crate（probe-rs Plugin、ProbeFactory 実装）
      └── BMP remote 互換 TCP server（probe-rs 無改造接続）
          └── ARM debug fabric emulation（CoreDebug/FPB/DEMCR）
```

DebugTarget trait はアーキ非依存とし、以下の操作を定義する:

- halt / resume / single-step / reset
- register read / write（アーキ依存のレジスタセットを抽象化）
- memory read / write
- breakpoint set / clear
- dual-core の thread/core モデル（RP2040 の 2 コアを表現）

実行ドライバ層は**小バッチ分割実行**を採用する。continue 中は一定命令数（バッチ）を実行するごとに `halt_requested` フラグを確認し、デバッガからの halt 要求を反映する。tick 境界ではなく命令境界で確認することで、デバッガ体験を損なわない。halt 中は仮想時間を停止する。

single-step の定義: CPU 1 命令を実行する。DMA/PIO/Timer は同 tick 内で連動して進む。

load_elf はフルリセットを保証しないため（board.rs の制約）、debugger 向けの reset API を DebugTarget に含める。

### 9.2 GDB Remote Serial Protocol server（目標2）

エミュレータの汎用 debug transport として GDB RSP server を提供する。

- **ライブラリ**: `gdbstub` 0.7.x（Rust 製 GDB RSP server、no_std 対応、trait ベース）
- **接続**: TCP（デフォルト localhost:1234）
- **対応ツール**: GDB, LLDB, VSCode (cortex-debug, CodeLLDB)
- **CoreSight 不要**: DebugTarget API に直接マッピングするため、ARM debug fabric のエミュレーションは不要

アーキ依存部分（register map、XML target description、stop reason、breakpoint 種別）は共通 RSP transport 層から分離する。ARM Cortex-M0+ には `org.gnu.gdb.arm.m-profile` の XML target description を提供する。LLDB 向けには `qProcessInfo` で `armv6m-none-eabi` triple を返し、Thumb 逆アセンブルを有効化する。

dual-core は GDB の thread/inferior model で表現する。

デバッガの対応レベル:

- **Tier 1: GDB** — 主対象。全機能をテストする。
- **Tier 2: LLDB** — 互換確認ベース。version-specific workaround を許容する。

### 9.3 probe-rs エコシステム接続（目標3）

`probe-rs run` / `cargo-embed` でエミュレータに繋がることを目指す。2つの独立した接続パスを持つ。

#### 9.3.1 essiun-probe crate（probe-rs Plugin）

probe-rs の Plugin API（`ProbeFactory` 登録）を使い、仮想プローブとしてエミュレータを認識させる。essiun CLI 等が probe-rs Session API 経由で接続し、defmt/RTT デコードや flash 検証等の probe-rs 機能を利用できる。

- **別 crate**: `essiun-probe/` — probe-rs は std/重依存のため、core/ や SoC crate に持ち込まない
- **前提**: probe-rs の Plugin API。v0.31.0 (2026-01-17) には存在しない。Plugin システムは 2026-01 に導入され、probe driver 登録は 2026-03 に追加された (git main のみ)。次期リリース (v0.32.0 以降) で利用可能になる見込み。probe-rs はプローブドライバの外部化を進めており（Espressif が先行して分離済み）、Plugin API の安定化が期待できる。
- **ARM debug fabric**: CoreSight レジスタ（§9.4）を probe-rs の MemoryInterface 経由で公開

#### 9.3.2 BMP remote 互換 TCP server

ユーザーの手元の probe-rs（無改造）が TCP 経由でエミュレータに接続できるよう、Black Magic Probe (BMP) remote 互換の TCP server を提供する。

- **プロトコル**: BMP 独自 ASCII コマンド（GDB RSP とは別物）。DAP 操作コマンドをエミュレータ状態に写像
- **probe-rs 側**: BMP ドライバが `serial_number` を `address:port` と解釈して TCP 接続する機能を既にサポート（v0.31.0 で利用可能）
- **前提**: ARM debug fabric emulation（§9.4）
- **独立モジュール**: GDB RSP server とは別実装。ARM debug transport として SoC 非依存に設計

### 9.4 ARM debug fabric emulation

目標3（probe-rs 接続）の基盤として、ARM CoreSight debug レジスタを実装する。これらのレジスタは全 Cortex-M 共通であり、`core/src/arm/` に配置する。GDB RSP は DebugTarget に直接マッピングするため、この層は probe-rs 接続パス専用である。

- CoreDebug: DHCSR（halt/run/step 制御、0xA05F キー検証）、DCRSR（レジスタ選択、ARMv6-M は 5bit REGSEL）、DCRDR（レジスタデータ）、DEMCR（debug event 制御）
- FPB/BPU: 4 comparator（Cortex-M0+）、BP_MATCH による halfword 粒度ブレークポイント
- DWT: 後回し

ARM Cortex-M 限定。AVR は対象外（CoreSight を持たない）。

### 9.5 defmt/RTT サポート（目標1）

#### 主経路: direct RTT/defmt decode

エミュレータの `read_memory()` で RTT control block を直接ポーリングし、defmt-decoder でデコードする。probe-rs は不要。ブラウザ WASM でも動作可能な形を目指す。

RTT の本質は「メモリ上の ring buffer をポーリングする」だけであり、エミュレータは SoC のメモリに直接アクセスできるため、プローブ経由より遥かにシンプル。

- **RTT 仕様解釈**: SEGGER RTT control block のメモリ構造解釈と ring buffer reader を `core/` に配置（アーキ非依存）。control block の探索（RAM スキャン / ELF シンボル）、ポーリング周期、停止中/実行中の扱いは target/frontend 側
- **defmt デコード**: ELF から defmt 文字列テーブルを取得し、defmt-decoder でデコード
- **ブラウザ統合**: 主経路は「ブラウザで ELF を受け取り、browser worker で metadata 解析 → stream decode」。CLI での事前 metadata 抽出は補助経路（性能最適化）

#### 副経路: probe-rs 経由

essiun-probe Plugin 経由で probe-rs の RTT/defmt 機能を使用。ネイティブ CLI モードで利用。

### 9.6 将来の実機接続

実機 Pico を使う Hardware mode（実機フラッシュ、HIL テスト、実チップ差分確認、電気的問題切り分け）は、Phase G のスコープには含まない。必要になった段階で別フェーズとして追加する。

### 9.7 既知のリスクと制約

- dual-core の RSP thread モデルは Phase G-1 で固定する。後から変更すると全層に影響する。
- LLDB は Tier 2 対応。LLDB ≤22.1.1 では `thumb*` + M-profile sub-arch triple で DisassemblerLLVMC 初期化が失敗する問題を確認済み（`armv6m` triple で回避）。
- Cortex-M0+ は HW breakpoint/watchpoint の数が限られている。機能制限を最初から定義する。
- probe-rs の Plugin API (probe driver 登録) は v0.31.0 (2026-01-17) には存在しない。2026-03 に git main に追加済みだが未リリース。essiun-probe の実装時にはリリース状況に注意が必要。
- BMP remote は独自 ASCII プロトコルであり、GDB RSP server の資産は再利用できない。BMP remote server と essiun-probe が CoreSight/DAP の実装を二重化しないよう、§9.4 の ARM debug fabric を共通基盤として使う。
- BMP remote の実態: probe-rs の BMP ドライバは ADIv5 高レベルコマンド（`Ad/Aa/AA/Am/AM`）と SWD wire-level ビット操作（`So/Si`）の両方を使う。SWD wire-level は接続初期化（line reset, DPIDR read）と debug_port_connect で必須。SWD フレーム解析（header parse, turnaround, ACK, DATA, parity）が正確に必要。
- BMP remote の multidrop: RP2040 は SWD multidrop を使い、core0/core1/rescue の 3 つの DP を持つ。probe-rs の RP2040 vendor sequence は reset 時に core1 DP と rescue DP に Multidrop アドレスでアクセスする。`probe-rs info` と `probe-rs attach` は Default DP のみで動作するが、`probe-rs run` (flash) には multidrop TARGETSEL switching が必要。
- BMP remote の flash 回避: custom chip definition (`essiun-bmp-chip.yaml`) で XIP/SRAM を RAM としてマップし、flash algorithm と RP2040 vendor sequence (multidrop reset) を回避。probe-rs は RAM download + AIRCR reset で firmware を書き込む。
- BMP remote の DHCSR ステートマシン: probe-rs は step 後に `C_HALT=0, C_STEP=0` を書き込む。実ハードウェアでは一瞬 Debug state を抜けるが次の SWD トランザクションまでに再突入する。エミュレータでは step 後に内部的に `C_HALT=1` を設定し、明示的な `C_HALT 1→0` 遷移で resume する。`C_DEBUGEN` クリアも Debug state exit として処理。
- BMP remote の SCS レジスタ: MEM-AP 経由の AIRCR (SYSRESETREQ)、VTOR 書き込みを BMP server でインターセプトする必要がある。`is_debug_reg` の範囲を `0xE000_ED00..=0xE000_EDFC` に拡張し、DRW read/write パスも統一。
- defmt-decoder は std 依存。ブラウザ WASM 統合の実現方法は別途検証が必要。

## 10. マルチアーキテクチャ対応

### 10.1 方針

essiun は RP2040 専用エミュレータから、複数の MCU アーキテクチャをサポートする汎用マイコンエミュレータへ拡張する。最初の追加対象は AVR アーキテクチャ (ATmega328P SoC / Arduino UNO ボード)。

SoC 共通の抽象化（BusAccessor trait、仮想時間スケジューラ等）は既に core/ クレートに存在しており、新しい SoC を追加する際の基盤となる。RP2040 固有の概念（WriteKind APB エイリアス、SubsystemId enum 等）は rp2040/ クレートに移動し、core/ を SoC 非依存に保つ。

### 10.2 クレート構造

```
essiun/
  core/           # SoC 非依存の抽象化 (BusAccessor, BoardSystem trait, 仮想時間, トレース)
  rp2040/         # RP2040 SoC エミュレーション (Cortex-M0+ CPU, バス, ペリフェラル)
  rp-pico/        # Raspberry Pi Pico ボードプロファイル
  xiao-rp2040/    # Seeeduino XIAO RP2040 ボードプロファイル
  atmega328p/     # ATmega328P SoC エミュレーション (AVR CPU + SoC ペリフェラル)
  arduino-uno/    # Arduino UNO ボードプロファイル
  circuit/        # SoC 非依存の外部回路モデル
  probe/          # probe-rs Plugin (ProbeFactory 実装、将来追加)
  cli/            # CLI ツール (全ボード対応)
  testkit/        # テストインフラ (全アーキテクチャ対応)
  web/bindings/   # WASM ブリッジ (全ボード対応)
  web/src/        # React フロントエンド
```

依存方向: `core/ ← rp2040/ ← rp-pico/`, `core/ ← atmega328p/ ← arduino-uno/`, `circuit/` は SoC 非依存。

### 10.3 BoardSystem trait (観測 API) と DebugTarget trait (デバッグ制御 API)

CLI、WASM ブリッジ、テストが共通して使うボードレベルのインターフェースとして BoardSystem trait を定義する。SoC 内部構造 (`soc()`, `soc_mut()` 等) は公開せず、外部から観測可能な API のみを定義する。

デバッガからの制御は別の DebugTarget trait で定義する（§9.1 参照）。BoardSystem が「何が起きているか見る」API であるのに対し、DebugTarget は「実行を制御する」API である。両者を分離することで、AVR のような CoreSight を持たないアーキテクチャでも、GDB RSP 経由のデバッグが可能になる。

```rust
/// ボードレベルの共通インターフェース。
/// CLI、WASM ブリッジ、テストハーネスが共通して使用する。
/// SoC 内部への直接アクセスは提供しない (観測 API のみ)。
pub trait BoardSystem {
    /// ファームウェアをロード。ELF フォーマット。
    /// 内部で SoC リセット → ELF パース → メモリ書き込み → エントリポイント設定を行う。
    /// アーキテクチャ判定 (EM_ARM / EM_AVR) は実装側で行う。
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String>;

    /// 1 スケジューラステップを実行。進捗があれば true を返す。
    fn step_one(&mut self) -> bool;

    /// 指定 tick まで実行。halt 時は早期リターン。
    fn run_until(&mut self, limit: Tick);

    /// システムが halt 状態か。
    fn is_halted(&self) -> bool;

    /// halt 理由 (halt していなければ None)。
    fn halt_reason(&self) -> Option<&str>;

    /// 現在の仮想 tick。
    fn current_tick(&self) -> Tick;

    /// システムクロック周波数 (Hz)。RP2040: 125MHz, ATmega328P: 16MHz。
    fn sys_clk_hz(&self) -> u64;

    /// UART TX バッファをドレイン。index でポートを選択。
    /// RP2040: 0=UART0, 1=UART1。ATmega328P: 0=USART0。
    /// 範囲外の index は空 Vec を返す。
    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8>;

    /// LED 状態の取得。ボード依存の LED 構成を返す。
    fn led_states(&self) -> LedStates;

    /// GPIO 出力状態のスナップショット (MCU ピン番号ベース)。
    fn gpio_output_state(&self) -> GpioSnapshot;

    /// デバッグサマリ文字列 (レジスタダンプ等)。フォーマットはアーキテクチャ依存。
    fn debug_summary(&self) -> String;

    /// プロファイリングカウンタの JSON 文字列。フォーマットは SoC 依存。
    fn profile_json(&self) -> String;
}
```

#### 共通データ型

```rust
/// ファームウェアロード結果。アーキテクチャ非依存。
pub struct LoadResult {
    /// ロードされたセグメント数。
    pub segments_loaded: usize,
    /// ロードされた総バイト数。
    pub bytes_loaded: usize,
    /// エントリポイントアドレス。ARM: リセットベクタ, AVR: 0x0000。
    pub entry_point: u32,
}

/// GPIO 出力状態のスナップショット。MCU ピン番号ベースのビットマスク。
/// ボードピン番号 (D0-D13 等) へのマッピングはボードクレートが担当。
pub struct GpioSnapshot {
    /// 出力値ビットマスク (bit N = GPIO N の出力レベル)。
    pub output: u32,
    /// 出力イネーブルビットマスク (bit N = GPIO N が出力モード)。
    pub output_enable: u32,
    /// この SoC の GPIO ピン数。RP2040: 30, ATmega328P: 23。
    pub pin_count: u8,
}

/// LED 状態。ボード固有の LED 構成を表現する。
pub enum LedStates {
    /// LED なし。
    None,
    /// 単一 LED (Pico: GPIO25, Arduino UNO: D13/PB5)。
    Single { on: bool },
    /// RGB LED (XIAO RP2040: GPIO17/16/25, active-low)。
    Rgb { red: bool, green: bool, blue: bool },
}
```

#### 責務境界

| 層 | 責務 | 例 |
|---|---|---|
| core/ BoardSystem trait | 観測 API 定義 | `led_states()`, `gpio_output_state()` |
| SoC クレート | MCU レベルのエミュレーション | `Atmega328pSystem::step_one()` |
| ボードクレート | ボード固有の配線・LED マッピング | `ArduinoUnoSystem::led_states()` → PB5 を参照 |
| circuit/ | 外部回路モデル (MCU ピン番号ベース) | `GpioConnectionTable::compile(gpio_count: 23)` |
| CLI / WASM bridge | ユーザーインターフェース | BoardSystem trait 経由でアクセス |

### 10.4 ピン番号の扱い

MCU 内部のピン番号とボード上のピン番号は別概念として扱う。

- **circuit クレート内部**: MCU ピン番号を使用。RP2040 は GPIO0-29 (30本)、ATmega328P は PB0-7/PC0-6/PD0-7 を 0-22 に線形マッピング (23本)。
- **ボードクレート**: ボードピン番号 (Arduino UNO: D0-D13, A0-A5) から MCU ピン番号への静的マッピングを提供。
- **UI 表示**: ボードクレートのマッピングを使い、ユーザーにはボードピン番号で表示。

GPIO 数は `GpioConnectionTable::compile(gpio_count)` でパラメータ化し、SoC ごとに異なるピン数に対応する。

### 10.5 Harvard vs von Neumann アーキテクチャ

RP2040 (ARM Cortex-M0+) は von Neumann アーキテクチャで、命令とデータが同一アドレス空間にある。AVR は Harvard アーキテクチャで、プログラムメモリ (Flash) とデータメモリ (SRAM) が独立したアドレス空間を持つ。

- **BusAccessor trait**: データバスにのみ使用する。AVR でもデータメモリアクセス (SRAM, I/O レジスタ) に BusAccessor を使う。
- **命令フェッチ**: AVR では Flash の FlatMemory から直接読み取る (BusAccessor 経由ではない)。ARM では BusAccessor 経由。
- **LPM/ELPM**: Flash からのデータ読み取り命令。CPU エグゼキュータ内で Flash に直接アクセスする。
- **SPM**: Flash 書き込み命令。初期フェーズではサポートしない。
- **BusAccessor のアドレス型**: u32 のまま。AVR の 16-bit アドレスは u32 にゼロ拡張。

### 10.6 CPU trait を作らない判断

ARM Cortex-M0+ と AVR は根本的に異なる (命令フェッチ方式、例外/割り込みモデル、可視レジスタセット、サイクルモデル)。薄い共通 CPU trait に押し込むと、設計が悪化する。抽象化ポイントは BoardSystem trait (ボードレベル) に置く。

### 10.7 ATmega328P SoC 仕様

#### メモリマップ

- **Flash (プログラムメモリ)**: 32KB (0x0000-0x3FFF, ワードアドレス)。命令フェッチ用。
- **データメモリ**:
  - 0x0000-0x001F: レジスタファイル (R0-R31, CPU ステートへの直接アクセス)
  - 0x0020-0x005F: I/O レジスタ (IN/OUT 命令で 0x00-0x3F としてもアクセス可能)
  - 0x0060-0x00FF: 拡張 I/O レジスタ (STS/LDS でのみアクセス)
  - 0x0100-0x08FF: SRAM (2KB)
- **EEPROM**: 1KB (初期フェーズではサポートしない)

#### CPU

- 8-bit RISC、32 汎用レジスタ (R0-R31)
- PC: ワードアドレス (16-bit で ATmega328P は十分)
- SP: SPH:SPL (16-bit)、スタックは下方成長
- SREG: I|T|H|S|V|N|Z|C
- 命令セット: ~130 命令、16-bit 幅が基本。JMP, CALL, LDS, STS は 32-bit (2 ワード)。
- サイクルカウントは条件依存: 分岐成立/不成立、skip 命令の次命令サイズ (16-bit vs 32-bit)、メモリアクセスで異なる。

#### ペリフェラル (段階的実装)

| ペリフェラル | Phase | I/O アドレス |
|---|---|---|
| GPIO (PORTB/C/D) | AVR-2 | PINx/DDRx/PORTx (0x23-0x2B) |
| USART0 (TX のみ) | AVR-2 | UDR0(0xC6), UCSR0A/B/C, UBRR0 |
| 割り込みエントリ/リターン | AVR-2 | SREG.I, ベクタテーブル |
| Timer0 (8-bit) | AVR-4 | TCCR0A/B, TCNT0, OCR0A/B, TIMSK0, TIFR0 |
| Timer1 (16-bit) | AVR-4 | TCCR1A/B, TCNT1, OCR1A/B, ICR1, TIMSK1, TIFR1 |
| Timer2 (8-bit, async) | AVR-4 | 同上パターン |
| USART0 RX | AVR-5 | 既存レジスタの RX 側 |
| SPI | AVR-5 | SPCR, SPSR, SPDR |
| TWI (I2C) | AVR-5 | TWCR, TWSR, TWDR, TWAR, TWBR |
| ADC (6ch) | AVR-5 | ADMUX, ADCSRA, ADCH/ADCL |
| EEPROM | AVR-5 | EEARH/L, EEDR, EECR |

#### GPIO モデル

AVR の GPIO は RP2040 の `resolved_gpio` とは異なるモデル:

- DDRx: 方向レジスタ (1=出力, 0=入力)
- PORTx: 出力値 (出力モード時) / プルアップイネーブル (入力モード時)
- PINx: 入力読み取り。書き込み時は write-1-to-toggle (PORTx のビットをトグル)

FUNCSEL マルチプレクサは存在しない。各ピンの機能はペリフェラルのイネーブルビットで制御される。

#### 割り込みモデル

- 固定ベクタテーブル: Flash の先頭から配置。ATmega328P は Flash 32KB (> 8KB) のため、各ベクタスロットは 2 ワード幅 (JMP 命令)。8KB 以下の AVR デバイスでは 1 ワード (RJMP) だが、ATmega328P には該当しない。
- SREG.I: グローバル割り込みイネーブル。
- 割り込みエントリ: PC を push (2バイト)、SREG.I をクリア、ベクタアドレスへジャンプ。レイテンシは最小 4 サイクル。
- RETI: PC を pop、SREG.I をセット。
- 優先度: ベクタ番号が小さいほど高優先度。ネストなし (SREG.I が自動クリアされるため)。

### 10.8 Arduino UNO ボード仕様

- SoC: ATmega328P @ 16MHz
- Flash: 32KB (うち bootloader 領域 0.5KB、optiboot)
- SRAM: 2KB
- EEPROM: 1KB
- デジタルピン: D0-D13 (14本)
- アナログピン: A0-A5 (6本、デジタル I/O としても使用可)
- オンボード LED: D13 (PB5)
- リセットボタン: あり
- USB-シリアル: ATmega16U2 (エミュレーション対象外、USART0 の TX/RX を直接観測)

#### ピンマッピング (D番号 → MCU ピン)

| ボードピン | MCU ポート | MCU ピン番号 (線形: PB=0-7, PC=8-14, PD=15-22) |
|---|---|---|
| D0-D7 | PD0-PD7 | 15-22 |
| D8-D13 | PB0-PB5 | 0-5 |
| A0-A5 | PC0-PC5 | 8-13 |

#### Bootloader 方針

初期フェーズでは optiboot bootloader はエミュレーションしない。bare-metal AVR ELF を Flash に直接ロードし、RESET ベクタ (Flash 0x0000) から起動する。optiboot エミュレーションは将来の Phase で対応する。

### 10.9 RP2350 SoC 仕様

RP2350 は RP2040 の後継 SoC で、Raspberry Pi Pico 2 に搭載される。最大の特徴はデュアルアーキテクチャ (ARM Cortex-M33 + RISC-V Hazard3) をコアごとに選択できること。

#### SoC 概要

- CPU: Cortex-M33 (ARMv8-M) x 2 + Hazard3 (RV32IMAC) x 2。コアごとに OTP ARCHSEL (bit0=core0, bit1=core1) で選択。4パターン: ARM+ARM, RV+RV, ARM+RV, RV+ARM
- クロック: 最大 150MHz
- SRAM: 520KB (8 x 64KB striped + 2 x 4KB non-striped)
- ROM: 32KB
- Flash: 外部 QSPI (QMI インタフェース、2 chip select、PSRAM 対応)
- GPIO: 最大 48 本 (QFN-80 パッケージ)
- UART: 2 (ARM PL011 r1p5、RP2040 と完全同一)
- SPI: 2 (ARM PL022 r1p4、RP2040 と完全同一)
- I2C: 2 (Synopsys DW_apb_i2c v2.03a、RP2040 と完全同一)
- Timer: 2 インスタンス (RP2040 と異なるレジスタレイアウト)
- PIO: 3 ブロック x 4 SM (RP2040 は 2 ブロック。新命令追加)
- DMA: 16 チャネル (RP2040 は 12。新カウントモード追加)
- PWM: 12 スライス (RP2040 は 8)
- カスタムコプロセッサ (ARM のみ): GPIOC (シングルサイクル GPIO)、DCP (倍精度 FP)、RCP (フォールトインジェクション検出)
- HSTX: 高速シリアル出力 (300 Mb/s DDR、ビデオ出力用)
- セキュリティ: TrustZone、OTP 8KB、Secure Boot、SHA-256、TRNG

#### CpuCore モデル

```rust
pub struct Rp2350System {
    core0: CpuCore,
    core1: CpuCore,
    bus: Rp2350Bus,
    // ... ペリフェラル
}

enum CpuCore {
    Arm(ArmM33Core),      // Cortex-M33 + NVIC (52 IRQ, 4-bit priority)
    RiscV(Hazard3Core),   // Hazard3 RV32IMAC + Xh3 + 独自割り込みコントローラ
}
```

コアごとにアーキテクチャを選択する。バス・ペリフェラル・メモリマップは ISA 非依存。SIO は core0/core1 スロットで区別 (ISA 無関係)。

#### 混在構成の考慮事項

- **IRQ 配線**: ペリフェラル IRQ ラインは ISA 非依存。ARM コアは NVIC、RISC-V コアは Hazard3 独自割り込みコントローラにルーティング
- **マルチコア起動**: 混在構成では異なる ISA のコアを起動する。ブートシーケンスは Phase R-3 で設計
- **load_elf()**: 実運用では 1 ELF = 1 ISA (ARCHSEL で決定)。e_machine (EM_ARM / EM_RISCV) で判別
- **virtual time**: RP2040 と同モデル (1 tick = 1 clock cycle)。初期は各コアが毎 tick 1 命令分を step (既定の実行量子、厳密な retired-instruction 契約ではない)
- **debugger**: ARM+ARM では RP2040 と同じ register schema。mixed-core 時の対応は Phase R-3 で決定

#### ペリフェラルアドレスマップ (主要)

RP2040 と全てのベースアドレスが異なる。レジスタ内部レイアウトはライセンス IP (UART/SPI/I2C) は同一、RP カスタムペリフェラルは異なる。

| 領域 | アドレス | サイズ |
|---|---|---|
| ROM | 0x00000000 | 32KB |
| XIP (QMI) | 0x10000000 | 最大 16MB |
| SRAM (striped 0-7) | 0x20000000 | 512KB |
| SRAM8 | 0x20080000 | 4KB |
| SRAM9 | 0x20081000 | 4KB |
| UART0 | 0x40070000 | |
| UART1 | 0x40078000 | |
| SIO | 0xD0000000 | CPU 専用 |

### 10.10 peripheral-ip クレート設計

RP2040 と RP2350 で完全に同一の IP ブロックを `peripheral-ip/` クレートに配置する。これらは RP2xxx 固有ではなく業界標準の汎用 IP であり、将来の SoC 追加 (BCM2835, SiFive 等) でも再利用可能。

#### 対象 IP

| IP | 採用例 (RP2xxx 以外) | レジスタ互換性 |
|---|---|---|
| ARM PL011 UART | BCM2835-2712, QEMU virt, HiSilicon, Xilinx Zynq | データシートで全22レジスタのオフセット・ビットフィールド・リセット値の完全一致を確認済み |
| ARM PL022 SSP | BCM2835+, NXP LPC32xx, ST Nomadik | レジスタ同一。3プロトコル (SPI/TI SSP/Microwire) を SSPCR0.FRF で切替。MMIO モデルに限れば 1 struct |
| Synopsys DW_apb_i2c | Intel Atom/Skylake 以降, Rockchip, SiFive FU540 (RISC-V), StarFive | レジスタ同一 |

#### trait 設計

```rust
/// MMIO レジスタブロック。全ペリフェラル共通。
pub trait MmioRegisterBlock {
    fn read_reg(&self, offset: u32) -> u32;
    fn write_reg(&mut self, offset: u32, value: u32);
}

/// IRQ 出力。ビットマスクで複数 IRQ line を表現。
pub trait InterruptSource {
    fn pending_irq_bits(&self) -> u32;
}

/// DMA リクエスト判定。
pub trait DreqSource {
    fn tx_dreq(&self) -> bool;
    fn rx_dreq(&self) -> bool;
}
```

#### クレート境界

- **共有対象**: レジスタ読み書き、内部 FIFO 状態、DREQ 判定、IRQ 状態
- **共有しない**: IRQ controller (NVIC/Hazard3)、debug fabric、reset/clock glue、バスアドレスルーティング
- **SoC 側で提供**: ホスト I/O (drain_tx, inject_rx)、APB alias の RMW、破壊的 FIFO read の特別扱い

### 10.11 Raspberry Pi Pico 2 ボード仕様

- SoC: RP2350 @ 150MHz
- Flash: 4MB (QSPI)
- オンボード LED: GPIO25 (RP2040 Pico と同一ピン)
- BOOTSEL ボタン: あり
- USB: Type-C
- ピンヘッダ: 40 ピン (RP2040 Pico と互換レイアウト)

### 10.12 RISC-V テスト戦略 (Hazard3)

4層構成:

1. **TOML CPU フィクスチャ** (CI メインパス): essiun 既存パターン。命令ごとの入出力を宣言的に定義
2. **riscv-tests**: 公式 ISA テスト (rv32ui/um/ua/uc)。tohost プロトコルで pass/fail 判定
3. **riscv-arch-test**: シグネチャベースの公式コンプライアンステスト。RISC-V ツールチェーンのみ必要
4. **Hazard3 Verilog シミュレーション** (optional/nightly): OSS の Hazard3 (https://github.com/Wren6991/Hazard3) を CXXRTL/Verilator で golden model として使用

加えて、SoC contract test 層 (ISA 非依存、fabric レベル) を firmware E2E テストとは独立して構築する。

## 11. CLI ツール

### 11.1 目的

テスト補助・CI 連携のための軽量コマンドラインツール。ブラウザ UI とは独立に、ファームウェアの実行と結果検証を行う。入力形式は ELF、raw バイナリ、UF2 に対応する。拡張子またはフラグで自動判別し、raw バイナリの場合はロードアドレスの指定を必須とする。

### 11.2 サブコマンド構成

- `run`: ファームウェアをロード・実行し、UART 出力を表示する。`--trace` で PC / レジスタのステップ実行トレース、`--verbose` で ELF ロード情報と最終状態サマリを表示する。
- `check`: `run` の実行結果に対して期待値アサーションを行い、pass/fail を判定する。CI での自動テストに使用する。

### 11.3 停止条件

組み込みファームウェアは無限ループが基本であるため、明示的な停止条件を指定する必要がある。

- `--timeout`（tick 数、デフォルト 100000）: 指定した仮想時間 tick に達したら停止する。
- `--steps`（scheduler step 数）: 指定したステップ数だけ実行して停止する。現時点では CPU 1 命令境界とほぼ同義だが、将来 PIO / DMA が追加されると scheduler step の意味が変わりうる。

### 11.4 v1 のアサーション対象

v1 では以下に限定する。

- レジスタ値（r0〜r12、sp、lr、pc）
- 最終 GPIO 出力
- UART TX 出力

将来、Event / TraceDiff ベースの fixture 駆動チェックに移行する予定であり、CLI 固有の期待値 DSL を過度に拡張しない。

### 11.5 実装方針

既存の `Rp2040System` API（`load_elf`、`run_until`、`run_until_with`、`step_one`）をそのまま使用する。CLI 固有の新規抽象化は最小限に抑え、エミュレータライブラリの薄いフロントエンドとして位置づける。

UART 出力は実行完了後に `drain_tx()` で一括取得する。トレース出力は `run_until_with` の observer コールバックで各ステップの PC / レジスタを記録する。

## 12. 性能戦略と fidelity モード

本システムでは、性能と観測精度を段階的に切り替えられることを前提とする。特に UART、PWM、PIO、ロジアナは、常に最高精度で回すと性能コストが高い。

- Normal mode: 実用的な速度を優先。観測は低頻度または off。
- Debug mode: 追加のトレース、イベント記録、状態表示を有効化。
- Waveform mode: ロジアナ的表示を有効化するが、必要な信号と期間を絞る。
- Future high-fidelity mode: 必要なサブシステムだけ高精度で動かす。

これにより、「普段は軽く動かし、必要なときだけ深く観測する」という使い方を支えられる。

### 12.1 インタプリタ最適化の手法

WebAssembly 化したインタプリタの速度をリアルタイム (125 MHz = 8 ns/tick) に近づけるための最適化手法を以下に整理する。

**ペリフェラルアイドルスキップ**: gpio_dirty フラグ、DMA active_count、PIO active_sm_count、IRQ settle ガード (has_irq_enabled) により、アイドル時のペリフェラル処理をスキップする。実装済み。

**デコードキャッシュ**: PC → (DecodedInsn, width) の direct-mapped キャッシュ。キャッシュヒット時は命令フェッチとデコードをスキップする。SRAM 書き込み時に無効化が必要。実装済み、実測 -34% 改善。

**バッチ実行**: 各サブシステムの next_due を計算し、次のペリフェラル due tick まで CPU のみを実行する。毎ティックのスケジューリングオーバーヘッドを削減する。CPU がペリフェラルレジスタに書き込んだ場合はバッチを中断する必要がある。

**ベーシックブロックキャッシュ**: 分岐命令までのデコード済み命令列をブロック単位でキャッシュし、ブロック内で連続実行する。レジスタのローカル変数化と組み合わせることで、struct フィールドアクセスのオーバーヘッドも削減できる。

**遅延フラグ評価**: APSR フラグの計算を実際に読まれるまで遅延する。オペランドと演算種別を保存し、条件分岐等でフラグが参照された時点で再計算する。Cortex-M0+ の Thumb 命令は大半がフラグを常に更新するため、x86 エミュレータほどの効果は期待しにくいが、C/V フラグの再計算スキップは有効な可能性がある。

**JIT コンパイル**: ホットなベーシックブロックをネイティブコード（または WASM モジュール）にコンパイルする。ネイティブターゲットでは cranelift や dynasm-rs が利用可能。WASM ターゲットでは `WebAssembly.compile()` による動的モジュール生成が利用可能だが、コンパイルレイテンシとの兼ね合いで適用粒度の検討が必要。

### 12.2 WebAssembly ターゲットでの制約

WASM をプライマリターゲットとするため、ネイティブエミュレータで一般的な最適化手法に制約がある場合がある。

- **Computed goto**: WASM には相当する機能がない。`br_table` (Rust の `match` がコンパイルされる先) が利用可能なディスパッチ機構。
- **Fastmem (mmap)**: WASM の linear memory にはページフォルトハンドラや仮想メモリマッピングがなく、ゲストメモリの直接マッピングは不可。アドレスデコードは明示的に行う必要がある。
- **JIT**: WASM コードメモリは不変だが、`WebAssembly.compile()` で動的に WASM モジュールを生成・インスタンス化する方法が利用可能。ブラウザの WASM コンパイラパイプラインのレイテンシがあるため、適用粒度 (ベーシックブロック単位 vs ホット関数単位) の検討が必要。
- **有効な手法**: デコードキャッシュ、バッチ実行、ベーシックブロックキャッシュ、遅延フラグ評価、レジスタのローカル変数化は純粋な Rust データ構造で実装でき、WASM でも同等の効果が期待できる。

### 12.3 マルチコア・マルチスレッド化との関係

§5.1 の実行段階 (Stage 1 → 2 → 3) との関係:

- **コアローカル最適化** (デコードキャッシュ、ベーシックブロック、遅延フラグ): 各コアが独立に持つため、Stage 2/3 でもそのまま使える。
- **バッチ実行**: Stage 2 (デュアルコア) では「他コアからの SRAM 書き込み」や「SIO スピンロック」がバッチ中断条件に追加される。基盤は Stage 1 と共通。
- **デコードキャッシュ無効化**: Stage 2 では一方のコアが SRAM に書き込んだとき、もう一方のコアのキャッシュも無効化する必要がある。Stage 3 (WebWorker) では Worker 間の通知プロトコルが必要になる。

## 13. 正しさの検証と TDD 戦略

### 13.1 実装より先にテスト基盤を作る

Coding AI Agent 前提の開発では、テストは「実装の後から追加するもの」ではなく、「仕様を固定し、実装を誘導するための基盤」として最初に整備する。

- テスト fixture: テスト層ごとに適した形式で、期待動作を宣言的に記述できるようにする (詳細は 11.4)。
- Test harness: 仮想時間を明示的に進められるようにする。
- Trace recorder: UART bytes、GPIO transitions、IRQ などを記録できるようにする。
- Diff runner: 自作実装、既存実装、実機を同じ fixture で比較できるようにする。

### 13.2 テストの層

- CPU 単体テスト: 1 命令実行、レジスタ、フラグ、PC 更新。
- ペリフェラル契約テスト: CPU を介さず、レジスタ read/write + 仮想時間で検証する。
- PIO 単体テスト: 命令意味論、stall/resume、同時刻 GPIO 競合。
- ボードプロファイルテスト: Pico 固定配線の検証。
- Firmware integration test: 小さい ELF を流して UART / GPIO / memory を確認する。
- HIL test: 実機 Pico を使い、シミュレータとの差分を確認する。

この構造により、失敗時に「どこが壊れたか」を局所化しやすくなる。

### 13.3 Property Based Test

Property Based Test は、エミュレータのような状態機械に特に有効である。ただし、何にでも適用するのではなく、局所的な純粋ロジックや小さい状態遷移系に重点的に使う。

- 効く対象: CPU 命令意味論、イベントキュー、FIFO、PIO 単体、回路グラフ変換、DAP 状態機械。
- 効きにくい対象: 長時間のフル統合テスト、重い UI テスト。
- 重要事項: 生成器はドメイン制約付きで手作りする。最大命令数、最大イベント数、最大仮想時間を必ず持つ。
- 運用: 反例は最小化し、そのまま通常の fixture に昇格させる。

### 13.4 テスト fixture フォーマット

テスト fixture はハイブリッド方式で管理する。テスト層によって記述の性質が異なるため、無理に統一 DSL を作らず、共通部分だけを揃える。

- CPU 命令テスト: 外部データファイルで記述する。初期レジスタ状態、メモリ内容、実行する命令、期待されるレジスタ・フラグ・メモリの変化を宣言的に書く。AI Agent が大量のテストケースを自動生成しやすい形式とする。具体的なフォーマットは Phase A で決定する。
- ペリフェラル契約テスト以上: Rust マクロベースで記述する。proptest との統合、型安全性、IDE の補完を活用する。
- 統合テスト: 小さな ELF バイナリと、期待 trace (UART 出力、GPIO 遷移等) を記述したデータファイルの組み合わせで構成する。

全テスト層に共通するのは「仮想時間付きイベントシーケンス」のフォーマットだけであり、ここだけを統一する。

### 13.5 決定性リプレイ

エミュレータの決定性を検証・活用するために、外部入力の記録と再生の仕組みを Phase A の trace recorder と一体で設計する。

- すべての外部入力 (UART 受信データ、GPIO 入力、ボタンイベント) に仮想タイムスタンプを付けてログに記録する。
- リプレイ時は、このログから同じ仮想タイムスタンプで入力を注入する。
- 同じ入力ログに対して、同じ出力 trace が得られることが決定性の検証条件となる。
- 初期はテスト用 fixture としてのリプレイに限定し、UI からのリプレイ操作は後回しにする。

### 13.6 参考にすべきテスト手法

- QEMU qtest 的な、CPU を介さずデバイスを叩ける契約テスト。
- 小さな firmware fixture を CI で回す、エミュレータ統合テスト。
- 実機 Pico との HIL 比較。最低限 UART、メモリダンプ、ブレークポイント到達を比較する。

## 14. 実装フェーズ案

フェーズは直列順ではなく依存関係に基づく。同一 Tier 内のフェーズは並行して着手可能。

### 14.1 依存関係図

```
A → B → ┬─ C ✓ ──────────────────── H (観測系拡張)
         ├─ D ✓ → E ✓ → W (Web UI)
         │        └─ M (マルチボード RP2040)
         ├─ F (2コア)
         ├─ G (エミュレータ debug backend)
         └─ P (性能最適化)
                                      I (USB) ← B

AVR 系 (RP2040 と並行可能):
  AVR-0 (core/ リファクタ) ← E
  AVR-1 (AVR CPU コア) ← AVR-0
  AVR-2 (ATmega328P SoC) ← AVR-1
  AVR-3 (Arduino UNO ボード + CLI/WASM 統合) ← AVR-2, W
  AVR-4 (Timer 割り込み) ← AVR-2
  AVR-5 (ペリフェラル拡充) ← AVR-2

RP2350 系 (RP2040/AVR と並行可能):
  R-0 (基盤: GpioSnapshot u64, peripheral-ip, rp2350/rp-pico2/ スケルトン) ← B
  R-1 (Cortex-M33 CPU: Thumb-2, DSP, 例外モデル) ← R-0
  R-1.5 (Hazard3 RISC-V CPU: RV32IMAC + Xh3) ← R-0 [R-1 と並行可能]
  R-2 (RP2350 SoC: ARM+ARM dual-core, バス, ペリフェラル) ← R-1
  R-3 (RISC-V SoC: mixed-core, litmus test) ← R-1.5, R-2
  R-4 (拡張ペリフェラル: PIO x3, DMA 16ch, FPU, HSTX, コプロセッサ) ← R-2
  R-5 (セキュリティ: TrustZone, MPU, OTP, ブート ROM) ← R-2
```

### 14.2 完了済みフェーズ

- Phase A: テスト基盤、仮想時間 harness、trace recorder、決定性リプレイ基盤、テスト fixture フォーマット。
- Phase B: 1スレッド 1コアの RP2040 コア、BusAccessor trait と SimpleBus、メモリマップ、NVIC、UART、タイマ、SIO、クロックスタブ、CLI ツール (essiun-cli)。
- Phase C: PIO を同一 worker 内の独立スケジューラとして実装。DMA をグローバルスケジューラのサブシステムとして実装。DREQ 連携。
- Phase D: Pico ボードプロファイル。LED、flash、BOOTSEL、USB attach。
- Phase E: 外部回路バックエンド。回路グラフモデル、接続テーブルコンパイラ、デバイスランタイム (essiun-circuit クレート)、PicoSystem 統合。

### 14.3 進行中フェーズ

| Phase | 内容 | 依存先 | 並行可 | 状態 |
|---|---|---|---|---|
| F | 2コア: Core struct、SIO コア間 FIFO、HW スピンロック、マルチコア boot protocol、WFE/SEV 実装済み。残り: ArbitratedBus、active exception priority tracking (nested IRQ) | B | G, W, M | WIP |
| P | 性能最適化: ペリフェラルアイドルスキップ、デコードキャッシュ実装済み。バッチ実行・ベーシックブロックキャッシュ等を継続 | B | F, G, W, M | WIP |

### 14.4 未着手フェーズ

| Phase | 内容 | 依存先 | 並行可 |
|---|---|---|---|
| G | デバッグ・ログ連携: ブラウザ内 defmt/RTT、GDB/LLDB デバッグ、probe-rs エコシステム接続。§9 参照 | B | F, W, M |
| W | Web UI: 回路エディタ、WASM ブリッジ、Sim/Hardware mode 切替 | E | F, G, M |
| M | マルチボード RP2040: 単純な RP2040 ボード (Seeeduino XIAO RP2040 等) | D | F, G, W |
| H | 観測系拡張: capture/export は W 非依存、waveform view は W 依存。Sim mode のみ対象 | C | I |
| I | USB デバイスエミュレーション (CDC、HID 等)。ROM フルブートのサポート | B | H |
| AVR-0 | core/ リファクタリング: SubsystemKey newtype、WriteKind 移動、BoardSystem trait、GPIO_COUNT パラメータ化、ProfileCounters 汎化 | E | F, G, W |
| AVR-1 | AVR CPU コア: AvrCpuState、命令デコーダ (~130 命令)、エグゼキュータ、TOML フィクスチャテスト | AVR-0 | F, M |
| AVR-2 | ATmega328P SoC: Harvard メモリマップ、GPIO (PORTB/C/D)、USART0 TX、割り込みエントリ/リターン、Atmega328pSystem | AVR-1 | F, M |
| AVR-3 | Arduino UNO ボード + CLI/WASM 統合: ArduinoUnoSystem、ボード SVG、フロントエンド対応 | AVR-2, W | F, M |
| AVR-4 | Timer: Timer0 (8-bit)、Timer1 (16-bit)、Timer2 (8-bit)、タイマー割り込み | AVR-2 | AVR-3, AVR-5 |
| AVR-5 | ペリフェラル拡充: USART0 RX、SPI、TWI、ADC、EEPROM、Intel HEX サポート | AVR-2 | AVR-3, AVR-4 |
| R-0 | 基盤: GpioSnapshot u64 化、peripheral-ip クレート (PL011)、rp2350/rp-pico2/ スケルトン | B | R-1, R-1.5 |
| R-1 | Cortex-M33 CPU: Thumb-16/32 デコーダ、DSP 命令、ARMv8-M 例外モデル、TOML フィクスチャ | R-0 | R-1.5, R-2 |
| R-1.5 | Hazard3 RISC-V CPU: RV32IMAC + Xh3、riscv-tests/riscv-arch-test 統合 | R-0 | R-1, R-2 |
| R-2 | RP2350 SoC (ARM+ARM): SystemBus、SRAM 520KB、SIO、NVIC、UART、Timer、GPIO、コプロセッサ stub、SoC contract test | R-1 | R-3, R-4, R-5 |
| R-3 | RISC-V SoC + mixed-core: Hazard3 接続、IRQ 配線、SoC contract test (混在 ISA litmus) | R-1.5, R-2 | R-4 |
| R-4 | 拡張ペリフェラル: PIO x3 (新命令)、DMA 16ch、FPU、HSTX、GPIOC/DCP/RCP 完全実装 | R-2 | R-5 |
| R-5 | セキュリティ: TrustZone、MPU、OTP、ブート ROM | R-2 | |

### 14.5 Phase G サブフェーズ

Phase G は3つの独立した目標を支える debug/logging integration 群を構築する。詳細は §9 参照。

| Sub | 内容 | 依存 | 目標 | マイルストーン |
|-----|------|------|------|--------------|
| G-1 ✓ | DebugTarget 内部 API + 実行制御。アーキ非依存 trait、小バッチ分割実行ループ、halt_requested（命令境界）、reset API、dual-core thread/core モデル | B | 全目標の基盤 | |
| G-2 ✓ | ARM debug semantics 層。ARM 固有レジスタマップ、XML target description、LLDB qProcessInfo/qRegisterInfo | G-1 | 目標2 | |
| G-3 ✓ | GDB RSP server (gdbstub 0.7.x)。共通 transport + ARM arch description。GDB/LLDB 接続基本動作 | G-2 | 目標2 | GDB/LLDB デバッグ可能 |
| G-4 ✓ | ARM debug fabric emulation。CoreDebug (DHCSR, DCRSR, DCRDR, DEMCR)、FPB/BPU。core/src/arm/ に共通化 | G-1 | 目標3 の基盤 | |
| G-5 ✓ | RTT: SEGGER RTT control block 解釈 + ring buffer reader (core/ に配置、アーキ非依存)。CLI `--rtt` でポーリング読み出し + read_offset ライトバック。rtt-target ファームウェアで E2E 検証済み | G-1 | 目標1 の基盤 | |
| G-6 ✓ | defmt decode: defmt-decoder 1.1.0 統合。ELF から defmt テーブル抽出、RTT channel 名 "defmt" 判定、rzcobs recovery。defmt-rtt ファームウェアで E2E 検証済み | G-5 | 目標1 | CLI で defmt ログ表示 |
| G-7a ✓ | BMP remote TCP server: BMP V3 プロトコル、SWD wire-level emulation、ADIv5 高レベルコマンド、non-blocking 実行ループ。`probe-rs info` と `probe-rs attach` が動作。E2E テスト済み | G-4 | 目標3-B | probe-rs attach 成功 |
| G-7b ✓ | BMP remote: `probe-rs run` E2E 動作。AIRCR SYSRESETREQ 処理、VTOR/SCS レジスタルーティング、DHCSR ステートマシン修正（step 後の C_HALT 同期、C_DEBUGEN clear による Debug state exit）、PC thumb bit クリア、custom chip definition (XIP/SRAM を RAM としてマップ、vendor sequence 回避)。RTT 出力確認済み | G-7a | 目標3-B | probe-rs run 成功 |
| G-7c ✓ | BMP remote: probe-rs 経由の RTT/defmt 表示。probe-rs の RTT ポーリングが BMP MEM-AP 経由で RTT control block を読み書き。defmt decode は probe-rs 側で実行。G-7b の MEM-AP 実装で追加作業なしに動作。E2E テスト済み | G-7b, G-5 | 目標1+3 | probe-rs run で defmt ログ表示 |
| G-8 | essiun-probe crate: probe-rs Plugin (ProbeFactory 実装)。probe-rs Plugin API リリース後に着手 | G-4 | 目標3-A | probe-rs Session 接続 |
| G-9 ✓ | VSCode launch config テンプレート。`examples/vscode/launch.json` に cortex-debug (GDB RSP)、CodeLLDB、probe-rs (BMP) の3設定。`extensions.json` に推奨拡張。テストで JSON validity と設定内容を検証 | G-3 | 目標2 の UX | |

### 14.6 補足

- Phase E は「外部回路バックエンド」に限定。簡易回路 UI は Phase W に移管。
- Phase G は「3つの独立した目標を支える debug/logging integration 群」。G-3 完了で GDB/LLDB デバッグが動き（達成済み）、G-6 完了で CLI での defmt 表示が動く（達成済み、ブラウザ統合は Phase W）。G-7b 完了で `probe-rs run` が動く（達成済み）。G-7c 完了で probe-rs 経由の defmt 表示が動く（達成済み、MEM-AP 経由で追加実装不要）。G-8 で probe-rs Plugin 接続。
- DebugTarget trait はアーキ非依存のため、AVR は GDB RSP + AVR arch description で将来対応可能。RTT もアーキ非依存（SEGGER RTT はメモリ構造のみ）。
- Phase M の初期スコープは単純な RP2040 ボード。CYW43 経由 LED 等の複雑なボードは後回し。
- Phase H の実機 waveform capture は非目標。H は Sim mode のみを対象とする。
- Phase P はインタプリタ最適化から着手し、§12 に記載の手法を段階的に適用する。
- AVR-0 は RP2040 フェーズと並行して着手可能。core/ のリファクタリングは既存テストを通すことを前提とする。
- AVR-1 ～ AVR-5 は RP2040 の F/P/G/W と完全に並行可能。AVR 系と RP2040 系は独立して進められる。
- AVR-3 のフロントエンド統合は Phase W (Web UI) の進捗に依存する。CLI 統合は W に非依存。

重要なのは、性能最適化より先に、正しさを検証できるループを閉じることである。テスト基盤が整えば、AI Agent による実装も小さな差分に分解しやすくなる。

## 15. 実装時にまず参照すべき資料

- RP2040 datasheet: CPU、メモリマップ、PIO、SIO、割り込み、クロック、GPIO の仕様確認。
- Raspberry Pi Pico のボード資料: flash、LED、BOOTSEL、RUN、ピン配置の確認。
- gdbstub crate docs: GDB RSP server 実装、Target trait、arch description の参考。
- GDB Remote Serial Protocol 仕様: パケットフォーマット、feature negotiation、XML target description。
- probe-rs docs: DebugProbe trait、FakeProbe 実装パターン、RTT/defmt 連携の参考。
- ARM CoreSight デバッグアーキテクチャ: DHCSR, DCRSR, DCRDR, DEMCR, FPB の仕様。
- QEMU qtest の考え方: CPU 非依存のデバイステスト設計の参考。
- Property based testing ツールの docs (例: Rust の proptest): 反例最小化と回帰テスト固定化の参考。
- 必要に応じて既存実装 (例: rp2040 系エミュレータ) を比較対象として読む。ただし挙動の唯一の正解として盲信しない。
- RP2350 datasheet: CPU (Cortex-M33/Hazard3)、メモリマップ、PIO 新命令、DMA 新モード、HSTX、セキュリティの仕様確認。
- Raspberry Pi Pico 2 のボード資料: ピン配置、LED、BOOTSEL、USB-C の確認。
- ARMv8-M Architecture Reference Manual: Thumb-2 命令セット、例外モデル、TrustZone の仕様。
- RISC-V ISA Manual (Volume I/II): RV32IMAC 命令セット、特権アーキテクチャの仕様。
- Hazard3 リポジトリ (https://github.com/Wren6991/Hazard3): RISC-V CPU の RTL 実装参照、テストベンチ。
- riscv-tests (https://github.com/riscv-software-src/riscv-tests): ISA テストスイート。
- riscv-arch-test (https://github.com/riscv-non-isa/riscv-arch-test): 公式コンプライアンステスト。

## 16. 現時点の設計判断

- 実装言語は Rust とし、wasm-pack / wasm-bindgen で WebAssembly ビルドする。Property Based Test には proptest を使用する。
- ブラウザベースを維持しつつ、エミュレータ本体は WebAssembly 化する。
- 最初は JIT ではなく、WebAssembly 化したインタプリタを前提とする。
- CPU は 1スレッド 1コアから始め、次に 1スレッド 2コア、最後に 2 worker 2コアを検討する。
- PIO は別 worker ではなく、同じ worker 内の独立スケジューラとして始める。
- Pico は SoC の特殊ケースではなく、静的なボードプロファイルとして実装する。
- 外部回路は簡易回路 UI から動的に接続し、実行時には接続テーブルへコンパイルする。
- エミュレータのデバッグ連携は DebugTarget 内部 API を中心に構成する。GDB RSP server（gdbstub）を汎用 transport とし、probe-rs adapter を ARM 専用 addon として提供する。
- テスト基盤は最優先で先に作り、TDD と Property Based Test を前提に進める。
- ブートシーケンスはハイブリッド方式とする。通常はスキップし、オプションで ROM フルブートもサポート可能な構造にする。
- バスファブリックは trait (`BusAccessor`) で抽象化する。Phase B で `SimpleBus`、Phase F で `ArbitratedBus` を実装する。
- SIO は段階的に実装する。Phase B で CPUID、ハードウェア除算器、GPIO 直接制御、Phase F でコア間 FIFO とスピンロックを追加する。
- クロックシステムは初期段階では同一仮想クロック + PLL スタブとし、SDK の初期化コードが通ることを最低条件とする。
- USB は初期段階ではレジスタスタブとし、本格的なデバイスエミュレーションは専用 Phase で後日追加する。
- テスト fixture はハイブリッド方式とする。CPU 命令テストは外部データファイル、ペリフェラル以上は Rust マクロで記述する。
- 決定性リプレイは Phase A の trace recorder と一体で設計し、外部入力に仮想タイムスタンプを記録する。
- NVIC は Phase B でペンディング、優先度、PRIMASK、VTOR + RAM ベクタテーブルを実装する。テイルチェインは後回しにし、未実装によるスタック増加・遅延を既知の差異として扱う。
- SysTick / PendSV / SVCall は Phase B では PPB レジスタスタブのみ。本格実装は RTOS 対応時に行う。
- DMA は Phase C でグローバルスケジューラのサブシステムとして PIO と同時に実装する。Phase B では DMA レジスタ空間をスタブとする。同一時刻のタイブレークは CPU → DMA の固定順とし、SRAM バンクレベルの競合再現は Phase F の ArbitratedBus で扱う。DMA はペリフェラルかつバスマスターであるため、バスマスターとしてのアクセスには DMA 自身の MMIO を含まない専用バスアクセサ (`DmaBus`) を使用する。Phase C の DREQ 対象は PIO と UART のみとし、SPI DREQ は SPI モジュール実装時まで延期する。
- Phase C の GPIO 関連スコープ: IO_BANK0 の FUNCSEL のみ使用する。IO override (OUTOVER, OEOVER, INOVER, IRQOVER) および PADS_BANK0 の電気特性は Phase C の非目標とする。
- CLI ツールは Phase B と同時期にテスト補助ツールとして導入する。ブラウザ UI の代替ではなく、テスト・CI 向けの軽量ハーネスとして位置づける。入力形式は ELF、raw バイナリ、UF2 に対応する。v1 では CLI フラグベースの簡易アサーションとし、将来 Event / TraceDiff が成熟した段階で fixture 駆動に移行する。
- ボードプロファイルは差し替え可能な構造とし、Pico 以外の RP2040 ボードにも対応する。
- RP2040 以外の SoC として ATmega328P (AVR) を追加し、Arduino UNO ボードをサポートする。§10 参照。
- マルチアーキテクチャ対応の抽象化ポイントは BoardSystem trait (ボードレベル)。CPU trait は作らない。§10.6 参照。
- RP2040 固有の概念 (WriteKind, SubsystemId enum) は rp2040/ クレートに移動し、core/ を SoC 非依存に保つ。
- 実装フェーズは直列順ではなく依存関係に基づき、並行着手可能なフェーズを明示する。
- Phase G はエミュレータの debug backend（DebugTarget API、GDB RSP、probe-rs adapter）に限定する。実機接続は別フェーズとして将来追加する。
- デコードキャッシュは direct-mapped (4096 エントリ、PC >> 1 でインデックス) とする。SRAM への書き込み検出時に全エントリを無効化する（保守的だが実装が単純で安全）。
- バッチ実行は、全ペリフェラルの next_due tick を基に「CPU のみ実行して安全なステップ数」を決定する設計とする。
- LTO + codegen-units=1 環境ではコードレイアウト変更が命令キャッシュアラインメント経由で性能に影響するため、最適化の追加・削除は必ず criterion ベンチマークで効果を検証する。
- RP2350 (Pico 2) のデュアルアーキテクチャは CpuCore enum でコアごとに ARM/RISC-V を選択する。trait object ではなく enum dispatch。
- RP2040/RP2350 で完全に同一のライセンス IP (PL011, PL022, DW_apb_i2c) は peripheral-ip/ クレートに配置する。これらは業界標準の汎用 IP であり RP2xxx 固有ではない。
- peripheral-ip/ の trait は MmioRegisterBlock / InterruptSource / DreqSource の 3 つに分離する。SoC glue (drain_tx, inject_rx 等) はクレートに入れない。
- RP カスタムペリフェラル (Timer, PWM, ADC) は RP2040/RP2350 間で差分があるため、各 SoC クレートに独自実装する。
- Cortex-M33 は M0+ デコーダの拡張ではなく新規実装とする (Thumb-2 の 32bit エンコーディング空間が根本的に異なるため)。
- Hazard3 RISC-V の検証には riscv-tests、riscv-arch-test、および OSS の Hazard3 Verilog シミュレーション (optional) を活用する。
- TrustZone/MPU は初期スタブとし、必要になった段階で実装する。カスタムコプロセッサ (GPIOC/DCP/RCP) は最小 stub から段階的に実装する。

## 17. 次のアクション

以下は Phase A に相当する、最初に着手すべき項目である。

- CPU 命令テスト用の外部データファイルフォーマットを決定する。
- 仮想時間付き test harness を実装する。
- trace recorder と決定性リプレイ基盤を実装する。
- ペリフェラル契約テスト用の Rust マクロを設計する。
- BusAccessor trait の API を設計する。
- CPU 命令テスト (ARM Cortex-M0+ の基本命令) を外部データファイルで書き始める。

テスト基盤が整った段階で Phase B (CPU コア、SimpleBus、メモリマップ、UART、タイマ、SIO、クロックスタブ) の実装に進む。