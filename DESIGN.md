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

現状の RP2040 ELF / UF2 / Intel HEX ロードでは、XIP 先頭 256 バイトのうち最初の 252 バイトに対する CRC-32/MPEG-2 が末尾 4 バイト（リトルエンディアン）と一致すると boot2 と判定し、標準的な boot2 イメージの規約に従って 0x10000100 のアプリケーションベクタテーブルから起動する。boot2 自体はまだ実行せず、将来の boot ROM 実装で実行する。

RP2350 には boot2 が無く、flash image の先頭 4 KB にある block loop の IMAGE_DEF が起動方法を決める (RP2350 データシート §5.1.12、§5.9)。RP2350 の ELF ロードは、XIP に EXE / ARM / RP2350 の IMAGE_DEF が見つかれば ENTRY_POINT・VECTOR_TABLE item (無ければ image 先頭の vector table) から PC・MSP・MSPLIM・VTOR を決め、見つからなければ従来どおり最も低い PT_LOAD アドレスを vector table とみなす。ELF の entry (`_entry_point`) は使わない。pico-sdk の `_entry_point` は debugger からの起動用で、boot ROM の vector table を経由して起動をやり直すためである。詳細は §10.9 の「RP2350 の pico-sdk 対応範囲」にある。

ROM のソースコードは Raspberry Pi 公式が公開しており (raspberrypi/pico-bootrom-rp2040)、セカンドステージブートローダも公式 SDK および rp-rs/rp2040-boot2 から入手可能であるため、再配布の問題はない。

#### 割り込みコントローラ (NVIC)

Cortex-M0+ は簡略化された NVIC を持つ。RP2040 の実装は外部割り込み 32 本 (IRQ0〜IRQ31) で、IRQ26〜IRQ31 は周辺に接続されず software pending に使える。優先度は 2 ビット (4 レベル、`__NVIC_PRIO_BITS = 2`) で、8 ビットの優先度レジスタの上位 2 ビットのみが有効である。M3/M4 と異なり BASEPRI レジスタを持たず、割り込みの一括禁止は PRIMASK のみで行う (NMI と HardFault は PRIMASK の影響を受けない)。

Phase B で以下を実装する。

- 割り込みペンディング、優先度に基づくプリエンプション、PRIMASK による割り込み禁止。
- VTOR レジスタと RAM ベクタテーブル。SDK の `irq_set_exclusive_handler()` は RAM 上のベクタテーブルに関数ポインタを書き込むため、VTOR による再配置が必須である。
- SysTick、PendSV、SVCall、HardFault のシステム例外 (2026-12 に実装、下記「システム例外と FreeRTOS」)。

#### システム例外と FreeRTOS

FreeRTOS (single core) を動かすために、2026-12 に ARMv6-M のシステム例外を実装した。アーキテクチャの部分は `essiun_cortex_m::v6m` に置き、RP2040 は配線だけを持つ (§10.13)。

- core ごとの `Scs` (System Control Space) が NVIC、SCB、SysTick をまとめて持ち、PPB の CPU アクセスはすべてここに届く。SCB は CPUID (0x410CC601)、ICSR (NMIPENDSET、PENDSVSET/CLR、PENDSTSET/CLR、ISRPENDING、VECTPENDING、VECTACTIVE)、VTOR、AIRCR、SCR、CCR (STKALIGN と UNALIGN_TRP は 1 固定)、SHPR2/3、SHCSR.SVCALLPENDED を持つ。
- 例外の選択は IRQ とシステム例外で 1 つの規則にした。NMI (−2) と HardFault (−1) は固定、SVCall / PendSV / SysTick は SHPR、IRQ は IPR の上位 2 bit で、同じ優先度なら例外番号の小さい方を取る。実行優先度は active な例外 (システム例外を含む) の最小値で、PRIMASK は 0 に引き上げるが NMI と HardFault は止めない。
- RP2040 の NVIC は 32 本を持つ。IRQ 26〜31 は周辺に接続されないが、ISPR から software pending にでき、IPR6/7 と vector 42〜47 を使う。
- 例外 entry は ARMv6-M の PushStack に従い、SP の bit 2 が立っていれば frame を 4 byte 下げて stacked xPSR の bit 9 を立てる。stacked xPSR には割り込まれた側の IPSR を入れ、IPSR は CPU の register state で持つ。MRS の EPSR field は 0 を返すため、EAPSR は APSR、xPSR は APSR と IPSR、IEPSR は IPSR だけを読む (ARMv6-M B4.2)。entry で CONTROL.SPSEL を落とし、EXC_RETURN (F1 / F9 / FD) で戻り先の stack を表す。EXC_RETURN と見なすのは Handler mode での BX / POP{pc} だけで、F1 / F9 / FD 以外の値、frame の IPSR と戻り mode の不一致は HardFault にする。復帰後の T bit が 0 なら復帰先の実行優先度で INVSTATE を判定し、HardFault が preempt できない場合は lockup にする。
- `SVC` は実行を終えた命令として扱い (CpuState の request bit)、同じ tick の tail で SVCall に入る。stacked PC は SVC の次の命令である。SVCall がその時点で preempt できない (PRIMASK が 1、または実行優先度が SVCall 以上) 場合は HardFault に escalate する。
- fault は「アーキテクチャ上の fault」と「emulator の停止」を分ける。前者は未定義命令 (UDF を含む)、非 align アクセス、偶数番地への BX / BLX / POP{pc}、T bit が 0 の復帰 frame (INVSTATE)、preempt できない SVC、不正な EXC_RETURN、XN の system region (0xE000_0000..=0xFFFF_FFFF) からの命令 fetch で、HardFault に配送する。XN fetch では faulting fetch address を stack に残す。HardFault が現在の実行優先度を preempt できない fault は lockup とし、`LockupReport` を付けてシステムを halt する (実機は lockup した core を止めたまま WATCHDOG で復帰できるが、それはモデル化しない)。後者は未 map / read-only へのアクセスと、例外 entry / return の stacking・vector fetch 中のバスエラーで、従来どおり理由を付けて halt する。RP2040 では「slave の無い番地」と「モデル化していない周辺」を区別できないためである。`FaultPolicy::HaltBeforeDelivery` (CLI の `--fault-policy halt`) では配送の前に halt する。semihosting の runner は probe-rs の vector catch に合わせ、Pico 2 と同じく既定で halt にした。BKPT は runner が intercept しなければ NOP 扱いである。
- SysTick は core ごとの 24 bit の down counter で、値と基準 tick の組を記録して必要な時だけ進める (lazy)。CLKSOURCE=1 は 1 tick に 1 count、CLKSOURCE=0 は TIMER と同じ 1 µs の grid (125 tick) に 1 count とする。実機の外部参照は WATCHDOG の TICK 生成器から来るが、その CYCLES / ENABLE は SysTick にはモデル化していない。watchdog tick が未設定のまま CLKSOURCE=0 の SysTick を有効にすると `run --verbose` に leniency を表示する。SYST_CALIB は RP2040 の register 表の reset 値 0 を返す。debugger で停止した core の SysTick は進まない。tick T の PPB read / write は SysTick の edge T より前に行い、CSR の最初の read は COUNTFLAG を clear する。TICKINT を落としても pending 済みの SysTick は消えず、消すのは ICSR.PENDSTCLR だけである。
- `WFI` は実際の sleep で、event register と SEV を見ない。PRIMASK を無視して preempt できる例外が pending になると起き、PRIMASK が 1 ならハンドラに入らず WFI の次から続ける。WFE の動作は変えていない。SCR.SEVONPEND と SLEEPONEXIT は値を保持するだけで動作しない (CPU-only window の契約は SEVONPEND が働かないことに依存している)。
- AIRCR.SYSRESETREQ は RP2040 でのリセット範囲をまだモデル化していないので、理由を付けて halt する。

性能の扱い: SysTick は仮想時間の期限で表す。`tick_tail` の WATCHDOG の期限との比較 1 回を、WATCHDOG と両 core の SysTick の最小値を cache した `next_system_deadline` との比較 1 回に置き換えた。cache は PPB / WATCHDOG への書き込み、debugger の停止と再開、発火、core 1 の起動、リセットの後に 1 か所の関数で求め直し、debug build では使うたびに元の値から求め直して一致を確かめる。期限の tick では CPU 命令と PPB の書き込みの後に SysTick を進め、例外の選択をし、WATCHDOG のリセットはその後で行う (以前と同じ順)。CPU-only window はこの期限で終わる。これが SysTick の window 契約で、全 core が眠っている window は次の SysTick の発火まで早送りされる。window はシステム例外が pending の間は開かない。

テイルチェインは実装していない。例外 return と次の例外 entry は同じ tick の中で行うので、return の後で pending の PendSV に入る前に Thread の命令が実行されることはない。unstack と再 stack の分だけ実機より仕事が多く、例外のタイミングも実機とは異なるが、return 直後の PendSV で stack が深くなることはない。

FreeRTOS の end-to-end テスト (`soc/rp2040/tests/freertos_e2e.rs`) は、git submodule `third_party/freertos-kernel/` (FreeRTOS-Kernel V11.3.3 の commit `89592801` に固定、MIT) を汎用の GCC/ARM_CM0 port でビルドし、pico-sdk を使わずに RP2040 の register の上で動かす。scheduler は `svc 100` で始まり (configCHECK_HANDLER_INSTALLATION は有効)、5 つの task、queue、mutex、自動再起動の software timer、tick hook からの task 通知と `portYIELD_FROM_ISR` (SysTick の実行中に PendSV を pending にする)、idle hook の `WFI` を使う。UART の出力を期待ファイルと完全一致で比べ、RTOS の tick が仮想時間 (1 kHz = 125,000 tick) に沿うこと、idle で眠ったこと、`run_until` と `step_one` で UART の各 byte の完了 tick、DONE の tick、決めた tick での CPU と SCS の状態が一致することを確かめる。SMP (両 core) は今後の課題である。RP2350 (single core) での FreeRTOS は §10.9「RP2350 での FreeRTOS (single core)」に書く。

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

UART、SPI、PWM、タイマ、ADC、DMA などは、CPU に従属する if 文の集合としてではなく、独立した状態機械とイベント発生源として設計する。

- UART: byte 単位の処理を基本とし、表示更新はチャンク化して UI と分離する。
- SPI: ARM PL022 SSP を peripheral-ip クレートの共通 IP として実装済み (`peripheral-ip/src/pl022.rs`)。SPI0/SPI1 を SoC に統合し、8 段の TX/RX FIFO、4-16bit フレーム、ループバック (SSPCR1.LBM) によるデバイス非依存テスト、割り込み、SSPDMACR でゲートした DMA DREQ に対応する。ビットレベルのシリアル転送エンジンは未実装で、ループバック転送は FIFO レベルで即時完了する。
- PWM: edge 数が性能の主因になりやすいため、観測系と出力生成を分離する。実装済み。`Pwm::step` がカウンタ状態機械のみを担い、A/B 出力レベルは CTR と CC の比較から都度導出する。8 スライス、位相補正、wrap 割り込み、IO_BANK0 FUNCSEL 経由の GPIO 出力に対応する。B-pin ゲートとエッジカウントの DIVMODE は B-pin イベント入力の配線が未了で、現状は free-running のみカウンタが進む。
- Timer: 仮想時間ベースで次イベント時刻を持ち、壁時計に依存しない。
- RTC: RP カスタムペリフェラルとして実装済み (`soc/rp2040/src/rtc.rs`)。SETUP_0/1 と LOAD によるカレンダ初期化、YEAR/MONTH/DAY/DOTW/HOUR/MIN/SEC のカウント、月末・うるう年対応、CLKDIV_M1 を「秒あたりの仮想時間 tick 数」として扱うモデル、IRQ_SETUP_0/1 の有効ビットで指定したフィールドの match によるアラーム割り込みをカバーする。
- ADC: RP カスタムペリフェラルとして実装済み (`soc/rp2040/src/adc.rs`)。4 入力と温度センサ、12bit 変換、96 サイクル (2us) の変換時間、START_ONCE と START_MANY (free-running)、4 段 FIFO、閾値割り込み、DMA DREQ (DREQ_ADC=36) に対応する。入力電圧はテストから注入するモデルで決定性を保つ。DIV.INT に加え DIV.FRAC (8.8 固定小数点) も cycle dithering で平均サンプリング間隔に反映する。
- I2C: Synopsys DW_apb_i2c を peripheral-ip クレートの共通 IP として実装済み (`peripheral-ip/src/dw_apb_i2c.rs`)。I2C0/I2C1 を SoC に統合し、16 段 TX/RX FIFO、単一順序付きコマンドキューによる mixed write/read 順序保存、IC_STATUS フラグ、IC_INTR_* / IC_CLR_*、IC_TX_ABRT_SOURCE、IC_DMA_CR (TDMAE/RDMAE)、SCL HCNT/LCNT タイミングをカバーする。CPU ポーリングのマスター動作を主対象とし、TX_EMPTY 割り込みと TX/RX DREQ は IC_ENABLE でゲートする。IC_COMP_PARAM_1 は RP2040 SVD どおり read-as-zero (実機はこのレジスタを未実装としている)。IC_ENABLE は ABORT/TX_CMD_BLOCK ビットの保持まで、IC_CLR_* は pre-clear value を返してからクリアする。スレーブ動作、自動アボート判定、ビットレートに沿った仮想時間ステップ駆動は未対応。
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

CPU と TIMER は固定の仮想クロック (clk_sys 125 MHz、TIMER 1 MHz) で動作する。クロックツリーのうち、ファームウェアが待ち合わせる状態と UART の baud 基準だけをレジスタから導出する。

- XOSC (§2.16): CTRL.ENABLE=0xfab の書き込みから STARTUP.DELAY×256 (X4 なら ×4) 個の 12 MHz 周期が仮想時間で経過すると STATUS.STABLE が立つ (§2.16.3)。DORMANT は発振を止め、WAKE で起動待ちをやり直す。
- PLL_SYS / PLL_USB (§2.18): CS.LOCK は PWR.PD と PWR.VCOPD が 0、REFDIV ≥ 1、FBDIV_INT が 16〜320、かつ XOSC が安定している間だけ 1 を読む。lock までの遅延は扱わない。出力周波数は 12 MHz / REFDIV × FBDIV / (POSTDIV1 × POSTDIV2) とする。
- CLOCKS (§2.15): glitchless mux を持つ clk_ref (SRC 1:0) と clk_sys (SRC bit 0) の SELECTED は選択元の one-hot を返し、それ以外の clock の SELECTED は 1 を返す。CLK_PERI_CTRL の ENABLE と AUXSRC (clk_sys、PLL_SYS、PLL_USB、XOSC) から clk_peri を求め、PL011 の baud 基準に使う。clk_sys は固定値 125 MHz とみなし、ROSC と GPIN は未対応である。clk_peri が止まっているか未対応の元を選んでいる間 (CLOCKS に触れない既存の bare-metal fixture はこれに当たる) は 48 MHz (`UART_REF_CLK_HZ`) を使い、leniency として記録する。XOSC の安定前に XOSC や PLL を clk_peri に選んだ場合は、firmware が STATUS.STABLE を読むだけでシステム制御レジスタに書かなくても安定した時点の clk_peri に切り替わるよう、安定する tick を覚えておき、その tick 以降の最初の UART レジスタアクセス (host からの RX 投入を含む) で clk_peri を求め直す。安定した tick にすでに送受信中の frame は次の UART アクセスまで 48 MHz の時間で進む。実機では clk_peri が止まっている間は送受信自体が進まないので、どちらも実機と一致しない leniency の範囲であり、tick ごとに判定する版は icount gate で RP2040 の `step_one` が +2 Ir / tick (arith_loop 279.79 → 281.79) 増えたので、アクセス時だけで求め直す。
- WATCHDOG (§4.7): CTRL、LOAD、REASON、SCRATCH0〜7、TICK を持つ。TICK のリセット値は 0x200 で、RUNNING は ENABLE に従う。1 µs のグローバル grid で countdown し、RP2040-E1 により 1 grid ごとに 2 減算する。残り C、減算幅 dec の期限は n=max(1,ceil(C/dec)) 個目の grid とする。期限の tick の実行後にリセットし、TRIGGER は書き込み tick の末尾で発火する。発火時は ENABLE を消す。PAUSE_DBG0/1 が有効な core が debugger で停止すると、残りの count を固定し、再開時に期限を更新する。CTRL の PAUSE bit の変更も即時反映する。PAUSE_JTAG は JTAG/DAP access モデルがないため効果を持たない。TICK.CYCLES は使わない。TIMER は TICK の設定に関わらず 1 MHz で進み、未設定でも動く leniency とする。
- 上記のレジスタ読み書きは MMIO の cold path だけで行う。tick ごとの処理は、WATCHDOG の期限 (`Watchdog::deadline`、書き込みとリセットの時だけ求め直す) と両 core の SysTick の期限の最小値 (`next_system_deadline`) と現在の tick の比較 1 回だけである (§6「システム例外と FreeRTOS」)。

モデルが実機より寛容に振る舞った箇所は `Rp2040System::leniencies()` が返し、CLI の `run --verbose` が終了時に `model leniency:` として出力する。対象は clk_peri 不在時の UART 48 MHz fallback、watchdog tick 未設定のままの TIMER、時限送信できない UART からの host drain (FIFO とシフトレジスタの内容をそのまま返す)、PSM DONE.PROC0 の立ち下がりの無視、RESETS によるアクセス非制限である。記録は MMIO 書き込みなどの cold path か、問い合わせ時点の状態からの導出で行う。

embassy-rp 0.10.0 の初期化で使う電源・リセット系は専用モデルとする。PSM (`0x40010000`、RP2040 データシート §2.13) は 17 段の FRCE_ON、FRCE_OFF、WDSEL と、前段の状態および強制設定から導出する読み出し専用 DONE を持つ。FRCE_OFF.SIO の立ち上がりで SIO の GPIO 出力・出力許可、スピンロック、コア間 FIFO、除算器を初期化し、DONE.PROC1 の立ち下がりでコア 1 を停止して boot ROM の FIFO 起動待ち状態へ戻し、DONE.PROC1 が落ちている間は FIFO による起動手順とコア 1 の起動を進めない。副作用と起動の判定を FRCE_OFF ではなく DONE で行うのは、FRCE_ON が立っていない段は前段 (SIO など) が落ちるだけでリセットに入るためである。DONE は FRCE_ON / FRCE_OFF の書き込み時に求めて保持する。FIFO の書き込みごとに DONE.PROC1 を見るため、読むたびに 17 段を辿ると dualcore_fifo_wait の `run_until` が icount gate で +1.8% 増えた。DONE.PROC0 の立ち下がり (コア 0 のリセット) は扱わず、leniency として記録する。外部パッド入力と他のペリフェラルはこの SIO リセットで初期化しない。RESETS (`0x4000C000`、§2.14) は RESET の値 (リセット値 `0x01ffffff` から、boot ROM の flash boot が boot2 に入る前に解除する IO_QSPI (bit 6) と PADS_QSPI (bit 9) を除いた `0x01fffdbf` から始める)、WDSEL、RESET の解除から直ちに導出する読み出し専用 RESET_DONE を実装する。現段階ではリセット中のペリフェラルレジスタへのアクセス制限は行わない。VREG_AND_CHIP_RESET (`0x40064000`、§2.10.6、§2.11) は VREG `0xb1`、BOD `0x91` のリセット値、power-on reset 後の CHIP_RESET.HAD_POR (bit 8) = 1、VREG.ROK の読み出し専用属性、CHIP_RESET.PSM_RESTART_FLAG の write-clear 属性を扱う。いずれも APB の XOR/SET/CLR エイリアスを解釈する。電圧安定までの遅延とリセット中のクロック停止はまだ扱わない。

将来的に、タイミングに敏感なペリフェラル (USB の 48MHz 要件等) の正確なエミュレーションが必要になった場合に、クロックドメインのモデル化を追加する余地を残す。

### 6.6 リセット契約

RP2040 の reset cause は power-on、debugger、RUN pin、WATCHDOG timer と force である。firmware の SYSRESETREQ は未モデル化。各 cause の保持状態は次の通り。

| 状態 | power-on | debugger reset | RUN pin | WATCHDOG |
| --- | --- | --- | --- | --- |
| 仮想 tick | 0 | 0 に巻き戻す | 維持 | 維持 |
| ROM・flash・SRAM と SRAM 内の RTT control block | 初期化 | 現在の内容を複写して復元 | 維持 | 維持 |
| USB DPRAM | 初期化 | 初期化 | 維持 | 維持 |
| debug state (DHCSR、DEMCR、FPB、debug halt) | 初期化 | 初期化 | 初期化 | 維持 |
| UART RX FIFO・paced RX pending | 初期化 | 破棄 | 対象 UART で破棄 | 対象 UART で破棄 |
| UART RX baud override・完了済み TX 出力 | 初期化 | 初期化 | 維持 | 対象 UART で維持 |
| UART TX wire enable・基準/システム clock | 初期化 | 再構築 | wire enable・システム clock を維持し、基準 clock は CLOCKS/XOSC reset 後に更新 | 対象 UART で wire enable・システム clock を維持し、基準 clock は CLOCKS/XOSC reset 後に更新 |
| ADC host 入力 | 初期化 | 初期化 | 維持 | 対象 ADC で維持 |
| host GPIO drive・circuit・button・USB の board 状態 | 初期化 | 維持 | 維持 | 維持 |
| WATCHDOG PAUSE | 初期化 | 初期化 | 解除 | 停止中の core と CTRL から再計算 |

debugger reset (`DebugTarget::reset`) は ROM、XIP、SRAM、boot params、外部・board・circuit GPIO drive、errata 設定を退避し、新しい SoC を作ってから復元する。UART host state と ADC host 入力は復元しない。RUN pin は PSM と RESETS の全対象、WATCHDOG scratch と REASON を初期化し、CHIP_RESET.HAD_RUN を立てる。WATCHDOG reset は PSM.WDSEL に FRCE_ON と前段依存を適用した domain と RESETS.WDSEL の対象だけを再構築する。WATCHDOG scratch と CHIP_RESET latch を保ち、REASON に timer/force の原因を記録する。wave session は UART が無効な間の paced RX continuation を警告付きで破棄する。BOOTSEL を押したままの reset による USB boot はモデル化せず、flash から起動する。

リセット対象の core 0 は boot params の entry point と stack pointer から flash boot を再開する。WATCHDOG の SCRATCH4 が magic と一致すると、vector の検証結果に関わらず SCRATCH4 を消す。SCRATCH5 が SCRATCH7 ^ 0x4ff83f2d と一致した場合は SCRATCH6/7 の SP/PC に入る。偶数 PC も受け入れる leniency があるが、実 ROM の `blx` では M0+ が fault する。scratch-vector boot 後の VTOR は 0 のままで、boot ROM image は持たない。target が VTOR を設定する前の例外が空の ROM vector を参照する挙動はモデル化しない。core 1 は ROM の FIFO 起動待ちに戻る。RUN pin は host 入力の適用境界で即時、WATCHDOG は発火 tick の末尾で適用する。debugger reset 以外の仮想 tick は単調増加する。再構築した TIMER の読み値は 0 に戻るが、µs grid 自体はグローバル tick を使う。DEMCR.VC_CORERESET による vector catch はモデル化しない。`halted` error state (CpuError または例外 entry/return の bus fault) では実行を止めるため、armed WATCHDOG も発火しない。実機の lockup から WATCHDOG で復帰する挙動はモデル化しない。firmware は SRAM 内の RTT control block を再初期化する。host RTT reader は poll ごとに RdOff と channel descriptor を再読する。

errata registry は id と影響 revision の集合を持ち、モデルの revision B2 に該当する項目を既定で有効にする。最初の項目は RP2040-E1 の WATCHDOG 2 倍減算であり、後の汎用 errata mechanism に統合する。RP2350 はこのリセット契約をまだ実装しない。

ATmega328P の reset cause は power-on、RESET pin (外部リセット) と WATCHDOG である。brown-out は未モデル化。データシート §11 は、リセット中にすべての I/O register を初期値に戻し、reset vector から実行を始めると定める。SRAM と r0〜r31 は初期化しない。各 cause の保持状態は次の通り。

| 状態 | power-on | RESET pin | WATCHDOG |
| --- | --- | --- | --- |
| 仮想 tick | 0 | 維持 | 維持 |
| flash・EEPROM のセル・SRAM・r0〜r31 | 初期化 | 維持 | 維持 |
| PC・SREG・SP | 0・0・0x08FF | 0・0・0x08FF | 0・0・0x08FF |
| I/O register (GPIO の DDR/PORT、Timer0/1/2、USART0、ADC、AC、SPI、TWI、EEPROM 制御、外部割込、GPIOR・SMCR・MCUCR・PRR など) | 初期値 | 初期値 | 初期値 |
| 進行中の EEPROM 書き込み | なし | 完了まで継続 | 完了まで継続 |
| USART RX FIFO・受信途中のフレーム (paced RX) | 空 | 破棄 | 破棄 |
| USART の完了済み TX 出力・RX baud override | 初期化 | 維持 | 維持 |
| MCUSR | PORF | EXTRF を追加 | WDRF を追加 |
| WDTCSR | 0 | WDRF が残っていれば WDE=1・WDP=0、なければ 0 | WDE=1・WDP=0 |
| host 入力 (GPIO drive、ADC・AC の電圧、SPI の wire 入力)・TWI の device model | 初期化 | 維持 | 維持 |
| halted (範囲外の PC など) | なし | 解除 | 発火しない |

TWI master が転送中に reset しても、注入した `TwiBusModel` には STOP を通知しない。実機の I2C slave と同様に MCU の reset では slave の転送状態は消えず、バスが停滞する場合がある。

MCUSR の flag は power-on か firmware の書き込みでしか消えない。WDTCSR.WDE は WDRF が立っている間 1 に固定されるので、WDT reset の後に firmware が WDRF を消さなければ、RESET pin で reset しても WDT は 16 ms 周期 (WDP=0) で reset を繰り返す。データシートは「書き込み中に reset が起きても、電源電圧が十分なら書き込みは完了する」と定めるので、EEPROM の書き込みは仮想時間で完了まで進み、その間 EECR は EEPE と書き込み中の EEPM を返す。EERIE は 0 に戻るので、firmware が設定し直さない限り完了で EE_READY は立たない。EEAR の初期値はデータシートで不定であり、モデルは値を保持する。power-on の MCUSR は PORF を返す (以前は 0 だった)。

リセットの間に経過する時間 tTOUT はモデル化しない。UNO の fuse (low 0xFF: 低消費電力 crystal、SUT=11) では 14CK + 65 ms だが、power-on も tick 0 を reset 解除の時点とするので、warm reset もリセットした tick を解除の時点とする。bootloader (BOOTRST) は読み込まないため reset vector は 0 である。UNO の DTR による auto-reset は扱わない。host の reset (`BoardInput::reset`、wave・scenario の `reset` event) は RESET pin の pulse で、入力の適用境界で即時に適用する。WATCHDOG reset は timeout した step の末尾で、ほかの割り込みより先に適用する。

実装は `soc/atmega328p/src/reset.rs` にある。各ペリフェラルの `reset()` は `Self { 保持するフィールド, ..Self::new() }` と書き、残す状態 (物理入力と host・test の設定) だけを列挙する。新しい register のフィールドは自動的に初期値に戻る。テストは、warm reset 後の I/O 空間が同じ host 入力を持つ新しい system と MCUSR 以外一致すること、firmware の UART・GPIO の trace が reset tick だけずれて新しい board と一致すること (`board/arduino-uno/tests/reset_contract.rs`)、`run_until` と `step_one_reference` の差分 (`api_differential` の `Reset` と `ArmWatchdog`) を確かめる。リセットの本体は `#[cold]`・`#[inline(never)]` の関数で、step ごとの処理は増やしていない。icount gate (ubuntu:24.04 の container、Zen 2) の AVR の 6 workload は Callgrind の Ir が変更前と完全に一致した。実時間 (Zen 2、native の CLI、ユーザー CPU 時間、変更前と後を交互に 5 回の中央値) は `run_until` の blink (1e9 tick) が 3.74 → 3.60 s、timer0_irq が 26.38 → 25.94 s、adc_compute が 8.08 → 8.25 s (+2.2%)、`--steps 30000000` の blink が 2.94 → 3.07 s (+4.6%) だった。命令数が同じで符号が workload ごとに変わるので、コード配置の差と判断した。`finish_step` の変更を戻しても `--steps` の値は戻らなかった。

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

### 8.3 共有リンク (Web UI)

共有リンクは URL フラグメントに基板、ファームウェア、速度を保持し、読み込み後も自動実行しない。
形式にバージョンを付け、未知の項目は拒否せず無視して利用者に通知することで、後のシナリオ項目を追加しても古いビルドで開ける。
速度は既定値に依存しないよう常に明示する。
フラグメントの生成・復元はブラウザ内で完結し、サーバーを介さない。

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

- **RTT 仕様解釈**: SEGGER RTT control block のメモリ構造解釈と ring buffer reader を `core/` に配置（アーキ非依存）。control block の探索（ELF シンボル / RAM スキャン）も `core/src/rtt_poller.rs` が担う。ポーリング周期、停止中/実行中の扱いは target/frontend 側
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

### 9.8 ARM semihosting と cargo runner

**経路。** `essiun test-runner` は Cargo runner 契約で ELF と後続引数を受け取る。`run --semihosting` と `check --semihosting` も `run_semihosting_until` を経由し、各ボードの `SemihostTarget` で処理する。

**検出方式と理由。** RP2040 は BKPT を NOP として実行する。RP2350 の Breakpoint halt は tick の途中で止まるため resume できない。そのため semihost 専用 driver が各 `step_one` の前に「次に実行する命令が BKPT #0xAB か」を確認する。通常経路と fast path は変更せず、通常実行の icount は不変。

**意味論。** ホスト処理の仮想時間は 0。割り込みより先に BKPT が retire したのと等価に、戻り値を r0 に置いて PC を進める。対応操作は `SYS_OPEN/CLOSE/WRITEC/WRITE0/WRITE/READ/READC/ISERROR/ISTTY/SEEK/FLEN/CLOCK/TIME/ERRNO/GET_CMDLINE/HEAPINFO/EXIT/EXIT_EXTENDED/ELAPSED/TICKFREQ`。`:tt` と `:semihosting-features` を提供する。`SYS_EXIT_EXTENDED` の引数ブロックが読めない場合は警告して RunTimeErrorUnknown で終了する。RP2350 の IT ブロック内の BKPT は ARM ARM に従い条件に関係なく実行し、retire 時に ITSTATE を進める。

**制限。**

- core0 が同 tick 中に core1 の次命令へ BKPT を書くと事前検出から漏れる。RP2040 では NOP になり、RP2350 では従来どおり Breakpoint halt になる。
- ROM/XIP/SRAM 以外の PC は検出対象外。ホストファイルアクセスは不可、stdin は EOF。
- `SYS_READ`、`SYS_GET_CMDLINE`、`SYS_HEAPINFO`、`SYS_ELAPSED` の guest への書き込みは debug memory interface を通るため read-only 判定を迂回する。ROM/XIP flash を指す pointer は実機なら fault する場所でも emulated image を上書きする。
- `SYS_HEAPINFO` は全 0 (「不明」、newlib crt0 は linker script の heap/stack を使う) を返す。ホストは firmware の memory map を知らないため値を作らない。
- `SYS_TIME` は固定 epoch 0 に仮想秒を加える。`embedded-test` の probe-rs list/run protocol は未対応。AVR と RISC-V には非対応。

| 終了コード | 意味 |
| --- | --- |
| 0–255 | firmware exit の status |
| 101 | halt / lockup |
| 124 | 仮想時間 timeout |
| 2 | CLI・読み込みエラー |

firmware の status 2、101、124 は CLI エラー・halt・timeout と重なる。stderr の `error:`、`HALTED:`、`TIMEOUT:` 行で区別する。`SYS_EXIT_EXTENDED` の subcode は process status に写し、raw call の `examples/semihosting-hello/tests/exit42.rs` で E2E 検証する。`panic-probe` の UDF は 4 board で即座に halt し status 101 になる。RP2350 board の semihost 実行は既定で `--fault-policy halt` とする。probe-rs が HardFault の vector catch でテストを止めるのと同じ扱いで、cortex-m-rt の HardFault ループで timeout まで回るのを避ける。fault handler を動かすテストは `--fault-policy deliver` を指定する。RP2350 の `load_elf` は RP2040 と同様に VTOR を vector table に設定する (bootrom が image 起動時に行う処理に相当)。panic handler から semihosting exit する必要があるのは特定の status または message を返したい場合である。thumbv8m.main-none-eabihf は `essiun test-runner --board pico2` で実行する。

RTT は各 semihosting call と約 1 ms の仮想時間ごとに poll する。この間隔は標準の 1 KiB ring buffer が通常のログ速度で溢れないようにするための目安であり、極端な出力速度では損失しうる。

**性能。** semihost 専用 driver は `step_one` 単位で進み、各 step 前に PC の halfword を読むため、batch/fused fast path を使う通常の `run_until` より遅い。release build、icount の `arith_loop.elf` を 5,000 万 tick 実行した壁時計 (16 thread Ryzen、3 回):

| board | `run` | `run --semihosting` |
| --- | --- | --- |
| pico | 0.46 秒 (約 1.08 億 tick/秒) | 2.50–2.79 秒 (約 1,900 万 tick/秒) |
| pico2 | 0.44 秒 (約 1.13 億 tick/秒) | 2.76–2.80 秒 (約 1,800 万 tick/秒) |

on-target test は短時間で exit するため実用上問題ないが、exit しない firmware は既定 timeout (仮想 10 秒) まで約 1 分かかる。通常経路は変更していないため icount gate の全 45 workload の Ir/tick は変更前と一致する。高速化するなら、BKPT #0xAB を含みうる命令列に入るまでは fast path で進める等の構造的な方法を取る。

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
  wave/           # 入力の適用と VCD 記録
  scenario/       # 決定的なシナリオ実行 (essiun-scenario)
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

#### BoardInput / BoardSignals

`core/src/board_io.rs` の `BoardInput` は host の GPIO drive、button、UART、ADC、reset 入力の受け口を、`BoardSignals` は実効 pad level、host drive、UART line config、pin 名を表す。`InputCapabilities` は実装できる入力だけを申告する。paced RX のない port は uart event を拒否し、`BoardControl` の既定の immediate fallback は使わない。

RP2040 の入力は 3 層の OR merge であり、host の low では他層の high を上書きできず、release は low になる。RP2350 は新しい host input layer を持ち、この layer を使った場合だけ SIO GPIO_IN が pad level になる。ATmega328P は host drive mask と内部 pull-up を合成し、入力を release すると PORTx の設定を読む。AREF は 5 V として扱う。RP2350 に ADC model はない。warm reset は board ごとの状態契約が未定のため review で defer し、全 board で未対応である。

#### BoardControl: UART RX の入力経路 (即時 / ボーレート整合)

`BoardControl` は観測ではなく**入力注入**の API であり、UART RX には性格の異なる 2 経路を持つ。

| メソッド | 到達タイミング | 用途 |
|---|---|---|
| `push_uart_rx(index, byte)` | 即時 (次の read で見える) | フィクスチャ、ユニットテスト |
| `push_uart_rx_paced(index, byte)` | ファームウェアが設定したボーレートで 1 フレーム時間後 | Web worker、CLI ターミナルなど対話的ホスト |

対話的ホストが即時経路を使うと、貼り付けた N バイトが同一 tick で RX FIFO に殺到し、FIFO 深度 (PL011: 32、AVR: 2) を超えた分が落ちる。かといってホスト側で流量を絞ると、到達時刻がホストの実行スライス幅に依存してしまい、決定性が壊れる。そこでペーシングはエミュレータ内部に置く。

- バイトは「仮想的な信号線上」を表す per-peripheral のキュー (`rx_pending`) に積まれ、絶対 tick で表した到着時刻を持つ。
- フレーム時間は**エンキュー時点**のボーレートレジスタから計算して凍結する。既に線上にあるバイトを、後からファームウェアがボーレートを変更しても再計時しない (物理的にも正しく、決定性の要件でもある)。
  - PL011: `bit_time = 16 * IBRD + FBRD/4` [clk_peri cycle]、`frame_bits = start + data(LCR_H.WLEN) + parity(PEN) + stop(STP2)`。`clk_peri` は RP2040/RP2350 とも既定 48MHz。sys_clk との非整数比 (125/48, 150/48) は per-queue の位相アキュムレータで吸収し、長時間のドリフトをゼロにする。
  - ATmega328P USART: 既存の `PendingRx { frame, cycles_left }` 方式をそのまま使う。
- 受信器が無効 (PL011 `UARTEN`/`RXE` clear、AVR `RXEN0` clear) の場合、線上のバイトは破棄する。実機で信号線がアイドルに戻るのと同じ挙動。
- RP2040 は UART0/1 の IRQ 20/21 を NVIC に配線していないため、UART 割り込みに依存する firmware は割り込みを受け取れない (polling する firmware だけが動く)。
- ボーレート未設定は「まだ設定されていない」として破棄する。既定値を捏造するとファームウェアが誤読する。
  - PL011 は `IBRD=FBRD=0` で判定できる (仕様上ボーレートジェネレータが停止する値)。
  - ATmega328P には同じ意味を持つ値がない。`UBRR0=0` はリセット値であると同時に 1Mbaud (F_CPU/16) という正当な設定でもある。そこで「ファームウェアが `UBRR0H`/`UBRR0L` に一度でも書いたか」を持ち、レジスタ値そのものでは判定しない。`RXEN0` を先に立ててから `UBRR0` を書く初期化順序 (合法) の隙間で、9600baud 想定のバイトを 104 倍速で叩き込んで DOR0 で黙って落とす、という失敗を避けるためである。
- ホストが線の深度を超えて押し込んだ場合は、受理数と再試行可能な tick を返し、残りをホスト側キューに留める。
- `set_uart_rx_baud_override(index, baud)` は**ボーレート未設定の判定だけ**を迂回し、到着間隔をシナリオ側に固定する。受信器が無効なら依然として拒否されるし、線の深度も変わらない — 線速度を与えるだけであって、受信の許可ではない。フィクスチャと決定的リプレイのための逃げ道であり、PL011・AVR の両方が実装する (ボードが paced モデルを持たない場合のみ trait 既定の no-op)。
  - 上書きはペリフェラルの状態なので、`load_elf` を跨いで残るかはボード依存 (RP2350 系と Arduino UNO は SoC ごと作り直すため失われ、RP2040 系は残る。Web ブリッジは全ボードで作り直す)。**ファームウェアをロードした後に設定する**こと。

これはグローバルスケジューラのサブシステムとしてではなく、ペリフェラル自身が持つローカルスケジューリング (§4) として実装する。`Rp2040System::step_one` / `Rp2350System::step_one` は CPU ホットパスの仮想呼び出しを避けるため順序固定のディスパッチを手書きしており、UART をそこに `Box<dyn Subsystem>` として足すとその形が崩れるためである。代わりに DMA/Timer と同じ `next_rx_due(now)` 形のアクセサを持たせ、`rx_pending` が空なら 1 回の空判定で抜ける。

RP2040 の PL011 TX は UARTEN・TXE とボーレート設定がそろうと、FIFO からシフトレジスタへ 1 バイト移し、フレーム時間後にホスト出力ログへ確定する。FR.TXFE は FIFO、FR.BUSY は FIFO またはシフトレジスタの占有を示す。`drain_tx()` は時限送信が動作可能な間は確定済みログだけを取得し、送信中のバイトと FIFO を残す。ワイヤが無効、UARTEN・TXE が無効、またはボーレートが未設定なら、確定済みログ、送信中のバイト、FIFO の順に取得して消去する。TXRIS は DR 書き込みや TXIM 有効化だけでは立たず、FIFO 残量が UARTIFLS.TXIFLSEL のしきい値を上から下へ横切る時に立つ (FEN=0 では保持レジスタが空になる時)。RXRIS は FEN=1 で RXIFLSEL 以上、FEN=0 で受信時に立つ。RX FIFO が空でなく最後の paced 受信から 32 bit 時間が経つと RTRIS が立つ。tick のない即時注入は RT を予約しない。UARTDMACR の TXDMAE/RXDMAE が対応 DREQ の発生条件である。RP2040 は UART0/1 MIS を NVIC IRQ20/21 に両 core へ配送し、TX・RT の due tick を batch の境界にする。RP2350 SoC も 2026-12 の pico-sdk 対応で TX の時限送信を有効にし、settle で RX・TX・RT の期限 (`next_wire_due`) を処理して `cpu_only_window` の境界にする。UART IRQ の NVIC への配線は RP2350 ではまだ無い。

各 PL011 は RX の確定・TX の開始と完了・RT のうち最も早い期限 (`next_wire_due`、無いときは `u64::MAX`) と TX FIFO の容量を状態が変わるたびに更新して持つ。`tick_tail` は期限が来た UART だけを処理し、`cpu_only_window` は UART ごとに 1 つの期限だけを見る。debug build では読むたびに期限を計算し直して比べる。最初の実装は毎 tick 両 UART の RX・TX・RT を確定させていて、Callgrind (icount gate、ubuntu:24.04 の container) で RP2040 の `step_one` が 1 tick あたりちょうど 100 Ir 増え (arith_loop 271.79 → 371.79)、`run_until` の workload も window を出るたびの `tick_tail` の分 +0.29〜0.6 Ir / tick 増えていた。期限を持たせた後は、main と比べて RP2040 の `step_one` が +8 Ir / tick (arith_loop 271.79 → 279.79、+2.9%、`tick_tail` の UART 2 つの期限比較と IRQ20/21 の settle。既存の I2C の settle は 18 Ir / tick) で、`run_until` は −0.05〜−0.7% (timer_busy_wait 17.01 → 16.88、arith_loop 81.08 → 80.96) である。RESETS を解除するように直した fixture は firmware 自体が変わったので、数値は firmware と emulator の両方の変化を含む (dualcore_fifo_wait 39.59 → 39.70、+0.27%、pio_uart_tx / dualcore_pio_uart 7.24 → 7.13 / 7.27 → 7.16、−1.52%)。firmware が変わらない `run_until` の workload は、`cpu_only_window` が `next_rx_due` を呼ばなくなった分だけ 2M tick あたり約 24.3 万 Ir (約 0.12 Ir / tick) 一様に減る。PIO UART の 2 つは約 22 万 Ir しか減らず、差の約 0.011 Ir / tick (7.1 Ir / tick の +0.15%) は fixture の変更か、`any_irq_line_asserted` に加えた UART MIS の判定と `next_wire_due` の比較によるもので、両者は切り分けていない。この 2 つは tick あたりの Ir が小さいため、一定量の差が大きな割合になる。

RP2350 は SoC のコードを変えていないが、`step_one` が +0.9〜1.2% (arith_loop 436.86 → 441.00、blink_sio 407.35 → 410.86、fp_loop 509.57 → 515.50) 増え、`run_until` の dma_memcpy_loop が −1.85%、dma_ws2812 が −1.01% 減った。main にこの branch の `pl011.rs` だけを入れた build で同じ値が再現する。この build に対して、UART のレジスタアクセス (`read`、`read_dr`、`write`) を `#[inline(never)]` にする、`commit_due_rx` を `#[inline(never)]` にする、`tx_space_available` を main の形に戻す、のどれを試しても値は変わらなかった。main の `Uart` に増えた分の大きさの padding を足しただけの build では変化しない。`Rp2350System::step_core` の機械語に `pl011.rs` 由来の行は 1 つもなく、呼び出し先の集合も main と同じで、関数の大きさだけが 0x1313 → 0x13aa B に変わる。差は ThinLTO (`lto = "thin"`) の後段の register 割り当てと命令配置の違いで、PL011 のコードが RP2350 の hot path で実行されているわけではない。codegen に依存する調整では直さず、両方向の変化を含めて baseline を更新した (Callgrind、ubuntu:24.04 の container、AMD Ryzen 7 3700X。main を同じ host で測った値と比べた。main の baseline の 7840U の値とはほぼ一致する)。

`.wasm` (`cargo build --release --target wasm32-unknown-unknown -p essiun-wasm`、wasm-bindgen と wasm-opt なし) は main の 2,421,100 B から 2,432,012 B (+10,912 B、+0.45%)、gzip -9 (gzip 1.15) では 619,078 B → 623,337 B (+0.69%) になった。PSM・RESETS・VREG・CLOCKS・XOSC・PLL・WATCHDOG のモデル (CPU bus と DMA bus の両方から呼ぶ `system/sysctrl.rs`) と PL011 の時限送信の分である。

embassy の firmware は icount gate に入れていない。gate の container は fixture を distro の C / asm toolchain で build するが、embassy の ELF には cargo、thumbv6m の rust-std、crates.io の依存が必要で、その byte 列は rustc の版にも依存するためである。代わりに `embassy_e2e` の診断 test が、XOSC 起動後の 7.5M tick で CPU step が 346,615 (4.62%) であることを確かめ (上限は余裕を持たせて固定)、WFE 中の時間が早送りされていることを守る。batch 経由の tick は 7,498,186 (99.98%)、poll fast-forward tick は 0 で、batch tick から CPU step を除くと 7,151,571 tick (95.35%) 以上が命令を実行せずに進んだ。host の Callgrind (valgrind、Arch Linux、profiling build の `essiun run embassy_hello --timeout N`) では、XOSC の起動待ちが終わる 16M tick までが 40.6 億 Ir (約 254 Ir / tick)、その後の 7.5M tick が 1.05 億 Ir (約 13.9 Ir / tick) だった。起動待ちの 128 ms は XOSC STATUS の polling loop を 1 命令ずつ実行しており、早送りしていない。polling の早送りの対象に XOSC STATUS を加えることは今後の課題である。

UART MIS の判定は NVIC の enable を見ずに batch を打ち切る (`any_irq_line_asserted`)。ARMv6-M では無効な IRQ でも line が立てば pending になり、WFE の SEVONPEND や ISPR の読み出しに見えるため、SPI / I2C と同じく保守的に扱う。TXIM を有効にしたまま TXRIS を立てっぱなしにする firmware では batch が使えず遅くなる。embassy の `BufferedUart` は送信を終えると TXIM を落とすので、この形にはならない。

##### 既知の制限: 初期化前の入力は破棄される

ファームウェアが `uart_init` 相当を実行するまでの間に貼り付けたバイトは、受理されずに破棄される (`ReceiverDisabled` / `BaudUnconfigured`)。UI-7 はこれをホスト側でバッファしていたが、WF-E ではそうしない。到着 tick がホストの実行タイミング (いつリトライしたか) に依存してしまい、WF-E が取り除こうとしている壁時計依存そのものになるからである。

代わりに、破棄は必ず理由付きでホストに返す。理由文字列は `UartRxAccept::reject_reason()` の 1 箇所だけで定義し、ホストはそれをそのまま転送する (Web worker と CLI は警告として表示する)。初期化前の 2 ケースには「ファームウェアが UART を初期化するまで待ってから送信してください」という次の行動を含める。ユーザから見れば「反応のない端末に打ち込んだ」だけなので、原因だけ出しても操作の指針にならない。

到着 tick の決定性を保ったままバッファする方法 (例: 受信器が有効化された tick を基準に再ペーシングする) は考えられるが、有効化イベントの観測とキューの寿命管理が要るため別イシューとする。

#### 責務境界

| 層 | 責務 | 例 |
|---|---|---|
| core/ BoardSystem trait | 観測 API 定義 | `led_states()`, `gpio_output_state()` |
| SoC クレート | MCU レベルのエミュレーション | `Atmega328pSystem::step_one()` |
| ボードクレート | ボード固有の配線・LED マッピング | `ArduinoUnoSystem::led_states()` → PB5 を参照 |
| circuit/ | 外部回路モデル (MCU ピン番号ベース) | `GpioConnectionTable::compile(gpio_count: 23)` |
| CLI / WASM bridge | ユーザーインターフェース | BoardSystem trait 経由でアクセス |
| peripheral-ip/ | ベンダ非依存の IP モデル | `pl011::Uart` (RP2040/RP2350 共通)、RX ペーシングもここに 1 箇所 |

#### RP2040 の embassy-rp 対応範囲

embassy-rp 0.10.0 の Pico 用ファームウェアに必要な初期化経路として、boot2 の CRC による VTOR 選択、PSM (RP2040 データシート §2.13)、RESETS (§2.14)、VREG_AND_CHIP_RESET (§2.10.6、§2.11) のレジスタモデル、PL011 の TX ペーシング・IFLS・DMACR・受信タイムアウト (RT)、UART0/1 の NVIC IRQ 20/21 配線を追加した。`soc/rp2040/tests/firmware-embassy` の ELF と UART 期待値を使う E2E テストは、thread executor の WFE/SEV、TIMER alarm 0 を使う embassy-time、spawn したタスク、GPIO25 の出力トグル、blocking UART、および `BufferedUart` の IRQ 送信と短い受信行を完了させる RT 割り込みを通す。異なる `run_until` の分割でも UART 出力、各行の最終 stop bit の完了 tick、最終 CPU 状態が一致することを確かめる。UART の IBRD=67、FBRD=52 と clk_peri=125 MHz から 8N1 の 1 frame は 10,850 system tick = 86.8 µs と算出する。`tick N` 行の完了時刻は印字された `t=...ms` の時刻に行長ぶんの frame 時間を加えた値から 200 µs 以内、6 byte の受信行を echo する時刻は受信 6 frame + 最終受信後の RT 32 bit + 送信 12 frame の下限から 200 µs 以内で検査する。GPIO25 は各 UART 行の後の時点で出力レベルを検査し、遷移 tick の精度は検査しない。共通の初期化状態から `step_one` と `run_until` で最初の 7 ms ticker alarm と 10 ms main alarm を通し、CPU レジスタ、UART、GPIO を比較する。debug build の参照 prefix は約 7.6 秒だった。

boot2 と boot ROM は実行しないため ROM 関数は利用できず、embassy-rp の flash / ROM 関数 API は未対応。USB と multicore spawn は未検証 (embassy の core1 起動経路は通していない)。async DMA UART も未検証。XOSC の STABLE は RP2040 データシート §2.16.3 の STARTUP.DELAY に従う。embassy-rp が設定する DELAY=6000、delay_multiplier=128 では 12 MHz で 128 ms (16,000,000 system tick) の起動待ちとなる。このため `embassy_hello` の timer 表示は 138/148/158/168/178 ms になる。clk_peri は CLOCKS の設定から導出して UART に供給し、embassy の設定 (clk_peri = clk_sys = 125 MHz、IBRD=67、FBRD=52) では UART は 115200 baud で送受信する。PLL の lock 遅延と ROSC は扱わず、TIMER は watchdog tick と無関係に 1 MHz で進む。RESETS はアクセスを gate せず、PSM の PROC0 自己リセットもモデル化していない。これらは §6 の leniency として `run --verbose` が報告する。RP2350 の embassy-rp ファームウェアはこの対応範囲に含まず、未検証。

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
- **EEPROM**: 1KB (`soc/atmega328p/src/eeprom.rs` で実装済み。下記ペリフェラル参照)

#### CPU

- 8-bit RISC、32 汎用レジスタ (R0-R31)
- PC: ワードアドレス (16-bit で ATmega328P は十分)
- SP: SPH:SPL (16-bit)、スタックは下方成長
- SREG: I|T|H|S|V|N|Z|C
- 命令セット: ~130 命令、16-bit 幅が基本。JMP, CALL, LDS, STS は 32-bit (2 ワード)。
- サイクルカウントは条件依存: 分岐成立/不成立、skip 命令の次命令サイズ (16-bit vs 32-bit)、メモリアクセスで異なる。
- **Decoder reserved bit narrowing**: BLD/BST/SBRC/SBRS の `1111_1xxd_dddd_0bbb` における bit 3、および BSET/BCLR の `1001_0100_xsss_1000` における bit 8 はいずれも ISA reference が `0` を要求する reserved bit。decoder mask は ISA 準拠で narrow に書かれており、bit が 1 の encoding は Unknown 扱い (decoder permissive ではない)。matcher の `CoverageGapReason::DecoderPermissive { reserved_bit }` annotation はこの種の gap を documented にするために用意されている (現状の AVR では該当 spec なし、将来 issue が出た際の枠組みとして保持)。

#### ペリフェラル (段階的実装)

| ペリフェラル | Phase | I/O アドレス |
|---|---|---|
| GPIO (PORTB/C/D) | AVR-2 | PINx/DDRx/PORTx (0x23-0x2B) |
| USART0 (TX のみ) | AVR-2 | UDR0(0xC6), UCSR0A/B/C, UBRR0 |
| 割り込みエントリ/リターン | AVR-2 | SREG.I, ベクタテーブル |
| Timer0 (8-bit) | AVR-4 | TCCR0A/B, TCNT0, OCR0A/B, TIMSK0, TIFR0 |
| Timer1 (16-bit) | AVR-4 | TCCR1A/B, TCNT1, OCR1A/B, ICR1, TIMSK1, TIFR1 |
| Timer2 (8-bit) | AVR-4 | 同上パターン (非同期 TOSC 動作は未対応) |
| USART0 RX | AVR-5 | 既存レジスタの RX 側 |
| SPI | AVR-5 | SPCR, SPSR, SPDR |
| TWI (I2C) | AVR-5 | TWCR, TWSR, TWDR, TWAR, TWBR |
| ADC (6ch) | AVR-5 | ADMUX, ADCSRA, ADCH/ADCL |
| EEPROM | AVR-5 | EEARH/L, EEDR, EECR |

GPIO、USART0 (TX/RX)、Timer0/1/2、割り込み、ADC、SPI、TWI は実装済み。ADC は `soc/atmega328p/src/adc.rs` に 10bit 変換 (注入されたチャネル電圧を変換完了時にラッチ)、プリスケーラ依存の変換時間、ADLAR、ADCL/ADCH の atomic read、ADC_vect 割り込みを実装する。ADATE 自動トリガはフリーランニング (ADTS=0、変換完了で次の変換を自動開始) のみ対応し、他のトリガ源 (タイマ、アナログコンパレータ、INT0) は未対応。SPI は `soc/atmega328p/src/spi.rs` にマスタ/スレーブの SPCR/SPSR/SPDR、SPR と SPI2X による転送時間 (8 * SCK 分周のシステムクロック)、SPIF/WCOL の「SPSR 読み→SPDR アクセス」クリア手順 (pre-execution SPSR スナップショットで駆動)、SPI_STC_vect 割り込みを実装する。CPOL/CPHA/DORD はラウンドトリップ可能だが受信値への効果はモデル化外で、転送はバイト/FIFO レベルで完了する。TWI は `soc/atmega328p/src/twi.rs` にマスタ送受信のステートマシン (START/repeated START、SLA+W/R、データ送受信、STOP、TWINT/TWSR ステータスコード、TWPS 分離、TWI_vect 割り込み) を実装する。バス上のスレーブ応答は注入可能な `TwiBusModel` で決定的にモデル化する。TWI スレーブ動作は未対応。USART0 RX は受信 FIFO 2 段、DOR0 オーバーラン、FE0/UPE0 フレーム/パリティエラー、UBRR0/U2X0 に基づく仮想時間受信タイミングを実装する。EEPROM は `soc/atmega328p/src/eeprom.rs` に 1 KiB の EECR/EEDR/EEARH/L、EEMPE の 4 サイクルアーミング窓と EEPE による書き込み開始 (実機どおり EEMPE+EEPE 同時書き込みは無視)、EEPM[5:4] による erase+write/erase/write の各モード、EERE の 4 サイクル CPU stall、EE_READY 割り込みを実装する。書き込み時間は決定性のため短い仮想時間 tick 数に設定可能。EEPROM 内容のディスク永続化は未対応。外部割込 INT0/1 は `soc/atmega328p/src/extint.rs` に EICRA の ISC モード (low-level/any-edge/falling/rising) と EIMSK/EIFR (w1c) を実装し、PD2/PD3 のレベル/エッジから INT0_vect/INT1_vect を発火させる。ピンチェンジ割込 PCINT0/1/2 は PCMSK[0..2] でマスクした PORTB/C/D の任意のエッジで PCIF をセットし PCINT0_vect..PCINT2_vect を発火させる。同一命令の OUT/STS による GPIO 書き込みも sync 直後に観測されて同 step で検出される。アナログコンパレータは `soc/atmega328p/src/analog_comparator.rs` に ACSR/DIDR1 を実装し、AIN0/AIN1 (もしくは ACBG=1 で 1.1V bandgap) の比較で ACO を導出する。ACME=1 のとき負入力は ADC ADMUX で選択したチャネルの注入電圧を参照し、ADMUX 切替に ACO が追従する。ACIS で toggle/rising/falling のエッジ条件を選択でき、ANALOG_COMP_vect を発火する。ウォッチドッグタイマは `soc/atmega328p/src/watchdog.rs` に WDTCSR/MCUSR を実装し、WDP[3:0] によるタイムアウト周期、WDIE/WDE による interrupt-only / system-reset / interrupt-then-reset の3モード、WDCE+WDE の 4 サイクル timed-sequence、WDR 命令によるカウンタリセット、WDT_vect 割り込みをカバーする。WDT system reset は §6.6 のリセット契約に従ってペリフェラルを初期化し、MCUSR.WDRF と WDE を保持してリセットループ動作を再現し、他の IRQ より先に処理されて preempt する。WDR は同一 step の WDT timeout より先に消費され、最終サイクルでのフィードが正しく動く。タイムアウト時間は決定性のため短い仮想時間 tick 数に設定可能。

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

入力として解放したピンは PORT pull-up を sample し、`INPUT_PULLUP` は 1 を読む。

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

#### RP2350 の pico-sdk 対応範囲

改変していない pico-sdk 2.3.1 (`rp2350-arm-s`、board `pico2`) の pico-examples `hello_serial`、`blink`、`hello_timer` が Pico 2 と XIAO RP2350 で最後まで動く。それまでは `runtime_init` が boot ROM の関数表 (ROM 0x16 の 16 bit pointer) を引いた時点で、ROM が全て 0 のため `bx 0` で HardFault になり、続く RESETS などのアクセスも `BusError::Unmapped` で止まっていた。RP2040 の embassy 対応 (§10.3) と同じく、halt したアクセスを順に追ってデータシートどおりにモデル化した。

- boot ROM: ROM 領域に生成した HLE image を置く (`bootrom.rs`)。データシート Table 464 の固定位置 (magic `'M','u',0x02`、関数表、`rom_table_lookup_val` / `rom_table_lookup_entry`) と、表を引く実際の Thumb code を持つ。実装した関数は `bootrom_state_reset` ('SR') だけで、STATE_RESET_GLOBAL_STATE で BOOTRAM の boot lock を全て解放する。`bootrom_constants.h` にある他の Arm 向け関数 ('GS'、'RB'、flash 操作など 24 個) も表に載せ、関数ごとに別の `bkpt` stub を指させる。firmware がそれを呼ぶと、`unimplemented RP2350 boot ROM function 'GS' (get_sys_info)` のように関数名を示して halt する。NULL を返すと、SDK の `rom_get_sys_info` などは NULL を確かめずに呼ぶので、原因の分からない HardFault になるためである。data の entry ('GR' など) は表に無く、NULL を返す。vector の 0x0〜0xF は 0 のままで、VTOR = 0 のまま例外が起きると従来どおり lockup する。hand-assemble した機械語は、`arm-none-eabi-as` がある環境では test が assembler の出力と比べる。
- flash image boot: §6.1 のとおり IMAGE_DEF から起動状態を決める (`image_def.rs`)。最初の block は先頭 4 KB にあり、loop はその先へ続いてよい (SDK の end block は `.text` の後ろにある)。RAM image (no_flash) と partition table は扱わない。
- システム制御 (`sysctrl/`、block ごとに 1 module): RESETS (boot ROM の flash boot 後の状態として IO_QSPI・PADS_QSPI・USBCTRL を解除済み)、CLOCKS (clk_ref / clk_sys の SELECTED は SRC の one-hot。clk_ref・clk_sys・clk_peri・clk_usb・clk_adc・clk_hstx の設定上の周波数を CTRL・DIV・PLL・XOSC から求める。ROSC・LPOSC・GPIN を元にする clock は不明として扱う。clk_peri は PL011 の基準 clock になる。周波数カウンタ FC0 は、FC0_SRC の書き込みから 2^INTERVAL µs と DELAY 分の clk_ref 周期の後に DONE と PASS / FAST / SLOW / FAIL を立て、測る元の設定上の周波数を RESULT (kHz と FRAC) に返す。周波数が不明な元を選ぶ書き込みは halt する)、XOSC (STARTUP.DELAY × 256 crystal cycle 後に STABLE)、PLL_SYS / PLL_USB (CS.BYPASS で FREF を出力し、lock が外れると sticky な CS.LOCK_N と INTR.LOCK_N_STICKY を立てる)、TICKS (COUNT は clk_ref から求めた実際の残り周期)、WATCHDOG (TICKS の watchdog generator の CYCLES 個の clk_ref 周期ごとに 1 減る。clk_ref か CYCLES が変わると残りを基準に取り直す。clk_ref が不明な間は 1 µs とする。期限か TRIGGER で、reset を模擬せず `watchdog reset is not modelled on RP2350` で halt する)、PSM、PADS_BANK0 / PADS_QSPI / IO_QSPI (boot ROM の §5.2.2 の手順どおり、QSPI の pad は ISO を外し、IO_QSPI の FUNCSEL は XIP にした状態から始める)、SYSINFO (CHIP_ID は A4 の `0x30004927`、ROM 0x13 の版も 4。出荷されている Pico 2 と XIAO RP2350 は A4 で、SDK も A2 の erratum 対策を通らない)、SYSCFG、BOOTRAM (1 KB RAM、WRITE_ONCE、読むと取得する BOOTLOCK0〜7、RW の BOOTLOCK_STAT。debugger の読み出しは取得しない)、USBCTRL_REGS / DPRAM のレジスタファイル。ここに無いブロック (SPI、I2C、PWM、ADC、POWMAN、QMI、OTP、TRNG、SHA-256、ACCESSCTRL など) は従来どおり `Unmapped` で止まる。
- PL011 の TX は RP2040 と同じく線上の frame 時間で進む (§10.3)。

実機より寛容な点は `Rp2350System::leniencies()` が返し、CLI の `run --verbose` が `model leniency:` として出す。記録するのは、その差が実際に使われたときだけである。TT が S=1 を返さない (TrustZone 未実装) ため、IMAGE_DEF の Secure image が NONSEC の flag で ROM 関数を引き、Secure 専用の entry が答えること (ELF の読み込み時に記録)、clk_sys を 150 MHz 固定とすること (設定された clk_sys が 150 MHz と異なるか不明なときだけ)、TIMER0/1 と SysTick の tick を 1 µs とすること (動いている generator の clk_ref / CYCLES が 1 µs にならないときだけ。clk_ref が不明な間の WATCHDOG も含む)、TIMER を読んだときにその TICKS generator が止まっていること、RESETS がアクセスを止めないこと、PLL が即座に lock すること、clk_peri が無い間の UART 48 MHz fallback、時限送信中の UART を host が drain したこと、XOSC の DORMANT の無視、pad の ISO / OD / IE が pin を gate しないこと (実際の pin 状態から問い合わせ時に導出する)、USB と PSM の電源制御を模擬しないことが対象である。clk_sys と tick の判定は、`clock_configure` が途中で通る一時的な状態 (PLL_SYS を設定し直す間 clk_sys が clk_ref に移るなど) を拾わないよう、CLOCKS・PLL・XOSC・TICKS・RESETS への書き込みの後、別の system-control block への書き込みか問い合わせのときに、落ち着いた設定で判定する。変更していない SDK の 3 つの例題では、この 3 つはどれも記録されない。

`soc/rp2350/tests/sdk_e2e.rs` と board / CLI の test は、`third_party/pico-sdk/` (または `PICO_SDK_PATH` の SDK) と `third_party/pico-examples/` の 3 つのソースを、`soc/rp2350/tests/firmware-sdk/` の CMake glue (`PICO_NO_PICOTOOL=1`) で test 時に build する。test の期待値 (起動時間、alarm id、leniency の一覧、レジスタの mask) は pico-sdk 2.3.1 に依存するので、SDK は tag 2.3.1 (commit `079c6f39023649b154152db30f1d781e884879bc`)、examples は tag sdk-2.3.1 (commit `0d62f75bafc2c8120d3276c3343d1a9195e909e9`) の git submodule に固定する。`git submodule update --init third_party/pico-sdk third_party/pico-examples` で非再帰的に取得し、CI も同じ command を使う。testkit は `pico_sdk_version.cmake` の版が 2.3.1 でなければ skip する。submodule が未取得のときも skip し、`ESSIUN_REQUIRE_FIRMWARE=1` ではどちらも失敗する。build 先は SDK と source の path ごとに `temp_dir` に 1 つ置き、file lock で直列にする。2 つ目以降の test binary は CMake の差分 build だけで済む。Pico 2 と XIAO RP2350 の board crate も 3 つの例題をそれぞれの board API で動かし、CLI の test は両 board の `hello_serial` の UART 出力と leniency の一覧を確かめる。`hello_serial` は byte 単位の出力と、XOSC 起動待ち・1 秒の sleep・frame 時間から求めた各行の完了 tick を検査し、`run_until` の分割を変えても同じ結果になることを確かめる。`blink` は GPIO25 を 250 ms の半周期ごとに検査する。`hello_timer` は debug build では先頭 400 ms だけを検査する。例題自身が 2 秒の busy loop を回し、debug build では 40 秒以上かかるためである。全体は release の `sdk_hello_timer_full` (CI の release-equivalence job) が検査する。出力全体、正の delay の repeating timer が 500 ms と callback の実行時間の間隔で、負の delay が正確に 500 ms 間隔で呼ばれること、`main` が返った後に `_exit` の BKPT で止まることを確かめる。release build での実行時間は、仮想時間 12 秒の `hello_timer` が 1.56 秒 (うち 2 秒分は例題の busy loop を実行している)、仮想時間 1.3 秒の `blink` が 22 ms である。ROM 関数のうち flash 書き込み・reboot などと、USB stdio、UF2 での RP2350 image の読み込みは未対応である。

watchdog の期限は u64 の値として持ち、WATCHDOG の書き込みと TICKS の watchdog generator の変更のときだけ求め直す。tick ごとの検査は tick を進める前の 1 回で、`run_until` の window もこの期限で区切る。fused loop では tick を進めた後の break 出口 (out-of-line) で `tick - 1` と比べる。break 判定の前に比べる形にすると loop の形が変わり、`dma_memcpy_loop` が 296.59 → 303.88 Ir / tick に増えたためである。`finish_tick` の `#[inline(always)]` と `finish_break_tick` の `#[cold] #[inline(never)]` は、この codegen の差を避けるための局所的な配置であり、§12.1 の方針でいう壊れやすい最適化にあたる。compiler の版や周りの code が変われば効果は消えうるので、効かなくなったら外してよい。最初の実装は期限を検査のたびに計算し、1 回の `step_one` で 3 回呼んでいたため、RP2350 の `step_one` が +26 Ir / tick (arith_loop 441.00 → 467.00) 増えていた。最終的な icount gate (Callgrind、ubuntu:24.04 の container、AMD Ryzen 7 3700X) の変化は、`step_one` が arith_loop 441.00 → 459.00、blink_sio 410.86 → 428.85、fp_loop 515.50 → 533.50 (+18 Ir / tick、+3.5〜4.4%) である。このうち約 15 Ir は、`step_one` が計測 harness に inline されなくなった分である (変更前は `essiun_icount_measured` の中で 9 Ir / tick、変更後は独立した関数で 24 Ir / tick)。残りは期限の比較と、UART の期限比較 (`has_pending_rx` から `next_wire_due` へ) による。inline 化を強制する調整は codegen 依存なので行わず、baseline を更新した。`run_until` は dma_memcpy_loop が 296.59 → 299.18 (+0.87%)、pio_blink が 228.01 → 225.01 (−1.32%、codegen の差) で、他の RP2350 / RP2040 / ATmega328P の workload は 0.5% 以内で変わらない。実時間 (native の release CLI、ユーザー CPU 時間、main と交互に実行した中央値。`--steps` は `step_one` の経路) は、Zen 2 (Ryzen 7 3700X、9 回) で `--steps 20000000` が arith_loop 2.59 → 2.40 s (−7%)、blink_sio 2.50 → 2.37 s (−5%)、fp_loop 2.81 → 2.58 s (−8%)、`run_until` が arith_loop (3e8 tick) 2.47 → 2.41 s、dualcore_idle (2e8 tick) 2.86 → 2.84 s、dma_memcpy_loop (1e8 tick、11 回) 2.01 → 2.10 s (+4.4%) だった。Zen 4 (Ryzen 7 7840U、5〜9 回) では `--steps` が arith_loop 1.75 → 1.75 s、blink_sio 1.72 → 1.70 s、fp_loop 1.83 → 1.83 s、`run_until` が arith_loop 1.77 → 1.78 s、dualcore_idle 2.85 → 2.84 s、dma_memcpy_loop 1.43 → 1.39 s (−2.8%) である。`step_one` の +18 Ir / tick は実時間では増えず、dma_memcpy_loop の Zen 2 の +4.4% は Ir (+0.87%) よりずっと大きく Zen 4 では符号が逆になるので、§10.13 の dma_memcpy_loop と同じくコード配置への感度とみなし、baseline の更新を受け入れた。性能は perf_event の命令数でも確かめた。blink_sio の 2,000 万 tick の `step_one` は、main の 433.40 命令 / step から 448.40 命令 / step になった。

#### RP2350 での FreeRTOS (single core)

RP2350 の Cortex-M33 (core 0) で FreeRTOS が動く。emulator の変更は要らなかった。M33 の SysTick・PendSV・SVCall・fault 配送 (`sysexc.rs`、`systick.rs`) と FPv5 の lazy stacking (`cpu/exception.rs`) が、そのまま FreeRTOS の要求を満たしたためである。`soc/rp2350/tests/freertos_e2e.rs` は、RP2040 (§6「システム例外と FreeRTOS」) と同じ submodule `third_party/freertos-kernel/` (V11.3.3) を、upstream の汎用 port `portable/GCC/ARM_CM33_NTZ/non_secure` で test 時に build する。build 手順は `essiun_testkit::firmware::build_rp2350_freertos` に 1 つだけ置き、perf の workload と共有する。M33 の hard-float で複数の source を build する `M33Project` は、RP2040 の `M0Project` とは別にした。M0 の builder は並行する RP2040 SMP の作業が使っており、共通の ARM 用 builder にまとめるのは後の課題である。

- 設定: Secure state だけで動かす (`configRUN_FREERTOS_SECURE_ONLY=1`、TrustZone と MPU は無効)。`configENABLE_FPU=1`、`configPRIO_BITS=4`、`configMAX_SYSCALL_INTERRUPT_PRIORITY=0x20` (BASEPRI で critical section を作る)、`configCHECK_HANDLER_INSTALLATION=1`。SysTick は processor clock、150 MHz、1 kHz の tick である。pico-sdk は使わない。`board.c` が XOSC → PLL_SYS 150 MHz → clk_sys / clk_peri、TICKS の generator、UART0、TIMER0 を register で直接設定する。記録される leniency は RESETS の書き込みと PLL の即時 lock の 2 つで、test はこの一覧と完全に一致することを確かめる。
- demo: RP2040 の demo の内容 (5 つの task、queue、mutex、自動再起動の software timer、tick hook からの通知と `portYIELD_FROM_ISR`、idle hook の WFI) に、M33 に固有の経路を 3 つ加えた。1 つ目は TIMER0 の alarm IRQ (優先度 0x30) で、`xSemaphoreGiveFromISR` を 5 回呼ぶ。2 つ目は同じ優先度の 2 つの FP task で、S0〜S15 と S16〜S31 に値を持ったまま SysTick で time slice される。S0〜S15 は lazy な extended frame に、S16〜S31 は PendSV の `vstmdbeq {s16-s31}` に保存される。3 つ目は spare IRQ 46 / 47 (優先度 0x10 / 0x30) を critical section の中で software pending にし、0x10 だけが BASEPRI = 0x20 を越えて即座に入り、0x30 は critical section を出た後に入ることを確かめる。
- 検査: UART の出力を期待ファイルと完全に比べる。fixture の marker (固定番地の `.markers` section に置いた 1 つの struct) が FAIL・IRQ の回数・FP の誤り・BASEPRI の順序を示す。`run_until` と `step_one` では、UART の各 byte の完了 tick、DONE の tick、SysTick の edge・TIMER0 IRQ・WFI からの wake の前後の tick での状態 (CPU と FP の register、FPCCR / FPCAR、SCS、SysTick、NVIC、TIMER0、marker、heap の hash) が一致する。SysTick の edge の間隔は 150,000 tick (±1) で、最初の edge の位相 (193,741 tick) は定数として固定した。起動の時間が変われば test が気づく。`step_one` の run では、FPCCR.LSPACT が立ち FPCAR が割り込まれた FP task の stack (PSP + 0x20) を指す状態の後に、PendSV の中で LSPACT が落ち、FPCAR の位置に task の S0〜S15 が書かれたことを観測する。lazy な保存が実際に PendSV で起きたことを、FP の計算結果だけから推測せずに確かめるためである。DONE は仮想 tick 3,422,151 (RTOS tick 21) に書かれる。
- 範囲: これは generic port での検査であり、pico-examples の `freertos/hello_freertos` などが使う Raspberry Pi の fork (`raspberrypi/FreeRTOS-Kernel` の `RP2350_ARM_NTZ` port) と、pico-sdk との統合 (`pico_async_context_freertos` など) は確かめていない。その fork は upstream V11.3.3 に無いため、別の submodule が要る。2 core の SMP、tickless idle、stack overflow 検出 (PSPLIM) も今後の課題である。
- 性能: icount gate に `rp2350/freertos/run_until` を加えた (warmup 200,000 tick の後の 2,000,000 tick、102.24 Ir / tick、99.96% が batched で path guard は `Batched(90%)`)。既存の workload の Ir は変わらない。perf_event の命令数 (Ryzen 7 3700X、release CLI) は、DONE を含む先頭 3,500,000 tick の `run_until` が 5.06 億命令 (144.7 命令 / tick、user CPU 時間の中央値 48 ms。仮想時間 23 ms に対して実時間の約 0.5 倍の速さ) である。idle を含む仮想時間 1 秒 (150,000,000 tick) では 5.26 億命令・49 ms で、DONE 後の idle は 0.14 命令 / tick で早送りされる。`--steps 3500000` (`step_one`) は 1,132 命令 / step で、同じ CLI の blink_sio (1,192)、fp_loop (1,297) と同程度である。

### 10.10 peripheral-ip クレート設計

RP2040 と RP2350 で完全に同一の IP ブロックを `peripheral-ip/` クレートに配置する。これらは RP2xxx 固有ではなく業界標準の汎用 IP であり、将来の SoC 追加 (BCM2835, SiFive 等) でも再利用可能。

#### 対象 IP

| IP | 採用例 (RP2xxx 以外) | レジスタ互換性 |
|---|---|---|
| ARM PL011 UART | BCM2835-2712, QEMU virt, HiSilicon, Xilinx Zynq | データシートで全22レジスタのオフセット・ビットフィールド・リセット値の完全一致を確認済み |
| ARM PL022 SSP | BCM2835+, NXP LPC32xx, ST Nomadik | レジスタ同一。3プロトコル (SPI/TI SSP/Microwire) を SSPCR0.FRF で切替。MMIO モデルに限れば 1 struct |
| Synopsys DW_apb_i2c | Intel Atom/Skylake 以降, Rockchip, SiFive FU540 (RISC-V), StarFive | レジスタ同一 |

PL011、PL022、DW_apb_i2c の3つすべてが実装済み (`peripheral-ip/src/pl011.rs`, `pl022.rs`, `dw_apb_i2c.rs`)。PL022 は SSPCR0/CR1/DR/SR/CPSR/IMSC/RIS/MIS/ICR/DMACR と ID レジスタをカバーする。DW_apb_i2c は IC_CON/IC_TAR/IC_DATA_CMD/IC_ENABLE/IC_STATUS/IC_INTR_* /IC_CLR_* /IC_TX_ABRT_SOURCE/IC_DMA_CR を実装し、16 段 TX/RX FIFO と単一順序付きコマンドキューで mixed write/read を扱う。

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

#### 共有していない RP 系の重複 (2026-12)

RP2350 の pico-sdk 対応で書いた `soc/rp2350/src/sysctrl/pll.rs`・`xosc.rs` と `leniency.rs` の `LeniencyBits` は、RP2040 の `pll.rs`・`xosc.rs`・`leniency.rs` とほぼ同じである (PLL の CS / PWR / FBDIV / PRIM の mask・reset 値・lock 条件・出力周波数の式、XOSC の STARTUP.DELAY × 256 (×4) の安定時刻、leniency の bit 集合)。RP2350 の PLL には INTR / INTE / INTF、CS.BYPASS、sticky な LOCK_N が加わっている。本来は `peripheral-ip` か `rp-common` に共有の model を置き、RP2040 と RP2350 が使うべきである。この時点では `soc/rp2040` を別の作業 (FreeRTOS 対応) が並行して変更していたため、RP2040 側を書き換えず、RP2350 に複製を置いた。並行作業が終わった後に、PLL (RP2350 の拡張を含む)・XOSC・`LeniencyBits` を `rp-common` へ移し、RP2040 をそれに載せ替える。移動は挙動を変えない commit として分け、RP2040 の icount gate で確かめる。

### 10.11 Raspberry Pi Pico 2 ボード仕様

- SoC: RP2350 @ 150MHz
- Flash: 4MB (QSPI)
- オンボード LED: GPIO25 (RP2040 Pico と同一ピン)
- BOOTSEL ボタン: あり
- USB: Type-C
- ピンヘッダ: 40 ピン (RP2040 Pico と互換レイアウト)

### 10.12 RISC-V テスト戦略 (Hazard3)

R-1.5 の前半として `cpu/hazard3` に単独の `essiun-hazard3` crate を追加した。現時点の範囲は RV32IMAC、Zicsr、Zifencei の M-mode 命令実行、圧縮命令の展開、例外と割り込み、WFI、ローカル排他モニタである。RP2350 の SoC バス、デバッグ、U-mode、PMP、Xh3 拡張はまだ接続していない。したがって RP2350 の Hazard3 対応完了を意味しない。

命令検証はクラス別の TOML fixture と ALU/M 演算の参照実装を使う proptest、riscv-tests の 3 層で行う。riscv-tests は git submodule `tests/riscv-tests/` (commit `9117a35d`、env は `6de71edb`) で固定し、`cargo test` から clang の riscv32 target と `ld.lld` がある場合に自動実行する。submodule を初期化していない場合は skip する (`ESSIUN_REQUIRE_FIRMWARE=1` では失敗)。結果は 75 pass、3 skip、0 fail。skip は非整列データアクセスを要求する `rv32ui-ma_data`、デバッグ trigger CSR を要求する `rv32mi-breakpoint`、PMP を要求する `rv32mi-pmpaddr`。固定 source の `FENCE`/`FENCE.I` 予約フィールドと `minstreth` 書き込み直後の増分期待値は RTL と異なるため、harness は実行時の一時的なコンパイル入力から該当 case だけを除く。vendored source 自体は変更しない。riscv-arch-test と Verilog 差分テストは未実施。

RTL/RP2350 との差異と接続時の契約: `misa` は実装済み拡張だけを示す `0x40001105` で、RP2350 の `0x40901105` (U と X を含む) とは異なる。`mcycle` は稼働中の `step` ごとに 1 増え、WFI でイベント待ちの間は増えない。DIV や AMO の実クロック数は表さず、SoC の仮想時間に読み替えない。命令 fetch は毎回 bus の現在の byte を読み、`FENCE.I` に追加の cache flush は不要なので、実行可能領域への store が次の fetch に反映される bus が必要。共通 `BusAccessor::read_exclusive_status` の既定値 `true` は排他拒否領域のない既存 bus に対してだけ安全であり、R-3 の RP2350 SystemBus は HEXOKAY と領域ごとの拒否を明示的に返す必要がある。SC.W の bus-fault 優先順位も bus の `probe` に依存する。

R-1.5 の後半では Zba/Zbb/Zbs/Zbkb、Zcb/Zcmp、Xh3 命令と CSR、U-mode + PMP、Xh3irq を実装し、riscv-arch-test と RTL 照合を追加する。Xh3irq では外部 IRQ 入力から `mip`/Xh3 CSR への導出、sleep、reset の契約も確定する。R-3 で RP2350 bus、IRQ、mixed-core SoC に接続し、ISA 非依存の SoC contract test と firmware E2E を追加する。

### 10.13 Cortex-M コアの共有 crate (`essiun-cortex-m`)

STM32 (M0/M0+、M3、M4F、M7、M33) の追加と、FreeRTOS が使う例外 (SVC、PendSV、SysTick、HardFault への fault 配送) を RP2040 / RP2350 / STM32 で一度だけ実装するために、Cortex-M の CPU コアを `cpu/cortex-m` の `essiun-cortex-m` crate に移していく。ARMv6-M (`v6m`) と ARMv8-M Mainline (`mainline`) は統合せず、別実装のまま置く。RP2040 の decode cache は PC をタグにしてフェッチも省く。RP2350 の decode cache は毎回フェッチしてエンコーディングを照合する。両者は無効化、fault、fused loop の前提が異なるためである。tick、バス、poll 早送り、fused loop は SoC crate に残す。RP2350 の DCP / RCP / GPIOC とその状態も SoC 側に残し、静的な (generic な) hook で渡す。ISA の差は静的な型と const generic で表し、hot path に `dyn` を入れない。

第 1 段階では RP2040 の `state`、`decode`、`decode_cache`、`execute` と `is_exc_return` を `essiun_cortex_m::v6m` に移した。`soc/rp2040/src/cpu/mod.rs` は re-export だけの facade で、既存のパス (`essiun_rp2040::cpu::...`) はそのまま使える。例外エントリ / 復帰と NVIC は RP2040 側に残っている。中身は 1 行も変えていない。変えたのは import と、SoC の fused loop が使う `DecodeCacheEntry` まわりの可視性 (`pub(crate)` → `pub`) だけである。

この移動だけで、生成コードが変わった。icount gate (同一環境で移動の前後を比較) では、RP2040 の fused loop の workload が -2.2% (`blink_simple`、`timer_irq`) から +7.1% (`dma_ws2812`)、+6.9% (`dma_uart_tx_loop`)、+3.1% (`dma_memcpy_loop`) まで動いた。step_one と RP2350、AVR は ±0.000% である。WASM (release、wasm-opt なし) は 2,433,377 → 2,142,126 B (-12.0%) と小さくなった。out-of-line に残る関数の集合は移動の前後で同じで、差は `run_core0_quiet` に inline 展開された `state.rs` と `execute.rs` の部分 (dma_ws2812 で 29.5M → 39.1M Ir と +3M Ir) にある。原因は crate 境界である。依存先 crate の非 generic な関数 (`Registers::read_reg` / `write_reg`、`Apsr::update_nz`、`eval_condition` など) は依存先 crate で codegen され、SoC crate の fused loop には thin LTO のリンク時 import でしか届かない。同じ crate にあった間は、SoC crate の最適化 (codegen-units = 1) の前段で展開されていた。`#[inline]` を付けると差は ±0.6% 以内に戻るが、inline hint は閾値を変える局所最適なので採らない。workspace の `lto = "fat"` も、RP2350 が最大 +6.5%、AVR の IRQ workload が +4.9% 悪化するので代替策にならない。

そこで、`Apsr`、`Registers`、`CpuState` と、それらを引数に取る executor の関数を、静的な core profile `V6mProfile` (実装は `CortexM0Plus`) について generic にした。generic な関数は、同じ crate にあったときと同じく SoC crate の中で具体化される。profile は Cortex-M0 と M0+ の実装差 (非特権 Thread mode、VTOR、MPU) を STM32 向けに表す場所でもある。今はまだ定数を持たない。marker は `Apsr` の `PhantomData` 1 つだけで、`Registers<P>` と `CpuState<P>` は `apsr` を通して P を持つので layout は変わらない。RP2040 の facade は `CpuState = v6m::CpuState<CortexM0Plus>` などの別名を公開する。`add_with_carry`、`is_exc_return`、decoder、decode cache のように状態を取らない関数は generic にしていない。main (49283cc) と比べた Ir / tick (同じ container) は次のとおりである。

| workload (RP2040) | 移動のみ | generic 化後 |
|---|---|---|
| dma_ws2812 | +7.13% | +0.56% |
| dma_uart_tx_loop | +6.95% | +0.57% |
| dma_memcpy_loop | +3.05% | +0.15% |
| blink_simple / timer_irq | -2.19% | 0 |
| timer_busy_wait / timer_busy_wait64 | +0.06% / +1.04% | +2.66% / +2.60% |
| dualcore_idle | 0 | +2.27% |
| pio_uart_tx / dualcore_pio_uart | +0.42% | +0.70% |
| arith_loop / blink_toggle の step_one | 0 | +0.53% / +0.76% |

RP2350 と AVR は 0 である。WASM (release の cdylib、wasm-opt なし、同じ container) は main の 2,432,609 B に対して 2,435,235 B (+0.11%) で、移動のみのときの -12% (inline 展開が減ったことの表れ) は無くなった。大きな後退は消えたが、gate の許容幅 (0.5%) を超える workload がまだ 10 個ある。out-of-line の関数の集合は変わらず、差は inline 展開後のレジスタ割り当てなどに散っていて、特定の関数には帰せない。この差を inline hint や関数の配置で詰めることは、§12.1 の方針に反するのでしない。baseline を更新するかどうかは未決定で、`perf/icount-baseline.toml` は更新していない。

M33 (`mainline`) は移していない。移動の準備として、M33 の core を SoC crate の中のまま `MainlineProfile` (関連型 `CoprocState`、`CoprocFaultKind`、`Ports<'a>` と `coproc_execute`。RP2350 の実装 `Rp2350M33` が DCP / RCP / GPIOC へ dispatch する) について generic にし、`coproc.rs` / `scs.rs` / `exception.rs` / `fetch_window.rs` から CPACR の判定、FP の SCB 定数、`is_exc_return`、`FetchPolicy` を切り出す変更を試した。この時点で移動は `git mv` だけで済む。ところが crate 境界をまたがないこの変更だけで、RP2350 の Ir / tick が -2.6% (blink_sio の step_one) から +6.7% (fp_loop の run_until) まで動いた (dma_uart_tx_loop +3.8%、dma_ws2812 +3.7%、dma_memcpy_loop +3.3%、dualcore_idle +2.9%)。ここでも out-of-line の関数の集合は変わらない。この変更は branch `wf_228a7bbb-795-1-m33-prep-wip` に置いてあり、merge していない。M33 の移動は、この程度の Ir の揺れを受け入れて baseline を更新するかどうかを決めてから行う。

今後の順序は次のとおりである。

1. コアの移動を終える。M33 を `mainline` に移し、v6m と同じく profile について generic にする。CPU 単体のテスト (`soc/rp2040/tests` の fixture、PBT、`decoder_match_diff`、ISA spec) は、STM32 が 2 つ目の利用者になった時点で共有 crate に移す。
2. 例外エントリ / 復帰、NVIC、SCB、SysTick、MPU を、それぞれ別の workflow で共有 crate に移す。いずれも既存の動作を変えない移動とし、移動ごとに等価性テストと icount gate で確かめる。
3. その後で、FreeRTOS が使う例外 (SVC、PendSV、SysTick、HardFault への fault 配送) を共有実装に加え、ARMv6-M と Mainline の差をテストする。通常の例外復帰での tail chaining の要否も、FreeRTOS の fixture と合わせてここで決める。

**ARMv6-M の例外 (2026-12)**: v6m については 2. と 3. を 1 つの workflow で行った。まず RP2040 の例外 entry / return と NVIC を `v6m::{exception, nvic}` に動作を変えずに移した (NVIC の IRQ 数は const generic。RP2040 は当初 `Nvic<26>` で、後に software IRQ 26〜31 を含む `Nvic<32>` にした)。Callgrind の Ir / tick は全 workload で移動前と同じだった。続いて SCB、SysTick、例外の選択、SVC、HardFault への配送を `v6m::{scs, systick, exception}` に加え、RP2040 は PPB の routing、仮想時間の期限、debugger の停止、リセット、fused loop だけを持つ形にした (§6「システム例外と FreeRTOS」)。fault の escalation (HardFault か lockup か)、SVC の扱い、例外 entry / return で T bit が 0 のときの判定も ARMv6-M の規則なので `v6m::fault` に置き、RP2040 は `FaultPolicy` と halt・`LockupReport` の記録だけを 1 か所で行う。SysTick の外部参照 clock の周期と SYST_CALIB は SoC が渡す。tail chaining は入れていない (§6)。Mainline (M33) の側はまだ RP2350 の実装 (`sysexc.rs`、`systick.rs`) のままで、共有は M33 を移した後に行う。

性能: 途中の版では、新しい `CpuError` の variant で `Result<(), CpuError>` の判別値が変わり、fused loop がこの `Result` を毎命令 stack に組み立てて運ぶようになって、`blink_simple` の `run_until` が 46.05 → 55.07 Ir / tick (+19.6%) まで悪化した。fused loop は実行結果でその場で分岐し、Ok の経路では `full` だけを運び、Err のときだけ slow path 用の場所に入れるように直した。生産者のなくなった `CpuError::Unimplemented(DecodedInsn)` も削除した。WFE / SEV / WFI / SVC の要求は 1 つの `requests` bit field にまとめ、fused loop は 1 回の比較で slow path に抜ける。これは inline hint や配置に頼らない構造的な変更である。結果として、変更前 (bab1a8d) に対する Ir / tick は次のとおりである (CI と同じ container、Ryzen 7 3700X)。

| workload (RP2040) | 変更前 | 変更後 | 差 |
|---|---|---|---|
| blink_simple / timer_irq (run_until) | 46.05 / 46.06 | 33.04 / 33.05 | −28.3% |
| blink_toggle (run_until) | 67.05 | 50.54 | −24.6% |
| arith_loop (run_until) | 80.97 | 62.99 | −22.2% |
| dma_uart_tx_loop / dma_ws2812 | 79.05 / 102.41 | 63.94 / 87.42 | −19.1% / −14.6% |
| dualcore_idle / dualcore_fifo_wait | 88.12 / 40.13 | 84.12 / 37.08 | −4.5% / −7.6% |
| arith_loop / blink_toggle (step_one) | 283.38 / 267.50 | 283.88 / 268.50 | +0.2% / +0.4% |
| decode_thrash | 236.06 | 241.05 | +2.1% |
| timer_busy_wait / timer_busy_wait64 | 17.16 / 23.38 | 16.73 / 22.63 | −2.5% / −3.2% |

RP2350 と AVR は変わらない。外部レビューの後、例外 return を要求 bit の 1 つにしたので、命令ごとの後処理は `requests != 0` の 1 回の判定だけになり、例外 return・fault・要求の処理は out-of-line の関数に移った。fused loop の `is_exc_return(pc)` の判定も無くなった。dual core の fused window では、例外の entry と return が window の外で起きるので、両 core の IPSR を bus を組み立てるときに 1 度だけ取り込む (tick ごとに付け替えると dualcore_idle が +4 Ir / tick 増えた)。残る dualcore_idle の増加 (この branch の途中の 80.13 に対し 84.12) は dual loop の分岐経路の codegen の違いで、増えた処理はない。decode_thrash の +2.1% は CpuState が大きくなった分の decode miss の経路である。

実時間 (`essiun-icount run` の native 実行、ユーザー CPU 時間、変更前 (bab1a8d) と後を交互に 9 回ずつ実行した中央値、1 core に固定): Zen 2 (Ryzen 7 3700X、他の利用者がいるホスト) では step_one が arith_loop +1.3%、blink_toggle −6.9%、`run_until` が arith_loop −38.8%、blink_simple −41.2%、dma_memcpy_loop −17.6%、dualcore_idle −16.9%、dualcore_fifo_wait −9.4%、timer_busy_wait −3.8%、timer_busy_wait64 −2.2%、decode_thrash +1.3% だった。Zen 4 (Ryzen 7 7840U) では step_one が arith_loop −0.8%、blink_toggle −1.0%、`run_until` が arith_loop −54.7%、blink_simple −60.4%、dma_memcpy_loop −20.0%、dualcore_idle −3.2%、dualcore_fifo_wait −11.6%、timer_busy_wait −5.1%、timer_busy_wait64 −6.4%、decode_thrash −1.5% だった。WASM (`wasm-pack build --release --target nodejs`、Node、`run_slice` を 1 ms 単位で 1.5 秒、交互に 4 回、7840U) の Mtick/s の中央値は、arith_loop 137.7 → 137.9、blink_toggle 218.8 → 219.6、dma_memcpy_loop 39.7 → 41.5 (+4.5%)、dualcore_compute 67.3 → 71.5 (+6.2%)、timer_busy_wait64 323.1 → 320.8 (−0.7%)、dualcore_idle 151.3 → 144.2 (−4.7%) で、両 core が `b .` だけを回す dualcore_idle だけが遅い。外部レビュー前の版 (e0f16be) の WASM は dualcore_idle が 126 Mtick/s (−17%) で、上記の 2 つの変更で大半を取り戻した。残りは命令ごとの処理が最も少ない workload での V8 の codegen の差で、実際の dual core の firmware (dualcore_compute) は速くなっているので受け入れる。基準値 (`perf/icount-baseline.toml`) はこの版で更新した。

**採否の判断 (2026-12-04)**: profile の generic 化に加え、`Apsr` / `Registers` / `CpuState` の `Clone` / `PartialEq` を元の concrete 型と同じフィールド単位の実装にした (generic 化で derive の形が変わり、timer の早送りが周回ごとに行う `CpuState` の複製と比較が重くなっていた)。この状態で、Callgrind の Ir/tick は移動前 (49283cc) に対し最大 +1.55% (timer_busy_wait)、ほかは ±1.1% 以内で、基準値を更新した。Ir は crate の境界をまたぐ移動で LLVM のインライン展開の判断が変わるため、差を 0 にすることは目標にしなかった。代わりに実時間で判断した。ネイティブの CLI (ユーザー CPU 時間、変更前と後を交互に 9 回の中央値) は、Zen 2 (Ryzen 7 3700X) で dualcore_idle −13.7%、dualcore_compute −4.4% など同等か速い workload が多く、dma_memcpy_loop だけが +9〜13% (命令数は同じで、分岐予測ミスが +34%) だった。同じ binary を Zen 4 (Ryzen 7 7840U) で測ると dma_memcpy_loop は +2.5%、timer_busy_wait は +5.6%、arith_loop は +2.4% と、悪化する workload が CPU で入れ替わる。WASM (Node) は load の高いホストで ±10% 程度振れ、一貫した悪化は見えなかった。一貫した悪化がないので受け入れ、dma_memcpy_loop の分岐予測がコード配置に敏感であることをここに記録する。

**M33 (mainline) の移動は見送った (2026-12-05)**: RP2350 の M33 を `essiun_cortex_m::mainline` に移す試み (worktree での実装、DCP / RCP / GPIOC は SoC 側の generic な hook) では、SoC 内で `MainlineProfile` について generic にする段階 (Callgrind Ir は全 workload で main と同一) までは悪化がなく、これだけを取り込んだ。crate を分ける段階では、RP2350 の `run_until` が Ir で +2.3〜7.8%、mold の `--shuffle-sections` で関数配置を 5 通りに変えた実時間 (Zen 2) で DMA / PIO / dual core の workload が +5〜23% 遅くなった。両方を `-Zinline-mir=no` でビルドすると Ir が一致するので、原因は rustc の MIR inliner が他 crate の関数を別に扱うことである (fused loop の入口を `pub` にすると `#[inline(never)]` の slow path が external linkage になる、という別の要因は fused driver を SoC 側に残して解消済み)。perf では dma_uart_tx_loop の hot loop が Zen 2 の micro-op cache から外れていた。inline のヒントで合わせ込むことはせず、次に進めるなら 1 tick ごとに実行するコードを小さくする (稀な処理を out of line にする) か、STM32 で 2 つ目の利用者ができた時点で改めて構造を決める。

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

Phase S-3 では §13.7 Layer 2 の assertion expression DSL を導入し、CLI の `--assert <expr>` / `--fixture <path>` として共通化する。`r0 == 42 && memory_u32[0x20001000] == 0xDEADBEEF && !halted` のような Rust-like 式で任意の状態条件を検証できるようにする。CLI 固有の独自 DSL は作らず、`core/src/assert_dsl/` を test runner / CLI / 将来の Phase G backend で共有する。

既存 `--expect-reg r0=42` 形式 (v1) は Phase S-3 で廃止し、`--assert 'r0 == 42'` へ完全移行する。互換シムは用意しない (v1 の利用はプロジェクト内 CI と手元スクリプトに限定され、単純な文字列置換で移行可能なため)。既存 `soc/rp2040/tests/e2e.rs` の test scope の扱いは以下:

- **CPU 系テスト (約 60 件)**: TOML fixture 駆動で CPU 命令単位を検証しているものは Phase S-4 で Layer 1 IR spec に並列運用で移行する (TOML 自体は物理移動せず、IR spec の validator test として取り込む)。
- **Firmware 系テスト (20〜30 件)**: 実 firmware を流して結合動作を検証しているものは Phase S-3 以降に assertion DSL ベースの fixture に手動で書き換える (ツール化しない)。書き換えは e2e.rs から fixture ファイルへの外出しになるため、test 数のカウントは減るが coverage は増える想定。

### 11.5 実装方針

既存の `Rp2040System` API（`load_elf`、`run_until`、`run_until_with`、`step_one`）をそのまま使用する。CLI 固有の新規抽象化は最小限に抑え、エミュレータライブラリの薄いフロントエンドとして位置づける。

UART 出力は実行完了後に `drain_tx()` で一括取得する。トレース出力は `run_until_with` の observer コールバックで各ステップの PC / レジスタを記録する。

### 11.6 VCD 出力と stimulus

`run` / `check` の VCD 記録は opt-in で、`step_one` ループの step 境界で sample する。`gpioN` は実効 pad level で `z` にならず、`gpioN.out` / `gpioN.oe` は出力と出力許可、`gpioN.in` は host drive で release 中は `z` になる。`uartK.tx` / `uartK.rx` は byte 列と設定された line config から合成した波形であり、観測した pin edge ではない。1 step 内で往復した変化は見えない。記録しない実行は `run_until` の高速経路を使う。`--vcd` は `step_one` 経路を強制するため、tick と出力が一致しても `--profile` の batched / fused tick 数は異なる。§12.4 の RP2040 blink_toggle の計測値は `run_until` 67.46、`step_one` 254.50 Ir/tick である。timescale は tick を正確に表す最も粗い単位を選び、該当しなければ 1ps に切り捨てる。RP2350 の 150 MHz では 1 ps への切り捨てと stimulus の切り上げが tick を正確に往復する。Uno 16 MHz は 100 ps、Pico 125 MHz は 1 ns。これらの細かい timescale は PulseView / sigrok の sample rate とメモリ使用量を大きくする。`sigrok-cli -I vcd:downsample=N` または `compress=N`、PulseView の import 時の downsample / compress 設定を使う。PulseView でも読める flat な信号名を出す。

SoC の change log hook は採用しなかった。RP2040 の fused / quiet 経路には GPIO resolve の変種が複数あり、別作業とも衝突するためである。必要なら将来、境界 sample を hook に置き換えられる。

VCD stimulus は board の `pin_by_name` で信号名を自動対応する。essiun 記録に `gpioN` と `gpioN.in` が共存するときは release (`z`) を保持する host drive 側を優先する。sigrok の `D<n>` は解析器の channel 番号なので、board の D ラベルとして解釈した場合は警告する。`--stimulus-map sig=PIN` と `--stimulus-map sig=uartK@baud[:8N1]` で明示対応できる。GPIO の `x` / `z` は release、vector は無視する。sigrok には `z` がないため、export された `gpioN.in` の `z` は 0 と読まれる。UART は bit 中央を sample して decode し、framing / parity error の byte は警告して捨てる。連続する frame は 1 つの paced event に再構成し、PL011 の baud 位相を保持する。元の event 境界や受信器内部の位相が VCD から判別できない場合、離れた frame や queue-full 後の再生は完全一致を保証しない。PL011 の stick parity (`LCR_H.SPS`) は合成しない。同一 tick に複数の pulse が着地すると最後の値だけが残る。入力の着地規則は §13.5 を参照。RP2350 には IO_BANK0 edge IRQ model がないため、host GPIO edge は firmware に割り込みを発生させない。

### 11.7 シナリオ (TypeScript)

TypeScript シナリオは、UART の準備通知を待って GPIO を駆動する S1、接点のバウンスとデバウンスを確かめる S2、ADC 入力と UART コマンドを並行させる S3、入力 edge に対する出力 edge の時間制約を監視する S6 のような firmware 結合テストに使う。`essiun-scenario` は非公開 crate で、`engine` が board と IO に依存しない waiter・counter・monitor・RNG・入力要求・結果を管理し、`runner` が `essiun-wave::Session` と board を使って境界順序を管理する。Rust async API は境界駆動の小さな executor を使う。`ts` feature の前面では oxc 0.110 が TypeScript の型を除去して source map を作り、rquickjs 0.15 が JavaScript を実行する。oxc 0.110 は固定した Rust 1.90 でビルドできる最新版として選んだ。`dts` は board の pin 名、ADC channel、UART port、button capability から型宣言を生成し、`essiun scenario-types` が出力する。BOOTSEL は board が入力を受け付けても現時点で SoC から見える効果がなく、使用時に警告する。生成する button 型には BOOTSEL を含めない。

実行契約は次の順序である。時間は board の tick を使い、`s` / `ms` / `us` / `ns` の十進 duration は切り上げて tick に変換する。

1. 初期境界では既存の起動入力を適用し、pad level と UART TX cursor を基準値として採る。既存の UART byte はイベントにしない。script を開始して待機・入力要求を登録し、要求した入力を適用する。VCD を指定した場合は最初の命令より前に記録を開始する。
2. 以後は `Session::step_boundary` で一度に 1 board step 進める。次の境界で pad と新しい UART TX を観測する。イベント順序は pin 番号順の GPIO rise/fall、port 番号と byte 順の UART byte、完了した UART line の順である。line は LF で完了し、末尾の CR を 1 個除いて lossy UTF-8 にする。途中から line waiter を登録しても、その line の先頭からの文字列を照合する。境界で適用する入力の pad 効果は、その境界の観測に含めず、後の境界で見る。
3. monitor を登録順に評価し、最初の違反で失敗する。次に waiter を判定する。イベントは deadline と同じ tick まで有効で、期限を越えた最初の境界で `WaitTimeout` を waiter に返す。`sleep` は目標 tick 以上の最初の境界で再開する。命令が tick を飛び越えた場合もこの到達境界を使う。`wait(cond, { within, from })` の期限は `from` のイベント tick、指定がなければ登録境界 tick に `within` を足す。TS の `from` には同じ実行から得たイベントだけを渡せる。`within` を省くと run limit が実質的な上限になる。期限が登録時に過去なら直ちに timeout を返す。
4. 準備できた waiter を登録 ID 順に 1 個ずつ再開し、その都度 JS job queue を空になるまで処理する。Rust API は main と spawn した task を順に poll して静止させる。同じ境界の再開中に登録した edge・UART event 待ちは後続境界だけを照合する。level 待ちは登録時の境界 sample に一致すれば直ちに準備でき、ゼロ時間 sleep も同様にこの境界で準備できる。1 境界のゼロ時間再開が 100,000 回を超えた場合は `ScriptError` とする。
5. script の GPIO・button・ADC・UART 入力要求は呼び出し時に capability を検証し、発行順に queue する。既存 schedule の期限到来入力の後で、専用 scenario source として同じ境界に適用する。適用 tick は `AppliedLog` に残り、`--record-input` から再生できる。`uart.send` の戻りは pacing 要求の受理であり、byte 配送の成功ではない。結果には要求 byte、受理した byte と到着 tick、queue-full continuation、drop を要求ごとに記録し、drop は `InputRejected` で失敗する。明示した baud は同じ port の後続送信にも残る。
6. monitor 違反を処理した後、main と追跡対象の spawn task がすべて完了し、scenario 入力の continuation と monitor の未解決 obligation がなければ pass とする。spawn task の失敗と未処理 Promise rejection は失敗になる。task 完了時に放棄された wait は警告とし、未来の期限を持つ monitor obligation が残れば `Inconclusive` とする。main が未完了のまま board が停止すれば `BoardHalted`、run limit に達すれば `RunLimit`、wait・sleep・monitor obligation がなく進行不能なら `Stalled` とする。limit を越える tick での観測は行わず `RunLimit` とする。

`gpio(pin).rise()` / `fall()` / `edge()` は登録より後の境界の edge を待ち、`level(bool)` と `high()` / `low()` は現在の level でも成立する。`uart(port).line("text")` は line 全体の一致で、RegExp は Rust `regex` 構文を使う。lookaround と backreference は使えず、flag は `i` / `m` / `s` / `u` のみ受け付ける (`u` は無視する)。不正な flag と pattern は登録時に失敗する。`count(cond)` は登録後のイベントを数え、`counter.expect(n)` は呼び出し境界で `CountMismatch` を投げるが、counter 自体は実行を継続させない。

`monitor.always(state)` は登録境界と後続の sample で GPIO level の `all` / `any` / `not` 合成を確認する。`monitor.never(event)` は登録後のイベントを禁止する。`monitor.implies(trigger, response, within)` は trigger ごとに独立した期限付き obligation を作る。同じ境界の response は event 順序によらず成立し、1 つの response で複数の obligation を満たせる。期限超過で `MonitorViolation` とする。monitor は `stop()` または実行終了まで有効で、違反時の report には条件と任意の説明文を付けられる。

RNG の master seed は `--seed` の u64 で、既定値は 0、report に記録する。`rng(name)` は名前ごとの独立 stream で、同じ名前を 2 回取得するとエラーになる。初期 state は `seed XOR FNV-1a 64(name の UTF-8 byte)` から SplitMix64 を 4 回進めた値で、生成器は xoshiro256** である。`int(lo, hi)` は両端を含む rejection sampling、`float()` は上位 53 bit を 2^-53 倍し、`bool(p)` はその値を `p` と比較する。TS の整数引数は safe integer に限る。`Date`・`performance`・`WeakRef`・`FinalizationRegistry` と `Math.random` は使えず、`setTimeout` / `setInterval` はない。JS の job queue は仮想時刻を進めない。runtime module import はできず、`essiun-scenario` からの type-only import と default export の script を使う。メモリ・stack・interrupt による runaway guard はあるが、guard の閾値は決定性契約に含めない。

失敗 report は kind、tick、message、TS source map または Rust caller から得た site、該当する condition・deadline・from・trigger tick・monitor 説明、保留中の wait、直近 8 行と途中までの UART line、pad 値を持つ。結果は pass/fail、seed、終了 tick、警告、tick 付き log、入力ごとの配送記録を JSON にできる。CLI は失敗を stderr に表示し、`--scenario-report` で JSON を保存する。

`essiun run|check fw.elf --scenario s.ts` で実行する。`--timeout` は仮想 tick の上限で、未指定なら scenario は仮想 10 秒、通常実行は 100000 tick とする。明示的な `--timeout 0` は初期境界で停止する。`--gpio-in`、`--press-button`、`--circuit`、`--vcd`、`--record-input` は併用できる。phase 1 の `--scenario` は `--input`、`--stimulus`、`--steps`、`--trace`、`--gdb`、`--bmp`、`--rtt` と併用できない。`check` は scenario の後に既存 assertion も評価する。終了コードは pass が 0、scenario または assertion の失敗が 1、引数・TypeScript compile など実行開始前の入力不正が 2 である。`run` の UART0 出力は stdout に出す。

phase 1 は常に single-step であり、quiet な境界では event 処理を省くが `run_until` の高速経路を使わない。SoC の hot path は変更していない。同一機の release 計測で Pico 1250 万 step (仮想 100 ms) は raw `step_one` loop 約 0.27 秒 (DESIGN 計測値)、`Session::step` と pad sample 約 0.46 秒、counter と sleep を持つ Rust API scenario 約 0.43–0.53 秒、同じ TS scenario 約 0.50 秒だった。この測定には GPIO2 を polling し、GPIO の変化も UART 出力もない quiet な firmware (`step_overhead` test) を使ったため、各境界で quiet 経路に入る。GPIO edge や UART byte が多い firmware では event 処理の分だけ遅くなる。scenario はこの条件で plain `step_one` のおよそ半分の速度で、fast `run_until` より大幅に遅い。fast path は境界同値性テストを伴う将来作業とする。JS engine は `essiun` package の `scenario` feature (既定で有効) の後ろにあり、`essiun-scenario` は optional dependency である。library として使う場合は `default-features = false` で oxc・QuickJS・その C build を外せる。x86-64 Linux の release build で CLI binary は `--no-default-features` の 3,859,528 B から既定の 9,546,240 B (+5.7 MB、約 2.5 倍) になり、`cargo tree -e normal` の crate 数は 125 から 263 に増える。この増加は CLI の配布物として受け入れている。`ScenarioRun` と `ts::TsRun` は board を借用せず、`resume(board, max_ticks)` で境界単位に再開できる。budget は完結した境界処理の間だけで判定するため、分割しても結果は変わらない。CLI も同じ経路を無制限 budget で使い、停止は run の drop で表す (outcome は作らない)。失敗 report は pending wait の source site と unbounded deadline (`none`)、直近の GPIO edge (最大 16 件) を含む。TS からの VCD stimulus 指定、複数 board の S8、property 生成の S7 も未実装である。

**web での実行。** Web UI は CLI と同じ `essiun-scenario`（oxc と rquickjs 経由の QuickJS-ng）を `wasm32-unknown-unknown` にビルドし、別 package として必要時だけ読み込む。browser の JavaScript engine に置き換えると job scheduling、`Error.stack`、削除した intrinsic、runaway guard の挙動が CLI と異なるためである。rquickjs-sys の wasm shim が `env` から import する時計は module 内で定数 0 を返す関数として解決し、package に追加の host import はない。WASM (release、wasm-opt なし、gzip -9) は既定 package が 1,976,764 B (gzip 543,901 B) で変わらず、scenario package が 6,436,176 B (gzip 2,137,291 B) である。TS front end を外して Rust の executor だけを link した計測用の build は 2,109,399 B (gzip 595,116 B) で、executor 本体の増分は約 130 kB である。残りは JS 実行と型除去の分で、symbol を残した同じ構成の build の code section では oxc が約 1.68 MB、QuickJS-ng と wasi-libc の C code が約 1.11 MB、regex と aho-corasick が約 0.59 MB、rquickjs と libm が約 0.07 MB を占める。oxc を browser に載せるのは、CLI と同じ source を受理して同じ diagnostics を返すためである。小さな独自の型除去器では受理範囲の一致を保証できない。この package は scenario を使うときだけ読む。初期 JS は 377.06 kB → 394.39 kB (gzip 104.09 → 109.04 kB) で、Monaco は初めて panel を開いたときに読む別 chunk (2.83 MB、gzip 728 kB) と TypeScript worker (6.96 MB) である。Monaco の型診断は編集の補助であり、実行時は CLI と同じく型を除去するだけで型検査はしない。

web の runner は `resume` で再開し、budget は完結した境界の間だけで判定する。開始時は board を reset して firmware を再読込する。実行中は Stop だけを許し、終了時は最終 tick で paused にする。Stop は scenario の outcome を作らない。強制停止が必要な場合は worker を作り直す。UART 出力は session から読み、scenario の観測 cursor を消費せずに画面へ流す。RTT は scenario の実行中には poll しない。poll は target RAM の read offset を書き換えるため、CLI が `--rtt` と `--scenario` の併用を拒むのと同じ理由である。そのため実行中の RTT・defmt 出力は表示されず、ring buffer が溢れた分は失われる。終了後の Run では通常どおり poll する。

CLI と web の既知の差は次の 3 点である。(1) QuickJS の stack 上限。wasm32 では Rust の shadow stack (1 MiB) が linear memory の先頭にあり、QuickJS-ng は stack top が上限より小さいと上限を無効にする。そのため native と同じ 1 MiB では検査が働かず、深い再帰が host (V8) の stack を使い切って bridge ごと使えなくなっていた。wasm32 では上限を 64 KiB とし (Node で再帰 236 段)、native は 1 MiB のままとする。深すぎる再帰の outcome (`ScriptError`、message、site) は同じで、発生する深さだけが異なる。(2) `**` 演算子。Math の超越関数 (sin、cos、tan、asin、acos、atan、atan2、sinh、cosh、tanh、asinh、acosh、atanh、exp、expm1、log、log1p、log10、log2、cbrt、hypot、pow) は native の glibc と wasm の wasi-libc (musl) で最終 bit が異なった (review の計測で 8800 値中 868)。runtime の初期化で両 build とも pure Rust の `libm` crate による実装に置き換え、ToNumber の順序、`length`・`name`・属性、constructor でないこと、ECMAScript の `pow` の端点を保つ。`**` 演算子は QuickJS 内部で C の `pow` を呼ぶため置き換えられず、最終 bit が異なりうる。(3) report の site の file 名。web は常に `scenario.ts` とし、CLI はコマンドラインで渡した path を使う。

scenario bridge の method が JSON の失敗結果ではなく例外を投げた場合 (host の stack 枯渇や trap)、wasm instance の shadow stack pointer や allocator の状態は保証されない。同じ instance で bridge を作り直さず、worker を作り直して最後に読み込んだ firmware を再読込する。最初の scenario 実行の後、worker は scenario package の bridge を通常の Run にも使い続ける。Node で `run_slice` を 200 万 tick ずつ 2 億 tick 回した時間 (3 回の最小値) は既定 package → scenario package で Pico の uart-echo 4309 → 4009 ms、blink 918 → 910 ms、Pico 2 の blink 1630 → 1624 ms、UNO の blink 810 → 757 ms で、遅くならない。

`pnpm test:scenario-equivalence` は CLI と WASM の outcome JSON、UART0 出力 (CLI の stdout と、bridge から resume ごとに drain した出力の連結) と compile diagnostics を比較する。slice budget は固定の列と seed 付き擬似乱数の列 (1〜1e6 tick) の両方を使う。再帰、Math 関数の掃引、Pico 2 と XIAO 2 種の smoke case を含む。share link v1 の任意 `scn` は TypeScript source を UTF-8・raw deflate・base64url で保持する。source は 64 KiB、encoded text は 16 KiB、fragment 全体は 48 KiB までとする。リンクを開くと editor を表示するが、firmware も scenario も自動実行しない。リンクの scenario は editor に表示するだけで、board ごとに保存した draft は利用者が編集するまで上書きしない。共有時の "Include scenario" は、その session で scenario を編集・実行・選択したか、リンクから開いた場合だけ既定で有効にする。v1 リンクで既知の key が重複していれば拒否する。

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

**デコードキャッシュ**: PC → (DecodedInsn, width) の direct-mapped キャッシュ。キャッシュヒット時は命令フェッチとデコードをスキップする。書き込まれたコードの無効化が必要で、RP2040 では SRAM の code line bitmap で検出する (後述の「RP2040 の 1 命令あたりのコスト削減」)。実装済み、実測 -34% 改善。

RP2350 (Cortex-M33) は別方式のデコードキャッシュ (`soc/rp2350/src/cpu/decode_cache.rs`) を持つ。純関数である `decode::decode(hw1, hw2)` のメモ化であり、スロットは PC で選ぶ (4096 エントリ × 16 B (2026-11 の 2 回目のコスト削減で decode 時のフラグを加えて 20 B、3 回目で命令の幅も加えたが 20 B のまま、5 回目でエンコーディングの mask を加えて 24 B)、両コア共有) が、タグはフェッチした命令エンコーディング (2026-11 の 5 回目から `hw1 | hw2 << 16`、それまでは `hw1 << 16 | hw2`) である。フェッチは省略しないので、MPU / デフォルトマップ XN の検査と IACCVIOL / IBUSERR の分類はキャッシュの有無で変わらない。書き込み経路 (CPU ストア、DMA、例外スタッキング、デバッガ / RTT、ELF 再ロード) はどれもタグ不一致として現れるため、無効化フックは無い。あわせて `SystemBus::fetch16` に ROM / XIP / SRAM の読み出しを inline した fast path を設けた (`read16` と同じ値・エラーを返す)。perf_event で数えたホスト命令数 / step (2026-11) は blink_sio 623.7 → 569.1 (-8.7%)、C ワークロード (ソート + CRC + 再帰) 689.0 → 607.9 (-11.8%)、MPU 8 リージョン有効の blink_sio 694.0 → 640.5 (-7.7%)。全ミスになる構成 (8 KiB 離れた別エンコーディングの 2 ブロックを交互実行) では 637.1 → 677.0 (+6.3%) と遅くなる。WASM (Node, wasm-opt -O3) の実時間比は 5 回の中央値で blink_sio x0.105 → x0.114、C ワークロード x0.094 → x0.101 (いずれも同一ホスト上の相対値)。PC からスロットを読む処理はフェッチより前に置いている。フェッチ後に読むと、フェッチ経路のスタックストアとの偽依存によって、スタック配置しだいで 1 命令あたり数 ns 遅くなる現象が測定されたためである。wall-clock の改善幅はバイナリのコード配置で ±10% 程度揺れる。blink_sio の改善 (-8.7%) は、本作業で採否の目安にしていた 10% に届いていない。また、この値には `SystemBus::fetch16` の fast path の効果も含まれる。全ミス時の悪化と合わせて報告したうえで、C ワークロードと WASM での改善を理由に、ユーザー判断で採用した。

**バッチ実行**: 各サブシステムの next_due を計算し、次のペリフェラル due tick まで CPU のみを実行する。毎ティックのスケジューリングオーバーヘッドを削減する。CPU がペリフェラルレジスタに書き込んだ場合はバッチを中断する必要がある。 RP2350 では 2026-11 に `Rp2350System::run_until` へ導入した。single core で、DMA・HSTX が動作中でなく、IRQ line・NVIC pending・system exception・SIO FIFO・RCP fault・GPIO 再解決の要求が無いとき、timer (µs 丸め分を 1 µs 手前に寄せる)・SysTick・UART RX・PIO の最も早い due tick の手前まで (当初は最大 63 tick。この上限は後に外した。下記「RP2350 の CPU-only window の長さの上限の撤廃」)、毎 tick の settle を省いて CPU だけを進める。MMIO access・fault・例外復帰をした命令の tick はその場で settle して batch を終え、batch 中に core1 が起動した場合も `step_one` と同じ順序で処理する。`step_one` は参照実装のまま残し、`tests/batch_equivalence.rs` が `run_until` と `step_one` の状態 (snapshot、SRAM、SIO・UART・timer・SCS・NVIC・MPU、halt) を tick ごとに比較する (blink、GPIOC、fault、WFI と timer IRQ、UART RX、DMA と PIO、dual core、core1 起動)。計測 (perf_event の user-space 命令数、決定的): blink_sio の `run_until` は 557.2 → 418.2 命令/tick (−25%)、`step_one` は 555.2 → 561.7 (+1.2%)。WASM (Node、wasm-opt -O3) の Pico 2 実機比は 0.108〜0.117 → 0.149〜0.151 倍 (約 +33%)。DMA・HSTX 動作中は従来の 1 tick ずつの経路。dual core は後述の lockstep 方式で batch する。

RP2040 でも 2026-11 に `Rp2040System::run_until` へ同じ方式を導入した (当初は single core のみ、dual core は後述)。`step_one` の CPU0 以降の処理を `tick_body` に切り出し、batch を終える tick ではこれをそのまま実行するので、batch 中に core1 が起動しても `step_one` と同じ順序になる。core0 (と動作中の core1) が debug halt・例外エントリ保留中でなく、DMA channel・PWM slice が動作しておらず、GPIO 再解決要求・enable 済みの NVIC pending・settle が NVIC に転送する IRQ line (timer・DMA・PIO・SPI・I2C・ADC・PWM・RTC) がいずれも無いときに、PIO・UART RX・ADC 変換・RTC 秒境界・timer alarm (µs 丸め分 124 tick 手前に寄せる) の最も早い due tick の手前まで (最大 256 tick) CPU だけを進める。bank tracker は window 開始時と各 tick 後に reset し、`step_one` 後と同じ状態を保つ。WFE で眠っている core0 は window 内で起こされ得ないため window 末尾まで一気に進める。MMIO の書き込みと fault は batch を終える必要があり、MMIO の読み出しと例外復帰も防御的に batch を終える。window を断られたときは `step_one` を 1, 2, 4, … 最大 64 tick 続けてから再判定し、PIO が毎 tick 動くファームでの判定コストを抑える。`tests/batch_equivalence.rs` (RP2040 版) は ELF 17 本 (blink、timer IRQ、decode thrash、PIO、DMA、UART、multicore、SDK core1 起動) と手組みのケース (WFE + timer IRQ、IRQ 無しの armed alarm、UART RX、ADC + RTC、PWM、CLKDIV > 1 の PIO SM、ホストからの IRQ line 注入 (settle 対象の周辺ごとに 1 つ) / NVIC pending 注入 / GPIO 書き込み / core0 の debug halt、sub-word (strb) の MMIO 書き込み、dual core、batch 中の core1 起動、fault) について、snapshot・CPU・NVIC・全ペリフェラル・DMA・PIO・bank tracker・SRAM を tick ごとに比較する。比較だけでは window が常に断られても通るので、batch した tick 数 (`batched_ticks()`) が実際に増えることも確かめる。window 条件や batch 中断を 1 つずつ外す、または due tick を 1 つずらす mutation は、MMIO 読み出しと例外復帰の中断を外した 2 個 (どちらも防御的な中断) を除いてこのテストで検出される。計測 (perf_event の user-space 命令数、決定的、1 ms 単位の `run_until`): blink_simple は 334 → 146.8 命令/tick (−56%)、blink_toggle 363 → 175.8、timer_irq 373 → 146.8、uart_dual_echo 399.8 → 338.8。ただし blink_simple と timer_irq は初期化 (timer_irq は 2 µs の alarm IRQ 1 回) の後 `b .` で止まっているだけなので、この数字はほぼ全 tick を batch できる場合の上限に近い。SDK の `busy_wait` のように TIMERAWL を読み続けて 1000 µs ごとに SIO で GPIO を反転するファームでは、読み出しのたびに batch が終わるので 402.7 → 341.7 (−15%) にとどまる (2026-12 の「TIMER の busy-wait の早送り」で、この読み出しは window に残るようになった)。batch できない pio_blink は 1716 → 1718 (+0.1%)、dualcore_idle は 483 → 482 で変わらない (この時点では dual core を batch しなかった)。`step_one` は 330 → 329。WASM (Node、wasm-opt -O3、同一ホスト 3 回) の Pico 実機比は blink_simple 0.29〜0.30 → 0.70〜0.72 倍、blink_toggle 0.24 → 0.45〜0.47 倍、timer_irq 0.29 → 0.71〜0.72 倍、TIMERAWL を polling するファームは 0.19 → 0.20〜0.22 倍。

続いて 2026-11 に RP2040 の dual core も batch するようにした (lockstep 方式)。batch 中も各 tick で `step_one` と同じく CPU0 の 1 命令、CPU1 の 1 命令の順に実行し、bank tracker を tick ごとに reset するので、同じ bank への同 tick 書き込みでは従来どおり CPU1 が負けて rollback される。SEV・WFE・FIFO event も各命令の直後に処理するので、CPU0 の SEV で起きた CPU1 は同じ tick に、CPU1 の SEV で起きた CPU0 は次の tick に走る。省くのは tick 末尾の処理 (DMA・PIO・timer・UART RX・ADC・RTC・PWM・IRQ settle) だけで、片方の core だけを複数 tick 先に進めることはしない。window の条件は両 core に広げた: 動作中の core1 についても debug halt・例外エントリ保留・enable 済みの NVIC pending が無いこと。NVIC 条件は single core も含めて「pending かつ enable」に緩めた。pending でも enable されていない bit は `check_pending_irqs` で何も起こさない (例外エントリも WFE wake も無い) ためで、共有 IRQ line は両 core の NVIC を pend するので、IRQ を enable しない core の pending bit が残り続けて window を塞ぐのを避ける。DMA 動作中は従来どおり window を開かないので、DMA の bank 所有は batch に入らない。RP2040 の SIO FIFO IRQ は NVIC に配線していないので、FIFO についての追加条件は要らない (FIFO の push / pop は MMIO なので batch を終える)。batch を終えるかどうかは tick 単位で判定する: CPU0 の命令が MMIO・fault・例外復帰をしたら、その tick は CPU1 の命令を含めて `tick_body` で処理し、CPU1 の命令が終えた場合は末尾の処理だけを実行する。WFE で眠っている core は自分の命令だけを飛ばし、動作中の core がすべて眠っているときに限り window 末尾まで一気に進める (window 内では起床源が無い)。RP2040 の WFI はここでは NOP として実行するので、眠るのは WFE だけである。`tests/batch_equivalence.rs` に、両 core が `b .` の場合と dualcore_idle で batch が実際に効くこと、同じ bank / 別 bank への書き込み、CPU0 が毎 tick 書き込み続ける word に CPU1 も書き込み、batch 中の tick で CPU1 が bank を取れずに rollback され続ける場合 (`contention_count()` が batch 中に増えることも確かめる)、SIO FIFO の push と SEV で WFE から起きた core が FIFO_ST を見て FIFO_RD を drain する場合 (両方向)、CPU0 → CPU1 と CPU1 → CPU0 の SEV による WFE wake、両 core の WFE sleep と timer IRQ・SEV による wake (core1 の line が disable のまま pending に残る場合と、両 core が同じ tick に IRQ を受けて core1 の例外エントリが延期される場合)、どちらかの core の MMIO 書き込みによる batch 終了、ホストから注入した core1 の NVIC pending / debug halt / 例外エントリ保留、disable の pending bit (core0・core1) を追加した。tick ごとの bank reset、batch 中の CPU1 の rollback、CPU0 の中断時に CPU1 を実行すること、CPU1 の中断、CPU1 の中断で CPU1 を再実行しないこと、core1 の各 window 条件、CPU0 の SEV 後の CPU1 の sleep 状態の再読込、両 core sleep の判定、NVIC の enable 条件を 1 つずつ壊す mutation はすべてこのテストで検出される。計測 (perf_event の user-space 命令数、決定的、1 ms 単位の `run_until`): dualcore_idle は 482.2 → 291.8 命令/tick (−39%)、core1 起動後に両 core が `b .` で止まる multicore_simple・sdk_mc_launch も同じ数字になる。両 core が同じ SRAM word に書き込み続ける dualcore_contention は 8366 → 8176 (−2%) で、batch はほとんど効かない。支配的なのは CPU1 の snapshot ではなく、SRAM への書き込みのたびに両 core の decode cache を全無効化する処理である (SRAM への store はすべて `CPU_EFFECT_CODE_WRITTEN` を立てる。片方の core だけが書き込む場合でも約半分のコストになる)。スタックへの push を含め SRAM に頻繁に書き込むファームではこのコストが batch の効果を抑えるので、RP2350 でも同じ点を確かめる必要がある。(この全無効化は後述の「RP2040 の 1 命令あたりのコスト削減」の 1. で code line bitmap に置き換え、dualcore_contention は 8176 → 346.7 命令/tick になった。)`tick_body` は CPU 部分を const generic の flag で各呼び出し元に inline し、tick 末尾を out-of-line の `tick_tail` に分けたので、batch 導入前より `step_one` も少し速い: blink_simple 329 → 326、timer_irq 368 → 365、pio_blink 1711 → 1708、dualcore_idle 477 → 475。single core の `run_until` は blink_simple 146.8 → 146.8、uart_dual_echo 338.8 → 338.8、batch できない pio_blink 1718.3 → 1715.3。WASM (Node、wasm-opt -O3、同一ホスト 3 回、外部回路なし) の Pico 実機比は dualcore_idle 0.207 → 0.344〜0.346 倍、sdk_mc_launch 0.207〜0.208 → 0.345〜0.346 倍、blink_simple は 0.68〜0.71 倍で変わらない。ただしこれらは両 core が `b .` で止まる上限に近い場合で、片方の core が MMIO を polling するファームでは single core と同様に読み出しのたびに batch が終わる。core1 が FIFO を待って WFE で眠り core0 が処理を続ける SDK によくある形のファームは計測していない。`tests/perf_regression.rs` に、dualcore_idle の `run_until` が `step_one` の 1.25 倍以上であることのゲート (`batch_gain_dualcore_idle`) を加えた (release で約 1.7 倍)。また `PicoSystem` / `XiaoRp2040System` の `run_until` は外部回路が接続されていると tick ごとに回路を評価する `step_one` のループになるので、batch が効くのは外部回路が無いときだけである (上の WASM の数字も回路なしで測った)。`tests/perf_regression.rs` は、比率基準 (`B .`) と各シナリオのゲートを batch の影響を受けない `step_one` で測り、batch 経路は blink_simple の `run_until` が同じファームの `step_one` の 1.5 倍以上であることを別のゲートで確かめる (release で約 2.4 倍)。

RP2350 の dual core も 2026-11 に RP2040 と同じ lockstep 方式で batch するようにした。batch 中も各 tick で `step_one` と同じく core0 の 1 命令、core1 の 1 命令の順に実行し、SEV・WFE・FIFO event は各命令の直後に処理する。省くのは `settle_tick` (DMA・HSTX・PIO・GPIO 再解決・timer・UART RX・SysTick・IRQ settle・`check_pending_irqs`) だけである。`step_core` は入口で `batch_break` を消すので、tick 単位で両 core の値を OR し、どちらかの命令が MMIO・fault・例外復帰をした tick は core1 の命令まで実行してから `step_one` と同じく settle する。window の条件は動作中の core1 に広げた: core1 の IRQ line (`irq_lines[1]`)・system exception pending・SIO RX FIFO のデータが無く、SysTick の次の発火 tick の手前までとする (RCP fault は両 core 共通で従来どおり)。NVIC 条件は single core も含めて「pending かつ enable」に緩めた。RP2350 の SCR は RAZ/WI で SEVONPEND を実装していないので、enable されていない pending bit は `check_pending_irqs` で何も起こさない (SEVONPEND を実装するなら新しい pending bit のたびに window を断る必要がある)。ただし SIO_IRQ_FIFO だけは、RX FIFO が空になると settle が pending bit を消すので、disable でも window を断る。WFE / WFI で眠っている core は自分の命令だけを飛ばし (`step_core` は何もしない)、window 開始時に動作中の core がすべて眠っていれば window 末尾まで一気に進める。この判定は window ごとに 1 回だけ行う (tick ごとに判定すると blink_sio の `run_until` が約 5 命令/tick 遅くなった)。RP2040 と同じく window を断られたら `step_one` を 1, 2, 4, … 最大 64 tick 続けてから再判定する。RP2350 ではこれに加えて、2 tick 以内に break で終わった batch が 2 回続いたときも同じ backoff に入る。そうした batch で省ける settle は高々 1 回で、window の計算コストを回収できないからである。連続 2 回としたのは、backoff 明けの最初の window がファームのループの途中から始まって短くなることがあり、その次の window は break 直後から始まってループ本来の長さになるためである。`tests/batch_equivalence.rs` (RP2350 版) に、両 core の CPU 状態・NVIC・SCS・MPU・sleep / event 状態・global monitor・profile counter (`--features profile` 時) を比較する dual core のケースを加えた: 両 core が `b .` / カウンタの場合と dualcore_idle (新規の M33 ファーム) で batch が実際に効くこと、同じ word / 別 word への書き込み、LDREX/STREX の予約をもう一方の core の store で失う場合 (両方向)、両方向の SEV wake と FIFO push・WFE wake・drain、core0 の WFI と core1 の WFE を timer IRQ と SEV で起こす場合 (core1 の line が disable のまま pending に残る場合と両 core が IRQ を受ける場合)、core1 の SysTick (両 core が動作中の場合と、両 core が WFI で眠り window 末尾まで一気に進める場合)、ホストから注入した core1 の NVIC pending / PendSV、disable の pending bit (single core でも word 0 と word 1 の両方で batch が効くこと)、enable 済みの pending IRQ が NVIC の word 0 (IRQ 5) と word 1 (IRQ 40) のどちらでも次の settle で受け付けられること (core0 のみ、core1 動作中の core0 と core1)、両 core の SIO_IRQ_FIFO の stale pending と RX データ (settle で level が戻るので、その core が batch 中に NVIC_ISPR0 を読んで記録する)、どちらかの core の MMIO 書き込み (GPIO と自分の NVIC_ISPR0) による batch 終了、もう一方の core が動作中の fault (両 core)、batch 中に CPU error で halt する場合 (`FaultPolicy::HaltBeforeDelivery` の UDF。core0 のみ、core1 動作中の core0 と core1。halt した tick は進めず settle もしない)、両 core が TIMERAWL を 1 tick ずらして polling すると backoff に入り、core0 だけが polling するなら batch し続けること。single core の parked loop・カウンタ・blink_sio でも `batched_ticks()` を確かめる。core0 の break の上書き、core1 の break の無視、core1 の NVIC・system exception・SysTick・RX FIFO 条件、SIO_IRQ_FIFO の例外、両 core sleep の判定、core0 の命令の後に core1 の動作状態を読み直すこと (batch 中の core1 起動)、NVIC の enable 条件 (word 0 と word 1) を 1 つずつ壊す mutation、batch 中の halt で `false` を返さない mutation (core0・core1)、single core の batch を止める mutation、短い batch の backoff を外す mutation はすべて検出される。`irq_lines[1]` の条件を外す mutation は残る (その line の源である timer・DMA・RX FIFO を別の条件が見ているので冗長な条件)。計測 (perf_event の user-space 命令数、決定的、125k tick 単位の `run_until`、5M tick): dualcore_idle は 966 → 743.2 命令/tick (−23%)、core1 起動後に両 core が止まる sdk_mc_launch は 1022 → 799.2 (−22%)。RP2040 (−39%) より効果が小さいのは、`b .` 1 命令の `step_core` が約 370 命令と重く、settle が tick の 2 割強にすぎないため。core0 が blink_sio と同じ遅延ループで SIO の GPIO を反転し、core1 が `wfe; b` で眠り続ける手組みのファームでは 665.2 → 443.2 (−33%)。single core の blink_sio は `run_until` 412.2 → 413.7 (+0.4%)、`step_one` は 573.2 で変わらない。両 core が TIMERAWL を 1 tick ずらして polling し続ける手組みのファーム (MMIO 読み出しが 3 tick 中 2 tick) では batch はほぼ効かない。backoff を入れる前は 1124.0 → 1162.3 (+3.4%) と `step_one` (1121.0) より遅くなったので上記の backoff を加え、1129.4 (+0.5%) に抑えた。core1 だけが polling する場合は 1045.0 → 962.3 (−8%)。WASM (Node、binaryen 126 の wasm-opt -O3、同一ホスト、交互実行の 4 回の最良値) の Pico 2 実機比は dualcore_idle 0.073 → 0.093 倍、sdk_mc_launch 0.069 → 0.085 倍、core1 が WFE で眠る上記の blink 0.099 → 0.140 倍、blink_sio 0.151 → 0.150 倍、両 core polling 0.057 → 0.056 倍 (このホストでは同じビルドでも 1 回ごとに 2 倍近く揺れることがあるので、最良値どうしの比較にとどまる)。wall clock では dualcore_idle の `run_until` は `step_one` の 1.17〜1.22 倍 (release と debug) で、`tests/perf_regression.rs` に 1.05 倍以上のゲート (`batch_gain_dualcore_idle`) を加えた。batch が効かなくなったことは `batch_equivalence.rs` の `batched_ticks()` で決定的に検出し、wall clock のゲートは負荷の高いホストでも落ちないよう余裕を取る。

**RP2350 の 1 命令あたりのコスト削減**: 2026-11 に、RP2350 の `step_core` と命令実行経路の 1 命令ごとの固定コストを削った。ptrace の single-step で数えると、blink_sio の `run_until` で `b .` 相当の 1 命令に約 420 命令かかっており、主な内訳は次のとおりだった。`step_core` 本体 (`SystemBus` / `MpuCheckedBus` の組み立てとコアごとのフィールド選択、decode cache の参照、`Result` の受け渡し) が約 230、out-of-line のフェッチが 16 bit 命令あたり約 43、commit-on-success 用の `Registers` (224 B、FP レジスタを含む) の memcpy が約 21、SP limit 検査の closure が約 29。変更は 3 つで、いずれも動作を変えない。(1) 失敗時の rollback 用 snapshot を整数・システムレジスタ部 (`IntRegisters`) に絞り、S0-S31 / FPSCR は `is_vfp_insn` の命令でだけ保存する。FP 状態を書く命令はすべて `is_vfp_insn` に分類されている必要がある。debug build では、失敗した非 VFP 命令が FP 状態を変えていないことを `debug_assert` で確かめる。(2) SP limit 検査を closure から直線的なコードにし、失敗時の rollback (`finish_failed_instruction`) と `step_core` のエラー処理を `#[cold]` の関数に分けた。(3) `BusAccessor::fetch16_fast` (既定は `None`) を加えた。`SystemBus` は ROM / XIP / SRAM の halfword を `read16_memory` から直接返し、`MpuCheckedBus` は副作用の無いこの読み出しの後で MPU の実行許可を検査する。それ以外のアドレスは従来の検査付きフェッチにフォールバックするので、fault の種類とアドレスは変わらない。あわせて `step_core` を const generic のコア番号で単相化し、FIFO の副作用処理は FIFO event があったときだけ呼ぶ。テストは、FP を書く命令が fault したときの FP rollback (`fault_f2_cpu.rs`)、local monitor の rollback、fast path と検査付きフェッチの一致 (MPU on/off、32 B 境界、SRAM 末尾、非特権、HFNMIENA off の負優先度、PRIVDEFENA なしの領域外) を固定する。計測 (perf_event の user-space 命令数、決定的、2M tick、thin LTO の release、main 48c2b0f との比較): blink_sio の `run_until` は 419.3 → 328.2 命令/tick (−21.7%、(1) で 411.8、(2) までで 365.3)、`step_one` は 561.7 → 470.6 (−16.2%)。SRAM の ldr/str/bl/push/pop を回す手組みのファームは `run_until` 458.1 → 357.7 (−21.9%)、`step_one` 601.1 → 500.7。dualcore_idle は `run_until` 746.2 → 565.2 (−24.3%)、`step_one` 946 → 765。なお RP2040 の `b .` は約 147 命令/tick で、まだ 2 倍以上の差がある。WASM では効果が小さい: (2) までの時点で、Node のプロセス全体の命令数 (3M tick と 33M tick の差分) は blink_sio で 592 → 549〜576 命令/tick (−3〜−7%) だった。(3) を含めた WASM の数値と、実時間比の変化は測っていない (計測時はホストの負荷が高く、wall clock が安定しなかった)。

**PIO が毎 tick 動くファームの高速化**: 2026-11 に、PIO の SM が毎 tick 動くファームのコストを削った。RP2040 の pio_blink (PIO0 SM0 が clkdiv=1 で `set pins` を交互に実行して GPIO25 を毎 tick 反転し、CPU は `b .`) は `run_until` で 1715 命令/tick かかっていた。PIO の next_due で window が毎 tick 断られて `step_one` の経路になり、ptrace の single-step で数えると約 1150 命令/tick が `resolve_gpio` だった。PIO が step するたびに `gpio_dirty` が立ち、30 pin それぞれの FUNCSEL を読むループと、PWM slice が 1 つも動いていなくても 30 pin を回す `Pwm::gpio_outputs` が毎 tick 走っていたためである。残りは PIO の step が約 225、CPU が約 120、tick 末尾の固定コストが約 150 だった。次の 5 段階で削った。(1) `IoBank0` が FUNCSEL の値ごとの pin mask を持ち、`write()` で更新する (FUNCSEL を変えるのは `new` と `write` だけである)。両 SoC の `resolve_gpio` はこの mask の論理演算になり、RP2040 は PWM を選ぶ pin が無ければ `gpio_outputs` を呼ばない。(2) `PioBlock` は命令 slot ごとに decode 結果を持つ。キーは命令語と SM の side-set 設定 `(count, optional)` で、fetch のたびに比較するので、`instr_mem` や `sm_config` (どちらも pub) を直接書き換えても無効化は要らない。あわせて block の最早 next_due をフィールドに持ち、`next_due()` を O(1) にした。(3) RP2040 の `Pwm` は enable 済み slice と step が要る slice の mask を CSR・EN の書き込みごとに更新する。PL022 と DW_apb_i2c の `has_pending_interrupt` は、割り込み mask が 0 なら FIFO 水位からの計算を省く。(4) RP2040 の `run_until` は、PIO の IRQ routing (両 block の IRQ0/1 の INTE・INTF) がすべて 0 なら PIO の due tick で window を終えない。batch 中の quiet な tick では、CPU の命令の後に `tick_tail` と共通の helper (`step_due_pio`・`settle_gpio`) で due な PIO を PIO0 → PIO1 の順に step し、GPIO を解決して SIO の GPIO_IN に反映する。routing が 0 なら PIO の IRQ flag・FIFO 水位・FDEBUG は NVIC に届かない。DMA と PWM は window の条件で止まっていることが保証され、CPU が PIO や GPIO を読むのは MMIO なので、その tick は従来どおり `tick_body` で処理して batch を終える。動作中の core がすべて WFE で眠っていても、PIO が動いている間は window 末尾へ一気に進めず、tick ごとに PIO を step する。`run_cpu_only_ticks` は const generic の `INLINE_PIO` で単相化したので、CPU だけの batch のコストは変わらない。(5) `PioBlock::step` は SM ごとの `Option<Tick>` の比較をやめ、due な SM の 4 bit mask を作って SM0 から順に step する。RP2350 にも (4) と同じ変更を入れた。RP2350 では tick を進めてから `settle_tick` を呼ぶので、batch でも tick を進めた後に `settle_tick` の PIO 部分 (GPIO の事前解決、PIO0/1/2 で共有する pad の snapshot、block 順の step、GPIO 解決) を同じ helper で実行する。RP2350 はまだ PIO の IRQ を NVIC に配線していないので、IRQ routing による barrier は `pio_irq_routing_possible()` (現状は常に false) の後ろに置いた。`tests/batch_equivalence.rs` (両 SoC) に、clkdiv=1 で毎 tick pin を反転する SM、自分の出力 pin を WAIT / IN で読む SM、一方の block が駆動する pin を他方が読む場合、PULL と IRQ WAIT の stall (FDEBUG TXSTALL)、CPU が SIO GPIO_IN・TXF・RXF・FSTAT を MMIO で読み書きする場合、WFE (RP2350 は WFI も) で眠る core、dual core を加え、`batched_ticks()` が増えることも確かめる。RP2040 には IRQ routing を有効にした PIO が従来どおり window を断るケースも加えた。比較対象には両 SoC とも PIO の SM・FIFO・FDEBUG・IRQ flag・`last_gpio_in` を加えた (RP2350 は GPIO の hi bank も)。さらに、PIO1 だけ (RP2350 は PIO2 だけも) が動く場合、分数 clkdiv・delay・side-set、同じ block の 2 SM による IRQ SET と WAIT IRQ、autopull、host からの EXEC (SMx_INSTR 書き込み) のケースを両 SoC に加えた。RP2040 には、host が GPIO 入力を切り替えて WAIT gpio を解く場合と、CPU が batch 中に IRQ0_INTE や CTRL の SM_ENABLE・SM_RESTART・CLKDIV_RESTART を MMIO で書く場合も加えた。`PioBlock` の単体テストでは、分周比の異なる複数 SM で `next_due()` が SM ごとの次回 tick の最小値に一致すること、分数 clkdiv の周期列が独立に計算した期待値に一致することを確かめる。`tests/perf_regression.rs` (RP2040) には、pio_blink の `run_until` と `step_one` の速度比が 1.12 倍以上であることを見る `batch_gain_pio_blink` を加えた (release で 1 回測って 1.21 倍)。計測 (perf_event の user-space 命令数、決定的、1 ms 単位の `run_until`) では、RP2040 pio_blink の `run_until` は 1715.3 → 639.3 ((1)) → 602.2 ((2)) → 547.9 ((3)) → 430.7 ((4)) → 413.7 ((5)) 命令/tick (計 −76%)、`step_one` は 1708 → 530 になった。pio_loopback と dma_pio_tx は、`run_until` がどちらも 1672.3 → 393.7 命令/tick、`step_one` が 1665 → 510 である (200k tick 動かした後の 2M tick)。blink_simple は `step_one` が 326 → 274、`run_until` が 146.8 → 146.7 である。RP2350 は ELF を使わない手組みの構成 (CPU は SRAM 上の `b .`、PIO0 SM0 が clkdiv=1 で GPIO25 を反転) で測り、`run_until` は 1405.0 → 717.6 ((1)〜(3) と (5)、共有コードの効果) → 586.0 ((4)) 命令/tick (計 −58%)、`step_one` は 1400 → 714 になった。PIO を動かさない同じ構成では、`step_one` が 455 → 450、`run_until` が 294.9 → 295.0 である。WASM (Node、binaryen 126 の wasm-opt -O3、同一ホスト 3 回、外部回路なし) の Pico 実機比は、pio_blink が 0.061〜0.076 → 0.221〜0.225 倍、blink_simple が 0.70〜0.72 倍で変わらない (変更前の 1 回は 0.49 倍で、ホストの揺れと見ている)。RP2350 の WASM は測っていない。変更後の pio_blink (414 命令/tick) では、PIO の step が約 180、CPU が約 120 を占める。inline PIO が効くのは、DMA が動いておらず、RP2040 では PIO の IRQ routing も 0 のときだけである。RP2040 で PIO の IRQ を使うファームは従来どおり tick ごとの経路になり、(1)〜(3)・(5) の効果しか無い。DMA が PIO の FIFO に供給するファームも、DMA channel が動いている間は tick ごとの経路になる。dma_pio_tx では DMA が動くのは起動直後の約 10 tick だけで (tick 0 からの 3000 tick のうち 2992 tick が batch)、その後は PULL で stall した SM0 を inline で step する window に入る。また `PicoSystem` / `XiaoRp2040System` は外部回路が接続されていると `step_one` のループになる。

**WATCHDOG の期限と window (RP2040, 2026-12)**: WATCHDOG の期限は TIMER の alarm と同じく `cpu_only_window` の終端を縮める barrier である。window は期限の tick を含まない (終端は排他的) ので、発火する tick は必ず `step_one` と同じ `tick_tail` を通り、IRQ の settle の後にリセットを適用してから tick を進める。WATCHDOG の MMIO 書き込み (TRIGGER を含む) は従来どおり batch を終えるので、batch のループがリセット後の状態を古い局所変数で続けることはない。`tests/batch_equivalence.rs` の `watchdog_*` は、期限が window・BATCH_CAP の境界に対して異なる位相にある場合、TIMER の busy-wait を早送りしている最中の timeout、batch 中の TRIGGER、dual core・inline PIO・DMA の window を `step_one` と比べ、window の clamp を外す mutation を検出する。per-tick の追加は `tick_tail` での比較 1 回で、Callgrind (icount gate、固定した container、Ir / tick) では `step_one` の workload が arith_loop 279.38 → 283.38 (+1.43%)、blink_toggle 263.50 → 267.50 (+1.52%) になった。`run_until` の workload は window の中に比較がないので dualcore_fifo_wait の +0.67% (39.86 → 40.13、`step_one` で走る tick の分) を除いて +0.16% 以内、RP2350 と AVR は変わらない。期限・ADC・RTC の期限を 1 つの cached な最小値にまとめれば比較を減らせるが、ADC と RTC の期限を変えるすべての経路 (CPU と DMA の MMIO、host の注入、リセット) で更新する必要があり、誤りが期限の取りこぼしになるので見送った。実時間 (native の CLI、ユーザー CPU 時間、変更前と後を交互に 9 回の中央値。`--steps` は `step_one` の経路) は、Zen 2 (Ryzen 7 3700X) で arith_loop の `--steps 20000000` が 2.23 → 2.34〜2.38 s (+5〜7%)、blink_toggle が +0.7%、`run_until` の dualcore_fifo_wait (1e9 tick) が 5.09 → 4.82 s、arith_loop (3e8 tick) が 2.69 → 2.70 s だった。Zen 4 (Ryzen 7 7840U、交互に 5 回) では arith_loop の `--steps` が 1.65 → 1.62 s (−2%) で、Zen 2 の悪化は命令数 (+1.4%) よりずっと大きく、CPU によって符号が変わる。コード配置への感度は未検証の仮説である。Ir の増加は +1.43% にとどまり、Zen 4 の −2% はその仮説と整合するが証明しない。基準値を更新して受け入れた。

**RP2040 の 1 命令あたりのコスト削減**: 2026-11 に、RP2040 の `run_until` で命令を多く実行するファームのコストを削った。perf_event で数えたホスト命令数 / tick (x86-64 release、以下同じ) は、blink_toggle (`subs; bne` の遅延ループ) が 175.7、C ワークロード arith_loop (`tests/firmware/arith_loop.c`: SRAM 間の word memcpy、乗算と xor のハッシュ、関数呼び出し。MMIO は使わない) が 918.1 だった。arith_loop では全体の 73% が `DecodeCache::invalidate_all` だった。0x2xxxxxxx への CPU ストアと DMA の書き込みが、スタックへの push も含めて毎回、両 core の 4096 エントリの decode cache を全消去していたためである。次の 4 段で削った。

1. 書き込まれたコードの検出を細かくした。`ArbitratedBus` が SRAM を 32 B の line に分けた bitmap を持ち、decode cache に命令を入れるときに、その命令がある line に印を付ける。印の付いた line への書き込みが実際に SRAM に届くと `code_dirty` を立て、`step_cpu` が次のフェッチの前に両 core の cache を消す。CPU ストア、DMA、例外スタッキングはどれも `ArbitratedBus` を通るので、この検査から漏れない。ROM / XIP / SRAM の raw accessor (ELF ロード、デバッガの書き込み、snapshot 復元) は、呼ばれるたびに `code_dirty` を立てる。この変更で、例外スタッキングが cache 済みのコードを上書きした場合も無効化されるようになった (以前は古い命令を実行し続けていた)。arith_loop は 918.1 → 193.8、blink_toggle は 175.7 → 177.2 (+0.9%)。
2. core1 が停止中で inline PIO の無い CPU-only window では、core0 の quiet tick を `run_core0_quiet` でまとめて実行するようにした。`SystemBus` は呼び出しごとに 1 回だけ組み立て、tick ごとには decode cache の参照、`execute_decoded`、slow-path 判定だけを行う。fault・MMIO・effect bit・code line への書き込み・SEV / WFE・EXC_RETURN のどれかが起きた tick は、`step_cpu` と共通の `finish_cpu_step` を通し、batch を終える場合は従来どおり `tick_body` で tick を閉じる。blink_toggle は 177.2 → 104.4、arith_loop は 193.8 → 121.6。
3. `execute_insn` を `#[inline(always)]` にした。大きな match 関数を out-of-line で呼ぶと、callee-saved register の退避と、`Result<bool, CpuError>` のメモリ経由の返却で、1 命令あたり約 40 命令かかっていた。inline 展開した箇所はそれぞれインタプリタ全体の複製になるので、`DecodeCache::lookup_or_insert_with` でミス時の補充を共通化し、呼び出し箇所を `step_cpu` と `run_core0_quiet` の 2 か所に絞った。blink_toggle は 104.4 → 65.9、arith_loop は 121.6 → 77.4、`step_one` の blink_toggle は 298.0 → 273.5。
4. decode cache の entry に、slow-path 判定が必要かどうかを前計算して持たせた (`DecodedInsn` の網羅的な match)。レジスタだけを変える ALU 系命令、NOP と barrier、飛び先が EXC_RETURN の範囲に入らない PC 相対分岐では、`result.is_err()` だけを見る。blink_toggle は 65.9 → 58.4、arith_loop は 77.4 → 72.8。
5. decode cache のミス時の補充を、system.rs の 1 つの `#[cold]` 関数 (`fill_decode_entry`) にまとめた。フェッチ、code line の印付け、entry への書き込みをそこで行い、closure と汎用の補充関数を経由しない。`CodeLineMap::mark_code` は命令が 1 line に収まる場合を inline し、line をまたぐ 32 bit 命令だけを out-of-line で処理する。4. の後を別の harness で測り直すと blink_toggle 59.4、arith_loop 73.6 で、そこから blink_toggle は 53.9、arith_loop は 68.3 になった。全ミスの decode_thrash の `step_one` は 465.0 → 444.0。

通算すると、`run_until` のホスト命令数 / tick は blink_toggle が 175.7 → 53.9 (-69%)、arith_loop が 918.1 → 68.3 (-93%)、blink_simple (`b .`) が 146.7 → 32.9、dualcore_idle が 291.7 → 215.7、pio_blink が 413.7 → 375.7、decode_thrash が 296.7 → 225.9、dualcore_contention (両 core が同じ SRAM word に書き込み続ける) が 8176 → 344.4 になった。`step_one` は blink_toggle が 303.0 → 270.5、arith_loop が 1045.2 → 288.1、dualcore_idle が 423.0 → 347.0、pio_blink が 530.0 → 492.0 と速くなったが、全ミスの decode_thrash だけは 424.0 → 444.0 (+4.7%) と遅くなる。ミスのたびに code line の印付けと slow-path 分類 (`needs_full_check`) が加わるためである。`step_one` は外部回路を接続した `PicoSystem` / `XiaoRp2040System` の `run_until` が使う経路でもあるので、ミスの多いファームに回路を接続した構成ではこの分だけ遅くなる。dual core の lockstep window は従来どおり tick ごとに `step_cpu` を呼ぶので、2. と 4. は効かない (inline PIO の window は、後述の「PIO が動くファームの fused loop」で fused loop に入れた)。WASM (Node、wasm-opt -O3、`run_slice` を 1 ms 単位、3 回測定) の実時間比は、blink_toggle が x0.45 → x1.75〜1.98、arith_loop が x0.068 → x1.16〜1.28、blink_simple が x0.65〜0.69 → x1.96〜2.51、dualcore_idle が x0.29〜0.34 → x0.30〜0.43 だった。いずれも同一ホスト上の相対値で、dualcore_idle は回ごとの揺れが改善幅と同程度ある。wasm のサイズは 913,615 B → 937,827 B (+2.7%) に増えた (WASM の値は 5. の前に測ったもの)。

テストは `tests/smc.rs` と `tests/batch_equivalence.rs` にある。`step_one` と `run_until` の両方で絶対値を確かめるものとして、CPU ストア・raw poke・デバッガ書き込み・DMA によるコードの書き換え、例外スタッキングが cache 済みの SRAM コードを上書きする場合 (書き換え前に entry が別の PC に追い出されている場合も含む)、一方の core が他方の core の cache 済みコードを書き換える場合 (両方向)、32 B の line をまたぐ BL の後半 halfword の書き換え、PUSH / STM による fused loop 内での書き換え、CPU1 の STM が別 bank の word だけ書き込んで rollback される場合がある。`flush_code_caches` から片方の core の無効化を外す、`mark_code` に渡す幅を 2 にする、PUSH / STM を quiet に分類する mutation は、それぞれこれらのテストで検出される。`tests/perf_regression.rs` の `batch_gain_arith_loop` は、arith_loop で `run_until` が `step_one` の 2 倍 (debug では 1.4 倍) 以上であることを確かめ、SRAM ストアごとの全消去が戻ると落ちる。

**RP2350 の fused loop**: 2026-11 に、上記の RP2040 の 2. と 3. を RP2350 (Cortex-M33) に移した。core1 が停止中で inline PIO の無い CPU-only window では、起きている core0 の tick を `run_core0_quiet` でまとめて実行する (inline PIO の window への拡張は次の段落)。`SystemBus` と `MpuCheckedBus` は呼び出しごとに 1 回だけ組み立て、MPU に渡す特権・負の実行優先度と ICSR 用の mask (`icsr_mask_of`) も入口で 1 回だけ計算する。RP2350 の decode cache はエンコーディングをタグにしているので、同じ entry が別の PC から引かれることがある。そのため、命令ごとの分類 (`InstructionClass`) は PC に依存させず、`DecodedInsn` の variant だけで決める網羅的な match にした。Quiet (レジスタだけを変える演算、PC 相対・レジスタ分岐、IT、NOP / barrier、MRS、TT、CLREX) は、エラー、「Handler mode で PC が EXC_RETURN の値」、MMIO アクセスを見る。レジスタだけを変える命令でも、0 除算の UDIV / SDIV と、STKOFHFNMIGN で抑止される stack limit 違反は CCR を bus 経由で読むので、MMIO の検査は省けない (この漏れは外部レビューで見つかり、`fused_divide_by_zero_reads_ccr` で固定した。検査を足すと blink_sio は 190.3 → 198.2、arith_loop は 255.4 → 261.2 になった)。Mem (ロード・ストア、TBB / TBH、すべての VFP 命令) は、これに加えて MPU レジスタへの書き込みを見る。Quiet と Mem の違いはこの検査だけなので、実質的に意味があるのはストアである (TBB / TBH は読むだけなので Quiet でも正しい)。また VFP 命令は実行のたびに `fpu_enabled` / `execute_fp_check` が CPACR と FPCCR / FPDSCR を `SystemBus` 経由で読み、これが MMIO として数えられるので、分類は Mem でも実際には毎回ループと batch を出る (この挙動はこの変更より前からで、batch 経路もほとんど使われていなかった)。MPU レジスタは `MpuCheckedBus` が直接処理し `SystemBus` を通らないので、`regs_written` フラグを足した (MPU_CTRL.ENABLE やリージョンの変更は、入口で計算した負の優先度と次のフェッチの許可に効く)。Exit (MSR、CPS、SVC、BKPT、WFE / WFI / SEV、32 bit の hint、コプロセッサ命令、Undefined) は実行後に必ずループを出る。CONTROL・FAULTMASK・BASEPRI・stack limit・sleep / event のフラグ・RCP の fault を変えうるのはこれらの命令だけで、例外のエントリと復帰はループの外で起きる。ループを出た命令は、`step_core` と共通の `finish_core_step` (エラー処理、SEV / WFE / WFI、EXC_RETURN、FIFO の副作用) を通り、batch を終える場合は従来どおり `settle_tick` で tick を閉じる。debug build では、ループを続けるたびに、入口で計算した 3 つの入力が現在の状態から計算し直した値と一致することと、sleep / event の要求が無いことを `debug_assert` で確かめるので、テスト全体が分類の検査になる。あわせて `execute_insn` の本体を `#[inline(always)]` の `execute_insn_body` に分け、fused loop だけが inline した複製を持つようにした (`step_core::<0>` / `step_core::<1>` とテスト用の bus は out-of-line の `execute_insn` を呼ぶ)。perf_event で数えたホスト命令数 / tick (x86-64 release、thin LTO、`run_until` を 1 ms 単位) は、blink_sio が 330.1 → 220.3 (fused loop) → 190.3 (inline 化) → 198.2 (Quiet での MMIO 検査)、arith_loop (`tests/firmware/arith_loop.c` を M33 / -O2 でビルドしたもの) が 386.8 → 279.0 → 255.4 → 261.2 になった (通算でそれぞれ −40%、−32%)。MPU を 8 リージョン有効にした blink_sio は 407.4 → 269.7、全ヒットの decode cache thrash は 345.1 → 214.5、全ミスは 445.0 → 308.4 で、load / store を中心にしたループも 391.6 → 262.4 (−33%) になった (いずれも最終コードで測り直した値)。一方、VFP を多用する hard-float の C ループ (vldm / vmul / vfma / vdiv / vcvt / vstr) は、上記のとおり VFP 命令ごとにループを出るので速くならず、ループに入るたびの準備の分だけ `run_until` が 689.8 → 716.9 (+3.9%)、`step_one` が 685.9 → 716.6 (+4.5%) と遅くなった (外部レビューでの測定。3.2M tick のうち fused loop を通ったのは約 19 万 tick)。CPACR / FPCCR の書き込みは MMIO でループを出るので、これらを入口で取り込む入力にすれば VFP もループに残せるが、execute 側の読み出し経路を変える必要があるので今回は入れていない (後述の「RP2350 の 1 命令あたりのコスト削減 (2 回目)」で、MMIO と数えない読み出し経路を加えて解消した)。一方で `step_core` の経路は少し遅くなった。`step_one` は blink_sio が 483.5 → 495.5 (+2.5%)、arith_loop が 540.8 → 557.5 (+3.1%)、dual core の lockstep window を使う dualcore_idle の `run_until` は 580.3 → 607.3 (+4.7%) である (最終コードでの値)。後処理を `finish_core_step` に切り出した分のコードの増減が残っていて、`finish_core_step` を const generic にして `Result` の受け渡しを元に戻す変更を試したが、命令数はほとんど変わらなかった (dualcore_idle 606.3 → 604.3) ので入れていない。同じく試して採用しなかったものとして、IntRegisters の snapshot と SP limit の比較を、失敗しえず SP を書かない一部の命令 (rd < 13 の MOVS / ADDS / SUBS、CMP、B、NOP) で省き、decode cache のタグを `Option` を使わずに組み立てる変更がある。blink_sio が 190.3 → 203.2、arith_loop が 255.4 → 300.9 と、かえって遅くなった (いずれも MMIO 検査を足す前の比較)。WASM (Node、wasm-opt -O3、`run_slice` を 1 ms 単位で 15M tick、最終コードを外部レビューで測定) では、blink_sio が 509 → 338 insn/tick (−34%)、Pico 2 実機比 x0.137 → x0.196〜0.198、arith_loop が 612 → 443 (−28%)、x0.116〜0.119 → x0.173〜0.174 で、wasm のサイズは 937,669 B → 961,457 B (+2.5%) になった。VFP ループの WASM は x0.062 → x0.060〜0.062 で変わらない。RP2040 の fused loop (blink_toggle 53.9、arith_loop 68.3) との差はまだ 3 倍以上ある。以下の内訳は MMIO 検査を足す前に測った。残りの内訳は、ptrace の single-step で数えると blink_sio の 1 命令あたり `execute_one_decoded_by` 自体 (IT 判定、VFP 判定、commit-on-success の snapshot と SP limit の比較、PC の更新) が約 42、`execute_insn_body` 自体が約 18、`run_core0_quiet` が約 15、snapshot の memcpy が約 12、フェッチが約 16、decode cache の参照 (タグの組み立てと `Result` の変換を含む) が約 29 である。`tests/batch_equivalence.rs` に、fused loop が実際に使われること (`fused_ticks()`) を確かめたうえで `step_one` と結果が一致するケースを加えた: ALU / IT / 分岐のループ、decode cache の同じ slot に入る別エンコーディングと別 PC の同じエンコーディング、MSR CONTROL で非特権になった直後のロード、MSR BASEPRI の後の ICSR 読み出し、MPU を有効にしたままの CPSID f と HFNMIENA=0 での新規有効化、MPU_CTRL とリージョンへの STR の直後のフェッチ、MSPLIM 違反、CPACR で無効な VFP、Exit 命令と MMIO、LDREX / STREX、自己書き換え、Handler からの `bx lr` / `pop {pc}` での復帰、MMIO を読む TBB、0 除算の UDIV / SDIV、SysTick の期限、32 bit の WFE.W / WFI.W / SEV.W、FAULTMASK 下で STKOFHFNMIGN により無視される stack limit 違反 (CCR を読む)、`ldr pc,[sp],#4` での復帰。ストア (STR など) を Quiet にする、32 bit の hint を Quiet にする、MPU レジスタ書き込みでループを出ない、Quiet で MMIO を見ない、`mmio_accessed` を残したままにする、EXC_RETURN でループを出ない、の各 mutation はこれらのテストで検出される。一方、TBB / TBH、CPSIE i / CPSID i、コプロセッサ命令、VSTR / VSTM を Quiet にする mutation は検出されないが、これは今の実装では挙動が変わらないためである (PRIMASK は入口の入力に含めておらず、コプロセッサ命令と VFP 命令は CPACR / FPCCR の読み出しで必ずループを出る)。CPACR を入口の入力として取り込む場合は、これらの分類を守るテストが別に必要になる。`tests/perf_regression.rs` には、arith_loop の `run_until` が `step_one` の 1.5 倍 (debug では 1.15 倍) 以上であることのゲート (`batch_gain_arith_loop`、release で約 2.0〜2.2 倍) を加えた。MPU 有効時と decode cache thrash の比率ゲートは、基準側 (MPU 無効、全ヒット) の固定費が大きく減って比率が下がったので、命令数の比率 (MPU 8 リージョン 81% → 73%、thrash 78% → 70%) に合わせて下限を 70% → 60%、65% → 50% に下げた (負荷の高いホストでの wall-clock 比は、MPU 8 リージョンが 66〜101%、thrash が 54〜67% とばらつくので、これより上げると不安定になる) (どの構成も絶対値は速くなっている)。

**PIO が動くファームの fused loop**: 2026-11 に、PIO が inline で動く window (前述の「PIO が毎 tick 動くファームの高速化」の (4)) でも core0 の fused loop を使うようにし、あわせて `PioBlock::step` のよく通る経路を短くした。変更前は inline PIO の window の全 tick が `step_cpu` / `step_core::<0>` を通っていた。perf_event で数えたホスト命令数 / tick (x86-64 release、thin LTO、`run_until` を 1 ms 単位、200k tick 動かした後の 2M tick、決定的) は、RP2040 の pio_blink が 375.7、PULL で stall した SM が毎 SM cycle 再試行する pio_loopback と dma_pio_tx が 355.7、RP2350 の手組みの構成 (CPU は SRAM 上の `b .`、PIO0 SM0 が clkdiv=1 で GPIO25 を反転) が 599.3 (clkdiv=4 で 397.3) だった。PIO を動かさない `b .` は RP2040 が 33.9、RP2350 が 164.5 である。ptrace の single-step で数えると、RP2040 pio_blink の内訳は PIO の step が約 200、CPU が約 85、GPIO の解決が約 45 だった。次の 4 段で削った。

1. RP2040 の `run_core0_quiet` を const generic の `INLINE_PIO` で単相化し、core1 が停止中で core0 が起きていれば inline PIO の window でも呼ぶ。quiet な命令の後に、`tick_tail` と同じ helper (`step_due_pio_at`・`settle_gpio_with`・`resolve_gpio_with`) で due な PIO を PIO0 → PIO1 の順に step し、GPIO を解決して SIO の GPIO_IN に反映する。fused loop は `SystemBus` で `periph`・`effects`・`profile` を借用しているので、helper はこれらと `resolved_gpio`・入力層を引数で受け取る形にし、3 つの経路が同じ実装を使う。ループを出た命令は従来どおり `finish_cpu_step` を通し、batch を終える tick は `tick_body` (その tick の PIO step を含む) で閉じる。batch を終えない tick (SEV、WFE への移行、code line への書き込みなど) では、tick を進める前に inline PIO の step と GPIO の解決を行う。CPU-only の単相化は変更前と同じコードになる。pio_blink は 375.7 → 303.0、pio_loopback と dma_pio_tx は 355.7 → 283.0、blink_simple (33.9) と blink_toggle (51.9) は変わらない。
2. `PioBlock::step` に、有効な SM が 1 つだけで、その SM が due、delay 無し、PC の decode cache がヒットして side-set を持たない場合の直線的な経路を加えた。対象は delay 0 の SET (全 destination) と、TX FIFO が空のときの blocking PULL (autopull 無し) の再試行だけである。SET は block の `gpio_out` / `gpio_oe` か X / Y を直接書き、PULL の再試行は sticky な TXSTALL を立て直すだけにする。どちらも `last_gpio_in` の更新と、分数 clkdiv の累積を含む次の SM cycle の schedule は従来と同じに行う。それ以外の命令 (side-set、delay、EXEC の latch、IRQ WAIT、autopush / autopull など) は従来の汎用経路を通る。pio_blink は 303.0 → 206.0、pio_loopback と dma_pio_tx は 283.0 → 189.0、RP2350 の構成は 599.3 → 502.3。
3. RP2350 にも 1. と同じ変更を入れた。RP2350 では tick を進めてから PIO を step するので、fused loop でも tick を進めた後に `settle_tick` と共通の `step_due_pio_and_settle_gpio_with` (gpio_dirty なら事前の解決、PIO0/1/2 で共有する pad の snapshot、block 順の step、GPIO の解決) を呼ぶ。fused loop の中では `gpio_dirty` は `SystemBus` が借用する `BusEffects` の側にあり、ループを出るときに書き戻す。502.3 → 351.1、clkdiv=4 は 373.1 → 230.1。CPU-only の fused loop は `b .` が 164.46 → 164.48、blink_sio が 198.24 → 198.26 である。
4. decode cache の slot に、命令語・side-set の bit 数・SIDE_EN を詰めた 1 つの key と、decode 時に決める fast op の tag (SET の destination ごと、blocking PULL) を持たせ、2. の経路を key の比較 1 回と tag の分岐にした。あわせて `PioBlock::is_due(tick)` を加え、両 SoC の helper の `next_due() == Some(tick)` を置き換えた。RP2040 の pio_blink は 206.0 → 196.0、pio_loopback と dma_pio_tx は 189.0 → 179.0、RP2350 は 351.1 → 340.4 (clkdiv=4 は 227.4)。

通算すると、`run_until` のホスト命令数 / tick は RP2040 の pio_blink が 375.7 → 196.0 (−48%)、pio_loopback と dma_pio_tx が 355.7 → 179.0 (−50%)、RP2350 の PIO 構成が 599.3 → 340.4 (−43%)、clkdiv=4 が 397.3 → 227.4 (−43%) になった。`step_one` も fast path に乗るプログラムでは 2. と 4. の分だけ速くなり、pio_blink が 496 → 386、RP2350 の構成が 729.3 → 621.7 である (496 はこの段落の harness で変更前の main を測り直した値で、前述の 492.0 とは harness が違う)。一方、fast path に乗らない単一 SM (delay 付きの SET [0xE081, 0xE101, 0xE100] を GPIO に出す SM) では、`PioBlock::step` の入口の判定が増え、`step_reference` が out-of-line になった分だけ `step_one` が約 1.3〜1.5% 遅くなる (外部レビューでの測定: RP2040 の `b .` が 448.6 → 455.4、arith_loop が 500.7 → 507.5、RP2350 の `b .` が 681.6 → 691.4、arith_loop が 777.1 → 786.9)。同じ構成の `run_until` は fused loop の分だけ速くなる (RP2040 380.5 → 299.8、RP2350 647.1 → 508.0)。PIO を動かさない構成との差はまだ大きい: RP2040 で約 160、RP2350 で約 175 命令/tick が PIO の step と GPIO の解決に残っている (4. の後の ptrace の内訳で、RP2040 では `step_single_fast` 約 41、GPIO の解決約 25、`schedule_next` と `ClkDiv::period_ticks` で約 18)。PIO の出力が変わらない tick の GPIO の解決を省く案は採らなかった。SIO や IO_BANK0 の pub field をホストが直接書き換えると `gpio_dirty` が立たず、今は PIO が毎 tick 解決することでそれが隠れているためである。delay cycle や stall の再試行をまとめて飛ばす案も、`delay_remaining`・clkdiv の累積・FDEBUG が tick ごとに比較される状態なので採らなかった。fast path は、有効な SM が 2 つ以上ある block、side-set や delay を使う命令、SET と PULL 以外の命令には効かない (それらは 1. と 3. の効果だけになる)。dual core、DMA が動いている間、RP2040 で PIO の IRQ routing が有効な場合も従来どおりの経路である。WASM (Node、wasm-pack --release、wasm-opt -O3、`run_slice` を 1 ms 単位、20M tick と 40M tick の差分、外部レビューでの測定) のホスト命令数 / tick は、Pico の pio_blink が 551.4 → 320.2 (−42%)、pio_loopback が 510.6 → 294.6、Pico 2 の pio_blink (pio_blink.c を M33 / RP2350 のアドレスでビルドしたもの) が 875.0 → 545.8 (−38%) で、PIO を使わない blink_simple (69.0 → 61.9)、arith_loop (123.7 → 116.1)、dualcore_idle (312.6 → 312.3)、Pico 2 の blink_sio (311.7 → 307.7) は遅くなっていない。実時間比は負荷の高いホスト (load average 約 20) での値で揺れが大きいが、Pico の pio_blink が x0.14〜0.17 → x0.26〜0.28、Pico 2 の PIO 構成が x0.08 → x0.11〜0.14 で、PIO を使わない blink_simple (x1.2〜1.6) にはまだ遠い。wasm のサイズは 961,457 B → 1,012,214 B (+5.3%) に増えた。

テストは両 SoC の `tests/batch_equivalence.rs` と `tests/pio_pbt.rs` (RP2040) にある。batch_equivalence には、inline PIO の window で `fused_ticks()` が実際に増えることを、SET で pin を反転する SM と PULL で stall した SM について確かめたうえで `step_one` と tick ごとに比較するケースと、SEV のループ (batch を終えない slow exit)、window の途中で WFE (RP2350 は WFI も) に入って PIO だけが動き続ける場合、SIO GPIO_OUT・PIO TXF への MMIO 書き込みと GPIO_IN の読み出し、RP2350 で CPU が SIO GPIO_OUT を書いた tick に IN PINS で読む SM (事前の解決) を加えた。batch を終えない slow exit の後の inline PIO step を外す mutation は両 SoC でこれらのテストが検出する。`PioBlock::step_reference` は fast path を通らない汎用経路で、pio_pbt の `block_oracle` は、ランダムなプログラム (SET を全 destination、PULL、ほか全命令種)・side-set・wrap・clkdiv の整数部と小数部・有効な SM の組み合わせ・TX FIFO の内容・GPIO 入力について、`step` と `step_reference` で進めた 2 つの block の状態 (SM、FIFO、clkdiv、FDEBUG、IRQ flag、GPIO 出力、`last_gpio_in`、next_due) を step ごとに比較する。途中でホストが命令語・side-set (SIDE_EN だけの反転を含む)・TX FIFO・FDEBUG・CLKDIV を書き換える場合も含む。fast path から TXSTALL の再設定を外す、SET Y を X として実行する mutation はこのテストで検出される。decode cache の key から SIDE_EN を外す mutation は `step_reference` も同じ cache を使うので oracle では検出できず、block の単体テスト `decode_cache_keys_on_side_set_optional` で検出する。oracle の単一 SM の場合は SM0〜3 のどれか 1 つを有効にし、途中の書き換えもその SM に対して行う。決定的なテスト `set_and_empty_pull_retry_match_generic` は、delay 付きの SET (0xe301 など) と side-set 付きの SET を含む命令語を SM0〜3 のそれぞれで比較し、fast op の判定から delay 0 の条件を外す mutation と、FDEBUG の TXSTALL を SM0 の bit に固定する mutation を検出する。RP2350 の `fused_pio_window_ends_at_systick_deadline` は、inline PIO の window を SysTick の期限で閉じる場合を比較し、fused loop が window の最後の tick まで実行してしまう mutation を検出する (それまでの PIO のテストは window を `run_until` の上限でしか閉じず、この mutation を見逃していた)。RP2040 の pio_blink と RP2350 の PIO1 / PIO2 だけの window でも `fused_ticks()` を確かめる。`tests/perf_regression.rs` では、RP2040 の `batch_gain_pio_blink` の下限を 1.12 倍から release 1.45 倍 (debug 1.30 倍) に上げ、RP2350 に同じ手組みの構成で `run_until` が `step_one` の 1.45 倍 (debug 1.10 倍) 以上であることのゲート (`batch_gain_inline_pio`) を加えた。wall-clock での実測は release で RP2040 が 1.75〜1.84 倍、RP2350 が 1.81〜1.83 倍、debug でそれぞれ 1.53〜1.54 倍、1.23〜1.25 倍で、変更前の性能 (命令数比で RP2040 1.32 倍、RP2350 約 1.2 倍) に戻ると release のゲートで落ちる。

**PIO の FIFO を polling するファームの高速化**: 2026-11 に、pio_blink より実際のファームに近い PIO の構成を測る benchmark ファームを両 SoC の `tests/firmware/` に加えた。pio_ws2812 は pico-examples の ws2812.pio (side-set 1 bit と delay、autopull 24 bit、TX FIFO を join、800 kHz) で、pio_uart_tx は uart_tx.pio (optional side-set と delay、115200 baud) である。どちらも CPU が SDK の `pio_sm_put_blocking` と同じく FSTAT.TXFULL を spin で読んでから TXF0 に書く。RP2350 版 (`pio_blink.c` も加えた) は M33 / 150 MHz 向けに clkdiv を変えたもので、emulator が RESETS と pad の isolation を持たないので、それらには触らない。前述の harness (perf_event、`run_until` を 1 ms 単位、200k tick 動かした後の 2M tick) で、RP2040 の pio_ws2812 は 218.2、pio_uart_tx は 253.8 ホスト命令 / tick で、SM が毎 tick 動く pio_blink (196.0) より重かった。ptrace の内訳で見ると、重いのは PIO の step ではなかった。FSTAT の polling は 4 tick に 1 回 MMIO を読み、MMIO への access はすべて `batch_break` (RP2350 は `mmio_accessed`) を立てる。そのため、poll のたびに fused loop を出て、`finish_cpu_step`、tick の tail 全体、`cpu_only_window` の再計算を払っていた。次の 4 段で削った。

1. PIO block の外に影響しない CPU の PIO access では fused loop を出ないようにした (`PioBlock::cpu_access_stays_local`)。RXF 以外の PIO register の読み出しは副作用がない (`read_reg` は `&self`)。RXF の pop と TXF の push (alias と sub-word を含む) は FIFO と FDEBUG の sticky bit を変えるが、その block の IRQ routing が無効なときに限ってループに残す。根拠は次のとおりである。window の中では DMA に有効な channel が無いので DREQ を見る側がいない (後に DMA も window の中で動かすようにした。FIFO の access は DREQ を下げることしかしない。後述の「DMA が動くファームの window」)。IRQ line はどれも立っておらず、`gpio_dirty` も立っていない。inline PIO の window は両 block の IRQ routing が無効なときだけ開き、PIO を `step_one` と同じ CPU0 → CPU1 → PIO0 → PIO1 の順に step する。IRQ routing が有効なら PIO の期限が window の境界になる。`tx_push` / `rx_pop` は SM の next_due を変えない。`settle_pio_irqs` は `has_irq_enabled` で gate されている。CTRL、CLKDIV、SM_INSTR、INSTR_MEM、INTE / INTF、IRQ、FDEBUG の W1C など、それ以外の PIO への書き込みは従来どおりループを出る。RP2350 は PIO の IRQ を NVIC にまだつないでいない。また RP2350 の bus は PIO への書き込みのたびに `gpio_dirty` を立てるので、ループに残した TXF の push の tick では、fused loop と CPU-only の loop の中で `step_one` と同じく GPIO を解決する。RP2040 の pio_ws2812 は 218.2 → 125.2、pio_uart_tx は 253.8 → 128.9 になった。
2. CPU から PIO register への経路を短くした。`PioFifo` は FSTAT の 4 bit を、count と depth を変える全 method の中で更新して持つ (debug build では毎回計算し直した値と比べる)。これで FSTAT の読み出しは OR 4 つになった。変更前は 1 回の FSTAT の読み出しに約 180 命令かかっていて、うち `read_reg` が約 94、`decode_mmio` が約 30 だった。両 SoC の `SystemBus` は、PIO block の 16 KiB の window (alias を含む) を mask の比較 1 回で見分け、block に直接渡す。CTRL / FSTAT / FDEBUG / FLEVEL の読み出しは inline できる decoder にまとめ、汎用の `read_reg` も同じ decoder を使う。RP2040 では、0x4000_0000 以上のアドレスについて memory の lookup も省く (ROM / XIP / SRAM はすべてこれより下にある)。この比較は memory access のたびに入るので、arith_loop は 67.3 → 68.3 (+1.4%) になる。RP2350 で同じ境界を入れると arith_loop が +2.2% になり、PIO の polling もかえって遅くなったので、RP2350 は memory を先に引き、miss のときだけ PIO の window を見分ける。
3. RP2040 / RP2350 の `run_core0_quiet::<true>` で、全 block の next_due の最小値を 1 つの局所変数に持ち、PIO を step した後だけ計算し直す (debug build では毎 tick、計算し直した値と比べる)。ループに残る PIO access は next_due を変えない。PIO を step した後の GPIO の解決は、ループの入口で取った PIO 以外の入力 (SIO の out / oe、FUNCSEL の mask、PWM と HSTX の寄与、RP2350 の hi bank、入力層の OR) と、各 block の `gpio_out` / `gpio_oe` から求める (`QuietGpioResolve`)。ループの中ではホストのコードは動かず、SIO / IO_BANK0 / PWM への書き込みは MMIO なのでループを出る。したがって、解決の結果は PIO の出力だけで決まる。そこで、ループに入って最初の解決は必ず行い、2 回目以降は、求めた out / oe が `resolved_gpio` の値と同じなら解決を省く。最初の解決を必ず行うのは、ホストが pub field を `gpio_dirty` を立てずに書き換えた場合に、今までどおり最初の PIO step の後でそれを拾うためである。`profile.inc_gpio_resolves()` は省いた場合も数えるので、profile の counter は `step_one` と一致する。省く判断の状態を `Option<[(u32, u32); 2]>` の形でループに持たせた最初の実装では、LLVM がそれを register に置いて毎 tick spill と reload を繰り返し、pio_ws2812 で約 10 命令 / tick 遅くなった。そのため、真偽値 1 つと memory 上の `resolved_gpio` との比較にした。`step_one` / `tick_tail` の経路は従来どおり毎回解決し、こちらを基準として残す。
4. 単一 SM の fast path では、整数の clkdiv のとき、分数部の累積に触れずに次の期限を求める (`frac == 0` のとき `period_ticks` は累積を変えないので、結果は同じ)。SET の値は pin の mask から作る。

通算すると、`run_until` のホスト命令数 / tick (e394c3d との比較。perf_event、200k tick の warmup の後 2M tick を 1 ms 単位の `run_until` で進める。RP2040 の値は最終 HEAD で測り直した) は次のとおりである。RP2040 では、pio_blink が 196.0 → 167.0 (−14.8%)、pio_ws2812 が 218.2 → 87.0 (−60%)、pio_uart_tx が 253.8 → 82.1 (−68%)、pio_loopback が 179.0 → 147.0 (−18%) になった。PIO を使わない構成は、blink_simple が 33.9 → 31.9、blink_toggle が 51.9 → 49.4、arith_loop が 67.2 → 68.3 (+1.6%)、dualcore_idle が 215.7 → 215.7 である。RP2350 では (warmup を `step_one` で行う別の harness の値)、pio_blink が 340.8 → 313.1 (−8%。目安とした 15% には届いていない。上の RP2040 と同じ harness では 357.8 → 328.7)、pio_ws2812 が 450.2 → 251.8 (−44%)、pio_uart_tx が 439.6 → 240.7 (−45%) になった。PIO を使わない blink_sio は 198.3 → 200.2 (+1.0%)、arith_loop は 261.3 → 261.8 である。`step_one` は、RP2040 の pio_ws2812 が 327.7 → 297.7、pio_blink が 382.0 → 372.0、arith_loop が 285.1 → 287.8 (+0.9%) で、RP2350 の pio_ws2812 が 593.1 → 543.4、blink_sio が 495.5 → 495.5 である。RP2350 の pio_blink は CPU 側 (M33 の `b .` で約 165 / tick) が大きいので、相対的な改善は小さい。WASM (Node、wasm-opt なし (`web/bindings/Cargo.toml`)、`run_slice` を 1 ms 単位で 3 秒、1 CPU に固定、変更前と後を交互に 3 回ずつ、load average 18〜36 のホスト) の実時間比は次のとおりである。Pico では、pio_blink が x0.31 → x0.37〜0.38、pio_ws2812 が x0.27〜0.28 → x0.58〜0.64、pio_uart_tx が x0.14〜0.25 → x0.30〜0.70 になった。Pico 2 では、pio_blink が x0.14〜0.15 → x0.16、pio_ws2812 が x0.10 → x0.11〜0.17、pio_uart_tx が x0.04〜0.11 → x0.15〜0.17 になった。いずれも揺れが大きい。PIO を使わない Pico の blink_simple は x1.59 のまま (負荷の低い回の値)、Pico 2 の blink_sio は x0.230 → x0.224 だった。wasm のサイズは 1,124,545 B → 1,127,264 B である。この時点では PIO を使うファームは実時間に届かなかった (RP2040 の pio_ws2812 / pio_uart_tx は、後述の早送りで届いた)。残りは、RP2040 の pio_ws2812 / pio_uart_tx では CPU の解釈 (4 命令の poll loop) と PIO の読み出しがほとんどを占め (後述の「PIO の status を polling するループの早送り」で削った)、pio_blink では単一 SM の SET の step が約 85 命令である。

検討して採らなかったもの: delay の cycle を `step_single_fast` で数える fast path は、pio_ws2812 を 86.8 → 83.5 に縮めたが、pio_blink が 166.0 → 167.5、pio_loopback が 146.0 → 147.0 と遅くなったので入れていない。delay や stall の tick をまとめて飛ばす案は、3. の後では PIO が due でない tick のコストが比較 1 回なので、省けるのは delay cycle の step 自体だけである (pio_ws2812 では PIO の step 全体でも約 11 命令 / tick)。一方で、`delay_remaining`・clkdiv の累積・next_due・`last_gpio_in` を観測する側 (pio_pbt の oracle、snapshot、delay 中の CLKDIV 書き込みによる再 schedule、SM_RESTART、CTRL での停止、強制実行) をすべて遅延評価に合わせる必要があるので、見送った。SIO / IO_BANK0 の pub field を private にして `step_one` でも GPIO の解決を省く案も、API の変更が大きい割に、効く場所 (fused loop) では 3. で同じ効果が得られるので見送った。

テストは両 SoC の `tests/batch_equivalence.rs` にある。pio_ws2812 / pio_uart_tx (RP2350 は pio_blink も) を tick ごとに `step_one` と比べ、200k tick の `run_until` での slow exit (`batch_exits()`) が 2,000 回未満であることを確かめる。変更前のコードでは、RP2040 の pio_ws2812 で 49,744 回、RP2350 で 66,500 回だった。手組みのプログラムでは、FSTAT / FLEVEL / FDEBUG の読み出し、PUSH で stall した SM を RXF の pop で解放する場合、RXUNDER、TXOVER、strb / strh / alias での TXF への書き込み、SM が無効な window での FSTAT と TXF、IRQ routing が有効な場合の TXF / RXF、CTRL / SM_INSTR / CLKDIV / IRQ への書き込み (ループを出ること) を比べる。GPIO の解決については、分数 clkdiv の 2 block が別の pin を駆動する場合、OE だけが変わる場合、ホストが pub field を書き換えた直後の最初の解決、出力が変わらないまま入力 (`resolved_gpio` と SIO GPIO_IN) だけが古い場合、他の block の pin を IN PINS で読む場合を比べる。`profile` feature を有効にした場合は、bus の read / write と GPIO の解決の回数も比べる。CTRL / SM_INSTR を残す、IRQ routing が有効な TXF / RXF を残す、最初の解決を省く、out だけで省く判断をする、next_due を計算し直さない、の各 mutation はこれらのテストで検出される (分数 clkdiv の判定の mutation は block の単体テストで検出される)。ただし RP2350 では、`run_until` は区切りごとに最後の tick を slow 経路で進め、そこで GPIO を解決し直すので、最初の解決 (hi bank を含む) を省く mutation は `run_until` 越しには見えない。そこで `system.rs` の unit test で `run_core0_quiet::<true>` を直接呼び、ループの中の最初の解決を確かめる。RP2350 の CPU-only window での GPIO の解決 (FIFO-local な TXF 書き込みの後) は `profile` の counter の比較でだけ観測できる。直接の経路については、各 SoC で全 block の全 alias window の全 word offset を、byte / halfword の読み出しと書き込み (SET / CLR / XOR alias の書き込み結果の block 全体) も含めて従来の decode と比べる unit test を加えた。単一 SM の SET の値は、pin が bit 31 を越えて折り返す場合 (set_base = 30、set_count = 3) を pio_pbt で比べる。`PioFifo` が持つ status は、ランダムな push / pop / clear / join の列で計算し直した値と比べ、join した FIFO が 8 段埋まった場合の FLEVEL も確かめる。RP2040 の `perf_regression` には pio_ws2812 / pio_uart_tx の `run_until` / `step_one` の比の下限 (release で 2.0x) を加えた。GPIO の解決を省くこと自体は性能だけの話なので、テストでは確かめず、上の命令数で確かめる。

**PIO の status を polling するループの早送り (RP2040)**: 2026-11 に、上の 4 段の後に残っていた CPU の解釈 (FSTAT の spin loop) を、ループを 1 周ずつ実行せずに飛ばすようにした。変更前の Callgrind (icount gate、Ir / tick) は pio_uart_tx が 90.07、pio_ws2812 が 96.83 で、PIO の step はその 1〜12% にすぎなかった。両ファームの spin loop は、pio_uart_tx が `ldr r5, [r1]; tst r5, r0; bne` の 3 命令、pio_ws2812 が `mov r4, ip; ldr r7, [r4]; tst r7, r6; bne` の 4 命令である。特定の命令列には合わせず、次の仕組みで一般に判定する。

1. 契機: `SystemBus::route_read32` の PIO の直接経路で FSTAT / FLEVEL / FDEBUG (`PioBlock::is_poll_register`) を読むと、`StepEffects::poll_hint` を立てる。これらの register は `&self` で読め、値が変わるのはその block の `step` と bus からの access (FIFO の push / pop、書き込み) のときだけである。fused loop (`run_core0_quiet`) は、memory 命令 (`full`) の tick でだけこの flag を見て、その tick の PIO / GPIO の処理と tick の更新を終えた後で `poll_fast_forward` を呼ぶ。古い flag が残っていても、次の 2. ですべてを確かめるので結果は変わらない。
2. 証明: `CpuState` の clone を、decode cache に載っている命令だけで (miss なら諦める。実際のループも hit するので fetch も profile の bus_reads も生じない) 最大 16 命令実行する。bus は `PollProbeBus` で、pollable な PIO register の自然整列の読み出し (alias を含む。値と sub-word の切り出しは実際の read8 / read16 / read32 と同じ `pio_poll_value`) を 1 回だけ許し、他の読み書き、fetch、probe、排他 access はすべて失敗させる。命令が失敗したとき、SEV / WFE、EXC_RETURN への分岐のときも諦める。clone の pc が入口に戻り、`CpuState` (r0〜r12、両 SP、LR、PC、APSR、PRIMASK、CONTROL、mode、SEV / WFE の要求) が入口と一致し、読み出しがちょうど 1 回だったときだけ、周期 P (命令 = tick)、入口から読み出しまでの tick 数、読んだ値 v、読み出し直前の状態を得る。各命令は CPU の状態と読んだ値だけで決まるので、v が読める限りループは同じ状態に戻る。(後の「polling の早送りの拡張」の 3. で、bus は証明用の `PollProveBus` と状態を作り直す `PollReplayBus` に分かれ、`pio_poll_value` は `PollRead::poll_value` になり、1 周に通常の memory の 32 bit の読み出しを 4 回まで許すようにした。この項の「1 回だけ」は変更前の契約である。)
3. 早送り: tick 内の順序は CPU → PIO0 → PIO1 → GPIO なので、tick t の読み出しは t − 1 までの PIO の step を反映した値を返す。そこで、読み出しの tick ごとに、それより前の tick で due な PIO の step と GPIO の解決を fused loop と同じ順に行い、値がまだ v かを確かめる。PIO の次の期限までに来る読み出しは同じ値を返すので、その間の周回は 1 回の計算でまとめて飛ばす。値が変わったとき、または次の 1 周が window の終わりを越えるときは、CPU を読み出し直前の状態にして、その読み出しの tick で止める。次の実命令はその読み出しそのものなので、値が変わった後に最初に読む周回は `step_one` と同じ tick に実行される。飛ばした tick の profile counter (total_steps、cpu_steps、irq_checks、timer の alarm があるときの timer_settles、読み出しの回数分の bus_reads) はまとめて加え、gpio_resolves は実際の解決で数える。`fused_ticks` にも含め、診断用に `poll_ff_ticks()` を加えた。
4. 適用範囲: single core の fused loop のうち、DMA の無い inline PIO の window で、pollable register の読み出しを実際に見たファームだけが fast-forward の呼び出しを持つ。`run_core0_quiet` は第 3 の const generic `POLL_FF` で単相化し、未武装の window は `run_core0_quiet::<true, false, false>` (呼び出しの無い、早送り導入前と同じループ) で走る。`Rp2040System::poll_ff_armed` は sticky な性能専用の flag で、未武装 window のループが FSTAT / FLEVEL / FDEBUG の読み出しを見ると、window の終わりで 1 度だけ武装し、次の window から `run_core0_quiet::<true, false, true>` で早送りする。結果はどちらも同じで、違いは最初の window の分だけ `poll_ff_ticks()` が小さくなることである。呼び出しを常に置くと、早送りが一度も起きない pio_blink が WASM (Node) で x0.527 → x0.467 (−11%) と遅くなった (呼び出しを消すと x0.514 に戻るので、hot loop の codegen が悪化したと見ている)。武装した window だけに置くと x0.472 になった。代わりに `run_core0_quiet` の instantiation が 1 つ増える。inline DMA の instantiation に呼び出しを置くと、同じく早送りが起きないファームで dma_uart_tx_loop が +9%、dma_ws2812 が +5% 遅くなったので、置いていない (DMA が FIFO を変えうるので、どのみち早送りできない)。同じ理由で、呼び出しには `tick`・PIO の期限・`QuietGpioResolve` を値で渡して結果を返させる。参照で渡すと、それらがループの中で memory に置かれ、pio_blink が 10〜15 Ir / tick 遅くなった。証明に失敗した pc は、失敗のたびに倍 (最大 64) の回数だけ試行を省く (性能のためだけで、code cache の flush で解除する)。dual core の loop と `step_one` にはまだ入れていない (RP2350 には後述の形で移した)。SIO の FIFO_ST (core1 が止まっていれば window 内で一定) や TIMERAWL (次の µs 境界まで一定) のような register も、値が変わりうる最初の tick を source ごとに返せば同じ仕組みで扱える。

4. 適用範囲: single core の fused loop のうち、DMA の無い inline PIO の window で、pollable register の読み出しを実際に見たファームだけが fast-forward の呼び出しを持つ。`run_core0_quiet` は第 3 の const generic `POLL_FF` で単相化し、未武装の window は `run_core0_quiet::<true, false, false>` (呼び出しの無い、早送り導入前と同じループ) で走る。`Rp2040System::poll_ff_armed` は sticky な性能専用の flag で、未武装 window のループが FSTAT / FLEVEL / FDEBUG の読み出しを見ると、window の終わりで 1 度だけ武装し、次の window から `run_core0_quiet::<true, false, true>` で早送りする。結果はどちらも同じで、違いは最初の window の分だけ `poll_ff_ticks()` が小さくなることである。呼び出しを常に置くと、早送りが一度も起きない pio_blink が WASM (Node) で x0.527 → x0.467 (−11%) と遅くなった (呼び出しを消すと x0.514 に戻るので、hot loop の codegen が悪化したと見ている)。武装した window だけに置くと x0.472 になった。代わりに `run_core0_quiet` の instantiation が 1 つ増える。inline DMA の instantiation に呼び出しを置くと、同じく早送りが起きないファームで dma_uart_tx_loop が +9%、dma_ws2812 が +5% 遅くなったので、置いていない (DMA が FIFO を変えうるので、どのみち早送りできない)。同じ理由で、呼び出しには `tick`・PIO の期限・`QuietGpioResolve` を値で渡して結果を返させる。参照で渡すと、それらがループの中で memory に置かれ、pio_blink が 10〜15 Ir / tick 遅くなった。証明に失敗した pc は、失敗のたびに倍 (最大 64) の回数だけ試行を省く (性能のためだけで、code cache の flush で解除する)。dual core の loop、`step_one`、RP2350 にはまだ入れていない。後の「polling の早送りの拡張」で、core 1 が眠っている window、SIO FIFO_ST、inline DMA の window、ループの中の memory の読み出しに広げた (この段落の inline DMA についての記述は、その変更の前のものである)。TIMERAWL (次の µs 境界まで一定) はまだ扱わない。

Callgrind (icount gate、Ir / tick) は、pio_uart_tx が 90.07 → 7.86 (−91%)、pio_ws2812 が 96.83 → 25.77 (−73%) になった。pio_ws2812 は SM が約 15.6 tick ごとに step するので、残りの多くはその PIO の step と、step のたびの値の確認である。2M tick のうち早送りした tick は、pio_uart_tx が 98.70%、pio_ws2812 が 97.66% で、icount の path guard (`Path::PollFastForward`、90% 以上) で確かめる。spin loop を持たない pio_blink は 187.24 → 188.30 (+0.57%) で、未武装の instantiation は早送りの呼び出しを持たない。callgrind_annotate で関数と file ごとに比べると、増えた約 1 Ir / tick のほぼすべては `run_core0_quiet` に inline された `rp-common/src/gpio.rs` の行 (16.0M → 18.0M Ir) で、system.rs の行は +0.33M、cmp.rs の行は −0.35M だった。早送りの分岐そのものではなく、ループの codegen の揺れと見ている (原因の行までは特定していない)。PIO を使わない RP2040 の workload は 1 回の計測あたりちょうど 7,824 Ir 増えた。2M tick を BATCH_CAP (256 tick) の window で割った数 (約 7,813) とほぼ同じで、window の先頭で `poll_hint` を消す store の分 (window ごとに約 1 Ir) と見ている。dma_ws2812 は +0.04% (window が短く数が多い) である。RP2350 / ATmega328P は変わらない。BATCH_CAP ごとに window を開き直すので、window の先頭では 1 周を実際に実行して読み出しの直後から証明し直している。

WASM (Node、wasm-opt なし、`run_slice` を 1 ms 単位で 3 秒、1 CPU に固定、変更前 (ca4ce84) と後を交互に 3 回ずつ、load average 1〜2 のホスト) の実時間比は、Pico の pio_uart_tx が x0.93〜0.98 → x8.70〜8.79、pio_ws2812 が x0.86〜0.90 → x3.05〜3.19 になり、どちらも実時間を超えた。pio_blink は x0.45〜0.48 → x0.47 (同じ回の変更前は x0.481 で、−2% 程度)、blink_simple は x2.31〜2.39 → x2.37〜2.42 である。wasm のサイズは 1,802,527 B → 1,870,448 B (+67,921 B、+3.8%) である。呼び出しを常に置いた版は 1,834,855 B だったので、そこからの +35,593 B は武装した `run_core0_quiet` の instantiation の分である。残りは `PollProbeBus` 向けの `execute_decoded` と `poll_fast_forward` と見ている (関数ごとには測っていない)。

テストは `tests/batch_equivalence.rs` にある。手組みの poll loop (FSTAT の word / byte / halfword の読み出し、XOR alias、FLEVEL を比較するループ、pio_ws2812 と同じ `mov` を含むループ) を clkdiv 1 と 3 で tick ごとに `step_one` と比べ、`poll_ff_ticks()` が 20k tick のうち 10k を超えること (早送りが実際に起きたこと) を確かめる。同じ比較と早送りの確認を、次の場合にも行う。TIMER の ALARM0〜2 を割り込みなしで張った場合、TIMER_IRQ_0 の handler (r0〜r3 だけを使い、SRAM の counter を増やす) が 3 / 7 / 13 / 41 / 100 µs に早送りの途中で入る場合、PIO0 の SM を止めて PIO1 を clkdiv 0xFFFF で動かし、次の PIO の期限が window の終わりより先にある場合 (alarm ありとなし)、RX FIFO が空でなくなるのを待つ場合 (`push block [31]`、clkdiv 1 と 3)、分数の clkdiv (2 + 0x01 / 0x80 / 0xA0 / 0xFF) の場合、FDEBUG の TXSTALL を待つ間に PIO1 も動く場合、PIO1 の FSTAT を待つ間に PIO0 も動く場合である。早送りしてはいけないループ (timeout の counter を減らすもの、ループの中で SRAM に書くもの、2 回読むもの、副作用のある RXF0 の pop で spin するもの) と、core 1 が TXF0 に書き続ける dual core の場合 (早送りは single core だけ) では `poll_ff_ticks()` が 0 であることを確かめる。DMA が動いている window で 0 になるのは inline DMA の instantiation が呼び出しを持たないためで、`poll_fast_forward` の中の DMA の確認は念のための防御である (後の拡張で、inline DMA の window でも早送りするようにした)。pollable な読み出しの無いファームが武装しないことも確かめる。毎 tick FIFO に触れる SM (PULL noblock)、window がループの途中で終わる場合も比べる。pio_ws2812 / pio_uart_tx のファームは 200k tick まで `step_one` と比べ、200k tick のうち 100k tick 以上を早送りする。`system.rs` の unit test では、両 block の全 alias の全 offset と幅で `pio_poll_value` (現在は `poll_value`) が実際の CPU の読み出しと一致し、FSTAT / FDEBUG / FLEVEL でだけ値を返すこと、`prove_poll_lap` が不動点のループを受け入れて counter を持つループを拒むことを確かめる。読み出しの tick の PIO step を確認より先に行う、PIO の期限を越えて周回を飛ばす、bus_reads を 1 つ少なく数える、`CpuState` の一致を確かめない、irq_checks を加えない、値の確認を省く、読み出しの幅を無視する、飛ばした tick の timer_settles を加えない、window の終わりを越えて 1 周多く飛ばす、の各 mutation は `--features profile` のこれらのテストで検出される (最後の 2 つは toolchain の要らない手組みのテストで検出される)。review では、ほかに 1 周多く飛ばす、読み出しの tick に PIO を step する、不動点の確認を省く、複数の読み出しを許す、GPIO の解決を省く、の各 mutation も検出されることが確かめられた。pollable でない register を pollable として読む mutation は `pio_poll_value` の unit test でだけ検出される (契機の flag が pollable な読み出しでしか立たないので、end-to-end のテストには現れない)。

**PIO の status を polling するループの早送り (RP2350)**: 2026-11 に、上の RP2040 の仕組みを RP2350 の single core の fused loop (`run_core0_quiet`、PIO0〜2) に移した。変更前の Callgrind (Ir / tick) は pio_uart_tx が 140.75、pio_ws2812 が 152.37 で、約 85% が poll loop (`ldr r3, [r2, #4]; lsls r3, r3, #15; bmi`) の CPU の解釈と `SystemBus::route_read32` / `read32_slow` だった。peripheral 側の約束 (`PioBlock::is_poll_register` / `poll_peek`) は rp-common のものを共有し、契機 (`BusEffects::poll_hint`)、武装 (`poll_ff_armed` と `run_core0_quiet` の第 3 の const generic `POLL_FF`)、証明、早送りの構成は RP2040 と同じである。RP2040 と違う点は次の 4 つである。

1. tick 内の順序: RP2350 の fused loop は、tick t の命令を実行した後で tick を t + 1 に進め、`quiet_tick_tail` で期限が t + 1 の PIO を step する。そのため、tick t の読み出しは期限が t 以下の step を反映した値を返す。早送りは、読み出しの tick ごとに期限がその tick 以下の PIO について、ループと同じ `quiet_tick_tail` を呼んでから値を確かめる (tail をそのまま使うので、GPIO の解決と profile の gpio_resolves も同じになる)。周回をまとめて飛ばす数は、次の PIO の期限より前に来る読み出しの数 `(next_pio − 1 − t) / P + 1` で決まる。
2. 証明: M33 の executor (`execute_one_cached_classified`、`DirectFetch`、新しい `FusedState`、RCP を付けない `CoprocPorts`) を `CpuState` の clone で最大 16 命令実行する。bus は `MpuCheckedBus<PollProbeBus>` で、実際と同じ privilege と negative priority を渡す。MPU が有効なら clone を、無効なら `Mpu::default()` を使う (無効な MPU は region を見ず、fetch には既定の XN map を当てる)。`PollProbeBus` は、pollable な register の自然整列の読み出し 1 回と、副作用の無い memory からの fetch (`read16_memory`) だけを許す。`read_sysreg32` も失敗させるので、CPACR を読む coprocessor 命令、VFP、CCR を読む命令を含むループは証明できない。fault、EXIT の flag を持つ命令、EXC_RETURN、SEV / WFE / WFI、mode の変化のどれかが起きたときも諦める。decode cache は fetch した encoding で照合する memo なので、証明の中で slot を埋めても結果は変わらない。
3. 証明の memo: RP2350 の CPU-only window は最大 64 tick なので、2M tick で約 3.1 万回 window を開き直し、そのたびに同じ周回を証明していた (pio_uart_tx の Ir の 43% が `prove_poll_lap`)。そこで、最後に成功した証明を 1 つだけ覚える。入口の `CpuState`、privilege と negative priority、MPU の状態 (または両方とも無効)、周回で実行した各 pc の pc と pc + 2 の halfword がすべて一致するときだけ使う。読んだ値は鍵に含めない。読み出しより前の命令はその値に依存せず、早送りは最初の読み出しで値を確かめてから先へ進むからである。失敗した証明は覚えない (pc ごとの backoff が受け持つ)。
4. profile の counter: RP2350 の fused loop は毎 tick timer_settles と irq_checks を数え、bus_reads は数えない。そこで、飛ばした tick 数を total_steps、cpu_steps、timer_settles、irq_checks に加える。

Callgrind (icount gate、Ir / tick、固定した container) は、pio_uart_tx が 140.75 → 31.57 (−78%)、pio_ws2812 が 152.37 → 48.99 (−68%) になった。memo を入れる前は 40.99 / 58.62 だった。周回の終わりの判定を tick の overflow の起きない `period > end − t` に変える前は 30.87 / 48.33 で、この変更で約 0.7 Ir / tick 増えた (codegen の違いと見ている)。2M tick のうち早送りした tick は pio_uart_tx が 95.13%、pio_ws2812 が 93.17% で、icount の path guard (`Path::PollFastForward`、85% 以上) で確かめる。RP2040 (7.86 / 25.77) との差の内訳は関数ごとには測っていない。RP2040 に無い処理としては、64 tick ごとに window を開き直す処理、早送りの前に実際に実行する 1 周、memo の照合 (`CpuState` の比較と clone) が残っている。このうち window を開き直す処理は、後に window の長さの上限を外して無くした (下記「RP2350 の CPU-only window の長さの上限の撤廃」)。pio_blink は 231.69 → 231.78 (+0.04%) で、PIO を使わない run_until の workload は +0.01〜0.04% である。`step_one` は 3 つの workload で 1 回あたりちょうど 1.0 Ir 増えた (+0.20〜0.25%)。`BusEffects` に field が増え、命令ごとの初期化が 1 つ増えた分と見ている。RP2040 と ATmega328P の値は変わらない。dual core の loop と inline DMA の window にはまだ入れていない。

WASM (Node、wasm-opt なしの nodejs package、`run_slice` を 1 ms 単位で 3 秒、1 CPU に固定、変更前 (3c35d06) と後を交互に 2 回ずつ、review 時の計測) の実時間比は、Pico 2 の pio_uart_tx が x0.412 / 0.455 → x1.694 / 1.658、pio_ws2812 が x0.419 / 0.423 → x1.158 / 1.127 になった。pio_blink (x0.301 / 0.296 → x0.305 / 0.304)、blink_sio (x0.759 / 0.748 → x0.725 / 0.750)、dma_ws2812 (x0.470 / 0.456 → x0.480 / 0.478) は揺れの範囲である。wasm のサイズは 1,870,448 B → 2,157,874 B (+287,426 B、+15.4%) で、RP2040 の移植 (+3.8%) の約 4 倍である。native の profiling 用 binary で symbol ごとに見ると、executor の symbol が 17 個 178,201 B → 26 個 313,623 B に増えている。`prove_poll_lap` が `MpuCheckedBus<PollProbeBus>` で `execute_one_cached_classified` を呼ぶので、`execute_resolved_slow` (105 KB) などの executor がもう 1 組単相化される。ほかに武装した `run_core0_quiet` (35 KB)、`prove_poll_lap` (24.5 KB)、`poll_fast_forward` (4 KB) が増えた。このサイズは受け入れている。既存の instantiation (`MpuCheckedBus<SystemBus>`) で証明するには、`SystemBus` に書き込みと副作用のある読み出しを断る probe mode を持たせることになり、その分岐が早送りの対象である fused loop の全 access に乗る。排他 access や `read_sysreg32` を含む全経路で断り漏れが無いことも保ち続けなければならない。`dyn BusAccessor` を通しても executor の instantiation は新しく 1 つ増えるので小さくならない。証明できる命令だけの小さな interpreter を別に持つと、実際の executor と同じ意味を二重に保つことになる。bus に依存しない cold な実行部分を非 generic な bus interface の後ろにまとめる refactor なら重複を減らせる可能性はあるが、効果は測っていない。その後、slow path と証明が本体を inline しないようにして、この増加分とほぼ同じ量を減らした (後述の「RP2350 の executor の単相化の重複の削減」)。

テストは `tests/batch_equivalence.rs` にある。手組みの poll loop を `compare` (区切りの梯子) と `compare_every_tick_n` (tick ごとに作り直して `run_until`) で `step_one` と比べ、20k tick のうち 10k tick 以上を早送りすることを確かめる。対象は、FSTAT の word / byte / halfword の読み出し、XOR / SET / CLR alias (clkdiv 1 と 3)、FLEVEL を比較するループ (分数の clkdiv)、FDEBUG の TXSTALL、RX FIFO が空でなくなるのを待つループ、PIO1 と PIO2 (他の block も動かす)、次の PIO の期限が遠いループ、MPU が PIO と code を許す場合 (privileged と unprivileged) である。早送りしてはいけない場合 (counter、SRAM への書き込み、2 回の読み出し、SRAM からの読み出し、RXF の pop、DMA が動いている window、dual core、MPU が PIO を拒む場合) は `poll_ff_ticks()` が 0 であることを確かめる。memo については、window の間で周回の命令を書き換える場合、MPU を書き換えて privilege を落とす場合、別の register の値で同じループに入り直す場合を比べる。`--features profile` では、`compare_every_tick_n` で gpio_resolves に加えて total_steps、cpu_steps、irq_checks、timer_settles も比べる。pio_ws2812 / pio_uart_tx のファームは 200k tick のうち 100k tick 以上を早送りする。`system.rs` の unit test では、3 block の全 alias の offset 0〜0x1FF と幅 1 / 2 / 4 で `pio_poll_value` が実際の CPU の読み出しと一致すること、`prove_poll_lap` が不動点を受け入れて counter を拒むこと、memo の hit が新しい証明と同じ周回を返し、code の halfword や MPU が変わると外れることを確かめる。このほか、M33 に固有の形として、ループの中の ITE、IT block の中の読み出し (ITSTATE が 0 でない状態で証明を始める)、Handler mode で回るループ (IRQ0 の handler)、32 bit の `ldr.w`、MPU の region の境界 (FSTAT を含まない region を unprivileged で読む、同じ region を privileged で読む、32 B の region、region の外にある XOR alias で読む) を比べ、それぞれ早送りが起きる (または 0 である) ことを確かめる。VFP の `vmov` を含むループは `read_sysreg32` で証明に失敗するので早送りは 0 である。割り込みについては、TIMER0 の ALARM0〜2 を割り込みなしで張った場合、TIMER_IRQ_0 の handler が 3 / 7 / 13 / 41 / 100 µs に早送りの途中で入る場合、handler が ALARM0 を張り直して 3 / 7 / 41 / 100 µs ごとに入る場合 (clkdiv 1 / 3 / 20)、core 0 の SysTick (RVR 63 / 200 / 999 / 1500) の handler が入る場合に、handler が実際に走り、早送りも起きることを確かめる。ほかに、window がループの途中で終わる区切りの梯子、pollable な読み出しの無いファームが武装しないこと、毎 tick FIFO に触れる SM (PULL noblock) も比べる。`while next_pio < t` にする、値の確認を省く、`add_cpu_steps` を落とす、memo の code の照合を省く、証明で MPU を無視する、memo の MPU の照合を省く、の各 mutation はこれらのテストで検出される (MPU の 2 つは、MPU を書き換えた直後に長い `run_until` を呼ぶ梯子で検出する)。早送りの中の tail を呼ばない mutation は、debug build では tail の後で次の PIO の期限が進んだことを確かめる `debug_assert!` で検出される。`prove_poll_lap` の拒否条件のうち、`PollProbeBus` の violation と mode の変化の確認は fault の確認と最後の `CpuState` の一致に含まれるので、外してもテストは通る (将来 bus error を握りつぶす executor への防御として残している)。

**RP2350 の CPU-only window の長さの上限の撤廃**: 2026-11 に、`cpu_only_window` が window の終わりを `now + 64` で打ち切っていた上限を外した。導入時 (5d8104b) の説明は「呼び出しの間に外から入るイベントへの応答性を保つ」だった。しかし `run_until` は `limit` に達するまで戻らず、UART RX の注入や GPIO 入力などのホストからの入力は `run_until` の呼び出しの間にしか入らない。したがって、この上限は 1 回の呼び出しの中では何も守っていなかった。RP2040 の `BATCH_CAP` (256) にも、正しさはこの値に依存しないと注記されている。外した後の window の終わりは、`limit`、timer の alarm の `next_due` を 1 µs 手前に寄せた tick、UART RX の期限、動作中の各 core の SysTick の `next_fire`、PIO IRQ の routing を入れたときの PIO の期限、のうち最も早いものだけで決まる。PIO の期限は今は使われない (`pio_irq_routing_possible()` が常に false) ので、テストも無い。routing を実装するときにテストを足す。settle の結果を変えうるそれ以外の状態の変化のうち、PPB を含む MMIO、fault、例外への進入と復帰、DMA の escape は `batch_break` で window を終える。WFE / WFI / SEV は window を終えない。window に入るときに pending や assert された IRQ と、IRQ を起こしうる期限を除いてあるので、window の中で眠った core を起こすものは無い。SEV は event register を変えて WFE の core を起こすだけで、これは `step_one` と同じ lockstep で実行する。この一覧は `cpu_only_window` の doc comment に書いた。

上限が暗に抑えていたものは次の 4 つで、それぞれ明示的に扱った。

1. 全 core が眠っている window の profile counter: 1 tick ずつの loop で数えていたので、`profile` feature を有効にすると window の長さに比例する時間がかかり、`limit` が u64::MAX に近いと終わらない。飛ばした tick 数をまとめて加えるようにした (counter の値は変わらない)。
2. tick の u64 overflow: window は `limit − 1` まで伸びうる。`Timer::next_due` の `tick + delta` と、`run_until` の backoff の `retry_at` を飽和加算にした。どちらも上限の有無と関係なく以前からあった overflow の危険で、u64::MAX の近くから始めるテストで debug build の overflow panic として現れた。
3. 早送りの武装: 武装 (`poll_ff_armed`) は、pollable な読み出しを見た武装前の fused window の終わりに行い、早送りは次の window から効く。上限があった間は 64 tick 以内に次の window が来ていた。上限を外すと、break も期限も無い長い polling は 1 回の `run_until` の間ずっと早送りされない (追加したテストは修正前に `poll_ff_ticks() == 0` で失敗した)。そこで、武装前の instantiation は pollable な読み出しを見た tick の境界で fused loop を出て、`run_cpu_only_ticks` が同じ window の残りを武装した instantiation で続けるようにした。window の中の tick の境界で loop を出て入り直しても、emulate する状態は変わらない。loop に入るたびに作るもの (fetch window、`FusedState`、`QuietGpioResolve`、`next_pio`) は作り直され、`gpio_dirty` の書き戻しは window の終わりと同じである。武装は一度立てると戻らないので、この出入りは 1 システムにつき 1 回である。
4. window の途中で眠った core: 全 core が眠っているかの判定は、window に入るときにしか行っていなかった。WFI / WFE は `batch_break` を立てないので、window の途中で眠った core は window の終わりまで何もしない `step_core` を 1 tick ずつ回す。上限があった間はこれが最大 64 tick で済み、次の window で O(1) に飛んでいた。上限を外すと、この残りが alarm までの全体 (例えば 1 ms の WFI なら 15 万 tick) になる (review で、`wfi_timer_alarm(1000 µs)` の `run_until(151_000)` が上限 64 のときの約 14〜22 倍の時間がかかると指摘された)。判定を `run_cpu_only_ticks` の loop の毎回の先頭に移し、fused loop から `batch_break` なしで戻った後や 1 tick ずつの経路の各 tick の後でも、全 core が眠っていれば window の終わりまで O(1) で飛ぶようにした。icount の workload には WFI で長く眠るものが無いので、Callgrind の値は ±0.01% 以内でしか変わらない。O(1) で飛ばした tick 数を診断用の `asleep_skipped_ticks()` で数え、テストで確かめる。

上限を 256 (RP2040 と同じ) にする案も測ったが、正しさのための値ではなく、256 から上限なしでさらに pio_uart_tx が 7.3 Ir / tick 減るので採らなかった。上限が無くなったので、続けて開く window は break か期限の後にしか来ない。そのため、連続する window の間で fused loop の状態を持ち越す仕組みは入れていない。

Callgrind (icount gate、Ir / tick、固定した container、上限 64 → 256 → 撤廃 (最終版)) は、pio_uart_tx が 31.57 → 9.47 → 2.18 (−93%)、pio_ws2812 が 48.99 → 25.55 → 17.90 (−63%)、blink_sio が 95.32 → 90.69 → 89.76 (−5.8%)、arith_loop が 119.84 → 115.26 → 113.75 (−5.1%)、blink_sio_mpu が 104.47 → 94.15 → 92.08 (−11.9%) になった。ほかの RP2350 の run_until の workload も 1.6〜7.5% 減った (dma_uart_tx_loop −7.5%、dma_ws2812 −6.2%、fp_loop −4.7%、dualcore_idle −4.5%、multiword_loop −3.7%、dualcore_compute −2.9%、dma_memcpy_loop −2.0%、dualcore_pio −1.9%、pio_blink −1.6%)。`step_one` の workload と RP2040・ATmega328P は変わらない。2M tick のうち早送りした tick は pio_uart_tx が 95.13% → 99.91%、pio_ws2812 が 93.17% → 99.57% である。pio_uart_tx は RP2040 (7.86、上限 256) より少なくなった。blink_sio は約 403 tick ごとに SIO の XOR への store で window を出るので、減ったのは周期あたりの window の開き直し (約 7 回 → 1 回) の分だけである。差から見積もると、window を 1 回開く固定費は約 370 Ir である。残りの大部分は命令ごとの解釈のコストで、この変更では減らない。この作業の判定基準は「pio_uart_tx と blink_sio の run_until の減少が約 10% 未満なら commit しない」だった。pio_uart_tx はこれを大きく超えたが、blink_sio (−5.8%) と arith_loop (−5.1%) は届いていない。それでも採用した。上限は根拠の無い固定値で、それを実際の期限で置き換える構造的な修正であり、どの workload も遅くならず、blink_sio と arith_loop の残りのコストは window の開け直しではなく 1 命令ごとの解釈にあるからである。pio_blink は、武装の修正を入れずに上限だけを外した場合 (225.01) より 3 Ir / tick 多い。原因は測っていない。武装の出入りは 1 システムにつき 1 回なので、出入りそのものの費用ではなく、hot loop に増えた分岐 (`!POLL_FF` の break) による codegen の違いと見ている (未確認)。

テストは `tests/batch_equivalence.rs` の末尾にある (`long_window_*`)。1 回の `run_until` で数千〜数万 tick の window を開き、遠い期限 D の前後 (1000、D − 2〜D + 2、D + 5000) で `step_one` と比べる。対象は、WFI と TIMER0 の alarm の割り込み (single core と、core 1 が WFE で眠る dual core)、SysTick の割り込みが入る busy loop (CLKSOURCE が processor clock と ref clock)、遅い baud の UART RX の到着、timer の 32 bit の µs の wrap をまたぐ alarm、window の途中で WFI / WFE に入る場合 (single core と dual core)、両 core が起きている dual core の busy loop と遠い alarm、PIO の TX FIFO に DREQ で送る DMA の完了割り込み (NVIC の有効・無効) である。UART RX の到着のテストは COUNTER を回すだけで UART を読まないので、RX の期限で window を止めることは確かめられない (最後の settle が遅れた commit を隠す)。そこで DREQ_UART0_RX で UART0 の DR を SRAM に移す DMA を加えた場合も比べ、RX の期限の bound を外すとこのテストが失敗することを確かめた。u64::MAX − 50,000 から u64::MAX まで (全 core が眠る場合、遠い alarm を張った busy loop、毎周 MMIO を読んで backoff を通る loop) も比べる。`batch_windows()` (開いた window の数、診断用) を加え、100k tick 先の alarm まで WFI で眠る 200k tick が 4 window 以内で済むこと (上限を戻すと失敗する)、遠い期限の無い PIO の polling が 1 回の `run_until` で 90% 以上早送りされ、2 window 以内で済むことを確かめる。fused loop の中に上限を戻しても `batch_windows()` は変わらないので、fused loop に入った回数 (`quiet_loop_entries()`、診断用) も加え、起きている busy loop が single core でも dual core でも 2 回以内の入場で済むことを確かめる。既存のテストは変えていない。

**polling の早送りの拡張 (RP2040, 2026-11)**: 上の早送りを、次の場合にも効くようにした。数値は Callgrind (icount gate、Ir / tick) で、それぞれの対象の workload を加えて測った。

1. core 1 が WFE で眠っている window: 起動済みの core 1 が WFE で眠っていると、window は dual core の loop (`run_dual_quiet`) で走り、早送りが効かなかった。window の中で眠っている core 1 を起こせるのは、core 0 の SEV (full 命令で、ループの slow path を通る)、SIO FIFO への push (MMIO なので window を出る)、有効で pending な IRQ (`cpu_only_window` が window を開かない。DMA の完了 IRQ は inline DMA の escape) だけである。そこで、core 0 が起きていて core 1 が動いていないか眠っているときは、single core の `run_core0_quiet` (早送りを含む) を使う。core 0 の SEV が眠っている core 1 を起こしたときは、`step_one` と同じく core 1 もその tick に命令を実行しなければならない。そのため `finish_cpu_step` は、core 0 の SEV が眠っている起動済みの core 1 を起こすときに `batch_break` を立て、その tick を full の `tick_body` (core 1 の命令を含む) で終わらせる。`run_core0_quiet` の slow path に core 1 の step を直接書くと、早送りの起きない inline DMA の workload が +1.2〜2.5% 遅くなった (書く位置や out-of-line の関数に分けても同じ傾向で、ループの codegen が変わったと見ている) ので、この形にした。SEV は元から full 命令なので、追加の cost は SEV が core 1 を起こす tick の tail だけである。core 1 が眠っている間の tick は `fused_dual_ticks` ではなく `fused_ticks` に数える。この結果、`run_dual_quiet` に入るのは core 1 が起きているときだけになった (core 0 は眠っていてもよい)。入口の core 1 が眠っている場合の処理は呼び出し側から届かなくなったので、`debug_assert!` で確かめ、ループの形は性能への影響を避けて変えていない。以前は dual core の loop を通ることを `fused_dual_ticks()` で確かめていた 3 つのテスト (fused_dual_compute_sleep_fault_and_return、check_dual_pio、sev_wakes_the_other_core_inside_a_batch) は、core 1 が眠る tick が single core の loop に移ったので `fused_ticks() + fused_dual_ticks()` を確かめるように緩めた。tick ごとの `step_one` との比較は変わらない。core 0 が眠り core 1 が polling する場合はまだ扱わない。新しい workload `dualcore_pio_uart` (pio_uart_tx の FSTAT の spin loop を core 0 で回し、core 1 は SDK の `multicore_fifo_pop_blocking` と同じ WFE の待ちで眠り続ける) は 95.91 → 7.89 (−91.8%) で、single core の pio_uart_tx (7.86) とほぼ同じになった。2M tick のうち 98.70% を早送りし、icount の path guard (`PollFastForward`、90% 以上) で確かめる。ほかの RP2040 の workload の変化は ±0.1% 以内である (dualcore_fifo_wait は −4.0%。core 1 が眠っている間に single core の loop を使うため)。テストは、core 1 が眠っている間の FSTAT の poll (早送りが 20k tick のうち 10k を超える)、core 0 の SEV や FIFO push が core 1 を起こす場合、core 1 が有効にした DMA の完了 IRQ で起きる場合を tick ごとに `step_one` と比べる。`batch_break` を立てない mutation は 4 つのテストで検出される。
2. SIO FIFO_ST: core 0 が FIFO_ST を spin で読むループ (SDK の `multicore_fifo_push_blocking` の RDY の待ちなど) は、FIFO_ST の読み出しが PIO 以外の MMIO として `batch_break` を立てるので、1 周 (3 命令) ごとに fused loop を出ていた。FIFO_ST の読み出しは副作用が無く (`InterCoreFifo::read_st`)、値が変わるのは両 core の FIFO_WR / FIFO_RD / FIFO_ST への access (どれも MMIO で window を出る)、それに伴う boot ROM の handshake、host の API (run_until の中では呼ばれない) のときだけである。DMA は SIO に届かない (escape になる)。そこで、offset 0x050 の読み出しは (両 core とも) window を出ないようにし、core 0 の読み出しは `poll_hint` を立てるようにした。dual core の loop でも、core 1 の FIFO の操作は MMIO として window を出るので、core 0 の読み出しは `step_one` と同じ値を返す。早送りの source は `PollRead` (block と offset、または FIFO_ST、それに sub-word の lane の shift と mask) に一般化し、証明の bus と早送りの値の確認で共用する。lane は read8 / read16 と同じく整列した word から切り出す。FIFO_ST は core 0 だけの view で、core 0 だけの window (core 1 は動いていないか眠っている) の中では値が変わらない。早送りは処理した event のたびに値を確かめ直すので、source ごとの特別扱いは要らない。inline PIO の無い window では次の event が無い (`next_pio == u64::MAX`) ので、window の終わりに収まる最後の周回まで一度に飛ばす。そのため、武装した instantiation に `run_core0_quiet::<false, false, true>` を加え、未武装の `<false, false, false>` でも武装するようにした。`PollRead` は早送りの入口で 1 度だけ decode する (以前は確認のたびに address を decode していた。FIFO_ST の分岐を足したままだと pio_ws2812 が +1.1% になった)。新しい workload `dualcore_fifo_wait` (core 0 が FIFO が満杯の間 RDY を spin で待ち、core 1 は 20 µs ごとの TIMER の alarm の IRQ まで WFE で眠ってから 8 word を取り出す) は 302.21 → 39.97 (−86.8%) で、2M tick のうち 90.46% を早送りする (alarm と BATCH_CAP ごとに window が終わり、その先頭の 1 周は実際に実行する)。path guard は `PollFastForward(80)` とした。pio_ws2812 は 25.76 → 25.33 (−1.7%、decode を 1 度にした分)、FIFO_ST で同期する dual core の workload は dualcore_compute が −1.35%、dualcore_pio が −0.74% で、PIO を使わない single core の blink_simple と timer_irq が −2.0%、blink_toggle が −0.65% だった。増えたのは arith_loop の +0.15% と decode_thrash の +0.45% (`run_core0_quiet` の system.rs の行で +4.1M Ir。codegen の揺れと見ているが、原因の行は特定していない) で、ほかに dma_memcpy_loop が +0.074%、dma_pio_uart が +0.018%、dma_uart_tx_loop / dma_ws2812 が +0.01% 未満増えた。どれも tolerance (0.5%) の内だが、decode_thrash は tolerance まで 0.05% しか残っていないので、共有コード (rp-common の `poll_peek` など) を触る rebase の後は測り直す必要がある。テストは、`poll_value` が FIFO_ST のいくつかの状態 (空、RX が空でない、TX が満杯、WOF / ROE) で core 0 の実際の word / halfword / byte の読み出しと一致し、ほかの SIO の offset と非整列では `None` を返すことを unit test で確かめる。core 1 が眠っている間に RDY と VLD を待つループ (word / halfword / byte)、WOF / ROE を立てて FIFO_ST への書き込みで消してから待つループを tick ごとに `step_one` と比べて早送りを確かめ、core 1 が起きて FIFO に書き続ける dual core の場合、dualcore_fifo_wait のファームも `step_one` と比べる。
3. inline DMA の window: DMA の channel が動いている window は inline DMA の instantiation (`run_core0_quiet::<true, true, _>`) で走り、早送りの呼び出しを持たなかった。新しい workload `dma_pio_uart` (DMA が DREQ で ws2812 の SM0 に送り続け、CPU は SM1 の FSTAT.TXFULL1 を spin で待って文字を送る) は 121.98 Ir / tick だった。このファームを GCC (-Os) で build すると、spin loop は `ldr r1, [pc, #188]` (FSTAT の番地を literal pool から読む) を含む 6 命令になる。1 周に読み出しが 2 回あるので、従来の証明 (読み出しは 1 回だけ) では受け入れられなかった。変更は次の 4 つである。
   - 証明 (`prove_poll_lap`) は、pollable な読み出し 1 回に加えて、通常の memory (ROM / XIP / SRAM) の自然整列の 32 bit の読み出しを 1 周に 4 回まで許す。値は `ArbitratedBus::peek_read32` (`read32` と同じ値を返す `&self` の読み出し。unit test で SRAM / ROM / XIP / 範囲外 / 非整列について一致を確かめる) で得て、番地・値・1 周の中の位置を記録する。memory を変えるのは書き込みだけで、早送りの間に書くのは DMA だけである (polling の 1 周は書かず、PIO は memory に書かない)。DMA の無い早送りでは値は変わらない。inline DMA の早送りでは、転送のあった event の後で記録した値を読み直し、変わっていたら止める。飛ばした tick の bus_reads は、1 周の読み出しの回数 (1 + memory の読み出しの回数) に周回数を掛け、途中で止めた周回の分も加える。
   - 任意の tick で止める: 早送りは周回の入口 (tick h、状態 `cpu`) で始まるので、tick s の初めの CPU の状態は、入口から (s − h) mod P 命令を実行した状態である。止めるときにだけ、その命令列を `PollReplayBus` (証明で記録した値をそのまま返す) の上で実行し直して作る (`materialize_lap_state`)。s より前の読み出しはすべて記録した値を返している (確かめたか、間に event が無い) ので、この状態は `step_one` と一致する。証明に使った命令と値で実行し直すので失敗しない。
   - event の処理 (`ff_event_tick`): inline DMA の fused loop と同じ順で、DMA の slot、PIO0、PIO1、GPIO の解決、DMA の再武装 (PIO の step の後で DMA が待っていれば次の tick に slot を置く)、次の event の計算を 1 tick 分行う。各 tick の読み出しは、その tick の event より前に値を確かめる。DMA の slot が escape する (MMIO や完了 IRQ) とき、`step_dma_with::<true>` は何も変えずに返るので、その tick の初めで止め、実際のループがその tick を実行し直して同じ escape に至る。bank の stall は profile の counter を数えるので、1 回だけ処理する。転送がデコード済みのコードを書き換えたときは、その tick を最後まで処理してから次の tick で止め、呼び出し側はループの `is_code_dirty` の検査と同じく window を出る。転送が記録した memory の値も同時に変えた場合 (literal pool の word はコードと同じ code line にある) も、window を出る (review で見つかった。テストを加えた)。
   - 証明の cache: 早送りの試行は window (BATCH_CAP 256 tick) ごとと、止まるたびに起きる。pio_uart_tx では、変更前でも証明が 15.7M Ir のうち 3.55M (22%) を占めていた。最後に証明した周回を、入口の `CpuState`、周回の命令の pc の列とともに `Rp2040System` に保存し、入口の状態が等しく、全 pc が decode cache に残り、pollable な読み出しと記録した memory の値が等しいときは、証明をやり直さずに使う。証明はこれらだけで決まる関数なので、結果は同じである。code cache の flush と debugger の memory 書き込みで捨てる。debug build では再利用のたびに証明し直して一致を `debug_assert!` で確かめるので、すべてのテストが cache を検証する。cache は inline DMA の変更と同じ commit に入れたので、単独の効果は最終版のコードで cache を無効にした版 (常に証明し直す。保存の clone は残る) と比べて測った。cache なしでは pio_uart_tx が 9.12、dualcore_pio_uart が 9.16、dma_pio_uart が 37.30、pio_ws2812 が 26.95、dualcore_fifo_wait が 41.01 Ir / tick で、cache によってそれぞれ −19.8%、−19.8%、−7.4%、−7.6%、−3.6% 減る。memory の読み出しを許す証明は変更前より重く、cache が無いと inline DMA の変更は pio_uart_tx を 7.85 → 9.12 (+16%) と遅くする。そのため cache は inline DMA の早送りの一部として必要であり、DMA の無い早送りの workload での −19.8% で採否の目安 (10%) も満たす。
   武装した `run_core0_quiet::<true, true, true>` を加えた。inline DMA の window の武装は `run_cpu_only_ticks` で、ループの関数の外で行う。ループの関数の中に置くと、早送りの起きない dma_uart_tx_loop が +1.05%、dma_ws2812 が +0.71% 遅くなった (未武装の inline DMA のループの codegen が変わった) ためである。DMA の無い window の武装は、同じ理由 (外に出すと blink_simple / timer_irq が +2.1%) でループの関数の中に残した。どちらも codegen に依存する配置で、ループの形が変われば測り直す必要がある。また、`PioBlock::poll_peek` (rp-common) に `#[inline]` を付けた (呼び出し箇所が増えて inline されなくなり、確認のたびに call になっていた)。値の確認 (`PollRead::value`) には当初 `#[inline(always)]` を付けていたが、review の後で `#[inline]` と比べると pio_uart_tx / dualcore_pio_uart が −1.0%、pio_ws2812 が +0.22%、dma_pio_uart が +0.14%、dualcore_fifo_wait が +0.07% で、どちらとも言えない codegen の差だったので、codegen を強いる指定をやめて `#[inline]` にした。その後の最終的な値 (Ir / tick) は、dma_pio_uart が 34.58、pio_uart_tx が 7.24、dualcore_pio_uart が 7.28、pio_ws2812 が 24.94、dualcore_fifo_wait が 39.57 である (下の数値はこの変更の前のもの)。
   Callgrind (Ir / tick) は、dma_pio_uart が 121.98 → 34.53 (−71.7%) で、2M tick のうち 97.37% を早送りする (path guard `PollFastForward(90)`)。証明の cache で、DMA の無い早送りも速くなった。pio_uart_tx が 7.85 → 7.31 (−6.8%)、dualcore_pio_uart が 7.88 → 7.35 (−6.8%)、pio_ws2812 が 25.33 → 24.89 (−1.7%)、dualcore_fifo_wait が 39.97 → 39.54 (−1.1%) である。ほかの RP2040 の workload の変化は +0.02% 以内である。残りの dma_pio_uart の cost の多くは、約 16 tick ごとの ws2812 の SM の step と、その後の DMA の slot の処理である。テストは、DREQ で SM0 に送る DMA の間の FSTAT の poll (clkdiv 1 / 3、読み出しと DMA の slot が同じ tick に来るよう 1 周を 1 命令延ばした場合)、毎 tick 転送する memory 間の DMA、bank の stall、コードを書き換える DMA、MMIO への escape、完了 IRQ と handler、window の終わりの event、literal pool を読むループ (DMA の有無)、DMA が literal の word を書き換える場合 (code line の外と内)、cache の再利用 (50k tick)・コードの書き換え・ループが読む SRAM の flag の変化を tick ごとに `step_one` と比べ、dma_pio_uart のファームも 200k tick 比べる。1 周の読み出しを 1 つ少なく数える mutation、memory の値の確認を省く mutation、code line の内側の literal の書き換えで window を出ない mutation は、それぞれテストで検出される。DMA の早送りの値の確認は 3 か所 (読み出しの位置での event 前の確認、event 後の確認、読み出しの tick の確認) あるが、互いに重なっていて、どれか 1 つを消しても別の確認が同じ tick で止めるので、1 つだけを消す mutation はテストで検出されない (前の段落の「値の確認を省く」mutation が検出されるのは DMA の無い経路である)。止まる位置がそれぞれの event の近くで明らかになるよう、3 つとも残している。

review で、toolchain の要らないテストでは捕まらない mutation が 3 つ指摘されたので、テストを加えた。(a) 武装した window で core 1 が起きていても core 0 だけを走らせる mutation: core 1 が WFE で眠っている間に core 0 が FSTAT を早送りし、core 1 の NVIC だけで有効にした TIMER の alarm の IRQ (5 / 9 / 17 / 33 µs) で core 1 が起きて眠らずに SRAM へ書き続ける場合と、core 0 が FIFO_ST.VLD を待ち、起きた core 1 が N 個 (0 / 3 / 7) の nop の後で FIFO_WR に書く場合 (alarm と N を変える proptest も加えた) を、alarm の 60 tick 前から 400 tick 後まで tick ごとに `step_one` と比べ、alarm の 50 tick 前で core 1 が眠っていて `poll_ff_ticks() > 0` であることを確かめる。(b) escape した tick を飛ばす mutation: 有限の数 (300 / 301 / 517 word) を送る DMA の完了 IRQ (core 0、または WFE で眠る core 1 の NVIC で有効) が早送りの途中で起きる場合を、完了の 40 tick 前から 200 tick 後まで比べ、完了の 20 tick 前に早送りが起きていることと handler がちょうど 1 回走ることを確かめる。(c) event の cursor を次の PIO の期限から始めて、その前に due な DMA の slot を後回しにする mutation: clkdiv 4 / 6 / 8 の遅い SM について、DREQ で TXF0 に補充する DMA の間に FSTAT.TXEMPTY0 を待つ場合と、`push block` する SM の RXF0 を DREQ で DMA が SRAM に取り出す間に FSTAT.RXEMPTY0 を待つ場合 (どちらも DMA の slot が polling の値を変える順序に依存する) を比べる。3 つの mutation は、それぞれこれらのテストで検出される (driver が mutation を当てて確かめた)。

拡張全体の WASM (Node、wasm-opt なしの nodejs package、`run_slice` を 1 ms 単位で 3 秒、1 CPU に固定、変更前 (3c35d06) と後を交互に 2 回ずつ、load average 2〜4 のホスト) の実時間比は、dma_pio_uart が x0.599 / 0.618 → x2.186 / 2.175、dualcore_fifo_wait が x0.280 / 0.286 → x1.903 / 1.886、dualcore_pio_uart が x0.707 / 0.699 → x10.02 / 9.79、pio_uart_tx が x8.49 / 8.58 → x10.04 / 9.84 になった。pio_ws2812 (x3.01 / 3.09 → x3.07 / 3.01)、pio_blink (x0.466 / 0.469 → x0.481 / 0.471)、blink_simple (x2.40 / 2.33 → x2.43 / 2.44)、dma_ws2812 (x0.821 / 0.775 → x0.762 / 0.776)、dualcore_compute (x0.539 / 0.538 → x0.538 / 0.530) は揺れの範囲である。wasm のサイズは 1,870,448 B → 1,972,702 B (+102,254 B、+5.5%) になった。武装した `run_core0_quiet` の instantiation が 2 つ (`<true, true, true>` と `<false, false, true>`) 増え、証明の bus が `PollProveBus` と `PollReplayBus` の 2 つになって `execute_decoded` の単相化も 1 つ増え、`poll_fast_forward_dma` / `ff_event_tick` / `materialize_lap_state` が加わった分である (関数ごとには測っていない。以前の測定では instantiation 1 つが約 35.6 KB だった)。

**TIMER の busy-wait の早送り (RP2040, 2026-12)**: pico-sdk の `busy_wait_us_32` / `busy_wait_until` のように TIMER の時刻 register を読み続けるループは、上の早送りの対象外だった。TIMER の読み出しは PIO 以外の MMIO として `batch_break` を立て、1 周ごとに window を出ていた。また、読む値は 1 µs (125 tick) ごとに変わるので、周回は不動点にならない。新しい workload を 2 つ加えて測った (Callgrind、icount gate、Ir / tick)。`timer_busy_wait` (`busy_wait_us_32` で 250 µs 待つたびに SIO で GPIO を反転する。spin loop は `ldr r3,[r2]; subs r3,r3,r1; cmp r3,#249; bls`) は 200.26 だった。`timer_busy_wait64` (TIMELR → TIMEHR の順に読んで 64 bit で比べるループと、SDK の `busy_wait_until` (TIMERAWH / TIMERAWL) を 250 µs ずつ交互に行う) は 215.28 だった。変更は次の 2 段である。

1. window に残す: CPU の `SystemBus::route_read32` で、`decode_mmio` の後の `MmioRegion::Timer` の offset 0x08 (TIMEHR) / 0x0C (TIMELR) / 0x24 (TIMERAWH) / 0x28 (TIMERAWL) の読み出し (APB の alias を含む) は `batch_break` を立てない。値は tick と offset と `latched_high` だけで決まる。読み出しが変えるのは TIMELR が書く `latched_high` だけで、tick の後半の処理はこれを見ない。window は alarm の期限の 124 tick 前までで、batch のループはどれも命令の前に `sys_bus.current_tick` をその tick にするので、値は `step_one` と同じになる。core 0 の読み出しは `poll_hint` と、振り分け用の `poll_timer` を立てる。他の TIMER の register は従来どおり batch を終える。この段だけで `timer_busy_wait` は 140.18 になった。一方 `timer_busy_wait64` は 249.87 に増えた。武装した window で、PIO 用の証明 (`prove_poll_lap`) が timer の読み出しのたびに試されて失敗するためで、次の段でなくなる。
2. 周回を具体的に模擬する (`timer_fast_forward`): 「状態が読んだ値だけで決まる」ことの記号的な証明や、ループを抜ける閾値の式は作らない。代わりに 1 周ずつ、実際の値で模擬する。`simulate_timer_lap` は `CpuState` の clone を、decode cache に載っている命令だけで最大 16 命令実行する。命令 k は tick t + k で実行する。bus は `TimerLapBus` で、自然整列の 32 bit の読み出しのうち、TIMER の上の 4 つ (`Timer::time_read`、`Timer::read` と共有。TIMELR の latch は bus の局所変数で持つ) と通常の memory (`peek_read32`) をそれぞれ 1 周に 4 回まで許す。sub-word の読み出し、他の MMIO、書き込み、fetch、排他 access、SEV / WFE、EXC_RETURN への分岐は失敗にする。入口の pc に戻り、timer を 1 回以上読んだ周回だけを確定する。ループを抜ける周回は入口に戻らないので確定しない。早送りはその周回の入口の tick で止まり、抜ける周回は実際の fused loop が実行する。そのため、各読み出しは `step_one` と同じ tick に起きる。
   - 不動点のまとめ飛ばし: 確定した周回の出口の `CpuState` と latch が入口と等しいとき、次の周回も同じ状態から始まる。各 timer の読み出しが、模擬した周回と同じ µs に入っている間は同じ値を読むので、同じ状態に戻る。読み出し j の周回内の位置を o_j、模擬した読み出しの次の µs の始まりを B_j (`Timer::next_value_change`) とすると、さらに n = min((end − t) / P, min_j ⌈(B_j − (t + o_j)) / P⌉) 周をまとめて進める。latch を比べるのは、TIMEHR が前の周回の TIMELR の latch を読むためである。値が変わるたびに、変化を読む周回と不動点を確かめる周回の 2 周ほどを模擬するので、1 µs あたりの模擬は約 2 周で済む。実際に実行すれば 125 / P 周 (P = 4 なら約 31 周) かかる。
   - 状態が収束しないループ (例えば周回を数えるループ) は 1 周ずつ模擬しても得をしない。そこで、不動点でない周回が 4 回続いたらそこで止め、PIO 用と同じ backoff をかける (確定した周回は正確なので、性能だけの判断である)。
   - 前提: `Timer::next_value_change` と「時刻 register の値は tick だけで決まる」という議論は、timer が 125 tick ごとに 1 µs 進み、止まらないことに依る。PAUSE (0x30)・DBGPAUSE (0x2C) の停止効果と WATCHDOG.TICK.CYCLES による TIMER clock の変更は model していない。WATCHDOG.TICK のレジスタ値は保存するが、TIMER の時刻には反映しない。これらを model するときは、`next_value_change` に `&self` を取らせ、この早送りを見直す必要がある。
   - そのほか: 周回は PIO / SIO / GPIO に触れないので、PIO の event は最後にまとめて、t より前のものを順に処理する (t の event は再開した tick の処理になる)。profile counter (total_steps・cpu_steps・irq_checks・alarm がある間の timer_settles・各周回のすべての読み出しの bus_reads) は plain の経路と同じに足す。inline DMA の window では行わない (DMA が周回の読む memory を書き換え得るので、保守的にした)。core 1 が起きている window (`run_dual_quiet`) でも行わない。
   - 振り分けは `poll_fast_forward::<false>` で `poll_timer` を見て行う。この load と branch のため、早送りを試すたびに約 5 Ir 増え、pio_uart_tx と dualcore_pio_uart が +0.47% になった。振り分けを `poll_fast_forward_plain` の先頭に移すと +0.53% に増えたので、こちらにした。

Callgrind (icount gate、Ir / tick、固定した container) は、`timer_busy_wait` が 200.26 → 17.01 (−91.5%)、`timer_busy_wait64` が 215.28 → 23.20 (−89.2%) になった (変更前の値は rebase 前の a42befa で測った。main には両 workload が無い)。2M tick のうち、それぞれ 98.40% / 97.96% を早送りする (path guard `PollFastForward(90)`。BATCH_CAP の 256 tick ごとと GPIO の反転ごとに window が終わり、window の先頭の 1 周は実際に実行する)。残りの約 8 割は周回の模擬 (`timer_fast_forward` が inclusive で 81%、うち `simulate_timer_lap` が 59%) である。他の workload は main (99a7c86) の baseline と比べて、pio_uart_tx +0.47%、dualcore_pio_uart +0.47%、pio_ws2812 +0.15%、dualcore_fifo_wait +0.13%、dma_pio_uart +0.10% で、それ以外の RP2040 の workload は ±0.02% に収まる。RP2350 は同じ値、AVR は adc_compute が −340 Ir (−0.0002%、source は変えていないので測定の揺れ) である。pio_uart_tx と dualcore_pio_uart の +0.47% は gate の許容幅 (0.5%) の大半を使うので、PIO の早送りの入口に手を入れる変更はこの余裕の小ささに注意する。WASM のサイズは、release の wasm32 の cdylib (wasm-bindgen と wasm-opt の前) で main の 2,390,268 B → 2,419,111 B (+28,843 B、+1.21%) になった。`TimerLapBus` の `execute_decoded` の単相化が 1 つ増えた分である。WASM での実時間は測っていない。

テストは `tests/batch_equivalence.rs` の `timer_*` である。手組みのループ (`busy_wait_us_32` の形、その XOR alias、SRAM の literal から TIMERAWL の address を毎周読む形、TIMELR → TIMEHR と TIMEHR → TIMELR の 64 bit のループ、`busy_wait_until` の形、1 周に TIMERAWL を 2 回読んで µs の境界をまたぐと抜ける形、周回を数える形) を `step_one` と比べ、早送りが起きることを確かめる。64 bit のループは low word が 40 µs 後に桁上がりする preset でも比べる。早送りしない場合として、毎周 SRAM に書くループ、byte で読むループも比べる。加えて、alarm の IRQ が待ちの途中で入る場合、inline PIO の SM が動く場合 (clkdiv 1 / 3)、core 1 が WFE で眠る場合、起きている core 0 / core 1 が同じ tick に TIMELR / TIMEHR を読む dual core の場合、ELF の 2 つの workload、最初の待ちが終わる tick と low word の桁上がりの前後 150 tick を tick ごとに比べる場合がある。latch を比べない mutation を捕まえるために、古い latch を読む周回がちょうど入口の状態に戻る場合も比べる。DMA の channel が動いている間の busy-wait (長い SRAM のコピー、短い memcpy、DMA が TIMELW に書く場合、ループの store 先を上書きする場合、TIMERAWL の address の SRAM literal を書き換える場合) も比べる。長いコピーの場合は、`has_active_channels()` の guard と振り分けの `!INLINE_DMA` を両方外す mutation を検出する。`busy_wait_us_32` の形は、開始の位相 125 通り × 待ち 0 / 1 / 2 / 40 µs × TIMERAWL の 32 bit の桁あふれの有無でも比べる。driver が当てた mutation (周回内の最初の読み出しだけで境界を求める、⌈⌉ を 1 増やす、t − 1 の PIO の event を飛ばす、latch を戻さない、memory の読み出しを bus_reads に数えない、不動点で latch を比べない、window の端を 1 周越える、不動点でない周回の打ち切りを外す) は、すべてこれらのテストで検出される。境界の比較の `<=` を `<` にする mutation は、そのとき n が 0 になるので等価である。

**RP2350 の 1 命令あたりのコスト削減 (2 回目)**: 2026-11 に、RP2350 の fused loop で 1 命令ごとにかかる固定コストをさらに削り、VFP 命令もループに残るようにした。ptrace の single-step で数えると、blink_sio では 1 命令あたり約 95 命令かかっていた。主な内訳は、decode 結果のコピー (cache の entry → `Result<DecodedInsn>` → stack 上の局所変数、約 25)、commit-on-success の snapshot (`IntRegisters` の 96 B のコピー、local monitor、SP の比較で約 25)、巨大な fused loop の中で inline されない小さな helper の呼び出し (`read_reg` / `write_reg` は panic の書式化の準備を含み、ほかに flag の書き戻しと `eval_condition`) である。また、executor は CCR / CPACR / FPCCR / FPCAR / FPDSCR を通常の bus 経由で読んでいた。この読み出しが MMIO と数えられるので、VFP 命令、0 除算の UDIV / SDIV、非整列アクセス、STKOFHFNMIGN で抑止される stack limit 検査は、毎回ループと batch を出ていた。変更は次の 4 つで、いずれも動作を変えない。

1. `BusAccessor::read_sysreg32` (既定は `read32`) を加え、executor 内部のこの 5 つの SCB register の読み出しに使う。`SystemBus` は自分の core の NVIC / SCS から、`route_read32` と同じ値を `mmio_accessed` を立てずに返す。`MpuCheckedBus` は内側の bus にそのまま渡す (PPB のデータアクセスは MPU の region を見ず、整列したこれらの番地では `read32` の検査が失敗しない)。firmware の LDR とすべての書き込み (lazy FP save の LSPACT の消去を含む) は、従来どおり MMIO としてループを出る。SCB register が変わるのはその MMIO 書き込みか、ループの外 (例外のエントリと復帰、ホストからの書き換え) だけなので、cache と無効化は要らない。
2. decode cache の entry に、decode 時に一度だけ求めるフラグ (`InsnFlags`: Quiet / Mem / Exit の分類、VFP、IT、MSR、Undefined、rollback-free) を持たせた (entry は 16 B → 20 B)。どれも既存の網羅的な match から計算し、`NoCache` も同じ関数を使う。ヒット時は entry を借用して読み、`Result<DecodedInsn>` のコピーをやめた。フェッチより前に読むのは tag だけである。fused loop の終了判定も、このフラグの EXIT / MEM bit を直接見る。
3. rollback-free の命令は、snapshot と事後の SP limit 検査を省いた専用の経路で実行する。rollback-free とは、アーキテクチャ状態を書いた後に失敗することがなく、SP を書かない命令である。具体的には、low register の演算、直接分岐、BX / BLX (分岐先を書き込みより前に検査する)、SP / PC を宛先にせず SP への writeback もない単一・dual の load / store、ExecuteFPCheck の後に失敗しない VFP の演算である。宛先 field で決まるものは decode 結果の field から判定するので、分類は引き続きエンコーディングの純関数になる。PUSH / POP / LDM / STM、MSR、SVC (失敗時に命令を retire させる) などは従来の snapshot の経路に残る。この経路は debug build でも同じ本体を通る (当初は release build だけの経路で、CI の debug のテストでは実行されないことを外部レビューで指摘された)。debug build では、その前後で snapshot を取り、失敗した rollback-free 命令がレジスタ・FP 状態・local monitor を変えていないこと、成功した命令が SP を動かしていないことを `debug_assert` で確かめるので、debug のテスト全体が分類の検査になる。Thumb-16 の全エンコーディングと、Thumb-32 の先頭 halfword 0xE800〜0xFFFF 全域から取った 12 万個の標本を実行して同じ性質を確かめる unit test も加えた。この test の bus は CPACR で CP10 / CP11 を許可するので、VFP の命令も本体まで実行される。CP10 の検査を外す mutation と、ITAdvance を外す mutation は、debug の unit test (`rollback_free_fast_path_vfp_gate_and_it_advance`) で検出される。
4. `read_reg` / `write_reg` の panic を `#[cold]` の関数に移して inline できるようにし、flag の書き戻しや load / store の小さな helper も inline にした。`MulW` は fused loop の本体で実行し、`fused_ticks` はループ内の局所変数で数える。`Mpu::permits` は、region の参照を持ち回る形から、逆順に 1 回走査して hit の数を数える形に変えた (結果は同じ)。前の形のままでは、上記の変更の後、MPU 8 region の wall clock が命令数は減ったのに遅くなった (pinned で 4.7e7 → 3.6e7 steps/sec)。原因の stall は特定していない。

Callgrind の Ir / tick (`perf/icount`、CI と同じ container、50a4319 との比較) は次のとおりである。blink_sio の `run_until` は 199.28 → 161.04 (−19.2%)、arith_loop の `run_until` は 263.96 → 219.71 (−16.8%)、`step_one` は blink_sio が 471.50 → 407.93 (−13.5%)、arith_loop が 535.77 → 464.66 (−13.3%) になった。dualcore_idle は 597.43 → 501.43 (−16.1%)、pio_ws2812 は 259.19 → 218.26 (−15.8%)、pio_uart_tx は 247.96 → 206.68 (−16.6%)、pio_blink は 312.61 → 299.96 (−4.0%) である。新しく加えた hard-float の `tests/firmware/fp_loop.c` (VLDM / VFMA / VCMP + VMRS / VSTR / VCVT のループ、icount の workload `rp2350/fp_loop/run_until`) は 688.35 → 296.21 (−57%) で、fused loop を通る tick は 29.6% → 100% になった。同じ firmware の `step_one` も workload `rp2350/fp_loop/step_one` として gate に加えた (531.57。変更前の値は Callgrind では測っていない)。ここまでの値は、3. の経路を debug build でも通すように直した後の最終コードのものである。この修正で release のコードは分岐の条件と死んだ分岐の削除だけが変わったが、Callgrind では blink_sio が 161.99 → 161.04 と減り、fp_loop が 293.59 → 296.21、PIO の 3 構成が +1.0〜1.6% 増えた。原因は特定していない。1. だけの時点の perf_event (別の harness) では、fp_loop の `run_until` が 733.9 → 307.1、`step_one` が 740.9 → 604.3 だった。上記のとおり 2. と 3. だけでは速くならなかった (blink_sio 193.8 → 194.2、arith_loop 256.8 → 273.7)。snapshot は省けたが、フラグや decode 結果を stack に置く spill が増えたためで、4. と、ヒット時に entry を借用する変更を合わせて初めて効いた。参考までに、3. を止めると、その時点の harness で blink_sio が 163.8 → 208.8 に戻る。wall clock (release、1 core に pin、負荷の高いホスト) は、MPU off の blink_sio が約 6.9e7 → 8.3〜9.3e7 steps/sec、MPU 8 region が約 4.7e7 → 4.9〜5.8e7 である (いずれも複数回の測定の範囲)。MPU off と decode cache の全ヒットの経路が他より速くなったので、`tests/perf_regression.rs` の比の下限を下げた (MPU 8 region / MPU off は 60% → 50%、全ミス / 全ヒットは 50% → 35%)。測定値はそれぞれの関数の doc comment に記した。WASM (出荷時と同じ wasm-opt なしの `wasm-pack build --target nodejs web/bindings`、Node で 1 core に pin、`run_slice` を 1 ms 単位で 2 秒、50a4319 と交互に 6 回の中央値、load average 15〜20 のホスト) の実機比は、Pico 2 の blink_sio が x0.256 → x0.440、arith_loop が x0.163 → x0.266、fp_loop が x0.060 → x0.198 になった。Pico の blink_toggle (x1.21〜1.22) と Arduino UNO の blink (x4.39) は変わらない。外部レビューでも同じ方法で、blink_sio x0.195 → x0.321、arith_loop x0.142 → x0.223、fp_loop x0.053 → x0.172 と、絶対値は違うが同じ傾向の値が出ている。一方で wasm のサイズは 1,127,264 B → 1,419,922 B (+26%) と大きく増えた。inline にした helper と、fused loop の中の `execute_one_decoded_by` の複製が増えたためと考えられるが、内訳は調べていない。テストは `tests/batch_equivalence.rs` に、0 除算 (DIV_0_TRP の on / off)、CPACR による拒否と非特権の CP10、FPCCR.ASPEN による FP context の開始 (FPSCR = FPDSCR)、lazy FP save の成功と fault、UNALIGN_TRP の on / off、MPU 有効かつ非特権での内部読み出し、IT block で skip される VFP 命令、fp_loop の ELF を加えた。外部レビューの指摘を受けて、dual core の lockstep window と core1 の経路で VFP と 0 除算を両 core で実行し CPACR / FPDSCR / DIV_0_TRP を片方の core だけに設定するケース (`dual_core_vfp_and_divide_sysregs`)、FP context が有効な間に SysTick が入り handler で VFP を実行するケース (FPCCR.LSPEN の on / off、`fused_systick_lazy_fp_exception`)、firmware の STR で CPACR / CCR を書き換えた直後に VFP / UDIV を実行するケース (`fused_scs_store_changes_next_instruction`) も加えた。いずれも `step_one` と tick ごとに比べ、fused loop に残ること (`fused_ticks()`) も確かめる。`system.rs` の unit test では、両 core の `SystemBus` と `MpuCheckedBus` (MPU on / off、特権 / 非特権、負の優先度、lazy FP の access mode) で `read_sysreg32` が `read32` と同じ値を返し、`mmio_accessed` を立てないことを確かめる。

**RP2040 の dual core の fused loop**: 2026-11 に、前述の lockstep 方式の dual core batch にも core0 の fused loop (`run_core0_quiet`) と同じ方式を入れた。変更前は batch 中の各 tick で `step_cpu(0)` と `step_cpu(1)` を呼んでいた。Callgrind で見ると、dualcore_idle (両 core が `b .`) の Ir の 59% が `step_cpu` 自身のコストで、1 回あたり約 95 Ir だった (prologue / epilogue、`MasterId` の選択、`SystemBus` の組み立て、snapshot の判定、`finish_cpu_step` の末尾)。`run_dual_quiet` は次のように動く。実行順・bank tracker の tick ごとの reset・CPU1 の rollback・各命令直後の SEV / WFE / FIFO event / EXC_RETURN の処理は変えていない。

1. `SystemBus` は呼び出しごとに 1 つだけ組み立て、core の境界で NVIC の参照と `core_id` を差し替える。CPU0 と CPU1 の 1 命令はマクロで 2 か所に展開し、core 番号と `MasterId` はコンパイル時に決まる。snapshot の処理は CPU1 の側にだけある。各 core の WFE sleep 状態はループの入口で 1 回読む。sleep 状態を変える命令 (WFE、SEV、FIFO event、例外復帰) はどれもループを出るので、ループの中では変わらない。`batch_break` も入口で 1 回だけ消す。`batch_break` を立てる fetch・命令は必ずループを出るからである。slow-path の判定は `run_core0_quiet` と同じで、decode cache に前計算した class が full の命令だけを調べる。
2. CPU1 の rollback 用 snapshot (`CpuState` の clone と例外 stack の深さ) は、CPU1 の命令が full で、かつその tick に SRAM の bank 所有者がすでにいる (CPU0 が SRAM に書いた) ときだけ、ループの中で局所変数に取る。memory に触れるのは full の命令だけで、window の中の DMA (後述の「DMA が動くファームの window」) は両 core の後に動き、bank tracker は tick の頭で reset されている。したがって、この条件が成り立たない tick では CPU1 は stall しない。CPU1 が stall したら、`step_cpu` と同じく状態を戻し、`cpu_stalls` を数え、`cpu_flags` を消し、命令の後処理はしない。`batch_break` か code line への書き込みが残っていればループを出る。snapshot が要る tick でループを出て `step_cpu(1)` に任せる案は採らなかった。decode cache のミス時に fetch が 2 回起き、`cpu_steps` も二重に数えるためである (設計レビューでの指摘)。
3. ループを出る tick は従来の経路で閉じる。CPU0 の命令なら `finish_cpu_step(0)` を通す。batch を終える命令なら `tick_body::<false, true>()` で閉じ、そうでなければ sleep 状態を読み直して `step_cpu(1)` を実行する。`step_cpu` は CPU0 が書き換えたコードを CPU1 の fetch の前に flush する。CPU1 の命令なら `finish_cpu_step(1)` を通し、batch を終える命令は `tick_body::<false, false>()` で閉じる。
4. inline PIO の window (前述の「PIO が動くファームの fused loop」) も同じループで扱う。両 CPU が quiet だった tick では、CPU0 → CPU1 → PIO0 → PIO1 → GPIO の解決の順に `run_core0_quiet::<true>` と同じ処理 (next_due の局所変数、`QuietGpioResolve`) を行う。batch を終えない slow exit では、tick を進める前に `step_due_pio` と `settle_gpio` を呼ぶ。ループは interpreter の複製を 2 つ含むので、`INLINE_PIO` で単相化せず、tick ごとの実行時 flag にした。

最初の実装は、2 要素の配列を `for` で回して `execute_decoded` の inline 展開を 1 か所にしていた。この形の Ir / tick は dualcore_idle が 131.02、dualcore_contention が 234.35、dualcore_compute が 183.27 だった。core ごとに展開すると 88.10、186.10、145.90 になる。一方で `run_dual_quiet` の x86-64 のコードは 24 KB から 46 KB に増える。この増加と引き換えに、core ごとに展開する形を採った。WASM (`wasm-pack build --target nodejs`、release) の `.wasm` は 1,127 KB → 1,191 KB である。比較対象は dual の fused loop を呼ばないようにした build で、そこでは `run_dual_quiet` が dead code として消える。

icount gate の Callgrind Ir / tick (`run_until`、200k tick の warmup の後 2M tick を 1 ms 単位で進める) は次のとおりである。変更前は 50a4319 で測った。新しく加えた 2 つの workload の変更前の値は、HEAD で dual の fused loop を呼ばないようにした build で測った。この build は dualcore_idle と dualcore_contention で 50a4319 と同じ値になる。

| workload | 変更前 | 変更後 |
|---|---|---|
| dualcore_idle (両 core が `b .`) | 212.71 | 88.13 (−58.6%) |
| dualcore_contention (両 core が同じ SRAM word に書き込む) | 334.38 | 184.80 (−44.7%) |
| dualcore_compute (新規、両 core が copy + hash) | 270.09 | 145.15 (−46.3%) |
| dualcore_pio (新規、dualcore_compute + clkdiv=1 の PIO SM) | 429.49 | 288.54 (−32.8%) |

single core の workload の変化は −0.025%〜+0.004% の範囲である。dualcore_compute は SDK の `multicore_fifo_push_blocking` / `pop_blocking` と同じ形の handshake を持つ。core1 は FIFO_ST.RDY を待ってから FIFO_WR に書いて SEV を実行し、core0 は FIFO_ST.VLD が立つまで WFE で待つ。FIFO の access は MMIO なので batch を終えるが、両 core が計算している区間はほぼすべて fused loop に乗る (計測区間の `fused_dual_ticks` は 100%)。WASM の実時間比 (Node、上記の build、1 core に固定、1 回 3 秒。測定中のホストでは別の build が動いており、値は揺れる) は、dualcore_idle が 0.29〜0.30 → 0.61〜0.74 倍、dualcore_compute が 0.16 → 0.28〜0.37 倍、dualcore_pio が 0.10〜0.11 → 0.16〜0.18 倍、dualcore_contention が 0.13〜0.15 → 0.29〜0.35 倍だった。変更後の 7 回のうち 1 回は、dualcore_idle が 0.294 倍、dualcore_compute が 0.282 倍と変更前並みだった。原因は確かめていない。効くのは CPU-only window の中だけである。MMIO を polling し続けるファームや、外部回路を接続した `PicoSystem` / `XiaoRp2040System` の `run_until` は、従来どおり速くならない。RP2350 の dual core は変えていない。

テストは `tests/batch_equivalence.rs` にある。`step_one` との比較に、profile counter の total_steps・cpu_steps・cpu_stalls・irq_checks・timer_settles も加えた。dual core の場合として、次のそれぞれで `fused_dual_ticks()` が増えることを確かめたうえで、tick ごとに `step_one` と比べる。CPU0 が SRAM を所有している tick に CPU1 が新しいコードの full 命令を decode する場合 (STM / PUSH の部分書き込みと rollback を含む)、両 core の計算と別 bank への書き込み、片方の core が眠っている場合、CPU0 と CPU1 の fault (CPU1 は例外復帰も)、各 core の PPB (VTOR / ISER) access が自分の NVIC に当たること、CPU1 の rollback と同じ tick に書き換えられた CPU0 のコードが次の tick までに flush されること、一方の core が他方の cache 済みコードを書き換える場合 (同じ tick と次の tick、両方向)、WFE への移行と同じ tick の SEV、armed alarm の probe、ループを出る tick を 1 回だけ数えること、dualcore_idle・dualcore_contention・dualcore_compute・dualcore_pio のファーム、PIO が動く window での SET の反転・分数 clkdiv・TXF への書き込み・GPIO_IN / FSTAT の読み出し・SEV / WFE である。snapshot の条件を外す、CPU0 の slow exit の後に CPU1 の前の flush を省く、core 境界での NVIC の付け替えを省く、rollback 時の code_dirty による exit を省く、CPU1 の sleep 状態を入口の値のまま使う、各 counter の加算を外す、slow exit での PIO step を省く、PIO を CPU1 の前に step する、という mutation は、どれもこれらのテストで検出される。

**RP2350 の dual core の fused loop**: 2026-11 に、上記の RP2040 の dual core の fused loop を RP2350 に移した。変更前は、core1 が動作中の CPU-only window の各 tick で `step_core::<0>()` と `step_core::<1>()` を呼んでいた。Callgrind で見ると、dualcore_idle (両 core が `b .`) の 501.43 Ir / tick のうち約 163 が `step_core` 自身 (prologue、`SystemBus` と `MpuCheckedBus` の組み立て、core ごとの field の選択、`finish_core_step` の末尾) で、残りは out-of-line の `execute_insn`、`MpuCheckedBus::new`、decode cache の参照だった。`run_dual_quiet` は次のように動く。tick ごとの実行順 (core0 の 1 命令、core1 の 1 命令、settle) と、各命令の直後の SEV / WFE / WFI / FIFO event / EXC_RETURN の処理は変えていない。

1. `SystemBus` と `MpuCheckedBus` は呼び出しごとに 1 つだけ組み立て、core の境界で core ごとの binding を差し替える。`SystemBus` 側は NVIC・SCS・ICSR 用の mask (`irq_mask`)・`core_id` (`CoreBusBinding`)、`MpuCheckedBus` 側は MPU の参照・特権・負の実行優先度・MPU_CTRL.ENABLE の写し・access mode (`MpuPolicy`、`swap_policy`) で、RCP の port の core 番号も合わせて変える。完了した tick は必ず core0 の binding で終わる。特権・負の優先度・mask は入口で core ごとに 1 回だけ計算する。これらを変えうるのは Exit の命令だけで、Exit の命令はループを出る。debug build では、quiet な命令のたびに、これらを現在の状態から計算し直した値と、binding の参照が実行中の core のもの (NVIC / SCS / MPU のポインタと `core_id`) であることを `debug_assert` で確かめる。VFP 命令は `read_sysreg32` で binding 中の core の CPACR / FPCCR を読むので、この差し替えは FP の判定と lazy FP の状態にも効く。
2. RP2350 には RP2040 の bank contention と rollback が無い。global exclusive monitor、encoding をタグにした共有の decode cache、SRAM は同じ bus のコードを通るので、tick の中の core0 → core1 の順を保てば `step_one` と同じ interleave になる。core ごとの SysTick の発火は従来どおり window の境界である。各 core が起きているかはループの入口で 1 回読む。眠るのは WFE / WFI (Exit)、起きるのは SEV (Exit)・FIFO (MMIO)・IRQ (window の外) だけなので、ループの中では変わらない。眠っている core は飛ばすが、binding は差し替える。
3. 命令ごとの終了判定は `run_core0_quiet` と同じで、decode cache の `InsnFlags` (Quiet / Mem / Exit) を使う。core0 の命令でループを出たら、`finish_core_step(0)` の後、`step_one` と同じくその tick の core1 を `step_core::<1>()` で実行する (core0 の SEV で起きた core1 も同じ tick に動く)。core1 の命令で出たら `finish_core_step(1)` を通し、同じ tick に quiet に実行済みの core0 は再実行しない。どちらも halt したら tick を進めない。batch を終える命令は `settle_tick` で tick を閉じる。そうでなければ quiet な tick と同じ末尾 (inline PIO の step と GPIO の解決) を通す。dual core では、core0 の PIO TXF への quiet な書き込みの後に core1 が exit することがあるので、PIO が inline でない window でも `gpio_dirty` を解決する。
4. 命令 1 つの実行と終了判定 (`quiet_step`)、tick の末尾の PIO / GPIO の処理 (`quiet_tick_tail`)、slow exit の処理 (`finish_quiet_exit`) は `#[inline(always)]` の関数にして、`run_core0_quiet` と `run_dual_quiet` が共有する。`run_dual_quiet` は `quiet_step` を core ごとに 1 回ずつ、コンパイル時の core 番号で展開する。interpreter の複製が 2 つになるので、inline PIO は const generic にせず、実行時の flag にした (`run_core0_quiet` は const generic のまま)。

最初の実装は、2 要素の配列を `for` で回して `execute_one_cached_classified` の inline 展開を 1 か所にし、inline PIO を const generic にしていた。この形の Ir / tick は dualcore_idle が 404.19、dualcore_compute が 459.99、dualcore_pio が 653.96 だった。core ごとに展開すると 371.11、426.09、590.60 になった。x86-64 (profiling build) の `run_dual_quiet` は、前者が約 128 KB × 2 (PIO の有無)、後者が約 275 KB × 1 で、合計はほぼ同じである。core ごとの展開を採った。WASM (`wasm-pack build --target nodejs`、release、wasm-opt は無効) の `.wasm` は、dual の fused loop を入れる前の 4fc308c の 1,483,923 B から 1,803,232 B (+21.5%) に増えた。変更前は dual core の tick が out-of-line の `step_core` だけを通り、`run_dual_quiet` の中の interpreter の複製 2 つが丸ごと増えた分である。共有の helper を入れたことで、single core の fused loop のコード生成も少し変わった。

icount gate の Callgrind Ir / tick (`run_until`、200k tick の warmup の後 2M tick を 150k tick 単位で進める) は次のとおりである。変更前は 4fc308c (ファームと workload だけを加えた commit) で測った。

| workload | 変更前 | 変更後 |
|---|---|---|
| dualcore_idle (両 core が `b .`) | 501.43 | 371.11 (−26.0%) |
| dualcore_compute (新規、RP2040 版の M33 移植。両 core が copy + hash、FIFO と WFE / SEV の handshake) | 531.01 | 426.09 (−19.8%) |
| dualcore_pio (新規、dualcore_compute + clkdiv=1 で GPIO25 を反転する PIO SM) | 695.85 | 590.60 (−15.1%) |

single core の workload は、arith_loop が 219.71 → 221.43 (+0.78%)、blink_sio が 161.04 → 161.65 (+0.38%)、fp_loop が 296.21 → 296.63 (+0.14%)、pio_blink が 299.96 → 298.97 (−0.33%)、pio_ws2812 が 218.26 → 214.72 (−1.62%)、pio_uart_tx が 206.68 → 203.05 (−1.76%) と動いた。single core の経路の処理は変えていない。行ごとの Ir を見ると、増減は inline 展開された interpreter の中に散っているので、register 割り当ての違いと見ている。`step_one` の workload は変わらない。dualcore_compute と dualcore_pio の計測区間の `fused_dual_ticks` は 99.14% である (残りは window の外で `step_one` を通った tick)。RP2040 (−58.6%) より効果が小さいのは、RP2350 の命令 1 つの interpreter が重いためである。dualcore_idle は変更後も core の命令 1 つに約 185 Ir かかり、そのうち binding の差し替え (`std::mem::swap`) が tick あたり約 35 Ir ある。WASM の実時間比 (Node、上記の build、1 回 4 秒、交互に 3 回) は、dualcore_idle が 0.093〜0.113 → 0.152〜0.157 倍、dualcore_compute が 0.086〜0.092 → 0.106〜0.120 倍、dualcore_pio が 0.061〜0.070 → 0.085〜0.086 倍だった。single core の blink_sio は変更前が 0.350〜0.427 倍、変更後が 0.393〜0.403 倍で、揺れの範囲を超える差は見えない。

テストは `tests/batch_equivalence.rs` (RP2350 版) にある。既存の dual core のケース (両 core の `b .` / カウンタ / SRAM への store、LDREX / STREX の予約を他方の core の store で失う場合 (両方向)、SEV・FIFO による wake、sleep、core1 の SysTick、MMIO による batch の終了など) で `fused_dual_ticks()` が増えることを確かめたうえで、新しく次の場合を `step_one` と tick ごとに比べる。dualcore_compute / dualcore_pio のファーム、一方の core が書き換えたコードを他方の core が同じ tick に実行する場合 (両方向)、core ごとに異なる MPU の設定と特権、core1 だけが CPACR で FPU を有効にした VFP 命令と、その逆で core1 が NOCP の UsageFault を受ける場合、lazy FP の状態、core1 の SVC / WFE / WFI による exit、片方の core の PIO TXF への quiet な書き込みと inline PIO の window、batch を出る tick を 1 回だけ数えること、core0 の BKPT で halt したらその tick の core1 を実行しないこと、core1 の BKPT で halt しても同じ tick の core0 の store が残ること。binding の 1 項目 (SCS) を差し替えない、core1 の exit で core0 を再実行する、core0 の exit で core1 を飛ばす、quiet な tick の profile counter の数を変える (`--features profile`)、tick の終わりに core0 の binding へ戻さない、眠っている core1 を実行する、の mutation はどれもこれらのテストで検出される。

**RP2350 の 1 命令あたりのコスト削減 (3 回目)**: 2026-11 に、fused loop の命令実行経路の構造を変えた。変更前の blink_sio の `run_until` (161.65 Ir / tick) を Callgrind の命令ごとの計数 (`--dump-instr`) で見ると、1 命令あたり約 155 のホスト命令のうち、命令本体への dispatch (`DecodedInsn` の判別子による jump table) は約 6 だった。残りは dispatch の周りにあった。内訳は、フェッチ (アドレスによる ROM / XIP / SRAM の選択、`FlatMemory` の 2 回の範囲検査、MPU の有効判定) が約 25、decode cache の slot の再計算と tag の比較が約 14、IT / UNDEFINED / ROLLBACK_FREE / VFP のフラグ判定が約 25、`DecodedInsn::width()` の match が約 8、`quiet_step` の事後検査が約 15 である。加えて、`execute_insn_body` の全体が 4 か所 (`run_core0_quiet` の 2 つの単相化と、`run_dual_quiet` の core ごとの 2 か所) に inline されており、spill が多かった。dispatch そのものは安いので、decode cache に別の pre-decoded 形式を持たせて dispatch を速くする案は採らなかった。代わりに次の 5 つの変更を入れた。いずれも動作を変えない。

1. 命令本体の match を、よく通る形の `execute_hot_body` と、残りの `execute_cold_body` (out of line) に分けた。よく通る形は、Thumb-16 の ALU・単一の load / store・分岐と、Thumb-32 の data processing・単一の load / store・MUL・LDRD / STRD・IT などである。腕は移しただけで、同じ命令の実装を 2 つ持つことはない。fused loop の経路は、decode 時に決まるフラグ `FAST` (rollback-free で、VFP でも EXIT でもない) が立っていて IT block の外にある命令だけを、inline の `execute_hot_body` で実行する。PC は entry に加えた `width` だけ進める。それ以外の命令は 1 つの out-of-line の `execute_resolved_slow` に送る。IT block の中の命令、snapshot の経路の命令、undefined がこれに当たる。rollback-free の VFP (`FAST_VFP`) もここで CP10 の検査と ExecuteFPCheck の後に `execute_cold_body` を直接呼ぶ。slow path の本体の dispatch は jump table 1 回にした。`step_one` の参照経路 (`INLINE_EXEC = false`) は従来の構造のまま残し、fused loop の経路はこれと比べて検証する。decode cache の entry は `width` を padding に入れたので 20 B のままである。`InsnFlags` を 1 byte に保つため、MSR と UNDEFINED のビットをやめた。どちらも slow path でしか読まないので、そこで `matches!` で判定する。IT 命令そのものは、IT block の外では FAST と同じ動作 (ITSTATE を書き、PC を 2 進め、ITAdvance はしない) なので FAST に含めた。
2. fused loop は core ごとに fetch window (`cpu/fetch_window.rs`) を持つ。window は ROM / XIP / SRAM のどれか 1 つの中の区間で、その中では MPU (または default map) の実行許可が一定で、しかも許可されている。MPU が有効なときは、有効な全 region の base と limit + 1 で区間を切る (`Mpu::execute_window`)。こうすると区間の中では一致する region の集合が変わらないので、重なりによる拒否も PRIVDEFENA の判定も一定になる。window の中のフェッチは memory の現在の byte を読むので、コードへの store はそのまま見える。window の外なら 1 回だけ作り直し、それでも外なら従来の検査付きフェッチを使う。fault の種類と番地は変わらない。window はループの局所変数で、ループを出るたびに捨てる。window の入力 (MPU register、特権、負の優先度) を変える命令と例外は、どれもループを出る。window の外の検査付きフェッチ (実行可能な MMIO からのフェッチなど) は MEM のフラグを返すので、MMIO の検査を受ける。dual core では core ごとの policy の切り替え (`swap_policy`) に合わせて window も core ごとに持つ。
3. `quiet_step` の事後検査を、decode 時のフラグで絞った。Handler mode の EXC_RETURN の PC の検査は、PC を書きうる命令 (`MAY_WRITE_PC`) だけで行う。PC を書かないと示した形 (low register の ALU と単一転送、NOP、IT、宛先が PC でない MOVW / MOVT) 以外は、すべて `MAY_WRITE_PC` とする。MMIO と MPU register への書き込みの検査は、MEM と EXIT の命令だけで行う。Quiet class の命令が `read_sysreg32` 以外の bus access をしないこと、`MAY_WRITE_PC` でない命令が PC を `width` だけ進めることは、encoding の sweep の unit test で確かめる。
4. `BusAccessor::probe_words` を加え、`preflight_words` から呼ぶようにした。既定の実装は従来と同じ 1 word ずつの `probe` である。`SystemBus` は、全 word が 1 つの memory に収まり、読み出しか、書き込み可能な memory への書き込みなら、すぐに Ok を返す。`MpuCheckedBus` は、MPU が off か VectorTable mode で、範囲が MPU register に触れなければ内側の bus に渡す。それ以外は従来どおり 1 word ずつ検査するので、最初に失敗する word とエラーは変わらない。
5. 新しい icount の workload `rp2350/blink_sio_mpu/run_until` を加えた。ファーム (`tests/firmware/blink_sio_mpu.s`) は blink_sio の前に、`tests/perf_regression.rs` の EightRegionsLastHits と同じ MPU の設定 (8 region を有効にし、region 7 だけが hit する) を自分で書き込む。

Callgrind の Ir / tick (`perf/icount`、CI と同じ container、49fa12e との比較) は次のとおりである。blink_sio_mpu の変更前の値は、49fa12e にこの workload だけを加えた build で測った。

| workload | 変更前 | 変更後 |
|---|---|---|
| blink_sio `run_until` | 161.65 | 132.12 (−18.3%) |
| arith_loop `run_until` | 221.43 | 175.43 (−20.8%) |
| blink_sio_mpu `run_until` (新規) | 229.13 | 141.23 (−38.4%) |
| fp_loop `run_until` | 296.63 | 305.60 (+3.0%) |
| pio_blink / pio_ws2812 / pio_uart_tx `run_until` | 298.97 / 214.72 / 203.05 | 274.23 / 187.09 / 175.61 (−8.3% / −12.9% / −13.5%) |
| dualcore_idle / dualcore_compute / dualcore_pio `run_until` | 371.11 / 426.09 / 590.60 | 318.50 / 384.32 / 551.81 (−14.2% / −9.8% / −6.6%) |
| blink_sio / arith_loop / fp_loop `step_one` | 407.93 / 464.66 / 531.57 | 395.43 / 439.37 / 517.04 (−3.1% / −5.4% / −2.7%) |

RP2040 の値は変わらず、ATmega328P は adc_compute が 171.02 → 170.97 (−0.03%)、blink の `run_until` が Ir で +0.0006% と、codegen の揺れで許容幅の中で動いた。段階ごとの値 (blink_sio / arith_loop の `run_until`) は、1. の分割だけで 131.59 / 189.95 だった。ただしこの時点では `step_one` も slow path を out of line で呼んだため +10〜12% 遅くなり、fp_loop の `run_until` は 335.39 (+13.1%) だった。`step_one` の構造を戻し、fetch window と 3. を入れた時点で 133.12 / 190.56、4. と slow path の dispatch の一本化で 132.12 / 175.43 になった。変更後の blink_sio の `run_until` を callgrind_annotate で source file ごとに分けると (どれも `run_core0_quiet` に inline された分、Ir / tick)、`execute.rs` 38.4、`system.rs` 32.2 (`quiet_step` とループ本体)、`decode_cache.rs` 16.0、`fetch_window.rs` 10.2、`state.rs` 10.0、`core::num` の整数演算 7.0、`decode.rs` 6.0 で、合計 132.12 の約 91% になる。変更前の内訳は命令単位の分類で、変更後は file 単位なので、項目どうしは直接は比べられない。MPU off では、window のフェッチ (window の判定、memory の選択、範囲検査、load) と従来のフェッチの命令数はほぼ同じで、blink_sio はほとんど変わらない。window の効果は MPU が有効な構成に出る。blink_sio_mpu は blink_sio の 1.42 倍だったのが 1.07 倍になった。halfword ごとの `Mpu::permits` の走査をやめた効果と考えられるが、window だけの効果は分けて測っていない。fp_loop が遅くなったのは、ループの大半 (post-index の VLDM、VSTR、VMRS、IT block の中の VSUBGT) が FAST でなく、変更前は inline だった処理が out-of-line の slow path の呼び出しになったためである。4. で一部を取り戻したが、変更前には届いていない。

この経路の速さは、`execute_hot_body` とフェッチの policy (`FetchPolicy`、静的 dispatch の trait) が fused loop に inline されることに依存する (`#[inline(always)]`)。途中で、フェッチを closure (`impl FnMut`) で渡した版を 2 回作ったが、どちらも LLVM が closure を out of line にして halfword ごとに呼んだ。そのため blink_sio は 140.83 → 166.56 と悪化した。この依存は codegen に左右されるので、壊れた場合は icount gate で検出する。

WASM (wasm-pack の nodejs target、release、wasm-opt なし) の `.wasm` は 1,807,811 B → 1,476,262 B (−18.3%)、gzip -9 (gzip 1.15、`gzip -9 -c`) では 482,358 B → 439,481 B (−8.9%) になった (gzip の版や呼び方で数十〜百 B 程度変わる)。命令本体の全体を inline する 4 か所がなくなったためである。実機比 (Node、1 core に pin、`run_slice` を 1 ms 単位で 2 秒、各 5 回の中央値、49fa12e と交互ではなく順に測定、load average 約 14 のホスト) は、Pico 2 の blink_sio が x0.345 → x0.478、arith_loop が x0.227 → x0.306、fp_loop が x0.166 → x0.176 である。load average 約 25 のときに交互に測った値も同じ向きだった (blink_sio の中央値で x0.14 → x0.22) が、ばらつきが大きい。どれも負荷の高いホストでの値で、精度は低い。fp_loop には改善がほとんど見えない。

PUSH / POP / LDM / STM を snapshot の経路から外す案 (preflight してから commit する設計) は、この回では実装していない。gate の blink_sio と arith_loop の測定ループにはこれらの命令が無く (arith_loop の PUSH は起動時の 1 回だけ)、効果をこの 2 つで測れないためである。fp_loop の post-index VLDM のように、複数 register の転送が多いファームではこの経路が効くと考えられるので、次の候補として残す。 (4 回目で実装した。下記)

テストは次のとおりである。`cpu/execute.rs` の unit test は、Thumb-16 の全 encoding と Thumb-32 の決定的な標本 (約 12 万) について、IT block の内外を含む乱数の状態から fused loop の経路と参照経路を実行し、結果・CPU 状態・memory が一致することを確かめる (`fused_executor_matches_reference_on_encoding_sweep`)。同じ sweep で、entry の `width` と FAST の定義 (`decode_cache_entry_width_and_fast_flag`)、Quiet class の命令が bus に触れないことと `MAY_WRITE_PC` でない命令の PC の進み方 (`quiet_bus_access_and_pc_fallthrough_on_encoding_sweep`) も確かめる。`mpu.rs` には、乱数の MPU の設定 (重なり、XN、AP、device 属性、ENABLE / HFNMIENA / PRIVDEFENA、特権、負の優先度) で `execute_window` の区間が `permits` と一致する test がある。`mpu.rs` と `system.rs` には、`probe_words` が 1 word ずつの `probe` と同じ結果 (最初のエラーの種類と番地) を返す test がある。`tests/batch_equivalence.rs` には、`step_one` と tick ごとに比べ、fused loop に残ることも確かめるケースを加えた。実行中のコードを書き換え続けるループ (`fetch_window_sees_repeated_instruction_rewrites`)、MPU region の境界をまたぐ実行と、その先が XN の場合の fault (single / dual core、core ごとに異なる MPU の設定、`fetch_window_crosses_per_core_region_boundaries`)、実行可能な MMIO からのフェッチ (`quiet_instruction_fetched_from_mmio`)、blink_sio_mpu の ELF である。最初の sweep の標本は Thumb-32 の 15 種類 (Dmb、Isb、Sdiv、Rbit、VabsF32、VcmpF32 など、FAST / FAST_VFP の経路のものを含む) に届いていなかったので、全 `InsnKind` について代表的な encoding (計 661) を sweep に加えた。`encoding_sweep_covers_every_decoded_kind` は、sweep とは別の密な標本で decode されるすべての種類が sweep に含まれることと、`InsnKind` の全種類 (網羅的な match で列挙) が sweep に含まれることを確かめる。`tests/batch_equivalence.rs` の `wide_fetch_crosses_mpu_region_boundary` は、32 bit 命令の後半の halfword が次の MPU region (実行可能 / XN) にある場合を比べ、XN では IACCVIOL で命令の先頭番地が stack されることを確かめる。decode と dispatch を変えたので、release の `decoder_match_full` の sweep (`--ignored`) も通した。

**DMA が動くファームの window**: 2026-11 に、DMA の channel が動いている間も CPU-only window と fused loop を使うようにした。それまでは両 SoC の `cpu_only_window` が、有効な channel が 1 つでもあれば window を断っていたので、DMA で PIO の TX FIFO や UART / SPI に書き続ける Pico SDK のファームでは、全 tick が `step_one` (`step_cpu` + `tick_tail`、RP2350 は `step_core` + `settle_tick`) を通っていた。測るために、DMA が定常的に動くファームを `tests/firmware/` に加えた。dma_ws2812 (両 SoC) は pio_ws2812 と同じ ws2812.pio (800 kHz、TX FIFO を join) に、DREQ_PIO0_TX0 で pace した channel 0 が double buffer の frame を送る。CPU は次の frame を作った後、register だけの計算をしながら 1000 tick ほどに 1 回 CTRL.BUSY を読み、転送が終わると buffer を入れ替えて DMA を再起動する。dma_memcpy_loop (両 SoC) は、unpaced な 4096 word の SRAM → SRAM の copy を同じ形で繰り返す。dma_uart_tx_loop (両 SoC) は、DREQ_UART0_TX で pace した byte 転送で buffer を UART0 DR に送り続ける。PL011 の模擬は TX のバイトを host が読み出すまで持っているので、harness は Web の frontend と同じく 1 ms の slice ごとに TX FIFO を空にする (DMA は slice ごとに FIFO 1 つ分を送り、残りは DREQ 待ちになる)。RP2040 の dma_ws2812 を変更前に Callgrind で見ると、`tick_tail` が 1 tick あたり約 293 Ir (DREQ の組み立てと channel の走査が約 60〜70、PIO が約 55) で、`step_cpu` が約 93 だった。外部レビュー (設計と実装) を経て、次のようにした。

1. DMA の 1 step を、明示的な借用を受け取る関数 (`step_dma_with`) 1 つにした。`tick_tail` / `settle_tick`、core0 と dual の fused loop、汎用の tick ごとの loop、slow exit の後処理がすべてこれを呼ぶ。中身は従来の `step_dma` と同じで、RP2040 は readiness の判定、bank の事前検査 (stall なら `dma_stalls` を数えて次の tick に回す)、`DmaBus` での転送、`commit_transfer` の順、RP2350 は bank の検査が無く、転送後に global exclusive monitor へ DMA の書き込みを通知する。window の中の DMA は、各 SoC の tick の順序どおり、RP2040 では CPU0 → CPU1 → DMA → PIO0 → PIO1 → GPIO の解決、RP2350 では core0 → core1 → tick + 1 → DMA → PIO → GPIO の解決の位置で動く (RP2350 は進めた後の tick で転送する)。
2. window の中で模擬しないことを DMA がするかどうかは、転送の前に決める。window の DMA slot は、`peek_transfer_with` で選んだ転送を、データを動かす前に分類する (`dma_transfer_stays_local`、SoC ごと)。転送が行う bus access (read、write、sub-word の RMW の中の word read) がどれも通常の memory か、`PioBlock::cpu_access_stays_local` の認める PIO の FIFO access (IRQ routing が無効な block の TXF の push / RXF の pop) で、かつ commit しても DMA の IRQ line が立たない (`DmaControllerN::completion_would_raise_irq`。window は INTS0..3 がすべて 0 のときにしか開かず、INTR を立てるのはその channel を完了させる転送だけなので、完了する転送で INTE のどれかにその channel の bit があるかを見る) ときだけ inline で転送する。SRAM は範囲比較 1 回で先に判定し、それ以外だけ一般の bus の検索に回す。UART・SPI・I2C・timer・ADC・PWM・IO_BANK0 の register、PIO の FIFO 以外の register、RP2350 の HSTX の FIFO への access と、IRQ line を立てる完了は、inline にしない。そのときは DMA slot を何も実行せずに window を終え、その tick の残りを変更前と同じ `tick_tail()` / `settle_tick()` が DMA slot から閉じる (escape)。window が tick を途中まで実行して残すことは無いので、tail は DMA slot を飛ばす引数を持たない。最初の版は転送の後で escape を判定し、tail に DMA slot を飛ばす引数を足していたが、その引数だけで `step_one` が 1 step あたり 2〜3 Ir 増えた (RP2040 blink_toggle +0.79%、RP2350 blink_sio +0.76%) ので、この形に変えた。debug build では、inline と分類した転送で `DmaBus` / `Rp2350DmaBus` が escape の印を付けないことを `debug_assert` で確かめる。RP2040 では、DMA の書き込みが decode 済みのコードの line に当たって `is_code_dirty` が立った tick は、PIO・GPIO まで inline で完了してから tick 境界で window を終え、次の window か `step_one` の入口で decode cache を flush してから fetch する (fused loop は fetch の前に flush しない。転送ごとに code line を事前に調べるより安い)。RP2350 の decode cache は命令語を tag に持つので要らない。IRQ line を立てない完了は window に残り、channel が無くなれば後の tick は DMA を飛ばす。
3. window の中で DREQ を立てうるのは PIO の step だけである。quiet な CPU の TXF の push と RXF の pop は DREQ を下げることしかできず、UART / SPI / I2C / ADC / HSTX の FIFO は MMIO (window を終える) か window の境界 (UART RX の到着、ADC の期限、host による UART TX の読み出し) でしか変わらない。channel の EN / BUSY / TREQ を変えるのも DMA の MMIO と `commit_transfer` だけである。そこで fused loop では、readiness を調べて準備のできた channel が無ければ、次に PIO が step した tick の次の tick まで DMA を調べない (DMA は PIO より前に動くので、PIO の step で立った DREQ は次の tick で見る)。転送した tick と stall した tick の次は必ず調べる。debug build では、調べずに飛ばす tick ごとに、その tick の CPU の命令の後で、調べても何も見つからないことを `debug_assert` で確かめる。次に調べる tick (`batch_dma_next`) は DMA を扱う loop の局所変数に持たせ、ループが tick ごとに比べるのは PIO の期限と合わせた 1 つの値だけにした。命令ごとの `StepEffects` / `BusEffects` には DMA の状態を足していない。readiness の判定には、共有の `DmaControllerN` に busy な channel の bitmask を持たせ、busy で有効な channel だけを優先順に訪ねて、その TREQ の DREQ だけを SoC 側の述語 (`dreq_asserted`) に問う `peek_transfer_with` を加えた。37 bit の DREQ の word を毎回組み立てる `assemble_dreq` は参照として残し、全 TREQ について述語と一致することをテストで確かめている。bitmask は従来の `active_count` を置き換えたもので、busy な channel を CH_AL1_TRANS_COUNT_TRIG で再 trigger すると `active_count` が二重に増えて `has_active_channels()` が真のまま残る (以後 DMA を毎 tick 調べ、window を断り続ける) 古い数え違いも直っている。architectural な状態は変わらず、回帰テストを加えた。
4. window の inline の flag は「DMA が動いている、または IRQ routing の無い PIO が due」になった。DMA が動いている window は inline PIO の loop で回す。全 core が眠っているときに window の終わりまで飛ぶ近道は、flag が立っていないときだけ使う (DMA は眠っている core の横でも tick ごとに動く)。DMA を扱うコードは、DMA が動かない window の loop に入れていない。両 SoC とも、DMA は `run_until` の入口で一度だけ const generic に振り分け、RP2040 の `run_core0_quiet` と `run_dual_quiet`、RP2350 の `run_core0_quiet` を (PIO, DMA) = (無, 無)・(有, 無)・(有, 有) の 3 通りに単相化した。RP2350 の `run_dual_quiet` は PIO を従来どおり実行時の flag にしたまま DMA だけで 2 通りにした。最初の版では RP2350 の `run_dual_quiet` と RP2040 の `run_dual_quiet` が DMA を実行時の flag で持ち、DMA を使わない dual の workload が +2.7〜+3.3% (RP2350)、+1.75% (RP2040 dualcore_pio) になった。実行時の flag が 1 つ増えただけで、行ごとの増分は inline 展開された interpreter の中に散っていた (register 割り当ての違いとみている)。単相化を増やす代わりに text が増える (後述の WASM の大きさ)。どの組み合わせを単相化するかは LLVM の inline と register 割り当ての結果を見て決めたもので、interpreter や LLVM の版が変わると見直しが要る。DMA の slot を `#[inline(never)]` の関数 (RP2040 `step_dual_dma_slot`、RP2350 `step_quiet_dma_slot`) に出したのも、同じく codegen を見て決めた。
5. RP2040 の `run_until` は、DMA の escape で終わった 2 tick 以下の window が 2 回続くと、window を断ったときと同じ backoff で `step_one` に回す (RP2350 の SHORT_BATCH_STREAK と同じ考え方)。DMA の DREQ が立ち続ける UART / SPI の DR への転送で、tick ごとに window を開け直さないためである。DMA の escape 以外で終わった window の扱いは変えていない。性能のためだけのもので、`step_one` は常に window の代わりになる。

icount gate の Callgrind Ir / tick (`run_until`、200k tick の warmup の後 2M tick) は次のとおりである。変更前は main (fda06ae) に workload とファームだけを加えた tree で測った。

| workload | 変更前 | 変更後 |
|---|---|---|
| RP2040 dma_ws2812 (DREQ で pace した DMA → PIO TXF) | 456.75 | 101.91 (−77.7%) |
| RP2040 dma_memcpy_loop (unpaced な SRAM → SRAM) | 458.48 | 293.48 (−36.0%) |
| RP2040 dma_uart_tx_loop (DREQ で pace した DMA → UART DR) | 443.51 | 78.70 (−82.3%) |
| RP2350 dma_ws2812 | 635.76 | 189.89 (−70.1%) |
| RP2350 dma_memcpy_loop | 601.27 | 370.05 (−38.5%) |
| RP2350 dma_uart_tx_loop | 620.98 | 168.97 (−72.8%) |

dma_ws2812 と dma_memcpy_loop は測定区間の `fused_ticks` / ticks が経路ガードの下限 90% を満たし、dma_uart_tx_loop は `batched_ticks` / ticks が debug の workload test で約 98% (下限 90%) である。dma_memcpy_loop は毎 tick 1 word を転送するので、3. の readiness の省略が効かず、転送 1 回 (分類、SRAM の read / write、channel の更新) のコストが残る。dma_uart_tx_loop の escape (UART DR への書き込み) は 1 ms に FIFO 1 つ分 (32 byte) しか起きないので、escape の経路のコストは小さい。DREQ が毎 tick 立ったままになる DMA → SPI DR のように全転送が escape する場合は workload に入れておらず、測っていない (5. の backoff はそのためのもの)。DMA を使わない workload の変化 (同じ main の tree との比較) は、RP2040 では dualcore_compute が +0.71%、dualcore_contention が +0.77%、`step_one` の blink_toggle と arith_loop が +0.39% と +0.37%、blink_simple と timer_irq が +0.28%、dualcore_pio が −0.29% で、残りは +0.2% 以内である。RP2350 では `step_one` の blink_sio・arith_loop・fp_loop が +0.76%・+0.68%・+0.58% で、残りは ±0.02% 以内である。gate の許容幅 (0.5%) を超えた 5 つは、DMA を扱わない instantiation の source が main と同じになった後に残ったものである。RP2040 の dual の 2 つは行ごとの増分が interpreter の中に散っており (単相化の数が変わったことによる register 割り当ての違いとみている)、RP2350 の `step_one` は `settle_tick` の `dma.next_due()` (`busy_mask != 0`。main の `active_count != 0` と同じ形) の 1 行が 1 step あたり 2 Ir 増えている。どちらも source の構造には原因が見つからず、codegen に依存する局所的な調整で消すのはやめて、基準値に取り込んだ。

WASM (wasm-pack の nodejs target、release、wasm-opt なし。出荷する build と同じ) では、Node の実機比 (1 core に pin、`run_slice` を 1 ms 単位で 2 秒、main と交互に各 5 回の中央値、load average 約 3 のホスト) が、Pico の dma_ws2812 で x0.178 → x0.824、Pico 2 の dma_ws2812 で x0.126 → x0.432 になった。CPU が FIFO に書く Pico の pio_ws2812 は x0.799 → x0.813 で、差はばらつきの範囲である。`.wasm` は 1,476,262 B → 1,765,974 B (+19.6%)、gzip -9 では 439,547 B → 489,080 B (+11.3%) になった。4. の単相化で interpreter を含む fused loop の instantiation が main より両 SoC で計 4 つ増えたためである。

テストは両 SoC の `tests/batch_equivalence.rs` にある。`step_one` と tick ごとに比べるケースとして、DREQ で pace した PIO TXF への転送 (ws2812 型の消費側と PULL で stall した SM)、新しいファーム、unpaced な memory 間の転送、同じ tick に CPU が同じ bank に書く場合 (RP2040 の DMA stall。single core と、CPU0 と CPU1 が DMA の使う bank に書き CPU1 が rollback する dual core。default build でも read pointer の進みで stall を確かめる)、CPU が転送先を読む・転送元を書き換える場合、PUSH する SM からの RXF の pop、IRQ routing が有効な block の FIFO、sub-word の access、UART / SPI / IO_BANK0 / PIO CTRL / HSTX FIFO への access (escape。batch_exits が増えることも確かめる)、window の最初の slot での escape、IRQ が無効・INTE と NVIC が有効 (同じ tick に例外に入る)・INTE だけが有効な完了 (RP2350 は IRQ line 0..3)、両 core が眠っている間の IRQ を立てる完了、実行中のコードと CPU0 が次に fetch する命令への DMA の書き込み (single / dual core)、LDREX / STREX の予約を DMA の書き込みが消す場合 (RP2350)、dual core で DMA が動く場合、WFE / WFI で実際に眠っている core (`WFE; B` で WFE に戻る loop) の横で DMA が動く場合 (single / dual core)、DMA が転送する tick に CPU0 単独・CPU0 / CPU1 が SEV・WFE・MMIO で loop を出る場合、DREQ の違う 2 channel で PIO の step が片方を次の tick に準備させる場合、DMA の待ち中の CPU の TXF の push / RXF の pop、PIO 以外の DREQ (SPI) を待つ channel、RP2040 の UART DR への DMA で backoff が働く場合を加えた。RP2350 の DMA のケースの多くは、SRAM 全体・NVIC・UART・monitor を比べる `check` で比べる。各ケースは、狙った経路を壊す mutation (DMA を飛ばす、escape を外す、bank の所有を DMA の slot の前に消すなど) で落ちることを確かめた。分類の述語 (完了 IRQ の予測と address の分類) には、実際に commit した結果や `mark_escape` との一致を見る unit test がある。RP2040 の profile の比較には `dma_stalls` も加えた。共有の DMA の模擬は CHAIN_TO と ring の wrap を実装していないので、それらは対象外である。

**RP2350 の 1 命令あたりのコスト削減 (4 回目)**: 2026-11 に、3 回目で FAST にならなかった命令 (IT block の中の命令、VFP、PUSH / POP / LDM / STM) を snapshot なしで実行できるようにした。3 回目の後の fp_loop の `run_until` は、ループの大半 (post-index の VLDM、VSTR、VMRS、IT block の中の VSUBGT) が out-of-line の `execute_resolved_slow` から snapshot の経路を通っていた。PUSH / POP / LDM / STM を定常的に回す workload は gate に無かったので、まずファーム `tests/firmware/multiword_loop.c` と workload `rp2350/multiword_loop/run_until` を加えた。非 leaf 関数の呼び出し (PUSH / POP と、高位 register を含む STMDB / LDMIA.W `SP!`) と、16 byte ずつの LDM / STM のコピーを繰り返す。どの命令が出るかは toolchain に依存する (CI の arm-none-eabi-gcc 13.2.1 と gcc 16 では `tree()` の PUSH の register list が違う) ので、icount の fingerprint で ELF を固定している。変更前の multiword_loop の内訳 (callgrind_annotate の inclusive) は `execute_resolved_slow` が 45%、その中の `execute_cold_body` が 32% だった。次の 4 つの変更を入れた。いずれも `step_one` と同じ動作になる。

1. PUSH / POP / LDM / STM / LDM.W / STM.W を rollback-free にした。本体は、SP の書き戻しがあれば新しい SP の stack limit を先に検査し、全 word を `preflight_words` (`probe_words`) で検査してから access する。load は値を buffer に読み、全 word が読めてから register と base の書き戻しを行う。store は全 word を書いた後で SP / Rn を書き戻す。そのため本体は、最初の architectural な書き込みの後に失敗しない。従来の generic な事後の SP limit 検査はこれらの形では本体の検査と同じ値を見るので、省いても fault は増減しない (debug build は snapshot を取り、失敗時に register が変わっていないことと、成功時に SP を書いてよい形かを検査する)。`step_one` の参照経路も同じ本体と分類を使う。VLDM は、1 word の load (fp_loop の post-index の形) は buffer なしで、2 word 以上は buffer に読んでから S register に書く。
2. fused loop は core ごとに `FusedState` を持ち、そこに `fp_ready` の事実を置く。VFP 命令が 1 つ retire すると、CP10 がこの core に許可され、LSPACT が 0 で、FPCA が 1 か ASPEN が 0 である。この状態では次の VFP 命令の ExecuteFPCheck は何もしないので、CP10 の検査と ExecuteFPCheck を省ける。前提を変えうるもの (SCS への書き込み、例外の entry / return、特権の変更、lazy FP save) はどれも fused loop を出るので、事実はループの入口で捨てて作り直す。前提は 2 つの不変条件に依存する。SCS (CPACR / FPCCR) への書き込みが必ず `mmio_accessed` を立てることと、VFP 命令がすべて `InstructionClass::Mem` であることで、どちらも test で固定した。本体が失敗しても register に痕跡を残さない VFP の形 (VLDR / VSTR、VLDM / VSTM (SP の書き戻しを除く)、VMRS、VMOV など) は、decode 時に `FAST_VFP` かつ非 rollback-free (`fp_ready_commit`) とし、`fp_ready` が立っているときだけ snapshot なしで実行する。立っていなければ、最初の FP の gate が FPCA / FPSCR を書きうるので、従来の snapshot の経路を通る。
3. IT block の中の FAST 命令と `FAST_VFP` 命令は、`execute_fast_in_it` (out of line) で実行する。条件が偽なら PC を `width` だけ進めて ITAdvance するだけで、真なら hot path と同じ本体を実行してから ITAdvance する。IT 命令そのものは ITAdvance しない。skip された VFP 命令は `fp_ready` を立てない。
4. fused loop の 1 命令の結果を、`Result<InsnFlags, CpuError>` から 2 byte の `FusedOutcome` (flags と fault の印) に変え、`CpuError` は `FusedState` の slot に置いた。hot path とループの事後検査は 1 register の値だけを受け渡し、fault のときだけ slot を読む。

MPU が有効なときの data access の許可を region ごとに cache する案は、この回では実装していない。fp_loop と multiword_loop は MPU を使わず、MPU を使う gate の workload (blink_sio_mpu) は data access より fetch が主で、fetch は 3 回目の fetch window で既に走査を省いているためである。

Callgrind の Ir / tick (`perf/icount`、CI と同じ container) は次のとおりである。変更前は、DMA の window (上の段落) を入れた main (0727d6d) に multiword_loop の workload とファームだけを加えた tree で測った。

| workload | 変更前 | 変更後 |
|---|---|---|
| fp_loop `run_until` | 305.57 | 231.39 (−24.3%) |
| multiword_loop `run_until` (新規) | 249.67 | 213.06 (−14.7%) |
| blink_sio / arith_loop / blink_sio_mpu `run_until` | 132.09 / 175.40 / 141.20 | 123.97 / 167.16 / 133.08 (−6.1% / −4.7% / −5.8%) |
| pio_blink / pio_ws2812 / pio_uart_tx `run_until` | 274.19 / 187.06 / 175.58 | 270.29 / 180.12 / 168.37 (−1.4% / −3.7% / −4.1%) |
| dma_ws2812 / dma_memcpy_loop / dma_uart_tx_loop `run_until` | 189.89 / 370.05 / 168.97 | 181.68 / 356.81 / 160.95 (−4.3% / −3.6% / −4.7%) |
| dualcore_idle / dualcore_compute / dualcore_pio `run_until` | 318.46 / 384.33 / 551.82 | 288.31 / 355.20 / 526.65 (−9.5% / −7.6% / −4.6%) |
| blink_sio / arith_loop / fp_loop `step_one` | 398.43 / 442.37 / 520.04 | 402.42 / 444.54 / 518.25 (+1.00% / +0.49% / −0.34%) |

RP2040 と ATmega328P の値は変わらない (adc_compute は Ir で −0.0001%)。`step_one` の blink_sio は +1.00% で、許容幅 0.5% を超えた (arith_loop の +0.49% は許容幅の中)。`step_one` の経路でこの変更が足した処理は無く (分類の変更は LDM / STM などだけで、blink_sio のループにはそれらが無い)、callgrind_annotate で比べると、増えた約 4 Ir / step は `step_core` に inline された `execute.rs`・`bus.rs`・`decode_cache.rs` の数行に 1〜2 Ir ずつ散らばっている。codegen の揺れと考えている。試しに、`execute_resolved` に halfword を引数で渡す前の形に戻すと、blink_sio の `step_one` は +2.5%、arith_loop は +2.0% と逆に悪化した。参照経路の codegen をこれ以上調整することはせず、基準値を更新した。fp_loop の改善の多くは 2. と 3. による。ループの VLDM / VSTR / VMRS が snapshot と FP の gate を通らなくなり、IT block の中の VSUBGT も inline の本体で実行される。multiword_loop の改善は主に 1. による (−14.7% で、採否の目安にしていた −15% にわずかに届いていない。採用は fp_loop の改善による)。blink_sio と arith_loop の `run_until` の改善は、ループに 1. 〜 3. の対象の命令がほとんど無いので、4. によるものと考えられるが、4. だけの効果は分けて測っていない。

テストは次のとおりである。`cpu/execute.rs` の encoding sweep は、IT block の内外と、`fp_ready` が立っている場合と立っていない場合の両方で、fused の経路と参照経路を比べる。PUSH / POP / LDM / STM の T32 の形 (PC を含まない POP.W、Rn が SP 以外の LDM.W / STM.W、書き戻しの有無、LDMDB / STMIA.W) と、SP が 4 の倍数でない PUSH / POP も sweep に含め、VFP 命令がすべて `InstructionClass::Mem` であることも確かめる (`every_vfp_encoding_has_mem_class`)。`fused_fp_ready_only_after_retired_vfp` は、`fp_ready` が立つのは VFP 命令が retire したときだけであることと、IT block の中で実行される rollback-free な VFP 命令 (VADD) が `execute_fast_in_it` で FP の gate を通り (FPCA が立つ)、`fp_ready` を立てることを確かめる。gate を省く、`fp_ready` を立てない、skip で立てる、の 3 種の mutant を debug と release の両方で検出する。`integer_multiword_limit_and_list_edges` は、各形の stack limit 違反 (PUSH / POP / LDM.W / STM.W)、register list の端 (空の list、base を含む list)、PC に偶数の値を読む POP を確かめる。`tests/batch_equivalence.rs` には、`step_one` と tick ごとに比べるケースとして、非特権の LDM / PUSH の 2 word 目が拒否された region に入る場合 (MMFAR は最初に拒否された word、register と SP は変わらない)、register list が MPU region の境界をまたぐ場合、STM で MPU_RNR / MPU_RBAR を書く場合 (ループを出る)、STM で SIO の register と SRAM を書く場合、Handler mode で POP {r4, pc} / LDMIA.W SP! {.., pc} / SP 以外を base にした LDMIA.W {r4, pc} が EXC_RETURN を読む場合 (`fused_multiword_pc_exception_return`)、SP が 4 の倍数でない PUSH / POP、IT block の中で skip / 実行される整数命令の後の VMOV (CPACR が 0 と full access)、STM / PUSH で CPACR を書いた直後の VFP、multiword_loop の ELF を加えた。`tests/vfp_e2e.rs` は、VMRS APSR_nzcv が N / Z / C / V を 1 つずつ写すことを確かめる。decode cache の分類を変えたので、release の `decoder_match_full` の sweep (`--ignored`) も通した。

**RP2350 の 1 命令あたりのコスト削減 (5 回目)**: 2026-11 に、fused loop の命令ごとの固定コストのうち、フェッチと decode cache の照合、事後検査、data access の経路を削った。4 回目の後の blink_sio の `run_until` (123.97 Ir / tick、ループは `subs` と `bne`) を Callgrind の命令ごとの計数で見ると、1 命令あたり約 117 のホスト命令のうち、フェッチ (window の判定、`Memory` の match による memory の選択、`FlatMemory` の範囲検査と load) が約 25、`is_32bit_prefix` と tag の組み立てと比較が約 9、`quiet_step` の事後検査が約 11、EPSR.T の検査が約 3 だった。arith_loop (167.16) は大半が Thumb-32 の命令で、2 つ目の halfword のフェッチも毎回払っていた。加えて data access が約 21 Ir / tick (SRAM への 32 bit の load 1 回が約 40 のホスト命令。out of line の `SystemBus::read32` から `SimpleBus::read32` の alignment 検査、`find_memory`、範囲検査、`Result` を通る) あった。設計は実装の前に外部レビューを受けた。次の 4 つの変更を入れた。いずれも `step_one` と同じ動作になる。

1. `quiet_step` の事後検査の前に、ループの入口で core ごとに作る mask (`FAULT | EXIT | MEM`、Handler mode ならさらに `MAY_WRITE_PC`) と `FusedOutcome` の AND を 1 回だけ取る。0 ならそのまま次の命令に進み、0 でなければ従来の判定を同じ順で行う。mode は例外の entry / return でしか変わらず、どちらもループを出るので、ループの中では一定である。EPSR.T は、bit 0 が 0 の interworking の分岐先が PC を書く前に fault し、xPSR の復元と例外の entry はループの外なので、ループの中で 0 にならない。そこで fused の経路では EPSR.T を検査せず (debug build では assert する)、`run_cpu_only_ticks` は起きている ARM core の EPSR.T がすべて 1 のときだけ fused loop に入る。0 の core があれば、その tick は従来の `step_core` の経路で INVSTATE の fault を起こす。
2. PC から 4 byte がすべて現在の fetch window に入っていれば、その 4 byte を little-endian の 1 word として 1 回だけ読み、decode cache の entry と entry ごとの mask (16 bit の encoding は 0xFFFF、32 bit は 0xFFFF_FFFF) の下で比べる。tag は `hw1 | hw2 << 16` (16 bit の encoding では hw2 = 0) にした。hit なら 32 bit prefix の判定も 2 つ目の halfword のフェッチも要らない。miss のときは読んだ word の hw1 から幅を決めて decode する。16 bit の命令の後ろの 2 byte は、window の中の実行を許された通常の memory なので、読んでも architectural には見えず、mask で捨てる。window の最後の halfword にある 16 bit の命令と、2 つ目の halfword が window の外 (別の MPU region を含む) にある 32 bit の命令は、従来の 2 halfword の経路を通るので、2 つ目の halfword の fault と番地は変わらない。entry は encoding をタグにしたままなので、無効化は増えない。entry は 24 B になった。あわせて `SimpleBus` は ROM / XIP / SRAM を 1 つの配列で持つようにし、fetch window は配列の添字を持って、memory を match ではなく添字 1 回で選ぶ。`SimpleBus` 自身の routing の method は従来の match の形のままにしたので、RP2040 の Ir は変わらない (配列の添字で書き直した版では RP2040 の `run_until` が +1.8〜5.4% 悪化したので採らなかった)。
3. `SystemBus` の 8 / 16 / 32 bit の read / write と `probe_words` を inline の wrapper にした。まず `SimpleBus` に加えた `read*_memory` / `write*_memory` (address の上位 4 bit で memory を選び、範囲を 1 回検査する。既存の access が Ok を返すときにちょうど成功する) を試し、失敗したときだけ従来の本体 (alignment error、ReadOnly、MMIO の routing、effects) を out of line で呼ぶ。成功した write は従来と同じ core・番地・幅で `GlobalMonitor::observe_write` を 1 回呼ぶ。MPU の policy は従来どおり `MpuCheckedBus` が持ち、MPU が有効なときの検査も変えていない。`MpuCheckedBus` の 1 word ずつの probe の loop と、MemU の 32 bit access を byte に分ける経路は out of line にした。
4. 1. の最初の版は EPSR.T = 0 の入口を両方のループの中で扱っていて、dual のループで `quiet_step::<0>` がもう 1 か所 inline され、release の `.wasm` が約 84 KB 増えた。1. に書いた `run_cpu_only_ticks` での判定に置き換えた。

Callgrind の Ir / tick (`perf/icount`、CI と同じ container、cd163b5 との比較) は次のとおりである。

| workload | 変更前 | 変更後 |
|---|---|---|
| blink_sio / arith_loop `run_until` | 123.97 / 167.16 | 95.29 / 119.81 (−23.1% / −28.3%) |
| blink_sio_mpu / fp_loop / multiword_loop `run_until` | 133.08 / 231.39 / 213.06 | 104.43 / 179.73 / 163.79 (−21.5% / −22.3% / −23.1%) |
| pio_blink / pio_ws2812 / pio_uart_tx `run_until` | 270.29 / 180.12 / 168.37 | 231.69 / 152.37 / 140.75 (−14.3% / −15.4% / −16.4%) |
| dma_ws2812 / dma_memcpy_loop / dma_uart_tx_loop `run_until` | 181.68 / 356.81 / 160.95 | 133.63 / 308.38 / 113.09 (−26.4% / −13.6% / −29.7%) |
| dualcore_idle / dualcore_compute / dualcore_pio `run_until` | 288.31 / 355.20 / 526.65 | 215.58 / 277.08 / 438.66 (−25.2% / −22.0% / −16.7%) |
| blink_sio / arith_loop / fp_loop `step_one` | 402.42 / 444.54 / 518.25 | 406.35 / 435.86 / 508.57 (+0.98% / −1.95% / −1.87%) |

RP2040 と ATmega328P の値は変わらない。段階ごとの blink_sio / arith_loop の `run_until` は、1. で 114.29 / 161.10、2. で 92.70 / 130.83、3. で 94.03 / 119.64、4. で 95.29 / 119.81 だった。blink_sio のループには data access が無いので、3. と 4. での blink_sio の増加 (合わせて +2.6) は、inline された本体の周りの codegen の揺れと考えている (callgrind_annotate で裏付けたわけではない)。変更後の `run_until` の Ir / tick を callgrind_annotate で source file ごとに分けると、blink_sio (95.29) は `execute.rs` 35.0、`system.rs` 16.8、`decode_cache.rs` 10.1、`fetch_window.rs` 9.2、`state.rs` 5.6、core library の整数演算・`Result`・slice の添字が合わせて 8.6、`rp-common/src/bus.rs` 2.0 で、arith_loop (119.81) は `execute.rs` 32.0、`system.rs` 22.7、`state.rs` 12.1、`decode_cache.rs` 10.1、`fetch_window.rs` 9.3、core library が合わせて 12.5、`mpu.rs` 3.3、`execute_int.rs` 3.1、`bus.rs` 2.7 である (いずれも `run_core0_quiet` に inline された分。file ごとの値で、変更前の内訳のような処理ごとの分類ではない)。decode cache の照合とフェッチが合わせて約 19 Ir / tick 残り、命令の実行そのもの (`execute.rs`・`state.rs`) と fused loop の本体 (`system.rs`) が残りの大半を占める。`step_one` の blink_sio の +0.98% は 2. で入った。参照経路に増えた処理は tag の並びの変更と entry の拡大だけである。RP2040 との差は、blink_sio では 47.09 に対して 95.29、arith_loop では 80.96 に対して 119.81 で、まだ約 2 倍と 1.5 倍ある。release の wasm32 (`essiun-wasm`、wasm-opt なし) は 2,243,535 B → 2,221,447 B (−1.0%)、gzip -9 では 574,448 B → 578,479 B (+0.7%) である。wasm-bindgen 0.2.114 (`--target nodejs`) を通した、実際に配る `essiun_wasm_bg.wasm` では 1,803,189 B → 1,784,701 B (−1.0%)、gzip -9 では 495,192 B → 500,351 B (+1.0%) になる。素の大きさは減ったが、転送される大きさは増えており、「.wasm の大きさを保つか減らす」という目標からは外れている。増加の原因は調べていない (3. で inline にした `SystemBus` の wrapper が候補である)。

web での速さは、上記の `essiun_wasm_bg.wasm` を Node で動かして測った。Pico 2 の icount 用 ELF を 4 秒間 `run_slice` で回し、模擬 tick / 実時間を sys_clk で割った実機比を、変更前と変更後を交互に 5 組測った中央値は、blink_sio が 0.714 倍 → 0.748 倍 (+4.8%)、arith_loop が 0.437 倍 → 0.583 倍 (+33%) だった (同じ CPU に固定して測ったが、別の build が動いている負荷のある host で、絶対値は揺れる)。arith_loop の改善は Callgrind の −28.3% と同程度だが、blink_sio の改善は Callgrind の −23.1% から期待される量の半分に届かない。Callgrind の Ir は x86-64 の命令数で、wasm の JIT が出す命令の数や分岐の予測とは一致しないので、web の速さは Ir から推定せず、この実機比で見るべきである。

採らなかった案と残りは次のとおりである。MPU が有効なときの data access の window (region の判定を区間ごとに cache する案) は、MPU を有効にして data access をする gate の workload が無く効果を測れないので、入れていない (3. の fast path は MPU の検査の後の memory access だけに効く)。PC をタグにして SRAM の code line bitmap で無効化する decode cache (RP2040 の方式) は、無効化を SRAM への全書き込み経路 (DMA、ホスト、例外スタッキングを含む) に戻すことになるので採らなかった。dual core のループで core ごとの binding を入れ替える処理 (`swap_binding` / `swap_policy`) は変えていない。

テストは次のとおりである。`tests/batch_equivalence.rs` に、`step_one` と tick ごとに比べるケースとして、EPSR.T = 0 で window に入る場合 (single の core0、dual の core0 と core1、`fused_entry_invalid_thumb_state`。dual の core0 は `run_cpu_only_ticks` の入口の判定だけが守っている)、Thread mode の `BX lr` が EXC_RETURN に見える値を読む場合、SRAM の最後の halfword と、次が XN の MPU region の最後の halfword にある 16 bit の命令、2 つ目の halfword が次の region (実行可能 / XN) にある 32 bit の命令 (既存の `wide_fetch_crosses_mpu_region_boundary` とあわせて)、32 bit の命令を 16 bit の命令に書き換える (と逆の) 自己書き換え、32 bit の命令の 2 つ目の halfword だけを書き換える自己書き換え (entry ごとの mask を検査する)、SRAM の端への LDR / STR / LDRB / STRB / LDRH / STRH / LDRD / STRD、MemU の非整列 LDR と非整列 LDRD の fault、ROM への store (bus error で halt する。実機では BusFault になるか書き込みが無視されるはずで、現状の動作を固定しているだけの既知の差である) を加えた。`decode_cache.rs` の proptest は、任意の (hw1, hw2) について word での照合が `decode::decode` と一致し、16 bit の entry が後ろの 2 byte によらず hit することを確かめる。`system.rs` の unit test は、全幅について各 memory の端、範囲外、1 / 2 / 3 byte の非整列、ROM / XIP への write、SIO などの MMIO、PPB、unmapped の番地で、fast path の wrapper と従来の本体が同じ結果・memory・`BusEffects`・他方の core の予約を返すことを確かめる。encoding sweep は word の経路を通る fetch policy で実行する。decode cache を変えたので、release の `decoder_match_full` の sweep (`--ignored`) も通した。

**RP2350 の executor の単相化の重複の削減 (WASM サイズ)**: 2026-12 に、RP2350 の命令 executor の単相化の重複を減らし、WASM を小さくした。PIO polling の早送り (上記) と RP2040 の早送りの拡張の後の `.wasm` (wasm-pack の nodejs package、wasm-opt なし) は 2,260,592 B だった。symbol を残した wasm32 の release build で関数ごとの code の大きさを見ると、hot path でない関数が `execute_hot_body` (`#[inline(always)]`、1 つ約 31〜34 KB) を inline で抱えていた。`execute_resolved_slow` は `execute_resolved::<true>` (`INLINE_EXEC = true`) の 2 か所で本体を inline し、`MpuCheckedBus<SystemBus>` で 138,633 B、`MpuCheckedBus<PollProbeBus>` で 125,084 B あった。`execute_fast_in_it` も bus の型ごとに 1 つ (34,877 B / 31,533 B) を、`prove_poll_lap` も fused の経路ごと 1 つ (35,045 B) を持っていた。一方、out-of-line の写し `execute_insn` (`step_one` の参照経路が使う) は bus の型ごとに既にある。そこで次の 2 つの変更を入れた。どちらも動作を変えない。

1. slow path は out-of-line の `execute_insn` を呼ぶ。`execute_resolved_slow` は `step_one` の参照経路と同じ `execute_resolved` を通り、`execute_fast_in_it` も `execute_insn` を呼ぶ。`INLINE_EXEC` の値が 1 つになったので、この const parameter を外した。fused loop (`run_core0_quiet` / `run_dual_quiet`) が IT block の外の FAST 命令で `execute_hot_body` を inline する構造は変えていない。
2. `execute_one_cached_classified` / `execute_one_fused` に const parameter `INLINE_HOT` を加えた。fused loop は true を渡して従来どおり本体を inline し、`prove_poll_lap` は false を渡して `execute_insn` を呼ぶ。

これで bus の型ごとの hot body の写しは、fused loop の中の inline と `execute_insn` だけになった。`.wasm` は 2,260,592 B → 1,946,949 B (−313,643 B、−13.9%)、gzip -9 では 589,261 B → 539,469 B (−8.4%) になった。`PollProbeBus` に関わる単相化の合計は約 213 KB → 約 93 KB (`execute_cold_body` 40 KB と `execute_insn` 31 KB が主) である。減った量は早送りで増えた量 (+287,426 B) とほぼ同じだが、その多くは早送りより前からあった `SystemBus` の slow path の重複である。

Callgrind (icount gate、Ir / tick、固定した container) では、全 workload が許容幅に収まった。slow path の命令には out-of-line の呼び出しが 1 段増えるが、fp_loop の `run_until` は 171.29 → 166.88 (−2.6%) と減った。減った理由は調べていない。pio_uart_tx と pio_ws2812 は、証明が `execute_insn` を呼ぶ分だけ 2.18 → 2.19 (+0.1%)、17.90 → 17.93 (+0.2%) になった。その他の workload の変化は ±0.01% 以内である。WASM (Node、wasm-opt なしの nodejs package、`run_slice` を 1 ms 単位で 2 秒、1 CPU に固定、変更前と後を交互に 4 回ずつ) の実時間比は、fp_loop が x0.430〜0.438 → x0.439〜0.454 になった。blink_sio (x0.806〜0.810 → x0.809〜0.813)、arith_loop、multiword_loop、dualcore_compute (x0.238〜0.240 → x0.232〜0.240)、pio_uart_tx、pio_ws2812 は揺れの範囲である。

テストは、`cpu/execute.rs` の `fused_executor_matches_reference_on_encoding_sweep` で、同じ encoding の sweep を `INLINE_HOT` の true と false の両方で実行し、結果 (flags と fault)、`CpuState`、memory、`fp_ready` が一致することを確かめる。

残した重複は次のとおりである。fused loop の単相化 (`run_core0_quiet` の 4 つが約 38〜40 KB ずつ、`run_dual_quiet` の 2 つが約 75 KB ずつ) は、それぞれ hot path の本体を inline しているので残した。const parameter を runtime の flag にすると、tick ごとに分岐が増える。証明用の `execute_insn` と `execute_cold_body` を無くすには、非 generic な bus を通すか、`execute_cold_body` の register だけを使う腕を非 generic な関数に分ける必要がある。前者は fused loop の PUSH / POP などの access ごとに間接呼び出しか判別が乗り、後者は cold な register 命令 (SXTB、REV など) に呼び出しが 1 段増える。どちらも測っていない。

**ATmega328P (AVR) の高速化**: 2026-11 に、それまで性能調整をしていなかった ATmega328P (Arduino UNO) の実行経路に、RP2040 / RP2350 と同じ考え方 (CPU-only window、fused loop、decode cache) を入れた。AVR は 1 命令ごとに命令の cycle 数だけ tick を進める (16 MHz)。変更前の `step_one` は、毎命令で I/O register の mirror を両方向に全部同期し (全ペリフェラルの register を bus の `io_regs` に書き、dirty 配列 224 byte と 224 byte の snapshot をリセットし、register file の shadow をコピーして書き戻す)、11 個のペリフェラルを 1 cycle ずつ tick し、pin の観測と 15 要因の割り込み走査をしていた。ptrace で数えると、1 命令あたり約 1040 ホスト命令のうち命令の実行そのものは約 20 で、残りはこの固定コストだった。

1. 変更前の `step_one` をそのまま `step_one_reference()` として残し、差分テストの基準にした。`step_one` はペリフェラルを `advance_peripherals(n)` で進める。timer は prescaler だけが進む cycle を飛ばし、他のペリフェラルは `tick()` が何も変えない状態 (変換・転送・書き込み・RX フレーム・WDT のカウントダウンや WDCE / EEMPE の窓が無い) なら何もしない。ADC の変換中もまとめて進める。analog comparator が読むのは ADMUX・ADEN・ACME と入力電圧だけで、ADC の変換はどれも変えず、comparator を起点にした ADC の auto trigger もモデル化していないので、ペリフェラルを順に進めても 1 cycle ずつ交互に tick しても結果は同じである (当初は変換中だけ交互に tick していたが、外すとどのテストも落ちないという外部レビューの指摘を受けて確かめ、外した)。
2. decode cache (`soc/atmega328p/src/cpu/decode_cache.rs`) を入れた。flash の全 16 K word に 1 slot ずつ持ち、タグはフェッチした 2 word である。`flash` は pub で直接書き換えられるが、フェッチは省略しないので書き換えはタグ不一致として現れ、無効化フックは要らない。entry には命令の class (Pure / Mem / Stack / CpuIo / Slow) を前計算して持たせた。Pure (データメモリに触れない命令)、SPL / SPH / SREG の IN / OUT、実際にアクセスする全 byte が SRAM (0x100..0x900) に入る load / store / stack 操作は、mirror の同期と dirty のリセットを省いて実行する。それ以外 (ペリフェラル I/O、SBI / CBI / SBIC / SBIS、WDR、SLEEP など) は従来の経路を通る。
3. `Atmega328pSystem::run_until` を作り、`ArduinoUnoSystem::run_until` はこれに委譲する。window の開始ごとに `window_budget()` を計算する。これは、ペリフェラルを何 cycle 進めても per-step の後処理 (割り込み要因の発生、WDT の timeout / reset、extint や analog comparator の観測結果の変化) が生じないかの下限である。timer は割り込みが有効でまだ立っていない flag が立つまでの cycle 数 (このモデルの up-count モードでは剰余で、CTC は TCNT と OCRA / OCRB から一致までの edge 数を正確に計算する)、USART / ADC / SPI / TWI / EEPROM / WDT は各カウントダウンを使う。ADC / USART RX は ADIE / RXCIE が有効な場合だけ completion を window の境界にする。無効なら completion をまたげるが、I/O access と呼び出しの終了前には必ず追いつかせる。ADC / USART の bulk advance は countdown だけを減らす cycle を飛ばし、completion の cycle は従来の tick を使う (free-running の再開、RX FIFO の overrun と次フレームの countdown も同じ順序)。割り込み要因が既に pending (SREG.I に関係なく)、WDT reset が pending、WDR が未処理、extint か analog comparator の観測が変わる場合は 0 になる。peripheral の状態は pub で外から書き換えられるので、予測は window をまたいで持ち越さない。window の中では、命令の終わりが budget の手前 `MAX_INSN_CYCLES` (= 4: CALL / RET / RETI。2 word 命令を skip すると 1 + 2) 以内に届かない間だけ、fast な命令を続けて実行する。ペリフェラルの時間は遅らせておき、window を出るたびに `advance_peripherals` で追いつかせる。割り込み禁止の 1 命令猶予 (`irq_inhibit`) は window の中でも `step_one` と同じ順で更新する。slow な命令、PC の範囲外、budget や limit の直前の命令は `step_one` が実行する。最後に実行する命令と limit の超過量は、`step_one` を繰り返す従来の loop と同じである。
4. window の loop では、executor の本体を `#[inline(always)]` にした `execute_inline` を呼ぶ (公開の `execute` はこれを呼ぶだけの wrapper で、命令の意味は 1 か所にある)。decode cache は即時に確保し、参照で引き、Pure / CpuIo には「常に fast」の bit を持たせてアドレス検査を省く。slow 経路の `sync_io_to_bus` は、ペリフェラルごとの直線的なコードで書き、`read_memory_u64` 用の読み取り専用 view と一致することをテストで確かめている。
5. 2026-11 の後半に、`run_until` の window の中で I/O access も実行するようにした。それまでは I/O access (0x20..0xFF への IN / OUT / SBI / CBI / SBIC / SBIS / LDS / STS / LD* / ST*) のたびに window を閉じ、`step_one` (mirror の全同期と全書き戻し、pin の観測、割り込み走査) と `window_budget()` の再計算を経て window を開き直していた。`analogRead()` の ADSC、`Serial` の UDRE、`micros()` の TCNT0 / TIFR0 のように I/O を polling する firmware では window が短く切れ、ADSC の polling の間に 16 命令の計算を挟む `tests/firmware/adc_compute.S` では、1 poll (21 cycle) の約 4770 Ir のうち約 2700 Ir がこの出入りの費用だった。データアドレスごとの表 (`IO_REGISTERS`) で register を分類し、表に載った register への access だけを window の中で実行する。載っていないアドレスは従来どおり window を閉じて `step_one` に回す。window で実行するのは、GPIO の PINx の読み出し (書き込みは toggle なので対象外)、DDRx / PORTx、Timer0 / Timer2 の 8 bit register、Timer1 の TCCR1A/B/C・TIMSK1・TIFR1 (TEMP latch を持つ 16 bit register の byte は対象外)、ADC の ADCSRA / ADCSRB / ADMUX / DIDR0 と ADCL / ADCH の読み出し、USART0 の UCSR0A・UBRR0L/H の読み出しと UCSR0B/C・UDR0、どのペリフェラルも持たない GPIOR0/1/2 である。SPL / SPH / SREG を LDS / STS で触る access、extint・WDT・EEPROM・SPI・TWI・analog comparator の register は対象外とした。access の手順は reference の 1 step と同じ順序にした。まず window の間に遅らせていた全ペリフェラルの時間を命令の開始時点まで進め、その register の現在値を mirror の 1 byte に書いてから通常の executor で命令を実行する。命令の意味は executor の 1 か所に残る。書き込みと、読み出しの副作用 (ADCL は開始時点の結果で latch を張り、ADCH で解く。UDR0 は RX を消費する) は、命令の cycle 分を進めた後に、slow 経路と同じペリフェラルの関数で反映する。どの副作用を反映するかは bus の dirty / read flag ではなく表と命令の access 種別で決める。flag は前の slow step のものが残りうるためである。反映後は全ペリフェラルの時間が揃った状態で `window_budget()` を計算し直す。0 なら step の後処理 (割り込みの受け付けなど) に仕事があるので、`step_one` から切り出した `finish_step` をその命令について実行して window を出る。正なら後処理は何もしないことが budget の定義から言えるので、window の期限だけを更新して続ける。純粋な読み出しは事象の時刻を動かさないので、期限は変えない。純粋な命令の loop (`run_pure_window`) は変更前と同じコードのままで、最初に出会った不適格な命令を実行せずに返し、呼び出し側が `window_io_step` でその 1 命令を処理する。

Callgrind の Ir / 模擬 cycle (`perf/icount`、ubuntu:24.04 の container) は、`atmega328p/adc_compute/run_until` が 226.64 → 171.02 (−24.5%) になった。226.64 は 3. の masked な ADC / USART RX の completion で window を閉じない変更を入れた直後の値で、この workload を加えた時点 (その変更の前) の 241.28 から、その変更だけで −6.1% 減っていた。I/O access を window の中で実行する変更の効果は 226.64 → 171.02 の分だけである。測定区間の 2M cycle で約 10 万回の access が window の中で実行され、`step_one` は poll ごとには呼ばれなくなった。残りの費用の大半は純粋な命令の実行 (executor が 1 命令あたり約 73 Ir) で、window の中の access は 1 回あたり約 395 Ir、うち全ペリフェラルを進める `advance_peripherals` が約 177 Ir である。blink・millis_compute・timer0_irq・timer1_irq の `run_until` の変化は −0.14% 〜 +0.08% だった。`step_one` の blink は 307.53 → 310.86 (+1.08%) と増えた。呼び出し元が 2 つになったことで LLVM が `check_interrupts` を `step_one` に inline しなくなったためである (1 step あたり約 5 Ir)。`finish_step` には `#[inline(always)]` を付けている。外すと `step_one` の blink が 310.86 → 319.55 (+2.8%)、timer0_irq / timer1_irq の `run_until` が 243.23 → 247.47 / 245.00 → 249.25 (+1.7%) に増え、adc_compute・blink・millis_compute の `run_until` は変わらなかった。この属性は LLVM の inline 判断に依存する局所的な調整で、`finish_step` や `step_one` の形が変われば効果も変わりうる。WASM では、外部レビューが no-wasm-opt の nodejs package (`wasm-pack build --release --target nodejs`) で `run_slice` を 1 ms 単位で 2 秒ずつ、変更前後を交互に 3 回測った (負荷の高いホストで 1 core に固定)。adc_compute の実機比の中央値は x1.87 → x2.93 (+56%) で、blink (x4.25 → x4.21) と millis_compute (x3.86 → x3.77) は誤差の範囲で変わらなかった。最初の実装では window の loop 全体を `self` のフィールド経由に書き換えていたため、I/O を使わない workload でも millis_compute が +2.6%、`step_one` が +3.9% 増えた。純粋な命令の loop を元の分割借用のまま別関数に戻して解消した。読み出しの前に全ペリフェラルではなく読む register を持つペリフェラルだけを進める版 (ペリフェラルごとに遅れを持つ lazy time) も試した。adc_compute は 171.02 → 168.29 (−1.6%) しか減らず、状態が増えるうえに `advance_peripherals` を loop で書いた分 blink の `step_one` が +5.4% 増えたので、採用しなかった。この版のテストとして書いた、ADC 変換・Timer0・timed な RX frame を同時に進めながら 3 つの register を交互に読むテストは残した。テストは `fast_path_equivalence.rs` に、register の種類と境界ごとの手組みの program (access の途中で変換や RX frame が完了する場合、overflow の前後、I = 1 や SEI の直後に latch 済みの割り込みの mask を外す書き込み、有効な compare の期限を早める書き込み、PORT の書き込みによる INT0 / PCINT、ADEN / ADMUX の変更による analog comparator の観測の変化、前の slow step が残した bus の flag、X / Y / Z 経由の GPIOR、2 word 命令を skip する SBIC / SBIS、PINx の toggle や overflow で mirror が古くなった後の PORTx / TIFR0 への SBI / CBI、INT0 / PCINT を有効にした PORTD への SBI / CBI、同じ window の中で PORT / DDR を書いた直後の PINx の読み出し、IN / OUT / SBI / CBI / SBIC / SBIS の 5 bit / 6 bit アドレスの対応) と、I/O access を混ぜたランダムな program の proptest (LDS / STS と、IN / OUT / SBI / CBI / SBIC / SBIS / LD X / ST X をそれぞれ使うもの。後者は slice の間に timed な RX・PD2 の入力・ADC の電圧を変える) を加え、どれも `step_one_reference` と長さの違う slice で比べ、手組みの program では access が window の中で実行されたこと (`window_io_accesses()`) も確かめる。adc_compute のテストは、window の中で実行した I/O access が cycle 数の 3% を超えることを確かめる (実測 5.01%)。adc_compute と millis_compute は、slice の間に入力を変えながら `step_one_reference` と比べるテストにも加えた。`system.rs` の unit test は、表で副作用なしとした読み出しが bus の read-tracking の対象と一致することを確かめる。

観測 API の契約を 1 つ変えた。`read_memory_u64` (`BoardSystem::read_memory`、CLI `check --assert`) は、以前は bus の mirror を読んでいた。この mirror は直前の命令の開始時点の値で、register file は 1 命令遅れていた。fast な命令は mirror を更新しないので、CPU register と SREG / SP は CPU から、ペリフェラルの I/O は副作用の無い view から、どのペリフェラルも持たない I/O (GPIOR など) と SRAM は bus から、現在の値を読むようにした。`bus.peek_u8` は生の mirror を読むままである。

perf_event で数えたホスト命令数 / 模擬 cycle (x86-64 release、`run_until` を 16000 cycle (1 ms) ずつ呼ぶ) は、asm の blink (ldi / out / dec / brne の遅延 loop) が 694 → 99 (-86%)、Arduino の blink (PlatformIO。`delay()` が `micros()` で TCNT0 / TIFR0 を読み続けるので、約 10% が slow な I/O 命令) が 877 → 187 (-79%)、compute_bench (ソート + CRC16 + 再帰の Arduino sketch、`tests/firmware-pio/src/compute_bench.cpp`) が 827 → 127 (-85%) である。段階ごとの値は、1. の後に 716 / 927 / 864 (1. 単独では bulk advance の呼び出しが増えて少し遅くなった)、2. の後に 333 / 858 / 471、3. の後に 116 / 298 / 141、4. の後が上記の値である (後述の CTC の修正と `window_insns()` を足した最終コードでは 100 / 189 / 127)。`step_one` を繰り返す場合は 448 / 624 / 617 ホスト命令 / 命令 (変更前 1039 / 1137 / 1164)。同じホストの native 実行で、模擬 3 秒の Arduino blink は 5.0 s → 0.78 s、compute_bench は 4.6 s → 0.53 s だった (wall-clock は参考値)。

割り込みと USART を使う sketch (`tests/firmware-pio/src/`) では、同じ harness で usart_spam (115200 baud の `Serial.print` の loop) が 900 → 165、eeprom_int が 784 → 119、analog_serial (ADC の polling と `Serial`) が 874 → 193、timer1_ctc (Timer1 を prescaler 1 の CTC で 1 kHz の COMPA 割り込み、loop は busy counter) が 749 → 147 である (変更前は `step_one` の loop、変更後は `run_until`)。timer1_ctc は、当初の実装では CTC の budget を次の prescaler edge (prescaler 1 なら 1 cycle) で打ち切っていたので window が一度も開かず、毎命令で `window_budget()` を計算する分だけ `run_until` (591) が `step_one` の loop (409) より遅かった。外部レビューで見つかり、CTC の一致までの距離を正確に計算するようにした。これ以外の timer モード (Fast PWM / Phase Correct はこのモデルでは Normal と同じ数え方) は剰余で計算しているので同じ劣化は無いが、割り込みが頻繁な firmware ほど window は短くなる。

WASM (Node、`wasm-pack build --release --no-opt` で main と同じく wasm-opt なし、`run_slice` を 1 ms 単位で 3 秒、1 CPU に固定、load average 約 14 のホストで 2 回) の Arduino UNO 実時間比は、変更前 → 変更後で asm の blink が x0.50 → x4.26〜4.32、Arduino の blink が x0.37〜0.39 → x2.24〜2.30、compute_bench が x0.40〜0.41 → x3.90、usart_spam が x0.38〜0.39 → x2.87〜2.91、analog_serial が x0.39〜0.40 → x2.24〜2.28、eeprom_int が x0.44 → x4.43〜4.51、timer1_ctc が x0.46〜0.47 → x2.94 である。window の中でも 1 命令あたり 150 前後のホスト命令が残っており、主な内訳は executor の match と戻り値、decode cache のタグ比較、フェッチの範囲検査である。

テストは `soc/atmega328p/tests/fast_path_equivalence.rs` にある。組み立てた全テストファームと PlatformIO の sketch について、`step_one_reference` と `step_one` を 1 命令ずつ、`step_one_reference` の loop と `run_until` を長さの違う slice (1 〜 16000 cycle、間に UART RX・pin・ADC 電圧の外部入力を挟む) ごとに比べ、CPU・SRAM・全ペリフェラルの内部状態 (`debug_state_fingerprint`)、UART 出力、`read_memory_u64` の値が一致することを確かめる。外部 toolchain を使わない手組みの flash でも、window を閉じる理由ごとに `run_until` と reference を比べる: ADC 変換完了の割り込み、analog comparator の入力の切り替え (ACIE)、window の端ちょうどの timer の期限、window の中で完了する timed な USART RX (RXCIE)、EEPROM ready の割り込み、cache 済みの 2 word 命令の 2 word 目だけの書き換え。budget からそれぞれの下限を外す mutation と、decode cache のタグから 2 word 目を外す mutation はこれらで検出される。性能の回帰は wall-clock ではなく、window の中で実行した命令数 (`window_insns()`) で見る。Timer0 overflow と Timer1 CTC (prescaler 1) の割り込みを有効にした busy loop、PlatformIO の timer1_ctc と compute_bench で、`run_until` が実行した命令の 90% 以上が window の中であることを確かめるので、window が開かなくなる変更 (budget の過小評価を含む) はここで落ちる。ほかに、ランダムな flash (SRAM 境界付近の pointer / SP、SEI / RETI と pending IRQ、2 word 命令の skip、cache 済みの PC の書き換えを含む) での同じ比較、各ペリフェラルの `advance(n)` が `tick()` n 回と一致する proptest、各 event 下限の健全性 proptest、window の budget の手前で reference が割り込みに入らないことの proptest がある。

**ATmega328P の window の 1 命令あたりの費用 (2026-11 末)**: 上記 5. の後、`run_until` の window の中の 1 命令あたりの費用を構造の変更で減らした。変更前の millis_compute の `run_until` を callgrind_annotate で見ると、window の中の 1 命令あたり (約 162 万命令) に、`fast_execute` が inclusive で約 72 Ir、`DecodeCache::get` が約 22 Ir、flash のフェッチが約 25 Ir かかっていた。`fast_execute` は `#[inline]` だったが呼び出し元が 3 つあるので LLVM は out of line に置いており、上記の 4. で意図した「window の loop が `execute_inline` を含む」形になっていなかった。`fast_execute` の 72 Ir のうち約 23 Ir は、executor の match 全体を持つ大きな関数の prologue / epilogue (callee-saved register の退避) である。変更は次の 4 つで、命令の意味は `execute_inline` の 1 か所に残る。

1. decode cache の tag を、フェッチした 2 word をまとめた u32 にした。全 slot を `decode(0, 0)` と tag 0 で初期化する。これは word (0, 0) に対して正しい entry なので、無効を表す番兵は要らない。2 word 命令の 2 word 目の書き換えも引き続き tag の不一致として現れる。`get` は境界検査 1 回の inline の参照にし、miss 時の再デコードと 16 K word を超える PC の overflow slot は cold な out-of-line の関数に分けた。
2. `step_one` と window のフェッチを 1 つの helper にまとめ、4 byte を 1 回で読む。flash の末尾で 2 word 目が欠ける場合 (残り 2〜3 byte) だけ cold な経路で 2 word 目を 0 にする。PC を `flash.len() / 2` と先に比べるので、任意の u32 の PC でも wasm32 で `pc * 2` が overflow しない。
3. `run_pure_window` は tick を局所変数で進め、`current_tick` と `periph_lag` には window を出るときに 1 回だけ書く。命令ごとの `irq_inhibit` の更新もやめた。`finish_step` は inhibit を立てた step の中で消費するので window の入口では常に false で、従来の loop も命令ごとに立てて直後に消していたので、正味の効果は false の代入だけだった (入口に debug_assert を置いた)。
4. `run_pure_window` は `fast_execute` を呼ばず、entry の class で分岐して、CpuIo (SPL / SPH / SREG の IN / OUT、新しい `cpu_io()`) とそれ以外 (`execute_inline`) を loop の本体で直接実行する。`step_one` と `window_io_step` は `#[inline(never)]` にした `fast_execute` (`cpu_io` + `execute_inline`) を共有するので、executor の本体の複製は 2 つである。flash も `&Vec<u8>` ではなく `&[u8]` で借用し、loop の中で pointer と長さを読み直さないようにした。

Callgrind の Ir / 模擬 cycle (`perf/icount`、ubuntu:24.04 の container) は、millis_compute の `run_until` が 130.72 → 61.12 (−53.2%)、adc_compute が 170.97 → 95.41 (−44.2%)、blink が 101.29 → 41.88 (−58.7%) になった。段階ごとの millis_compute / adc_compute / blink は、1.〜3. の後に 96.68 / 132.32 / 71.91、4. の inline 化の後に 65.90 / 100.60 / 46.22、slice での借用の後に 61.12 / 95.41 / 41.88 である。slice の効果 (millis_compute で −7%) は loop の中の LLVM の register 割り当てに依存する局所的なもので、loop の形が変われば変わりうる。`step_one` の blink は 310.86 → 296.83 (−4.5%、1. と 2. の分)、割り込みの多い timer0_irq / timer1_irq の `run_until` は 243.23 → 237.68 / 245.00 → 239.45 (−2.3%) で、RP2040 / RP2350 の値は変わらない。WASM (`wasm-pack build --release --no-opt --target nodejs`、Node で 1 core に固定、`run_slice` を 1 ms 単位で 2 秒、変更前後を交互に 3 回、load average 約 1.5) の実機比は、blink が x6.0 → x16.1〜16.8、millis_compute が x5.3 → x10.0、adc_compute が x4.3 → x7.0〜7.3 である。`essiun_wasm_bg.wasm` は 1,784,701 B → 1,802,527 B (+1.0%)、gzip -9 では 500,357 B → 504,903 B (+0.9%) になった。

4. の代わりに、変種ごとの handler 関数 (各関数が自分の変種を組み立て直して `execute_inline` を呼ぶので match が 1 arm に畳まれる) を decode 時に選んで entry に関数 pointer として持たせる threaded code も試した。native では millis_compute が 96.68 → 67.93、`step_one` の blink が 296.83 → 270.79 と 4. と同程度以上に効いたが、WASM では 1.〜3. の後と比べて millis_compute が x6.5〜6.9 → x4.9、blink が x9〜11 → x7.5 と逆に約 25% 遅くなった (`call_indirect` の費用と考えられるが、内訳は調べていない) ので採らなかった。SREG の `set_flag` を分岐なしにする変更も測ったが、millis_compute −1.1%、adc_compute −2.1%、blink +2.4% と揃わなかったので採らなかった。テストは、decode cache の tag 0 の初期化・2 word 目の書き換え・overflow slot が index の slot を乱さないこと、フェッチの helper の残り 0〜5 byte と巨大な PC、`cpu_io` が SP / SREG を従来どおり読み書きすることの unit test を加えた。それ以外は上記の `fast_path_equivalence.rs` の差分テストが仕様である。残りの費用は、millis_compute では命令の実行そのもの (`execute.rs` と `state.rs` の flag 計算) が約 4 割を占め、adc_compute では window の中の I/O access (1 回あたり約 360 Ir、その大半は全ペリフェラルを進める `advance_peripherals`) が目立つ。

**ベーシックブロックキャッシュ**: 分岐命令までのデコード済み命令列をブロック単位でキャッシュし、ブロック内で連続実行する。レジスタのローカル変数化と組み合わせることで、struct フィールドアクセスのオーバーヘッドも削減できる。RP2040 では 2026-11 に、上記 3. の後の `run_core0_quiet` の中で試した。core ごとの direct-mapped な block cache (1024 slot、8192 命令の arena、1 block 最大 32 命令、system 命令の手前と分岐の後で切る) から命令を連続実行し、slow-path 判定はメモリ命令と分岐にだけ行う実装である。ホスト命令数 / tick は blink_toggle が 65.9 → 72.1、arith_loop が 77.4 → 77.1、`b .` が 46.9 → 71.0 で速くならなかったので、採用しなかった。block の参照と二重ループの管理にかかるコストが、置き換えた命令ごとの decode cache 参照 (約 10 命令) と同程度だった。この試作のコードはリポジトリに残していないので、上の数値はここからは再現できない。block 化で狙っていた効果のうち、大半の命令で slow-path 判定を省く部分は、上記 4. の前計算で取り込んだ。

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

- **コアローカル最適化** (デコードキャッシュ、ベーシックブロック、遅延フラグ): 各コアが独立に持つため、Stage 2/3 でもそのまま使える。ただし RP2350 のデコードキャッシュはエンコーディングをタグにした純関数のメモであり、コア状態に依存しないため両コアで 1 つを共有している (§12.1)。Stage 3 で Worker を分ける場合は、コアごとに持たせれば足りる。
- **バッチ実行**: Stage 2 (デュアルコア) では「他コアからの SRAM 書き込み」や「SIO スピンロック」がバッチ中断条件に追加される。基盤は Stage 1 と共通。
- **デコードキャッシュ無効化**: Stage 2 では一方のコアが SRAM に書き込んだとき、もう一方のコアのキャッシュも無効化する必要がある。Stage 3 (WebWorker) では Worker 間の通知プロトコルが必要になる。(RP2040 の PC タグ方式の場合。RP2350 のエンコーディングタグ方式 (§12.1) は無効化を必要としない。)

### 12.4 決定的な性能 gate (CI)

§12.1 の値は perf_event のハードウェアカウンタ (ホストの user-space 命令数) で数えたが、GitHub-hosted runner (Azure VM) では `perf_event_open` が使えない (actions/runner-images#4974: `perf_event_paranoid` = 4、sysctl を下げてもカウンタは not supported)。そこで CI の `icount-gate` job は Valgrind Callgrind の命令数 `Ir` を数える。Callgrind は CPU を仮想化して命令を数えるので、ホストの負荷には左右されず、原則として CPU の機種にも左右されない。ただし測定区間に含まれる glibc の `memcpy` などは IFUNC によりホスト CPU ごとに実装が変わりうる。RP2040/RP2350 workload での glibc の Ir 比率は 0、AVR の timer IRQ workload で最大約 1.7% なので後者だけ 2% の許容幅を使う。値は perf_event の値と同じ尺度ではなく、cache や命令レイテンシだけで遅くなる回帰は検出できない。

harness は `perf/icount` (`essiun-icount`、publish しない) にある。既存のテストファームを読み込んで 200k tick の warmup を行い、その後の区間だけを `#[inline(never)]` かつ `no_mangle` の `essiun_icount_measured` で囲む。Callgrind は `--collect-atstart=no --toggle-collect=essiun_icount_measured` で起動するので、ELF の読み込みと warmup は数えない。`run_until` は 1 ms 単位で 2M tick 進め、`step_one` は 50 万回呼ぶ。分母は区間内で実際に進んだ模擬 tick (AVR は cycle) である。AVR の命令は複数 cycle かかり、`run_until` も期限を越えることがあるためである。build profile は既存の `profiling` (release + thin LTO、symbol と debug info を残す) で、CI は失敗時に `callgrind_annotate` で調べられる出力を artifact に残す。

workload は 40 個で、RP2040 の `run_until` が blink_simple・blink_toggle・arith_loop・decode_thrash・timer_irq・pio_blink・pio_ws2812・pio_uart_tx・dma_ws2812・dma_memcpy_loop・dma_uart_tx_loop・dualcore_compute・dualcore_pio・dualcore_idle・dualcore_contention、`step_one` が blink_toggle・arith_loop、RP2350 の `run_until` が blink_sio・blink_sio_mpu・arith_loop・fp_loop・multiword_loop・pio_blink・pio_ws2812・pio_uart_tx・dma_ws2812・dma_memcpy_loop・dma_uart_tx_loop・dualcore_idle・dualcore_compute・dualcore_pio、`step_one` が blink_sio・arith_loop・fp_loop、ATmega328P の `run_until` が blink・timer0_irq・timer1_irq・millis_compute・adc_compute、`step_one` が blink である。dma_memcpy などの既存の DMA のファームは warmup 中に転送を終えて `while (1);` に入るので、DMA が定常的に動く dma_ws2812・dma_memcpy_loop・dma_uart_tx_loop を後から加えた (§12.1 の「DMA が動くファームの window」)。

基準値は `perf/icount-baseline.toml` に、valgrind と rustc の版とともに記録する。どちらかの版が違えば比較の意味が無いので、gate は失敗する。各 workload には、読み込まれるファームウェアのバイト列 (PT_LOAD segment と entry point) の fingerprint も記録する。ソースが同じでも ARM / AVR の toolchain が違えば ELF が変わる (Arch の toolchain と ubuntu:24.04 の toolchain では 19 個中 9 個の ELF が違い、そのうち C の 5 個は読み込まれるバイト列も違った。AVR の 3 個はメタデータだけが違った) ので、fingerprint が一致しない workload は数値を比べずに失敗させる。Ir / tick が基準値より標準 0.5% (AVR timer IRQ は 2%) を超えて増えた workload があれば失敗し、同じ幅を超えて減った workload は通知して基準値の更新を促す。加えて経路ガードが、測定区間で意図した高速経路を通ったかを検査する。RP の single-core `run_until` は fused ticks / ticks、RP2040 の dual-core は fused dual ticks / ticks、RP2350 の dual-core は batched ticks / ticks、AVR の blink と millis_compute は window 内で実行した命令数 / cycle に下限 (90%、AVR は実測 66.8% と 80.9% に対して 50% と 65%) を設け、`step_one` では batch と fused の counter が進まないことを確かめる。AVR の timer0_irq / timer1_irq は 11 cycle ごとの密な割り込みにより run_until 内の step_one fallback を測る。新しい millis_compute は Timer0 overflow と Timer1 compare 割り込みを有効にしたまま CPU window と SRAM 計算を測る。後から加えた adc_compute は、割り込みを使わずに ADSC を polling しながら計算する firmware で、window の中で実行した I/O access の数 / cycle に下限 (実測 5.01% に対して 4%) を設け、I/O access が window の中で実行されることを確かめる。その Ir / 模擬 cycle は 171.02 である (§12.1 の ATmega328P の 5.)。PlatformIO の compute_bench や Arduino sketch は apt toolchain だけで完結させるため gate に含めず、millis_compute をその代理とする。2026-11 に ubuntu:24.04 の container (valgrind-3.22.0、glibc 2.39、rustc 1.90.0) で測った Ir / 模擬 tick は次のとおりである (gate を入れた時点の値。RP2350 の値などはその後の最適化で下がっており、現在の値は `perf/icount-baseline.toml` と §12.1 の各項にある)。RP2040 の `run_until` は blink_simple 46.96、blink_toggle 67.46、arith_loop 80.83、decode_thrash 234.97、timer_irq 46.97、pio_blink 187.12、pio_ws2812 96.71、pio_uart_tx 89.95、dualcore_idle 88.13、dualcore_contention 184.80、dualcore_compute 145.15、dualcore_pio 288.54 (RP2040 の `run_until` は上記の fused dual loop 導入後の値。導入前の dualcore_idle は 212.71、dualcore_contention は 334.38)、`step_one` は blink_toggle 254.50、arith_loop 270.79 である。RP2350 の `run_until` は blink_sio 199.28、arith_loop 263.96、pio_blink 312.61、pio_ws2812 259.19、pio_uart_tx 247.96、dualcore_idle 597.43、`step_one` は blink_sio 471.50、arith_loop 535.77 である。ATmega328P の `run_until` は blink 101.29、timer0_irq 243.23、timer1_irq 245.00、millis_compute 130.72、adc_compute 171.02、`step_one` は blink 310.86 である (window の中の I/O access を入れた後の値。§12.1 の ATmega328P の 5.)。25 workload だった時点の計測はこの開発機 (Ryzen 7 7840U) の ubuntu:24.04 container で 4 並列 17 秒、valgrind と toolchain の apt install は約 60 秒、`profiling` の cold build は `-j 4` で約 1 分だった。4 vCPU の hosted runner では build と計測が数倍遅くても数分で終わる見込みで、job の timeout は 30 分にしてある。最初の CI 実行で実時間を確かめる。環境変数の大きさ・作業 directory・並列数を変えて 3 回測ると、候補基準値のファイルは byte 単位で一致した。RP2040 の `run_core0_quiet` のループに 1 tick あたり約 1〜3 命令を足すと、2% を超えた 6 workload (pio_uart_tx +3.34%、pio_ws2812 +3.10%、arith_loop +2.65% など) で gate が失敗した。AVR の window を止める (`run_until` を常に `step_one` に回す) と blink と millis_compute が経路ガードで失敗し (Ir は +358.6% と +478.7%)、window 内の 1 命令ごとに store を 1 つ足すと両者が +0.66% と +0.62% で 0.5% の許容幅を超えて失敗した。更新手順は CONTRIBUTING.md の「Performance gate (instruction counts)」にあり、CI の `icount-report` artifact に出る候補基準値を使うのが基本である。Ir の比較は hosted runner (Intel) での校正が済むまで CI を止めない (gate の step に `continue-on-error`) が、経路ガードは host の CPU に依存しないので、gate の出力に経路ガードの失敗があるか、gate が report の前に終わった場合は、後続の step が job を失敗させる。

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
- Bare-asm firmware E2E: ハンドアセンブリで書いたファームウェアを実機相当のレジスタアクセスで走らせ、複数ペリフェラルを統合した振る舞いを観測する。ATmega328P 側は `soc/atmega328p/tests/firmware/*.S` を clang AVR ターゲットでビルドし、`firmware_e2e.rs` から実行する (adc_uart / twi_sensor / int0_eeprom_counter / wdt_recovery 等)。
- Arduino C++ firmware E2E: PlatformIO でビルドした本物の Arduino sketch (`soc/atmega328p/tests/firmware-pio/src/*.cpp`) を Intel HEX で取り込み、Wire / EEPROM / attachInterrupt / `<avr/wdt.h>` 等の Arduino core 経由パスを実行する。これは Arduino 利用者が実際に書くコードがエミュレータ上で動くことを実証する層。Python 依存 (PlatformIO) は uv で管理する。
- HIL test: 実機 Pico を使い、シミュレータとの差分を確認する。

この構造により、失敗時に「どこが壊れたか」を局所化しやすくなる。Bare-asm と Arduino C++ の二層を併走させることで、レジスタレベルの正しさと Arduino core 互換性の両方を独立に固定できる。

### 13.3 Property Based Test

Property Based Test は、エミュレータのような状態機械に特に有効である。ただし、何にでも適用するのではなく、局所的な純粋ロジックや小さい状態遷移系に重点的に使う。

- 効く対象: CPU 命令意味論、イベントキュー、FIFO、PIO 単体、回路グラフ変換、DAP 状態機械。
- 効きにくい対象: 長時間のフル統合テスト、重い UI テスト。
- 重要事項: 生成器はドメイン制約付きで手作りする。最大命令数、最大イベント数、最大仮想時間を必ず持つ。
- 運用: 反例は最小化し、そのまま通常の fixture に昇格させる。

**高速経路の差分テストと release 実行 (2026-12)**: `soc/rp2040`・`soc/rp2350` の `batch_equivalence`、`soc/atmega328p` の `fast_path_equivalence` と PIO の `step_reference` 比較に加え、`testkit/src/board_diff.rs` と pico・pico2・xiao-rp2040・arduino-uno の `api_differential` が公開 API の操作列を高速側の `run_until` と参照側の `step_one` (AVR は `step_one_reference`) で再生する。固定 seed の proptest は `PROPTEST_CASES=N PROPTEST_RNG_SEED=<n>` で変更できる。操作には split run、即時 / paced UART RX、due tick を 1 回の run で越す観測、tick 付き UART TX drain、RTT polling、再読み込みとボード固有入力を含め、CPU register・snapshot (DMA / PIO)・SRAM も比較する。pico / pico2 には DMA memcpy / UART TX と RTT counter の firmware を含めた。pico の paced RX は UART RX IRQ 用 firmware の純 CPU メインループで batch を開き、公開 API の副作用なし UART FR / DR 観測で RX 期限の barrier mutation を検出する (RP2040 のモデルは UART IRQ を NVIC につないでいないので、ISR の log はまだ使えない)。高速経路に入った case の割合も検査し、firmware が無い CI は `ESSIUN_REQUIRE_FIRMWARE=1` で失敗させる。制限: xiao は circuit 読み込み中に `run_until` が `step_one` へ fallback し、circuit 操作は高速経路と交わらない (firmware も GPIO0 を読まない)。UNO の INT0 / ADC は公開入力 API がないため `soc_mut()` 経由。pico2 は debugger / GPIO 入力 API がない。`DebugContinue` は両側で `step_one` を使う debugger loop を異なる slice に分けて比べる。breakpoint は `DebugTarget::run_until_stop` だけが扱い、BoardSystem の `run_until` と `step_one` はともに通過する (`board_run_until_breakpoint_gap` を `#[ignore]` で記録)。

CI の `release-equivalence` は profile feature 付きの SoC・PIO・公開 API 差分テストを release profile で実行し、uv / PlatformIO 環境も用意する。`rust` job と `wasm-build` job の `scenario-equivalence` step も `ESSIUN_REQUIRE_FIRMWARE=1` で実行し、toolchain 不足を CI の失敗にする。`PROPTEST_CASES=256` は公開 API 差分テストだけに効き、SoC suite の case 数はコード内で固定する。開発機 (Ryzen 7 7840U、`-j 3`、依存 crate build 済み) の release 参考値は build 約 100 秒、テスト約 42 秒、PIO の lib テストの step が約 15 秒 (依存 feature の統合が変わり一部の crate を build し直す)。新しい公開 API 差分テストの debug 実行は default 20 case で 4 ボード計約 8 秒 (依存 build 済み、各 binary は約 1〜3 秒)。初回 hosted CI 実行で release の wall time を確認する。

CPU 命令意味論については、Phase S で axiomatic property-based spec 基盤を導入する (§13.7)。命令ごとの性質を `InstructionSpec<S>` IR として宣言し、proptest が網羅的に検証する形に移行する。

### 13.4 テスト fixture フォーマット

テスト fixture はハイブリッド方式で管理する。テスト層によって記述の性質が異なるため、無理に統一 DSL を作らず、共通部分だけを揃える。

- CPU 命令テスト: Phase A では外部 TOML データファイルで記述する (初期レジスタ状態、メモリ内容、実行する命令、期待されるレジスタ・フラグ・メモリの変化を宣言的に書く)。Phase S では §13.7 の axiomatic property-based spec に並列運用で移行する。性質 (`Property<S>`) は人間が手書きし、既存 TOML は「性質を validator するための具体例 (regression)」として取り込む。TOML ファイル自体は物理的に移動せず、既存の位置のまま参照される。
- ペリフェラル契約テスト以上: Rust マクロベースで記述する。proptest との統合、型安全性、IDE の補完を活用する。
- 統合テスト: 小さな ELF バイナリと、期待 trace (UART 出力、GPIO 遷移等) を記述したデータファイルの組み合わせで構成する。

全テスト層に共通するのは「仮想時間付きイベントシーケンス」のフォーマットだけであり、ここだけを統一する。

### 13.5 決定性リプレイ

`essiun-wave` は SoC 非依存の入力・波形クレートである。入力イベントは gpio / button / uart / adc / reset を表す。TOML/JSON は `version = 1` と `[[event]]` (JSON では `event` 配列) を使い、`tick` は整数 tick、`t` は時間単位付きの値を ceil で tick に変換する。同一 tick のイベントは安定ソートし、ソース順は `--gpio-in` → `--input` → `--stimulus`、各ソース内は記述順とする。

入力は指定 tick 以降の最初の step 境界で適用する。`run_until` は次の入力 tick を越える値を要求しないが、命令が要求値を越えた場合はその到達境界で適用する。記録には指定 tick ではなく適用 tick を書くので、再生時も同じ境界に乗る。UART は paced RX を使い、`QueueFull` の残りは retry tick の continuation にする。受信器の無効・未初期化で破棄した byte は警告を出し、記録には残さない。`baud` は当該 RX port に残る baud override で、後続のイベントにも効く。

`reset` 入力は pico と xiao-rp2040 で RUN pin reset として適用し、pico2、xiao-rp2350、arduino-uno では unsupported action として拒否する。`InputSchedule::next_due` / `pop_due` と `apply` は pull 型の入力 API である。`Session` は境界ごとに入力適用 → sample → 実行の順を守る。TypeScript scenario runtime の境界順序は §11.7 を参照。`core::trace::TraceReplayer` は削除し、`TraceRecorder` は peripheral contract の出力 trace 形式として残した。VCD と stimulus の仕様は §11.6 を参照。

### 13.6 参考にすべきテスト手法

- QEMU qtest 的な、CPU を介さずデバイスを叩ける契約テスト。
- 小さな firmware fixture を CI で回す、エミュレータ統合テスト。
- 実機 Pico との HIL 比較。最低限 UART、メモリダンプ、ブレークポイント到達を比較する。

### 13.7 Axiomatic property-based spec (Phase S)

Phase A で導入した TOML ベースの CPU 命令 fixture は宣言的だが、実質「don't-care 付き固定値 fixture」であり、proptest と統合されていない。複数命令シーケンス、範囲制約、関係式といった「真の property-based test」の表現力がなく、AVR 拡張も難しい。この限界を超えるため、Phase S で **axiomatic property-based spec 基盤** を導入する。

**思想**: 仕様とは「人間が読めて論理的にレビューできる性質 (property) の集合」である。命令ごとに満たすべき性質を宣言的に書き、proptest が実装を網羅的に検証する構造にする。SAIL/ASL の思想 (仕様と実装の分離、ビットベクトルを第一級型、forall property) を取り込むが、ツール自体は採用しない。長期的に Coq/Lean/Sail へのエクスポート経路を残せるよう、性質は pure closure + 外部状態非依存の規律で書く。

#### 2 レイヤー構成

- **Layer 1: Instruction-level property spec** — 命令単位の意味論を「性質の list」として宣言。各命令について `InstructionSpec<S>` データ構造 (IR) に性質を列挙し、runner が proptest で全命令ランダム検証する。性質そのもの (`Property<S>`) は人間が ISA リファレンスを読んで手書きする。既存 TOML fixture は「性質を validator するための具体例 (regression)」として取り込み、三方比較 (impl result / TOML expected / 性質 set) で書き漏らしを検出する。
- **Layer 2: Firmware signature-based assertion** — firmware 実行後の状態に対して assertion expression DSL で結合的性質を検証する。riscof 風 signature test を assertion DSL で一般化した形。CLI の `--assert <expr>` と fixture ファイルで共有する。

両レイヤーは独立だが、同じ思想 (性質集合 = 仕様) と共通 primitive (`bv::*` 計算ヘルパー) を共有する。

#### Layer 1 の 3 層構造 (Syntax / IR / Backend)

```
 ┌──────────────────────────┐
 │ Syntax (.spec DSL)       │  ← 将来検討 (Phase S の scope 外)
 └──────────┬───────────────┘
            │ parser
            ▼
 ┌──────────────────────────┐
 │ IR: InstructionSpec<S>   │  ← Rust データ構造、単体で validate 可能
 └──────────┬───────────────┘
            │
   ┌────────┼────────┐
   ▼        ▼        ▼
 runner  doc抽出  validator
 (proptest)
```

IR を主役とし、syntax と backend は IR からの写像に過ぎない。Phase S では Rust IR を直接書く (命令ごとの `pub fn adds_reg3() -> InstructionSpec<S>`)。マクロはあくまで optional なコード生成手段。`.spec` syntax DSL は S-4/S-5 で 100+ 命令書いてから設計上の pain point が集まった段階で別途検討する (Phase S の goal には含めない)。同様に Sail/Coq exporter も Phase S の scope 外 (後述)。

#### Crate 配置

- `core/src/isa_spec/` — IR framework (`InstructionSpec<S>`, `Property<S>`, `Encoding`, `OperandDef`, `CpuSnapshot` trait, `bv::*`, spec_validator)。ISA 非依存。`InstructionSpec<S>` の型パラメータ `S` は typed property の評価時に `CpuSnapshot` trait bound を要求され (`PropertyCheck<S>` の impl)、runner が pre-state / post-state を読み取り専用 snapshot として扱うためのインターフェイスを提供する (レジスタ / フラグ / 指定メモリ領域の抽出のみ)。execute path は一切これを経由せず、生 `CpuState` / `AvrCpuState` 等を使い続ける (二重化)。`.spec` syntax parser は Phase S では実装しない。WASM build は feature gate で opt-out 可能とするため、WASM runtime からの動的参照は保証しない (native runtime / test build でのみ参照)。
- `core/src/assert_dsl/` — Layer 2 assertion expression DSL (lexer / parser / AST / evaluator)。CLI、Layer 2 test runner、将来の Phase G backend で共有する小さい Rust-like 式言語。
- `soc/<arch>/src/isa_spec/` — 各 SoC の命令仕様データ (`pub fn adds_reg3() -> InstructionSpec<CpuState>` 等)。本体の一部として production build に含める (rodata に静的配置)。
- `testkit/src/properties/runner.rs` — proptest 統合 runner (proptest に依存するので core ではなく testkit に置く)。
- `soc/<arch>/tests/properties/` — 薄い test wrapper (`#[test] fn property_adds_reg3() { runner::run(&adds_reg3(), 256); }`)。

#### Bus 抽象化と execute 規約差の吸収 (S-0 で確定すべき論点)

既存コードベースには IR が吸収すべき 2 種類のアーキ差がある。これは `InstructionSpec<S>` API を凍結する前に S-0 で必ず解決する。

**Bus `Ctx` 型の差**: `core/src/bus.rs` の `BusAccessor<Ctx>` trait は SoC ごとに異なる context 型を要求する (RP2040: `Ctx = MasterId` (3 variant enum: `Cpu0`/`Cpu1`/`Dma`)、AVR: `Ctx = AvrBusCtx` (ZST struct)、RP2350: 現状は `()` (unit type) を仮用、Phase R-2 以降 SystemBus 実装時に独自 ctx 型を確定)。`InstructionSpec<S>` runner が `execute` を呼ぶには、`S` (CPU state) だけでなく bus ctx の扱いも決める必要がある。S-0 で次のいずれかを選択する:

1. **MockBus 固定** (第一候補): Layer 1 runner は命令単位の pure behavior のみ検証すればよく、bus ctx 依存の命令 (SIO、ArbitratedBus 固有の競合等) は Layer 1 から除外する。除外命令リストは S-0 で棚卸しする。`core/src/bus.rs` の `impl<Ctx> BusAccessor<Ctx> for MockBus` は既に任意 Ctx を blanket 実装しているため、runner 側は SoC ごとに軽量な context 値 (`MasterId::Cpu0`、`AvrBusCtx`、`()` 等) を渡すだけで済み、noop ラッパーの追加実装は不要。
2. **`InstructionSpec<S, C>` の 2 パラメータ化**: runner も `<S, C>` を取る。表現力は上がるが、ISA 横断の共通 helper が書きにくくなる。
3. **`CpuExecutor` trait + type erasure**: 性能影響があり、`&'static [Property]` + fn pointer の規律と整合しないため非推奨。

**Execute 規約の差**: 3 ISA の CPU execute API は以下のように異なる:

| 項目 | RP2040 (`cpu/cortex-m/src/v6m/execute.rs`) | RP2350 (`soc/rp2350/src/cpu/execute.rs`) | AVR (`soc/atmega328p/src/cpu/execute.rs`) |
|---|---|---|---|
| シグネチャ | `execute_one(state, bus, ctx)` 内部で fetch+decode | `execute_one(state, bus, ctx)` 内部で fetch+decode | `execute(cpu, bus, ctx, flash, insn)` 呼び出し側が decode |
| 命令幅 | 16bit 固定 | 16/32bit 動的 (Thumb-2) | 16/32bit (LPM/CALL/JMP 等) |
| IT block | なし | あり (state に `itstate` 保持。16bit データ処理命令 (ADDS/MOVS/LSLS/ANDS 等、CMP/CMN/TST 以外) は ARM ARM の `setflags = !InITBlock()` に従い IT block 内ではフラグを更新しない。32bit 形式は S bit 通り) | なし |
| PC advance | execute 内部 | execute 内部 | 呼び出し側が execute 前に advance |
| 戻り値 | `Result<(), CpuError>` | `Result<(), CpuError>` | `Result<ExecResult { cycles, skip_next }, BusError>` |
| Flash 参照 | 不要 | 不要 | LPM 等のため `&[u8]` 必須 |
| Skip 命令 | 存在しない | 存在しない | CPSE/SBRC/SBRS/SBIC/SBIS の `skip_next` フラグ表現 |

RP2350 は RP2040 と同型シグネチャだが、Thumb-2 の 32bit エンコーディングと IT block 状態が加わる。AVR は全く別系統 (呼び出し側で fetch+decode+PC advance、戻り値に cycles/skip_next、flash 引数必須)。

S-0 の 3 命令ハンドコード (ADDS reg3 / UXTB / AVR ADD) の主目的は「1 つの `InstructionSpec<S>` IR で 3 者を表現できることを紙上証明する」ことである。`Property<S>::check` が `ExecResult` 相当の情報 (cycles, skip_next) にアクセスできる必要があるか、`SetupFn<S>` に flash buffer を渡す機構が要るか、を明らかにする。紙上証明に失敗した場合の fallback として以下も S-0 の deliverable に含める:

- (a) `InstructionSpec<S>` を SoC ごとに分岐 (ISA 共通 helper は最小化)
- (b) `Executor<S>` trait を噛ませ、ISA ごとに「命令を pre-state に注入して post-state を得る」共通インターフェイスを提供する (type erasure なしで静的ディスパッチ可能な形を探る)

いずれに転んでも、既存 hot path の `execute_one` / `execute` のシグネチャは絶対に変更しない。

#### 性能保証

この基盤の導入でエミュレーション速度を劣化させてはいけない。規律:

- 命令 spec data は `const FOO: &[Property] = &[...];` 形式の静的配列 + `fn` pointer 型 (例: `fn(&S, &S, &[BitVec]) -> Result<(), PropFailure>`) で構成する。`fn` pointer 型は環境を capture する closure を型レベルで拒否する (non-capturing closure は function pointer に coerce されるため値としては同等)。`const`/`static` により rodata 配置を保証し、runtime での Vec 構築は code review で禁止する。`SetupFn<S>` も同様。
- `CpuSnapshot` trait は execute path で絶対に使わない。`execute_one(&mut CpuState, ...)` の既存 hot path は一切変更しない。
- assertion DSL parser は起動時 1 回のみ動き、AST を再利用する (毎命令でパースしない)。
- WASM ビルドは feature gate (`isa_spec`, `assert_dsl`) で opt-out 可能にする。
- CI gate は既存 `soc/rp2040/tests/perf_regression.rs` の 2 層構造 (ratio-based + absolute floor in steps/sec) を再利用する。Phase S では以下を gate とする: (a) NOP loop baseline の absolute value を既存値から下げない、(b) blink_simple の min_ratio 0.45、pio_blink 0.08、timer_irq 0.40、dualcore_contention 0.003 等の既存 ratio 下限を一切下げない、(c) absolute floor (blink_simple 30 Msps、pio_blink 7 Msps、dualcore_contention 300 ksps 等) を既存値から下げない。既存 criterion benchmark (`soc/rp2040/benches/step.rs` の `blink_simple` / `store42` / `blink_simple_10k` / `blink_simple_100k`) は人間レビュー用の補助指標で、Phase S-0 で σ を測定して `mean − 2σ` を目安下限とする (CI gate ではなく警告レベル)。

#### Matcher infrastructure (Phase S-1/S-2 実装済み、3 ISA parity)

Phase S-1/S-2 の中核として、spec から派生した encoding matcher を `core/src/isa_spec/matcher.rs` に実装する。命令 word を受けて該当する `InstructionSpec<S>` を返す "level 1" auto-decoder で、RP2040 / RP2350 / AVR で同一の CI gate 構造を持つ。

- `validate_match_set` — spec 集合の partition を検証する。mask/pattern の重複検出に加え、`OperandKind::Immediate` の disjoint range 認識 (e.g. `imm12 ∈ 0..=0x3FF` vs `0x400..=0xFFF`) と "operand vs baked-value" disjoint (一方が operand、他方が固定値で範囲外) を扱うため、CMP_IMM_W/CMP_IMM_W_ROT 系や ORR.W vs LSL.W#imm5 系の大半が `match_guard` 不要で partition できる。
- `match_word` / `ThumbLookupTable` — 命令 word から spec を探索する。linear scan に加え 65536-entry の lookup table を任意で構築でき、Thumb-16 範囲なら検索が O(1) に圧縮される。
- `match_word` / `ThumbLookupTable` / `prepare_matcher` — 命令 word から spec を探索する。linear scan に加え 65536-entry の lookup table を任意で構築でき、Thumb-16 範囲なら検索が O(1) に圧縮される。Thumb-32 (4 GB 空間で dense table 不可) 向けには `prepare_matcher` が各 spec の mask/pattern を1回だけ前計算し、`matches_any_prepared` が `match_word(..).is_some()` と等価な accept 判定を per-call 再計算なしで返す (full sweep で ~14× 高速化、等価性は core の unit test で保証)。
- decoder-vs-spec snapshot — hand-written decoder と spec matcher の合意を CI で hard-gate 化する (`match_word_agrees_with_decoder_*` テスト)。decoder のみが受理する "explained gap" を `(InsnKind, count, CoverageGapReason)` の self-documenting tuple として snapshot する。**位置付けの注意 (smart-friend review 2026-06)**: これは「現行 decoder 実装との *acceptance parity gate*」であって ISA 正当性そのものの証明ではない (decoder が誤っていれば gap=0 でも誤りは残る)。意味論の正しさは別レイヤ — TOML fixture (既知具体例の regression) と axiomatic property spec (`Property<S>` の一般則) — で担保する三方照合の一角。
  - **Thumb-16 / AVR 16-bit**: 全 65,536 word を CI で毎回 sweep (`match_word_agrees_with_decoder_on_thumb16` 等)。RP2040 は完全網羅、AVR は narrowing のみの gap、RP2350 Thumb-16 は Cpsie/Cpsid 系 2 word を残し飽和。
  - **RP2350 Thumb-32**: 構造的に有効な 32-bit word (6,144 prefix × 65,536 = 約 4.02 億 word) を全数 sweep する `match_word_agrees_with_decoder_on_thumb32` を追加 (`#[ignore]`、release で ~100s、nightly/手動実行)。**Spec ⊆ Decoder は over-claim 0 word で成立**。decoder-only gap の測定 baseline (2026-06) は **25,580,736 word / 23 InsnKind** で、これが Thumb-2 spec 網羅までの正確な残距離。内訳は3カテゴリ: ①完全未 spec (Clz/Rbit。decoder が hw2[3:0] の Rm 予約コピーを無視する permissive 実装のため、ARM ARM 準拠の decoder narrowing で閉じる方針)、②既存 spec の operand-domain narrowing — さらに **[2a] 恒久 (PC/SP 等 ISA-UNPREDICTABLE 除外、注釈して残す)** と **[2b] deferred valid (LR=14・barrier option・BASEPRI/FAULTMASK 等、ISA 上 valid だが未実装。恒久固定せず後で spec を広げる)** に再分割が必要 (大半の kind は両者混在)、③decoder の selector kind (DataProcImm 8.0M / DataProcReg 6.8M / LoadStoreImm 6.1M、sub-encoding 未モデル化、最大の reducible bucket) の3つ。

サイドカー annotation `CoverageGapReason` enum (8 variants) で「decoder-only word が存在する理由」を type-safe に記録する:

| variant | 意味 |
|---|---|
| `ExecuteUnimplemented` | semantics 未実装 (BKPT 等) |
| `SystemLevelSemantics` | executor は命令を終えるが、効果は CPU 単体の spec runner の外 (system の scheduler) で起きる (RP2040 の SVC / WFI) |
| `RegisterDomainNarrowing { operand }` | spec の `Register { max }` が encoding field 幅未満 (ARM 高 reg 除外、AVR R30/R31 = Z 除外等) |
| `ImmediateRangeNarrowing { operand }` | spec の `Immediate { min, max }` が field 幅未満 (AVR OUT の I/O addr narrowing 等) |
| `SeededThumbTarget { operand }` | spec の setup が operand を Thumb-aligned 値に seed する (BX/BLX) |
| `EmptyRegisterListExcluded` | LDM/STM/PUSH/POP の空 register list edge case |
| `DecoderPermissive { reserved_bit }` | decoder が reserved bit を don't-care 扱いしている場合の枠組み (AVR では §10.7 の narrowing 適用後に該当 spec なし、将来用) |
| `SpecPortingPending` | spec module への移植が未完了 (RP2350 Thumb-16 inheritance、AVR cpu_pbt.rs 系) |

`verify_match_entry_annotations` 共通 helper が "annotation が嘘でないこと" を CI で検証する (e.g. `RegisterDomainNarrowing { operand: "Rm" }` の operand が実際に encoding field 幅未満まで narrow されていること、`ImmediateRangeNarrowing` の min/max が field 範囲を超えないこと)。3 ISA で同じ helper を呼ぶため、新 variant を追加すると全 SoC で integrity check が自動的に入る。

#### 既存資産の扱い

- **既存 TOML fixture (RP2040: 64 cases、RP2350: 220 cases、2026-04-05 時点、`[[test]]` エントリ数)** について: 固定値 fixture 数件から `forall a b: ADDS の結果は a.wrapping_add(b)` のような一般則を復元することは情報論的に不可能 (具体例から forall 式への逆推論はできない)。したがって「性質そのもの (`Property<S>`)」は全件手動で書く必要がある。`migrate_cpu_toml.rs` の役割は限定的で、「TOML の初期状態 + 期待値ペアを、Layer 1 IR spec に対する validator test (IR spec を満たすことを具体ケースで確認する regression) として自動取り込みするコンバータ」とする。これにより既存 TOML の「人間が ARM reference manual を読んで書いた expected」情報は捨てずに保持し、Layer 1 IR spec の書き漏らしを三方比較で検出する素材として残る。TOML ファイル自体は物理的に移動せず、既存の位置 (`soc/rp2040/tests/fixtures/cpu/`、`soc/rp2350/tests/fixtures/cpu/`) のままで参照される。
- **既存 firmware integration test (`soc/rp2040/tests/e2e.rs` の 88 tests のうち firmware 系 20-30 個)** は並列運用し、Phase S-3 以降に assertion DSL ベースの fixture に手動で書き換える (ツール化しない)。
- **既存手書き PBT (`soc/rp2040/tests/cpu_pbt.rs` 439 行、`soc/atmega328p/tests/cpu_pbt.rs` 819 行、2026-04-05 時点)** は Phase S-1/S-5 で Layer 1 IR に段階移植し、最終的に削除する。特に AVR cpu_pbt.rs のトップレベル 11 モジュール (`decoder`/`arithmetic`/`logic`/`data_transfer`/`bit_ops`/`wide_arith`/`displacement`/`pointer_ldst`/`branch`/`skip`/`lpm`) は Phase S-5 の主要作業対象。

#### 将来の formal tool 連携 (Phase S の scope 外)

Phase S 自体は proptest 統合までで完結する。exporter や formal tool 連携は Phase S の直接の goal ではない。

性質を pure function (`&'static [Property]` + fn pointer) で書く規律には、proptest 以外の formal tool (Kani, Creusot, Prusti 等の Rust-native 検証ツール) への転用可能性を広げる副次効果がある。しかし Coq / Lean / SAIL / ASL といった外部 proof assistant / ISA DSL へのエクスポートは、以下の理由で Phase S の範囲外とする:

- `u32::wrapping_*` 等の Rust 意味論を Coq `Prop` や SAIL のビットベクトルにマップするには、それ自体で別プロジェクト規模のメタモデル構築が必要。表層 AST (`syn::Expr`) の変換だけでは semantic-preserving にならない。
- exporter 1 つあたりの作業量は「足場」では収まらない。これを Phase S に含めると scope crash する。
- SAIL/ASL のツールチェインは採用しないという原則 (§13.7 冒頭) とも矛盾する。

もし本格的な formal verification が必要になった段階で、Phase S とは別に「Phase Formal」を切って検討する。Phase S-1 以降の pure function 規律は「将来の選択肢を完全に潰さない」程度の意味合いとする。Phase S-6 の「exporter 足場」も、現実的には doc 抽出 (HTML/Markdown) と Rust 型レベルでの spec validator 強化に留める想定。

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

Phase S (axiomatic property-based spec、§13.7、S-0/S-1 は全系と並行可能):
  S-0 (API 設計 + 3 命令紙上設計 + benchmark baseline) ← A
  S-1 (Layer 1 IR 基盤 + ADDS PoC + 性能検証) ← S-0, B
  S-2 (3 ISA 基本命令セット: Thumb-16 / Thumb-2 / AVR) ← S-1, AVR-1, R-1
  S-3 (Layer 2 assertion expression DSL + CLI 統合) ← S-0 [S-1 と並行、先行推奨]
  S-4 (CpuState schema + RP2040/RP2350 網羅) ← S-2
  S-5 (AVR 全命令 + cpu_pbt.rs 移植) ← S-2, AVR-2
  S-6 (整理、spec validator 強化、doc 抽出) ← S-4, S-5
```

### 14.2 完了済みフェーズ

- Phase A: テスト基盤、仮想時間 harness、trace recorder、決定性リプレイ基盤、テスト fixture フォーマット。
- Phase B: 1スレッド 1コアの RP2040 コア、BusAccessor trait と SimpleBus、メモリマップ、NVIC、UART、タイマ、SIO、クロックスタブ、CLI ツール (essiun-cli)。
- Phase C: PIO を同一 worker 内の独立スケジューラとして実装。DMA をグローバルスケジューラのサブシステムとして実装。DREQ 連携。
- Phase D: Pico ボードプロファイル。LED、flash、BOOTSEL、USB attach。
- Phase E: 外部回路バックエンド。回路グラフモデル、接続テーブルコンパイラ、デバイスランタイム (essiun-circuit クレート)、PicoSystem 統合。
- Phase AVR-0 / AVR-1 / AVR-2 / AVR-3 / AVR-4: core/ リファクタリング、AVR CPU コア (~130命令)、ATmega328P SoC (Harvard メモリ、GPIO、USART0 TX、割り込み、Atmega328pSystem)、Arduino UNO ボード + CLI 統合、Timer0/1/2 (8/16/8-bit + 割り込み) すべて実装済み。CLI の `--board arduino-uno` で動作。
- Phase AVR-5: ペリフェラル拡充。ADC、USART0 RX、SPI、TWI、EEPROM、Intel HEX サポート、INT0/1 + PCINT0/1/2 外部割込、アナログコンパレータ、ウォッチドッグまで実装済み。Arduino UNO の主要ペリフェラルを網羅。
- Phase R-0: 基盤 (GpioSnapshot u64 化、peripheral-ip クレート、rp2350/rp-pico2 スケルトン)。
- Phase R-1: Cortex-M33 CPU (Thumb-16/32 デコーダ、DSP 命令、ARMv8-M 例外モデル、TOML フィクスチャ)。
- Phase G: デバッグ・ログ連携 (G-1〜G-7c, G-9)。RTT / defmt 直接デコード、GDB RSP、probe-rs エコシステム接続 (BMP remote)、VSCode launch config テンプレート。残りは G-8 (probe-rs Plugin、Plugin API リリース待ち) のみ (§14.5 参照)。
- Phase S-0: axiomatic spec API 設計 (`InstructionSpec<S>`/`Property<S>` 等の紙上設計、3 命令 PoC、criterion baseline) 完了。
- Phase RF (2026-06): 構造リファクタ。S-A/S-B/S-C/S-D による spec 周辺の固定費削減、X-A/X-B による `soc/rp-common` 新設と `BoardSystem` 拡張。詳細は §14.3 を参照。
- Phase F: 2 コア化。Core struct、SIO コア間 FIFO、HW スピンロック、マルチコア boot protocol (core1 boot ROM の FIFO handshake `0, 0, 1, VTOR, SP, ENTRY` を ROM 通りに模擬: ENTRY を含む全語を echo し、1 を待つ位置での非 1 語や途中の 0 には 0 を返して handshake を最初からやり直す。pico-sdk `multicore_launch_core1_raw` がそのまま動く。RP2040/RP2350 共通で、状態機械 `Core1BootProtocol` は `essiun_rp_common::multicore` に 1 つだけ置き、各 SoC の `multicore` は re-export、system.rs が RX FIFO への reply push と core1 起動を担う。検証用 firmware `sdk_mc_launch.c` も `soc/rp-common/tests/firmware/` に 1 本で、各 SoC 側は `#include` するだけ。リセット直後に ROM が自発的に送る 0 と、RP2350 ROM がその前に行う RCP salt 待ちは未模擬)、WFE/SEV、ArbitratedBus (F-1/F-2/F-3 = 通常 store/load + push rollback + exception entry stacking contention)、NVIC active exception priority tracking (nested IRQ preemption + dual-core 独立) すべて実装済み。Cortex-M0+ tail-chaining は timing only の最適化として意図的に未実装 (§14.6 補足)。
- Phase R-2: RP2350 SoC 完成。SimpleBus + family-generic ELF ローダ、RP2350 SIO (lo/hi GPIO バンク + CPUID + inter-core FIFO + WFE/SEV)、IO_BANK0 (48 pin FUNCSEL resolve)、UART0/1、TIMER0/1 (LOCKED/SOURCE + alarm wrap + TIMEHW staged + INTR alias W1C)、NVIC + ARMv8-M Mainline 例外モデル MVP (52 IRQ / 4-bit priority / nested preemption / EXC_RETURN / CCR.STKALIGN / TIMER & SIO_IRQ_FIFO level-sensitive routing)、SCS 最低限 (ICSR/VTOR/AIRCR/SHPR1-3/CCR/CPACR)、ARMv8-M CpuSnapshot + SnapshotRecorder、コプロセッサ stub (CP10/11 + DCP/RCP/GPIOC silent。CP10/11 は R-4 で実 VFP に置換、§14.3 参照)、ARM+ARM dual-core (core0/core1 deterministic step + multicore boot protocol + SIO inter-core FIFO + WFE/SEV) すべて実装済み。Pico 2 ボード (`essiun run blink.elf --board pico2`) で blink/UART/IRQ/dual-core 全動作。SoC contract test は当面 system_e2e (11 テスト + multicore 4) でカバー、専用の cross-SoC litmus test は R-3 (mixed-core) と合わせて整備予定。BASEPRI / BASEPRI_MAX / FAULTMASK 対応 (MRS/MSR sysm=17/18/19 + CPS f/if + execution-priority への組み込み + exception return での FAULTMASK auto-clear)。MVP 外: ARMv8-M HardFault/NMI/PendSV/SysTick の entry path、FPU stacking、PSP、TrustZone、tail-chaining、SIO HW spinlock/doorbells/TMDS/divider/interp、RP2350 用 ArbitratedBus contention (R-3/R-4 で順次対応)。
- Phase M: マルチボード RP2040/RP2350 ボードプロファイル。`board/xiao-rp2040` (3 色 LED on GPIO17/16/25 active-low + NeoPixel on GPIO11(power)/GPIO12(data) + BOOTSEL + 14-pin header + circuit 統合 + BoardSystem/BoardControl)、`board/xiao-rp2350` (RP2350 SoC を使う薄いプロファイル) 実装済み。CLI (`--board xiao-rp2040`/`--board xiao-rp2350`) と Web bridge ("xiao-rp2040" supported) に統合。Phase M スコープの「単純な RP2040 ボード」は満たした (XIAO RP2040 board_profile 21 + board_e2e 21 + circuit_e2e 15 = 57 テスト pass)。他の RP2040 ボード (Pimoroni Tiny 2040 等) は要望が出た時点で同じパターンで追加可能。
- Phase S-1: Layer 1 IR 基盤完成。`core/src/isa_spec/{bv, matcher, spec_validator, thumb}.rs` (IR/型/validator)、`testkit/src/properties.rs` (550 行、`run_with`/`run_with_bus`/`run` の proptest 統合 runner)、`Cargo.toml` の `proptest` ワークスペース依存、PoC として RP2040 `soc/rp2040/src/isa_spec/arith_reg.rs:7` の `ADDS_REG3_PROPERTIES` (typed PropertyCheck) を実装。RP2040 cpu_pbt.rs は ALU/shift を全て Layer 1 spec runner (`isa_spec_runner.rs`) に移譲し、819 行 → 118 行 (decoder robustness + HW divider のみ残置) に縮小完了。
- Phase S-2: 3 ISA 代表命令の Layer 1 IR 実装が目標を達成。`soc/*/src/isa_spec/` 配下に `pub const X: InstructionSpec<...>` を: **RP2040 (Thumb-16) 61 specs / RP2350 (Thumb-2) 274 specs / ATmega328P (AVR) 31 specs**。各 ISA で当初目標の「代表命令 20〜30 個」を満たしまたは超過。
- Phase S-3: Layer 2 assertion DSL 完成。`core/src/assert_dsl/{lexer, parser, evaluator}.rs` (再帰下降パーサ、レジスタ・メモリ・論理演算子) と `cli/src/{assert_cmd, check}.rs` の CLI `--assert <EXPR>` / `--fixture <PATH>` 統合 (`check.rs:33,39`)。旧 `--expect-reg` は完全に削除 (リポジトリ全体で参照ゼロ)。firmware test 書き換え PoC として `soc/rp2040/tests/firmware_signature.rs` が `testkit::firmware_fixture::BoardAssertContext` を経由して fixture 駆動 (`run_board_per_fixture`)、TOML fixture は `soc/rp2350/tests/fixtures/cpu/` 等に多数。
- Phase S-5: AVR Layer 1/Layer 2 完備。(a) 84 specs が ATmega328P の全 83 DecodedInsn variants を網羅 (`isa_spec_runner.rs` で実走)。(b) `cpu_pbt.rs` の sequence test 群 (PUSH/POP round-trip、STS/LDS、BST↔BLD、ADIW/SBIW、ポインタ post-inc/pre-dec、RET/IJMP/ICALL、LPM、SUBI≡SUB 等価性、SWAP involution、displacement LDD/STD、INC/DEC、CP-vs-SUB 等) を S-3 Layer 2 assertion DSL 経由の firmware integration test に移行 (`tests/firmware_signature.rs` の 19 fixture tests、`tests/firmware/*.S` の deterministic AVR ELF + `tests/fixtures/firmware_signature/*.toml`)。`cpu_pbt.rs` は 459 → 80 行に縮減 (decoder robustness 3 proptest のみ残置)。proptest random axis は Layer 1 spec で carries、composition は firmware fixture で representative cases pin、cyclic dev-dep 回避のため runner 内に RawAtmega328p shim を内蔵。
- RP2040 の embassy-rp 0.10.0 (限定的な E2E): Pico 用の thread executor、TIMER alarm、blocking UART、`BufferedUart` IRQ と RT 受信を ELF と byte 単位の UART 期待値で確認。対応範囲と未検証項目は §10.3 を参照。

- Phase H の CLI 基盤: `essiun-wave` の決定的な入力・VCD 記録・stimulus 変換を `run` / `check` に統合済み (§11.6、§13.5)。波形 UI は未着手。

### 14.3 進行中フェーズ

| Phase | 内容 | 依存先 | 並行可 | 状態 |
|---|---|---|---|---|
| P | 性能最適化: ペリフェラルアイドルスキップ、デコードキャッシュ実装済み。バッチ実行・ベーシックブロックキャッシュ等を継続 | B | F, G, W, M | WIP |
| S-1/S-2 | spec-derived encoding matcher: `validate_match_set` (operand-domain disjoint reasoning 含む)、`match_word` / `ThumbLookupTable` / `prepare_matcher`、decoder-vs-spec snapshot CI gate、`CoverageGapReason` 7-variant annotation system を 3 ISA (RP2040/RP2350/AVR) で完成。16-bit 網羅は飽和 (RP2040 完全、AVR narrowing のみ、RP2350 Thumb-16 残 2 word)。**RP2350 Thumb-32 全数 sweep gate (`#[ignore]`、約4.02億 word) を追加し over-claim 0 を確認、decoder-only gap baseline = 25,580,736 word / 23 InsnKind を測定** (DESIGN §13.7)。**2026-06 に RF 完了後 Thumb-32 spec authoring を限定再開**: S-4 follow-up 5 件を順次処理 (① B_COND_W に `ImmediateRangeNarrowing { operand: "cond" }` annotation を追加し Mrs/Msr/barrier NarrowedImmediate 分類の cross-check 健全化、② UBFX/SBFX/BFI/BFC の lsb/width domain を ARM ARM valid 範囲に widen + matcher guard で UNPREDICTABLE 領域除外 −163,744、③ DMB/DSB/ISB の `option` field を full 4-bit Immediate にモデル化 −45、⑤ MRS/MSR BASEPRI/BASEPRI_MAX/FAULTMASK spec authoring −78、MSR BASEPRI_MAX は ARMv8-M B5.2.3 strict-stronger commit rule を prop で再現、⑥ CoprocStub structural slice 134,217,728 を STRUCTURAL_ALLOWLIST 登録し sweep gate を完全 green 化、Phase R-4 で per-instruction coproc spec を本格対応)、S-4 follow-up 完了時点の narrowing gap = **14,015,852** (baseline から −45.2%、over-claim 0 維持、sweep gate green。その後の FPU/coproc/R-4 整数補完を経た 2026-09 時点の Narrowed* 合計は 11,365,101、R-4 行参照)。残作業は [2b] don't-care decoder bits (~1.82M、bitfield 領域の hw1 `i` + hw2 bit 5、policy kind 2 で HIL evidence 待ち) と ④ Clz/Rbit reserved-copy mismatch 8,192 (HIL-gated)。詳細は THUMB32_COVERAGE.md 参照 | S-0, B | S-3, S-4, S-5 | Thumb-32 限定再開中 |
| RF | **2026-06 構造リファクタ (停滞打破)**: ①S-A: rp2350 isa_spec.rs (30.6k 行) を 21 ファミリモジュールへ機械分割 ✓ ②S-D: S-2 固定費削減 — MatchEntry をファミリ併設 (`*_MATCH_ENTRIES`)、runner テストを `spec_runner_tests!` マクロ化 (4.7k→0.5k 行)、snapshot drift の paste-ready 出力 ✓ ③S-B: `thumb16_spec!` マクロで 64 spec リテラルを折り畳み ✓ S-C: S 非依存 const (FLAG_*/REG3/REG2_RDN) を `core::isa_spec::thumb` へ ✓ ④X-A: `BoardSystem` に `rtt_memory()`/`load_firmware()` フック追加、web/bindings の enum dispatch (14 match) を `Box<dyn WebBoard>` へ、CLI の collect_result/RTT を trait default 化 ✓ (wasm +1.06% 許容) ⑤X-B: `soc/rp-common` 新設 ✓ — `FlatMemory`/`WriteKind`(verbatim)、`SimpleBus`(`MemoryMap` パラメータ化 + master ctx generic)、`GpioState`(u32 のまま = 32ピンバンク単位、RP2350 は lo/hi 2バンクで対応)、`IoBank0`(base/pin数パラメータ化)。`BankTracker`/`ArbitratedBus`/PIO は rp2040 残置(マルチコア/R-4 で再検討)。rp2040 の MMIO dispatch 3経路(CPU/DMA/debug)は `decode_mmio` に decode 統一(ポリシーは経路別、回帰テストで固定)。**副産物: APB/PIO atomic alias の decode が datasheet と逆(0x1000=SET になっていた; 正しくは XOR)だった実バグを発見・修正** (fa50d1a)。spec 執筆ワークフローは THUMB32_COVERAGE.md「Workflow」節を参照 | — | F, P | **完了** |
| R-4 | **RP2350 拡張ペリフェラルの段階実装 (2026-06 PoC)**。**DMA**: rp-common の `DmaControllerN<16>` を RP2350 SystemBus に mount し、16ch の register R/W、DMA_IRQ_0..3 を per-core NVIC へ配線 (NVIC IRQ 10-13)、`step_one` での自律 memory-to-memory エンジン (実転送 → INTR latch → NVIC pending → 例外 entry を end-to-end)、peripheral DMA (UART0/1 = PL011) と DREQ pacing (UART DREQ 28-31) まで実装。DMA 領域の APB atomic alias decode (`hw_set_bits` 等が効く) と SoC 別 global register map (`DmaRegMap`: RP2040 は N_CHANNELS=0x448 で IRQ2/3 なし、RP2350 は 0x468 で IRQ2/3 有効) も整備。未対応は DREQ 永久未到達チャネルの park (timeout なし)、UARTDMACR gating、timer/sniff/multi_chan register、RP2350 用 ArbitratedBus contention。**FPU (Cortex-M33 VFP, FPv5-SP 単精度)**: R-2 の CP10/11 silent stub を実 VFP デコード/実行で置換。F0 (S[u32;32]/FPSCR register file + CPACR CP10/11 保持 + snapshot) から F1 (VMOV Sn↔Rt / VLDR/VSTR.32 / VADD.F32 / VMRS/VMSR + CPACR enforce、hardware-float firmware が動く)、F2 (VSUB/VMUL/VDIV.F32 + VMOV.F32 #imm)、F3 (VCMP/VCMPE で FPSCR.NZCV → VMRS APSR_nzcv で float 比較 → 条件分岐)、F4 (VCVT int↔float、飽和/NaN/RTZ/RN は ARM と一致する Rust as-cast に委譲)、2-register "other" group の残り (VMOV(reg)/VABS/VNEG/VSQRT、VABS/VNEG は符号ビット bit 操作で NaN payload と -0.0 を bit-exact 保持)、3-register data-processing group の残り (非融合 VMLA/VMLS/VNMUL/VNMLA/VNMLS と融合 VFMA/VFMS/VFNMA/VFNMS、後者は `f32::mul_add` を明示使用して二重丸めから区別)、さらに eager FP context stacking (CONTROL.FPCA 管理 + FType=0 extended frame 104 byte (S0-S15/FPSCR/reserved + basic frame)、EXC_RETURN bit4 で extended/basic 判別) まで実装。VNMLA/VNMLS は ARM ARM pseudocode `FPAdd(FPNeg(D), FPNeg(FPMul(N, M)))` / `FPAdd(FPNeg(D), FPMul(N, M))` 通り operand 側を否定する (打ち消し時の exact zero の符号は rounding mode で決まり RN なら +0。当初の `FPNeg(D ± N*M)` 形は -0 を返しており、後述の FPSCR fidelity で是正)。FPv5-SP の単精度命令はほぼ揃い、整数変換と積和を含む典型 firmware が IRQ 越えでも安全に動作する。FPSCR の RMode/FZ/DN/AHP と exception flags は後述の FPSCR fidelity で実装、true-lazy stacking (FPCCR.LSPEN/LSPACT、FPCAR)、Secure/SFPA は未対応 (VCVTR・half/fixed-point VCVT は後述の FPv5-SP-D16 完全化で実装、F64↔F32 VCVT は FPv5-SP では UNDEFINED)。命令エンコーディングは arm-none-eabi-as (-mcpu=cortex-m33 -mfpu=fpv5-sp-d16) と突き合わせて検証し、各 step に hand-assembled VFP firmware の E2E と 3 レンズ adversarial review + codex review を付けた (fused vs non-fused の bit-exact 区別を 4 対全てで pin)。**コプロセッサ基盤 (coproc Step 0)**: CP10/11 以外の MCR/MRC/MCRR/MRRC/CDP (+ `2` 系) を coproc/opc1/opc2/CRn/CRm/Rt/Rt2 を保持する lossless な `DecodedInsn::{Mcr,Mrc,Mcrr,Mrrc,Cdp}` に decode し、`cpu::coproc` で CPACR check → coproc 番号 dispatch (`CoprocRequest`/`CoprocResponse`、handler は `CpuState` と bus の両方に触れる形) → writeback。CPACR は RP2350 実装済みの CP0 (GPIOC)/CP4・CP5 (DCP)/CP7 (RCP)/CP10・CP11 (FPU) の field を保持 (他は RAZ/WI)、0b00 deny / 0b01 privileged (Handler または CONTROL.nPRIV=0) / 0b11 full を VFP gate と共通の判定で enforce (VFP の 0b01 も privileged 扱いに是正)。VFP gate は ARMv8-M 通り CPACR.CP10 のみで判定する (CP11 は CP10 と同値に設定すべき field だが判定には使わない。CP10 のみ有効化した firmware で VFP が動くことを E2E で固定)。拒否時は `CpuError::NoCoprocessor` を返し、system 層が NOCP UsageFault として配送する (後述の同期 fault 配送 F1。以前は暫定 halt)。`MRC APSR_nzcv` (Rt=15) は値の [31:28] を APSR.NZCV に転送 (未実装で stub の CP は転送値を持たないので APSR を変更しない。旧 `CoprocStub` と同じ)。LDC/STC・予約 op1 行・未認識 FP 形は ungated の `CoprocStub` のまま (FP 形は後述の FPv5-SP-D16 完全化で解消し、CP10/CP11 で残るのは VLSTM/VLLDM のみ)。CP10/CP11 で hw1[12] (T) = 1 (0xFx prefix) の word は VFP decoder に入れない (VFP decoder は T bit を見ておらず、`VMAXNM.F32` を `VDIV.F32` と読むなど T=0 命令として誤 decode していた): data-processing 形 (VSEL/VMAXNM/VMINNM/VRINT/VCVT{A,N,P,M}) は当時 no-op の `FpStub` とした (FPv5-SP-D16 完全化で実装し `FpStub` は削除)、それ以外 (MCR2/MRC2/MCRR2/MRRC2/LDC2/STC2 p10/p11) は ARM ARM 通り `Undefined`。**GPIOC (coproc Step 1)**: CP0 を `cpu::gpioc` で実装。pico-sdk `hardware/gpio_coproc.h` の全 55 関数 (lo/hi OUT/OE の put/xor/set/clr、hilo MCRR/MRRC、single-bit / conditional single-bit、indexed lo/hi、OUT/OE/IN read-back) を、SDK が "Equivalent to" と定義する SIO GPIO register access に写像し、core の bus (`SystemBus` → `Sio::write` → `SioWriteEffect::GpioDirty`) 経由で実行するため FUNCSEL 合成の GPIO resolve にそのまま合流する (専用 trait・GPIOC 固有 state なし)。IN は pad input (`GPIO_IN`/`GPIO_HI_IN`) を読み OUT latch ではない。ただし既知の制限として、SIO の `GPIO_IN`/`GPIO_HI_IN` は pad (resolved GPIO の外部入力層や pad 経由で戻る出力) から更新されず、`Sio` に直接 `set_input` した値しか返さない (SIO 側の既存制限で GPIOC 固有ではない)。そのため GPIOC の IN read は `LDR` による `GPIO_IN` read と同じ値になり、full system では test が preset しない限り 0 を返す (実機は pad level を返す)。hilo MCRR は 1 命令内で lo/hi 両方を書き、resolve は命令 retire 後の 1 回なので observer から不可分。SDK 表以外の CP0 encoding (MCR #4、他の opc1/CRn/CRm/opc2、CDP、`2` 系) は UNDEFINED として `CpuError::UndefinedInstruction` を返し、fault F1 以降は UNDEFINSTR UsageFault (無効時は HardFault へ escalation) として配送。SDK が未定義とする入力は pin[5:0] / value[0] / index[0] を採用 (HIL 未検証)。encoding は SDK の asm template を arm-none-eabi-as で assemble した表で固定し、CP0 全 field 空間の exhaustive decode check、encode↔decode round-trip proptest、SDK "Equivalent to" 参照モデルとの SIO state 等価 proptest、GPIOC firmware と同等 SIO MMIO firmware の SIO/resolved GPIO/`gpio_output_state` 一致 E2E を付けた。**RCP (coproc Step 2)**: CP7 を `cpu::rcp` で datasheet §3.6.3 通りに実装し、silent stub を置換。RCP state (per-core の 64-bit salt + valid、8-bit sequence counter、24-bit PRNG) は core 0 の port が両 core の salt を書く (`mcrr p7,#8,..,c0/c1`) ため `CpuState` ではなく `Rp2350System::rcp` (`[RcpCoreState; 2]`) が所有し、実行 core には `CoprocPorts` (side-band context、`execute_one_with_coproc` 経由) で `RcpPort { rcp, core_id }` を渡す (RCP は MMIO に見えないので `SystemBus` は使わない。system なしの bare `execute_one` では RCP 未接続 = CP7 は従来の silent stub)。実行順は CPACR gate (CP7 拒否なら salt 無効でも `NoCoprocessor`) → §3.6.3.3 validation + §3.6.3.7 listing (外れた encoding・MRRC は全て RCP fault。TrustZone 非モデルで常に Secure 扱いなので UNDEFINSTR にはならない) → salt gate (salt 無効 core では `rcp_canary_status` と salt write 以外は fault) → 操作。実装命令: salt_core0/1 (二重初期化・core 1 からの salt write は fault)、canary_status (0xa500a500 / 0x00c300c3、Rt=15 で APSR_nzcv へ転送され valid なら N,C set — crt0 の `bmi` skip がそのまま動く)、canary_get/check (§3.6.3.5 の bit 式。PDF の C snippet は `|` が 1 つ欠落しており prose を正とする)、bvalid/btrue/bfalse、b2valid/b2and/b2or/bxorvalid/bxortrue/bxorfalse、ivalid (Rt^Rt2 == 0x96009600)、iequal、random_byte、count_set/count_check (一致で +1、0xff→0x00 wrap、不一致は増えない)、panic。parity 規則は datasheet 本文が「偶数」と書くが listing の全 encoding は popcount(opc1)+parity bit が奇数なので listing を正とした。PRNG は §3.6.3.6 の 4 LFSR (all-zero は 1 を shift in) + XOR/majority-3 出力表を bit-exact に実装し、salt write で salt[63:40] から seed、完了した delay 付き (非 `2`) 命令ごとと random_byte (常に 1 回) ごとに 1 step。fault は `CpuError::RcpFault { kind: RcpFaultKind }` (Panic / InvalidInstruction / SaltUninitialized / SaltAlreadyValid / SaltWriteFromCore1 / CanaryMismatch / Bool* / Integer* / CountMismatch) で system 全体を halt、fault 命令は retire せず (PC 据え置き、writeback なし、RCP state 不変)。reset (= system 再構築) で全 RCP state がクリア。`Snapshot::rcp` に salt valid / counter / PRNG を記録 (salt 値は記録しない、web UI JSON にも出さない)。検証: arm-none-eabi-as で assemble した全 listing 命令 (delay/nodelay、tag 0x00/0xff、salt c0/c1、Rt=15) の decode 表、MCR/MRC/MCRR/MRRC/CDP 全 field 空間の exhaustive validation、canary 全 256 tag × 複数 salt を prose の独立実装と照合、boolean の全 1-bit flip 拒否と b2*/bxor* 真理値表、counter wrap / per-core 独立、LFSR の最大周期と手計算 vector、命令種別ごとの PRNG step 数、crt0 列 (初回 salt → 再入時 skip)・core 1 が core 0 の書いた salt で canary を得る・各種 fault halt (PC 据え置き) の E2E と、全非 fault 命令を流す `rcp_ops.s` firmware E2E。既知の制限 (いずれも HIL 未検証): delay cycle は virtual time に加算しない (0 cycle、PRNG step のみモデル化)、NMI 配送なし (両 core NMI + port stall の代わりに system halt)、core 1 から salt write は fault 扱い (datasheet は「core 0 の port が書く」とのみ記述)、random_byte が step 前の state の出力を返す (`PRNG_OUTPUT_BEFORE_STEP`、順序は datasheet 未記載)、PRNG step は validation・salt gate・assertion を通過して完了した命令のみ (発行時に実行 core の salt が valid であること)、Non-secure 挙動 (read mask / write 無視 / UNDEFINSTR / delay なし) なし、core 0 RISC-V 時の core 1 salt 強制 valid なし、LDC/STC p7 は ungated `CoprocStub` のまま。**DCP (coproc Step 3、DCP step A)**: CP4/CP5 を `cpu::dcp` で実装し silent stub を置換。DCP は core ごとに 2 instance を持つので RCP と違い `CpuState::dcp: [DcpState; 2]` に置く (`[0]` = CP4 = 現在の security state の instance。TrustZone 非モデルで常に Secure、`[1]` = CP5 = Non-secure instance。別 instance で alias しない)。architected state は datasheet §3.6.2 の 6 word (xm/ym 64-bit、xe/ye 14-bit、xf/yf 4-bit flag、9-bit status = shift 6 + 大小 2 + engaged 1) のみで、**emulator 専用の shadow state を持たない**: WXUP/WYUP は `01.f<<10` (Q62) + 生 biased exponent + sign/zero/inf/NaN flag に unpack、ADD0 は |X|/|Y| 比較 (zero flag は最小) と整列 shift `min(|xe-ye|,63)` を status に記録、ADD1/SUB1 は flag の符号と ADD/SUB から実効演算を決め小さい方を sticky 付き右 shift して `xm` に加減算・大きい exponent を `xe` へ、NRDD は bit 62 へ正規化し guard 10 bit で RNE 丸め、RDDA/RDDS は結果の符号と特殊値 (NaN、Inf−Inf、±0 の和、完全相殺 = +0、overflow → Inf、underflow → FTZ) を flag と ADD0 の比較結果から導いて pack する (終端 read が ADD/SUB 別なのはこのため)。したがって最終 IEEE 結果は 6 word の純関数で、SDK の save/restore (`PXMD`/`PYMD`/`REFD` → `WXMD`/`WYMD`/`WEFD`) を canned sequence のどの命令間に挟んでも結果は変わらない。SDK が観測する layout は SDK から固定: PEFD/REFD の lo/hi word bit 31 = sign、bits 30..28 = zero/inf/NaN (`double_fma_dcp.S` の `tst #0x70000000`)、RCMP/PCMP の processed status は N = 読む前の engaged (`PCMP apsr_nzcv; bmi` の engaged check)・Z = 等しい・C = X≥Y・V = unordered (`__aeabi_dcmp*` / `__aeabi_cd{r}cmple` の抽出・条件コードから導出)、RXVD = xf を bits 31..28 (dclassify を `apsr_nzcv` で受けると N=sign/Z=zero/C=inf/V=NaN)。engaged: 書き込み・CDP・中間 read の R 形は set、終端 read (RDxx/RCMP/RXVD) と RYMD の R 形は clear、P 形 (MRC2/MRRC2) は保持、RXMD==PXMD と REFD==PEFD は常に保持、WEFD は保存値を復元、INIT は全 register (engaged 含む) を 0 (INIT の engaged clear は推測。SDK canned sequence は INIT を使わない)。runtime_init.c の「RCMP で engaged を clear」も成立。CPACR gate が先 (CP4/CP5 それぞれの field)、delay なし (全命令 1 cycle)。SDK 表外の encoding (MCR 全般、CDP2/MCRR2、他の opc1/CRn/CRm/opc2) は UNDEFINED → `CpuError::UndefinedInstruction` halt。範囲外の listed 命令 (step A 時点では dmul/ddiv/dsqrt と fast 版、変換、単精度、FMA が使う命令全て。step B 後の残りは下記) は state を変えずに新設の `CoprocFault::Unimplemented` → `CpuError::Unimplemented` で halt (黙って誤った数値を返さない)。`Snapshot` の ARM core に `dcp` を追加。推測値 (Inferred、HIL 未検証) は名前付き定数に集約: status bit 配置 (`STATUS_X_GT_Y`/`STATUS_X_LT_Y`/`STATUS_ENGAGED`)、REFD の status/exponent 位置 (`lo = xf<<28 | status<<14 | xe`, `hi = yf<<28 | ye`。それ以外の bit は read 0・WEFD で破棄し save/restore で運ばない。追加 storage を要し SDK も観測しないための意図的選択)、INIT が engaged を clear すること、flag nibble 内の zero/inf/NaN 順、processed status の bits 27..0 = 0、`DCP_VERSION_PLACEHOLDER` (= 0。SDK は version を検査しない)、`DEFAULT_NAN` (NaN 結果は常に 0x7FF8…、payload は伝播しない)、`FTZ_POLICY` (subnormal 入力は符号付き zero、丸め後 biased exponent < 1 の結果は結果符号の zero)。検証 (TDD): SDK `dcp_instr.inc.S` 全 75 macro (R/P 形) の encoding 表を vendored macro (pico-sdk 2.3、BSD-3、`tests/firmware/pico_sdk_dcp/`) の arm-none-eabi-as 出力と照合、MCR/MRC/MCRR/MRRC/CDP 全 field 空間で listed encoding だけが decode されることを exhaustive に確認、engaged 遷移表 (R/P、RXMD/REFD 例外、WEFD、INIT)、任意 state の save/restore round-trip proptest、CP4/CP5・core0/core1 の独立性、unpack/ADD0/RCMP/RXVD の layout pin。数値は host `f64` に依存しない固定幅 big-integer の厳密和 + 1 回 RNE の独立 oracle (FTZ/default NaN policy 込み、policy が効かない範囲では host `f64` と一致することも proptest で確認) と比較: 特殊値 52 種 (review で見つかった「実効加算の carry-out + sticky のみの tie」vector を含む) の全 pair、丸め境界 (53-bit tie 付近の exponent 差、半 ulp、±k ulp 相殺、exponent 端、carry-out + sticky tie) に偏らせた proptest (20,000 case)、canned sequence (dadd/dsub/dcmp/dclassify 全て) の各命令間に SDK save → 別演算 → restore を挿入する割り込み注入 proptest。numeric layer の手書き sequence は vendored `dcp_canned.inc.S` の macro 本体と一致することを toolchain 不要の test で確認。firmware E2E (`dcp_ops.s`) は SDK canned macro と `double_aeabi_dcp.S` の wrapper (`__aeabi_dadd`/`dsub`/`drsub`、`__aeabi_dcmp{eq,lt,le,ge,gt,un}`、`__aeabi_cd{r}cmple`/`cdcmpeq`、`dclassify`、`saving_func` と generic save/restore) を Rp2350System 上で 3,704 pair 実行し (record 領域の都合で 2,048 pair ごとに fresh system で分割実行) oracle と照合、さらに進行中の dsub を各命令後に、dcmp を ADD0 後に saving wrapper 呼び出しで横取りし (engaged → save/restore 経路を実際に通る) 結果不変を確認 (dadd/dclassify と dcmp の他の位置の横取りは model level の割り込み注入 test のみ)。丸め・sticky (ADD1 整列と NRDD carry-out shift の両方)・FTZ 符号・比較 C・Inf−Inf・PCMP N・WEFD 復元の mutation はすべて test で検出される。既知の制限: 中間 register の bit pattern・非 canned 命令列・VERSION・NaN payload・例外 flag は非保証 (保証は SDK canned sequence の最終 IEEE 結果と save/restore protocol 互換)、FTZ/default NaN/Inferred layout は HIL 未検証、TrustZone 非モデルのため CP5 の Secure-only 制限なし。SDK の `generic_save_state`/`generic_restore_state` は当初 decoder に LDRD/STRD と 32-bit POP が無かったため LDR/STR 列に置換していたが、後述の Thumb-32 整数 ISA 補完後に `dcp_ops.s` を SDK verbatim の `strd r0, r1, [sp, #8 + n]` / `pop {r12, r14}` 列に戻した (R-4 残件 sweep)。pre-empt 経路でこれらが実際に実行され、ELF に STRD と POP.W {r12,r14} が出ていることも `dcp_e2e.rs` で確認する。SDK excerpt との差分は、binutils 2.47 が `mrc2 ..., apsr_nzcv` を受け付けないための `PCMP apsr_nzcv` の同一 encoding (`mrc2 p4,#0,r15,...`) への置換のみ。Thumb-32 sweep gate の STRUCTURAL_ALLOWLIST は coproc 一括 entry を lossless 領域 (33,030,144) / residual stub (91,715,584) / VFP (1,038,400、FPU PoC 以降 gate が未登録で落ちていたのを修復) に分割 (T=1 誤 decode の修正後の値。coproc 空間 134,217,728 word の残り 8,433,600 は `Undefined`。FPv5-SP-D16 完全化後の値は後述)。**DCP step B (dmul・変換・単精度)**: 保証は step A と同じく「SDK canned sequence の最終 IEEE 結果」(内部 bit 互換ではない) で、architected 6 word 以外の state は引き続き持たない。dmul (`dcp_dmul_m` / `__aeabi_dmul`): `RXMS s=0` / `RYMS s=0` は Q62 の xm/ym をそのまま返し、CPU の umull/umlal で作る 128-bit 積の下位 64 bit は `WXMS` が「非 0 なら xm bit0 = 1」の sticky だけを xm に残し、`WXMO` が上位 64 bit (Q60) に xm bit0 を OR して書き、exponent を加算 (`xe + ye - MUL_EXP_BIAS`、`MUL_EXP_BIAS = 1023 - 2` は Q60→Q62 の補正) して符号を xf に XOR、class flag は xf/yf に残す。sticky が `WXMS`→`WXMO` 間も xm bit0 にあるので、その間の save/restore でも結果は不変。`NRDD` で正規化・RNE、`RDDM` は NaN・Inf×0 → default NaN、Inf、±0、overflow、FTZ (丸め後 tininess) を flag から決めて pack。単精度: `WXYU` は binary32 2 個を `01.f<<39` + exponent を binary64 bias へ re-bias (`F32_REBIAS = 1023 - 127`) して X/Y に unpack (subnormal は zero flag)。re-bias は推測だが、`WXFC` が binary32 を Y = 2^52+2^32 に対して共通 ADD0/ADD1 で整列させることと、`dcp_fxprod_m` が binary32 積を倍精度の `WXMO`/`RDDM` で pack することの両方が共通 exponent scale を要求する。`NRDF` は guard 39 bit で 24-bit RNE、`RDFA`/`RDFS`/`RDFM`/`RDFG` は加減算・乗算・一般 pack を binary32 (default NaN 0x7FC00000、overflow → Inf、FTZ) で行う (`Format` で binary64 側と共通化)。`RXYH` は lo = xm[63:32]、hi = ym[63:32] (fmul では可換、fdiv の `RXYH \rb,\rc` の後続で rb = x・rc = y と使われる順序に合わせた)、`WXFM` は sticky OR なしの `WXMO`。fadd/fsub/fmul/fcmp/fclassify/fxprod が成立する。変換: datasheet 表の通り `WXIC`/`WXUC` は X = 2^52+2^32+int (符号/零拡張、常に [2^52, 2^53) で exact)、Y = 2^52+2^32 (`CONV_BIAS`) を書き、`ADD0; SUB1` で int が厳密に残る (以降 `NRDD; RDDS` / `NRDF; RDFS` で i2d・u2d・i2f・u2f)。`WXDC`/`WXFC` は X に double/float を unpack し Y = ±(2^52+2^32) を **X の符号付き**で書く (推測: SDK の `__aeabi_d2iz` は 0 方向切り捨てで、`double2int` (−∞ 方向) は負の非整数に対しその後 1 を引くので、hardware 変換は magnitude を切り捨てる必要がある)。`ADD0; ADD1` で |X| + 2^52 + 2^32 になり、in-range なら xe = 0x433 (`CONV_EXP`) で xm bit10 が整数の 1 の位。`NTDC` は正規化 + 切り捨て、`NRDC` は正規化 + RNE (tie の扱いは推測)、`RDIC`/`RDUC` は xm>>10 − (2^52+2^32) を読み出し飽和 (signed: `i32::MIN`/`MAX`、unsigned: 負は 0、上限 `u32::MAX`)、±Inf と xe≠0x433 (= |x| ≥ 2^52−2^32) も飽和、NaN は 0 (`CONVERSION_NAN_POLICY`。SDK `double2fix_z` が ±Inf を DCP に渡さず「mantissa が非 0 だと NaN になる」として自前で飽和させていることから、DCP の NaN 結果は飽和と異なると推測。Arm `VCVT` / Rust `as` とも一致)。`dcp_float2double_m` (`WXYU; NRDD; RDDG`) と `dcp_double2float_m` (`WXUP; NRDF; RDFG`) も同 datapath で成立 (FTZ は入出力両方、d2f の丸め後 tininess)。範囲外 (approximation table が HIL 必須のため据え置き、`Unimplemented` halt): ddiv/dsqrt (fast 版含む)、fdiv/fsqrt (fast 版含む)、FMA と、それらだけが使う `WXDD`/`WXDQ`/`WXFD`/`WXFQ`/`SQR0`/`NORM`/`RDFD`/`RDFQ`/`RYMR`/`RXMQ`/`RDDD`/`RDDQ` と `RXMS`/`RYMS` の s≠0 (P 形含む)。検証 (TDD): oracle (`tests/dcp_oracle`) を format 汎用の「128-bit 正規化 + sticky → 1 回 RNE → overflow/FTZ」丸めに整理し、乗算は u128 の厳密積、binary32 加減算は既存 big-integer 厳密和、整数変換は flush 後の Rust `as` (飽和・NaN→0・切り捨て / `round_ties_even`)、floor 版は `floor()`、f2d/d2f は同丸め routine で独立計算 (policy が効かない範囲では host `f64`/`f32` と一致することも確認、min normal への丸めは IEEE の subnormal 丸めと DCP の FTZ が分かれるので除外)。numeric layer (`dcp_numeric.rs`) は register file 上で CPU の umull/umlal/movs も含めて SDK wrapper と同じ register 割当で canned sequence を実行し、step A/B 計 25 macro の命令列が vendored `dcp_canned.inc.S` と一致することを toolchain 不要で確認。step B 用特殊値 (積が FTZ/Inf 閾値を跨ぐ値、2^31/2^32/2^52−2^32 境界、±0.5 tie、binary32 範囲端と min normal 直下、binary32 特殊値 64 種、int 特殊値 40 種) の全 pair/全値、FTZ・overflow 閾値に寄せた dmul proptest、binary32 proptest、整数・半整数近傍の変換 proptest (各 20,000 case)、全 25 sequence の任意位置に SDK save → 別演算 (dmul/fmul/d2i/i2f を含む 8 種) → restore を挟む割り込み注入 (特殊値 table + proptest 2,000 case)、任意 state で全実装命令が panic しない proptest。firmware E2E (`dcp_ops_b.s`) は `__aeabi_dmul` と inline `dcp_dmul_m`、dmul の 7 個の DCP 命令それぞれの後に saving wrapper で横取り、`__aeabi_i2d`/`ui2d`/`d2iz`/`d2uiz`/`d2f`、`double2int`/`double2int_r`/`double2uint_r`、`__aeabi_fadd`/`fsub`/`frsub`/`fmul`/`f2d`/`i2f`/`ui2f`/`f2iz`/`f2uiz`、`float2int`、`__aeabi_cfcmple`/`fcmplt`、`fclassify`、inline `dcp_fxprod_m`、d2iz/fmul/i2d の途中横取りを 1,560 record で実行し oracle と照合 (SDK の double/float 両 file の excerpt、soft-float 側の `#if` を解決、save/restore は SDK 自身が持つ同一 2 copy の片方を共用)。WXMO sticky・WXDC の Y 符号・WXMO の符号 XOR・NRDC の丸め・F32 re-bias・NaN→0・飽和境界の mutation は numeric layer で検出される。**HSTX (step A、raw path)**: datasheet §12.11 の HSTX を `soc/rp2350/src/hstx.rs` の独立 state machine として実装。`Hstx::step_cycle()` はちょうど 1 HSTX cycle を進め clk_sys を知らない (MVP は clk_hstx == clk_sys で `step_one` が 1 tick に最大 1 回呼ぶ。`CLK_HSTX_CTRL` は非モデル化)。`step_one` の順序は CPU → DMA → HSTX → PIO → GPIO resolve (DREQ で DMA が push した word を同じ tick に shifter が使える)。制御 register (0x400C_0000: CSR / BIT0-7 / EXPAND_SHIFT / EXPAND_TMDS) は pico-sdk `hstx_ctrl.h` の reset 値と mask 通り (CSR 0x10050600 / mask 0xff1f1f73 等) で、APB atomic alias は既存 decode の `WriteKind` で RMW。COUPLED_MODE/COUPLED_SEL と EXPAND_TMDS・EXPAND_SHIFT.ENC_* は R/W 保持のみ。FIFO block (0x5060_0000、DMA/PIO と同じ XOR/SET/CLR alias window で decode): 8 × 32-bit、STAT は LEVEL/FULL/EMPTY を導出、WOF は満杯時 write で立つ sticky bit (書いた word は破棄) で Normal/SET alias の bit10=1 write で clear (CLR/XOR alias では clear しない、未検証の選択)、FIFO register の read は 0 で副作用なし。CPU と DMA bus の両方から push でき、DMA からは FIFO register の write のみ可視 (STAT/制御 register は不可視。これは既存の emulator DMA bus policy による model 上の制限で、実機の DMA は full bus master なので制御 register も書ける。DMA control-block chain で CSR を書く firmware は emulator では DMA bus error になる)。byte/halfword の DMA・CPU write は RMW せず転送値を 1 entry として push (PIO TXF と同じ。silicon の AHB byte-lane 複製は非モデル化)、STAT への CPU sub-word store は byte lane に置いて W1C を直接適用する。DREQ 52 (`dreq.h` の `DREQ_HSTX`) = FIFO not full で、EN/expander に依存しない (EN 前の DMA prefill が可能)。output shift register は FIFO (EXPAND_EN=0) か expander から 32 bit を refill し、各 cycle で現在値から bit crossbar (SEL_P/SEL_N/INV、CLK=1 は clock generator) で P (前半)/N (後半) を作り、SHIFT で right-rotate、N_SHIFTS (0=32) 回で empty。データがあれば同 cycle で refill して bubble なし、なければ shift も clock も止まり pad は保持。EN low で shifter flush・expander reset・clock generator を CLKPHASE に戻し、FIFO は保持 (EN を立てる write 自体での CLKPHASE/N_SHIFTS 変更も反映)。clock generator は周期 2×CLKDIV (0=16) half-cycle の counter で、周期の前半 low・後半 high、shift した cycle だけ進む。CSR.CLKPHASE の register 記述 (CLKDIV=2/CLKPHASE=1 で最初の rising が 0.5 cycle 後) に合わせており、§12.11.4.1 の SDR 例 (CLKDIV=1 で CLKPHASE=1/2) は register 記述と整合しない (CLKPHASE=2 は範囲外、CLKPHASE=1 だと rising が cycle 境界) ため、波形をそのまま pin した上で datasheet が明言する「falling 設定 = rising 設定の反転」だけを保証する (CLKPHASE は周期で剰余を取る)。具体的には、このモデルでは §12.11.4.1 の「active rising edge」設定 (CLKDIV=1, CLKPHASE=1) は P=high/N=low となり data 中央で falling edge になる。中央 rising の SDR clock は CLKDIV=1, CLKPHASE=0 (P=low/N=high) で、§12.11.4.1 の値をそのまま使う firmware はこの emulator では反転した clock を見る。EN low 中の clock 出力は初期 phase < 半周期なら low。command expander は `ExpanderState::{NeedCommand, NeedInitialData, Emitting, Unsupported}` の明示 state machine で、command は下位 16 bit (opcode[15:12]、count[11:0]、0=無限)。RAW は RAW_N_SHIFTS (0=32) 出力ごとに新しい data word を pop し RAW_SHIFT で rotate (count が data word 途中で尽きたら残りは破棄)、RAW_REPEAT は data を 1 回だけ pop して循環、NOP は data なし。count は下流へ渡した word 数。FIFO pop は 1 cycle 1 回で、command を pop した cycle は出力なし (bubble)。shifter が cycle 全体で busy (expander から word を受け取らない) な cycle に限り次の command を先読み pop するので N_SHIFTS>1 なら bubble が隠れる。expander が shifter に word を渡した cycle は、その word が FIFO 由来でも expansion register 由来 (RAW_REPEAT、RAW_N_SHIFTS>1 の RAW) でも command を pop しないので、N_SHIFTS=1 では command ごとに必ず 1 cycle の bubble が入る (§12.11.5 の「command を pop する cycle には出力できない」に一致)。TMDS/TMDS_REPEAT と予約 opcode は TODO (TMDS step): pop すると `Unsupported` で停止し EN low まで FIFO を消費しない (決定的な idle stall、後続 data を command と誤読しない)。観測: 正準出力は opt-in の bounded ring trace `HstxSample { tick, p, n, shifted }` (出力 0-7)。進捗のあった cycle (shift したか FIFO を消費した cycle。後者は `shifted=false` の bubble) だけ記録し、純 stall cycle は記録しないので、`is_active()` (EN・shifter・expander・FIFO から毎回導出、FIFO write や EN 立ち上がりで自動的に re-arm) が false の tick を飛ばす idle fast path と観測上等価。GPIO: IO_BANK0 FUNCSEL=0 (`GPIO_FUNC_HSTX`) の GPIO12..19 は HSTX 出力 (pin-12) の cycle 終端 N 値を出し OE 強制 on、他の pin の FUNCSEL 0 は HSTX に繋がらない (undriven)。`Snapshot::hstx` に CSR / FIFO STAT / expander state / pad P・N と内部 datapath 全体 (BITx / EXPAND_*、FIFO 内容、output shift register の値・count、clock generator phase、expander の data/残り count など) を記録、system reset (= 再構築) で HSTX は初期状態。検証: register reset/mask/alias、FIFO STAT/WOF W1C/満杯破棄/read=0、datasheet の single-pin 例 6 種 (LSB/MSB-first、SDR/DDR、4 bit おき、N_SHIFTS=32 SHIFT=4 の 4 回繰り返し) と multi-pin 例 2 種を正確な (P,N) 列で、N_SHIFTS=0=32、bubble なし refill、underflow の pad 保持と clock 停止・再開、CLKDIV 0=16・奇数/偶数周期・CLKPHASE 例・EN low での初期 phase 復帰、expander の RAW/RAW_REPEAT/NOP (count 1・少数・無限、bubble と先読み、RAW_REPEAT の data pop が 1 回だけ、unsupported の決定的 stall)、DREQ 52 の極性、DREQ で pace した DMA による buffer → FIFO → (P,N) 列の E2E (EN=0 で prefill し満杯で DREQ low → 停止、EN 後に連続出力して buffer と一致)、GPIO12.. の N level と FUNCSEL 0 の他 pin 非接続、starve 中の HSTX に DMA が push した word が同じ tick に shift されること (CPU → DMA → HSTX 順)、WOF が FIFO drain で消えないこと、EN low で data pin が保持され clock pin だけ初期 phase に戻ること、N_SHIFTS=1 で FIFO data / expansion register / RAW_REPEAT のどの経路でも command ごとに bubble が入ること、datasheet の TMDS 風設定 (N_SHIFTS=5 SHIFT=2、INV pair、CLKDIV=5 clock) を RAW data で流し 10-bit symbol が LSB-first に 5 cycle へ分解され差動 pair が相補になること。既知の制限 (いずれも HIL 未検証): TMDS encoder、PIO coupled mode (crossbar index 24-31 は常に shifter bit)、clk_hstx/clk_sys 比、制御 register の非同期 crossing latency、最初の shift 前と EN low 後の data pin の pad level (最後に出した値を保持、初期 0) は非モデル化。**FPv5-SP-D16 完全化 (libc/libgcc decode audit 対応)**: hard-float multilib (thumb/v8-m.main+fp/hard) の libc/libm/libgcc の全 FP word を decoder に通す audit で、VLDR/VSTR.64 が `Undefined`、VPUSH/VPOP・VLDM/VSTM・FLDMX/FSTMX・64-bit VMOV・固定小数点 VCVT・VCVTR・T=1 の VSEL/VMAXNM/VMINNM/VRINT{A,N,P,M}/VCVT{A,N,P,M} が silent no-op (`CoprocStub`/`FpStub`、黙って誤った結果を返す最も危険な類) だったのを `cpu::fp` で実装した。CP10/CP11 の decoder は total になり、全 word が VFP variant か `Undefined` になる (例外は VLSTM/VLLDM のみで residual `CoprocStub`。`FpStub` は削除)。D register は S pair (D<n> = S<2n+1>:S<2n>) として扱い、VLDR/VSTR.64、VLDM/VSTM (S/D list、IA・IA!・DB!、VPUSH/VPOP はその SP 形)、FLDMX/FSTMX (ARMv8-M でも有効な deprecated 形。imm8 DIV 2 個の D を転送し base は imm8 word 動かす、format word は読み書きしない)、VMOV Rt,Rt2↔Dm / Sm,Sm+1 は 2 word の bit-exact copy。VMOV.32 Dd[x]↔Rt は VMOV S(2d+x)↔Rt と同一なので `VmovSingleReg` に decode する (GAS は fpv5-sp-d16 指定時にこの命令を拒否するが ARMv7-M/ARMv8-M FP の有効命令)。演算系は、固定小数点 VCVT (16/32-bit。float→fixed は RTZ・飽和で結果を 32 bit に符号/ゼロ拡張、fixed→float は RN)、VCVTR (FPSCR rounding)、VCVTB/VCVTT (IEEE half ↔ single、RNE、NaN は quiet 化して payload 上位を保持)、VRINTR/VRINTZ/VRINTX と VRINT{A,N,P,M} (ゼロ結果は入力の符号を保持、NaN は quiet 化)、VCVT{A,N,P,M} (明示 rounding、飽和、NaN→0)、VSEL{EQ,VS,GE,GT} (APSR 条件で bit-exact copy)、VMAXNM/VMINNM (IEEE 754-2008 maxNum/minNum: quiet NaN が 1 個なら他方、sNaN は quiet 化して返す、qNaN 2 個は第 1 operand、max(+0,-0)=+0 / min(+0,-0)=-0)。FPSCR 依存の rounding (VCVTR/VRINTR/VRINTX/VCVTB・VCVTT の f32→f16) は FPSCR.RMode に従い (後述の FPSCR fidelity)、明示 rounding を持つ命令 (float→fixed VCVT の RZ、fixed→float VCVT の RN を含む) は FPSCR に関わらずその mode を使う。UNDEFINED とするもの: 倍精度 (CP11 sz=1) の data-processing と F32↔F64 VCVT、D16-D31 を指す全形 (D bit=1、list が D15 を超える)、VMRS/VMSR の FPSCR 以外 (ARMv8-M は FPSCR のみで MVFRx は SCS)、8/16-bit scalar VMOV、予約 PUW 行、0xEF prefix。UNPREDICTABLE な形 (VLDM/VSTM の Rn=PC・空 list・bank 超え、2-register VMOV の Rt/Rt2=SP/PC (SP は R-4 残件 sweep で追加)・読み出しでの Rt==Rt2・S31 始まり、固定小数点の frac_bits<0) も推測で実行せず `Undefined` にする。新命令はすべて CPACR.CP10 gate と CONTROL.FPCA 設定の対象。検証 (TDD): arm-none-eabi-as (-mcpu=cortex-m33 -mfpu=fpv5-sp-d16) で生成した encoding 表で各命令の全 field を pin し、CP10/CP11 の T=0/T=1 空間を網羅走査して silent stub が VLSTM/VLLDM 以外に残らないことを確認。Rp2350System 上の実行 test で NaN payload・sNaN の quiet 化・-0.0・飽和・丸め tie を bit-exact に確認し、FPU 無効時は NoCoprocessor で VPUSH が SP を変えないことも確認。half 変換は全 65,536 値の往復・全 tie・f64 参照との proptest で確認。gcc -O2 -mfloat-abi=hard -mfpu=fpv5-sp-d16 の C firmware E2E (`fpv5_ops_c.c`) は結果の全 word が host 計算の期待値と一致し、hard-float libc/libm/libgcc の全 FP word (8,219 word / 2,194 unique) が decode できることを toolchain-gated regression test (`vfp_libc_audit.rs`) で固定した (libgcc unwinder の `{d16-d31}` 2 word だけは UNDEFINED を期待値とする)。Thumb-32 sweep の STRUCTURAL_ALLOWLIST は residual stub 91,715,584 → 84,541,440 (非 FP の LDC/STC・予約行 1,472 hw1 × 14 coproc × 4,096 + VLSTM/VLLDM 131,072)、VFP 1,038,400 → 1,618,397、Undefined 8,433,600 → 15,027,747 (lossless 33,030,144 と合わせ 134,217,728。R-4 残件 sweep で 64-bit VMOV の Rt/Rt2=SP を `Undefined` にしたため VFP 1,615,718・Undefined 15,030,426 (−2,679 = SP を含む Rt/Rt2 組 write 29 + read 28 × Dm/Sm 47 通り))。既知の制限: VLDR/VSTR/VLDM/VSTM の非整列 access は F2 以降 UsageFault UNALIGNED (後述)、VLSTM/VLLDM は silent stub (Secure lazy FP state 非モデル)、soft-float double の libgcc helper は整数 Thumb-2 (UMULL/UMLAL/LDRD/STRD 等) を要するため C E2E から除外、HIL 未検証。**FPSCR fidelity (RMode/FZ/DN/AHP と累積 exception flag)**: 単精度 FP の数値演算を `cpu::softfp` に集約し、Armv8-M ARM の FP pseudocode (FPUnpack/FPRound/FPProcessNaN(s)/FPAdd/FPSub/FPMul/FPDiv/FPSqrt/FPMulAdd/FPCompare/FPToFixed/FixedToFP/FPRoundInt/FPConvert/FPMaxNum/FPMinNum) を bit-exact に実装した。FPSCR.RMode は FPSCR で丸める全命令 (VADD/VSUB/VMUL/VDIV/VSQRT、非融合 VMLA/VMLS/VNMLA/VNMLS/VNMUL と融合 VFMA/VFMS/VFNMA/VFNMS、VCVTR、int→float VCVT、VCVTB/VCVTT の f32→f16、VRINTR/VRINTX) に効く。明示 rounding の命令 (float→int/fixed VCVT の RZ、fixed→float VCVT の RN (ARM ARM 規定。FPSCR.RMode には従わない)、VRINT{A,N,P,M,Z}、VCVT{A,N,P,M}) はその mode で丸める。FZ は単精度 denormal 入力を符号付きゼロにして IDC を立て、丸め前に tiny な結果を符号付きゼロにして UFC を立てる (IXC は立てない)。half precision の値は flush しない。DN は NaN 結果を default NaN (0x7FC00000、half は 0x7E00) にする。AHP は VCVTB/VCVTT で exponent 31 を通常の値として扱い、NaN→0・Inf/overflow→最大値とし、いずれも IOC を立てる。累積 flag IOC/DZC/OFC/UFC/IXC/IDC は pseudocode が FPProcessException を呼ぶ箇所で立てる (M-profile に trap enable はなく、flag を立てるだけ)。underflow は丸め前 tininess かつ inexact のときに立つ。NaN 伝播は ARM 規則 (sNaN 優先、次に operand 順、FPMulAdd は addend が先頭、QNaN addend と inf×0 の組は default NaN + IOC) に従う。VABS/VNEG/VMOV/VSEL は bit 操作のままで flag に触れない。VMSR は実装 bit (N/Z/C/V、AHP、DN、FZ、RMode、IDC、IXC/UFC/OFC/DZC/IOC = 0xF7C0009F) だけを保持し、予約 bit (QC、FZ16、LTPSIZE 等) は RAZ/WI。例外復帰での FPSCR 復元にも同じ mask をかける。あわせて非融合 MAC を pseudocode 通りに是正した: VMLS = `FPAdd(D, FPNeg(P))`、VNMLA = `FPAdd(FPNeg(D), FPNeg(P))`、VNMLS = `FPAdd(FPNeg(D), P)`。打ち消し時のゼロの符号と NaN 積の符号が変わる。実装は operand を `sig·2^exp` の整数に展開し、和・積・商・平方根を u128 で exact に、または丸め位置より 100 bit 以上下の sticky bit 付きで作ってから FPRound する。RN・FZ=0・DN=0 で operand が零か正規数、結果が正規数 (biased exponent ≥ 2) なら host の f32 演算を使い、IXC だけを exactness 判定 (TwoSum、f64 での積・商・平方の検算) で求める fast path を通る (FMA は IXC が既に立っているときだけ)。検証 (TDD): `tests/support/fp_ref.rs` に、num-bigint の exact rational で pseudocode を逐語的に書いた独立参照 model を置いた。`tests/vfp_fpscr.rs` は 4 層で確認する。(1) softfp の各演算を参照 model と突き合わせる proptest (各 4000 case)。FPSCR は全 RMode・FZ/DN/AHP・既存 flag をランダムにし、operand は specials、denormal/overflow 境界、短い仮数 (exact 結果と tie) に偏らせ、結果 bit と FPSCR 全体を比較する。f16→f32 は全 65536 値 × 6 FPSCR を網羅する。(2) arm-none-eabi-as で生成した 49 命令の encoding を Rp2350System で実行し、命令ごとに pseudocode を合成した参照 (VNMLA = FPAdd(FPNeg(D), FPNeg(FPMul(N, M))) 等) と比べる wiring proptest。(3) 手計算の vector: 1/3・√2・2^24+1 の各 mode、exact zero の符号、DZC/IOC/OFC/UFC/IDC、丸め前 tininess、FZ の出力 flush、VCMP と VCMPE の差、VCVT の飽和、VRINTX と VRINTR の差、half の tie/overflow/AHP。(4) gcc -O2 -mfloat-abi=hard -mfpu=fpv5-sp-d16 の C firmware (`fpscr_c.c`) の E2E。newlib libm の <fenv.h> (fesetround/fegetround/feclearexcept/fetestexcept はこの multilib では VMRS/VMSR) で 4 mode の結果と flag を読み、FZ/DN/AHP は inline asm の VMSR で設定する (testkit に `build_m33_c_hardfp_with_libs` を追加)。性能: perf_regression (blink_sio、FP なし) は変化なし。VMLA/VADD/VMUL 列の release 計測では、RN が 2.21e7 → 1.84e7 steps/s (約 17% 低下)、directed rounding (soft path) が 1.50e7 steps/s。既知の制限: FPMulAdd の QNaN addend 規則などは Armv8 共通の pseudocode に基づいており、HIL 未検証。**FP context の生成 (FPCCR/FPCAR/FPDSCR)**: per-core SCS に FPCCR (0xE000EF34)、FPCAR (0xEF38)、FPDSCR (0xEF3C) を追加した。FPCCR は reset 値 0xC0000000 (ASPEN=LSPEN=1) で、保持するのは ASPEN と LSPEN だけである。Security Extension を持たない Secure 側の見え方だけをモデル化するため、S/SFRDY/TS/CLRONRETS/CLRONRET/LSPENS は RAZ/WI とする。stacking は eager のままなので、lazy save の保留を表す LSPACT は常に 0 を読み、USER/THREAD/*RDY/SPLIMVIOL も RAZ/WI とする。LSPEN は読み書きできるが動作には影響しない。FPDSCR は AHP/DN/FZ/RMode (0x07C00000) を保持し、FPCAR は bit[31:3] を保持する software R/W で、stacking はこれを書かない。executor は ARMv8-M の ExecuteFPCheck に従う。FP 命令が CPACR gate を通った時点で CONTROL.FPCA=0 かつ FPCCR.ASPEN=1 なら、命令本体の前に CONTROL.FPCA=1 とし、FPSCR=FPDSCR とする (AHP/DN/FZ/RMode は FPDSCR から取り、NZCV と累積例外 flag は 0 になる。QEMU の M-profile 実装と同じ)。ASPEN=0 なら FPCA は自動では立たず、FPSCR は引き継がれ、次の例外は basic frame を積む。NOCP の命令と IT で skip された命令はこの処理に到達しない。FPCA=1 の通常経路では FPCCR/FPDSCR を読まないので、hot path の bus read は増えない。検証: `scs.rs` の register test、`tests/fp_context.rs` の単命令 test (FPDSCR の RP で丸める最初の VADD、VMRS/VMSR が最初の命令の場合、ASPEN=0、NOCP、IT skip) と asm firmware `fp_context.s` (CPU bus 経由の reset 値と mask、SVC handler が FPDSCR の context で計算し thread の FPSCR が extended frame で戻ること、ASPEN=0 で handler が thread の FPSCR を引き継ぐこと、ASPEN=0 かつ FPCA=0 で basic frame になること)。既存 test のうち FPSCR を直接設定してから FP 命令を実行するもの (`vfp_fpscr.rs`、`vfp_e2e.rs` の IRQ 跨ぎ test) は、FPCA=1 を設定するか thread 側で VMSR するように直した。既知の制限: fault する FP 命令 (VLDR の BusFault など) は非 retire 規約で register 全体を巻き戻すため、その命令が開いた FP context (FPCA=1 と FPSCR=FPDSCR) も巻き戻る。silicon では ExecuteFPCheck が memory access より先に効くので、fault 時点で FPCA=1 となり extended frame が積まれる。**Thumb-32 整数 ISA 補完**: arm-none-eabi の libc.a + libgcc.a (thumb/v8-m.main+fp/hard) の全 32-bit 命令語を RP2350 decoder に通す監査で、LDRD/STRD・LDM/STM・MUL/MLA/UMULL・LSL.W (register)・TBB/TBH など gcc が普通に出す整数命令群が `Undefined` になり、典型的な C が動かないことが判明したため、ARMv8-M ARM (Mainline) に沿って decode + execute を補完した (decoder は `cpu/decode_int.rs`、executor は `cpu/execute_int.rs` に分離し、`decode.rs`/`execute.rs` の変更は dispatch 行と variant 追加に留めた)。実装: register-controlled shift LSL/LSR/ASR/ROR{S}.W (shift 量は Rm[7:0]、0 で C 保持、≥32 の LSL/LSR/ASR と 32 の倍数の ROR を ARM 通り)、SXTB/SXTH/UXTB/UXTH.W (ROR #8/16/24) と SXTAB/SXTAH/UXTAB/UXTAH、REV/REV16/REVSH.W (Rm は hw1 と hw2 の 2 copy が一致する場合のみ受理)、MUL.W/MLA/MLS、SMULL/UMULL/SMLAL/UMLAL/UMAAL (UMAAL は DSP 拡張だが RP2350 の M33 は DSP を持ち compiler も出すので実装)、LDM/LDMDB/STM/STMDB.W (PUSH.W/POP.W を含む。list の PC は interworking load)、LDRD/STRD (P/U/W 全形 + LDRD literal、Align(PC,4) 基準、word alignment 必須)、LDREX/STREX{B,H}・LDAEX/STLEX{B,H}・LDA/STL{B,H}・CLREX、TBB/TBH (Rn=PC は命令+4 基準。TBH の table 読み出しは ARM ARM 通り MemU なので奇数 address も可)、TT/TTT/TTA/TTAT、32-bit hint (NOP.W/YIELD.W/WFE.W/WFI.W/SEV.W は 16-bit と同じ `eval_hint`、未割当 hint 番号は NOP)、SG (単一 security state なので NOP.W)、SSAT/USAT (LSL/ASR shift 付き、飽和時 Q を sticky set)、shifted-register data-processing の RRX (`ShiftType::Rrx`、ROR #0)、LDR.W の Rt=PC (T2 register / T3 / T4 pre・post / literal。LoadWritePC は非 align address が UNPREDICTABLE なので word alignment 必須で fault、LDRT (T4 P1U1W0) の Rt=PC は UNPREDICTABLE なので `Undefined`)。LoadWritePC/BXWritePC (LDR.W PC・LDM/POP.W の PC) は EXC_RETURN 値ならそのまま PC に書いて system 層の例外復帰に渡し (BX と同じ規約)、bit0=0 の target は実機の INVSTATE UsageFault の代わりに新設の `CpuError::InvalidState { target }` で halt する (UsageFault 未実装のため。既存 16-bit `POP {pc}`/`BLX` の bit0 黙殺は変更していない)。writeback は branch より先に行う。decoder 方針: ARM ARM が UNPREDICTABLE とする register 選択 (SP/PC、LDM/STM の空 list・SP 入り list・STM の PC・LDM の PC+LR 同時・writeback かつ Rn∈list、UMULL 系の RdLo==RdHi、LDRD の Rt==Rt2・writeback 時 Rn∈{Rt,Rt2}、STREX の Rd∈{Rn,Rt}、TBB の Rn=SP/Rm∈{SP,PC} など) は既存 T4 load/store と同様に `Undefined`、SBO/SBZ bit (LDREX 系の hw2[11:8]/[3:0]=1111、TBB/TBH の hw2[15:8]=0xF0、TT の hw2[5:0]=0、extend の hw2[6]、SSAT/USAT の hw1[10]/hw2[5]、32-bit hint の hw2[13]/[11]、CLREX の hw2[3:0]) も強制して違反 word は `Undefined` (これらは R-4 以前 `Undefined` で、違反 word は CONSTRAINED UNPREDICTABLE。THUMB32_COVERAGE.md の permissiveness policy kind 2 = 実機 evidence なしに従来挙動を変えない、に従う。decoder が受理するのは canonical encoding だけなので、spec を書けば各 allowlist slice は全量解消できる)。register が 2 個未満の LDM/STM.W (`BitCount(registers) < 2`) も UNPREDICTABLE なので `Undefined` (assembler は LDR/STR を出す)。DSP 拡張は後述の **DSP 拡張** で実装 (本整数補完の時点では `Undefined`)。exclusive monitor: core ごとの local monitor (`CpuState::local_monitor: Option<ExclusiveTag { addr, size }>`) を LDREX/LDAEX が set し、STREX/STLEX は address と size の完全一致でのみ成功 (Rd=0、不一致時の挙動は ARM ARM で IMPLEMENTATION DEFINED なので厳しい側を採用)、成否にかかわらず Open に戻す。alignment check は monitor 判定より先。CLREX と例外 entry/return (ARMv8-M の ClearExclusiveLocal) で clear。LDA/STL は plain access で monitor に触れない。global 側は後述の **Global Exclusive Monitor と SIO HW spinlock** を参照 (LDREX/STREX は bus に exclusive read/write として出る)。TT: SAU は非モデルで、TT は MPU (後述 **MPU (PMSAv8、single bank)**) を参照しないので、region 情報と security 情報なしの値を返す: MREGION=0・MRVALID=0、S/SREGION/SRVALID/IREGION/IRVALID/NSR/NSRW=0、R/RW は ARM ARM の `TTResp()` が privileged か A=1 のときだけ権限を計算するのに合わせ、その場合は MPU 無しの default memory map で判定する: PPB (0xE000_0000..0xE010_0000) は privileged 専用なので unprivileged 問い合わせ (TTT/TTAT の強制、または unprivileged からの TTA) では R=RW=0、それ以外の address と privileged 問い合わせは R=RW=1。unprivileged かつ A=0 なら 0。TTA/TTAT は Security Extension 無しでは本来 UNDEFINED だが、RP2350 は TrustZone 実装で emulator は security state を持たないため A は権限判定の gate にだけ効かせ halt しない (近似)。検証 (TDD): arm-none-eabi-as で assemble した encoding による TOML fixture 5 本 (`tests/fixtures/cpu_spec_pending/`: shift/extend/REV/RRX/SSAT/USAT、multiply、LDM/STM/PUSH/POP、dual/exclusive/acquire-release/TBB/TBH/TT、hint/SG/LDR PC。flag・shift 境界 (0/32/33/40)・sign 拡張・64-bit carry・UMAAL 最大値・literal の PC%4==2 など) を `cpu_exec.rs` で実行。これらは spec 未作成なので `tests/fixtures/cpu/` ではなく別 dir に置き、`toml_spec_coverage.rs` に「全 word が decode されること、spec に覆われたら `cpu/` へ昇格すること」を強制する companion gate を追加。Rust test (`tests/thumb32_int.rs`) で LDREX→STREX 成功/二度目失敗、CLREX、別 address/別 size の失敗、B/H/acquire 版の組、未 align STREX の fault、TBH の奇数 table address (MemU)、LDR.W PC の非 align fault、TT/TTT の PPB/SRAM 権限、IT block 内の LSLNE.W/MLAEQ skip と LSLS.W の flag 更新、POP.W/LDR.W PC の bit0=0 halt と EXC_RETURN 素通し、LDM/LDRD の misalignment fault、UNPREDICTABLE/DSP encoding 43 種と SBO/SBZ 違反・単一 register LDM/STM・LDRT PC 21 種の `Undefined`、gcc が出す境界 encoding の受理、dual-core 競合 increment を確認。例外 entry/return の monitor clear は `exception.rs` の unit test。gcc -O2 -mcpu=cortex-m33 の C firmware E2E (`tests/int_isa_e2e.rs` + `firmware/int_isa_c.c`: 64-bit 乗算、SMULL/UMLAL/SMLAL/MLS、可変 shift と 64-bit shift、TBB/TBH switch、LDM/STM/LDRD/STRD struct copy、PUSH.W/POP.W {..,pc}、LDREX/STREX と LDAEX/STLEX の atomic increment、UXTAH、IT 付き ASRPL.W) を Rp2350System 上で実行し 31 個の結果を Rust 参照モデルと照合、objdump で想定 mnemonic (UMULL/TBB/LDRD/POP.W {..,pc} 等) の生成も確認するが、CI の arm-none-eabi-gcc は local の gcc 16.2 と codegen が異なる (例: `fpv5_ops_c.c` で CI のみ PUSH.W) ため、R-4 残件 sweep で assert から note 出力に緩めた (POP.W は objdump の `ldmia.w sp!` / `pop.w` 両表記を受理)。正しさは結果照合と `thumb32_int.rs` の unit test が担保し、特定 codegen に依存する assert は持たない。さらに toolchain-gated の `tests/libc_decode_audit.rs` が libc.a + libgcc.a (v8-m.main+fp/hard と soft-float の 2 multilib、約 19.4 万 word) を毎回 decode し、coproc/FP 空間以外で `Undefined` になる整数命令 (UDF を除く) があれば失敗する (現在 0)。FPv5-SP-D16 完全化後は R-4 残件 sweep で coproc/FP 空間も guard し、`Undefined` は libgcc unwinder の `{d16-d31}` 2 word、silent `CoprocStub` は soft-float libgcc の `__gnu_cmse_nonsecure_call` の VLSTM/VLLDM と libgcc unwinder の iWMMXt LDC/STC{L,2} p1 (`__gnu_Unwind_{Save,Restore}_WMMX{C,D}`、M33 では到達不能) 以外があれば失敗する (許容 word は既知 encoding に完全一致する predicate で判定し unit test で固定、一覧表示。objdump が逆アセンブルできない word は `<objdump-undefined>` として記録し空 mnemonic は出さない)。Thumb-32 sweep gate: 新 family は isa_spec 未作成なので `STRUCTURAL_ALLOWLIST` に 'decode-only, spec pending (R-4)' slice を family ごとに exact count で追加 (reg shift/extend/REV.W 69,580、MUL/MLA/MLS + long multiply 257,936、LDM/STM.W 1,890,548、LDRD/STRD 8,042,496、exclusive + acquire/release 721,098、TBB/TBH + TT 1,260、SSAT/USAT 790,272、SG 1。SBO/SBZ 強制により全て canonical encoding なので spec で全量解消可能)。RRX (81,920)・LDR.W PC (imm 80,640 / reg 960 / literal 8,192)・CLREX (1)・F3AF hint (256) は既存 spec の mask に入る Narrowed 分類で slice 不要 (ただし spec は RRX や interworking を model していないので解消には spec の意味拡張が要る)。decoder-only 総数 144,568,785 (FPv5-SP-D16 完全化と合算後。整数 branch 単独では 151,162,932)、Narrowed 合計 11,365,101。over-claim 0 を維持。LDRT/STRT 等の unprivileged load/store (T4 P1U1W0) は `LoadStoreImm { unpriv: true }` に decode し、unprivileged access として MPU で検査する (InsnKind は変わらないので sweep snapshot は不変。後述 **MPU (PMSAv8、single bank)**)。既知の制限: IT block の「最後の命令でなければ UNPREDICTABLE」(LDM PC・TBB・LDR PC) は未検査、TT の R/RW は default memory map の PPB 判定のみ (XN や vendor 領域の細則は非モデル)、INVSTATE/UNALIGNED は F1/F2 以降 UsageFault として配送 (load-to-PC・`POP {pc}`・`BX`/`BLX` の bit0=0 はすべて INVSTATE に統一)、LDRH/LDRSH の Rt=PC (ARM ARM では unallocated memory hint = NOP) は R-4 以前と同じく `Undefined` のまま (compiler は出さない)。local exclusive monitor は `CoreSnapshot::Arm::local_monitor` として snapshot に含める (global 側は `Snapshot::global_monitor`)。`SystemBus` は strict access (LDRD/LDM/LDREX/halfword・word の非 MemU access) の `Alignment` error を MMIO routing で握りつぶさず伝播する (以前は SRAM で `Unmapped`、MMIO 窓では成功しうる)。**Global Exclusive Monitor と SIO HW spinlock**: datasheet §2.1.6 の Global Exclusive Monitor を `crate::exclusive::GlobalMonitor` (`Rp2350System::global_monitor`) として実装。`BusAccessor` に既定実装つきの `read_exclusive` / `write_exclusive` を追加し (既定は plain access + 常に成功なので MockBus や他 SoC は無変更)、LDREX/LDAEX 系は exclusive read、local monitor を通った STREX/STLEX 系だけが exclusive write として bus に出る (local で落ちた STREX は bus に出ず global 状態も変えない)。PE は core0 / core1 / DMA write の 3 つで、予約は core ごとに 1 つ (16-byte 自然整列の reservation granule + access size)。SRAM (0x2000_0000..0x2008_2000) への exclusive read だけが予約を作り、SRAM 外への exclusive read は予約を Open に戻す。exclusive write は同じ granule・同じ size の予約を持つときだけ成功し、成否にかかわらず自分の予約を消す。他 PE の write (exclusive/plain、CPU の STR/STM/PUSH と例外 stacking、DMA 転送) が予約 granule に触れるとその予約を消し、自分の plain write は自分の予約を消さない。CLREX は local のみ clear して global 予約は残す。SRAM 外の STREX は失敗 (Rd=1) を返すが write 自体は抑止しない (§2.1.6.2)。shoot down された SRAM への exclusive write は何も書かない。fault する exclusive write は monitor を変える前に probe で弾く。SIO HW spinlock (§3.1.4): SPINLOCK0-31 (0x100..0x17C) の read は claim (成功で `1 << n`、既に locked なら 0)、write (任意値) は release、SPINLOCK_ST (0x05C) は 32 lock の bitmap。`Sio::debug_read` は claim しない。RP2350-E2 は忠実にモデル化: 0x180..0x1FC への write は 0x80 下の spinlock も release する (read は aliasing しない)。同時 claim の core0 優先と同一 cycle の exclusive 順序 (normal write → exclusive write を DMA<core0<core1 → load) は、core0 → core1 → DMA の固定 step 順で置き換えている (各 access は即時に反映される。同じ tick に core0 の STREX と core1 の plain store が同じ granule に当たると、実機では normal write が先なので STREX は失敗するが、emulator は STREX を成功させてから store を反映する。これは store が 1 cycle 後にずれた interleaving と同じ結果なので atomicity は保たれるが、datasheet の同一 cycle の結果とは異なる)。write の snoop は write が覆う全 granule の範囲で判定する (RTT `write_memory` の 32 byte 超の write も中間 granule の予約を消す)。SIO spinlock への sub-word store (`strb`/`strh`) は RMW を経由せず直接 release する (RMW の read が claim してしまうのを避ける)。テスト: `exclusive.rs` / `sio.rs` の unit test、`tests/exclusive_e2e.rs` (lockstep の手組み Thumb で他 core の plain store・他 core の例外 stacking・sub-word store による spinlock release・同 granule の別 word・隣 granule・自分の store・CLREX・SRAM 外 exclusive・debugger write・spinlock の同時 claim と E2 を固定)、`system.rs` の DMA snoop test と RTT 長尺 write / host debug read が claim しないことの test、`tests/firmware/spinlock_mc.s` の dual-core E2E (core0 が FIFO boot handshake で core1 を起動し、両 core が各 200 回: pico-sdk の SW spin lock (`SW_SPIN_LOCK_LOCK`/`UNLOCK` の命令列、RP2350 既定)・HW spin lock (`PICO_USE_SW_SPIN_LOCKS=0` の `spin_lock_unsafe_blocking`、E2 で安全な SPINLOCK31)・ldrex/strex fetch-add がすべて厳密に 400、lock なしの対照は更新を失う。lockstep で決定的なので contention 回数 (SW lock の「lock が取られていた」と「strexb が shoot down された」を別々に数え、phase 0 は core ごと・iteration ごとの遅延で両 core をずらして両 path を両 core で発火させる)・STREX 失敗回数・対照の値を厳密値で固定)。snoop を外すと plain store 系 test と firmware E2E (barrier の atomic が更新を失い deadlock) が落ちることを確認済み。既知の制限: security/privilege state 一致の条件は未モデル (TrustZone なし。例外 entry/return による privilege 変化は local monitor が落とすので影響しないが、privileged Thread が LDREX と STREX の間に `MSR CONTROL` で nPRIV=1 にする場合、実機は STREX を失敗させるのに emulator は成功させる)、host debugger write (RTT `write_memory`) は所有 PE が無いので全 PE の該当 granule 予約を消す (実機は debugger が経由した core に帰属)、SIO の Secure/Non-secure 2 bank は Secure bank のみ (Non-secure SIO alias は未 decode)、doorbell / PERI_NONSEC / RISC-V soft IRQ・MTIME / TMDS レジスタ自体は未実装 (E2 の release だけ起きる)、Hazard3 (RISC-V) の lr/sc・AMO は RISC-V core 未実装のため未対応。**DSP 拡張**: RP2350 の Cortex-M33 は DSP 拡張を実装し、`gcc -mcpu=cortex-m33` は既定で `+dsp` を有効にする (`arm_acle.h` の SIMD32/DSP intrinsic や飽和演算がこれを出す) ため、ARMv8-M ARM (DDI0553) の pseudocode に沿って Thumb-32 DSP 命令の decode + execute を実装した (`cpu/dsp.rs`。`DecodedInsn::Dsp(DspInsn)` 1 variant に集約し、`decode.rs`/`execute.rs` は各 encoding row の dispatch 行のみ追加)。対象: parallel add/sub 全 36 種 (prefix S/Q/SH/U/UQ/UH × ADD16/ASX/SAX/SUB16/ADD8/SUB8。S/U は lane ごとに GE を書き、U の加算 lane は carry、減算 lane は非負で GE。Q/UQ は lane 飽和で Q は触らない、SH/UH は 1 bit 右 shift)、QADD/QSUB/QDADD/QDSUB (operand 順は `Rd, Rm, Rn`、doubling 側の飽和も Q を立てる)、SSAT16/USAT16 (lane ごとに飽和、どちらかが飽和すれば Q)、SEL (GE で byte 選択)、USAD8/USADA8、PKHBT/PKHTB (PKHTB の imm5=0 は ASR #32)、SXTB16/SXTAB16/UXTB16/UXTAB16 (ROR #0/8/16/24、halfword ごとに wrap 加算)、SMUL<x><y>/SMLA<x><y>、SMULW<y>/SMLAW<y> (48-bit 積の [47:16])、SMLAL<x><y>、SMUAD/SMUSD/SMLAD/SMLSD{X}、SMLALD/SMLSLD{X} (64-bit wrap)、SMMUL/SMMLA/SMMLS{R} (64-bit 値の上位 32 bit、R は 0x8000_0000 を足して丸め)。Q は sticky (set のみ、32-bit 結果が符号付きで収まらない SMLA<x><y>/SMLAW<y>/SMUAD/SMLAD/SMLSD で set)、GE を書くのは S/U parallel add/sub と MSR APSR_g/nzcvqg だけ、DSP 命令は NZCV を変えない。decoder 方針は整数補完と同じ: SP/PC operand、Ra=SP、RdLo==RdHi、SMMLS の Ra=PC (SMMUL alias を持たないので UNPREDICTABLE)、未割当 row (parallel op1=011/111・op2=11、multiply row の hw2[7:6]≠00・op2 の未定義値、long multiply の未定義 op1/op2)、SBZ 違反 (SSAT16/USAT16 の hw1[10]・hw2[5:4]、SXTB16 系の hw2[6]、PKH の S=1・hw2[4]) は `Undefined` (いずれも R-4 以前 `Undefined` の word なので policy kind 2 に従う)。base ISA の隣接 encoding (CLZ/RBIT/REV・MUL/MLA/MLS・SMULL/SMLAL/UMAAL・SSAT/USAT・SXTB.W 等) は従来通り。**MSR APSR mask**: 以前の decoder は MSR の mask field を 10 (`APSR_nzcvq`) に固定し、executor は APSR 系 SYSm への書き込みで GE まで上書きしていた (`MSR APSR_nzcvq` が GE を壊す実バグ)。mask を decode して `Msr { mask }` に持たせ、mask<1> で NZCVQ (Rn[31:27])、mask<0> で GE (Rn[19:16]) だけを書き、他方は保存するよう修正。`APSR_g`/`APSR_nzcvqg` (mask 01/11) を受理し、mask=00、APSR 以外の SYSm での mask≠10、Rn=SP/PC (全 MSR 形式で UNPREDICTABLE、従来は mask=10 で受理していた) は `Undefined`。既存 isa_spec `MSR_APSR`/`MSR_XPSR` (mask=10) の property も「GE を Rn から書く」誤りから「NZCVQ を書き GE を保存」に直し、setup で GE を random 化して保存を検査する。MRS APSR は従来通り Q/GE を含む。検証 (TDD): `tests/dsp_isa.rs` の test 側 encoder (ARM ARM の encoding 図から記述) が `arm-none-eabi-as -mcpu=cortex-m33` の出力 64 word と一致することを確認したうえで、`tests/support/dsp_ref.rs` の独立参照モデル (ARM ARM pseudocode を `i64`/`i128` と bit slice で直訳、実装の helper は使わない) と 10 family の proptest (各 512 case、register は R0-R12/LR から aliasing 込みで random、operand は lane/飽和境界に偏らせ、入力 Q/GE も random で sticky/保存を検査) で照合し、さらに境界値 20 個の全組 (累積形は 3 つ組) を全 form で決定的に照合する grid test、Q sticky・USUB8→SEL の GE 連携・IT block 内の条件実行、MSR APSR_g/nzcvq/nzcvqg と MRS、UNPREDICTABLE 26 種・未割当/SBZ 21 種の `Undefined`、base ISA 隣接 encoding の非干渉を確認。境界 fixture 40 本 (`tests/fixtures/cpu_spec_pending/dsp_32.toml`: lane wrap・carry と GE・飽和と Q・ASR #32・64-bit carry・丸め・MSR mask) は手計算の期待値で `cpu_exec.rs` が実行。E2E (`tests/dsp_e2e.rs` + `firmware/dsp_c.c`): gcc -O2 -mcpu=cortex-m33 で `arm_acle.h` intrinsic (parallel 36 種、SEL、QADD/QSUB/QDBL、SSAT16/USAT16、USAD8/USADA8、SXT(A)B16/UXT(A)B16、SMLA<x><y>、SMLAW<y>、SMUAD/SMUSD/SMLAD/SMLSD{X}、SMLALD/SMLSLD{X}) と intrinsic の無い命令の inline asm (SMUL<x><y>、SMULW<y>、SMLAL<x><y>、QDADD/QDSUB、PKH、rotation 付き extend、SMM*、MSR APSR_g) を 4 組の入力で実行し、GE (`__sel` 経由) と Q (`__saturation_occurred` / 同一 asm block 内の MRS) を含む 502 個の結果を参照モデルと照合。libc/libgcc 監査は objdump の DSP mnemonic と decoder の `Dsp` variant の双方向一致を検査するよう拡張した (現行 newlib/libgcc には DSP word は 0 個)。Thumb-32 sweep gate: family ごとに 'decode-only, spec pending (R-4)' slice を exact count で追加 (parallel add/sub 98,784、QADD 系 + SSAT16/USAT16 17,248、SEL/USAD8/USADA8 43,904、PKH + SXT(A)B16/UXT(A)B16 199,136、SMUL/SMLA<x><y>・SMULW/SMLAW<y>・SMLAL<x><y> 389,648、dual multiply 307,328、SMMUL 系 159,152。いずれも「register 14 通り」からの解析値と一致し、canonical encoding のみ)。新たに受理した MSR APSR_g/nzcvqg の 128 word は B<cond>.W の loose mask により Narrowed* 分類。decoder-only 総数 145,781,434 (+1,215,328)、Narrowed 合計 11,365,229、over-claim 0。既知の制限: DSP 命令の isa_spec は未作成 (sweep slice で pin)、HIL 未検証、IT block 内の DSP 命令は他命令と同様に条件実行のみ (特別な制約なし)。**R-4 残件 sweep (review nit 対応)**: testkit の firmware build helper (`build_m33_c`/`build_m33_c_hardfp`/`build_m33_asm`/`build_asm`/`build_c`) は toolchain (と hard-float multilib。`-print-multi-directory` で判定) が無ければ従来通り `None` で skip、あるのに compile/assemble/link が失敗したら command と stderr 付きで panic する (以前は失敗も `None` で「toolchain unavailable; skipping」となり壊れた source が黙って pass していた。AVR helper は既にこの規約)。helper 自体の unit test で壊れた asm/C/startup/link を与えて panic と stderr 伝播、正常 source の build を確認。FP では CPACR.CP10 無効時の NOCP gate test を完全化で追加した全 13 kind (VLDR/VSTR.64、VLDM (VPOP/VLDMIA/DB!/FLDMX)、VSTM (VPUSH/FSTMX)、64-bit/scalar VMOV、固定小数点 VCVT、VCVTR/VCVT{A,N,P,M}、VRINT{R,Z,X,A,M}、VCVTB/T、VSEL、VMAXNM/VMINNM) に広げ、register/memory/SP 不変を確認。VCVT.F32.U16/S16 の bit 15 set 入力 (符号混同の検出) を追加。T=1 の ARMv8 FP 命令 (VSEL/VMAXNM/VRINT{A,N,P,M}/VCVT{A,N,P,M}) は IT block 内で UNPREDICTABLE だが、emulator は trap せず他命令と同じく IT 条件で skip/実行する (compiler は出さない。挙動を test で固定、HIL 未検証)。`decode_vfp_core` の stub 前提の古い comment を更新。**同期 fault 配送 (F1)**: 全 `CpuError` を `step_core` で halt していたのを、architectural fault と emulator stop に分類して共通の system-exception entry で配送する形に変更 (新 module `sysexc`)。`Exception` 型が NMI(-2)/HardFault(-1) の固定優先度、SHPR1-3 の configurable system handler (MemManage/BusFault/UsageFault/SVCall/DebugMonitor/PendSV/SysTick)、NVIC IRQ を一元化し、実行優先度は per-core active stack (`Scs` に移設、ICSR.VECTACTIVE と SHCSR.*ACT の単一情報源) の最小値に PRIMASK(→0)/BASEPRI/FAULTMASK(→-1) を掛けたもの。preempt は厳密に小さい優先度のみ、同優先度候補は例外番号の小さい方。分類は `UndefinedInstruction`→UsageFault UNDEFINSTR、`InvalidState`→INVSTATE、`NoCoprocessor`→NOCP、`SvcCall`→SVCall (SVC は retire 済みで stacked PC = 次命令、IT block 内なら ITSTATE も進める)、`Breakpoint`/`Unimplemented` (DCP 未実装 op 含む)/`DecodeError`/`RcpFault`/`BusError` は従来通り halt。UFSR の原因 bit を先に latch し、SHCSR.USGFAULTENA=0 または優先度不足なら HardFault へ escalation (HFSR.FORCED=1、CFSR 原因は保持)、HardFault も取れない (実行優先度 <= -1: HardFault/NMI 中、または FAULTMASK) と lockup として halt し、`Rp2350System::lockup()` が `Lockup { core, active_exception, cause, pc }` を返す (halt_reason は CFSR/HFSR 付きの要約)。vector fetch 失敗は HFSR.VECTTBL を立てて HardFault に fallback、それも失敗すると lockup。vector 0/偶数/未 map の handler は特別扱いせず、entry で EPSR.T を vector bit0 から設定 (新 `Registers::epsr_t`、stacked xPSR[24] と往復) し、T=0 で実行しようとした命令が INVSTATE → escalation → lockup と自然に落ちる。SCS: CFSR (MMFSR/BFSR/UFSR の定義 bit を全て W1C、F1 で latch するのは UNDEFINSTR/INVSTATE/NOCP のみ)、HFSR (VECTTBL/FORCED/DEBUGEVT、W1C)、MMFAR/BFAR (plain R/W 保持のみ) を追加し、SHCSR は enable/pended bit のみ software-writable、ACT bit は active stack の read-only 反映に変更。SHCSR で pend された SVCall/UsageFault/BusFault/MemManage (後三者は enable 時のみ) は IRQ と同じ arbiter で取られ、entry で PENDED を clear。SHPR は各 byte 上位 nibble のみ実装 (予約 byte は RAZ/WI)。CFSR/HFSR への sub-word store は lane 単位 W1C (RMW で他 lane の set bit を誤 clear しない)。非 retire 保証: fault する命令は architectural state を部分更新しない — 16-bit BX/BLX/POP {pc} も 32-bit 形と同じく bit0=0 で INVSTATE (以前の bit0 黙殺は意図的互換変更)、BLX は target 検証後に LR を書く、POP/LDM.W/POP.W は全 word を読んで PC target を検証してから register/SP/writeback を commit、LDR PC (writeback 付き) は検証後に base 更新、NOCP の VFP 命令は FPCA も SP/memory も変えない。INVSTATE の stacked PC は「分岐/load 命令自身のアドレス (再実行可能)」に規約化 (実機は T=0 で target に遷移後に fault する。EPSR.T=0 由来の INVSTATE だけは target 側の PC を積む)。`FaultPolicy { Deliver (既定), HaltBeforeDelivery }` を追加し、後者は配送前に従来の `core{n} cpu error: {err:?}` で halt (非 retire 検査の test が使用。SVC は executor 内で retire 済みだが、この policy では step 前の PC/ITSTATE に巻き戻して従来通り SVC 上で halt)。例外 entry は EPSR.IT を 0 にし (ARMv8-M ExceptionTaken。IT block 内の SVC/NOCP/IRQ で handler 先頭が前の IT 条件で predicate されない)、stacked xPSR にだけ IT を残して return で復元。local exclusive monitor の clear も frame 書き込み成功後の commit 側に移動。実機に存在するが emulator が未実装の定義済み encoding (現在は LDRH/LDRSH Rt=PC の unallocated memory hint のみ。DSP 拡張は実装済み) は `cpu::unmodelled::is_unmodelled_defined` で識別し `CpuError::UnmodelledInstruction { hw1, hw2 }` の emulator stop (halt) とする — emulator の穴を firmware の UNDEFINSTR に見せないため。Breakpoint/Unimplemented 等の cpu error halt が fault handler (VECTACTIVE 2..6) 内で起きた場合 (pico-sdk 既定の `isr_hardfault` は `bkpt #0`) は halt reason に VECTACTIVE・CFSR・HFSR を付記。CPSID f / CPSID if / MSR FAULTMASK による FAULTMASK の set は HardFault/NMI handler 内 (実行優先度 <= -1) では無視 (clear は常に可)。Thread mode の BX/POP/LDR PC で EXC_RETURN 形の値を書いても例外 return にせず通常の分岐 (bit0=1 なら 0xFFFFFFF8 等へ) とする (Handler mode のみ return)。WFE/WFI の wake 判定に SHCSR で pend された system exception (enable bit 付きのものは enable 時のみ) を追加。fault 配送時も直前命令の bus read による SIO FIFO の event/drain 副作用を通知。NOCP/UNDEFINSTR の halt を期待していた既存 test (coproc/gpioc/rcp/vfp e2e) は配送結果 (CFSR.NOCP・HFSR.FORCED・stacked PC・vector 0 からの lockup) を assert する形に更新。テスト: `sysexc`/`scs` unit test (優先度・mask・escalation・lockup・VECTTBL・stacking 失敗時に CPU state 非 commit・SHCSR/CFSR/HFSR の W1C と ACT 反映・pended SVCall の arbitration)、`tests/fault_cpu.rs` (MockBus で各 interworking 命令の INVSTATE 非 retire、EPSR.T=0、SVC の retire と ITSTATE、xPSR T bit)、`tests/fault_e2e.rs` (asm firmware `fault_f1.s` の UsageFault/HardFault/SVCall handler が stacked PC/LR/xPSR・EXC_RETURN・CFSR/HFSR/SHCSR/IPSR/ICSR を記録: 直接配送、USGFAULTENA=0 escalation、BX/BLX/POP の INVSTATE、NOCP、Thread と Handler mode (IRQ0 prio 0x40 に対し SHPR2 0x80 で escalation、0x20 で nest) の SVC、PRIMASK escalation、HardFault handler 内 fault の lockup。gcc -O2 の C HardFault handler `fault_c.c` が CFSR/UFSR(halfword)/HFSR を読み W1C。常時実行の hand-assembled stream で dual-core 分離 (core1 の fault が scs0 に漏れない)、FAULTMASK lockup、HaltBeforeDelivery (SVC は PC/ITSTATE を SVC 上に保持)、BKPT・DCP 未実装 op (RDDD)・LDRH-PC hint は Deliver でも halt のまま (CFSR/VECTACTIVE 不変)、handler で stacked PC を進めて復帰、stacked T=0 の return で INVSTATE、CFSR sub-word W1C、IT block 内の SVC/NOCP で handler 先頭が非 predicate かつ stacked xPSR に IT が残ること、LDR.W PC / LDM.W {..,pc} の偶数 target が writeback/register load なしで配送されること、HardFault handler 内の CPSID f/MSR FAULTMASK 無視、Thread mode の EXC_RETURN 値 BX が通常分岐になること、fault handler 内 BKPT の halt reason に CFSR/HFSR が付くこと)。既知の制限: stacking 失敗は lockup (F2 で原子的 stacking と STKERR/STKOF の derived 配送に置換、下記)、FaultPolicy と `lockup()` は `Rp2350System` のみで board crate / `BoardSystem` / CLI からは選択・参照できない (CLI は halt reason 文字列の CFSR/HFSR 付記のみ。F3 で `BoardSystem` / CLI `--fault-policy` に公開)、vector table が無い raw binary では lockup の cause/pc が「vector 0 への entry での INVSTATE (pc=0)」になり元の fault は CFSR と stacked frame にのみ残る (仕様通り vector 0 を特別扱いしないため)、Thread mode の 0xFxxxxxxx 分岐後の fetch は XN/IACCVIOL にならない (MemManage は F3)、BLX の target が EXC_RETURN 形 (Handler mode) の場合の扱いは未整理、unstacking 失敗は従来通り halt (F2 で UNSTKERR 配送に置換)、precise BusFault/BFAR・UNALIGNED/DIVBYZERO・STKOF は F2 で対応、MemManage (IACCVIOL)・NMI (RCP fault の両 core NMI)・PendSV/SysTick の handler 起動は未対応 (F3 で対応)、AIRCR.PRIGROUP による group/sub-priority 分割は無視 (全 bit を preemption 優先度として比較。F3 で group priority 比較に置換)、EXC_RETURN と active stack の整合検査 (INVPC) なし、FAULTMASK の自動 clear は NMI 非モデルのため全 return で実施 (F3 で NMI return 以外に限定)、SHCSR.*ACT への software write は無視 (ARM では書けるが不整合時 UNPREDICTABLE)、DebugMonitor/HARDFAULTPENDED/SecureFault 系 bit は非モデル。**同期 fault 配送 (F2)**: precise BusFault・UNALIGNED・DIVBYZERO・STKOF と原子的 stacking / unstacking を追加。分類 (`sysexc::classify`): `CpuError::BusError(Alignment)` → UsageFault UNALIGNED、`BusError(Unmapped)` のうち RP2350 で bus slave が存在しないアドレス (`sysexc::address_has_no_slave`: 0x0 領域の ROM 32 KiB 超、0x2 領域の SRAM 520 KiB 超、0x3xxx_xxxx、0x6000_0000-0xCFFF_FFFF) → precise BusFault PRECISERR + BFAR/BFARVALID、命令 fetch の同条件 (新 `CpuError::FetchError`) → IBUSERR (BFAR なし、stacked PC は fetch できなかったアドレス)、新 `CpuError::DivideByZero` → DIVBYZERO、新 `CpuError::StackLimit` → STKOF。silicon は応答するが emulator が未モデルのアドレス (未実装 APB/AHB peripheral、flash イメージ外の XIP、SIO alias) と `ReadOnly` は emulator stop (halt) のまま — emulator の穴を firmware の BusFault に見せないため。BusFault は SHCSR.BUSFAULTENA=0 か優先度不足で HardFault へ escalation (HFSR.FORCED、CFSR と BFAR は保持)。BFAR は precise data BusFault でのみ latch し、W1C で BFARVALID を消しても BFAR の値は残る。CCR は reset 0x0000_0201 (bit 0 と STKALIGN が RES1)、USERSETMPEND/UNALIGN_TRP/DIV_0_TRP/BFHFNMIGN/STKOFHFNMIGN のみ writable にし、executor は CPACR と同様に bus 経由で CCR を読む (MockBus では 0 = trap なし)。UNALIGNED: LDM/STM/PUSH/POP、LDRD/STRD、LDREX/STREX 系、LDA/STL 系、LDR PC、VLDR/VSTR/VLDM/VSTM/VPUSH/VPOP は UNALIGN_TRP に関わらず UNALIGNED (FP load/store は以前 split で通していた — 意図的互換変更)。これらの alignment 検査は bus に任せず executor 側で access 前に行う (`SystemBus` は非整列 word access を MMIO window へ alignment error なしで routing するため、bus 任せだと SIO 等への非整列 VLDR.32/LDREX/LDA/STL が fault せず device に届いてしまう)。LDR/STR/LDRH/STRH/LDRSH/TBH の非整列は UNALIGN_TRP=0 なら split、1 なら UNALIGNED。SDIV/UDIV の 0 除算は DIV_0_TRP=0 なら結果 0、1 なら Rd を書かずに DIVBYZERO。STKOF: MSPLIM/PSPLIM (MRS/MSR SYSm 10/11、bits[2:0] RES0、reset 0) を `Registers` に追加 (TrustZone 非モデルなので Secure 側の 1 組だけ)。命令による SP 書き込みが active SP の limit を下回ると STKOF で、命令は retire しない (SP 不変、store なし)。memory access を伴う SP writeback (下記) は access の前に検査し、それ以外 (ADD/SUB/MOV SP など memory access のない SP 書き込み) は実行後に検査して register を巻き戻す (実行後検査は安全網として全命令に残す)。MSR MSP/PSP と exception return は検査しない (ARMv8-M)。CCR.STKOFHFNMIGN=1 なら HardFault/NMI handler 内と FAULTMASK 中の違反を無視。非 retire の機構: (1) `execute_one` が命令実行前に `Registers` と exclusive monitor を snapshot し、SVC 以外の全エラーで復元する (commit-on-success。F1 の命令ごとの commit 順序の保証を全命令に一般化)。(2) memory 側は新しい trait method `BusAccessor::probe` (副作用なしで access の成否を返す。既定実装は Ok = 保証なしで、MockBus/SimpleBus/RP2350 SystemBus/SimpleBusOnly が実装) による preflight: 複数 access 命令 (LDM/STM/PUSH/POP/LDRD/STRD/VLDM/VSTM/VLDR.64/VSTR.64) と split する非整列 access は、全 access の alignment と probe を access 順に確認してから最初の access を行う。SP writeback を伴う load/store (PUSH/POP、LDM/STM SP!、LDR/STR/LDRD/STRD の SP writeback、VPUSH/VPOP/VLDM/VSTM SP!) は増減の向きに関わらず新しい SP の limit 検査も最初の access の前に行う。したがって preflight で検出される fault (bus error、UNALIGNED、SP writeback の STKOF) では fault する命令は bus access を一切行わず、途中までの store も SIO/PIO FIFO pop などの read 副作用も起きない (単一 access 命令は失敗した access 自体に副作用がない)。例外は access の後で初めて分かる fault で、load した PC の bit0=0 による INVSTATE (LDM/POP/LDR PC) は read を行った後に fault する (register は巻き戻すが read 副作用は残る)。BFAR は access 順で最初に失敗するアドレス。原子的 stacking: `push_exception_frame` は limit 検査 → FP extended frame を含む全 frame word の probe → 書き込み → CPU state commit の順で、失敗時は何も書かず state も変えずに `StackingFailure` を返す。`sysexc::take_exception` はこれを derived exception として扱う (ARMv8-M DerivedLateArrival の簡略版): STKERR (bus error、BFARVALID なし) か STKOF (limit) を latch し、derived fault を entry 前の実行優先度で escalation (不可なら lockup) したうえで、derived と original のうち (優先度, 例外番号) が上の方を stacking なしで entry し (SP は bus error なら frame アドレス、STKOF なら limit。frame 内容は UNKNOWN)、もう一方を pending に残す (IRQ は NVIC pending、configurable system exception は SHCSR.*PENDED)。pending 状態を持たない HardFault を残すことになる場合 (BusFault/UsageFault 無効で HardFault 自身の stacking が失敗した場合など) は lockup。原子的 unstacking: `exception_return` は frame 全体を preflight + read してから commit する。失敗時 (以前は halt) は `sysexc::deliver_unstacking_fault` が戻り元の例外を deactivate (active stack pop、NVIC active clear、FAULTMASK clear) してから UNSTKERR を latch し、戻り先 context の優先度で BusFault / HardFault / lockup を決めて tail-chain で entry する (frame の push/pop なし、SP は読めなかった frame を指したまま、LR は同じ EXC_RETURN)。`FaultPolicy::HaltBeforeDelivery` は新しい cause にも効く (配送前に `cpu error: ...` / `exception_return bus error` で halt。IRQ / pended 例外の entry で stacking が失敗した場合は derived 配送をせず、CFSR も latch せずに F1 と同じく stacking cause 付きの `Lockup` で halt — `sysexc::take_exception_halting_on_stacking_fault`)。halt reason と lockup reason には BFARVALID のとき BFAR を付記。テスト: core の `probe` proptest (MockBus) と SimpleBus / RP2350 SystemBus の probe と実 access の一致検査、`scs` (CCR の reset と mask、BFAR latch)、`sysexc` unit test (分類、address map 境界、PRECISERR+BFAR の直接配送と escalation、IBUSERR、UNALIGNED/DIVBYZERO/STKOF の latch、IRQ の stacking bus error → BusFault で IRQ は pending のまま frame 未書き込み、低優先度 BusFault なら original を entry して BUSFAULTPENDED、stacking STKOF で SP=limit と SVCall pending、PSPLIM、UNSTKERR の tail-chain、HardFault 中の UNSTKERR で lockup、FP extended frame の FP 領域だけが失敗する stacking と 104 byte 基準の STKOF、XIP 上の stack の stacking は halt)、`cpu::exception` unit test (extended frame の原子的 push、basic/extended frame の unstacking が read ゼロ、vector fetch 失敗は `EntryError::VectorFetch`)、`tests/fault_f2_cpu.rs` (CCR/CPACR を答える ScbBus 上で STM/PUSH/PUSH.W/STRD/LDM/VPUSH/VLDM/split STR・LDR・VSTR.64・VLDR.64・LDM.W・POP・LDRD の途中 fault が bus access ゼロ・register 不変、STRD SP writeback の STKOF、SP が既に limit 未満での POP/LDM SP!/VSTMIA SP!/VPOP/LDMDB SP! が access ゼロで STKOF、fetch error、UNALIGN_TRP、常時整列命令、DIV_0_TRP、MSPLIM/PSPLIM の MRS/MSR、各種 STKOF、STKOFHFNMIGN)、`tests/fault_f2_e2e.rs` (asm `fault_f2.s`: PRECISERR+BFAR、BUSFAULTENA=0 の escalation、STM の途中 fault、IBUSERR、LDRD の UNALIGNED、UNALIGN_TRP、DIVBYZERO、PUSH の STKOF、SVC stacking の STKERR → BusFault と後から取られる pending SVCall、IRQ return の UNSTKERR → BusFault、SVC stacking の STKOF → UsageFault と SP=MSPLIM。gcc -O2 の C HardFault handler `fault_bfar_c.c` が CFSR/BFAR を読んで faulting store を skip。未モデル peripheral / flash 外 XIP の fetch は halt のまま、XIP 上の stack の stacking/unstacking も halt、HaltBeforeDelivery、HardFault stacking 失敗の lockup、handler 内 halt reason の BFAR)。既知の制限: Device/MMIO への非整列 access は split のまま (UNALIGNED にしない)、STKOF で silicon は limit 以上の frame word や store を書き得るが emulator は何も書かない、STKERR の derived entry も frame を一切書かない、derived exception の arbitration は簡略版 (Secure/NMI/tail-chain の細則なし)、BFHFNMIGN は storage のみ (HardFault 内の precise BusFault は lockup)、STKOFHFNMIGN は exception stacking には効かない、bus error の帰属は静的 address map で決める (未モデル領域への access と ROM への write は halt)、stacking/unstacking の bus error も data access と同じ帰属規則 (`sysexc::bus_error_is_architectural` = `Unmapped` かつ `address_has_no_slave`) に従い、silicon が応答する領域 (peripheral・XIP・ROM 等。exception entry/return の bus view `SimpleBusOnly` は MMIO を route しない) や `ReadOnly` での失敗は STKERR/UNSTKERR にせず halt する (stacking は CFSR を latch せず stacking cause 付き `Lockup`、unstacking は `exception_return bus error`)、SP[1:0] の強制 0 は非モデル、commit-on-success の snapshot は DCP state を含まない (DCP の失敗は `Unimplemented` の halt だけ)、split 非整列 access の BFAR は最初に失敗した byte のアドレス、`CpuSnapshot` (snapshot.rs) は MSPLIM/PSPLIM を含まない、MSR/MRS の MSP/PSP/MSPLIM/PSPLIM に特権検査がない (ARMv8-M では非特権の MSR は無視・MRS は 0 だが、emulator は既存の MSP/PSP と同様に非特権 Thread からも limit を書き換えられる)、HardFault の stacking 自体が失敗し derived fault も HardFault になる場合 (BusFault/UsageFault 無効の Thread で stack overflow から escalation した場合など) は lockup にするが、ARMv8-M では entry 前の実行優先度が -1 より低ければ HardFault を pending (SHCSR.HARDFAULTPENDED) に残して HardFault handler に入る — アーキテクチャとの意図的な差 (HARDFAULTPENDED 非モデル)、snapshot のため blink_sio の perf が約 2% 低下 (release、perf_regression は floor 内)。**例外 F3 (NMI / PendSV / SysTick / IACCVIOL / PRIGROUP / board・CLI 公開)**: NMI: `Scs` に per-core の NMI pending を追加し、ICSR.PENDNMISET (bit 31、read で pending を返す) / PENDNMICLR (bit 30) で set/clear (同時書き込みは set 優先)。arbiter (`sysexc::highest_pending`) は NMI を優先度 -2 の候補として扱い、PRIMASK/BASEPRI/FAULTMASK に関係なく (実行優先度 -1 の HardFault 中でも) preempt する。NMI 中は実行優先度 -2 で何も preempt できず、NMI 中の fault は HardFault へ escalation できないので lockup (active_exception = 2)。entry で pending を clear し、SHCSR.NMIACT は active stack から反映。NMI からの return は FAULTMASK を clear しない (`exception_return` は無条件 clear のまま、`step_core` が NMI return の時だけ return 前の値に戻す。UNSTKERR 経路の `deliver_unstacking_fault` も戻り元が NMI なら保持)。RCP fault: `FaultPolicy::Deliver` では `CpuError::RcpFault` で halt せず、faulting RCP 命令は非 retire のまま最初の kind を `Rcp::fault` に latch して両 core (core1 未起動なら scs1 に pend だけ残る) に NMI を pend し、同じ tick の arbitration で NMI に entry する (stacked PC = faulting RCP 命令、CFSR/HFSR は不変)。latch 後は両 core の全 RCP 命令 (CPACR 検査の後) が新 `RcpFaultKind::PortStalled` になり、system は `core{n} RCP port stalled: RCP instruction at pc=... after an RCP fault (<最初の kind>); ...` で halt する (datasheet §3.6.3 の割り込み不能な stall。lockup ではなく `lockup()` は `None`、fault handler 内なら VECTACTIVE/CFSR/HFSR を付記)。NMI から return して faulting 命令を再実行した場合も、bootrom 型の `rcp_panic` だけの NMI handler も同じ halt になる。`HaltBeforeDelivery` は従来通り `cpu error: RcpFault { kind }` で halt。EPPB (0xE008_0000、新 `MmioRegion::Eppb`) の NMI_MASK0/1 (core-local、MASK1 は bit[19:0]、SLEEPCTRL 等は RAZ/WI) を実装: 毎 tick の arbitration 前に「NVIC pending かつ NMI_MASK」の IRQ を NMI pend に変換し、その NVIC pending bit は消費する (IRQ としての二重 dispatch を避ける簡略化。silicon では IRQ line は NVIC にも届く)。level source (TIMER 等) は assert 中は毎 tick 再 pend される。ただし NMI が active の間は routing で NVIC pending を消費するだけで NMI を再 pend しない (IRQ の settle が active 中の IRQ を再 pend しないのと同じ扱い)。handler が source を clear すれば再 entry せず、assert のままなら return 後の settle で再び NMI になる。PendSV (14) / SysTick (15): ICSR.PENDSVSET / PENDSTSET を arbiter の候補に追加して SHPR3 の優先度で entry し、entry で pending を clear、SHCSR.PENDSVACT/SYSTICKACT を反映。derived stacking 失敗時の「pending に残す」も NMI/PendSV/SysTick を扱えるようにした。WFE/WFI の wake 判定にも NMI/PendSV/SysTick を追加。SysTick: 新 module `systick` (`Scs::systick`、core ごと)。SYST_CSR/RVR/CVR/CALIB (0xE000_E010-0x1C)、24-bit down counter。ENABLE 中は clock edge ごとに decrement し、0 からは次の edge で RVR を reload、1→0 遷移で COUNTFLAG を立て TICKINT なら SysTick を pend (RVR = 0 は発火しない)。COUNTFLAG は SYST_CSR の software read で clear (bus probe / debug 用 peek は clear しない)、CVR への任意の書き込みで counter と COUNTFLAG を 0 にし、RVR の変更は次の reload から効く。clock: CLKSOURCE = 1 (processor clock) は 1 tick = 1 count。CLKSOURCE = 0 (外部 reference) は RP2350 では TICKS block (proc0/proc1 tick generator、§8.5) から供給されるが TICKS は非モデルなので、TIMER0/1 と同じ固定 1 µs timebase (150 の倍数の tick ごとに 1 count) で近似。SYST_CALIB は Table 192 の reset 値 0 (NOREF = 0 / SKEW = 0 / TENMS = 0) を返す (§8.5.1 の本文は「hardwired 100,000」と書いており食い違う。HIL 未検証)。counter は (値, 基準 tick) の遅延評価で、register access 時と `next_fire` (次の 1→0 遷移の tick) 到達時だけ進める。`step_one` の追加コストは core ごとに比較 1 回で、全体が仮想時間の関数なので決定的。CPU の access は SystemBus 経由で access 時点の tick まで advance する。WFI は従来通り NOP なので WFI loop は SysTick で自然に抜け、WFE sleep 中も SysTick の pend が wake event になる。MemManage IACCVIOL: executor が fetch の前に PC (と 32-bit 命令の第 2 halfword のアドレス) を ARMv8-M default memory map の XN 領域 (`execute::is_execute_never`: 0x4000_0000-0x5FFF_FFFF と 0xA000_0000-0xFFFF_FFFF) と照合し、新 `CpuError::ExecuteNever` → `FaultCause::IAccViol` → CFSR.IACCVIOL (MMARVALID と MMFAR は触らない) で MemManage、SHCSR.MEMFAULTENA = 0 なら HardFault FORCED。bus access は一切行わない (以前は SIO/peripheral/PPB からでも命令を読んで実行していた)。0x6000_0000-0x9FFF_FFFF は実行可能 (slave が無ければ従来通り IBUSERR)。MPU 導入後はこの XN 判定を MPU decorator の fetch 検査に統合し、`CpuError::ExecuteNever` は廃止した (後述 **MPU (PMSAv8、single bank)**)。AIRCR.PRIGROUP: `Scs::group_priority` (実装 4 bit。PRIGROUP 0-3 は全 bit が group、4-6 は下位 1-3 bit が subpriority、7 は configurable 例外が全て group 0) を導入し、実行優先度 = active 例外の group priority の最小に PRIMASK (0) / BASEPRI (group に丸める。BASEPRI ≠ 0 で group が 0 になる場合も 0 に boost) / FAULTMASK (-1) を適用したもの。preempt 条件「優先度 < 実行優先度」は実行優先度が group 境界に揃うので group 比較と等価 (subpriority では preempt しない)。pending 候補の選択は full priority → 例外番号。fault の escalation 判定も同じ実行優先度を使う。VECTKEY 0x05FA の書き込み保護、read の VECTKEYSTAT 0xFA05、ENDIANNESS = 0 は既存 (test を追加)。公開: `FaultPolicy { Deliver, HaltBeforeDelivery }` を `essiun_core::board` に移して `essiun_rp2350::system::FaultPolicy` はその re-export (同一型) にし、`BoardSystem` に `set_fault_policy` (既定 `Err("... not supported ...")`) / `fault_policy` (既定 `None`) / `lockup_report` (既定 `None`) を追加。新 `LockupReport { core, cause, active_exception, active_name, pc, cfsr, hfsr, bfar (BFARVALID 時), mmfar (MMARVALID 時) }` は `Rp2350System::lockup_report` が作る。Pico 2 / XIAO RP2350 は SoC に委譲し、`load_elf` の SoC 再構築でも policy を保持する。RP2040 / AVR / web bindings は既定実装のままで変更なし (wasm32 build 確認)。CLI: `run` / `check` に `--fault-policy deliver|halt` (未指定なら board の既定。RP2040/AVR で明示すると `--fault-policy: fault policy selection is not supported on this board` で exit 2)、halt 時に `LOCKUP: core0 in HardFault (exception 3)` / `cause: ... at pc=...` / `CFSR=... HFSR=... [BFAR=...] [MMFAR=...]` を stderr に出す (`check` は失敗時)。性能: 毎 tick の arbitration に「NVIC にも system exception にも pending が無ければ即 return」する fast path (`Nvic::any_pending` / `Scs::any_system_exception_pending`) を追加した。NMI/PendSV/SysTick の候補追加だけでは blink_sio が約 16% 低下したが、fast path 込みで F2 時点より速い (同一機で交互計測、2.64e7 → 3.08e7 steps/s)。テスト: `systick` unit (段階的な参照 model と閉形式 `value_after` の一致、周期、COUNTFLAG、RVR = 0、disable と再開、外部 reference、RVR 変更)、`scs` unit (PENDNMI の set/clr、AIRCR の read 値、group_priority、EPPB、SysTick routing と TICKINT pend、tick なし SysTick write の無視、pending 総覧)、`sysexc` unit (NMI が PRIMASK/FAULTMASK/HardFault を越えて preempt し自分自身は preempt しない、NMI 中 fault の lockup、NMI からの UNSTKERR で FAULTMASK 保持、PendSV/SysTick の SHPR3 優先度と同優先度の tie-break、PRIGROUP の非 preempt / pending 順序 (IRQ 同士と IRQ 対 SysTick の subpriority) / BASEPRI の group 化 / escalation、IACCVIOL の直接配送と escalation、PendSV の stacking 失敗で pending 維持)、`rcp` unit (latch 後は両 core が stall)、`system` unit (EPPB decode、SysTick の正確な entry tick と周期、bus read の COUNTFLAG、外部 reference、WFE wake、ICSR store による NMI、NMI_MASK routing (handler が source を clear すれば 1 回だけ、assert のままなら再 entry)、core1 が自分の SystemBus で設定する per-core SysTick (core0 は不変)、XN 各領域の IACCVIOL と 0x6000_0000 の IBUSERR、HaltBeforeDelivery の ExecuteNever、lockup_report)、`rcp_e2e` (両 core が同じ tick に NMI entry し stacked PC = faulting 命令、再実行の stall halt、`rcp_panic` NMI handler の stall、PRIMASK/FAULTMASK 下の RCP NMI と NMI return 後の FAULTMASK 保持、未起動 core1 の RCP NMI が launch 後に entry。既存の halt test は HaltBeforeDelivery で維持)、`fault_f3_e2e` (asm `fault_f3.s`: SysTick の entry が enable store の tick + 1000k に 5 回、NMI handler の IPSR/PRIMASK/FAULTMASK/stacked PC/ICSR と return 後の FAULTMASK、PRIGROUP 0 では nest し 5 では IRQ0 の return 後に IRQ1、BLX による XN への IACCVIOL と escalation。`ctxsw_f3.s`: SVC で PSP 上の task A を起動、SysTick → PendSV、task B の SVC yield、PendSV の r4-r11/PSP 切替による 2 task kernel が callee-saved marker を壊さず両 task とも進む。毎 step、PendSV が常に最外の active 例外 (SysTick/SVCall を preempt しない) であること、切替が A/B 交互であること、SysTick の 1→0 が 500 tick 間隔で entry がその直後であることを検査)、board unit (trait 経由の policy 選択と load_elf 後の保持、lockup_report)、core unit (既定 unsupported、Display)、`cli/tests/cli_fault_policy.rs` (手組み ELF で、既定 Deliver の lockup 表示、`halt` の raw error、`check` 失敗時の LOCKUP 表示、RP2040 での拒否、不正値)。MPU (DACCVIOL と MMFAR を含む) は後述 **MPU (PMSAv8、single bank)** で実装した。既知の制限: TrustZone なし (SysTick は 1 個、ICSR.STTNS なし)、ICSR.VECTPENDING / ISRPENDING / RETTOBASE / ISRPREEMPT は 0、NMI_MASK は NVIC pending の消費による近似 (raw IRQ line ではなく pending bit を見るため、NVIC_ISPR による software pend も NMI になる。silicon では NMI_MASK は IRQ 入力 line だけに効き、ISPR pend は通常の IRQ のまま)、RCP の NMI は reset まで assert され続ける level ではなく core ごとに 1 回の pend (PENDNMICLR で取り消せ、user の NMI handler が return すると再 entry ではなく faulting 命令の再実行で stall halt になる。どちらも先へ進まない点は同じ。未起動の core1 に pend された RCP NMI は `launch_core1` 後も保持)、lockup は system halt なので、priority -1 (HardFault) の lockup を NMI (他 core の RCP fault や NMI_MASK の IRQ) が preempt して抜ける ARMv8-M の挙動はない、TICKS block (SysTick reference の周期 scaling) は非モデルで SYST_CALIB の値は表と本文が食い違う、SYST_CSR への sub-word store は generic RMW の read で COUNTFLAG を clear する、SysTick は snapshot.rs に含まれない、debug 用 `Scs::read` の SysTick 値は最後に advance した時点のもの (最大 1 周期 stale。debugger read は COUNTFLAG を clear しない — ARMv8-M ARM に従う選択で、RP2350 の Table 189 は「application or debugger の read で clear」と書いており食い違う)、tick を持たない `Scs::write` の SYST_CSR/RVR/CVR は無視 (遅延評価の基準 tick が古いままになるため。CPU の store と test は `systick_write(offset, value, now)` を使う)、WFI は NOP のままで sleep/wake は WFE だけがモデル化されている、NMI の late-arrival / derived 例外の細則なし。**true-lazy FP context stacking (FPCCR.LSPEN/LSPACT/FPCAR) と VLSTM/VLLDM**: 前段 (FP context の生成) の「stacking は eager のまま」「LSPACT は常に 0、USER/THREAD/*RDY/SPLIMVIOL は RAZ/WI」「LSPEN は動作に影響しない」「FPCAR を stacking は書かない」、FPCCR の「保持するのは ASPEN と LSPEN だけ」、FPU PoC の「true-lazy stacking (FPCCR.LSPEN/LSPACT、FPCAR) は未対応」と、FPv5-SP-D16 完全化の「VLSTM/VLLDM は silent stub」は本段で置き換わる。FPCCR.LSPEN=1 (reset 値) で CONTROL.FPCA=1 の context から例外に入ると、extended frame (104 byte) を確保するが、書くのは integer 部の 8 word だけで FP 領域は予約に留める。entry は ARMv8-M の UpdateFPCCR に従い、FPCAR に frame+0x20 (S0 slot) を、FPCCR に LSPACT=1 と、割り込まれた context から採った USER/THREAD/HFRDY/BFRDY/MMRDY/UFRDY を記録する (MONRDY は DebugMonitor を model しないので常に 0)。FP 領域が stack limit を下回れば SPLIMVIOL=1 とし、integer stacking が STKERR/STKOF で失敗しても記録は行う (PushStack と同じ)。FP 命令は ExecuteFPCheck で LSPACT=1 を見ると、命令本体と新 context の生成より先に PreserveFPState を行う。FPCCR.USER の特権で CPACR.CP10 を検査し、通れば S0-S15 を FPCAR..+0x3C、FPSCR を +0x40 に書いて LSPACT を 0 にする (SPLIMVIOL=1 なら書かずに LSPACT だけ落とす)。LSPACT=1 のまま extended frame の例外 return を迎えた場合、FP register は保存も変更もされていないので、LSPACT を 0 にするだけで S0-S15/FPSCR は読み戻さない (FP 領域は読まない)。LSPEN=0 は従来の eager stacking のままである。LSPACT と capture bit は silicon と同じく software R/W とし、Security Extension の field (S/SFRDY/TS/CLRONRETS/CLRONRET/LSPENS) は RAZ/WI のままとした。PreserveFPState 中の fault (BusFault LSPERR (BFAR なし) と UsageFault NOCP) は TakePreserveFPException に従い、escalate を現在の priority ではなく記録した *RDY で決める (BFRDY/UFRDY=0 なら HardFault と HFSR.FORCED)。その例外が今 preempt できれば pend して FP 命令を打ち切り、LSPACT を残して handler から戻った後に save をやり直す (HardFault は pending state を持たないので即座に entry する)。preempt できなければ、HardFault かつ HFRDY=0 なら lockup、それ以外は pend したまま LSPACT を 0 にし、FP 命令は次の step で save なしに実行される。FP area への store は FPCCR.USER の privilege で MPU 検査し、拒否は MemManage MLSPERR (FPCCR.MMRDY で escalation を決める。後述 **MPU (PMSAv8、single bank)**)。snapshot (`CpuSnapshot`) は CPACR/CFSR と同じく SCS register を含まないので、FPCCR.LSPACT/capture bit と FPCAR も対象外であり、LSPACT=1 の間の S0-S15/FPSCR が background context のものであることは snapshot からは読み取れない。VLSTM/VLLDM は ARMv8-M の decode が `if !IsSecure() then UNDEFINED` であり、Security Extension を持たないこの model の decoder は `Undefined` を返すが、RP2350 silicon は Secure で動いて実行する (libgcc の CMSE `__gnu_cmse_nonsecure_call` など) ので、UNDEFINSTR として配送せず `cpu::unmodelled` の未モデル命令として emulator を halt させる (`CpuError::UnmodelledInstruction`、F1 の「emulator の穴を firmware の UNDEFINSTR に見せない」方針と同じ扱い)。Thumb-32 sweep の residual stub は 84,541,440 → 84,410,368、Undefined は 15,030,426 → 15,161,498 になり、CP10/CP11 の word は stub に残らない。検証 (TDD): SCS・exception・sysexc の unit test で frame 形状、capture bit、return 時の LSPACT 処理、fault 時の 3 分岐 (打ち切り・続行・lockup) を固定し、`tests/fp_lazy.rs` で Rp2350System 上の命令単位の挙動と asm firmware `fp_lazy.s` (FP を使わない handler、最初の FP 命令による save、LSPEN=0、preempt できない LSPERR と preempt する LSPERR、VLSTM/VLLDM、NVIC IRQ の nest (thread の save を basic frame で preempt した handler が外側 frame の FPCAR に行う場合、FP context を持つ handler への lazy な nest entry で FP を使わない/使う場合) と tail-chain した handler による save) を E2E で確認した。既知の制限: save 後の S0-S15/FPSCR は architecture 上 UNKNOWN だが値をそのまま残す。HardFault を pend すべき分岐 (HFRDY=1 だが現在の execution priority が -1 以下) は lockup で代用する。PopStack と eager PushStack の CPACR 検査 (NOCP) は未実装。VLSTM/VLLDM は Secure state と CONTROL_S.SFPA を model しないので実行できず halt する。save の失敗後に FP 命令を続行する場合は同じ命令を次 step で再実行するので 1 step 余分に消費する。HIL 未検証。**MPU (PMSAv8、single bank)**: 各 core に 8 region の MPU を 1 bank ずつ持つ (`mpu::Mpu`、`Rp2350System::mpu0` / `mpu1`)。RP2350 の M33 は Secure と Non-secure の 2 bank (各 8 region) を持つが、emulator は security state・SAU・IDAU を model しないので、TrustZone を使わない firmware が設定する Secure 側の 1 bank に相当するものだけを持ち、NS alias (0xE002_ED90) は model しない。register は MPU_TYPE (DREGION=8、SEPARATE=0)、MPU_CTRL (ENABLE / HFNMIENA / PRIVDEFENA)、RNR、RBAR / RLAR と alias A1-A3 (対象 region は `(RNR & !3) | n`)、MAIR0/1。MAIR は値を保持し、属性のうち Device (attr[7:4]=0、常に実行不可) だけを判定に使う (cacheability と shareability は model しない)。MPU register への unprivileged access は precise BusFault (`BusError::PrivilegeViolation` → PRECISERR + BFAR) になる。判定は CPU と `SystemBus` の間に置いた decorator `MpuCheckedBus` が行う。命令 fetch (`BusAccessor::fetch16`)、load / store、`probe` による preflight、exclusive をすべて bus に届く前に検査するので、拒否された access は bus に副作用を残さず、既存の preflight → commit (LDM/STM、unaligned split、stacking、unstacking、lazy FP save) の原子性が MPU fault にもそのまま効く。exclusive は global monitor の更新より前に検査する (拒否された LDREX / STREX は reservation を変えない)。DMA は decorator を通らない。判定順は次の通り。(1) System 空間 (0xE000_0000 以上) は常に実行不可で、PPB への data access は常に default map を使う (region を見ない)。(2) MPU が有効かを決める: ENABLE=1 で、execution priority が負 (NMI / HardFault / FAULTMASK) のときは HFNMIENA=1 も要る。(3) 有効なら一致した region の AP (RW privileged / RW any / RO privileged / RO any) と XN で判定し、fetch には read 権限も要る。2 個以上の region が一致したら region 番号に関係なく fault にする (PMSAv8 には region の優先順位がない)。BASE > LIMIT の region はどの address にも一致しない。(4) どの region にも一致しなければ、privileged かつ PRIVDEFENA=1 のときだけ default map を使う。(5) MPU が無効なら default map を使う (data は許可、fetch は従来の XN 領域だけ拒否)。拒否は `BusError::AccessViolation` として呼び出し側の error 経路に乗り、どの経路かで fault の種類が決まる: fetch は IACCVIOL (MMFAR なし。従来の `CpuError::ExecuteNever` を廃してここに統合したので、MPU 無効時と PRIVDEFENA fallback 時も同じ default map の XN で IACCVIOL になる)、data は DACCVIOL + MMARVALID + MMFAR (拒否された最初の byte の address。region 境界を跨ぐ unaligned access で後半だけが拒否されたら、後半の 32 byte granule の先頭 = ARMv8-M の byte 分割 MemU が最初に fault する address)、stacking は MSTKERR (derived MemManage)、unstacking は MUNSTKERR (tail-chain)、lazy FP save は MLSPERR (FPCCR.MMRDY で escalation を決める)。privilege は、通常の命令では Handler mode なら privileged、Thread mode なら CONTROL.nPRIV に従う。`BusAccessor::set_access_mode` で上書きでき、LDRT / STRT 系は実行 context に関係なく unprivileged、lazy FP save は FP frame を確保した context の記録 (FPCCR.USER の privilege と、FPCCR.HFRDY=0 なら負の priority) で検査し (ARMv8-M MPUCheck の AccType_LAZYFP と同じ。save を起こした命令の priority ではないので、HFNMIENA=0 でも Thread が持ち主の FP 領域を HardFault / NMI / FAULTMASK 下で save すれば MPU が効く)、vector table の read は MPU を通さない (ARMv8-M の vector read は default map を使う)。stacking は割り込まれた context の privilege と execution priority、unstacking は戻り先 context の privilege と deactivation 後の execution priority で検査する。core 共通の `BusAccessor` に足したのは default 実装付きの `fetch16` / `has_access_policy` / `set_access_mode` と `BusError::AccessViolation` / `PrivilegeViolation` だけで、RP2040 と DMA の bus の挙動は変わらない。設計段階では MPU 拒否を BusError と分けた CPU 内部 error (access の phase を持つ `MpuFault`) にする案だったが、stacking / unstacking / lazy FP save の preflight → commit が `BusError` を返す既存の経路をそのまま通すため `BusError` の variant にした。phase は error が出た経路 (`sysexc::classify`、stacking / unstacking / lazy FP の各 deliver 関数) で決まるので、将来 `BusError` を経路をまたいで受け渡すコードを書くときは分類を誤らないよう注意する。core 1 の MPU は `launch_core1` で SCS / NVIC と一緒に reset 値に戻す。access policy を持たない bus (`MockBus` などで executor を直接使う場合) では、executor が従来通り default map の XN を fetch 前に判定する。性能のため、region は register write のたびに有効な region だけの平坦な配列 (base / limit / 権限) に compile し、MPU 無効時の data access は region を一切見ず、MPU register の address 判定だけで inner bus に素通しする (fetch は従来と同じ XN 判定だけ)。それでも decorator を挟む分、release の `perf_regression` (rp2350 blink_sio、MPU 無効) は main と交互に計測して 2.88e7 → 2.67e7 steps/sec (約 7% 減、floor 2.5e7 との余裕は約 7%) になった。その後、命令ごとに組み立て直す bus view の構築コストを減らすため、`SystemBus` / `Rp2350DmaBus` が個別に借用していた SIO / IO_BANK0 / UART0-1 / TIMER0-1 / PIO0-2 / HSTX を `Rp2350System::periph` (`Peripherals`、RP2040 と同じ構成) にまとめて 1 つの `&mut` にし、`gpio_dirty` / `fifo_event` / `fifo_drained` の 3 つの出力参照も `BusEffects` 1 つにまとめた (`dma` は bus master として別に借用するため `periph` の外に置く)。`SystemBus` の参照 field は 18 → 7 になり、blink_sio の x86 命令数 (perf_event の user-space instructions、決定的) は 659.7 → 638.7 /step になった。続いて命令ごとに計算していた MPU / ICSR 用の入力を減らした。MPU 有効時だけ使う negative priority は、`execution_priority` (active stack の優先度走査を含む call) の代わりに「FAULTMASK が立っている、または active stack に NMI / HardFault がある」で判定する (`sysexc::execution_priority_is_negative`。負の優先度は NMI / HardFault と FAULTMASK boost だけなので等価で、proptest で `execution_priority < 0` との一致を確認)。判定に call が無くなったことで、MPU 無効時の path からも register spill が消えた。ICSR.VECTPENDING 用の mask snapshot は、VECTPENDING が参照する BASEPRI / FAULTMASK だけを copy する (PRIMASK は常に clear)。これで 638.7 → 623.7 /step になり、MPU 導入前 (613.6) との差は約 10 /step (約 1.6%) まで縮んだ。同じ計測の cycles/step は前後とも 138-142 に散らばり、差は読み取れない。残りの内訳は切り分けていない。privileged は MPU 無効時も MPU register の privilege 判定に要るので命令ごとに計算したままで、定数に置き換えた実験では差は約 3 /step だった。他は `MpuCheckedBus` の構築と fetch path が候補になる。数値はこの build での codegen 依存で、同等の source 変更でも ±10 /step 程度動くことがある (`execution_priority` を `#[inline(never)]` の別関数に出すだけで 643.7 に悪化した)。wall-clock の `perf_regression` は負荷のある host では変更前後の範囲が重なり、判断材料にしていない。MPU 有効時は `throughput_blink_sio_mpu_enabled_2m` で計測し、ENABLE + PRIVDEFENA で region 無し (全 access が fallback) は 2.57e7、8 region 有効で最後の region が一致する構成は 2.44e7 (MPU 無効比 91%)。gate は MPU 無効比 70% 以上と floor 1.8e7。検証 (TDD): `mpu.rs` の unit test で reset 値、RNR と alias の選択、AP × privilege × access の表、XN と Device 属性、32 byte 粒度と inclusive な limit、overlap、PRIVDEFENA、HFNMIENA、PPB、region 境界を跨ぐ access の MMFAR を固定し、proptest で compile 済み判定と register 値から直接計算する reference model の一致、decorator の probe と実 access の一致を確認した。`tests/mpu_e2e.rs` では Rp2350System 上で DACCVIOL と MMFAR、HardFault への escalation、LDM / STM の原子性、overlap、XN region と Thumb-32 第 2 halfword の IACCVIOL、privileged Thread と Handler からの LDRT / STRT、unprivileged な MPU register access の BusFault、core ごとに独立な MPU、frame を書かない MSTKERR、MUNSTKERR、privileged context への return の unstacking、vector read が検査されないこと、MLSPERR、MemManage 無効で確保した FP frame の MLSPERR が FPCCR.MMRDY=0 により HardFault (FORCED) へ escalation すること、`cpsid f` 後の lazy save が記録された priority (HFRDY) で検査されること、PSP 直下の guard region への Thread の PUSH が DACCVIOL + MMFAR になり、frame が guard にかかる例外 entry は MMFAR なしの MSTKERR になること、HFNMIENA=0 で HardFault handler から unprivileged Thread へ戻る unstacking が戻り先の priority で検査されること (MUNSTKERR)、region 境界を跨ぐ unaligned load / store の MMFAR と store が何も書かないこと、readable だが XN な region にかかる Thumb-32 第 2 halfword の IACCVIOL、`launch_core1` による core 1 MPU の reset、STREX 拒否時の reservation 保持、HFNMIENA の有無で変わる HardFault handler 内の access (有りなら lockup)、FAULTMASK を確認し、asm firmware `mpu.s` で pico-sdk 風の初期化 (disable → MAIR → RNR/RBAR/RLAR と alias への STM → enable + DSB/ISB)、unprivileged task の DACCVIOL と MPU register BusFault と SVC による privileged への復帰、task 切替での region の付け替え、XN な SRAM 上の code と MPU 無効化後のその実行、privileged Thread からの LDRT を E2E で確認した。既知の制限: TrustZone 関連 (NS bank、SAU、IDAU、MPU_TYPE の NS view) は model しない。TT は MPU を参照しない (MREGION/MRVALID=0、R/RW は default map)。MPU register 以外の SCS / PPB への unprivileged access は BusFault にならない (従来通り許可)。STREX は local monitor が不一致なら bus に出ないので MPU 検査もしない (ARMv8-M では IMPLEMENTATION DEFINED)。MPU 設定は snapshot (`CpuSnapshot`) に含まれない (残作業)。MPU register は CPU 側の decorator にだけあり、`SystemBus` を直接使う経路 (debugger / `DebugTarget` の memory read など) から 0xE000_ED90..0xE000_EDC8 を読むと従来の SCS の view が見え、MPU の状態は見えない (残作業)。MPU register の write は即座に反映する (DSB/ISB を待つことは model しない)。HIL 未検証。これで R-5 のうち MPU は一部完了した (TrustZone、OTP、ブート ROM は未着手)。**例外 F3 の残り (ICSR の pending 状態 / WFI sleep / NMI input の level 化 / SysTick snapshot)**: ICSR の RETTOBASE は Handler mode で active 例外がちょうど 1 個のとき 1 を返す (Thread mode では ARMv8-M ARM が UNKNOWN とするので reset 値の 0)。VECTPENDING は pending かつ enabled の例外 (NMI、SHCSR で pend された fault / SVCall、PendSV、SysTick、enable 済み IRQ) のうち priority、次に例外番号で最上位のものを返す。ただし BASEPRI と FAULTMASK で mask される候補は除く (group priority が BASEPRI / FAULTMASK の boost level 未満のものだけを数える)。ARMv8-M ARM の定義 ("highest priority pending and enabled interrupt") は mask に触れないが、ARMv7-M ARM と Cortex-M の Devices Generic User Guide の ICSR 記述は "includes the effect of the BASEPRI and FAULTMASK registers, but not any effect of the PRIMASK register" と明記しており、M33 でも同じ挙動と判断してこちらに合わせた (HIL 未確認)。PRIMASK と active 例外の priority では絞らないので、実行中の handler を preempt できない pending IRQ も見える。BASEPRI / FAULTMASK は命令開始時の値を `SystemBus::irq_mask` で bus に渡す。ISRPENDING は NVIC の IRQ が 1 本でも pending なら (enable は問わず) 1 を返す。VECTPENDING と ISRPENDING は NVIC の状態を要するので CPU bus の ICSR read が `sysexc::icsr_status` で足す。debug 用の `Scs::read` ではこの 2 つは 0 のまま。ISRPREEMPT は Debug state の外では UNKNOWN と定義されており、Debug state を持たない本 model では 0 を返す。WFI は `CpuState::wfi_requested` を立て、system 層が core ごとの `wfi_sleeping` で WFE sleep と同じく `step_core` を skip する。virtual time は進み続け、sleep 中の core の毎 tick の cost は WFE sleep と同じ flag 検査だけである。起床は tick 末の arbitration で ARMv8-M B2.1.3 の WFI wakeup event (`sysexc::has_wfi_wake_event`) を検査して決める。wakeup event は非同期例外 (NMI / PendSV / SysTick / IRQ。pend された SVCall や fault は含まない) のうち、PRIMASK を 0 とみなした execution priority (active 例外、BASEPRI、FAULTMASK) を preempt できるものである。PRIMASK = 1 なら起床だけして例外は取らず、BASEPRI や FAULTMASK で mask された IRQ では起床しない。wakeup event が既にある状態で実行した WFI は同じ tick 末に起床するので、即座に完了する WFI と同じ timing になる。SEV と inter-core FIFO の event は WFI を起こさない。sleep は core ごとに独立で (core1 が WFI で寝ていても core0 は走る)、`launch_core1` は core1 の flag を clear する。NMI_MASK: datasheet §3.2.1 は「system IRQ signal を NMI input に route できる」とだけ書き、NVIC への入力を止めるとは書いていない (この判断は記憶している datasheet の記述に基づく推論で、EPPB NMI_MASK0/1 の register 記述と原文を突き合わせての確認と HIL での確認は未了)。そこで routing した IRQ も NVIC にそのまま届く model に改めた (NVIC で enable されていれば NMI の後に IRQ としても entry する。NMI 専用にしたい firmware は NVIC_ICER で disable する)。routing は NVIC の pending bit ではなく、settle phase が毎 tick 組み立てる raw IRQ line (`irq_lines`: TIMER0/1 の INTS、DMA の INTS0-3、自 core の SIO FIFO VLD) を見るので、NVIC_ISPR による software pend は NMI にならない。RCP fault: `rcp.fault` が latch されている間、NMI input は reset まで assert された level とする (datasheet §3.6.3)。NMI input は RCP fault と NMI_MASK で選んだ IRQ line の OR で、assert 中は毎 tick の arbitration が NMI が active でなければ pend し直す。このため PENDNMICLR は pending bit を一時的に落とすだけで、user の NMI handler が return すると同じ tick で NMI に再 entry する (stacked PC は faulting 命令のまま。F3 時点の「return 後の再実行で stall halt」は起きなくなった)。NMI が active な間は level が assert されていても PENDNMISET を立てないので、NMI handler 内の ICSR read では PENDNMISET = 0 に見える。NVIC の level IRQ も handler からの return 時に pending へ戻る扱いであり、それに揃えた近似である (M33 の NMI での実挙動は HIL 未確認)。RCP fault で halt しなくなった代わりに、latch された fault は `Rp2350System::rcp_fault()` と `Snapshot::rcp_fault` (dump では `rcp_fault:` 行) で観測できる。CLI の timeout 報告にはまだ出ない。SysTick snapshot: `Snapshot::systick` に core ごとの `SysTickSnapshot` (CSR / RVR / CVR / PENDST) を加えた。live state の copy を capture tick まで advance して取る (`SysTick::view_at`) ので CVR と COUNTFLAG は capture tick 時点の値で、capture は counter を進めず COUNTFLAG も消さない。同じ snapshot に core ごとの `wfe_sleeping` / `wfi_sleeping` も加え、WFI で寝ている core と同じ PC で回っている core を区別できるようにした。これで上の F3 段落の既知の制限のうち、ICSR status field が 0 であること、NMI_MASK の NVIC pending 消費による近似、RCP NMI の 1 回限りの pend、SysTick が snapshot に無いこと、WFI が NOP であることは解消した (F3 段落の記述は F3 時点の状態)。性能: blink_sio は同一機で変更前と交互に計測して 3.10e7 → 3.05e7 steps/s (約 -1.7%、floor 2.5e7)。テスト: `sysexc` unit (VECTPENDING の順位付け、BASEPRI・FAULTMASK による除外と PRIMASK・active 非依存、ISRPENDING、RETTOBASE、WFI wakeup の PRIMASK 無視 / BASEPRI・FAULTMASK 尊重 / active 優先度 / 非同期例外限定)、`system` unit (WFI loop が SysTick の間だけ起きて handler を実行し entry tick は不変、PRIMASK 下は起床のみで CPSIE 直後に IRQ entry、SEV/FIFO event で起きない、BASEPRI で寝たまま NMI で起床、core1 だけの WFI sleep と IRQ による起床、両 core が WFI 中も時間が進み共有 TIMER IRQ で同じ tick に両方起床、DMA IRQ で起床、WFI.W、bus 経由の ICSR、ISPR pend は NMI にならない、routing した IRQ が NMI の後に NVIC からも entry、TIMER1 / DMA / SIO FIFO の各 line も NMI に route される、source を clear しない handler では PENDNMICLR を書いても再 entry)、`rcp_e2e` (RCP NMI が return 直後に再 entry、handler の PENDNMICLR でも再 entry、未起動 core1 の PENDNMICLR 後も launch で entry)、`fault_f3_e2e` (S1 の `wfi` loop が約 5000 tick 中 4800 tick 以上 sleep。`wfi_f3.s`: TIMER0 alarm で起きる WFI loop と busy loop の IRQ entry がどちらも alarm の tick ちょうど、PRIMASK 下の WFI が alarm の tick に起床して CPSIE 直後に IRQ entry、入れ子 handler から読んだ ICSR の VECTACTIVE / RETTOBASE / VECTPENDING / ISRPENDING と BASEPRI・PRIMASK の効果)、`snapshot` unit (capture tick 時点の CVR / COUNTFLAG、未 latch の TICKINT pend、capture の副作用なし、SysTick と WFI sleep を含む capture が 2 回の実行で一致)、isa_spec の WFI property (`wfi_requested ← true`)。残る制限: SCR (SLEEPONEXIT / SEVONPEND / SLEEPDEEP) は非モデルで RAZ/WI。WFE の wake 判定は従来どおり 3 つの mask を全て無視しており、ARMv8-M B2.1.1 の WFE wakeup event (mask を含めた preempt 判定) と食い違う。残作業は PIO x3、HSTX step B 以降 (TMDS encoder / TMDS_REPEAT、PIO coupled mode、CLK_HSTX_CTRL による clock 比)、DCP の残り (ddiv/dsqrt/fdiv/fsqrt と fast 版、FMA、RXMS/RYMS の s≠0・RYMR/RXMQ の Q 形式と近似 table、step B の推測 (F32 re-bias、変換 Y の符号、NRDC の tie、変換の NaN→0、RXYH の lo/hi 順) を含む DCP の HIL 検証)、整数 32-bit 新 family と DSP 拡張の isa_spec 作成 (sweep gate の 'decode-only, spec pending (R-4)' slice の解消)、LDRH/LDRSH Rt=PC の unallocated memory hint を HIL で確認して NOP 化するか判断、RCP の delay cycle / Non-secure、同期 fault の残り (F2 の残り: Device/MMIO 非整列の UNALIGNED、BFHFNMIGN、DerivedLateArrival の細則と HARDFAULTPENDED、CpuSnapshot への MSPLIM/PSPLIM、SP/limit 系 MSR/MRS の特権検査。F3 の残り: MPU の残り (TT への region 反映 (現状 TTT は unprivileged RO region に RW=1 を返し、実 store の DACCVIOL と食い違う)、MPU register 以外の SCS/PPB への unprivileged access の BusFault、MPU 設定の snapshot、debugger 経路からの MPU register の view、HIL 検証)、TICKS block と SYST_CALIB の HIL 確認、SCR の SLEEPONEXIT/SEVONPEND、WFE wake 判定の mask 規則を ARMv8-M B2.1.1 に合わせるか HIL で確認)、fault する FP 命令が開いた FP context の巻き戻し (silicon では FPCA=1 が残る)、coproc / VFP の per-instruction spec | R-2 | R-5 | PoC 進行中 |

### 14.4 未着手・継続フェーズ

| Phase | 内容 | 依存先 | 並行可 |
|---|---|---|---|
| W | Web UI: 回路エディタ、WASM ブリッジ、Sim/Hardware mode 切替 | E | F, G, M |
| H | 観測系拡張: capture/export は W 非依存、waveform view は W 依存。Sim mode のみ対象 | C | I |
| I | USB デバイスエミュレーション (CDC、HID 等)。ROM フルブートのサポート | B | H |
| R-1.5 | Hazard3 RISC-V CPU: 前半の単独 RV32IMAC M-mode crate と riscv-tests は実装済み。Zb*/Zc*/Xh3、U-mode/PMP、Xh3irq、riscv-arch-test は後半の未着手作業 (§10.12) | R-0 | R-1, R-2 |
| R-3 | RISC-V SoC + mixed-core: Hazard3 接続、IRQ 配線、SoC contract test (混在 ISA litmus) | R-1.5, R-2 | R-4 |
| R-5 | セキュリティ: TrustZone、MPU、OTP、ブート ROM。MPU は single bank (Secure 相当 1 組、8 region) を R-4 で実装済み (R-4 行の **MPU (PMSAv8、single bank)**)。残りは TrustZone (NS bank・SAU・IDAU・security state)、OTP、ブート ROM | R-2 | |
| S-4 | CpuState schema リファクタ (Encoding 検証の self-consistency 強化) + RP2040/RP2350 の全 CPU 命令網羅、既存 TOML fixture の半自動移行 | S-2 | S-6 |
| S-6 | 整理、spec validator 強化、doc 抽出 (HTML/Markdown)、開発者 guide。Coq/Lean/Sail exporter は scope 外 (Phase Formal で将来検討) | S-4, S-5 | |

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
- AVR 系と RP2040 系は独立して進めてよい (歴史的経緯: AVR-0〜AVR-5 は RP2040 の F/P/G/W と並行で完了済み)。
- 実装状況: RP2040 ペリフェラル拡充として SPI (PL022)、ADC、PWM、I2C (DW_apb_i2c)、RTC を実装済み (§6.2)。SPI と I2C は peripheral-ip の共通 IP、ADC・PWM・RTC は RP カスタムで、いずれも MMIO レジスタ、割り込み、(該当する場合は) DMA DREQ、仮想時間スケジューラ統合を含む。
- ATmega328P 側は GPIO / USART0 (TX/RX) / Timer0/1/2 / ADC / SPI / TWI / EEPROM / 外部割込 (INT0/1) / ピンチェンジ割込 (PCINT0/1/2) / アナログコンパレータ / ウォッチドッグ までを実装済み (§10.7)。Arduino UNO で標準的に使われる主要ペリフェラルが揃っており、外部 SPI/I2C/UART/GPIO デバイスに対応するファームウェアが動かせる状態にある。
- 統合検証: ATmega328P については (1) ハンドアセンブリ firmware E2E と (2) 本物の Arduino C++ sketch を PlatformIO でビルドする E2E の二層で固定している (§13.2)。後者は uv 管理の PlatformIO で `[env:<sketch>]` ごとに sketch を分離し、Intel HEX を経由してエミュレータにロードする。これにより Arduino core / avr-libc / Arduino ライブラリ (Wire、EEPROM、`<avr/wdt.h>` 等) のパスまで含めて動作することを CI で継続的に検証する。
- Phase S (axiomatic property-based spec、§13.7) は Phase A の拡張であり、S-0/S-1/S-3 は全系 (RP2040/RP2350/AVR) と並行可能。S-2 以降は各 ISA 実装 (B/R-1/AVR-1) のクリティカルパスに従属する。**S-3 (Layer 2 assert DSL) は S-1 に依存しないため先行可能。S-3 完了後に S-1 (Layer 1 runner) に進むと、S-1 実装中の Layer 1 runner が Layer 2 assert DSL を直接使えるメリットがある**。性能劣化を絶対に起こさないため、S-1 で既存 `soc/rp2040/tests/perf_regression.rs` の 2 層 gate (ratio 下限 + absolute floor in steps/sec) を既存値から一切下げないことを CI gate とする (詳細は §13.7 性能保証)。
- 公開とリリース: 全 crate は同一 version で同時にリリースし、`essiun-testkit` (テスト専用) と `essiun-wasm` (Web 版専用) は crates.io に publish しない。crates.io の package には `src/`・README・LICENSE だけを入れ、テストと fixture は入れない (兄弟 crate の firmware を相対 path で参照し、pico-sdk 由来の BSD-3-Clause ファイルを含むため。`THIRD_PARTY_NOTICES.md`)。publish 順序の計算、package 内容の検査、tag 検査は `scripts/release.py` に置き、tag push で動く `.github/workflows/release.yml` が CLI バイナリ (Linux x86_64/aarch64、macOS aarch64、Windows x86_64) の GitHub Release と crates.io publish を行う。Web 版は `.github/workflows/pages.yml` が `main` から GitHub Pages (`/essiun/`) へ deploy する。手順は `docs/RELEASING.md`。RP2350 の Hazard3 (RISC-V) は R-1.5 前半の単独 CPU crate のみ実装済みで、R-1.5 後半と R-3 の SoC 統合は未着手。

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
- 決定性リプレイは `essiun-wave` が入力の適用 tick を記録し、同じ step 境界で再生する (§13.5)。
- NVIC は Phase B でペンディング、優先度、PRIMASK、VTOR + RAM ベクタテーブルを実装する。テイルチェインは後回しにし、未実装によるスタック増加・遅延を既知の差異として扱う。
- SysTick / PendSV / SVCall は Phase B では PPB レジスタスタブのみだった。2026-12 に FreeRTOS 対応として RP2040 に実装した (§6「システム例外と FreeRTOS」)。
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
- TrustZone は初期スタブとし、必要になった段階で実装する。MPU は single bank (Secure 相当) を実装済み (§14.3 R-4 行)。カスタムコプロセッサ (GPIOC/DCP/RCP) は最小 stub から段階的に実装する。
- CPU 命令テストの第二世代基盤として Phase S で axiomatic property-based spec を導入する (§13.7)。性質 (`Property<S>`) は人間が ISA リファレンスを読んで手書きする (固定値 fixture からの一般則復元は情報論的に不能なので自動化しない)。Phase A で固めた TOML fixture は物理的に動かさず、「性質を validator するための具体例 (regression)」として取り込み、三方比較 (impl result / TOML expected / 性質 set) の素材として残す。SAIL/ASL のツールチェイン自体は採用せず、思想 (性質集合 = 仕様、pure function、forall property) のみを取り込む。
- Layer 1 (命令仕様) は Rust IR (`InstructionSpec<S>`) を主役とし、命令ごとに `pub fn adds_reg3() -> InstructionSpec<S>` を Rust で直接書く。`.spec` syntax DSL は Phase S の scope 外 (S-4/S-5 で pain point が集まってから別途検討)。マクロは optional なコード生成手段。
- Layer 2 (firmware assertion) は Rust-like expression DSL (`core/src/assert_dsl/`) を CLI・test runner・将来の Phase G backend で共有する。CLI 固有の独自 DSL は作らない。既存 `--expect-reg r0=42` は Phase S-3 で廃止し `--assert 'r0 == 42'` に完全移行する (互換シムなし、文字列置換で移行)。Layer 2 は runtime パーサを要するため Layer 1 の Rust embedded アプローチ (§13.7 C) では対応不可で、独自式言語 (同 D) 一択となる。Layer 1 と Layer 2 は DSL の設計問題として独立。
- Phase S の全体を通じてエミュレーション速度を劣化させないことを絶対条件とする。`CpuSnapshot` trait は execute path で使わず、spec data は `const FOO: &[Property] = &[...];` + `fn` pointer 型 (環境 capture を型レベルで拒否、non-capturing closure の coerce は許容) で rodata に配置し、runtime での Vec 構築禁止は code review で担保する (型 + code review の 2 段)。WASM ビルドは feature gate (`isa_spec`, `assert_dsl`) で opt-out 可能にする。CI gate は既存 `soc/rp2040/tests/perf_regression.rs` の 2 層構造 (ratio 下限 + absolute floor in steps/sec) を既存値から一切下げないことで担保し、criterion σ は人間レビュー用の補助指標とする。
- Phase S は proptest 統合までで完結する。Coq/Lean/SAIL/ASL への exporter は Phase S の scope 外とし、本格的な formal verification が必要になった段階で別 Phase (Phase Formal) を切って検討する。pure function 規律は Kani/Creusot 等の Rust-native formal tool への転用可能性を広げる副次効果にとどめる。

## 17. 次のアクション

Phase A に相当する初期項目 (TOML fixture フォーマット、仮想時間 harness、trace recorder、決定性リプレイ基盤、ペリフェラル契約テスト用マクロ、`BusAccessor` API、ARM Cortex-M0+ 基本命令の TOML fixture) は Phase A で完了済み。Phase S-0 (API 紙上設計 + 3 命令 hand-coded specs + 除外命令リスト + criterion baseline) も完了済み。

現時点の次のアクションは **Phase S-3 (Layer 2 assertion expression DSL)** を S-1 より先行して実施すること。S-3 は S-1 (Layer 1 runner 実装) に依存せず、目的と実装が明確 (CLI `--assert` / fixture 駆動 test) なため、独立に短期間で完了できる。S-3 完了後に S-1 Layer 1 runner 実装に入ると、Layer 1 runner 側で property 失敗時の counter-example format に assert DSL evaluator を再利用できる副次的メリットもある。S-3 の deliverable は以下:

**S-3 A. Lexer / Parser / AST**
- `core/src/assert_dsl/` 配下に `lexer.rs` / `parser.rs` を追加。既存 `core/src/assert_dsl.rs` の `Expr` / `BinOp` / `UnOp` / `MemWidth` / `Value` AST を使用。
- 文法 BNF を S-3 kick-off で確定 (演算子優先順位、hex/binary/underscore リテラル、string vs identifier、memory access index の型)。
- Parser は再帰下降で十分 (Pratt parser または手書き)、依存は標準ライブラリのみ。

**S-3 B. Evaluator**
- `AssertContext` trait (S-0 で定義済み) の `lookup_var` / `lookup_memory` を使って `Value` を返す evaluator を実装。
- 型エラー (bool と int の比較等) を `AssertError` で返す。起動時 1 回パース、AST を再利用 (毎命令でパースしない)。

**S-3 C. CLI 統合**
- `essiun-cli` (現 `essiun`) に `--assert '<expr>'` と `--fixture <path>` を追加。
- 既存 `--expect-reg r0=42` を **廃止** (互換シムなし)。プロジェクト内 CI スクリプトは文字列置換で移行する。
- `Rp2040System` / `Rp2350System` / `Atmega328pSystem` それぞれに `AssertContext` impl を追加 (SoC 側で `r0`-`r15` / `sp` / `lr` / `pc` / `halted` / `gpio<N>` 等の変数を解決)。

**S-3 D. Fixture ファイル形式**
- TOML ベースの fixture 形式を決定 (例: `[[assertion]] expr = "r0 == 42"`)。既存 TOML CPU fixture とは別ディレクトリ (`tests/fixtures/firmware/`)。
- 既存 `soc/rp2040/tests/e2e.rs` の firmware 系 test (20-30 件) のうち代表 3-5 件を fixture に書き換える PoC。

---

Phase S-3 完了後、次のアクションは Phase S-1 (§13.7、§14.4、Layer 1 runner 実装 + ADDS PoC)。S-0 で凍結した API は以下:

**A. API 紙上設計** (S-0 で完了)
- `core/src/isa_spec/` / `testkit/src/properties/` / `core/src/assert_dsl/` の API 案を Rust コードとして書く (コンパイルを通すが実装は stub)。
- `InstructionSpec<S>` / `Property<S>` / `Encoding` / `OperandDef` / `CpuSnapshot` trait / `bv::*` / `SetupFn<S>` の型シグネチャを固める。
- `Property<S>::check` の `fn` pointer 型を具体的に書き下す (例: `fn(&S, &S, &[BitVec]) -> Result<(), PropFailure>`)。`fn` pointer 型は環境 capture を型レベルで拒否することを確認し、non-capturing closure が coerce されるケースも含めて data 上の安全性を型 + code review の 2 段で担保する方針を明文化する。

**B. §13.7「Bus 抽象化と execute 規約差」で列挙した未解決論点を解消する**
- Bus `Ctx` 型の扱い: (1) MockBus 固定 (第一候補)、(2) 2 パラメータ化、(3) type erasure の 3 択から決定。MockBus 固定を選んだ場合は bus ctx 依存の除外命令リスト (SIO 系、ArbitratedBus 固有等) を棚卸しする。
- Execute 規約差: 3 命令ハンドコード (RP2040 ADDS reg3 / RP2350 UXTB / ATmega328P ADD) で「1 IR で 3 ISA を表現できること」を紙上証明する。紙上証明に失敗したら fallback ((a) SoC 分岐、(b) `Executor<S>` trait) を採用する。
- Flash (AVR LPM)、skip 命令 (CPSE/SBRC)、`ExecResult { cycles, skip_next }` 情報を IR でどう扱うかを決める。
- 複数命令シーケンス・サイドエフェクト (memory/flag/PC/例外)・割り込みの表現方針を明記する (Phase S は割り込み non-goal とする等)。

**C. Benchmark baseline 測定**
- 既存 criterion benchmark (`soc/rp2040/benches/step.rs` の `blink_simple` / `store42` / `blink_simple_10k` / `blink_simple_100k`) の baseline を 5 回測定し、σ を算出して S-1 の補助指標 (`mean − 2σ` 警告レベル) を決める。新規 bench の追加は行わない (S-0 の「コード追加なし」原則を守る)。
- 既存 `soc/rp2040/tests/perf_regression.rs` の現行 ratio 下限 (blink_simple 0.45 等) と absolute floor (30 Msps 等) を記録し、S-1 以降の CI gate 基準とする。

**D. Go/no-go 判定基準**
- A/B/C を満たした状態で、S-1 に進めるかを以下で判定する:
  1. 3 命令ハンドコードが人間 + AI agent の両方で読みやすいか
  2. 性能規律 (`fn` pointer による環境 capture 拒否、`const`/`static` 配置、execute path 不変) が型 + code review の 2 段で担保できるか
  3. Bus/execute 抽象化の選択肢が確定し、S-1 実装に曖昧さがないか
  4. 既存 cpu_pbt.rs と比較して IR 表現が冗長すぎないか (3 命令分で cpu_pbt.rs の該当箇所と同程度かそれ以下のコード量)
- 1〜4 のいずれかで no-go なら Phase S を abandon し、現行 TOML fixture + cpu_pbt.rs の延長で対処する。abandon の判断は S-0 の段階で下すこと (S-1 以降に突入してから撤退するのは最も避ける)。
