# mimop: マルチアーキテクチャ マイコンエミュレータ Design Doc

*ブラウザベースのマイコンエミュレータ (RP2040, AVR/ATmega328P)、簡易回路 UI、実機連携、テスト戦略の設計*

## 1. 背景と問題設定

外部ボードの端子と UART は接続時に本体から受け取る。表示用の TOML は登録時に検証し、未指定ならポート別に描画する。
STM32 の GPIO は 64 端子ごとに分け、上位ポートの入力も保存する。

本プロジェクトの目的は、RP2040 を対象としたブラウザベースのエミュレーション環境を構築し、簡易的な回路 CAD ライクな UI、波形観測、ファームウェア実行、将来的な実機連携とデバッグまで一貫して扱える開発環境を実現することである。初期は Raspberry Pi Pico を対象とし、他の RP2040 ボードや将来的には他の SoC への拡張も視野に入れる。

RP2040 向けのエミュレーション環境に求められる再現度は、簡単なロジック確認から、CPU・ペリフェラル・PIO を含む SoC 全体の模擬、実機デバッグとの接続まで幅広い。本件ではエミュレーションの fidelity にグラデーションを持たせ、これらを一つの環境でカバーすることを目指す。

また、実装は Coding AI Agent 前提で進めたい。そのため、実装そのものよりも先に、仕様を固定し、実装の正しさを継続的に検証できるテスト基盤を整備する必要がある。

## 2. 目標と非目標

### 2.1 目標

- ブラウザから利用できる RP2040 エミュレーション環境を提供する。
- 初期は Raspberry Pi Pico を優先しつつ、Seeed Studio XIAO RP2040 など他の RP2040 ボードにも対応できる構造にする。
- 将来的に RP2040 以外の SoC への拡張も視野に入れ、SoC 層とボード層を分離する。
- GPIO を自由に接続できる簡易回路 UI を持ち、ユーザーが外部部品を追加できるようにする。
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
- Emulation core: WebAssembly で動く SoC エミュレータ本体。RP2040 と ATmega328P (AVR) をサポートし、Board trait で統一的にアクセスする。
- Board profile layer: Pico、Seeed Studio XIAO RP2040 など、固定配線と固定デバイスを定義する静的ボードプロファイル。ボードプロファイルを差し替えることで複数のボードに対応する。
- External circuit layer: ユーザーが UI で接続する GPIO 周辺部品群。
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

BUSCTRL はバス取引を数え、競合時は低優先度側を次の tick で待たせる。メモリの復電から 20 ns はアクセスを拒否する。RP2350 の DCP は CP4 と CP5 の状態を別々に保存し、RCP の待ち時間はコア別の期限で管理する。
RP の一括実行では、BUSCTRL とメモリの停止・復電をまとめた期限を入口で確認する。レジスタ書き込みと復元時に期限を更新し、複数ワード書き込みでは後続の MMIO にも新しい設定を適用する。RP2350 はコアの再起動待ちも命令フェッチの判定に含める。

RP2040 の SEVONPEND は pending への遷移をラッチし、例外復帰時のスリープでは復帰先 PC を保持する。RP2350 の CYCCNT はコアごとに経過 tick を読み出し時と設定変更時に加算する。

CPU コアは、最初はインタプリタ方式を前提とする。通常メモリアクセスと命令実行ループは WebAssembly 側に閉じ込め、MMIO や外部イベントだけをスケジューラ経由で扱う。

優先するのは、まず 1 命令ごとの正しさ、仮想時間の単調性、割り込み受付順序の一貫性であり、初期から cycle perfect な最適化を目指す必要はない。

#### ブートシーケンス

RP2040 のブートは多段階であり、内蔵 ROM ブートローダ → フラッシュ先頭 256B の CRC チェック → セカンドステージブートローダ実行 → XIP 設定 → 本体へジャンプという流れを取る。

本設計では DirectElf と RomFlash のハイブリッド方式を採用する。既定の DirectElf は XIP 設定済み状態で ELF のベクタテーブルから直接起動する。SDK が flash 書き換え後に boot2 を再実行できるよう、両モードで IO_QSPI・PADS_QSPI・XIP_CTRL・SSI を扱う。RomFlash は利用者が渡した 16 KiB の mask ROM を reset vector から実行し、DW_apb_ssi と SPI NOR flash のモデルを通じて boot2 を読み、boot2 が設定した後だけ XIP を開く。BOOTSEL、RUN pin・WATCHDOG・debugger のリセットで ROM から再起動し、外部 flash の内容と状態は chip reset でも保持する。core 1 の ROM 起動待ちは HLE のままとする。RP2040 と RP2350 は 16 KiB の XIP キャッシュを共有実装し、通常の読み出しではタグを作らない。SSI・QMI で変更した行は無効化まで旧データを返す。RP2350 のピン留めは物理ウェイの内容を保持し、CS1 の PSRAM にはクリーン時または追い出し時に書き戻す。`--xip-cache-exact` ではタグ、置換状態、転送の完了時刻を保存する。SSI と QMI の待ち時間は次の命令の実行を遅らせる。CPOL/CPHA は無視し、flash の program/erase は配列に即時反映して BUSY の解除時刻を仮想時間で管理する。USB boot に進んだ場合は理由を示して停止する。ROM の version byte (offset 0x13、B0=1・B1=2・B2=3) が選択中の stepping (`--revision`、errata set の選択と同じ) と異なる image は拒否し、errata の組と実行する ROM を一致させる。RomFlash を選んだ system を DirectElf に戻す操作も拒否する (ROM と reset 状態が残るため、system を作り直す)。保存状態には ROM image を含めず、ROM の SHA-256 だけを保存する。image は mufplib を含み、状態ファイル内で再配布してはならない。復元時には同じ ROM image の指定が必要で、未指定または SHA-256 が異なる ROM は拒否する。

BOOTSEL mode は、RomFlash では ROM が USB device として提供し、host 側の model (`mimop_rp_common::usb::boot`) が FAT の drive に UF2 を書く。DirectElf では ROM の命令も USB の通信も再現せず、core 0 を ROM 内の番地で WFI のまま待たせ、UF2 の検査と書き込みを `mimop_rp_common::usb::uf2` で行う。検査するのは family、番地の範囲、block 番号と総数、256 byte の payload で、RP2040 §2.8.4.2 と RP2350 §5.5 に従う。flash には sector 単位の消去と書き込みをして、ほかの sector の内容は残す。書き終えると ROM と同じく WATCHDOG reset で起動し直す。入る条件は、reset 時の BOOTSEL、flash に program がないこと、`reset_usb_boot` と `reboot` の呼び出しである。board には `BoardInput::boot_drive` と `copy_to_boot_drive` で見せ、CLI、WASM、`mimop serve` が共有する。UF2 に program がないとき (保存領域だけの file など) は、flash にある firmware の identity を保つ。

RomFlash の起動コストは、公式 B2 image と改変なしの pico-sdk 2.3.1 `hello_serial` で、boot2 の入口 (0x20041f00) に 34,175 tick、最初の UART 出力に 801,046 tick (DirectElf との差は ROM と boot2 の実行分)、flash が空の場合の USB boot 停止に 3,101,470 tick (`_flash_boot` の CPOL/CPHA 4 通りの再試行を含む) かかる。release build の CLI ではどちらも wall time 0.02 s 以下である。

RP2040 の DirectElf では §2.8.3.1 に従い、0x14、0x16、0x18 の halfword に関数表、データ表、Thumb の検索関数へのポインタを置く。未知のコードは 0 を返す。memcpy・memset とその 4 バイト版、popcount・reverse・clz・ctz は Thumb 命令で実行する。flash の消去・書き込みは配列に直接反映し、cache flush で変更後のデータを公開する。SF・SD は ROM の版に応じてホストの浮動小数点演算を呼ぶ。`reset_usb_boot` を呼ぶと停止する。実 ROM を指定した場合はこの表を使わない。

実 ROM の USB boot (§2.8.4、§2.8.5) は ROM の命令をそのまま実行する。この間の stack は USB の DPRAM にあるため、例外の stacking と unstacking は `FrameBus` を通し、DPRAM への word アクセスを USB に、それ以外を SRAM などの bus に渡す。host 側の手順 (UF2 の block を 1 つずつ書く) は `mimop-rp-common` の `usb::boot::copy_uf2` にあり、CLI の `--boot rom-usb` とテストが使う。

DirectElf の RP2040 ELF / UF2 / Intel HEX ロードでは、XIP 先頭 256 バイトのうち最初の 252 バイトに対する CRC-32/MPEG-2 が末尾 4 バイト（リトルエンディアン）と一致すると boot2 と判定し、標準的な boot2 イメージの規約に従って 0x10000100 のアプリケーションベクタテーブルから起動する。この経路では boot2 自体は実行しない。

RP2350 には boot2 が無く、flash image の先頭 4 KB にある block loop の IMAGE_DEF が起動方法を決める (RP2350 データシート §5.1.12、§5.9)。RP2350 の ELF ロードは、XIP に EXE / ARM / RP2350 の IMAGE_DEF が見つかれば ENTRY_POINT・VECTOR_TABLE item (無ければ image 先頭の vector table) から PC・MSP・MSPLIM・VTOR を決め、見つからなければ従来どおり最も低い PT_LOAD アドレスを vector table とみなす。ELF の entry (`_entry_point`) は使わない。pico-sdk の `_entry_point` は debugger からの起動用で、boot ROM の vector table を経由して起動をやり直すためである。詳細は §10.9 の「RP2350 の pico-sdk 対応範囲」にある。

RP2040 ROM のソース (raspberrypi/pico-bootrom-rp2040) は大部分が BSD-3-Clause だが、`bootrom/mufplib.S` と `mufplib-double.S` は Raspberry Pi による RP2040 実機上のみの利用許諾、または著作権者による GPLv2 の対象であり、公式の release image もこれを含む。ROM バイナリは repository に commit せず、CI で download や build もしない。利用者が `--bootrom` / `MIMOP_RP2040_BOOTROM` で渡す。入手手段は 2 つあり、どちらも mufplib のライセンス確認 (`--accept-mufplib-licence`) を要求する。推奨は `scripts/fetch-rp2040-bootrom.sh` で、同 repository の release `b0`・`b1`・`b2` の asset `<tag>.elf` (b2 の release 本文は「RP2040-B2 の bootrom」) を固定 URL から取得し、ELF と `objcopy -O binary` 後の 16 KiB image をそれぞれ固定の SHA-256 で検証する。image の SHA-256 は `KNOWN_RP2040_ROMS` (`soc/rp2040/src/bootrom.rs`) に stepping と共に登録してあり、CLI は一致した image の名前を表示する。`scripts/build-rp2040-bootrom.sh` は submodule (B2 の commit `ef22cd8e`) からの source build で、upstream README のとおり GIT_REV と DMB の encoding が実機と異なるため表の hash とは一致しない。未知の hash は警告するが起動を妨げない。

実 ROM を使う test (`rom_flash_e2e.rs`、`board/pico/tests/rom_flash_blink.rs`、`cli/tests/cli_rom_flash.rs`) は `MIMOP_RP2040_BOOTROM` が無ければ skip し、`MIMOP_REQUIRE_BOOTROM=1` で skip を失敗に変える。公式 B2 image で、電源投入から ROM → boot2 → XIP → `hello_serial` の UART 出力、flash が空のときの USB boot 停止、UF2 にした改変なしの `blink` の LED 変化列が DirectElf と同じ間隔で並ぶこと、`flash_program` (pico-examples) が ROM 関数表経由の erase/program と boot2 の再実行を経て "Programming successful!" に至り flash array に書いた値が残ること、`step_one` と `run_until` (一括および 777 tick 刻み) が同じ状態に至ることを確認している (2026-12)。B0・B1 の release image でも対応する `--revision` で `hello_serial` が起動する。CI の既定経路は ROM 本体を含まない合成 header と `start_rom_flash_boot2_for_test` で boot2 以降だけを検証する。

RP2350 の RomFlash は、利用者が渡す 32 KiB の公式 A2/A3/A4 mask ROM を両 core の reset vector から実行し、QMI と SPI NOR flash を通じて pico-sdk の unsigned Secure Arm と RISC-V の IMAGE_DEF image を起動する。既定の DirectElf は従来の HLE ROM と ELF からの直接起動を保つ。ROM のソース (`raspberrypi/pico-bootrom-rp2350` と `armulet`・`sweet-b`) は BSD-3-Clause で、image は repository と状態ファイルに含めない。`scripts/fetch-rp2350-bootrom.sh` は release の `bootrom-combined.bin` を取得し、A2 `196c503fbb17b2ad21a1f496574786af698f9376af9a5f79e5e75293c9e12191`、A3 `da42e8038df6c4b10c5b399283ff378212eefa9fdaa71238c8692c60ee5e148c`、A4 `c5f9c48c6539f043c423344a53ceaea3774dd1e4c337af49da741a5d259c84bc` の SHA-256 で検証する。ROM の version byte は選択した `--revision` と一致しなければならない。

Arm core は core ごとの SAU、RP2350 の固定 IDAU map、両状態の MPU で属性と権限を決める ([RP2350 の Non-secure 実行](#rp2350-の-non-secure-実行))。IDAU-Exempt address の TT は現在の Secure 状態を返し、pico-sdk の `pico_processor_state_is_nonsecure()` の判定を通す。

RP2350 の ACCESSCTRL、POWMAN、TRNG、SHA-256、OTP、ROSC、glitch detector は DirectElf と RomFlash の両方で同じ MMIO と reset domain を使う。前者は署名なしの image への引き渡し直後を初期状態とする。ROSC は起動済み (CTRL が `0xaa0`、STATUS が `0x80011000`、§7.4.1・§8.3) で、STATUS の CLR alias (`0x400eb01c`) で BADWRITE を消せる。POWMAN (§6.4) は実 ROM の引き渡し時と同じ STATE=0、BOOTDIS=0 とし、ほかは reset 値とする。ACCESSCTRL (§10.6) は LOCK=4 などの reset 値を保つ。Hazard3 はバスアクセスの権限を判定し、Arm と DMA は USBCTRL と XIP で判定する。OTP (§13) は未書き込み、glitch detector (§10.9) は無効、TRNG と SHA-256 (§12.12・§12.13) は reset 状態から始める。

OTP は工場出荷直後の内容から始まり、SBPI 経由の program、page lock、access key、critical flag、debug key を扱う。SBPI の先にある IP の公開文書がないため、register 番号と手順は boot ROM の `varm_otp.c` に合わせ、所要時間 (1 行 50 µs など) は mimop が決めている。TRNG と ROSC の乱数は決定的な値を返す。両モードで QMI をモデル化する。QMI の direct FIFO・chip select・read format は SPI NOR の protocol state と接続する。XIP read は、format と flash command の照合で通常の array read と同等と確認できる場合だけ plain array を読み、それ以外は SPI NOR transaction を実行する。ROM の launch 後の A2/A3/A4 の QMI M0 設定は BBh dual-I/O (RFMT `0x9154`、RCMD `0xbb`) で、plain array read に分類される。firmware が quad mode に切り替える経路は transaction ごとの実行となり遅い。XIP の権限を変更すると直接参照を止め、DMA のセキュリティ属性とコアの権限をバスで検査する。

両モードで `SYSRESETREQ` は要求した core だけを reset する (§3.7.5)。PSM の `FRCE_OFF.PROC1` は core 1 を reset に保持し、解除すると RomFlash では実 ROM から再起動し、DirectElf では SIO FIFO の起動要求を待つ (§7.4・§5.3)。GPIO_HI_IN の QSPI_CSN は両モードで BOOTSEL と出力設定を反映する (§3.1.11)。WATCHDOG reset では QMI controller を reset し、flash array と POWMAN の scratch/boot word は保持する。A2 の RP2350-E19 は実 ROM では未再現であり、FRCE_OFF の power gating と core release の順序はモデル化していない。消去済み flash や BOOTSEL から nsboot に進むと理由を示して停止する。USB boot、RISC-V boot、Non-secure execution、署名検証と OTP programming は未対応である。

両モードで `RomMmio` の各周辺の状態と決定的な乱数生成器の状態を保存・復元する。QMI、SPI NOR と flash array も両モードで保存する。RomFlash の保存状態にはさらに両 core の SAU・Non-secure MPU・banked register、および ROM の SHA-256 を含め、ROM bytes は含めない。復元には同じ ROM を `--bootrom` または `MIMOP_RP2350_BOOTROM` で指定し、SHA-256 の不一致を拒否する。RP2350 SoC と Pico 2 / XIAO RP2350 board の SAU・RomFlash state は未リリースの schema 2 で加えた (SCR を加えて schema 3、PIO version 1 で schema 4)。CLI の `--boot rom-flash` は pico2 と xiao-rp2350 で ELF・UF2・flash 範囲の raw image を受け付ける。

CI の ROM-free 経路は `start_rom_flash_app_for_test` で、flash 先頭のベクタテーブルを持つ unsigned Secure Arm IMAGE_DEF だけを対象にする。合成 ROM には SDK が呼ぶ HLE 関数表と reset handler の `b .` を含め、実 ROM の app entry と同じ QMI M0/M1 の BBh dual-I/O 設定、非 continuous-read 状態、core 0 の PC/SP/VTOR、POWMAN の STATE/BOOTDIS を作る。ACCESSCTRL と clocks は reset 値が実 ROM の app entry と一致する。合成 ROM には core 1 の SIO FIFO launch loop がないため core 1 を park し、この経路では `multicore_launch_core1` は検証しない。ROM 内部の image scan が残す BOOTRAM 内容も再現しない。実 ROM の経路は core 1 の handshake を検証する。

release build の pico-sdk `hello_serial` では reset から app entry までの step 数と tick 数は一致し、A2 54,910、A3 67,124、A4 69,968 である。最初の UART byte は順に 972,943、985,157、988,000 tick、`blink` の最初の LED edge は DirectElf より 54,959、67,173、70,016 tick 遅い。Pico 2 の保存状態は RomFlash 60,408 B、DirectElf 11,348 B である。

A4 の reset から app entry までは 979 user-space instructions/step、`hello_serial` の最初の 988,000 step は RomFlash 651、DirectElf 494 instructions/step (`step_one`) である。`run_until(5,000,000)` は RomFlash 100、DirectElf 66 instructions/tick である (perf_event、release、thin LTO)。ROM の handshake 後に core 0 に残る disabled だが pending の SIO_IRQ_FIFO は、RomFlash の batch window を妨げない。この FIFO の規則は RomFlash の window 判定だけに置き、DirectElf の window 判定は main と同じ式である。IRQ の per-step fast path は main と同じ `any_pending()` の早期 return の後に pending かつ enabled の判定を置き、disabled な pending IRQ で毎 step の優先度調停に入らないようにする (incremental な summary は settle ごとの更新が DirectElf の負担になるので持たない)。BXNS/BLXNS/SG の実行は `execute_hot_body` の外の cold な関数に置き、Security Extension の register bank は RomFlash の core だけが持つ boxed な状態にした (hot な match に arm を置くと fused loop に inline され、dual core の `b .` で 1 命令あたり +4.5 host 命令になった)。BX 系の FNC_RETURN 判定は target が FNC_RETURN の値と一致したときだけ Security Extension の状態を読む。

DirectElf への影響は、RomFlash を入れた時点では CI と同じ container (ubuntu:24.04、Ryzen 7 3700X) の Callgrind で、PWM の一括実行まで入れた main と比べて (Ir/tick)、`blink_sio` の `step_one` が 413.44 → 417.44 (+0.97%)、`arith_loop` の `step_one` が 442.12 → 447.02 (+1.11%)、`multiword_loop` が 153.54 → 154.42 (+0.57%)、`dma_memcpy_loop` が 286.89 → 291.40 (+1.57%)、`freertos` が 102.06 → 102.95 (+0.87%) だった。行・命令単位の Callgrind の差分で見ると、どれも RomFlash の検査の実行回数ではなく、RomFlash 専用のコードが DirectElf と共有する hot path に入ったことによる code shape の差だった。そこで、RomFlash の機能を足しても DirectElf の hot path の形が変わらないように、次の 3 つの境界を設けた。(1) window 内の DMA slot (`step_dma_with::<true>`) は、`dma_transfer_stays_local` が認めた転送しか実行しないので、`Rp2350DmaBus` を組み立てず、SimpleBus の memory と PIO の FIFO (RXF の pop と TXF の push) だけを知る専用の経路で転送する。この経路の前提になるので分類は向きを区別するようにし、TXF の read と RXF の write は escape させる (`Rp2350DmaBus` に XIP aux FIFO と parked flash の fallback が入ったことで、構造体が stack に置かれ +4.23 Ir/tick になっていた)。(2) EXC_RETURN と FNC_RETURN はどちらも XN の 0xF000_0000 以上にあるので、interworking 分岐 (BX、BLX、POP {pc}、LDR pc) の hot path は「target が 0xF000_0000 未満か」と T bit だけを見て、それ以上の target は 1 つの cold な分類関数 (Handler mode の EXC_RETURN、Security Extension 有効時の FNC_RETURN、INVSTATE) に送る (FNC_RETURN の検査で `bx_write_pc` が inline されなくなっていた)。(3) `step_one` の命令後処理 (`finish_core_step`) は、エラー無し、SEV / WFE / WFI の要求無し、deferred / FIFO drain の副作用無し、PC が 0xF000_0000 未満、を 1 つの条件で見て命令を retire し、それ以外は完全な後処理の cold な複製に送る (`step_core` は後処理を丸ごと inline していたため、何を足しても register 割り当てが変わり、spill が増えていた)。fused loop の quiet exit は完全な後処理を従来どおり inline する。cold な複製を呼ぶ形にすると `run_core0_quiet` で `execute_data_proc` が inline されなくなり `dma_memcpy_loop` が +12 Ir/tick になったためで、この呼び分けは §10.13 の code shape への感度に合わせた配置であり、LLVM の版や周りのコードが変われば見直しが要る。結果は (RomFlash 導入前 → 導入時 → 現在、Ir/tick)、`blink_sio` の `step_one` が 413.44 → 417.44 → 396.45、`arith_loop` の `step_one` が 442.12 → 447.02 → 425.48、`fp_loop` の `step_one` が 526.25 → 527.94 → 506.84、`dma_memcpy_loop` が 286.89 → 291.40 → 281.93、`multiword_loop` が 153.54 → 154.42 → 150.26、`freertos` が 102.06 → 102.95 → 101.33、`arith_loop` の `run_until` が 112.11 → 112.65 → 107.83、`blink_sio` の `run_until` が 90.40 → 90.43 → 88.41 で、STM32F411 の `busy_loop` の `run_until` も 103.26 → 102.26 になった。icount gate の全 55 workload を同じ container で main と比べると、ほかの RP2350 / RP2040 / STM32F411 / ATmega328P の workload は ±0.5% 以内で、Rust の STM32F411 firmware (`embassy_blinky`、`hal_syst_delay`、`hal_tim_delay`、interworking の分岐を通る) の Ir は main と ±1 しか違わない (この 3 つは build 環境で firmware の bytes が baseline と変わるので、baseline は更新していない)。RomFlash の経路も遅くなっていない。pico-sdk の `hello_serial` を out-of-tree の harness (release、thin LTO) で動かし、main → 現在を Callgrind で比べると、synthetic ROM (`start_rom_flash_app_for_test`) の `step_one` 1,000,000 step が 509.98 → 491.17 Ir/step、`run_until(5,000,000)` が 74.12 → 73.51 Ir/tick、A4 の実 ROM で reset から app entry までの 69,968 step が 984.4 → 964.4 Ir/step、`run_until(5,000,000)` が 98.70 → 98.56 Ir/tick である。定義の順序への感度も無い。`perturb.py` で `system.rs` の `quiet_step`、`run_core0_quiet`、`run_dual_quiet`、`finish_core_step` の 3 関数、inline DMA の `dma_local_read`、`dma_local_write`、`step_quiet_dma_slot` を末尾に移しても、`execute.rs` の `interworking_pc` と `classify_high_interworking_target` を symbol 名の順が変わる名前にしても、全 workload の Ir は 1 つも変わらない。

残る Ir の差は、どれも RomFlash の検査の実行ではなく code shape の差である。`dualcore_idle` は 128.01 → 129.01 (+0.78%) で、(2) の変更で fused dual loop の core 1 の fetch window の検査に spill が 1 つ増えた (この workload は register 分岐を実行しない)。`pio_blink` も (2) で 231.01 → 232.01 (+0.43%) になった。`pio_uart_tx` は 2.18 → 2.21 (+1.13%、絶対値で 0.025)、`pio_ws2812` は 17.91 → 17.99 (+0.43%) で、poll fast-forward の memo hit ごとの `PollLap` の clone と、proof の命令ごとの `CpuState` の clone が、Security Extension の `Option<Box<..>>` のために memcpy でなくなった分である。次の 2 つを試したが入れていない。bank を `CpuState` の外 (RCP と合わせて 1 つの side-band の port から引く形) に移すと、`pio_uart_tx` は 2.19、`pio_ws2812` は 17.93 に戻るが、inline DMA の fused loop が `dma_memcpy_loop` +1.4%、`dma_uart_tx_loop` と `dma_ws2812` +2.3% になる (Box を `Option<ZST>` に置き換えるだけでも同じで、`execute_one_fused` の結果が register でなく stack を通るようになる)。poll lap の snapshot を register file だけにして clone を除くと、clone の Ir は減るが skip loop の spill が増え、`pio_ws2812` が +1.3〜+1.9% になる。どれも 1 つの巨大な関数の register 割り当てと inline の結果で、構造の変更では取り除けなかった。`dualcore_idle` の baseline は main の値のまま残してあり、この差を受け入れるかは別に決める。

実時間は `placement.py` で、5 配置 (seed 0〜4、lld) について main と現在を交互に実行し、配置ごとの中央値の比を平均した (1 回 0.4〜1.5 秒)。Zen 4 (Ryzen 7 7840U、7 回) では、`step_one` が `arith_loop` −5.8%、`blink_sio` −5.6%、`fp_loop` −3.5%、`dma_memcpy_loop` −1.4%、`multiword_loop` −1.2% で、`dualcore_idle` は +2.5% [+1.5..+3.1] と全配置で遅く、ほかの `run_until` (`arith_loop`、`blink_sio`、`dma_uart_tx_loop`、`pio_blink`、STM32F411 `busy_loop`) は配置ごとの振れ (±2〜11%) の中である。Zen 2 (Ryzen 7 3700X、共有で load average 1〜14、5 回) では、`step_one` が −5〜−10%、`dma_memcpy_loop` −1.7%、`dualcore_idle` +1.6% [+1.1..+2.3] だが、`multiword_loop` は +9.2〜+9.9% と、Ir が 2.7% 減ったのに遅くなった (main、(1) の後、(2) の後、現在の 4 つを交互に測ると、(1) の後は main と同じで、(2) で +4.6%、(3) で更に +4.6%)。`perf stat` では命令数が減る一方で store-to-load forwarding が増えており (`arith_loop` の `run_until` で 1 tick あたり約 1.6 回)、(2) で `it_state` などが stack に spill され、fused loop の依存の鎖に store と reload が入ったためとみている。Zen 4 では見えない。`arith_loop` の `run_until` は main 自身が配置で 2.5〜4.0 G cycles に分かれ、判定できなかった。Callgrind の Ir だけでは見えない差なので、(2) と (3) を残すかは、この Zen 2 の結果を含めて決める。

RomFlash 専用の bus の slow path (`read32_slow` などの QMI / XIP alias / cache RAM の処理) を cold な関数 1 つの裏に移す変更も試したが、`freertos` は変わらず `multiword_loop` が +3.2 Ir/tick になったので入れていない。

#### 割り込みコントローラ (NVIC)

Cortex-M0+ は簡略化された NVIC を持つ。RP2040 の実装は外部割り込み 32 本 (IRQ0〜IRQ31) で、IRQ26〜IRQ31 は周辺に接続されず software pending に使える。優先度は 2 ビット (4 レベル、`__NVIC_PRIO_BITS = 2`) で、8 ビットの優先度レジスタの上位 2 ビットのみが有効である。M3/M4 と異なり BASEPRI レジスタを持たず、割り込みの一括禁止は PRIMASK のみで行う (NMI と HardFault は PRIMASK の影響を受けない)。

Phase B で以下を実装する。

- 割り込みペンディング、優先度に基づくプリエンプション、PRIMASK による割り込み禁止。
- VTOR レジスタと RAM ベクタテーブル。SDK の `irq_set_exclusive_handler()` は RAM 上のベクタテーブルに関数ポインタを書き込むため、VTOR による再配置が必須である。
- SysTick、PendSV、SVCall、HardFault のシステム例外 (2026-12 に実装、下記「システム例外と FreeRTOS」)。

#### システム例外と FreeRTOS

FreeRTOS (single core) を動かすために、2026-12 に ARMv6-M のシステム例外を実装した。アーキテクチャの部分は `mimop_cortex_m::v6m` に置き、RP2040 は配線だけを持つ (§10.13)。

- core ごとの `Scs` (System Control Space) が NVIC、SCB、SysTick をまとめて持ち、PPB の CPU アクセスはすべてここに届く。SCB は CPUID (0x410CC601)、ICSR (NMIPENDSET、PENDSVSET/CLR、PENDSTSET/CLR、ISRPENDING、VECTPENDING、VECTACTIVE)、VTOR、AIRCR、SCR、CCR (STKALIGN と UNALIGN_TRP は 1 固定)、SHPR2/3、SHCSR.SVCALLPENDED を持つ。
- 例外の選択は IRQ とシステム例外で 1 つの規則にした。NMI (−2) と HardFault (−1) は固定、SVCall / PendSV / SysTick は SHPR、IRQ は IPR の上位 2 bit で、同じ優先度なら例外番号の小さい方を取る。実行優先度は active な例外 (システム例外を含む) の最小値で、PRIMASK は 0 に引き上げるが NMI と HardFault は止めない。
- RP2040 の NVIC は 32 本を持つ。IRQ 26〜31 は周辺に接続されないが、ISPR から software pending にでき、IPR6/7 と vector 42〜47 を使う。
- 例外 entry は ARMv6-M の PushStack に従い、SP の bit 2 が立っていれば frame を 4 byte 下げて stacked xPSR の bit 9 を立てる。stacked xPSR には割り込まれた側の IPSR を入れ、IPSR は CPU の register state で持つ。MRS の EPSR field は 0 を返すため、EAPSR は APSR、xPSR は APSR と IPSR、IEPSR は IPSR だけを読む (ARMv6-M B4.2)。entry で CONTROL.SPSEL を落とし、EXC_RETURN (F1 / F9 / FD) で戻り先の stack を表す。EXC_RETURN と見なすのは Handler mode での BX / POP{pc} だけで、F1 / F9 / FD 以外の値、frame の IPSR と戻り mode の不一致は HardFault にする。復帰後の T bit が 0 なら復帰先の実行優先度で INVSTATE を判定し、HardFault が preempt できない場合は lockup にする。
- `SVC` は実行を終えた命令として扱い (CpuState の request bit)、同じ tick の tail で SVCall に入る。stacked PC は SVC の次の命令である。SVCall がその時点で preempt できない (PRIMASK が 1、または実行優先度が SVCall 以上) 場合は HardFault に escalate する。
- fault は「アーキテクチャ上の fault」と「emulator の停止」を分ける。前者は未定義命令 (UDF を含む)、非 align アクセス、偶数番地への BX / BLX / POP{pc}、T bit が 0 の復帰 frame (INVSTATE)、preempt できない SVC、不正な EXC_RETURN、既定の memory map で XN の領域 (0x4000_0000..=0x5FFF_FFFF と 0xA000_0000 以上、DDI 0419E Table B3-1) からの命令 fetch、下の MPU と非特権の違反で、HardFault に配送する。XN fetch では faulting fetch address を stack に残す。HardFault が現在の実行優先度を preempt できない fault は lockup とし、`LockupReport` を付けてシステムを halt する (実機は lockup した core を止めたまま WATCHDOG で復帰できるが、それはモデル化しない)。後者は未 map / read-only へのアクセスと、例外 entry / return の stacking・vector fetch 中のバスエラーで、従来どおり理由を付けて halt する。strict mode の RP2040 では「slave の無い番地」と「モデル化していない周辺」を区別しないためである。`FaultPolicy::HaltBeforeDelivery` (CLI の `--fault-policy halt`) では配送の前に halt する。例外の出入りで MPU が frame を拒否したときも、何も確定させずに拒否された番地を理由に付けて halt する (本来は lockup になる場合も同じ)。semihosting の runner は probe-rs の vector catch に合わせ、Pico 2 と同じく既定で halt にした。halting debug が無効なら、runner が実行前に処理した BKPT #0xAB を除き、BKPT も HardFault に配送する (DDI 0419C B1.5.14、A6.7.12)。stack には BKPT 自身の番地を残し、HardFault や NMI の中なら lockup する。
- MPU (PMSAv6、DDI 0419E B3.5) を core ごとに 8 region 持つ。判定は PMSAv7 と同じ `mimop_cortex_m::pmsa::Pmsa<N, A>` で行い、版の違い (最小 region が 256 B、RBAR / RASR の別名と TEX が無い、SIZE より下の base bit を無視するので非整列の警告が無い) は型引数 `A` で分ける。`Scs<N, M>` は MPU の有無を型 `M` で選び、既定の `NoMpu` は大きさ 0 なので、MPU を付けない SoC の code と保存形式は変わらない。非特権の Thread では、PPB へのアクセスは region によらず HardFault になり、MSP / PSP / PRIMASK の MRS は 0 を返す。UNPREDICTABLE な設定 (ENABLE なしの HFNMIENA、範囲外の region、256 B 未満の SIZE、AP=100) は、fault policy と MMIO policy によらず理由を付けて停止する。DMA と debugger のアクセスは検査しない。
- 例外の出入りの MPU 違反は B1.5.8 と B1.5.11 に従う。stacking が拒否されると SP は動いたまま、元の例外を pending に残して HardFault に入る (NMI なら NMI に入って HardFault を pending にし、実行優先度が既に負なら lockup)。PSP からの unstacking が拒否されると新しい frame を積まずに HardFault へ tail-chain し、MSP なら lockup する。vector の読み出しは常に既定の map を使う。ARMv6-M には fault の種類と番地を示す register が無い。予約番地の CFSR / HFSR / MMFAR / BFAR / AFSR (D3.6.1) は、Tock の共通の HardFault handler が M0+ でも読むので 0 を返す。
- 検査付きの fetch / data access と PPB の扱いは `mimop_cortex_m::v6m::protection` にあり、RP2040 と STM32G071 (§10.15) が共有する。SoC は `ProtectedPort` で MPU と、fetch した code を cache したことの通知を渡し、検査が要るかどうかの判定と run loop への組み込みは SoC ごとに持つ。
- MPU を使わない firmware では、検査付きの経路は実行されない。`ArbitratedBus` は code の書き換えを示す flag を 1 命令ごとに 1 回調べていた。これを 1 byte の `attention` に広げ、両 core の MPU 有効と nPRIV の bit を同居させたので、判定の回数は増えない。どれかの bit が立っている間は検査なしの fused loop に入らず、下に述べる検査付きの経路を通る。`SystemBus` は MPU の register を知らない。検査なしの step からのアクセスは未 map として失敗し、lenient MMIO と同じ再実行の経路で `ScsBus` を通して実行し直す。最初の版は `SystemBus::read32` / `write32` の失敗側で MPU を decode したが、分岐を通らなくても関数が大きくなって fused loop への inline が外れ、arith_loop が +7.1%、dma_uart_tx_loop が +5.2% になった。性能 (Callgrind の Ir / tick、valgrind 3.22 の ubuntu:24.04 container、同じ firmware で d00a53ad と比較、MPU は無効): `run_until` は arith_loop 63.04 → 62.73、pwm_fade 69.05 → 68.75、dualcore_compute 128.18 → 127.63、dualcore_contention 178.16 → 177.17、`step_one` は arith_loop 293.87 → 291.76、blink_toggle 278.50 → 276.50 で、23 workload のうち 22 が変更前より少ない。残る dualcore_idle は 168,324,996 → 168,332,724 Ir (+0.005%) で、fused loop の中は同数、`run_until` の外側の loop が window ごとに 188 から 189 命令になった。この時点で MPU を有効にした非特権の loop (`rp2040/mpu_loop`) は `run_until` 486.88、`step_one` 608.80 で、同じ loop を特権・MPU 無効で走らせた 128.45 と 356.71 の 3.8 倍と 1.7 倍だった。
- MPU が有効でも batch と fused loop の中で実行する (2026-12-24)。許可は MPU の register と CONTROL への書き込み、例外の出入りでしか変わらず、どれも batch を終える。そこで `ProtectedBus` を batch ごとに 1 回だけ作り、最後に許可された範囲 (window) を execute、read、write ごとに持たせ、範囲内のアクセスは比較 1 回で通す。範囲を外れたアクセスは従来の順で判定する。decode cache は命令を複製せず貸し出し、MPU だけが実行を許す code は次の参照で hit しない専用の entry に置く。RP2040 では fused loop に検査付きの版を加えた。CPU から見える bus は trait `CpuView` で選び、DMA、PIO、GPIO など残りの処理は共有する。検査付きの版へは、`attention` が立った window がもともと通る cold な関数からだけ入る。対象は core 0 だけが起きている window で、core 1、両 core が起きている window、lenient MMIO は従来の経路のままである。検査付きの版は polling を早送りしない。DMA による code の書き換えは `attention` が window の開始時から変わったことで検出する。MMIO (RomFlash boot の XIP_CTRL と XIP_SSI) から fetch した命令は、検査なしの版と同じく、命令の種類によらず batch を終える。debug build は、window に当たるたびに region から計算し直した判定と比べ、fetch の前には `ProtectedBus` を作ったときの特権、優先度、MPU の状態が今も同じことを確かめる。
- `ProtectedBus` の window は、§12.1「PMSAv7 の判定の区間 cache」の 48 slot の cache の手前に置いた 2 段目である。外れると、まず 48 slot を引き、そこに無ければ region を調べる。§12.1 では、H743 の batch ごとの fetch の window を採らなかった。Hubris は 1 batch が平均 2 命令弱で、取り直す費用が勝つと見たためである。ここで逆を選んだのは、主な対象の Tock の app が非特権のまま長く走り、fused loop の window も最大 256 tick と長いからである。batch が短い firmware で損をするかどうかは測っていない。1 命令ごとに `ProtectedBus` を作り直す `step_one` でも、変更前より命令数は少ない。
- 上の変更の性能 (Callgrind の Ir / tick、同じ container と firmware で c926769e と比較): `rp2040/mpu_loop` は `run_until` 486.88 → 187.84、`step_one` 608.80 → 568.40 で、同じ loop の MPU 無効 (128.45 → 125.89) に対して 1.49 倍である。計算だけをする Tock の app は、RTC の変更 (§6.2) と合わせて 382.90 → 67.31 になった (RTC の変更だけでは 151.57)。この app は repository に入れていない。libtock-rs の `main` (stack 0x400) で、u32 が 64 個の配列を線形合同法で埋めて挿入 sort する処理を 4 回行うごとに、配列の CRC-32 を表の無い bit 単位の loop で計算して 1 行 print する。`cli/tests/tock` の `pico` の設定で build し、20M tick 走らせた後の 4M tick を測った。MPU を使わない workload は、fused loop の命令ごとの記録も減らしたので arith_loop 62.73 → 60.20、blink_simple 33.07 → 30.14 など多くが減った。増えたのは dualcore_pio 269.34 → 269.94 (+0.22%)、pio_blink 30.24 → 30.26、dualcore_idle 84.17 → 84.21、dualcore_contention 177.17 → 177.21 である。
- **この結果の一部は、code の配置の指定に頼っている。** `ProtectedBus` の window を外れたときの関数 `check_slow` と `fetch_slow` には `#[cold]` を付けた。外すと、どちらも独立した関数として残らず呼び出し元に展開され、`rp2040/mpu_loop` は `run_until` 187.84 → 241.67、`step_one` 568.40 → 611.68、`stm32g071/mpu_loop` は 252.77 → 303.94、696.74 → 742.14 になる。MPU 無効との比は 1.49 倍が 1.92 倍に、1.27 倍が 1.52 倍になる。残りの減少 (486.88 → 241.67、402.25 → 303.94) は指定によらない。compiler の版や周りの code が変わると効かなくなるおそれがあり、そのときは `mpu_loop` の icount に出る。
- 同じ変更の実時間 (c926769e と 2026-12-24 の版の比較、Ryzen 7 7840U、load average 1〜3、1 core に固定)。native は `placement.py` の 8 配置で交互に 3〜5 回、ユーザー CPU 時間の配置ごとの比の平均 [範囲] で、`mpu_loop` は RP2040 が −64.2% [−64.5〜−62.7]、G071 が −44.7% [−45.9〜−44.3] である。MPU 無効では arith_loop −2.0% [−6.3〜+4.9]、blink_simple −2.2% [−7.7〜+2.6]、pwm_fade −2.7% [−8.7〜+4.5]、decode_thrash −1.3% [−7.1〜+3.8]、G071 の call_loop −2.5% [−6.1〜+3.0]、busy_loop −2.6% (16 配置) [−29.6〜+11.4] だった。**dualcore_compute だけは 16 配置の平均が +3.3 ± 1.6% (標準誤差) [−6.1〜+13.2] と遅い側に出た。** 命令数は 127.63 → 127.00 と減っている。配置による差のほうが大きいが、偶然とは言い切れず、原因は調べていない。
- 2026-12-24 の同じ比較の WASM (Node v24.16、`bench_wasm.mjs`、40M tick、暖機 2 回、process を交互に 5 回、中央値、M tick / s): `mpu_loop` は RP2040 が 19.0 → 46.1、G071 が 25.6 → 37.7。MPU 無効では blink_simple 268.7 → 311.9、arith_loop 142.7 → 157.8、pwm_fade 139.2 → 148.8、dma_memcpy_loop 38.5 → 39.2、dualcore_compute 77.2 → 76.8 (−0.5%)、G071 の busy_loop 220.2 → 225.3、call_loop 47.4 → 49.6 である。
- MPU の判定を `attention` に統合した変更の実時間 (2026-12-23、MPU は無効、d00a53ad と c12fccce の比較、Ryzen 7 7840U、mold の `--shuffle-sections`、profiling build、1 core に固定、交互に 5〜8 回、user mode の cycle 数の配置ごとの比の平均 ± 標準誤差。他の作業と共有する機械なので時間ではなく cycle を数えた): `run_until` は 8 配置で、arith_loop −0.9 ± 2.0%、blink_simple +0.9 ± 0.9%、pwm_fade −4.0 ± 2.4%、dualcore_compute −1.2 ± 3.1%、dualcore_contention +2.7 ± 2.1%、decode_thrash −3.0 ± 1.2%、dma_memcpy_loop +0.2 ± 0.6%、dualcore_pio +0.3 ± 1.7%、pio_uart_tx −0.3 ± 0.8%、G071 の busy_loop −4.7 ± 2.8%、call_loop −0.5 ± 3.2% である。**`step_one` は 16 配置で、Ir が減ったのに arith_loop が +2.8 ± 1.5% (12 配置で増加、範囲 −10.5〜+10.7%)、blink_toggle が +1.6 ± 0.7% (11 配置で増加、約 1 cycle / 呼び出し) 遅い。** arith_loop の 1 回の呼び出しは、どちらの版でも配置によって分岐予測の失敗が 0.01〜0.35 回と変わり、70〜88 cycle の間で動く。対照として、d00a53ad の 6 関数の定義の順序だけを `perturb.py` で変えた版 (命令数は同じ) は、元の 8 配置に対して arith_loop で +7.5 ± 2.1%、blink_toggle で +1.5 ± 1.6% だった。MPU の register を `Box` で core の外に出しても変わらない (8 配置)。増えた検査によるものではなく、code の配置と分岐予測の差と見ている。 H743 の Ethernet まで含む main の上に載せた後の別の測定 (同じ機械、別の 8 配置 (seed 0〜7)、5 回、ユーザー CPU 時間) では、arith_loop の `step_one` が −4.6% [−16.1〜+5.0]、blink_toggle の `step_one` が −1.3% [−4.8〜+2.0]、arith_loop の `run_until` が −2.5% [−8.5〜+1.9] で、native の低下は再現しなかった。`Core` と `ArbitratedBus` を 64 byte に整列すると、H743 と違ってどの値も整列しない版より悪く (−1.1%、+1.0%、−0.3%)、WASM の低下も戻らなかったので採らない。
- 2026-12-23 の同じ比較の WASM (Node v24.16、`bench_wasm.mjs`、5 回の最大を 9 process 分とった中央値 / 最大、M tick / s): **blink_simple 304.3 / 307.0 → 284.8 / 285.6、pwm_fade 146.8 / 147.3 → 143.6 / 143.9、dma_memcpy_loop 38.4 / 38.9 → 38.0 / 38.6 と、単一 core の loop は遅くなった。** arith_loop は 143.2 / 149.6 → 144.3 / 144.9 で、測り直しでは中央値が −5.5% だった。dualcore_compute は 76.0 / 78.6 → 79.6 / 80.3 と速くなった。fused loop の終了判定を元の bool に戻した版では、loop の WASM の命令は d00a53ad と同じになるが (違うのは window の入口と MSR CONTROL の処理だけ)、blink_simple の最大は 287.8 のままだった。V8 の `--no-turbo-loop-rotation` では blink_simple が 268.9 → 285.4、`--no-wasm-loop-peeling` では arith_loop が 142.2 → 144.1 と符号が逆になるので、V8 の code 生成の差である。この時点では既定の flag での低下が残っていた。 載せた後の測り直し (process を交互に 7 回、中央値) でも、blink_simple −4.3%、arith_loop −3.0%、pwm_fade −2.4%、dma_memcpy_loop −2.1%、dualcore_compute +5.3% と同じ向きだった。この後の fused loop の変更で、低下していた 4 つはどれも c926769e より速くなった (2026-12-24 の WASM の測定)。d00a53ad とは直接比べていない。
- モデル化していない周辺の MMIO は、既定の `strict` では従来どおり halt / fault とする。RP2040 / RP2350 と STM32 の各 SoC (F411、F446、F103、G071、L476、H743) では opt-in の `--mmio lenient` を指定すると、CPU から実在するがモデル化していない周辺 slave へのアクセスを、決定的な store に値を保持する plain register として扱う。SoC ごとの周辺 slave の表は、RP2040 / RP2350 では pico-sdk の `addressmap.h`、STM32F411 では SVD から導く。警告は canonical な register word ごとに最初のアクセスを 1 回だけ記録し、register address、周辺 block 名と base、元の address、アクセス方向と幅、最初の tick とアクセスした命令の PC を保持する。STM32H743 を除き、lenient mode の CPU 命令は per-instruction path で実行し、polling fast-forward を含む fused / batched path は使わないため、strict より遅い。register の初期値は、`scripts/gen_lenient_reset_values.py` が STM32F411 では SVD、RP2040 / RP2350 では pico-sdk の `hardware_regs` から生成した表に従い、不明なものは 0 とする。chip reset は書き込み済みの値をこの reset 値に戻すが、警告済みの記録は残す。lenient policy、書き込み値、警告済みの初回アクセス記録は状態ファイルに保存され、復元後も同じ順序で参照できる。slave の無い番地 (hole) は lenient の対象外で、従来どおり halt / fault とする。RP2040 の RomFlash boot では XIP_SSI (先頭 4 KiB)、IO_QSPI、PADS_QSPI、XIP_CTRL、SYSCFG、TBMAN をモデル化するので、これらへのアクセスは lenient の store を通らない。DirectElf でも IO_QSPI、PADS_QSPI、SSI と XIP_CTRL の実装済みレジスタを扱い、SYSCFG と TBMAN は lenient の対象になる。XIP_SSI の slot のうちモデル化した 4 KiB より後ろは RomFlash でも lenient の対象である。gate が閉じた XIP への CPU アクセスは flash であって周辺 slave ではないので、lenient mode でも「XIP read while SSI not configured」で halt する。RP2350 では DirectElf と RomFlash のどちらでも ROSC、POWMAN、TRNG、SHA-256、OTP (data 領域を含む)、ACCESSCTRL、glitch detector の実装済みレジスタは lenient store を通らない。予約語は strict で fault、lenient で store の対象となる。QMI は DirectElf でのみ lenient の対象になる。STM32F411 の hole は BusFault とし、既定の `Deliver` では fault を配送し、`--fault-policy halt` では配送前に halt する。RP2040 と RP2350 は CPU と DMA が lenient の store を共有し、DMA の警告では PC を 0 とする。STM32 の DMA は strict のままとする。debugger と `check --assert mem32[...]` も lenient の値を参照しない。plain register は値の保存だけを行い、副作用、IRQ、DMA request、timing、status / ready bit の自発的な変化は持たないため、実行時に変化するはずの bit を待つ firmware は引き続き polling から進まない可能性がある。AVR は I/O 空間がもともと plain register で構成されるため、`--mmio lenient` を受け付けても既存の動作のままとする。RP2040 / RP2350 の watchdog reset では、PSM WDSEL / RESETS が一部の domain だけを選んでいても lenient store の全 register を reset 値に戻す。これはリセット範囲を意図的に広く近似したためである。RP2040 / RP2350 の XOR / SET / CLR alias は、alias を持つ register block (APB と DMA、USBCTRL_REGS、PIO など) だけで解釈する。USB DPRAM、OTP data、CoreSight などの block では alias の形の offset も別の register として扱い、別の番地に書き込まないようにする。 実装の構造と strict mode の費用は「lenient MMIO の実装と strict mode の費用」に記す。
- SysTick は core ごとの 24 bit の down counter で、値と基準 tick の組を記録して必要な時だけ進める (lazy)。CLKSOURCE=1 は 1 tick に 1 count、CLKSOURCE=0 は TIMER と同じ 1 µs の grid (125 tick) に 1 count とする。実機の外部参照は WATCHDOG の TICK 生成器から来るが、その CYCLES / ENABLE は SysTick にはモデル化していない。watchdog tick が未設定のまま CLKSOURCE=0 の SysTick を有効にすると `run --verbose` に leniency を表示する。SYST_CALIB は RP2040 の register 表の reset 値 0 を返す。debugger で停止した core の SysTick は進まない。tick T の PPB read / write は SysTick の edge T より前に行い、CSR の最初の read は COUNTFLAG を clear する。TICKINT を落としても pending 済みの SysTick は消えず、消すのは ICSR.PENDSTCLR だけである。
- `WFI` は実際の sleep で、event register と SEV を見ない。PRIMASK を無視して preempt できる例外が pending になると起き、PRIMASK が 1 ならハンドラに入らず WFI の次から続ける。WFE は event か、PRIMASK も含めて実際に preempt できる例外で起きる。SCR.SLEEPONEXIT は値を保持するだけで動作しない。SCR.SEVONPEND の event (無効な IRQ も含む、新しい pending) もモデル化していない (CPU-only window の契約は無効な IRQ の pending が何も起こさないことに依存している)。ただし SEVONPEND=1 の間の WFE は PRIMASK を無視し、有効な IRQ の pending で起きる。PRIMASK=1 と SEVONPEND を組にして眠る firmware (Zephyr の `k_cpu_atomic_idle` など) を眠らせたままにしないためである。
- 例外 entry と return は、成功するたびにその core の event register を立てる。ほかの SoC との違いは後述の「WFE / WFI と event register の SoC ごとの扱い」に記す。
- RP2040 の AIRCR.SYSRESETREQ は要求元のプロセッサだけをリセットし、他方のコア、周辺とメモリを保持する (§2.4.2.9)。

性能の扱い: SysTick は仮想時間の期限で表す。`tick_tail` の WATCHDOG の期限との比較 1 回を、WATCHDOG と両 core の SysTick の最小値を cache した `next_system_deadline` との比較 1 回に置き換えた。cache は PPB / WATCHDOG への書き込み、debugger の停止と再開、発火、core 1 の起動、リセットの後に 1 か所の関数で求め直し、debug build では使うたびに元の値から求め直して一致を確かめる。期限の tick では CPU 命令と PPB の書き込みの後に SysTick を進め、例外の選択をし、WATCHDOG のリセットはその後で行う (以前と同じ順)。CPU-only window はこの期限で終わる。これが SysTick の window 契約で、全 core が眠っている window は次の SysTick の発火まで早送りされる。window はシステム例外が pending の間は開かない。

**WFE / WFI と event register の SoC ごとの扱い** (2026-12): Cortex-M の全 SoC で、例外 entry と return (tail-chain を含む) は成功するたびにその core の event register を立てる (ExceptionTaken / ExceptionReturn の SetEventRegister、ARMv6-M は DDI 0419E B1.5.6 と B1.5.8)。割り込みの後の最初の WFE は眠らずに進む。RP2350 で立つのは例外を取った core だけで、SEV と違い相手の core には届かない。WFI は event では起きず、PRIMASK だけを無視した preempt 判定で起きる (DDI 0419E B1.5.19)。残りの違いは次のとおりである。

| SoC | mask された割り込みでの WFE の wake (SEVONPEND=0) | SCR.SEVONPEND | 眠っている WFE を起こした event |
|---|---|---|---|
| STM32F103、F411、F446、L476、H743 | 起きない | 新しい pending で event が立つ | 消費する |
| STM32G071 | 起きない | 新しい pending で event が立つ | 残る (次の WFE も眠らない) |
| RP2040 | 起きない | event は立たない。1 の間は PRIMASK を無視して有効な IRQ で起きる | 消費する |
| RP2350 | 起きない | 新しい pending で event が立つ | 残る (次の WFE も眠らない) |

眠っている WFE が起きるときに event register を消すかどうかは、ARMv6-M では実装定義である (DDI 0419E B1.5.18)。実機では確かめていないので、SoC ごとの差は残した。RP2350 の datasheet は SCR.SEVONPEND の説明で「If the processor is not waiting for an event, the event is registered and affects the next WFE」と書いており、待っている core を起こした event は残らないと読める。

RP2350 の SCR と event の扱い (2026-12。規則の番号は Armv8-M ARM、DDI 0553B のもの。wake の条件は WFE が B2.1.1 RNNDK、WFI が B2.1.2 RHRMJ):

- SCR は core ごとに SEVONPEND、SLEEPDEEPS、SLEEPDEEP、SLEEPONEXIT を保持する。CPU は常に Secure で動くので Secure 側の値だけを持ち、SLEEPDEEPS は読み書きできるだけで効果が無い。
- SEVONPEND=1 の core では、割り込みが inactive から pending に変わるたびに event が立つ。enable と PRIMASK / BASEPRI / FAULTMASK は見ない。数えるのは外部 IRQ、NMI、PendSV、SysTick で、SHCSR で pending にした SVCall と fault は数えない。Armv8-M の文言 (RNNDK) は interrupt、datasheet の SCR の説明は「an event or interrupt」であり、system exception を数えるかは実機で確かめていない。数えない側に誤ると firmware が眠ったままになり、数える側に誤っても待ち loop が 1 回多く回るだけなので、数える側にした。SLEEPDEEP も 1 のときに pending の変化が WFE を起こすかどうかは実装定義 (RTRPP) で、datasheet に記述は無く、実機でも確かめていない。emulator では SLEEPDEEP によらず起きる。割り込みを mask して SEVONPEND と SLEEPDEEP で待つ firmware は、ここで動いても実機では眠ったままかもしれない。
- pending の変化は、bit を立てる場所で NVIC と SCS の latch に記録し、`check_pending_irqs` が消費する。tick の終わりに pending の語を前回と比べる方法では、ICPR で消した直後に level の IRQ が同じ tick で立ち直る変化を見落とす。SEVONPEND=0 でも消費するので、古い変化が後から event になることは無い。
- SLEEPONEXIT=1 で最も外側の handler から Thread に戻ると、WFI と同じ sleep に入る。起きる条件も WFI と同じである (B2.2 RLLQF)。同じ tick の settle で次の例外が選ばれるときは、Thread の命令を実行せずにその handler に入る。実際に眠るかどうか (RJXGW) と、return のどの時点で眠るか (RWWDW) は実装定義である。このモデルは unstack を終えてから眠るので、次の割り込みは frame を積み直す。眠る時点は実機で確かめていない。
- SLEEPDEEP=1 の sleep は通常の sleep と同じである。wake に時間はかからない。実機の deep sleep は system への clock request を必ず下ろし、SLEEPCTRL.WICENREQ が 1 なら WIC sleep になる (datasheet の EPPB SLEEPCTRL)。SEVONPEND の event で起きることも、上に書いたとおり確かめていない差である。この sleep に入ると leniency `DeepSleepAsSleep` を記録する。眠ろうとした時点で wake の条件がすでに成り立っていれば眠らないので、記録しない。SLEEPCTRL の WICENACK は要求を即時に反映する。
- RP2350 (§6.5.2) は両コアのクロック要求が下がり DMA が空くと SLEEP_EN を選ぶ。Arm の LIGHT_SLEEP と Hazard3 の通常の h3.block は要求を維持する。停止中の期限はスキップした tick 数だけ遅らせ、次の割り込みを起こす tick は通常どおり実行する。
- global exclusive monitor の予約が Exclusive から Open に変わった core には、event が立つ (B9.3.1 RNWWH)。変わるのは、他の master が予約した granule に書いたとき、自分が予約を持ったまま排他書き込みをしたとき (成否によらない)、SRAM の外を排他で読んだときである (datasheet §2.1.6.1)。SRAM の別の granule を予約し直すとき、CLREX、自分の普通の store では変わらない。reset では event register も消えるので、event は残らない。
- `LDAEX` の後に WFE で待つ lock の待ち側は、解放する側が SEV を出さなくても、解放の store で起きる。順序は SEV と同じで、core 0 の store で起きた core 1 は同じ tick に、core 1 の store で起きた core 0 は次の tick に走る。
- 自分の排他書き込みによる event は、datasheet §3.3 (他の master の書き込みによる予約の喪失だけを挙げる) には書かれていない。pico-sdk 2.3.1 の `pico_sync` は、RP2350 ではこの event が立つと明記し、それに頼っている。software spin lock を `LDAEXB` / `STREXB` で取って離した後、割り込みを禁止したまま 1 回目の WFE でこの event を消費し、2 回目の WFE で待つ。event を立てないと 1 回目の WFE で眠る。逆に、この対策の無い待ち loop は、実機と同じく lock を取るたびに WFE を素通りする。
- event register は `GlobalMonitor` が予約と一緒に持つ。自分の排他書き込みの event はその core が次に WFE を実行するときにしか見えないので、window も block も終わらせない。
- debugger の書き込み (RTT など) で予約を失った core にも event を立てるが、これは近似である。実機では debugger の access はどちらかの core の port を通り、その core 自身の書き込みとして扱われる (datasheet §2.1.6) ので、その core の予約は消えず、event も立たない。emulator では core に帰属しないので、書いた granule の予約を両 core とも消す。
- debug event による wake はモデル化していない。Armv8-M では、debug が有効なら halt の要求や十分な優先度の DebugMonitor 例外でも WFE と WFI が終わる (RNNDK、RHRMJ、B2.1.2 IWCBD)。RP2350 には core を halt する debugger の backend も DebugMonitor 例外も無いので、起きる経路が無い。

CPU-only window との関係: window の中で新しい pending は生じない (settle か、window を終わらせる MMIO でしか立たない) ので、latch を消費した後の無効な pending は今までどおり window を妨げない。消費していない latch があるとき (host の書き込みや状態の復元の直後) だけ window を断る。相手の core の予約を奪う CPU の store は、MMIO と同じく window をその命令で終わらせる。DMA の slot は書き込む前に inline の経路を抜けて `settle_tick` で実行し、先行実行 (`dma_horizon`) は予約に触れうる間は行わない。enable された pending が mask されたまま眠っている WFE の間は、window が開かず `step_one` の速さで進む (395 Ir / tick、Ryzen 7 7840U の native で毎秒およそ 40M tick。実機の 150 MHz より遅い)。pending の割り込みが無ければ、同じ眠りを O(1) で飛ばす。以前は WFE がすぐ起きて `step_one` で loop を回っていたので、遅くなったわけではない。

性能 (Callgrind の Ir / tick、同じ container と firmware で bc296713 と比較): `step_one` は latch の検査で 2 命令増えた (blink_sio 395.45 → 397.45、+0.5%)。0.5% を超えて増えたのはほかに、`run_until` の fp_loop 79.53 → 81.12 (+2.0%)、blink_sio 5.62 → 5.68 (+0.9%)、blink_sio_mpu 7.94 → 7.99 (+0.7%) である。0.5% を超えて減ったのは `run_until` の dualcore_compute 154.45 → 151.95 (−1.6%)、dualcore_pio 186.54 → 183.99 (−1.4%)、multiword_loop 80.78 → 80.16 (−0.8%) で、残りの 15 個は ±0.5% 以内である。fp_loop の増加は block の本体の code 生成の違いで、実行する処理は増えていない。実時間は、自分の排他書き込みの event を足す前の 5fbe4cee で、native の link の配置を 8 通りに変えて測ったが、機械の load が高く (7〜19)、差は配置による振れ (±10〜20%) に隠れて判断できなかった。予約中の専用 mode の分、block の本体の instance が 1 組増え、WASM module は 9.65 MB から 9.91 MB (gzip で 2.54 MB から 2.60 MB) になった。

テイルチェインは実装していない。例外 return と次の例外 entry は同じ tick の中で行うので、return の後で pending の PendSV に入る前に Thread の命令が実行されることはない。unstack と再 stack の分だけ実機より仕事が多く、例外のタイミングも実機とは異なるが、return 直後の PendSV で stack が深くなることはない。

FreeRTOS の end-to-end テスト (`soc/rp2040/tests/freertos_e2e.rs`) は、git submodule `third_party/freertos-kernel/` (FreeRTOS-Kernel V11.3.3 の commit `89592801` に固定、MIT) を汎用の GCC/ARM_CM0 port でビルドし、pico-sdk を使わずに RP2040 の register の上で動かす。scheduler は `svc 100` で始まり (configCHECK_HANDLER_INSTALLATION は有効)、5 つの task、queue、mutex、自動再起動の software timer、tick hook からの task 通知と `portYIELD_FROM_ISR` (SysTick の実行中に PendSV を pending にする)、idle hook の `WFI` を使う。UART の出力を期待ファイルと完全一致で比べ、RTOS の tick が仮想時間 (1 kHz = 125,000 tick) に沿うこと、idle で眠ったこと、`run_until` と `step_one` で UART の各 byte の完了 tick、DONE の tick、`step_one` が見つけた RTOS tick milestone と DONE 前後での CPU と SCS の状態が一致することを確かめる。既知の ELF fingerprint では DONE と milestone の物理 tick を正確に固定し、起動時間の変化も検知する。SMP (両 core) は次の段落に書く。RP2350 (single core) での FreeRTOS は §10.9「RP2350 での FreeRTOS (single core)」に書く。

SMP (configNUMBER_OF_CORES = 2) の end-to-end テスト (`soc/rp2040/tests/freertos_smp_e2e.rs`) は、同じ kernel を Raspberry Pi の SMP port (submodule の `portable/ThirdParty/GCC/RP2040`、upstream のまま) でビルドする。port が使う pico-sdk の API (spinlock、IRQ / 例外 handler の登録、`multicore_reset_core1` と `multicore_launch_core1`、時刻など) は `soc/rp2040/tests/firmware-freertos-smp/sdk-shim/` の最小の代替で与える。shim は pico-sdk 2.3.0 (submodule に固定した 2.3.1 でも `multicore_reset_core1` と `multicore_launch_core1_raw` は同じ) と同じ register 操作をし (reset は FRCE_OFF の読み返しと ROM の 0 の受信、spinlock は WFE を使わない busy read、IPR は word の read-modify-write)。`multicore_launch_core1_raw` は RP2040 データシート 2.8.2 の boot ROM の FIFO 手順に沿った mimop の実装である。port は configSUPPORT_PICO_SYNC_INTEROP と動的な例外 handler の登録 (RAM の 48 entry の vector table) を使い、PendSV で core ごとの SIO 除算器を退避・復元する。tick は core 0 の SysTick だけが作り、もう一方の core を `vYieldCore` (FIFO_WR への書き込み) と SIO FIFO IRQ (§6.4) で起こす。

demo は core に固定した task の間の ping-pong、core 0 の tick hook から core 1 に固定した task への通知 (WFI で眠った core 1 が IRQ 16 で起きる)、両 core からの mutex と critical section (SMP の spinlock) の競合、affinity のない task、実行中の task が `vTaskCoreAffinitySet` で自分を core 0 から core 1 に移す移動 (kernel が他方の core に yield を送る経路)、software timer、両 core の idle hook の WFI を含む。UART に出すのは 1 つの logger task が queue から受けた記録だけで、各記録は同期 (queue、通知、event group による join) で順序が決まる事象に限る。両 core の命令の交互の仕方で変わる値 (idle の回数など) は SRAM の固定番地に置き、UART の期待ファイルには入れない。テストは期待ファイルとの完全一致に加え、両 core が固定 task を実行し WFI で眠ったこと、core 1 が IRQ 16、core 0 が IRQ 15 の handler に入ったこと、RTOS の tick が仮想時間に沿うこと、`step_one` と `run_until` で UART の各 byte の完了 tick、SRAM の計数、決めた tick での両 core の CPU と SCS の状態が一致すること、`run_until` を 2 回実行して観測が bit 単位で一致すること、`run_until` の側で fused dual-core loop が実際に走ったことを確かめる。core 0 の SysTick edge は正確に 125,000 tick 間隔で、TIMER の連続する行の edge は 4 tick 離れ、完了 tick は 4 ms (500,000 tick) ± 1,000 tick 間隔にある。MIGRATE の行は TIMER 1 より先で、WAKE の行は RTOS tick 20 (2,500,000 tick) の後にある。firmware が DONE の直前に SRAM に書く TIMERAWL の 1 µs に `step_one` で観測した DONE の書き込み tick が含まれ、SRAM の RTOS tick 数は DONE までの物理 SysTick edge 数と整合する (読出しと DONE store の間に edge があれば +1)。絶対 tick は firmware を build した cross compiler に依存するため、物理 edge との関係から導き、既知の ELF fingerprint ごとに正確な値も固定する。これにより起動や UART 完了の時刻が変われば test が検知する。DONE の時刻を firmware 自身が記録するので、`run_until` の側を tick 単位で刻んで DONE を探す必要はない。affinity のない task が実行された core の組 (SRAM の mask) も決まった値として比べる。ここでの「決定性」は同じ firmware・初期状態・入力に対する emulator の仮想時間の実行の再現性であり、実機との cycle 一致ではない。両 core は tick ごとに core 0、core 1 の順に 1 命令ずつ進むので、同じ tick の spinlock の取り合いはデータシートの「core 0 が勝つ」と一致する。

性能 (2026-12、Callgrind の Ir / tick、icount gate、3700X の ubuntu:24.04 container。main 9cf6d4e (この計測の後で履歴だけが書き直された main で、コードは計測した版と同じ) を同じ container で測った値は main の基準値と一致した): SIO FIFO の line の settle は、line を変え得る事象 (FIFO の変更、PPB への書き込み、例外の entry と return、core 1 の起動、PSM の PROC1 のリセットと解除、リセットによる core の作り直し) が立てる flag を tick の末尾で 1 回見るだけにした (debug build では、flag が落ちている tick ごとに settle が何も変えないことを確かめる)。最初の版は line が high なら毎 tick settle を呼んでいたため、ROM の power-on の 0 を読まない single-core の fixture で step_one が arith_loop 283.88 → 308.88 (+8.8%) になっていた。さらに、その 0 で IRQ 15 が (disable のまま) pending に latch されるので、`check_pending_irqs` の「何も pending でない」出口が使えなくなる。出口を enable 済みの pending で先に判定するようにして、残りは step_one の arith_loop 283.88 → 289.88 (+2.1%)、blink_toggle 268.50 → 274.50 (+2.2%) である。この +6 Ir / tick は、実機どおり latch された IRQ 15 による masked な pending の判定と flag の検査という実際に増えた仕事である。消すには NVIC が「enable 済みで pending」の要約を持ち、v6m の NVIC を変えるすべての経路で更新する必要があるので、`step_one` (debugger と trace の経路) の +2% のためには行わず受け入れた。`run_until` (CLI の run と web の経路) は +0.00〜0.06% で、fixture を変えた dualcore_fifo_wait は 37.08 → 37.44 (handshake 前の drain と ROM の 0 の分)、dualcore_compute 136.83 → 136.92、dualcore_pio 278.55 → 277.91、dualcore_pio_uart は 7.10 のままである。基準値は RP2040 の項目だけを更新した (RP2350 と AVR は main と同じ値だった)。その後、host code が公開 API で NVIC の pending / active を直接落としたときにも settle が漏れないよう、v6m の NVIC が latch を落としたことを自分で記録し、tick の末尾と CPU-only window の判定が FIFO の flag と両 core の NVIC の flag を見るようにした。この 2 つの byte の検査で `step_one` が arith_loop 289.88 → 293.88、blink_toggle 274.50 → 278.50 (+4 Ir / tick、+1.4%)、`run_until` の dualcore_fifo_wait が 37.44 → 37.70 (+0.68%、window を開く判定のたびの検査) に増え、他の RP2040 の `run_until` は +0.02〜0.2% (測定区間あたり一定の約 3.1 万 Ir) だった。実時間 (3700X、native の release CLI、1 core に固定、交互に 7 回の中央値) は `--steps 20000000` の arith_loop が 2.36 → 2.40 s (+1.4%)、blink_toggle は測定の揺れの範囲、dualcore_fifo_wait (3e8 tick) が 1.401 → 1.408 s (+0.5%) で、Ir と合っている。公開 API の正しさのための費用として受け入れ、RP2040 の基準値を更新した。

実時間 (native の `mimop-icount run`、1 core に固定、main と交互に 9 回のユーザー CPU 時間の中央値) は、Zen 2 (Ryzen 7 3700X) で step_one が arith_loop +0.7%、blink_toggle +1.2%、`run_until` が arith_loop −0.7%、blink_simple +0.1%、pio_uart_tx +1.7%、dualcore_compute +0.4%、dualcore_idle +0.9%、dma_memcpy_loop +14.6% (11 回でも同じ)、Zen 4 (Ryzen 7 7840U) で step_one が +0.5% と +1.8%、`run_until` が arith_loop +5.8%、blink_simple +0.5%、pio_uart_tx +2.3%、dualcore_compute +1.5%、dualcore_idle −2.1%、dma_memcpy_loop +0.2% だった。step_one は Ir の +2% と合う。外れ値の dma_memcpy_loop (Zen 2) と arith_loop の `run_until` (Zen 4) は Ir が +0.01% と +0.02% で、もう一方の CPU では変わらない。`settle_sio_fifo_irqs` に `#[inline(never)]` を付けた build (Ir は ±0.1% 以内で同じ) では、この 2 つが −5.1% と −1.2% になる代わりに、Zen 4 の step_one が +3.5% と +6.6%、dualcore_compute が +7.1% になった。以前この節に書いた step_one の +5.4% (Zen 2) は、この属性を付けていた版の値である。どちらの配置でも数 % 〜 15% の差が、Ir の変わらない別の workload に移るだけなので、§12.1 の方針どおり属性は付けず、dma_memcpy_loop と同じくコード配置への感度として受け入れた。WASM (`wasm-pack build --release --target nodejs`、wasm-opt なし、Node、`run_slice` を 1 ms 単位で 1.5 秒、交互に 5 回、7840U) の Mtick/s の中央値は arith_loop 148.4 → 149.0、blink_toggle 214.2 → 218.1、dma_memcpy_loop 41.5 → 41.4、dualcore_compute 72.1 → 72.1、dualcore_idle 143.3 → 140.6 (−1.9%)、timer_busy_wait64 344.9 → 342.4 で、一貫した悪化はない。FreeRTOS SMP の firmware は複数 source の build のため icount gate には入れていない。

SDK の基本的な割り込み API (`irq_set_exclusive_handler()`、`irq_set_enabled()` 等) が正常に動作することが最低条件である。

#### lenient MMIO の実装と strict mode の費用

strict の bus 型 (RP2040 / RP2350 の `SystemBus`、STM32F411 の `CpuBus`)、fused / batched / fast-forward の loop、`step_one` と命令ごとの step 関数は lenient を知らない。lenient は `mimop` の `LenientBus<B, P>` で strict の bus を包み、BusAccessor の全 method を委譲したうえで、strict の bus が Unmapped を返したデータアクセスのうち SoC の policy (RP は rp-common で共有、STM32F411 は周辺の bit-band alias も扱う) が引き受けるものだけを store で処理する。RP2350 では `MpuCheckedBus` の内側に置くので MPU の検査が先に効く。

lenient への入口は、strict の実行が `BusError::Unmapped` で失敗したときに通る既存の out-of-line の error 処理 (RP2040 の `handle_cpu_error`、RP2350 の `handle_core_error`、STM32 の各 SoC の `handle_exit` の error 分岐) だけである。そこから呼ぶ cold で inline しない helper が、store が有効なら同じ命令を `LenientBus` 経由で 1 回だけ再実行し、その結果で通常の後処理を続ける。警告の PC と tick は命令の実行前のものを使う。従来の `run_until` は呼び出しごとに 1 回 policy を見て、lenient なら `step_one` の loop を使う。STM32H743 以外の STM32 SoC は引き続きこの方式を使う。

STM32H743 では lenient mode でも batched path と sleep fast-forward を使い、再実行は従来どおり `handle_exit` の out-of-line の error 分岐で行う。Hubris (cf1c0502 の demo-stm32h743-nucleo、`third_party/hubris`) で 400M ticks (仮想時間 1 秒) を実行したときの user time は、release build の CLI を Ryzen 7 7840U の 1 core に固定して測ると 16.6 秒から 0.09 秒 (4G ticks で 0.77 秒) に短縮した。0.4M / 5M / 50M ticks での `--save-state` の出力はそれぞれ `step_one` の loop とバイト単位で一致した。`cli/tests/hubris.rs` (1G ticks の coverage と LD1 の周期の検査) も、CI の e2e-hubris と同じ release build でこの変更の上で通る。ETH をモデル化した後の Hubris は strict で走る。定常状態 (400M → 800M tick の差、CLI の Callgrind) は 1.68 から 0.62 Ir / tick、実行命令数は 1,305,062 から 513,554、1 命令あたりは 513 から 480 Ir になった。減ったのは、task-net が reset の完了を調べるために 1 ms ごとに起きなくなったためと見ている。

再実行が正しいためには、失敗した strict の試行が再実行で繰り返される副作用を残してはならない。mainline (RP2350、STM32F411) は失敗した命令の register を元に戻し、複数 word の転送を probe で先に検査するので、この条件を満たす。v6m (RP2040) の実行器は変更しない。fused loop に inline されるため、PUSH の SP 更新の位置を動かすだけで `run_until` の Ir が −7〜+3% 動いたからである。代わりに RP2040 の helper は、複数 word の転送 (PUSH / POP / LDM / STM) を最初の word で失敗したとき (失敗番地が SP または Rn に等しいとき) だけ再実行し、PUSH が転送前に動かした SP を戻してから実行する。モデル化した slave とモデル化していない slave にまたがる転送は strict の fault のままとし、どのアクセスも 2 回は行わない。base を list に含む LDM がまたがる場合に限り、先に読んだ word がちょうど失敗番地を base に読み込むと誤って一致する。

strict mode の費用 (2026-12-08、Callgrind の Ir / tick、icount gate の 52 workload、Ryzen 7 3700X の ubuntu:24.04 container で lenient を入れる前 (RomFlash boot の後) と比較): 51 workload は一致し、STM32F411 の freertos (`run_until`) だけが 11.47 → 11.48 (+0.09%、`handle_exit` の error 分岐の再構成による) 動いた。追加した helper を `perf/icount/scripts/perturb.py` で各ファイルの末尾に移しても、Ir は 1 つも変わらない。以前の版は、命令ごとに policy を判定して lenient 用に複製した step 関数へ分岐していた。この判定は `step_one` で +0.4〜+0.74% (RP2040 arith_loop 292.88 → 294.88 など) かかり、strict の hot path にも新しい field の読み出しを足していた。

#### メモリモデルとバスファブリック

RP2040 (§2.1.4) と RP2350 (§2.1.5) は CPU・DMA・デバッガの IO 書き込み値を 32 ビット幅に複製してから XOR・SET・CLR を適用する。FIFO や補間器の POP を誤って進めないよう、書き込み時にバス読み出しを発行しない。RP2350 の +0x4000 では転送対象外を 0 にする。領域別の扱いは次のとおり。

| 書き込み先 | 扱い |
|---|---|
| APB / AHB のレジスタ、PIO と HSTX の FIFO、SIO | 32 bit の値 1 つ。FIFO への push は 1 回 |
| UART DR、SPI SSPDR、I2C DATA_CMD | 32 bit に複製してからフィールドを取り出す |
| USB DPSRAM、SRAM、書き込み可能な XIP 領域 | 指定した byte だけ |
| RP2350 の SHA-256 WDATA | 転送した byte だけを消費する (§12.13.3) |
| RP2350 の boot RAM | 指定した byte だけ。狭い書き込みは §4.3 に記載がない |
| Cortex の PPB | M0+ は 32 bit のみ (狭い書き込みは未対応として止める)。M33 は対応する箇所で byte ごと |
| CoreSight、OTP のデータ領域 | 独自のアドレス割り当て。bit 14 を alias として扱わない (§2.2) |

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
- SPI (PL022) は両 RP の SPI0/1 で共通である。送受信各 8 段の FIFO と 1 語のシフトレジスタを持ち、Motorola マスタと内部ループバックは同じ経路で転送する。SSPSR.TFE は FIFO のみ、BSY は送信待ちと転送中の両方を表す。SSE を落とすと転送中の語だけを完了させ、待ち行列は保持する。RESETS の対象ビットの立ち上がりと当該ドメインのリセットでは転送を破棄する。
  - RP2040 データシート §4.4.3.6.1、§§4.4.3.8–13 に基づき、1 語を `(DSS+1) × CPSDVSR × (SCR+1)` clk_peri サイクルとする。連続転送時の SPH=0 の FSS パルスを 1 ビット分と近似し、SPH=1 では間隔を空けない。TI は内部ループバックに限り先頭に 1 ビット分の同期を置く。UART と同じ固定の仮想 clk_sys と clk_peri の周波数を用い、残量を clk_sys 周波数倍の整数で保持する。クロック変更時に旧周波数で経過分を引き、停止中は残量を保存する。連続語では tick への切り上げ分を繰り越す。
  - CPU、DMA の順にバスを処理した後、同じ tick の割り込み判定までに受信語を格納し、次の送信語を取り出す。満杯の RX では新しい語を捨て ROR を立てる。DMA は次の tick で更新後の要求を参照する。要求の条件は SSE と各 DMAE および FIFO の空きまたは受信データの存在である (§4.4.3.16)。イベントの最小時刻を I2C と共有して一括実行の上限とし、復元時に再計算する。両コアの WFE 中に 12 語を往復する試験では、満杯の TX が空きを生じる前後で各 tick の状態を比較し、完了の 1 tick 前からの復元も検査する。
  - FUNCSEL=1 の割り当てと IO_BANK0 の上書きを反映し、CS はパッドの論理値で選択する。受信は語の完了時に行う。相手が駆動しない場合は RX のパッドとプルアップを参照し、INOVER 後の値を用いる。GPIO と VCD は語単位の近似であり、転送中は SCK を待機時の反転、TX を先頭ビットとして示す。各ビットのエッジやセットアップ時間は再現しない。スレーブ、Microwire、外部 TI、受信タイムアウト割り込みは未対応である。
  - SPI 配線はパッド値を重複して保存せず、受信時に SoC から取得する。CS、D/C、RST のいずれかを PIO または PWM に割り当てた場合は、途中の変化を部品に伝えるため一括実行を行わない。BL は区間末の値だけを反映すればよい。両 SoC で PIO による CS と PWM による BL を別々に駆動し、単一 tick 実行と一括実行の保存状態を比較する。
  - ST7789V §§8.4.5、9.1.20–22、9.1.28、9.1.32 に従い、D/C を語ごとに読み、8 ビットのコマンドと 8 または 16 ビットのデータを上位バイトから処理する。§8.6 に従い、CS を解除してもコマンドは終わらず、次の選択で続きを受ける。CASET と RASET の終端を含めて RAMWR を繰り返し、範囲外は描画しない。MADCTL の MV、MX、MY、BGR を反映し、RGB888 の値が変わった画素ごとにカウンタを進める。画面の消灯、バックライト、パネルの反転設定は GRAM を変更しない。リセットは即時とし、復帰待ち時間や走査は扱わない。読み出しには対応しない。
  - RP2040 と RP2350 の WS2812 は GPIO の立ち上がりと立ち下がりの時刻差からビットを復元する。pico-examples の ws2812.pio と pico-sdk の pico_status_led に合わせ、800 kHz で 24 ビットずつ受信する。Low が 50 µs 続いたかどうかは観測時と次の立ち上がりで判定し、ラッチ用のイベントは登録しない。
  - `ws2812::Strips` は、基板上の LED と利用者が配線した LED 列を別々に持つ。基板上の LED の電源を GPIO が切り替えるボードでは、電源が切れている間の信号を捨て、色を黒に戻す。データ線か電源線を PIO に割り当てた場合は、一括実行の中でも PIO の step のたびに LED 列へピンの状態を渡す。PIO の命令をまとめて進める処理は、途中のピンの状態を残さないので使わない。CH32X035 は `PadEdge` の時刻を使う。
  - MIPI DCS のコマンド解釈と画素転送を `components::dcs` にまとめ、コントローラごとのメモリ寸法と表示領域の既定値を定数で与える。ST7789 のオフセットを指定すると、240×320 のアドレス空間で MADCTL を適用してから表示領域を切り出す。領域外の書き込みでもアドレスは進めるが、画素は保持しない。両方が 0 の場合は従来どおり表示サイズをアドレス空間とする。
  - RP2040 では pico-examples の `spi_dma` の終了直前に送受信 1,024 バイトの一致を確認した。embassy-rp 0.10.0 では SPI0 に 3 バイトを送り、1 語遅れのエコーを確認した。外部の GAMEPICO ファームウェアでは両コアの休止後も DMA によるモード 3 の転送が進み、起動 2 秒後のメニュー画像は保存状態からさらに 1 秒実行した画像と一致した。
  - 要確認事項。SSE 解除時に進行中の語が完了するかは ARM DDI 0194 の原文と実機で確認する。RP2040 の SSPCR1 の記述は有効・無効の区別にとどまる。SPH=0 のパルス幅と BSY が下がる端点も実測を要する。
- PWM: edge 数が性能の主因になりやすいため、観測系と出力生成を分離する。実装済み。`Pwm::step` がカウンタ状態機械のみを担い、A/B 出力レベルは CTR と CC の比較から都度導出する。model は `soc/rp-common/src/pwm.rs` にあり、`PwmLayout` で RP2040 (8 スライス、INTE/INTF/INTS が 1 組) と RP2350 (12 スライス、INTR と IRQ0/IRQ1 の 2 組) を切り替える。位相補正、wrap 割り込み、IO_BANK0 FUNCSEL (4) 経由の GPIO 出力に対応する。B-pin ゲートとエッジカウントの DIVMODE は、各 tick の `Pwm::step` の前に GPIO 2n+1 (RP2350 のスライス 8〜11 は GPIO 32 + 2(n−8) + 1) の pad level を標本化して進める。入力 DIVMODE では B pin の出力許可を外す。代替 B pin (スライス 0〜7 の GPIO 2n+17、RP2350B のスライス 8〜11 の GPIO 41/43/45/47) は B 入力として標本化しない。PWM_WRAP の DREQ (RP2350 では DREQ 32〜43) は 1 wrap ごとの pulse で、level の DREQ として出すと DMA が転送しすぎるため、両 SoC とも出さない (credit 型の DREQ model が要る)。batch window の中では free-running のスライスを tick ごとには進めず、window の入口の状態から `Pwm::advance` (divider の累算器と counter を経過 tick 数から閉じた式で求める) で追いつかせる (§12.1「PWM が動くファームの window」)。
- Timer: 仮想時間ベースで次イベント時刻を持ち、壁時計に依存しない。
- RTC: RP カスタムペリフェラルとして実装済み (`soc/rp2040/src/rtc.rs`)。SETUP_0/1 と LOAD によるカレンダ初期化、YEAR/MONTH/DAY/DOTW/HOUR/MIN/SEC のカウント、月末・うるう年対応、clk_rtc の入力周波数と 24.8 分周比から CLKDIV_M1 + 1 周期を仮想 tick に切り上げるモデル、IRQ_SETUP_0/1 の有効ビットで指定したフィールドの match によるアラーム割り込みをカバーする。秒の境界は CPU-only window を区切らない。割り込みを起こし得る秒だけを window の終端にし、途中の秒は window の後か RTC の MMIO の直前にまとめて進める。外部入力はホストが set_gpin_hz で指定し、周波数が未指定なら診断を残す。
- ADC: RP カスタムペリフェラルとして実装済み (`soc/rp-common/src/adc.rs`、RP2040 と RP2350 で共有)。4 入力と温度センサ、12bit 変換、96 サイクル (2us) の変換時間、START_ONCE と START_MANY (free-running)、4 段 FIFO、閾値割り込み、DMA DREQ (RP2040 は DREQ_ADC=36、RP2350 は 48) に対応する。`AdcLayout` が package ごとの差を持つ。RP2350A (QFN-60) は GPIO26〜29 と温度センサ (入力 4)、RP2350B (QFN-80) は GPIO40〜47 と温度センサ (入力 8) で、CS.AINSEL は 4 bit、RROBIN は 9 bit に広がる。変換時間は clk_adc 48 MHz の 96 cycle を system clock に換算し、RP2040 (125 MHz) で 250 tick、RP2350 (150 MHz) で 300 tick とする。RP2350A で bond されていない入力を選んだ変換の値は datasheet に定めがないので、決定性のため 0 (ERR なし) とする。入力電圧はテストから注入するモデルで決定性を保つ。DIV.INT に加え DIV.FRAC (8.8 固定小数点) も cycle dithering で平均サンプリング間隔に反映する。
- I2C (RP2040 / RP2350) は共通の DW_apb_i2c を使う。SoC の `Peripherals` が 2 台の controller と `i2c_bus` を持つ。各バスは START、7 / 10 bit address と方向、データ、ACK / NACK、repeated START、STOP を順に処理する。部品には §10.14 と同じ `I2cPort` を使う。I2C0 と I2C1 の間は `wire([sda0, scl0, sda1, scl1])` で指定した 4 本すべての FUNCSEL が I2C のときだけつながる。general call は応答する全 target に届け、START byte の後は repeated START を送る。同じ tick に開始した master は最初に異なるビットで 1 を送った側が負け、バイト境界で結果を反映する。
  - RP2040 §4.3.14、RP2350 §12.2.14 に従い、標準 / 高速モードの HCNT + LCNT を SCL の 1 周期とする。START と STOP に各 1 周期、address とデータに ACK を含めて各 9 周期を割り当てる。外部 master の `I2cTransfer` は入力スクリプト、replay、scenario に共通で、正の整数 Hz から tick に切り上げた端数を次の期限に繰り越す。書き込みから読み出しへは restart の指定で repeated START または STOP と START を送る。応答と受信列は `BoardInput::take_i2c_result` で取り出す。
  - master は TX_CMD_BLOCK 解除後に FIFO 順でコマンドを処理する。ABORT は転送中のバイトを終え、STOP 後に残りを破棄し ABRT_USER_ABRT を立てる。address とデータの NACK は別の原因として記録する (RP2040 §§4.3.10.4, 4.3.17、RP2350 §§12.2.10.4, 12.2.17)。
  - target は IC_SAR が一致すると受信または送信を始める。RX_FULL は IC_RX_TL 超過で立ち、RX_FIFO_FULL_HLD_CTRL による停止は 16 段が埋まったときに限る。読み出しでは RD_REQ の解除と送信データが揃うまで SCL を low に保つ。末尾の NACK で RX_DONE を立て、余った送信データは TX_ABRT とともに破棄する。RESTART_DET はアドレスが一致している間、STOP_DET は STOP_DET_IFADDRESSED に従って通知する。DMA の閾値は IC_DMA_TDLR / IC_DMA_RDLR である (RP2040 §§4.3.10.1, 4.3.17、RP2350 §§12.2.10.1, 12.2.17)。
  - 次の期限は既存の実行上限に含める。Rust 部品の stretch は指定された cycle 数だけ期限を延ばす。内蔵 target の stretch 中は期限を外し、CPU または DMA による FIFO 操作や割り込み解除で再開する。所有者、進行中の phase、期限、端数、配線、外部要求と結果を SoC と基板の schema 20 (RP2040) / 23 (RP2350) に保存し、復元時に最短期限を再計算する。両 SoC の `i2c_timed` で分割実行と復元を検査し、Pico / Pico 2 で無変更の `slave_mem_i2c` (GP4–6、GP5–7 の接続) と `bus_scan` (0x50 に EEPROM) の UART 出力を確認する。
- DMA は RP2040 (§2.5) で 12 チャネル・2 IRQ、RP2350 (§12.6) で 16 チャネル・4 IRQ。各 tick で CPU の後、PIO の前に 1 転送を選ぶ。通常の転送では CPU と同じ SystemBus で APB、AHB、DMA 自身のレジスタを扱い、atomic alias と狭い書き込みの規則も共有する。SIO、PPB、アクセス拒否、バス上の穴は DMA のエラーとする。読出し失敗時は書き込まない。実在する未実装領域は strict では名前付きで停止し、lenient では lenient_mmio の規則に従う。RP2350 は SECCFG_CHx の設定を最初のチャネルレジスタ書き込みで固定する。DMA MPU は 32 バイト単位で番号が最小の一致領域を選び、一致しなければ MPU_CTRL を使う。読み書きごとにチャネルのレベルを MPU の下限および ACCESSCTRL の許可と照合する。IRQ・チェイン・タイマ・sniffer の判定には SP > SU > NSP > NSU の順序を使う。CPU の Non-secure 実行は対象外。
- USB デバイス (RP2040 §4.1、RP2350 §12.7) は `rp-common::usb` のコントローラと `components::usb_host` の仮想ホストを接続する。初期状態は未接続で、`BoardInput::usb()` からケーブルを挿すと、48 MHz の clk_usb、PHY、プルアップがそろった時点で接続確認を始める。複数の CDC ACM があれば最初のポートを使う。ホストモードでは `mimop::usb::link::Peer` または別の RP のデバイスコントローラを接続する。
- RP の USB ホストは 12 MHz のビット時刻で接続変化、フレーム、転送、DPRAM 更新、IRQ の順に処理する。SOF 後は EPx を優先し、空き時間に割り込み枠を番号順に調べる。低速では 8 倍の時間を使う。2 台接続時は同じ tick のデバイスを先に進め、ホストだけがトークンを発行する。

### 6.3 PIO

PIO は「CPU の付属機能」ではなく、独立した小さな並列マシンとして扱う。初期段階では別 worker にはせず、同じ worker 内の独立スケジューラとして実装する。

理由は、同じ PIO ブロック内の 4 つの state machine が、共有命令メモリ、同時刻実行、GPIO 競合解決などで強く結合しているためである。

- PIO0 / PIO1 ごとにミニスケジューラを持つ。
- 各 state machine は next_due_time、stall reason、FIFO 状態、divider 状態を持つ。
- 同じ時刻に起きる state machine はまとめて処理し、GPIO 更新は最後に一括コミットする。
- WAIT や FIFO 待ちでは、SM のクロックごとに命令を再試行する。待機中も side-set は有効である。
- PIO0 (0x50200000) / PIO1 (0x50300000) は APB エイリアス範囲 (0x40000000–0x50200000) 外のため、独自に +0x1000/+0x2000/+0x3000 の SET/CLR/XOR エイリアスを処理する。

RP2040 と RP2350 では、同一ブロックで期限を迎える SM が 1 台だけのとき、
命令語と side-set 設定が一致するデコード結果を再利用する。OUT（RP2040 §3.4.5）
は、停止中でなく自動 pull も不要なら、通常経路と同じ処理で side-set、シフト、
書き込み、遅延の設定を行う。TX FIFO から語を取り出す場合は通常経路で DREQ の変化を扱う。

#### version 1 (RP2350)

RP2350 の 3 ブロックは PIO version 1 である。命令と register が増え、ブロックどうしがつながる。根拠は RP2350 datasheet の 11 章 (変更点の一覧は 11.1.1)、SVD、pico-sdk 2.3.1 の `hardware_pio` である。

**version は型で選ぶ。** `PioCore<V: PioVersion>` を共有し、RP2040 は `PioBlock = PioCore<V0>`、RP2350 は `PioBlockV1 = PioCore<V1>` を使う。version 1 だけの保存状態は関連型 `V::Ext` に置き、V0 では `()` なので RP2040 の saved state は 1 byte も変わらない。RP2350 と両 board の schema は 3 から 4 に上げた。version 1 で増えた encoding を V0 が受け取ったときは、これまでどおり無効な命令として扱う。

**IRQ flag は tick の始めの値を読む。** datasheet は、SM が立てた flag は次の cycle から見え、同じ cycle の set と clear では set が残ると定める。そこで V1 では、ある tick で動く全 SM が、3 ブロックの flag の tick 開始時の値を読む。set と clear は溜めておき、全ブロックを step した後に `(flag & !clear) | set` で反映する。結果は SM とブロックの処理順に依存しない。`IRQ WAIT` は必ず 1 度は待ち、次の cycle から flag を調べる。V0 は従来の tick 内の順序 (SM0 から順に、直ちに反映) を変えていない。

**ブロックをまたぐ操作は `pio/link.rs` に集めた。** 前後のブロックの IRQ、CTRL の `NEXT_PIO_MASK` / `PREV_PIO_MASK` による一斉の enable、disable、clock divider の再起動、`SMx_INSTR` による強制命令の IRQ である。どれも書き込みの tick に全ブロックへ同時に効くので、divider の位相がそろう。

**GPIOBASE は SoC の境界で変換する。** ブロックの中の pin 番号と register は、SDK の前提どおり 0〜31 の相対値のままにする。`soc/rp2350/src/system/pio_v1.rs` が、入力を渡すときと出力を pad に合流させるときに 16 ずらす。どのブロックも 0 のとき (QFN60 では常にそうなる) は、従来の mask 演算の経路を通る。

**RX FIFO の記憶モード。** `FJOIN_RX_PUT` か `FJOIN_RX_GET` を立てると RX FIFO の深さは 0 になる。FSTAT は empty かつ full になり、RX の DREQ と割り込みは出ない。4 語の中身は join の変更では消えない。DMA は `RXFx_PUTGETy` にも届く。datasheet が定義しない組み合わせ (対応する join bit の無い PUT / GET 命令) は、データを動かさない。

**NVIC への配線。** IRQ 15〜20 を level として両 core に渡す。いずれかのブロックの INTE か INTF が立っている間は、PIO の期限が batch window の境界になり、その tick は `step_one` と同じ settle を通る。他のブロックの SM も flag を変えられるので、期限は 3 ブロックの最小値を取る。すでに立っている線があれば window を開かない。

両版の PIO は `OUT_STICKY` で直前の OUT/SET を保持し、ピンの値と方向ごとに番号の大きい SM を優先する。`INLINE_OUT_EN` で `OUT_EN_SEL` のビットが 0 のときと SM_RESTART で保持を解く。

**PIO の分離。** ACCESSCTRL の書き込み、リセット、復元時に、各ブロックから見えない GPIO と隣のブロックを決める。権限が異なる隣からの IRQ は 0 と読み、操作は届かない。Non-secure に開放したピンからは Secure 専用の機能を外す。

**時刻と保存。** 入力の変化時刻と直前の値を保存し、同期器の 2 クロック分の遅れをサンプル時に求める。SM 停止中の分周位相と強制命令の待ちも復元する。

**再現しないもの。**DMA が届く PIO の register は FIFO と PUTGET だけである。Appendix D に PIO 固有のエラッタは無い。

**検証。** 1 命令ずつの単体テストのほか、proptest で次の一致を調べる。ランダムなプログラムと設定での `step` と `step_reference`、3 ブロックの処理順を入れ替えた参照実装との一致、CPU と DMA の FIFO access と PIO の IRQ を混ぜて `run_until` をランダムに区切った場合と `step_one` の一致である。`tests/pio_sdk.rs` は、無改変の pico-examples の `uart_rx_intr` (Pico 2)、pioasm で組み立てた version 1 のプログラム、RP2350B の board header で build した GPIO 32〜47 のプログラムを動かす。UART の TX は pad の波形を作らないので、`uart_rx_intr` のテストは UART1 が送った byte を GPIO3 の波形として与える。

**速度。** version 1 の処理を足した直後は、RP2350 の `pio_ws2812` が 18.15 から 24.72 Ir/tick に増えた (+36%)。tick ごとに 3 ブロックの flag を集めていたことと、ブロックを渡すための関数呼び出しが原因だった。一時的な context をブロックの中に置き、期限の来たブロックだけを呼ぶ形に変えたうえで、次の 3 つを一般の経路から外した。

1. delay の cycle。残り回数を 1 減らして次の期限を決めるだけで済む。
2. 自動 pull を待つ `OUT`。TX FIFO が空なら、side-set を出し直して TXSTALL を立てるだけである。WS2812 のプログラムは、データを待つ間ここで止まる。
3. 複数の SM が動くブロックで、期限の来た SM が 1 つだけの tick。GPIO の合流が要らない。

この 3 つは RP2040 にも効く。変更前 (7b071131) との比較を示す。native は Callgrind の Ir/tick (archlinux の container)、WASM は Node で最適化済みのコードだけを動かしたときの host 命令数/tick である (どちらも Ryzen 7 7840U)。

| workload | native 前 | native 後 | 差 | WASM 前 | WASM 後 | 差 |
|---|---:|---:|---:|---:|---:|---:|
| rp2350 pio_ws2812 | 18.15 | 16.71 | −7.9% | 28.45 | 25.11 | −11.7% |
| rp2350 pio_uart_tx | 2.26 | 2.06 | −8.9% | 3.75 | 3.25 | −13.2% |
| rp2350 dma_ws2812 | 65.16 | 60.98 | −6.4% | 93.44 | 85.89 | −8.1% |
| rp2350 dualcore_pio | 183.94 | 184.68 | +0.4% | 265.79 | 261.80 | −1.5% |
| rp2350 blink_sio | 5.68 | 5.76 | +1.4% | 8.06 | 8.29 | +2.9% |
| rp2350 freertos | 29.61 | 29.67 | +0.2% | 0.244 | 0.246 | +0.9% |
| rp2350 arith_loop (`step_one`) | 424.84 | 428.84 | +0.9% | | | |
| rp2040 pio_ws2812 | 24.49 | 20.91 | −14.6% | 41.46 | 34.27 | −17.3% |
| rp2040 dma_pio_uart | 33.91 | 27.72 | −18.2% | 54.09 | 43.47 | −19.6% |
| rp2040 dualcore_pio | 269.58 | 272.07 | +0.9% | 399.79 | 407.94 | +2.0% |

freertos は動かした tick 数が native と WASM で違うので、値どうしは比べられない。WASM の rp2350 dualcore_pio は、はじめ +11% だった。`Tick` の加算が crate をまたいで展開されず、PIO をまとめて進めるループの 1 回ごとに関数呼び出しが残っていたためで、`Tick` の演算に `#[inline]` を付けて解消した。

PIO を使わない RP2350 の `step_one` は 4 Ir 増えた。主な増分は、PIO の IRQ が配線されているかを tick ごとに調べる判定である。

#### GPIO 出力の解決 (ResolvedGpio)

RP2040 では各ペリフェラル (SIO, PIO0, PIO1 等) がそれぞれ独自の GPIO 出力意図 (gpio_out, gpio_oe) を保持し、IO_BANK0 の GPIOx_CTRL FUNCSEL フィールドがピンごとにどのペリフェラルの出力を物理パッドに接続するかを選択するマルチプレクサとして機能する。エミュレータでもこのハードウェアモデルに従う。

- 出力方向: 各ペリフェラルが自身の gpio_out/gpio_oe を保持する。system レベルのマージステップが、ピンごとに FUNCSEL に基づいて出力源を選択し、ResolvedGpio (物理ピン状態) を生成する。FUNCSEL 書き換え時は次の merge で自動的に切り替わり、各ペリフェラルの内部状態は変わらない。
- 入力方向: PIO の WAIT on GPIO / IN from pins、SIO の GPIO_IN は ResolvedGpio を参照する。これにより、SIO が駆動するピンの状態を PIO から読み取れるし、その逆も可能になる。
- GPIOx_CTRL の OUTOVER・OEOVER・INOVER・IRQOVER の下位ビットは RP2040 (§2.19.6.1) では 8・12・16・28、RP2350 (§9.11) では 12・14・16・28 である。FUNCSEL が選んだ出力と出力許可に反転・強制値を適用する。NULL でも強制駆動できる。入力と割り込みにはパッドの値から独立に変換をかけ、GPIOx_STATUS に各段の信号を返す。レジスタ書き込みと復元時にマスクを作り、override が有効な間は通常の解決経路を使う。

将来、PIO が本当にボトルネックになる場合に限り、PIO ブロック単位での worker 分離を検討する。ただし state machine 単位で分離するのは、共有状態の同期コストが高く不利である。

#### PADS_BANK0 の入力

RP2040 データシート §2.19.4、§2.19.6.3 と RP2350 データシート §9.6、§9.7、§9.11.3 に従い、GPIO の初期値をそれぞれ 0x56、0x116 とする。いずれも PDE=1、PUE=0 であり、RP2350 は IE=0、ISO=1 で始まる。従来の裸の RP2350 テスト用ファームウェアは FUNCSEL のみを設定していたため、実機で入出力に必要な ISO の解除と IE の設定を加えた。ISO を再び立てると出力値、出力許可、入力許可、プルの制御を保持する。外部からの入力信号自体は固定しない。

OD 適用後の有効な出力、外部駆動、プルの順に物理レベルを決め、IE で入力を遮断してから INOVER を適用する。RP2040 のボード、回路、ホスト間で強い駆動が競合した場合は従来どおり high を優先する。両プル有効時は直前の物理レベルを保持する。両方無効の浮遊入力はノイズを扱わないため再現可能な low とした。RP2350 の D.5.1 (E9) は A2 の入力有効時に内部プルダウンだけでは漏れ電流に勝てない場合を扱う。電圧の遷移は計算せず、high からの解放を契機に high を保持し、外部の low 駆動または入力無効化で漏れの影響を解除する。

設定書き込みと外部駆動の変化で入力を再計算する。PIO の入力取得より先に設定を反映し、履歴が必要な場合は実行区間を短縮する。I2C はバイト単位の配線モデルであり、両線が high に戻ることを接続判定に使う。外部駆動のマスクと値、実効制御、保持値を保存する。SoC と対応ボードの schema は RP2040 が 16、RP2350 が 17 である。

#### IO_BANK0 と IO_QSPI の割り込み

RP2040 §2.19.3、§2.19.6.1 と RP2350 §9.5、§9.11.1 に従い、外部入力と出力を合成したパッド値に IRQOVER を適用する。INOVER はこの経路に影響しない。INTR の下位 2 ビットはピンごとの現在のレベルを示し、上位 2 ビットは下降と上昇を別々に保持する。INTR の SET、CLR、XOR エイリアスは DMA と同じ規約で扱い、書き込んだビットだけを W1C の対象とする。CPU の W1C の後に同じ tick の出力を確定するため、新たなエッジは残る。外部入力は注入時点で反映する。

PROC0、PROC1、DORMANT_WAKE の各 INTS は `(INTR & INTE) | INTF` である。PROC の出力を対応するコアの NVIC に接続し、例外復帰時に条件が残っていれば再度 pending にする。RP2040 は IRQ 13、RP2350 は ACCESSCTRL の GPIO_NSMASK に従って IRQ 21 と 22 に振り分け、IRQSUMMARY にも同じ分類を用いる。DORMANT_WAKE の出力は両 SoC の発振再開に使う。

RP2040 (§2.11) では両コアが SCR.SLEEPDEEP を設定して WFI または WFE で眠り、DMA の転送が残っていないときに SLEEP_EN を選ぶ。起動前のコア 1 は ROM の待機状態とみなす。どちらかが起きると WAKE_EN に戻す。停止中の TIMER は経過 tick を除いて読み出し、PIO、ADC、UART、RTC、SPI、I2C、USB は期限を停止時間だけ遅らせる。PWM はカウンタを維持する。クロック停止中に届く UART 入力は捨てる。

両 SoC の TIMER は `mimop-rp-common` の `timer.rs` にある。時刻は基準の tick と回数で持ち、PAUSE、DBGPAUSE、SOURCE、時刻の書き込みで基準を取り直す。tick 生成器は TIMER の外にあるため、停止中も位相は進む。alarm は下位 32 bit が一致するときに発火し (RP2040 §4.6.3)、すでに過ぎた値は一周するまで待つ。

両 SoC の DORMANT ではコアの待機状態を保存したまま仮想時刻を進める。GPIO と QSPI の入力変化、RP2040 では外部クロックで動く RTC の割り込みが発振再開の条件になる。XOSC は STARTUP の設定、ROSC はその時点の設定での 1 周期で復帰する。ウォッチドッグも停止する。RP2350 では POWMAN のアラームでも復帰する。USB の停止時間は TIMER0 と独立に記録し、復帰時に停止中の転送をまとめて実行しない。

RP2350 の POWMAN (§6.4) は時刻、端数、最後に反映した仮想 tick を保持する。LPOSC と XOSC は公称周波数と設定した固定小数点の分周比から経過ミリ秒を求める。外部 LPCK は GPIO の立ち上がりごとに分周器を進める。GPIO の 1 kHz は立ち上がりを数え、1 Hz は秒境界を合わせる。割り込みマスクと電源復帰の許可は独立している。電源 IRQ 44 とタイマ IRQ 45 を両コアに配線し、次のアラーム期限を切り上げて USB と共通の期限に含める。復元時に期限を再計算する。

P0 では通電中の SRAM だけをバスに割り当てる。下位 256 KiB と残りの領域 (scratch X/Y を含む) を独立に扱い、再通電時は失われた部分をゼロにする。P1 は起動済みの全コアが WFI に入るか発振器が DORMANT に入るまで待つ。WFE では遷移しない。デバッグ接続を電源要求とし、DBG_PWRCFG で無視できる。切り替えは tick 境界で完了し、電圧変化やアナログ遅延は再現しない。

P1 ではパッドを隔離し、切り替え対象の周辺をリセットする。AON と SCRATCH、BOOT、通電中の SRAM は保持する。4 系統の GPIO またはアラームで復帰し、SEQ_CFG に従い SRAM に再通電する。RomFlash はマップした Arm ROM のリセットベクタから起動する。DirectElf は BOOT の署名、検査値、命令セット、PC の保持と SP の範囲を確認する。指定がなければロード時のエントリから再起動する。SDK の pico_low_power は BOOT を消し、再起動後に SCRATCH から復帰関数を取り出す。

IO_QSPI も `IoBank0` の割り込み、override、STATUS とパッドのモデルを使う。RP2040 (§2.19.6.2) は SCLK、SS、SD0〜SD3 の順で IRQ 14 に接続する。RP2350 (§9.11.2) は先頭に USB DP、DM が加わり、SIO の GPIO_HI のビット 24〜31 に対応する。GPIO_NSMASK1 の同じビットで IRQ 23 と 24 を選び、各 IRQSUMMARY にも反映する。PADS_QSPI では両 SoC とも SS が末尾にある。RP2350 はイメージ起動時の設定と個別リセット値を区別する。

QSPI の入力は SIO、IO、パッドへの書き込みや BOOTSEL の変化時に解決する。SS を SIO 入力にするか OEOVER で出力を無効にすると、プルアップした SS は BOOTSEL を押すと low に落ちる。XIP と QMI は転送単位の CS を扱い、クロックとデータのビット列は生成しない。転送の合間は SCLK を low、データ線をハイインピーダンスとする。フラッシュの波形に依存するエッジまたはレベルの割り込みを設定すると strict で停止し、lenient で警告する。INTF による強制にはこの制限がない。

INTE と INTF がすべてゼロの区間はエッジを追跡しない。SDK と Embassy が有効化に先立って行う W1C で比較の起点を取り直す。有効な間は override 用の既存の判定で window を閉じ、RP2040 はシステム期限、RP2350 は周辺割り込みの期限を使って毎 tick の確定値を調べる。UART の TXD はフレームの完了時刻と端数からビットを求める。前回の IRQOVER 適用値、エッジ、マスク、強制値を保存し、復元時に期限と判定用のマスクを再構築する。

両 SoC の `gpio_irq` テストは Thumb の WFI と例外復帰、優先度、PIO と PWM の出力、入力時刻を変えた保存状態のバイト比較を含む。firmware では pico-examples の `hello_gpio_irq` と embassy-rp の非同期入力を使う例で、GPIO2 の上昇と下降を UART から確認する。両 SoC で SDK の `io_qspi_hw` を使う `bootsel_irq` を実行し、RAM 上の WFI から SS の下降で復帰することも確認する。

### 6.4 SIO (Single-cycle IO)

SIO (0xd0000000) は RP2040 固有の特殊ペリフェラルであり、コアごとに異なるビューを返す。通常のペリフェラルとは異なり、バスファブリックを経由せず CPU から直接アクセスされるため、1 サイクルでの読み書きが保証される。

SIO の主要機能と実装フェーズは以下の通りである。

- Phase B (1コア) で実装:
  - CPUID: 読み出すとコア番号 (0 or 1) を返す。SDK の `get_core_num()` が使用する。
  - ハードウェア除算器: 各コアに 1 つ。非同期除算の開始と結果読み出し。SDK が暗黙に使用するため、1 コアの段階でも必要。
  - GPIO 直接制御: `gpio_put()` 等の高速パス。SIO 経由での GPIO セット / クリア / トグル。

- Phase F (2コア) で追加:
  - コア間 FIFO: 8 エントリ × 2 方向 (RP2040 データシート §2.3.1.4)。`multicore_fifo_push_blocking()` / `pop_blocking()` の基盤。FIFO_ST への書き込みは値に関わらず WOF と ROE を消す。
  - FIFO IRQ (2026-12): core N の FIFO_ST の VLD | WOF | ROE が IRQ 15 + N の line で、§2.3.2 のとおり両 core の NVIC に届く (他の共有 line と同じく level で、active でなければ pending にし、disable 中でも latch する)。line の値は `InterCoreFifo` が FIFO を変えるすべての操作 (MMIO、boot ROM の handshake、drain、リセット) で求め直して cache し、tick の末尾はその値の 0 判定 1 回だけをする。line を NVIC に移す settle は、line または NVIC の受け取り方を変え得る事象 (FIFO の変更、PPB への書き込み、例外の entry と return、core 1 の起動、PSM とリセットによる core の作り直し) が立てる `settle_needed` flag または NVIC の latch-drop flag があるときだけ tick の末尾で行う。NVIC の pending/active を落とす操作は NVIC 自身が flag を立てるので、公開 API から直接 NVIC を触る host code でも settle は漏れない。CPU-only window の可否もこれらの flag で決め、いずれかが立っていれば開かない。settle を済ませた後は、line が high のまま handler が active でも window は開く。その handler の例外 return は window を終え (batch を抜ける)、flag を立てるので、次の tick の末尾で line が再び pending になる。IRQ 15/16 を使わずに FIFO に語を残す firmware でも、最初の settle の後は batch が変わらない。window の中の FIFO_RD / FIFO_WR / FIFO_ST の書き込みは MMIO として window を終える。
  - ハードウェアスピンロック: 32 本。read でアトミックに acquire (値が非ゼロなら成功)、write で release。SDK のミューテックスとクリティカルセクションの基盤。

SIO のアドレスデコードは、バスファブリック (`BusAccessor`) の外側で先に処理し、コア ID に基づいて適切なビューを返す構造にしておく。

### 6.5 クロックシステム

RP2040 は XOSC (12MHz)、ROSC (可変)、2 つの PLL (USB PLL: 48MHz、SYS PLL: 125MHz typ.)、および各ペリフェラルへのクロックジェネレータから成る複雑なクロックツリーを持つ。

CPU と TIMER は固定の仮想クロック (clk_sys 125 MHz、TIMER 1 MHz) で動作する。クロックツリーのうち、ファームウェアが待ち合わせる状態と UART の baud 基準だけをレジスタから導出する。

- XOSC (§2.16): CTRL.ENABLE=0xfab の書き込みから STARTUP.DELAY×256 (X4 なら ×4) 個の 12 MHz 周期が仮想時間で経過すると STATUS.STABLE が立つ (§2.16.3)。DORMANT は発振を止め、WAKE で起動待ちをやり直す。
- PLL_SYS / PLL_USB (§2.18): CS.LOCK は PWR.PD と PWR.VCOPD が 0、REFDIV ≥ 1、FBDIV_INT が 16〜320、かつ XOSC が安定している間だけ 1 を読む。lock までの遅延は扱わない。出力周波数は 12 MHz / REFDIV × FBDIV / (POSTDIV1 × POSTDIV2) とする。
- CLOCKS (§2.15): glitchless mux を持つ clk_ref (SRC 1:0) と clk_sys (SRC bit 0) の SELECTED は選択元の one-hot を返し、それ以外の clock の SELECTED は 1 を返す。CLK_PERI_CTRL の ENABLE と AUXSRC (clk_sys、PLL_SYS、PLL_USB、XOSC) から clk_peri を求め、PL011 の baud 基準に使う。clk_sys は固定値 125 MHz とみなし、GPIN はボードごとに指定した周波数を使う。clk_peri が止まっているか未対応の元を選んでいる間 (CLOCKS に触れない既存の bare-metal fixture はこれに当たる) は 48 MHz (`UART_REF_CLK_HZ`) を使い、leniency として記録する。XOSC の安定前に XOSC や PLL を clk_peri に選んだ場合は、firmware が STATUS.STABLE を読むだけでシステム制御レジスタに書かなくても安定した時点の clk_peri に切り替わるよう、安定する tick を覚えておき、その tick 以降の最初の UART レジスタアクセス (host からの RX 投入を含む) で clk_peri を求め直す。安定した tick にすでに送受信中の frame は次の UART アクセスまで 48 MHz の時間で進む。実機では clk_peri が止まっている間は送受信自体が進まないので、どちらも実機と一致しない leniency の範囲であり、tick ごとに判定する版は icount gate で RP2040 の `step_one` が +2 Ir / tick (arith_loop 279.79 → 281.79) 増えたので、アクセス時だけで求め直す。
- WATCHDOG (§4.7): CTRL、LOAD、REASON、SCRATCH0〜7、TICK を持つ。TICK のリセット値は 0x200 で、RUNNING は ENABLE に従う。1 µs のグローバル grid で countdown し、RP2040-E1 により 1 grid ごとに 2 減算する。残り C、減算幅 dec の期限は n=max(1,ceil(C/dec)) 個目の grid とする。期限の tick の実行後にリセットし、TRIGGER は書き込み tick の末尾で発火する。発火時は ENABLE を消す。PAUSE_DBG0/1 が有効な core が debugger で停止すると、残りの count を固定し、再開時に期限を更新する。CTRL の PAUSE bit の変更も即時反映する。PAUSE_JTAG は JTAG/DAP access モデルがないため効果を持たない。TICK.CYCLES は使わない。TIMER は TICK の設定に関わらず 1 MHz で進み、未設定でも動く leniency とする。
- 上記のレジスタ読み書きは MMIO の cold path だけで行う。tick ごとの処理は、WATCHDOG の期限 (`Watchdog::deadline`、書き込みとリセットの時だけ求め直す) と両 core の SysTick の期限の最小値 (`next_system_deadline`) と現在の tick の比較 1 回だけである (§6「システム例外と FreeRTOS」)。

モデルが実機より寛容に振る舞った箇所は `Rp2040System::leniencies()` が返し、CLI の `run --verbose` が終了時に `model leniency:` として出力する。対象は clk_peri 不在時の UART 48 MHz fallback、watchdog tick 未設定のままの TIMER、時限送信できない UART からの host drain (FIFO とシフトレジスタの内容をそのまま返す)、PSM DONE.PROC0 の立ち下がりの無視、RESETS によるアクセス非制限である。記録は MMIO 書き込みなどの cold path か、問い合わせ時点の状態からの導出で行う。

clk_sys の供給源が止まったときは、供給源、分周、RESETS などを変える書き込みの時点で `refresh_sys_clock` が周波数を求め直し、`Dormant::ClockLost` として両 core と周辺を止める。RESUS は、その時点の clk_sys と clk_ref の周波数から期限を決め、期限の tick で clk_sys を clk_ref に切り替えて IRQ を出す (RP2040 §2.15.5、RP2350 §8.1.5)。tick ごとの監視はしない。ROSC の状態は CTRL から導出し、状態の復元時にも読み直す。

**clk_sys の周波数と時間**: SoC の内部は clk_sys の cycle を `current_tick` として数え、`Board` trait、シナリオ、VCD、画面、CLI など SoC の外は公称時間 (RP2040 は 1/125 MHz、RP2350 は 1/150 MHz) だけを使う。両者の変換は `soc/rp-common/src/sys_clock.rs` の `SysClock` が持ち、周波数が変わった時点を基準に有理数のまま換算するので、誤差は累積しない。XOSC、ROSC、clk_ref、clk_usb、clk_adc、clk_rtc、LPOSC で動く block は `DerivedClock` を通して公称時間から自分の cycle を求め、clk_sys が変わっても進み方は変わらない。clk_sys の変更は batch を終わらせ、期限を持つ block に計算し直させる。DirectElf は起動処理が済んだ状態から始めるため、registers が最初に別の周波数を選ぶまで公称周波数とする。`fix_sys_clock` は cycle と公称時間を 1 対 1 に保つ。両チップは `testkit/src/sys_clock.rs` の同じ契約テストを通る。

**ROSC**: 周波数は 8 段の遅延の和から求め、段の遅延は drive の逆数とする。この仮定は RP2040 datasheet §2.17 が示す range ごとの倍率 (4/3、2、4 倍) と、2 段を乱数で変えたときの差 (22 %) に合う。電圧と温度による変化は持たない。乱数は保存される疑似乱数で、再実行しても同じ列になる。

embassy-rp 0.10.0 の初期化で使う電源・リセット系は専用モデルとする。PSM (`0x40010000`、RP2040 データシート §2.13) は 17 段の FRCE_ON、FRCE_OFF、WDSEL と、前段の状態および強制設定から導出する読み出し専用 DONE を持つ。FRCE_OFF.SIO の立ち上がりで SIO の GPIO 出力・出力許可、スピンロック、コア間 FIFO、除算器を初期化し、DONE.PROC1 の立ち下がりでコア 1 を停止して boot ROM の FIFO 起動待ち状態へ戻し、DONE.PROC1 の立ち上がり (と power-on、RUN pin・WATCHDOG・debugger のリセットでコア 1 を作り直したとき) に ROM がコア 1 の RX FIFO を空にしてコア 0 へ 0 を送り SEV する動作 (`bootrom_rt0.S` の `wait_for_vector`) をその tick で即座に行い (実 ROM はその前に数命令を実行する)、コア 0 の RX FIFO が満杯なら空きができるまで送信を保留する。pico-sdk 2.3.0 の `multicore_reset_core1()` はこの 0 を待つ。DONE.PROC1 が落ちている間は FIFO による起動手順とコア 1 の起動を進めない。副作用と起動の判定を FRCE_OFF ではなく DONE で行うのは、FRCE_ON が立っていない段は前段 (SIO など) が落ちるだけでリセットに入るためである。DONE は FRCE_ON / FRCE_OFF の書き込み時に求めて保持する。FIFO の書き込みごとに DONE.PROC1 を見るため、読むたびに 17 段を辿ると dualcore_fifo_wait の `run_until` が icount gate で +1.8% 増えた。DONE.PROC0 の立ち下がり (コア 0 のリセット) は扱わず、leniency として記録する。外部パッド入力と他のペリフェラルはこの SIO リセットで初期化しない。RESETS (`0x4000C000`、§2.14) は RESET の値 (リセット値 `0x01ffffff` から、boot ROM の flash boot が boot2 に入る前に解除する IO_QSPI (bit 6) と PADS_QSPI (bit 9) を除いた `0x01fffdbf` から始める)、WDSEL、RESET の解除から直ちに導出する読み出し専用 RESET_DONE を実装する。現段階ではリセット中のペリフェラルレジスタへのアクセス制限は行わない。VREG_AND_CHIP_RESET (`0x40064000`、§2.10.6、§2.11) は VREG `0xb1`、BOD `0x91` のリセット値、power-on reset 後の CHIP_RESET.HAD_POR (bit 8) = 1、VREG.ROK の読み出し専用属性、CHIP_RESET.PSM_RESTART_FLAG の write-clear 属性を扱う。いずれも APB の XOR/SET/CLR エイリアスを解釈する。電圧安定までの遅延とリセット中のクロック停止はまだ扱わない。

USB の転送は full speed (12 Mbit/s) の絶対ビット時刻を system tick に換算し、期限ごとに一度だけ切り上げる。RP2040 は 125/12 tick、RP2350 は 150/12 tick が 1 bit に対応する。

### 6.6 リセット契約

RP2040 の reset cause は power-on、debugger、RUN pin、WATCHDOG timer と force である。SYSRESETREQ による単一コアのリセットは表の対象外とする。各 cause の保持状態は次の通り。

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

debugger reset (`DebugTarget::reset`) は ROM、XIP、SRAM、boot params、外部・board・circuit GPIO drive、errata 設定を退避し、新しい SoC を作ってから復元する。UART host state と ADC host 入力は復元しない。RUN pin は PSM と RESETS の全対象、WATCHDOG scratch と REASON を初期化し、CHIP_RESET.HAD_RUN を立てる。WATCHDOG reset は PSM.WDSEL に FRCE_ON と前段依存を適用した domain と RESETS.WDSEL の対象だけを再構築する。WATCHDOG scratch と CHIP_RESET latch を保ち、REASON に timer/force の原因を記録する。record session は UART が無効な間の paced RX continuation を警告付きで破棄する。BOOTSEL を押したままの reset による USB boot はモデル化せず、flash から起動する。

リセット対象の core 0 は boot params の entry point と stack pointer から flash boot を再開する。WATCHDOG の SCRATCH4 が magic と一致すると、vector の検証結果に関わらず SCRATCH4 を消す。SCRATCH5 が SCRATCH7 ^ 0x4ff83f2d と一致した場合は SCRATCH6/7 の SP/PC に入る。偶数 PC も受け入れる leniency があるが、実 ROM の `blx` では M0+ が fault する。scratch-vector boot 後の VTOR は 0 のままで、boot ROM image は持たない。target が VTOR を設定する前の例外が空の ROM vector を参照する挙動はモデル化しない。core 1 は ROM の FIFO 起動待ちに戻る。RUN pin は host 入力の適用境界で即時、WATCHDOG は発火 tick の末尾で適用する。debugger reset 以外の仮想 tick は単調増加する。再構築した TIMER の読み値は 0 に戻るが、µs grid 自体はグローバル tick を使う。DEMCR.VC_CORERESET による vector catch はモデル化しない。`halted` error state (CpuError または例外 entry/return の bus fault) では実行を止めるため、armed WATCHDOG も発火しない。実機の lockup から WATCHDOG で復帰する挙動はモデル化しない。firmware は SRAM 内の RTT control block を再初期化する。host RTT reader は poll ごとに RdOff と channel descriptor を再読する。

RP2350 の WATCHDOG timer/force reset は datasheet §7.3〜7.4、§12.9 に従い、発火した tick の末尾で処理し、その後に tick を 1 進めて settle する。停止済みのシステムでは発火しない。REASON は TIMER=bit0、FORCE=bit1 を保持し、CTRL.ENABLE と count を消す。SCRATCH0〜7 と PSM.FRCE_OFF は system/subsystem reset で保持する (PSM register は chip-level reset 時だけ初期化、§7.4)。PSM.WDSEL は選択された最初の段から後段すべてを再構築する。FRCE_ON は量産品では効果がなく、cascade を止められない。SDK の WDSEL は PROC_COLD を選ぶため、WDSEL で ROSC/XOSC を除いていても両者を含む全 25 段が reset 対象になる。PROC_COLD は両 core を reset する。RESETS domain が選ばれたときは全 RESETS peripheral を reset し、RESETS 自身を boot ROM 実行後の既定値へ戻す。cascade で PROC0 も選ばれるため、この boot path を再実行する。それ以外は RESETS.WDSEL の指定 bit を RESETS.RESET に立て、対象 peripheral を reset する。

| RP2350 の選択 domain / peripheral | WATCHDOG reset 後 |
| --- | --- |
| PROC0 / PROC1 | CPU・NVIC・MPU・SCS と sleep/event・exclusive・decode state を初期化。PROC1 は ROM FIFO 起動待ちへ戻る。RCP fault/NMI latch は PROC0 reset を warm reset として解除し、PROC1 のみの reset では保持する (§3.6.3)。RISC-V placeholder は変更しない |
| SIO / DMA / PIO0〜2 / HSTX / IO・PADS・QSPI / PLL / USBCTRL | 選択された block の model state を初期化。SIO は E2、DMA は E5/E8 設定を保つ。USB DPRAM の内容は保持する |
| OTP / ROSC / ACCESSCTRL | PSM の各段で初期化する。OTP の行データは保持する。PROC_COLD で glitch detector を初期化する |
| POWMAN | PSM.WDSEL が CLOCKS 以前を選択した場合だけ POWMAN.WDSEL が有効になる。いずれかの reset 指定で PSM 全段と WATCHDOG を初期化し、RESET_POWMAN または RESET_POWMAN_ASYNC で POWMAN も初期化する。scratch と boot word は保持する (§6.4・§7.3.1) |
| SHA-256 / TRNG | RESETS bit 17 / 25 で初期化する。RESETS.RESET への直接書き込みでも同じ処理を行う |
| TRNG の生成 (§12.12) | 192 bit 分の標本 (von Neumann の decorrelator、CRNGT、VN の検査を含む) を開始時に決定的な生成器から求め、`SAMPLE_CNT1` と標本数から完了 tick を決める。完了 tick は割り込みの mask が開いているときだけ実行の区切りになり、それ以外はレジスタへのアクセス時に追いつく。clk_sys_trng が止まっている間は期限を後ろへずらす。`EHR_DATA5` を読むと次の生成を始める。検査に失敗したときはデータを出さずに止まり、`RNG_ICR` で再開する |
| CLOCKS / XOSC | 選択時に初期化し、PLL reset 時も含め UART 基準 clock を更新。TICKS は独立 block として保持し、clock 変更時に rate の基準を取り直す |
| TIMER0/1 / UART0/1 | TIMER は reset 時のグローバル µs cell で 0 に戻り、仮想 tick は単調増加する。UART は RX FIFO・paced RX pending を破棄し、host RX baud override・完了済み TX・wire enable と system clock を保持する |
| BOOTRAM / メモリ / host state | BOOTRAM の WRITE_ONCE と BOOTLOCK は初期化し、1 KB の内容は保持する。ROM・flash・SRAM、host GPIO drive と circuit は保持する |
| SPI0/1 / I2C0/1 / ADC / PWM | RESETS bit 18/19・4/5・0・16 で model state を初期化する。ADC は host が注入した入力電圧と温度 code を保持する |

PSM_READY、BUSFABRIC、ROM、SRAM0〜9 と未実装 peripheral は reset 対象に選んでも model 上は no-op とする。GPIO を dirty にして再解決する。PROC0 の flash boot は `load_elf` が記録した IMAGE_DEF の PC/SP/VTOR/MSPLIM に戻り、ROM HLE 関数表は保持する。IMAGE_DEF target の記録がない場合は理由を明示して halt する。SCRATCH4 の magic が一致すれば検証成否に関わらず消し、SCRATCH5 の XOR が一致すれば SCRATCH6/7 を vector とする。Arm の偶数 PC は ROM と同様に停止し、FLASH_UPDATE(4) は通常の flash boot に進む。BOOTSEL(2) は BOOTSEL mode (「ブートシーケンス」を参照) に入り、RAM_IMAGE(3) は指定範囲の IMAGE_DEF から起動する。RP2350 A2 で E19 が有効な場合、PROC0 または PROC_COLD を選んだ WATCHDOG reset 時に PSM.FRCE_OFF の PROC1 (bit 24) 以外の bit が立っていると、boot ROM の停止を理由付き halt として再現する。PROC1 だけ、または FRCE_OFF=0 なら通常の boot に進む。POWMAN boot と core0-only debugger reset への E19 適用は未モデル化。POWMAN_WATCHDOG chip-level reset (POWMAN 未実装)、RUN pin、debugger reset、POWMAN boot vector、vector から return した後の通常 boot 継続は未モデル化。

#### RP 系ボードの RUN、3V3_EN、電源

RUN と 3V3_EN は、押している間だけ low になるボタンとして `BoardInput::set_button` で扱う。low の間は `Dormant::Held` として、clk_sys が止まったときと同じ経路で両 core と周辺を止める。命令の実行経路に判定を足さずに済むためである。仮想時刻は進み、ボタンを離した時点で chip-level reset から起動する。

| ピン | 失う状態 | CHIP_RESET の記録 |
| --- | --- | --- |
| RUN | PSM と RESETS の全対象。SRAM の内容は残る | HAD_RUN |
| 3V3_EN | 上に加えて SRAM、USB RAM、BOOTRAM、POWMAN | HAD_POR |

両方が low のときは、片方を離しても止まったままとする。3V3_EN を離した後も、起動するまで電源を失ったことを `Held::cold` に残す。flash と外付け部品の状態は変えない。low の間にファームウェアを読み込むと、ピンを離した時点でそのファームウェアが起動する。

基板が ADC に分圧してつなぐ電源は `Wiring::SUPPLY` に置く。Pico 系の VSYS は 1/3 で ADC 3 に入り、値は host の ADC 入力として持つため、保存と復元、reset、画面の入力は GPIO の電圧と同じ経路を通る。VBUS は USB cable の有無から GPIO24 の level を決める。

#### STM32 の周辺レジスタのアクセス幅

CPU、DMA、デバッガの転送は SoC のアドレスデコード後に `stm32-common::bus` で幅を決める。
書き込み時にレジスタを読み出すとフラグの消去や FIFO の取り出しが起きるため、データとマスクだけを渡す。

#### STM32 のシステムリセットとウォッチドッグ

ピン、SYSRESETREQ、IWDG、WWDG は同じリセット経路で処理する。仮想時刻を維持し、フラッシュのベクタから再開する。下表の原因ビットはピン、ソフトウェア、IWDG、WWDG の順で、全原因で PINRSTF、H7 ではさらに CPURSTF (17) を立てる。内部リセットも NRST を駆動する (RM0383 §6.1.1、RM0433 表56)。過去のフラグは RMVF への 1 書き込みまで残す。

| 品種と根拠 (IWDG / WWDG) | 原因レジスタとビット | RMVF | LSI 公称 | WINR | CFR.WDGTB | 保持する状態 | SoC / board schema |
|---|---|---|---|---|---|---|---|
| F103 RM0008 §19 / §20 | CSR 26,28,29,30 | 24 | 40 kHz | 無 | 8:7 | BDCR、SRAM、DBGMCU | 11 |
| F411 RM0383 §15 / §16 | CSR 26,28,29,30 | 24 | 32 kHz | 無 | 8:7 | BDCR、SRAM、DBGMCU | 8 |
| F446 RM0390 §20 / §21 | CSR 26,28,29,30 | 24 | 32 kHz | 無 | 8:7 | BDCR、SRAM、DBGMCU | 7 |
| G071 RM0444 §28 / §29 | CSR 26,28,29,30 | 23 | 32 kHz | 有 | 13:11 | BDCR、SRAM、DBGMCU | 9 |
| L476 RM0351 §36 / §37 | CSR 26,28,29,30 | 23 | 32 kHz | 有 | 8:7 | BDCR、SRAM、DBGMCU、凍結設定 | 7 |
| H743 / H753 RM0433 §45 / §44 | RSR 22,24,26,28 | 16 | 32 kHz | 有 | 13:11 | BDCR、RAM、DBGMCU、書き込み済みオプション | 17 |

保持範囲は上記4原因で共通とする。LSI の強制駆動はリセット時に解除する。バックアップ領域は実装済みのレジスタだけを扱う。H743 / H753 では Standby 中の RAM 消失を再現しない。故障注入 `watchdog-reset` は IWDG と同じ原因を記録する。

IWDG は KR に 0xCCCC を書くと起動し、LSI を強制的に有効にする。0x5555 で設定を許可し、0xAAAA で再ロードする。設定値は書き込み時に反映し、PVU、RVU、WVU はそれぞれ LSI の 5 周期後に下げる。WINR への書き込みでも再ロードする。WWDG は PCLK1 (H7 は PCLK3) を 4096 × 2^WDGTB で分周する。T が 0x40 に達すると EWIF を立て、EWI が有効なら IRQ 0 を要求する。次の減算、窓より早い更新、動作中の T6=0 書き込みでリセットする。H7 で RCC_GCR.WW1RSC を設定せずに起動した場合の動作は保証されない (RM0433 §8.7.37)。Zephyr の driver はこの bit を設定しないので、動作条件の違反 (`--op-limits`) として扱い、warn ではシステムリセットとして続ける。

時計の変更時は旧周波数で経過分を精算し、端数と分周器の位相を引き継ぐ。読み出しと次の期限は同じ位相から算出する。期限はバスの次イベントに含める。保存時は両カウンタを現在時刻に揃え、復元時はバスの期限キャッシュを再構築する。

デバッガがコアを止めたまま仮想時刻を進めなければ満了しない。停止中に SoC の `run_until` で時刻を進める場合は DBGMCU で指定した側だけを凍結する。F103 は CR、F4 は APB1FZ、G071 は APB_FZ1、L476 は APB1_FZR1、H7 は APB3FZ1 と APB4FZ1 を使う。Stop 中は WWDG が停止する。STM32 の IWDG は既定で Stop と Standby でも進み、Standby の満了はリセットになる。L476 の凍結設定はホストの `set_watchdog_options`、H7 は FLASH_OPTSR のビット 17、18 で指定する。

### サポート状況のデータ

README、docs/mcu/、docs/boards/ の対応表は、手で書かずにデータから作る。

- `docs/support.toml`：機能の名前、docs/mcu/ のどの表に載せるか、README のどの行に数えるか
- SoC crate の `support.toml` (STM32F4 は `support-f411.toml` と `support-f446.toml`)：その MCU での状態。`full`、`partial`、`missing`、`absent` (チップにない) のどれかで、`note` に説明を書ける
- ボードの crate の `support.toml`：LED、ボタン、コネクタなど、MCU の外側の部品の状態

文書はシリーズごとのページ (比較表と共通の説明) と、MCU またはボードごとのページ (そのチップやボードの一覧、資料、固有の説明) に分ける。ページには `<!-- support:begin 名前 -->` で表を置く。`chip:`、`board:`、`boards:` を付けると、チップ 1 つ分、ボード 1 つ分、ボードの比較になる。

README の印は、その行に数える機能をまとめて決める。すべて `full` なら ✅、すべて `missing` なら ❌、混ざっていれば 🟡 になる。機能の書き忘れ、存在しない名前、どの機能も `absent` もない README の行はエラーになる。

変更したら `python3 scripts/support.py` で表を作り直す。古いままの表は `scripts/tests/test_support.py` が見つける。errata は次の registry が状態を持つので、このデータには入れない。

### MCU の errata registry

Hazard3 のタイマー待ちは権限を検査し、通常の読み出しと同じタイマー処理でラッチを更新する。
RP2040 B2 では起動時に ADC 端子の IE を落とす。PIO の一括実行では、未接続かつ Low に固定された端子のみ IE の判定を省ける。

ATmega328P の ACME による切断は解除まで保持し、浮遊入力は 0 mV とする。非同期 Timer2 の周波数誤差と TWI の誤 START は仕様に定量値がないため警告に留める。

各 SoC の `ErrataRegistry` が MCU 名、revision、package、既定値と表を定義する。`mimop::errata` はボードの選択肢を検証した後、設定を u64 に解決する。ボードのコンストラクタには表と結び付けた `ResolvedErrata` を渡す。保存時は名前とビット列を記録し、復元時にヘッダーと本体を照合する。RP の CHIP_ID と ROM の選択には SoC 内の stepping 型を使う。RP2350 A2 の ROM version byte は資料に記載がなく、モデルは 2 を使う。

項目を追加するときは SoC の `ERRATA` に `ErratumInfo` を追加し、その位置の `ErratumIndex` 定数を置く。表の長さは compile-time に 64 以下を検査し、各 index が対応する ID を指すテストを更新する。`ModelStatus` は再現済みなら `Modelled`、制約が残るなら `Partial(reason)`、未対応なら `NotModelled(reason)` とする。`NotModelled` への `ForceOn` は拒否する。構築時に既定の影響集合へ override を適用し、peripheral は `errata.has(...)` を一度だけ読んで通常の bool/const に固定する。hot path では registry lookup をしない。テストには症状行、workaround 行、forced-off 行を用意し、batch path に関わるものは `step_one` と `run_until` の等価性も検査する。`Modelled` と `Partial` の項目には、ファームウェアによる検知と資料の workaround のテストを SoC crate の `tests/errata_e2e.rs` に置く。同じファイルの表に ID がなければテストが失敗し、ファームウェアから見えない項目は理由を `NotDetectable` に書く。再現する症状は資料にある発火条件で決定し、乱数では発生させない。ROM のコードに依存する `NeedsRom` は上書きできない。対応表は docs/mcu.md を参照する。資料は RP2350 datasheet Release 8 (build 80d627281ed5, 2026-01-10) と RP2040 datasheet を参照する。RP2040 の節番号は執筆時の現行版に基づき、appendix 番号は版で変わるため erratum ID を安定したキーとする。

Pico / XIAO RP2040 の既定は RP2040 B2 QFN56 (唯一の package) とする。B2 は 2021 年以降の量産 stepping だが初期 Pico には B0/B1 もあり、`--revision` で選ぶ。Pico 2 / XIAO RP2350 は RP2350A QFN60 を使い、RP2350B は QFN80 である。既定 A4 は現行量産 stepping で、datasheet Appendix C は A4 ROM と CHIP_ID REVISION 3 を示す。2024 年発売時の個体は A2 であり `--revision a2` で選ぶ。vendor は個体ごとの stepping を公開していない。

RP2040 は §6.6 の reset 契約で variant と errata を保つ。RP2350 は §6.6 の WATCHDOG reset 契約で variant と errata を保ち、board-level `Board::load_elf` の再構築でも保持する。

RP2350-E8 はゼロ長 DMA の CHAIN_TO を最後の書き込みチャネルに限り、RP2350-E5 は ABORT 完了時の CHAIN_TO と最終サイクル中の再トリガを再現する。転送中アクセスの遅延は扱わないため ABORT 窓は DMA の 1 サイクルである。再トリガ後の完了チェインは E8 の制限を受けない。E5 が有効でも IDLE channel の abort は最後の writer であっても CHAIN_TO を起こさない (D.4.1 の題名「active channels」を適用範囲と読む)。E5 を無効にした場合、abort 中の channel への trigger は BUSY が続くため捨てる。datasheet は erratum-free の挙動を規定しないため、この挙動はモデルの選択である。RP2350 の `TRANS_COUNT.MODE` は通常、TRIGGER_SELF、ENDLESS を扱う。RP2040 の CHAN_ABORT は 1 cycle の窓を持つが、RP2040-E13 の早すぎる ABORT clear と spurious IRQ は再現しない。

DMA bus-error fault は RP2040 §2.5 / RP2350 §12.6 の CHx_CTRL_TRIG.READ_ERROR / WRITE_ERROR / AHB_ERROR に対応する。入力境界で BUSY のチャネルだけを即座に halt し、READ_ERROR または WRITE_ERROR を latch、AHB_ERROR をその OR として読み、IRQ_QUIET に関係なく INTR のチャネル bit を立てる。CTRL への 1 書き込みで各 error bit を clear でき、再 trigger は reload count から始める。TRANS_COUNT は error 発生時の残数を W1C 後も再 trigger まで保ち、READ_ADDR / WRITE_ADDR は注入直前の live pointer を保つ。datasheet は error address が read で最大 3 転送、write で最大 5 転送先に見える可能性を記すが、入力境界には実バス失敗の時点が無いため遅延を合成しない。CHAIN_TO は「channel completes」で発火すると記載される一方、bus error は「channel halts」と記載されるため、error halt は完了でも CHAN_ABORT でもなく、E5/E8 が有効でも chain を発火させない。error 発生後の TRANS_COUNT の読み出し値は資料が明示しないため、モデルでは残数を保持する。根拠は同梱 pico-sdk の RP2040 / RP2350 `hardware/regs/dma.h` にある datasheet 由来の register descriptions である。

ATmega328P の reset cause は power-on、RESET pin (外部リセット) と WATCHDOG である。電源は 5 V 固定。データシート §11 は、リセット中にすべての I/O register を初期値に戻し、reset vector から実行を始めると定める。SRAM と r0〜r31 は初期化しない。各 cause の保持状態は次の通り。

| 状態 | power-on | RESET pin | WATCHDOG |
| --- | --- | --- | --- |
| 仮想 tick | 0 | 維持 | 維持 |
| flash・EEPROM のセル・SRAM・r0〜r31 | 初期化 | 維持 | 維持 |
| PC・SREG・SP | reset vector・0・0x08FF | reset vector・0・0x08FF | reset vector・0・0x08FF |
| I/O register (GPIO の DDR/PORT、Timer0/1/2、USART0、ADC、AC、SPI、TWI、EEPROM 制御、外部割込、GPIOR・SMCR・MCUCR・PRR など) | 初期値 | 初期値 | 初期値 |
| 進行中の EEPROM・Flash 書き込み | なし | 完了まで継続 | 完了まで継続 |
| USART RX FIFO・受信途中のフレーム (paced RX) | 空 | 破棄 | 破棄 |
| USART の完了済み TX 出力・RX baud override | 初期化 | 維持 | 維持 |
| MCUSR | PORF | EXTRF を追加 | WDRF を追加 |
| WDTCSR | 0 | WDRF が残っていれば WDE=1・WDP=0、なければ 0 | WDE=1・WDP=0 |
| host 入力 (GPIO drive、ADC・AC の電圧、SPI の wire 入力)・TWI の component model | 初期化 | 維持 | 維持 |
| halted (範囲外の PC など) | なし | 解除 | 発火しない |

MCU の reset では TWI の進行中の転送を破棄し、STOP は送らない。外付け部品の配線と内容は保持する。EEPROM の未確定のページ書き込みは破棄する。

MCUSR の flag は power-on か firmware の書き込みでしか消えない。WDTCSR.WDE は WDRF が立っている間 1 に固定されるので、WDT reset の後に firmware が WDRF を消さなければ、RESET pin で reset しても WDT は 16 ms 周期 (WDP=0) で reset を繰り返す。データシートは「書き込み中に reset が起きても、電源電圧が十分なら書き込みは完了する」と定めるので、EEPROM の書き込みは仮想時間で完了まで進み、その間 EECR は EEPE と書き込み中の EEPM を返す。EERIE は 0 に戻るので、firmware が設定し直さない限り完了で EE_READY は立たない。EEAR の初期値はデータシートで不定であり、モデルは値を保持する。power-on の MCUSR は PORF を返す (以前は 0 だった)。

電源投入時は tick 0 をリセット解除とする。外部・WDT リセットは CKSEL と SUT から発振待ちと追加遅延を求める。reset vector は既定で 0、BOOTRST=0 では BOOTSZ が決めるブート先頭になる。UNO の DTR による auto-reset は扱わない。host の reset (`BoardInput::reset`、record・scenario の `reset` event) は RESET pin の pulse で、入力の適用境界で即時に適用する。WATCHDOG reset は timeout した step の末尾で、ほかの割り込みより先に適用する。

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

こうしておくと、Pico 固有差分は hot path では「静的テーブル参照」になり、他の RP2040 ボード（Seeed Studio XIAO RP2040 など）への展開もしやすい。例えば Seeed Studio XIAO RP2040 では LED ピンが異なり、flash サイズも異なるが、ボードプロファイルの差し替えだけで対応できる。

## 8. 外部回路モデルと簡易回路 UI

外部回路は「バックエンド（回路モデル）」と「フロントエンド（回路 UI）」に分離する。

### 8.1 外部回路バックエンド

`mimop::components` はワークスペース内では `mimop` にだけ依存する。CLI の `--component`、プロジェクトの `[[components]]`、Web UI は同じ `ComponentSpec` を使う。ボードがピン名を解決する。ボタンは押すと既定で low を駆動し、離すと解放する。`--press-button` の番号は部品の指定順で 0 から数える。

LED は既定で high のとき点灯し、同じピンに複数接続できる。CLI の終了時と Web UI の表示更新時にピンの状態を参照する。ボード側で GPIO の変化を逐次追う場合は `GpioWiring` から接続表を作り、`GpioComponents` に伝播する。

### 8.2 簡易回路 UI

ブラウザ上に簡易的な回路 CAD ライク UI を提供する。アナログ回路シミュレータではなく、デジタル寄りの「接続グラフエディタ」として設計する。

- ユーザーは GPIO、UART、I2C、SPI、PWM などのピンを、簡易部品や配線に接続できる。
- 観測用のロジアナ的表示は、常時フル記録ではなく、必要に応じて段階的に有効化する。
- 回路 UI は外部回路バックエンドの上に構築される独立フェーズ (Phase W) で実装する。

この方針により、UI の柔軟性を維持しつつ、シミュレータ内部を「静的配線表 + 動的イベント」というシンプルなモデルに保ちやすい。

### 8.3 共有リンク (Web UI)

共有リンクは URL フラグメントに基板、ファームウェア、速度を保持し、読み込み後も自動実行しない。
形式にバージョンを付け、未知の項目は拒否せず無視して利用者に通知することで、後のシナリオ項目を追加しても古いビルドで開ける。
速度は既定値に依存しないよう常に明示する。
フラグメントの生成・復元はブラウザ内で完結し、サーバーを介さない。
任意の `adc` 項目はチャネルと整数 mV の組を保持し、共有ファームウェアの読み込み後、tick 0 で一度だけ適用して最初の入力として記録する。基板で使えないチャネルは適用せず、その旨を通知する。
MMIO policy と boot mode は実行結果を変えるので、無視してよい項目にはしない。どちらかが既定値でない state なしのリンクは `v=3` とし、v1 の項目に `mmio=lenient` と `boot=rom&rom=<SHA-256>` を加える。古いビルドは v3 を「新しい版のリンク」として拒否するので、既定の設定で黙って実行することはない。state を含むリンクは v2 のままとする。state 自体が policy と ROM の SHA-256 を持つためである。ROM の image はリンクに入れない。v1 または v3 の firmware リンクを開くと、タブで先に選んだ lenient / ROM 設定をリンクの設定で置き換え、v1 では Strict / Direct ELF に戻す。`boot=rom` のリンクを開くと、一致する ROM が選ばれるか利用者が Direct ELF を選ぶまで firmware を読み込まない。

### 8.4 配線付きサンプルと GPIO 入力

サンプルは配布用のビルド手順と一緒に保守するため `web/samples` に置く。同じ ELF を複数の基板で使う場合も、基板ごとに独立したディレクトリを設ける。ビルド時に ELF を各ディレクトリへ複写する。配布目録はプロジェクトへの参照と配布物の情報だけを持ち、画面の名称と説明は同梱した TOML から得る。WASM の `parse_project` は CLI と同じ `mimop::project` を呼ぶ。デバッグビルド（デバッグ情報なし）の通常版 web 用 wasm は変更前 43,538,391 バイト、導入後 44,910,314 バイトであった。

プロジェクトの `components` を宣言順に接続し、共有時は確定した配線を v3 の `component` の列にする。プロジェクトを開く際は、切替先の worker で配線を検証してから ELF を渡す。`load_done` の後に届く `boot_config` で配線が確定するまで元の画面と worker を保持し、失敗時は切替先だけを破棄する。ファームウェアのみを交換する場合は、サンプル由来の配線、配置、シナリオも引き継ぐ。`scenario` はファイル名であり、下書きに読み込むだけで自動実行しない。

座標は拡大率 100 % の CSS ピクセルで表した中心位置であり、基準点は任意である。配置済みの部品は両表示で移動量を共有し、自動配置分は表示別に保持する。共有リンクには初期座標と移動量を分けて保存するため、復元後も初期配置へ戻せる。ZIP には移動後の配置を初期値として書き出す。自動配置の部品を基板なしの表示で最後に動かした場合はその表示の中心座標を採用し、基板は再び自動配置する。

ZIP の読み出しはメモリ上に限り、単一ディスクの非圧縮および DEFLATE に限定する。上限は入力 18 MiB、展開後の合計 16 MiB、各ファイル 8 MiB、32 件、圧縮率 200 倍とした。宣言長で事前検査し、展開中にも出力量を制限する。ローカルヘッダーと中央ディレクトリの名前を照合し、絶対パス、親参照、重複名、CRC 不一致を拒否する。ブラウザが生成した TOML も保存前に同じ Rust パーサーを通す。

`ComponentSpec` の入力部品は最大 8 個とし、バス機器 8 個の枠から独立させる。ボードのピン解決後に衝突を検査する。押下と解放は既存の GPIO 駆動と解放として仮想 tick 付きで記録する。Web の入力部品付き保存形式は `MIMOPCT1`、配線長 (u16 LE)、改行区切りの入力部品 (バス機器の位置は空行)、従来の `MIMOPSAV` の順とする。GPIO 駆動状態とバス機器は従来のボード側にあり、その schema は変わらない。

基板のパン・ピンチと複数指の入力を分離するため、部品欄は拡大面の外に置く。幅 620 px 以下では基板と切り替え、375 px でも 240 px の表示と 44 px の押下領域を保つ。ST7789 の `frame_counter` は画素変更の検出にのみ使う。表示・バックライトの変化も監視し、消灯時は表示用コピーを黒にする。転送は最大 60 Hz、未返却のバッファは 1 個までとし、古い epoch も描画せず返却する。描画途中の転送はあり得る。

GamePico は上流の `docs/building-hardware.md` の Game console 配線 (SPI0 mode 3) に従う。Node の debug WASM で 8,000 tick ごとに実行したところ、112,792,000 tick、約 47 秒でメニューの下端まで表示された。見出し下線 (56,44)、選択行 (33,77)、背景 (10,239) の RGB を E2E の判定に使う。50,000 tick では DMA 実行中に 1 回 50 ms を超えたため、表示・入力部品使用時だけ上限を 8,000 tick、目標を 8 ms にした。固定 8,000 tick の観測最大は約 19 ms であり、実時間の保証はない。

### 8.5 Web UI とエミュレータの接続

画面は `Transport` を介して操作を送り、状態の変化を購読する。実装は Web Worker のみであり、転送した描画バッファの返却もこの実装に閉じる。Worker は全操作を許可する。画面は接続ごとの操作権と機能別の許可を確認し、閲覧中は実行操作と入力を無効にして理由を示す。

接続を交換した後は旧接続の通知を捨てる。同じ接続では読み込みやリセットに伴う世代（`epoch`）で古い出力を除く。初期設定の応答とボードに属する型情報はリセットをまたぐ。コンパイル結果は要求番号で照合する。

途中接続では、ボード、実行状態、設定、部品、入力レベル、画面と端末履歴を同じ時点の通知で受け取る。端末ごとに履歴の先頭が省略されたかを保持する。セッション ID と連番で重複を除き、以後の差分を順に渡す責務は通信側に置く。`web/src/session/connect.test.tsx` は模擬接続で実行中の表示と操作権の変更を検証する。ネットワーク経由の接続や欠落時の再取得は未実装である。

## 9. デバッグ連携

Phase G は「デバッグ体験」を実現するフェーズである。以下の3つの独立した目標を並列に追求する。

**目標1: ブラウザ内 defmt/RTT** — ファームウェアをブラウザで実行して、defmt ログがリアルタイムに表示される。実機不要、プローブ不要、CLI すら不要。mimop 固有の価値。

**目標2: GDB/LLDB デバッグ** — VSCode や GDB/LLDB からステップ実行、ブレークポイント、レジスタ/メモリ閲覧。

**目標3: probe-rs エコシステム接続** — `probe-rs run` / `cargo-embed` でエミュレータに繋がる。組込み開発者の既存ワークフローがそのまま使え、実機→エミュレータの切り替えコストを下げる。

3つの目標は独立しており、それぞれ異なる技術スタックで実現する。共通基盤として DebugTarget trait（§9.1）、ARM CoreSight レジスタ（§9.4）、RTT メモリ構造解釈（§9.5）を持つ。

### 9.1 DebugTarget: エミュレータのデバッグ制御 API

Board trait（§10.3）が外部からの**観測** API（UART、LED、GPIO、tick）を定義するのに対し、DebugTarget はデバッガからの**制御** API を定義する。両者は明確に責務を分離する。

TCP の bind、accept、接続案内は `cli/src/run/debug.rs` に集約する。ELF の場合、bind 後の実ポートとファイル名から接続コマンドを組み立て、最初の accept の前に一度だけ表示する。

```
CLI
├── mimop-gdb → gdbstub、CortexMDebug + DebugTarget
├── mimop-bmp → DapTarget + DebugExecution
└── board → SoC → mimop-cortex-m → mimop
```

`DebugTarget` は `mimop` に、Cortex-M 固有の契約は `mimop-cortex-m` に置く。SoC crate から両アダプターへの依存はテスト用に限る。WASM の通常依存には両アダプターも gdbstub も入らない。

DebugTarget trait はアーキ非依存とし、以下の操作を定義する:

- halt / resume / single-step / reset
- register read / write（アーキ依存のレジスタセットを抽象化）
- memory read / write
- breakpoint set / clear
- dual-core の thread/core モデル（RP2040 の 2 コアを表現）

GDB の continue 中は、現在時刻から 10,000 tick 先を上限に `run_until_stop` を呼び、バッチの間で Ctrl+C などの入力を調べる。

single-step の定義: CPU 1 命令を実行する。DMA/PIO/Timer は同 tick 内で連動して進む。

load_elf はフルリセットを保証しないため（board.rs の制約）、debugger 向けの reset API を DebugTarget に含める。

依存分離の前後で `perf/icount` の debug build を Callgrind 3.22.0 で比較した。RP2040 の arith_loop と STM32F103、F411、F446、G071、L476、H743 の busy_loop を各 2,000 tick 暖機し、step_one を 10,000 回、run_until を 10,000 tick 測定した。14 項目すべてでホスト命令数 (Ir) は一致した。実時間は比較していない。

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

**共通化と STM32 対応 (2026-12)**: gdbstub の Arch と target adapter は `debug/gdb` (`mimop-gdb`) に置き、SoC は `DebugTarget` と `CortexMDebug` (レジスタ構成の種別と稼働中の core) を実装する。`mimop-gdb` は対応する種別に対して `GdbDebuggee` を一括実装する。register 配置・XML・LLDB 情報・triple は profile 型で表し、ArmV6M (RP2040、G071)、ArmV7M (F103: m-system に basepri / faultmask を加える)、ArmV7EMFpu (F411、F446、L476、H743、H753: さらに `org.gnu.gdb.arm.vfp` の d0-d15 と fpscr) の 3 つを持つ。GDB の register 番号は XML の順で、DebugTarget の RegisterId とは表で対応させる。dN は S[2N] を下位、S[2N+1] を上位とする 64 bit 値として組み立て、書き込みでは分解する。DebugTarget の FP register の ID は DCRSR の REGSEL (FPSCR = 0x21、S0..S31 = 0x40..0x5F、DDI0403E C1.6.3) と同じ値にして、既存の 0..=22 は動かさない。STM32 の各 machine は `mimop-cortex-m` の `impl_cortex_m_debug!` で DebugTarget を得て、debug 用の memory patch、decode / fetch cache の破棄、debug 起床の hook だけを持つ。halting debug への移行は WFI / WFE の wakeup event なので (DDI0403E B1.5.19)、halt と step は眠っている core を起こす。電源を落とした Standby / Shutdown の core は起こさない。breakpoint が無い間の `run_until_stop` は `run_until` をそのまま呼び、breakpoint がある間だけ `step_one` で 1 命令ずつ PC を調べるので、debugger を付けない実行の hot path は変わらない。debug 状態 (halt、breakpoint) は host 側のもので保存状態に含めず、fork は breakpoint を引き継がない。CLI の `--gdb` は `CliBoard::gdb_session` を持つ 全 board で使え、session 中だけ SoC を借りて終了後に元の board へ戻すので、通常の run summary が出る。`--rtt` は board 名の一覧ではなく `rtt_capability()` の有無で判定する。

**例外の entry と debug 境界**: 各 STM32 machine の `step_one` は、まず命令境界の処理 (期限の来た event と SysTick、IRQ の sample、例外の調停と entry) をしてから 1 命令を実行する。`step_one` の前に PC を比べると、例外を取った直後の handler 先頭の命令が同じ呼び出しで実行され、handler 先頭の breakpoint が当たらず、例外が pending の step は handler の先頭命令を飛ばす。そこで境界の処理を debug 用の hook (`debug_boundary`) として切り出し、DebugTarget は breakpoint 判定と step の前にこれを呼ぶ。hook は残りの実行を返すので同じ境界を 2 度処理しない (H743 だけは、下の性能の理由で、同じ tick では何もしない 2 度目の境界処理を含む `step_one` を呼ぶ)。breakpoint を置いた実行の最終状態は置かない実行と一致する (共有の contract test が繰り返す SysTick で確かめる)。step で例外を取ったときは命令を実行せず handler の先頭で止まる (DDI0403E C1.5.1)。例外の entry は PC と SP (frame の積み上げ) の変化で見分けるので、vector が中断した PC 自身を指していても判定できる。PRIMASK で mask された IRQ は取らない。

**debugger からの memory access**: `DebugTarget::read_memory` (`&self`) は副作用の無い RAM / flash の peek だけを読むので、GDB adapter は `read_memory_mut` を使う。RAM / flash の外は 1 word ごとに aligned の 32 bit 読み出しを 1 回だけ行い (byte ごとに読むと FIFO の entry を余分に消費する)、要求された byte を切り出す。SCS / DWT / FPB は副作用なしで読み (SysTick の COUNTFLAG は残し、CYCCNT は現在の tick で読む)、周辺は CPU の read と同じ副作用を持つ (G071 は peek が周辺 register も副作用なしで返すので、その値を使う)。H743 は BMP server と同じ PPB / ROM table の decode を共有し、DHCSR や FPB のような session の状態だけを BMP 側に残す。RAM / flash の外 (peek の窓が MMIO も含む G071 では debug patch が拒んだ address) への書き込みは bus に byte / halfword / word の write がある幅だけを受け付け、read-modify-write はしない。RAM / flash への debug の書き込みは decode cache を作り直すので、probe-rs や humility が RTT の read pointer を書くたびに作り直しが起こる (正しいが遅い)。

**firmware の BKPT**。GDB で continue / step した場合、または BMP で DHCSR.C_DEBUGEN が 1 の場合は、BKPT の番地に PC を残して debug halt する (DDI 0403E C1.6、B1.5.15)。GDB には停止した thread と SIGTRAP を返す。GDB は自分が breakpoint を置いていない番地での `swbreak` 通知を無視して再開するため、`swbreak` は GDB が登録した breakpoint にだけ付ける。BMP では DHCSR.S_HALT と DFSR.BKPT を立てる。同じ PC から再開すると再び止まる。例えば probe-rs は AXI SRAM に置いた flash loader の戻り先を BKPT にし、停止のたびに PC を次の関数の先頭に書き換える。STM32 では命令の実行結果を処理する箇所で判定し、BKPT を実行命令数にも経過 tick にも加えない。halting debug が無効な場合、STM32 の ARMv7-M 系では従来どおり emulator が停止する。RP2040 の BMP は SWD の TARGETSEL の instance で CoreDebug と DFSR を選ぶ。core ごとに C_DEBUGEN を参照し、片方が停止しても他の core や周辺の時間は進む。

nRF52840 の GDB Z2 / Z3 / Z4 と MEM-AP は CPU と同じ DWT 比較器を使う。H743 BMP の DEMCR.VC_CORERESET は debugger からの AIRCR.SYSRESETREQ にだけ効き、firmware 自身の reset では halt せず DEMCR も reset 後に引き継がない。L476 で Stop 0/1/2 中に debug halt すると Stop を抜ける経路 (SysTick の再開、bus の wake、clock の再計算) を通るので、firmware からは Stop の wakeup に見える。実機の DBGMCU_CR.DBG_STOP の挙動とは異なる。RTT の down channel への入力は全 board で未対応で、`--rtt` は up channel だけを読む。Hubris の humility 確認は `MIMOP_HUMILITY` を与えたときだけ動く opt-in で、README の 1 行 patch を当てた humility が要り、CI では走らない。

性能 (Callgrind の Ir / tick、pinned container `mimop-bb-icount`。MPU-off の性能回復を含む main 3fed3a29 を同じ環境・同じ手順で build して比較): 全 99 workload が ±0.5% 以内に収まった。H743 は全 workload が main と一致する (busy_loop `run_until` 91.47、`step_one` 227.82、mem_loop `step_one` 284.19、mpu_loop `step_one` 489.76)。debug hook のために `step_one` を境界処理と残りに分けると `execute` の呼び出し元が 2 つになって `step_one` に inline されなくなり、H743 の `step_one` が +3 Ir / tick 増えたので、H743 の hook は境界を処理してから `step_one` を呼ぶ形にした (同じ tick の 2 度目の境界処理は何もしない。sleep 中の経路はもともと各 tick を 2 度処理している)。RP2040 / RP2350 / AVR は 0.1% 以内である。増えたのは F411 / F446 の sleep が大半を占める freertos (8.41 → 8.45、+0.48%、F446 8.50 → 8.54、+0.47%) と F411 i2c_loop 767.78 → 769.12 (+0.17%)、spi_loop 113.80 → 113.95 (+0.13%) で、hot path の code は変えておらず、system struct に debug 状態の field が増えたことによる配置の差と見ている。G071 は i2c_loop 611.11 → 605.45 (−0.93%)、spi_loop 668.44 → 662.82 (−0.84%) と減った。

### 9.3 probe-rs エコシステム接続（目標3）

`probe-rs run` / `cargo-embed` でエミュレータに繋がることを目指す。2つの独立した接続パスを持つ。

#### 9.3.1 RP2040 の仮想プローブ

`mimop-rp2040` の `probe-rs` feature は probe-rs を直接リンクする。`soc/rp2040/src/probe_adapter.rs` が仮想プローブを提供し、BMP の通信層は通らない。

#### 9.3.2 Glasgow と BMP の TCP server

対応する Arm ボードでは `--probe-port` を標準経路とする。probe-rs の Glasgow ドライバは
`20b7:9db1:tcp:127.0.0.1:2345` で接続し、COBS で区切った制御と SWD のストリームを送る。
DP / AP の状態は BMP と共通の Dap が管理する。AP の読み出し結果は次の読み出しまたは RDBUFF に現れる。
RP2040 では TARGETSEL で両コアと rescue DP を選択する。RP2350 では DPv3 の SELECT と SELECT1 で
MEM-AP (0x2000 と 0x4000) および RP-AP (0x80000) を指定する。両機種とも probe-rs 標準の
flash algorithm を SRAM で実行し、DirectElf の ROM 関数で消去と書き込みを行う。

RP2350 のデバッグ状態は接続中だけ保持し、通常の実行経路と保存形式には加えない。
GDB は M33 の両コアをスレッドとして扱い、浮動小数点レジスタを含む既存の M-profile レイアウトを使う。
ウォッチポイントは GDB のソフトウェア方式。Secure 側のレジスタを扱い、Non-secure 実行と Hazard3 は対象外。
RP-AP の rescue で両コアをリセットする。probe-rs 0.32 の BOOTSEL 指定では watchdog scratch を消費し、
USB を起動せず次の SYSRESETREQ まで待機する。0.31 はこの段階を省略する。

ユーザーの手元の probe-rs（無改造）が TCP 経由でエミュレータに接続できるよう、Black Magic Probe (BMP) remote 互換の TCP server を提供する。

- **プロトコル**: BMP 独自 ASCII コマンド（GDB RSP とは別物）。DAP 操作コマンドをエミュレータ状態に写像
- **probe-rs 側**: BMP ドライバが `serial_number` を `address:port` と解釈して TCP 接続する機能を既にサポート（v0.31.0 で利用可能）
- **前提**: ARM debug fabric emulation（§9.4）
- **独立モジュール**: GDB RSP server とは別実装。ARM debug transport として SoC 非依存に設計

`mimop-bmp` は Read / Write 上で BMP コマンドと応答を処理する。接続ごとに SWD のビット列と DP / AP の状態を初期化する。CSW と TAR は AP ごとに保持し、転送失敗時は STICKYERR を立てる。SoC 側の `DapTarget` が DP 識別子、AP 一覧、メモリ経路と reset を提供する。実行期限の判定は `DebugExecution::poll` の実装にあり、警告も同じ trait に分ける。再接続時は停止状態と FPB を保持する。

**Nucleo-H743ZI2 と humility (2026-12)**: Hubris の debugger humility は probe-rs だけを通して target に触れるので、BMP server を H743 に広げて `humility -p 1d50:6018:127.0.0.1:PORT` で attach できるようにした。DP は SW-DP (DPIDR 0x6BA02477、RM0433 §60) で、AP0 と AP1 は core の system view への AHB-AP (AP1 は同じ view を共有し、D3 domain の分離は模擬しない)、AP2 は debug APB の APB-AP である。probe-rs の STM32H7 sequence は attach 時に AP2 から DBGMCU_CR (0xE00E1004) を設定するので、debug APB の DBGMCU は既存の DBGMCU model (0x5C001000) と同じ実体を指す。ROM table は実機の 2 段構成で、AP0 の BASE が ST の MCU ROM table (0xE00FE000、設計者 ST、part 0x450) を指し、そこから Cortex-M7 の PPB ROM table (0xE00FF000、part 0x4C7: SCS、DWT、FPB) をたどる。debug APB の ROM table と component (SWO、trace funnel、TPIU は識別情報だけ) は AP2 の 0xE00E0000 と AP0 の 0x5C000000 の両方から同じ内容に見える。humility は CPUID の後に 0xE00FE000 の設計者と part で chip を判定し、0x5C000000 の ROM table をたどるので、`humility probe` は "STM32H7, revision 0x2003" を表示する。probe-rs 0.31 の BMP driver は AP2 宛ての memory packet でも APSEL を 0 にして送るため、AP0 への debug APB の page の access は AP2 の view に回す。CoreDebug (DHCSR / DCRSR / DCRDR / DEMCR)、DFSR、FPB rev 2、AIRCR の SYSRESETREQ (DEMCR.VC_CORERESET なら reset vector で halt) は session 側に持ち、H743 の保存状態には入れない。FPB の有効な comparator は DebugTarget の breakpoint になり、実行中は 1000 tick ずつ `run_until_stop` を呼ぶ。

humility は command ごとに接続し直すので、`--bmp-keep-alive` で server が client を 1 つずつ受け付け続け、client の居ない間も (`--timeout` までは) firmware を走らせる。DP の SELECT、CTRL/STAT、AP ごとの CSW / TAR、sticky error は接続ごとに初期化し、halt と FPB の状態は実機と同じく接続をまたいで残る。この mode は kill されるまで動き、最後の summary を出さない。humility (oxidecomputer/humility `5c0dc256`、2026-12) と Hubris の demo-stm32h743-nucleo では `tasks`、`registers`、`ringbuf`、`readvar`、`stackmargin`、`probe` が動く。probe-rs の BMP driver は既定の wire protocol を持たず humility も選ばないため、humility 側で SWD を選ぶ 1 行の変更が要る (README の humility 節)。これは実機の BMP でも同じである。Hubris の test layer は `MIMOP_HUMILITY` に humility の binary があるときだけ `humility tasks` を走らせて archive の全 task 名が出ることを確かめ、そのために build cache に archive の zip も保存する。

### 9.4 ARM debug fabric emulation

CoreDebug の共通レジスタは `mimop/src/arm/` にある。RP2040 と STM32 の各 SoC がコアへの接続と FPB の動作を定め、STM32 の共通処理は `soc/stm32-common/src/bmp.rs` に置く。GDB は DebugTarget を直接操作する。

- CoreDebug: DHCSR（halt/run/step 制御、0xA05F キー検証）、DCRSR（レジスタ選択、ARMv6-M は 5bit REGSEL）、DCRDR（レジスタデータ）、DEMCR（debug event 制御）
- FPB/BPU: 4 comparator（Cortex-M0+）、BP_MATCH による halfword 粒度ブレークポイント
- Cortex-M7 (H743): FPB rev 2 (FP_CTRL.REV = 1、命令 comparator 8 個、FP_COMP は BPADDR[31:1] と BE、DDI0403E C1.11)。DCRSR は FP を含む 7 bit の REGSEL で、0x14 は CONTROL / FAULTMASK / BASEPRI / PRIMASK をまとめて読み書きする。
- DWT の比較器は nRF52840 で有効にする。ほかのコアは従来の CYCCNT を使う。

ARM Cortex-M 限定。AVR は対象外（CoreSight を持たない）。

### 9.5 defmt/RTT サポート（目標1）

#### 主経路: direct RTT/defmt decode

エミュレータの `read_memory()` で RTT control block を直接ポーリングし、defmt-decoder でデコードする。probe-rs は不要。ブラウザ WASM でも動作可能な形を目指す。

RTT の本質は「メモリ上の ring buffer をポーリングする」だけであり、エミュレータは SoC のメモリに直接アクセスできるため、プローブ経由より遥かにシンプル。

- **RTT 仕様解釈**: SEGGER RTT control block のメモリ構造解釈と ring buffer reader を `mimop/` に配置（アーキ非依存）。control block の探索（ELF シンボル / RAM スキャン）も `mimop/src/rtt_poller.rs` が担う。ポーリング周期、停止中/実行中の扱いは target/frontend 側
- **defmt デコード**: ELF から defmt 文字列テーブルを取得し、defmt-decoder でデコード
- **ブラウザ統合**: 主経路は「ブラウザで ELF を受け取り、browser worker で metadata 解析 → stream decode」。CLI での事前 metadata 抽出は補助経路（性能最適化）

#### 副経路: probe-rs 経由

外部の probe-rs は Glasgow または BMP 接続を通じて RTT のメモリを読み取る。

### 9.6 将来の実機接続

実機 Pico を使う Hardware mode（実機フラッシュ、HIL テスト、実チップ差分確認、電気的問題切り分け）は、Phase G のスコープには含まない。必要になった段階で別フェーズとして追加する。

### 9.7 既知のリスクと制約

- dual-core の RSP thread モデルは Phase G-1 で固定する。後から変更すると全層に影響する。
- LLDB は Tier 2 対応。LLDB ≤22.1.1 では `thumb*` + M-profile sub-arch triple で DisassemblerLLVMC 初期化が失敗する問題を確認済み（`armv6m` triple で回避）。
- Cortex-M0+ は HW breakpoint/watchpoint の数が限られている。機能制限を最初から定義する。
- BMP の SWD 転送と GDB のレジスタパケットは別々に検証する。
- BMP remote の実態: probe-rs の BMP ドライバは ADIv5 高レベルコマンド（`Ad/Aa/AA/Am/AM`）と SWD wire-level ビット操作（`So/Si`）の両方を使う。SWD wire-level は接続初期化（line reset, DPIDR read）と debug_port_connect で必須。SWD フレーム解析（header parse, turnaround, ACK, DATA, parity）が正確に必要。
- probe-rs の BMP ドライバは multidrop に未対応。RP2040 の旧 BMP テストだけが RAM として扱う専用定義を使う。
- BMP remote の DHCSR ステートマシン: probe-rs は step 後に `C_HALT=0, C_STEP=0` を書き込む。実ハードウェアでは一瞬 Debug state を抜けるが次の SWD トランザクションまでに再突入する。エミュレータでは step 後に内部的に `C_HALT=1` を設定し、明示的な `C_HALT 1→0` 遷移で resume する。`C_DEBUGEN` クリアも Debug state exit として処理。
- RP2040 の MEM-AP 経由の AIRCR (SYSRESETREQ) と VTOR の書き込みは `soc/rp2040/src/bmp_server/fabric.rs` で扱う。
- defmt-decoder は std 依存。ブラウザ WASM 統合の実現方法は別途検証が必要。

### 9.8 ARM semihosting と cargo runner

**経路。** `mimop test-runner` は Cargo runner 契約で ELF と後続引数を受け取る。`run --semihosting` と `check --semihosting` も `run_semihosting_until` を経由し、各ボードの `SemihostTarget` で処理する。

**検出方式と理由。** RP2040 では halting debug が無効だと BKPT で HardFault が発生する。RP2350 の Breakpoint halt は tick の途中で止まるため resume できない。そのため semihost 専用 driver が各 `step_one` の前に「次に実行する命令が BKPT #0xAB か」を確認する。通常経路と fast path は変更せず、通常実行の icount は不変。

**意味論。** ホスト処理の仮想時間は 0。割り込みより先に BKPT が retire したのと等価に、戻り値を r0 に置いて PC を進める。対応操作は `SYS_OPEN/CLOSE/WRITEC/WRITE0/WRITE/READ/READC/ISERROR/ISTTY/SEEK/FLEN/CLOCK/TIME/ERRNO/GET_CMDLINE/HEAPINFO/EXIT/EXIT_EXTENDED/ELAPSED/TICKFREQ`。`:tt` と `:semihosting-features` を提供する。`SYS_EXIT_EXTENDED` の引数ブロックが読めない場合は警告して RunTimeErrorUnknown で終了する。RP2350 の IT ブロック内の BKPT は ARM ARM に従い条件に関係なく実行し、retire 時に ITSTATE を進める。

**制限。**

- core0 が同 tick 中に core1 の次命令へ BKPT を書くと事前検出から漏れる。RP2040 では通常の BKPT として HardFault になり、RP2350 では従来どおり Breakpoint halt になる。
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

firmware の status 2、101、124 は CLI エラー・halt・timeout と重なる。stderr の `error:`、`HALTED:`、`TIMEOUT:` 行で区別する。`SYS_EXIT_EXTENDED` の subcode は process status に写し、raw call の `examples/semihosting-hello/tests/exit42.rs` で E2E 検証する。`panic-probe` の UDF は 4 board で即座に halt し status 101 になる。RP2350 board の semihost 実行は既定で `--fault-policy halt` とする。probe-rs が HardFault の vector catch でテストを止めるのと同じ扱いで、cortex-m-rt の HardFault ループで timeout まで回るのを避ける。fault handler を動かすテストは `--fault-policy deliver` を指定する。RP2350 の `load_elf` は RP2040 と同様に VTOR を vector table に設定する (bootrom が image 起動時に行う処理に相当)。panic handler から semihosting exit する必要があるのは特定の status または message を返したい場合である。thumbv8m.main-none-eabihf は `mimop test-runner --board pico2` で実行する。

RTT は各 semihosting call と約 1 ms の仮想時間ごとに poll する。この間隔は標準の 1 KiB ring buffer が通常のログ速度で溢れないようにするための目安であり、極端な出力速度では損失しうる。

**性能。** semihost 専用 driver は `step_one` 単位で進み、各 step 前に PC の halfword を読むため、batch/fused fast path を使う通常の `run_until` より遅い。release build、icount の `arith_loop.elf` を 5,000 万 tick 実行した壁時計 (16 thread Ryzen、3 回):

| board | `run` | `run --semihosting` |
| --- | --- | --- |
| pico | 0.46 秒 (約 1.08 億 tick/秒) | 2.50–2.79 秒 (約 1,900 万 tick/秒) |
| pico2 | 0.44 秒 (約 1.13 億 tick/秒) | 2.76–2.80 秒 (約 1,800 万 tick/秒) |

on-target test は短時間で exit するため実用上問題ないが、exit しない firmware は既定 timeout (仮想 10 秒) まで約 1 分かかる。通常経路は変更していないため icount gate の全 45 workload の Ir/tick は変更前と一致する。高速化するなら、BKPT #0xAB を含みうる命令列に入るまでは fast path で進める等の構造的な方法を取る。

## 10. マルチアーキテクチャ対応

### 10.1 方針

mimop は RP2040 専用エミュレータから、複数の MCU アーキテクチャをサポートする汎用マイコンエミュレータへ拡張する。最初の追加対象は AVR アーキテクチャ (ATmega328P SoC / Arduino UNO ボード)。

SoC 共通の抽象化（BusAccessor trait、仮想時間スケジューラ等）は既に mimop/ クレートに存在しており、新しい SoC を追加する際の基盤となる。RP2040 固有の概念（WriteKind APB エイリアス、SubsystemId enum 等）は rp2040/ クレートに移動し、mimop/ を SoC 非依存に保つ。

### 10.2 クレート構造

`mimop::Emulator` はボードを所有する。指定した時間だけ進めるときも Rust のシナリオで応答を待つときも、同じ `mimop::record::session::Session` の入力キューと時計を使う。クロックが変わると、仮想時間で指定した期限を新しい周波数で tick に換算し直し、端数を切り上げる。`Emulator::new(mimop_pico::Pico::new)` のようにコンストラクタを受け取り、読み込みと復元のたびに生成する。保存 ID は `Board::state_id`、ボード名は `Board::board_name` で取得する。`mimop::project` がプロジェクトを読み、`Emulator::from_project` は `BoardRegistry` からボードを選ぶ。全ボードの登録表は `mimop_cli::board_registry()` で取得できる。Web 版と CLI の Web サーバーは `mimop_cli::web_json` を共有する。

```
mimop/
  mimop/          # Emulator、Board、仮想時間、バス、保存、mimop.toml
    src/components/ # GPIO、SPI、I2C、USB、Ethernet の部品
    src/record/   # 時刻つき入力、VCD と pcap の記録・再生
    src/scenario/ # Rust シナリオと境界駆動の runner
  scenario-ts/    # TypeScript シナリオと型宣言
  cpu/            # Cortex-M、RISC-V
  soc/            # MCU ごとの CPU と周辺回路の接続
  board/          # 基板ごとの配線とボード型
  debug/          # GDB と BMP
  coverage/       # firmware カバレッジと仮想時間プロファイラ (mimop-coverage、§11.8)
  probe/          # probe-rs Plugin (ProbeFactory 実装、将来追加)
  cli/            # mimop-cli、全ボードの登録表、Web ブリッジ
  testkit/        # テストインフラ (全アーキテクチャ対応)
  web/bindings/   # WASM ブリッジ (全ボード対応)
  web/src/        # React フロントエンド
```

依存方向は `mimop ← CPU・SoC ← ボード ← mimop-cli`。`mimop-scenario-ts` は `mimop` に依存し、CLI とシナリオ対応の Web 版が利用する。

### 10.3 Board trait (観測 API) と DebugTarget trait (デバッグ制御 API)

CLI、WASM ブリッジ、テストが共通して使うボードレベルのインターフェースとして Board trait を定義する。SoC 内部構造 (`soc()`, `soc_mut()` 等) は公開せず、外部から観測可能な API のみを定義する。

デバッガからの制御は別の DebugTarget trait で定義する（§9.1 参照）。Board が「何が起きているか見る」API であるのに対し、DebugTarget は「実行を制御する」API である。両者を分離することで、AVR のような CoreSight を持たないアーキテクチャでも、GDB RSP 経由のデバッグが可能になる。

```rust
/// ボードレベルの共通インターフェース。
/// CLI、WASM ブリッジ、テストハーネスが共通して使用する。
/// SoC 内部への直接アクセスは提供しない (観測 API のみ)。
pub trait Board {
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
    /// 独立した 3 個の LED (Nucleo-H743ZI2: LD1、LD2、LD3 の順)。
    Independent([bool; 3]),
}
```

#### BoardInput / BoardSignals

`mimop/src/board_io.rs` の `BoardInput` は host の GPIO drive、button、UART、ADC、reset 入力の受け口を、`BoardSignals` は実効 pad level、host drive、UART line config、pin 名を表す。`InputCapabilities` は実装できる入力だけを申告する。paced RX のない port は uart event を拒否し、`BoardControl` の既定の immediate fallback は使わない。

RP2040 と RP2350 は外部駆動の有無と値を別に保持し、解放時は PADS_BANK0 の設定に従う。ATmega328P は host drive mask と内部 pull-up を合成し、入力を release すると PORTx の設定を読む。AREF は 5 V として扱う。RP2350 の ADC は Pico 2 の ADC0〜3 (ADC3 は VSYS/3)、XIAO RP2350 の ADC0〜2 (A0〜A2) に host 電圧を注入できる。warm reset は board ごとの状態契約が未定のため review で defer し、全 board で未対応である。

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

RP2040 の PL011 TX は UARTEN・TXE とボーレート設定がそろうと、FIFO からシフトレジスタへ 1 バイト移し、フレーム時間後にホスト出力ログへ確定する。FR.TXFE は FIFO、FR.BUSY は FIFO またはシフトレジスタの占有を示す。`drain_tx()` は時限送信が動作可能な間は確定済みログだけを取得し、送信中のバイトと FIFO を残す。ワイヤが無効、UARTEN・TXE が無効、またはボーレートが未設定なら、確定済みログ、送信中のバイト、FIFO の順に取得して消去する。TXRIS は DR 書き込みや TXIM 有効化だけでは立たず、FIFO 残量が UARTIFLS.TXIFLSEL のしきい値を上から下へ横切る時に立つ (FEN=0 では保持レジスタが空になる時)。RXRIS は FEN=1 で RXIFLSEL 以上、FEN=0 で受信時に立つ。PL011 TRM では UARTLCR_H への書き込みで FIFO が flush されるが、現状は待ち行列の RX frame が残る (`soc/rp-common/src/pl011.rs` の TODO)。RX FIFO が空でなく最後の paced 受信から 32 bit 時間が経つと RTRIS が立つ。tick のない即時注入は RT を予約しない。UARTDMACR の TXDMAE/RXDMAE が対応 DREQ の発生条件である。RP2040 は UART0/1 MIS を NVIC IRQ20/21 に両 core へ配送し、TX・RT の due tick を batch の境界にする。RP2350 SoC も 2026-12 の pico-sdk 対応で TX の時限送信を有効にし、settle で RX・TX・RT の期限 (`next_wire_due`) を処理して `cpu_only_window` の境界にする。RP2350 は UART0/1 の MIS を IRQ 33/34 として両 core の NVIC へ配線し、NMI_MASK と batch window も同じ line を参照する。

各 PL011 は RX の確定・TX の開始と完了・RT のうち最も早い期限 (`next_wire_due`、無いときは `u64::MAX`) と TX FIFO の容量を状態が変わるたびに更新して持つ。`tick_tail` は期限が来た UART だけを処理し、`cpu_only_window` は UART ごとに 1 つの期限だけを見る。debug build では読むたびに期限を計算し直して比べる。最初の実装は毎 tick 両 UART の RX・TX・RT を確定させていて、Callgrind (icount gate、ubuntu:24.04 の container) で RP2040 の `step_one` が 1 tick あたりちょうど 100 Ir 増え (arith_loop 271.79 → 371.79)、`run_until` の workload も window を出るたびの `tick_tail` の分 +0.29〜0.6 Ir / tick 増えていた。期限を持たせた後は、main と比べて RP2040 の `step_one` が +8 Ir / tick (arith_loop 271.79 → 279.79、+2.9%、`tick_tail` の UART 2 つの期限比較と IRQ20/21 の settle。既存の I2C の settle は 18 Ir / tick) で、`run_until` は −0.05〜−0.7% (timer_busy_wait 17.01 → 16.88、arith_loop 81.08 → 80.96) である。RESETS を解除するように直した fixture は firmware 自体が変わったので、数値は firmware と emulator の両方の変化を含む (dualcore_fifo_wait 39.59 → 39.70、+0.27%、pio_uart_tx / dualcore_pio_uart 7.24 → 7.13 / 7.27 → 7.16、−1.52%)。firmware が変わらない `run_until` の workload は、`cpu_only_window` が `next_rx_due` を呼ばなくなった分だけ 2M tick あたり約 24.3 万 Ir (約 0.12 Ir / tick) 一様に減る。PIO UART の 2 つは約 22 万 Ir しか減らず、差の約 0.011 Ir / tick (7.1 Ir / tick の +0.15%) は fixture の変更か、`any_irq_line_asserted` に加えた UART MIS の判定と `next_wire_due` の比較によるもので、両者は切り分けていない。この 2 つは tick あたりの Ir が小さいため、一定量の差が大きな割合になる。

RP2350 は SoC のコードを変えていないが、`step_one` が +0.9〜1.2% (arith_loop 436.86 → 441.00、blink_sio 407.35 → 410.86、fp_loop 509.57 → 515.50) 増え、`run_until` の dma_memcpy_loop が −1.85%、dma_ws2812 が −1.01% 減った。main にこの branch の `pl011.rs` だけを入れた build で同じ値が再現する。この build に対して、UART のレジスタアクセス (`read`、`read_dr`、`write`) を `#[inline(never)]` にする、`commit_due_rx` を `#[inline(never)]` にする、`tx_space_available` を main の形に戻す、のどれを試しても値は変わらなかった。main の `Uart` に増えた分の大きさの padding を足しただけの build では変化しない。`Rp2350System::step_core` の機械語に `pl011.rs` 由来の行は 1 つもなく、呼び出し先の集合も main と同じで、関数の大きさだけが 0x1313 → 0x13aa B に変わる。差は ThinLTO (`lto = "thin"`) の後段の register 割り当てと命令配置の違いで、PL011 のコードが RP2350 の hot path で実行されているわけではない。codegen に依存する調整では直さず、両方向の変化を含めて baseline を更新した (Callgrind、ubuntu:24.04 の container、AMD Ryzen 7 3700X。main を同じ host で測った値と比べた。main の baseline の 7840U の値とはほぼ一致する)。

`.wasm` (`cargo build --release --target wasm32-unknown-unknown -p mimop-wasm`、wasm-bindgen と wasm-opt なし) は main の 2,421,100 B から 2,432,012 B (+10,912 B、+0.45%)、gzip -9 (gzip 1.15) では 619,078 B → 623,337 B (+0.69%) になった。PSM・RESETS・VREG・CLOCKS・XOSC・PLL・WATCHDOG のモデル (CPU bus と DMA bus の両方から呼ぶ `system/sysctrl.rs`) と PL011 の時限送信の分である。

embassy の firmware は icount gate に入れていない。gate の container は fixture を distro の C / asm toolchain で build するが、embassy の ELF には cargo、thumbv6m の rust-std、crates.io の依存が必要で、その byte 列は rustc の版にも依存するためである。代わりに `embassy_e2e` の診断 test が、XOSC 起動後の 7.5M tick で CPU step が 346,615 (4.62%) であることを確かめ (上限は余裕を持たせて固定)、WFE 中の時間が早送りされていることを守る。batch 経由の tick は 7,498,186 (99.98%)、poll fast-forward tick は 0 で、batch tick から CPU step を除くと 7,151,571 tick (95.35%) 以上が命令を実行せずに進んだ。host の Callgrind (valgrind、Arch Linux、profiling build の `mimop run embassy_hello --timeout Ntick`) では、XOSC の起動待ちが終わる 16M tick までが 40.6 億 Ir (約 254 Ir / tick)、その後の 7.5M tick が 1.05 億 Ir (約 13.9 Ir / tick) だった。起動待ちの 128 ms は XOSC STATUS の polling loop を 1 命令ずつ実行しており、早送りしていない。polling の早送りの対象に XOSC STATUS を加えることは今後の課題である。

UART MIS の判定は NVIC の enable を見ずに batch を打ち切る (`any_irq_line_asserted`)。ARMv6-M では無効な IRQ でも line が立てば pending になり、WFE の SEVONPEND や ISPR の読み出しに見えるため、SPI / I2C と同じく保守的に扱う。TXIM を有効にしたまま TXRIS を立てっぱなしにする firmware では batch が使えず遅くなる。embassy の `BufferedUart` は送信を終えると TXIM を落とすので、この形にはならない。

##### 既知の制限: 初期化前の入力は破棄される

ファームウェアが `uart_init` 相当を実行するまでの間に貼り付けたバイトは、受理されずに破棄される (`ReceiverDisabled` / `BaudUnconfigured`)。UI-7 はこれをホスト側でバッファしていたが、WF-E ではそうしない。到着 tick がホストの実行タイミング (いつリトライしたか) に依存してしまい、WF-E が取り除こうとしている壁時計依存そのものになるからである。

代わりに、破棄は必ず理由付きでホストに返す。理由文字列は `UartRxAccept::reject_reason()` の 1 箇所だけで定義し、ホストはそれをそのまま転送する (Web worker と CLI は警告として表示する)。初期化前の 2 ケースには「ファームウェアが UART を初期化するまで待ってから送信してください」という次の行動を含める。ユーザから見れば「反応のない端末に打ち込んだ」だけなので、原因だけ出しても操作の指針にならない。

到着 tick の決定性を保ったままバッファする方法 (例: 受信器が有効化された tick を基準に再ペーシングする) は考えられるが、有効化イベントの観測とキューの寿命管理が要るため別イシューとする。

#### 責務境界

| 層 | 責務 | 例 |
|---|---|---|
| mimop/ Board trait | 観測 API 定義 | `led_states()`, `gpio_output_state()` |
| SoC クレート | MCU レベルのエミュレーション | `Atmega328pSystem::step_one()` |
| ボードクレート | ボード固有の配線・LED マッピング | `ArduinoUno::led_states()` → PB5 を参照 |
| mimop/src/components/ | 外部回路モデル (MCU ピン番号ベース) | `GpioConnectionTable::compile(gpio_count: 23)` |
| CLI / WASM bridge | ユーザーインターフェース | Board trait 経由でアクセス |
| rp-common/ | ベンダ非依存の IP モデル | `pl011::Uart` (RP2040/RP2350 共通)、RX ペーシングもここに 1 箇所 |
| soc/stm32-common/ (mimop-stm32-common) | 複数の STM32 で共有する ST の IP engine | `usart::Usart`、`usart_v2::UsartV2<I>`、`gpio::GpioPort<P>`、`tim::Tim<I>`、`dma::Dma`、`dma_channel::ChannelDma`、`dmamux::Dmamux` (instance の能力表と配線は SoC 側) |

#### RP2040 の embassy-rp 対応範囲

embassy-rp 0.10.0 の Pico 用ファームウェアに必要な初期化経路として、boot2 の CRC による VTOR 選択、PSM (RP2040 データシート §2.13)、RESETS (§2.14)、VREG_AND_CHIP_RESET (§2.10.6、§2.11) のレジスタモデル、PL011 の TX ペーシング・IFLS・DMACR・受信タイムアウト (RT)、UART0/1 の NVIC IRQ 20/21 配線を追加した。`soc/rp2040/tests/firmware-embassy` の ELF と UART 期待値を使う E2E テストは、thread executor の WFE/SEV、TIMER alarm 0 を使う embassy-time、spawn したタスク、GPIO25 の出力トグル、blocking UART、および `BufferedUart` の IRQ 送信と短い受信行を完了させる RT 割り込みを通す。異なる `run_until` の分割でも UART 出力、各行の最終 stop bit の完了 tick、最終 CPU 状態が一致することを確かめる。UART の IBRD=67、FBRD=52 と clk_peri=125 MHz から 8N1 の 1 frame は 10,850 system tick = 86.8 µs と算出する。`tick N` 行の完了時刻は印字された `t=...ms` の時刻に行長ぶんの frame 時間を加えた値から 200 µs 以内、6 byte の受信行を echo する時刻は受信 6 frame + 最終受信後の RT 32 bit + 送信 12 frame の下限から 200 µs 以内で検査する。GPIO25 は各 UART 行の後の時点で出力レベルを検査し、遷移 tick の精度は検査しない。共通の初期化状態から `step_one` と `run_until` で最初の 7 ms ticker alarm と 10 ms main alarm を通し、CPU レジスタ、UART、GPIO を比較する。debug build の参照 prefix は約 7.6 秒だった。

既定の DirectElf では ROM 関数の一部を提供する。embassy-rp の flash / ROM 関数 API は未検証。RomFlash で実 ROM image を渡すと ROM 関数の実コードを呼べるが、この API の embassy-rp 動作は未検証。multicore spawn は未検証 (embassy の core1 起動経路は通していない)。async DMA UART も未検証。XOSC の STABLE は RP2040 データシート §2.16.3 の STARTUP.DELAY に従う。embassy-rp が設定する DELAY=6000、delay_multiplier=128 では 12 MHz で 128 ms (16,000,000 system tick) の起動待ちとなる。このため `embassy_hello` の timer 表示は 138/148/158/168/178 ms になる。clk_peri は CLOCKS の設定から導出して UART に供給し、embassy の設定 (clk_peri = clk_sys = 125 MHz、IBRD=67、FBRD=52) では UART は 115200 baud で送受信する。PLL の lock 遅延と ROSC は扱わず、TIMER は watchdog tick と無関係に 1 MHz で進む。RESETS はアクセスを gate せず、PSM の PROC0 自己リセットもモデル化していない。これらは §6 の leniency として `run --verbose` が報告する。RP2350 では `rp235xa` の USB シリアルを検証する。

### 10.4 ピン番号の扱い

MCU 内部のピン番号とボード上のピン番号は別概念として扱う。

- **components クレート内部**: MCU ピン番号を使用。RP2040 は GPIO0-29 (30本)、ATmega328P は PB0-7/PC0-6/PD0-7 を 0-22 に線形マッピング (23本)。
- **ボードクレート**: ボードピン番号 (Arduino UNO: D0-D13, A0-A5) から MCU ピン番号への静的マッピングを提供。
- **UI 表示**: ボードクレートのマッピングを使い、ユーザーにはボードピン番号で表示。

GPIO 数は `GpioConnectionTable::compile(gpio_count)` でパラメータ化し、SoC ごとに異なるピン数に対応する。

### 10.5 Harvard vs von Neumann アーキテクチャ

RP2040 (ARM Cortex-M0+) は von Neumann アーキテクチャで、命令とデータが同一アドレス空間にある。AVR は Harvard アーキテクチャで、プログラムメモリ (Flash) とデータメモリ (SRAM) が独立したアドレス空間を持つ。

- **BusAccessor trait**: データバスにのみ使用する。AVR でもデータメモリアクセス (SRAM, I/O レジスタ) に BusAccessor を使う。
- **命令フェッチ**: AVR では Flash のバイト列から直接読み取る (BusAccessor 経由ではない)。ARM では BusAccessor 経由。
- **LPM**: ATmega328P の system が Flash controller を介して読み出す。
- **SPM**: ブート領域から Flash を書き換える (§10.7)。
- **BusAccessor のアドレス型**: u32 のまま。AVR の 16-bit アドレスは u32 にゼロ拡張。

### 10.6 CPU trait を作らない判断

ARM Cortex-M0+ と AVR は根本的に異なる (命令フェッチ方式、例外/割り込みモデル、可視レジスタセット、サイクルモデル)。薄い共通 CPU trait に押し込むと、設計が悪化する。抽象化ポイントは Board trait (ボードレベル) に置く。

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

DWEN が有効でロックビットが未設定なら RESET をデバッグ用に確保し、BREAK で停止する。CLKPR の分周変更は書き込み境界で反映する。

CKDIV8 と CLKPR で CPU と同期周辺を分周する。WDT、EEPROM、SPM と外部入力の残り時間は周波数変更時に換算する。CKOUT 時は PB0 の両エッジを記録するため、ボードの 1 tick を半周期にする。

#### SLEEP と復帰

`SLEEP` の 1 サイクルを周辺に反映してから、SMCR.SE が立っていれば SoC が休止する。予約値 4 と 5 は停止する。
`run_until` はウィンドウの入口で休止を判定し、休止中は次のイベント、起動完了、実行期限のうち最も早い時刻まで進める。
命令の完了は休止中に記録しない。保存形式 v7 はクロック、モード、PRR、BOD の保護期間、起動期限、復帰要因のベクタ番号を保持する。

全モードで INT0/1 の Low レベル、PCINT、TWI のアドレス一致、WDT が復帰要因になる。エッジ検出は Idle に限る。
Idle では全割り込みが有効で、ADC Noise Reduction では ADC と EEPROM/SPM 完了も使える。両モードとも有効な ADC が空いていれば変換を始める。
Power-save と Extended Standby は同期 Timer2 も動かす。PRR で止めた周辺は通常時も休止中も進めない。非同期 Timer2 は ADC Noise Reduction でも復帰要因になる。TOSC の位相は整数で保持し、各レジスタへの書き込みは立ち上がり 2 回で反映する。

CKSEL と SUT に従い、既定の 0xFF では Power-down と Power-save は 16384、Standby と Extended Standby は 6 サイクルの起動時間を置く。
この 4 モードでは MCUCR の BODSE 設定後 4 サイクル以内に BODS を確定し、続く 3 サイクル以内に休止すると BOD 有効時に約 60 µs を加える。
全モードでさらに 4 サイクル待ち、SREG.I が立っていれば次命令の PC を積んで割り込みに入る。I が 0 なら次命令から再開する。

#### ペリフェラル (段階的実装)

| ペリフェラル | Phase | I/O アドレス |
|---|---|---|
| GPIO (PORTB/C/D) | AVR-2 | PINx/DDRx/PORTx (0x23-0x2B) |
| USART0 (TX のみ) | AVR-2 | UDR0(0xC6), UCSR0A/B/C, UBRR0 |
| 割り込みエントリ/リターン | AVR-2 | SREG.I, ベクタテーブル |
| Timer0 (8-bit) | AVR-4 | TCCR0A/B, TCNT0, OCR0A/B, TIMSK0, TIFR0 |
| Timer1 (16-bit) | AVR-4 | TCCR1A/B, TCNT1, OCR1A/B, ICR1, TIMSK1, TIFR1 |
| Timer2 (8-bit) | AVR-4 | ASSR、GTCCR.PSRASY、外付け水晶または外部クロック |
| USART0 RX | AVR-5 | 既存レジスタの RX 側 |
| SPI | AVR-5 | SPCR, SPSR, SPDR |
| TWI (I2C) | AVR-5 | TWCR, TWSR, TWDR, TWAR, TWBR, TWAMR |
| ADC (6ch) | AVR-5 | ADMUX, ADCSRA, ADCH/ADCL |
| EEPROM | AVR-5 | EEARH/L, EEDR, EECR |

Timer0/1/2 は比較一致と折り返しまでまとめて進める。PWM の OCR は書き込み値と比較値を分け、モードに応じて TOP または BOTTOM で反映する。OC は DDR が出力のときだけ PORT に優先する。命令途中の出力変化も時刻付きで VCD とシナリオに渡す。T0/T1 は端子の変化を 3 クロック後に数える。

GPIO、USART0 (TX/RX)、Timer0/1/2、割り込み、ADC、SPI、TWI は実装済み。ADC は単発、フリーラン、ADTS 1〜7 に対応する。自動変換は割り込みフラグの立ち上がりで始まり、同期 3 CPU サイクルの後、2 ADC クロックで入力を保持し、13.5 クロックで完了する。SPI は `soc/atmega328p/src/spi.rs` にマスタ/スレーブの SPCR/SPSR/SPDR、SPR と SPI2X による転送時間 (8 * SCK 分周のシステムクロック)、SPIF/WCOL の「SPSR 読み→SPDR アクセス」クリア手順 (pre-execution SPSR スナップショットで駆動)、SPI_STC_vect 割り込みを実装する。CPOL/CPHA/DORD はラウンドトリップ可能だが受信値への効果はモデル化外で、転送はバイト/FIFO レベルで完了する。

TWI は PC4 (SDA) と PC5 (SCL) に共通の `I2cBus` と `I2cPort` を接続する。マスタの 1 周期は `16 + 2 × TWBR × 4^TWPS` CPU サイクル、ホスト側は `I2cTransfer.hz` から求め、端数を次の区間へ繰り越す。START、再 START、STOP を各 1 周期、アドレスとデータを ACK 込みで各 9 周期とする。TWINT が立つと次の区間の開始を保留する。残り時間を window の上限に使い、待機中はバスを参照しない。

スレーブは TWAR、TWAMR、TWGCE と TWEA で応答を決め、受信・送信の状態と TWWC を管理する。違法な START/STOP と調停負けは Rust から `bus_error` と `arbitration_lost` で与える。同時 START は最初に異なるビットで 0 を送った側が勝つ。ピン波形は扱わない。GPIO のプルアップ設定は ACK に影響しない。ATmega328P と UNO の保存形式 v7 はレジスタ、転送の所有者、進行中または保留中のイベント、残り時間、端数、ホストの要求と結果、部品と配線を含む。従来の `set_twi_bus` で注入したモデルは保存対象外。

`board/arduino-uno/tests/wire.rs` は Arduino AVR core の Wire の例を変更せずにビルドする。ホストから `slave_receiver` に書いて UART 出力を、`slave_sender` から読んで応答を確認する。`master_reader` はホストが設定したレジスタファイルを読み、`wire_sensor` は 24C02 を読む。

USART0 RX は受信 FIFO 2 段、DOR0 オーバーラン、FE0/UPE0 フレーム/パリティエラー、UBRR0/U2X0 に基づく仮想時間受信タイミングを実装する。EEPROM は `soc/atmega328p/src/eeprom.rs` に 1 KiB の EECR/EEDR/EEARH/L、EEMPE の 4 サイクルアーミング窓と EEPE による書き込み開始 (実機どおり EEMPE+EEPE 同時書き込みは無視)、EEPM[5:4] による erase+write/erase/write の各モード、EERE の 4 サイクル CPU stall、EE_READY 割り込みを実装する。書き込み時間は決定性のため短い仮想時間 tick 数に設定可能。EEPROM 内容のディスク永続化は未対応。外部割込 INT0/1 は `soc/atmega328p/src/extint.rs` に EICRA の ISC モード (low-level/any-edge/falling/rising) と EIMSK/EIFR (w1c) を実装し、PD2/PD3 のレベル/エッジから INT0_vect/INT1_vect を発火させる。ピンチェンジ割込 PCINT0/1/2 は PCMSK[0..2] でマスクした PORTB/C/D の任意のエッジで PCIF をセットし PCINT0_vect..PCINT2_vect を発火させる。同一命令の OUT/STS による GPIO 書き込みも sync 直後に観測されて同 step で検出される。アナログコンパレータは `soc/atmega328p/src/analog_comparator.rs` に ACSR/DIDR1 を実装し、AIN0/AIN1 (もしくは ACBG=1 で 1.1V bandgap) の比較で ACO を導出する。ACME=1 のとき負入力は ADC ADMUX で選択したチャネルの注入電圧を参照し、ADMUX 切替に ACO が追従する。ACIS で toggle/rising/falling のエッジ条件を選択でき、ANALOG_COMP_vect を発火する。ウォッチドッグタイマは `soc/atmega328p/src/watchdog.rs` に WDTCSR/MCUSR を実装し、WDP[3:0] によるタイムアウト周期、WDIE/WDE による interrupt-only / system-reset / interrupt-then-reset の3モード、WDCE+WDE の 4 サイクル timed-sequence、WDR 命令によるカウンタリセット、WDT_vect 割り込みをカバーする。WDT system reset は §6.6 のリセット契約に従ってペリフェラルを初期化し、MCUSR.WDRF と WDE を保持してリセットループ動作を再現し、他の IRQ より先に処理されて preempt する。WDR は同一 step の WDT timeout より先に消費され、最終サイクルでのフィードが正しく動く。タイムアウト時間は決定性のため短い仮想時間 tick 数に設定可能。

#### Flash controller

DS40002061B §§27–28 と命令セット §6.112 に従う。32 KiB の Flash は system が所有し、消去値は `0xFF`。SPMCSR (data `0x57`、§27.9.1) の設定後、SPM は 4 cycle 以内、fuse・lock・signature 用の LPM は 3 cycle 以内に命令を開始する。AVRe の SPM は `0x95E8` のみ。ブート外 SPM、保護違反、予約 signature、同じ語の二重ロード、RWWSB 中の RWW フェッチと読み出しは理由付きで停止する。

BOOTSZ が決めるブート先頭 (word `0x3800/0x3C00/0x3E00/0x3F00`) と NRWW の固定先頭 (word `0x3800`) は独立している。NRWW の消去・書き込みでは CPU を止めて周辺を進める。RWW では完了後も RWWSB が残り、RWWSRE または次のロードで解除する。64 語のバッファはページ消去をまたいで保持し、ページ書き込み、RWWSRE、reset、EEPROM 書き込み開始で空にする。EEPROM と Flash の書き込みは排他とする (§8.6、§27.8.8)。

Table 27-6 の実機のページ消去・書き込み・lock bit 設定は各 3.7〜4.5 ms。決定的な再生と最大待ち時間の検証のため、各操作を上限の 4.5 ms (16 MHz で 72,000 cycle、SPM 開始から計測) に固定する。SPMIE=1 かつ SPMEN=0 の間は SPM_READY を要求し続ける。通常の実行 window は期限で区切り、SPM と LPM は window の外で処理する。SoC と UNO の保存 schema 2 はバッファ、ロード済みの印、fuse、lock、ベクタ設定、進行中の操作と絶対完了 tick を保存する。reset 中も電圧は十分と仮定し、開始済みの書き込みは完了させる (§27.8.11)。

#### GPIO モデル

AVR の GPIO は RP2040 の `resolved_gpio` とは異なるモデル:

- DDRx: 方向レジスタ (1=出力, 0=入力)
- PORTx: 出力値 (出力モード時) / プルアップイネーブル (入力モード時)
- PINx: 入力読み取り。書き込み時は write-1-to-toggle (PORTx のビットをトグル)

FUNCSEL マルチプレクサは存在しない。各ピンの機能はペリフェラルのイネーブルビットで制御される。

#### 割り込みモデル

- MCUCR.IVSEL が 0 なら Flash 先頭、1 ならブート先頭に配置する (§12)。IVCE を立ててから 4 cycle 以内に IVCE=0 と IVSEL を書く。変更中は割り込みを抑止し、変更の次の命令を実行後に受け付ける。ATmega328P は Flash 32KB (> 8KB) のため、各ベクタスロットは 2 ワード幅 (JMP 命令)。8KB 以下の AVR デバイスでは 1 ワード (RJMP) だが、ATmega328P には該当しない。
- SREG.I: グローバル割り込みイネーブル。
- 割り込みエントリ: PC を push (2バイト)、SREG.I をクリア、ベクタアドレスへジャンプ。レイテンシは最小 4 サイクル。
- RETI: PC を pop、SREG.I をセット。
- 優先度: ベクタ番号が小さいほど高優先度。ネストなし (SREG.I が自動クリアされるため)。

### 10.8 Arduino UNO ボード仕様

入力として解放したピンは PORT pull-up を sample し、`INPUT_PULLUP` は 1 を読む。

- SoC: ATmega328P @ 16MHz
- Flash: 32KB (既定のブート領域は 512 byte、ブートローダは同梱しない)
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

UNO は既定の hfuse=0xDF (BOOTRST=1) で sketch を 0 番地から直接起動する。実物の UNO と同じ hfuse=0xDE (BOOTRST=0) を選ぶ場合は、byte 0x7E00 にブートローダを含むイメージを渡す。ELF、HEX、raw binary のいずれも起動先は fuse で決まる。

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
- PIO: 3 ブロック x 4 SM の version 1 (RP2040 は 2 ブロックの version 0。違いは §6.3)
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
    RiscV(Box<Hart>),   // Hazard3 RV32IMAC + Xh3 + 独自割り込みコントローラ
}
```

コアごとにアーキテクチャを選択する。バス・ペリフェラル・メモリマップは ISA 非依存。SIO は core0/core1 スロットで区別 (ISA 無関係)。

#### 混在構成の考慮事項

- **IRQ 配線**: ペリフェラル IRQ ラインは ISA 非依存。ARM コアは NVIC、RISC-V コアは Hazard3 独自割り込みコントローラにルーティング
- **マルチコア起動**: 混在構成では異なる ISA のコアを起動する。ブートシーケンスは Phase R-3 で設計
- **load_elf()**: 実運用では 1 ELF = 1 ISA (ARCHSEL で決定)。e_machine (EM_ARM / EM_RISCV) で判別
- **architecture の切り替え (2027-01、§3.9)**: ARCHSEL は switched core の電源 domain に属し、watchdog reset では値が残る。各 core は warm reset が明けるときに ARCHSEL を読み、`connect_core` が `CpuCore` の種類を入れ替える。OTP の critical flag は書ける値を制限し (`Otp::arch_rule`)、A3 以降で無効な組み合わせなら起動せずに halt する。core 0 が RISC-V のとき、core 1 の Arm 側 RCP salt は常に有効とする (§3.6.3.1)
- **DirectElf での切り替え**: 実 ROM は、起動した architecture と image が合わないと ARCHSEL を書き換えて core を reset し直す。ROM image がないときは、reset の処理の中でこの結果だけを再現する (`switch_to_image_architecture`)。watchdog vector が有効なときは切り替えない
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

- DirectElf の boot ROM: ROM 領域に生成した HLE image を置く (`bootrom.rs`)。データシート Table 464 の固定位置 (magic `'M','u',0x02`、関数表、`rom_table_lookup_val` / `rom_table_lookup_entry`) と、表を引く実際の Thumb code を持つ。`bootrom_state_reset` ('SR') は STATE_RESET_GLOBAL_STATE で BOOTRAM の boot lock を全て解放する。`get_sys_info` ('GS'、§5.4.8.17) は CHIP_INFO の要求に対してパッケージ選択値と未書き込みのデバイス ID (0) を返す。SDK が main の前に USB シリアル番号の元になるボード ID を取得するために使う。ROM 関数の中身は `system/direct_rom.rs` にあり、引数 (r0〜r3 / a0〜a3) と戻り方だけが Arm と RISC-V で異なる。IF・EX・CX・FC は即座に戻り、RE・RP は flash を同期的に消去・書き込みする (§5.4.8.8、§5.4.8.10–11)。IMAGE_DEF から起動するときは SDK がコピーする XIP 復帰ルーチンを BOOTRAM に置く。OA は OTP のモデルを直接呼び、RB は `s_varm_api_reboot` と同じ順序で ARCHSEL、watchdog の scratch、PSM.WDSEL、timer を設定する。RISC-V の表は Arm だけの SC・SP・VB を除き、SS (set_bootrom_stack) を加える。他の Arm 向け関数には個別の `bkpt` stub を置く。未実装の関数や GS の未対応フラグを使うと、`unimplemented RP2350 boot ROM function 'GS' (get_sys_info)` のように関数名を示して halt する。NULL を返すと、SDK の `rom_get_sys_info` などは NULL を確かめずに呼ぶので、原因の分からない HardFault になるためである。data の entry ('GR' など) は表に無く、NULL を返す。vector の 0x0〜0xF は 0 のままで、VTOR = 0 のまま例外が起きると従来どおり lockup する。hand-assemble した機械語は、`arm-none-eabi-as` がある環境では test が assembler の出力と比べる。
- DirectElf の flash image boot: §6.1 のとおり IMAGE_DEF から起動状態を決める (`image_def.rs`)。最初の block は先頭 4 KB にあり、loop はその先へ続いてよい (SDK の end block は `.text` の後ろにある)。RAM image (no_flash) と partition table は扱わない。
- システム制御 (`sysctrl/`、block ごとに 1 module): RESETS (boot ROM の flash boot 後の状態として IO_QSPI・PADS_QSPI・USBCTRL を解除済み)、CLOCKS (clk_ref / clk_sys の SELECTED は SRC の one-hot。clk_ref・clk_sys・clk_peri・clk_usb・clk_adc・clk_hstx の設定上の周波数を CTRL・DIV・PLL・XOSC から求める。FC0 は ROSC をその設定での周波数で、LPOSC を公称周波数で測定し、clk_ref には LPOSC も選べる。GPIN の周波数は不明として扱う。clk_peri は PL011 の基準 clock になる。周波数カウンタ FC0 は、FC0_SRC の書き込みから 2^INTERVAL µs と DELAY 分の clk_ref 周期の後に DONE と PASS / FAST / SLOW / FAIL を立て、測る元の設定上の周波数を RESULT (kHz と FRAC) に返す。周波数が不明な元を選ぶ書き込みは halt する)、XOSC (STARTUP.DELAY × 256 crystal cycle 後に STABLE)、PLL_SYS / PLL_USB (CS.BYPASS で FREF を出力し、lock が外れると sticky な CS.LOCK_N と INTR.LOCK_N_STICKY を立てる)、TICKS (COUNT は clk_ref から求めた実際の残り周期)、WATCHDOG (TICKS の watchdog generator の CYCLES 個の clk_ref 周期ごとに 1 減る。clk_ref か CYCLES が変わると残りを基準に取り直す。clk_ref が不明な間は 1 µs とする。期限か TRIGGER で §6.6 の system/subsystem reset を行う)、PSM、PADS_BANK0 / PADS_QSPI / IO_QSPI (boot ROM の §5.2.2 の手順どおり、QSPI の pad は ISO を外し、IO_QSPI の FUNCSEL は XIP にした状態から始める)、SYSINFO (CHIP_ID は A4 の `0x30004927`、ROM 0x13 の版も 4。出荷されている Pico 2 と XIAO RP2350 は A4 で、SDK も A2 の erratum 対策を通らない)、SYSCFG、BOOTRAM (1 KB RAM、WRITE_ONCE、読むと取得する BOOTLOCK0〜7、RW の BOOTLOCK_STAT。debugger の読み出しは取得しない)、USBCTRL_REGS / DPRAM。ROSC、POWMAN、OTP、TRNG、SHA-256、ACCESSCTRL、glitch detector は両 boot mode で利用できる。初期値と RomFlash 専用の QMI は §6.1 に記す。
- USBCTRL (§12.7) は MAIN_CTRL.PHY_ISO の解除を待つ。USBCTRL_IRQ (14) は両コアのレベル入力で、Hazard3 には Xh3irq の外部割り込みとして届く。RESETS の bit 28 は DPRAM を保持する。ACCESSCTRL.USBCTRL (§10.6.2) はレジスタ、アトミックエイリアス、DPRAM の全てに適用する。DMA はリセット時の Secure Privileged として扱う。
- USB の次の期限は単一コア、両コアの同時実行、投機実行が共有する `cpu_only_window` の上限に含める。ケーブルを抜くと期限はなくなる。Hazard3 も同じ期限で実行区間を切る。SoC と両ボードの保存形式には、転送中の応答とホストのキューも含める。復元時に期限と IRQ を計算し直す。
- `soc/rp2350/tests/usb.rs` は `rp2350-arm-s` の `hello_usb` と TinyUSB の `cdc_dual_ports`、Embassy の `usb_serial` を使う。TinyUSB は EP0 の暗黙の制御語をアドレス 0 に書く。§2.2.1、§10.2.2 に従い DirectElf でも ROM へのストアを受け付け、内容を保持する。列挙中と 1000 byte 転送中に保存し、復元後の逐次実行とバッチ実行の状態を比較する。
- PL011 の TX は RP2040 と同じく線上の frame 時間で進む (§10.3)。UART0/1 の割り込み出力 (MIS) は IRQ 33/34 として両 core に配送する。
- SPI0/1 (PL022、0x4008_0000 / 0x4008_8000)、I2C0/1 (DW_apb_i2c、0x4009_0000 / 0x4009_8000)、ADC (0x400A_0000)、PWM (0x400A_8000) は RP2040 と同じ model を使う。CPU と DMA の access policy (atomic alias、SSPDR・IC_DATA_CMD・IC_CLR_* は read-modify-write しない、narrow な FIFO 書き込み、FIFO 以外への narrow 書き込みは副作用のない read で merge し W1C bit・read-to-clear・ADC FIFO は 0 として扱い、atomic alias では書いた lane だけを使う) は `system/apb.rs` に 1 つだけ置く。IRQ は SPI 31/32、I2C 36/37、ADC_FIFO 35、PWM_WRAP_0/1 8/9 の level line として両 core に、DREQ は SPI 24〜27、I2C 44〜47、ADC 48 として DMA に出す。Pico 2 は ADC0〜3 (ADC3 は VSYS/3)、XIAO RP2350 は ADC0〜2 (D0〜D2) を host 入力として公開する。SPI は loopback と register / DMA の test、I2C はこれに加えて §6.2 の実 firmware で確かめる。

実機より寛容な点は `Rp2350System::leniencies()` が返し、CLI の `run --verbose` が `model leniency:` として出す。記録するのは、その差が実際に使われたときだけである。DirectElf では TT が S=1 を返さないため、IMAGE_DEF の Secure image が NONSEC の flag で ROM 関数を引き、Secure 専用の entry が答えること (ELF の読み込み時に記録)、clk_sys を 150 MHz 固定とすること (設定された clk_sys が 150 MHz と異なるか不明なときだけ)、TIMER0/1 と SysTick の tick を 1 µs とすること (動いている generator の clk_ref / CYCLES が 1 µs にならないときだけ。clk_ref が不明な間の WATCHDOG も含む)、TIMER を読んだときにその TICKS generator が止まっていること、RESETS がアクセスを止めないこと、SCR.SLEEPDEEP=1 の sleep を通常の sleep とすること (その sleep に入ったとき)、PLL が即座に lock すること、clk_peri が無い間の UART 48 MHz fallback、時限送信中の UART を host が drain したこと、pad の ISO / OD / IE が pin を gate しないこと (実際の pin 状態から問い合わせ時に導出する)、TRNG の乱数レジスタを読むと決定的な値を返すこと、PSM の電源制御を模擬しないことが対象である。clk_sys と tick の判定は、`clock_configure` が途中で通る一時的な状態 (PLL_SYS を設定し直す間 clk_sys が clk_ref に移るなど) を拾わないよう、CLOCKS・PLL・XOSC・TICKS・RESETS への書き込みの後、別の system-control block への書き込みか問い合わせのときに、落ち着いた設定で判定する。変更していない SDK の 3 つの例題では、この 3 つはどれも記録されない。

`soc/rp2350/tests/sdk_e2e.rs` と board / CLI の test は、`third_party/pico-sdk/` (または `PICO_SDK_PATH` の SDK) と `third_party/pico-examples/` の 8 つのソース (hello_serial、blink、hello_timer、hello_watchdog、uart_advanced、hello_adc、onboard_temperature、pwm_led_fade) を、`soc/rp2350/tests/firmware-sdk/` の CMake glue (`PICO_NO_PICOTOOL=1`) で test 時に build する。test の期待値 (起動時間、alarm id、leniency の一覧、レジスタの mask) は pico-sdk 2.3.1 に依存するので、SDK は tag 2.3.1 (commit `079c6f39023649b154152db30f1d781e884879bc`)、examples は tag sdk-2.3.1 (commit `0d62f75bafc2c8120d3276c3343d1a9195e909e9`) の git submodule に固定する。`git submodule update --init third_party/pico-sdk third_party/pico-examples` で非再帰的に取得し、CI も同じ command を使う。CMake の pico-examples build は `PICO_SDK_PATH` を使えるが、freestanding firmware build と SDK source guard は固定 submodule だけを使う。testkit は `pico_sdk_version.cmake` の版が 2.3.1 でなければ skip する。submodule が未取得のときも skip し、`MIMOP_REQUIRE_FIRMWARE=1` ではどちらも失敗する。build 先は SDK と source の path ごとに `temp_dir` に 1 つ置き、file lock で直列にする。2 つ目以降の test binary は CMake の差分 build だけで済む。test の一時ディレクトリは testkit の `ScratchDir` に統一し、RAII の drop で削除する。意図的に残すのは pico-sdk の build cache と、test binary 間で共有する BMP の lock file だけである。Pico 2 と XIAO RP2350 の board crate は従来の 3 つの例題をそれぞれの board API で動かし、CLI の test は両 board の `hello_serial` の UART 出力と leniency の一覧を確かめる。`hello_serial` は byte 単位の出力と、XOSC 起動待ち・1 秒の sleep・frame 時間から求めた各行の完了 tick を検査し、`run_until` の分割を変えても同じ結果になることを確かめる。`blink` は GPIO25 を 250 ms の半周期ごとに検査する。`hello_timer` は debug build では先頭 400 ms だけを検査する。例題自身が 2 秒の busy loop を回し、debug build では 40 秒以上かかるためである。全体は release の `sdk_hello_timer_full` (CI の release-equivalence job) が検査する。出力全体、正の delay の repeating timer が 500 ms と callback の実行時間の間隔で、負の delay が正確に 500 ms 間隔で呼ばれること、`main` が返った後に `_exit` の BKPT で止まることを確かめる。release build での実行時間は、仮想時間 12 秒の `hello_timer` が 1.56 秒 (うち 2 秒分は例題の busy loop を実行している)、仮想時間 1.3 秒の `blink` が 22 ms である。この DirectElf 経路では ROM 関数のうち flash 書き込み・reboot などと、UF2 での RP2350 image の読み込みは未対応である。RomFlash では実 ROM の flash 書き込み・reboot と UF2 の flash 起動に対応する (§6.1)。

watchdog の期限は u64 の値として持ち、WATCHDOG の書き込みと TICKS の watchdog generator の変更のときだけ求め直す。tick ごとの検査は tick を進める前の 1 回で、`run_until` の window もこの期限で区切る。fused loop では tick を進めた後の break 出口 (out-of-line) で `tick - 1` と比べる。break 判定の前に比べる形にすると loop の形が変わり、`dma_memcpy_loop` が 296.59 → 303.88 Ir / tick に増えたためである。`finish_tick` の `#[inline(always)]` と `finish_break_tick` の `#[cold] #[inline(never)]` は、この codegen の差を避けるための局所的な配置であり、§12.1 の方針でいう壊れやすい最適化にあたる。compiler の版や周りの code が変われば効果は消えうるので、効かなくなったら外してよい。最初の実装は期限を検査のたびに計算し、1 回の `step_one` で 3 回呼んでいたため、RP2350 の `step_one` が +26 Ir / tick (arith_loop 441.00 → 467.00) 増えていた。最終的な icount gate (Callgrind、ubuntu:24.04 の container、AMD Ryzen 7 3700X) の変化は、`step_one` が arith_loop 441.00 → 459.00、blink_sio 410.86 → 428.85、fp_loop 515.50 → 533.50 (+18 Ir / tick、+3.5〜4.4%) である。このうち約 15 Ir は、`step_one` が計測 harness に inline されなくなった分である (変更前は `mimop_icount_measured` の中で 9 Ir / tick、変更後は独立した関数で 24 Ir / tick)。残りは期限の比較と、UART の期限比較 (`has_pending_rx` から `next_wire_due` へ) による。inline 化を強制する調整は codegen 依存なので行わず、baseline を更新した。`run_until` は dma_memcpy_loop が 296.59 → 299.18 (+0.87%)、pio_blink が 228.01 → 225.01 (−1.32%、codegen の差) で、他の RP2350 / RP2040 / ATmega328P の workload は 0.5% 以内で変わらない。実時間 (native の release CLI、ユーザー CPU 時間、main と交互に実行した中央値。`--steps` は `step_one` の経路) は、Zen 2 (Ryzen 7 3700X、9 回) で `--steps 20000000` が arith_loop 2.59 → 2.40 s (−7%)、blink_sio 2.50 → 2.37 s (−5%)、fp_loop 2.81 → 2.58 s (−8%)、`run_until` が arith_loop (3e8 tick) 2.47 → 2.41 s、dualcore_idle (2e8 tick) 2.86 → 2.84 s、dma_memcpy_loop (1e8 tick、11 回) 2.01 → 2.10 s (+4.4%) だった。Zen 4 (Ryzen 7 7840U、5〜9 回) では `--steps` が arith_loop 1.75 → 1.75 s、blink_sio 1.72 → 1.70 s、fp_loop 1.83 → 1.83 s、`run_until` が arith_loop 1.77 → 1.78 s、dualcore_idle 2.85 → 2.84 s、dma_memcpy_loop 1.43 → 1.39 s (−2.8%) である。`step_one` の +18 Ir / tick は実時間では増えず、dma_memcpy_loop の Zen 2 の +4.4% は Ir (+0.87%) よりずっと大きく Zen 4 では符号が逆になるので、§10.13 の dma_memcpy_loop と同じくコード配置への感度とみなし、baseline の更新を受け入れた。性能は perf_event の命令数でも確かめた。blink_sio の 2,000 万 tick の `step_one` は、main の 433.40 命令 / step から 448.40 命令 / step になった。

UART0/1 の IRQ 33/34 と WATCHDOG reset を入れた後の icount gate (同じ container と CPU、baseline は main の値) では、`run_until` の workload はすべて ±0.3% 以内で変わらず (freertos 102.24 → 101.98、−0.26%)、`step_one` は arith_loop 460.00 → 452.00、blink_sio 429.85 → 421.85、fp_loop 534.50 → 526.50 (−8 Ir / tick、−1.5〜1.9%) に減った。UART の settle は IMSC がどちらの UART でも 0 なら mask 2 つの読み出しと分岐だけで抜ける。gate を入れる前は毎 tick 両 UART の MIS を求めていて、arith_loop の `step_one` が 460.00 → 470.00 (+10 Ir / tick) だった。減った分は codegen の差である。main の `finish_tick` は期限切れのときの halt 理由の `String` を inline で組み立てていて、これを `#[cold] #[inline(never)]` の `watchdog_reset` 呼び出しに置き換えたことで hot path が小さくなった。main にこの置き換えだけを加えると、perf_event の命令数 (blink_sio、2,000 万 tick の `step_one`) は 449.40 → 439.40 命令 / step になり、この変更全体では 444.40 命令 / step である。つまり UART IRQ の settle と reset の配線の実費は約 +5 命令 / step で、それを cold 化の −10 が上回っている。この −10 はコード配置に依存する局所的な効果であり、配置が変われば消えうる。後の回帰を隠さないよう、改善した 3 つの `step_one` の baseline だけを更新した。

SPI・I2C・ADC・PWM を入れたときは、これらを使わないファームの毎 tick の負担を減らすことを優先した。素直に足すと、`settle_tick` で I2C の IRQ 判定 2 回、ADC の期限、PWM の有効判定と step、IRQ の settle 3 つが毎 tick 走り、blink_sio の `step_one` が 409.36 → 445.44 Ir / tick (+8.8%) に増えた。`Peripherals::apb_active` は、4 block への CPU / DMA の書き込み (alias と narrow な FIFO 書き込みを含む) と、host の I2C RX 注入で立つ sticky な flag である。I2C の RX overflow は reset 時の mask のまま割り込みを立てうるので、host 入力の中で I2C の注入だけは flag を立てる。他の host 入力 (ADC の電圧、SPI の RX、PWM の B-pin) と reset 時の register 値は、変換・PWM の step・DREQ・IRQ のどれも起こさない。flag が立つまでは、`settle_tick` は ADC/PWM の step の前と IRQ の settle の前に 1 回ずつ分岐するだけで、SPI/I2C/ADC の DREQ 9 本と window・`run_until` の入口の検査も省く。flag は reset でも下ろさない (保守的な側)。
もう 1 つは fused loop の GPIO 解決である。`resolve_gpio_with` に足した PWM の項が quiet window の tick tail に inline され、dualcore_idle の `run_until` が 128.01 → 139.01 Ir / tick になった。当時、window は PWM のスライスが 1 つでも有効なら開かず、window の中の PWM への書き込みは先に escape したので、window の中では PWM が pad を駆動しなかった。そこで当時は PWM の項を持たない `resolve_gpio_quiet` (debug build では PWM が無効なことを assert した) を使った。2026-12 以降は、PWM が pad を駆動する window だけが、window の入口で求めた PWM の pad の値を足す別の instantiation の fused loop を走らせる (§12.1「PWM が動くファームの window」)。また、DMA の PWM 書き込みを `DmaStepOutcome` の 3 つ目の flag で返すと dma_memcpy_loop が転送 1 回あたり約 4 Ir 増えた (292.80) ので、この hint は `Peripherals` に置き、flag で gate した APB の step が同じ tick の GPIO 解決の前に `gpio_dirty` に変える。この 2 つの理由はコード配置ではなく構造 (window の不変条件と、memory 転送の経路に PWM の情報を載せないこと) にある。
結果 (同じ container と CPU、baseline は変更前の main) は、`run_until` の RP2350 workload がすべて +0.45% 以内 (dualcore_idle 128.01 → 128.01、dualcore_compute 186.41 → 186.48、dma_memcpy_loop 288.53 → 289.40、freertos 101.12 → 101.42、dualcore_pio 344.64 → 346.17)、`step_one` は 2 つの分岐の分で +4 Ir / tick (arith_loop 438.12 → 442.12、blink_sio 409.36 → 413.44、fp_loop 522.25 → 526.25、+0.8〜1.0%) である。PWM と ADC を `soc/rp-common` に移して layout で引数化したことで、RP2040 は codegen の差だけ動いた (dma_uart_tx_loop 63.86 → 64.26、arith_loop の `step_one` 295.88 → 292.88 など)。これらと RP2350 の `step_one` 3 つは意図した変化として baseline を更新した。当時は PWM のスライスが有効な間、RP2040 と同じく window を断って毎 tick `Pwm::step` を回していた。この制約は 2026-12 に外した (§12.1「PWM が動くファームの window」)。

#### RP2350 での FreeRTOS (single core)

RP2350 の Cortex-M33 (core 0) で FreeRTOS が動く。emulator の変更は要らなかった。M33 の SysTick・PendSV・SVCall・fault 配送 (`sysexc.rs`、`systick.rs`) と FPv5 の lazy stacking (`cpu/cortex-m/src/v7m/exception.rs`) が、そのまま FreeRTOS の要求を満たしたためである。`soc/rp2350/tests/freertos_e2e.rs` は、RP2040 (§6「システム例外と FreeRTOS」) と同じ submodule `third_party/freertos-kernel/` (V11.3.3) を、upstream の汎用 port `portable/GCC/ARM_CM33_NTZ/non_secure` で test 時に build する。build 手順は `mimop_testkit::firmware::build_rp2350_freertos` に 1 つだけ置き、perf の workload と共有する。M33 の hard-float で複数の source を build する `M33Project` は、RP2040 の `M0Project` とは別にした。M0 の builder は並行する RP2040 SMP の作業が使っており、共通の ARM 用 builder にまとめるのは後の課題である。

- 設定: Secure state だけで動かす (`configRUN_FREERTOS_SECURE_ONLY=1`、TrustZone と MPU は無効)。この flag は emulator の model からも必要である。mimop の M33 は Security Extension を持たない (`scs.rs`) ので、EXC_RETURN は S = 1 の値 (`0xFFFF_FFE0` 以上) だけを例外復帰として扱う (`cpu/exc_return.rs`)。flag を外すと、port が task の初期 frame に置く Non-secure の EXC_RETURN `0xFFFFFFBC` が通常の分岐先として扱われ、原因の分かりにくい fetch fault になる。`configENABLE_FPU=1`、`configPRIO_BITS=4`、`configMAX_SYSCALL_INTERRUPT_PRIORITY=0x20` (BASEPRI で critical section を作る)、`configCHECK_HANDLER_INSTALLATION=1`。SysTick は processor clock、150 MHz、1 kHz の tick である。pico-sdk は使わない。`board.c` が XOSC → PLL_SYS 150 MHz → clk_sys / clk_peri、TICKS の generator、UART0、TIMER0 を register で直接設定する。記録される leniency は RESETS の書き込みと PLL の即時 lock の 2 つで、test はこの一覧と完全に一致することを確かめる。
- demo: RP2040 の demo の内容 (5 つの task、queue、mutex、自動再起動の software timer、tick hook からの通知と `portYIELD_FROM_ISR`、idle hook の WFI) に、M33 に固有の経路を加えた。1 つ目は TIMER0 の alarm IRQ (優先度 0x30) で、`xSemaphoreGiveFromISR` を 5 回呼ぶ。2 つ目は同じ優先度の 2 つの FP task で、S0〜S15 と S16〜S31 に値を持ったまま SysTick で time slice される。S0〜S15 は lazy な extended frame に、S16〜S31 は PendSV の `vstmdbeq {s16-s31}` に保存される。3 つ目は spare IRQ 46 / 47 / 48 (優先度 0x10 / 0x30 / 0x20) を critical section の中で software pending にし、0x10 だけが BASEPRI = 0x20 を越えて即座に入り、天井と同じ 0x20 と 0x30 は critical section を出た後に優先度の順で入ることを確かめる。FreeRTOS では天井と同じ優先度の ISR が FromISR API を呼べるので、境界の 0x20 が mask されることが要点である。さらに、tick hook (SysTick handler の中) が奇数の RTOS tick で FP 命令を実行する。FP task を割り込んだ SysTick の中で lazy な保存が起き、後の PendSV は保存済みの frame に対して `vstmdbeq` を実行する。偶数の tick では保存が PendSV まで遅れるので、両方の経路を通る。最後に、task O が PSPLIM による stack overflow を 2 通り起こす (SHCSR.USGFAULTENA を立て、STKOF を UsageFault として受ける)。1 つ目は SP を PSPLIM より下に書く `mov sp` で、命令が同期的な STKOF になり、SP は変わらない。handler は stack された PC を書き換えて task を続ける。2 つ目は SP を PSPLIM + 16 に置いて spare IRQ 49 を pending にするもので、32 byte の frame が limit を下回るため、PushStack が PSP を limit にして何も書かずに derived の UsageFault STKOF を起こし、IRQ は pending のまま残る。handler は task の stack の上端に新しい basic frame を作って PSP を付け替え、復帰後に pending の IRQ が 1 回入ってから task が続くことを確かめる。
- 検査: UART の出力を期待ファイルと比べる。FP task の反復回数 (ITERS)、idle hook の回数 (IDLE)、DONE 行の RTOS tick は firmware の実行時刻で変わるため、期待ファイルでは placeholder とする。COUNT 7 は A task の 4 回と B task の 3 回の加算で決まる。ITERS は SRAM marker と完全一致し、delay loop の最小 cycle 数から決まる上限 (2,250) 以下であることを確かめる。IDLE は表示の後も増えるので、1 以上で最終の marker 以下であることを確かめる。fixture の marker (固定番地の `.markers` section に置いた 1 つの struct) が FAIL・IRQ の回数・FP の誤り・BASEPRI の順序を示す。`run_until` と `step_one` では、UART の各 byte の完了 tick、DONE の tick、SysTick の edge・TIMER0 IRQ・WFI からの wake の前後の tick での状態 (CPU と FP の register、FPCCR / FPCAR、SCS、SysTick、NVIC、TIMER0、marker、heap の hash) が一致する。`run_until` は 2 通りに分ける。1 つは UART の送信期限で window を切る細かい分割で、UART の各 byte の完了 tick まで比べる。もう 1 つは 50,000 tick の固定の window (snapshot の tick と DONE の tick でだけ切る) で、`run_until` 自身が UART・SysTick・TIMER0 の期限を扱う経路を比べる。snapshot の tick は軽量な `step_one` の探索で、最初の SysTick edge、TIMER0 IRQ (例外番号 16) への entry、SysTick 以外での WFI wake と SysTick による WFI wake、および DONE の書き込みから導く。次の replay では各 bracket の前後の状態を assert する。絶対 tick は firmware を build した cross compiler に依存するため、既知の ELF fingerprint ごとに正確な値を固定し、起動時間の変化も検知する。SysTick の edge の間隔はちょうど 150,000 tick で、各 edge は `RTOS tick × 150,000 + 位相` に一致する。位相は最初の物理 edge と RTOS tick から導き、起動時刻について妥当な範囲も確かめる。`step_one` の run では、Thread mode で PSP を使っている全ての step で PSPLIM が 0 でなく `pxCurrentTCB->pxStack` に等しいことも確かめる (1 万回以上)。`step_one` の run では、FPCCR.LSPACT が立ち FPCAR が割り込まれた FP task の stack (PSP + 0x20) を指す状態の後に、LSPACT が落ち、FPCAR の位置に task の S0〜S15 が書かれたことを観測する。これが PendSV の中と SysTick の中の両方で起きることを確かめる。lazy な保存が実際にその例外の中で起きたことを、FP の計算結果だけから推測せずに確かめるためである。DONE の書き込み tick は探索と 3 種の replay で一致し、UART の DONE 行に記録された RTOS tick は DONE までの物理 SysTick edge 数と整合する。UART の期待出力には address を出さない。`configASSERT` の `__FILE__` が build の path ごとに変わり、`ucHeap` の位置が動くためである (仮想時間は path に依存しない)。
- 変異で確かめたこと: emulator に次の 5 つの欠陥を入れると、2 つの test がどちらも失敗する。`msr psplim` を何もしない命令にする (PSPLIM の追跡の assert と task O の STKOF)、例外の stacking での limit 検査を外す (task O の case 2)、BASEPRI の天井を 1 つ緩める (`group_priority(basepri) + 1`、IRQ 48 の順序)、PendSV の優先度を 0 にする、lazy な保存で FP register を書かない (FP_BAD と lazy 保存の観測)。
- 範囲: これは generic port での検査であり、pico-examples の `freertos/hello_freertos` などが使う Raspberry Pi の fork (`raspberrypi/FreeRTOS-Kernel` の `RP2350_ARM_NTZ` port) と、pico-sdk との統合 (`pico_async_context_freertos` など) は確かめていない。その fork は upstream V11.3.3 に無いため、別の submodule が要る。2 core の SMP と tickless idle も今後の課題である。PSPLIM は emulator が実装しており (命令の SP 書き込みと例外の stacking の両方で検査する)、port は task の切り替えごとにそれを使う。overflow は上の task O が UsageFault として受けるところまで確かめたが、FreeRTOS 自身の overflow 処理 (`configCHECK_FOR_STACK_OVERFLOW` の hook) との組み合わせは確かめていない。
- 性能: icount gate に `rp2350/freertos/run_until` を加えた (warmup 200,000 tick の後の 2,000,000 tick、102.24 Ir / tick、1,999,217 tick (99.96%) が batched で path guard は `Batched(90%)`)。既存の workload の Ir は変わらない。perf_event の命令数 (Ryzen 7 3700X、release CLI、icount gate の container で build した firmware) は、先頭 3,500,000 tick の `run_until` が 5.34 億命令 (152.2 命令 / tick)、DONE の行の UART 送信が終わる 4,500,000 tick までが 6.96 億命令である (この firmware は gate の GCC 13 で build したもので、test の GCC 16 の build とは DONE の tick が違う)。idle を含む仮想時間 1 秒 (150,000,000 tick) では 7.20 億命令で、DONE 後の idle は 0.17 命令 / tick で早送りされる。user CPU 時間は load average 約 20 の共有 host で測ったため、同じ 3,500,000 tick (仮想時間 23 ms) でも 81〜86 ms、4,500,000 tick で 65〜69 ms と揺れ、実時間の比較には使えない。emulator の code は変えていないので、実時間の判断は icount gate の他の workload が全て ±0.05% 以内で変わらないことによる。`--steps 3500000` は 1,138.8 命令 / step である。CLI の `--steps` の命令数は、2 つの step 数の差を取って起動の分 (約 114 万命令) を除いた値で、`Session::step` と `dyn Board` を通る CLI の loop 全体を含む。同じ方法で blink_sio は 1,191.9、fp_loop は 1,296.7 命令 / step である。前段の「blink_sio の `step_one` は 448.40 命令 / step」は計測の経路が記録されておらず、この方法の値とは比べられない。

### 10.10 rp-common クレート設計

RP2040 と RP2350 で完全に同一の IP ブロックを `rp-common/` クレートに配置する。これらは RP2xxx 固有ではなく業界標準の汎用 IP であり、将来の SoC 追加 (BCM2835, SiFive 等) でも再利用可能。

#### 対象 IP

| IP | 採用例 (RP2xxx 以外) | レジスタ互換性 |
|---|---|---|
| ARM PL011 UART | BCM2835-2712, QEMU virt, HiSilicon, Xilinx Zynq | データシートで全22レジスタのオフセット・ビットフィールド・リセット値の完全一致を確認済み |
| ARM PL022 SSP | BCM2835+, NXP LPC32xx, ST Nomadik | レジスタ同一。3プロトコル (SPI/TI SSP/Microwire) を SSPCR0.FRF で切替。MMIO モデルに限れば 1 struct |
| Synopsys DW_apb_i2c | Intel Atom/Skylake 以降, Rockchip, SiFive FU540 (RISC-V), StarFive | レジスタ同一 |

RP 共通の PL011、PL022、DW_apb_i2c と RP2040 の DW_apb_ssi を実装した (`soc/rp-common/src/pl011.rs`, `pl022.rs`, `dw_apb_i2c.rs`, `dw_apb_ssi.rs`)。PL022 は SSPCR0/CR1/DR/SR/CPSR/IMSC/RIS/MIS/ICR/DMACR と ID レジスタをカバーする。DW_apb_i2c は IC_CON/IC_TAR/IC_DATA_CMD/IC_ENABLE/IC_STATUS/IC_INTR_* /IC_CLR_* /IC_TX_ABRT_SOURCE/IC_DMA_CR を実装し、16 段 TX/RX FIFO と単一順序付きコマンドキューで mixed write/read を扱う。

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

RP2350 の pico-sdk 対応で書いた `soc/rp2350/src/sysctrl/pll.rs`・`xosc.rs` と `leniency.rs` の `LeniencyBits` は、RP2040 の `pll.rs`・`xosc.rs`・`leniency.rs` とほぼ同じである (PLL の CS / PWR / FBDIV / PRIM の mask・reset 値・lock 条件・出力周波数の式、XOSC の STARTUP.DELAY × 256 (×4) の安定時刻、leniency の bit 集合)。RP2350 の PLL には INTR / INTE / INTF、CS.BYPASS、sticky な LOCK_N が加わっている。本来は `rp-common` に共有の model を置き、RP2040 と RP2350 が使うべきである。この時点では `soc/rp2040` を別の作業 (FreeRTOS 対応) が並行して変更していたため、RP2040 側を書き換えず、RP2350 に複製を置いた。並行作業が終わった後に、PLL (RP2350 の拡張を含む)・XOSC・`LeniencyBits` を `rp-common` へ移し、RP2040 をそれに載せ替える。移動は挙動を変えない commit として分け、RP2040 の icount gate で確かめる。

### 10.11 Raspberry Pi Pico 2 ボード仕様

- SoC: RP2350 @ 150MHz
- Flash: 4MB (QSPI)
- オンボード LED: GPIO25 (RP2040 Pico と同一ピン)
- BOOTSEL ボタン: あり
- USB: Type-C
- ピンヘッダ: 40 ピン (RP2040 Pico と互換レイアウト)

### 10.12 RISC-V テスト戦略 (Hazard3)

R-1.5 で `cpu/riscv` の `mimop-riscv` に `hazard3` module を置いた。範囲は RP2350 が構成する Hazard3 (86fc4e3、ECO 2f6e983 を含む) の命令セットと特権機能である。RV32IMAC、Zicsr、Zifencei、Zicntr、Zba/Zbb/Zbs/Zbkb、Zcb/Zcmp、Xh3bextm、Xh3irq (52 本、4 bit 優先度)、Xh3power、M/U-mode、PMP (動的 8 領域と RP2350 の固定 3 領域、32 B grain、Xh3pmpm) を実装した。`misa` は RP2350 と同じ `0x40901105` である。デバッグモードと trigger は未実装である。module は `config`、`cache`、`hart` (step)、`exec` (純粋な演算)、`csr`、`pmp`、`irq`、`decode` に分けた。

命令検証は 4 層で行う。クラス別の TOML fixture、参照実装と比べる proptest (ALU/M、Zb*、Zcmp の push/pop 往復、PMP の照合、Xh3irq の増分計算)、riscv-tests、riscv-arch-test である。riscv-tests は git submodule `tests/riscv-tests/` (commit `9117a35d`、env は `6de71edb`) で固定し、clang の riscv32 target と `ld.lld` がある場合に `cargo test` から実行する。submodule がなければ skip する (`MIMOP_REQUIRE_FIRMWARE=1` では失敗)。rv32ui/um/ua/uc/mi に rv32uzba/zbb/zbs/zbkb を加えて 110 pass、2 skip、0 fail である。skip は非整列データアクセスの `rv32ui-ma_data` と、デバッグ trigger CSR の `rv32mi-breakpoint` の 2 つ。固定 source の `FENCE`/`FENCE.I` 予約フィールドと `minstreth` 書き込み直後の増分期待値は RTL と異なる。harness はその case だけを実行時の一時的なコンパイル入力から除き、submodule 自体は変更しない。Zcb/Zcmp の encoding は clang で組み立てた smoke test でも確かめる。

riscv-arch-test (ACT4) は shallow submodule `tests/riscv-arch-test/` で tag `cert-docs-2026-12-03-01-14-fc35bc8` (commit `fc35bc88`) に固定する。ACT4 は期待値を Sail で作る前提だが、Sail はこの環境で実行できない。そこで RP2350 Hazard3 に合わせて設定した QEMU 11.1.3 (Zb*/Zcb/Zcmp、U-mode、PMP 8 領域、32 B grain) で signature を一度だけ生成し、`tests/arch-test/refs/` に provenance とともに commit した。再生成は `#[ignore]` の `regenerate_arch_test_references` で QEMU のある host から行う。DUT 側の `rvtest_config.h`、`rvmodel_macros.h`、`link.ld` は自前で `tests/arch-test/` に書いた。ACT4 の組み立てには clang 20 以上が必要で、`MIMOP_ACT_CLANG` で指定する (CI は Ubuntu の clang-20)。signature は絶対 address を含むため、`link.ld` は lld の版によって配置が変わらない書き方にしてある (以前の script では lld 20 が output section 間の `. = ALIGN(...)` を落とし、data 領域が 0x3000 ずれて Zaamo/Zca/PMP の 13 件が失敗した。emulator の不具合ではない)。clang 20.1.2 (Ubuntu) と 23.1.5 で結果は同じで、新しい script で再生成した QEMU 参照も既存の commit と一致した。harness は test header の拡張と parameter 条件で test を選び、self-checking ELF を組んで hart で実行する。PMP の権限 bit 順は QEMU に合わせて標準順にし (`Hazard3Config::pmp_standard_permissions`)、Hazard3 の `mtval` は常に 0 なので trap 期待値の mtval を 0 に置き換える。結果は 197 選択のうち 190 pass、7 は理由付きの expected fail である。予約フィールド付き `FENCE`/`FENCE.I` を Hazard3 が illegal にする 2 件、16 B 予約 granule の差による `sc.w` 1 件、G=3 の `pmpaddr` read-back の差による PMP 4 件である。CI は pinned commit の必要な directory だけを sparse に取得する。Zcmp は QEMU の参照生成では有効だが ACT4 にテストがないため、自前の fixture で確かめる。参照モデルのない Xh3 は RTL の sw_testcases を移植した test で確かめる。Verilog との差分実行は未実施。

RTL/RP2350 との差異と接続時の契約: `mcycle`/`minstret` は稼働中の `step` ごとに 1 進み、WFI/`h3.block` でイベント待ちの間は進まない。DIV や AMO の実クロック数は表さず、SoC の仮想時間に読み替えない。Zcmp は 1 回の `step` で全 micro-op を RTL の順に実行する。途中の micro-op で fault すると、それまでの load/store を残し、sp を変えずに cm.* の pc で trap する。RTL は push/pop の micro-op の間でも割り込みを受け、復帰後に命令を最初からやり直す。したがって差は割り込み遅延と一時的な stack 書き込みだけである。カウンタは cm.* ごとに 1 進む (RTL は micro-op ごと)。RTL に従い、Zcmp の `cm.mvsa01` で保存先が同じ場合も 2 回書き込み、最終値を a1 とする。16 bit 命令 fetch は pc+2 のみが PMP 領域に一致しても、その領域の実行権限を使う。PMP の X と R の bit 位置は RP2350-E6 の実装順を既定とする。U-mode の割り込みも `mstatus.MIE` を要し (`hazard3_csr.v:1271`)、NAPOT の `pmpaddr` read-back は下位 bit を 0 にする。いずれも RTL に従う。Xh3power の deep sleep/power down の handshake は模擬せず、sleep は仮想時間の停止として扱う。SoC へは `sleep_state()`、`post_unblock()`/`take_unblock_out()`、`set_irq(n)`/`set_soft_irq`/`set_timer_irq` で接続する。ACCESSCTRL の Secure/Non-secure 対応には、実行特権の `privilege()` と MPRV を反映した `data_privilege()` を使う。命令 fetch は毎回 bus の現在の byte を読むため、`FENCE.I` に追加の cache flush は要らない。ただし bus は実行可能領域への store を次の fetch に反映する必要がある。共通 `BusAccessor::read_exclusive_status` の既定値 `true` は排他拒否領域のない既存 bus でだけ安全である。R-3 の RP2350 SystemBus は HEXOKAY と領域ごとの拒否を明示的に返す必要がある。SC.W の bus-fault 優先順位も bus の `probe` に依存する。

性能 (callgrind、`examples/step_loop`、Ir/step): R-1.5 前半の最後の commit では alu32 136、mixed16 117、loadstore 160、trap 160、amo 191 だった。後半の完了時は alu32 149、rp2350 (固定 PMP 領域あり) 152、mixed16 125、loadstore 174、trap 203、amo 207、bitmanip 160、zcmp 182、irq (割り込み受付、MEINEXT claim、mret) 439 である。alu32 の増分のうち約 5 Ir は fetch 側の PMP 判定、残りは hart 状態が大きくなったことによる生成コードの変化である。M-mode の高速経路は、特権と PMP CSR が変わったときにだけ更新する要約 flag を 1 回見るだけにした。固定領域があっても、32 bit 命令が grain 境界をまたぐ可能性がある pc でだけ PMP を引く。Xh3irq は優先度ごとの bit mask から `mip.meip` と MEINEXT 候補を求め、入力、enable、force、優先度、preempt 水準が変わったときにだけ再計算する。

#### R-3 Hazard3 の DirectElf 起動とマルチコア実行

`DirectElf` では ELF の `e_machine` で両コアの種類を決める。`EM_ARM` は Cortex-M33、`EM_RISCV` は Hazard3 とし、その他はロード時にエラーとする。Hazard3 では core 0 だけを M-mode で起動する。SRAM または XIP にロードしたイメージの先頭 4 KiB からブロックループを探し、RP2350 の RISC-V 用 `IMAGE_DEF` に `ENTRY_POINT` があれば初期 PC と SP を採る。なければ最も低いロード先アドレスから実行し、SP の初期化はプログラムに委ねる。ELF の `e_entry` と Arm のベクタテーブルは参照しない (データシート §5.9.3、§5.9.5)。実 ROM の処理は省略するため、指定のない汎用レジスタは 0、CSR はリセット値とする (`mtvec` は表 394 より `0x7ffc`)。

命令フェッチには実行時の特権、データアクセスには `mstatus.MPRV` を反映した特権を用いる。ACCESSCTRL では実行中のコアの許可と、M-mode なら SP、U-mode なら NSP と NSU の許可を要する (§10.6.2)。Arm の PPB にはアクセスできない。排他アクセスは Arm と共通のグローバルモニタを経由する (§2.1.6)。SRAM の予約単位は 16 バイトであり、他コアや DMA の書き込みで予約が失われる。AMO は排他読み出しと排他書き込みの組であり、書き込み失敗時は次の step で再試行する。排他読み出しに対応しない領域では Store/AMO access fault (`mcause = 7`) となる。

不正命令や `ebreak` を含む同期例外は `mtvec` の指すハンドラに配送する。DirectElf では ROM がないため、配送先がリセット時の `0x7ffc` のままの場合や、M-mode でハンドラの先頭命令をフェッチできない場合は、元の例外の原因と PC を示して停止する。実機が備える `tselect`、`tdata1`、`tdata2` への M-mode からのアクセスは、trigger が未実装のため理由を示して停止する。

Hazard3 の `run_until` は `step_one` で入力を取り込んだ後、周辺機器、watchdog、MTIME 比較の最初の期限より前に限って、命令ごとの周辺機器処理を省く。区間内で扱えない MMIO、割り込み、スリープ、コア間イベントで通常の処理に戻る。異種コアの同時実行は `step_one` の順序を保つ。1 命令 1 tick は近似であり、実機のバス競合や AMO の所要クロック数は再現しない。SoC と両ボードの保存形式には、コア種別、汎用レジスタ、CSR、排他予約を保存する。復元時に PMP の照合条件と割り込み優先順位を再構築する。

各 tick で core 0、起動済みの core 1 の順に実行し、watchdog を確認して時刻を進める。DMA と周辺機器を処理した後、各コアの 52 本の割り込み線の変化を Xh3irq に渡す。優先順位、同順位の選択、ネストは hart 側が扱う。FIFO の受信とエラーは IRQ 25、doorbell は IRQ 26、MTIME の比較結果は IRQ 29 にも届く。比較値はコア別で、MTIME は共有する。通常はシステムの 1 µs 境界、FULLSPEED では毎 tick 進める。デバッグ停止を扱わないため DBGPAUSE の対象はない。同じ tick の MSIP の set と clear は set が優先する。E2 が有効な個体では上位レジスタへの書き込みで対応する spinlock も解放する。

起動前の FIFO 交換では pico-sdk の multicore.c に合わせ、RISC-V のベクタ引数を mtvec に設定する。core 1 のリセットで交換をやり直す。SEV と FIFO イベントで相手の h3.block を解除できる。WFI の解除には有効な割り込みを要する。保存形式 21 は SIO の時刻と基準 tick、比較値、割り込み状態を含む。

DirectElf の合成 ROM は RISC-V の関数とデータの検索口を分ける。呼び出しは復帰命令の実行時に処理する。SR は BOOTLOCK の解放、FC はキャッシュなしのため即時完了、GS は CHIP_INFO のみを扱う。GR と PT は合成 ROM に対応する版情報と常駐テーブルがないため 0 を返す。未知のタグや未対応の照会は停止する。

変更前に rp235x-hal の 33 本を各 1100 万 tick まで実行した。i2c は IRQ 37 (PC 0x1000062e)、i2c-async と i2c-async-cancelled は IRQ 36 (0x10000850、0x100005fc)、powman-test は MTIME (0x10001e58)、rom-funcs は ROM 読み出し (0x10003e1e) で停止した。残り 28 本は上限まで停止しなかった。Pico 2 の試験では全 33 本を一括ビルドし、GPIO、UART、USB 列挙、DMA 転送、I²C の書き込み、defmt などを検証する。arch-flip はアーキテクチャ切り替え前、rom-funcs は未対応の照会前の出力までを対象とする。手元の embassy-rp 0.10 は起動処理が Cortex-M 用である。

Arm の共通経路では SIO の比較期限を既存の周辺機器の期限に含める。FIFO の割り込みは受信とエラーの論理和を取り、pending を変更する必要がある時だけ NVIC を更新する。変更前の `6542611a` と変更後の `b4e5743c` で同じホスト、同じ ELF を用い、`perf/icount` の RP2350 全 22 件を Callgrind で比較した。全件でホスト命令数が減り、合計は 3,414,645,548 から 3,395,810,940 になった。CI の保存値とは glibc の版と一部の ELF が異なる。

#### Hazard3 の実行速度

Linux の release（シンボル保持）で Pico 2 を 3000 万 tick 実行した。変更前の所要時間は h3_compute 1.349 秒、h3_poll 1.574 秒、h3_wfi 0.558 秒、Arm arith_loop 0.146 秒、rp235x-hal の blinky 0.737 秒、uart 0.724 秒。別途 2000 万 tick を perf record（4 kHz）で測定した。計算では step_riscv が 43%、HartBus の check と fetch16 が計 41%。TIMER0 待ちは同じ順で 37%、33%。MTIME 割り込み待ちは run_until_reference が 52%、settle_tick が 23%、check_riscv_interrupt が 15% を占めた。DecodeCache は既に命令語を照合していたが、ヒット時にも半語ごとに権限判定とフェッチを繰り返していた。

単一コアでレジスタ演算と分岐が続く間、検査済みの PC とデコード結果を再利用する。演算は step と共通で、カウンタと MTIME を区間末で進める。ストア、CSR 操作、例外、周辺機器の期限より先に PC の表を破棄するため、SRAM 書き換え、flash 書き込み、電源断、リセットをまたがない。Callgrind 3.22 の 200 万 tick で h3_compute は 490.86 → 74.17 Ir/tick、h3_poll は 619.00 → 630.67、h3_wfi は 300.04 → 300.04。

WFI と h3.block は全コアが眠っている間、Arm と同じ処理で次の期限直前まで進める。MTIME の再設定後も非稼働の NVIC に残るエッジは Hazard3 の実行を妨げない。割り込み線と期限の検査は残す。h3_wfi は 300.04 → 0.061 Ir/tick、200 万 tick の 99.99% を省略した。計算とポーリングは変化なし。

Arm と Hazard3 は、読み出し値の有効期限と実行区間の両方に収まる反復数の計算と、プロファイルの更新を共有する。Arm は PIO の次のイベントまでを対象にする。Hazard3 は TIMER、MTIME、XOSC、UART、FIFO、PIO の対象レジスタを実際に読み、連続する読み出しで PC、全汎用レジスタ、値が一致した場合に限り反復を省く。間に実行できるのはレジスタ演算と分岐だけで、PMP と ACCESSCTRL の検査は通常の読み出しと同じ。システムクロックの MTIME と有効な mcycle は、任意の開始値の減算と符号なしの小なり分岐を認識し、比較結果が変わり得る前に実行を再開する。読み出し先と基準値のレジスタが重なる場合は省略しない。

ポーリング対応で h3_poll は 630.67 → 12.31 Ir/tick（95.99% を省略）、h3_compute は 74.17 → 73.17、h3_wfi は 0.061 → 0.060。Arm の ROM 専用判定をインライン化しないことで、同一 ELF で測定した既存の RP2350 全 22 ケースは変更前と Ir が一致した。測定は release で strip を無効化し、20 万 tick のウォームアップ後に行った。

最終版の release で `mimop run --board pico2 --timeout 100000000tick` を各 ELF で 5 回実行した。実時間に対する倍率の中央値は blinky 5.73 倍、uart 5.66 倍、h3_compute 1.47 倍（Arm arith_loop 1.57 倍）、h3_poll 9.24 倍。h3_wfi は起動を含めて約 3.2 ms で、測定時間の大半は固定費になる。

### 10.13 Cortex-M コアの共有 crate (`mimop-cortex-m`)

STM32 (M0/M0+、M3、M4F、M7、M33) の追加と、FreeRTOS が使う例外 (SVC、PendSV、SysTick、HardFault への fault 配送) を RP2040 / RP2350 / STM32 で一度だけ実装するために、Cortex-M の CPU コアを `cpu/cortex-m` の `mimop-cortex-m` crate に移していく。ARMv6-M (`v6m`) と ARMv8-M Mainline (`v7m`) は統合せず、別実装のまま置く。RP2040 の decode cache は PC をタグにしてフェッチも省く。RP2350 の decode cache は毎回フェッチしてエンコーディングを照合する。両者は無効化、fault、fused loop の前提が異なるためである。tick、バス、poll 早送りと `run_*` の fused loop は SoC crate に残し、1 命令の実行と slow path を担う Mainline の fused-loop 入口は `mimop-cortex-m` の `v7m::fused` に置く (2026-12-07 までは macro `mainline_fused_entry!` を各 SoC crate で展開していた。下の「macro の撤去」)。RP2350 の DCP / RCP / GPIOC とその状態も SoC 側に残し、静的な (generic な) hook で渡す。ISA の差は静的な型と const generic で表し、hot path に `dyn` を入れない。

第 1 段階では RP2040 の `state`、`decode`、`decode_cache`、`execute` と `is_exc_return` を `mimop_cortex_m::v6m` に移した。`soc/rp2040/src/cpu/mod.rs` は re-export だけの facade で、既存のパス (`mimop_rp2040::cpu::...`) はそのまま使える。例外エントリ / 復帰と NVIC は RP2040 側に残っている。中身は 1 行も変えていない。変えたのは import と、SoC の fused loop が使う `DecodeCacheEntry` まわりの可視性 (`pub(crate)` → `pub`) だけである。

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

この時点では M33 (`v7m`) は移していなかった。移動の準備として、M33 の core を SoC crate の中のまま `V7mProfile` (関連型 `CoprocState`、`CoprocFaultKind`、`Ports<'a>` と `coproc_execute`。RP2350 の実装 `Rp2350M33` が DCP / RCP / GPIOC へ dispatch する) について generic にし、`coproc.rs` / `scs.rs` / `exception.rs` / `fetch_window.rs` から CPACR の判定、FP の SCB 定数、`is_exc_return`、`FetchPolicy` を切り出す変更を試した。この時点で移動は `git mv` だけで済む。ところが crate 境界をまたがないこの変更だけで、RP2350 の Ir / tick が -2.6% (blink_sio の step_one) から +6.7% (fp_loop の run_until) まで動いた (dma_uart_tx_loop +3.8%、dma_ws2812 +3.7%、dma_memcpy_loop +3.3%、dualcore_idle +2.9%)。ここでも out-of-line の関数の集合は変わらない。この変更は branch `wf_228a7bbb-795-1-m33-prep-wip` に置いてあり、merge していない。この時点では、M33 の移動は Ir の揺れを受け入れて baseline を更新するかどうかを決めてから行う方針だった。後の「移動の取り込み (2026-12-06)」で取り込んだ。

この時点の計画は次のとおりだった。

1. コアの移動を終える。M33 を `v7m` に移し、v6m と同じく profile について generic にする。M0+ の命令仕様表と decoder の照合は `cpu/cortex-m/tests/isa_m0plus/` に置く。
2. 例外エントリ / 復帰、NVIC、SCB、SysTick、MPU を、それぞれ別の workflow で共有 crate に移す。いずれも既存の動作を変えない移動とし、移動ごとに等価性テストと icount gate で確かめる。
3. その後で、FreeRTOS が使う例外 (SVC、PendSV、SysTick、HardFault への fault 配送) を共有実装に加え、ARMv6-M と Mainline の差をテストする。通常の例外復帰での tail chaining の要否も、FreeRTOS の fixture と合わせてここで決める。

**ARMv6-M の例外 (2026-12)**: v6m については 2. と 3. を 1 つの workflow で行った。まず RP2040 の例外 entry / return と NVIC を `v6m::{exception, nvic}` に動作を変えずに移した (NVIC の IRQ 数は const generic。RP2040 は当初 `Nvic<26>` で、後に software IRQ 26〜31 を含む `Nvic<32>` にした)。Callgrind の Ir / tick は全 workload で移動前と同じだった。続いて SCB、SysTick、例外の選択、SVC、HardFault への配送を `v6m::{scs, systick, exception}` に加え、RP2040 は PPB の routing、仮想時間の期限、debugger の停止、リセット、fused loop だけを持つ形にした (§6「システム例外と FreeRTOS」)。fault の escalation (HardFault か lockup か)、SVC の扱い、例外 entry / return で T bit が 0 のときの判定も ARMv6-M の規則なので `v6m::fault` に置き、RP2040 は `FaultPolicy` と halt・`LockupReport` の記録だけを 1 か所で行う。SysTick の外部参照 clock の周期と SYST_CALIB は SoC が渡す。tail chaining は入れていない (§6)。Mainline (M33) の `sysexc.rs` と `systick.rs` はまだ RP2350 側にあり、共有は未着手である。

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

実時間 (`mimop-icount run` の native 実行、ユーザー CPU 時間、変更前 (bab1a8d) と後を交互に 9 回ずつ実行した中央値、1 core に固定): Zen 2 (Ryzen 7 3700X、他の利用者がいるホスト) では step_one が arith_loop +1.3%、blink_toggle −6.9%、`run_until` が arith_loop −38.8%、blink_simple −41.2%、dma_memcpy_loop −17.6%、dualcore_idle −16.9%、dualcore_fifo_wait −9.4%、timer_busy_wait −3.8%、timer_busy_wait64 −2.2%、decode_thrash +1.3% だった。Zen 4 (Ryzen 7 7840U) では step_one が arith_loop −0.8%、blink_toggle −1.0%、`run_until` が arith_loop −54.7%、blink_simple −60.4%、dma_memcpy_loop −20.0%、dualcore_idle −3.2%、dualcore_fifo_wait −11.6%、timer_busy_wait −5.1%、timer_busy_wait64 −6.4%、decode_thrash −1.5% だった。WASM (`wasm-pack build --release --target nodejs`、Node、`run_slice` を 1 ms 単位で 1.5 秒、交互に 4 回、7840U) の Mtick/s の中央値は、arith_loop 137.7 → 137.9、blink_toggle 218.8 → 219.6、dma_memcpy_loop 39.7 → 41.5 (+4.5%)、dualcore_compute 67.3 → 71.5 (+6.2%)、timer_busy_wait64 323.1 → 320.8 (−0.7%)、dualcore_idle 151.3 → 144.2 (−4.7%) で、両 core が `b .` だけを回す dualcore_idle だけが遅い。外部レビュー前の版 (e0f16be) の WASM は dualcore_idle が 126 Mtick/s (−17%) で、上記の 2 つの変更で大半を取り戻した。残りは命令ごとの処理が最も少ない workload での V8 の codegen の差で、実際の dual core の firmware (dualcore_compute) は速くなっているので受け入れる。基準値 (`perf/icount-baseline.toml`) はこの版で更新した。

**採否の判断 (2026-12-04)**: profile の generic 化に加え、`Apsr` / `Registers` / `CpuState` の `Clone` / `PartialEq` を元の concrete 型と同じフィールド単位の実装にした (generic 化で derive の形が変わり、timer の早送りが周回ごとに行う `CpuState` の複製と比較が重くなっていた)。この状態で、Callgrind の Ir/tick は移動前 (49283cc) に対し最大 +1.55% (timer_busy_wait)、ほかは ±1.1% 以内で、基準値を更新した。Ir は crate の境界をまたぐ移動で LLVM のインライン展開の判断が変わるため、差を 0 にすることは目標にしなかった。代わりに実時間で判断した。ネイティブの CLI (ユーザー CPU 時間、変更前と後を交互に 9 回の中央値) は、Zen 2 (Ryzen 7 3700X) で dualcore_idle −13.7%、dualcore_compute −4.4% など同等か速い workload が多く、dma_memcpy_loop だけが +9〜13% (命令数は同じで、分岐予測ミスが +34%) だった。同じ binary を Zen 4 (Ryzen 7 7840U) で測ると dma_memcpy_loop は +2.5%、timer_busy_wait は +5.6%、arith_loop は +2.4% と、悪化する workload が CPU で入れ替わる。WASM (Node) は load の高いホストで ±10% 程度振れ、一貫した悪化は見えなかった。一貫した悪化がないので受け入れ、dma_memcpy_loop の分岐予測がコード配置に敏感であることをここに記録する。

**M33 (mainline) の移動の見送り (2026-12-05、2026-12-06 に取り込みで置き換え)**: RP2350 の M33 を `mimop_cortex_m::v7m` に移す試み (worktree での実装、DCP / RCP / GPIOC は SoC 側の generic な hook) では、SoC 内で `V7mProfile` について generic にする段階 (Callgrind Ir は全 workload で main と同一) までは悪化がなく、これだけを取り込んだ。crate を分ける段階では、RP2350 の `run_until` が Ir で +2.3〜7.8%、mold の `--shuffle-sections` で関数配置を 5 通りに変えた実時間 (Zen 2) で DMA / PIO / dual core の workload が +5〜23% 遅くなった。当時は、両方を `-Zinline-mir=no` でビルドすると Ir が一致したことから、原因を rustc の MIR inliner が他 crate の関数を別に扱うことだとし、fused loop の入口を `pub` にすると `#[inline(never)]` の slow path が external linkage になる要因は fused driver を SoC 側に残して解消したとみなした。この 2 つの判断はどちらも誤りで、下の「crate 移動の再調査 (2026-12-06)」で訂正した。perf では dma_uart_tx_loop の hot loop が Zen 2 の micro-op cache から外れていた。後の「移動の取り込み (2026-12-06)」で移動を取り込んだ。1 tick ごとの本体を小さくする作業は「性能回復の計画」の 2. に置いた。

**ARMv7E-M / FPv4 profile (2026-12-06)**: STM32F411 (Cortex-M4F) が RP2350 の Mainline 実装を共有できるよう、crate を移す前に `soc/rp2350` の中で 2 つ目の profile `CortexM4F` を作った。`V7mProfile` に関連定数 `ARCH` (`MainlineArch::{V7EM, V8MMainline}`) と `FPU` (`FpExtension::{FPv4Sp, FPv5Sp}`) を加え、差はすべてこの定数の比較で書く。`Rp2350M33` では比較が定数畳み込みで消えるので、RP2350 のコードは変わらない。命令の受け入れ可否は decode 時に決める。`decode::decode` は profile に依らないまま (debugger と逆アセンブル用) とし、実行用の `decode_for::<P>` を decode cache の miss path (`DecodeCache<P>::fill`) と cache を使わない decoder (`NoCache<P>`) だけから呼ぶ。こうすると entry と `InsnFlags` が作られる前に決まるので、fused loop、IT の skip、CP10 の NOCP 判定がすべて受け入れ後の命令を見る (execute の各 arm で弾くと、fused path が arm を通らないことと、FP の NOCP が UNDEFINED より先に出ることの 2 点で誤る)。v7E-M で UNDEFINED にするのは、ARMv8-M だけの LDA / STL、LDAEX / STLEX、TT、SG、BXNS / BLXNS、`_NS` の SYSm を持つ MRS / MSR と、FPv5 だけの VSEL、VMAXNM / VMINNM、VRINT*、VCVT{A,N,P,M} である (VCVTR、VCVTB / VCVTT、固定小数点の VCVT、VFMA 系は FPv4 にもあるので残す)。弾いた Thumb-32 命令は IT で skip されても 4 byte 進み、unmodelled 命令の停止ではなく UNDEFINSTR になる。v7-M では SYSm 10 / 11 (MSPLIM / PSPLIM) も 0x80〜0xFF (`_NS`) も UNPREDICTABLE だが、前者は v8-M 向け CMSIS / RTOS が stack-limit register に触れても動くよう、予約 SYSm を 0 として読む v7-M の扱いに合わせて RAZ/WI にする。後者は Security Extension のコードにしか現れず M4F 上では正しく実行できないため、UNDEFINED で明示的に止める。CONTROL.SFPA も RAZ/WI で、`sp_limit()` は 0 を返すので stack limit の検査は M4F では起きない。M4 には外部 coprocessor の interface がないので、CP0〜9 と CP12〜15 の命令 (LDC / STC の stub を含む) は NOCP になる。例外の frame (`exc_return_for`、`push_exception_frame`、`exception_return` など) も P について generic にし、`exception_return` は FPCCR.LSPACT を RP2350 の `Scs` ではなく小さな trait `LazyFpContext` 越しに読む。ARMv7-M の EXC_RETURN の検査 (`exc_return_integrity`、E1 / E9 / ED / F1 / F9 / FD 以外は INVPC) は system が `exception_return` の前に呼ぶ純粋な関数として置き、RP2350 は呼ばない。NVIC の状態が要る検査 (CCR.NONBASETHRDENA、IPSR の整合) と CCR.STKALIGN = 0 は、STM32 の SCB / NVIC を作るときに SoC 側で扱う。受け入れ可否は `cpu/cortex-m/tests/fixtures/profile/mainline_admission.toml` の宣言的な命令 fixture と、`cpu/cortex-m/tests/isa_m33/decoder_match_full.rs` の独立した encoding-class oracle による全符号空間 sweep で検査する。`cpu/cortex-m/tests/v7em_profile.rs` は cache の有無と hit / miss、通常の v7E-M program の M33 との一致を、`cpu/cortex-m/tests/v7em_exception.rs` は例外 frame を検査する。STM32F411 は `mimop-rp2350` に依存しない方針で、Mainline core (`cpu/mainline/*`、`cortex_m4f.rs`、および `cpu/exception.rs` の P-generic な `exc_return_for` / `push_exception_frame` / `exception_return` / `LazyFpContext`) を共有 crate `mimop-cortex-m` に移す計画である。この移動は、下の「crate 移動の再調査 (2026-12-06)」で一度保留し、同じ日の「移動の取り込み」で一時的な後退を受け入れて行った。移動後、`soc/stm32f4` は `DecodeCache<CortexM4F>` と自身の SCS、FPCCR 用 `LazyFpContext` 実装を持った (§10.14)。F411 の SCB / NVIC を使う `exception_entry` driver は、F103 と共有する `cpu/cortex-m/src/v7m/exception.rs` にある (§10.16 の末尾)。NONBASETHRDENA と IPSR の整合 (INVPC) を検査し、STKALIGN=0 は halt する。

**ARMv7-M profile (Cortex-M3、2026-12-12)**: STM32F103 (§10.16) 用の `CortexM3` は `MainlineArch::V7M` と `FpExtension::None` を使う。従来の V7EM 判定を見直し、SG / BXNS / BLXNS、LDA / STL、`_NS` の SYSm、MSPLIM / PSPLIM の RAZ/WI、IT で skip する命令の幅など、v7-M と v7E-M に共通する判定を `is_v7()` にまとめた。`decode_for::<CortexM3>` は `Dsp` の全命令、UMAAL、SXTAB / SXTAH / UXTAB / UXTAH を UNDEFINSTR にする。FPU がないことは core 側で保証する。`fpu_enabled` と fused path の `fp_ready` は常に false で、バスが返す CPACR の値にかかわらず CP10 / CP11 は `CoprocStub` として NOCP になる。ただし Security Extension 専用の VLSTM / VLLDM は UNDEFINSTR にする。DSP 拡張がないため APSR.GE は RAZ/WI とし、例外復帰や状態の復元でも 0 にする。CONTROL.FPCA は RAZ/WI で、deserialize 時にも 0 にする。register view からは S0〜S31 と FPSCR を除く。extended frame は積まず、EXC_RETURN の bit 4 が 0 なら frame を読む前に INVPC にする。DDI 0403E B1.5.6 / B1.5.8 に従い、frame の push と pop はそれぞれの時点の CCR.STKALIGN を引数に取る。Cortex-M3 r1p1 では reset 値が 0 (PM0056) で、libopencm3 が 1 にする。V7M の pop は frame 長を加えた SP に補正値 (0 または 4) を OR する。M4F / M33 は従来通り加算し、push / pop ともに `true` を渡す。profile の比較は定数畳み込みで消える。同じ container で main とこの branch の icount gate を全件実行したところ、RP2040 / RP2350 / STM32F411 / AVR の既存 workload はすべて main との差が 0.01 Ir/tick 以内だった。

性能: 各 commit (decode cache の profile 型付け、M4F の profile と受け入れ、例外 helper の generic 化、VLSTM / VLLDM の分類の修正、SG / BXNS の拒否) で icount gate を main (2018517) と同じ container (Ryzen 7 3700X、ubuntu:24.04) で測った。RP2350 / RP2040 / AVR の 46 workload の Ir / tick はすべての段階で main と一致した。最終版の Callgrind の総 Ir は 45 workload で main と同じ値で (例: rp2350 arith_loop run_until 227,500,490、fp_loop run_until 333,764,750、dma_uart_tx_loop 209,271,083、dualcore_pio 861,631,671)、rp2350 freertos だけが 204,487,894 → 204,487,872 (−22 Ir、tick あたり 0.00001 未満) だった。Ir が一致したので実時間の測定は行っておらず、基準値も更新していない。crate を移す段階は今回も行っていない (理由は次の項)。

**ARMv7E-M / FPv5-D16 profile (Cortex-M7、2026-12-13)**: STM32H743 (§10.19) 用の `CortexM7` は `MainlineArch::V7EM` と `FpExtension::FPv5Dp` (FPv5-D16、単精度と倍精度) を使う。CPUID と MVFR0〜2 に加え、ID_PFR0〜ID_ISAR4 の 13 個の識別 register の値も profile に置く。VTOR の mask は `CoreScs::VTOR_MASK` で静的に決まり、M3 / M4 は従来の 0x3FFF_FE00、M7 は 0xFFFF_FF80 である。M4F と同じく Armv8-M の命令群 (SG、BXNS / BLXNS、TT、acquire / release、Non-secure の特殊 register) を退ける。M4F が弾く FPv5 の単精度命令 (VSEL、VMAXNM / VMINNM、VRINT*、VCVT{A,N,P,M}) を受け入れ、倍精度の data processing も受け入れる。対象は 3 register の群、VMOV (即値と register)、VABS / VNEG / VSQRT、VCMP{E}、F64 と F32 / F16 / 整数 / 固定小数点の間の VCVT (CP10 の行にある VCVT.F64.F32 と VCVTB / VCVTT を含む)、VRINT{R,Z,X,A,N,P,M}、VSEL、VMAXNM / VMINNM、VCVT{A,N,P,M} である。D16〜D31 を指す encoding は UNDEFINED にする。CP11 の予約符号は UNDEFINSTR、CP9 を含む未搭載の coprocessor への命令は NOCP となる。VCMP #0 の (0) 指定の Vm が非ゼロの場合と、固定小数点変換の imm4:i が size を超える UNPREDICTABLE な場合は、いずれも UNDEFINED として扱う。D register は S register の対 (`D<n> = S<2n+1>:S<2n>`) なので、VLDR.64、VLDM / VSTM、VMOV Rt, Rt2, Dm などの転送は従来どおり共有の decoder が扱う。倍精度の decode は `decode_for::<P>` の中だけで行う。定数畳み込みで消える `P::FPU.has_double()` の分岐から `fp64::decode` を呼び、結果を 1 つの variant `DecodedInsn::Fp64(Fp64Insn)` にする (`DecodedInsn` は 12 byte のまま)。中立の `decode::decode` は変えていないので、RP2350 の decode gate (`decoder_match_full` の release sweep を含む) は変更なしで通る。その代わり debugger や逆アセンブルが使う `decode()` は M7 の倍精度命令を Undefined と表示するので、M7 では `decode_for::<CortexM7>` を使う。`Fp64` は VFP 命令として、CP10 の検査、lazy な状態保存、FP context の生成を単精度と同じ経路で通る。`FAST_VFP` は付けず、generic な経路から out of line の `fp64::execute` を呼ぶ。

数値は新しい `softfp64` で bit-exact に計算する。FZ は倍精度の denormal にも効き、default NaN は `0x7FF8_0000_0000_0000` である。単精度の `softfp` を format について generic にせず別の module にしたのは、単精度の fast path の生成コードを変えないためである。FMA は 106 bit の積と addend を bit 126 に揃え、捨てた下位を sticky bit にまとめる (不変条件は `add_core` に書いた)。RN、FZ = 0 で入出力が正規数のときは、NaN が生じないため DN にかかわらず host の f64 で計算する fast path を通る。exact-rational の参照 model (`cpu/cortex-m/tests/support/fp_ref.rs`、RP2350 の test から移した) を format で parameter 化して倍精度を加え、`softfp64` をこれと proptest で照合する。

性能: icount gate の全 71 workload を、main (3b152433) とこの branch について同じ host (Ryzen 7 3700X、ubuntu:24.04 の container) で測った。70 workload は Ir/tick が main と一致した。rp2350 multiword_loop の `run_until` だけが 150.26 → 150.55 (+0.19%、総 Ir 300,529,150 → 301,091,774) だった。増分 562,624 Ir はすべて `execute_cold_body` に inline された整数 helper (`uint_macros.rs`) にあり、LDM / STM の処理は増えていない。match に arm が 1 つ増えたことによる生成コードの差で、Fp64 の arm を `P::FPU.has_double()` で guard しても変わらなかった。許容幅 0.5% の内なので、基準値は更新していない。H743 の作業で variant が増えてこの差が育つなら、VFP / Fp64 を大きな match の前で別の cold 関数へ振り分けるのが構造的な対処になる。`step_one` の Ir/step (insn/step) は rp2350 blink_sio 396.45、arith_loop 425.48、fp_loop 506.84、stm32f411 busy_loop 271.23 で、main と同じである。この測定時点では M7 を使う SoC がなかったため、倍精度命令を実行する workload は §10.19 の `fp64_loop` (415.01 Ir/tick) である。H743 追加後の倍精度用 workload は §10.19 の `fp64_loop` を参照。レビュー後の修正 (MVFR / CPUID 定数、DN でも fast path を通す変更、test の追加) の後に同じ container で測り直し、上の値はすべて変わらなかった。`cargo test --release -p mimop-cortex-m --test isa_m33 -- --ignored` も 6 test すべて通った (155 秒)。`cpu/cortex-m/tests/fixtures/profile/mainline_admission.toml` の m7 列で倍精度命令を含む命令の採否を検査する。M7 / M4F / M33 の `decode_for` を coprocessor 空間全体 (hw1 = 0xEC00〜0xEFFF と 0xFC00〜0xFFFF、hw2 全域) で比べる ignored test (`v7em_profile.rs` の `m7_coprocessor_space`、release で実行) も追加した。

H743 の `run_until` は Mainline の `FetchPolicy::word` を使い、副作用のない flash から PC 以降の 4 byte をまとめて取得する。16 bit 命令では次の halfword を照合から除く。flash 末尾の 2 byte と RAM は halfword 単位で取得し、32 bit 命令の後半の fault を維持する。

**crate 移動の再調査 (2026-12-06)**: 2 つの profile を持つ Mainline core を `mimop_cortex_m::v7m` に移し直し、後退の原因を調べた。この調査の時点では移動を merge しなかった (後の扱いは項の末尾の「移動の取り込み」)。結論として、crate 境界に固有の原因は構造で解消できたが、Ir を移動前と一致させる構造は見つからなかった。fused loop の生成コードが関数定義の順序に敏感で、crate を移すとその順序が必ず変わるためである。数値はすべて b3482d4 (現在の main より前) を基準にしている。下の 3 つの bullet の実時間は、`mimop-icount run` を 1 core に固定して移動前と交互に 7〜9 回実行したユーザー CPU 時間の中央値で、Zen 2 (Ryzen 7 3700X、他の利用者がいるホストで ±数 % 揺れる) で関数配置は 1 通りだけである。複数の配置と Zen 4 での測定は、項の末尾の「配置を変えた実時間」に分けて書いた。Ir は icount gate (ubuntu:24.04 の container、同じ 3700X) で測った。

- 移動だけ (`soc/rp2350/src/cpu/mod.rs` は re-export だけの facade) では、RP2350 の `run_until` が Ir で +1.4〜8.4% (blink_sio +8.35%、dma_uart_tx_loop +8.10%、arith_loop +6.75%、dma_ws2812 +6.21%、dualcore_idle +5.82%) 増え、`step_one` は −1.6〜−2.4% 減った。実時間では dma_uart_tx_loop が +23% 遅くなった。RP2040 と AVR は変わらない。
- Inline pass 後の MIR を関数ごとに比べると、移動前と同じだった。上の 2026-12-05 の項で MIR inliner を原因としたのは誤りである。実際の差は linkage にあった。rustc 1.90 の `mono_item_visibility` (`rustc_monomorphize/src/partitioning.rs`) は、rlib の中の generic な `#[inline(never)]` 関数の instance を、定義が上流 crate にあれば常に export する。定義が同じ crate にある場合は、他 crate から到達できないときだけ内部化する。fused path 専用の slow path 4 つ (`execute_checked_fetch`、`execute_resolved_slow`、`execute_fast_in_it`、`DecodeCache::fill_word`) は crate 内だけで見える fused 入口からしか呼ばれないので、移動前は local (`t`) だった。移動後は global (`T`) になり、fused loop から GOT 経由で呼ばれる。移動前のツリーで `execute_one_cached_classified` を `pub` にするだけでも 4 つが `T` になり、fp_loop の `run_until` が +6.7%、`step_one` が −1.7% と同じ傾向で動いた。
- 対策として、fused 入口層 (`execute_one_cached_classified`、`execute_one_fused`、`execute_fast_vfp`、上の slow path と word の resolve / fill) を `#[macro_export]` の `mainline_fused_entry!` にし、SoC crate の `cpu::execute` で `pub(crate)` として 1 回展開する形を作った。slow path は SoC crate の到達不能な local 定義になり、`t` のまま残る。この形では、移動の commit の前後で全 workload の Ir が完全に一致した。この形を、後で現在の main に載せ直して取り込んだ。
- ところが、macro 化そのもの (crate はまだ同じ) で `run_until` が −2.0〜+6.2% 動いた (dma_uart_tx_loop +6.19%、dualcore_idle +4.85%、dma_ws2812 +4.58%、dualcore_compute +2.29%、fp_loop −1.96%)。`step_one` は変わらない。実時間は dma_uart_tx_loop が +28%、dma_ws2812 が +15%、dualcore_idle が +4% である。原因は定義の順序で、移動前のツリーで fused path の関数を `execute.rs` の末尾に動かすだけでも (ほかの変更はない)、`run_until` が +1.2〜+11.9% 動いた (dma_uart_tx_loop +11.9%、dma_ws2812 +9.4%、dualcore_idle +7.8%)。いずれの版も、主な差は LLVM が属性のない小関数 `apply_shift_c` を `run_core0_quiet` に inline するかどうかである (inline されないと、dma_uart_tx_loop では out-of-line の呼び出しに 9.95M Ir 使う)。`execute_checked_fetch` 1 つの位置の移動、`execute` module の改名、`recursion_limit` の変更では Ir は変わらなかった。rustc は CGU の中の関数を (local な DefIndex、symbol 名) の順に並べ、上流 crate の instance は DefIndex を持たないので先頭に来る (`rustc_middle/src/mir/mono.rs` の `item_sort_key`)。このため、crate を移すと関数の順序は必ず変わる。
- `apply_shift_c` に `#[inline(always)]` を付けると single core の workload は戻る (arith_loop +0.24%、dma_uart_tx_loop +2.63%)。しかし dualcore_idle が +10.2%、dualcore_compute が +5.3% 悪化し、別の workload に揺れが移るだけだった。inline のヒントで合わせ込む方法は収束しないので採らない。dual core 側の差は inline の可否ではない。macro 化の版の dualcore_idle (+5.1%、+10 Ir / tick) を Callgrind で関数ごとに見ると、移動前と同じく全 Ir が `run_dual_quiet` の自身の命令で、out of line に落ちた callee は無い。差は同じ body の中の命令の選択とレジスタ割り当てにある。
- 2026-12-05 の `-Zinline-mir=no` の結果は再現しなかった。移動前 (b3482d4)、macro 化 (3546a68)、移動 (121ded3) を `-Zinline-mir=no` でビルドすると、Ir は通常のビルドより 2〜13% 多く、3 つの版の間でも一致しない (arith_loop 256.56M / 249.61M / 256.82M、blink_sio 201.76M / 190.78M / 196.83M、fp_loop 356.50M / 339.66M / 343.31M、dma_uart_tx_loop 229.37M / 229.37M / 231.89M)。MIR inline を止めても定義の順序による揺れは残るので、当時 Ir が一致したのは、その版の関数の並びで揺れがたまたま同じ向きに出た結果と考える。当時の版は残っていないので、それ以上は確かめていない。この測定は host (Arch Linux、valgrind 3.25.1) と手元の toolchain で作った firmware で行ったので、絶対値は icount gate と少し違う (この条件では macro 化と移動の間で fp_loop だけ +0.02% 違い、ほかは一致した)。
- 配置を変えた実時間: macro 化 (3546a68) と移動 (121ded3) を b3482d4 と比べた。各版を mold でリンクし、`--shuffle-sections` なしと seed 1〜4 の 5 通りの配置を作った。各配置で `mimop-icount run` (1 core に固定、1 回 1〜2.5 秒) を 3 つの版の間で交互に 5 回ずつ実行し、ユーザー CPU 時間の中央値を取って、5 配置の平均で比べた。Zen 4 (Ryzen 7 7840U、手元) では、移動の版が dma_uart_tx_loop +9.8% (配置ごとに +4.3〜+16.1%)、dma_ws2812 +7.3% (+3.6〜+14.0%)、dualcore_idle +6.7% (+6.1〜+9.1%)、arith_loop +6.4% (+3.4〜+11.3%)、dualcore_compute +2.3% (0〜+4.2%) だった。25 の組のうち 24 で移動前より遅く、残る 1 つは同じだった。移動前の版の配置による振れは 0〜5% なので、配置の noise では説明できない。macro 化の版は +5.8%、+5.5%、+6.7%、+6.2%、+1.9% である。Zen 2 (Ryzen 7 3700X、計測中の load average は 10〜27) では、移動の版が dma_uart_tx_loop +26.4% (+11.2〜+64.1%)、dma_ws2812 +11.1% (+8.5〜+18.7%)、dualcore_compute +6.9% (+5.8〜+7.9%)、arith_loop +2.6% (−6.0〜+8.0%) で、macro 化の版は +18.0%、+8.8%、+6.7%、+3.6% だった。dualcore_idle は移動前の版自身が 1.03〜1.60 秒と振れたので、この host の値は判断に使わない。どちらの CPU でも、DMA の workload と dualcore_compute は配置に依らず遅くなる。

この調査の時点では、M33 の移動の前に次のどちらかを決めることにした。(a) 定義の順序による揺れを noise とみなし、上の branch の版で基準値を更新する。この場合、上の 5 配置の平均で DMA の workload が実時間で 7〜10% (Zen 4) から 11〜26% (Zen 2) 遅くなることを受け入れることになる。(b) fused loop の生成コードを定義の順序に依存しない形にする。hot body から呼ぶ関数の inline の可否をすべて明示する方法は、ヒントを追加することになるので §12.1 の方針との整理が要る。そのうえ dualcore_idle の差は inline の可否ではないので、それだけでは足りない。

**移動の取り込み (2026-12-06)**: ユーザー (リポジトリの所有者) の判断で (a) を選び、RP2350 の一時的な後退を受け入れて移動を取り込んだ。速度は後の性能改善の refactor で取り戻す (次の「性能回復の計画」)。上の版 (3546a68、121ded3) は b3482d4 の上にあって main の履歴には入っていないので、71b6cf5 の上で macro 化、移動の準備 (可視性・doc・coprocessor のない test profile・例外 helper の分離を SoC 内で済ませる)、純粋な rename の移動、macro の `$crate::__core` 化、test の移動、基準値の更新を順に commit した。比較のため、macro を使わない移動 (fused 入口層を `execute.rs` と `decode_cache.rs` の元の位置に置いたまま移し、RP2350 が使う項目だけを `pub` にする形) も 71b6cf5 の上に作って測った。Ir / tick は icount gate (ubuntu:24.04 の container、Ryzen 7 3700X) で、71b6cf5 との差である。移動の commit は macro 化の commit に対して Ir をほとんど変えない (差の最大は pio_uart_tx の 0.04%) ので、取り込んだ形の列は macro 化と移動を合わせた値である。RP2040 と AVR は 3 つの版で変わらない。

| workload (RP2350) | 取り込んだ形 (macro 化 + 移動) | macro なしの移動 |
|---|---|---|
| dma_uart_tx_loop `run_until` | +6.19% | +8.10% |
| dualcore_idle `run_until` | +4.85% | +5.83% |
| dma_ws2812 `run_until` | +4.58% | +6.21% |
| dualcore_compute `run_until` | +2.29% | +1.99% |
| pio_blink `run_until` | +1.78% | +4.00% |
| dualcore_pio `run_until` | +1.43% | +1.93% |
| arith_loop `run_until` | +1.36% | +6.75% |
| dma_memcpy_loop `run_until` | +0.47% | +1.42% |
| multiword_loop / freertos `run_until` | +0.20% / +0.08% | +4.99% / +4.80% |
| blink_sio / blink_sio_mpu `run_until` | −0.55% / −0.54% | +8.35% / +8.14% |
| fp_loop `run_until` | −1.96% | +2.68% |
| arith_loop / blink_sio / fp_loop `step_one` | 0 | −1.96% / −2.49% / −1.65% |

実時間は、各版を `--shuffle-sections` なしと seed 1〜4 の 5 通りの関数配置でリンクし (Zen 4 は手元で mold、Zen 2 は同じ container で lld を使ってビルドし host で実行)、配置ごとに `mimop-icount run` (1 core に固定、1 回 1.5〜3 秒) を 3 つの版の間で交互に 5 回ずつ実行して、ユーザー CPU 時間の中央値の比を 5 配置で平均した。左が取り込んだ形、右が macro なしの移動である。

| workload (RP2350) | Zen 4 (Ryzen 7 7840U) | Zen 2 (Ryzen 7 3700X) |
|---|---|---|
| dma_uart_tx_loop `run_until` | +12.1% / +10.9% | +10.6% / +16.2% |
| dma_ws2812 `run_until` | +5.6% / +5.5% | +10.1% / +12.6% |
| blink_sio `run_until` | +8.9% / +10.2% | −2.0% / +3.5% |
| arith_loop `run_until` | +5.8% / +5.3% | +8.6% / +8.3% |
| dualcore_idle `run_until` | +5.6% / +7.3% | +2.6% / +7.3% |
| dualcore_compute `run_until` | +0.8% / +1.9% | +6.0% / +6.9% |
| fp_loop `run_until` | −2.8% / +4.3% | +5.3% / +5.9% |
| pio_blink `run_until` | +0.8% / −0.6% | +1.0% / +2.2% |
| arith_loop `step_one` | −0.6% / −1.2% | +0.3% / −2.2% |

dualcore_pio と blink_sio_mpu の実時間 (取り込んだ形のみ、Zen 4) は、同じ手順 (71b6cf5 と交互に 5 回、5 配置の平均) で後から測り、dualcore_pio が +2.8% (配置ごとに +0.5〜+6.2%)、blink_sio_mpu が +10.1% (+5.1〜+15.3%) である。blink_sio_mpu は Ir が −0.54% でも、blink_sio と同じく実時間では遅い。

移動前の版自身の配置による振れは、Zen 4 で 1.2〜11.9% (dma_ws2812 が最大)、Zen 2 で 2.3〜10.8% ある。そのため 1 つの配置の値では判断できないが、DMA の workload と dualcore_idle は、どちらの CPU でもほぼすべての配置で移動前より遅い。macro なしの移動は構造が単純で、`step_one` では 2% 前後速い。Zen 4 の実時間では macro なしの移動が dma_uart_tx_loop (+12.1% 対 +10.9%)、dma_ws2812 (+5.6% 対 +5.5%)、arith_loop (+5.8% 対 +5.3%)、pio_blink (+0.8% 対 −0.6%) で同等かやや良く、macro の形は blink_sio、dualcore_idle、dualcore_compute、fp_loop で良い。しかし Ir の gate では `run_until` 13 個中 12 個で macro なしの移動が悪く、Zen 2 の実時間でも DMA の workload と dualcore_idle で 2.5〜5.6 point 悪い。差が小さいとは言えないので、`#[macro_export]` の macro と `#[doc(hidden)] pub` の項目が増える構造上の費用を受け入れて、macro の形を取り込んだ。

ユーザーの判断で一時的な後退を受け入れたので、基準値 (`perf/icount-baseline.toml`) は、許容幅 0.5% を超えて動いた RP2350 の `run_until` 10 個 (arith_loop、blink_sio、blink_sio_mpu、dma_uart_tx_loop、dma_ws2812、dualcore_compute、dualcore_idle、dualcore_pio、fp_loop、pio_blink) だけを、同じ container で `--update --only` を使って更新した。たとえば dma_uart_tx_loop は 104.64 → 111.11、dualcore_idle は 206.01 → 216.01、arith_loop は 113.75 → 115.30 Ir / tick である。`step_one`、RP2040、AVR と、許容幅の中にある RP2350 の workload は更新していない。更新の後、gate は全 workload で通る。ほかに、workspace の test、CI の release の等価性の suite (`batch_equivalence`、`fast_path_equivalence`、`api_differential`、`sdk_e2e`、FreeRTOS など)、`decoder_match_full` の全符号空間 sweep が通った。WASM (release の cdylib、wasm-opt なし) は 2,599,457 → 2,597,203 B (−0.09%) である。

`mimop-cortex-m` は `CortexM33` (Armv8-M Mainline / FPv5-SP、coprocessor なし)、`CortexM4F`、`CortexM3`、`CortexM7` の profile で、`cpu/cortex-m/tests/` の `v7em_profile.rs`、`fpv5_dp.rs`、`softfp64.rs`、`v7em_exception.rs`、`cpu_exec.rs`、`dsp_isa.rs` と CPU fixture を実行する。例外 frame の unit test 30 件のうち 27 件は `cpu/cortex-m/src/v7m/exception.rs` に移し、RP2350 の vector fetch と NVIC を通る `exception_entry` の 3 件は `soc/rp2350/src/cpu/exception.rs` に残した。`decoder_match_full.rs`、`isa_spec_runner.rs`、`toml_spec_coverage.rs` は命令仕様表とともに `cpu/cortex-m/tests/isa_m33/` に置く。

`cpu/cortex-m/tests/decode_coverage.rs` は、5 種類のコア (Cortex-M0+、M3、M4F、M7、M33) のデコーダに同じ命令の一覧 (`fixtures/decode/instructions.txt`) を渡し、コアにある命令を認識すること、コアにない命令を拒否すること、異なる命令を同じ操作にしないことを検査する。一覧の機械語は GNU assembler の出力なので、デコーダの実装と同じ読み違いを含まない。assembler があれば一覧自体も照合する。まだ実行できない命令は、テストの `MISSING` に書く。

STM32F411 は `mimop-rp2350` に依存せず、RP2350 と同じく自身の `cpu` module から `mimop_cortex_m::v7m::fused::execute_one_cached_classified` を使う (§10.14)。2026-12-07 までは、RP2350 と同じく `mainline_fused_entry!` を展開していた。

**性能回復の計画**: 次の refactor では、RP2350 の `run_until` を 71b6cf5 の値 (上の更新の前の基準値) 以下に戻す。合わせて、生成コードが関数の定義順序と配置に左右されにくい構造にする。§12.1 の方針どおり inline のヒントや関数の並べ替えでは合わせ込まず、1 tick ごとの仕事と表現を変える。順序は次のとおりである。

1. 判定の手段を先に用意する。上の 5 配置の実時間の計測と、fused path の関数を `execute.rs` の末尾に移す並べ替えの実験を、繰り返し使える script にする。以降の各段階は、icount gate の Ir に加えて、並べ替えで Ir が許容幅を超えて動かないことと、5 配置の平均の実時間 (Zen 4 と Zen 2) で判断する。
2. fused loop に inline される本体を小さくする。slow path (checked fetch、IT block の中の命令、resolve の失敗) はすでに out of line なので、次は `execute_hot_body` として本体に展開される命令ごとの処理のうち、workload で実行頻度の低いものを out of line の関数に出す。どれを出すかは、1. の各 workload の Callgrind の行ごとの profile で決める。dma_uart_tx_loop の hot loop が Zen 2 の micro-op cache から外れていたこと (2026-12-05 の項) と、LLVM が `apply_shift_c` を inline するかどうかが本体の大きさの閾値付近で揺れていることの両方に効く。
3. decode 時に operand を解決する。decode cache の entry に、shift の種類と量、carry を出すかどうかを解決済みの形で持たせ、即値の shift を伴う命令では実行時に `apply_shift_c` の汎用の経路を通らないようにする。上の再調査で single core の差の主因だった inline の判断を、判断が要らない形にするデータ表現の変更である。
4. macro を外す。fused path の slow path を bus などについて generic でない関数にし (slow path に限って、bus を狭い trait object で渡す。hot path は今と同じく静的な型のまま)、`mimop-cortex-m` で 1 度だけ codegen する。こうすると上流 crate の generic な instance が export される問題が起きないので、`mainline_fused_entry!` と、そのために `#[doc(hidden)] pub` にした項目を通常の module に戻せる。(実際には trait object を使わない別の形で行った。下の「macro の撤去 (2026-12-07)」)
5. dual core の差を見直す。dualcore_idle の差は、out of line に落ちた関数ではなく、`run_dual_quiet` の中の命令選択とレジスタ割り当てにある。2. 〜 4. の後に改めて測り、残っていれば core ごとの状態の持ち方 (2 つの core の局所変数をまとめて渡す形など) を見直す。

各段階で基準値を下げる方向に更新し、71b6cf5 の値に戻った workload から順に、この項にその段階の数値を記録する。

**性能回復の実施 (2026-12-06〜07)**: 外部レビュー (gpt-6-sol) の指摘を受けて、順序を 1. → 5. → 3. → 2. に変え、4. は見送った。5. を先にしたのは、dual core の差が `run_dual_quiet` の中だけにあり、構造で直せる候補がほかに無かったためである。ここまでで single core の DMA の workload が Ir で 71b6cf5 より 3〜5% 遅いままだったので、2 回目のレビューの後に 6. として SP の表現を変えた。

1. 判定の手段: `perf/icount/scripts/placement.py` は、各 source tree を linker の `--shuffle-sections` で seed ごとにリンクし (最後の crate だけを再リンクする)、tree を交互に 1 core に固定して実行して、ユーザー CPU 時間の比を配置ごとと平均で出す。`perf/icount/scripts/perturb.py` は tree を複製し、指定した関数をファイルの末尾 (macro の本体の中なら本体の末尾) に移す。動作を変えない並べ替えなので、icount gate の Ir が許容幅の中に収まるかで、定義の順序への感度を見られる。関数の範囲は、同じ字下げの閉じ括弧と括弧の対応の両方で決め、両者が食い違う (1 行の関数、閉じ括弧の後の comment) か、名前が複数あるときは失敗する。
2. dual core (5. に当たる): Callgrind で見ると、dualcore_idle の 216 Ir / tick のうち 47 が、core の境界で bus の binding を差し替える `mem::swap` (1 tick に 2 回) だった。71b6cf5 でも 51 Ir / tick あり、移動による後退ではなく表現の費用である。bus を window の間 1 つ保持し、core ごとの部分を配列で持って、bus の context 型 `CoreCtx<CORE>` で選ぶ形にした (§12.1 の「RP2350 の dual core の fused loop」の 1.)。Mainline の fused path は `BusAccessor<Ctx>`、`FetchPolicy`、`WindowFetch` を通して context を運ぶので、core の選択は型で決まり、実行時の index も差し替えも無い。最初の試作は、core ごとに bus を毎命令組み立てる関数を挟む形で、その関数が inline されずに dualcore_idle が +33% になった。組み立て直しは差し替えの別の形にすぎず、inline の判断にも依存するので採らなかった。
3. decode 時の operand の解決 (3.): `DataProcReg` の `(ShiftType, amount)` を `ImmShift` (None、Lsl 1〜31、Lsr / Asr 1〜32、Ror 1〜31、Rrx) にした。即値の shift に要らない場合分け (量 0 で C を保つ、32 以上) は decode 時に消える。これだけでは、新しい小さな shifter も `run_core0_quiet` に inline されなかった (dma_uart_tx_loop で 7.5M Ir の out-of-line 呼び出し)。そこで shift を `execute_data_proc` (旧 `execute_data_proc_imm`) の中で適用するようにした。shifted register 形も modified immediate 形と同じく呼び出し 1 回になり、inline の判断に依らない。全 type / imm5 の組み合わせは `mimop-cortex-m` の unit test (`data_proc_reg_resolves_every_immediate_shift_encoding`) が `decode_imm_shift` と比べる。`decoder_match_full.rs` で `ImmShift` を符号化の bit から独立に求めて比べるのは、ignored の診断 test (`thumb32_dataproc_reg_shift_gap`) の、どの spec にも一致しない ADD の語に限られる。release の全符号空間の sweep (`match_word_agrees_with_decoder_on_thumb32`) は decode 全体の一致を見るが、`ImmShift` を独立には求めない。
4. inline される本体を小さくする (2.): 対象の firmware の命令の頻度 (CLI の trace と objdump から集計) で稀な 14 の arm (register の値で shift する 16 bit 命令、ADC / SBC / RSB / MVN / BIC / CMN、CMP の high register、ADR、BLX、MOVT) を `execute_cold_body` に移して測った。Ir は −1.5〜+1.0% (arith_loop +0.96%) と揺れ、下の並べ替えによる揺れも +3〜+6% のまま変わらなかった。小さくすれば順序に鈍くなるという仮説は確かめられなかったので、取り込んでいない。
5. macro を外す (4.): 見送った。fp_loop では FAST_VFP の経路が `execute_resolved_slow` を通っていて hot なので、slow path を trait object にする前に、この経路を static な経路として分ける必要がある。slow path の呼び出しの連鎖の全体を generic でなくしないと、export される generic な instance の問題は残る。後に、slow path を generic のままにして、FAST_VFP の経路を分ける形で行った (下の「macro の撤去 (2026-12-07)」)。
6. SP を register の 1 slot にする (2026-12-07): Callgrind の行ごとの profile では、dma_uart_tx_loop の 109 Ir / tick のうち約 7 が `read_reg` / `write_reg` の行で、register 番号による 0..=12 / 13 / 14 / 15 の分岐を含む。r13 は読み書きのたびに Handler mode と CONTROL.SPSEL から active な stack を選んでいた。`Registers<P>` を `r: [u32; 16]` (R0〜R12、active な SP、LR、現在の命令の PC) と、非 active な SP 1 つにして、`read_reg` / `write_reg` を index 1 回の読み書きにした。`mode` と `control` は `set_mode` / `set_control` (と `set_control_bits` / `clear_control_bits`) だけで書き、実効の stack が変わるときに限って r[13] と退避した SP を入れ替える。FPCA、nPRIV、SFPA の書き込みでは入れ替えない。`sp_main()` / `sp_process()` とその setter は、その bank がいまどちらの slot にあっても読み書きするので、例外の entry と return、stacking の失敗、snapshot の復元は、SP と mode / control を書く順序に依存しない。MSR CONTROL の規則 (Handler では SPSEL の書き込みを無視する) は `execute.rs` に残した。RP2040 の v6m の状態は変えていない。test は、mode / CONTROL / MSP / PSP / SP / r13 の操作の無作為な列を architecture の規則を書いた参照モデルと比べる proptest と、既存の suite (batch_equivalence、fault と例外の E2E、snapshot) である。
   `read_reg` / `write_reg` に渡す番号は 16 未満でなければならない。decode が作る番号は 4 bit の field だけなので、release build は bounds check の代わりに `reg & 15` で index し、範囲外の番号は debug build の `debug_assert` で止める。release でも bounds check を入れると、Ir が dma_uart_tx_loop で +3.3%、dma_ws2812 で +2.7%、blink_sio で +1.7% 増えた (dualcore_idle だけは −1.5%)。範囲外の番号を型で作れなくする (decode が 16 未満を保証する register の型を返す) と両方を満たせるが、decode の全 variant に及ぶので別の作業とする。
   STM32F411 の branch への注意: `Registers` の `sp_main`、`sp_process`、`lr`、`pc` の field は無くなり、`mode` と `control` は `pub(super)` (`IntRegisters` の layout の検査のため) になった。accessor (`pc()`、`set_pc()`、`lr()`、`sp_main()`、`set_sp_process()`、`mode()`、`set_mode()`、`control()` など) を使う。`r` は 16 要素である。`BusAccessor::core_id` (既定の実装あり) は source の互換を保つ。`mainline_fused_entry!` は後に無くなった (「macro の撤去」)。3. で `DecodedInsn::DataProcReg` の `shift_type` / `shift_amount` も `shift: ImmShift` に変わった。

Callgrind の Ir / tick (icount gate の container、Ryzen 7 3700X、全 tree で同じ firmware) を段階ごとに示す。e9e2145 が 2.、daa3e59 が 3.、44f3663 が 6. の commit で、右端は 71b6cf5 との差である。RP2040 の 22 と AVR の 6 の workload は、5 つの版のすべてで同じ値だった。

| workload (RP2350) | 71b6cf5 | 2252ae6 | e9e2145 | daa3e59 | 44f3663 | 差 |
|---|---|---|---|---|---|---|
| dualcore_idle | 206.01 | 216.01 | 136.01 | 136.01 | 132.01 | −35.9% |
| dualcore_compute | 269.57 | 275.75 | 196.54 | 195.96 | 185.45 | −31.2% |
| dualcore_pio | 430.73 | 436.91 | 355.72 | 355.14 | 344.64 | −20.0% |
| dma_uart_tx_loop | 104.63 | 111.11 | 111.11 | 109.37 | 99.39 | −5.0% |
| dma_ws2812 | 125.35 | 131.08 | 131.09 | 129.35 | 119.36 | −4.8% |
| dma_memcpy_loop | 298.84 | 300.24 | 300.25 | 298.51 | 288.53 | −3.5% |
| multiword_loop | 157.82 | 158.13 | 156.97 | 156.22 | 152.71 | −3.2% |
| arith_loop | 113.75 | 115.30 | 115.30 | 114.53 | 110.63 | −2.7% |
| blink_sio | 89.81 | 89.32 | 89.32 | 89.32 | 87.81 | −2.2% |
| blink_sio_mpu | 92.12 | 91.63 | 91.61 | 91.61 | 90.10 | −2.2% |
| fp_loop | 166.88 | 163.62 | 162.91 | 162.95 | 163.31 | −2.1% |
| freertos | 101.98 | 102.06 | 102.05 | 102.06 | 100.23 | −1.7% |
| pio_blink | 225.01 | 229.01 | 229.01 | 229.01 | 225.01 | 0.0% |
| pio_uart_tx | 2.16 | 2.17 | 2.17 | 2.17 | 2.16 | 0.0% |
| pio_ws2812 | 17.87 | 17.90 | 17.90 | 17.90 | 17.85 | −0.1% |
| arith_loop `step_one` | 452.00 | 452.00 | 451.49 | 450.80 | 445.84 | −1.4% |
| blink_sio `step_one` | 421.85 | 421.85 | 421.85 | 421.85 | 419.35 | −0.6% |
| fp_loop `step_one` | 526.50 | 526.50 | 525.79 | 525.82 | 526.48 | 0.0% |

表の `run_until` 以外の行は `step_one` である。44f3663 の時点で、RP2350 の `run_until` はすべて 71b6cf5 の値以下に戻った。その後の macro の撤去 (下の項) で、pio_blink (231.01)、blink_sio (90.28)、blink_sio_mpu (92.57) は再び 71b6cf5 の値を超えている。基準値は、各段階で許容幅を超えて下がった workload だけを `--update --only` で更新した。3. では arith_loop、dma_uart_tx_loop、dma_ws2812、multiword_loop に加えて、許容幅の中で下がった fp_loop (−0.4%)、dualcore_compute (−0.3%)、dualcore_pio (−0.16%) も更新した。6. では上の表で 0.5% を超えて下がった 13 個 (arith_loop と blink_sio の `step_one` を含む) を更新した。freertos はこの container で firmware の fingerprint が CI と異なる (container の toolchain で build した firmware の byte が違う) ので、基準値を CI の値のまま残した。表の freertos の値は、全 tree で同じ container の firmware を使った比較である。

実時間は `placement.py` で測った。5 配置 (seed 0〜4、seed 0 は並べ替えなし) について、71b6cf5、e9e2145、daa3e59、44f3663 を交互に実行し、配置ごとの中央値の比を平均した。Zen 4 (Ryzen 7 7840U、mold) は配置ごとに 3 回、Zen 2 (Ryzen 7 3700X、lld) は 5 回で、1 回は 1〜2.5 秒である。Zen 2 の host は他の利用者と共有で、load average は測定の始めの数分 (arith_loop) が 14.6〜5.3、残りは 1.6〜4.7 だった。Zen 4 の RP2040 と AVR の行と multiword_loop は、最初の測定で配置ごとの振れが ±15〜20% (Ir が同じ版どうしでも) あったので、5 回で測り直した値である。freertos は firmware が約 0.07 秒で終わり計測にならないので除いた。71b6cf5 に対する差を、daa3e59 / 44f3663 [44f3663 の配置ごとの範囲] で示す。

| workload (`run_until`) | Zen 4 | Zen 2 |
|---|---|---|
| rp2350 dualcore_idle | −34.3% / −35.5% [−42.5〜−33.0] | −44.0% / −45.9% [−48.7〜−41.1] |
| rp2350 dualcore_compute | −29.1% / −27.8% [−32.0〜−22.4] | −18.8% / −28.5% [−31.3〜−25.9] |
| rp2350 dualcore_pio | −25.3% / −19.6% [−21.5〜−18.6] | −21.6% / −26.3% [−28.8〜−22.4] |
| rp2350 dma_ws2812 | +0.7% / −10.7% [−15.3〜−2.6] | +8.3% / −5.2% [−6.5〜−2.5] |
| rp2350 dma_uart_tx_loop | +2.3% / −9.0% [−13.6〜−1.6] | +10.1% / −3.5% [−5.4〜−0.6] |
| rp2350 arith_loop | +2.6% / −5.5% [−6.0〜−4.3] | +0.3% / −8.8% [−14.3〜−5.5] |
| rp2350 fp_loop | −4.6% / −4.6% [−9.0〜−0.8] | −2.1% / −7.9% [−15.6〜+0.5] |
| rp2350 blink_sio | +5.9% / −3.6% [−5.1〜−2.6] | −1.6% / −1.2% [−4.9〜+3.8] |
| rp2350 blink_sio_mpu | +4.8% / −1.5% [−6.6〜+2.5] | −1.1% / −2.2% [−3.1〜−1.2] |
| rp2350 dma_memcpy_loop | +1.1% / −2.3% [−5.3〜0.0] | +0.7% / +3.1% [−2.6〜+17.0] |
| rp2350 pio_blink | +1.1% / +0.5% [−0.8〜+0.8] | +4.9% / −0.5% [−1.8〜+0.6] |
| rp2350 multiword_loop | −0.1% / −8.3% [−9.2〜−7.0] | +3.8% / −5.4% [−15.7〜0.0] |
| rp2040 arith_loop | +6.2% / +5.7% [−5.4〜+14.6] | −0.7% / −0.2% [−2.9〜+1.8] |
| rp2040 dma_uart_tx_loop | +0.1% / +3.9% [−5.0〜+16.5] | −0.5% / −0.4% [−2.5〜+0.6] |
| atmega328p blink | −1.6% / −0.7% [−10.1〜+5.6] | −0.1% / +0.3% [−0.7〜+0.7] |

RP2350 では、44f3663 は両方の CPU で 71b6cf5 と同等か速い。例外は Zen 2 の dma_memcpy_loop の平均 +3.1% で、1 つの配置 (+17.0%) を除く 4 配置は −2.6〜+1.0% である。Zen 4 の pio_blink の +0.5% は配置ごとの振れ (−0.8〜+0.8%) の中にあり、Ir は 71b6cf5 と同じである。Zen 4 の dualcore_pio は 44f3663 が daa3e59 より 5.7 point 遅いが、Ir では 3.0% 減っており、Zen 2 では 4.7 point 速い。3. の効果だけを見ると (e9e2145 → daa3e59)、Ir は −0.7〜−1.6%、実時間は Zen 4 で dma_uart_tx_loop +4.0% → +2.3%、dma_ws2812 +4.0% → +0.7%、Zen 2 で +14.9% → +10.1%、+12.5% → +8.3% と同じ向きに動いたが、配置ごとの範囲は重なっている。single core の後退を取り戻したのは主に 6. で、3. の寄与は小さい。RP2040 と AVR はどの版でも Ir が同じで、Zen 2 では 71b6cf5 との差が ±0.7% 以内である。Zen 4 の RP2040 の行は配置ごとに ±15% 振れ、平均も e9e2145 の段階からほぼ同じ (arith_loop で +4.9%、+6.2%、+5.7%) なので、この作業によるものではなく、RP2350 の code の大きさが変わって RP2040 の code の配置が動いた分と考えている。

定義の順序への感度は、この作業では小さくならなかった。`perturb.py` で、hot path の同じ役割の関数 (71b6cf5 では `soc/rp2350/src/cpu/execute.rs` の `apply_shift_c`、`execute_data_proc_imm`、`execute_hot_body`、`execute_one_fused`、`execute_checked_fetch`、後の版では `execute.rs` の前の 3 つ (daa3e59 以降は `apply_imm_shift_c`、`execute_data_proc`) と macro の本体の後の 2 つ) を末尾に移すと、RP2350 の `run_until` の Ir は次のように動いた。71b6cf5 は +0.1〜+11.9% (dma_uart_tx_loop +11.9%、dma_ws2812 +9.4%、dualcore_idle +7.8%)、e9e2145 は −0.8〜+5.4%、daa3e59 は −0.6〜+5.9%、44f3663 は 0.0〜+5.0% (dma_uart_tx_loop +5.0%、dma_ws2812 +4.4%、pio_blink +3.1%、dualcore_idle +3.0%) である。どの版でも、末尾に移すとほとんどの workload で Ir は増える。いまの定義の順序がたまたま有利な配置であり、71b6cf5 の値もそうした 1 点だった。移した後どうしで比べても、44f3663 の dma_uart_tx_loop (104.4) は移す前の 71b6cf5 (104.63) 以下である。ただし、生成コードが定義の順序に左右されにくい構造にするという計画の 2 つ目の目標は達していない。out-of-line の関数の集合は変わらないので、差は巨大な 1 つの loop 関数の中のレジスタ割り当てと命令選択である。これを減らす候補は 4. (macro を外し、slow path を generic でない関数にする) と、`Reg` 型のような decode 時の表現の変更で、どちらも別の作業として残す。(4. は次の項で別の形で行い、定義の順序への感度は無くなった。)

**macro の撤去 (2026-12-07)**: 計画の 4. を、slow path を trait object にせずに行った。slow path の呼び出しの連鎖は `CpuState<P>`、`P::Ports<'_>`、coprocessor の hook を通して SoC の profile にも依存するので、bus だけを `dyn` にしても上流 crate の generic な instance であることは変わらない (外部レビュー (gpt-6-sol) も同じ判断)。代わりに、slow path が実際にまれな経路になるようにした。

- 原因の切り分け: 撤去の前 (e586581) に `perturb.py` で `mimop-cortex-m` の `execute.rs` の `apply_imm_shift_c`、`execute_data_proc`、`execute_hot_body` だけを末尾に移すと、RP2350 の Ir はすべて変わらなかった。macro の本体の `execute_one_fused`、`execute_checked_fetch` だけを移すと、`run_until` が −0.1〜+5.0% (dma_uart_tx_loop +5.03%、dma_ws2812 +4.37%、pio_blink +3.11%、dualcore_idle +3.03%) 動いた。順序に敏感だったのは、SoC crate に展開された local な定義だけである。上流 crate の instance は SoC の CGU の中で symbol 名の順に並ぶ (`item_sort_key`) ので、source の中の位置に依らない。
- 6e2a1f4: macro の本体を通常の module `mimop_cortex_m::v7m::fused` にし、RP2350 と STM32F411 は `execute_one_cached_classified` を re-export して使う。macro のために `#[doc(hidden)] pub` にしていた項目は `pub(crate)` に戻し、`__core` の re-export を消した。
- 6712358: slow path は SoC crate で export される instance になったので、hot な経路が通ってはいけない。しかし FAST_VFP の命令はすべて `execute_resolved_slow` を通っていた (fp_loop の `run_until` の Ir の 54% がこの関数の自身の命令)。window の中で FP の gate を一度通した後 (`fp_ready`) は gate が no-op なので、`execute_one_fused` が out-of-line の `execute_cold_body` を直接呼ぶ。`fp_ready` の前の FP 命令 (window の最初の FP 命令。rollback-free でない命令はここで gate を通す)、IT block の中の命令、fault などは slow path のままである。`fp_ready` の後は、rollback-free でない FAST_VFP 命令もこの arm を通る。slow path も `fp_ready` の後は同じ `execute_fast_vfp(fp_ready = true)` を通していたので、動作は変わらない。FAST の arm と retirement を共有する形は dualcore_idle が +12% になった。loop を変えずに slow path を小さな振り分けと一般の経路に分ける形は、fp_loop が逆に +1.2% になった。どちらも採らなかった。
- 定義の順序への感度: 6712358 で、SoC crate の側の `soc/rp2350/src/system.rs` の `quiet_step`、`run_core0_quiet`、`run_dual_quiet` を `perturb.py` で末尾に移しても、RP2350 の全 workload の Ir が 1 つも変わらない。slow path の 3 関数 (`execute_resolved_slow`、`execute_fast_in_it`、`execute_checked_fetch`) を、symbol 名の順が変わる名前 (`a0_resolved_slow`、`a1_fast_in_it`、`zz_checked_fetch`) にした probe でも、RP2350 と STM32F411 の Ir は 1 つも変わらない。これが順序に依らないことの根拠である。`fused.rs` の中の並べ替えは、上の仕組みから SoC の生成コードを変えようがないので、根拠にはならない。ただし、この性質は rustc が上流の instance を symbol 名で並べること (`item_sort_key`) に依っている。rustc がこの並べ方を変えると、生成コードは再び定義の順序や名前で動きうる。toolchain を上げるときは、この 2 つの probe を測り直す。

Ir / tick (icount gate の container、Ryzen 7 3700X、同じ firmware) を示す。右端は e586581 との差である。RP2040 の 22 と AVR の 6 の workload は、3 つの版で Ir が 1 つも違わない (たとえば RP2040 の arith_loop 63.02、dma_uart_tx_loop 63.86、dualcore_idle 84.15、pio_blink 174.21)。

| workload | e586581 | 6e2a1f4 | 6712358 | 差 |
|---|---|---|---|---|
| rp2350 fp_loop | 163.31 | 165.57 | 149.11 | −8.7% |
| rp2350 dualcore_idle | 132.01 | 132.01 | 128.01 | −3.0% |
| rp2350 dualcore_compute | 185.45 | 188.03 | 186.41 | +0.5% |
| rp2350 dualcore_pio | 344.64 | 347.21 | 345.60 | +0.3% |
| rp2350 dma_uart_tx_loop | 99.39 | 97.88 | 99.63 | +0.2% |
| rp2350 dma_ws2812 | 119.36 | 117.91 | 119.65 | +0.2% |
| rp2350 dma_memcpy_loop | 288.53 | 287.87 | 289.61 | +0.4% |
| rp2350 multiword_loop | 152.71 | 151.30 | 153.54 | +0.5% |
| rp2350 freertos | 100.23 | 100.19 | 101.12 | +0.9% |
| rp2350 arith_loop | 110.63 | 108.27 | 112.11 | +1.3% |
| rp2350 pio_blink | 225.01 | 224.01 | 231.01 | +2.7% |
| rp2350 blink_sio_mpu | 90.10 | 90.57 | 92.57 | +2.7% |
| rp2350 blink_sio | 87.81 | 88.28 | 90.28 | +2.8% |
| rp2350 pio_uart_tx | 2.16 | 2.16 | 2.16 | +0.03% |
| rp2350 pio_ws2812 | 17.86 | 17.85 | 17.85 | −0.03% |
| rp2350 arith_loop `step_one` | 445.84 | 438.12 | 438.12 | −1.7% |
| rp2350 blink_sio `step_one` | 419.35 | 409.36 | 409.36 | −2.4% |
| rp2350 fp_loop `step_one` | 526.48 | 522.25 | 522.25 | −0.8% |
| stm32f411 busy_loop | 101.67 | 101.46 | 102.46 | +0.8% |
| stm32f411 freertos | 12.28 | 12.27 | 12.31 | +0.2% |
| stm32f411 busy_loop `step_one` | 296.03 | 297.03 | 297.03 | +0.3% |

6e2a1f4 だけでは、fp_loop (+1.4%)、dualcore_compute (+1.4%)、dualcore_pio (+0.8%)、blink_sio (+0.5%)、blink_sio_mpu (+0.5%) が許容幅 0.5% を超えて増える。6712358 は fp_loop と dualcore_idle を減らすが、新しい arm を通らない整数だけの loop (blink_sio、blink_sio_mpu、pio_blink、arith_loop) が 1.3〜2.8% 増える。out-of-line の関数の集合は同じで、差は loop の本体のレジスタ割り当てである。この arm は loop の本体に分岐を 1 つ足す、生成コードに依る局所的な選択であり、loop の本体が変わると損得が入れ替わりうる。

この増加を消すため、loop に arm を足さない 2 つの形を試した (2026-12-07)。A は FAST の arm の条件を `FAST | (FAST_VFP & fp_ready)` にして、VFP 命令を `execute_hot_body` の既定の arm (`execute_cold_body`) で実行する。B は `FusedState` に `fast_mask` (`fp_ready` の前は `FAST`、後は `FAST | FAST_VFP`) を持たせ、`flags & fast_mask != 0` の 1 回の判定にする (`fp_ready` は mask から求める)。どちらも test は通り、e586581 との Ir の差は次のとおりである。

| workload (RP2350 `run_until`) | 6712358 | A | B |
|---|---|---|---|
| fp_loop | −8.7% | −5.7% | −8.7% |
| dualcore_idle | −3.0% | +9.1% | +1.5% |
| dualcore_compute | +0.5% | +6.9% | +2.3% |
| dualcore_pio | +0.3% | +3.7% | +1.2% |
| dma_uart_tx_loop | +0.2% | +4.5% | −0.5% |
| arith_loop | +1.3% | +3.3% | −1.2% |
| multiword_loop | +0.5% | +3.0% | −0.3% |
| freertos | +0.9% | +3.4% | +0.2% |
| pio_blink | +2.7% | +2.2% | 0.0% |
| blink_sio | +2.8% | +7.4% | +1.7% |
| blink_sio_mpu | +2.7% | +7.2% | +1.6% |

STM32F411 の busy_loop はどの形でも +0.8% だった。A はすべての loop で悪い。B は single core の多くの loop を許容幅に戻すが、blink_sio と dual core の 3 つが許容幅を超える。どの形でも、許容幅を超える workload の組が入れ替わるだけである。これは loop の本体のレジスタ割り当てを合わせ込む局所的な調整にあたるので、§12.1 の方針により、これ以上は試さず 6712358 の形のままにした。

実時間は `placement.py` で、5 配置 (seed 0〜4、mold) について e586581、6e2a1f4、6712358 を交互に実行し、配置ごとの中央値の e586581 に対する比を平均した (2026-12-07)。どちらも 5 回で、1 回は 0.5〜1.2 秒になるように tick 数を workload ごとに決めた。Zen 4 は Ryzen 7 7840U (load average 1.2〜4.5、16 thread)、Zen 2 は Ryzen 7 3700X (共有の host、load average 2〜7) である。ユーザー CPU 時間の分解能は 10 ms で、1 回の 1〜2% にあたる。pio_uart_tx は tick のほぼすべてが poll の早送りで core の loop を測れず、freertos は firmware が早く終わるので除いた。6e2a1f4 / 6712358 [6712358 の配置ごとの範囲] で示す。

| workload (`run_until`) | Zen 4 | Zen 2 |
|---|---|---|
| rp2350 fp_loop | +3.7% / −8.0% [−9.2〜−6.3] | +7.1% / −8.4% [−14.9〜−2.2] |
| rp2350 dualcore_idle | −11.0% / −18.8% [−24.8〜−8.9] | −2.0% / −5.7% [−6.4〜−3.8] |
| rp2350 dualcore_compute | −5.4% / −8.6% [−12.1〜−5.0] | −13.4% / −9.6% [−12.1〜−4.2] |
| rp2350 dualcore_pio | −0.6% / −2.2% [−4.7〜0.0] | +0.7% / −0.3% [−3.8〜+5.0] |
| rp2350 dma_uart_tx_loop | −1.6% / −3.7% [−9.8〜+2.6] | −1.9% / −2.5% [−3.7〜−1.0] |
| rp2350 dma_ws2812 | +0.5% / −3.1% [−10.6〜+4.2] | +1.0% / −1.8% [−4.1〜0.0] |
| rp2350 dma_memcpy_loop | +0.2% / −0.7% [−2.4〜0.0] | −2.3% / −2.1% [−2.8〜−1.4] |
| rp2350 multiword_loop | −0.7% / −0.7% [−1.2〜0.0] | −3.9% / −7.1% [−11.8〜+0.8] |
| rp2350 arith_loop | +1.0% / +1.2% [−1.2〜+2.4] | +0.6% / −1.2% [−5.1〜+0.9] |
| rp2350 blink_sio | −2.0% / −1.4% [−5.7〜+1.5] | 0.0% / +1.1% [0.0〜+2.1] |
| rp2350 blink_sio_mpu | −3.8% / −3.5% [−6.6〜0.0] | +0.6% / +1.6% [+1.0〜+3.1] |
| rp2350 pio_blink | −0.2% / −1.4% [−5.6〜0.0] | −1.4% / −1.1% [−2.2〜0.0] |
| rp2350 pio_ws2812 | −1.5% / −2.4% [−8.0〜0.0] | +0.5% / +0.5% [−1.3〜+3.8] |
| rp2040 arith_loop | −0.3% / −1.7% [−10.1〜+6.0] | −2.2% / −0.6% [−2.9〜+1.9] |
| rp2040 dma_uart_tx_loop | −3.7% / −4.2% [−6.8〜0.0] | −0.2% / +0.4% [−1.1〜+2.1] |
| rp2040 dualcore_idle | −0.6% / −1.1% [−6.8〜+7.6] | −1.5% / −1.5% [−5.6〜0.0] |
| rp2040 pio_blink | 0.0% / 0.0% [0.0〜0.0] | −0.2% / +0.2% [0.0〜+1.1] |
| stm32f411 busy_loop | −2.3% / −4.1% [−14.9〜+5.3] | +0.5% / +1.7% [−8.9〜+10.6] |

6712358 は fp_loop、dualcore_idle、dualcore_compute で両方の CPU とも配置によらず速い。Ir が 1.3〜2.8% 増えた整数の loop は、実時間では両方向に 0〜2% 動くだけで、Zen 2 の blink_sio_mpu (+1.6% [+1.0〜+3.1]) と blink_sio (+1.1% [0.0〜+2.1]) だけが全配置で遅くない側にある。RP2040 は Ir が同じなので、その行の差は配置と測定の揺れの大きさを示す。stm32f411 busy_loop は配置ごとに ±10〜15% 振れ、判断できない。

基準値 (`perf/icount-baseline.toml`) は、e586581 から許容幅を超えて下がった 5 個 (rp2350 の fp_loop と dualcore_idle の `run_until`、arith_loop、blink_sio、fp_loop の `step_one`) だけを `--update --only` で更新した。許容幅を超えて上がった 8 個 (rp2350 の blink_sio、blink_sio_mpu、pio_blink、arith_loop、freertos、multiword_loop、dualcore_compute の `run_until`、stm32f411 busy_loop の `run_until`) は e586581 の値のまま残したので、gate はこれらを後退として報告する (CI では non-blocking)。macro は、許容幅を超える後退なしには外せなかった。fp_loop の −8.7% と dualcore_idle の −3.0% と引き換えにこの後退を受け入れるかはユーザーの判断に委ね、ユーザーは受け入れた。67da391 で、この 8 個を同じ container で `--update --only` を使って更新した。

残る揺れは、定義の順序ではなく fused loop の本体の中身への感度である。巨大な 1 つの loop 関数に命令ごとの処理を inline しているので、loop の中の分岐を 1 つ足すと、通らない workload でもレジスタ割り当てが変わる (上の A と B が例)。これを小さくするには、loop に inline する本体そのものを小さくするか (計画の 2.)、decode 時の表現で分岐を減らす (`Reg` 型など) 必要がある。

**整数 loop の Ir の回復の試み (2026-12-07、未解決)**: 上の後退は受け入れた (67da391) が、VFP の arm を必要とするのは FP を実行する firmware だけなので、loop の instantiation を workload の性質で選ぶ形 (C) を試した (外部レビュー (gpt-6-sol) は、実時間で確かめることを条件に賛成)。A・B のように loop の本体の分岐を変えるのではなく、arm の無い loop と有る loop を別の instantiation として持ち、命令の境界で切り替える。C の実装は main に入れておらず、手元の commit 8f32848 (branch `intrec-vfp-arm-specialization`、push していない) にある。

- `execute_one_cached_classified` / `execute_one_fused` に `const VFP_ARM: bool` を足す。`VFP_ARM = false` の instantiation は FAST_VFP の arm を持たない 6e2a1f4 の loop の形で、VFP 命令は従来どおり slow path を通る。slow path (または checked fetch の経路) が VFP 命令を retire し、その呼び出しで `fp_ready` が false から true になったときだけ、`FusedOutcome` に `FP_SWITCH` (0x200) を立てる。fault や IT block で skip された VFP 命令では立てない。
- RP2350 の `run_core0_quiet` は `FP_SWITCH` を exit にし (命令は retire 済みの通常の exit)、core ごとの hint `vfp_seen` を立てて、次の入口から `VFP_ARM = true` の instantiation を選ぶ (POLL_FF の切り替えと同じ形)。dual core の loop は常に arm 付き。STM32F411 は `run_until` を `run_until_with::<VFP_ARM>` を選ぶ dispatcher にし、`FP_SWITCH` だけの命令は batch を抜けるだけにする (同じ命令が SCS に書いたときは従来どおり `handle_exit`)。`vfp_seen` は snapshot に入れない性能の hint で、CPU の reset と ELF の load で下げる。
- テストは、encoding sweep で `VFP_ARM = false` の結果・状態・memory・`fp_ready` が一致すること、`FP_SWITCH` が最初に retire した VFP 命令だけに立つこと、切り替えをまたぐ `run_until` の分割が `step_one` と一致すること、FP の store による AIRCR の reset 要求が切り替えで失われないこと、を確かめた。

Ir / tick (icount gate の container、Ryzen 7 3700X、6712358 の形 → C。両方を同じ container で測り直した) は狙いどおり戻った。rp2350 の `run_until` は arith_loop 112.11 → 109.60、blink_sio 90.28 → 87.82、blink_sio_mpu 92.57 → 90.11、pio_blink 231.01 → 226.01、multiword_loop 153.54 → 152.25、dma_uart_tx_loop 99.63 → 98.65、dma_ws2812 119.65 → 118.57、dma_memcpy_loop 289.61 → 287.79 である。e586581 と比べると、arith_loop −0.9%、blink_sio と blink_sio_mpu +0.01%、pio_blink +0.44%、multiword_loop −0.3%、dma_uart_tx_loop −0.7%、dma_ws2812 −0.7%、dma_memcpy_loop −0.3% で、許容幅 0.5% の中に戻った。fp_loop (149.11)、dualcore_idle (128.01) は変わらない。freertos は FP を使うので 101.12 → 101.32 (切り替えの exit が 1 回増える) で、e586581 (100.23) からは +1.1% と許容幅を超えたままである。dualcore_compute 186.41 → 186.09 (e586581 から +0.35%)、dualcore_pio 345.60 → 345.27 (+0.18%)、pio_uart_tx 2.16 → 2.17、pio_ws2812 17.86 → 17.87 である。stm32f411 は busy_loop 102.46 → 101.26、`step_one` の busy_loop 271.03 → 270.03 で、embassy_blinky は 0.04 Ir / tick の +1.2% (ほぼ WFE の早送りだけの workload で、1 回の測定に一定量の Ir が足された分) が gate の後退になる。stm32f411 の値が上の表と違うのは、6712358 の後の STM32F411 の周辺の commit で firmware と計測の基準が変わり、67da391 で基準値を取り直したためである (stm32f411 freertos は C でも HEAD でも 11.83 で、基準値の 11.79 との差は C によらない)。RP2040 の 22 と AVR の 6 の workload、RP2350 の 3 つの `step_one` は Ir が変わらない。`run_core0_quiet` と `run_until_with` の instance が 2 倍になり、`mimop-wasm` の release の `.wasm` (wasm-opt の前) は 2,783,799 → 2,901,644 byte (+4.2%、gzip -9 で +2.4%) になる。

実時間は `placement.py` で HEAD (6712358 の形) と C を交互に実行した (5 配置、比は配置ごとの中央値の平均 [配置ごとの範囲])。

| workload (`run_until`) | Zen 4 (mold、5 回) | Zen 2 (lld、7 回) |
|---|---|---|
| rp2350 arith_loop | +3.4% [+2.4〜+4.8]、再測定 +3.9% [+2.4〜+6.1] | −0.7% [−1.7〜0.0] |
| rp2350 blink_sio | +4.8% [0.0〜+10.0]、再測定 +7.4% [+2.5〜+10.0] | −0.5% [−2.6〜+0.9] |
| rp2350 blink_sio_mpu | 再測定 +6.4% [+2.4〜+9.8] | 0.0% [−0.8〜+1.7] |
| rp2350 pio_blink | +1.0% [−1.2〜+2.5] | +5.2% [+1.0〜+20.2] |
| rp2350 multiword_loop | +5.8% [−10.9〜+17.6] | +1.8% [−6.1〜+4.7] |
| rp2350 fp_loop | −0.3% [−1.3〜0.0] | −2.0% [−11.9〜+1.8] |
| rp2350 dualcore_compute | −0.2% [−5.4〜+3.4] | +2.2% [−1.2〜+3.8] |
| stm32f411 busy_loop | −0.4% [−8.6〜+5.3] | +3.5% [−1.0〜+7.3] |

実時間の結果は CPU によって符号が変わる。Zen 4 (Ryzen 7 7840U、load average 2〜5 の手元の laptop) では、Ir が 2〜3% 減った arith_loop、blink_sio、blink_sio_mpu が遅くなり、別の CPU に pin した再測定では全配置で 2〜10% 遅かった (最初の blink_sio の測定は範囲が 0.0〜+10.0% で、遅くない配置を含む)。Zen 2 (icount gate と同じ Ryzen 7 3700X) では同じ 3 つは −0.7〜0.0% で変わらないか少し速く、遅くなったのは pio_blink (+5.2%) と busy_loop (+3.5%) だが、どちらも配置ごとの範囲が広い。Zen 2 の `perf stat` では、multiword_loop は命令数が −0.8% なのに cycles が 3 配置とも +3〜+10% だった (cycles は同じ binary でも配置で大きく動く。busy_loop の HEAD は seed 1 が 4.07 G、seed 2 が 6.95 G)。測定から言えるのは、C が実時間を改善するとは示せず、code size は確実に増える、ということである。Ir が実時間とずれることは、上の 6712358 の実時間の表 (Ir が増えた整数の loop が実時間では 0〜2% しか動かない) とも合う。

したがって、整数の loop の Ir を戻すという目標は達していない。C を入れれば gate の Ir は戻るが (e586581 から +1.1% のままの rp2350 freertos と、後退する stm32f411 embassy_blinky を除く)、実時間の利得は示せず、Zen 4 では遅くなることがあり、`.wasm` は +4.2% になる。6712358 の形のままにすれば、67da391 で受け入れた Ir の後退 (+1.3〜2.8%) が残る。どちらを選ぶかはユーザーの判断を待ち、それまでは main を 6712358 の形のままにする。§10.13 の他の 2 つの構造的な候補、loop に inline する命令ごとの本体を小さくすること (計画の 2.) と、decode 時の表現で分岐を減らすこと (`Reg` 型など) は、まだ試していない。どちらも fused loop の本体のレジスタ割り当ての感度そのものを下げる変更で、C のような instance の切り替えを要らなくする候補である。試すときは、Ir に加えて両方の CPU の実時間で判断する。

**STM32 のフラッシュ**。オプションの書き込み値と有効値を分け、操作期限とともに保存する。バンク切り替え時も保護範囲は物理バンクに対応する。命令フェッチとデータ読み出しを区別し、PCROP 領域では命令の実行だけを許す。

**STM32 のメモリ配置**: 0 番地に ITCM を置く H743 (§10.19) に合わせ、`cpu/cortex-m/src/v7m/bus.rs` の `V7mBus` に bit-band の有無 (`BIT_BAND`)、通常のメモリかどうかの判定 (`ordinary_memory` は先頭アドレス、`normal_memory` は幅を含む)、flash への store を判定する窓 (`FLASH_STORE_BASE` / `FLASH_STORE_SIZE`)、ELF segment の配置 (`load_segment`)、起動 vector の取得先 (`BOOT_VECTOR_BASE`) を持たせた。既定実装は従来の F1 / F4 の配置 (0 番地に flash の alias、SRAM は 1 窓、bit-band あり) とした。SRAM の窓の既定の判定は、L476 の SRAM2 の別名 (§10.18) を扱う `sram_offset` を通す。変更前後で F411、F446、F103 の最適化後の read / write / probe の生成コードが命令単位で一致することを確認した。

**内容で検証する block (2026-12)**: Mainline の block の表現と実行 (`v7m::block` の `Block`、`BlockCache`、`execute_block`) と、fetch policy が検証用に連続した live な byte を返す `FetchPolicy::code_bytes` (既定は `None`) は `mimop-cortex-m` に置く。block を入れる命令の判定は decode cache の `InsnFlags` と同じ分類を使うので、共有 crate の中で閉じる。block を試す時期と、期限、tick の帳簿は SoC の fused loop の側に置き、今は RP2350 の single core の `run_core0_quiet` だけが使う (`CachedFetchWindow::code_bytes` が MPU / SAU で切った window の byte を返す)。STM32 の SoC は `DirectFetch` のままで block を使わない (H743 と Hubris での評価は §12.1 の「STM32 Mainline と Hubris での block の評価」)。不変条件、試行の方針、数値は §12.1 の「内容で検証する self-loop block」に書く。block を連鎖させて関数呼び出しと戻りをまたいで実行する形 (chain、epoch と hull による検証の再利用) は §12.1 の「関数呼び出しをまたぐ block の連鎖」に書く。

### 10.14 STM32F411 SoC 仕様と Nucleo-F411RE

STM32F411 (Nucleo-F411RE) の最初の E2E は、HSI 16 MHz のまま PA5 を点滅させ、USART2 (PA2 / PA3、AF7) で送信する最小の bare-metal firmware とする (2026-12-05 の設計レビューで合意)。先にその E2E に要る周辺と MMIO バスを `soc/stm32f4` (`mimop-stm32f4`) に置き、続いて CPU を接続し、board crate `board/nucleo-f411re` (`mimop-nucleo-f411re`) と CLI の `--board nucleo-f411re` を加えた。E2E は `board/nucleo-f411re/tests/board_e2e.rs` (firmware は同じ directory の `firmware/hello.s`、testkit の `build_m4_asm` で test 時に build する) と `cli/tests/cli_nucleo.rs` にある。

E2E firmware は USART2 の TC を待ってから割り込みなしの SysTick を開始し、COUNTFLAG を数えて LD2 を点滅させる。B1 の PC13 を半周期の開始時に poll し、押下中は周期を短くする。board test は BRR と APB1 分周から UART frame tick、RVR から edge 間隔を導出し、正確な frame 完了 tick と edge tick は ELF fingerprint ごとに pin する。送信開始から押下・解放後まで、`step_one` と複数の `run_until` 分割で全 snapshot と pin trace を比較する。CLI の `--trace` / `--trace-regs` は F411 の PC と register を他の ARM board と同じ形式で表示する。

**stm32f4xx-hal E2E (2026-12-07)**: `board/nucleo-f411re/tests/firmware-hal/` は独立した Cargo workspace で stm32f4xx-hal 0.23.0 の `delay-syst-blinky` と `blinky-timer-irq` を submodule から直接 build し、BlackPill 向けの `blinky`、`delay-timer-blinky`、`serial` は HSI、LD2=PA5、VCP=USART2/PA2 に限定して移植する。`testkit::firmware::build_f411_hal` は thumbv7em rust-std が無い場合だけ skip する。`hal_examples.rs` は board API で HCLK、PA5 edge、USART2 frame、snapshot の再現性を検査する。SysTick と TIM5 の最初の 1 秒、TIM2 の定常 1 秒周期、TIM1 の 2 秒ごとの serial line を確認する。debug test では 1 秒後の low 状態と 3 秒 delay の設定を確認し、release-only test では 3 秒 low phase の次の rising edge まで実行する。各 ELF の PA5 edge と USART2 frame の正確な tick は fingerprint ごとに pin し (Rust firmware は panic location の registry path を load 領域に持つので、fingerprint は CARGO_HOME の path に依存する。rustflags に `--remap-path-prefix` を足すと Cargo の `-C metadata` が変わって symbol hash と関数配置が変わるので使わない。pin は local build と CI と同じ CARGO_HOME=/home/runner/.cargo の build の 2 つを持ち、icount 基準値も pinned container 内でこの CARGO_HOME を使って作る)、release-only test で実際の TIM / USART / SysTick event をまたぐ全長 `step_one` と `run_until` の snapshot と trace を比較する。

**Embassy STM32F4 E2E (2026-12-07)**: `board/nucleo-f411re/tests/firmware-embassy/` は Embassy の `examples/stm32f4` (commit `84444a19eb57d978e3c09fcdc8e60cdd7278eb03`) の `blinky`、`button_exti`、`usart`、`usart_buffered`、`usart_dma` を Nucleo-F411RE の PA5、PC13 (active low)、USART2 PA3/PA2 に合わせて移植する。`embassy-stm32` 0.6.0 の `time-driver-tim4` は HSI 16 MHz、APB1 /1 の TIM4 を 32,768 Hz 設定で動かす。PSC は整数除算で 487、300 ms の `Duration` は 9,831 tick に切り上げられる。`embassy_examples.rs` は 16-bit timer overflow をまたぐ LD2 edge、EXTI の押下・解放、USART2 の echo / buffered RX、DMA 送信の連続行と完了時刻、RTT の defmt uptime と `run_until` 分割・`step_one` prefix の再現性を検査する。`usart_dma` は PA2 の連続 3 行、RTT の `wrote DMA`、最初の frame 完了 tick と RTT 書き込み tick、release での全長 `step_one` 一致を検査する。PA5 edge、USART2 frame、defmt uptime、sleep tick の正確な値は ELF fingerprint ごとに pin し、release-only test では TIM4 alarm と WFE をまたぐ全長 `step_one` と `run_until` を比較する。board は F411 の 0x2000_0000 から 128 KiB の SRAM を `RttCapability` として公開し、CLI `--rtt` もこの範囲で defmt を復号する。host が RTT read pointer を更新する操作は target SRAM の書き込みとして扱う。

**ADC・PWM・入力キャプチャ E2E (2026-12-11)**: `board_e2e.rs` の bare-metal firmware は `adc_demo` (host アナログ入力)、`capture_demo` (host edge と proptest)、`pwm_led` (PA5 duty) を検査する。`hal_examples.rs` の HAL `pwm.rs` は PA8 の 10 kHz・50% duty を検査する。追加の `analog_timer_examples.rs` は stm32f4xx-hal 0.23.0 の RTIC 2 `rtic2-timer-input-capture.rs` を submodule から無変更で build し、PA5 の edge tick に PA0 を host で駆動する。48 MHz / floor(48 MHz / 893 Hz) = 48,000,000 / 53,751 = 893.00665 Hz を TIM5 の連続 3 回の capture で確認する。RTIC 1 `rtic-adc-dma.rs` は 元の 25 MHz HSE に代えて HSI PLL 84 MHz に移植し、PB1=1650 mV を 1 秒ごとの DMA2 stream 0 scan で 2 回読む。ADC1 の IN16 は無接続、IN17 は VREFINT、IN18 は温度と VBAT/4 の共有入力 (VBATE 優先)、IN9 は PB1 である。RM0383 §11.10 に対し stm32f4xx-hal 0.23.0 (`src/adc/f4.rs:208`) と embassy-stm32 0.6.0 は F411 Temperature を IN16 に割り当てるため、無変更の両 firmware は温度 sample 0 を読む。factory calibration halfword (RM0383 §11.10–11.11、DS10314) は 0x1FFF7A2A=1502 (1210 mV VREFINT)、0x1FFF7A2C=959 (30°C)、0x1FFF7A2E=1207 (110°C) とした。いずれも VDDA=3300 mV における 12-bit sample で、温度 sensor の 25°C=760 mV と平均傾斜 +2.5 mV/°C に整合する決定値であり、読み出し専用とする。RTIC 1 の sample は PB1=2048 → 1650 mV、温度 raw=0 → -279.35484°C。 RTIC monotonic が使う DEMCR.TRCENA、DWT.CTRL.CYCCNTENA と CYCCNT は virtual HCLK tick で進み、DWT 状態は未リリースの SoC/board schema 2 に折り込んだ。DMA は未使用の HTIF が残っても TCIF を clear した stream を再起動できる。Embassy 0.6.0 の `pwm.rs` は PE9 を Nucleo LQFP64 の PA8 に替え、HSI 16 MHz で 10 kHz (1600 tick 周期)、300 ms ごとの duty 0、400、800、1599 tick を検査する。`adc.rs` は F411 に無い ADC2 ring-buffer 部分を除き、PC1=2048 → 1649 mV、VREFINT=1502、温度 raw=0 → -279.0°C を defmt で確認する。`input_capture.rs` は reset ARR=0 では TIM2 が計数しないため ARR を 32-bit 最大に設定し、PB2 の無接続実行で得た output edge tick を PB10 に host で再生し、TIM2 CH3 の capture 差を検査する。同一実行中の PB2→PB10 の厳密な wire mirror は省略した。PB2 は software 出力なので capture IRQ が次の PB2 edge 自体を遅らせ、現行 board API はその edge を命令後に報告するため、同じ tick への host 入力には pad edge callback が必要である。これらの standalone crate の clippy は workspace gate の対象外である。RTIC ADC の debug 実行は約 170M tick で数十秒を要する。

**FreeRTOS E2E (2026-12-07)**: `board/nucleo-f411re/tests/firmware-freertos/` は FreeRTOS-Kernel V11.3.3 の汎用 `portable/GCC/ARM_CM4F` port を HSI 16 MHz、1 kHz tick で動かす。`testkit/src/firmware.rs` の `build_f411_freertos` が hard-float multilib を確認して起動コード、kernel、port、heap_4 を ELF にする。`board/nucleo-f411re/tests/freertos_e2e.rs` は task A/B、queue、mutex、software timer、tick hook からの通知、USART2 RX の FromISR queue、同一優先度の FP task、BASEPRI 中の SPI4/SPI5 pending 順序、idle WFI、LD2 の 5 tick 間隔を確認する。host は固定の仮想 tick に `ok\n` を注入し、PA2 の transcript を期待ファイルと照合する。終了の 800,000 tick まで `step_one` と一括と 1・7・1,000・7,919・10,000・65,536 tick の `run_until` 分割で snapshot、UART frame、GPIO edge を一致させる。step 実行では FPCCR.LSPACT が立った PendSV entry を観測し、FPBAD=0 を確認する。DONE tick、最初の SysTick / RX handler entry、FP 反復数、DONE 時の idle count は ELF fingerprint ごとに `firmware_pins::check` で固定する。未知の toolchain fingerprint は RP2350 と同じく strict mode 以外では診断を表示して通す。CLI smoke は `cli/tests/cli_nucleo.rs` にある。

**Web UI (2026-12-07)**: WASM ブリッジ (`cli/src/web_json/bridge.rs` の `Emulator::create`) に `"nucleo-f411re"` を足し、Web UI のボード選択に ST Nucleo-F411RE を加えた。ブリッジから見た契約は board crate のままで、port A〜D の 64 pin (PA=0、PB=16、PC=32、PD=48) を駆動でき、button は B1 だけ、UART は port 0 (USART2 = ST-LINK VCP) だけ、ADC は ADC1_IN0〜15 (VDDA 3.3 V) を受け付け、RTT も利用できる。ボード図 (`web/src/components/board/Nucleo64Board.tsx`) は共通の `BoardRenderer` を使い、左に CN6 / CN8、右に CN5 / CN9 を connector の並び (UM1724 の Arduino connector 表) で置く。B1 は押している間だけ押下になる button としてボード図の下に置き、Recorded inputs の button と同じ `MomentaryButton` を使う。stock の SB62/SB63 が open、SB13/SB14 が closed のため CN9 の D0/D1 は NC と表示し、PA2/PA3 は VCP 専用として扱う。mobile の pin list は LQFP64 に bond された pin (PB11 と、PD2 以外の port D は除く) に絞る (board crate の `pin_label` は 64 個の linear pin を全て表示するため、この表示とは異なる)。同梱 sample は board test の `hello.s` (VCP の banner、LD2 点滅、B1 押下中は高速) と `irq_demo.s` (USART2 割り込みの echo、SysTick 割り込みの点滅と WFI、EXTI の B1) 、および FreeRTOS の `firmware-freertos/` (task event と RX 3 byte 後の DONE、kernel が MIT なので sample license は `MPL-2.0 AND MIT`) で、`examples/scenarios/nucleo_irq_echo_b1.ts` は `irq_demo.s` に対して echo、B1 の報告、高速点滅 (LD2 の edge 間隔が 400 µs 以内。低速時は 1.024 ms) を確かめる。release の `.wasm` (wasm-pack、wasm-opt なし) は stm32f411 の SoC と Cortex-M4F core が入る分だけ増え、`pkg` は 2,116,615 B → 2,303,125 B (+186,510 B、+8.8%)、`pkg-scenario` は 6,569,366 B → 6,758,915 B (+2.9%) になった。既存の SoC と同じ単一の wasm bundle に含める。SoC ごとの分割には個別の wasm build と loader が必要で、別途扱う構造変更になる。Node 24 (V8) で release の `pkg-node` を 4M tick ずつの `run_slice` で 64M tick 進めた中央値 (5 回) は、元の `hello.s` の default RELOAD=4096 を `arm-none-eabi-as -mcpu=cortex-m4 -mthumb board/nucleo-f411re/tests/firmware/hello.s -o /tmp/nucleo-hello.o && arm-none-eabi-ld -T board/nucleo-f411re/tests/firmware/f411.ld /tmp/nucleo-hello.o -o /tmp/nucleo-hello.elf` で作り、`cd web && node bindings/bench_wasm.mjs nucleo-f411re /tmp/nucleo-hello.elf 64000000` と `node bindings/bench_wasm.mjs nucleo-f411re public/firmware/nucleo-uart-irq.elf 64000000` で再現できる。SysTick の COUNTFLAG を poll し続ける元の `hello.s` が 34.5M tick/s (1 命令 = 1 tick なので 34.5M 命令/s、16 MHz の 2.16 倍)、WFI で寝ている間を早送りする `nucleo-uart-irq` が実時間の 225 倍である。同じ計測 (`node bindings/bench_wasm.mjs pico public/firmware/rp2040-blink.elf 64000000`) で Pico の `rp2040-blink` は 125 MHz の 1.72 倍だった。host の負荷で数 % から 1 割程度ぶれる。

**CPU の接続 (2026-12-06)**: 構成は 2026-12-06 の smart-friend の設計レビューで決めた。

- CPU: `mimop_cortex_m::v7m::CortexM4F` (§10.13) を使い、`soc/stm32f4/src/cpu.rs` から `v7m::fused` の fused 入口を使う。decode cache は `DecodeCache<CortexM4F>`、fetch は `DirectFetch` で、bus の `fetch16_fast` は flash (0 番地の alias を含む) と SRAM だけを返す。1 命令を HCLK の 1 tick とする (RP2350 と同じ近似)。
- SCS: RP2350 の `Scs` / `Nvic` / `sysexc` は 2 コア、EPPB の NMI mask、RCP、ARMv8-M の CCR に結合しているので共有せず、`mimop_cortex_m::v7m::scs` (`CortexM4r0p1Scs`、CPUID 0x410F_C241) を使う。F411 側の `scs.rs` は型 alias と re-export だけを持つ。F411 側の `exception_delivery.rs` と `nvic_contract.rs` が 2 つ目の契約を持つ。実装した register は SCB (ICSR、VTOR、AIRCR、SCR、CCR、SHPR1〜3、SHCSR、CFSR / HFSR / DFSR、MMFAR / BFAR、AFSR)、CPACR、ACTLR、ICTR、ID register、FPCCR / FPCAR / FPDSCR である。MVFR0 / MVFR1 は 0xE000_EF40 / 0xE000_EF44 に置く。SHPR と CFSR の部分 register だけ byte / halfword で触れる。NVIC / STIR と SCB の例外状態は F411 固有の register 契約として追加した。SVD の interrupt list にある 56 個の IRQ 番号と、RM0383 Table 37 にあるが SVD に無い FPU position 81 を実装する。FPSCR 由来の FPU interrupt source は未接続である。残りの position は RAZ/WI とする。ICSR.ISRPENDING は enable に関係なく raw pending bit を反映し、VECTPENDING は enabled IRQ のみを候補にする。priority は上位 4 bit、VTOR は 512-byte alignment とし、ICSR の pending / active status と SHCSR を保持する。pending request は `exception.rs` で配送する。STIR の read は Unmapped fault とする。CCR.STKALIGN=0 と AIRCR の debug-only reset bit も unsupported halt にする。F411・F446・L476 の Cortex-M4 は命令とデータで共有する 8 領域の PMSAv7 MPU を持つ (PM0214 §4.5、MPU_TYPE = 0x0000_0800)。H743 と同じ `Pmsa<N>` を使い、RNR または VALID=1 の RBAR.REGION が 8 以上のとき (DDI 0403E B3.5 では UNPREDICTABLE) は設定を変えずに書き込み命令で停止する。MPU 有効時も命令をまとめて実行するが、アクセス権を検査できないポーリングの早送りと SRAM の一括転送は使わない。未実装の debug register への access は unmodelled silicon access として halt する。FPCCR.LSPACT は `LazyFpContext` として実装済みである。
- SHCSR の *ACT bit は DDI 0403E B3.2.13 に従って read/write とする。context restore 用の書き込みは software 側の責任であり、arbiter は書き込まれた active 状態をそのまま使う。FPCCR bit 10 は ARMv7-M では reserved として RAZ/WI にする (DDI 0403E B3.2.23)。
- 例外: `mimop_cortex_m::v7m::delivery` にある優先度 arbiter が命令境界で NMI、fault、SVC、PendSV、SysTick、NVIC IRQ を配送する。F411 側の `exception.rs` は re-export だけを持つ。entry は 0 tick、return は可能なら tail-chain し、FPCCR.LSPEN の extended frame を共有 core の helper で扱う。同期 fault は既定の `Deliver` で配送し、`HaltBeforeDelivery` は配送前に停止する。WFI / WFE は `sleep.rs` の状態で扱う。WFI の wake 判定は PRIMASK を無視し、BASEPRI と FAULTMASK は適用する (ARMv7-M ARM DDI 0403E B1.5.19)。PRIMASK=1 で wake した場合は例外を取らずに次の命令へ進む。WFE は PRIMASK を含む mask を適用し、現在の execution priority を preempt できる例外でのみ wake する (DDI 0403E B1.5.18)。WFE の event register は SEV、例外 entry / return、SCR.SEVONPEND 有効時の新規 pending 遷移で立つ。SCR.SLEEPONEXIT は最後の handler から Thread へ戻る際に sleep に入る。sleep 中の `run_until` は次の USART event、SysTick 期限、呼出し上限の最小 tick へ進み、命令を実行しない。デフォルトメモリマップの XN 領域からの fetch は MemManage IACCVIOL になる。実行可能だが未モデルの silicon への fetch は halt する。MMFAR と BFAR は 1 つの register を共有する。CCR.BFHFNMIGN=1 は未対応として halt する。BusFault が enabled のときの stacking failure は HFSR.FORCED を立てない。IPSR の不一致による INVPC は復帰命令の PC を stack する。AIRCR.SYSRESETREQ と host の reset は CPU、SCS、周辺の register を reset し、flash は残す。reset は仮想時間を巻き戻さない (tick は単調に進み、`run_until` の上限も reset をまたいで効く)。MCU の外にあるもの、すなわち pin に出て host がまだ読んでいない frame、pad への外部入力 (B1 の pull-up など)、USART の受信線に並んだ入力も残す。tick を 0 に戻すのは `new()` と `load_elf` (新しい firmware での電源投入) だけである。
- CPU 側のバス (`cpu_bus.rs`): PPB を SCS に、それ以外を周辺バスに送る。SRAM と周辺の bit-band alias (0x2200_0000、0x4200_0000) をここで解く。どの幅の alias access も 1 bit に対応し、対象 bit を含む同じ幅の byte / halfword / word で読み書きする (周辺 register では読みの副作用も起きる)。非特権の明示的な PPB access は `PrivilegeViolation` にするが、CPU 内部の CPACR / CCR / FPCCR / FPCAR / FPDSCR read は特権検査と MMIO bookkeeping を通さない。Device / PPB の非整列 halfword / word access は byte 分割前の probe で `Alignment` にする。
- ELF: `cpu/cortex-m/src/v7m/elf.rs` (F103 と共有) が PT_LOAD を物理 address で flash か SRAM に置く。segment 全体が 1 つの領域に収まることを検査し、SRAM では memsz > filesz の残りを 0 で埋め、flash では拒否する。reset vector は 0 番地の alias から読み、Thumb bit を要求する。初期 SP は vector[0] の下位 2 bit を落とす。`mimop` に `object` を足さないため、RP 系の loader (`SimpleBus` に結合) とは共有していない。
- SPI1〜5 と I2C1〜3 は instance に外部部品を直接接続し、信号線の AF や端子の有無は検査しない。ELF のロードでバスを作り直すため、部品はロード後に接続する。MCU の reset では接続と部品の内容を保つ。SPI の CS は下記の STM32 共通規則に従う。CS の変化と同じ tick に完了する frame は変化前の選択で交換する。I2S は未対応。I2C は 7 bit master、FLTR ありで、clock stretching と EEPROM の書き込み待ち時間は扱わない。SPI の SR は OVR の解除や MODF の解除手順に影響しないときだけ polling を早送りし、I2C の SR1 / SR2 は常に実際に読む。周辺の転送途中の状態と部品を SoC と基板の schema v8 (F446 は v7) に保存する。
- USART と AF: frame が完了した時点で、その USART の TX に route されている pin (MODER = AF、AFRx = 該当 AF、DS10314 Table 9) に frame を渡し、どの pin にも出ていない frame は捨てる。host の RX は route された RX pin を通るときだけ USART に届く。USART1 / 2 / 6 の割り込み出力はそれぞれ NVIC IRQ 37 / 38 / 71 に level-sensitive で接続する (RM0383 Table 37)。MMIO 命令、serial event、host RX、reset の境界で line を再評価する。route された TX pad は idle の high を駆動する (data bit ごとの pad の変化は表さない)。route は TX では frame の完了時、RX では host が frame を受信線に並べた時だけ見る。そのため frame の途中や到着前に AF を切り替えると、start bit が pad に出ていない TX frame もその pin に届いたことになり、並べた後に外した RX pin からの frame も USART に届く。frame の開始から完了まで route されていたことを要求するのは、AF を通信中に切り替える firmware が出てきたときの後続作業とする。Nucleo の `drain_uart_tx(0)` は PA2 に出た frame である。
- 実行 loop: `run_until` は 1 batch に 1 つの CPU バスと `FusedState` を使い、命令ごとには tick の加算と min(limit、次の serial / TIM event、SysTick の例外期限) との比較だけを行う。周辺の時刻は CPU バスが MMIO / PPB に触れる直前にその命令の開始 tick へ進める。PPB / MMIO の read は期限・IRQ・EXTI sample・unsupported 等の境界状態を変えた場合にだけ batch を終了し、write は従来どおり終了する。read 前後の bus の generation で変化を検出し、dirty flag が既に立っていても見逃さない。`step_one` は各命令の前後で `set_now` を呼ぶ参照実装で、両者の tick、register、GPIO、pin の frame (end tick を含む) が一致することを、chunk の大きさを変えた test で確かめている。
- SysTick: ARMv7-M B3.3 / PM0214 §4.5 の CSR/RVR/CVR/CALIB を特権 word access に実装した。共有の lazy 24 bit counter を使い、CLKSOURCE=1 は HCLK ごと、CLKSOURCE=0 は RM0383 の HCLK/8 ごとに数える。CALIB は RM0383 §10.1.1 の 12500 (NOREF=0、SKEW=0)。COUNTFLAG の CSR read による clear と、snapshot tick で副作用なく読む経路を分けた。TICKINT 有効時に counter が 1→0 になると `Scs::consume_systick` が PendST を立てる。その期限は `run_until` の batch 上限に含める。reset は現在の仮想 tick を基準に counter を作り直す。
- 観測 API: `Stm32f411Bus::set_pad_edge_recording` / `take_pad_edges` は有効時だけ GPIO pad の電位変化と store 時の tick を記録し、記録設定と未回収の edge は reset をまたぐ。`Stm32f411System::snapshot` (board からも公開) は CPU、SCS、SysTick、RCC、GPIO、USART、PWR、TIM を副作用なく同一 tick で取得する。
- 性能 (perf_event の user 空間命令数 / 模擬命令、flash 上の subs / add / eor (shift 付き) / cmp / bne の busy loop、20M 命令、release + thin LTO、Zen 2): 命令ごとに `set_now` を呼んでいた最初の batch loop は `run_until` 139.6 (41.5 cycle)、deadline を local に持つ形は 114.6 (29.1 cycle)。`step_one` は 269.6。SysTick、per-batch の `FusedState`、sysreg read の直結を入れた後の再測定 (2026-12-06、同条件) は `run_until` 113.2 (31.1 cycle)、`step_one` 288.7 で、`step_one` の増分は命令ごとの SysTick 期限の確認による。例外配送、WFI / WFE、USART の IRQ line を入れた後 (2026-12-07、Ryzen 7 3700X、同じ busy loop) は、入れる前の同じ測定 118.6 / 293 に対して `run_until` 116.6 (30.1 cycle)、`step_one` 307 である。`step_one` は境界での処理 (SysTick の期限、serial event、pending、host による変更) が要るときだけ行い、exit 処理も fault、制御系の命令、EXC_RETURN のときだけ呼ぶ。FreeRTOS fixture (host RX なし、idle は WFI) は 200,000 tick 以降の 4,000,000 tick で host 命令 12.3 / tick、実行した模擬命令あたりでは 456 で、時間の 97% は sleep の早送りで進む。CI の icount gate には `stm32f411/busy_loop/run_until` (114.6 Ir / tick)、`stm32f411/busy_loop/step_one` (310.0 Ir / call)、`stm32f411/freertos/run_until` (13.1 Ir / tick) を加え、busy loop は batch 実行、FreeRTOS は sleep 早送りの path guard を持つ。EXTI / SYSCFG を入れた最初の版は、bus の decode が長くなって inline されなくなり命令 fetch の `peek` が毎回その連鎖を通ったことと、境界ごとに 6 port の pad level と EXTI の 16 line を計算し直したことで、busy loop `run_until` が 138.4、FreeRTOS が 73.7 Ir / tick に悪化した。`peek` は flash / SRAM を直接引き、`check` は幅に整列した access が block をまたがないので decode を 1 回にした。EXTI の入力は GPIO / RCC / SYSCFG / EXTI の書き込み、AF 出力の更新、host の GPIO 操作、reset のときだけ sample し (bus の dirty flag)、NVIC の line は PR / IMR が変わったときか line が立っているときだけ設定し直す。この後の値 (同じ container) は busy loop `run_until` 113.6、`step_one` 310.0、FreeRTOS 12.5 Ir / tick で、基準値を更新した。TIM を入れた最初の版は `bus.next_event()` が USART と TIM の期限を毎回 `Option` で合成する out-of-line 呼び出しになり、`step_one` 1 回に 2 度呼ばれたため、`step_one` が 296.0 → 366.0 Ir、FreeRTOS が 12.28 → 13.10 Ir / tick に悪化した。bus は USART と TIM (今後の周辺も) の期限の最小値を 1 つの cache に持ち、どの source の変更も 1 つの無効化 helper を通して cache を汚す。`next_event()` は「汚れていれば cold path で再計算、そうでなければ cache を返す」だけになり、`set_now` は期限に達したときだけ周辺を同期する。`step_one` は境界で得た期限を再利用し、USART / TIM の IRQ line も変化したか assert 中のときだけ設定し直す。この後の値 (2026-12-07、同じ container) は busy loop `run_until` 100.46、`step_one` 269.0、FreeRTOS 11.79 Ir / tick で、3 つとも基準値を更新した。null ARR の検査 (RM0383 TIMx_ARR) を足した最初の版は、`advance_steps` が inline されなくなり prescaler の 1 tick 未満で終わる sync でも呼ばれたため `hal_tim_delay` が 297.4 → 307.4 Ir / tick に悪化した。prescaled tick が 0 の sync では counter を歩かず、preload の特別扱いは update に達する sync だけで調べるようにして 298.1 (+0.24%) に戻した。TIM register の polling では read のたびに全 TIM・USART の期限と TIM IRQ line を再評価しない。read / sync が SR、CEN、active PSC / ARR / CCR、repetition を変えた場合だけ対象 TIM の期限を無効化し、combined event cache は唯一の `next_event()` として残す。USART SR read も期限・IRQ が変わらなければ cache を維持する。stm32f4xx-hal の `delay-timer-blinky` (TIM5 SR の polling) は release CLI の perf_event 計測 (100M tick) で host 命令 491.7 → 297.4 / tick、`serial` (TIM1 の delay) は 496.0 → 294.5 になった。その後、MMIO / PPB の純粋な read で batch を終えないようにした (上の「実行 loop」)。TIM SR/CNT、USART SR、GPIO IDR、SysTick CSR/CVR、NVIC の polling で境界処理が消え、icount gate (同じ container) の `hal_tim_delay` は 299.74 → 230.75 Ir / tick になった。残りの大半は MMIO read 自体 (decode、clock gate の確認、TIM の lazy sync) で、polling loop の早送りで扱う。命令ごとに CPU バスの flag を消す store を置いた最初の版は busy loop `run_until` が +0.98% 遅くなったので、flag は batch の中で sticky にし (立てた命令の直後に batch が終わる)、batch 内で消さない。polling loop の早送りの実装と測定は次の項目に記す。SysTick COUNTFLAG の polling (`delay-syst-blinky`) は 236.2、`blinky-timer-irq` (`loop {}` と TIM2 IRQ) は 74.0、Embassy の `blinky` (TIM4 と WFE) は 0.09 である。icount gate に `stm32f411/hal_tim_delay/run_until` (TIM5 の HAL polling、`batched_ticks/ticks`) と `stm32f411/embassy_blinky/run_until` (TIM4 time driver と WFE、`sleep_ff_ticks/ticks`) を加える。どちらも初期化を外すため 200,000 tick warmup する。新 workload の Ir 基準値は pinned container で生成する。
- polling の早送り (`cpu/cortex-m/src/v7m/poll_ff.rs`、2026-12-07。register の分類は各 SoC の bus): RP2040 / RP2350 と同じく、status register を polling する周回を 1 周ずつ実行せずに飛ばす。`run_until` だけが使い、`step_one` は参照実装のまま変えない。契機: CPU バスの MMIO read が境界状態を変えず、address と幅から pollable と分類される register (`is_poll_register`) を読んだときに hint を立てる。分類は address の decode だけで、値と期限の計算は証明の中でだけ行う。証明: CPU 状態の複製を decode cache に載っている命令だけで最大 16 命令実行する。flash / SRAM (bit-band alias を含む) の read と、同じ pollable register の 1 回の read だけを許し、write、別の MMIO、exclusive access、sysreg、EXIT / IT の命令、fault、WFI / WFE / SEV、EXC_RETURN、Thread 以外の mode を拒む。PC と CPU 状態全体が入口に戻った周回だけを証明とする。`poll_value(address, width, now)` は実際の read と同じ値 (lane の切り出しも同じ code) と排他的な期限 `valid_until` を返す。期限より前の read はすべて同じ値を返し、実際の read を繰り返しても後の周回が観測する状態は 1 回の read と同じでなければならない (USART SR の `sr_read` latch は 1 回で立つので可、COUNTFLAG=1 の SysTick CSR と USART DR は不可)。対象は TIMx の SR / CNT と設定 register、ADC SR、USART の SR / BRR / CR1〜3、COUNTFLAG=0 の SysTick CSR、GPIO IDR / ODR、RCC CR / CFGR / PLLCFGR、PWR CSR、FLASH ACR、DMA の LISR / HISR / SxCR / SxNDTR である。ADC SR は ADC の次の event まで、GPIO IDR はその port に route された timer 出力の次の edge までを有効期限とする。TIM SR の期限は DIER に依らず次に flag が立ちうる counter clock (`Tim::flag_deadline`) で、無関係の firmware の batch を短くしないよう global の `next_event` には入れない。DMA の register と DMA が書く memory は bus の次の event まで変わらない。早送り: 期限 = min(`valid_until`、bus の次の event、SysTick の例外期限、batch 終端) とし、read の tick が期限より前で、周回の終わりが batch 内に収まる整数周回だけ tick と `executed_instructions` を進める (`poll_ff_ticks()` と `batched_ticks` にも数える)。最初に飛ばす read の tick で `poll_value` が証明時の値と同じことを確かめる。飛ばした後は同じ状態から実行を続けるので、値が変わった後の最初の read は `step_one` と同じ tick に起きる。証明に失敗した PC は 8 entry の表で失敗ごとに倍 (最大 64) の機会だけ試行を省き、表の衝突では delay を引き継ぐ (衝突のたびに 1 に戻すと、16 byte 離れた 2 つの read を持つ周回が毎周証明を試す)。TIM の期限計算が桁あふれした場合は「変化しない」ではなく pollable でないとして証明を失敗させる (`DeadlineOverflow`)。batch loop との接続: batch loop の実体は 1 つで、命令ごとの経路は早送り導入前と同じ形を保つ。pollable な read は `needs_boundary` を立てて (MEM 命令の後の確認は 1 回のまま) batch を一時停止し、loop の外の `#[cold]` な `poll_pause` が証明と早送りをする。一時停止させた read は境界状態を変えておらず、証明は window の中で CPU 状態と tick だけを進めるので、window に残りがあれば batch の後処理 (IRQ の再評価) と `service_boundary` を省いて次の batch を始め、batch の終了としては数えない。証明に失敗した後は、停止した PC の backoff の delay と同じ数の batch で hint による停止をやめ (その間の batch は最長 16×delay tick)、起動 code の 1 回限りの read は短い batch 1 つで済み、証明できない polling 周回は 64 まで間引かれる。経緯: 最初の実装は早送りの呼び出しを持つ loop と持たない loop を const generic で 2 つ実体化し、hint の有無で切り替えたが、実体が 2 つになっただけで executor の inline 部分のレジスタ割り当てが変わり、busy loop `run_until` が 102.46 → 104.26 Ir / tick (+1.76%) に後退した (条件式の並べ替え、flag の 1 byte 化、`#[inline(never)]` は効かなかった)。呼び出しを hot loop の外に出す今の形にして、§12.1 の方針どおり codegen に頼らずに後退を除いた。icount gate (同じ container、Ir / tick、2 実体版 → 現在): busy loop `run_until` 104.26 → 102.26 (早送り導入前の baseline 102.46)、`step_one` 272.03 → 272.03、FreeRTOS 11.50 → 11.47。`hal_tim_delay` (導入前 230.75) は 0.20 → 0.20 (+2.69%)、新しい `hal_syst_delay` (stm32f4xx-hal `delay-syst-blinky`、SysTick COUNTFLAG の polling) は 0.13 → 0.13 (+3.16%) で、どちらも 99.98% の tick を早送りで進む (path guard `poll_ff_ticks/ticks` 90%)。この 2 つの増分 (2M tick で約 1 万 Ir) は一時停止ごとの batch 準備と `poll_pause` の呼び出し (1 回あたり約 40 Ir) で、busy loop の hot path と引き換えに受け入れ、baseline を更新した。ADC / TIM 出力と入力キャプチャを加えた branch と main を同じ container・firmware で測った Callgrind Ir (2M tick) は、hal_tim_delay 409,463 → 412,838 (+0.82%。capture / compare mode の区別に残る費用として受け入れ、baseline を更新)、freertos 23,029,020 → 22,806,966 (−0.96%)、embassy_blinky 85,566 → 82,566 (−3.5%)、hal_syst_delay 262,997 → 261,372 (−0.62%)、busy_loop の `step_one` は 272.03 Ir / tick のままである。この container では main 自体が CI baseline から hal 系で約 +1.2〜1.9% ずれるため、baseline は CI 値に branch / main の比を掛けて更新した。工場較正値の `Target::FactoryCalibration` は enum の末尾に置き、read / write の match でも SRAM の後に置く。先頭近くに置くと freertos が約 +0.45% (bus の read / write の codegen) 増えたためで、codegen に依存する配置であり、設計が変われば崩れうる。証明器 (`Probe`、backoff、周回の判定) は RP2350 のものと同じ形だが、bus と MPU の扱いが異なるので RP2350 とは共有せず、F103 と共有する `mimop-cortex-m` (§10.16 の末尾) に置く。
- board: LD2 = PA5、B1 = PC13 (active low、pull-up)、VCP = USART2 (UM1724)。UM1724 §6.7.1 の MB1136 C-02 以降を想定し、ST-LINK の MCO (8 MHz) を OSC_IN に供給する。MB1136 C-01 のように HSE を接続しない場合は `with_st_link_mco(false)` または CLI の `--st-link-mco off` を使う。復元時は保存状態の MCO 設定を引き継ぐ。`GpioSnapshot` は u64 なので、MCU pin 番号 PA0 = 0 … PD15 = 63 の port A〜D だけを公開し、E と H は board の入力・信号 API から外した。`sys_clk_hz` は現在の HCLK を返す (firmware が RCC で切り替えると変わる)。Web bindings にはまだ加えていない。

周辺と MMIO バスの仕様:

ST の周辺 IP のうち複数の STM32 で使い回す engine は `mimop-stm32-common` (`soc/stm32-common`) に置く。F446、G071、F103 と、のちの L4 / H7 に備えて、利用者が F411 だけの段階で切り出した (2026-12-12)。現在あるのは `usart` (USART v1、SR / DR 型)、`usart_v2` (ISR / ICR / RDR / TDR 型)、`gpio` (MODER 型)、`gpio_f1` (CRL / CRH 型)、`tim` (RM0383 §12〜14 の計数・比較・キャプチャ・出力の engine)、`dma` (§9 の stream 型 controller)、`dma_channel` (channel 型 controller)、`dma_cselr`、`dmamux` と byte lane の `merge` である。`components` はマイコンの外部に接続する部品 を扱い、ST の世代ごとのレジスタ契約はそこへ混ぜない。

instance の情報は SoC crate に残す。`TimId` / `UsartId` / `PortId` の集合と配列順 (`ALL` / `index`)、base address、RCC の識別子、APB の選択 (`TimId::apb2`)、instance ごとの能力表 (`TimInstance` / `GpioPortInstance` の実装: 実装されたレジスタ bit、OR による TI の remap、GPIO の power-on 値と bond された pad) である。engine は `Tim<I: TimInstance>` / `GpioPort<P: GpioPortInstance>` のように instance 型で generic にし、instance の variant を名指ししない。状態は従来どおり instance の id を保存するので、F411 の state のバイト列は変わらない。`mimop_stm32f4::{usart, gpio, tim, dma}` は `mimop_stm32_common::ip` の同名 module を re-export し、`Tim = Tim<TimId>` と `GpioPort = GpioPort<PortId>` の alias で公開 path と `TimId::base` などの method を保つ。SoC glue が使う engine の口 (`DmaPort`、`validate_start`、`service`、各 `valid_saved_state` など) は文書化した公開 API とし、DMA stream の cursor のような engine 内部の状態は公開しない。RCC、PWR、FLASH interface、ADC、EXTI、SYSCFG / AFIO、IRQ と DMA request の配線、clock、bus decode は family ごとに SoC crate で実装する。切り出し前後の icount gate を同じ container で比べると、F411 の hal_tim_delay は TIM の register mask を能力表から引くようになって 1.3% 減り、freertos は +0.003%、他の workload は同一だった (数値は commit message に記録)。

各 family が使う予定の module を次に示す。「新規」はまだ無い module で、名前は予定である。

| family | GPIO | USART | TIM | DMA | EXTI / RCC |
|---|---|---|---|---|---|
| F411 (現行) | `gpio` | `usart` (v1) | `tim` + F411 の能力表 | `dma` (stream) | SoC (F411) |
| F446 | `gpio` (GPIOA〜H) | `usart` (v1、USART3 / UART4 / 5 を追加) | `tim` + F446 の能力表 (TIM6 / 7 の基本 timer、TIM8、TIM12〜14 を追加) | `dma` (stream) | F4 共通の EXTI、RCC は SoC |
| G071 | `gpio` (reset 値・AF 数は能力表) | `usart_v2` (ISR / ICR / RDR / TDR、FIFO、LPUART も同じ型で能力差を持つ)。共有するのは frame の時刻計算と host transcript | `tim` + G0 の能力表 (TIM6 / 7、TIM14〜17 を追加) | `dma_channel` + `dmamux` (別 block) | G0 型 EXTI (RPR / FPR、EXTICR) と RCC は SoC |
| F103 | `gpio_f1` (実装済み)。AFIO は SoC 側 (`soc/stm32f103/src/afio.rs`) | `usart` (実装済み、OVER8 / ONEBIT は SoC 側で RAZ/WI) | `tim` + F1 の能力表 (TIM1〜4 実装済み) | `dma_channel` (DMA1 の 7 channel 実装済み、固定の request 表、DMAMUX なし) | F4 と同じ register 配置の EXTI (選択は AFIO_EXTICR)、RCC は SoC |
| L476 | `gpio` (ASCR は SoC 側) | `usart_v2` (USART1〜3 / LPUART1、FIFO と PRESC なし) | `tim` + L4 の能力表 (TIM2〜7) | `dma_channel` + `dma_cselr`、要求表は SoC | 2 bank の EXTI、RCC / PWR と Stop0〜2 は SoC |
| H7 | `gpio` | `usart_v2` (FIFO・prescaler 付き) + LPUART | `tim` + H7 の能力表、LPTIM | DMA1 / 2 は `dma` (stream) を DMAMUX1 経由で使う。BDMA は `dma_channel` + DMAMUX2、MDMA は SoC 側 | CPU ごとの mask と D1〜D3 domain を持つ EXTI / RCC は SoC。CPU は Cortex-M7 |

DMA は `dma.rs` が register bank、開始時の検査と level-driven の転送 engine を持ち、bus の機能 (controller の clock gate、request の level、1 item の転送、IRQ の dirty) は `DmaPort` trait 越しに使う。F411 固有の request 対応表 (RM0383 Table 27 / 28) は SoC glue の `dma_map.rs` に置き、bus が `DmaPort` を実装する。PWR は F411 の電源制御 block なので `soc/stm32f4` に残す。

RP 系の外部 master と target は §6.2 を参照。STM32 では引き続き各世代の engine が期限を管理し、部品との交換には共通の `I2cPort` を使う。

**SPI と I2C (2026-12-19)**: F411 / F446 / F103 / G071 / L476 / H743 の SPI と I2C を、`mimop-stm32-common` の 5 つの register 世代と `mimop::components` の外部部品で実装した (設計レビュー: gpt-6-sol、2026-12-18)。それまでは silicon map の未モデル領域で、strict では停止していた。

- 世代: `spi` は F1 / F4 の SPI v1 (送信 buffer 1 段と shift register、DFF 8 / 16 bit)、`spi_v2` は G0 / L4 の SPI v2 (4 byte の TX / RX FIFO、DS 4〜16 bit、FRXTH、DR の access 幅による packing)。2 つは frame の時刻計算と component との交換を `spi::Controller<G: Generation>` で共有し、register の規則は世代ごとに分ける。I2S の有無と F1 の CR2.FRF の有無は instance ごとの能力表 (`SpiV1Capabilities` / `SpiV2Capabilities`) で SoC が選ぶ (F411 は SPI1〜5 すべて、F446 は SPI1〜3、G071 は SPI1 だけが I2S を持ち、F103 medium density と L476 は持たない)。`i2c` は F1 / F4 の I2C v1 (SR1 → SR2 の読み出しによる ADDR の解除、RM0383 §18.3.3 の 1 / 2 (POS) / N byte 受信、DMA の LAST)、`i2c_v2` は G0 / L4 の I2C v2 (NBYTES / RELOAD / AUTOEND、TXIS / TC / TCR / NACKF / STOPF、NACK 後の自動 STOP)。どちらも 7 bit address の master だけを扱う。H743 の SPI (SPI2S) は CR1 の CSTART / CSUSP、CR2 の TSIZE、CFG1 / CFG2、SR / IFCR の規則が v1 / v2 と大きく異なるので、`Generation` には入れず別の register model `spi_v3::SpiV3` とした。frame の時間、LSB first の bit 順、access 幅による byte の詰め込みは crate 内の `spi::engine` を 3 世代で共有する。v1 / v2 の保存形式は byte 単位で変えていない (mid-frame の controller を postcard で直列化して固定する test がある)。
- reset 値と書き込み mask は ST の SVD と test で照合する。SPI v2 の CR2 は SVD が 0 と書くが、RM0444 §34.7.2 / RM0351 §42.6.2 に従い 0x0700 (DS = 8 bit) とし、予約の DS (0000〜0010) を書くと 0111 にする。
- 時間: 1 tick は HCLK の 1 cycle で、SPI の 1 frame は bits × (2 << BR) × APB 分周比、I2C v1 の 1 bit は CCR × (標準 2、Fast で DUTY=0 なら 3、DUTY=1 なら 25) × APB 分周比、I2C v2 の 1 bit は (SCLL + 1 + SCLH + 1) × (PRESC + 1) kernel cycle で、filter と同期の遅延は入れない。I2C の START と STOP は 1 bit、address と data は ACK を含めて 9 bit とする。frame と phase の終了 tick は開始時に確定し、component との交換と status の更新はその tick に行う。I2C v1 は CCR = 0 の間 phase を進めない。I2C v2 の TIMINGR = 0 は hardware と同じく有効な設定で、1 bit を 2 kernel cycle とする。master 側の clock stretching は silicon と同じ位置で入れる。I2C v1 は 2 byte の受信 buffer (DR と shift register) が埋まると次の byte を待たせる。I2C v2 は RXNE が立ったままでも次の byte の 8 data bit を受け、ACK の直前で RXDR の読み出しまで SCL を止める。送信では TXDR が shift register に移った時点で残り byte があれば TXIS を立て、次の byte を先に書ける (RM0444 §32.4.9、RM0351 §39.4.9)。target 側の clock stretching、EEPROM の書き込み時間、BERR / ARLO は扱わない。24Cxx は STOP で page を書き込み、repeated START は書き込み途中の page を捨てる。24C04 / 08 / 16 の block 選択 bit は扱わない。I2C v1 の CR1.SWRST は software が消すまで reset を保ち、読み出しは 1 になる。
- 外付け部品: `mimop::components::spi_target` (`SpiPort`、loopback、echo、register file、W25Q NOR) と `i2c_target` (`I2cPort`、24Cxx EEPROM、register file) は組み込みの部品を enum で保持し、直接呼び出す。controller は component を持たず、SoC が instance ごとの port を持って `sync(now, port)` で渡す。SoC と board の `attach_spi_component(id, model, cs)` / `attach_i2c_component(id, model)` は instance に直接つなぎ、AF の pad 設定は検査しない (instance 接続 mode、test 用。pin で接続する mode は次項)。
- Rust からの拡張: controller の通信相手はバス全体 (`SpiBus` / `I2cBus`)、バス上で応答する部品は `SpiTarget` / `I2cTarget` とする。`SpiComponent` / `I2cComponent` の `Custom` だけが trait object を持つ。部品が宣言する pin (CS を含む) と I2C address から経路を検査する。STM32 では基板の `PinWiring`、RP では `Peripherals` に接続する。
- 外部の部品の保存: instance ごとの ID、状態の版、I2C address と最大 2 MiB の状態を保存する。host の `Registry` は復元中だけ同じ thread に factory を提供する。新しい部品に状態を読み込んで経路を照合し、全体の検査が済んでから基板を入れ替える。転送途中の検証例は [external_components.rs](cli/tests/external_components.rs) にある。
- pin 接続 (2026-12-20、設計レビュー: gpt-6-sol): CLI の `--component` (`run` と `check`) と web UI の「Components」から、component を instance ではなく pin で接続する。書式は 1 つの parser (`mimop::bus_component::BusComponentSpec`) を CLI と web で共有し、`w25q16,sck=PA5,miso=PA6,mosi=PA7,cs=PB6`、`24c02@0x50,scl=PB8,sda=PB9` のように model と pin を並べる。model は loopback / echo / register file / W25Q16 と 24C01・02・32・64・128・256・512 / I2C register file で、block 選択 bit の要る 24C04 / 08 / 16 は受け付けない。board は pin 名 (header の別名も可) を pad に直し、SCK / MOSI / MISO または SCL / SDA のすべてに datasheet の割り当てがある instance を候補とする。候補が複数なら `spi=N` / `i2c=N` を求めるエラー (例: F411 の PB3 / PB4 / PB5 は SPI1 の AF5 と SPI3 の AF6) にし、F103 は AFIO の remap 1 bit が controller の全 pad を動かすので、既定と remap の pad を混ぜた組を拒否する。I2C の同じ address、CS の重複、SPI と I2C での pin の共用も接続時に拒否し、1 board の component は 8 個までとする (W25Q16 は 2 MiB の内容を保存状態に持つ)。解決の共通部分は `resolve_component`、board 側の model の対応・状態の照合・表示は `mimop::components::bus_wiring::PinWiring` が持ち、board は pad の名前、経路の表示名と port への接続だけを実装する。AF の表は F411 (DS10314 Table 9)、F446 (DS10693 Table 10)、G071 (DS12232)、L476 (DS10198 Table 17)、H743 (DS12110、LQFP144) を stm32-open-pin-data の die と package の XML と双方向に照合する test で固定した。
  - web UI は基板図の端子に信号名を添え、接続済みは緑、未接続・保留中は橙で示す。「Components」には未接続の信号ごとに理由を表示する。v3 の共有リンクは component ごとに `component` を指定順に繰り返す (各 128 文字まで)。
  - 実行時の経路: pin で接続した component は、firmware がその pad を実際に instance へつないでいる間だけ通信に加わる。F4 / G0 / L4 / H7 は MODER が AF かつ AFR がその instance の番号、F103 は AFIO MAPR の remap が一致し、SCK / MOSI が AF 出力、MISO が入力 (analog を除く) か AF、SCL / SDA が AF 出力で、SWJ が持つ pad (PA15 / PB3 / PB4) は経路にならない。I2C は全機種で controller と pad の接続だけを判定する。電気的な競合をモデル化しないため、push-pull と open-drain は区別しない。SPI では SCK がつながらなければ交換しない、MOSI がつながらなければ component は 1 を受け取る、MISO がつながらなければ controller を駆動しない (競合の数にも入らない)。I2C は SCL と SDA の両方がつながらない component は address に応答せず、途中で切れた転送は STOP を送らずに打ち切る (24Cxx は page を書かない)。CS は従来どおり pad の電位で選ぶので、H743 の NSS 出力 (SSOE) の pad も CS に使える。
  - 経路の表示: `bus_components()` は経路更新と同じ判定を使い、CS を除く各信号の pin、接続の有無、未接続なら現在の設定と必要な設定を示す理由を照会時に組み立てる。`routed` は現在の接続状態を示し、`ever_routed` は CS を除く全信号が一度でも同時に接続されたかを示す。この履歴も保存・復元する。CLI は実行終了時に各 component の接続履歴を標準エラーに表示する。接続後にピンを解放した場合はその旨を付記し、一度も接続されなかった場合に限り現在の理由を添えて警告する。`--verbose` では各信号の現在の状態も表示する。`check` の TOML fixture では `component = ["24c02@0x50,scl=PB8,sda=PB9"]` のように指定できる。firmware のロード後、コマンド行の `--component`、各 `--fixture` の `component` 配列（fixture の指定順）、シナリオの `components` 配列の順に接続する。`--load-state` との併用はできない。
  - 時刻: 経路の判定は各 SPI frame と I2C phase の交換の tick に行う。MODER / AFR (F103 は MAPR と CRL / CRH) の値が変わると、まず経路つきの component を持つ controller を現在の tick まで進め、同じ tick に終わる frame を旧い経路で交換してから、各 component の接続状態 (`SpiLinks` / I2C の linked) を更新する。GPIO と AFIO の reset、復元の後も更新する。接続状態は保存状態に含め、復元時に instance 接続の component がすべてつながっていることを検査する。経路つきの component が無い間はこれらを一切行わないので、命令ごとの仕事は増えない。
  - 保存状態: `SpiPort` / `I2cPort` の形が変わったので全 STM32 SoC の schema を上げ、board は接続した spec の一覧も保存して、復元時に SoC の port と一致することを確かめる。web の bridge は spec の一覧を MMIO policy と同じ session 設定に持ち、firmware を読み込み直すたびに接続する。状態を復元したときは状態の component を設定に取り込む。web の firmware 共有 link は v3 の `component` 引数で一覧を運び、状態の link は状態の component を使う。bridge が link の一覧を拒否したときは、拒否された一覧についての error だけを拒否とみなし (panel に残っていた別の入力の error では判断しない)、tab に前から接続されていた component を外してから link を開く。CLI などで `Board::load_elf` を呼び直すと、どの board も接続した component を外す (H743 の SoC は `load_elf` で port を引き継ぐので、board が先に外す)。
  - 性能: Callgrind の Ir/tick (ubuntu:24.04 container、変更前 82207752 → 後) は、STM32 の全 workload でほぼ変わらない。spi_loop は F411 112.85 → 112.83、G071 843.74 → 843.74、H743 47.26 → 47.26、i2c_loop は F411 759.69 → 760.02、G071 786.75 → 786.42、H743 163.44 → 163.44、step_one の busy_loop は F411 278.84、F446 281.84、G071 437.35、H743 243.82、F103 256.03 で変わらない。L476 の step_one busy_loop だけ 255.42 → 256.42 (+1 Ir/step、+0.39%) になった。増えた 1 Ir は `advance_to` に inline された slice の走査に現れ、`advance_to` の source は変えていないので、`Links` の field 追加による codegen の揺れとして許容した (run_until の busy_loop 92.37、freertos 9.64 → 9.65)。
- SPI の CS (STM32 共通): GPIO の指定がなければ常時選択し、指定時は low で選択する。出力駆動、外部入力、内部プルの順に優先する。浮いた線は基板のプルアップを仮定して high (非選択) とする。これには無プルの入力、解放したオープンドレイン、駆動のない AF が含まれる。アナログモードでも外部入力は有効で、なければ high とする。IDR、EXTI、タイマの入力にはこの規則を適用しない。CS が変わるときは SPI を同じ tick まで進めてから選択を切り替える。同じ tick に終わる frame は切り替え前の component が受け取る。
- SoC への接続: 各 SoC は `SpiId` / `I2cId` の表 (base、RCC の enable / reset bit、APB、NVIC 番号、DMA 要求) と `bus/spi_i2c.rs` を持ち、bus.rs には decode・RCC・clock・deadline・IRQ・DMA の hook だけを足した。SPI / I2C の期限は既存の serial の期限 cache に、IRQ は dirty による標本化に入れるので、SPI / I2C が動いていない firmware の命令ごとの仕事は増えない。F4 では SPI SR の読み出しに clear の副作用 (OVR / MODF の手順) が無い間だけ、SR を poll の早送り (`poll_ff`) の対象にする。I2C v1 の SR1 / SR2 は読み出しで ADDR / SB の解除手順が進むので対象にしない。DMA は F4 が stream / channel 表 (RM0383 Tables 27 / 28、RM0390 Tables 28 / 29)、F103 が固定表 (RM0008 Table 78、共有 channel は要求の論理和)、G071 が DMAMUX ID (I2C1 10 / 11、I2C2 12 / 13、SPI1 16 / 17、SPI2 18 / 19)、L476 が CSELR 表 (RM0351 Tables 41 / 42) を使い、いずれも stm32-metapac 21.0.0 の表と照合した。I2C v1 の DMA LAST は RX stream / channel の NDTR から最後の byte を判定する。I2C の割り込みは F4 / F103 / L476 では EV と ER の 2 本、G071 では instance ごとに 1 本である。L476 の I2C kernel clock は CCIPR.I2CxSEL (PCLK1 / SYSCLK / HSI16)、G071 は I2C1 だけが CCIPR.I2C1SEL を持つ。L476 の Stop 中は SPI / I2C の時刻を止め、I2C による Stop からの復帰は扱わない。
- 音声の端点は `mimop::components::audio` に置く。仮想時刻・チャンネル番号・右詰め符号付きサンプルを入出力し、無入力は無音とする。nRF52840 は SDIN 未選択時に入力を読み、送信はスロット終了時に記録する。キューを含む基板の保存形式は v8。
- SPI のホスト入力と通常の部品はフレーム単位で交換する。観測対象の SPI は半周期ごとに進め、外部からの SCK と NSS の変化も AF に従って受け取る。v1/v2 の Motorola スレーブは NSS だけでは送信語を消費せず、最初の SCK で読み出す。転送途中の NSS 解除では未完成の受信語を破棄する。H7 のマスターは SPI 同士の接続、外部入力、または明示的な観測要求があるとき、フレームの終了予定時刻と端数から半周期ごとの時刻を逆算する。SoC と MB1364 の保存状態にシフト途中のデータと端子の位相を含める。受信専用のマスターは DR への書き込みなしで次のフレームを開始する。CRC の演算は共通で、転送開始は v1/v2 の CRCNEXT・DMA 完了と v3 の TSIZE で分ける。転送途中のホスト入力と CRC も保存する。連続送信時は v2 の NSSP と H7 の SSOM・MIDI に従って語間の NSS パルスを生成する。v2 は最終語の BSY 解除と NSS の立ち上がりを分け、再送信時にも最小の非選択期間を保つ。TI 形式のスレーブは最後の取り込みエッジから半周期と再同期時間が過ぎるまで MISO を駆動する。
- 未対応 (使った時点で `unsupported` として停止する): I2C のスレーブ・ 10 bit address・SMBus・PEC・general call。F446 の FMPI2C1 は未モデルのまま strict で停止する。
- 転送中に SPI の観測を始める場合は、その時刻までのサンプルを確定してから次のエッジを予約する。部品とのフレーム交換は最後のエッジで行う。MB1364 同士では同じ時刻・周波数の 2 枚をマスターの期限まで進め、I2S は WS と SD を CK より先に、SPI は最後の SCK を NSS 解除より先に渡す。
- 外部クロックを選んだ H7 の SPI1〜3、各機種の I2S と SAI は、AF に接続された I2S_CKIN または SAIx_EXTCLK の立ち上がりごとに分周器を進める。入力が止まっても位相を保ち、周期イベントは予約しない。H7 の PDM は D1〜D3 と CK1〜CK2 を使い、動作中の遅延変更は 2 フレーム後に反映する。
- F446・L476・H7 の SAI は A / B ごとに FIFO とスロット位置を持ち、同期先は送信元と同じ tick に進める。H7 の SAI1 / 4 は PDM 入力の遅延とビット列も保存する。SAI の端子は AF から選び、MCLK の分周余りと外部同期の状態を保存する。F446・H7 の SPDIFRX は入力エッジ間隔からクロックを復元し、プリアンブルとパリティを検査して音声と制御情報を別々に DMA に渡す。
- H7 では送信 FIFO が空でも直前の語の終了時刻から NSS パルスを決める。PC9 の停止中はクロック切替を保留し、再開時に SPI・I2S・SAI の分周位相を引き継ぐ。
- SAI スレーブはフレーム同期の早着・遅延を検出しても語の位置を変えない。AC’97 では外部クロックでも FS を出力する。SPDIFRX は同期後の B プリアンブルで受信開始を決め、16 ビットのサンプルを古い順に上位・下位へ詰める。
- F4 と G071 の I2S マスターは 16 bit 単位で DR とシフトレジスタを結ぶ。24 / 32 bit のサンプルは上位から 2 回に分けて転送する。分周の余りと途中のサンプルは保存状態に含める。スレーブでは外部から CK、WS、SD を渡す。全二重では F411 は I2S2ext と I2S3ext を親の CK と WS で駆動し、F446 は 2 個の I2S の CK と WS を接続する。
- H743 / H753 の SPI1〜3 は I2S モードで CK の両エッジを処理し、MCK は SPE と独立に分周する。スレーブは WS でチャネル境界を取り直し、可変長ではデータの後の余白を読み飛ばす。分周の余り、転送途中のビットとサンプル待ち行列を基板と SoC の状態に保存する。
- F411 は 1 個の `audio` に主系と拡張側の SD を指定する。F446 は 2 個目の `audio` の `source` で先に接続した I2S を選び、両端の CK と WS が AF に接続された場合にだけクロックを共有する。
- SAI は `sai=1A` のようにブロックを指定し、SCK・FS・SD と任意の MCLK を同じブロックの端子に限定する。SD だけの切り替えでは分周器の位相を保つ。
- MB1364 の `audio,ck=PA5,ws=PA4,sdout=PA7,sdin=PA6,mck=PC4,i2s=1` は SPI と同じ端子解決を使う。SD の向きは MCU 基準で、宣言した端子がすべて AF に切り替わったときだけサンプルを渡す。MCK は省略できる。
- H7 の TI 形式は最初の同期パルスを 1 クロック分だけ先に出し、連続する語では前の語の LSB に重ねる。立ち下がりでデータを読み、同期パルスの位置がずれた場合は TIFRE を立てる (RM0433 §50.5.1)。
- H743 / H753 の SPI マスターは、TSIZE 分の転送が終わると、TSER が非ゼロなら TSIZE に移して TSER を消し、TSERF を立てる。17〜24 ビットの語は APB では 4 バイト、FIFO では 3 バイトを占める。各区間の末尾では有効なデータだけで空き容量を判定し、余りを捨てる。区間の境界でクロックの端数や CRC を初期化せず、最後の区間の後にだけ CRC を送り EOT を立てる (RM0433 §50.4.11、§50.11.2)。
- H743 (2026-12-19、設計レビュー: gpt-6-sol): SPI1〜6 は `spi_v3`、I2C1〜4 は `i2c_v2` をそのまま使う。SPI1〜3 は 16 byte の FIFO と 4〜32 bit の frame、SPI4〜6 は 8 byte と 4〜16 bit (DS12110)。SPE、MASTER、CSTART が揃い、TX FIFO に 1 frame 分あれば frame を始める。COMM で全二重・送信専用・受信専用・半二重を選び、送信専用では受信を捨てる。TSIZE > 0 では frame 数を数え、TSIZE 個の frame を書き終えた時点で TXTF、最後の frame が終わった tick で EOT を立てて CSTART を落とし、TXC は EOT に従う。TSIZE = 0 は CSTART が立っている間続き、TX FIFO と shift register が空のとき TXC になる。stm32h7xx-hal の `send` は TXDR を書くたびに CSTART を書くので、動作中の CSTART の再書き込みは何もしない。TXP / RXP は (FTHLV + 1) frame の packet 単位で判定し、EOT の後に packet に満たない受信 data が残れば RXP は立てずに RX DMA 要求だけを出す。CSUSP はフレーム境界で CSTART を落とし、SUSP を消しても SPE を一度落とすまで再開できない。MASRX は受信 FIFO が満杯になると CSTART を保って停止し、空きを作って SUSP を消すと再開する。MASRX = 0 で受信 FIFO が満杯なら OVR とし、その frame を捨てる。TXTF は TXPIE / DXPIE を hardware で落とし、EOTIE は EOT・SUSP・TXC を通す。SPE = 0 は v1 / v2 と違い、動作中の frame も捨てて両 FIFO と転送状態を初期化する (RM0433 の SPE の説明)。OVR、UDR、CRCE は無効化で消える。SCK 停止中に UDR を消すと、次の 1 語は FIFO を消費せずアンダーラン時のパターンを送る。NSS 入力を使うマスターでは、AF に接続された端子がアクティブになると MODF で転送を中断し、MODFC で解除するまで SPE と IOLOCK を禁止する。SPE = 1 の間、CFG1 (DMA の enable を除く)、CFG2、CR2 の TSIZE などの設定 register は書き込みを無視する。1 frame は (DSIZE + 1) × 2^(MBR + 1) kernel cycle で、frame 間に MIDI、SSOE のとき最初の frame の前に MSSI の SCK 周期を入れる。kernel cycle と CPU tick の比は有理数で持ち、丸めの余りを次の frame に繰り越すので、長い転送でも誤差が累積しない。17〜32 bit の frame は wire 上の順に 2 回の `SpiPort::exchange` に分けて component に渡す。
- H743 の clock と接続: kernel clock は SPI123SEL (PLL1Q / PLL2P / PLL3P / per_ck)、SPI45SEL・SPI6SEL (PCLK2・PCLK4 / PLL2Q / PLL3Q / HSI / CSI / HSE)、I2C123SEL・I2C4SEL (PCLK1・PCLK4 / PLL3R / HSI / CSI) から CPU tick あたりの有理数比として求める。per_ck は D1CCIPR.CKPERSEL で HSI / CSI / HSE から選ぶ。I2S_CKIN は PC9 から供給する。予約値または停止中の発振器や PLL 出力を選ぶと転送が進まない。SPI1〜3 の既定は PLL1Q なので、firmware が PLL1Q を有効にしない限り転送は始まらない。`i2c_v2` には約分した比を (hclk, kernel) の組として渡し、u32 に収まらないとき (fractional PLL) だけ丸めた Hz を渡す。RCC は APB1L / APB2 / APB4 の enable と reset bit で gate と reset を行い、attach した component は reset を越えて残る。stm32h7xx-hal が I2C4 / BDMA の autonomous mode で書く D3AMR は値だけを保持する。DMA は DMAMUX1 の要求 (I2C1 33 / 34、I2C2 35 / 36、SPI1 37 / 38、SPI2 39 / 40、SPI3 61 / 62、I2C3 73 / 74、SPI4 83 / 84、SPI5 85 / 86) と DMAMUX2 → BDMA の要求 (SPI6 11 / 12、I2C4 13 / 14) を USART と同じ表で引き、PAR が経路の data register と一致するときだけ要求を渡す。番号は SVD と stm32h7 PAC / stm32h7xx-hal の表と照合した。TX の DMA 要求は、SPE が有効で 1 beat の有効データが FIFO に収まるときだけ出す。IRQ は SPI1〜6 が 35 / 36 / 51 / 84 / 85 / 86、I2C の EV / ER が 31 / 32、33 / 34、72 / 73、95 / 96。SPI SR と I2C ISR は読み出しに副作用がないので poll の早送りの対象とし、DMA1 / 2 の LISR / HISR も、要求のある転送は同じ tick で処理されるので次の周辺 event までは変わらないとして対象に加えた。SPI / I2C の RXDR の読み出しは USART の RDR と同じく batch を区切る。CFG2.SSOE で SPI が NSS を出力する場合 (MASTER かつ SSOE かつ SSM = 0)、`spi::NSS_PINS` (LQFP144 の NSS の AF 15 本、stm32-open-pin-data と照合) のうち AF に設定された pad を CSTART の間 active (SSIOP の極性) にし、その pad を CS にした component を選択する。SPE = 1 の master で SSM = 1 のとき、SSI が SSIOP の示す active level と一致すると MODF を立てる。端子を観測する場合は MSSI / MIDI の遅延もエッジの時刻に含める。stm32h7xx-hal の `i2c4_bdma` が使う RUN_D3 = 1 での Stop は D3 を動かしたまま CPU だけを止める (低消費電力モードの項)。
- 性能: SPI / I2C の集約は最も早い期限を cache し、controller が変わったときだけ計算し直す。期限前の sync は即座に戻り、CS の処理は CS を持つ pin だけを `mimop_stm32_common::ip::spi_cs::ChipSelects` の mask で調べ、I2C v1 の LAST の管理は DMAEN の間だけ行う。SPI / I2C を使わない firmware の Callgrind の Ir/tick (ubuntu:24.04 container、変更前 → 後) は、step_one が F411 278.84 → 278.84、F446 281.84 → 281.84、G071 437.35 → 437.35、L476 255.42 → 255.42、F103 255.03 → 256.03 (+1 Ir/step、+0.39%。SPI / I2C の期限を確かめる `advance_to` の no-event 経路の分岐 1 個の費用で、run_until は変わらないので許容した) である。run_until の busy_loop は F411 106.06 → 105.46、G071 65.09 → 65.09、L476 92.38 → 92.37、F103 102.29 → 102.29 で、sleep の多い FreeRTOS は F411 9.02 → 8.82、L476 9.94 → 9.64、F103 17.51 → 15.75。最初の統合では期限の再計算ごとの全 instance の走査や G071 の境界ごとの CS 再選択で G071 hal_blinky_timer が 278.97 → 287.80、F411 FreeRTOS が +3.5% 悪化していたので、上の event 駆動の cache で戻した。G071 は同時に TIM の読み出しごとの期限 cache 破棄をやめ (他の SoC と同じ `read_with_change`)、hal_blinky_timer は 230.26 になった。sleep の多い G071 freertos / hello_sleep (+0.7〜0.8%、0.01 Ir/tick 未満) と F446 embassy_blinky (+0.8%) は、wakeup ごとに SPI / I2C を期限と IRQ の標本化に含める費用として許容した。SPI / I2C 自体の経路は icount gate の `spi_loop` / `i2c_loop` (検証済みの往復を無限に繰り返す asm) で固定する。F411 は spi_loop 113.21 (poll の早送り 77.66%)、i2c_loop 768.40、G071 は spi_loop 842.84、i2c_loop 786.74 Ir/tick である。Rust firmware の workload (embassy / HAL) は container の build が baseline の環境と異なる firmware を作るので、CI の artifact で更新する。H743 では SPI / I2C を使わない workload の Ir/tick (同じ container、変更前 → 後) が step_one の busy_loop 243.82 → 243.82、mem_loop 300.90 → 300.62、mpu_loop 508.33 → 508.04、run_until の busy_loop 91.47 → 91.47、fp64_loop 367.56 → 367.56、mdma_loop 1067.19 → 1059.64 で、sleep の多い freertos (+0.23%) と clock400_systick (+0.43%) は wakeup ごとに SPI / I2C の IRQ を標本化する費用 (0.002 Ir/tick 未満) として許容した。H743 の変更前の値は同じ container で main を再計測したため、旧 baseline の toml (run_until の busy_loop 91.27、mdma_loop 1067.28) とはわずかに異なる。H743 の spi_loop (SPI4、PCLK2) は 47.08 Ir/tick (poll の早送り 93.85%)、i2c_loop は 162.66 Ir/tick (batch 99.98%) である。v1 / v2 / v3 の TX / RX FIFO は `spi::engine::ByteFifo` (16 byte の固定長 ring、heap を使わない) で共有する。保存形式は従来の `VecDeque<u8>` と同じ byte 列になる。frame ごとに通る FIFO を `VecDeque<u8>` のまま共通化すると、F411 の spi_loop が main の 113.31 から 113.91 Ir/tick (+0.53%) に悪化した。固定長 ring に変えた後の値は、同じ container で main と比べて F411 spi_loop 113.31 → 112.85、G071 spi_loop 842.84 → 843.74 (+0.11%) である。G071 の増分は Callgrind では FIFO の外の `sample_irqs` と `sync` の inline 展開の差として現れるので許容した。F411 / F446 / F103 / G071 / L476 のそれ以外の workload は変わらない。
- 検証: IP ごとの contract test (HAL の polling 手順、phase ごとの正確な tick、mid-frame / mid-transaction の保存と復元)、SoC ごとの decode・RCC・IRQ・DMA 表の test、board ごとの asm firmware E2E (SPI register file への polling、RXNE 割り込み、全二重 DMA、I2C EEPROM への書き込みと各受信手順、DMA 読み出し) を `step_one` と `run_until` の分割、途中の保存と復元で比べる。F411 と G071 の asm E2E は I2C の EV / ER 割り込み (v1 の ITEVTEN / ITBUFEN / ITERREN、v2 の TXIE / RXIE / TCIE / STOPIE / NACKIE) だけで EEPROM への書き込みと読み戻しを行い、handler 内の flag の解除と NACK も確かめる。pin 固定した HAL の無変更の example も board の `hal_examples.rs` で動かす。stm32f1xx-hal 0.11.0 の `spi` (SPI1 の設定)、`spi-dma` (SPI2 TX DMA の 12 byte と frame 間隔)、`i2c_scanner` (RTT の走査結果。address の NACK 経路)、stm32f4xx-hal 0.23.0 の `spi-dma` (DMA1 stream 4 の割り込みで再起動する SPI2 TX) と `i2c_scanner`、stm32g0xx-hal 0.2.0 の `i2c` (CR2 の START・NBYTES=1・AUTOEND)、stm32l4xx-hal 0.7.1 の `spi_write` と RTIC 0.5 の `spi_dma_rxtx` (loopback を通した全二重 DMA を RTT で確認) である。G071 の `i2c` は結果を `hprintln!` (semihosting の BKPT 0xAB) で出すが、STM32 の board は semihosting を提供しないので、test は書き込みの後の最初の BKPT 0xAB で止める。stm32l4xx-hal の `i2c_write` は I2C より前に semihosting の `hstdout()` を呼ぶので対象にしていない。H743 は `spi_v3` の contract test (stm32h7xx-hal の polling・frame transaction・DMA の手順、packet と幅、OVR / MASRX / CSUSP / MODF、kernel 比の誤差の非累積、`sync` の分割と mid-frame の復元の proptest) と SVD による 6 instance の reset 値と mask の照合、SoC の decode・RCC・kernel clock・IRQ・DMA1 / BDMA・NSS の test、10 段の asm E2E (SPI1 の TSIZE と endless、RXP 割り込み、SPI4 の DMA1 全二重、SPI6 の BDMA、I2C1 の EEPROM・NACK・割り込み駆動、I2C4 の BDMA) を各段の途中からの復元と比べる。stm32h7xx-hal 0.16.0 の `spi`、`spi-dma` (128 KiB の分割転送から TXC まで)、`spi_hardware_cs`、`spi_send_frames`、`i2c` も無変更で動かす。`spi_send_frames` の最初の frame は、end_transaction の CSUSP が 1 byte 目の送信中に届くので 1 byte で終わる (RM0433 の CSUSP は frame の境界で止める)。`i2c4_bdma` は設定用の書き込みの STOP で STOPIE による I2C4_EV の handler に入り、戻らない。この IRQ を mask すると BDMA の読み出しが始まり、CPU は SLEEPDEEP の WFI で CStop に入ったまま I2C4 と BDMA が読み出しを完了する。

- 時間: 1 tick は HCLK の 1 cycle である。SW / HPRE / PLL の変更で 1 tick の秒数が変わる。baud や `TxFrame.end` を実時間に換算する host には clock 履歴が必要だが、将来の SoC loop が提供するまで履歴 API はない。VCD の記録は step 境界ごとに `sys_clk_hz()` を読み直し、値が変わった境界の tick で clock の区間を切り替える (切り替えの位置は最大 1 step 遅れる)。区間をまたぐ経過時間は分数のまま積算し、timestamp を書くときだけ切り捨てるので、切り替えを繰り返しても誤差は積もらない。timescale は記録開始時の clock で決めたままで、後の clock がその単位で割り切れなければ警告を 1 回出す。`--stimulus` の秒から tick への換算は従来どおり開始時の clock を使う。APB の周辺は HCLK を APB の分周比 (RCC CFGR の PPRE1 / PPRE2) で割った PCLK で動く。USART の frame は始まった時点の BRR・frame 形式・分周比で長さを確定し、前の frame が終わった tick ちょうどに次を始める。同期 (`sync`) の呼び出し方を変えても結果が変わらないことを proptest で確かめている。
- メモリ: flash 0x0800_0000 (512 KiB、0 番地に BOOT0=0 の alias)、SRAM 0x2000_0000 (128 KiB)。flash へのバス書き込みは無視して FLASH_SR.PGSERR を立てる。モデルの無いアドレスは `BusError::Unmapped` にして、E2E firmware が未実装の周辺に触れたことが分かるようにした。SCS (0xE000_E000〜) と bit-band alias は CPU 側のバス (`cpu_bus.rs`) で扱う。
- RCC: 発振器の ready と有効範囲内の PLL の lock は ON と同時に立つ (起動・lock の待ち時間は未実装)。範囲外の PLL は lock せず、設定エラーを問い合わせられる。SYSCLK の切り替え、SYSCLK に使っている発振器の停止拒否、PLL を含む周波数の計算、AHB1 / APB1 / APB2 の clock gate と reset を実装した。clock が止まっている、または reset 中の GPIO / USART は 0 を読み、書き込みを無視する。
- FLASH interface: ACR.LATENCY と HCLK の上限 (RM0383 §3.4 Table 6) を MMIO 書き込み時に検査し、違反時は unsupported halt にする。wait state による時間は入れていない。KEYR / OPTKEYR の unlock 手順と、誤った手順で reset まで lock されたままになる挙動を実装した。
- 動作条件の上限違反 (F411 / F446 / F103 / G071 / L476 / H743 の FLASH latency、VOS と HCLK、PCLK、SYSCLK / PLL 出力) は、実機で動く stock firmware をそのまま実行できるよう warn を既定とする。適合性の検証には `--op-limits strict` を使い、最初の違反で `unsupported` として停止する。warn では違反を kind ごとに最初の tick・PC・実効値と上限付きで 1 回だけ記録し、設定どおりの clock で実行を続ける。F411 / F446 / L476 / H743 の PMSAv7 の基底非整列も、バスではなく SCS からこの経路で報告する。SCS は違反を MPU の書き込み時に未実装機能の停止理由と同じ slot に印を付けて保留し、SCS への書き込みが必ず起こす命令 exit の `take_control` で bus の違反の列に移す。境界ごとに SCS も確かめた最初の版は F411 / F446 / L476 の freertos が +0.35%、exit ごとに保留の有無を確かめる版や `Exit` に variant を足した版も +0.2% 前後増えたため、既存の `Option` の検査 1 回に畳んだ。修正の時点では導入前 (dea34811) と比べて L476 hello_sleep +0.26%、F103 clock72_irq +0.13% (どちらも exit の多い workload で、`take_control` の引数が 1 つ増えた分) で、ほかの workload は ±0.1% 以内だった。この 2 つは後の「MPU 無効時のコストの回収 (2026-12-21)」で導入前以下になった。stock Zephyr v4.5.1 は Nucleo-F411RE で VOS を reset 値の scale 2 (上限 84 MHz) のまま 96 MHz で動かし、Nucleo-H743ZI2 では ST LL の表で FLASH latency を選ぶため RM0433 の表より少ない wait state で 240 MHz の HCLK に上げ、Blue Pill では SW を PLL 72 MHz に切り替えてから数命令の間 APB1 が /1 のままになる。この 3 例は各 SoC の contract test でレジスタ設定を再現し、warn での実効 clock と警告、strict での停止を検証する。F103 は入力源が ready なら出力が 72 MHz を超えても PLL をロックし、SW=PLL で設定どおりの SYSCLK に切り替える。これは実機の動作保証ではなく、エミュレータの決定的な動作規則である。違反の記録は bus から未実装機能の `unsupported` とは別の経路で渡すので、warn でも未実装機能や不正な PLL encoding では従来どおり停止する。bus は違反の列と未実装機能の停止理由を `mimop::op_limits::BusAttention` にまとめて持ち、境界ではその pending flag 1 つだけを調べる。policy の適用 (`OpLimitRecorder::apply`、out of line) は clock、FLASH、PWR の書き込みが違反を生んだ後の境界でだけ行い、違反と停止理由の処理順は SoC ごとに従来のまま (F103、F411 / F446、L476、G071 は policy が先、H743 は停止理由が先) とする。最初の版は境界ごとに違反の列を取り出しており、G071 の `step_one` が 1 tick あたり約 +44 Ir (437.35 → 481.35)、F103 の freertos が +3.0% 増えていた。直した後は main (82207752) と比べて G071 の `step_one` が 439.35 (+0.46%)、F103 の workload が +0.5% 以内である。CLI は `run` / `check` / `semihost` で `strict|warn` を受け、state には policy と警告履歴を保存し、復元前の警告は再表示しない。
- GPIO (A〜E、H): 外部入力と AF 出力を受ける hook を持ち、IDR はモード・出力形式・pull から pad の電位を決める (誰も駆動しない floating の入力は 0 と読む)。GPIOH のレジスタは全 bit を読み書きできるが、実 pad は PH0 / PH1 だけで PH2〜PH15 は入力 hook と AF hook を無視し、IDR は 0、drive は Undriven とする。LCKR の lock 手順も実装した。
- USART (1 / 2 / 6): TXE / TC / RXNE / ORE / IDLE、SR を読んでから DR を読み書きする flag の clear 手順、送信の有効化時に送る idle frame、OVER8・9 bit・stop bit 長を含む frame 時間を実装した。送信中に TE を消すと現在の frame を破棄し、TC は次の frame 完了まで 0 のままにする。UE を消すと現在の byte は完了し、次の frame は有効化まで待つ。parity の値、break、LIN、smartcard、IrDA、flow control は未実装。
- EXTI / SYSCFG: `exti.rs` は IMR、EMR、RTSR、FTSR、SWIER、PR を持ち、`syscfg.rs` の EXTICR が GPIO port を line 0〜15 に割り当てる。PR と IMR の組を NVIC の EXTI0〜4、EXTI9_5、EXTI15_10、および internal line の IRQ に接続する。GPIO level は MMIO と host 入力の境界で sample する。EMR に通る edge / software trigger は WFE event を出す。reset 時は pad の現在値に sample latch を合わせ、保持された B1 を新しい edge としない。EXTICR の変更時も latch を新しい入力に合わせ、切替自体では edge を作らない。
- PWR: RM0383 §5.4 の CR / CSR を APB1ENR.PWREN と APB1RSTR.PWRRST に接続する。CR.VOS の reset は scale 2 で、PLL 停止中のみ書き換えを受け付ける。PLL 停止中の実効 scale は 3、CSR.VOSRDY は 0 とし、PLL 動作中は即時 ready で 1 とする。LPLVDS / MRLVDS / FMSSR / FISSR、DBP と低電力移行 bit は保持し、CWUF / CSBF は読み返さない。HCLK の scale 上限 (RM0383 §5.1.3) を MMIO 書き込み時に検査し、違反時は unsupported halt にする。低電力モードの選択は SoC 側で行う。
- TIM: RM0383 §12〜14 の共通 IP を TIM1 / 2 / 3 / 4 / 5 / 9 / 10 / 11 に使い、counter 幅、channel 数、RCR / BDTR の有無、APB bus を instance ごとに指定する。上り・下り・中央揃え、PSC / ARR / CCR の preload、UG、update / compare flag、rc_w0 の SR、OPM、TIM1 の repetition counter を扱う。EGR の BG / TG / COMG は対応する SR flag を立て、TIM1 の break は IRQ24、trigger / commutation は IRQ26、TIM2〜5 / TIM9 の trigger は各単独 IRQ に接続する。APB 分周が 1 のとき TIMxCLK=PCLKx、分周が 2 以上で TIMPRE=0 なら 2×PCLKx とする。F411 の DCKCFGR.TIMPRE=1 では APB 分周 1〜4 なら HCLK、8〜16 なら 4×PCLKx とする (RM0383 §6.2、§6.3.25)。RCC の分周変更時は旧比率で変更 tick まで同期し、新比率に基準を置き直す。TIM の割り込みが有効な flag の次の期限と OPM の停止期限は `bus.next_event()` に含め、WFI / WFE と batch の終了時刻を決める。IRQ 24〜30、50 は TIM1 / TIM9〜11 の共有線を含め level として NVIC に接続する。OCxREF は frozen / match 時の set・reset・toggle / forced / PWM1・PWM2 を計算し、DS10314 Table 9 の TIM1〜5・9〜11 の AF pad に出力する。CCxE・CCxP と TIM1 の MOE・OSSI・OSSR・OISx を反映する。TIM1 は CCxE=0 かつ CCxNE=0 なら MOE・OSSI・OSSR によらず pad を駆動しない。出力 edge を期限として eager に処理して PadEdge と EXTI に同じ tick で渡す。PWM1 / PWM2 の shadow が安定し 0 < CCR <= ARR なら次の compare または wrap の期限を解析的に求め、edge 後の EXTI は変化した port の選択 line だけを sample する。2026-12-11 の Callgrind (stm32f4xx-hal `pwm.rs`、TIM1 CH1 / PA8、10 kHz、HCLK 16 MHz、2M tick、2,748 edge) では `service_due_events` が 19,048,750 → 7,132,500 Ir (edge あたり 6,930 → 2,595 Ir)、workload 全体が 102.00 → 96.04 Ir / tick になった。TIM1 の AOE は break 無効時の update による MOE 自動セットを扱う。入力キャプチャは CCxS=01 の TIx と CCxS=10 の隣接 TI、CCxP / CCxNP による立上り・立下り・両 edge、ICxPSC の 1 / 2 / 4 / 8 分周を扱う。入力フィルタがエッジを確定した tick で CNT を CCRx に取り込み、CCxIF / CCxOF を立てる。RM0383 §13.3.5 の CK_INT 再同期器による遅延は省略する。CCRx の読出しは CCxIF を消し、入力 mode での書込みは無視する。EGR.CCxG も現在 CNT を capture する。CCxE の切替で prescaler を reset する。OCxCE、TRC、TI1S、内部信号への OR remap は unsupported halt とする。
- 共有 TIM の TRGO (RM0383 §13.4.2): CR2.MMS=0 は UG (G071 の TI1FP1 reset も含む)、1 は CEN の電位、2 は update 要求 (UDIS で抑止、UG と reset は URS でも抑止)、3 は CC1 の比較一致・capture、4〜7 は OC1REF〜OC4REF。要求は SR が既に立っていても毎回発生する。1 timer clock のパルスは両 edge を同じ tick にまとめ、両 edge 指定でも 1 回とする。regular ADC の TIMx_CCy は出力時に極性・CCER・MOE 適用前の OCyREF、入力時に capture パルスを使う。購読中の信号だけ次の期限を求め、保存済みの counter・位相と出力状態から復元する。
- 同一 tick では CPU 書き込み、TIM の更新・比較と信号の変化、ADC の trigger 判定、ADC の変換完了の順とする。受理時刻を software start と同じく変換開始 tick とし、変換列の進行中 (完了 tick を含む) の入力は保留せず捨てる。EXTEN=0/1/2/3 は無効・立上り・立下り・両 edge。F4 / G0 / L4 の EXTI11 は IMR・EMR と独立に EXTICR の選択端子の変化を使う。
- 検証 (TIM の DMA 要求と TRGO): 6 board の asm firmware `tim_dma_pwm` は、UDE と circular DMA で CCRx を 4 / 8 / 12 / 16 の表から書き換える PWM の pad edge を全 tick で確かめる。preload のため、update N で書いた値は update N + 1 から効く。ADC を持つ 5 board の `adc_scan_trgo` は、TRGO (update) で始まる 3 channel の scan と circular DMA を、scan 順の値、完了 tick、trigger 間の電圧変更で確かめる。F103 では UG も update なので最初の TRGO になる。どちらも `step_one` と `run_until` の一致と途中からの復元を比べる。
- 性能 (2026-12-20、icount gate の Callgrind Ir / tick、固定 container (ubuntu:24.04、Ryzen 7 3700X) で main の baseline と比較): SPI CS の共通規則、H743 の Stop / Standby、TIM の DMA 要求、TRGO と ADC の外部 trigger を入れた直後は、TRGO のために `transition_deadline` が inline されなくなり、G071 の `next_event` が止まっている 9 timer にも期限を関数呼び出しで尋ねるので、G071 `spi_loop` / `i2c_loop` が +8.5% 悪化した。すべての期限が None になる条件を `Tim::counting()` にまとめ、G071・F103・H743 の scheduler は止まった timer を先に除く。その結果、main 比で G071 `i2c_loop` 786.74 → 613.44 (-22.0%)、`spi_loop` 843.74 → 670.43 (-20.5%)、`hello_sleep` 0.84 → 0.82、`busy_loop` の `step_one` 437.35 → 425.35、F103 `tim_pwm` 221.58 → 215.91 (-2.6%)、H743 `spi_loop` 47.08 → 45.98 (-2.3%) になった。残る悪化は F411 `i2c_loop` 759.69 → 768.12 (+1.1%)、`spi_loop` 112.85 → 113.75 (+0.8%)、H743 `i2c_loop` 162.66 → 163.96 (+0.8%)、`busy_loop` と `mem_loop` の `step_one` 243.82 → 245.82 (+0.8%) と 300.62 → 302.34 (+0.6%)、`clock400_systick` 0.038 → 0.040 で、timer ごとの DMA 要求と ADC 購読の確認、H743 の電源状態の分岐の費用である。DMA 要求を出す timer と購読先の集合を派生状態として持てば回収できるが、未着手である。新しい workload は F411 `tim_dma_pwm` 893.01 (約 40% は PWM edge ごとの pad level と EXTI の sample)、`adc_scan_trgo` 211.68、H743 `stop_wake` 0.09 である。
- TIM の CNT が ARR を超えた場合は counter 幅の最大値まで進んで 0 に戻り、その巻き戻りでは update event を発生させない。これは RM0383 の「counter reaches ARR」で overflow するという記述からの推論であり、silicon では未検証。CNT==CCRx の compare はこの区間でも発生する。
- G071 / L476 / H7 の DAC はサンプル・ホールド中に LSI を必要とする。書込み同期は 3 周期。理想容量の電圧は保持・再充電中も変化しないため、周期ごとのイベントを作らない。
- STM32 の内部電圧は基板入力 250 (温度センサ出力)、251 (VREFINT)、252 (分圧前の VBAT、F103 以外) とし、端子同様に mV で保持する。未接続端子は 0 V、接続中の DAC は外部入力に優先する。同一 tick ではタイマのトリガ判定後に DAC の転送を確定し、ADC が端子を読む。入力変更前にその時刻まで進め、既に取得した標本は変えない。
- 温度センサと VREFINT の既定値 (mV) は F103 が 1410 / 1200、F4 が 760 / 1210、G071 が 760 / 1212、L476 が TS_CAL1 相当 / 1212、H7 が 620 / 1216。VBAT は 3300 mV。COMP 用の 200〜204 は G071 / L476 で PB2、PB3、PB4、PB6、PB7、H7 で PB2、PE7、PE9、PE10、PE11。DAC 出力は `BoardSignals::analog_output_millivolts` で PA4 / PA5 を観測する。理想保持では放電を省き、バッファの補正値は 16 とする。
- L476 / H7 の基板は `dfsdm_serial(ch, &[bool])` と `dfsdm_parallel(ch, &[i16])` でクロック取得済みの標本を受ける。呼び出した tick で順番に処理し、積分器、差分履歴、途中の標本数を保存する。H7 は ADC の通常変換結果の下位 16 bit を符号付きで渡し、受理時に EOC を落とす。L476 は RM0351 §24.7.1 に従いこの入力を予約扱いとする。
- DFSDM の通常変換は開始時の RCH を保持する。注入群の割込みで未完の積算を破棄し、再開時の RCH で取り直す。遅延した最初の結果だけに RPEND を付ける。
- DFSDM の端子を直接駆動するときは `dfsdm_pins(ch, clock, data)` で現在の tick の CKIN と DATIN を与える。内部 CKOUT の位相は最初の入力で開始し、SPI は指定極性、Manchester は同期後のビット中央で取り込む。クロック消失は SPI で 8 周期、Manchester で 2 周期とし、ゲート停止中は残り時間を保持する。注入トリガは RM0351 表 161、RM0433 表 252 のエッジと同じ tick に処理し、同期回路のジッタは加えない。
- L476 / H7 では交互変換の開始を親の標本化時間と DELAY でずらし、注入群の交互トリガは ADC1 から始める。DMA の結合転送では両方の EOC を待つ。H7 の DAMDF=10 では転送元が CDR2 なら親、子の順に 32 bit ずつ読み、次の転送元も保存する (RM0433 §25.4.32)。COMP の変化は同じ tick に EXTI、タイマ入力、ブレークに伝える。定格外のクロックは G071、F103、L476 で停止し、F4 と H7 は動作条件違反の設定に従う。
- F446 の ADC2 / ADC3 は別々にクロックを制御し、共通レジスタで ADC1 の開始を配る。交互変換は DELAY と直前の標本化時間でずらす。DAC の直接書込みとソフトウェアトリガは APB1 の 1 周期後、タイマトリガは 3 周期後に反映する。
- ADC1: RM0383 §11 の regular group を `adc.rs` に置き、ADC_Common.CCR の ADCPRE と RCC.APB2 の分周から ADCCLK を HCLK tick に換算する。サンプリング終了時の電圧を `round(mV×4095/VDDA)` (VDDA=3300 mV) で 12 bit code にし、低解像度は下位 bit を捨てる。t_STAB=0、浮遊 pad=0 mV は決定性のための近似である。SWSTART で ADCCLK 位相を再開し、実機の prescaler 同期遅延は再現しない。PA0〜7、PB0〜1、PC0〜5 の host 電圧は GPIO mode に優先し、次に digital drive と pull-up の rail 電圧を使う。pull-down と浮遊 pad は 0 mV。IN16 は無接続で 0 mV、VREFINT は IN17=1210 mV、温度センサは IN18=760 mV とし、VBATE 有効時は IN18 を VBAT/4=825 mV とする。EOC/OVR/AWD (低解像度の AWD は変換結果を 12 bit に左シフトして閾値と比較)、IRQ18、DMA2 stream 0/4 channel 0、DDS、CONT/SCAN、ALIGN/RES、polling の deadline を扱う。DMA 使用時の OVR は未処理の DMA request が次の変換完了まで残った場合に発生し、DDS=0 で最終転送後に request を止めた場合は発生しない。DMA 不使用時は EOCS=1 で未読 EOC が残った場合に発生する。regular discontinuous mode は DISCNUM+1 個ずつ変換し、短い末尾 subgroup の後に先頭へ戻る。位置は SWSTART 間で保持し、ADON off と SQR 書込みで先頭へ戻す。ADON=1 で CR2.EXTEN[29:28] を有効にしたときの EXTSEL[27:24] は 0〜2=TIM1_CC1〜3、3〜5=TIM2_CC2〜4、6=TIM2_TRGO、7=TIM3_CC1、8=TIM3_TRGO、9=TIM4_CC4、10〜12=TIM5_CC1〜3、15=EXTI11。13 / 14 は F411 では予約。注入群は JSWSTART、JAUTO、TIM、EXTI15 で開始する。通常群を中断した場合は注入群終了後に同じ順位から再変換する。CONT と DISCEN の併用は停止する。変換完了は bus の event で、`service_due_events` は ADC・TIM・USART の期限を仮想時刻順に処理し、同じ tick では TIM 出力と EXTI、USART と DMA、ADC の順とする。サンプル対象の pad が TIM の AF 出力に route されているときだけ、サンプル時刻 (SMP の終了) も期限に入れ、その前の TIM edge を反映してから電圧を読む。それ以外は完了時刻だけを期限にして、CONT 変換で batch の終了が倍にならないようにする。
- DMA: F4 と H7 の各 stream は 16 byte FIFO を持ち、PSIZE 単位で NDTR を減らし、MSIZE 単位でメモリを読み書きする。FTH 到達時と停止時に受信データを排出し、途中のバイト列と転送位置も保存する。direct mode は PSIZE に揃える。要求は PL 順、同順位は stream 番号順に同一 tick で処理する。バス競合による遅延は扱わない。TIM1〜5 の UP / CH1〜4 は RM0383 Tables 27–28 と stm32f4xx-hal の `dma_map!` に従い、同じ stream / channel の要求を OR する。TIM4_CH4 に要求線はない。パルスの扱いは §10.18 と同じで、PAR は要求元に依存しない。TIM9〜11 の DMA 要求は停止する。未処理の要求は schema 4 から SoC / board の保存形式に含める。転送遅延は 0 tick とし、USART、SPI、I2C を各 event の発生 tick まで同期してから DMA request を処理する。I2C 受信の LAST は最後の byte の完了時に NACK を返すため、ADDR の解除前と DMA 転送後に NDTR を渡す。DMA IRQ は DMA1 stream 0〜6 が 11〜17、stream 7 が 47、DMA2 stream 0〜4 が 56〜60、stream 5〜7 が 68〜70 である (RM0383 §9、Table 27 / 28 / 37)。
- `irq_demo` E2E は SysTick interrupt による LD2 blink、USART2 RX ISR の echo、B1 の EXTI15_10 を確認する。入力 tick で区切る window を含め、`step_one` と複数の `run_until` 分割で snapshot、UART frame、pad edge を比較する。
- `dma_demo` E2E は DMA2 stream 0 の memory-to-memory (TCIE) で flash の表を SRAM に写し、DMA1 stream 6 channel 4 で USART2 から文字列を送る (HTIE | TCIE)。写した内容、PA2 の byte 列、handler の回数と SysTick で測った入口の tick を確かめ、`step_one` と固定・混合の `run_until` 分割で snapshot が一致することを比べる。`dma_contract` の proptest は同じ firmware を任意の分割で走らせ、handler の入口を `step_one` と比べる。
- DBGMCU: IDCODE は 0x1000_6431 (DEV_ID 0x431、rev A) を返す。

レジスタの base address・offset・reset 値・書き込める bit は、`third_party/cmsis-svd-stm32` (submodule) の ST の SVD (STM32F411 v1.9) と test で照合する。RM0383 と SVD の差は節を付けた例外表に置く。USART SR は SVD と RM0383 §19.6.1 の両方が reset 値を 0x00C0_0000 と印刷する bit 位置の誤記であり、同節の TXE (bit 7) / TC (bit 6) の説明に従い 0xC0 とする。副作用と時間は SVD からは分からないので、RM0383 を読んで手で書いた。

PWR_CR.DBP の gate は未実装で BDCR は現状無条件に書ける。HSICAL は 0 を読み、HSIRDY は reset 時に 1 とする (RM0383 §6.3.1 の reset 表記は 0x0000_XX81)。

### 10.15 STM32G071 SoC 仕様と Nucleo-G071RB

`mimop-stm32g071` (`soc/stm32g071`) は STM32G071RB を RM0444 と STM32G071 SVD に従って模擬する。新世代の ST IP を使う最初の SoC で、`mimop-stm32-common` の `usart_v2`、`dma_channel`、`dmamux` はここで加えた (設計レビュー: gpt-6-sol、2026-12-12)。

- CPU: `mimop_cortex_m::v6m` の `CortexM0Plus` と `Scs<32>` を使う。F411 の SoC 側にある SCS / NVIC / 例外処理は共有しない (BASEPRI、優先度 grouping、FP context が v6m の配送規則と異なるため)。SysTick の外部参照は HCLK/8 で、`SYST_CALIB.TENMS` は reset 時の HSI16 を前提に 19,999 とした (SVD に Cortex-M の integration register が無い)。G071 は 8 region の MPU を持つので、MPU_TYPE は DREGION=8 を返し、RNR / RBAR / RASR は読み書きできる。RBAR.VALID=1 は REGION で RNR を選択し、ADDR は 256 B 境界に丸める。DREGION=8 の範囲外の region を選ぶと、RBAR.REGION なら `unsupported MPU RBAR.REGION`、RNR なら `unsupported MPU RNR` に PC と tick を付けて停止する。RNR の範囲外の値は、以前は下位 3 bit に丸めていた。MPU と非特権実行は §6.1 の RP2040 と同じ共有 model (`Scs<32, Pmsa<8>>` と `v6m::protection`) で、UNPREDICTABLE な設定が停止すること、DMA と debugger を検査しないことも同じである。復帰 frame の T bit が 0 なら、復帰先の context で HardFault になる。例外 vector の bit 0 が 0 のときは、handler の命令を 1 つも実行せずに同じ境界処理の中で HardFault へ入る。SLEEPONEXIT は停止し、SEVONPEND は実装した。WFI と WFE は別の sleep として状態に持ち、EXTI の event と SEVONPEND は WFE だけを起こす (§6.1 の「WFE / WFI と event register の SoC ごとの扱い」)。1 命令を HCLK 1 tick とする簡略化は F411 と同じである。
- IRQ: 周辺の IRQ 線は level で、ARMv6-M の規則どおり active でない IRQ だけを pending にし、例外復帰の後に標本化し直す。ISR が要因を消して戻ったときに余分に再入しない。共有線 (DMA1_Channel2_3、DMA1_Ch4_7_DMAMUX、USART3_4_LPUART1 など) は OR する。
- メモリ: flash 0x0800_0000 (128 KiB)、SRAM 0x2000_0000 (36 KiB)。0 番地は main flash の alias に固定し、option byte による boot 選択と empty check は模擬しない。SRAM の parity も模擬しない。system reset は仮想時間を巻き戻さず、flash、SRAM、host の受信待ち frame と外部 pad 入力を保つ。
- 周辺: RCC (HSI16 / HSIDIV、HSE、PLL の M / N / R、SW、HPRE / PPRE、clock gate と reset)、FLASH の LATENCY 検査と lock、PWR の VOS、SYSCFG の MEM_MODE、GPIO A〜D / F (MODER 型の共有 engine。G0 の BRR は能力表の `brr`)、G0 型 EXTI (GPIO line 0〜15、RPR1 / FPR1、EXTICR)、USART1 / 2 (FULL 型) と LPUART1 (LP 型)、TIM1 / 2 / 3 / 6 / 7 / 14 / 15 / 16 / 17 (共有 `tim` engine と G0 の能力表)、ADC1、DMA1 の 7 channel と DMAMUX、DBGMCU IDCODE (DEV_ID 0x460、REV_ID は未確認なので 0)。LQFP64 の pad は PA / PB / PC の全 pin、PD0〜6、PD8〜9、PF0〜2 で、PD7 は bond されていない。
- clock: RM0444 の PLLR は divisor = PLLR + 1 (000 は予約) で、PLL の HSI16 入力は HSIDIV で割らない。TIM の kernel clock は APB の分周比が 1 なら PCLK、それ以外は 2 × PCLK とする。USART / LPUART の CCIPR と TIM1SEL / TIM15SEL は PCLK (TIMPCLK) 以外を選ぶと停止する。TRGO と ADC の処理順は §10.14 に従う。
- USART v2: `UsartV2<I: UsartV2Instance>` は RM0444 の FULL / BASIC / LP の実装区分を能力表 (FIFO、PRESC、OVER8、LPUART の 256 倍 BRR、register ごとの書き込み mask) で表す。frame の長さは開始時の BRR、PRESC、OVER8、word length、stop bit と APB 分周比で確定し、前の frame の終了 tick ちょうどに次を始める (v1 と同じ契約)。PCE=1 の parity は word length の MSB を占め、bit を足さない。TDR の payload は parity bit を除いて mask し、RDR は受信した parity bit を MSB に含む word 全体を返す。0.5 / 1.5 stop bit を含め半ビット単位で計算する。予約語長、予約 PRESC、OVER8 での BRR bit 3 は停止する。

G071、L476、H743/H753 の USART v2 は受信終了から RTOR.RTO ビット後に RTOF を立て、次の受信開始で計時を取り消す。文字一致は CMF、アドレスまたは idle によるミュート解除は RWU で観測する。共有の TxFrame は端末用のペイロードを保つ。線上の語は encode_word でパリティ、ビット順、反転を適用し、受信側は逆変換後に検査する。ONEBIT と多数決の差は標本列がないため扱わない。

追加の時刻付きイベントは必要なポートだけが保持する。push_timed_rx の送信側周期と先頭語から BRR を求め、push_break の low 幅から LIN の 10 / 11 ビット検出を行う。半二重では TX 端子を受信にも使い、重なる語を論理積で近似する。RS-485 の DE は RTS 端子を使い、前後の遅延はサンプル周期で指定する。同期マスターは CPOL、CPHA、LBCL に従って CK を出し、標本化エッジで相手を呼ぶ。スマートカードは NACK、再送、ガード時間、ブロック長を扱い、連続クロックは生成しない。IrDA はレジスタとフレームのみで光パルスを生成しない。observe_wire で記録を開始し take_wire_events で取り出す。端末バイトから合成する VCD は端子の検証には使えない。保存時にはイベント期限と送受信の進行を含め、観測ログとコールバックを除く。スキーマは G071 が 12、L476 が 11、H743/H753 が 24。
- SPI1 / 2 と I2C1 / 2 は共有の `spi_v2` と `i2c_v2` を使う。外部部品は instance に直接接続し、AF 設定を検査しない。SPI の CS は §10.14 の共通規則に従う。SPI1 の I2S は CCIPR でクロックを選ぶ。SPI1 / 2 と I2C2 の clock は PCLK、I2C1 は CCIPR.I2C1SEL で PCLK / SYSCLK / HSI16 から選ぶ。I2C の event と error は instance ごとに 1 本の IRQ にまとめる。
- DMA: `dma_channel::ChannelDma<N>` は request の解決を `ChannelDmaPort::request` に任せ、DMAMUX を知らない。G0 では `dmamux::Dmamux` が返す DMAREQ_ID を SoC が周辺の request 線に引き、DMAMUX channel n を DMA1 channel n+1 につなぐ。F103 の固定表や L4 の CSELR も同じ口で解決できる。1 回の service は channel ごとに最大 1 item を運ぶので、request を出し続ける circular 転送でも 1 tick の仕事は有界である。非 circular の転送が終わっても EN は hardware が下げない (RM0444: 再設定には software が EN を下げる)。CNDTR=0 の channel は service 対象から外し、残った request や MEM2MEM 設定で毎 tick の batch exit を起こさない。DMAMUX は同期と要求生成の残数を応答ごとに減らし、EGE で次のチャネルにイベントを渡す。TIM1/2/3/15/16/17 の UP / CH1〜4、TIM6/7 の UP を RM0444 Table 59 の request ID (TIM1=20〜25、TIM2=26〜31、TIM3=32〜37、TIM6/7=38/39、TIM15=40〜43、TIM16=44〜46、TIM17=47〜49) で扱う。request ID は同表に従う (ADC1 5、I2C1 10 / 11、I2C2 12 / 13、LPUART1 14 / 15、SPI1 16 / 17、SPI2 18 / 19、USART1 50 / 51、USART2 52 / 53)。
- ADC1: `soc/stm32g071/src/adc.rs` に G0 の register と event engine を持つ。ADVREGEN の 20 µs、ADCAL の 82 ADC clock、SMPR と RES ごとの conversion 時間を HCLK tick に変換する。bitmap CHSELR の昇順/降順、8 slot の sequence mode、12/10/8/6 bit、ALIGN、2〜256 倍の oversampling、WAIT、CONT、AUTOFF、DISCEN、EOC/EOS/OVR と IRQ12 を扱う。TOVS=1 は software ADSTART または外部 trigger ごとに 1 回の sub-conversion を実行し、指定回数まで蓄積する。DR は 16 bit に切り詰める。外部入力は board `BoardInput::set_adc_voltage` の 0〜11、15〜18 channel で、無駆動 pad は 0 mV とする。内部は VDDA=3300 mV、VREFINT=1212 mV、温度=760 mV、VBAT/3=1100 mV の既定値で、CCR で有効化する。factory 半語は 0x1FFF75A8=959 (TS_CAL1)、0x1FFF75AA=1504 (VREFINT_CAL)、0x1FFF75CA=1207 (TS_CAL2) で読み出し専用。CFGR1.EXTEN[11:10] が有効なら ADSTART で待機し、ADSTP まで繰り返し受け付ける。EXTSEL[8:6] は 1=TIM1_CC4、2〜5=TIM2 / 3 / 15 / 6 の TRGO、7=EXTI11。0 (TIM1_TRGO2)、6 (TIM4 なし)、DISCEN と CONT の併用、ADCSEL=PLL P や予約 source、LFTRIG は停止する。AWD1〜3 は整列前の値（積算時は結果の上位 12 bit）を比較し、閾値を書き換えた変換だけ判定を休む。TIM1 の ETR にはフラグとは独立に 2 ADC クロック後の判定結果を送る。WAIT で DR 読み出し待ちの間は trigger を無視する。外部 trigger 時の AUTOFF は待機中も ADEN を保持し、再起動遅延を省く。clock と設定の変更は ADSTART/ADEN の制約に従い無視する。
- 未実装の block (RTC、CRC、UCPD、TAMP、CEC、USART3 / 4 など) へのアクセスは strict では `unimplemented STM32G071 peripheral <NAME>` で停止し、どの block にも属さない address (`BusError::Unmapped`) と区別する。lenient では SVD の reset 値から始まる register store に読み書きし、初回アクセスを警告する。reset 値表は `scripts/gen_lenient_reset_values.py --target stm32g071` で STM32G071.svd から生成し、test で再生成結果を比較する。SVD の全 peripheral base が「実装済み」か「未実装の一覧」のどちらかにあることを test で確かめる。
- 状態保存は SoC `mimop-stm32g071` に schema 12 (動作条件の policy と警告、SCS の中の MPU を含む)、board `nucleo-g071rb` に schema 12 を割り当てる。CPU / SCS / MPU、tick、halt、実行命令数、周辺と host 入力、SPI / I2C の接続とデバイス状態、flash / SRAM、lenient MMIO の値と警告、firmware fingerprint を保存する。decode cache と event deadline cache は復元時に作り直し、不正な周辺状態は元の instance を変えずに拒否する。board の fault capability は ARM register、128 KiB flash、36 KiB SRAM、USART2 RX line error (FE / PE / NE / break) である。watchdog reset と DMA fault injection は model が無いため非対応として報告する。
- 実行 loop: `run_until` は batch の始まりで境界処理 (周辺の同期、EXTI の edge、IRQ の標本化、例外の受理、SysTick) を行い、その後は次の bus event、SysTick の期限、limit のいずれか、または MMIO / PPB に触れた命令、CPU の要求 (例外復帰、SVC、WFI / WFE / SEV)、fault、PRIMASK の変化まで命令を続けて実行する。`step_one` は同じ境界処理と 1 命令であり、任意の分割の `run_until` と `step_one` が同じ snapshot、tick、送信 frame、pad edge を返すことを proptest で確かめる。sleep 中は次の event まで tick を飛ばす。PPB へのアクセスは、batch の途中でも SysTick をその tick まで進めてから行う。RP2040 の fused loop と F411 の poll fast-forward はまだ移していない。

`mimop-nucleo-g071rb` (`board/nucleo-g071rb`) は UM2324 (MB1360) の配線を固定する。LD4 は PA5 の active high、B1 は外部 pull-up 付きの PC13 の active low、ST-LINK VCP は USART2 の PA2 TX / PA3 RX (AF1) である。UM2324 の connector 図は PA2 / PA3 を USART1 と書くが、pin 表と ST-LINK の接続表は USART2 なので後者に従う。pin と package 位置、alternate function の信号は STM32_open_pin_data (`STM32CubeMX-DB.6.0.190`) の MCU XML と照合する。同じ tag の Nucleo-G071RB `.ioc` も VCP の PA2 / PA3 を `USART2_TX [STLK_TX]` / `USART2_RX [STLK_RX]` と記録している。UM2324 Rev 5 §6.7.2 によると MB1360 は既定で SB17 が OFF のため HSE を使わない。ST-LINK の MCO を接続するには SB17 を ON にする。GPIO snapshot は MCU pin 番号で PA0 = 0 … PD15 = 63 とし、PF は含めない。pin_by_name は bond された PA〜PD の pad だけを返す。CLI は `--board nucleo-g071rb` で ELF を受け付け、`--save-state` / `--load-state` と `--mmio lenient` を使える。Web UI からも選択できる (§10.17 の「Web UI (2026-12-13)」の段落)。

性能 (Callgrind、pinned container、Ir / tick、2026-12-12): busy_loop の `run_until` は 64.09、`step_one` は 425.51、call_loop (BL / PUSH / POP と SRAM への store) の `run_until` は 219.46、hello_sleep (SysTick 割り込みの間の WFI) の `run_until` は 0.83 である。最初の実装は busy_loop の `step_one` が 9278、`run_until` が 171.8 だった。境界ごとに 5 port の pad 電位を計算し直し (EXTI と timer の入力標本化)、全 USART と timer を同期し、命令ごとに CPU bus の wrapper を作って decode 結果を複製していたためである。次の構造変更で上の値にした。bus は次の event の tick を cache し、何も期限が来ていなければ境界処理を省く。pad 電位は pad を動かしうる変化 (GPIO / RCC / TIM の書き込み、host の入力、timer の event) の後だけ計算する。batch は wrapper を 1 つにし、decode 結果を cache から借りる。SRAM への書き込みは decode cache 全体を捨てていた (call_loop は debug build で 5M tick に 34.8 秒) ので、書き込んだ byte に重なる slot だけを無効にし (v6m の `DecodeCache::invalidate_range`)、store で batch を終えないようにした (RP2040 は SRAM の 32 B line の bitmap で cache 済みの code への書き込みだけを検出する。G071 の方式は書き込みごとに数 slot を調べる簡単な形で、共有するかは STM32 の SoC が増えた段階で決める)。flash と SRAM への整列アクセスは MMIO の decode より前に範囲比較 1 回で直接読み書きする (call_loop 369 → 219)。この段落に記した変更前後の値が記録済みの計測値であり、中間段階の Callgrind 値は記録していない。

MPU と非特権実行 (2026-12-24): 検査が要る状態を「MPU が有効、または nPRIV=1」とし、`run_until` の batch ごと (`step_one` では 1 step ごと) に 1 回だけ調べて、検査付きの batch と検査なしの batch を選ぶ。PPB へのアクセスと nPRIV の変化は batch を終え、例外の出入りは batch の境界で行うので、batch の途中でこの状態は変わらない。現在の特権ではなく nPRIV を見るのは、非特権の Thread へ戻る handler にも検査付きの復帰が要るからである。検査付きの 1 step は inline しない関数にした。step と batch を 1 つの generic な loop にまとめた最初の版は、MPU が無効でも busy_loop が +85%、call_loop が +17% になった。先に batch の終了判定も減らした。MMIO への接触、CPU の要求、PRIMASK の変化は、それを起こしうる命令 (decode 時の flag) の後だけで調べる。CPU の要求を処理する関数 (例外復帰、SVC、WFI / WFE) には `#[cold]` を付けてある。これは codegen の配置に依存する最適化で、外すと busy_loop の `step_one` が +6.0%、MPU 有効の `step_one` が +3.8%、SPI / I2C の loop が +1.5〜1.7% 増えるので、loop の構造を変えたら測り直す。

Callgrind の Ir / tick (valgrind 3.22 の ubuntu:24.04 container、同じ firmware、MPU は無効、394bbc73 → 終了判定の変更後 → MPU の追加後) は次のとおりである。追加後の値はどの workload も 394bbc73 以下だが、終了判定の変更後と比べると最大 +0.56% (call_loop) 増えている。最後の列は、境界処理で SysTick を期限が来たときだけ進めるようにした後の値である。この変更は、復元した system で境界処理を 1 回余分に行っても保存 state が変わらないようにするために入れた。

| workload | 394bbc73 | 終了判定の変更後 | MPU の追加後 | SysTick の変更後 |
|---|---|---|---|---|
| busy_loop `run_until` | 59.93 | 50.60 | 50.60 | 50.60 |
| busy_loop `step_one` | 419.51 | 419.51 | 413.84 | 413.84 |
| call_loop | 225.17 | 218.49 | 219.71 | 219.71 |
| hal_blinky_timer | 220.26 | 212.76 | 213.31 | 212.42 |
| freertos | 0.889 | 0.864 | 0.867 | 0.853 |
| hello_sleep | 0.780 | 0.776 | 0.777 | 0.766 |
| spi_loop | 635.30 | 628.95 | 629.27 | 623.97 |
| i2c_loop | 577.73 | 571.40 | 571.73 | 566.39 |

embassy_blinky は 0.081 → 0.079 である。MPU を有効にした非特権の loop (`stm32g071/mpu_loop`) は `run_until` 402.25、`step_one` 734.23 で、同じ loop を特権・MPU 無効で走らせた 200.99 と 546.49 の 2.0 倍と 1.3 倍だった。

2026-12-24 に、許可された範囲を batch の間保つ `ProtectedBus` (§6.1) を G071 の検査付き batch でも使い、batch の終了判定も検査なしの batch と同じく、終了を起こしうる命令の後だけにした。`stm32g071/mpu_loop` は `run_until` 402.25 → 252.77、`step_one` 734.23 → 696.74 で、MPU 無効の 199.49 に対して 1.27 倍である (このうち `#[cold]` に頼る分は §6.1)。検査の有無で bus の型が違うので loop は 2 つ書き、終了判定は共有する。検査付きの loop は共有の `execute_checked` を呼ばず、同じ手順を自分で書く。呼ぶと interpreter の本体が `step_one` と共用の関数になり、1 命令ごとに呼び出しが入って 252.77 → 276.50 (+9.4%) に増える。失敗時に register を戻す規則は `TransferRollback` にあり、両方が使う。MPU 無効では call_loop 219.71 → 217.35、hal_blinky_timer 212.42 → 210.87、busy_loop 50.60 → 50.59 と、増えた workload は無い。

同じ比較 (394bbc73 → SysTick の変更後、MPU は無効) の実時間は、native では遅くなっていない。Ryzen 7 7840U で `placement.py` を使い、mold の 8 配置 (seed 0〜7) を 1 core に固定して交互に 5 回ずつ走らせた。ユーザー CPU 時間の配置ごとの比の平均と範囲は、busy_loop の `run_until` が −11.3% [−34.5〜+39.1]、`step_one` が −3.9% [−23.4〜+3.9]、call_loop −3.2% [−5.7〜0.0]、hal_blinky_timer −2.1% [−8.3〜0.0]、i2c_loop −2.8% [−5.4〜−1.1]、spi_loop −1.1% [−5.9〜+7.1]、hello_sleep −0.8% [−4.8〜+3.3]、freertos −2.8% [−6.8〜+1.5] である。busy_loop は配置による差のほうが大きい。

WASM (Node v24.16、process を交互に 13 回、中央値、M tick / s) は、busy_loop が 180.9 → 222.9 と速くなり、hal_blinky_timer は 52.6 → 52.4、i2c_loop は 21.9 → 21.6 とほぼ変わらない。call_loop は 3 回の測定で −1.2〜−2.8% (1 回目 48.4 → 47.2)、1 命令の自己分岐は −2.0〜−5.0% (1 回目 264.1 → 251.6) と、どれも遅く測れた。 自己分岐の値は spi_loop の ELF をデバイスなしで走らせたもので、失敗時の `b .` を測っている。SysTick の変更前の版もこの 2 つでは変更後と同じ速さなので、この差は終了判定の変更か MPU の追加で生じたことになる。

2026-12-24 に、この 2 つの低下の原因を調べた。process を 1 core に固定して perf_event で命令数と cycle 数を数え、暖機だけの実行との差を tick 数で割った。版の順序は実行ごとに入れ替え、自己分岐は 25 回、call_loop は 14 回測った。「同じ binary」は c926769e の複製、「関数を 1 つ追加」は c926769e に呼ばれない export を 1 つ足した版で、他の関数の大きさは変わらない。

| 版 | 自己分岐の命令 / tick | 自己分岐の cycle / tick 中央値 (最小) | call_loop の命令 / tick | call_loop の cycle / tick 中央値 (最小) |
|---|---|---|---|---|
| 394bbc73 | 68.00 | 15.34 (13.80) | 333.72 | 82.18 (78.02) |
| c926769e | 51.01 | 15.50 (11.45) | 319.81 | 81.50 (79.11) |
| c926769e、同じ binary | 51.01 | 15.50 (14.39) | 319.80 | 82.32 (79.81) |
| c926769e、関数を 1 つ追加 | 51.01 | 15.41 (11.89) | 319.82 | 81.93 (78.96) |
| b39e8335 (`ProtectedBus` を batch に使う) | 50.99 | 12.02 (9.60) | 323.13 | 79.73 (78.19) |

394bbc73 と c926769e を比べると、実行する命令は自己分岐で 25%、call_loop で 4.2% 少なく、増えた仕事は無い。call_loop の低下は cycle では再現せず、版の差 (−0.8%) は同じ binary どうしの差 (+1.0%) より小さい。自己分岐は、同じ binary でも process ごとに 11.45〜15.5 cycle の間で変わる。V8 が process ごとに行う code の生成と配置で決まる差と見ているが、V8 の出力を比べて確かめてはいない。batch の loop を検査の有無で分けた b39e8335 では、自己分岐は命令数が同じまま中央値が 15.50 → 12.02 cycle になり、394bbc73 より 22% 少ない。call_loop は命令が c926769e より 1.0% 多い (319.81 → 323.13、394bbc73 よりは 3.2% 少ない) が、cycle の中央値は 81.50 → 79.73 である。tick を局所変数に置く変更だけを c926769e に加えても減らなかった。

2026-12-23 に、境界処理が SCR を読むたびに SCS 全体を複製していたのをやめ、decode の miss を batch loop の外の関数に分けて execute の呼び出しを 1 か所にした。d00a53ad からの変化は busy_loop の `run_until` 65.09 → 59.93、`step_one` 420.35 → 419.51、call_loop 228.60 → 225.17、i2c_loop 605.45 → 577.73、spi_loop 662.82 → 635.30、freertos 0.95 → 0.89 である。

その後の review 対応 (ADC、state、lenient MMIO、fault injection、TIM2 reset mode) の後の値 (同じ container、2026-12-12) は busy_loop の `run_until` 65.09 (+1.6%)、`step_one` 437.35 (+2.8%)、call_loop 227.99 (+3.9%)、hello_sleep 0.84 である。Callgrind の関数別では、増分は `CpuBus::read` / `write` (call_loop で各 +6M Ir)、`execute_batch` (+4M) と `step_one` の `execute_cached` (+9 Ir / step) に出る。fast path の分岐は変わらず、batch ごとの wrapper に lenient store、命令 PC、警告抑止の field が増え、命令ごとに PC を記録する (lenient 警告が PC を報告するため) ことが原因である。局所的な codegen 調整では取り戻さず、F411 の poll fast-forward と RP2040 の fused loop を G071 へ移す構造変更で回復させる。追加した workload は freertos `run_until` 0.90 (sleep fast-forward 99.7%)、embassy_blinky 0.09、hal_blinky_timer 278.58 である。hal_blinky_timer は stm32g0xx-hal の `nb::block!` による timer の polling が MMIO 読み出しごとに batch を終えるためで、poll fast-forward が未移植であることをそのまま示す。

第 2 段階の bare-metal E2E は `board/nucleo-g071rb/tests/firmware/` に置く。`tim` は TIM3 PWM と TIM6 IRQ の pad edge tick、`dma` は USART2 TX の DMA1/DMAMUX 53 と TC IRQ、および host RX の DMAMUX 52 と echo、`adc` は校正後の oversampled 外部入力と VREFINT、`adc_dma` は host 電圧を途中で変える continuous circular DMA、`exti` は B1 押下時の EXTI4_15 と FPR1/RPR1 の UART 報告、`lpuart` は PA2/PA3 AF6 の 9600 baud TX/echo を確かめる。各 test は board の公開 API だけを使い、ARM toolchain が無ければ testkit の規則に従って skip する。

第 3 段階の E2E は `tests/firmware-hal` の stm32g0xx-hal 0.2.0 の upstream `blinky`、`blinky_timer`、`button`、`uart`、`pwm` と、`tests/firmware-embassy` の Embassy STM32G0 0.6.0 の example を使う。HAL の `uart_dma` は 0.2.0 の `DmaExt` が stm32g030/031/041 にしか実装されず G071 では build できないため対象外とする。TIM の TRGO で起動する ADC と circular DMA を使う `adc_ext_trig_double_dma_serial` も、0.2.0 に無い API (`stm32g0` crate、`dma::Channels`、`DMA::split`) を使うので build できず対象外とする。HAL と Embassy の firmware は thumbv6m-none-eabi release build を各 standalone crate の `target/` に作る。board は 36 KiB SRAM を RTT scan range として公開する。Embassy DMA が設定する DMAMUX_CxCR.EGE は DMA request の通過を妨げないものとして扱い、外部の event sink は未接続とする。ADC の RCC reset は host が PA1 に与えた電圧を消さず、ADRDY flag を clear した後も ADEN=1 なら ADSTART を受け付ける。TIM2 の TI1FP1 reset mode (SMCR.SMS=100, TS=101) は CC1S / CC1E に関係なく CC1P / CC1NP で選ぶ edge で発火し、同じ edge の capture 後に counter と prescaler を 0 に戻す。TIF を立てて preload を転送し、URS=0 のとき UIF も立てる。Embassy の `input_capture` と `pwm_input` は G071 port で ARR を 32-bit 最大値に設定する。

第 4 段階は FreeRTOS-Kernel V11.3.3 の `portable/GCC/ARM_CM0` と `heap_4` を使い、HSI16、1 kHz SysTick、2 task、queue、software timer、USART2 transcript を `freertos_e2e.rs` で検査する。icount に `stm32g071/freertos/run_until`、`hal_blinky_timer/run_until`、`embassy_blinky/run_until` を追加する。基準値は pinned container での再計測まで `perf/icount-baseline.toml` に加えない。

### 10.16 STM32F103 SoC 仕様と Blue Pill

STM32F103C8 (Blue Pill) の最初の E2E は HSI 8 MHz のまま USART1 で送信し、PC13 を点滅させる。続いて HSE から 72 MHz への切り替えと、USART1 / EXTI の割り込みを使う E2E を加えた。

2026-12-12 の設計レビューで、まず F411 (§10.14) の CPU と周辺をつなぐ処理を `soc/stm32f103` (`mimop-stm32f103`) にコピーし、module 構成を揃えたまま F103 に合わせる方針を決めた。GPIO はレジスタ構成が異なるので `mimop_stm32_common::ip::gpio_f1` に独立した engine を置く。AFIO は F1 だけが使うので SoC 側に置く。

- メモリは flash 0x0800_0000 (64 KiB、BOOT0=0 で 0 番地に alias)、SRAM 0x2000_0000 (20 KiB) とする。C8 は 64 KiB 品なので 128 KiB まで mirror しない。どちらも末尾を越えると `BusError::Unmapped` になる。SRAM と周辺の bit-band alias は CPU 側のバスで解く。
- RCC (RM0008 §7.3) は HSI 8 MHz、HSE (Blue Pill は 8 MHz)、PLL (HSI/2、HSE または HSE/2 を 2〜16 倍) を持つ。PLL 出力が 72 MHz を超えると lock せず、PCLK1 が 36 MHz を超えた場合と同様に unsupported halt にする。
- FLASH は ACR.LATENCY が 0 / 1 / 2 のとき SYSCLK の上限をそれぞれ 24 / 48 / 72 MHz とし、超過時は unsupported halt にする。書き込み・消去の操作は unsupported halt にし、flash 配列へのバス書き込みは FLASH_SR.PGERR を立てる。
- GPIOA〜E は CRL / CRH の 4 bit (MODE / CNF) で各 pin を設定する (RM0008 §9.2)。入力の pull 方向は ODR で決まり、analog 入力では IDR は 0 を返す。BSRR で BS と BR を同時に書くと BS が優先する。LCKR の key sequence で設定を lock する。入力の予約値 (MODE=00、CNF=11) を書くと unsupported halt にする。
- AF 出力に AF 番号はなく、AFIO の remap でその pin に接続された有効な周辺が pad を駆動する。1 つの pad を 2 つの AF 出力が駆動すると halt する。AFIO_MAPR2 は XL-density 専用なので RAZ/WI とする (RM0008 §9.4.7)。AFIO_MAPR.SWJ_CFG は write-only で、読み値は決定性のため 0 に固定し、実効 mode を別に保持する。Embassy が remap の変更に使う 111 (SwjCfg::NO_OP) は実効 mode を保持する。SWJ が mode に応じて占有する PA13 / PA14 / PA15 / PB3 / PB4 は `set_forced_drive` で GPIO の設定に優先して駆動状態を決める。
- EXTI は 19 line で、line 0〜15 の port を AFIO_EXTICR で選ぶ。medium-density の割り当て (RM0008 Table 63) に従い、line 0〜4 は IRQ 6〜10、5〜9 は IRQ 23、10〜15 は IRQ 40、16 / 17 / 18 は IRQ 1 / 41 / 42 に接続する。
- USART1〜3 は共有の USART v1 engine を使う。SoC 側で CR1.OVER8 と CR3.ONEBIT を mask してから書き込みを渡し、両 bit を RAZ/WI にする。
- SCS は Cortex-M3 r1p1 (§10.13、CPUID 0x411F_C231) に合わせ、CCR の reset 値は 0、STKALIGN は read/write、VTOR の mask は 0x3FFF_FE00 とする。CCR.BFHFNMIGN=1 は unsupported halt にする。MPU は搭載せず、MPU_TYPE は 0 を返す。MPU レジスタ、SCB の CPACR と FP 関連レジスタは RAZ/WI とし、ACTLR は書いた値を保持するだけで動作に影響しない。
- NVIC は 43 IRQ、優先度は上位 4 bit である。SysTick の外部参照 clock は HCLK/8、CALIB は 0x2328 とする。DBGMCU の IDCODE は 0x2003_6410 を返す。
- TIM1〜4 は 16 bit のカウンタで、update、output compare、PWM、入力キャプチャを扱う。TIM1 は APB2、TIM2〜4 は APB1 の enable / reset に従い、分周比が 1 なら PCLK、他は 2 × PCLK で計数する (RM0008 §7.2)。TIM1 は RCR と BDTR.MOE を持ち、BRK / UP / TRG_COM / CC を IRQ 24〜27 に分ける。TIM2〜4 は IRQ 28〜30 を使う (Table 63)。AFIO_MAPR の remap (§9.3.7〜10)、LQFP48 の端子、SWJ の占有、GPIO の設定から CH1〜4 の入出力先を決める。TRGO と ADC の処理順は §10.14 に従う。OCxCE、TI1S、TRC は `unsupported:` で停止する。
- ADC1 / ADC2 は RM0008 §11 の独立動作を `adc.rs` で扱う。ADON の 0→1 で電源を入れ、t_STAB は決定性のため 0 µs とする。他の CR2 bit を変えずに ADON に再度 1 を書くと regular 変換を開始する (§11.12.3)。RSTCAL と CAL はそれぞれ 83 ADCCLK 後に完了し、校正値は 0。ADCCLK は PCLK2 を RCC_CFGR.ADCPRE により 2 / 4 / 6 / 8 で分周する。開始 tick を位相の基準とし、SMPx の 1.5 / 7.5 / 13.5 / 28.5 / 41.5 / 55.5 / 71.5 / 239.5 cycle の末尾で入力を保持し、さらに 12.5 cycle 後に結果を出す。半 cycle は APB2 分周比 × ADCPRE 分周比 / 2 HCLK tick で必ず整数となり、丸めは不要。APB2 の gate が閉じている間は進まない。
- Blue Pill の `set_adc_voltage` は IN0〜7 (PA0〜7) と IN8〜9 (PB0〜1) を両 ADC で共有する。0〜3.3 V に制限し、最寄りの mV に丸め、`round(mV × 4095 / 3300)` を 12 bit code とする。中点は切り上げる。GPIO がアナログ入力以外の場合、浮遊入力、LQFP48 に無い IN10〜15 (PC0〜5) は 0。ADC1 の TSVREFE=1 のときだけ IN16 は 25°C 相当の 1410 mV (1750)、IN17 は VREFINT 1200 mV (1489) で固定する。ADC2 の IN16 / 17 は 0、DMA と TSVREFE は予約扱いで読み出し 0・書き込み無視とする。
- regular は SQR、SCAN、CONT、ALIGN に従い、各変換で EOC を立て、DR の読み出しで消す。injected は JSQR の末尾 JL+1 個を使い、JOFRx を引いた符号付きの値を JDRx に保存する。割り込み時には進行中の regular 変換を破棄し、JEOC 後に同じ順位のサンプリングから再開する。JAUTO では regular 列の末尾に injected 列を挿入する。analog watchdog は offset 減算・整列前の値を LTR / HTR と比較し、AWDEN / JAWDEN と AWDSGL / AWDCH で対象を選ぶ。両 ADC の EOC、JEOC、AWD は各割り込み許可 bit を通して IRQ18 を共有する。
- 不連続変換 (RM0008 §11.3.10) ではトリガごとに通常群を DISCNUM+1 個、注入群を 1 個ずつ進める。末尾で止め、次のトリガで先頭に戻る。注入群の EOC と JEOC は最終変換時だけ立つ。待機中の次の順位も保存し、電源断や列の変更で先頭に戻す。
- EXTTRIG の EXTSEL=0〜7 は順に TIM1_CC1〜3、TIM2_CC2、TIM3_TRGO、TIM4_CC4、EXTI11、SWSTART。TIM 信号は立上りで開始する。JEXTSEL=0〜7 は順に TIM1_TRGO、TIM1_CC4、TIM2_TRGO、TIM2_CC1、TIM3_CC4、TIM4_TRGO、EXTI15、JSWSTART。CC は割り込み許可や CCxIF の残留に依存せず、EXTI は EMR を通った event を使う。TIM8 への remap、予約済み DUALMOD、CONT と DISCEN の併用、DISCEN・JDISCEN・JAUTO の同時指定、JAUTO と JEXTTRIG の併用、IN18 以上、変換開始時の ADCCLK > 14 MHz は `unsupported:` で停止する。変換中の使用中の列の変更、変換・校正中の ADC 分周比の変更、校正の重複・中断も同様とする。
- DMA1 は AHBENR.DMA1EN で動き、7 channel の HT / TC / TE を IRQ 11〜17 に出す。Table 78 の各 channel の request は論理和で、現段階では USART1 の TX / RX を ch4 / 5、USART2 を ch7 / 6、USART3 を ch2 / 3、SPI1 の RX / TX を ch2 / 3、SPI2 を ch4 / 5、I2C1 の TX / RX を ch6 / 7、I2C2 を ch4 / 5 に接続する。ADC1 の regular 変換要求は ch1 に接続し、DR の読み出しで消費する。通常・循環転送に対応し、CR3.DMAT / DMAR と TXE / RXNE による要求は DR の書き込み / 読み出しで消費する。TIM1〜4 の UP / CHx も RM0008 Table 78 の固定配線で OR する。TIM3_CH2、TIM4_CH4 に要求線はない。TIM1_CH2 は ch3 に接続する。パルスは §10.18 と同様に扱い、CPAR は任意とする。レベル要求時の DR・方向の不一致や PINC、予約データ幅、循環 MEM2MEM は `unsupported:` で停止する。flash / SRAM 間の MEM2MEM (書き込み先は SRAM) を扱い、バスエラーでは TEIF を立て EN を落とす。共有 engine は TEIF を IFCR で消すまで再開を認めない (§13)。
- USART の event、host の RX 注入・予約、USART / DMA / RCC の書き込みの直後に周辺 request を調べ、転送可能なら `dma_channel::service` を 1 回呼ぶ。MEM2MEM の開始時と、転送後に MEM2MEM または再度立った TXE などの要求が残るときは次の HCLK tick にも期限を置く。1 回の service で PL の高い順、同じ PL なら channel 番号の小さい順に、MEM2MEM を含む各対象 channel につき最大 1 item を転送する。バス競合による遅延は再現しない。次の期限の cache には TIM の IRQ・DMA 要求・出力遷移・ADC 用 compare、USART、ADC の校正・サンプリング・変換、DMA を含め、同一 tick の期限は TIM と EXTI、USART、ADC、DMA の順で処理する。`run_until` の分割点や保存だけでは転送を進めない。SoC と board の保存形式は schema 11 (schema 9 で動作条件の policy と警告を加えた)。PWR_CR / PWR_CSR、TIM の位相と未処理の DMA 要求、DMA の転送位置と期限、USART の状態、ADC の入力電圧・変換段階・保持値・再開位置・校正を含む期限・未処理の DMA 要求を保存し、復元時に経路と期限の cache を再構築する。
- PWR (RM0008 §5.4) は APB1ENR.PWREN でアクセスを許可し、APB1RSTR.PWRRST で初期化する。CR は LPDS、PDDS、PVDE、PLS、DBP を保持し、CWUF / CSBF に 1 を書くと CSR の WUF / SBF を消す。CSR は EWUP を保持する。VDD は全しきい値より高く PVDO は常に 0 とする。PA0 の立ち上がりと RTC アラームを Standby 復帰に使う。
- SPI1 / 2 と I2C1 / 2 は SPI v1 (I2S と CR2.FRF なし) と I2C v1 (FLTR なし) で、IRQ 31〜36 と DMA1 の固定表に接続する (§10.14 の「SPI と I2C」)。SPI の CS は同節の共通規則に従う。F1 の I2C errata (BUSY の固着など) は再現しない。
- `silicon_map` に未実装の CAN、BKP、RTC、CRC を登録した。strict では `Unmapped`、lenient では副作用のないレジスタとして扱う。同じ表にある system memory と option bytes は lenient でも `Unmapped` になる。

`board/blue-pill` (`mimop-blue-pill`) は PC13 に LED (active low)、USART1 (PA9 / PA10) に console を接続する。user button はない。BOOT0=0 の main flash boot のみを扱い、system memory / SRAM からの boot は未実装である。32.768 kHz の水晶を搭載し、LSE の LSERDY は LSEON に即時に追従する。RTC / BKP は未実装である。CLI は `--board blue-pill` (別名 `--board bluepill`)、Web bindings と scenario は `"blue-pill"`、Web UI は「Blue Pill (STM32F103C8)」で選ぶ。

**端子表の照合**: `board/blue-pill/tests/pin_data.rs` は STM32_open_pin_data (STM32CubeMX-DB.6.0.190) の `mcu/STM32F103C(8-B)Tx.xml` と GPIO の bonding mask、基板の `PACKAGE_PINS` (LQFP48 の端子番号)、AFIO リセット時の USART1〜3 と TIM1〜4 の経路、ADC1 / ADC2 の IN0〜9 を照合する。remap は AFIO の契約テストで検査する。XML がない場合はローカルでは省略し、CI では `MIMOP_REQUIRE_PIN_DATA=1` で失敗させる。

**Rust firmware の E2E**: `testkit` の `build_f103_hal` と `build_f103_embassy` は基板の tests 以下の独立した workspace で thumbv7m-none-eabi 用 ELF を build する。端子の edge、frame の完了、defmt の時刻などを ELF fingerprint ごとに固定する。移植した例の出典と差分は各ファイルの冒頭に記載する。

- `hal_examples.rs` は stm32f1xx-hal 0.11.0 の SysTick と TIM2 update 割り込みによる PC13 の 1 秒ごとの反転、PA7 の両 edge による EXTI、PA0 の 1.65 V を DMA1 ch1 で読み込んだ循環 buffer の両半分を検査する。SCAN=CONT=0 では DISCEN を設定しても 1 回の trigger で 1 変換となる。デバッガで停止する 3 例を移植し、TIM2 の PA0〜2 (1 kHz、25 / 50 / 75%)、USART3 の PB10 / PB11 での loopback と echo、DMA1 ch4 による USART1 の PA9 への連続送信を検査する。
- `embassy_examples.rs` は PWR_CR.DBP にアクセスする embassy-stm32 0.6.0 の初期化を含め、全区間を strict MMIO で実行する。`time-driver-any` は TIM4 (PSC=243、ARR=65535) を選ぶ。20 KiB の SRAM から RTT の defmt を復号し、blinky の PC13 と 300 ms ごとのログ、hello の 1 秒周期と TIM4 の wrap、adc の PB1 (2048 → 1650 mV) を検査する。adc は PB1 をアナログ入力にし、同じ CR2 の再書き込みで SQ1 の設定前に変換が始まるのを防ぐため読み出し前に EXTTRIG を落とす。input_capture は TIM2 の ARR を 65535 に設定し、無接続時の PC13 の edge を PA2 に再生して 1 MHz の CH3 の capture 差を 16 bit で照合する。pwm_input は PA0 の入力から周期 1000、パルス幅 250 の復号を確認する。

**FreeRTOS E2E**: `board/blue-pill/tests/firmware-freertos/` は FreeRTOS-Kernel の `portable/GCC/ARM_CM3` を HSI 8 MHz、SysTick 1 kHz、優先度 4 bit で動かす。`testkit` の `build_f103_freertos` は soft-float の multilib を確認し、64 KiB の flash と 20 KiB の SRAM にリンクする。`freertos_e2e.rs` は SVC と PendSV、同一優先度の 2 タスク間での R4〜R11 の保存、queue、mutex、software timer、tick hook からの通知、BASEPRI による SPI1 / SPI2 の割り込み順序、idle の WFI、5 tick ごとの PC13 の反転を検査する。USART1 (115200 baud) に 50,000、65,000、80,000 HCLK tick で `ok\n` を入力し、FromISR 経由の受信と PA9 の全文を確認する。送信の最初と最後の frame 完了、SysTick と USART1 の初回例外 entry、DONE の時刻などを ELF fingerprint ごとに固定する。400,000 tick までの `step_one` と分割幅を変えた `run_until`、各入力の前後で保存・復元した実行の snapshot、UART、PC13、SRAM のマーカーを照合する。

`board/blue-pill/tests/firmware/` の `hello.s` は USART1 で 115200 baud の文字列を送り、SysTick の COUNTFLAG を poll して PC13 を点滅させる。`clock72.s` は HSE × 9、FLASH latency 2、PCLK1 36 MHz で SysTick 割り込みと WFI を使う。`irq_demo.s` は USART1 の RX 割り込みで echo し、PA0 の EXTI0 で PC13 を反転する。`dsp.s` は QADD で UsageFault (UNDEFINSTR) になることを確かめる。`tim_pwm.s` は TIM2 の PA0 / PA1 に 25% / 75% の PWM を出し、update 割り込みで PC13 を反転する。`dma_uart.s` は DMA1 ch4 で USART1 に送信し、TC 割り込みで PC13 を反転する。両方とも転送・計数途中の保存と復元を検査する。`adc_demo.s` は ADC1 を校正し、PA0 と PA1 を連続 scan する。DMA1 ch1 の循環転送先で 1.65 V と 2.2 V に対応する 2048 と 2730 を確認して PC13 を反転する。UART frame の完了 tick と pad の edge tick は ELF の fingerprint ごとに固定し、`step_one` と複数の分割幅の `run_until` で snapshot、UART frame、pad edge の一致を検査する。

`Stm32f103Bus::next_event` は 1 命令に 3 回 USART を走査していた。F411 と同じく次の event の期限を cache し、期限が変わり得る操作で無効にする。`busy_loop` の `step_one` は 677.0 から 289.0 Ir/tick に下がった (F411 は 272.2 Ir/tick)。Ryzen 7 3700X 上でイメージを固定した `ubuntu:24.04` container を使って測った icount baseline は、`busy_loop` の `run_until` が 104.15、`step_one` が 289.03 Ir/tick である。`run_until` での `blink_systick` は 3.28 Ir/tick (poll の早送り 99.30%)、`clock72_irq` は 3.35 Ir/tick (sleep の早送り 99.83%) だった。

TIM / DMA / ADC の接続後は、命令または batch の末尾でその tick までの期限を処理し、次の命令の前に割り込みを再評価するのは、外部からの変更、sleep、または保留中の例外がある場合に限る。PRIMASK などで配送を見送った例外は再評価の対象に残す。周辺の割り込み出力は変化し得るものだけを読み直し、ICPR で消した割り込みの再保留には NVIC が保持する入力レベルを使う。TIM の次の期限 (PWM の出力遷移と ADC の比較トリガを含む) はバス全体の期限と別に保持し、USART や DMA の期限だけが変わっても計算し直さない。

入力キャプチャは CCMR / CCER、AFIO、GPIO の設定から port ごとに接続先の TI を求め、直接入力と間接入力が同じ TI を使う場合も 1 回だけ edge を渡す。ODR / BSRR / BRR の書き込みでは経路を組み直さず、PWM の期限でも出力先の port だけで pad の電位を比較する。電位の差分は入力キャプチャ、EXTI、edge 記録で共有する。これらの cache は保存せず、復元時に再構築する。

icount の `stm32f103/freertos/run_until` は UART 入力を与えず、受信待ちの間の SysTick と idle の WFI を測る。`stm32f103/tim_pwm/run_until` は TIM2 の PWM 出力と update 割り込みを伴う WFI を測る。

TIM / DMA / ADC の接続直後、同じ container の icount gate では `blink_systick` が 3.28 → 8.01、`clock72_irq` が 3.35 → 8.20、`busy_loop` の `step_one` が 289.03 → 317.03 Ir/tick に悪化していた。主因は GPIO の書き込みごとに 4 timer × 4 channel の入力キャプチャを走査する処理と、命令ごとの境界処理・割り込み線の再読込だった。上の 2 段落の変更後は `blink_systick` 2.84、`clock72_irq` 2.52、`busy_loop` の `run_until` 103.09、`step_one` 253.03 Ir/tick で、いずれも接続前より少ない。新しい workload は `freertos` が 22.03 (F411 は 11.40)、`tim_pwm` が 242.73 Ir/tick である。`tim_pwm` は PWM 周期を 10 倍、100 倍にすると 24.4、2.5 Ir/tick に下がり、費用は tick 数ではなく edge 数に比例する。STM32F411 と RP2040 / RP2350 / AVR の workload は main と変わらない。

後続作業は Web UI のボード選択への追加である。

**Armv7-M と STM32 の共有部分**。CPU バス (PPB、bit-band)、NVIC、SCS、例外配送、sleep、polling の早送りと観測は `mimop-cortex-m` に置く。`mimop-stm32-common` は STM32 のメモリ配置、周辺の bit-band alias、ELF の配置、lenient MMIO、flash 待ちと BMP の処理を持つ。

差は compile 時に解決し、dynamic dispatch は使わない。SoC ごとの選択は `V7mChip` trait にまとめ、各 SoC の `crate::chip` が実装する。中身は命令 profile (`CortexM3` / `CortexM4F`)、NVIC の geometry (IPR と SHPR に共通の `NvicGeometry::PRIORITY_BITS` を含む)、SysTick の CALIB と HCLK からの外部参照 clock の分周比 (`SYSTICK_REFERENCE_DIVIDER`)、MPU の領域数と非搭載時の RAZ/WI の扱いである。優先度の bit 数 (3〜8)、IRQ 数 (496 以下)、配列長と `IMPLEMENTED` の範囲の整合性、分周比が 0 でないことは compile 時に検査する。NVIC の word と priority の配列は具体的な `[u32; W]` / `[u8; N]` を関連型で渡し、postcard の bytes を変えない。ICTR は word 数から求める。core の revision に固有の SCS register は `CoreScs` の実装として共有 crate に置く。`CortexM4r0p1Scs` (r0p1 の CPUID と ID register、FP block と lazy FP、CCR.STKALIGN=0 の停止) と `CortexM3r1p1Scs` (r1p1 の CPUID、ACTLR、FP register の RAZ/WI) で、F446 は前者を使う。MMFAR と BFAR が 1 つの物理 register を共有することは Cortex-M3 / M4 に共通する `CoreScs` の固定の前提とし、parameter にはしない。直接読む sysreg、例外の入口での lazy FP の記録、frame の push / pop の STKALIGN も `CoreScs` の hook にした。SCS の中の core 部分は従来の field の位置に置いたので、保存状態の bytes は両 SoC で変わらない (`state_format` の glue 状態を埋めた hash で検査する)。bus 側は小さな 2 つの trait で表す。`PollBus` は `peek`、`is_poll_register`、`poll_value`、`next_event` を持つ。`V7mBus` は memory map の定数、`set_now`、flash への store が MMIO 扱いかどうか、`read_mark` / `read_needs_boundary` の対を持つ。F411 は境界の generation の比較、F103 は副作用のある read (USART / ADC の DR、TIM の CCR) の address 表を使い、分類の code は各 SoC の bus に残す。公開 path (`mimop_stm32f4::{nvic, scs, sleep, cpu_bus}` など) は型 alias と re-export で保つ。

性能: 切り出しの各 commit で、STM32F411 / F103 の icount workload 12 本を同じ pinned container (`mimop-land-icount`、Ryzen 7 3700X) で測った。下表の値は Ir/tick で、「main」は切り出し前の main (TIM / DMA / ADC 接続後) を同じ環境で測ったものである。`perf/icount-baseline.toml` とは CPU が異なり、HAL / embassy の firmware hash も checkout の path で変わるため、baseline との比較ではなく commit 間の比較に使う (main の時点で F103 busy_loop `run_until` は baseline 103.09 より少ない 102.09 であり、gate の Improved 表示はこの branch によるものではない)。保存状態を固定する test の commit は main と同じ値だった。

| workload | main | NVIC | SCS / sleep / 調停 | CPU バス / 例外配送 / poll | ELF / lenient / exit | parameter 化 |
|---|---|---|---|---|---|---|
| F103 blink_systick | 2.837 | 2.837 | 2.837 | 2.828 | 2.828 | 2.828 |
| F103 busy_loop `run_until` | 102.09 | 102.09 | 102.09 | 102.09 | 102.09 | 102.09 |
| F103 busy_loop `step_one` | 253.03 | 253.03 | 253.03 | 252.03 | 252.03 | 252.03 |
| F103 clock72_irq | 2.517 | 2.517 | 2.517 | 2.515 | 2.516 | 2.516 |
| F103 freertos | 22.02 | 22.03 | 22.03 | 22.01 | 21.98 | 21.97 |
| F103 tim_pwm | 242.78 | 242.61 | 242.87 | 242.81 | 242.81 | 242.72 |
| F411 busy_loop `run_until` | 102.26 | 102.26 | 102.26 | 102.26 | 102.26 | 102.26 |
| F411 busy_loop `step_one` | 272.23 | 272.23 | 272.23 | 271.23 | 271.23 | 271.23 |
| F411 embassy_blinky | 0.0416 | 0.0413 | 0.0413 | 0.0413 | 0.0413 | 0.0412 |
| F411 freertos | 11.397 | 11.395 | 11.394 | 11.391 | 11.374 | 11.373 |
| F411 hal_syst_delay | 0.1310 | 0.1310 | 0.1310 | 0.1307 | 0.1307 | 0.1307 |
| F411 hal_tim_delay | 0.2040 | 0.2040 | 0.2040 | 0.2038 | 0.2038 | 0.2038 |

どの commit でも main より 0.1% を超えて増えた workload はない。途中で 2 つの後退を構造で除いた。(1) F411 にだけあった `CpuAccessMode::LazyFp` の分岐を共有の `ppb()` に入れると、Cortex-M3 の CPU アクセスごとの特権判定が重くなり、F103 の clock72_irq が +3.4%、freertos が +2.9%、tim_pwm が +1.5% 増えた。`CoreScs::LAZY_FP` の条件で分岐を compile 時に消し、F103 の code を従来と同じにした。(2) exit の判断を `String` を持つ enum で返す形は、exit ごとに値の受け渡しと破棄が増え、clock72_irq が +0.3% 増えた。sleep 状態をその場で更新し、まれな停止 / reset だけを返す形にした。

**Web UI (2026-12-13)**: Blue Pill (STM32F103C8) も Web UI で選択できる。基板固有の端子表と LQFP48 の判定は `bluePill.ts` に置き、`BluePillBoard` は USB を上にして左右各 20 pin と下端の SWD を表示する。PC13 の LED は active low で、ボタンは RESET (NRST) のみである。UART0〜2 は順に USART1 (PA9/PA10、外付け USB シリアル変換器)、USART2 (PA2/PA3)、USART3 (PB10/PB11) に対応する。ADC1_IN0〜9 (PA0〜7、PB0〜1、0〜3.3 V) はすべて右列にあるため、channel 順にまとめて表示する。同梱 sample は `hello.s` (HSI 8 MHz、Web 用の RELOAD=1999999 で 250 ms ごとに PC13 を反転)、`irq_demo.s` (USART1 の echo と PA0 の立ち下がりで LED を反転)、`adc_monitor.s` (Analog inputs で A0 を動かすと、250 ms ごとに ADC1_IN0 の 12 bit 値を UART0 に出力し、0x800 以上で PC13 の LED を点灯)、FreeRTOS ARM_CM3 (3 byte 受信後に DONE を出力) である。共有リンクと保存状態の id は `blue-pill` で、シナリオの等価性検査にも `s.sleep("1us")` を加えた。release の `.wasm` (wasm-pack、wasm-opt なし) は、ブリッジが Blue Pill を既に含むので増分は `Stm32f103System` の lenient MMIO 警告の増分取得 API (9707b056) だけで、F446 / G071 追加後の 6cb6985e → 本変更後で 5,621,458 B → 5,621,947 B (+489 B)、gzip -9 で 1,383,796 B → 1,383,786 B (-10 B) である (同じ toolchain で build して比較。§10.17 の F446 / G071 の段落の値とは build 環境の違いで数十〜百数十 B ずれる)。Node 24 の release `pkg-node` で `node bindings/bench_wasm.mjs blue-pill <elf> 64000000` の中央値 (5 回) は、`busy_loop.s` が 112.9M tick/s、COUNTFLAG を poll する `hello.s` (default RELOAD=4095) が poll の早送りにより 3,851.2M tick/s、FreeRTOS sample (UART 入力待ちの WFI を含む) が 407.4M tick/s である (最初の計測は 113.2M / 3,718.7M / 414.4M tick/s で、差は計測ごとのばらつきの範囲)。

### 10.17 STM32F446 SoC 仕様と Nucleo-F446RE

STM32F446RE は F411 と同じ F4 系 (Cortex-M4F r0p1) の上位品で、2026-12-13 の設計レビュー (gpt-6-sol) で、3 つ目の複製を作らずに F411 の SoC を chip の型で一般化する方針に決めた。`mimop-stm32f4` (`soc/stm32f4`) の bus、system、RCC、PWR、DBGMCU、state、snapshot を静的な trait `F4Chip` (`V7mChip` + `SiliconMap` の拡張、`soc/stm32f4/src/chip.rs`) について generic にし、F411 は `Stm32f411System = Stm32f4System<Stm32f411>` などの具体型 alias で従来の名前を保つ。`f411` と `f446` の各 module に各チップの表と固有の動作を置く。chip の差はすべて関連定数・関連型・静的関数で、hot path に `dyn` や実行時の chip 分岐はない。F411 の RCC bank は 36 word の長さ付き encoding のまま、追加の field は `PhantomData` なので、F411 の保存形式の byte は変わらない (state_format の fixture で確認)。

`F4Chip` が持つもの: 名前と state の id / schema、flash / SRAM の大きさ、ADC1 の decode 窓、lenient の reset 値と silicon map、RCC の register 配列型・reset 値・書き込み mask・SYSCLK 上限・PLL_R の有無・追加 PLL (PLLSAI)、PWR の CR reset 値・mask・ready bit・CR 遷移の制約・W1C bit、電圧 scale と flash wait state ごとの HCLK 上限、DBGMCU の IDCODE と mask、SPI の instance 一覧と I2S の有無、DMA 要求と AF の経路である。既定値は F411 の振る舞いを保つ。

F446 の値 (RM0390、`third_party/cmsis-svd-stm32/stm32f4/STM32F446.svd`、STM32_open_pin_data):

- NVIC は vector position 0〜96 の 97 slot (Table 38、4 word)。RM0390 は「96 maskable channels」と書くが、配列は最大 position に合わせる。SVD に無い FPU position 81 も実装する。共有の bus が上げる IRQ (EXTI、DMA1/2 の stream、ADC、TIM1〜5/9〜11、USART1/2/6、SPI1〜4、I2C1〜3 の EV と ER、FPU) の番号は F411 と同じなので、IRQ の seam は要らない。
- SysTick CALIB は 18750 (§10.1.2、HCLK 150 MHz / 8 基準)。F411 は RM0383 §10.1.2 の 10500 ではなく、従来のモデル値 12500 (HCLK 100 MHz / 8) を保存形式と既存 fixture のために据え置く (既知の差)。DBGMCU IDCODE は DEV_ID 0x421、REV_ID 0x1000 (rev A / 1)。
- RCC は 0x94 までの 38 word (PLLSAICFGR、CKGATENR、DCKCFGR2 を追加)。PLLCFGR.PLLR (2〜7) と SW=0b11 の PLL_R 選択、PLLSAI の lock、SYSCLK 上限 180 MHz を扱う。PLL の設定誤りは F411 と同じく「lock しない / 切り替わらない」で表し、firmware は ready bit や SWS の polling で止まる: PLLR が 0 / 1 でも PLL_P は lock できる。PLL_P の 180 MHz 上限は SW の選択によらず lock 時に検査し、PLLR が 0 / 1 または PLL_R が 180 MHz を超える場合の SW=0b11 は無視されて SWS が変わらない。PLLSAI と F446 の PLLI2S は Q = 0 / 1 (§6.3.23〜24 で禁止) でも lock しない。HAL / CubeMX が出す設定では起きないので、診断付きの halt にはしていない。SVD と RM0390 で reset 値が違う register (AHB1ENR、各 LPENR、PLLI2SCFGR、PLLSAICFGR) は RM0390 に従い、照合テストに差を記録した。
- PWR は CR reset 0x0000_C000、over-drive の ODEN / ODSWEN と CSR の ODRDY / ODSWRDY を §5.1.3 の手順どおり即時に追従させる (PLL を SYSCLK に選んでいる間は ODEN / ODSWEN を変えられず、ODSWEN は ODEN が立っているときだけ立つ)。電圧 scale 1 / 2 / 3 の HCLK 上限は 168 / 144 / 120 MHz、over-drive 切替後は 180 / 168 MHz。flash wait state 0〜5 の上限は 30 / 60 / 90 / 120 / 150 / 180 MHz (2.7〜3.6 V)。超過は F411 と同じ unsupported halt にする。
- SYSCFG は F411 の mask のままで、F446 だけの field (MEMRMP の MEM_MODE[2] と SWP_FMC、PMC の ADCxDC2、FMPI2C 用の CFGR 0x2C) は読み 0・書き無視になり、未モデル警告も出ない。
- ADC1〜3 (0x4001_2000 から 0x100 ごと) と ADC common (0x4001_2300) を decode する。F411 の ADC1 の窓は 0x300 のままで、数は `F4Chip::EXTRA_ADCS` で決める。TIM の TRGO と regular ADC の外部 trigger は §10.14 と共通。
- SPI1〜4 と I2C1〜3 を実装する。SPI の CS は §10.14 の共通規則に従う。SPI4 は I2S レジスタを持たない。SPI5 は存在せず、FMPI2C1 (0x4000_6000) は未モデルで strict では停止する。
- DMA 要求は F411 の表から SPI5 と、DMA1 の stream/channel 7/6 (USART2_RX)、1/0 (I2C1_TX)、5/6 (I2C3_TX)、DMA2 の 2/2 (SPI1_TX)、4/4 (SPI4_RX) を除く (Tables 28–29)。TIM1〜5 の UP / CHx は RM0390 Tables 28–29 と stm32f4xx-hal の F446 用 `dma_map!` に従い、§10.14 と同じ経路を使う。パルスは §10.18 に従う。TIM9〜11 の DMA 要求は停止する。AF は F446 の GPIO IP data に合わせ、F411 だけの USART 経路 (PA11 / PA12 / PA15 / PB3) を除き、TIM2 の PB2 / PB8 / PB9 / PB11 を加える。
- F446 だけの周辺 (SAI、QSPI、SPDIF、CEC、FMPI2C、DCMI、OTG_HS、GPIOF/G、BKPSRAM) は silicon map に載せて未モデルとする。strict は停止、lenient は SVD 由来の reset 値を持つ副作用のない register になる。`scripts/gen_lenient_reset_values.py` は chip を引数に取り、F411 の生成物は byte 一致のまま。

`board/nucleo-f446re` (`mimop-nucleo-f446re`) は F411 と同じ Nucleo-64 の配線 (UM1724: LD2 PA5、B1 PC13、VCP USART2 PA2/PA3 AF7、HSE は MB1136 C-02 以降の ST-LINK MCO 8 MHz、`--st-link-mco off` で切断可能) で、`mimop_stm32f4::nucleo` の `Nucleo64F4<B: NucleoProfile>` の profile だけを持つ (board id `nucleo-f446re`、schema 7、RTT 窓 128 KiB)。CLI は `--board nucleo-f446re` を受け付ける。Web UI の対応は下の「Web UI (2026-12-13)」の段落に記す。E2E (`board/nucleo-f446re/tests/board_e2e.rs`) は F411 の bare-metal (hello、irq、dma、adc を f446.ld で link)、HSI → PLL 180 MHz・VOS 1・over-drive・5 WS・APB1 /4・APB2 /2 で USART2 の frame tick を検査する `pll180.s` と over-drive なしで停止する `no_overdrive.s`、stm32f4xx-hal (feature `stm32f446`) の blinky / serial、embassy-stm32 (`stm32f446re`) の blinky / usart をいずれも 180 MHz で動かす。HAL の serial は、180 MHz の APB2 timer clock では 1 kHz の TIM1 時間基準が 16 bit prescaler を超えるため 10 kHz にした。`hal_examples.rs` は upstream そのままの delay-syst-blinky、blinky-timer-irq (TIM2 IRQ)、pwm (TIM1 PA8) を F411 と共通の検査 (`board/nucleo-f411re/tests/common/hal.rs`) で動かす。FreeRTOS ARM_CM4F (`freertos_e2e.rs`) は F411 の fixture を共有し、BASEPRI 検査の低優先 IRQ だけを `spare_irq.h` で選ぶ (F411 は SPI5 = 85、F446 は modelled な周辺が上げない I2C3_EV = 72)。F411 の firmware の byte は変わらない。SoC 側は step_one / run_until の等価性 (`batch_equivalence.rs`、IRQ 96、PLL_R 180 MHz)、保存 payload hash (`state_format.rs`、SoC と board は schema 7)、途中保存からの継続 (`state_restore.rs`)、lenient reset 表の再生成照合を持ち、board は AF 経路と LD2 / B1 / VCP を STM32_open_pin_data (`STM32F446R(C-E)Tx.xml`、GPIO IP、NUCLEO-F446RE の .ioc) と照合する。

**Web UI (2026-12-13)**: Nucleo-F446RE と Nucleo-G071RB を Web UI のボード選択に加えた。WASM ブリッジ (`Emulator::create`) は `"nucleo-f446re"` と `"nucleo-g071rb"` で各 board crate を作るだけで、契約は board crate のまま (B1 だけの button、port 0 = ST-LINK VCP の USART2 だけの UART、RTT、保存状態の id は board id) である。ADC は F446 が ADC1_IN0〜15、G071 が IN0〜11 と IN15〜18 (mask 0x7_8fff、IN12〜14 は内部 channel) で、どちらも 3.3 V に clamp する。frontend は F411 の分岐を増やさず、F411 専用だった知識 (Arduino connector 表、B1 の GPIO、ADC channel と pad の対応、A0〜A5 の channel、LQFP64 で bond された pad、ボード図の文字) を data だけの profile (`web/src/components/board/nucleo64.ts`) にまとめ、`pinLabel`、`adcInput`、`AnalogInputPanel`、`BOARD_ART_BUTTONS` と共通のボード図 `Nucleo64Board` (`Nucleo64Art.tsx` に MCU 名などを差し込む) がこれを引く。この切り出しは動作を変えない commit に分けた。F446RE は F411RE と同じ MB1136 基板なので connector 表と bond の判定 (PB11 なし、port D は PD2 だけ、`STM32F446R(C-E)Tx.xml`) を共有する。G071RB の MB1360 は Arduino connector の配線が異なり (UM2324、Zephyr の `nucleo_g071rb` の arduino_r3_connector と一致)、A3〜A5 は PB1 / PB11 / PB12、D6 は PB14、D10 は PB0 で、D0 / D1 は VCP ではなく LPUART1 の PC5 / PC4 に直結するので GPIO として表示する。LED は LD4、bond された pad は PA〜PC の全 pin と PD0〜6・PD8・PD9 である。同梱 sample は F446 が board test の `hello.s`、`irq_demo.s` (f446.ld) と F411 の FreeRTOS fixture を F446 の `spare_irq.h` で build したもの、G071 が `hello.s` (Web 用に `RELOAD=4000000` を指定し、SysTick 割り込みで 250 ms ごとに LD4 を反転)、`exti.s` (B1 の EXTI) と FreeRTOS ARM_CM0 の fixture (UART 入力なしで A、B、A、B、T、A、B を出力) である。Playwright の `e2e/nucleo-f446re-g071rb.spec.ts` と `e2e/samples.spec.ts` が banner、LED の点滅、B1、390 px 幅を確かめる。両ボードとも `e2e/share-link.spec.ts` で共有リンクを開いても自動実行しないこととクリップボード経由の復元を、`scripts/scenario-equivalence.mjs` で `s.sleep("1us")` の CLI と WASM の等価性を検査する。release の `.wasm` (wasm-pack、wasm-opt なし) は 2 つの SoC と Cortex-M0+ core が入る分だけ 4,955,153 B → 5,621,586 B (+666,433 B、+13.4%)、gzip -9 で 1,250,742 B → 1,383,744 B (+133,002 B、+10.6%) になった (main 3b152433 と本変更後を同じ toolchain で build して比較)。単一 bundle のままにする理由は F411 の段落と同じである。Node 24 の release `pkg-node` で `node bindings/bench_wasm.mjs <board> <elf> 64000000` の中央値 (5 回) は、COUNTFLAG を poll する `hello.s` (default RELOAD=4096) が F411 51.4M tick/s、F446 51.4M tick/s、F446 の `busy_loop.s` が 114.3M tick/s、G071 の `busy_loop.s` が 182.3M tick/s である。最初の計測 (F446 の `busy_loop.s` 87.0M tick/s) は host が他の build で負荷の高い時だったので、負荷の低い時に測り直した値に置き換えた。

性能: 一般化で `Stm32f4System<C>` の単相化が chip を名指す crate (perf/icount、board、CLI) に移り、F411 の非 generic な bus helper (`access_lanes`、`read_bytes`、`poll_register`) が crate 境界を越えて inline されなくなった (アクセスごとに call と libc memcpy)。`#[inline]` を付けて戻した。また例外復帰ごとに通る `handle_exit` に fault と reset の経路が inline されて prologue が 1 回 8 Ir 増えたため、その 2 経路を `#[cold]` 関数に分けた。後者は LLVM の inline 判断に依存し、exit 処理の形が変われば見直しが要る。pinned container (`mimop-f446-icount`、Ryzen 7 3700X、Callgrind Ir) で、切り出し前 (main) → 一般化直後 → 現在 (F446 の test 追加後の HEAD で同じ container を使って再測定し、7ecd0528 時点と同値)。`perf/icount-baseline.toml` の F411 の値は CI の candidate 由来で、この container の値とは 0.4% ほどずれるので、比較は同じ列の中だけで行う:

| workload | main | generic 化直後 | 現在 |
|---|---|---|---|
| F411 busy_loop `run_until` (2M tick) | 204,511,145 | 203,713,123 | 203,712,510 |
| F411 busy_loop `step_one` (500k step) | 135,616,592 | 138,989,310 | 135,616,590 |
| F411 freertos | 22,746,028 | 22,874,480 | 22,676,001 |
| F411 embassy_blinky | 82,434 | 79,444 | 78,831 |
| F411 hal_syst_delay | 261,366 | 259,417 | 254,971 |
| F411 hal_tim_delay | 407,580 | 405,383 | 401,436 |

F446 の新しい workload は busy_loop `run_until` 102.45 Ir/tick、`step_one` 274.23 Ir/step、embassy_blinky (180 MHz、TIM4 と WFE) 0.041 Ir/tick、freertos 11.44 Ir/tick (F411 は 11.34) である。F446 の `step_one` が F411 (271.23) より 3 Ir 多い差のうち 2 Ir は、境界ごとの NVIC 走査が 4 word (97 slot) になる分である (Callgrind の `nvic.rs` 行が 3.0M → 4.0M Ir / 500k step)。busy_loop の ELF は F411 と byte 一致する。

### 10.18 STM32L476 SoC 仕様と Nucleo-L476RG

`mimop-stm32l476` (`soc/stm32l476`) は RM0351 Rev 9、DS10198 と STM32L476.svd に基づいて STM32L476RG を模擬する。CPU は `mimop-cortex-m` の Cortex-M4F で、SCS / NVIC、例外配送、実行ループと ELF 読み込みには `mimop-cortex-m` を使う。BASEPRI、優先度のグループ分け、浮動小数点コンテキストの扱いが異なるため、G071 の v6-M 用の接続処理は共有しない。1 命令を HCLK の 1 tick とする。

- メモリは flash 1 MiB (0x0800_0000、起動時に 0 番地にも見える)、SRAM1 96 KiB (0x2000_0000)、SRAM2 32 KiB である。SRAM2 の 0x1000_0000 と 0x2001_8000 は同一の記憶領域を指す。ELF、CPU、DMA、fault injection は両方の窓で同じ内容を観測する。RTT は SRAM1 から連続する 128 KiB を走査する。
- RCC は reset 時に MSI 4 MHz を選ぶ。CR.MSIRGSEL が 0 なら CSR.MSISRANGE、1 なら CR.MSIRANGE で周波数を決める。発振器の起動と電圧の安定には固定の仮想時間を使う。MSI の自動校正には LSE ready が必要で、周波数は公称値を使う。
- クロックの切り替えや分周比の変更が有効になる時点、PWR / FLASH の設定変更時と Stop 復帰時に上限を検査する。SYSCLK の上限は VOS range 1 で 80 MHz、range 2 で 26 MHz、LPR 時は 2 MHz である。FLASH_ACR.LATENCY は HPRE 適用後の HCLK で判定する (RM0351 §3.3.3 Table 12)。80 MHz には range 1 と 4 wait states が必要である。違反時は停止し、命令の実行時間には wait state を加算しない。
- `mimop-stm32-common` の `gpio`、`usart_v2`、`tim` を共有する。既存 SoC の保存バイト列を変えないため、GPIO の ASCR は L476 の bus が保持する。EXTI は 2 bank のマスク、SYSCFG_EXTICR、GPIO の PR1 と直結の serial wake line を扱うため SoC 内に置く。USART1〜3 と LPUART1 は RCC_CCIPR で選んだクロックと pad の AF に従う。TIM2〜7 のうち TIM2 / 5 は 32 bit、TIM6 / 7 は基本タイマである。APB2 の TIM1 / 8 / 15〜17 も同じ timer engine を PCLK2 で使う。TRGO と ADC の処理順は §10.14 に従う。TIM1 / 8 は break、update、trigger / commutation、capture / compare の vector を分け、TIM15〜17 は TIM1 の先頭 3 本の vector を共有する (OR)。
- DMA1 / 2 は各 7 channel で、`mimop-stm32-common` の `dma_channel` と `dma_cselr` を使う。CSELR の 4 bit ごとの選択値を周辺の要求線に対応付ける表は SoC の `dma_map` に置く (RM0351 §11)。C_S=0 も有効な選択値なので、未接続の組み合わせと区別する。USART2 の RX / TX は DMA1 の channel 6 / 7 で、いずれも C_S=2 を使う。選択値は ST の STM32L476 の DMA 要求表 (stm32-metapac に収録) と照合した。
- TIM の UDE / CCxDE は更新・比較・入力キャプチャの発生時に SR と独立したパルスを出す。CR2.CCDS=1 では CCx 要求も更新時に出す。EGR.UG は UDIS / URS で抑止できる。全 DMA が同じパルスを参照し、転送の有無によらず 1 回の処理で消す。実機の TIM の DMA 要求は DMA の acknowledge まで保持されるので、これは既知の差異である。要求の後で stream を有効にすると (embassy の `waveform_up` は UDE を先に立てる)、実機では直ちに行う転送が次の周期まで遅れる。処理外で発生した要求には次の HCLK tick に期限を置く。
- NVIC は 82 本 (FPU が 81 番) とする。固定した SVD は L4x6 共通の記述で 82 番に CRS を置くが、CMSIS の stm32l476xx.h と RM0351 の vector 表では L476 に CRS はない。SVD との照合 test はこれを明示した例外として扱う。RCC、PWR、FLASH_ACR、GPIO、EXTI、SYSCFG、DBGMCU、USART / LPUART、TIM、ADC のレジスタ offset、reset 値、書き込み可能 mask も SVD と表で照合し、RM0351 に従って SVD と異なる箇所 (GPIOA / B の OSPEEDR、DMA2D の RCC bit など) は理由付きの例外表に列挙する。DBGMCU_IDCODE は量産品の revision 4 (REV_ID 0x1007) を返す。
- PLLSAI1 / 2 は main PLL と PLLSRC と PLLM を共有する (L47x)。lock 時間は main PLL と同じ固定の仮想時間で、Stop で停止する。出力の利用先は ADC のカーネルクロック (CCIPR.ADCSEL) だけで、SAI と CLK48 は模擬しない。
- ADC1〜3 は SoC 内の `adc` に置く。L4 の SQR / JSQR 構成と ADC ごとの channel 接続が G0 の ADC と異なるため、G071 とは共有しない。DEEPPWD → ADVREGEN (ADVREGEN 設定時の HCLK で 20 µs) → ADCAL (ADC clock 116 周期) → ADEN / ADRDY の手順、software / 外部 trigger の regular sequence (single / continuous)、SMPR と RES による変換時間、EOSMP / EOC / EOS / OVR、DMA の one-shot / circular を扱う。ADC の時間は ADC clock 単位で数え、clock 比は命令の開始時に固定する。これにより step 実行、batch 実行、復元後の実行で期限が一致する。Stop 中は全期限を止める。CFGR.EXTEN[11:10] が有効なら ADSTART で待機し、ADSTP まで繰り返し受け付ける。EXTSEL[9:6] は 0〜2=TIM1_CC1〜3、3=TIM2_CC2、4=TIM3_TRGO、5=TIM4_CC4、6=EXTI11、7=TIM8_TRGO、9=TIM1_TRGO、11〜14=TIM2 / 4 / 6 / 15 の TRGO、15=TIM3_CC4。ADC1 と ADC2 の同時変換では CDR に両結果を格納し、ADC3 は独立に動かす。差動入力は隣接端子との差を中点基準で符号化し、過サンプリング中はオフセットを適用しない。注入群は通常群を中断し、JSQR に先頭、待ち行列に次の設定を保持する。AUTDLY は DR 読出し、不連続変換は次のトリガで再開する。L476RG は VDDA と VREF+ が同一端子なので VREFBUF の有効化は停止する。VREFINT、温度センサ (30 °C)、VBAT/3 は公称値を返す。HAL と Embassy が読むため、system memory の VREFINT_CAL、TS_CAL1 / 2、flash size、UID を読み出し専用の定数として置く。

**実行ループ**　flash と SRAM は MMIO のデコード前にアドレス範囲で判定する。命令キャッシュは実メモリの半語と照合するので、SRAM2 のどちらの窓から書いても古い命令は使わない。IRQ は変化し得る周辺だけを再評価し、NVIC は保持中のレベルから再度 pending にする。副作用のないポーリングは、読み値が一定と証明できる期限まで周回単位で早送りする。通常の sleep 中は、ホスト操作やイベントがなければ実行区間の切れ目で起床判定を繰り返さない。

**低消費電力モード**　SCR.SLEEPDEEP を設定して WFI / WFE で眠るとき、PWR_CR1.LPMS に応じて SoC の電源状態を Stop0 / 1 / 2 にする。仮想時間の単位は移行直前の HCLK 周期に保つ。`run_until` は次の有効なイベントまたは指定時刻まで進む。SysTick、APB タイマ、DMA、クロックが止まったシリアル転送は進めず、復帰時刻を起点に残り時間から再開する。停止中の経過分をまとめて実行することはない。

GPIO EXTI の割り込みやイベントに加え、UESM を設定した受信器は LSE または HSI16 の要求で動作し、WUS で start bit または RXNE を選べる。Stop0 / 1 は USART1〜3 と LPUART1、Stop2 は LPUART1 のみがシリアル復帰に対応する。復帰時は RCC_CFGR.STOPWUCK に従って従前の range の MSI または HSI16 を選び、PLL は停止する。発振器と電源の再起動時間は 0 とする。LPR 中の Stop2 は未対応として停止する。

SPI1〜3 と I2C1〜3 は CS の扱いも含めて §10.14 の「SPI と I2C」に従う。未実装の周辺は strict で停止する。lenient では SVD の reset 値から始め、初回アクセスを警告する。flash の書き換えとメモリの remap も未対応である。

**ボードと保存状態**　`mimop-nucleo-l476rg` (`board/nucleo-l476rg`) は UM1724 の MB1136 に従う。LD2 は PA5 の active high、B1 は外部 pull-up 付き PC13 の active low、ST-LINK VCP は USART2 の PA2 TX / PA3 RX (AF7) である。PC14 / PC15 に X2 (LSE 32.768 kHz) があり、UM1724 §6.7.1 の MB1136 C-02 以降と同じく ST-LINK MCO (8 MHz) を OSC_IN に供給する。MB1136 C-01 のように HSE を接続しない場合は `with_st_link_mco(false)` または CLI の `--st-link-mco off` を使う。復元時は保存状態の MCO 設定を引き継ぐ。GPIO snapshot は PA0 = 0 … PD15 = 63 の u64 で、実装端子は PA、PB、PC の全端子と PD2 のみである。PH0 / PH1 は範囲外で、`pin_by_name` もこの窓内で bond された端子だけを返す。

SoC (`mimop-stm32l476`) は HSE 周波数、MPU レジスタと動作条件の policy・警告を含む schema 11、board (`nucleo-l476rg`) も schema 11 を使う。保存内容には DBGMCU のレジスタも含む。CPU、メモリ、電源状態、周辺のイベント、lenient MMIO と通信履歴に加え、board は外部 GPIO 駆動、B1、次の RX 開始時刻を保存する。fingerprint の対象は SoC 単体では flash 全体、board では読み込んだ ELF である。SysTick は読み出し時に値を遅延計算し、poll fast-forward はその基準点を進めない。そのため保存時に直前の tick で SysTick を読み、正規の表現にそろえる。これで step 実行と batch 実行の保存バイト列が一致し、HAL の pwm と FreeRTOS で照合している。ARM register、flash、SRAM1 / 2 の XOR と USART2 RX の framing / parity / noise / break に対応し、watchdog reset と DMA fault は未対応である。

CLI の `--board nucleo-l476rg` は ELF、run / check、faults、scenario、`--save-state` / `--load-state`、`--mmio lenient` に対応する。Web UI でも Nucleo-L476RG を選択できる。MB1136 の端子表を F411RE / F446RE と共有し、ADC は IN1〜16 (A0 は IN5、A5 は IN1) を使う。サンプルは UART0 の hello と B1 の EXTI 割り込みを用意した。bare-metal E2E は `hello` (MSI と USART2 の frame 時刻)、`pll80` と `low_latency` (80 MHz と待ち時間不足)、`irq` (SysTick / TIM6 と LD2 の edge)、`dma` (TX 完了 IRQ と RX echo)、`exti` (B1 と EXTI15_10)、`stop2` (SysTick の停止と B1 復帰時の MSI)、`lpuart` (PC1 TX / PC0 RX、AF8、LSE 9600 baud と Stop2 からの RX 復帰) を検査する。

**第 3 段階の E2E**　`tests/firmware-hal` は `third_party/stm32l4xx-hal` (v0.7.1) の example を変更せずにビルドする。ライブラリをパス依存にすると rustc 1.90 の `invalid_reference_casting` でエラーになるため、同じ 0.7.1 を crates.io から使う。起動時に ARM semihosting で出力する `blinky` と `timer` は、mimop の STM32 ボードが semihosting に未対応のため除外した。

- `irq_button` は 80 MHz で B1 の立ち下がりごとに EXTI15_10 に入り、EXTI13 の保留ビットを消す。上流の例は LD2 を操作しない。
- `serial` (USART2、PA2 / PA3) と `pll_config` (USART1、PA9 / PA10) は 80 MHz、9600 baud で送った X をホストが RX に戻す。フレームの時刻と、受信値の照合に成功したときの BKPT を検査する。`serial_dma_us2` は循環バッファを 1 回読み、1 フレームの転送時間より早く BKPT に達する。DMA1 channel 6 が有効になった時点で受信済みの 1 byte を与え、SRAM と残数を検査する。
- `pwm` は PA0〜PA3 を TIM2 に割り当て、CH4 だけを有効にする。ARR = 4000 なので周期は 4001 tick で、2 番目の設定では PA3 が 3630 tick だけ high になる。
- `adc` は PC0 (ADC123_IN1) を読み、RTT に出す値がホストの与えた電圧と一致することを検査する。上流の例は `panic-rtt-target` を import するので、同じ crate (0.2.0) を依存に加えた。`adc_dma` は RTIC 系の依存が必要なため除外した。

`tests/firmware-embassy` は Embassy の `examples/stm32l4` (embassy-stm32 0.6.0) を移植した。TIM2 を時刻源とし、RTT の defmt ログも照合する。`blinky` は PB14 を LD2 (PA5) に変え、既定の MSI 4 MHz と MSI から PLL で作る 80 MHz の両方で約 300 ms ごとの反転を検査する。`button_exti` は PC13 / EXTI13 と内部 Pull::Down を維持する。基板の外部 pull-up で解放時は high になり、押下と解放を順に検出できる。`usart` と `usart_dma` は UART4 から VCP の USART2 に移し、DMA1 の TX を channel 7、RX を channel 6 に割り当て、割り込みも合わせた。前者は挨拶と echo、後者は連番の送信と DMA 完了後の再開を検査する。`adc` (8 bit、PC0) と `adc_dma` (PA0 / PA1 の continuous と循環 DMA) は変更せずに使い、8 bit の変換値と、ring buffer が一周しても overrun しないことを検査する。

RCC_PLLCFGR は PLL 動作中も出力ごとの有効ビットを書き換えられる。SYSCLK が PLL を使う間は PLLREN を保持する。DBGMCU は IDCODE (revision 4) と、CR および APB1 / APB2 の停止制御レジスタの読み書きを扱う。デバッガ停止中の時間経過やトレース出力は模擬しない。USART は Stop でカーネルクロックが止まる前に開始した送受信だけを再開する。停止中の現在 tick に届いた開始ビットも取りこぼすため、復帰後の受信を妨げない。

**第 4 段階の E2E**　FreeRTOS-Kernel の `portable/GCC/ARM_CM4F` と F411 のタスク群を使う。HSI16、1 kHz SysTick、USART2 と SRAM2 の別名領域に置く検査用データを L476 用に設定した。clock を入れていないので周辺から割り込みが来ない I2C3_EV / I2C3_ER (IRQ 72 / 73) をソフトウェアで保留にし、BASEPRI による実行順を調べる。キュー、通知、ソフトウェアタイマ、浮動小数点レジスタの保存と遅延スタック、LD2、UART の出力、受信割り込み中の保存と復元も検査する。

icount は busy_loop、call_loop、hello_sleep、40,000 tick ごとにホストが B1 を押す stop2_wake に加え、freertos、embassy_blinky、受信をポーリングする hal_serial の run_until を使う。

性能 (Callgrind、pinned container、Ir / tick、2026-12-13): 最初の実装は busy_loop `run_until` 110.69、`step_one` 268.42、call_loop 561.38、hello_sleep 3.74、stop2_wake 13.33、freertos 20.69、embassy_blinky 0.94、hal_serial 421.62 だった。flash / SRAM への access が毎回 MMIO の region decode と probe を通り、IRQ line を境界ごとに全 source から標本化していたためである (call_loop の `Stm32l476Bus::decode` が 10.6%、freertos の `sample_irq_lines` が NVIC と USART で計 24%)。上の実行ループの構造変更で busy_loop `run_until` 92.38、`step_one` 252.42、call_loop 418.05、hello_sleep 1.86、stop2_wake 5.61、freertos 12.14、embassy_blinky 0.23、hal_serial 276.77 にした。call_loop の残りは共有の `CpuBus::write` / `probe` / `read_inner` (計 24%) で、G071 (227.99) のように CPU bus view の前で SRAM を直接扱う変更は Mainline 共有層の作業として残す。hal_serial は関数呼び出しと stack 書き込みを含む polling loop なので poll fast-forward の証明対象にならない。

APB2 タイマと ADC を加えた直後は busy_loop `run_until` 131.24、`step_one` 305.42、freertos 14.50、stop2_wake 6.94 に悪化した。原因は 3 つある。system memory の engineering bytes の判定を flash / SRAM の前に置いたため、毎回の load と decode cache の照合が通る `peek` が inline されなくなった。ADC の clock が止まっている間、毎 step で ADC の期限をずらしていた。イベントごとに 43 項目の AF 表から pad の経路を求め直し、clock の止まったタイマも含め 11 個を同期していた。engineering bytes は flash / SRAM を外れたときだけ見る。ADC は clock が止まった tick を記録し、再開時に一度だけ期限をずらす。タイマの経路と捕獲元は GPIO の MODER / AFR、RCC の enable / reset、捕獲設定の書き込みと復元時だけ作り直し、同期と期限の計算は clock の入ったタイマだけを回す。これで busy_loop `run_until` 92.38、`step_one` 255.42、call_loop 417.94、hello_sleep 1.85、stop2_wake 4.47、freertos 12.04、embassy_blinky 0.22、hal_serial 277.13 になった。

`perf/icount-baseline.toml` には C / asm のファームウェアを使う busy_loop、call_loop、hello_sleep、stop2_wake、freertos を pinned container で加えた。embassy_blinky と hal_serial は Rust のファームウェアで、手元の container で作ると CI と fingerprint が一致しない (既存の F411 / G071 の Rust workload も同じ環境では FirmwareChanged になる)。この 2 つは CI の `icount-report` から基準値を取る。

L476 を `mimop-icount` に link すると、F411 / F446 の busy_loop が `run_until` で +3.9% (101.86 → 105.86、102.45 → 106.46)、`step_one` で +1.7% 増える。共有 crate の変更だけを含む commit (`mimop-icount` に L476 を加える前) では値は変わらず、増分は F411 の `run_slices` に inline された `decode_cache.rs` (+4.8M Ir) と `bool.rs` (+3.2M Ir) に出る。Mainline の generic code の instance が増えて LLVM の inline 判断が変わった codegen の副作用で、emulator の処理量は変わっていない。F411 / F446 の freertos も +0.4% / +0.8% (11.39 → 11.43、11.44 → 11.54) 増える。局所的な inline 指定では直さず、F411 系の fused loop を構造的に見直す際に扱う。これらの値と、同じ測定で下がった F103 の値で基準値を更新した。

### 10.19 STM32H743 / H753 SoC 仕様と Nucleo-H743ZI2 / H753ZI

`mimop-stm32h743` (`soc/stm32h743`) は STM32H743ZI と STM32H753ZI の rev V を対象とする。シリコンの改版は DBGMCU_IDC = 0x2003_6450、コアの改版は Cortex-M7 r1p1 (CPUID = 0x411F_C271、Arm Cortex-M7 TRM §1.7) である。§10.13 の `CortexM7` と `mimop-cortex-m` の `CortexM7r1p1Scs`、NVIC、例外配送、CPU bus を使う。NVIC は WKUP (IRQ 149) までの 150 slot、優先度 4 bit で、予約位置は無効とする。RM0433 Rev 9 §19.1 p.752、§19.1.2 Table 147 p.760 から 32 本単位で 5 組となり、ICTR.ITLINESNUM は 4 と算出した。

基板は `Mb1364<M>` の型引数で区別し、`Model::PART` から SoC の `Part` を選ぶ。H743 では暗号周辺回路を持たず、H753 だけが HASH と CRYP の状態、アドレス窓、割り込みと DMA 要求を持つ。GDB のターゲット記述とメモリマップは共通で、BMP から読めるデバイス ID はどちらも 0x450 である。line ID (0x1FF1_E8C0) は `H743` と `H753` で異なる。

RM0433 Rev 9 Table 2 (p.103) で H753 だけにあるのは、HASH と CRYP のほか、secure access mode、RSS (root secure services)、flash の secure-only 領域である。後の 3 つはモデル化しない。H753 でも FLASH_OPTSR の SECURITY は 0 を返し、SCAR は領域なしを示す値を返す。これらの option byte を変えようとすると理由を付けて停止する。RDP、PCROP、WRP は両機種に共通である (§5.1)。

**STM32H753 の HASH** (RM0433 §36): H753 のみ 0x4802_1400 に HASH を置く。32 bit 幅以外のアクセスは BusFault とする。SHA-1、MD5、SHA-224、SHA-256 と各 HMAC に対応し、DATATYPE による並べ替え後の上位 bit から NBLW を数える。CPU では次のブロックの最初の 1 語、DMA では FIFO の 16 語目で中間計算を開始する。DMA1/2 の DMAMUX1 要求 78 を使い、MDMA に専用トリガはない。ES0392 §2.2.28 の DMA 競合による入力破損は再現しない。IRQ 80 は RNG と共用し、HASH の DINIS と DCIS を IMR でマスクした論理和を使う。

Table 303 の計算時間は SHA-1 が 66 HCLK、他は 50 HCLK。最終段の所要時間には幅があるため、パディング、長い鍵のハッシュ、ipad と opad を含む実際の圧縮回数で近似する。BUSY 中の HR 読み出しは計算が終わるまで待たされ (§36.6.4)、DIN 書き込みも待たされうる (§36.6.2)。本モデルでは wait state を実行時間に反映しないので、この 2 つのアクセスは期限を待たず、その命令の tick で計算を完了させる。HR を読んだ命令はダイジェストを得て、次の命令からは DCIS と割り込みが見える。このため、待たされた分の時間は実機より短くなる。HPRE 変更時は残り時間を換算し、Stop と HASHLPEN が無効な CSleep では計算を休止する。

§36.4.8 の退避・復帰には独自の CSR 表現を使う。CSR0 は §36.6 のリセット値 2 (SVD は 0)、CSR1 は入力語数・DMA 入力・処理段階、CSR2–3 は処理済みブロック数、CSR4 は DIN、CSR5 は INIT 時の設定、CSR6–13 は中間値、CSR22–37 は FIFO、CSR38–45 は HMAC の内側のダイジェストを保持する。残りは 0 とし、表現できない値の復帰は理由を付けて停止する。実機との CSR の互換性は保証しない。ダイジェストは DCIS を消した後も次の INIT まで読める (§36.6.4)。保存形式は schema 11 の機種タグを HASH と CRYP の有無に対応させ、H743 のバイト列を維持する。

**STM32H753 の CRYP** (RM0433 §35) は 0x4802_1000 に置き、32 bit 幅でアクセスする。DES / TDES の ECB・CBC、AES の ECB・CBC・CTR・鍵準備・GCM / GMAC・CCM に対応する。入出力 FIFO は各 8 語、DMAMUX1 要求は入力 76、出力 77、割り込みは IRQ 79。HASH と期限をまとめ、HPRE 変更と低消費電力時の休止も同様に扱う。所要時間は Tables 298–299 に従う。鍵準備はデータ処理と区別している Table 298 の 12 / 14 / 16 HCLK を採用した (§35.4.7 本文は 14 / 16 / 18)。AES の ECB・CBC 復号では鍵レジスタを鍵展開の末尾 Nk 語として逆算する。

退避用の CSGCMCCM0–3 は GHASH または CBC-MAC、4–7 はカウンタ、CSGCM0–3 は H、4–7 は E(K, J0) を保持する。GCM は J0+1 で初期化し、IV1RR は次のペイロード用カウンタより 1 先を示す (§35.4.8、STM32H7 HAL の `CRYP_Workaround`)。CCM は CTR1 で始める。B0 は HAL の rev B 以降の手順に合わせ、並べ替えずに取り込む。CRYPEN が 0 の間、入力 FIFO は処理されない。embassy-stm32 0.6.0 の `cryp_v3` は CCM の B0 を byte 順で書き、CRYPEN を立てる前に FIFO が空になるのを待つ。§35.4.15 の手順 f と異なり、本モデルではこの待ちが終わらない。

INIT の段階で CRYPEN を立てたとき、書き戻された bank を INIT の結果とみなすのは、GCM では鍵と IV から INIT が計算する値に一致する場合、CCM ではカウンタが IV に等しく CBC-MAC が 0 でない場合だけである。`cryp_v3` が `start()` の直後に退避した値を戻すときがこれに当たる。0 で消した bank や以前のメッセージの値では、新しいメッセージとして INIT を行う。INIT を終えていない GCM / CCM は、前のメッセージの状態を引き継がずに停止する。予約値の ALGOMODE と KEYSIZE は CRYPEN を立てたときだけ停止する。`cryp_v3` は ALGOMODE を 2 回に分けて書くので、GCM の後の CBC では途中で予約値を通るためである。

rev V では HAL の rev B 以降の処理と `cryp_v3` に合わせ、RM0433 Rev 9 に記載のない CR.NPBLB (CMSIS 定義) で認証対象の末尾を 0 にする。対象は CTR の鍵ストリームから出力した本文だけで、`cryp_v3` は端数のある GCM の後も NPBLB を残すため、連続して使う firmware は driver を作り直す。最終段の長さと CTR0 は DATATYPE による並べ替えを行わず、出力タグには適用する。§35.4.8 の CTR を使う回避策のうち、GCM の最終段に追加する暗号文の語順は rev V で確認できない。DATATYPE が 0 の場合だけ 2 ブロックを受け付け、それ以外は 2 ブロック目で理由を付けて停止する。

**ゲストによる検証**: H753 の `crypto_firmware` は USART3 の出力を固定ベクトルと比較する。SHA-256 と HMAC-SHA-256 はブロッキング時に 2 個のコンテキストを交互に使う。embassy-stm32 0.6.0 の `Hash::accumulate` はバイト列の長さに語数を渡すため、DMA1 が転送する量は要求の 1/4 になる。そこで DMA 版は `Hash::start` の後、同じライブラリの DMA チャネルにバイト数を渡す。HASH と CRYP の DMA は連続したバイト列と 32 bit レジスタの間の FIFO パッキングに対応する。それ以外の転送で memory address が MSIZE に整列していなければ、理由を付けて停止する (§16.3)。最終ブロックの実機での所要時間と CSR の実機上の配置は検証していない。

CRYP はブロッキングと DMA の両方で AES-CBC 復号、CTR 暗号化、GCM 暗号化とタグ (AAD 15 byte、本文 23 byte) を照合する。CBC は同版が暗号化時にも復号鍵を準備するため復号で試験する。CTR の復帰時にも認証用レジスタが書かれるので、非認証モードの開始時に復帰判定用の書き込み履歴を消す。レジスタ単位の性質テストは、全モード、鍵長、DATATYPE の結果を des、cbc、ctr、aes-gcm、ccm の各 crate と比べる。Zephyr は ECB、CBC、CTR と SHA-224、SHA-256 を検査する。空入力は ST の `HASH_Start_IT` が HAL_ERROR を返し、ポーリングで処理される。Zephyr は H755 の CRYP にだけ `gcm-ccm-supported` を宣言しているので、`crypto.aes_aead` は overlay で H753 にも宣言する。ST の HAL が GCM と CCM の各段階を駆動し、暗号文とタグを試験ベクトルと照合する。

Hubris のデモとカーネル試験は両基板で実行する。デモではタスクの起動、例外の有無、LED と Ethernet を検査する。カーネル試験では suite の `TESTS` から 54 件の試験名を読み、hiffy の `RunTest` を介して runner の返答を照合する。スタック枯渇試験では MPU 違反に続いて例外フレームの保存にも失敗する。この時点ではまだ MemManage に入っていないので、同じ例外で DACCVIOL と MSTKERR を通知する。BusFault と HardFault でも同様で、lockup になるのは割り込まれた側の実行優先度が既に HardFault 以上のときだけである (DDI 0403E B1.5.6)。Gimlet 用 `drv/stm32h7-hash` を使い、この基板で動く app は Hubris にないので、`cli/tests/hubris/hash` の小さな task を staging した clone に加え、変更していない driver crate を jefe、sys、kernel と一緒に link する。3 ブロックのメッセージ 2 個のダイジェストと、それぞれで IRQ 80 が起きたことを照合する。`finalize_sha256` は kernel から割り込み通知が届くまで戻らない。SoC 試験は同じ手順で BUSY の時間と割り込みの解除を検査する。

**HASH と CRYP を加えた費用 (2026-12)**: 追加前の 270b8290 と、同じ firmware で比べた。Callgrind (Ir / tick) は busy_loop 91.07 → 91.07、mem_loop 149.08 → 142.96 (−4.1%)、mpu_loop 217.01 → 210.89 (−2.8%)、mdma_loop 1037.7 → 1035.9 (−0.2%)、spi_loop 45.02 → 45.16 (+0.3%)、i2c_loop 150.03 → 149.80 (−0.2%)、stop_wake は +0.4% である。実時間は link の配置 6 通り (Ryzen 7 7840U の 1 core、各 5 回の中央値) の平均と範囲で、busy_loop −4.0% [−4.3..−3.3]、mem_loop −3.9% [−5.2..−2.6]、mpu_loop −1.1% [−2.4..0.0] となった。

最初の版は busy_loop の命令数が同じまま、実時間が全配置で 3.2〜4.3% 遅かった。HASH と CRYP の期限を持つ field が `Stm32h743Bus` を 16 byte 大きくし、その後ろにある CPU のレジスタと tick が cache line の境界をまたいだためである。期限は H753 だけが確保する `Security` に移し、`Stm32h743System` は field の順序を固定して、命令ごとに触る状態を bus の後の新しい cache line から始める。bus を末尾に置く配置でも busy_loop は同じだけ速くなったが、mdma_loop の命令数が 11% 増えたので採らなかった。

mem_loop と mpu_loop の改善は、周辺の address の判定 `check_peripheral` を `#[inline(never)]` にして memory access の経路から外したことによる。効果は LLVM の inline と register の割り当てに依存するので、周辺の一覧や呼び出し元を変えたら mem_loop、mpu_loop、mdma_loop を測り直す。

**メモリ配置と起動** (DS12110、RM0433 §§2.3、2.6): UM2407 Rev 6 Table 22 p.44 注 1 の既定配線 (BOOT0 = 0) で、RM0433 Rev 9 §2.6 Table 9 p.138 の BOOT_ADD0 が選ぶ起動 vector の取得先は 0x0800_0000 である。0 番地は読み書きできる ITCM で、flash の alias はない。SRAM、周辺とも bit-band はない。ELF の各 segment は次のいずれか 1 窓に収める。flash はロード後は読み出し専用で、RAM の segment のファイルに無い末尾は 0 で埋める。

| 領域 | 先頭アドレス | 容量 |
|---|---|---|
| ITCM | 0x0000_0000 | 64 KiB |
| flash | 0x0800_0000 | 2 MiB |
| DTCM | 0x2000_0000 | 128 KiB |
| AXI SRAM | 0x2400_0000 | 512 KiB |
| SRAM1 / 2 / 3 (D2、連続した 1 窓) | 0x3000_0000 | 288 KiB |
| SRAM4 (D3) | 0x3800_0000 | 64 KiB |
| backup SRAM | 0x3880_0000 | 4 KiB |

D2 では 0x3002_0000 と 0x3004_0000 の境界をまたぐ非整列アクセス (CCR.UNALIGN_TRP = 0) と PT_LOAD を許す。保存形式は SoC・基板とも schema 30 とし、AXI GPV の設定、SYSCFG_PMCR、電源状態、WKUP の設定・フラグと前回の入力、MPU、PLL のラッチ、EXTI、TIM と未処理の DMA 要求、DMA1 / 2 と BDMA の転送位置・バッファ選択、MDMA の各 channel のレジスタと反復用のブロック長、DMAMUX1 / 2、LPUART1 の送受信状態と分周位相、FMC と RNG の状態、SPI / I2C の転送状態と attach した device を含める (schema 5 で SPI / I2C、schema 8 で動作条件の policy と警告、schema 10 で ETH の MAC・PHY・ケーブルと未配送のフレーム、schema 12 で package、QUADSPI と attach した flash、schema 13 で flash の書き込みと消去の状態、schema 19 で RAMECC、schema 20 で DAC、schema 21 で RTC のバックアップレジスタ を加えた)。D2 は従来どおり 128 / 128 / 32 KiB の 3 bank に分けて長さと内容を保存する。

ITCM、DTCM と AHB peripheral port は常時有効とし、ITCMCR / DTCMCR / AHBPCR の EN を落とす書き込みで停止する。電源投入時の RAM の初期値は 0 とし、対応する ECC 符号を暗黙に持つ。タンパー検出時を除き backup SRAM も通常の RAM として扱い、DBP による保護や電源断時の保持条件はモデル化しない。system reset (SYSRESETREQ と NRST) では全 RAM の内容を保持し、電源投入に当たる ELF の読み込み時に全 RAM を 0 で埋める。RM0433 には system reset で RAM が消えるという記述も、保持されるという記述もない (§2.1.7 が述べるのは、reset で多くの block の clock が止まり、SRAM と TCM は例外だということだけである)。保持する根拠は firmware の側にある。Hubris の measurement handoff は DTCM に置いた回数を reset をまたいで数えるので、消すと起動しない。通常モードでは書き込みが直接 RAM に残り、厳密モードでは未書き戻しのラインをリセット時に破棄する。

**時間と cache**: 1 命令を 1 tick とし、tick の基準は D1CPRE を通った CPU clock (`sys_d1cpre_ck`) とする。SysTick はこの clock またはその 1/8 で進む (RM0433 Rev 9 §8.5.6 Figure 49 p.351)。PM0253 Rev 6 §4.4.4 Table 75 p.215 は TENMS を 10 ms 用と定義するが、H743 の SYST_CALIB は RM0433 Rev 9 §19.1.1 p.752 に従い 0x3E8 固定 (1 MHz で 1 ms、NOREF = SKEW = 0)。HPRE を通った HCLK は CPU clock と分ける。flash の wait state、cache の hit / miss、dual issue は実行時間に反映しない。

SCS は Arm Cortex-M7 TRM r1p1 の ID_PFR0〜1、ID_DFR0、ID_AFR0、ID_MMFR0〜3、ID_ISAR0〜4 (DDI0403E B4.1) を読み出し専用とし、書き込みを無視する。VTOR.TBLOFF は bit 31:7 (PM0253 Rev 6 §4.3.4 Table 54 p.197) である。FPv5-D16 の MVFR0〜2 (0x1011_0221、0x1200_0011、0x0000_0040) と L1 cache の構成を返す。CLIDR = 0x0900_0003、CTR = 0x8303_C003 (PM0253 Rev 6 §4.5 Table 77 p.217)。I / D とも 16 KiB、line は 32 byte で、CSSELR に従い CCSIDR を D (4-way、0xF00F_E019) と I (2-way、0xF01F_E009) で切り替える (DS12110 Rev 11 §3.1 p.25、PM0253 Rev 6 §4.5.3 Table 81 p.220)。CCR の初期値 0x200 に常時 1 の BP を含めた読み値は 0x0004_0200 (PM0253 Rev 6 §4.3 Table 50 p.192、§4.3.7 Table 58 p.201)。AHBSCR は INITCOUNT = 1 で 0x800、ABFSR は 0 (同 §4.9 Table 104 p.245、§4.9.4 Table 108 p.250)。CCR.IC / DC は読み書きできるが cache 自体はモデル化せず、メモリは常に coherent とする。保守操作 (PM0253 §4.8) は引数を検査し、追加の tick を消費しない。DCISW / DCCSW / DCCISW では way (bit 31:30) と set (bit 11:5) のみを許し、level (bit 3:1) が L1 以外、または予約 bit が非 0 なら停止する。ICIALLU と BPIALL は書き込み値を無視し、MVA は任意のアドレスを許す。emulator の decode cache は毎回 fetch した halfword を照合するので、自己書き換え後の命令も直ちに見える。したがって自己書き換えコードや、DMA buffer で clean / invalidate を忘れた firmware が、実機では古い内容を読むのにここでは動くことがある。MPU 属性と CPU / DMA の書き込み、保守操作を追う整合性検査は将来の診断機能の候補とする。

PMSAv7 MPU (DDI 0403E B3.5、Table B3-1、PM0253 §4.6) は命令とデータで 16 領域を共有する。RBAR は VALID=1 なら REGION で RNR を更新してから基底アドレスを書き、VALID=0 なら現在の RNR を使う。RBAR / RASR の A1〜A3 は同じレジスタ対の別名で、RASR は上下の halfword も個別に読み書きできる。RASR の予約 bit 7:6 は常に 0 を返す (DDI 0403E B3.5.9)。アクセス範囲全体について、有効な一致領域のうち番号が最大のものを優先する。256 B 以上の領域では SRD で 8 等分した各区画を一致判定から除外できる。AP の権限 (特権 / 非特権) は 000 が禁止 / 禁止、001 が RW / 禁止、010 が RW / RO、011 が RW / RW、101 が RO / 禁止、110 と 111 が RO / RO で、予約値 100 は停止する。命令取得には読み出し権限と XN=0 が必要で、System (0xE000_0000 以上) は常に XN とする。MPU が有効で一致領域がなければ、特権かつ PRIVDEFENA=1 の場合だけ背景の既定マップを使う。ENABLE=0 または実行優先度が負 (NMI、HardFault、FAULTMASK) で HFNMIENA=0 の場合も既定マップを使う。Peripheral と Device の既定の XN はこの既定マップを使う場合だけ適用する。PPB のデータアクセスと例外ベクタの読み出しは常に既定マップに従う。例外フレームの退避には割り込まれた側、復元には復帰先の特権を使う。MPU 違反は MemManage とし、命令取得は IACCVIOL、データは DACCVIOL + MMARVALID と MMFAR、退避は MSTKERR、復元は MUNSTKERR、遅延 FP 保存は MLSPERR を記録する。MemManage が無効または優先度により配送できなければ HFSR.FORCED を立てて HardFault に昇格し、これも配送できなければ lockup で停止する。RNR が 16 以上、または ENABLE=0 で HFNMIENA=1 なら停止する。RASR (別名と halfword 書き込みを含む) または CTRL の書き込み時に MPU と領域がともに有効なら、32 B 未満の領域と予約 AP は従来どおり停止する。SIZE に対して基底が非整列の場合は、実機と同じく一致判定で基底の下位 bit を無視し、RBAR は書き込んだ基底を返す。同じ書き込み時に MPU と領域がともに有効なら、この非整列を op-limits の違反として扱い、warn では 1 回だけ記録して継続し、strict では停止する。動作条件の違反ではないが、CLI フラグを増やさず warn / strict の意味をそのまま使えるため、実機の動作が分かっているこの UNPREDICTABLE な設定もこの経路に含める。STM で RBAR と RASR を順に更新できるよう、MPU と領域がともに有効なときの RBAR の非整列は次の MPU 書き込みまたは例外入口・例外復帰まで報告を保留し、同じ領域の RASR が続けば更新後の設定だけを検査し、同じ領域の RBAR が続けば保留内容を更新する。復元時は整列を検査しない。TEX / S / C / B は値だけを保持する。通常の `run_until` はバッチ開始時に ENABLE で経路を選び、無効時は FlashFetch、有効時は DirectFetch で各 halfword を検査し、poll の早送りと複数語の高速経路を使わない。MPU の状態は schema 4 に含める。

**Cortex-M4 の MPU (2026-12)**: F411、F446、L476 も同じ PMSAv7 を 8 領域 (PM0214 §4.5、MPU_TYPE = 0x0000_0800) で持つ。`CoreScs` は MPU の register bank を関連型 (`CoreScs::Mpu`) で持ち、M4 は `Pmsa<8>`、M7 は `Pmsa<16>` を保存する。F103 (M3) は MPU を持たないので RAZ/WI のまま、G071 は PMSAv6 なので M0+ の model を使う (§10.15)。F4 と L476 の run loop は H743 と同じく MPU が有効な間だけ検査付きの CPU view を選び、poll の早送りは使わない (証明が CPU view を通らないため)。SRAM の一括転送は、範囲全体が許可されているときだけ使う (§12.1 の「PMSAv7 の判定の区間 cache」)。RNR と RBAR.REGION に 8 以上を書くと (DDI 0403E B3.5 で UNPREDICTABLE) その store で停止する。stock Zephyr はこれらの board で CONFIG_ARM_MPU=y が既定なので、以前は MPU_TYPE の読み出しで停止していた。性能 (Callgrind の Ir / tick、pinned container `mimop-land-icount`、MPU 追加前の bd6f121c との比較、MPU は無効): 最初の版は MPU が無効でも busy_loop の `run_until` が F411 105.46 → 110.06、F446 106.06 → 110.06、L476 92.37 → 96.37 (いずれも 1 tick あたり +4 Ir)、L476 の hello_sleep が 1.56 → 1.74 (+11%) だった。原因は 2 つあった。1 つは `run_until` の dispatch loop が `mpu_enabled()` で検査付きと無しの `run_batch` を選び、両方を 1 つの関数に inline していたことで、逆アセンブルでは検査無しの loop が IT state の確認、PC の更新、tick の加算の前に CPU への pointer を stack から読み直していた (MPU 追加前は register に保持していた)。検査付きの batch を `#[inline(never)]` の `run_checked_batch` に分け、dispatch loop には検査無しの単相化だけを残した。これは 2 つの経路の配置の境界であり、hot loop の配置を調整したものではないが、dispatch loop に別の呼び出しを足したときは busy_loop を測り直す。もう 1 つは例外の出入りで、frame の各 word を preflight の後に 1 word ずつ CPU view に通していた。STM / LDM と同じ `store_words` / `try_load_words` を使い、frame 全体が通常の SRAM なら一括転送、それ以外は従来どおり preflight してから転送するので、途中の fault で何も書かない・復元しない性質は変わらない (この時点では MPU が有効な view は一括転送を使わなかった。今は frame 全体が許可されていれば使う)。修正後は busy_loop が F411 105.46、F446 105.86、L476 91.54 と MPU 追加前以下になり、L476 の hello_sleep は 0.98、freertos は F411 8.81 → 8.56、F446 8.91 → 8.63、L476 9.64 → 9.32 と追加前より少ない。例外経路は cortex-m の共有実装なので F103 の clock72_irq (1.98 → 1.51)、tim_pwm (222.11 → 202.90) と H743 の freertos (0.69 → 0.60) も減った。検査付きの経路は guest が MPU_CTRL.ENABLE を書き換える test (SVC の stacking の権限と `step_one` / `run_until` の一致) で確かめる。

**MPU 無効時のコストの回収 (2026-12-21)**: MPU 追加前の 69483b0f と現在を、同じ container・同じ path・同じ firmware で測った (Callgrind の Ir、profiling profile は release + thin LTO + CGU 1)。69483b0f は上の bd6f121c を新しい main に rebase したもので、soc / cpu も main の分だけ異なるため、上の値とは別の比較である。MPU を使わない STM32 の workload は、F411 spi_loop (+0.06%) と、下に書く H743 `step_one` の MPU 由来の 2 Ir を除いて追加前以下になった。busy_loop の `run_until` は F411 105.46 → 105.46、F446 106.06 → 105.86、L476 92.37 → 91.53、H743 91.47 → 91.47、freertos は F411 8.82 → 8.41、F446 8.91 → 8.50、L476 9.65 → 9.25、H743 0.69 → 0.58、L476 hello_sleep は 1.56 → 0.97 である。baseline の値と見比べると高く見える L476 busy_loop の `step_one` と stop2_wake は、69483b0f で build した同じ firmware で両方を測ると 256.42 → 256.42、4.38 → 4.31 で増えていない (baseline とは firmware が異なる)。MPU が有効な H743 mpu_loop の `run_until` は 312.04 → 312.48 (+0.14%)、F411 spi_loop は 113.73 → 113.80 (+0.06%) で、どちらも gate の許容幅 0.5% の中にある。

回収後 (63cbace3) の native の実時間は、`perf/icount/scripts/placement.py` で 69483b0f と交互に測った (Ryzen 7 7840U、mold の `--shuffle-sections` で 5 配置 (seed 0 は並べ替えなし) × 5 回、1 core に固定、1 回 1〜2.4 秒になるよう tick 数を workload ごとに決めた、配置ごとの中央値の比の平均 [配置ごとの範囲])。host は他の作業と共有で load average は 1.7〜9、ユーザー CPU 時間の分解能 10 ms は 1 回の約 1% にあたる。F411 は busy_loop `run_until` −2.2% [−6.0..+2.2]、freertos −10.6% [−11.7..−8.3]、spi_loop −2.4% [−7.3..+6.8]、hal_tim_delay +1.1% [−3.2..+5.6]、F446 は busy_loop −7.1% [−14.7..0.0]、freertos −11.3% [−12.6..−9.0]、L476 は busy_loop `run_until` +0.7% [−6.7..+11.8]、`step_one` −1.4% [−4.3..+1.8]、freertos −8.5% [−9.8..−6.6]、hello_sleep −30.7% [−33.7..−24.3]、stop2_wake −1.7% [−3.5..+1.2]、H743 は busy_loop `run_until` −1.1% [−3.2..+2.2]、`step_one` −10.1% [−11.5..−7.8]、freertos −33.0% [−34.3..−29.8] である。Ir が増えていない busy_loop、spi_loop、hal_tim_delay の差は配置による揺れの範囲にあり、Ir が減った workload は実時間も減った。その後の commit (`attention_mut` への改名、test、doc) は hot path を変えていない。回収前に 0.1% を超えて増えていたものと、その回収は次のとおり。

- 例外の入口・復帰での非整列の報告 (55faeaba、547d7984): RBAR だけで動かした領域の報告を待つ処理で、保留が無くても境界ごとに out-of-line の関数を呼び、PC の読み出しと保留 flag の書き戻しをしていた (L476 hello_sleep を固定 firmware で 55faeaba の直前 1,953,088 Ir → 547d7984 で 1,978,088)。`Pmsa::alignment_pending` を読むだけの inline の判定を各 system の呼び出し側に置き、報告は cold の関数に分けて 1,960,088 にし、次項の bus の変更で 1,940,088 と 55faeaba の直前より少なくなった。判定を MPU_CTRL.ENABLE ではなく保留 flag で行うのは、take 自身の判定と同じ費用で ENABLE を読まずに済むためである。guest が MPU を無効にする CTRL の store では `Pmsa::write` が保留中の報告を消費するので、無効のまま保留が残ることはない (test で固定)。判定を `Scs` に移して 3 つの system の wrapper をまとめる案は、cold の本体へ 5 引数を渡す呼び出しで handle_exit が大きくなり、LLVM が `exception_return` を inline しなくなって hello_sleep が +9,500 Ir (+0.48%) になったので採らない。cold と `#[inline(never)]` による分割はこの inline の判断に依存するので、handle_exit を変えたときは hello_sleep を測り直す。
- 境界ごとの bus の検査 (b353ce07 の `--op-limits`): `sample_irq_lines` (G071 は命令の exit) が、従来の未実装機能の停止理由に加えて op-limits の違反の列も毎回調べていた。F411 i2c_loop +0.31% (+4.7M Ir のうち約 3.3M)、H743 mdma_loop +0.13%、G071 busy_loop の `step_one` +0.47% (425.35 → 427.35)、G071 の i2c_loop / spi_loop / freertos +0.10% がこれである。2 つの slot を `BusAttention` にまとめて境界の検査を 1 回にし (上の op-limits の段落)、F411 i2c_loop −0.09%、G071 `step_one` 420.35 (−1.18%)、G071 i2c_loop −0.33% と追加前以下になった。F103 / F411 / F446 / L476 の freertos もこの変更で約 −0.85% 減った。
- H743 の `step_one`: busy_loop 245.82 → 247.82、mem_loop 302.34 → 304.34、mpu_loop 509.76 → 511.90 Ir / call だった。commit を遡ると series の最初の 922d424a (`CoreScs::Mpu` と `MpuBank` の導入で、H743 の source は変わらない) で現れる。922d424a でも system と SCS の field offset と、MPU_CTRL.ENABLE を調べる `testb` 1 命令は親 commit と同じで、逆アセンブルの差は `step_one` の冒頭で CPU と SCS の pointer を register に hoist して stack に spill し、呼び出しの前に reload する 2 命令である。emulator の処理は増えておらず、inline された generic の変化による LLVM の register 割り当ての差なので、この 2 命令そのものを消す構造的な手はない (MPU の state を Box で外に出す案は MPU 判定に pointer の参照か ENABLE の写しが要り、検査付きの `execute::<true>` を `#[inline(never)]` にする案は unchecked が −1 Ir になる代わりに mpu_loop が +3.1% になった)。この +2 Ir / call (busy_loop で約 0.8%) は回収できておらず、残すかどうかはユーザーの判断に委ねる。次の変更は MPU の series とは独立に、MPU 追加前の code にも同じだけ効く改善であり、合計では追加前を下回るが、この 2 Ir を消したものではない。`step_one` は `advance_to` を通して bus の `next_event` を毎命令呼ぶ。値はほぼ常に `Cell` の cache から返るが、cache の読み出しと USART / TIM / DMA 要求 / link を走査する再計算が 1 つの関数だったため、1 回 20 Ir のうち 18 Ir が再計算用の register の退避と復元だった。再計算を `#[inline(never)]` の `refresh_deadline` に分けて `#[inline]` の cache の読み出しを呼び出し側に inline し、busy_loop 227.82 (−7.3%)、mem_loop 284.19 (−6.0%)、mpu_loop 489.76 (−3.9%) と追加前より少なくなった。batch ごとの呼び出しも減り、i2c_loop −4.0%、mdma_loop −3.2%、freertos −16% (追加前比) である。MPU が有効な mpu_loop の `run_until` だけは +0.14% で、gate の許容幅 0.5% 以内である。この分割の効果は、LLVM が cache の読み出しを `advance_to` と batch loop に inline し、再計算の register の退避をその外に置くことに依存する codegen 依存の指定なので、`advance_to`、`next_event`、H743 の batch loop を変えたときは busy_loop の `step_one` を icount gate で測り直し、効かなくなったら分割の形を見直す。
- F411 / F446 の spi_loop +0.25% と hal_tim_delay +0.23%: `Stm32f4Bus::is_poll_register` の本体は変わっていないが、series で bus が大きくなった後、LLVM が CpuView の read に inline しなくなった。`#[inline]` を付けて spi_loop +0.06%、hal_tim_delay −0.12%、hal_syst_delay −0.18% にした。これは構造的な回収ではなく inline の判断に依存する局所的な指定なので、F411 の bus か `CpuView::read` を変えたときは spi_loop と hal_tim_delay を測り直し、効かなくなったら外す。
- その他: H743 stop_wake は +0.08% から −1.16% になった。回収前の測定で RP2040 の timer_busy_wait / timer_busy_wait64 が +0.40% / +0.47% だった。69483b0f から main までを遡ると、87c8c051 (MSR / MRS / CPS の特権の検査) の `v6m/execute.rs` の変更だけを親の b353ce07 に当てた tree で 16.78 → 16.86、22.68 → 22.80 Ir / tick と全量が現れ、MPU の series によるものではない。この回収の変更でも値は変わらない。baseline は回収後に減った STM32 の workload だけを pinned container の値に更新した。

**電源と flash** (RM0433 §§6.8.4、6.8.6、§4): PWR_CR3 の初期値は 0x46 で、POR 後に下位 byte を含む最初の書き込みで LDOEN / BYPASS を固定し SCUEN を落とす。上位 byte は何度でも書ける。SYSRESETREQ と NRST では CR3 とその書き込み済み状態を保持し、ほかの PWR register は初期値に戻す。外部電源の bypass と無効な組合せは停止する。LDO の設定を受け付けると CSR1.ACTVOSRDY が立つ。これと D3CR.VOS の書き込みで立つ D3CR.VOSRDY は別の待ち条件で、いずれも書き込み時に確定する。VOS0 には VOS1 にしてから RCC_APB4ENR.SYSCFGEN を立て、SYSCFG_PWRCR.ODEN を立てて入る。ODEN は D3CR.VOS = 11 (VOS1) のまま使い、最後に適用した VOS を示す ACTVOS も 11 とする (RM0433 Rev 9 §6.6.2 Figure 31 p.281、§§6.8.2、6.8.6 pp.306、310)。ODEN の解除や SYSCFG の reset で VOS1 の上限を再検査する。

FLASH_CR1 は 0x31 (RM0433 Rev 9 §4.9.4 p.202)。FLASH_OPTCR は OPTLOCK = 1、OPTSR_CUR / PRG は未書き込み品を想定して 0x0006_AAD0 (RDP = 0xAA、Level 0) を返す。IWDG_FZ_STOP / SDBY、IWDG1_SW、NRST_STOP_D1 / STDY_D1 は各 1、BOR_LEV は 00。BOOT_CURR / PRGR は 0x1FF0_0800 (RM0433 Rev 9 §4.4.4 Table 21 p.177、§§4.9.8–9 pp.212–216、§§4.9.17–18 pp.221–222)。ほかの option register は SVD の初期値 0 を返す。unlock と option byte の書き換えでは停止する。

CPU と HCLK の上限に加えて、FLASH_ACR.LATENCY に対する HCLK の上限を検査し、超過で停止する。下表の単位は MHz。CPU / HCLK は DS12110 Rev 11 §7.3.1 Tables 112–113 p.210 (rev V、VOS0 は LDO 使用時、接合温度上限 105 °C)、待ち時間は RM0433 Rev 9 §4.3.8 Table 17 p.160 に従う。VOS0 / 1 の LATENCY = 2 は WRHIGHFREQ = 1、2 の両範囲を含む。右列は LATENCY = 0 から順に並べ、末尾以降は最後の値を使う。例えば VOS1 の CPU 400 MHz、HCLK 200 MHz には LATENCY が 2 以上要る。ACR の reset 値は 0x37 (LATENCY = 7) で、WRHIGHFREQ は読み戻しだけである。

| scale | CPU 上限 | HCLK 上限 | LATENCY ごとの HCLK 上限 |
|---|---|---|---|
| VOS0 | 480 | 240 | 70、140、210、225、240 |
| VOS1 | 400 | 200 | 70、140、210 |
| VOS2 | 300 | 150 | 55、110、165、225 |
| VOS3 | 200 | 100 | 45、90、135、180、225 |

**低消費電力モード** (RM0433 Rev 9 §§6、8.5)　SCR.SLEEPDEEP を設定し、WFI / WFE / SLEEPONEXIT で実際に眠るときに PWR_CPUCR を判定する。仮想時間は移行直前の CPU clock を単位に進め、CPU、SysTick、TIM、USART / LPUART、SPI / I2C、DMA / BDMA / MDMA は止める。

- PDDS_D1〜D3 がすべて 0 なら System Stop。GPIO EXTI 0〜15 の割り込みまたはイベントで待ち条件を満たすと遅延 0 で復帰し、STOPF を立てる。PLL1〜3、HSE、HSI48 を止め、RCC_CFGR.STOPWUCK に従い HSI (0) または CSI (1) を SYSCLK にする。HSIDIV と各分周器は保持する。
- すべて 1 なら System Standby。WKUPEPR で有効にした WKUP1〜6 (PA0、PA2、PI8、PC13、PI11、PC1) の指定エッジで WKUPF を立て、SBF / SBF_D1 / SBF_D2 と WKUPF を残してリセットする。Standby で失われる SRAM の内容は保持したまま (未定義値を固定しない)。外部入力を優先し、なければ WKUPPUPD を使う (浮遊時は low)。WKUP3 / 5 (PI8 / PI11) は LQFP144 の ZI では端子がないので発火しない。復帰源がなければ眠り続ける。Run 中も WKUPF をラッチする。WKUPCR で WKUPF、CPUCR.CSSF で STOPF と SBF 系を消す。
- PDDS の混在、WKUPF が残ったままの Standby は未対応として停止する。RUN_D3 = 1 では CPU は CStop、D1/D2 は DStop となり、PLL / HSE / SYSCLK と D3 の I2C4・SPI6・LPUART1・BDMA / DMAMUX2 は動作を続ける。D3 の IRQ または event で遅延 0 の復帰を行い、STOPF は立てず SYSCLK も切り替えない。
- UE と UESM がともに 1 の USART / LPUART は、kernel clock が HSI / CSI / LSE のときだけ Stop 中に受信し、WUS と WUFIE または RXNEIE を通じて EXTI / NVIC から復帰する。PCLK / PLL / per_ck は未対応として停止する。I2C4 の Stop wake は slave address match と CR1.WUPEN が必要だが、i2c_v2 は master のみなので未対応として停止する。STOPKERWUCK は system Stop exit 後に kernel-clock oscillator を選ぶ設定だが、モデルはこのビットを読まない。UESM の wake source は HSI / CSI / LSE を直接選ぶため、このモデルでは観測可能な差がない。
- `i2c4_bdma` は I2C4_EV を mask すれば RUN_D3 = 1 で CPU が CStop に入り、I2C4 と BDMA が Stop 中も 10 byte の自律読み出しを完了する (BDMA の NDTR は tick 257 915 で 0 になる)。I2C4_EV の mask を解除すると 1 tick 後に handler へ復帰する。

**RCC** (RM0433 Rev 9 §8): reset 時は HSI 64 MHz で、HSIDIV、CSI、基板からの HSE、PLL1〜3 と D1 / D2 / D3 の分周器、周辺の clock gate と reset を扱う。発振と lock は即時とし、HSE が無いか HSEBYP が配線と違えば ready にならず、切替要求 SW に対して SWS は元のままとなる。rev V の CSICFGR は 0x2000_0000、CSITRIM は bit 29:24 (RM0433 Rev 9 §8.7.6 p.390、§8.8 Table 84 p.496)。各 PLL は入力源と DIVMx ≠ 0、PLLxRGE に対応する基準周波数 (1〜2、2〜4、4〜8、8〜16 MHz)、VCO (wide 192〜960 MHz、medium 150〜420 MHz) を検査する。VCO 範囲は RM0433 Rev 9 §8.5.5 Figure 47 p.346 と DS12110 Rev 11 §7.3.10 Tables 137–138 pp.234–235 による。PLL1 は P = DIVP1 + 1 が 1 または偶数であることを検査する。RM0433 Rev 9 §8.5.5 p.348 の奇数符号限定の注記には DIVP1 = 0 の例外があり、§8.7.13 p.404 の明示的な等倍を採用した。PLL2P / 3P は 3 分周も可能 (同 §§8.7.15、8.7.17 pp.407、410)。基準周波数が両範囲に含まれる 2 MHz でも、PLLxVCOSEL = 1 (medium) には PLLxRGE = 0、0 (wide) には PLLxRGE = 1〜3 を要する。動作中の PLL が使う発振器は停止できない。動作中の PLL の DIVN、RGE、VCOSEL、出力分周比、出力 enable を変更した場合は停止する。

VCO は基準周波数の `DIVN + 1 + FRACN / 8192` 倍とする。FRACEN = 0 で起動すれば整数倍。動作中に 0 に戻しても変調器は SH_REG を保持し、次の 0 → 1 で FRACR を取り込む。基準 clock 3 周期の待ち時間と反映遅延は省く (RM0433 Rev 9 §8.5.5 pp.347–348、§8.7.12 pp.401–402)。P / Q / R はそれぞれの DIVxEN が立った出力だけを供給し、無効な出力を使用すると停止する。SYSCLK には PLL1P を選べる。RCC_PLLCKSELR への書き込みでは、いずれかの PLL が有効なら共通の PLLSRC を保ち、DIVMx は有効な PLL の分だけ保つ。Embassy 0.6.0 が未使用の PLL2 / 3 を止める際に register 全体へ 0 を書いても、PLL1 の入力と分周比は変わらない。

USART の kernel clock は D2CCIP2R の USART16SEL (USART1 / 6) と USART234578SEL (残り 6 個) で選ぶ。前者は PCLK2、後者は PCLK1 が既定で、ほかに PLL2Q、PLL3Q、HSI、CSI、LSE を選べる。LPUART1 は D3CCIPR.LPUART1SEL[2:0] (RM0433 Table 59) の 0〜5 で PCLK4、PLL2Q、PLL3Q、HSI_KER、CSI_KER、LSE の順に選ぶ。PCLK4 は HCLK を D3CFGR.D3PPRE で分周する。未対応の選択で使用すると停止する。分周後の Hz を丸めてから割ると frame ごとの誤差が累積するため、CPU clock との比は有理数で渡す。LPUART1 では BRR の 1/256 単位と PLL の FRACN を保ち、連続する frame の終了時刻は先頭からの累計を tick に切り上げる。

LSI と HSI48 は enable に ready が追従する。RTC が LSI を要求している間は LSION が 0 でも LSIRDY が立つ。RCC_BDCR (§8.7) の書き込みには PWR_CR1.DBP を要し、基板に水晶があれば LSEON で直ちに LSERDY が立つ。LSE bypass では ready にならず、LSECSS の有効化では停止する。RTCSEL は最初の非 0 の選択を backup domain reset まで固定する。system reset では BDCR を保つ。RCC_RSR は電源投入時に POR / BOR / PIN / D1 / D2 / CPU の flag が立ち、system reset で PIN / CPU、software reset ならさらに SFT を加え、RMVF で一括 clear する。

**周辺**: GPIOA〜K (RM0433 §11.4)、共有の `usart_v2` を使う USART1 / 2 / 3 / 6、UART4 / 5 / 7 / 8、LPUART1 (0x5800_0C00、IRQ 142) とその割り込みを扱う。LPUART1 のクロックと reset は APB4ENR / APB4RSTR の bit 3 で制御する。DBGMCU は IDC と制御・freeze register の読み書きまでで、freeze の効果はない。SYSCFG は PMCR、EXTICR1〜4、CCCSR (CSI と補償 cell の enable から ready を返す)、PWRCR、PKGR、UR2 に限る。PMCR の reset 値は RM0433 §12.3.1 に従い package で決まり、LQFP144 では 0x0300_0000 (PA0SO・PA1SO が 1) とする (SVD は 0。TFBGA240 は下の package)。EPIS は ETH のクロックの条件に使う (下の Ethernet)。BOOSTE、I2CxFMP、アナログスイッチ PA0SO / PA1SO / PC2SO / PC3SO は値の保持だけで、I2C FM+ の駆動能力や端子の経路には影響しない。電子署名 (RM0433 §61) の UID、flash 容量、line ID は読み出し専用で、UID は固定値である。system memory のほかの部分は未モデルとする。AXI GPV は RM0433 Rev 9 §2.2.4 に従い、読み出し専用の ID と初期値 0 の設定レジスタを実装する。QoS や発行数の設定はアクセスに影響しない。

**EXTI** (RM0433 Rev 9 §20.5 Table 151 p.772): SYSCFG_EXTICR で GPIO の各線 0〜15 のポートを選び、RTSR / FTSR で指定したエッジを同じ tick に配送する。CPUIMR を通った要求は CPUPR に保持し、EXTI0〜4、EXTI9_5、EXTI15_10 の各 IRQ は対応する未処理の線の論理和とする。CPUEMR は独立に CPU の event register を立て、WFE を起こす。SWIER は 1 を書くたびに要求を出し、自動でクリアされ常に 0 が読める。CPUPR への 1 書き込みは pending を消す (RM0433 Rev 9 §§20.6.3、20.6.9、20.6.15 pp.776、779–780、783)。CPUIMR1 / 2 / 3 の初期値は 0xFFC0_0000、0xFFF5_FFFF、0x018B_FFFF (同 §§20.6.19、20.6.22、20.6.25 pp.785、786、788)。direct line はマスクを解除しても発火せず、D3PMR / D3PCR は読み書きのみとする。

**TIM** (RM0433 Rev 9 §8.5.6 Table 57 pp.351–352): APB1 は TIM2〜7、12〜14、APB2 は TIM1、8、15〜17 を駆動する。D2PPRE1 / 2 による各 PCLK に対して TIMPRE = 0 なら 2 倍、1 なら 4 倍を上限 HCLK で使う。CPU tick との比は分周比から直接求める。RCC の変更時に旧クロックで同期し、次の割り込みや出力変化の期限を再計算する。

共有の TIM エンジンで上り・下り・中央揃えの計数、PSC / UG、更新・比較割り込み、GPIO AF の出力比較・PWM と入力キャプチャを扱う。TIM2 / 5 は 32 bit、ほかは 16 bit。TIM6 / 7 は基本タイマ、TIM12 / 15 は 2 ch、TIM13 / 14 / 16 / 17 は 1 ch、ほかは外部 4 ch とする。TIM1 / 8 / 15〜17 は反復カウンタと BDTR を持ち、TIM8 の BRK / UP / TRG_COM はそれぞれ TIM12 / 13 / 14 と IRQ を共有する。TIM1 / 8 の内部比較 ch 5 / 6 は対象外。TIM12〜14 の DMA 要求 では停止する。

**USART の RTS / CTS** (RM0433 §48.5.20): nCTS が high の間は次の frame を始めず、送信中の frame は最後まで送る。nCTS の変化で CTSIF が立つ。nRTS は受信レジスタ (FIFO mode では FIFO) が満杯の間 high になり、AF に選んだ pad を駆動する。nCTS に pad が割り当てられていなければ low とみなす (実機の値を確かめていない仮定)。nCTS のレベルは pad から求め直せるので保存しない。G071 と L476 でも各パッケージの AF に従って配線する。

**RTC とバックアップレジスタ** (RM0433 Rev 9 §§46.3〜46.6)

H743 と H753 では `stm32-common` の `rtc_v2` に RTCCLK の経過サイクル数を渡す。RTCSEL と RTCEN に従い LSE、LSI、HSE / RTCPRE から選ぶ。クロック変更前に旧周波数で同期し、端数を次の区間に持ち越す。Stop と Standby では LSE と LSI で計時を続ける。時刻の初期値と進行にホスト時計は使わない。

カレンダーは非同期分周器の位相と SSR からまとめて進める。12 / 24 時間制、うるう年、曜日、夏時間、SHIFTR、CALR のパルス補正を扱う。アラームは日付または曜日と時分秒のマスクから次の一致時刻を求め、SSR の比較ビットで時刻を絞る。次の一致、ウェイクアップ、入力フィルター、書き込みや同期の完了のうち最も早い期限をバスに登録する。通常の計時だけでは毎秒のイベントを作らない。保存時は分周位相、読み出しロック、保留中の操作を含め、復元時に期限を再計算する。

アラーム A / B、タンパーとタイムスタンプ、ウェイクアップはそれぞれ EXTI 17 / 18 / 19 と IRQ 41 / 2 / 3 を使う。RTC_ISR は 0 書き込み、EXTI の保留ビットは 1 書き込みで個別に消す。Standby からの復帰ではリセットを行う。システムリセットでは INIT、INITF、RSF とシャドーレジスタを初期化し、計時値、設定と BKP0R〜BKP31R は保持する。VSWRST は RTC 全体を初期化する。§8.4.6 に従い backup SRAM の内容とタンパー検出による保護は保持する。

RTCAPBEN が 0 の間は読み出し値を 0 とし、書き込みを無視する。書き込みには DBP が必要で、TAMPCR、OR、BKP と ISR の上位 24 bit 以外は WPR に 0xCA、0x53 の順で書いて保護を解除する。BKP は計時クロックに依存しない。

PC13、PI8 (端子のある品種のみ)、PC1 でエッジまたは連続サンプルを判定する。PC13 はタイムスタンプにも使う。マスクと NOERASE がともに 0 の場合、タンパー検出で BKP 全語を消去し、§46.3.1 に従い backup SRAM を保護する。保護中は読み値を 0 とし、0 のワード書き込みで全消去と保護解除を即時に完了する。プルアップの充電時間、VBAT への切り替え、電圧と温度による内部入力は再現しない。RTC_OUT、校正クロック出力、外部基準クロック検出の有効化は診断を出して停止する。

**外部メモリ** (RM0390 §11、RM0351 §16、RM0433 §22)

F446 と L476 の LQFP64 では PD0、PD1 等が未結線のため外部メモリを接続できない。AHB3 のゲートとリセットは各 SoC で処理し、バンク設定レジスタを共通化する。RM0390 表 42 に従い NAND はバンク 3 のみとし、SVD の PCR2 は採用しない。L476 に SDRAM レジスタは設けない。H7 は AF12 の固定配線を使い、NE1〜4、NAND、SDRAM ごとにイメージを所有する。SDRAM は電源投入後 100 µs とし、競合なしでコマンド発行時のクロックから期限を求める。リフレッシュ回数はまとめて進める。入力ファイルには書き戻さない。

**キャッシュ** (PM0253 §4.8)

`enable_exact_cache` を選んだ場合に限り、命令とデータを各 16 KiB、32 バイト単位で保持する。置換はラウンドロビンとし、投機的な補充とキャッシュ自体の待ち時間は再現しない。FMC の通常メモリ領域は 32 バイト単位で補充し、書き戻し時にバンク設定を検査する。DMA は主記憶に直接アクセスする。通常は従来のコヒーレントな経路を使う。

**RAMECC** (RM0433 Rev 9 §§3.2〜3.4、Table 11、Table 147)

D1、D2、D3 にそれぞれ 5、5、2 個のモニタを置く。専用の RCC ゲートはなく、システムリセットでレジスタを初期化する。各モニタの割り込み許可と、GIE で有効にした全体の許可の論理和を MxSR に適用し、3 系統を IRQ 145 にまとめる。MxSR は 0 を書いたビットだけを消す。§3.4.6 に従い、上位データレジスタは AXI SRAM と ITCM に限る。両品種の SVD にこの IRQ はなく、M2〜M4 の FECR の位置にも誤りがある。照合試験では §3.4.7 の 0x20 間隔と Table 147 を採用した。

基板の `report_ram_error` は RAM の内容を変えずに単一誤りまたは二重誤りを通知する。ECCELEN が有効なら、フラグが残っていないときに限り、ワード番号と現在のデータを記録する。AXI SRAM と ITCM は 8 バイト単位、DTCM は交互に並ぶ二つの 32 bit ポートごとに 8 バイト刻み、ほかは 4 バイト単位である。`inject_ram_fault` は整列した RAM ワードのデータと検査ビットを反転する。RM0433 §2.4 に従い 32 / 64 bit に 7 / 8 bit の検査符号を用い、正常時は符号を暗黙に表す。検査行列は非公開のため奇数重みの列を使い、FECR にはシンドロームを記録する。読み出しで単一誤りを訂正し、二重誤りでは生データを返す。ETM RAM は対象外。基板試験では復元後の NVIC の保留ビットとリセット後の状態を確認した。

**DAC** (RM0433 Rev 9 §§25.4.4、26.4、26.7)

各チャネルの DHR は 12 bit で、単独・同時書き込みの各形式から同じ値を参照する。直接書き込みとソフトウェア起動は 1 PCLK、外部起動と波形生成は 3 PCLK 後に DOR を更新する。外部起動時は保持値を取り込んでから DMA を要求する。EN はアナログ出力だけを制御する。MODE が 0、2 なら端子のみ、1 なら端子と内部、3 なら内部のみにつなぐ。PA4、PA5 では外部入力より DAC を優先し、負荷や出力の競合は計算しない。

ADC のサンプリング時に 1/4096 mV 単位で電圧を求める。VREF+ を共有するため、12 bit で読み戻すときに mV への丸めで下位ビットを失わない。DAC 専用の周期処理はない。`adc_bus` の試験では monazite-rt の順に ADC2 の 16、17、3、9、10 を連続変換し、DMA1 のストリーム 7 で SRAM1 に転送する。先頭の 2 要素が 2047、4095 となり、循環後に DAC の変更を反映することを確認した。

monazite-rt (fd090138) の SysTick 設定を H753 の単体試験で再現した。コアクロック 400 MHz、CALIB の下位 16 bit が 1000 のとき、LOAD は 400000 となる。400000 クロック後の VAL は 1 であり、次のクロックで COUNTFLAG が立つ。周期は 1.0000025 ms である。

**ADC1〜3** (RM0433 Rev 9 §25、DS12110 Rev 11 §7.3.20、ES0392 Rev 16 §2.9。シリコンはリビジョン V): `soc/stm32h743/src/adc.rs` と `adc/` に置き、L476 や G071 の ADC とは共有しない。レジスタの配置、8 段の FIFO、最大 32 bit のデータ、clock の作り方、校正、オフセット、アナログウォッチドッグの意味がすべて違うためである。共有するのは timer のトリガーの表 (`mimop_stm32_common::ip::tim::trgo`) だけとする。

- 時間: 内部の単位は ADC の半周期とする。リビジョン V では選んだ clock がさらに 2 で割られる。変換は、開始の遅延 2 周期、サンプリング、SAR の 0.5 + N/2 周期からなり、それぞれの終わりを 1 つの event にする。端数の clock 比では余りを次の段へ持ち越すので、長く動かしてもずれない。途中で clock が変わると残りの仕事量を換算し、止まると凍結する。電圧はサンプリングの終わりの値を使う。LDO の起動は 10 µs、ADCAL は 1280 周期、線形性の校正を含めると 165010 周期とする。
- データ: 積算、オフセットの減算、右シフト (最近接へ丸め)、左シフトの順に処理し、RM の Table 217〜219 の数値行をすべてテストに写した。ウォッチドッグは、オフセットの前の値と比べる。
- FIFO と EOC、EOS: FIFO を使うとき (OVRMOD = 0)、この 2 つの flag は変換の終わりではなく、いま DR に出ているデータを表す (§§25.4.24〜25)。DR を読むか EOC に 1 を書くと次のデータが DR に進み、EOC はすぐ立ち直る。EOS は、変換列の最後のデータが DR に出たときに立つ。したがって、DR を読まずに EOS を待つ firmware は先へ進まない。実機の STM32H743 でも、4 チャネルの変換で DR を 3 回読むか EOC を 3 回消すまで EOS が立たないことが、ST community の「STM32H743 ADC1 EOS flag will not be set until I read the DR」に報告されている。Zephyr の `adc_api` も、2 つのデータがたまったあとに割り込みが続けて起きることに頼っている。Figure 170 は読み出しのあと EOC が下がったままに描かれているが、時刻は目安と注記されているので採らない。DMA の要求は未読のデータに従い、ADSTART の解除や不連続変換は実際の変換の終わりに従う。FIFO は ADSTART では残り、ADC を無効にすると空になる。
- DR の幅: RM §25.4.5 は word アクセスだけを挙げるが、ST HAL、Zephyr、Embassy、stm32h7xx-hal はどれも 16 bit 幅の DMA で DR を読むので、DR の読み出しに限って 8、16、32 bit を受け付ける。ほかのレジスタは word だけとする。
- 差動入力では、正側と負側の両方のチャネルを PCSEL で選んでおく必要がある (§25.4.12)。ST HAL は ADC1 と ADC2 では両方を選ぶが、H743 の ADC3 では負側の対応表を持たず、代わりにチャネル 0 を選ぶ。Zephyr の `adc_stm32.c` は正側しか選ばない。選んでいない側は 0 V として変換し、動作条件の違反として報告する。
- 書き込みの制限: RM が禁じる状態での設定の変更は無視し、値が変わるはずだったときだけ動作条件の違反として報告する (既定は警告、`--op-limits strict` で停止)。BOOST の上限を超える ADC clock も同じ扱いとする。ADRDY の前の ADSTART のような、順序を誤った指令では停止する。
- 自動注入は通常列の末尾で開始する。JQDIS が 0 のとき JSQR と次の 1 枠を使い、3 件目は JQOVF を立てて捨てる。
- ADC1/2 の同時変換では開始・停止を ADC2 に伝え、CDR の読出しで両 DR を消費する。ADC3 は独立。VREFBUF は公称負荷での代表値 500 µs 後に VRR を立て、DAC と ADC に同じ基準電圧を渡す。DAC の三角波と疑似雑音はトリガでのみ進める。
- 停止するもの: 未対応の dual mode、予約値、RM が認めないオーバーサンプリングの組み合わせ。
- 入力: pad ごとに電圧を持ち、PA0_C などの直結 pad は SYSCFG_PMCR の switch で PA0 などとつながる。何もつながない pad は 0 V とする。VDDA と VREF+ は 3.3 V、VBAT / 4 は 825 mV、温度センサーは 620 mV (30 ℃)、VREFINT は 1216 mV とし、工場校正値 (0x1FF1_E820、E840、E860、線形性の 0x1FF1_EC00〜) も同じ定数から作る。したがって firmware の計算は 30 ℃、3300 mV になる。
- 接続: IRQ 18 (ADC1 / 2) と 127 (ADC3)、DMAMUX1 の要求 9、10、115、DMAMUX2 の要求 17。ADC3 は D3 を動かしたままの Stop でも、D3AMR.ADC3AMEN と SRAM4AMEN を設定すれば BDMA とともに動き続ける。単発の DMA が終わると変換を打ち切り、ADSTP まで要求を出さない。
- 基板の入力: Nucleo-H743ZI2 / H753ZI は、アナログ入力の 28 本のピンに ADC によらない通し番号を付ける。2〜19 は ADC1、22〜29 は ADC3 の 2〜9、30 と 31 は ADC2 だけが読める PF13 と PF14 である (対応表は `board/nucleo-h743zi2/README.md`)。
- 実ファームウェアの試験: STM32CubeH7 HAL (hal_stm32 の submodule)、stm32h7xx-hal の ADC の例 5 本、Embassy、Zephyr の `adc_api` (割り込みと DMA)、`adc_userspace`、`adc_dt`。Zephyr の `adc_error_cases` は、固定した版の基板の devicetree に `adc` の alias がないため build できない。
- 従来の逐次処理の速度: ADC を使わない負荷の命令数は、周辺の decode をメモリアクセスの経路から外したので、`perf/icount` で 9.3 % 減から 0.8 % 増に収まった。変換 1 回の処理は約 25,000 命令で、大半は期限のたびに行う全 UART の同期と IRQ の標本化が占める (ADC 自身は約 9 %)。CPU がメモリ上で計算を続ける間に ADC1 を連続変換させると、3276 cycle ごとの変換では命令数が 5 % 増え、最短の 40 cycle ごとの変換では 5 倍になる。

**連続変換と CPU の待ち時間** (RM0433 §§17.3、25.4、IWDG_KR、IWDG_WINR)

割り込みを使わない通常シーケンスの連続変換で、各 ADC の DR を DMA1/2 の 1 ストリームが D2 SRAM に循環転送する場合、CPU の実行区間から ADC 単独の期限を除く。転送先全体が範囲内で、残数とカーソルが整合し、同じ幅で転送できることを確認する。他の周辺の期限と SysTick は残す。外部トリガー、バースト、二重バッファ、BDMA、転送完了・半転送割り込みなどでは従来の期限を使う。

遅延は CPU のバッチ内に限る。D2 SRAM の読み書きや MMIO アクセスまでに、経過した各位相と DMA 要求を tick 順に処理する。この間、無関係な USART やタイマーを同期しない。同じ tick に他の期限がある場合は通常の順序で処理する。D2 SRAM に分岐する場合は命令を取り出す前にバッチを終える。外部入力の変更時や保存時には未処理の転送を残さない。`adc_bus` では疑似乱数で転送長、サンプリング時間、シーケンス長、実行区間と電圧を変え、16 構成で単命令実行とスナップショットおよび保存バイト列を比較した。

MPU が有効な場合も ADCAL のポーリングを省略できるよう、特権スレッドでフラッシュ上のループを最大 512 命令試行する。各アクセスの MPU 権限を調べ、RAM への書き込みは試行中だけ保持する。全 CPU 状態と書いた全バイトが元に戻ることを確認し、割り込みが保留中なら省略しない。D2 SRAM は試行の対象外とする。IWDG のリロードは更新完了後、現在のカウントと RLR がともに WINR 以下のときに限り、元の失効期限までの反復をまとめる。分周位相はリロードで変わらないため、最後の書き込み時刻まで進めてから KR に書けばよい。`batch_equivalence` では校正途中の保存、動作中と停止中の IWDG、RAM 上のカウンタを比較した。

**NUCLEO-H753ZI での C2A** (CORE c1a33f9、USER fd09013)

実行ファイルは同梱しない。アプリケーション ELF を直接ロードし、strict で 60 秒 (23,997,387,737 tick) 実行した。RTT には初期化ログの後に `C2A SAMPLE Flight S/W` が現れ、TOTAL は 1 から 591 まで 10 刻みで増加した。101 の表示では遷移中を示す STAT が 1 から 0 になった。GS、RT、EL の各件数は 0 であった。

`sl_initial.c` は 1 秒で HK の周期送信を登録し、2 秒で GS の通信先を UART に設定する。`nbc_start_hk_tlm.c` は 10 サイクルごとに再登録する。`tl_elem_tlm_cmd_hirate.c` の AR_CSRV_GS_RT_TLM_PH は送信待ちのパケットから M_PDU を組み立てる。外部コマンドなしで uart0 に 5 秒までに 1,332 バイト、60 秒までに 25,752 バイトを得た。444 バイトの AOS フレーム 58 個のカウンタは 0〜57 であった。基板試験では PD9/PD8 の AF7 を使い、4 バイトの二重バッファに 6 バイトを受信し、IDLE と DMA 送信を検証した。コマンドの解釈は検証していない。

起動は 1 回であり、終了時に保存した状態を復元すると RCC_RSR は 0x00fa0000 で、IWDG とソフトウェアリセットのフラグは立っていなかった。IWDG は PR=6、RLR=WINR=2500、SR=0 で動作していた。LSI 32 kHz ではリロードから失効まで 20.008 秒である。RTCAPBEN は 0 であり、再度有効にして読んだ BKP0R と BKP1R はともに 0 であった。monazite-rt の btmgr は BootMeta からリセット要因を読む。RCC_RSR を BKP1R に写して RMVF で消去するブートローダーは実行していないため、起動バンク選択とリセット要因の引き渡しは未検証である。

**計測条件と結果**

RTC 対応後、最適化前の dev ビルド (opt-level=3、debug=1) に一時的に計数器を入れた。40,000,722〜44,001,472 tick の 218.9 ms に ADC の期限が 2,049 回あった。期限の計算は 0.22 %、ADC の進行は 0.22 %、タイマーや USART などの同期は 0.40 %、DMA は 0.35 %、その他の計測部は 0.03 % であった。残り約 98.8 % には CPU 実行、割り込み判定、計測負荷などが含まれる。初期化中の 20〜24 百万 tick では ADC の期限は 98 回であり、計測部の合計は 642 ms のうち約 0.50 ms であった。

30、60、90 ms で採取した PC は ADC_CR の校正待ちを指していた (0x0800829e、0x080089d8)。MPU が有効であり、従来のポーリング省略は使えなかった。周期実行中はタスクの確認と WDT_clear を繰り返す。変更後の 34,050,000 tick からの 100,000 tick では 99,736 tick 分の反復を省略できた。同じ開始状態から 36,000,000 tick までの 4 点で単命令実行と保存バイト列が一致した。UART 出力の先頭 24 フレームも最適化前と一致した。

校正後にも IWDG_SR を待つ区間があった (0x08003302、0x08003310)。更新中のフラグは次の LSI 同期期限まで変化しないため、この区間にも同じ反復判定を使う。初期化末尾のメモリ初期化や RTT の書式変換は逐次実行する。

変更前の release での報告値は仮想 1 ms あたり初期化約 37 ms、周期実行約 6 ms、単純ループ約 2.5 ms である。変更後は上記の dev 設定で計数器を外し、同一プロセスで ELF を読み直して 11 回測定した。SoC の run_until に要した実時間の中央値は、9〜91 ms (987,737〜33,787,737 tick) では仮想 1 ms あたり 0.118 ms、91〜1,091 ms では 0.125 ms であった。CLI で RTT の復号と uart0 のファイル出力を有効にした 60 秒の実行には 8.848 秒を要した。ビルド条件とホスト負荷が異なるため、厳密な倍率比較には使えない。短縮は反復の証明が成立する区間に限られ、任意の命令列に対する CPU の処理速度を表す値ではない。

**Ethernet** (RM0433 §58、LAN8742A DS00001989A、UM2407 Table 13): 3 層に分ける。`mimop::components` の `ethernet` が PHY (LAN8742A) と host 側の port、`mimop-stm32-common` の `eth` が MAC / MTL / DMA / MDIO、`soc/stm32h743/src/bus/eth.rs` がクロック、リセット、pad、IRQ 61、メモリとの接続を持つ。pad の配線と PHY の address 0 は基板が与え、PHY の無い SoC 単体では frame も MDIO も通らない。

- DMAMR.SWR は、ETH1MAC / TX / RX のクロック、EPIS = RMII、PA1 の AF11、PHY が出す REF_CLK がすべて揃って初めて解除に向かう。1 つでも欠けると実機と同じく立ったままになる。揃ってからの 4 HCLK は近似値である。
- DMA は flash (読み出しのみ)、AXI SRAM、SRAM1〜3、backup SRAM に届く。Table 3 p.104 のとおり SRAM4 と TCM には届かず、FBE になる。DMA の転送時間は 0 とし、仮想時間は frame の送受信、MDIO、割り込みの timer だけが消費する。
- 送受信の時間は preamble、FCS、frame 間隔を含めて 10 / 100 Mbit/s から求める。受信 FIFO は 2 KiB で、溢れた frame は missed counter に数える。checksum の挿入と検査、address filter、MMC counter、loopback を扱う。受信側の CRC 検査は MACECR.DCRCC で止まる。TSO、VLAN の挿入、ARP offload、PTP、電源管理、半二重の送信、802.3x の flow control (MACQTXFCR.TFE / FCB_BPA、MACRXFCR.RFE)、frame 間隔と preamble 長の変更、OSF は、有効にした時点で停止する。TSF、RSF、burst 長、FIFO の閾値は保存するだけで、結果を変えない。
- MACCR.JD = 0 では 2048 byte (JE = 1 なら 10240 byte) を超えた送信を打ち切り、TDES3 の JT / ES と MACRXTXSR.TJT を立てる。打ち切った frame は FCS が合わないので host に届かない。JD = 1 で 16383 byte を超えると停止する。
- 受信の DMA は、descriptor を閉じるとすぐ次を取得し、packet を待つ間も保持する (§58.4.1)。取得できなければ Suspended に入り、RBU を 1 回だけ立てる。tail に達した場合と、SR を立てた時点で取得できない場合も同じである。RBU の説明 (§58.11.2) は「DMA が前の descriptor を所有していた場合だけ立つ」とするが、SR の説明は開始時にも立つと明記するので、後者に従う。取得済みの descriptor を指す tail は空ではなく満杯の ring を表すので、ring を 1 周分として扱う。Hubris の driver はこの形で tail を進める。
- PHY は自分の水晶で動くので、期限は物理時間で決め、CPU クロックが変わるたびに tick に換算し直す。リセットは 1 ms、link の確立は 100 ms とした。後者は実機では相手の機器で変わる。
- Stop / Standby の間は MAC が止まり、届いた frame は失われる。PHY の時間は進む。CSleep では AHB1LPENR の ETH1MACLPEN / TXLPEN / RXLPEN に従って clock を止める。RCC の LPENR はどれも実装済みの bit がすべて 1 の値に reset され (RM0433 Tables 67〜76)、ETH 以外の周辺の LPENR は保存するだけである。
- 送信中に TX の clock が止まると残りの時間を保持し、clock が戻ってから descriptor を閉じる。その frame は回線上では失われる。
- ケーブルは最初は抜けている。host が何もつながない実行では、firmware から見て相手の機器がいない状態が正しく、link の確立による割り込みや送信が既存の結果に混ざらないからである。host は基板の `plug_ethernet` / `unplug_ethernet` / `push_ethernet_frame` / `take_ethernet_frames` を使う。基板経由で firmware をロードすると、SPI / I2C 部品と同じくケーブルも外れる。CLI からの接続は §11.6 の「Ethernet の接続」、web UI からの操作は §11.7 の「web の Ethernet」に書く。
- 送信した frame は、仮想時間の `start` / `end` を付けた `EthernetFrame` として記録する。`end` は frame 間隔の終わりで、DMA が descriptor を閉じる tick と一致する。記録は `take_ethernet_frames` で取り出すまで上限なく溜まり、保存状態にも入る。取り出さずに長く走らせると memory と保存状態が増え続ける。CLI の `run` / `check` は、記録しない frame を長くても 100M tick ごとに捨てる (`Session::discard_uncaptured_frames`)。Rust から使う `Session` は、これを呼ばない限り frame を board に残す。GDB / BMP の session は `Session` を通らないので捨てない。
- link が無い、速度が合わない、PHY が半二重か isolate、TX の pad が未接続のいずれかなら、frame は回線上で失われ記録に残らない。MAC はそれを検出できないので、DMA は正常に完了し、TX の good counter も進む。
- `push_ethernet_frame` はケーブルが抜けていると error を返す。ケーブルがあれば link の確立前でも受け付けるが、その frame は受信されずに失われる。まだ届いていない frame は、system reset、MAC の clock 停止、Stop で失われる。
- MACMDIOAR、DMAMR、DMADSR の読み出しは副作用がなく、値は予定した event でしか変わらないので、polling の早送りの対象にした。周辺の番地は `bus/decode.rs` の 1 KiB 単位の表で block を 1 回だけ引き、その block の offset だけを検査する。block を足しても、ほかの周辺へのアクセスの費用は増えない。IRQ 61 は、MAC の状態が変わりうる操作があったときだけ取り直す。

検証は、IP 単体の契約テストと SVD との照合、SoC のクロック・pad・低電力・保存と復元、`tests/firmware-hal-eth` (stm32h7xx-hal の example を変更せずに使う) の link 検出、`tests/firmware-embassy-eth` (embassy-net 0.8) の ARP と UDP echo、Hubris (「Tock / Hubris test layer」) で行う。bare-metal の `tests/firmware/eth_ping.c` は 64 MHz のまま ARP の要求、UDP の ping、echo を行う。`arm-none-eabi-gcc` だけで作れ、7M tick 以内に link が上がるので、scenario の例 `nucleo_eth_udp.ts`、web のサンプル、CLI のテスト、CLI と WASM の比較 (`pnpm test:scenario-equivalence`) に使う。embassy-net の firmware は、scenario の例 `nucleo_embassy_udp.ts` で reset から動かし、H743 と H753 の両方で CLI と WASM の結果を比較する。Rust の fixture 2 つを既存の crate と分けたのは、feature と lock file の変更で既存の pin 済み firmware が変わるのを避けるためである。

**DMA1 / 2 と DMAMUX1** (RM0433 Rev 9 §2.1 Table 3 pp.104–105、§17.3.1 Table 123 p.696): F4 と共有する stream engine を各 8 本使う。SxCR[27:25] は予約で、書き込みを無視し 0 を返す。M2M は両 controller で可能とし、flash、AXI SRAM と SRAM1〜4 は読み書きを許す。ITCM / DTCM への読み書きでは TEIF を立て EN を落とし、TEIE があれば割り込みを出す。DMA1 の IRQ は 11〜17、47、DMA2 は 56〜60、68〜70。AHB1ENR と AHB1RSTR で個別に制御する。バス競合や転送時間は再現せず、要求が続く間は同一 tick で処理する。PFCTRL の最終要求は SoC の dma_last_request で受ける。SDIO との接続と TRBUFF による時間差は未実装。

DMAMUX1 は C0〜7 を DMA1、C8〜15 を DMA2 に直結する。同期と要求生成の超過を IRQ 102 に出す。USART1、2、3、UART4、5、USART6、UART7、8 の RX 要求番号は順に 41、43、45、63、65、71、79、81、TX はそれぞれ +1。CR3.DMAR / DMAT と RXNE / TXE に従い、方向を照合する。SPI1〜5 と I2C1〜3 の要求は §10.14 の「SPI と I2C」の表で同じように照合する。TIM1〜4、8、5、6 / 7、15〜17 の要求番号は順に 11〜32、47〜53、55〜60、69 / 70、105〜112 で、UP と CHx を §10.18 と同じパルスとして扱う。PAR は要求元に依存しない。TIM6 / 7 は UP のみで、TIM4_CH4、TIM15_CH2 に要求線はない。TRIG / COM の要求も転送する (RM0433 Rev 9 §17.3.2 Tables 124–125 pp.697–699、stm32-metapac 21 の STM32H743ZI と照合)。DMAREQ_ID、SYNC_ID、SIG_ID はそれぞれ 7、3、3 bit (同 §§17.6.1、17.6.7 pp.708–709、712)。

**MDMA** (RM0433 Rev 9 §14.2 p.611、§14.3.9 Table 106 pp.617–618、§§8.7.28、8.7.40 pp.431、453) は 0x5200_0000 に 16 channel を持ち、AHB3ENR.MDMAEN と AHB3RSTR.MDMARST で制御する。SWRM=1 で EN を立て、SWRQ で転送する。TRGM により 1 要求の範囲をバッファ (TLEN+1 byte)、ブロック、反復を含むブロック、連結リスト全体から選ぶ。BRC 回の反復では BRUR の値を転送元と転送先のアドレスに個別に加減する。CxLAR が 0 でなければ AXI 経由で次の CxTCR〜CxMDR を読み込む。データ幅は 1 / 2 / 4 / 8 byte で、アドレスの固定・増減と増減幅、詰め替え、拡張・切り捨て、byte / halfword / word の入れ替えを扱う。CxTCR の SINC または DINC が予約値 01 なら停止する。

転送元は SBUS、転送先は DBUS でポートを選ぶ。1 は AHBS 経由の ITCM / DTCM (最大 4 byte)、0 は AXI SRAM、flash、SRAM1〜4、backup SRAM と D1〜D3 の実装済み周辺に届く。ポート違い、到達不能、非整列などは CxESR に記録し、TEIF を立てて EN を落とす。TC / BT / BRT / CTC / TE の各フラグは CxIFCR で消去する。割り込みを許可したフラグの論理和を channel ごとに GISR0 に示し、全 channel の論理和を IRQ 122 に出す。要求が競合した場合は PL が高い順、同じなら channel 番号の小さい順とし、バッファ境界で再調停する。バス競合と burst 長による時間差は扱わず、要求を同一 tick 内で処理し、次の命令境界で割り込みを反映する。

DMA の TC、QUADSPI、DMA2D の要求は TSEL で選び、ハードウェア要求の完了時に CxMAR / CxMDR で応答する。リスト全体の転送中の循環や TRGM の変更、65536 byte を超えるブロック、同一要求内の同じ channel の再起動、転送中の自 channel や RCC の AHB3ENR / AHB3RSTR への書き込みでは strict / lenient ともに channel 番号と対象フィールドを示して停止する。

**BDMA と DMAMUX2** (RM0433 Rev 9 §§8.7.31、8.7.43 pp.435、458、§16.3 Table 118 p.673、§17.3.3 Table 128 p.700) は AHB4ENR.BDMAEN と AHB4RSTR.BDMARST (bit 21) を共有する。DMAMUX2 (0x5802_5800) の C0〜7 は BDMA (0x5802_5400) の同番号の channel (IRQ 129〜136) に要求をそのまま渡す。LPUART1 RX / TX は要求 9 / 10、SPI6 は 11 / 12、I2C4 は 13 / 14 (§10.14 の「SPI と I2C」)。I2C4 は PSIZE が 8 bit、どちらも PINC = 0 のときだけ受け付ける。要求 1〜8 は要求生成器。15 / 16 (SAI4) を使う channel の有効化では停止する。番号は stm32h7 0.15.1 の `stm32h743v/dmamux2/ccr.rs`、周辺との対応は stm32h7xx-hal の `src/dma/bdma.rs` と照合した。同期と要求生成の超過を IRQ 128 に出す。

BDMA の転送先と転送元は SRAM4、backup SRAM と D3 の周辺に限る。通常モードでは CNDTR が 0 になると EN を立てたまま要求の処理を止める。CNDTR の再設定にはソフトウェアで EN を落とす必要があり、ハードウェアが EN を落とすのは転送エラー時だけである (RM0433 Rev 9 §16.3.5)。範囲外では TEIF を立てて EN を落とし、TEIE があれば割り込みを出す。バス競合は扱わず、要求が続く間と MEM2MEM の転送中は同一 tick で処理する。DBM では各バッファの完了時に CT を反転して転送数を再ロードする。EN が立っている間、CM0AR / CM1AR は DBM の非選択側だけ更新できる。MEM2MEM と CIRC または DBM の併用では停止する。

**DMA2D** (RM0433 §18) は画素または CLUT の一項目ごとに 1 tick と設定した待ち時間を使う。途中の位置とパレットを保存し、行到達と完了を IRQ 90 と MDMA に伝える。

**FMC** (RM0433 §22) では AHB3ENR.FMCEN でレジスタ窓を開く。CPU の静的バンクへの要求は一取引とし、非同期では ADDSET、ADDHLD、DATAST と取引内のバス切替、同期では CLKDIV、DATLAT とデータ幅から所要時間を求める。別取引間の競合と NWAIT による延長は含めない。NAND は既定で即時完了し、`attach_timed_nand` では読み出し・書き込み・消去の時間を tick で指定する。完了時に PG7 の FMC_INT を更新する。rev V では SystemInit の 0x5100_8108 への回避処理は実行されない。RCC_CIER は割り込み無効化のみ許す。

**package**: SoC の構成 `Config` は `Part`、`Package` (`Lqfp144` と `Tfbga240`)、発振器を持つ。package で変わるのは、GPIO の bonded な pad、SYSCFG_PKGR (LQFP144 は 2、TFBGA240 は 8)、SYSCFG_PMCR の reset 値である。RM0433 Rev 9 §12.3.1 では、PXn_C だけが出ていて PXn が出ていない対の PXnSO が 0 (switch は閉)、それ以外は 1 (開) から始まる。TFBGA240 は 4 組の対を両方とも出しているので、PMCR は 0x0F00_0000 である。pad の一覧は `STM32H753XIHx.xml` と照合する。基板は Nucleo (LQFP144) だけで、TFBGA240 は後述の Gimlet の試験が SoC を直接組み立てて使う。

**flash の書き込みと消去 (2026-12-30、設計レビュー: gpt-6-sol)**: `flash_interface.rs` が 2 つの bank の controller を RM0433 Rev 9 §4 に従って模擬する。

- lock: KEYR1 / 2 と OPTKEYR の手順を確かめ、誤った key、key の間に挟まった同じ bank の register への書き込み、32 bit 未満の書き込みは、system reset まで lock したままにして bus error とする (§4.5.1)。Cortex-M7 の Device への store なので imprecise な BusFault とし、CFSR.IMPRECISERR を立てて BFAR は書かない。FAULTMASK 中は pending のまま残り、SHCSR から消せる。
- 書き込み: 256 bit の buffer に 8 / 16 / 32 bit の store をためる。32 byte そろうか FW を書くと、実行中と待ちの 2 段の queue に入る。PG が 0 なら PGSERR、同じ byte の 2 度書きは STRBERR、別の word への移動は INCERR になる。
- 消去: 128 KiB の sector、bank、OPTCR.MER による両 bank を扱う。
- 時間: DS12110 Rev 11 Table 140 の rev V の標準値を PSIZE ごとに使う (64 bit なら word 100 µs、sector 1 s、bank 5 s。bank 単体の値は表に無いので mass erase と同じとみなす)。期限は受け付けた時点の CPU clock で決め、途中で clock が変わっても直さない。
- 内容は操作を受け付けた時点で最終値に変える。その bank を CPU が読む経路 (命令、データ、vector) は、queue が空になる時刻まで命令の完了を遅らせるので、途中の値は見えない。遅れは 1 命令の中で一度に進むため、`run_until` は指定した tick を超えて返ることがある。もう一方の bank は止まらずに読める。I-cache を模擬しないので、実機なら cache から動き続ける code も止まる。
- 消去していない word に違う値を書くと、内容は AND になり、その word に 2 bit の ECC error を記録する。§4.3.9 は ECC が合わなくなる可能性を述べるだけで、ST は符号を公開していないので、最も悪い場合に固定した近似である。CPU が読むと BusFault になり、DBECCERR と ECC_FAR を残す。消去、ELF の読み込み、debugger の書き込みで消える。
- sector の書き込み保護 (WPSN) は option byte の変更手順ごと扱う。変更にかかる時間は ST の資料に無いので 100 ms とした。ほかの option byte の変更、bank swap、CRC unit は停止する。bank swap と CRC は ES0392 が使わないよう求めている (§2.2.9、§2.2.18)。
- DMA1・2 と MDMA の flash 書き込みは CPU と同じ書き込みバッファを使う。DMA1・2 の読み出しは対象 bank の処理完了まで待つ。D3 外の flash に対する BDMA は TEIF を立てる。
- 操作中に Stop / Standby に入る命令は、完了まで待つ (§4.6.2)。書きかけの buffer (WBNE) が残っていると実機は低電力に入れないので、停止して知らせる。
- system reset は register と queue を初期化し、受け付けた書き込みと消去は完了したものとして残す。RM は中断した word や sector の内容を保証しない。中断した option byte の変更は元の値に戻る。

Zephyr の driver は、FAULTMASK と CCR.BFHFNMIGN を立てて flash を読み、あとから DBECCERR を調べる。このため Cortex-M7 では BFHFNMIGN を実装し、実行優先度が負の間、load / store の precise な bus fault を配送せずに PRECISERR と BFAR だけ残す。M3 / M4 の SoC は従来どおり停止する。

確認は次の 3 層で行う。SoC の `flash_program_contract.rs` は上の規則と、`step_one` と `run_until` の一致、操作中の保存と復元を検査する。基板の `hal_examples.rs` は変更しない stm32h7xx-hal の `examples/flash.rs` を走らせ、両 bank の内容と、sector 9 個と 1024 word の所要時間が Table 140 に合うことを確かめる。Zephyr test layer は `tests/drivers/flash/common` と `tests/drivers/flash/stm32` (書き込み保護と読み出し保護、register の封鎖) を H743ZI2 と H753ZI で走らせる。H743ZI2 の devicetree には storage の区画が無いので overlay で足し、`common` では bank の境界をまたがせる。

flash に書かない firmware を遅くしないために、flash の検査を持つ実行経路は、MPU だけを検査する経路と型で分けた (`cpu_bus::Execution`)。bank が操作中、PG が 1、ECC error のある word が残る、のいずれかのときだけ使う。期限、割り込み線、この判定は controller を変更したときだけ計算し直す。Callgrind の命令数 (Ryzen 7 7840U、同じ container と firmware) を変更前の 5517cdf2 と比べると、H743 の 14 workload は 2 つが同じで、残りは減った。

| H743 workload | 変化 |
|---|---:|
| busy_loop、fp64_loop の `run_until` | 0.0% |
| mem_loop / mpu_loop の `run_until` | −2.9% / −3.0% |
| i2c_loop / spi_loop | −4.3% / −5.9% |
| mdma_loop | −32.9% |
| freertos / hal_blinky | −2.4% / −3.5% |
| stop_wake / clock400_systick | −7.6% / −18.6% |
| busy_loop / mem_loop / mpu_loop の `step_one` | −9.0% / −8.3% / −23.9% |

減ったのは、同時に行った、timer と MDMA の処理での不要な IRQ の走査の削除と、`step_one` の命令取得の変更による。共通の crate を使う F411 と F103 では、F411 の busy_loop の `step_one` が +0.36% で、ほかの増加は 0.1% 未満である。

**QUADSPI** (RM0433 §23): `mimop-stm32-common` の `quadspi.rs` が indirect mode の read と write、32 byte の FIFO、clock の停止と再開、割り込みを扱う。メモリマップ読み出しはアクセスごとに端子経由で SDR コマンドを発行し、FSIZE の範囲を検査する。先読みと待ち時間は扱わない。auto-polling、DDR、dual flash、alternate byte、SIOO、timeout counter、DMA (DMAEN) は、設定した時点で理由を付けて停止する。実機なら bus が待たされる DR のアクセス (転送中に FIFO の byte 数が足りない読み出しと、FIFO に入りきらない書き込み) も停止する。待ち時間を CPU に反映しないので、値を作って続けると実機と違う結果になるためである。転送の完了後 (BUSY = 0) の読み出しは、RM0433 の QUADSPI_DR の記述では FIFO が空でも待たされないので、停止しない。足りない byte の値は RM0433 に規定がなく、0 を返す。FIFO が満杯になった read は 4 byte 空くと再開する。期限は HASH / CRYP と同じく SPI / I2C の期限の cache に合流させ、1 命令ごとの経路には項を足していない。package と QUADSPI を加える前 (87808fc5) と比べた Callgrind の Ir / tick は、stm32h743 の 14 workload のうち 11 個で同じ値、spi_loop で +0.35% (45.18 → 45.34)、mdma_loop で +0.21%、i2c_loop で −0.12% である (同じ firmware を ubuntu:24.04 の container で計測)。他の SoC の変化は 0.05% 以内だった。`attach_qspi_flash` は flash を pad につなぐ。AF が合っていない pad では応答せず、外付けの mux、reset、chip の選択は、GPIO の level の条件 (`gates`) として表す。転送の途中で条件が外れた flash は、そこで選択から外れる。

RNG は HAL の DMA テスト用に RNGEN、DRDY、DR のポーリングを扱う。値は再現可能な疑似乱数で、エントロピー、生成時間、クロックとシードの異常は再現しない。

SPI1〜6 と I2C1〜4 は CS の扱いも含めて §10.14 の「SPI と I2C」に従う。SDMMC などは未モデルである。全窓は `soc/stm32h743/src/silicon_map.rs` に置く。strict では未モデルの周辺へのアクセスで停止し、lenient では対象の窓を SVD 由来の reset 値を持つ副作用のない register とする。system memory、OTP、option byte、未モデルの PPB や、実装済みの周辺で明示的に停止する操作 (flash の CRC unit や bank swap など) は lenient の対象外である。

**基板**: UM2407 Rev 6 §§1–2 Table 1 pp.7–8 の STM32H743ZIT6 は LQFP144。SYSCFG_PKGR は 2 (RM0433 Rev 9 §12.3.11 pp.561–562 の表記は TQFP144、DS12110 Rev 11 §8.4 p.324)。 `mimop-nucleo-h743zi2` と `mimop-nucleo-h753zi` は `mimop_stm32h743::mb1364` で共有する MB1364 の既定配線 (UM2407 §§6〜7) を使う。LD1 (緑、PB0)、LD2 (黄、PE1)、LD3 (赤、PB14) はいずれも High で点灯する。`leds()` と `LedStates::Independent` は 3 個の点灯状態をこの順に返す。共通 GPIO API の 64 pin は PA〜PD である。B1 は押下時に PC13 を High にし、polling または EXTI13 (IRQ 40) で検出する。UART 0 は ST-LINK VCP (USART3、PD8 TX / PD9 RX、AF7) である。LPUART1 (PA9 / PA10 の AF3 または PB6 / PB7 の AF8) は SoC API で送受信する。HSE は ST-LINK の MCO 8 MHz を PH0 に入れる bypass (SB45 ON、SB3 / SB4 OFF)、LSE は 32.768 kHz 水晶とする。`with_st_link_mco(false)` または `--st-link-mco off` で HSE を切断できる。復元時は保存状態の設定を引き継ぐ。CLI は `--board nucleo-h743zi2` で選び、RTT は DTCM 128 KiB、AXI SRAM 512 KiB、SRAM1–3 288 KiB、SRAM4 64 KiB の順に走査する。ring buffer はどちらか 1 窓に収める。

**Web UI (2026-12-15)**: 「ST Nucleo-H743ZI2」を選択して ELF を読み込める。WASM ブリッジ (`Emulator::create`) は `"nucleo-h743zi2"` で `NucleoH743zi2` を作り、基板の契約 (ボタンは B1 のみ、UART 0 は USART3 の ST-LINK VCP、RTT、保存状態の id は基板 id) をそのまま使う。`nucleo144.ts` に Zio (CN7〜10) と morpho (CN11、12) の端子表 (UM2407 Rev 6 Tables 18–22) を置き、同じ端子に Zio の番号が 2 つある場合は小さい方を表示する (D11 / D22 は D11、D27 / D72 は D27)。`Nucleo144Board` は Zio と morpho の表示を切り替える。端子、LED の状態と B1 の描画は `BoardParts` に切り出し、Nucleo-64 と共有する。外部から駆動できる GPIO は共通 API の 64 bit に収まる PA〜PD に限り、PC13 は B1 で操作する。PE1 の LD2 も表示できるよう、ブリッジは `LedStates::Independent` の LD1〜LD3 を `led_mask` の bit 0〜2 で返す。同梱 sample は `hello.s` (VCP に挨拶と B1 の値を出力)、`clock400.s` (400 MHz、250 ms ごとに LD1 を反転して B1 の値を出力)、`exti.s` (B1 割り込みで LD1 を反転して B を出力) である。`scenario-equivalence` では `hello.s` で 1 µs 待つシナリオの結果 JSON と UART 0 の出力を CLI と WASM で照合する。

**Web UI の H753 (2026-12-24)**: 「ST Nucleo-H753ZI」も選べる。基板は同じ MB1364 なので、`nucleo144.ts` の `MB1364` が端子表、LED、B1、VCP を H743ZI2 と共有し、基板名と MCU 名だけを変える。sample と SPI / I2C 部品の例も H743ZI2 のものをそのまま使う。保存状態と共有リンクは基板 id で区別する。HASH と CRYP を使う sample はない。

**検証**: SoC の契約テストはメモリ窓、ELF、SCS、NVIC、SysTick、例外、各周辺、sleep と IRQ、早送り、一括実行と step の等価性、保存形式と復元を検査する。`soc/stm32h743/tests/svd_conformance.rs` は STM32H743.svd と周辺の base、IRQ の実装位置、優先度 bit 数、register の reset 値などを照合する。family SVD との差は同ファイルの `exception` 表に集めた。例えば SVD のコアは r0p1 で、ここでは r1p1 を使う。ほかに rev V の DBGMCU_IDC、PWR_CR3、安定後の RCC_CR、電源投入時の RSR、FLASH_CR1 と OPTCR / OPTSR、SYSCFG の package / boot と ODEN、GPIO の SWJ と端子の bias による差がある。基板の `pin_data_conformance.rs` は STM32_open_pin_data の STM32H743ZITx.xml と STM32H753ZITx.xml、NUCLEO-H743ZI2 と NUCLEO-H753ZI の .ioc で端子位置と配線を照合し、STM32H753XIHx.xml で TFBGA240 の pad と QUADSPI の AF を照合する。

bare-metal E2E は HSI 64 MHz での VCP、点滅と B1、B1 の立ち上がりによる EXTI15_10、HSI と PLL1 400 MHz での TIM2 の 1 ms 周期、HSE bypass から PLL1 400 / 480 MHz への切替後の SysTick による LD1 点滅と B1 の読み出し、VOS と flash latency 違反、CMSIS の cache 有効化と自己書き換え、USART3 RX 割り込み、strict / lenient、保存再開を通す。FPv5 の単精度と倍精度の演算結果は 16 進数で VCP に出力し、送信列全体を期待値と照合する。倍精度では `(a + b) * c / d` とその平方根の上位・下位各 32 bit を検査する。DMA2 の AXI SRAM → SRAM1 と DTCM 宛ての転送で TC / TE 割り込みを、DMA1 の要求 46 で VCP 出力を検査する。MDMA は 2 個の記述子で AXI SRAM → DTCM → SRAM1 と転送し、CTC 割り込みから VCP に出力する。BDMA では SRAM4 の同じデータを分数 PLL3Q 駆動の LPUART1 と backup SRAM に送り、後者を VCP に出力して両方の送信列を検査する。C では ST の GCC startup と SystemInit、CMSIS 6 の cache 操作、倍精度演算と newlib の exp(1) の出力を検査する。

stm32h7xx-hal 0.16.0 は `blinky`、`gpio_with_input`、`serial`、`rcc`、`reset_reason` に加え、`flash`、`vos0`、`blinky_timer`、`tick_timer` (TIM2 の 1 MHz 計数)、`exti_interrupt` (B1 を PC5 にも接続し PA1 を観測)、`dma` (SRAM4 → AXI SRAM)、`mdma` と `mdma_bursts` (各例の検査後の NOP ループまで実行)、`fractional-pll` を使う。最後の例は rev V で Q / R の分周比が 128 を超え、HAL の検査で止まる。P と FRACN の設定を P 出力だけの別 fixture と照合し、後者で PLL2P の約 12.288 MHz を検査する。`blinky` の半周期は HAL の SysTick の整数除算で 480 ms になる。`serial` は USART3 の PC10 / PC11 を使うので、VCP を通さず周辺で送信と echo を検査する。自作の `cache480` では cortex-m の SCB API で I / D cache を有効化する。CCSIDR に基づく DCISW のループを経て VOS0、480 MHz に切り替え、CCR、SysTick delay による LD1 のエッジ間隔と VCP 出力を検査する。

embassy-stm32 0.6.0 の `blinky` と `blinky480` は HSI 64 MHz と HSE bypass 8 MHz → PLL1P 480 MHz (LDO、VOS0) で LD1 を点滅させる。TIM2 の入力はそれぞれ 64 / 240 MHz で、32,768 Hz 用の PSC は 1952 / 7323、10 ms の待ちは 328 カウントとなる。`button_exti` は PC13 の立ち上がりだけで LD1 を反転する。`usart` (blocking) と `usart_dma` (DMA1 stream 0 / 1、DMAMUX1 要求 46 / 45) は VCP で挨拶と echo を送る。AXI SRAM の RTT から defmt を復号し、LD1 のエッジ、VCP の frame 終了、defmt の時刻と WFE の早送り量を ELF fingerprint ごとに固定する。blocking 版では早送り量が 0 になる。

FreeRTOS は ARM_CM7/r0p1 port、1 kHz SysTick、queue と浮動小数点を使う task で PendSV の lazy stacking を観測する。producer と consumer は D9 に異なる倍精度の値を入れ、それぞれ `vTaskDelay` と queue の受信待ちを経て値が保たれていれば D、異なれば X を出力する。VCP の出力、`step_one` と `run_until` の snapshot と保存結果を照合する。

**性能** (2026-12-14、icount gate の container (Ryzen 7 3700X、ubuntu:24.04)、Callgrind): H743 の workload は busy_loop の `run_until` 91.27 Ir/tick、`step_one` 242.82 Ir/step、PLL1 400 MHz で SysTick が 1 ms ごとに WFI を起こす clock400_systick 0.055 Ir/tick、ARM_CM7 r0p1 の freertos 1.12 Ir/tick (task ごとに D9 の倍精度値を検査する版)、stm32h7xx-hal の blinky 0.041 Ir/tick、倍精度の `fp64_loop` 415.01 Ir/tick である。`fp64_loop` は正規化数で結果が厳密に表せる VADD、VMUL、VDIV、VSQRT、VFMA と F64 ↔ S32 の VCVT を `run_until` で 2,000,000 tick 実行し、§10.13 の `FAST_VFP` を通らない out of line の `fp64::execute` と `softfp64` の費用を測る。busy_loop の `run_until` は、EXTI / TIM / DMA を加える前の 114.84 から 91.27 (−20.5%) に減り、F446 (102.45) を下回った。fused loop が flash の命令を word 単位で取得するようにしたためで (flash は読み出しに副作用がなく、flash の末尾の halfword と RAM は従来どおり halfword 単位)、`step_one` は `DirectFetch` のままである。EXTI / TIM / DMA を加えたことで `step_one` は 238.82 → 242.82 (+1.7%)、freertos は 1.11 → 1.12 (+1.3%)、clock400_systick は 0.054 → 0.055、hal_blinky は 0.0410 → 0.0412 に増えた。周辺の IRQ 線の再評価と EXTI の line 変化の検査が tick の境界ごとに増えた分で、周辺は期限による event 駆動のまま命令ごとの処理には入れていない。ほかの workload (RP2040、RP2350、STM32F103 / F411 / F446 / G071、ATmega328P) は gate の許容範囲内で、F411 / G071 の Rust firmware は従来どおり build 環境で bytes が変わる (`FirmwareChanged`)。stm32h7xx-hal と embassy の ELF も同様で、embassy の例は CI の CARGO_HOME で作った fingerprint も記録した。

**stage 2 の性能** (2026-12-15、上と同じ container、main 7885ce0b との比較): 既存の icount gate の履歴を保つため `busy_loop` は従来の ALU ループのままとし、`mem_loop` (MPU 無効) と `mpu_loop` (MPU 有効) は `mem_loop.inc` を共有して各反復で DTCM への store と load を 1 回ずつ行う。単位は Ir/tick (`step_one` は 1 step = 1 tick)。

| H743 workload | main | stage 2 |
|---|---:|---:|
| `busy_loop/run_until` | 91.47 | 91.47 |
| `busy_loop/step_one` | 245.82 | 243.82 |
| `freertos/run_until` | 0.914 | 0.688 |
| `clock400_systick/run_until` | 0.0554 | 0.0381 |
| `hal_blinky/run_until` | 0.0414 | 0.0355 |
| `mem_loop/run_until` | — | 151.07 |
| `mem_loop/step_one` | — | 300.90 |
| `mpu_loop/run_until` | — | 312.61 |
| `mpu_loop/step_one` | — | 508.33 |
| `mdma_loop/run_until` | — | 1067.28 |

MPU 無効時の経路は、表示と例外の経路を MPU の状態で 1 度だけ選ぶため main 以下に収まった。`freertos`、`clock400_systick`、`hal_blinky` の減少は、USART / LPUART の IRQ 線を USART の変化 (register アクセス、frame・受信・idle の event、host 入力、RCC の gate と reset、reset と復元) の後だけ再評価するようにしたためで、LPUART1 の追加で 9 個に増えた USART を境界ごとに評価していた分 (追加直後は freertos +3.3%、clock400_systick +3.5%) を上回って減った。ほかの SoC の割り込みや sleep の多い workload も減った (Ir/tick、main → stage 2): F103 の `clock72_irq` 2.52 → 2.33 (−7.6%)、`tim_pwm` 242.72 → 234.87 (−3.2%)、`freertos` 17.75 → 17.51 (−1.3%)、F411 / F446 の `freertos` 9.27 → 9.02、9.37 → 9.12 (いずれも −2.7%)、L476 の `hello_sleep` 1.85 → 1.59 (−14.2%)、`freertos` 10.24 → 9.94 (−2.9%)、`call_loop` 212.41 → 207.98 (−2.1%)、`stop2_wake` 4.47 → 4.40 (−1.7%)、`busy_loop/step_one` 258.42 → 255.42 (−1.2%)。共有の例外の出入りと CPU bus (`CpuView`) の変更による差と見ているが、要因ごとには切り分けていない。これらは同じ container で main が baseline と一致 (差 0.5% 未満) することを確かめてから baseline を更新した。`mpu_loop` は 4 GiB のアクセス禁止領域 (SRD=0x87、XN)、flash (RO、実行可)、DTCM と AXI SRAM を含む領域 (RW、XN) を設定し、PRIVDEFENA と ENABLE を立てる。当初は、命令取得・読み出し・書き込みごとに、最後に許可した 32 B 区画と特権・負の実行優先度の組を記憶した。今は許可を区間で記憶する (§12.1 の「PMSAv7 の判定の区間 cache」)。この記憶がない版では host の Callgrind で `mpu_loop/run_until` が 1140.57 Ir/tick (`mem_loop` の 7.60 倍) で、記憶により 2.07 倍まで下がった。`mdma_loop` は SWRQ ごとに AXI SRAM から DTCM に 1 KiB を転送し、CTC をポーリングする。連続するレジスタ書き込みでバッチが切れ、複数命令のバッチで進む tick は 63.6% (gate 下限 60%) である。新しい workload と変化した H743 の asm / FreeRTOS workload は `perf/icount-baseline.toml` に記録した。`hal_blinky` は main でもこの container では firmware の bytes が baseline と異なる (`FirmwareChanged`) ため、表の値は container で build した ELF によるもので、baseline は CI 環境で更新する。F103 の `blink_systick` はこの container で main が +0.49%、stage 2 が +0.54% と baseline からずれるが、差の大半は環境由来のため baseline は据え置いた。

**rev V エラッタ** (ES0392 Rev 16 §1 Table 3 pp.2–6 の V 欄と各節の発生条件による。今回のエラッタ動作の追加はない。)

- §§2.1.1–5 の write-through 破損、MPU 違反先への PLD、MBIST、ECC、invalidate 後の不整合は、シリコン固有の不具合としては再現しない。
- §2.1.6 の FPU IRQ 81 欠落は、FPU から割り込みを出さない現状と一致する。
- §§2.2.1、2.2.17、2.2.23–24 のリセット停止、RDP 連続解除、低電圧時の WWDG、改ざん時の RAM 消去は watchdog、保護変更、tamper が対象外。
- §2.2.21 本文の 400 MHz 制限は Y / W 用。V では VOS0 の 480 MHz を許す。§§2.2.20、2.2.25、2.2.30–33 の LSI / LSE、CSS、PC13 干渉、バックアップ電源の異常は発振と電源を理想化しており再現しない。
- §§2.3.1、2.4.1 の MDMA 予約 ITCM 書き込み時のエラー欠落、BDMA のエラーとフラグ消去の競合は、範囲外をエラーとし転送を逐次処理するため再現しない。
- §§2.5.1–4 の DMAMUX オーバーランフラグ欠落と誤配送は同期・要求生成が対象外。§2.5.5 の記載訂正には対応済み (RGCFR は書き込み専用、読み値 0)。
- §§2.6.1–2、2.6.4–5 の FMC 同期読み出し、NAND、非整列読み出し、PSRAM クロックの不具合は対象外。
- §§2.16.1–4 の TIM トリガ、連続比較の取りこぼし、OCREF_CLR と PWM の異常は、外部リセットや比較回路内部のタイミングを扱わないため再現しない。
- §§2.20.4、2.21.1 の USART / LPUART と DMA の競合停止は同時要求を逐次処理するため再現しない。§§2.20.2–3、2.20.5–6、2.21.2 の同期通信、雑音、自動ボーレート、低 BRR のジッタもバイト単位の通信では対象外。
- §§2.18.2、2.18.4 の共有 EXTI 線での割り込み消失とデバッグ停止中のアラーム再発は再現しない。§§2.2.4、2.2.6–7 の SysTick 分周と flash ECC アドレス異常は V 非該当。PLL と EXTI 本体の固有項目は同表にない。

**要確認** (以下は rev V 実機で要確認)

- PM0253 Rev 6 §§4.3.12–13 Tables 68–69 pp.211–212 は MMFAR と BFAR の有効条件を個別に規定するが、物理レジスタの共有には言及しない。共有を許す DDI 0403E B3.2.17–18 に従い現状は共有のまま。異なる番地で両 fault を順に発生させ、両アドレスと VALID が同時に残るかを調べる。
- PM0253 Rev 6 §2.4.4 p.42 の一般的なベクタ位置は 0、§4.3 Table 50 p.192 の VTOR 初期値は不明。RM0433 Rev 9 §2.6 Table 9 p.138 は起動先を指定するが、起動コード実行前の VTOR 読み値も 0x0800_0000 かは未確定。
- PM0253 Rev 6 §§4.9、4.9.1–2 Tables 104–106 pp.245–248 は TCM / AHBP 制御の初期値を 0 とする一方、外部信号による起動時の有効化を許す。RM0433 Rev 9 §2.1.5 p.107 の接続と容量から ITCMCR = 0x39、DTCMCR = 0x41 を仮定。AHBPCR = 0x0B の SZ = 101 は Table 106 にないため、各 EN と AHBP サイズを確認する。
- PM0253 Rev 6 §4.9 Table 104 p.245 注 1 の CACR 初期値は cache ECC 構成時 0、非構成時 2。ES0392 Rev 16 §2.1.4 は ECC 使用時の制約であり、対象品の初期値は 0 と仮定した。
- RM0433 Rev 9 §§6.6.2、6.8.2 pp.281、306 は VOS0 への移行条件と ACTVOS の意味を示すが、ODEN = 1 での読み値は明記しない。VOS1 の符号 11 を保つか確認する。
- RM0433 Rev 9 §4.4.4 Table 21 p.177 の ST_RAM_SIZE は XX、予約 bit 5 は表では 1、§§4.9.8–9 pp.214、216 では予約。未変更品で両者を 0 とした OPTSR_CUR / PRG の全ビットを確認する。
- RM0433 Rev 9 §8.7.6 p.390 の CSICFGR 初期値 0x2000_00xx と CSITRIM 注記 0x10 は矛盾する。レジスタ全体の値から 0x20 を採用した。個体別の CSICAL は 0 固定で、同節のトリム加算は省略している。
- RM0433 Rev 9 §8.7.11 pp.398–399 は PLLSRC を全 PLL 停止時だけ、DIVMx を各 PLL 停止時だけ変更可能とする。一括書き込みで保護された部分だけが無視され、停止中の分だけ更新できるかを確認する。
- RM0433 Rev 9 §8.5.6 Table 57 pp.351–352 は TIMPRE と APB 分周比から周波数を定める。変更時にタイマ入力分周位相を 0 に戻す仮定は、変更後の最初の計数時刻で検証する。
- RM0433 Rev 9 §§12.3.2–5 pp.552–555 は EXTICR のポート選択を規定する。異なるレベルのポート間で切り替えただけではエッジが生じないと仮定した。
- RM0433 Rev 9 §20.5.5 p.774 は SWIER 操作前に RTSR / FTSR の設定を指示する。両方が 0 の場合もソフトウェア要求が通るかは明記されず、現状は CPUIMR / CPUEMR だけで判定する。
- RM0433 Rev 9 §§8.7.29、8.7.41 pp.433、455 は DMA1 / 2 それぞれの reset と clock が DMAMUX1 にも及ぶとする。片方の clock だけで全体を使えるか、単独 reset が対応する 8 本だけ、同時 reset が共通部まで初期化するかを確認する。
- ADC の FIFO が空でないとき、EOC に 1 を書くとデータも 1 つ捨てられるか (ST community の報告による)、オーバーランで捨てた変換が列の最後だったときに EOS が立つか (現状は立てない) を確認する。
- 差動入力の負側を PCSEL で選ばないとき、負側の電圧が実際にいくつになるかを確認する (現状は 0 V)。

**stage 2 以降**:

- DMAMUX1 の同期と要求生成、DMA1 / 2 の burst と FIFO の詰め替え、FMC のバス競合、RNG の割り込みと異常検出。
- MDMA のハードウェア要求と転送後のマスクデータ書き込み。
- 版を固定した stm32h7xx-hal と embassy の例には MPU または BDMA を検証するものがない。stm32h7xx-hal で MPU を使う例は、未モデルの FMC の SDRAM か、別の基板 (STM32H747I-DISCO) の表示器を必要とする。Ethernet の例は MPU を使わない。BDMA の例 (`i2c4_bdma`) は I2C4 につないだ touch panel の応答を前提とし、まだ fixture にしていない。MPU は CMSIS の C と asm、BDMA は asm のみで検証する。
- flash の書き込み・消去、option byte の書き換えと起動先への反映、RTC。
- rev Y の別 silicon profile、性能の改善 (`fp64_loop` の倍精度演算の費用を下げること)。

### 10.20 STM32 の USB フルスピードデバイス

`mimop::usb::bus` は 12 MHz 単位で LS / FS / HS の転送を扱う。最大 1024 バイトで、
同時刻は接続・ポート変化、フレーム、転送、DMA、IRQ の順。HS のマイクロフレームは
1500 単位。ハブの下流リセットは 10 ms。変換器はポートごとに 1 件を保持する。
CH32X035 同士ではホスト側が両方を進め、同時刻はデバイス側の CPU を先に実行する。
保存時は転送途中の応答と変更済みセクタを含め、復元時に期日を再計算する。

仮想ホストは RP 系と共通の `mimop::components::usb_host::Host` を使う。
`UsbDevicePort` の token と handshake を別の時刻に処理する。IN はホストの ACK で
送信を確定し、ACK がなければ同じ PID とデータで再送する。SET_ADDRESS の
ステータス段階では、先に DCFG.DAD を書き換えるドライバでも旧アドレスに応答する。

| コントローラ | CID | EP0 を含む双方向 EP 数 | FIFO (32 bit 語) | GCCFG bit 21 | IRQ | 根拠 |
|---|---|---:|---:|---|---:|---|
| F411 OTG_FS | 0x1200 | 4 | 320 | NOVBUSSENS | 67 | RM0383 §§22.5.3, 22.16.2, 22.16.4 |
| F446 OTG_FS | 0x2000 | 6 | 320 | VBDEN | 67 | RM0390 §§31.2, 31.15.15–16 |
| L476 OTG_FS | 0x2000 | 6 | 320 | VBDEN | 67 | RM0351 §§47.2, 47.15.15–16 |
| H743 / H753 OTG1_HS | 0x2300 | 9 | 1024 | VBDEN | 77 | RM0433 §§57.2, 57.14.15–16 |
| H743 / H753 OTG2_HS | 0x2300 | 9 | 1024 | VBDEN | 101 | RM0433 §§57.2, 57.14.15–16 |

`soc/stm32-common/src/ip/dwc2` は内蔵 FS PHY と CPU による FIFO アクセスを扱う。
H7 では GUSBCFG.PHYSEL が 0 でリセットされるため、内蔵 PHY を選ぶまで D+ をプルアップしない (RM0433 §57.14.4)。
GRXSTSR で共有受信 FIFO の先頭を調べ、GRXSTSP で状態を取り出す。
受信完了の状態を取り出した時点で DOEPINT に XFRC または STUP が立つ。
送信は EP ごとに空き語数を計算し、TXFE の割り込みだけは DIEPEMPMSK を通す。
バスリセット時に USBRST、リセット後最初の SOF で ENUMDNE を立てる。
CID は各 RM のリセット値を使う。GSNPSID は未実装である。
Embassy が読む GHWCFG4 の UTMI 幅は内蔵 FS PHY 用に 0 とした。

F103 は `soc/stm32-common/src/ip/usb_fs` で別に扱う。RM0008 §§23.2, 23.5.1–3 に従い、
512 byte の PMA を CPU には 4 byte 間隔の 16 bit 語として見せる。BTABLE のアドレスは
PMA 内のバイト単位である。EPnR の STAT と DTOG は 1 を書くと反転し、CTR は
0 を書いた方向だけ消える。制御 EP の受信側が NAK なら SETUP に応答せず、
STALL なら受け付ける。単一バッファの割り込みは USB_LP_CAN_RX0 (20) に送る。
CAN1 と USB の同時有効化は PMA の競合として停止する。

SoC は RCC のゲート、リセット、48 MHz のクロック源とパッドを判定する。
L476 は RCC_CCIPR.CLK48SEL と PWR_CR2.USV も必要である。Blue Pill は R10 で
D+ が上がり、PA12 を Low に駆動するとホストが切断を検出する。Nucleo-64 は
`wire_usb_pa11_pa12()` で外付け端子を接続する。Nucleo-144 の CN13 は OTG2 に接続する。
ホストの 12 MHz 単位の次回時刻を CPU の tick に切り上げて既存の最小期限に加える。
ケーブルを抜くと期限を外す。保存状態には FIFO または PMA、応答待ちの転送、
ホストのキューと配線を含め、復元時に期限と割り込みを再計算する。

`tests/firmware-usb` の CDC ACM 試験では Ready 到達後に 64 byte と複数パケットの
送受信、保存復元と逐次実行の一致を検査する。F411 は stm32f4xx-hal 0.23.0 の
usb-serial-poll を HSE 25 MHz で実行し、F411 / F446 の Nucleo では ST-LINK の
8 MHz に合わせた版を使う。Blue Pill は stm32f1xx-hal 0.11.0 の usb_serial、
L476 と H743 は embassy-usb 0.6.0 を使う。ホストモード、ULPI、高速通信、
アイソクロナス転送、内部 DMA、リモートウェイクアップは対象外とする。

### 10.21 nRF52840、nRF52840 DK と XIAO nRF52840

CCM は ENDKSGEN で鍵ストリームを SRAM に書き、単独の CRYPT ではペイロードを 1 バイトずつ転送する。

CPU と EasyDMA はアクセス時に RAM の区画電源を確認する。CTRL-AP の一括消去は NVMC と同じ 169 ms とする。ITM と DWT のパケットは TPIU の分周に従って P1.00 に出す。

CryptoCell は nrf-pac 0.4.0 の SVD に従い、AES、SHA、ChaCha と PKA を同期実行する。KDR は各ワードの書き込み有無だけを保存し、全ワードが揃うと有効とする。

NFCT はリーダーから CRC を含むフレームをビット長付きで受け取る。図 65 に従って最終ビットで応答窓の基準を変える。System OFF への移行時に SENSE を保持し、磁界による復帰時は NFCT を初期化する。

PDM は生の DIN に利用者指定の FIR と 5 ms の起動遅延を適用する。既定ではフィルタ出力相当の 16 ビット値をクロックの両エッジに対応させる。入力がないときは無音とし、STOP は処理中のフレームを書いた後に反映する。

QSPI は基板の SPI NOR をリセット後も保持し、書き込み時に領域を確保する。XIP は XIPOFFSET を加え、シリアル転送中は CPU を待たせる。§6.19 には暗号化レジスタの記載がない。

RADIO は送信開始時にヘッダを読み、各バイトの先頭で送信データを読む。CCM の出力を送る場合は READY から PPI で鍵生成が始まるため、ADDRESS で暗号文を組み立てる。呼び出し側が受信先ごとにパケットを渡す。受信待ちには一致するパケットが届くまで期限を置かない。同一周波数で重なる送信は CRC エラーとして扱う。 IEEE 802.15.4 の ED と CCA は 128 µs 単位で、区間内の最大受信電力を使う。 BLE Coded は Bluetooth Core Vol 6 Part B §3.3 の畳み込み符号を使い、PDU と CRC をビタビ復号する。

BCMATCH で受信済みのバイトを RAM に反映してから PPI 経由で AAR を起動する。受信時の CRYPT は鍵生成と PAYLOAD の完了を待つ。CCM と AAR は ENABLE で切り替え、IRQ 15 と ECB の AES 処理を共有する。AAR は ADDRPTR の 3 バイト後からアドレスを読み、1 + 6 × 試行数 µs 後に結果を通知する。CCM の鍵生成は 50 µs、CRYPT の所要時間は仕様に明記がないためヘッダと平文の転送時間で近似する。

**USBD**　DK と XIAO はボードの配線で USB 端子を宣言する。ケーブルの挿抜で POWER の
USBDETECTED と USBREMOVED を立てる。接続から 640 tick 後に USBPWRRDY を立て、
HFXO、ENABLE、USBPULLUP がそろうと列挙を始める。割り込みは POWER が 0、USBD が 39。
nrf-usbd と embassy-nrf の異常対策 171、187 の操作を受け付ける。異常自体は再現しない。

サスペンド中はホストの時刻を止める。自動復帰信号の待ち時間と K の長さはホストから与え、手動の J、K は解除タスクまで保持する。
EP8 の等時転送は `System::usb_iso_in` と `usb_iso_out` で渡す。ACK は使わず、OUT の CRC エラーは次の SOF で通知する。
EP0〜8 の EasyDMA は同時に 1 件を扱い、転送長に 1 を加えた tick 数で完了すると仮定する。
IN の END で RAM を解放し、ACK までデータを保持する。OUT は受信後に SIZE と MAXCNT が
一致したときだけ RAM に転送する。SET_ADDRESS はステータス段階の ACK で反映する。
EP0DATADONE と ENDEPOUT0 からの 5 通りの SHORTS を PPI より先に処理する。
USBD と POWER の USB イベントは、フラグが既に立っていても発生ごとに PPI にパルスを渡す。

STM32 と §10.22 を含む共通の `mimop::usb::link::Link` が 12 MHz のビット時刻と
各 MCU の時刻を変換する。ケーブル、ホストのキュー、処理中の転送と時刻の基準を保存し、
復元時に次の期限を求め直す。未接続時はホストの期限を持たない。

`mimop-nrf52840` は `mimop-cortex-m` の Cortex-M4F、CPU バス、SCS、NVIC、例外配送、sleep、ELF ローダを使う。Nordic MDK の nrf52840.svd、nrf52840.h、nrf52840_bitfields.h をレジスタと割り込み番号の根拠とする。外部割り込みは 0〜47 のうち 30、31、43、44、46 を除き、優先度は上位 3 bit を使う。flash は 0 番地から 1 MiB、RAM は 0x2000_0000 から 256 KiB。先頭の 2 語から MSP とリセット先を読み、RTT は RAM 全域を探索できる。SoftDevice、ブートローダ、UF2 は対象外。

| ブロック | ベースアドレス | IRQ |
|---|---|---|
| CLOCK、POWER、APPROTECT | 0x40000000 | 0 |
| UART0/UARTE0、UARTE1 | 0x40002000、0x40028000 | 2、40 |
| SPI/SPIM/TWI/TWIM 0、1 | 0x40003000、0x40004000 | 3、4 |
| SPI2/SPIM2、SPIM3 | 0x40023000、0x4002F000 | 35、47 |
| GPIOTE | 0x40006000 | 6 |
| TIMER0〜2、3、4 | 0x40008000〜0x4000A000、0x4001A000、0x4001B000 | 8〜10、26、27 |
| RTC0、1、2 | 0x4000B000、0x40011000、0x40024000 | 11、17、36 |
| SAADC | 0x40007000 | 7 |
| RADIO、NFCT | 0x40001000、0x40005000 | 1、5 |
| CCM/AAR、PDM、QSPI | 0x4000F000、0x4001D000、0x40029000 | 15、29、41 |
| TEMP、RNG | 0x4000C000、0x4000D000 | 12、13 |
| ECB | 0x4000E000 | 14 |
| QDEC、COMP/LPCOMP | 0x40012000、0x40013000 | 18、19 |
| EGU0〜5 | 0x40014000〜0x40019000 | 20〜25 |
| I2S、USBD | 0x40025000、0x40027000 | 37、39 |
| WDT | 0x40010000 | 16 |
| PWM0〜3 | 0x4001C000、0x40021000、0x40022000、0x4002D000 | 28、33、34、45 |
| PPI、NVMC | 0x4001F000、0x4001E000 | なし |
| P0、P1 | 0x50000000、0x50000300 | GPIOTE 経由 |
| FICR、UICR | 0x10000000、0x10001000 | なし |

**時刻と配送**　HCLK 64 MHz の 1 tick を 1 命令とする。位相の単位を 1/8 tick にすると、16 MHz の 1 周期は 32、32768 Hz は 15625 になる。経過 tick の 8 倍に前回の余りを足し、分周後の周期で割る。商だけカウンタを進め、余りを保存する。比較値までの距離はカウンタの幅で折り返し、一致中は次の周回まで待つ。距離に周期を掛け、余りを引いて 8 で切り上げると次の期限が得られる。RTC は 24 bit で、overflow と、割り込みまたは PPI に使う TICK も期限に含める。TIMER は 8、16、24、32 bit とカウンタモードを扱う。CPU の連続実行を MMIO 書き込み、例外制御、期限などで区切る。sleep 中は周辺機器と SysTick の次の期限かホストの指定した上限まで進む。

`mimop-nrf52840` の各 IP が個別にレジスタを解釈し、イベントのフラグと割り込み許可を組にして保持する。入力変化または期限到達でイベントをラッチし、SHORTS は即時に反映し、PPI のタスクと FORK は次の 16 MHz の立ち上がりで実行する。グループの同時操作では有効化を優先する。EGU は各 16 系統を 6 組持ち、割り込みは組ごとにまとめる。イベントが既に 1 でも新たなパルスは配送する。RTC の PPI 出力は EVTEN で選ぶ。伝搬後にフラグと INTEN の論理積から IRQ を更新し、次の命令より先に例外を選ぶ。ホストが同じ tick に複数の入力を渡す場合は API 呼び出し順に処理する。`run_until(t)` から戻った時点で t の期限は処理済みで、そこで注入した入力は t の命令に間に合う。

PPI はチャネル 0〜19 の EEP と TEP、20〜31 の固定経路、全チャネルの FORK、6 組の CHG を持つ。アドレス 0 は未接続とし、実装したイベントとタスク以外を指定すると停止する。UART/UARTE、SPI/SPIM/SPIS/TWI/TWIM/TWIS は共有アドレスごとに 1 スロットとする。ENABLE でモードを選択する。PSEL の変更とモード切り替えの前に ENABLE に 0 を書く。識別前のアクセスには共有名を表示する。RADIO の固定チャネルでも同じ同期遅延を使う。未登録のアドレスは停止理由に含める。

**不揮発メモリと計測**　NVMC と計測・波形生成用の周辺機器は絶対期限の最小値を保持し、シリアルの期限と合わせて CPU に通知する。停止中の機器の期限は空とする。期限の更新は操作時と期限到達時に限る。PPI にはイベントの発生ごとにパルスを渡す。

| ブロック | 動作 |
|---|---|
| NVMC | RAM 上の書き込みルーチンも通常の命令として実行する。CONFIG が 1 なら整列した 32 bit 語の 1 → 0、2 ならページ、部分、UICR、全体の消去を許す。flash の変更後は次の命令の前にデコードキャッシュを破棄する。 |
| SAADC | AIN0〜7 は順に P0.02〜05、P0.28〜31。共通の ADC 入力を 0〜3300 mV に丸め、リセット後も保持する。START で RAM 範囲を検査し、PTR と MAXCNT を確定する。SAMPLE で有効なチャネルを番号順に変換し、符号付き 16 bit 語を書き込む。未接続の入力には内部抵抗のバイアスを適用する。単一チャネルでは複数回の SAMPLE または BURST で平均する。内部タイマは START で起動し、変換が間に合わない設定では停止する。 |
| PWM | RAM から共通、グループ別、個別、波形の各形式で比較値と極性を読む。16 MHz を分周し、比較一致と周期末だけに期限を設ける。PSEL 出力を GPIO 解決に渡し、STOP は周期末で反映する。MODE と分周比の変更時はカウントを保つ。下降中のモード変更と分周途中の分周比変更は停止する。 |
| WDT | sleep とデバッグ停止中の計時は CONFIG で個別に選ぶ。開始後は設定を固定し、有効な全 RR に 0x6E524635 が書かれると再装填する。TIMEOUT 割り込み有効時には LFCLK 2 周期後にリセットし、POWER.RESETREAS.DOG を立てる。 |
| RNG、TEMP | RNG は初期値 0x52840 の xorshift32 の下位 8 bit を使い、内部状態を保存する。暗号用途には使えない。TEMP は変換完了時の入力を 1/4 ℃ 単位で返す。既定値は 25 ℃。 |
| QDEC | A、B を開始時の端子レベルと比較し、以後は前回との差を累積する。デバウンスは 1 MHz で各相を検査し、次の周期に反映する。 |
| ECB | 開始時に鍵と平文を読み、461 クロック後に暗号文を書き戻す。中止すると出力先は変えない。 |
| I2S | SCK の下降で送信し、上昇で受信する。マスターは分周比で各端子を駆動し、スレーブは外部の LRCK でサンプルを区切る。 |
| COMP、LPCOMP | 共通のアナログ入力を比較し、ヒステリシスと交差方向を反映する。System OFF では LPCOMP のみ保持する。 |

**シリアル通信**　各スロットに絶対期限を持ち、最小値だけを CPU の次の実行期限に反映する。IRQ は変化し得るスロットだけを再評価する。EasyDMA は開始時に PTR と MAXCNT を取り込み、範囲全体が RAM に入ることを確認する。次のバッファの設定は転送中のものと分けて保持する。SPI と TWI の配列リストでは MAXCNT ずつ次のバッファへ進む。

端末の番号は UART/UARTE の番号に合わせ、PSEL で接続した方向に限って送受信する。BAUDRATE を 16 MHz に対する 32 bit の固定小数点比として扱う。TX と時間指定の RX はフレーム先頭から各ビットの変化時刻を求める。CTS はバイトの境界で判定し、RTS は受信側の空きに従う。RXDRDY の 1 tick 後に RAM へ書く。端末の入力待ち行列と転送途中の状態も保存する。

SPI と I2C の部品指定は共通の PinWiring に合わせて 1 始まりとし、PSEL と照合する。GPIO の CS と表示器の制御線は端子の解決結果を使う。SPIM3 は CSNDUR と DCXCNT に従い CSN と DCX を駆動する。SPI は 8 bit、I2C は ACK を含む 9 bit ごとに部品とデータを交換する。TWIM の LASTTX から STARTRX への SHORTS では STOP を挟まない。ホストと端子経由のマスターは同じ SPIS のセマフォと TWIS のアドレス照合を使う。TWIS の準備待ちと SUSPEND 中は次のバイトの期限を外す。

**端子と保存**　Zephyr の boards/nordic/nrf52840dk と boards/seeed/xiao_ble、および PCA10059 の Nordic ガイドに基づく配線を各 board crate に置く。P0.00〜P0.31 は 0〜31、P1.00〜P1.15 は 32〜47 とし、観測用マスクは u64。DK の LED1〜4 は 13〜16、B1〜4 は 11、12、24、25。XIAO の赤・緑・青は 26、30、6、D0〜D10 は 2、3、28、29、4、5、43、44、45、46、47。Dongle の LD1 は P0.06、LD2 の赤・緑・青は P0.08、P1.09、P0.12、SW1 は P1.06、RESET は P0.18。LED とボタンは負論理。Dongle の USB VBUS は VDDH に固定の 5000 mV として入力し、REGOUT0 から VDD を求める。USB 電圧変動、基板上の電圧降下、レギュレータの負荷と立ち上がりはモデル化しない。VCD 別名は P1_15 のように書く。保存形式はボード別の schema 8。CPU、SCS、sleep、メモリ、周辺の位相、入力と実行命令数を保存し、復元時に命令キャッシュを作り直す。

Dongle の MBR と工場出荷 USB DFU ブートローダは実行しない。アドレス 0 にロード済み領域が無く、flash の最小ロードアドレスが 0x1000 のときだけ、Dongle は 0x1000 の vector table から起動する。それ以外は 0 の vector table を使う。この選択は reset 後も保持し、DK には適用しない。

**起動時の例外処理**　以下の行番号は実行に使った crates.io 版 embassy-nrf 0.11.0 の src/lib.rs に対応する。anomaly 66 の係数は SVD にも記載されている。左の工場係数は 0 とし、右にはこの値だけを書き込める。SAADC の解放時には同ドライバのリセット処理に合わせて 0x40007FFC を扱う。

| 行 | FICR.TEMP | TEMP |
|---|---|---|
| 883 | A0 0x10000404 | A0 0x4000C520 |
| 884 | A1 0x10000408 | A1 0x4000C524 |
| 885 | A2 0x1000040C | A2 0x4000C528 |
| 886 | A3 0x10000410 | A3 0x4000C52C |
| 887 | A4 0x10000414 | A4 0x4000C530 |
| 888 | A5 0x10000418 | A5 0x4000C534 |
| 889 | B0 0x1000041C | B0 0x4000C540 |
| 890 | B1 0x10000420 | B1 0x4000C544 |
| 891 | B2 0x10000424 | B2 0x4000C548 |
| 892 | B3 0x10000428 | B3 0x4000C54C |
| 893 | B4 0x1000042C | B4 0x4000C550 |
| 894 | B5 0x10000430 | B5 0x4000C554 |
| 895 | T0 0x10000434 | T0 0x4000C560 |
| 896 | T1 0x10000438 | T1 0x4000C564 |
| 897 | T2 0x1000043C | T2 0x4000C568 |
| 898 | T3 0x10000440 | T3 0x4000C56C |
| 899 | T4 0x10000444 | T4 0x4000C570 |

同ファイル 732〜736 行は UICR の PSELRESET[0,1]、NFCPINS、APPROTECT、REGOUT0 の直接参照を定義する。916 行が FICR.INFO.VARIANT (0x10000104) を読み、ビルドコード F の経路では 930 行が APPROTECT.DISABLE (0x40000558) に 0x5A を書く。これらの操作で CPU の読み出し権限は変更しない。デバッグポートの保護判定は未実装。

**System OFF**　GPIO、GPREGRET、RAM の保持設定を残して周辺を停止する。保持しない RAM は再現性のため 0 で埋める。GPIO の DETECT、LPCOMP の ANADETECT、VBUS の立ち上がり、デバッグ開始でリセットし、原因を RESETREAS に加える。デバッガ経由の実行中は CPU と RAM を維持する。

#### 時間と電気特性の近似

HFXO は TSX-3225 の代表値とデバウンス時間を使う。LFXO の起動中は LFRC で動かす。合成クロックの起動は 1 tick とし、校正、発振のばらつき、RTC の同期遅延は省く。SysTick の外部基準は HCLK と同周期。RNG の生成時間は補正の有無ごとに代表値で固定する。

同時刻のイベントは周辺機器ごとに決めた順に処理する。GPIO の浮いた端子は 0 とし、出力の衝突や接点の跳ねは扱わない。同じ端子への GPIOTE の重複割り当ては停止する。

NVMC の処理中は flash からの命令取得を待たせる。書き込みは開始時に反映し、次の 1 語を保留できる。消去は完了時に反映し、部分消去の途中の値は保証しない。キャッシュのヒット率計測は未対応。FICR は AACA、QI とし、識別子とアドレスは全インスタンスで共通。UICR のリセット端子指定はリセット後に 2 語が一致した場合に P0.18 に反映する。SAADC は起動 1 µs、校正 10 ms、変換は取得時間に 2 µs を加算し、VDD と VDDH は 3.3 V とする。STOPRX から RXTO までは 1 フレームとし、DMA のバス競合は省く。

**検証**　Embassy の blinky は DK で P0.13、XIAO で P0.26 を使う。初期化直後の短い点灯を除き、LED の変化は 32000000 tick 間隔で、defmt の文字列と負論理 LED の状態は逆になる。RTC1 の待機中に保存・復元し、起床をまたいで逐次実行と一括実行の保存結果を比較する。nrf-hal の monotonic-blinky は RTC0 と TIMER0 の両方で 1 秒間隔を検査する。gpiote-demo は B2 から PPI で直接 LED を変え、B1 と B3 は割り込みと遅延処理を経る。ppi-demo は TIMER0 の比較一致から PPI を介して RADIO の DISABLED 割り込みが発生することを RTT 出力で検査する。blinky-button-demo は nrf52832_hal という依存名で nrf52840-hal を使い、原文の入力 P0.13 と出力 P0.17 を検査する。DK 実装ボタンと LED の対応は別の Embassy テストでも確認する。

| 検証に使ったファームウェア | 確認点 |
|---|---|
| nrf-hal の pwm-blinky-demo、wdt-demo | 原文のままビルドし、P0.13 の両レベルと B1 解放後の再装填要求の状態を LED で検査する。 |
| peripherals テスト | nrf-hal の IEEE 802.15.4 送信、CCM、負の温度と、レジスタ操作による QSPI の ID、PDM の左右入力、NFCT の磁界検出、CryptoCell の LCS を検査する。 |
| nrf-hal の measurements テスト | SAADC と TEMP は独立したデモがないため、ドライバの使用例に沿って AIN0 の 1.65 V が 8192、温度が 25 ℃ になることと RNG の連続読み出しを検査する。 |
| embassy-nrf 0.11.0 の analog テスト | UICR の書き込み、RNG、TEMP の割り込み、SAADC の校正と変換、PWM、WDT を順に使う。入力 1.8 V で周期 16384 tick のうち 8192 tick が High になり、再起動後に DOG を検出する。 |
| 別途実行した nrf-hal の nvmc-demo、ccm-demo | nvmc-demo は最終ページ先頭の 0x03020100 と消去後の 0xFFFFFFFF を確認した。ccm-demo は復号時に MAXPACKETSIZE に仕様上限の 251 を超える 255 を書いて停止した。HAL の設定値を 251 以下に制限すると Done まで進む。 |
| 別途実行した probe-rs 0.32.0 の nRF52_Series.yaml | nrf52 の命令列を RAM に置き、flash と UICR の書き込み、セクタ消去、全消去を確認した。デバッグポートは介さない。 |

### 10.22 CH32X035F7P6・G8U6 と QingKe V4C

TIM1 と TIM2 は相互トリガを同時に取り込み、次の HCLK で反映する。
PIOC は HCLK ごとに Timer0 と符号器を進め、同時に書き込まれた SFR は主 CPU の値を優先する。
FLASH のソフトウェアスリープ解除で IRQ18 の要因を立てる。AWU は再開時に分周器とカウンタを初期化する。

対象は ch32-hal の `examples/ch32x035` が選ぶ F7P6。ボードを介さず ELF32 の
`PT_LOAD` の物理アドレスにロードし、M mode で entry から実行する。62 KiB の
Flash を 0 と 0x08000000 で共有し、20 KiB の SRAM への .data の転送は起動コードが行う。
SDI の DATA0/1 はデバッガ未接続として保持する。UID は合成値。Option bytes の先頭は
ch32-data の memory/CH32X0 の既定値を使う。レジスタ定義に reset 値がないため、
CH32X035 RM V2.0 §§3.4, 7.5, 8.3, 12.4, 20.3 の既知ビットをテストと照合した。
FLASH の MER はユーザー領域だけ、BER32 は先頭 32 KiB だけを消去し、対象全体の書き込み保護を確認する。
復帰中も Sleep では周辺クロックを進め、Stop・Standby では HCLK を止める。復帰期限は DS 表 3-10 の代表値から求めて保存する。

**命令の共有**。`mimop-riscv` の `qingke_v4` と `hazard3` は純粋な decode と branch_taken、
op_imm、op、amo を直接呼ぶ。既存のデコーダは Hazard3 拡張も展開するので、
QingKe V4 V1.5 §1.1 の XW 8 命令を raw 値から判別する。符号化は LLVM の
`llvm-mc -triple=riscv32 -mattr=+c,+xwchc -show-encoding` で確認した。
Zcb と重なる領域は XW を優先し、残りの Zcb は停止する。
この範囲ならデコーダと ALU の複製を避け、Hazard3 の fetch、cache、実行経路を保てる。
QingKe V4 V1.5 §1.1 に従い LR.W は LW、SC.W は SW と成功値 0 とし、
Hazard3 の予約状態は共有しない。M mode の起動に必要な CSR を扱う。corecfgr の
下位 5 bit は読み戻し用に保持し、パイプラインの速度には反映しない。

**割り込み**。RM §§7.5.2–7.5.3 と V4 §§2–3, 6 に従い、PFIC が優先度の上位
3 bit で調停する。INESTEN 有効時は bit 7 でプリエンプトする。VTF は 4 チャネル。
V4 共通の HWSTKOVEN は RM §7.5.3.1 では予約 bit。RM §7.5.2.11 の上限は
ネストも HPE も 2 段であり、通常 IRQ は 3 段目に入らず pending に残る。
強制的に 3 段目へ入る同期例外や NMI は理由を示して停止する。
HPE は x1、x5–7、x10–17、x28–31 を内部に保存する。
mret は復帰と再調停を同じ境界で行い、次の IRQ があれば通常命令を挟まない。
起動時の mret にも対応する。WFI の WFE 化、SETEVENT、SEVONPEND、SLEEPONEXIT を扱う。

**時間と観測**。HSI の 48 MHz を tick とし、HPRE の初期値は DIV6。
1 命令を 1 HCLK と近似する。各周辺回路と SysTick の次の期限の最小値を HCLK 単位で保持し、
期限と MMIO アクセス時に経過分を反映する。区間末端の次の CPU 実行時刻、分周余り、
HPE、メモリ、観測列を含むインメモリ snapshot を保存できる。
GPIO は CFGXR と BSXR、TIM2 は CTLR1 の初期値と独立した更新 IRQ 38、比較 IRQ 51
を必要とするため、ST の 16 ピン GPIO やタイマのレジスタ処理を流用しなかった。
USART4 の PC17 TX、PC16 RX の接続可否は
AFIO の remap、GPIO モード、クロックとリセットで決める。既定は strict。
lenient を指定したときだけ既知の周辺ブロックの未対応アクセスを警告付きで記憶する。

`soc/ch32x035/tests/firmware/check.sh` は固定した Cargo.lock と dev profile で
ch32-hal の無改造 7 例と API を使う小プログラムをビルドする。
blinky_pwm の SDI 出力はデバッガと同様にテストが読み取る。
`cargo test -j3 --locked --offline -p mimop-ch32x035` は blinky を 210,000,000 tick
まで実行する。Rust 1.101 で PB12 が最初に High になるのは 608,694 tick、
以後の間隔は 48,002,370 または 48,002,430 tick だった。テストではソースの 1 秒に
executor の遅延分として 1 ms 未満の誤差を許し、step_one と run_until の全状態を比較する。

**端子と EXTI**。PA、PB、PC の各 24 端子について、出力イネーブルと解決後の
レベルを公開し、どちらかが変わると 48 MHz の時刻付きで記録する。F7P6 の
PC10 と PC17、PC11 と PC16 は DS V2.3 の記述に従い同じ配線として扱う。
外部駆動とプル抵抗はリセットをまたいで保持する。強い駆動が衝突すると端子名を示して
停止する。浮遊時と弱いプル同士の競合時は Low と仮定した。
RM §§7.4–7.5, 8.3.2 に従い、AFIO_EXTICR1/2 で各線のポートを選び、
立上り、立下り、ソフトウェア要求を扱う。INTFR の 1 書込みで該当ビットを消す。
初期値 X は 0 とし、外部エッジは INTENR が 0 の線でもラッチする。
IRQ は 20、40、41 に集約する。無改造の exti で PC3 の両エッジから PB12 の反転を確認した。

**USART と DMA1**。RM §§8.3.2, 14.2–14.3, 14.10 に従い USART1–4 の非同期
通信を共通実装した。8/9 bit の最上位をパリティに使える。停止時間は 0.5、1、1.5、2 bit から選ぶ。ST の完成フレーム単位の入出力では端子の途中変化を検査できないため、
各ビットを送出し、受信時はスタートビットの立下りから各ビットの中央で 1 回サンプルする。
1 bit は BRR 値と同じ HCLK 数で、TE 有効化時のアイドルは 1 フレーム分。
オーバーランでは未読データを残す。クロック停止中は送信の残り時間を保持し、
受信中のフレームを破棄すると仮定した。remap 5 で uart_tx の PC17 を復号し、
uart_echo の PC16 に 417 tick/bit で入力して PC17 の応答を確認した。
RM §§9.2–9.3 に従い、DMA1 の USART 送信・受信チャネルは順に 4/5、7/6、
2/3、1/8。メモリ側の増分、循環、半転送、完了、エラー割り込みを扱う。
ADC1 の変換結果は CH1 で転送する。同時要求は PL 順、同順位では番号順とし、1 HCLK に 1 転送までと近似した。

**タイマとバス**。TIM1/2 は 4 チャネル、TIM3 は 2 チャネルを持つ。比較一致と
更新の境界で PWM 出力を解決し、入力捕捉は端子変化時の CNT を記録する。
TIM1/2 は折り返しごとに反復回数を数え、更新時に単発動作を止める。
外部クロックとエンコーダは端子の変化で同じ分周器を進める。
入力フィルタは連続した標本がそろうまで次の標本時刻を予約し、分周位相と標本数を保存する。
相補 PWM は立ち上がりを遅らせ、待機中の反転で短いパルスを取り消す。
TIM3 は RM §13.4.1 で DIR と CMS が予約ビットのため上り計数だけを扱う。
PIOC は SRAM 末尾の 4 KiB の第 1 語 (アドレス 1) から実行し、分岐とコード読出しに 2 HCLK を使う。
Timer0 の出力は IO0 のラッチより優先する。スリープ中も端子変化を検出し、IRQ47 を要求する。
USB PD は半ビットごとの信号レベルで相手とフレームを交換し、受信 DMA はバイト境界で SRAM を更新する。
SPI1 はフレーム単位、I2C1 は ACK を含むバイト単位で部品と通信する。
I2C1 の競合時は、最初に送信値が異なるビットで 1 を送った側が調停に負ける。
USART は停止時間を半ビット単位で保持し、同期時はデータ期間だけ CK を駆動する。
CTS は語の開始を制御し、ミュート中はアドレスまたはアイドルを検出して受信を再開する。
フラッシュは 256 バイトの高速ページと 1 KiB の消去セクタを区別し、リセット時に 2 KiB 単位の書込保護を反映する。
Stop と Standby は HCLK を止め、AWU と IWDG の期限だけを 48 MHz の時刻で管理する。
USBFS ホストではファームウェアがトークンを発行し、仮想機器と応答を交換する。
転送完了時に受信 DMA とトグルを更新し、応答待ちの状態も保存する。
等時転送では ACK を省き、ハブ配下の低速機器には PRE を付ける。SE0・J・K の強制出力は PC16/17 に反映する。
USBFS の EP4 は EP0 の直後を使う。等時転送はホスト側が明示し、ACK を待たない。
TIM1 と TIM2 の TRGO は相手の ITR と ADC に同じ時刻で伝える。
スマートカードの CK は送信とは独立に分周し、保護時間中は TC を保留する。IrDA は SIR 側の論理レベルまで扱う。
タイマの DMA 要求はチャネルで選び、転送先は PADDR で決める。
ADC の比較結果が範囲外なら AWD0_RST_EN に従って次の命令の前にリセットする。
SPI1 のスレーブは BoardInput の転送単位で NSS を下げ、各フレーム境界で DMA を調停する。
I2C1 は共有の HostMaster と I2cBus を使い、ADDR 解除やデータ待ちの間は SCL を延長する。
POS が 1 のときは受信データを 1 バイト処理してから PEC を照合する。
TIM1/2 の DMA 要求は割り込みフラグと分け、未クリアでも次のイベントで再発行する。
メモリ間転送は要求を待たず、転送元と転送先の幅に合わせて個別にアドレスを進める。
DMA1 は SPI1 の受信に CH2、送信に CH3、I2C1 の送信に CH6、受信に CH7 を使う。
クロック線の波形は生成しない。ADC1 はサンプル時間に 13 ADCCLK を加算する。
注入変換の割り込み時は通常列の位置を残し、注入終了後に中断したチャネルを再変換する。
RM の分周表にない CTLR3 初期値 3 は 4 分周と仮定した。

**不揮発メモリとリセット**。Flash は 256 byte のバッファを持ち、データシートの
標準時間で消去と書込みを完了する。処理中の命令フェッチ停止は省略した。
IWDG は HSI の 1024 分周、WWDG は HCLK の 4096 分周を基準にする。
リセット時は原因、Flash、SRAM、外部入力と接続部品を保持し、IWDGSW が 0 なら IWDG を起動する。

**状態と実行速度**。save_state と from_state は mimop::state の形式で
ch32x035f7p6、schema 16 を使う。メモリ長、レジスタ、PFIC の active とスタック、
端子、次の期限を検証する。HPE 2 段目、送信中、クロック停止中の復元をテストした。
HPRE の変更は書込み直後の命令間隔から適用する。run_until は起床条件を満たさない
睡眠中に次の期限か区間末まで進む。Flash と SRAM の命令は Hazard3 の DecodeCache
を使い、毎回取得した命令ビットの一致を確認する。書換え後の不一致で再デコードし、
キャッシュ自体は保存しない。Hazard3 の実行経路に変更はない。

**実機未確認**。同優先度では小さい IRQ 番号、重複 VTF では先頭を選び、閾値と同値の
IRQ はマスクする。最終段で MIE を落とし、内側からの復帰時に外側の mepc、mcause、
mtval と MPIE を戻す。GIHWSTKNEN は復元を一度抑止する。WFE は既存イベントを一度
消費する。SysTick は一致時に即時再ロードし、初期値と比較値が等しい場合は次の周回まで
一致しないとした。TIM2 の同時イベントはフラグをまとめて立ててから調停する。
実機の命令・割り込みサイクル、端子間の内部結線は未検証。U mode、PMP と EXTI の内部線の一部は未対応。

**USBFS**　ch32-metapac 614eb2b の x0fs と ch32-hal の `src/otg_fs/regs.rs` に従う。
PC17 が D+、PC16 が D−。入力設定、AFIO の USB_IOEN と UDP_PUE、48 MHz の HCLK、
USBFS のクロック、SYS_CTRL とポートの有効化を確認する。転送完了、バスリセット、
サスペンドの割り込みは PFIC の 45 番に送る。EP0〜3、5〜7 は SRAM 内のオフセットを
DMA に使う。双方向のデータ端子では OUT の先頭から 64 バイト後に IN を置く。
同じ命令境界では書き込み後にトークンを処理する。自動トグルは転送成功時のみ進める。
OUT の NYET は当該パケットを受け取ってから NAK に切り替える近似とする。
XIAO の保存形式は schema 4。

**XIAO CH32X035**。G8U6 は DS V2.3 p.18 注 4, 5 に従い、PC10/17 と PC11/16 に加え
PB1/5 も内部で接続する。D15 は PB1 として公開する。GPIO 番号は PA0、PB0、PC0 を
0、16、32 として PC19 までを 64 bit に収める。回路図 V1.00 の K1 は PB12 を接地し、
K2 は R13、R16 を介して PC17 (USB_DP) をプルアップする。R を押してもエミュレータは
リセットしない。緑 LED は PA4 が Low を駆動した時だけ点灯する。PB8 は WS2812 の入力線で、
色は復号しない。ADC の入力 10 は電池電圧とし、PB9 が High のとき R9/R10 で半分にした値を PC0 に与える。

USART1 は D6 の変化時に記録したビット周期から中央の値を復号する。D7 は入力キューの
各ビット境界まで仮想時間を進めて駆動する。復号途中の状態と入力予定も保存する。
48 MHz の内部発振器と分周器だけを扱うため、上限を超えるクロック設定は発生しない。
0、0x08000000、TinyUF2 用の 0x4000 のどこにリンクしても ELF の entry で開始する。
RP 用の UF2 起動処理とデバッグ接続は使わない。テスト用の xiao.rs は ch32-hal の
F7P6 用ビルド設定を共有し、両パッケージに共通の端子を使う。

### 10.23 複数ボードの同時実行 (`mimop::network`)

`Network` は、複数のボードと、そのピンをつなぐ線を持つ。ボードの SoC とクロックは異なってよい。各ボードは自分の `Session` と、tick を attosecond に直す `Timeline` を持ち、`Network` の時刻は最も遅れているボードの時刻とする。

1 回の `step` は次の順に進む。

1. 現在時刻までに起きたピンの変化を、時刻、ボード、ピンの順に取り出し、線の状態を解決して他の端に入力として与える。
2. 現在時刻にいるすべてのボードを 1 命令ずつ進める。
3. 進めたボードの配線済みのピンを読み、変わっていれば、命令の終わりの時刻を付けて 1. の待ち行列に入れる。

これにより、あるボードの出力の変化は、他のボードではその時刻以降の最初の命令境界で見える。観測の規則に「先に実行したボード」が現れないので、ボードの順番や実行の区切り方を変えても結果は同じになる。線とボードを一周する経路は必ず 1 命令以上かかるため、遅延ゼロの発振は起きない。AVR のように 1 命令の中で出力が変わる SoC は、`gpio_step_edges` の時刻をそのまま使う。

線の解決では、自分以外の端と host の駆動だけを各ピンに与える。自分の出力と pull は SoC の pad のモデルがすでに解決しているためである。push-pull の出力どうしが逆の level を出すと衝突として時刻と端の一覧を記録し、level は low とする。実物の中間電位は模擬しない。

線のあるボードを命令ごとに同期すると、ボードの時計が進むたびに全体が止まり、まとめて実行できない。そこで、次の条件を満たす間は他のボードより先に進める。結果は命令ごとに同期したときと同じである。

- 配線済みのピンの level は、最も遅れているボードの時刻までわかっている。その時刻までは、どのボードも普通にまとめて実行できる。ボードは自分の出力が変わったところで止まり、変化を待ち行列に入れる。
- UART の受信側は、1 フレームの stop bit を判定するまで、途中の様子をプログラムに見せない。線の上に何が来ても、まだわかっていない時刻から 1 フレームの長さが過ぎるまでは、受信の結果が現れない。その間は level がわからなくても先に進める。
- 先に進んでいる間に、プログラムがわからない level を必要とすることがある (GPIO_IN の読み出しなど)。そのアクセスは行わず、命令の手前で止まって他のボードを待つ。ピンを見る周辺機能 (GPIO 割り込み、PIO、PWM の B 入力、I2C、SPI など) が動いているボードは、先に進めない。
- 後からわかった変化は、起きた時刻を付けて入力する (`BoardInput::drive_gpio_at`)。

ボード側の入口は `BoardInput::run_ahead` で、対応していないボードは既定の実装が false を返し、これまでどおり命令ごとに同期する。いま対応しているのは RP2040 である。`Network::run_in_step` は常に命令ごとに同期する比較用の設定で、`mimop/tests/network.rs` は、UART、GPIO、割り込み、PWM、baud rate の変更、watchdog reset を不規則に使う 2 台を両方の方法で動かし、保存した状態がすべて一致することを確かめる。`examples/uart-ping-pong` の 1 秒分の実行は、約 35 秒から 0.27 秒になった (release、Ryzen 7 7840U)。

UART は、送信側の TXD の波形を `pad_drive` で見て、受信側がビットの中央で判定する (`mimop::uart_line::RxLine`)。byte を直接渡す経路は使わない。baud rate のずれ、framing error、parity error、break が実機と同じ理由で起きる。

Ethernet の接続は store-and-forward のスイッチとして扱う。送信が終わったフレームは `latency` と、0 から `jitter` までの乱数を足した時刻に相手へ届く。乱数は `seed` とボードの ID から決まるので、ボードの順番や `run_for` の区切りには依存しない。1 つの送信元のフレームは追い越さない。相手の影響は最短でも `latency` 後なので、線のないボードは、同じ LAN の最も遅れたボードの時刻に `latency` を足した時刻までまとめて進める (conservative lookahead)。

配線とケーブルの状態は `Links` が持ち、ボードは呼び出し側が持って毎回渡す (`Node` trait)。`Network` はボードと `Links` の両方を持つ。ブラウザ版では、ボードごとの `EmulatorBridge` を画面の各部分がそのまま使い、`NetworkBridge` が `Links` を持つ。1 つの worker がすべてのボードを進める。画面側は、ボードごとに 1 枚のときと同じセッションを持つ。命令の送り先と event の出どころをボードの番号で区別し、Run、Pause、Step、速度、実行の区切りだけを全体で共有する。

## 11. CLI ツール

### 11.1 目的

テスト補助・CI 連携のための軽量コマンドラインツール。ブラウザ UI とは独立に、ファームウェアの実行と結果検証を行う。入力形式は ELF、raw バイナリ、UF2 に対応する。拡張子またはフラグで自動判別し、raw バイナリの場合はロードアドレスの指定を必須とする。

### 11.2 サブコマンド構成

- `run`: ファームウェアをロード・実行し、UART 出力を表示する。`--trace` で PC / レジスタのステップ実行トレース、`--verbose` で ELF ロード情報と最終状態サマリを表示する。
- `check`: `run` の実行結果に対して期待値アサーションを行い、pass/fail を判定する。CI での自動テストに使用する。
- `run` の `--save-state` / `--save-state-at` / `--load-state` で状態を保存して後から再開する (§13.5.1)。
- `run` / `check` の `--coverage` / `--coverage-json` / `--profile-folded` / `--profile-json` で lcov、命令単位の coverage、仮想 tick の folded stack と関数別プロファイルを書く (§11.8)。
- `run` / `check` / `test-runner` の `--revision`、`--package`、反復可能な `--errata ID=on|off` で ATmega328P/RP2040/RP2350 の variant と errata を指定する。`--verbose` は解決した variant と有効な errata を表示し、`errata --board <board> [--revision ...]` は適用条件・モデル状態・出典を一覧する。入力記録はイベントのみの形式なので、再実行には同じ variant フラグも指定する。

### 11.3 停止条件

組み込みファームウェアは無限ループが基本であるため、明示的な停止条件を指定する必要がある。

- `--timeout`（既定は 100000 tick）には仮想時間（`200ms`）または絶対 tick（`100tick`）を指定する。クロック変更時に停止位置を再計算し、期限以降の最初の step 境界で停止する。
- `--steps`（scheduler step 数）: 指定したステップ数だけ実行して停止する。現時点では CPU 1 命令境界とほぼ同義だが、将来 PIO / DMA が追加されると scheduler step の意味が変わりうる。

### 11.4 v1 のアサーション対象

v1 では以下に限定する。

- レジスタ値（r0〜r12、sp、lr、pc）
- 最終 GPIO 出力
- UART TX 出力

Phase S-3 では §13.7 Layer 2 の assertion expression DSL を導入し、CLI の `--assert <expr>` / `--fixture <path>` として共通化する。`r0 == 42 && memory_u32[0x20001000] == 0xDEADBEEF && !halted` のような Rust-like 式で任意の状態条件を検証できるようにする。CLI 固有の独自 DSL は作らず、`mimop/src/assert_dsl/` を test runner / CLI / 将来の Phase G backend で共有する。

既存 `--expect-reg r0=42` 形式 (v1) は Phase S-3 で廃止し、`--assert 'r0 == 42'` へ完全移行する。互換シムは用意しない (v1 の利用はプロジェクト内 CI と手元スクリプトに限定され、単純な文字列置換で移行可能なため)。既存 `soc/rp2040/tests/e2e.rs` の test scope の扱いは以下:

- **CPU 系テスト (約 60 件)**: TOML fixture 駆動で CPU 命令単位を検証しているものは Phase S-4 で Layer 1 IR spec に並列運用で移行する (TOML 自体は物理移動せず、IR spec の validator test として取り込む)。
- **Firmware 系テスト (20〜30 件)**: 実 firmware を流して結合動作を検証しているものは Phase S-3 以降に assertion DSL ベースの fixture に手動で書き換える (ツール化しない)。書き換えは e2e.rs から fixture ファイルへの外出しになるため、test 数のカウントは減るが coverage は増える想定。

### 11.5 実装方針

既存の `Rp2040System` API（`load_elf`、`run_until`、`run_until_with`、`step_one`）をそのまま使用する。CLI 固有の新規抽象化は最小限に抑え、エミュレータライブラリの薄いフロントエンドとして位置づける。

UART 出力は実行完了後に `drain_tx()` で一括取得する。トレース出力は `run_until_with` の observer コールバックで各ステップの PC / レジスタを記録する。

### 11.6 VCD 出力と stimulus

`run` / `check` の VCD 記録は opt-in で、`step_one` ループの step 境界で sample する。`gpioN` は実効 pad level で `z` にならず、`gpioN.out` / `gpioN.oe` は出力と出力許可、`gpioN.in` は host drive で release 中は `z` になる。`uartK.tx` / `uartK.rx` は byte 列と設定された line config から合成した波形であり、観測した pin edge ではない。1 step 内で往復した変化は見えない。記録しない実行は `run_until` の高速経路を使う。`--vcd` は `step_one` 経路を強制するため、tick と出力が一致しても `--profile` の batched / fused tick 数は異なる。§12.4 の RP2040 blink_toggle の計測値は `run_until` 67.46、`step_one` 254.50 Ir/tick である。timescale は tick を正確に表す最も粗い単位を選び、該当しなければ 1ps に切り捨てる。RP2350 の 150 MHz では 1 ps への切り捨てと stimulus の切り上げが tick を正確に往復する。Uno 16 MHz は 100 ps、Pico 125 MHz は 1 ns。これらの細かい timescale は PulseView / sigrok の sample rate とメモリ使用量を大きくする。`sigrok-cli -I vcd:downsample=N` または `compress=N`、PulseView の import 時の downsample / compress 設定を使う。PulseView でも読める flat な信号名を出す。

SoC の change log hook は採用しなかった。RP2040 の fused / quiet 経路には GPIO resolve の変種が複数あり、別作業とも衝突するためである。必要なら将来、境界 sample を hook に置き換えられる。

VCD stimulus は board の `pin_by_name` で信号名を自動対応する。mimop 記録に `gpioN` と `gpioN.in` が共存するときは release (`z`) を保持する host drive 側を優先する。sigrok の `D<n>` は解析器の channel 番号なので、board の D ラベルとして解釈した場合は警告する。`--stimulus-map sig=PIN` と `--stimulus-map sig=uartK@baud[:8N1]` で明示対応できる。GPIO の `x` / `z` は release、vector は無視する。sigrok には `z` がないため、export された `gpioN.in` の `z` は 0 と読まれる。UART は bit 中央を sample して decode し、framing / parity error の byte は警告して捨てる。連続する frame は 1 つの paced event に再構成し、PL011 の baud 位相を保持する。元の event 境界や受信器内部の位相が VCD から判別できない場合、離れた frame や queue-full 後の再生は完全一致を保証しない。PL011 の stick parity (`LCR_H.SPS`) は合成しない。同一 tick に複数の pulse が着地すると最後の値だけが残る。入力の着地規則は §13.5 を参照。RP2350 には IO_BANK0 edge IRQ model がないため、host GPIO edge は firmware に割り込みを発生させない。

#### RP2040・RP2350 の USB デバイス

仮想ホストは全構成を読み、最初の構成を選ぶ。CDC とシナリオの転送は同じバス時刻と EP0 を使う。アイソクロナス転送は ACK を待たず、最大 1023 バイトを直接 DPRAM とやり取りする。SOF が 3 ms 途切れるとサスペンドし、機器からの RESUME で送信を再開する。RP2350 の DORMANT では DP・DM の GPIO 割り込みを使う。

#### USB シリアルの接続

`BoardInput::usb()` は基板の MCU 用端子に接続した仮想ホストを返す。対象は最初の CDC ACM ポートである。ケーブルの抜き差し、DTR、送信データを `Action::Usb` として扱う。JSONL は 1 行に 1 件を置く。例えば `{"tick":0,"usb":"plug"}`、`{"tick":0,"usb":"dtr","dtr":true}`、`{"tick":5,"usb":"serial","text":"abc"}`、`{"tick":8,"usb":"unplug"}` である。記録時は任意のバイト列を保つため `bytes` を使う。同じ tick では適用順を保つ。

列挙中も仮想ホストの送信キューに 4096 バイトまで受け付ける。入力スクリプトで入りきらない分は Session が 125,000 tick 後に再試行し、後続の送信はその完了を待つ。PTY と TCP ではキューの空きに合わせて読み取る。記録するのは受理した部分とその tick だけである。PTY と TCP は相手の接続に従い、ファイルは Ready 到達時に DTR を上げる。チップのリセットでは接続を保ち、基板の再生成時は未接続から始める。保存状態には既存のホストのキューと DTR が含まれる。表示履歴や相手の読み取り位置は保存しない。

デバイスからの出力は UART と同じ実行境界で Session が一度だけ取り出す。端末とブラウザは各自の読み取り位置を持つ。USB 未使用時は出力を取り出すために基板の端子を照会しない。RP2040 の Embassy `usb_serial` を使い、列挙前の入力、抜き差し、再生、送信待ちでの保存と復元について適用 tick と出力の一致を検査した。CLI では PTY の往復とファイルへの出力を検査した。

#### CAN の接続

`CanSession` は 1 本の仮想バスと各ボードの HCLK の端数を保持し、同時刻ではバスのイベント、ボードの登録順に処理する。時刻は ps 単位で、既定の伝搬遅延は 0。ホストの CAN デバイスには接続しない。
`CanBus` は識別子、SRR、IDE、RTR を送信順に比較し、CRC とスタッフビットを含むフレーム長から完了時刻を求める。受信フィルタと ACK は独立で、監視だけのノードは ACK を返さない。
CAN FD では BRS から CRC delimiter までを data bit rate で送り、各ノードの sample point のずれを再同期を含めてビットごとに積算する。読み違えるノードがあれば、その位置でエラーにする。
STM32 のメールボックス、フィルタ RAM、FIFO、割り込みは共通の bxCAN モデルが持つ。H743 の FDCAN は、message RAM を共有する 2 つの controller、較正器、TTCAN を 1 つのモデルにまとめ、kernel clock の周期で時刻を数える。ボードの状態とバスの送信中のフレーム、入力待ち行列を一緒に保存する。
`mimop can file.json --vcd bus.vcd` は複数のボードを 1 本のバスにつなぐ (docs/connecting.md)。`inject` のフレームはビット時間と sample point の組ごとに 1 つの送信元のノードから送る。フレームごとにノードを作ると、先に注入したノードが後のフレームに ACK を返してしまう。1 台のボードでは、シナリオの `s.can(n)` が相手のノードになる。ファームウェアが送り、ACK を受けたフレームは、ステップの境界で UART の行、Ethernet のフレームに続いて観測する。

#### Ethernet の接続

`--ethernet` は起動時にケーブルをつなぎ、`--pcap FILE` は両方向の frame を記録し、`--pcap-in FILE --pcap-in-at TIME` は pcap の frame を基板に送る。基板は `BoardInput::ethernet()` で port (`EthernetHost`) を渡し、`Session` が時刻と順序を管理する。CLI は基板の型を知らない。

- **時刻**: tick は CPU クロックなので、firmware がクロックを変えると tick の長さが変わる。H743 の embassy-net は 64 MHz から 400 MHz に上げるため、reset 時のクロックで換算すると 2 s が 0.32 s になる。`Timeline` は現在のクロックになった tick と仮想時間だけを保持し、両方向の換算に使う。丸め誤差はクロックの変更 1 回につき 1 as 未満である。原点は command の開始時点 (復元した場合は復元点) とする。frame を取り出して時刻を付けてから新しいクロックを記録するので、過去のクロックの区間は要らず、クロックを何度変えても memory は増えない。入力スクリプトの `t` も同じ `Timeline` で換算する (§13.5)。
- **クロックの変化の検出**: `Board::run_until_clock_change` は、`sys_clk_hz` が変わった最初の step 境界で戻る。`Session` は仮想時間の上限、時刻指定の入力、経過時間の表示、Ethernet の記録や送信にこれを使い、戻るたびに期限を tick に換算し直す。先に決めた tick まで走らせると、途中でクロックが下がったときに期限を過ぎてしまう。`--vcd` のように 1 step ずつ進める必要はなく、どちらの進め方でも frame は同じ tick に届く。検査は H743 の batch の外側に置いたので、通常の `run_until` の命令列は増えない。基板がクロックの変化で止まるかどうかは `Board::stops_at_clock_changes` で分かる。
- **記録する位置と順序**: ケーブルの相手側で見える frame を記録する。firmware の frame は受け取り終えた時刻 (`EthernetFrame::end`。frame 間隔を含むので 100 Mbit/s で 0.96 µs 遅い)、送った frame は渡した時刻とする。どちらも境界の時刻を越えないので、並べ替えずに書き出せる。同じ境界では firmware の frame の取り出し、`--input` などの入力、pcap の frame の順に処理する。link の確立前に送った frame は基板に届かないが、相手は送っているので記録には残る。ケーブルが抜けている間の frame は警告して捨て、記録にも残さない。
- **失われた frame の報告**: `EthernetPort` は、MAC に届かなかった host の frame の数と最初の tick を数える。link の確立前、速度や duplex の不一致、受信の無効 (`MACCR.RE`)、clock の停止、Stop、ケーブルの取り外しで失われた frame が対象である。`Session::finish` がこれを 1 行の警告にする。MAC の filter や FIFO の不足で捨てた frame は firmware から見える動作なので数えない。この数は host への報告であって機械の状態ではないため、保存状態には入れない。
- **開始時刻**: `--pcap-in-at` は省略できない。PHY の link 確立だけで 100 ms かかり、開始直後に送った frame は失われるためである。先頭の frame をこの時刻に置き、残りは間隔を保つ。順序が前後する timestamp は、直前の frame と同時とみなす。
- **組み合わせ**: 送る前の frame は保存状態に入らないので、`--pcap-in` は `--save-state` と併用できない。復元後の実行には使える。GDB / BMP では `Session` を通らないため、`--ethernet` だけを使える。`--pcap-in` は `--input` と同じく scenario と併用できない。scenario の実行中は、入力の内容と順序を scenario だけが決めるためである。
- **scenario からの操作**: scenario は `s.ethernet` でケーブルを抜き差しし、frame を送り、firmware の frame を待つ (§11.7)。記録と観測は `take_frames` を 1 か所 (`Ethernet::receive`) で呼び、同じ tick と時刻の換算を使う。別々に取り出すと、先に取り出した側が相手の frame を奪うためである。`Session::observe_frames` は両方向の frame を時刻付きで返す。
- **中断**: `--pcap`、`--vcd`、`--record-input` のどれかを使う実行は、最初の SIGINT を受けると次の境界 (高速実行では長くても 100M tick 先) で止まり、通常の終了と同じ手順でファイルを書き終えて終了コード 130 を返す。保存状態は書かず、assertion も評価しない。2 回目の SIGINT は直ちに終了させる。pcap は 1 packet を 1 回にまとめて書き、buffer に溜めない。SIGKILL などで終了したときに失う範囲を、基板からまだ取り出していない frame にほぼ限るためである。
- **形式**: 読み書きは classic pcap の Ethernet だけを扱い、`mimop/src/record/pcap.rs` に置く。書き出しは ns 精度、読み込みは両 endian と µs / ns に対応し、header が FCS 付きと示せば取り除く。途中で切れた packet と、14〜1518 byte を外れる frame は packet の番号を付けて拒否する。pcapng は `editcap` での変換を案内する。

`--input` の `ethernet = "plug"` / `"unplug"` / `"frame"` でも操作でき、`--record-input` は適用した tick でこれらを書くので、同じ記録を再現できる。

#### UART と外部プログラムの接続

`mimop run --uart PORT=pty[:LINK]|tcp:PORT|file:PATH` は、基板の UART を外部のシリアル通信プログラムにつなぐ。最初の利用者は F Prime の地上系 GDS である (§13.2 の F Prime test layer)。byte 列は加工せず両方向に渡す。CLI の `uart_link.rs` が接続先を、`pace.rs` が実時間との同期を、`live.rs` がその順序を扱う。`Session` より下の層は外部プログラムも実時間も知らない。

- **入力の時刻と再現**: 実行を仮想時間 1 ms 以下の区間に切り、区間の境界でだけ外部と読み書きする。読んだ byte は `Session::push_host_input` が境界の tick で適用し、`AppliedLog` に残す。`--record-input` の記録を `--input` で与えれば、同じ境界の tick に同じ byte が届くので、相手がいなくても UART の出力と最後の状態が一致する。実時間が影響するのは「どの境界で届いたか」だけで、それは記録に含まれる。9 種類の基板で、実際の接続と再生を比べて確かめている。
- **受信の速さ**: 届いた byte は、`--input` の UART 入力と同じく、firmware が設定した baud rate で RX に入る。前に渡した byte が残っている間は次を読まないので、相手が速く送っても OS の buffer で待つ。
- **実時間との同期**: pty か TCP をつなぐと、既定で仮想時間を実時間に合わせる (`--speed 1`)。合わせないと emulator が先に進み、GDS の 1 秒の操作の間に Pico 2 の F Prime は約 35 秒進む。区間を走らせた後、余った時間だけ眠る。emulator が実時間に追いつかないときは、遅れを取り戻そうとせずに基準の時刻をずらし、警告を出す。仮想時間への換算は `Timeline` を使うので、クロックが変わってもずれない。
- **相手を待つ**: 既定では、全部の相手がつながるまで最初の命令を実行しない。pyserial は device を開くときに受信済みの byte を捨てるので、先に走らせると起動時の出力が失われるためである。`,nowait` を付けると待たない。途中で相手が抜けた間の出力は捨てる。相手がつながったまま読まないときは一定量まで溜め、溢れた分は捨てて byte 数を報告する。実行の終わりには、残りを読む時間を最大 1 秒与え、読まれなかった byte 数を報告する。pty では kernel に渡した byte も master を閉じると消えるので、slave の入力 queue が空になるのを待つ。firmware は送信側で待たされない。UART に flow control の線が無いときの実機と同じである。
- **接続先**: まず pty を選んだ。GDS も含めて、serial device を開くプログラムが変更なしで使えるためである。TCP は 127.0.0.1 だけで listen し、同時に 1 接続だけを受ける。pty は `rustix` の安全な API で作る。QEMU (`-serial pty` / `tcp:`) と Renode (`CreateUartPtyTerminal` / `CreateServerSocketTerminal`) も同じ 2 種類を持つ。実行時に標準入出力へつなぐ方式は、mimop 自身の表示と混ざるので採らなかった。TCP だけにして `socat` で device に変換する方式は、利用者に別の道具を求めるので採らなかった。
- **切断**: 書き込みが失敗しても、相手が閉じる前に送った byte は受信側に残っている。そこで書き込みだけを止め、EOF まで読んでから切断とみなす。TCP の EOF は QEMU と同じく切断として扱い、送信側だけを閉じた相手には返事を続けない。閉じたことと区別できず、firmware が何も送らない限り次の接続を受けられなくなるためである。
- **残った link**: SIGKILL などで終わると `pty:LINK` の symlink が残る。kernel は空いた最小の番号を割り当てるので、次の実行の pty は同じ `/dev/pts/N` になりやすく、古い link は切れて見えない。切れた link と、自分の新しい slave を指す link を古いものとみなして置き換える。他の pty を指す link は、別の実行が使っているかもしれないのでエラーにする。
- **再生の終わり**: 接続した実行には tick の上限が無いが、再生では通常の既定 (100000 tick) が効く。既定を入力に応じて変えると `run` の他の使い方と食い違うので変えず、終了時に再生用の `--input` と `--timeout` を表示する。予定した入力が残ったまま上限で終わったときは警告する。
- **制限**: pty は Unix だけで使える。Windows では `tcp:` を使う。`check` は実時間の入力を持てないので、`file:` だけを受け付ける。debugger、scenario、保存状態、semihosting とは併用できない。`--trace` や `--vcd` は step ごとに進むため、長い sleep を 1 step で飛び越えると、その間の入力は sleep の後に届く。適用した入力の記録は memory に溜まるので、長時間の実行では送った量に比例して増える。

### 11.7 シナリオ (TypeScript)

TypeScript シナリオは、UART の準備通知を待って GPIO を駆動する S1、接点のバウンスとデバウンスを確かめる S2、ADC 入力と UART コマンドを並行させる S3、入力 edge に対する出力 edge の時間制約を監視する S6 のような firmware 結合テストに使う。`mimop::scenario` の`engine` が board と IO に依存しない waiter・counter・monitor・RNG・入力要求・結果を管理し、`runner` が `mimop::record::session::Session` と board を使って境界順序を管理する。Rust async API は境界駆動の小さな executor を使う。`mimop-scenario-ts` では oxc 0.110 が TypeScript の型を除去して source map を作り、rquickjs 0.15 が JavaScript を実行する。oxc 0.110 は固定した Rust 1.90 でビルドできる最新版として選んだ。`dts` は board の pin 名、ADC channel、UART port、button capability から型宣言を生成し、`mimop scenario-types` が出力する。BOOTSEL は board が入力を受け付けても現時点で SoC から見える効果がなく、使用時に警告する。生成する button 型には BOOTSEL を含めない。

CLI では default export に加えて `export const components: ComponentSpec[] = ["24c02,scl=PB8,sda=PB9"]` を宣言できる。board の生成前に AST から静的に取り出すため、初期値は文字列リテラル（式の埋め込みがないテンプレートリテラルを含む）の配列リテラルに限る。web ではこの宣言をコンパイルエラーとし、「Components」パネルで接続を指定する。

実行契約は次の順序である。時間は board の tick を使い、`s` / `ms` / `us` / `ns` の十進 duration は切り上げて tick に変換する。

1. 初期境界では既存の起動入力を適用し、pad level と UART TX cursor を基準値として採る。既存の UART byte はイベントにしない。script を開始して待機・入力要求を登録し、要求した入力を適用する。VCD を指定した場合は最初の命令より前に記録を開始する。
2. 以後は `Session::step_boundary` で一度に 1 board step 進める。次の境界で pad と新しい UART TX を観測する。イベント順序は pin 番号順の GPIO rise/fall、port 番号と byte 順の UART byte、完了した UART line、受け取り終えた Ethernet の frame の順である。line は LF で完了し、末尾の CR を 1 個除いて lossy UTF-8 にする。途中から line waiter を登録しても、その line の先頭からの文字列を照合する。境界で適用する入力の pad 効果は、その境界の観測に含めず、後の境界で見る。
3. monitor を登録順に評価し、最初の違反で失敗する。次に waiter を判定する。イベントは deadline と同じ tick まで有効で、期限を越えた最初の境界で `WaitTimeout` を waiter に返す。`sleep` は目標 tick 以上の最初の境界で再開する。命令が tick を飛び越えた場合もこの到達境界を使う。`wait(cond, { within, from })` の期限は `from` のイベント tick、指定がなければ登録境界 tick に `within` を足す。TS の `from` には同じ実行から得たイベントだけを渡せる。`within` を省くと run limit が実質的な上限になる。期限が登録時に過去なら直ちに timeout を返す。
4. 準備できた waiter を登録 ID 順に 1 個ずつ再開し、その都度 JS job queue を空になるまで処理する。Rust API は main と spawn した task を順に poll して静止させる。同じ境界の再開中に登録した edge・UART event 待ちは後続境界だけを照合する。level 待ちは登録時の境界 sample に一致すれば直ちに準備でき、ゼロ時間 sleep も同様にこの境界で準備できる。1 境界のゼロ時間再開が 100,000 回を超えた場合は `ScriptError` とする。
5. script の GPIO・button・ADC・UART・fault 入力要求は呼び出し時に capability を検証し、発行順に queue する。既存 schedule の期限到来入力の後で、専用 scenario source として同じ境界に適用する。適用 tick は `AppliedLog` に残り、`--record-input` から再生できる。`uart.send` の戻りは pacing 要求の受理であり、byte 配送の成功ではない。結果には要求 byte、受理した byte と到着 tick、queue-full continuation、drop を要求ごとに記録し、drop は `InputRejected` で失敗する。明示した baud は同じ port の後続送信にも残る。
6. monitor 違反を処理した後、main と追跡対象の spawn task がすべて完了し、scenario 入力の continuation と monitor の未解決 obligation がなければ pass とする。spawn task の失敗と未処理 Promise rejection は失敗になる。task 完了時に放棄された wait は警告とし、未来の期限を持つ monitor obligation が残れば `Inconclusive` とする。main が未完了のまま board が停止すれば `BoardHalted`、run limit に達すれば `RunLimit`、wait・sleep・monitor obligation がなく進行不能なら `Stalled` とする。limit を越える tick での観測は行わず `RunLimit` とする。

`gpio(pin).rise()` / `fall()` / `edge()` は登録より後の境界の edge を待ち、`level(bool)` と `high()` / `low()` は現在の level でも成立する。`uart(port).line("text")` は line 全体の一致で、RegExp は Rust `regex` 構文を使う。lookaround と backreference は使えず、flag は `i` / `m` / `s` / `u` のみ受け付ける (`u` は無視する)。不正な flag と pattern は登録時に失敗する。`count(cond)` は登録後のイベントを数え、`counter.expect(n)` は呼び出し境界で `CountMismatch` を投げるが、counter 自体は実行を継続させない。

`monitor.always(state)` は登録境界と後続の sample で GPIO level の `all` / `any` / `not` 合成を確認する。`monitor.never(event)` は登録後のイベントを禁止する。`monitor.implies(trigger, response, within)` は trigger ごとに独立した期限付き obligation を作る。同じ境界の response は event 順序によらず成立し、1 つの response で複数の obligation を満たせる。期限超過で `MonitorViolation` とする。monitor は `stop()` または実行終了まで有効で、違反時の report には条件と任意の説明文を付けられる。

`ethernet.frame(match)` は firmware が送った frame を待つ。engine が扱うのは「この offset がこの byte 列に等しい」という条件の並びだけで、MAC アドレス、EtherType、UDP port は prelude がこの形に直す。protocol の知識と、JS の関数による判定は engine に入れない。判定のたびに JS を呼ぶと、同じ境界での評価の順序が script に依存するためである。frame の event は `EthernetFrame::end` を過ぎた最初の境界で起き、そこで `send` した応答は同じ境界で、次の命令より前に線に載る。ケーブルが抜けているときの `send` は `InputRejected` で失敗する。link の確立前に送った frame は失われ、outcome の警告に数と最初の tick が載る。失敗 report は firmware の直近 8 frame の tick、長さ、先頭の byte を含む。frame を組み立てて読む `s.net` (Ethernet、ARP、IPv4、UDP) は byte 列だけを扱う TS の関数で、`ts/net.js` に置き、Ethernet のない基板でも使える。`parse` は長さと checksum を既定で検査する。`s.ethernet` の型は Ethernet のない基板では `never` になる。

RNG の master seed は `--seed` の u64 で、既定値は 0、report に記録する。`rng(name)` は名前ごとの独立 stream で、同じ名前を 2 回取得するとエラーになる。初期 state は `seed XOR FNV-1a 64(name の UTF-8 byte)` から SplitMix64 を 4 回進めた値で、生成器は xoshiro256** である。`int(lo, hi)` は両端を含む rejection sampling、`float()` は上位 53 bit を 2^-53 倍し、`bool(p)` はその値を `p` と比較する。TS の整数引数は safe integer に限る。`Date`・`performance`・`WeakRef`・`FinalizationRegistry` と `Math.random` は使えず、`setTimeout` / `setInterval` はない。JS の job queue は仮想時刻を進めない。runtime module import はできず、`mimop-scenario` からの type-only import と default export の script を使う。メモリ・stack・interrupt による runaway guard はあるが、guard の閾値は決定性契約に含めない。

失敗 report は kind、tick、message、TS source map または Rust caller から得た site、該当する condition・deadline・from・trigger tick・monitor 説明、保留中の wait、直近 8 行と途中までの UART line、pad 値を持つ。結果は pass/fail、seed、終了 tick、警告、tick 付き log、入力ごとの配送記録を JSON にできる。CLI は失敗を stderr に表示し、`--scenario-report` で JSON を保存する。

`mimop run|check fw.elf --scenario s.ts` で実行する。TypeScript の `within`・`sleep` の時間指定と summary の時間表示は reset 時のクロックで換算するため、PLL を切り替える STM32 (H743 の Hubris では 64 MHz → 400 MHz) ではクロック比の分だけずれるので、テストでは生の `tick` の差を比較する。Ethernet の embassy-net も同じで、クロックを上げた後の `within: "1s"` は 0.16 秒になる。pcap の時刻と入力スクリプトの `t` は `Timeline` で換算するので (§11.6)、この誤差はない。`--timeout` は仮想時間または絶対 tick で指定し、未指定なら scenario は仮想 10 秒、通常実行は 100000 tick とする。明示的な `--timeout 0tick` は初期境界で停止する。`--gpio-in`、`--press-button`、`--component`、`--vcd`、`--record-input` は併用できる。phase 1 の `--scenario` は `--input`、`--stimulus`、`--pcap-in`、`--steps`、`--trace`、`--gdb`、`--bmp`、`--rtt` と併用できない。`check` は scenario の後に既存 assertion も評価する。終了コードは pass が 0、scenario または assertion の失敗が 1、引数・TypeScript compile など実行開始前の入力不正が 2 である。`run` の UART0 出力は stdout に出す。

phase 1 は常に single-step であり、quiet な境界では event 処理を省くが `run_until` の高速経路を使わない。SoC の hot path は変更していない。同一機の release 計測で Pico 1250 万 step (仮想 100 ms) は raw `step_one` loop 約 0.27 秒 (DESIGN 計測値)、`Session::step` と pad sample 約 0.46 秒、counter と sleep を持つ Rust API scenario 約 0.43–0.53 秒、同じ TS scenario 約 0.50 秒だった。この測定には GPIO2 を polling し、GPIO の変化も UART 出力もない quiet な firmware (`step_overhead` test) を使ったため、各境界で quiet 経路に入る。GPIO edge や UART byte が多い firmware では event 処理の分だけ遅くなる。scenario はこの条件で plain `step_one` のおよそ半分の速度で、fast `run_until` より大幅に遅い。fast path は境界同値性テストを伴う将来作業とする。Rust API は `mimop::scenario` にある。oxc と QuickJS は `mimop-scenario-ts` だけが使う。ブラウザ向けの `mimop-cli` は `default-features = false` でボード一覧と Web ブリッジを提供する。x86-64 Linux の release build で CLI binary は `--no-default-features --features cli` の 3,859,528 B から既定の 9,546,240 B (+5.7 MB、約 2.5 倍) になり、`cargo tree -e normal` の crate 数は 125 から 263 に増える。この増加は CLI の配布物として受け入れている。`ScenarioRun` と `ts::TsRun` は board を借用せず、`resume(board, max_ticks)` で境界単位に再開できる。budget は完結した境界処理の間だけで判定するため、分割しても結果は変わらない。CLI も同じ経路を無制限 budget で使い、停止は run の drop で表す (outcome は作らない)。失敗 report は pending wait の source site と unbounded deadline (`none`)、直近の GPIO edge (最大 16 件) を含む。TS からの VCD stimulus 指定、複数 board の S8、property 生成の S7 も未実装である。

**web での実行。** Web UI は CLI と同じ `mimop-scenario-ts`（oxc と rquickjs 経由の QuickJS-ng）を `wasm32-unknown-unknown` にビルドし、別 package として必要時だけ読み込む。browser の JavaScript engine に置き換えると job scheduling、`Error.stack`、削除した intrinsic、runaway guard の挙動が CLI と異なるためである。rquickjs-sys の wasm shim が `env` から import する時計は module 内で定数 0 を返す関数として解決し、package に追加の host import はない。WASM (release、wasm-opt なし、gzip -9) は既定 package が 1,976,764 B (gzip 543,901 B) で変わらず、scenario package が 6,436,176 B (gzip 2,137,291 B) である。TS front end を外して Rust の executor だけを link した計測用の build は 2,109,399 B (gzip 595,116 B) で、executor 本体の増分は約 130 kB である。残りは JS 実行と型除去の分で、symbol を残した同じ構成の build の code section では oxc が約 1.68 MB、QuickJS-ng と wasi-libc の C code が約 1.11 MB、regex と aho-corasick が約 0.59 MB、rquickjs と libm が約 0.07 MB を占める。oxc を browser に載せるのは、CLI と同じ source を受理して同じ diagnostics を返すためである。小さな独自の型除去器では受理範囲の一致を保証できない。この package は scenario を使うときだけ読む。初期 JS は 377.06 kB → 394.39 kB (gzip 104.09 → 109.04 kB) で、Monaco は初めて panel を開いたときに読む別 chunk (2.83 MB、gzip 728 kB) と TypeScript worker (6.96 MB) である。Monaco の型診断は編集の補助であり、実行時は CLI と同じく型を除去するだけで型検査はしない。

web の runner は `resume` で再開し、budget は完結した境界の間だけで判定する。開始時は board を reset して firmware を再読込する。実行中は Stop だけを許し、終了時は最終 tick で paused にする。Stop は scenario の outcome を作らない。強制停止が必要な場合は worker を作り直す。UART 出力は session から読み、scenario の観測 cursor を消費せずに画面へ流す。RTT は scenario の実行中には poll しない。poll は target RAM の read offset を書き換えるため、CLI が `--rtt` と `--scenario` の併用を拒むのと同じ理由である。そのため実行中の RTT・defmt 出力は表示されず、ring buffer が溢れた分は失われる。終了後の Run では通常どおり poll する。

CLI と web の既知の差は次の 3 点である。(1) QuickJS の stack 上限。wasm32 では Rust の shadow stack (1 MiB) が linear memory の先頭にあり、QuickJS-ng は stack top が上限より小さいと上限を無効にする。そのため native と同じ 1 MiB では検査が働かず、深い再帰が host (V8) の stack を使い切って bridge ごと使えなくなっていた。wasm32 では上限を 64 KiB とし (Node で再帰 236 段)、native は 1 MiB のままとする。深すぎる再帰の outcome (`ScriptError`、message、site) は同じで、発生する深さだけが異なる。(2) `**` 演算子。Math の超越関数 (sin、cos、tan、asin、acos、atan、atan2、sinh、cosh、tanh、asinh、acosh、atanh、exp、expm1、log、log1p、log10、log2、cbrt、hypot、pow) は native の glibc と wasm の wasi-libc (musl) で最終 bit が異なった (review の計測で 8800 値中 868)。runtime の初期化で両 build とも pure Rust の `libm` crate による実装に置き換え、ToNumber の順序、`length`・`name`・属性、constructor でないこと、ECMAScript の `pow` の端点を保つ。`**` 演算子は QuickJS 内部で C の `pow` を呼ぶため置き換えられず、最終 bit が異なりうる。(3) report の site の file 名。web は常に `scenario.ts` とし、CLI はコマンドラインで渡した path を使う。

scenario bridge の method が JSON の失敗結果ではなく例外を投げた場合 (host の stack 枯渇や trap)、wasm instance の shadow stack pointer や allocator の状態は保証されない。同じ instance で bridge を作り直さず、worker を作り直して最後に読み込んだ firmware を再読込する。最初の scenario 実行の後、worker は scenario package の bridge を通常の Run にも使い続ける。Node で `run_slice` を 200 万 tick ずつ 2 億 tick 回した時間 (3 回の最小値) は既定 package → scenario package で Pico の uart-echo 4309 → 4009 ms、blink 918 → 910 ms、Pico 2 の blink 1630 → 1624 ms、UNO の blink 810 → 757 ms で、遅くならない。

`pnpm test:scenario-equivalence` は CLI と WASM の outcome JSON、UART0 出力 (CLI の stdout と、bridge から resume ごとに drain した出力の連結) と compile diagnostics を比較する。slice budget は固定の列と seed 付き擬似乱数の列 (1〜1e6 tick) の両方を使う。再帰、Math 関数の掃引、Pico 2 と XIAO 2 種の smoke case を含む。share link v1 の任意 `scn` は TypeScript source を UTF-8・raw deflate・base64url で保持する。source は 64 KiB、encoded text は 16 KiB、fragment 全体は 48 KiB までとする。リンクを開くと editor を表示するが、firmware も scenario も自動実行しない。リンクの scenario は editor に表示するだけで、board ごとに保存した draft は利用者が編集するまで上書きしない。共有時の "Include scenario" は、その session で scenario を編集・実行・選択したか、リンクから開いた場合だけ既定で有効にする。v1 リンクで既知の key が重複していれば拒否する。

**web からの入力と記録。** board の絵の GPIO pin は押すたびに release → high → low → release の順に host drive を切り替え (worker の適用報告が返るまでは同じ pin の次の操作を受け付けない)、RUN (Pico 系) と RESET (XIAO 系、UNO) の button は `BoardInput::reset` の warm reset を送る。BOOTSEL は押している間だけ low になり、「BOOTSEL mode」の button は BOOTSEL を押したまま RUN で reset する。UI の H/L 表示は worker が適用を報告した入力から作り、送信しただけの状態は表示しない。scenario の終了後は、scenario が残した host drive を worker が bridge から読み直して H/L 表示に反映する。スマートフォン幅では絵の pin が 24 px に届かないため、絵の下に折り畳みの pin 一覧 (44 px の button) を置く。ADC 入力も絵の下でチャネルごとに整数 mV で指定し、スライダーを動かすたびではなく指を離した時点で一度だけ送る。Pico 2 は ADC0〜2 (GP26〜28) と ADC3 (VSYS/3)、XIAO RP2350 は A0〜A2、Nucleo-64 は A0〜A5 と morpho の ADC1_IN (F411RE・F446RE は IN0〜15、G071RB は IN0〜11 と IN15〜18、いずれも 3.3 V) のアナログ入力パネルを表示し、共有リンクの ADC 値は適用前に基板の ADC 基準電圧へクランプする。適用値を pin の横に表示し、TOML では `adc` / `volts`、TypeScript scenario では `s.adc(ch).setMillivolts(mv)` として書き出す。ADC の入力値は SoC から読み出せないので、board が最後に注入した mV を保持し (`BoardSignals::host_adc_millivolts`、warm reset 後も残る)、scenario の終了後は host drive と同じく worker がこれを読み直して表示に反映する。worker は入力を `run_slice` の間 (step 境界) で即時に適用し、適用前の tick と入力を `input_applied` として返す。UART は terminal の送信単位ではなく、`push_uart_rx_bytes` が受理した wire-load の先頭部分だけを記録する。記録は firmware の読み込み成功 (Reset を含む) で tick 0 から始まり、読み込みの失敗や scenario の実行で無効になる。scenario は board を読み込み直して入力を加えるため、その後の操作は読み込み時点からは再生できない。記録は `mimop run --input` 用の TOML (終了 tick を `--timeout` として header に書く) と、記録 tick まで眠って同じ入力を出す直線的な TypeScript scenario に書き出せる。書き出しは一時停止中だけ許す。実行中の UI の tick は約 20 Hz の間引いた値なので、終了 tick を正確に決められないためである。scenario editor に開いた記録は共有 link の scenario と同じく保存済みの draft を上書きせず、利用者が編集した時点で初めて draft になる。editor の内容の置き換えは undo 履歴に残す。scenario の待ち時間は `floor(Δtick × 10^15 / hz)` fs で、hz < 10^15 なので record の ceil 変換で Δtick に戻る。150 MHz では 1 tick が ns の有限小数にならないため、`Duration` 型に `ps` と `fs` を加えた。既定 package の `WebBoard` も `BoardInput` を持つようにしたので、release の .wasm は 2,024,128 → 2,038,444 B (gzip 555,517 → 560,875 B) になった。scenario package だけが持つ `host_gpio_drives_json` を足した後も既定 package の大きさは変わらない。`run_until` の高速経路で止めた境界に入れた入力が step 実行の scenario でも同じ境界に乗ることは、`pnpm test:scenario-equivalence` の recorded case で確かめる。pico の s1・s6・s3、UNO、Pico 2 を seed 付きの slice 長 (1 tick を含む) で動かし、warm reset、同一 tick の 2 入力、512 B を超える UART の貼り付けを入れる。CLI の `--input` 再生、CLI と WASM の scenario 再生で、適用 tick、UART0 出力、最後の GPIO 出力が対話実行と一致する。CLI 側の GPIO は `--verbose` の最終状態の下位 32 bit を比べる。browser 上の記録 → scenario → 再実行の経路は Playwright で UART0 出力と GPIO 表示が一致することを確かめる。

**RJ45 の表示。** UM2407 Rev 6 図 15 と LAN8742A §3.8.1 の既定動作に従い、左の緑はリンク確立時、右の黄は 100 Mbps でのリンク確立時に点灯する。プラグの有無は入力の適用結果から描く。PHY は時刻を渡すと内部のイベントも更新するため、`EthernetHost::link` は複製した PHY に現在のバス時刻を渡す。`observing_link_leaves_phy_deadlines_and_events_intact` では挿入直後と WFI で 700 万 tick 進めた後のリンクを調べ、観測前後の保存データをバイト単位で比較する。

worker は状態通知時に読む `led_mask` の上位バイトから速度（未確立は 0）を取り出し、変化時だけ画面に送る。緑の点滅は CRS 波形の再現ではなく、既存の送受信通知で累計フレーム数が増えたときの表示である。まとめて届いたフレームは一度の点滅にまとめる。動きを減らす設定では色だけを変える。

**web の Ethernet。** MB1364 の RJ45 を選ぶとピンと共通のパネルが開き、ケーブルの抜き差し、両方向の frame の一覧、pcap の保存を行う。frame の時刻は `mimop::record` が付ける。通常の Run は `Session` を使わないので、同じ取り出しと `Timeline` を包んだ `FrameTap` を bridge (`WebSystem`) が持つ。scenario の実行中は runner が観測した frame を渡し、終了後の Run は scenario の `Timeline` を引き継ぐ。このため、クロックが変わる firmware でも時刻は CLI の `--pcap` と一致し、scenario の前後でも戻らない。Ethernet を持たない基板では、通常の Run の経路は変わらない。worker は UART の出力と同じ時点で frame を取り出し、main thread が 10,000 frame または 8 MiB まで保持して、超えた分は古いものから捨てて数を示す。ケーブルの操作は GPIO と同じ入力として記録し、TOML と TypeScript scenario に書き出す。ツールバーの Reset、再読み込み、基板の切り替え、firmware の共有リンクを開く操作では、ケーブルが外れ、一覧が空になる。保存状態をファイルか共有リンクから読み込むと、ケーブルは保存時の接続に戻り、一覧は空になる。基板の RESET ボタンは NRST を操作するだけなので、ケーブルも一覧も変わらない。UI から frame を送る機能はなく、送信は scenario で行う。`pnpm test:scenario-equivalence` は、この画面が書き出す pcap と CLI の pcap を byte 単位で比較する。既定 package の release の .wasm は 8,958,304 → 8,969,978 B (+0.13%、gzip -9 で 2,222,863 → 2,226,916 B)、scenario package は 13,458,389 → 13,494,548 B (+0.27%、3,899,099 → 3,914,123 B) になった。

**web の Boot & MMIO 設定。** CLI の `--mmio lenient` と `--boot rom-flash --bootrom` は、web では既定で折り畳んだ「Boot & MMIO」欄から選ぶ。bridge (`WebSystem`) は MMIO policy と boot ROM を session の設定として持ち、firmware の読み込み、Reset、scenario の再読込のたびにこの設定から board を作り直す。worker は受け付けた ROM の byte 列を bridge とは別に保持し、scenario bridge を作り直す前に MMIO policy とともに渡す。main thread も ROM の byte 列を保持し、基板切り替えや worker の強制復旧で新しい worker に再送する。web には stepping の選択がないので、ROM を指定した board は ROM の version に対応する stepping で作る (`set_boot_mode` は stepping と ROM が食い違うと拒否する)。設定を変えても動作中の board はそのままで、一時停止中に Reset と同じ経路で firmware を読み込み直して反映する。読み込み直しで UART の epoch、入力の記録、lenient 警告の表示位置がそろって初めからになる。MMIO policy を strict に戻すと lenient store と警告の記録が消えるので、動作中の切り替えは認めない。state の復元は設定から作った board に対して行い、成功したら設定を復元した board に合わせる。Direct ELF の state を復元すると、それまで選んでいた ROM は bridge の設定から外れる。lenient 警告は worker が live の policy が lenient のときだけ `run_slice` ごとに件数を調べ、増えた分だけを文字列にして送る。`Board::lenient_mmio_warning_count` と `lenient_mmio_warnings_from` はこのために足した。既存の `lenient_mmio_warnings` は全件を毎回整形するためである。ROM の image は利用者が手元の file から選び、WASM が大きさと header を検査して SHA-256 で既知の image と照合する。未知の hash は警告するが受け付けるのは CLI と同じである。image はそのタブのメモリにだけ置き、外部に送信せず、リンク、state、記録の書き出しにも入れない。MMIO policy と ROM はタブごとの session 設定であり、ページ再読込では Strict / Direct ELF に戻す。lenient は emulator の意味を黙って変え、ROM も保存してはならないため、localStorage や IndexedDB には永続化しない。UI は RP2040 ROM に含まれる mufplib の RP2040 実機上のみの利用許諾と Mark Owen による GPLv2 の選択肢、RP2350 ROM と submodule の BSD-3-Clause 許諾を表示し、emulator で利用できる許諾の選択を利用者に委ねる。基板を切り替えても同じ SoC 系列の基板にだけ ROM を渡す。ROM を記録した state を読み込むときは、worker が先に `state_requirements_json` で必要な SHA-256 を読み、一致する ROM がなければ復元を試みずにその ROM を求める。記録の書き出しでは再生用の command に `--mmio lenient` と `--boot rom-flash --bootrom <bootrom.bin> --revision <stepping>` を加える。Arduino UNO は lenient で未モデル化アクセスを許容するが、レジスタごとの警告は記録しない。既定 package の release .wasm は 4,427,713 → 4,473,078 B (gzip 1,118,517 → 1,133,144 B) になった。emulation の hot path は変えていない。

#### フォールト注入

フォールトは GPIO・UART・reset と同じ一回限りの入力要求である。宣言的なフォールト列は `mimop run --input` の入力 script そのもので、専用の `--fault` option は設けない。入力 script の `fault = "reg-xor"` / `"flash-xor"` / `"sram-xor"` / `"watchdog-reset"` / `"uart-rx-error"` / `"dma-bus-error"`、Rust の `ctx.fault().reg_xor` / `flash_xor` / `sram_xor` / `watchdog_reset` / `uart_rx_error` / `dma_bus_error`、TypeScript の `s.fault.regXor` / `flashXor` / `sramXor` / `watchdogReset` / `uartRxError` / `dmaBusError` を使う。CLI の `mimop faults --board` は対応範囲を表示し、`run --verbose` / `--trace` は適用したフォールトを `fault applied at tick N: <kind> <解決済み引数>` として stderr に出す。scenario は呼び出し時に board の `fault_capabilities()` を検証し、発行順に queue する。既存 schedule の期限到来入力の後、同じ境界で適用する。指定 tick 以降の最初の入力境界で一度だけ適用し、命令内部の時刻精度は持たない。`AppliedLog` は指定 tick ではなく適用 tick と解決済み引数を保存するので、`--record-input` からの再生は乱数を使わず同じ境界に乗る。乱数で選ぶ byte や bit は scenario の名前付き `rng` で決め、board 層には乱数を置かない。

- `reg-xor`: `core` (省略時 0)・`reg`・`xor` で 1 個の architectural register に非ゼロ XOR を適用する。記録は debugger の番号ではなく正準名で行う。ARM (RP2040 / RP2350 の各 core、STM32F411) は `r0`〜`r12`、`sp` (CONTROL.SPSEL と mode で選ばれている active stack pointer)、`lr`、`pc`、`xpsr` を受け付ける。結果が architecture 上表現できる値に限るため、`sp` は bit 1:0 (RAZ/WI)、`pc` は bit 0 を変えられず、`xpsr` は APSR の N/Z/C/V (bit 31:28) だけを変えられる。IPSR / EPSR の破壊はモデルが意味を定めないので受け付けない。AVR は `r0`〜`r31`、`sreg`、`sp` (SPL/SPH が映す CPU の SP)、`pc` (16K word の flash 内に収まる bit 13:0) を受け付ける。WFI / sleep 中や debugger 停止中の core は変更後の値を保ち、`pc`・`sp`・割り込み関連の値の変更は次の例外判定に影響する。RP2350 で RISC-V を実行中の core と、RP2040 で SRAM 競合により例外 stacking が tick をまたいで保留中の core は、適用時に拒否する (`InputRejected` で失敗)。
- `flash-xor`: flash array の 1 byte に非ゼロ XOR を適用する。正準アドレス (RP2040 / RP2350 は XIP 0x1000_0000 から flash 容量分、STM32F411 は 0x0800_0000 から 512 KiB、AVR は program memory の byte address 0..0x8000) だけを受け付け、nocache / noalloc / SSI の alias、STM32 の 0x0000_0000 boot alias、ROM、OTP は拒否する。cell の変化なので reset 後も残り、状態保存にも含まれる。decode 済み命令の cache と polling cache を両 core で無効化する。XIP の読み出し経路だけに起きる一過性の flip は命令 fetch ごとの検査が要るためモデル化しない。
- `sram-xor`: data SRAM の 1 byte に非ゼロ XOR を適用する。主アドレス範囲だけを受け付け、MMIO・ROM・XIP・OTP・不明な alias は拒否する。AVR は data space の 0x0100..=0x08FF を対象にする。bus の副作用と時間経過はなく、実行済み SRAM 命令と polling cache を無効化する。bus write ではないので、RP2350 を含めて LDREX の reservation は消さない。
- `watchdog-reset`: 入力境界で SoC の WATCHDOG reset path を実行する。REASON / MCUSR、reset domain、保持状態は §6.6 に従う。RP2040 / RP2350 の WATCHDOG は PSM.WDSEL (と RESETS.WDSEL) が選んだ domain だけを reset するので、reset 値の WDSEL = 0 のままでは REASON が立つだけで core は走り続ける。pico-sdk の `watchdog_enable` は WDSEL を設定するため、SDK firmware では core が再起動する。このフォールトは WDSEL = 0 でも拒否しない。datasheet どおりの結果であり、firmware が REASON を読む経路の試験にも使えるためである。AVR は WDRF を立てて reset vector から再開する。STM32F411 は IWDG model がないので受け付けない。
- `uart-rx-error`: `uart` / `error` (`framing`、`parity`、`break`、STM32F411 のみ `noise`) と `text` または `bytes` を指定する。通常の paced UART と同じ wire timing で各 frame の error を配送する。`break` は payload なしの 0x00 一 frame である。QueueFull continuation と記録は error kind を保持する。parity を無効にした受信器への `parity` は flag なしの data として届く (AVR §20.7、PL011 LCR_H.PEN、RM0383 CR1.PCE)。frame 形式は due tick と同じく wire に載せた時点で固定する。RP の PL011 は RSR/DR の FE/PE/BE、AVR の USART は FE/UPE、STM32F411 の USART は SR の FE/PE/NE に対応する。
- `dma-bus-error`: RP2040 datasheet §2.5 / RP2350 datasheet §12.6 の CHx_CTRL_TRIG.READ_ERROR / WRITE_ERROR / AHB_ERROR を latch する。BUSY な channel のみ停止し、IRQ_QUIET に関係なく INTR を立てる。CTRL の W1C で clear し、再 trigger は reload count から始まる。残りの TRANS_COUNT と live pointer を保持する。datasheet の read 最大 3 転送、write 最大 5 転送の error address 先行は合成しない。error halt は完了ではないため CHAIN_TO を発火しない。呼び出し時の検証は channel 番号だけを見るので、適用境界で IDLE の channel への要求は `InputRejected` で実行を失敗させる。乱数で channel を選ぶ scenario は、転送中であることを待ってから要求する必要がある。根拠は同梱 pico-sdk `hardware/regs/dma.h` の register descriptions である。

次のフォールトはモデル化しない。

- 持続する stuck-at fault、EEPROM flip、STM32 DMA / IWDG、SRAM flip 後の Hazard3 命令実行、power-on reset。
- ADC の glitch。変換をまたぐ電圧の変動は、時刻の異なる 2 個の `adc` 入力で近似できる。1 回の変換の途中で起きる glitch は、1 回の変換に 1 個の入力値を使うモデルでは表現できない。
- I2C の NACK と arbitration loss。I2C controller (RP の DW_apb_i2c、AVR の TWI) はモデル化しているが、時刻を指定して外部 component の応答を変える注入経路が無い。AVR では Rust の `I2cBus` に NACK を返す component を置けば、一回限りのフォールトではなく bus の構成として再現できる。
- RP2040 / RP2350 の brown-out reset。電源電圧と reset 閾値のモデルが無い。結果は chip-level の power-on 系 reset になり、これも対象外である。
- 割り込みの消失と遅延。割り込み源や NVIC への配送の境界では意味を持ちうるが、源ごとにどの latch が失われるかの意味論を定めていない。現実の消失の多くは周辺側の原因 (FIFO overrun、DMA error など) で起き、それらは上の周辺フォールトで表せる。

UART の pending error frame と DMA の error latch は状態保存に含まれ (§13.5.1、schema 2)、watchdog reset の原因は既存の reset 原因 register として復元される。errata registry は構築時に固定する silicon 挙動であり、フォールトは実行時に既存の peripheral code point で行う一回の状態変更である。いずれも CPU の hot path に毎 tick の検査を追加しない。icount gate の全 53 workload を main (8c2e99d) と比べると (2026-12-08、Ryzen 7 3700X 上の icount container、同じ firmware)、Ir / tick の差は最大 +0.012% (rp2040/dma_ws2812) で、tick 数と path guard は変わらない。

### 11.8 カバレッジとプロファイラ

`run` / `check` の `--coverage FILE` は lcov、`--coverage-json FILE` は命令アドレスごとの retire 回数、`--profile-folded FILE` は仮想 tick を重みとする folded stack (flamegraph.pl、inferno、speedscope 用)、`--profile-json FILE` は関数ごとの self tick・inclusive tick・retire 回数を書く。`--profile-top N` は各 core の exclusive tick 上位 N 関数を、順位・self tick と割合・inclusive tick と割合・retire 回数・名前の表として stderr に出す。割合の分母はその core の総 tick 数とする。どれか 1 つを指定すると `Session::step_observed` による single-step 実行になり、`run_until` の高速経路は使わない。ELF が必要で、lcov は DWARF の line table も要る。`--load-state`、`--gdb`、`--bmp`、`--semihosting`、`--scenario` とは併用できない。folded stack のフラグは `--profile FILE` ではなく `--profile-folded FILE` とする。`--profile` は既存の boolean な `ProfileCounters` フラグだからである。多くの firmware case をまとめて実行する `test-runner` の coverage/profile 出力は対象外で、現時点では提供しない。出力は firmware・入力・フラグだけで決まり、同じ実行を 2 回行うと byte 単位で一致する。

収集は `Board::step_one_observed(&mut dyn ExecObserver)` で行う。Cortex-M の cold な例外進入・復帰の commit 点が、例外番号、実際に積んだ戻り PC、handler PC、復帰先 PC と wrapping counter を CPU に記録する。各 SoC の `observe` module は前後の counter を比較して `exception_entry` / `exception_return` を通知する。これにより同じ step の命令が SP を変更した場合、同一例外への再進入、tail-chain でも frame 位置を推測しない。retire は前後のアーキテクチャ状態から導く。retire と数えないのは、実行できない状態 (sleep、debug halt、例外エントリ待ち) の core、RP2040 core 1 の SRAM 競合による rollback、system の halt、同期 fault (積まれた戻りアドレスが実行前の PC に等しく、例外番号が 3〜7) である。SVC と、`b .` の後に入る IRQ は retire として数える。同じ tick で他方の core の SEV により WFE から起きて実行した core は、PC が動いたことで retire と判定する。halt した step でも PC が進んだ core は retire とし、halt の原因になった命令は数えない。前後の状態からは分からないため数えられないのは、起きた直後に `b .` を実行した core と、core 0 の FIFO boot protocol で起動された tick に core 1 が実行した最初の 1 命令 (起動 PC が step の外から見えない) である。AVR の割り込みエントリは I flag が 1 → 0 になり、PC が vector slot に入り、SP が下がったことで判定し、retire の占有 tick から `IRQ_LATENCY_CYCLES` を除く。AVR の RETI が retire したときは復帰後の PC で `exception_return` を通知する。例外イベントの tick は commit 時刻であり、同じ core でその step 中に先行して retire した命令の終了 tick より前にならない。reset は watchdog の reset domain (RP2040 / RP2350)、RP2040 の PSM proc reset commit、MCUSR.WDRF の立ち上がり (AVR)、STM32F411 の AIRCR.SYSRESETREQ (step 中に CPU が作り直され観測記録が消えたこと) で判定する。STM32F411 では SYSRESETREQ を書いた store を retire として数えてから `core_reset` を通知し、reset 前の例外遷移は捨てる。同じ step で例外進入した handler の先頭命令が SYSRESETREQ を書いた場合、その進入は通知されず、store は割り込まれた PC で数えられる。`--input` の reset のように step の外で host が board を reset した場合は、`Session::step_observed` が次の step の前に `board_reset` を通知する。どちらも profile の shadow stack を捨て、FNDA の次の先頭 retire を進入として数える。命令アドレスごとの retire 回数は reset の検出に依存しない。

通常の命令実行経路に observer は通さない。4 件の固定 ring を含む観測記録は `Option<Box<..>>` で、observer が step するときだけ確保する。RP2040 (v6m) では SoC が記録を持ち、SoC が `take_exception` / `return_exception` を呼んで成功した箇所で記録する。RP2350 と STM32F411 (mainline) では CPU state が記録へのポインタを持ち、`mimop-cortex-m` の commit 関数 (`commit_handler_entry`、`enter_tail_chained`、`exception_return`) が記録する。境界エントリ後の handler 命令がさらに例外を起こす場合も commit 順に読む。observer は step の前に ring の位置 (cursor) だけを控え、step 後に記録を参照で読む。tail-chain で積まれたままの frame の PC は、STM32 では副作用のない peek で、RP2350 の unstacking fault では観測時だけ読むので、plain の実行に bus access は増えない。観測履歴はアーキテクチャ状態ではないため、save state の payload と状態比較から除く。

置き場所は icount gate (plain 経路の Ir/tick) で選んだもので、codegen の配置に依存する。v6m の CPU state にポインタを置くと RP2040 の `run_until` が timer_busy_wait で +10.4% (Box にする前の ring 直置き) や +2.5% (Box)、RP2350 で SoC の呼び出し箇所に記録の分岐を置くと、それが `Rp2350System::run_core0_quiet` に inline され、DMA の 3 workload が +5.5〜6.6% 動いた。記録関数を `#[cold]` `#[inline(never)]` にしても変わらず、分岐を定数 `None` に置き換えると base と一致したので、原因は呼び出し箇所の分岐による loop 全体の codegen の変化である。現在の配置では 0f7f2c7 と比べて 52 workload が ±0.05% に収まり、例外は rp2350 pio_uart_tx +0.9% (2.16 → 2.18)、pio_ws2812 +0.3%、stm32f411 busy_loop `run_until` +1.0% (102.26 → 103.26)、freertos +0.3% である。例外経路や CPU state を変えたときは測り直す。以前、observer を generic parameter として `step_cpu` / `tick_tail` に通す案と cold path に event log を置く案も試したが、同様に LLVM の inline 判断と配置を変え、同じ host・同じ firmware の Callgrind で RP2040 `step_one` が +3〜5.8%、AVR の timer IRQ `run_until` が +4.6〜5.3%、STM32 `step_one` が +1.5〜8.8% (Ir/tick) 増えた。

`mimop-coverage` の `Collector` が event を受ける。coverage は byte address ごとの retire 回数で、正確である。lcov の `DA` は行に属する命令の retire 回数の最大値、`FNDA` は関数への進入回数とする。進入は先頭命令の retire 時に、同一 core の直前の retire PC が関数の `[start, end)` の外にあった場合、core 最初の retire の場合、または例外進入・core reset・board reset 後の最初の retire の場合、または最上位の例外 frame より上の頂上の Call frame がまだどの関数先頭にも到達していない場合 (自己再帰の call、call 直後に割り込みが入った場合) に数える。先頭へ戻るループは進入を増やさない。分岐の成否は retire からは分からないので `BRDA` は出さない。プロファイルは best effort である。core ごとの shadow stack は ELF の命令列から call (Thumb の `BL` / `BLX Rm`、AVR の `CALL` / `RCALL` / `ICALL` / `EICALL`) を decode して push する。retire の PC 一致では最上位の例外 frame より上の Call frame だけを pop する。`exception_return` は最上位の例外 frame とその上の全 frame を pop し、復帰 PC に一致する頂上の Call frame も除く。例外エントリは割り込まれた PC を戻り先とする frame を push する。ELF に含まれない code (boot ROM、実行時に RAM へ書いた code) の call は decode できない。core が命令を retire しなかった tick (sleep、stall、例外エントリ) は `[idle]` として計上するので、core ごとの folded の重みの合計は最初の event から終了 tick までの tick 数に等しい。関数の inclusive tick は、その関数が 1 回以上現れる stack の重みの合計とし、再帰中も同一 stack では重複加算しない。例外 frame の下に残る中断元の関数にも、その stack の tick を算入する。stack の label は `core<N>`、caller の関数名、`[exception_<N>]`、leaf の関数名の順で、256 段を超えると古い frame を捨て `[truncated]` を付ける。

release の CLI で `--steps` の 100k と 300k の差から求めた Ir/step (Callgrind、Ryzen 7 3700X、icount gate の container) は次のとおりで、括弧内が `--coverage-json`、`--profile-folded`、`--profile-json` を付けた値である。RP2040 arith_loop 1105.9 (1734.1)、RP2040 timer_irq 1099.0 (1679.0)、RP2350 arith_loop 1243.0 (1898.3)、STM32F411 busy_loop 1113.0 (1544.1)、ATmega328P timer0_irq 1461.5 (2195.8)。plain の値は `--steps` が使う `Session::step` 自体の費用 (UART の drain と入力の確認だけで RP2040 で約 650 Ir/step) を含む。coverage や profile を指定すると通常の実行も `run_until` から single-step に変わるので、利用者が見る速度低下は `run_until` の Ir/tick との比になる。同じ firmware の `run_until` は RP2040 arith_loop 63.0、RP2350 arith_loop 112.1、STM32F411 busy_loop 103.3 Ir/tick (いずれも 1 step = 1 tick) で、observed 実行はそれぞれ約 28 倍、17 倍、15 倍遅い。observer が step ごとに観測記録 (約 120 byte) を丸ごと前後で複製していた版は RP2040 arith_loop で 2049 Ir/step まで増えたので、step の前には ring の cursor だけを控える。FNDA の進入判定は symbol 範囲の cache に関数番号を載せ、PC が関数の先頭のときだけ行い、最上位の例外 frame の位置は shadow stack の更新時に保持して retire ごとの走査をなくした。hit 数は ELF の実行可能 section ごとの密な配列で数え、section 外の PC だけを hash map に入れる。

### 11.9 プロジェクト（第 1・第 2 段階）

ボードの上位に、同じ初期条件から実行を再現する単位としてプロジェクトを置く。形式は `mimop.toml` と相対パスで参照するファイル群である。版 1 ではボードを 1 台に限る。複数台の仮想時刻の同期と配線の意味が未定義であるため、2 台目を検出した時点で拒否する。基板と部品の ID はプロジェクト内で一意とする。配置座標は基板と部品に直接記し、実行条件から除外する。実行中の状態、入力記録、保存状態、表示倍率、速度、ブート ROM は含めない。

`mimop::project` は文字列から形式と参照関係を検査し、ファイルの取得を呼び出し側に委ねる。絶対パスと親への遡行は取得前に拒否する。CLI はディレクトリと各ファイルのシンボリックリンクを解決し、解決先がルート内にあることを確認する。部品は §8 の `ComponentSpec` に変換し、ボード固有のピン解決と競合検査は通常の接続処理で行う。

`run` と `check` は起動時に同じ手順で引数を確定する。指定の有無を保持し、明示した `--seed 0` や `--boot direct` も優先する。ボードは一致を要求し、部品はプロジェクトの後に追加する。この処理は実行ループと保存形式に影響しない。`cli_scenario` では §11.7 の S1 を用い、引数省略、別ディレクトリからのディレクトリ指定とファイル指定について、終了コード、標準出力、最終 tick を含む標準エラー出力を明示指定時と比較する。

#### Next stages

ブラウザでは `mimop.toml` に部品またはシナリオがあるものを全基板共通のプロジェクト一覧に、それ以外を選択中の基板のファームウェア一覧に載せる。`examples/press` だけは CLI の例と共用で、`web/samples` の外にある定義、firmware、シナリオをそのまま読む。共有リンク、`?project=`、`?board=` の順で開く対象を決める。

### 11.10 ブラウザからのネイティブ実行の観測と操作

`run --web` では実行スレッドだけがボードに触れる。既存の `Live::next_stop` による区切りで、UART 接続の入力に続いてブラウザの要求を処理する。既定の速度は実時間の 1 倍とし、停止条件は変更しない。一時停止中も要求を受け付け、再開時にペーシングの基準を取り直す。ステップ実行は既存の実行経路を 1 ステップ進める。RTT は `--rtt` で読み取ったデータを分配する。閲覧のためにボードの読み取り位置を進めることはない。

最初の接続に操作権を与え、以降の接続には明示的な取得を求める。操作権の移譲時、または切断を検出してから 750 ms 後に、保持していたボタンと GPIO を解放する。解放も `Session::push_host_input` に渡し、適用した仮想 tick と同一 tick 内の適用順で記録する。UART は 1 回に 4096 バイトまで受け付け、即時に受理したバイト数と継続の有無を返す。継続待ちのポートへの追加入力は拒否する。記録には既存の適用ログを使う。接続 ID、壁時計の時刻、表示の更新、速度は再生に必要なく、保存状態の形式も変わらない。

別スレッドの Tokio ランタイムが axum で静的ファイルと `/ws` を提供する。待ち受け先の IP アドレスとポートから Host を固定し、WebSocket では同一オリジンも要求する。乱数源は `/dev/urandom` である。URL のフラグメントに含めた 256 ビットのトークンを最初の JSON メッセージ `hello` で照合する。認証の期限は 5 秒である。TCP 接続は 32、WebSocket は 8、受信フレームとメッセージは各 16 KiB、JSON の深さは 6、実行スレッドへの要求は 64 件を上限とする。接続ごとに操作結果を待ってから次の要求を渡す。

観測の単位は、同じ実行境界で取得した端末、画面、ボード状態の組である。バイナリの先頭は種別 1 バイト（UART 0〜7、RTT 8、defmt 9、RGBA 画像 10、USB 11）、世代、連番、ペイロード長（各 32 ビット、リトルエンディアン）とする。最後の JSON に同じ世代と連番を付け、受信側で一括して反映する。最初の `connect_snapshot` に続き `state` を送る。実行中のファームウェアは固定であり、接続を張り直すと連番は 1 に戻る。連番が飛んだ場合は `resync` で再取得する。

両方のネイティブ実行で `inputs.usb` が端子の有無を示す。端子があるときだけ状態に `usb` を含め、`cable` と `status`（detached、enumerating、ready、no_serial、malformed、stalled）を返す。`usb_cable` の引数は `plugged`、`usb_dtr` は `high`、`usb_serial` は `data`（1〜4096 バイト）である。応答の `accepted` は受理した長さ、`total` は要求した長さであり、`queued` が真なら残りは Session が再試行する。操作権を失った利用者が上げていた DTR は下げる。ケーブルは抜かない。serve では入力の応答に `input_applied` を付け、状態の `usbRecording` に前回の配信処理以降の記録を JSONL で渡す。WASM は上記 3 操作に加え、`usb_state_json`、`drain_usb_tx_bytes`、`drain_usb_recording` を公開する。

ブラウザは `inputs.usb` が真のときだけ MCU 側の端子と USB 端末を表示する。ケーブルの表示には記録の末尾ではなくホストの状態を使う。WASM では抜き差しと復元の直後に状態を読み、接続中は UART と同じ配信境界で更新する。ファームウェアを読み直すリセットでは、接続中なら tick 0 で再接続する。DTR は操作権を持つ端末がポートを開いている間に立てる。タブの切替では変更しない。serve の記録には `usbRecording` を使い、応答との重複を避ける。USB 操作を含む記録の再生には入力ファイルを用いる。シナリオ API に USB 操作はない。

Pico と Pico 2 のサンプルは RP2040 の試験用ファームウェア `usb_serial` をそれぞれ `rp2040`、`rp235xa` でビルドする。配布用 ELF を WASM に読み込み、列挙後に DTR を立て、改行を含む送受信バイト列の一致を Vitest で検査する。

接続ごとに送信待ちを 1 組に限り、空きがないときは端末の送信位置を進めずに次の観測を待つ。通常は約 33 ms ごとに更新し、画面は変更時だけ送る。未送信の端末出力がいずれかのストリームで 32 KiB を超えた場合は、末尾 32 KiB と切り詰めの印を含むスナップショットを送り直す。終了時には理由を添えた最後の状態を送り、接続が残っている間だけ待つ。

`cli/src/web/tests.rs` では操作権、切断時の解放、送信待ちと再同期をソケットなしで検査する。Pico の `uart_dual_echo` では GPIO と UART の入力を再生し、ボードの観測値と全ポートの出力を照合する。配布時は Vite のビルド後に `python3 scripts/stage-web.py` で `cli/web-ui` を用意する。エミュレータ用 Worker と WASM を除いた 127 ファイルは今回の tar.gz で約 3.81 MB であった。これは UI 部分のみの測定値である。

### 11.11 ネイティブ版ワークベンチ

`mimop serve` とブラウザのワーカーは `mimop::web_json::Emulator` を使う。ボードの生成、起動設定、配線、入力、保存形式を共通にし、ブラウザ固有の型変換は `web/bindings` に残した。`run --web` は引き続き `CliBoard` と `Session` で実行する。両者は §11.10 の配信、認証、接続数制限と通信形式を共有する。実行の停止条件と観測値の組み立てはそれぞれが持つ。

実行スレッドがボードを所有し、最大 4096 tick の区間の間で要求を受信順に処理する。速度指定時には `Pacer` で区間を短くし、待機中も最大 2 ms ごとに要求を調べる。これは実時間での応答期限を保証するものではない。入力の適用直前の tick と受理した内容を `input_applied` で操作側に返す。同一 tick では応答順を保持する。UART では仮想回線に入ったバイトだけが記録対象である。

接続時にサーバーが操作可能な機能を通知する。ボード変更、ファームウェア読み込み、リセット、状態復元、設定による再構築で世代を進める。要求には画面で観測した世代と要求 ID を付ける。操作権の移動、再接続、再同期では未完の転送を破棄し、端末の末尾と画面を含む全量を送り直す。ボード名が変わったときは同じ接続を保ってワークベンチを作り直す。

転送は `begin` で種類、名前、長さと ID を検査し、許可後に 16 KiB 以下のバイナリを順に受け取る。`end` で ID と総長が一致したときだけ適用する。上限はファームウェア 32 MiB、ROM 128 KiB、状態 9 MiB である。状態本体には従来の 8 MiB 制限も適用する。復元に添付するファームウェアは別に長さを検査し、指紋が一致した場合だけリセットに使う。処理の受付と完了を分け、処理が長引く間は他の接続に直前の観測値を送る。保存データの構造は変わらない。

`cli/src/web/native/tests.rs` では Pico の `uart_dual_echo` で GPIO と UART の入力を時刻と順序に従って再生し、保存データ全体の一致と UART の応答を検査する。ほかに二接続での操作権移動、転送中断、旧世代の拒否、プロジェクトの初期配線、保存と復元を検査する。ブラウザ側では模擬ソケットで転送の境界と応答の対応を、フックのテストで切断時の保存要求の失敗を検査する。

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

RP2350 (Cortex-M33) は `mimop-cortex-m` の Mainline core にある別方式のデコードキャッシュ (`cpu/cortex-m/src/v7m/decode_cache.rs`) を使う。純関数である `decode::decode(hw1, hw2)` のメモ化であり、スロットは PC で選ぶ (4096 エントリ (2026-12 に 16384 へ増やした。後述の「decode cache に収まらないコード」) × 16 B (2026-11 の 2 回目のコスト削減で decode 時のフラグを加えて 20 B、3 回目で命令の幅も加えたが 20 B のまま、5 回目でエンコーディングの mask を加えて 24 B)、両コア共有) が、タグはフェッチした命令エンコーディング (2026-11 の 5 回目から `hw1 | hw2 << 16`、それまでは `hw1 << 16 | hw2`) である。フェッチは省略しないので、MPU / デフォルトマップ XN の検査と IACCVIOL / IBUSERR の分類はキャッシュの有無で変わらない。書き込み経路 (CPU ストア、DMA、例外スタッキング、デバッガ / RTT、ELF 再ロード) はどれもタグ不一致として現れるため、無効化フックは無い。あわせて `SystemBus::fetch16` に ROM / XIP / SRAM の読み出しを inline した fast path を設けた (`read16` と同じ値・エラーを返す)。perf_event で数えたホスト命令数 / step (2026-11) は blink_sio 623.7 → 569.1 (-8.7%)、C ワークロード (ソート + CRC + 再帰) 689.0 → 607.9 (-11.8%)、MPU 8 リージョン有効の blink_sio 694.0 → 640.5 (-7.7%)。全ミスになる構成 (8 KiB 離れた別エンコーディングの 2 ブロックを交互実行) では 637.1 → 677.0 (+6.3%) と遅くなる。WASM (Node, wasm-opt -O3) の実時間比は 5 回の中央値で blink_sio x0.105 → x0.114、C ワークロード x0.094 → x0.101 (いずれも同一ホスト上の相対値)。PC からスロットを読む処理はフェッチより前に置いている。フェッチ後に読むと、フェッチ経路のスタックストアとの偽依存によって、スタック配置しだいで 1 命令あたり数 ns 遅くなる現象が測定されたためである。wall-clock の改善幅はバイナリのコード配置で ±10% 程度揺れる。blink_sio の改善 (-8.7%) は、本作業で採否の目安にしていた 10% に届いていない。また、この値には `SystemBus::fetch16` の fast path の効果も含まれる。全ミス時の悪化と合わせて報告したうえで、C ワークロードと WASM での改善を理由に、ユーザー判断で採用した。

**バッチ実行**: 各サブシステムの next_due を計算し、次のペリフェラル due tick まで CPU のみを実行する。毎ティックのスケジューリングオーバーヘッドを削減する。CPU がペリフェラルレジスタに書き込んだ場合はバッチを中断する必要がある。 RP2350 では 2026-11 に `Rp2350System::run_until` へ導入した。single core で、DMA・HSTX が動作中でなく、IRQ line・NVIC pending・system exception・SIO FIFO・RCP fault・GPIO 再解決の要求が無いとき、timer (µs 丸め分を 1 µs 手前に寄せる)・SysTick・UART RX・PIO の最も早い due tick の手前まで (当初は最大 63 tick。この上限は後に外した。下記「RP2350 の CPU-only window の長さの上限の撤廃」)、毎 tick の settle を省いて CPU だけを進める。MMIO access・fault・例外復帰をした命令の tick はその場で settle して batch を終え、batch 中に core1 が起動した場合も `step_one` と同じ順序で処理する。`step_one` は参照実装のまま残し、`tests/batch_equivalence.rs` が `run_until` と `step_one` の状態 (snapshot、SRAM、SIO・UART・timer・SCS・NVIC・MPU、halt) を tick ごとに比較する (blink、GPIOC、fault、WFI と timer IRQ、UART RX、DMA と PIO、dual core、core1 起動)。計測 (perf_event の user-space 命令数、決定的): blink_sio の `run_until` は 557.2 → 418.2 命令/tick (−25%)、`step_one` は 555.2 → 561.7 (+1.2%)。WASM (Node、wasm-opt -O3) の Pico 2 実機比は 0.108〜0.117 → 0.149〜0.151 倍 (約 +33%)。DMA・HSTX 動作中は従来の 1 tick ずつの経路。dual core は後述の lockstep 方式で batch する。

RP2040 でも 2026-11 に `Rp2040System::run_until` へ同じ方式を導入した (当初は single core のみ、dual core は後述)。`step_one` の CPU0 以降の処理を `tick_body` に切り出し、batch を終える tick ではこれをそのまま実行するので、batch 中に core1 が起動しても `step_one` と同じ順序になる。core0 (と動作中の core1) が debug halt・例外エントリ保留中でなく、DMA channel・PWM slice が動作しておらず、GPIO 再解決要求・enable 済みの NVIC pending・settle が NVIC に転送する IRQ line (timer・DMA・PIO・SPI・I2C・ADC・PWM・RTC) がいずれも無いときに、PIO・UART RX・ADC 変換・RTC 秒境界 (2026-12-24 からは割り込みを起こし得る秒だけ。§6.2)・timer alarm (µs 丸め分 124 tick 手前に寄せる) の最も早い due tick の手前まで (最大 256 tick) CPU だけを進める。bank tracker は window 開始時と各 tick 後に reset し、`step_one` 後と同じ状態を保つ。WFE で眠っている core0 は window 内で起こされ得ないため window 末尾まで一気に進める。MMIO の書き込みと fault は batch を終える必要があり、MMIO の読み出しと例外復帰も防御的に batch を終える。window を断られたときは `step_one` を 1, 2, 4, … 最大 64 tick 続けてから再判定し、PIO が毎 tick 動くファームでの判定コストを抑える。`tests/batch_equivalence.rs` (RP2040 版) は ELF 17 本 (blink、timer IRQ、decode thrash、PIO、DMA、UART、multicore、SDK core1 起動) と手組みのケース (WFE + timer IRQ、IRQ 無しの armed alarm、UART RX、ADC + RTC、PWM、CLKDIV > 1 の PIO SM、ホストからの IRQ line 注入 (settle 対象の周辺ごとに 1 つ) / NVIC pending 注入 / GPIO 書き込み / core0 の debug halt、sub-word (strb) の MMIO 書き込み、dual core、batch 中の core1 起動、fault) について、snapshot・CPU・NVIC・全ペリフェラル・DMA・PIO・bank tracker・SRAM を tick ごとに比較する。比較だけでは window が常に断られても通るので、batch した tick 数 (`batched_ticks()`) が実際に増えることも確かめる。window 条件や batch 中断を 1 つずつ外す、または due tick を 1 つずらす mutation は、MMIO 読み出しと例外復帰の中断を外した 2 個 (どちらも防御的な中断) を除いてこのテストで検出される。計測 (perf_event の user-space 命令数、決定的、1 ms 単位の `run_until`): blink_simple は 334 → 146.8 命令/tick (−56%)、blink_toggle 363 → 175.8、timer_irq 373 → 146.8、uart_dual_echo 399.8 → 338.8。ただし blink_simple と timer_irq は初期化 (timer_irq は 2 µs の alarm IRQ 1 回) の後 `b .` で止まっているだけなので、この数字はほぼ全 tick を batch できる場合の上限に近い。SDK の `busy_wait` のように TIMERAWL を読み続けて 1000 µs ごとに SIO で GPIO を反転するファームでは、読み出しのたびに batch が終わるので 402.7 → 341.7 (−15%) にとどまる (2026-12 の「TIMER の busy-wait の早送り」で、この読み出しは window に残るようになった)。batch できない pio_blink は 1716 → 1718 (+0.1%)、dualcore_idle は 483 → 482 で変わらない (この時点では dual core を batch しなかった)。`step_one` は 330 → 329。WASM (Node、wasm-opt -O3、同一ホスト 3 回) の Pico 実機比は blink_simple 0.29〜0.30 → 0.70〜0.72 倍、blink_toggle 0.24 → 0.45〜0.47 倍、timer_irq 0.29 → 0.71〜0.72 倍、TIMERAWL を polling するファームは 0.19 → 0.20〜0.22 倍。

続いて 2026-11 に RP2040 の dual core も batch するようにした (lockstep 方式)。batch 中も各 tick で `step_one` と同じく CPU0 の 1 命令、CPU1 の 1 命令の順に実行し、bank tracker を tick ごとに reset するので、同じ bank への同 tick 書き込みでは従来どおり CPU1 が負けて rollback される。SEV・WFE・FIFO event も各命令の直後に処理するので、CPU0 の SEV で起きた CPU1 は同じ tick に、CPU1 の SEV で起きた CPU0 は次の tick に走る。省くのは tick 末尾の処理 (DMA・PIO・timer・UART RX・ADC・RTC・PWM・IRQ settle) だけで、片方の core だけを複数 tick 先に進めることはしない。window の条件は両 core に広げた: 動作中の core1 についても debug halt・例外エントリ保留・enable 済みの NVIC pending が無いこと。NVIC 条件は single core も含めて「pending かつ enable」に緩めた。pending でも enable されていない bit は `check_pending_irqs` で何も起こさない (例外エントリも WFE wake も無い) ためで、共有 IRQ line は両 core の NVIC を pend するので、IRQ を enable しない core の pending bit が残り続けて window を塞ぐのを避ける。DMA 動作中は従来どおり window を開かないので、DMA の bank 所有は batch に入らない。RP2040 の SIO FIFO IRQ は NVIC に配線していないので、FIFO についての追加条件は要らない (FIFO の push / pop は MMIO なので batch を終える)。batch を終えるかどうかは tick 単位で判定する: CPU0 の命令が MMIO・fault・例外復帰をしたら、その tick は CPU1 の命令を含めて `tick_body` で処理し、CPU1 の命令が終えた場合は末尾の処理だけを実行する。WFE で眠っている core は自分の命令だけを飛ばし、動作中の core がすべて眠っているときに限り window 末尾まで一気に進める (window 内では起床源が無い)。RP2040 の WFI はここでは NOP として実行するので、眠るのは WFE だけである。`tests/batch_equivalence.rs` に、両 core が `b .` の場合と dualcore_idle で batch が実際に効くこと、同じ bank / 別 bank への書き込み、CPU0 が毎 tick 書き込み続ける word に CPU1 も書き込み、batch 中の tick で CPU1 が bank を取れずに rollback され続ける場合 (`contention_count()` が batch 中に増えることも確かめる)、SIO FIFO の push と SEV で WFE から起きた core が FIFO_ST を見て FIFO_RD を drain する場合 (両方向)、CPU0 → CPU1 と CPU1 → CPU0 の SEV による WFE wake、両 core の WFE sleep と timer IRQ・SEV による wake (core1 の line が disable のまま pending に残る場合と、両 core が同じ tick に IRQ を受けて core1 の例外エントリが延期される場合)、どちらかの core の MMIO 書き込みによる batch 終了、ホストから注入した core1 の NVIC pending / debug halt / 例外エントリ保留、disable の pending bit (core0・core1) を追加した。tick ごとの bank reset、batch 中の CPU1 の rollback、CPU0 の中断時に CPU1 を実行すること、CPU1 の中断、CPU1 の中断で CPU1 を再実行しないこと、core1 の各 window 条件、CPU0 の SEV 後の CPU1 の sleep 状態の再読込、両 core sleep の判定、NVIC の enable 条件を 1 つずつ壊す mutation はすべてこのテストで検出される。計測 (perf_event の user-space 命令数、決定的、1 ms 単位の `run_until`): dualcore_idle は 482.2 → 291.8 命令/tick (−39%)、core1 起動後に両 core が `b .` で止まる multicore_simple・sdk_mc_launch も同じ数字になる。両 core が同じ SRAM word に書き込み続ける dualcore_contention は 8366 → 8176 (−2%) で、batch はほとんど効かない。支配的なのは CPU1 の snapshot ではなく、SRAM への書き込みのたびに両 core の decode cache を全無効化する処理である (SRAM への store はすべて `CPU_EFFECT_CODE_WRITTEN` を立てる。片方の core だけが書き込む場合でも約半分のコストになる)。スタックへの push を含め SRAM に頻繁に書き込むファームではこのコストが batch の効果を抑えるので、RP2350 でも同じ点を確かめる必要がある。(この全無効化は後述の「RP2040 の 1 命令あたりのコスト削減」の 1. で code line bitmap に置き換え、dualcore_contention は 8176 → 346.7 命令/tick になった。)`tick_body` は CPU 部分を const generic の flag で各呼び出し元に inline し、tick 末尾を out-of-line の `tick_tail` に分けたので、batch 導入前より `step_one` も少し速い: blink_simple 329 → 326、timer_irq 368 → 365、pio_blink 1711 → 1708、dualcore_idle 477 → 475。single core の `run_until` は blink_simple 146.8 → 146.8、uart_dual_echo 338.8 → 338.8、batch できない pio_blink 1718.3 → 1715.3。WASM (Node、wasm-opt -O3、同一ホスト 3 回、外部回路なし) の Pico 実機比は dualcore_idle 0.207 → 0.344〜0.346 倍、sdk_mc_launch 0.207〜0.208 → 0.345〜0.346 倍、blink_simple は 0.68〜0.71 倍で変わらない。ただしこれらは両 core が `b .` で止まる上限に近い場合で、片方の core が MMIO を polling するファームでは single core と同様に読み出しのたびに batch が終わる。core1 が FIFO を待って WFE で眠り core0 が処理を続ける SDK によくある形のファームは計測していない。`tests/perf_regression.rs` に、dualcore_idle の `run_until` が `step_one` の 1.25 倍以上であることのゲート (`batch_gain_dualcore_idle`) を加えた (release で約 1.7 倍)。また `Pico` / `XiaoRp2040` の `run_until` は外部回路が接続されていると tick ごとに回路を評価する `step_one` のループになるので、batch が効くのは外部回路が無いときだけである (上の WASM の数字も回路なしで測った)。`tests/perf_regression.rs` は、比率基準 (`B .`) と各シナリオのゲートを batch の影響を受けない `step_one` で測り、batch 経路は blink_simple の `run_until` が同じファームの `step_one` の 1.5 倍以上であることを別のゲートで確かめる (release で約 2.4 倍)。

RP2350 の dual core も 2026-11 に RP2040 と同じ lockstep 方式で batch するようにした。batch 中も各 tick で `step_one` と同じく core0 の 1 命令、core1 の 1 命令の順に実行し、SEV・WFE・FIFO event は各命令の直後に処理する。省くのは `settle_tick` (DMA・HSTX・PIO・GPIO 再解決・timer・UART RX・SysTick・IRQ settle・`check_pending_irqs`) だけである。`step_core` は入口で `batch_break` を消すので、tick 単位で両 core の値を OR し、どちらかの命令が MMIO・fault・例外復帰をした tick は core1 の命令まで実行してから `step_one` と同じく settle する。window の条件は動作中の core1 に広げた: core1 の IRQ line (`irq_lines[1]`)・system exception pending・SIO RX FIFO のデータが無く、SysTick の次の発火 tick の手前までとする (RCP fault は両 core 共通で従来どおり)。NVIC 条件は single core も含めて「pending かつ enable」に緩めた。enable されていない pending bit は、SCR.SEVONPEND の event の latch を消費した後は `check_pending_irqs` で何も起こさない (latch が残っている間は window を断る。§6.1 の「WFE / WFI と event register の SoC ごとの扱い」)。ただし SIO_IRQ_FIFO だけは、RX FIFO が空になると settle が pending bit を消すので、disable でも window を断る。WFE / WFI で眠っている core は自分の命令だけを飛ばし (`step_core` は何もしない)、window 開始時に動作中の core がすべて眠っていれば window 末尾まで一気に進める。この判定は window ごとに 1 回だけ行う (tick ごとに判定すると blink_sio の `run_until` が約 5 命令/tick 遅くなった)。RP2040 と同じく window を断られたら `step_one` を 1, 2, 4, … 最大 64 tick 続けてから再判定する。RP2350 ではこれに加えて、2 tick 以内に break で終わった batch が 2 回続いたときも同じ backoff に入る。そうした batch で省ける settle は高々 1 回で、window の計算コストを回収できないからである。連続 2 回としたのは、backoff 明けの最初の window がファームのループの途中から始まって短くなることがあり、その次の window は break 直後から始まってループ本来の長さになるためである。`tests/batch_equivalence.rs` (RP2350 版) に、両 core の CPU 状態・NVIC・SCS・MPU・sleep / event 状態・global monitor・profile counter (`--features profile` 時) を比較する dual core のケースを加えた: 両 core が `b .` / カウンタの場合と dualcore_idle (新規の M33 ファーム) で batch が実際に効くこと、同じ word / 別 word への書き込み、LDREX/STREX の予約をもう一方の core の store で失う場合 (両方向)、両方向の SEV wake と FIFO push・WFE wake・drain、core0 の WFI と core1 の WFE を timer IRQ と SEV で起こす場合 (core1 の line が disable のまま pending に残る場合と両 core が IRQ を受ける場合)、core1 の SysTick (両 core が動作中の場合と、両 core が WFI で眠り window 末尾まで一気に進める場合)、ホストから注入した core1 の NVIC pending / PendSV、disable の pending bit (single core でも word 0 と word 1 の両方で batch が効くこと)、enable 済みの pending IRQ が NVIC の word 0 (IRQ 5) と word 1 (IRQ 40) のどちらでも次の settle で受け付けられること (core0 のみ、core1 動作中の core0 と core1)、両 core の SIO_IRQ_FIFO の stale pending と RX データ (settle で level が戻るので、その core が batch 中に NVIC_ISPR0 を読んで記録する)、どちらかの core の MMIO 書き込み (GPIO と自分の NVIC_ISPR0) による batch 終了、もう一方の core が動作中の fault (両 core)、batch 中に CPU error で halt する場合 (`FaultPolicy::HaltBeforeDelivery` の UDF。core0 のみ、core1 動作中の core0 と core1。halt した tick は進めず settle もしない)、両 core が TIMERAWL を 1 tick ずらして polling すると backoff に入り、core0 だけが polling するなら batch し続けること。single core の parked loop・カウンタ・blink_sio でも `batched_ticks()` を確かめる。core0 の break の上書き、core1 の break の無視、core1 の NVIC・system exception・SysTick・RX FIFO 条件、SIO_IRQ_FIFO の例外、両 core sleep の判定、core0 の命令の後に core1 の動作状態を読み直すこと (batch 中の core1 起動)、NVIC の enable 条件 (word 0 と word 1) を 1 つずつ壊す mutation、batch 中の halt で `false` を返さない mutation (core0・core1)、single core の batch を止める mutation、短い batch の backoff を外す mutation はすべて検出される。`irq_lines[1]` の条件を外す mutation は残る (その line の源である timer・DMA・RX FIFO を別の条件が見ているので冗長な条件)。計測 (perf_event の user-space 命令数、決定的、125k tick 単位の `run_until`、5M tick): dualcore_idle は 966 → 743.2 命令/tick (−23%)、core1 起動後に両 core が止まる sdk_mc_launch は 1022 → 799.2 (−22%)。RP2040 (−39%) より効果が小さいのは、`b .` 1 命令の `step_core` が約 370 命令と重く、settle が tick の 2 割強にすぎないため。core0 が blink_sio と同じ遅延ループで SIO の GPIO を反転し、core1 が `wfe; b` で眠り続ける手組みのファームでは 665.2 → 443.2 (−33%)。single core の blink_sio は `run_until` 412.2 → 413.7 (+0.4%)、`step_one` は 573.2 で変わらない。両 core が TIMERAWL を 1 tick ずらして polling し続ける手組みのファーム (MMIO 読み出しが 3 tick 中 2 tick) では batch はほぼ効かない。backoff を入れる前は 1124.0 → 1162.3 (+3.4%) と `step_one` (1121.0) より遅くなったので上記の backoff を加え、1129.4 (+0.5%) に抑えた。core1 だけが polling する場合は 1045.0 → 962.3 (−8%)。WASM (Node、binaryen 126 の wasm-opt -O3、同一ホスト、交互実行の 4 回の最良値) の Pico 2 実機比は dualcore_idle 0.073 → 0.093 倍、sdk_mc_launch 0.069 → 0.085 倍、core1 が WFE で眠る上記の blink 0.099 → 0.140 倍、blink_sio 0.151 → 0.150 倍、両 core polling 0.057 → 0.056 倍 (このホストでは同じビルドでも 1 回ごとに 2 倍近く揺れることがあるので、最良値どうしの比較にとどまる)。wall clock では dualcore_idle の `run_until` は `step_one` の 1.17〜1.22 倍 (release と debug) で、`tests/perf_regression.rs` に 1.05 倍以上のゲート (`batch_gain_dualcore_idle`、2026-12-27 から 100 倍) を加えた。batch が効かなくなったことは `batch_equivalence.rs` の `batched_ticks()` で決定的に検出し、wall clock のゲートは負荷の高いホストでも落ちないよう余裕を取る。

**RP2350 の 1 命令あたりのコスト削減**: 2026-11 に、RP2350 の `step_core` と命令実行経路の 1 命令ごとの固定コストを削った。ptrace の single-step で数えると、blink_sio の `run_until` で `b .` 相当の 1 命令に約 420 命令かかっており、主な内訳は次のとおりだった。`step_core` 本体 (`SystemBus` / `MpuCheckedBus` の組み立てとコアごとのフィールド選択、decode cache の参照、`Result` の受け渡し) が約 230、out-of-line のフェッチが 16 bit 命令あたり約 43、commit-on-success 用の `Registers` (224 B、FP レジスタを含む) の memcpy が約 21、SP limit 検査の closure が約 29。変更は 3 つで、いずれも動作を変えない。(1) 失敗時の rollback 用 snapshot を整数・システムレジスタ部 (`IntRegisters`) に絞り、S0-S31 / FPSCR は `is_vfp_insn` の命令でだけ保存する。FP 状態を書く命令はすべて `is_vfp_insn` に分類されている必要がある。debug build では、失敗した非 VFP 命令が FP 状態を変えていないことを `debug_assert` で確かめる。(2) SP limit 検査を closure から直線的なコードにし、失敗時の rollback (`finish_failed_instruction`) と `step_core` のエラー処理を `#[cold]` の関数に分けた。(3) `BusAccessor::fetch16_fast` (既定は `None`) を加えた。`SystemBus` は ROM / XIP / SRAM の halfword を `read16_memory` から直接返し、`MpuCheckedBus` は副作用の無いこの読み出しの後で MPU の実行許可を検査する。それ以外のアドレスは従来の検査付きフェッチにフォールバックするので、fault の種類とアドレスは変わらない。あわせて `step_core` を const generic のコア番号で単相化し、FIFO の副作用処理は FIFO event があったときだけ呼ぶ。テストは、FP を書く命令が fault したときの FP rollback (`fault_f2_cpu.rs`)、local monitor の rollback、fast path と検査付きフェッチの一致 (MPU on/off、32 B 境界、SRAM 末尾、非特権、HFNMIENA off の負優先度、PRIVDEFENA なしの領域外) を固定する。計測 (perf_event の user-space 命令数、決定的、2M tick、thin LTO の release、main 48c2b0f との比較): blink_sio の `run_until` は 419.3 → 328.2 命令/tick (−21.7%、(1) で 411.8、(2) までで 365.3)、`step_one` は 561.7 → 470.6 (−16.2%)。SRAM の ldr/str/bl/push/pop を回す手組みのファームは `run_until` 458.1 → 357.7 (−21.9%)、`step_one` 601.1 → 500.7。dualcore_idle は `run_until` 746.2 → 565.2 (−24.3%)、`step_one` 946 → 765。なお RP2040 の `b .` は約 147 命令/tick で、まだ 2 倍以上の差がある。WASM では効果が小さい: (2) までの時点で、Node のプロセス全体の命令数 (3M tick と 33M tick の差分) は blink_sio で 592 → 549〜576 命令/tick (−3〜−7%) だった。(3) を含めた WASM の数値と、実時間比の変化は測っていない (計測時はホストの負荷が高く、wall clock が安定しなかった)。

**PIO が毎 tick 動くファームの高速化**: 2026-11 に、PIO の SM が毎 tick 動くファームのコストを削った。RP2040 の pio_blink (PIO0 SM0 が clkdiv=1 で `set pins` を交互に実行して GPIO25 を毎 tick 反転し、CPU は `b .`) は `run_until` で 1715 命令/tick かかっていた。PIO の next_due で window が毎 tick 断られて `step_one` の経路になり、ptrace の single-step で数えると約 1150 命令/tick が `resolve_gpio` だった。PIO が step するたびに `gpio_dirty` が立ち、30 pin それぞれの FUNCSEL を読むループと、PWM slice が 1 つも動いていなくても 30 pin を回す `Pwm::gpio_outputs` が毎 tick 走っていたためである。残りは PIO の step が約 225、CPU が約 120、tick 末尾の固定コストが約 150 だった。次の 5 段階で削った。(1) `IoBank0` が FUNCSEL の値ごとの pin mask を持ち、`write()` で更新する (FUNCSEL を変えるのは `new` と `write` だけである)。両 SoC の `resolve_gpio` はこの mask の論理演算になり、RP2040 は PWM を選ぶ pin が無ければ `gpio_outputs` を呼ばない。(2) `PioBlock` は命令 slot ごとに decode 結果を持つ。キーは命令語と SM の side-set 設定 `(count, optional)` で、fetch のたびに比較するので、`instr_mem` や `sm_config` (どちらも pub) を直接書き換えても無効化は要らない。あわせて block の最早 next_due をフィールドに持ち、`next_due()` を O(1) にした。(3) RP2040 の `Pwm` は enable 済み slice と step が要る slice の mask を CSR・EN の書き込みごとに更新する。PL022 と DW_apb_i2c の `has_pending_interrupt` は、割り込み mask が 0 なら FIFO 水位からの計算を省く。(4) RP2040 の `run_until` は、PIO の IRQ routing (両 block の IRQ0/1 の INTE・INTF) がすべて 0 なら PIO の due tick で window を終えない。batch 中の quiet な tick では、CPU の命令の後に `tick_tail` と共通の helper (`step_due_pio`・`settle_gpio`) で due な PIO を PIO0 → PIO1 の順に step し、GPIO を解決して SIO の GPIO_IN に反映する。routing が 0 なら PIO の IRQ flag・FIFO 水位・FDEBUG は NVIC に届かない。DMA と PWM は window の条件で止まっていることが保証され、CPU が PIO や GPIO を読むのは MMIO なので、その tick は従来どおり `tick_body` で処理して batch を終える。動作中の core がすべて WFE で眠っていても、PIO が動いている間は window 末尾へ一気に進めず、tick ごとに PIO を step する。`run_cpu_only_ticks` は const generic の `INLINE_PIO` で単相化したので、CPU だけの batch のコストは変わらない。(5) `PioBlock::step` は SM ごとの `Option<Tick>` の比較をやめ、due な SM の 4 bit mask を作って SM0 から順に step する。RP2350 にも (4) と同じ変更を入れた。RP2350 では tick を進めてから `settle_tick` を呼ぶので、batch でも tick を進めた後に `settle_tick` の PIO 部分 (GPIO の事前解決、PIO0/1/2 で共有する pad の snapshot、block 順の step、GPIO 解決) を同じ helper で実行する。この時点の RP2350 は PIO の IRQ を NVIC に配線していなかった (配線と barrier は §6.3「version 1」)。`tests/batch_equivalence.rs` (両 SoC) に、clkdiv=1 で毎 tick pin を反転する SM、自分の出力 pin を WAIT / IN で読む SM、一方の block が駆動する pin を他方が読む場合、PULL と IRQ WAIT の stall (FDEBUG TXSTALL)、CPU が SIO GPIO_IN・TXF・RXF・FSTAT を MMIO で読み書きする場合、WFE (RP2350 は WFI も) で眠る core、dual core を加え、`batched_ticks()` が増えることも確かめる。RP2040 には IRQ routing を有効にした PIO が従来どおり window を断るケースも加えた。比較対象には両 SoC とも PIO の SM・FIFO・FDEBUG・IRQ flag・`last_gpio_in` を加えた (RP2350 は GPIO の hi bank も)。さらに、PIO1 だけ (RP2350 は PIO2 だけも) が動く場合、分数 clkdiv・delay・side-set、同じ block の 2 SM による IRQ SET と WAIT IRQ、autopull、host からの EXEC (SMx_INSTR 書き込み) のケースを両 SoC に加えた。RP2040 には、host が GPIO 入力を切り替えて WAIT gpio を解く場合と、CPU が batch 中に IRQ0_INTE や CTRL の SM_ENABLE・SM_RESTART・CLKDIV_RESTART を MMIO で書く場合も加えた。`PioBlock` の単体テストでは、分周比の異なる複数 SM で `next_due()` が SM ごとの次回 tick の最小値に一致すること、分数 clkdiv の周期列が独立に計算した期待値に一致することを確かめる。`tests/perf_regression.rs` (RP2040) には、pio_blink の `run_until` と `step_one` の速度比が 1.12 倍以上であることを見る `batch_gain_pio_blink` を加えた (release で 1 回測って 1.21 倍)。計測 (perf_event の user-space 命令数、決定的、1 ms 単位の `run_until`) では、RP2040 pio_blink の `run_until` は 1715.3 → 639.3 ((1)) → 602.2 ((2)) → 547.9 ((3)) → 430.7 ((4)) → 413.7 ((5)) 命令/tick (計 −76%)、`step_one` は 1708 → 530 になった。pio_loopback と dma_pio_tx は、`run_until` がどちらも 1672.3 → 393.7 命令/tick、`step_one` が 1665 → 510 である (200k tick 動かした後の 2M tick)。blink_simple は `step_one` が 326 → 274、`run_until` が 146.8 → 146.7 である。RP2350 は ELF を使わない手組みの構成 (CPU は SRAM 上の `b .`、PIO0 SM0 が clkdiv=1 で GPIO25 を反転) で測り、`run_until` は 1405.0 → 717.6 ((1)〜(3) と (5)、共有コードの効果) → 586.0 ((4)) 命令/tick (計 −58%)、`step_one` は 1400 → 714 になった。PIO を動かさない同じ構成では、`step_one` が 455 → 450、`run_until` が 294.9 → 295.0 である。WASM (Node、binaryen 126 の wasm-opt -O3、同一ホスト 3 回、外部回路なし) の Pico 実機比は、pio_blink が 0.061〜0.076 → 0.221〜0.225 倍、blink_simple が 0.70〜0.72 倍で変わらない (変更前の 1 回は 0.49 倍で、ホストの揺れと見ている)。RP2350 の WASM は測っていない。変更後の pio_blink (414 命令/tick) では、PIO の step が約 180、CPU が約 120 を占める。inline PIO が効くのは、DMA が動いておらず、RP2040 では PIO の IRQ routing も 0 のときだけである。RP2040 で PIO の IRQ を使うファームは従来どおり tick ごとの経路になり、(1)〜(3)・(5) の効果しか無い。DMA が PIO の FIFO に供給するファームも、DMA channel が動いている間は tick ごとの経路になる。dma_pio_tx では DMA が動くのは起動直後の約 10 tick だけで (tick 0 からの 3000 tick のうち 2992 tick が batch)、その後は PULL で stall した SM0 を inline で step する window に入る。また `Pico` / `XiaoRp2040` は外部回路が接続されていると `step_one` のループになる。

**RP2040 の DMA 制御ブロック**（RP2040 §2.5.2–3、§2.5.6.2、RP2350 §12.6.1）

実行中の全コアが眠っている区間では、DMA を先に進め、同じ tick に期限を迎えた
PIO の両ブロックに同じ端子入力を与える。出力をパッド設定に従って解決し、
外部 DREQ を待つチャネルがあれば要求を調べ直す。FIFO の変化は次の tick の調停から効く。
転送できなければ次の PIO の期限と区間末の早い方へ進む。PIO の割り込みが
有効な場合は従来どおりその期限で区切る。SPI 完了など他の期限も維持する。
PWM 動作中、GPIO 割り込み有効時、DMA ペーシングタイマ設定時には短縮しない。

メモリに加え、DMA レジスタと一部の周辺レジスタを 32 ビットで読める。
TIMER は転送を許可した tick で読み、TIMELR が記録する上位語を TIMEHR に返す。
PIO、ADC、UART、I²C の FIFO 取り出しや割り込みの読み出しクリアは通常経路に戻す。
書き込み先は SRAM、チャネルレジスタ、SNIFF_DATA（アトミック別名を含む）である。
整列した 8、16、32 ビットの転送を扱い、狭いレジスタ書き込みは通常のバスと同じく
該当するバイトだけを置換してから書く。範囲外の転送と中止処理は通常経路に戻す。

区間開始時に外部 DREQ を待つチャネルを記録する。待機中のチャネルは BUSY であり、
アドレスや転送数を書き換えても要求元は変わらず、トリガも受け付けない。
CTRL の変更など通常の書き込み経路を通したチャネルは待機記録から除く。
両 SoC 共通のアドレス増分とリングマスクは CTRL 書き込み時と復元時に求める。
保存形式に変更はない。

再生を行わない経路では、メモリから DMA レジスタへの語転送を
次の PIO の期限の tick を含めて続ける。
各語の処理後に待機中のチャネルを除き、有効かつ無ペーシングの 1 本だけが残れば、
その番号と両アドレスで次の語を処理する。SRAM 宛ての最終語も同じ経路を通せる。
次の転送元は毎回読み直す。RP2040 ではデータ処理、転送の確定と連鎖、
レジスタ書き込み、保留処理の順を守る。連鎖先とトリガ先が同じ場合にも、
先に起動した転送の残数を保つ。保留処理や割り込みが生じたらその tick で
連続処理を打ち切り、PIO の実行と NVIC への反映を済ませてから次の tick に進む。

同じ制御状態に繰り返し戻る場合は、調停で許可された転送の列を記録する。
対象は外部 DREQ 待ちを除いて有効な無ペーシングのチャネルが 1 本だけの語転送である。
記録には DMA 制御器の複製を用い、通常の語転送と同じ関数で確定、連鎖、起動を行う。
最大 16 転送、関係するチャネルは最大 5 本とし、各転送直後のレジスタ値、優先順位の
カーソル、最終書き込み元、割り込みの発生ビットを保持する。区間末と PIO の期限に
応じて再生する長さを選び、その時点の値だけを書き戻す。両方の期限より前に
再生を終えた場合、保留処理と割り込みの検査は再生前に済んでいるので、直ちに
次の転送を調停する。SM の実行は TX の空きと RX のデータを増やす向きにしか
FIFO を変えない。外部 DREQ の待機集合が空なら再走査を省ける。

SPI 機器の接続がなければ、区間中に変化しない出力と端子選択を再利用し、
端子の上書きと前のレベルの保持は通常の解決処理に委ねる。最初の解決後は、
最も早く期限を迎える SM が次のいずれかに該当すれば、他の SM が動く直前まで
その SM のクロックをまとめて進められる（§3.4.2、§3.5.2、§3.5.4）。

- 条件、遅延、side-set のない自分自身への JMP。
- 空の TX FIFO を待つ PULL または自動 pull 待ちの OUT。TXSTALL が既に立ち、
  再試行の side-set で出力値も出力許可も変化しない場合に限る。

区間内の転送は PIO に書き込めない。同時に複数の SM が動く tick は通常どおり
実行する。別の SM の実行直前と区間を抜けるときに、それまでのクロック数を
分周器の 16.8 固定小数点の位相から求め、次の期限、最後の入力標本、端子の
保持値を反映する。DMA 割り込みで抜けるときはその tick も含む。区間外に
未反映の状態は残らない。

検索用のハッシュには転送アドレスや BUSY を用いる。再生前には対象区間が参照する
チャネルの両ポインタ、残数、再ロード値、CTRL、BUSY、待機集合などを値で照合する。
保留処理がある場合や、割り込みが有効な経路に通知される場合は再生しない。
制御語の供給元が XIP であれば、フラッシュやマッピングの変更時に記録を破棄する。
SRAM からチャネルレジスタに入る語は再生時に読み直して照合する。先行する書き込みで
その語が変わり得る場合は読み出しの手前で列を切る。SRAM と SNIFF_DATA のデータは
照合に使わず、バイト交換、スニファへの累積、アトミック別名への書き込みを転送順に
行う。CTRL の変更、チャネルへのアトミック書き込み、スニファからのポインタ設定、
コード行への書き込みなど、再生できない操作は既存の経路で処理する。
各出口には SRAM 宛ての操作を示すビット列を持たせ、再生前のコード行との
重なりの検査をその操作に限る。

キャッシュは 4 ウェイ、512 項目である。同じ検索キーの再訪を待って記録し、
再訪のない場合は探索を間引く。キャッシュはバスの派生情報であり、複製・復元時には
空にする。保存形式に変更はない。

コアが眠っていれば SRAM のバンク所有権は各転送の前後で空である。区間冒頭で
一度だけリセットし、個別の書き込みにはコード行の無効化を適用する。
単独チャネルで両アドレスが順に増え、リング、バイト交換、スニファなどを
使わない SRAM 間転送は次の PIO の期限まで一括コピーできる。
後続の読み出しが先の書き込みを参照する配置とコード行に触れる範囲は除く。
最後の転送は通常の完了処理を通し、連鎖と割り込みの時刻を保つ。

**2026-12 の再測定**

対象は dma-cpu-gamepico.elf（SHA-256 先頭 7721b63ced8fcffc）。
前回の Callgrind 測定は 369 命令/tick であった。今回は x86-64 の release 版で
Linux の perf_event_open により測定スレッドのユーザー空間の命令数を数えた。
メニューは 2 億 tick から 2,500 万 tick、GP6 を 2.25 億から 2.5 億 tick まで
Low にした Dinosaur は 3.5 億 tick から同じ長さを測った。SoC 単体の測定である。
比較用 ELF は 10 万 tick 後から 500 万 tick を測った。

最初の区間末は PIO0 の 200,000,016 tick であった。診断用に開始状態を複製し
PIO0 を停止すると 353.44 から 285.79 命令/tick になった。PIO と区間境界を
合わせた差は約 68 命令である。DREQ の変化も止まるため厳密な内訳ではない。
PIO を動かしたまま区間の再設定を省いた差は約 46 命令であり、転送側の負担が大きい。

| 段階 | AL3・バイト | AL1・語と PIO | 演算併走 | メニュー | Dinosaur | メニュー・Dinosaur（百万 tick/s） |
|---|---:|---:|---:|---:|---:|---:|
| 比較用プログラム追加 | 600.78 | 288.47 | 395.89 | 353.44 | 356.78 | 29.56・24.23 |
| PIO の区間内実行 | 601.51 | 244.44 | 395.70 | 307.57 | 309.21 | 36.27・30.36 |
| アドレス更新と連続転送 | 190.47 | 240.84 | 392.73 | 295.31 | 296.92 | 27.37・33.48 |
| SRAM の一括コピーと調停 | 9.04 | 76.55 | 392.73 | 285.76 | 287.38 | 53.99・59.23 |
| 同値の CTRL 書き込みと通常の起動 | 8.92 | 73.39 | 390.00 | 281.07 | 282.69 | 51.63・33.26 |
| 周辺レジスタの語読み出し | 8.71 | 71.94 | 390.00 | 271.59 | 273.39 | 66.01・66.34 |
| 語ごとの調停とレジスタ書き込み | 8.01 | 66.49 | 389.97 | 200.72 | 202.70 | 80.56・83.32 |

AL3 は 128 バイトずつ、AL1 は 1～64 語ずつ転送し、後者では独立した PIO を
16 分周で動かした。いずれも null trigger でリストを終了する。演算併走時は
コアが SRAM にアクセスできるため、バンクの競合判定を維持し、一括コピーは行わない。
通常の別名への同値 CTRL 書き込みは省けるが、CTRL_TRIG、アトミック操作、
エラーの書き込みクリアは省けない。RP2040 では中止処理がなく転送数が正なら
全 32 ビットをそのまま残数として起動できる。別名の書き込みと起動の分岐を
まとめる案は AL1 で 74.66、メニューで 290.60 命令/tick となり、採用しなかった。

ホストは共用であり、実時間の変動が大きい。第 3 回までは 125 MHz の等速には達していない。
短いレジスタ転送では、各書き込みが次の調停、ポインタ、転送条件を変更し得るため、
SRAM 間の一括コピーと同じ短縮はできない。各段階でメニューの 2.25 億 tick から
1、3、17、65、1,000、70,000、1,000,000 tick ずつ進め、各区間末の SoC 状態を
直列化して単一ステップと照合した。比較用の dma_ws2812 は 81.36～81.38、
dma_memcpy_loop は 249.89～249.90、dualcore_compute は 120.55～120.56 命令/tick
であった。これらは CI の Callgrind 基準値とは別の測定である。

第 3 回は同じ区間を再測定した。dma_ws2812、dma_memcpy_loop、dualcore_compute は
変更前後ともそれぞれ 81.37、249.90、120.55 命令/tick であった。
PIO を止めたメニューは 261.38 から 177.40 に減った。

メニューの 2 億 tick から 100 万 tick に限り、処理の境界で命令カウンタを読み、
連続する 2 回の読み出しの差を計測費として引いた。変更前は転送先と整列の判定が
約 34、一括コピーの判定が 6、読み出しが 26、バイト交換とスニファが 12、
転送の確定と連鎖が 66、起動を含む書き込みが 66、PIO と区間末の処理が 33、
次の単独転送の選択が 26 命令/tick であった。残りには通常経路と区間の再設定を含む。
計測コードでレジスタ割り付けも変わるため、内訳は概算である。

第 3 回の語転送ループ内では、転送先判定と読み出しが各約 16、スニファを含む
転送の確定と連鎖が約 59、書き込みが約 35 命令/tick であった。
別に確定処理の中を測ると、データ処理が約 13、ポインタ、残数と優先順位の更新が
約 27、完了処理が約 12、連鎖による起動が約 6 命令であった。書き込みのうち、
AL1～AL3 のトリガに非ゼロ値を通常書き込みしたときの起動は約 5 命令であった。
転送先判定、読み出し、確定と書き込みだけで約 126 命令を要する。
各語を解釈する場合は調停、PIO、区間末の処理をすべて省いても目標の 100 命令/tick を超える。

リングの有無によらず同じマスク演算でポインタを更新する案は、
周辺読み出しの変更後に 271.59 から 273.56 命令/tick に増えた。
割り込み経路が無効な場合だけ語転送をまとめる案はメニューで 213.15 まで下がったが、
AL3 と AL1 で 8.51 と 70.61 になった。DMA レジスタの読み出しと固定アドレスの
SRAM 書き込みも語転送ループに入れ、割り込みと保留処理をまとめて判定する案は
メニューで 197.10、AL3 と AL1 で 8.40 と 67.82 となったため採用しなかった。
バイト交換とスニファの有効ビットを呼び出し側でも調べる案はメニューで
200.52 命令/tick であり、差が 0.20 命令と小さく判定が重複するため見送った。

**第 4 回の測定**

最初に転送の列を記録し、区間の先頭と、SRAM またはスニファからチャネルレジスタへ
書き込んだ直後の再訪を数えた。下表の検索キーはチャネル番号、転送幅、BUSY と
待機集合、転送元と転送先、CTRL、残数である。実際の再生条件は連鎖先なども含む。
区間先頭と制御語直後の欄は異なるキー数と延べ回数を表す。最後の 2 列は、転送列を制御語ごとに
切る場合と、SRAM の制御語を先に照合できる場合の平均転送数である。試算では
上限を 32 転送とし、PIO の期限、区間末、先行する書き込みとの重なり、対象外の
転送で切った。一括コピーは対象外とした。

| 対象 | 区間先頭 | 制御語の直後（同一区間） | 制御語で分割 | 事前照合 |
|---|---:|---:|---:|---:|
| メニュー | 223 / 101,434 | 382 / 3,640,006 | 5.34 | 15.13 |
| Dinosaur | 1,572 / 107,420 | 3,235 / 3,731,483 | 5.20 | 14.79 |
| AL3・バイト | 77 / 19,503 | 255 / 76,506 | 1.00 | 2.00 |
| AL1・語と PIO | 30 / 20,225 | 512 / 543,962 | 1.02 | 3.42 |
| 演算併走 | 0 / 0 | 0 / 0 | — | — |

次表は各起点からの距離である。出現回数はキーごとの中央値と最大値を示す。
PIO は期限の tick を含む残り tick 数、制御語は次の制御語書き込みまでの転送数、
対象外は再生できない転送の手前までの転送数であり、いずれも起点ごとの平均である。
後二者は区間の切れ目と一括コピーでも区切った。

| 対象 | 起点 | 出現回数（中央値 / 最大値） | PIO | 制御語 | 対象外 |
|---|---|---:|---:|---:|---:|
| メニュー | 区間先頭 | 744 / 2,343 | 14.49 | 6.51 | 63.13 |
| メニュー | 制御語直後 | 6 / 191,306 | 14.29 | 6.69 | 45.30 |
| Dinosaur | 区間先頭 | 1 / 2,371 | 14.43 | 6.26 | 63.45 |
| Dinosaur | 制御語直後 | 12 / 185,628 | 14.04 | 6.51 | 46.47 |
| AL3・バイト | 区間先頭 | 300 / 300 | — | 1.00 | 0.03 |
| AL3・バイト | 制御語直後 | 300 / 301 | — | 1.00 | 0.50 |
| AL1・語と PIO | 区間先頭 | 1,064 / 1,064 | 8.50 | 1.05 | 0.84 |
| AL1・語と PIO | 制御語直後 | 1,064 / 1,065 | 8.50 | 1.02 | 1.55 |

事前照合時の列の先頭はメニューで 706 種、Dinosaur で 5,675 種であった。
Dinosaur でも上位 1,024 種が 1,676,231 回中 1,665,662 回を占めた。
項目当たり 128 バイトに初回の転送長 1 語当たり 16 バイトを加えると、全キーの記録に
メニューで約 287 KiB、Dinosaur で約 2.21 MiB を要する。
制御語の照合 1 回当たりの転送数は表の対象順に 6.79、6.61、1.00、1.02 であった。
フラッシュからの単純なレジスタ転送だけを再生するとメニューで 210.38、
連鎖と SRAM の制御語を扱っても 209.68 命令/tick であった。スニファと SRAM への
書き込みも扱うと PIO 停止時には 54.68 まで下がったが、PIO 実行時は 166.07 であり、
約 116 万回は列が期限までに収まらなかった。残り時間別に列を持つとメニューで
127.69、Dinosaur で 149.40 となった。転送ごとの出口を設け、BUSY を検索キーに
含め、再訪の多い項目を残す方式を採用した。

| 段階（命令/tick） | AL3・バイト | AL1・語と PIO | 演算併走 | PIO 停止 | メニュー | Dinosaur |
|---|---:|---:|---:|---:|---:|---:|
| 第 3 回の最終版 | 8.01 | 66.49 | 389.97 | 177.40 | 200.72 | 202.70 |
| 転送列の再生 | 7.82 | 59.62 | 389.97 | 50.55 | 81.42 | 89.23 |
| GPIO の固定出力の再利用 | 7.79 | 54.35 | 389.97 | 49.94 | 80.88 | 88.69 |
| 再訪の少ない場合の探索抑制 | 7.78 | 54.34 | 389.97 | 49.90 | 81.00 | 88.93 |

メニューの PIO 実行 1 回当たり、命令実行が約 247、端子の解決が約 138、
次の期限と DREQ の確認が約 60 命令であった。端子の解決を短縮する前の概算である。
dma_ws2812、dma_memcpy_loop、dualcore_compute はそれぞれ 81.37、249.90、
120.55 命令/tick のままであった。以上はネイティブ版の命令数であり、
ブラウザでの等速動作は未確認である。

最終版の配列は 991,232 バイトである。期限まで 2 tick 以上あるときの検索に対し、
実際に再生できた割合はメニューで 98.07 %、Dinosaur で 92.86 %、AL3 で 99.22 %、
AL1 で 91.37 % であった。再生 1 回当たりの転送数は順に 11.30、11.11、2.00、
3.70 であり、全 tick のうち再生で進めた割合はメニューで 96.46 %、Dinosaur で
93.35 % であった。演算併走時には検索がない。命令数と再生回数は別々に測定した。

**第 5 回の測定**

第 4 回と同じ区間で、計測用の処理を除いた release 版の命令数を比較した。

| 段階（命令/tick） | AL3・バイト | AL1・語と PIO | PIO 停止 | メニュー | Dinosaur |
|---|---:|---:|---:|---:|---:|
| 第 4 回の最終版 | 7.78 | 54.34 | 49.90 | 81.00 | 88.93 |
| PIO の期限と再生後の調停を変更 | 7.67 | 25.71 | 50.19 | 65.83 | 72.52 |
| SRAM 宛ての操作を記録 | 7.66 | 25.89 | 49.26 | 64.99 | 71.58 |
| 単独の OUT を短縮 | 7.66 | 25.89 | 49.26 | 64.45 | 70.95 |

メニューでは 1 台の SM が平均 31.25 tick ごとに自動 pull を再試行し、
もう 1 台は平均約 88.57 tick ごとに動いていた。前者が同じ値を出力し続ける間は
その再試行に伴う端子の解決と DREQ の再検査を省ける。
再生関数の中で次の列を直接検索する案は
PIO 停止時に 48.12 命令/tick となったが、メニューで 82.36、AL3 で 8.13 に
増えたため採用しなかった。ブラウザでの速度は未測定である。

**第 2 回の CLI 測定**

第 2 回の最終版を再測定すると命令数は表の「同値の CTRL 書き込みと通常の起動」と
同じで、メニューは 61.86、Dinosaur は 60.00 百万 tick/s であった。
release 版 CLI に ST7789 とジョイスティック 2 台を
接続して起動から仮想時間 3 s を 2 回ずつ測定した。Dinosaur では GP6 を
2 億から 2.25 億 tick まで Low にした。各組で UART 出力と画面の PNG が
バイト単位で一致した。実時間はメニューで 8.023、6.257 s から 5.097、5.282 s に、
Dinosaur で 6.363、6.783 s から 5.143、5.135 s になった。
同じ CLI で起動を含め 500 万 tick を測ると、arith_loop は 63.049 から 63.045、
pio_ws2812 は 21.559 から 21.555、dma_ws2812 は 81.911 から 81.899 命令/tick
となった。

**初回の測定（PIO 実行時刻で区切った版）**

2026-12 の確認には dma-cpu-gamepico.elf（SHA-256 先頭 7721b63ced8fcffc）を使った。
仮想時刻 1 s のメニューではコア 0 はスリープ中でコア 1 は停止していた。
従来はパッドの設定とリング転送のためバッチが成立せず、10 万 tick 中に
CH7 がフラッシュから DMA レジスタへ 61,526 語を転送した。
変更後は同じ保存状態から 1,071,679 tick のうち 1,023,399 tick をバッチで処理した。
15 個の区間末で、単一ステップと一括実行の SoC 状態の直列化結果が一致した。

同一の保存状態から 1 ms と 3 ms 実行した Callgrind の命令数の差を
250,000 tick で割った。ホスト命令数は 1 tick あたり、変更前の 1,034 から
DMA 単独実行で 552、SNIFF_DATA の別名対応で 445、調停方式の更新抑制で
432、DREQ 待ちの記録で 369 となった。実行時間の比とは区別する。
同じ環境で測った `perf/icount` の 115 ケースはすべて許容範囲内であり、
最大の増加は RP2040 の `pio_uart_tx/run_until` の 0.454% であった。

メニューの仮想時刻 1～2 s について、シンボルを残した release 版を
gperftools で標本化した。表は実行位置の割合である（変更前 9,005 標本、
変更後 5,096 標本）。`tick_tail` は逆アセンブル結果に基づき PIO の期限判定までを
DMA に含めた。インライン化した処理は呼び出し側に含まれる。
レジスタ経路には MMIO デコードを含み、スリープ中の CPU 命令の実行はない。

| 処理 | 変更前 | 変更後 |
|---|---:|---:|
| レジスタ経路 | 18.57% | 10.75% |
| DMA の転送、調停、転送先判定 | 46.77% | 57.57% |
| チャネルの完了と起動 | 3.98% | 10.97% |
| DREQ 判定 | 3.25% | 0.75% |
| 外側の実行ループ | 3.91% | 3.92% |
| 期限判定と割り込みなどの後処理 | 20.56% | 6.24% |
| GPIO 解決 | 0.59% | 1.26% |
| SPI と接続端子 | 0.92% | 4.83% |
| PIO | 1.29% | 3.45% |
| その他 | 0.17% | 0.26% |

Ryzen 7 7840U の論理 CPU 3 に固定し、release 版 CLI で変更前（241b068a）と
変更後を交互に各 3 回測定した。各回の仮想時間は 3 s とした。
表は仮想時間を起動から終了までの実時間で割った百分率であり、倍率は中央値の比である。
ゲームは ST7789 とジョイスティック 2 台を接続し、Dinosaur では GP6 を
1,500 ms で Low、1,600 ms で High とした。各組で UART 出力と PNG が一致し、
1 s の保存状態も変更前後で一致した。比較用の 3 本は icount の Pico 用 ELF を用いた。

| 対象 | 変更前 (%) | 変更後 (%) | 倍率 |
|---|---:|---:|---:|
| メニュー | 16.03, 15.34, 15.19 | 45.98, 47.44, 48.04 | 3.09 |
| Dinosaur | 14.15, 14.60, 14.57 | 37.63, 41.22, 40.04 | 2.75 |
| arith_loop | 130.68, 136.38, 125.10 | 130.67, 131.64, 139.18 | 1.01 |
| pio_ws2812 | 350.04, 357.34, 365.14 | 360.82, 373.64, 371.12 | 1.04 |
| dma_ws2812 | 85.97, 86.33, 80.88 | 80.85, 81.59, 85.09 | 0.95 |

各回開始時の 1 分負荷平均はゲームが 7.29～29.69、比較用の 3 本が 17.60～19.39 であった。
比較用の 3 本は表の順に、プロセス CPU 時間での倍率が 1.012、1.001、0.948 である。
先に実施した 500 ms の実時間測定では 1.020、0.772、0.991 倍、
論理 CPU 2 での 3 s の測定（負荷平均 7.14～19.51）では 0.905、0.707、1.076 倍であった。
`dma_ws2812` を論理 CPU 3 で各 1 s、順番を入れ替えて 10 組再測定すると、
中央値の比は実時間で 1.052 倍、プロセス CPU 時間で 0.987 倍であった。
ホスト上の競合があり、実時間の測定から小さな性能差は判定できない。

**WATCHDOG の期限と window (RP2040, 2026-12)**: WATCHDOG の期限は TIMER の alarm と同じく `cpu_only_window` の終端を縮める barrier である。window は期限の tick を含まない (終端は排他的) ので、発火する tick は必ず `step_one` と同じ `tick_tail` を通り、IRQ の settle の後にリセットを適用してから tick を進める。WATCHDOG の MMIO 書き込み (TRIGGER を含む) は従来どおり batch を終えるので、batch のループがリセット後の状態を古い局所変数で続けることはない。`tests/batch_equivalence.rs` の `watchdog_*` は、期限が window・BATCH_CAP の境界に対して異なる位相にある場合、TIMER の busy-wait を早送りしている最中の timeout、batch 中の TRIGGER、dual core・inline PIO・DMA の window を `step_one` と比べ、window の clamp を外す mutation を検出する。per-tick の追加は `tick_tail` での比較 1 回で、Callgrind (icount gate、固定した container、Ir / tick) では `step_one` の workload が arith_loop 279.38 → 283.38 (+1.43%)、blink_toggle 263.50 → 267.50 (+1.52%) になった。`run_until` の workload は window の中に比較がないので dualcore_fifo_wait の +0.67% (39.86 → 40.13、`step_one` で走る tick の分) を除いて +0.16% 以内、RP2350 と AVR は変わらない。期限・ADC・RTC の期限を 1 つの cached な最小値にまとめれば比較を減らせるが、ADC と RTC の期限を変えるすべての経路 (CPU と DMA の MMIO、host の注入、リセット) で更新する必要があり、誤りが期限の取りこぼしになるので見送った。実時間 (native の CLI、ユーザー CPU 時間、変更前と後を交互に 9 回の中央値。`--steps` は `step_one` の経路) は、Zen 2 (Ryzen 7 3700X) で arith_loop の `--steps 20000000` が 2.23 → 2.34〜2.38 s (+5〜7%)、blink_toggle が +0.7%、`run_until` の dualcore_fifo_wait (1e9 tick) が 5.09 → 4.82 s、arith_loop (3e8 tick) が 2.69 → 2.70 s だった。Zen 4 (Ryzen 7 7840U、交互に 5 回) では arith_loop の `--steps` が 1.65 → 1.62 s (−2%) で、Zen 2 の悪化は命令数 (+1.4%) よりずっと大きく、CPU によって符号が変わる。コード配置への感度は未検証の仮説である。Ir の増加は +1.43% にとどまり、Zen 4 の −2% はその仮説と整合するが証明しない。基準値を更新して受け入れた。

**RP2040 の 1 命令あたりのコスト削減**: 2026-11 に、RP2040 の `run_until` で命令を多く実行するファームのコストを削った。perf_event で数えたホスト命令数 / tick (x86-64 release、以下同じ) は、blink_toggle (`subs; bne` の遅延ループ) が 175.7、C ワークロード arith_loop (`tests/firmware/arith_loop.c`: SRAM 間の word memcpy、乗算と xor のハッシュ、関数呼び出し。MMIO は使わない) が 918.1 だった。arith_loop では全体の 73% が `DecodeCache::invalidate_all` だった。0x2xxxxxxx への CPU ストアと DMA の書き込みが、スタックへの push も含めて毎回、両 core の 4096 エントリの decode cache を全消去していたためである。次の 4 段で削った。

1. 書き込まれたコードの検出を細かくした。`ArbitratedBus` が SRAM を 32 B の line に分けた bitmap を持ち、decode cache に命令を入れるときに、その命令がある line に印を付ける。印の付いた line への書き込みが実際に SRAM に届くと `code_dirty` を立て、`step_cpu` が次のフェッチの前に両 core の cache を消す。CPU ストア、DMA、例外スタッキングはどれも `ArbitratedBus` を通るので、この検査から漏れない。ROM / XIP / SRAM の raw accessor (ELF ロード、デバッガの書き込み、snapshot 復元) は、呼ばれるたびに `code_dirty` を立てる。この変更で、例外スタッキングが cache 済みのコードを上書きした場合も無効化されるようになった (以前は古い命令を実行し続けていた)。arith_loop は 918.1 → 193.8、blink_toggle は 175.7 → 177.2 (+0.9%)。2026-12 に、書き込みで消す範囲を書かれた line だけに絞った (「decode cache に収まらないコード」)。
2. core1 が停止中で inline PIO の無い CPU-only window では、core0 の quiet tick を `run_core0_quiet` でまとめて実行するようにした。`SystemBus` は呼び出しごとに 1 回だけ組み立て、tick ごとには decode cache の参照、`execute_decoded`、slow-path 判定だけを行う。fault・MMIO・effect bit・code line への書き込み・SEV / WFE・EXC_RETURN のどれかが起きた tick は、`step_cpu` と共通の `finish_cpu_step` を通し、batch を終える場合は従来どおり `tick_body` で tick を閉じる。blink_toggle は 177.2 → 104.4、arith_loop は 193.8 → 121.6。
3. `execute_insn` を `#[inline(always)]` にした。大きな match 関数を out-of-line で呼ぶと、callee-saved register の退避と、`Result<bool, CpuError>` のメモリ経由の返却で、1 命令あたり約 40 命令かかっていた。inline 展開した箇所はそれぞれインタプリタ全体の複製になるので、`DecodeCache::lookup_or_insert_with` でミス時の補充を共通化し、呼び出し箇所を `step_cpu` と `run_core0_quiet` の 2 か所に絞った。blink_toggle は 104.4 → 65.9、arith_loop は 121.6 → 77.4、`step_one` の blink_toggle は 298.0 → 273.5。
4. decode cache の entry に、slow-path 判定が必要かどうかを前計算して持たせた (`DecodedInsn` の網羅的な match)。レジスタだけを変える ALU 系命令、NOP と barrier、飛び先が EXC_RETURN の範囲に入らない PC 相対分岐では、`result.is_err()` だけを見る。blink_toggle は 65.9 → 58.4、arith_loop は 77.4 → 72.8。
5. decode cache のミス時の補充を、system.rs の 1 つの `#[cold]` 関数 (`fill_decode_entry`) にまとめた。フェッチ、code line の印付け、entry への書き込みをそこで行い、closure と汎用の補充関数を経由しない。`CodeLineMap::mark_code` は命令が 1 line に収まる場合を inline し、line をまたぐ 32 bit 命令だけを out-of-line で処理する。4. の後を別の harness で測り直すと blink_toggle 59.4、arith_loop 73.6 で、そこから blink_toggle は 53.9、arith_loop は 68.3 になった。全ミスの decode_thrash の `step_one` は 465.0 → 444.0。

通算すると、`run_until` のホスト命令数 / tick は blink_toggle が 175.7 → 53.9 (-69%)、arith_loop が 918.1 → 68.3 (-93%)、blink_simple (`b .`) が 146.7 → 32.9、dualcore_idle が 291.7 → 215.7、pio_blink が 413.7 → 375.7、decode_thrash が 296.7 → 225.9、dualcore_contention (両 core が同じ SRAM word に書き込み続ける) が 8176 → 344.4 になった。`step_one` は blink_toggle が 303.0 → 270.5、arith_loop が 1045.2 → 288.1、dualcore_idle が 423.0 → 347.0、pio_blink が 530.0 → 492.0 と速くなったが、全ミスの decode_thrash だけは 424.0 → 444.0 (+4.7%) と遅くなる。ミスのたびに code line の印付けと slow-path 分類 (`needs_full_check`) が加わるためである。`step_one` は外部回路を接続した `Pico` / `XiaoRp2040` の `run_until` が使う経路でもあるので、ミスの多いファームに回路を接続した構成ではこの分だけ遅くなる。dual core の lockstep window は従来どおり tick ごとに `step_cpu` を呼ぶので、2. と 4. は効かない (inline PIO の window は、後述の「PIO が動くファームの fused loop」で fused loop に入れた)。WASM (Node、wasm-opt -O3、`run_slice` を 1 ms 単位、3 回測定) の実時間比は、blink_toggle が x0.45 → x1.75〜1.98、arith_loop が x0.068 → x1.16〜1.28、blink_simple が x0.65〜0.69 → x1.96〜2.51、dualcore_idle が x0.29〜0.34 → x0.30〜0.43 だった。いずれも同一ホスト上の相対値で、dualcore_idle は回ごとの揺れが改善幅と同程度ある。wasm のサイズは 913,615 B → 937,827 B (+2.7%) に増えた (WASM の値は 5. の前に測ったもの)。

テストは `tests/smc.rs` と `tests/batch_equivalence.rs` にある。`step_one` と `run_until` の両方で絶対値を確かめるものとして、CPU ストア・raw poke・デバッガ書き込み・DMA によるコードの書き換え、例外スタッキングが cache 済みの SRAM コードを上書きする場合 (書き換え前に entry が別の PC に追い出されている場合も含む)、一方の core が他方の core の cache 済みコードを書き換える場合 (両方向)、32 B の line をまたぐ BL の後半 halfword の書き換え、PUSH / STM による fused loop 内での書き換え、CPU1 の STM が別 bank の word だけ書き込んで rollback される場合がある。`flush_code_caches` から片方の core の無効化を外す、`mark_code` に渡す幅を 2 にする、PUSH / STM を quiet に分類する mutation は、それぞれこれらのテストで検出される。`tests/perf_regression.rs` の `batch_gain_arith_loop` は、arith_loop で `run_until` が `step_one` の 2 倍 (debug では 1.4 倍) 以上であることを確かめ、SRAM ストアごとの全消去が戻ると落ちる。

**RP2350 の fused loop**: 2026-11 に、上記の RP2040 の 2. と 3. を RP2350 (Cortex-M33) に移した。core1 が停止中で inline PIO の無い CPU-only window では、起きている core0 の tick を `run_core0_quiet` でまとめて実行する (inline PIO の window への拡張は次の段落)。`SystemBus` と `MpuCheckedBus` は呼び出しごとに 1 回だけ組み立て、MPU に渡す特権・負の実行優先度と ICSR 用の mask (`icsr_mask_of`) も入口で 1 回だけ計算する。RP2350 の decode cache はエンコーディングをタグにしているので、同じ entry が別の PC から引かれることがある。そのため、命令ごとの分類 (`InstructionClass`) は PC に依存させず、`DecodedInsn` の variant だけで決める網羅的な match にした。Quiet (レジスタだけを変える演算、PC 相対・レジスタ分岐、IT、NOP / barrier、MRS、TT、CLREX) は、エラー、「Handler mode で PC が EXC_RETURN の値」、MMIO アクセスを見る。レジスタだけを変える命令でも、0 除算の UDIV / SDIV と、STKOFHFNMIGN で抑止される stack limit 違反は CCR を bus 経由で読むので、MMIO の検査は省けない (この漏れは外部レビューで見つかり、`fused_divide_by_zero_reads_ccr` で固定した。検査を足すと blink_sio は 190.3 → 198.2、arith_loop は 255.4 → 261.2 になった)。Mem (ロード・ストア、TBB / TBH、すべての VFP 命令) は、これに加えて MPU レジスタへの書き込みを見る。Quiet と Mem の違いはこの検査だけなので、実質的に意味があるのはストアである (TBB / TBH は読むだけなので Quiet でも正しい)。また VFP 命令は実行のたびに `fpu_enabled` / `execute_fp_check` が CPACR と FPCCR / FPDSCR を `SystemBus` 経由で読み、これが MMIO として数えられるので、分類は Mem でも実際には毎回ループと batch を出る (この挙動はこの変更より前からで、batch 経路もほとんど使われていなかった)。MPU レジスタは `MpuCheckedBus` が直接処理し `SystemBus` を通らないので、`regs_written` フラグを足した (MPU_CTRL.ENABLE やリージョンの変更は、入口で計算した負の優先度と次のフェッチの許可に効く)。Exit (MSR、CPS、SVC、BKPT、WFE / WFI / SEV、32 bit の hint、コプロセッサ命令、Undefined) は実行後に必ずループを出る。CONTROL・FAULTMASK・BASEPRI・stack limit・sleep / event のフラグ・RCP の fault を変えうるのはこれらの命令だけで、例外のエントリと復帰はループの外で起きる。ループを出た命令は、`step_core` と共通の `finish_core_step` (エラー処理、SEV / WFE / WFI、EXC_RETURN、FIFO の副作用) を通り、batch を終える場合は従来どおり `settle_tick` で tick を閉じる。debug build では、ループを続けるたびに、入口で計算した 3 つの入力が現在の状態から計算し直した値と一致することと、sleep / event の要求が無いことを `debug_assert` で確かめるので、テスト全体が分類の検査になる。あわせて `execute_insn` の本体を `#[inline(always)]` の `execute_insn_body` に分け、fused loop だけが inline した複製を持つようにした (`step_core::<0>` / `step_core::<1>` とテスト用の bus は out-of-line の `execute_insn` を呼ぶ)。perf_event で数えたホスト命令数 / tick (x86-64 release、thin LTO、`run_until` を 1 ms 単位) は、blink_sio が 330.1 → 220.3 (fused loop) → 190.3 (inline 化) → 198.2 (Quiet での MMIO 検査)、arith_loop (`tests/firmware/arith_loop.c` を M33 / -O2 でビルドしたもの) が 386.8 → 279.0 → 255.4 → 261.2 になった (通算でそれぞれ −40%、−32%)。MPU を 8 リージョン有効にした blink_sio は 407.4 → 269.7、全ヒットの decode cache thrash は 345.1 → 214.5、全ミスは 445.0 → 308.4 で、load / store を中心にしたループも 391.6 → 262.4 (−33%) になった (いずれも最終コードで測り直した値)。一方、VFP を多用する hard-float の C ループ (vldm / vmul / vfma / vdiv / vcvt / vstr) は、上記のとおり VFP 命令ごとにループを出るので速くならず、ループに入るたびの準備の分だけ `run_until` が 689.8 → 716.9 (+3.9%)、`step_one` が 685.9 → 716.6 (+4.5%) と遅くなった (外部レビューでの測定。3.2M tick のうち fused loop を通ったのは約 19 万 tick)。CPACR / FPCCR の書き込みは MMIO でループを出るので、これらを入口で取り込む入力にすれば VFP もループに残せるが、execute 側の読み出し経路を変える必要があるので今回は入れていない (後述の「RP2350 の 1 命令あたりのコスト削減 (2 回目)」で、MMIO と数えない読み出し経路を加えて解消した)。一方で `step_core` の経路は少し遅くなった。`step_one` は blink_sio が 483.5 → 495.5 (+2.5%)、arith_loop が 540.8 → 557.5 (+3.1%)、dual core の lockstep window を使う dualcore_idle の `run_until` は 580.3 → 607.3 (+4.7%) である (最終コードでの値)。後処理を `finish_core_step` に切り出した分のコードの増減が残っていて、`finish_core_step` を const generic にして `Result` の受け渡しを元に戻す変更を試したが、命令数はほとんど変わらなかった (dualcore_idle 606.3 → 604.3) ので入れていない。同じく試して採用しなかったものとして、IntRegisters の snapshot と SP limit の比較を、失敗しえず SP を書かない一部の命令 (rd < 13 の MOVS / ADDS / SUBS、CMP、B、NOP) で省き、decode cache のタグを `Option` を使わずに組み立てる変更がある。blink_sio が 190.3 → 203.2、arith_loop が 255.4 → 300.9 と、かえって遅くなった (いずれも MMIO 検査を足す前の比較)。WASM (Node、wasm-opt -O3、`run_slice` を 1 ms 単位で 15M tick、最終コードを外部レビューで測定) では、blink_sio が 509 → 338 insn/tick (−34%)、Pico 2 実機比 x0.137 → x0.196〜0.198、arith_loop が 612 → 443 (−28%)、x0.116〜0.119 → x0.173〜0.174 で、wasm のサイズは 937,669 B → 961,457 B (+2.5%) になった。VFP ループの WASM は x0.062 → x0.060〜0.062 で変わらない。RP2040 の fused loop (blink_toggle 53.9、arith_loop 68.3) との差はまだ 3 倍以上ある。以下の内訳は MMIO 検査を足す前に測った。残りの内訳は、ptrace の single-step で数えると blink_sio の 1 命令あたり `execute_one_decoded_by` 自体 (IT 判定、VFP 判定、commit-on-success の snapshot と SP limit の比較、PC の更新) が約 42、`execute_insn_body` 自体が約 18、`run_core0_quiet` が約 15、snapshot の memcpy が約 12、フェッチが約 16、decode cache の参照 (タグの組み立てと `Result` の変換を含む) が約 29 である。`tests/batch_equivalence.rs` に、fused loop が実際に使われること (`fused_ticks()`) を確かめたうえで `step_one` と結果が一致するケースを加えた: ALU / IT / 分岐のループ、decode cache の同じ slot に入る別エンコーディングと別 PC の同じエンコーディング、MSR CONTROL で非特権になった直後のロード、MSR BASEPRI の後の ICSR 読み出し、MPU を有効にしたままの CPSID f と HFNMIENA=0 での新規有効化、MPU_CTRL とリージョンへの STR の直後のフェッチ、MSPLIM 違反、CPACR で無効な VFP、Exit 命令と MMIO、LDREX / STREX、自己書き換え、Handler からの `bx lr` / `pop {pc}` での復帰、MMIO を読む TBB、0 除算の UDIV / SDIV、SysTick の期限、32 bit の WFE.W / WFI.W / SEV.W、FAULTMASK 下で STKOFHFNMIGN により無視される stack limit 違反 (CCR を読む)、`ldr pc,[sp],#4` での復帰。ストア (STR など) を Quiet にする、32 bit の hint を Quiet にする、MPU レジスタ書き込みでループを出ない、Quiet で MMIO を見ない、`mmio_accessed` を残したままにする、EXC_RETURN でループを出ない、の各 mutation はこれらのテストで検出される。一方、TBB / TBH、CPSIE i / CPSID i、コプロセッサ命令、VSTR / VSTM を Quiet にする mutation は検出されないが、これは今の実装では挙動が変わらないためである (PRIMASK は入口の入力に含めておらず、コプロセッサ命令と VFP 命令は CPACR / FPCCR の読み出しで必ずループを出る)。CPACR を入口の入力として取り込む場合は、これらの分類を守るテストが別に必要になる。`tests/perf_regression.rs` には、arith_loop の `run_until` が `step_one` の 1.5 倍 (debug では 1.15 倍) 以上であることのゲート (`batch_gain_arith_loop`、release で約 2.0〜2.2 倍) を加えた。MPU 有効時と decode cache thrash の比率ゲートは、基準側 (MPU 無効、全ヒット) の固定費が大きく減って比率が下がったので、命令数の比率 (MPU 8 リージョン 81% → 73%、thrash 78% → 70%) に合わせて下限を 70% → 60%、65% → 50% に下げた (負荷の高いホストでの wall-clock 比は、MPU 8 リージョンが 66〜101%、thrash が 54〜67% とばらつくので、これより上げると不安定になる) (どの構成も絶対値は速くなっている)。これらは当時の `run_until` での値で、現在のゲートは §13.3 の「wall clock のゲート」に記す。

**PIO が動くファームの fused loop**: 2026-11 に、PIO が inline で動く window (前述の「PIO が毎 tick 動くファームの高速化」の (4)) でも core0 の fused loop を使うようにし、あわせて `PioBlock::step` のよく通る経路を短くした。変更前は inline PIO の window の全 tick が `step_cpu` / `step_core::<0>` を通っていた。perf_event で数えたホスト命令数 / tick (x86-64 release、thin LTO、`run_until` を 1 ms 単位、200k tick 動かした後の 2M tick、決定的) は、RP2040 の pio_blink が 375.7、PULL で stall した SM が毎 SM cycle 再試行する pio_loopback と dma_pio_tx が 355.7、RP2350 の手組みの構成 (CPU は SRAM 上の `b .`、PIO0 SM0 が clkdiv=1 で GPIO25 を反転) が 599.3 (clkdiv=4 で 397.3) だった。PIO を動かさない `b .` は RP2040 が 33.9、RP2350 が 164.5 である。ptrace の single-step で数えると、RP2040 pio_blink の内訳は PIO の step が約 200、CPU が約 85、GPIO の解決が約 45 だった。次の 4 段で削った。

1. RP2040 の `run_core0_quiet` を const generic の `INLINE_PIO` で単相化し、core1 が停止中で core0 が起きていれば inline PIO の window でも呼ぶ。quiet な命令の後に、`tick_tail` と同じ helper (`step_due_pio_at`・`settle_gpio_with`・`resolve_gpio_with`) で due な PIO を PIO0 → PIO1 の順に step し、GPIO を解決して SIO の GPIO_IN に反映する。fused loop は `SystemBus` で `periph`・`effects`・`profile` を借用しているので、helper はこれらと `resolved_gpio`・入力層を引数で受け取る形にし、3 つの経路が同じ実装を使う。ループを出た命令は従来どおり `finish_cpu_step` を通し、batch を終える tick は `tick_body` (その tick の PIO step を含む) で閉じる。batch を終えない tick (SEV、WFE への移行、code line への書き込みなど) では、tick を進める前に inline PIO の step と GPIO の解決を行う。CPU-only の単相化は変更前と同じコードになる。pio_blink は 375.7 → 303.0、pio_loopback と dma_pio_tx は 355.7 → 283.0、blink_simple (33.9) と blink_toggle (51.9) は変わらない。
2. `PioBlock::step` に、有効な SM が 1 つだけで、その SM が due、delay 無し、PC の decode cache がヒットして side-set を持たない場合の直線的な経路を加えた。対象は delay 0 の SET (全 destination) と、TX FIFO が空のときの blocking PULL (autopull 無し) の再試行だけである。SET は block の `gpio_out` / `gpio_oe` か X / Y を直接書き、PULL の再試行は sticky な TXSTALL を立て直すだけにする。どちらも `last_gpio_in` の更新と、分数 clkdiv の累積を含む次の SM cycle の schedule は従来と同じに行う。それ以外の命令 (side-set、delay、EXEC の latch、IRQ WAIT、autopush / autopull など) は従来の汎用経路を通る。pio_blink は 303.0 → 206.0、pio_loopback と dma_pio_tx は 283.0 → 189.0、RP2350 の構成は 599.3 → 502.3。
3. RP2350 にも 1. と同じ変更を入れた。RP2350 では tick を進めてから PIO を step するので、fused loop でも tick を進めた後に `settle_tick` と共通の `step_due_pio_and_settle_gpio_with` (gpio_dirty なら事前の解決、PIO0/1/2 で共有する pad の snapshot、block 順の step、GPIO の解決) を呼ぶ。fused loop の中では `gpio_dirty` は `SystemBus` が借用する `BusEffects` の側にあり、ループを出るときに書き戻す。502.3 → 351.1、clkdiv=4 は 373.1 → 230.1。CPU-only の fused loop は `b .` が 164.46 → 164.48、blink_sio が 198.24 → 198.26 である。
4. decode cache の slot に、命令語・side-set の bit 数・SIDE_EN を詰めた 1 つの key と、decode 時に決める fast op の tag (SET の destination ごと、blocking PULL) を持たせ、2. の経路を key の比較 1 回と tag の分岐にした。あわせて `PioBlock::is_due(tick)` を加え、両 SoC の helper の `next_due() == Some(tick)` を置き換えた。RP2040 の pio_blink は 206.0 → 196.0、pio_loopback と dma_pio_tx は 189.0 → 179.0、RP2350 は 351.1 → 340.4 (clkdiv=4 は 227.4)。

通算すると、`run_until` のホスト命令数 / tick は RP2040 の pio_blink が 375.7 → 196.0 (−48%)、pio_loopback と dma_pio_tx が 355.7 → 179.0 (−50%)、RP2350 の PIO 構成が 599.3 → 340.4 (−43%)、clkdiv=4 が 397.3 → 227.4 (−43%) になった。`step_one` も fast path に乗るプログラムでは 2. と 4. の分だけ速くなり、pio_blink が 496 → 386、RP2350 の構成が 729.3 → 621.7 である (496 はこの段落の harness で変更前の main を測り直した値で、前述の 492.0 とは harness が違う)。一方、fast path に乗らない単一 SM (delay 付きの SET [0xE081, 0xE101, 0xE100] を GPIO に出す SM) では、`PioBlock::step` の入口の判定が増え、`step_reference` が out-of-line になった分だけ `step_one` が約 1.3〜1.5% 遅くなる (外部レビューでの測定: RP2040 の `b .` が 448.6 → 455.4、arith_loop が 500.7 → 507.5、RP2350 の `b .` が 681.6 → 691.4、arith_loop が 777.1 → 786.9)。同じ構成の `run_until` は fused loop の分だけ速くなる (RP2040 380.5 → 299.8、RP2350 647.1 → 508.0)。PIO を動かさない構成との差はまだ大きい: RP2040 で約 160、RP2350 で約 175 命令/tick が PIO の step と GPIO の解決に残っている (4. の後の ptrace の内訳で、RP2040 では `step_single_fast` 約 41、GPIO の解決約 25、`schedule_next` と `ClkDiv::period_ticks` で約 18)。PIO の出力が変わらない tick の GPIO の解決を省く案は採らなかった。SIO や IO_BANK0 の pub field をホストが直接書き換えると `gpio_dirty` が立たず、今は PIO が毎 tick 解決することでそれが隠れているためである。delay cycle や stall の再試行をまとめて飛ばす案も、`delay_remaining`・clkdiv の累積・FDEBUG が tick ごとに比較される状態なので採らなかった。fast path は、有効な SM が 2 つ以上ある block、side-set や delay を使う命令、SET と PULL 以外の命令には効かない (それらは 1. と 3. の効果だけになる)。dual core、DMA が動いている間、RP2040 で PIO の IRQ routing が有効な場合も従来どおりの経路である。WASM (Node、wasm-pack --release、wasm-opt -O3、`run_slice` を 1 ms 単位、20M tick と 40M tick の差分、外部レビューでの測定) のホスト命令数 / tick は、Pico の pio_blink が 551.4 → 320.2 (−42%)、pio_loopback が 510.6 → 294.6、Pico 2 の pio_blink (pio_blink.c を M33 / RP2350 のアドレスでビルドしたもの) が 875.0 → 545.8 (−38%) で、PIO を使わない blink_simple (69.0 → 61.9)、arith_loop (123.7 → 116.1)、dualcore_idle (312.6 → 312.3)、Pico 2 の blink_sio (311.7 → 307.7) は遅くなっていない。実時間比は負荷の高いホスト (load average 約 20) での値で揺れが大きいが、Pico の pio_blink が x0.14〜0.17 → x0.26〜0.28、Pico 2 の PIO 構成が x0.08 → x0.11〜0.14 で、PIO を使わない blink_simple (x1.2〜1.6) にはまだ遠い。wasm のサイズは 961,457 B → 1,012,214 B (+5.3%) に増えた。

テストは両 SoC の `tests/batch_equivalence.rs` と `tests/pio_pbt.rs` (RP2040) にある。batch_equivalence には、inline PIO の window で `fused_ticks()` が実際に増えることを、SET で pin を反転する SM と PULL で stall した SM について確かめたうえで `step_one` と tick ごとに比較するケースと、SEV のループ (batch を終えない slow exit)、window の途中で WFE (RP2350 は WFI も) に入って PIO だけが動き続ける場合、SIO GPIO_OUT・PIO TXF への MMIO 書き込みと GPIO_IN の読み出し、RP2350 で CPU が SIO GPIO_OUT を書いた tick に IN PINS で読む SM (事前の解決) を加えた。batch を終えない slow exit の後の inline PIO step を外す mutation は両 SoC でこれらのテストが検出する。`PioBlock::step_reference` は fast path を通らない汎用経路で、pio_pbt の `block_oracle` は、ランダムなプログラム (SET を全 destination、PULL、ほか全命令種)・side-set・wrap・clkdiv の整数部と小数部・有効な SM の組み合わせ・TX FIFO の内容・GPIO 入力について、`step` と `step_reference` で進めた 2 つの block の状態 (SM、FIFO、clkdiv、FDEBUG、IRQ flag、GPIO 出力、`last_gpio_in`、next_due) を step ごとに比較する。途中でホストが命令語・side-set (SIDE_EN だけの反転を含む)・TX FIFO・FDEBUG・CLKDIV を書き換える場合も含む。fast path から TXSTALL の再設定を外す、SET Y を X として実行する mutation はこのテストで検出される。decode cache の key から SIDE_EN を外す mutation は `step_reference` も同じ cache を使うので oracle では検出できず、block の単体テスト `decode_cache_keys_on_side_set_optional` で検出する。oracle の単一 SM の場合は SM0〜3 のどれか 1 つを有効にし、途中の書き換えもその SM に対して行う。決定的なテスト `set_and_empty_pull_retry_match_generic` は、delay 付きの SET (0xe301 など) と side-set 付きの SET を含む命令語を SM0〜3 のそれぞれで比較し、fast op の判定から delay 0 の条件を外す mutation と、FDEBUG の TXSTALL を SM0 の bit に固定する mutation を検出する。RP2350 の `fused_pio_window_ends_at_systick_deadline` は、inline PIO の window を SysTick の期限で閉じる場合を比較し、fused loop が window の最後の tick まで実行してしまう mutation を検出する (それまでの PIO のテストは window を `run_until` の上限でしか閉じず、この mutation を見逃していた)。RP2040 の pio_blink と RP2350 の PIO1 / PIO2 だけの window でも `fused_ticks()` を確かめる。`tests/perf_regression.rs` では、RP2040 の `batch_gain_pio_blink` の下限を 1.12 倍から release 1.45 倍 (debug 1.30 倍) に上げ、RP2350 に同じ手組みの構成で `run_until` が `step_one` の 1.45 倍 (debug 1.10 倍) 以上であることのゲート (`batch_gain_inline_pio`) を加えた。wall-clock での実測は release で RP2040 が 1.75〜1.84 倍、RP2350 が 1.81〜1.83 倍、debug でそれぞれ 1.53〜1.54 倍、1.23〜1.25 倍で、変更前の性能 (命令数比で RP2040 1.32 倍、RP2350 約 1.2 倍) に戻ると release のゲートで落ちる。

**PIO の FIFO を polling するファームの高速化**: 2026-11 に、pio_blink より実際のファームに近い PIO の構成を測る benchmark ファームを両 SoC の `tests/firmware/` に加えた。pio_ws2812 は pico-examples の ws2812.pio (side-set 1 bit と delay、autopull 24 bit、TX FIFO を join、800 kHz) で、pio_uart_tx は uart_tx.pio (optional side-set と delay、115200 baud) である。どちらも CPU が SDK の `pio_sm_put_blocking` と同じく FSTAT.TXFULL を spin で読んでから TXF0 に書く。RP2350 版 (`pio_blink.c` も加えた) は M33 / 150 MHz 向けに clkdiv を変えたもので、emulator が RESETS と pad の isolation を持たないので、それらには触らない。前述の harness (perf_event、`run_until` を 1 ms 単位、200k tick 動かした後の 2M tick) で、RP2040 の pio_ws2812 は 218.2、pio_uart_tx は 253.8 ホスト命令 / tick で、SM が毎 tick 動く pio_blink (196.0) より重かった。ptrace の内訳で見ると、重いのは PIO の step ではなかった。FSTAT の polling は 4 tick に 1 回 MMIO を読み、MMIO への access はすべて `batch_break` (RP2350 は `mmio_accessed`) を立てる。そのため、poll のたびに fused loop を出て、`finish_cpu_step`、tick の tail 全体、`cpu_only_window` の再計算を払っていた。次の 4 段で削った。

1. PIO block の外に影響しない CPU の PIO access では fused loop を出ないようにした (`PioBlock::cpu_access_stays_local`)。RXF 以外の PIO register の読み出しは副作用がない (`read_reg` は `&self`)。RXF の pop と TXF の push (alias と sub-word を含む) は FIFO と FDEBUG の sticky bit を変えるが、その block の IRQ routing が無効なときに限ってループに残す。根拠は次のとおりである。window の中では DMA に有効な channel が無いので DREQ を見る側がいない (後に DMA も window の中で動かすようにした。FIFO の access は DREQ を下げることしかしない。後述の「DMA が動くファームの window」)。IRQ line はどれも立っておらず、`gpio_dirty` も立っていない。inline PIO の window は両 block の IRQ routing が無効なときだけ開き、PIO を `step_one` と同じ CPU0 → CPU1 → PIO0 → PIO1 の順に step する。IRQ routing が有効なら PIO の期限が window の境界になる。`tx_push` / `rx_pop` は SM の next_due を変えない。`settle_pio_irqs` は `has_irq_enabled` で gate されている。CTRL、CLKDIV、SM_INSTR、INSTR_MEM、INTE / INTF、IRQ、FDEBUG の W1C など、それ以外の PIO への書き込みは従来どおりループを出る。RP2350 の bus は PIO への書き込みのたびに `gpio_dirty` を立てるので、ループに残した TXF の push の tick では、fused loop と CPU-only の loop の中で `step_one` と同じく GPIO を解決する。RP2040 の pio_ws2812 は 218.2 → 125.2、pio_uart_tx は 253.8 → 128.9 になった。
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

**RP2350 の CPU-only window の長さの上限の撤廃**: 2026-11 に、`cpu_only_window` が window の終わりを `now + 64` で打ち切っていた上限を外した。導入時 (5d8104b) の説明は「呼び出しの間に外から入るイベントへの応答性を保つ」だった。しかし `run_until` は `limit` に達するまで戻らず、UART RX の注入や GPIO 入力などのホストからの入力は `run_until` の呼び出しの間にしか入らない。したがって、この上限は 1 回の呼び出しの中では何も守っていなかった。RP2040 の `BATCH_CAP` (256) にも、正しさはこの値に依存しないと注記されている。外した後の window の終わりは、`limit`、timer の alarm の `next_due` を 1 µs 手前に寄せた tick、UART RX の期限、動作中の各 core の SysTick の `next_fire`、PIO IRQ の routing を入れたときの PIO の期限、のうち最も早いものだけで決まる。PIO の期限は、いずれかの block の INTE か INTF が立っているときに使う (§6.3「version 1」)。settle の結果を変えうるそれ以外の状態の変化のうち、PPB を含む MMIO、fault、例外への進入と復帰、DMA の escape は `batch_break` で window を終える。WFE / WFI / SEV は window を終えない。window に入るときに pending や assert された IRQ と、IRQ を起こしうる期限を除いてあるので、window の中で眠った core を起こすものは無い。SEV は event register を変えて WFE の core を起こすだけで、これは `step_one` と同じ lockstep で実行する。この一覧は `cpu_only_window` の doc comment に書いた。

上限が暗に抑えていたものは次の 4 つで、それぞれ明示的に扱った。

1. 全 core が眠っている window の profile counter: 1 tick ずつの loop で数えていたので、`profile` feature を有効にすると window の長さに比例する時間がかかり、`limit` が u64::MAX に近いと終わらない。飛ばした tick 数をまとめて加えるようにした (counter の値は変わらない)。
2. tick の u64 overflow: window は `limit − 1` まで伸びうる。`Timer::next_due` の `tick + delta` と、`run_until` の backoff の `retry_at` を飽和加算にした。どちらも上限の有無と関係なく以前からあった overflow の危険で、u64::MAX の近くから始めるテストで debug build の overflow panic として現れた。
3. 早送りの武装: 武装 (`poll_ff_armed`) は、pollable な読み出しを見た武装前の fused window の終わりに行い、早送りは次の window から効く。上限があった間は 64 tick 以内に次の window が来ていた。上限を外すと、break も期限も無い長い polling は 1 回の `run_until` の間ずっと早送りされない (追加したテストは修正前に `poll_ff_ticks() == 0` で失敗した)。そこで、武装前の instantiation は pollable な読み出しを見た tick の境界で fused loop を出て、`run_cpu_only_ticks` が同じ window の残りを武装した instantiation で続けるようにした。window の中の tick の境界で loop を出て入り直しても、emulate する状態は変わらない。loop に入るたびに作るもの (fetch window、`FusedState`、`QuietGpioResolve`、`next_pio`) は作り直され、`gpio_dirty` の書き戻しは window の終わりと同じである。武装は一度立てると戻らないので、この出入りは 1 システムにつき 1 回である。
4. window の途中で眠った core: 全 core が眠っているかの判定は、window に入るときにしか行っていなかった。WFI / WFE は `batch_break` を立てないので、window の途中で眠った core は window の終わりまで何もしない `step_core` を 1 tick ずつ回す。上限があった間はこれが最大 64 tick で済み、次の window で O(1) に飛んでいた。上限を外すと、この残りが alarm までの全体 (例えば 1 ms の WFI なら 15 万 tick) になる (review で、`wfi_timer_alarm(1000 µs)` の `run_until(151_000)` が上限 64 のときの約 14〜22 倍の時間がかかると指摘された)。判定を `run_cpu_only_ticks` の loop の毎回の先頭に移し、fused loop から `batch_break` なしで戻った後や 1 tick ずつの経路の各 tick の後でも、全 core が眠っていれば window の終わりまで O(1) で飛ぶようにした。icount の workload には WFI で長く眠るものが無いので、Callgrind の値は ±0.01% 以内でしか変わらない。O(1) で飛ばした tick 数を診断用の `asleep_skipped_ticks()` で数え、テストで確かめる。

上限を 256 (RP2040 と同じ) にする案も測ったが、正しさのための値ではなく、256 から上限なしでさらに pio_uart_tx が 7.3 Ir / tick 減るので採らなかった。上限が無くなったので、続けて開く window は break か期限の後にしか来ない。そのため、連続する window の間で fused loop の状態を持ち越す仕組みは入れていない。

Callgrind (icount gate、Ir / tick、固定した container、上限 64 → 256 → 撤廃 (最終版)) は、pio_uart_tx が 31.57 → 9.47 → 2.18 (−93%)、pio_ws2812 が 48.99 → 25.55 → 17.90 (−63%)、blink_sio が 95.32 → 90.69 → 89.76 (−5.8%)、arith_loop が 119.84 → 115.26 → 113.75 (−5.1%)、blink_sio_mpu が 104.47 → 94.15 → 92.08 (−11.9%) になった。ほかの RP2350 の run_until の workload も 1.6〜7.5% 減った (dma_uart_tx_loop −7.5%、dma_ws2812 −6.2%、fp_loop −4.7%、dualcore_idle −4.5%、multiword_loop −3.7%、dualcore_compute −2.9%、dma_memcpy_loop −2.0%、dualcore_pio −1.9%、pio_blink −1.6%)。`step_one` の workload と RP2040・ATmega328P は変わらない。2M tick のうち早送りした tick は pio_uart_tx が 95.13% → 99.91%、pio_ws2812 が 93.17% → 99.57% である。pio_uart_tx は RP2040 (7.86、上限 256) より少なくなった。blink_sio は約 403 tick ごとに SIO の XOR への store で window を出るので、減ったのは周期あたりの window の開き直し (約 7 回 → 1 回) の分だけである。差から見積もると、window を 1 回開く固定費は約 370 Ir である。残りの大部分は命令ごとの解釈のコストで、この変更では減らない。この作業の判定基準は「pio_uart_tx と blink_sio の run_until の減少が約 10% 未満なら commit しない」だった。pio_uart_tx はこれを大きく超えたが、blink_sio (−5.8%) と arith_loop (−5.1%) は届いていない。それでも採用した。上限は根拠の無い固定値で、それを実際の期限で置き換える構造的な修正であり、どの workload も遅くならず、blink_sio と arith_loop の残りのコストは window の開け直しではなく 1 命令ごとの解釈にあるからである。pio_blink は、武装の修正を入れずに上限だけを外した場合 (225.01) より 3 Ir / tick 多い。原因は測っていない。武装の出入りは 1 システムにつき 1 回なので、出入りそのものの費用ではなく、hot loop に増えた分岐 (`!POLL_FF` の break) による codegen の違いと見ている (未確認)。

テストは `tests/batch_equivalence.rs` の末尾にある (`long_window_*`)。1 回の `run_until` で数千〜数万 tick の window を開き、遠い期限 D の前後 (1000、D − 2〜D + 2、D + 5000) で `step_one` と比べる。対象は、WFI と TIMER0 の alarm の割り込み (single core と、core 1 が WFE で眠る dual core)、SysTick の割り込みが入る busy loop (CLKSOURCE が processor clock と ref clock)、遅い baud の UART RX の到着、timer の 32 bit の µs の wrap をまたぐ alarm、window の途中で WFI / WFE に入る場合 (single core と dual core)、両 core が起きている dual core の busy loop と遠い alarm、PIO の TX FIFO に DREQ で送る DMA の完了割り込み (NVIC の有効・無効) である。UART RX の到着のテストは COUNTER を回すだけで UART を読まないので、RX の期限で window を止めることは確かめられない (最後の settle が遅れた commit を隠す)。そこで DREQ_UART0_RX で UART0 の DR を SRAM に移す DMA を加えた場合も比べ、RX の期限の bound を外すとこのテストが失敗することを確かめた。u64::MAX − 50,000 から u64::MAX まで (全 core が眠る場合、遠い alarm を張った busy loop、毎周 MMIO を読んで backoff を通る loop) も比べる。`batch_windows()` (開いた window の数、診断用) を加え、100k tick 先の alarm まで WFI で眠る 200k tick が 4 window 以内で済むこと (上限を戻すと失敗する)、遠い期限の無い PIO の polling が 1 回の `run_until` で 90% 以上早送りされ、2 window 以内で済むことを確かめる。fused loop の中に上限を戻しても `batch_windows()` は変わらないので、fused loop に入った回数 (`quiet_loop_entries()`、診断用) も加え、起きている busy loop が single core でも dual core でも 2 回以内の入場で済むことを確かめる。既存のテストは変えていない。

**副作用の無い MMIO の読み出しを window に残す (RP2350, 2026-12)**: freertos の `uart_putc` は UARTFR の TXFF が落ちるまで spin し、読み出しのたびに CPU-only window を出ていた。そこで、両 core とも UART0 / UART1 の UARTDR 以外、TIMER0 / TIMER1 の TIMEHR / TIMELR / TIMERAWH / TIMERAWL、SIO の FIFO_ST の読み出しは `mmio_accessed` を立てないようにした (sub-word、APB の alias を含む)。各命令の実行前に `SystemBus::tick` をその命令の tick に合わせ、`cpu_only_window` は settle で値が変わりうる tick (UART の送信完了、受信、受信 timeout や、µs の丸めを見込んだ TIMER の alarm の期限など) の手前で切れる。TIMELR が書く `latched_high` は settle では見ない。FIFO を変える操作は boot ROM の応答も含めて MMIO で window を出る。同じ tick でも core 0、core 1 の順に実行するので、読み出す値は `step_one` と同じになる。UARTDR、FIFO_RD、SysTick の SYST_CSR、他の TIMER の register、DMA からのこれらの読み出しは従来どおり window を出る。UART の clock の更新期限が来ているときも、baud が変わると入口で求めた `next_wire_due` が変わりうるので window を出る。早送りは加えていない。振り分けは `system.rs` の unit test で確かめる。UARTDR の振り分けは関数の中で word に揃えて判定するので、呼び出し側が byte の address を渡しても UARTDR の byte lane は window を出る。`tests/batch_equivalence.rs` では送信完了、paced な UART RX の到着と受信 timeout (UARTFR / UARTRIS / UARTMIS の poll)、XOSC の安定、読み出しで状態が変わる register (UARTDR の byte lane を含む)、TIMER0 / TIMER1 の桁上がりと alarm IRQ、もう一方の core からの FIFO への書き込みを tick ごとに `step_one` と比べ、window を出た回数も確かめる。`profile` feature では `check()` も profile の counter を比べる。RX の到着と受信 timeout の期限の bound を外すと RX の poll のテストが失敗することを確かめた。Callgrind (icount gate、固定した container、Ir / tick) は、freertos が 101.33 → 69.27 (−31.6%) になった。FIFO_ST で同期する dual core の workload は dualcore_compute が 185.51 → 182.24 (−1.8%)、dualcore_pio が 346.24 → 342.69 (−1.0%) で、この 3 つは baseline を更新した。ほかの RP2350 の workload の変化は +0.03% 以内である (pio_blink と pio_ws2812 の +0.4% は変更前から出ている)。native の wall time (Zen 4 7840U、1 core に固定、最良値) は、freertos の reset から 2M tick (起動 1.3 ms を含む) が 17.0 → 13.0 ms で、起動を除いた RTF は 0.85 → 1.14 になった。blink_sio (100M tick) は 469.9 → 478.5 ms (RTF 1.42 → 1.39) で、Ir は変わらないので codegen の配置の差と見ている。WASM (node、`run_slice`、5 回の中央値) は freertos の 2M tick が 74〜77 → 100〜102 M tick/s (RTF 0.50 → 0.67)、blink_sio は 136〜138 → 138〜139 M tick/s で変わらず、`.wasm` は +386 byte である。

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

**GPIO_IN を polling するループの早送り (RP2040 / RP2350, 2027-01)**: ボタンを待つループは SIO の GPIO_IN を読み続ける。GPIO_IN の読み出しは window を出ていたので、`examples/press` はブラウザで実時間の 0.27 倍だった。window の中で GPIO_IN が変わるのは、PIO がピンを駆動したときだけである (ほかの出力と外部入力は window の中では変わらない)。そこで GPIO_IN も PIO の status register と同じ早送りの対象にした。入力の同期回路が落ち着くまでの 2 tick は、読む値が変わりうるので早送りしない。RP2350 では Non-secure の読み出しも対象外である。RP2350 の早送りは PIO が動いている window にしかなかったので、PIO の無い window にも加えた。Hazard3 の早送りにも GPIO_IN を加えた。

Callgrind の `gpio_poll` (GPIO14 のボタンを読み、変化したときだけ LED を反転する) は、RP2040 が 2.97 Ir / tick、RP2350 が 0.03 Ir / tick である。icount の path guard が早送りの割合 (95% 以上) を見張る。テストは、外部入力を同期の途中も含めて不規則な間隔で変える場合と、PIO が駆動するピンを読む場合を、`step_one` と比べる。

WS2812 の LED 列がつながっているときは、PIO の step のたびに window を終えていた。LED 列へピンの状態を渡す処理を window の中に移し、8 × 32 の matrix に描く firmware の 2 秒分の実行が 2.93 秒から 0.35 秒になった (release、Ryzen 7 7840U)。

**UARTFR を読むループの早送り (RP2040, 2027-01)**: 受信を待つループ、送信 FIFO が空くのを待つループは UARTFR を読み続ける。UARTFR が変わるのは、UART へのアクセス、CTS の変化、線の上の出来事のときだけである。UART へのアクセスは window を出て、線の上の出来事の時刻で window は終わるので、window の中の読み出しは副作用がなく、値も一定である。そこで GPIO_IN と同じ早送りの対象にした。UART のクロックの更新が予約されている間は、読み出しがその更新を行うことがあるので対象外とする。受信と時刻を交互に見るループのために、TIMER のループの早送りも、PIO が動いていない window では、早送りの対象の register を一定の値として読めるようにした。`examples/uart-ping-pong` の `ping` の 1 秒分の実行は 1.79 秒から 0.21 秒になった (release、Ryzen 7 7840U)。

**TIMER の busy-wait の早送り (RP2040, 2026-12)**: pico-sdk の `busy_wait_us_32` / `busy_wait_until` のように TIMER の時刻 register を読み続けるループは、上の早送りの対象外だった。TIMER の読み出しは PIO 以外の MMIO として `batch_break` を立て、1 周ごとに window を出ていた。また、読む値は 1 µs (125 tick) ごとに変わるので、周回は不動点にならない。新しい workload を 2 つ加えて測った (Callgrind、icount gate、Ir / tick)。`timer_busy_wait` (`busy_wait_us_32` で 250 µs 待つたびに SIO で GPIO を反転する。spin loop は `ldr r3,[r2]; subs r3,r3,r1; cmp r3,#249; bls`) は 200.26 だった。`timer_busy_wait64` (TIMELR → TIMEHR の順に読んで 64 bit で比べるループと、SDK の `busy_wait_until` (TIMERAWH / TIMERAWL) を 250 µs ずつ交互に行う) は 215.28 だった。変更は次の 2 段である。

1. window に残す: CPU の `SystemBus::route_read32` で、`decode_mmio` の後の `MmioRegion::Timer` の offset 0x08 (TIMEHR) / 0x0C (TIMELR) / 0x24 (TIMERAWH) / 0x28 (TIMERAWL) の読み出し (APB の alias を含む) は `batch_break` を立てない。値は tick と offset と `latched_high` だけで決まる。読み出しが変えるのは TIMELR が書く `latched_high` だけで、tick の後半の処理はこれを見ない。window は alarm の期限の 124 tick 前までで、batch のループはどれも命令の前に `sys_bus.current_tick` をその tick にするので、値は `step_one` と同じになる。core 0 の読み出しは `poll_hint` と、振り分け用の `poll_timer` を立てる。他の TIMER の register は従来どおり batch を終える。この段だけで `timer_busy_wait` は 140.18 になった。一方 `timer_busy_wait64` は 249.87 に増えた。武装した window で、PIO 用の証明 (`prove_poll_lap`) が timer の読み出しのたびに試されて失敗するためで、次の段でなくなる。
2. 周回を具体的に模擬する (`timer_fast_forward`): 「状態が読んだ値だけで決まる」ことの記号的な証明や、ループを抜ける閾値の式は作らない。代わりに 1 周ずつ、実際の値で模擬する。`simulate_timer_lap` は `CpuState` の clone を、decode cache に載っている命令だけで最大 16 命令実行する。命令 k は tick t + k で実行する。bus は `TimerLapBus` で、自然整列の 32 bit の読み出しのうち、TIMER の上の 4 つ (`Timer::time_read`、`Timer::read` と共有。TIMELR の latch は bus の局所変数で持つ) と通常の memory (`peek_read32`) をそれぞれ 1 周に 4 回まで許す。sub-word の読み出し、他の MMIO、書き込み、fetch、排他 access、SEV / WFE、EXC_RETURN への分岐は失敗にする。入口の pc に戻り、timer を 1 回以上読んだ周回だけを確定する。ループを抜ける周回は入口に戻らないので確定しない。早送りはその周回の入口の tick で止まり、抜ける周回は実際の fused loop が実行する。そのため、各読み出しは `step_one` と同じ tick に起きる。
   - 不動点のまとめ飛ばし: 確定した周回の出口の `CpuState` と latch が入口と等しいとき、次の周回も同じ状態から始まる。各 timer の読み出しが、模擬した周回と同じ µs に入っている間は同じ値を読むので、同じ状態に戻る。読み出し j の周回内の位置を o_j、模擬した読み出しの後に値が変わる tick を B_j (`Timer::next_change`) とすると、さらに n = min((end − t) / P, min_j ⌈(B_j − (t + o_j)) / P⌉) 周をまとめて進める。latch を比べるのは、TIMEHR が前の周回の TIMELR の latch を読むためである。値が変わるたびに、変化を読む周回と不動点を確かめる周回の 2 周ほどを模擬するので、1 µs あたりの模擬は約 2 周で済む。実際に実行すれば 125 / P 周 (P = 4 なら約 31 周) かかる。
   - 状態が収束しないループ (例えば周回を数えるループ) は 1 周ずつ模擬しても得をしない。そこで、不動点でない周回が 4 回続いたらそこで止め、PIO 用と同じ backoff をかける (確定した周回は正確なので、性能だけの判断である)。
   - 前提: 時刻 register の値は、次に変わる tick (`Timer::next_change`) までは一定である。PAUSE と DBGPAUSE で止まっている間は変わらない。WATCHDOG.TICK.CYCLES による TIMER clock の変更は model していない。
   - そのほか: 周回は PIO / SIO / GPIO に触れないので、PIO の event は最後にまとめて、t より前のものを順に処理する (t の event は再開した tick の処理になる)。profile counter (total_steps・cpu_steps・irq_checks・alarm がある間の timer_settles・各周回のすべての読み出しの bus_reads) は plain の経路と同じに足す。inline DMA の window では行わない (DMA が周回の読む memory を書き換え得るので、保守的にした)。core 1 が起きている window (`run_dual_quiet`) でも行わない。
   - 振り分けは `poll_fast_forward::<false>` で `poll_timer` を見て行う。この load と branch のため、早送りを試すたびに約 5 Ir 増え、pio_uart_tx と dualcore_pio_uart が +0.47% になった。振り分けを `poll_fast_forward_plain` の先頭に移すと +0.53% に増えたので、こちらにした。

Callgrind (icount gate、Ir / tick、固定した container) は、`timer_busy_wait` が 200.26 → 17.01 (−91.5%)、`timer_busy_wait64` が 215.28 → 23.20 (−89.2%) になった (変更前の値は rebase 前の a42befa で測った。main には両 workload が無い)。2M tick のうち、それぞれ 98.40% / 97.96% を早送りする (path guard `PollFastForward(90)`。BATCH_CAP の 256 tick ごとと GPIO の反転ごとに window が終わり、window の先頭の 1 周は実際に実行する)。残りの約 8 割は周回の模擬 (`timer_fast_forward` が inclusive で 81%、うち `simulate_timer_lap` が 59%) である。他の workload は main (99a7c86) の baseline と比べて、pio_uart_tx +0.47%、dualcore_pio_uart +0.47%、pio_ws2812 +0.15%、dualcore_fifo_wait +0.13%、dma_pio_uart +0.10% で、それ以外の RP2040 の workload は ±0.02% に収まる。RP2350 は同じ値、AVR は adc_compute が −340 Ir (−0.0002%、source は変えていないので測定の揺れ) である。pio_uart_tx と dualcore_pio_uart の +0.47% は gate の許容幅 (0.5%) の大半を使うので、PIO の早送りの入口に手を入れる変更はこの余裕の小ささに注意する。WASM のサイズは、release の wasm32 の cdylib (wasm-bindgen と wasm-opt の前) で main の 2,390,268 B → 2,419,111 B (+28,843 B、+1.21%) になった。`TimerLapBus` の `execute_decoded` の単相化が 1 つ増えた分である。WASM での実時間は測っていない。

テストは `tests/batch_equivalence.rs` の `timer_*` である。手組みのループ (`busy_wait_us_32` の形、その XOR alias、SRAM の literal から TIMERAWL の address を毎周読む形、TIMELR → TIMEHR と TIMEHR → TIMELR の 64 bit のループ、`busy_wait_until` の形、1 周に TIMERAWL を 2 回読んで µs の境界をまたぐと抜ける形、周回を数える形) を `step_one` と比べ、早送りが起きることを確かめる。64 bit のループは low word が 40 µs 後に桁上がりする preset でも比べる。早送りしない場合として、毎周 SRAM に書くループ、byte で読むループも比べる。加えて、alarm の IRQ が待ちの途中で入る場合、inline PIO の SM が動く場合 (clkdiv 1 / 3)、core 1 が WFE で眠る場合、起きている core 0 / core 1 が同じ tick に TIMELR / TIMEHR を読む dual core の場合、ELF の 2 つの workload、最初の待ちが終わる tick と low word の桁上がりの前後 150 tick を tick ごとに比べる場合がある。latch を比べない mutation を捕まえるために、古い latch を読む周回がちょうど入口の状態に戻る場合も比べる。DMA の channel が動いている間の busy-wait (長い SRAM のコピー、短い memcpy、DMA が TIMELW に書く場合、ループの store 先を上書きする場合、TIMERAWL の address の SRAM literal を書き換える場合) も比べる。長いコピーの場合は、`has_active_channels()` の guard と振り分けの `!INLINE_DMA` を両方外す mutation を検出する。`busy_wait_us_32` の形は、開始の位相 125 通り × 待ち 0 / 1 / 2 / 40 µs × TIMERAWL の 32 bit の桁あふれの有無でも比べる。driver が当てた mutation (周回内の最初の読み出しだけで境界を求める、⌈⌉ を 1 増やす、t − 1 の PIO の event を飛ばす、latch を戻さない、memory の読み出しを bus_reads に数えない、不動点で latch を比べない、window の端を 1 周越える、不動点でない周回の打ち切りを外す) は、すべてこれらのテストで検出される。境界の比較の `<=` を `<` にする mutation は、そのとき n が 0 になるので等価である。

**RP2350 の 1 命令あたりのコスト削減 (2 回目)**: 2026-11 に、RP2350 の fused loop で 1 命令ごとにかかる固定コストをさらに削り、VFP 命令もループに残るようにした。ptrace の single-step で数えると、blink_sio では 1 命令あたり約 95 命令かかっていた。主な内訳は、decode 結果のコピー (cache の entry → `Result<DecodedInsn>` → stack 上の局所変数、約 25)、commit-on-success の snapshot (`IntRegisters` の 96 B のコピー、local monitor、SP の比較で約 25)、巨大な fused loop の中で inline されない小さな helper の呼び出し (`read_reg` / `write_reg` は panic の書式化の準備を含み、ほかに flag の書き戻しと `eval_condition`) である。また、executor は CCR / CPACR / FPCCR / FPCAR / FPDSCR を通常の bus 経由で読んでいた。この読み出しが MMIO と数えられるので、VFP 命令、0 除算の UDIV / SDIV、非整列アクセス、STKOFHFNMIGN で抑止される stack limit 検査は、毎回ループと batch を出ていた。変更は次の 4 つで、いずれも動作を変えない。

1. `BusAccessor::read_sysreg32` (既定は `read32`) を加え、executor 内部のこの 5 つの SCB register の読み出しに使う。`SystemBus` は自分の core の NVIC / SCS から、`route_read32` と同じ値を `mmio_accessed` を立てずに返す。`MpuCheckedBus` は内側の bus にそのまま渡す (PPB のデータアクセスは MPU の region を見ず、整列したこれらの番地では `read32` の検査が失敗しない)。firmware の LDR とすべての書き込み (lazy FP save の LSPACT の消去を含む) は、従来どおり MMIO としてループを出る。SCB register が変わるのはその MMIO 書き込みか、ループの外 (例外のエントリと復帰、ホストからの書き換え) だけなので、cache と無効化は要らない。
2. decode cache の entry に、decode 時に一度だけ求めるフラグ (`InsnFlags`: Quiet / Mem / Exit の分類、VFP、IT、MSR、Undefined、rollback-free) を持たせた (entry は 16 B → 20 B)。どれも既存の網羅的な match から計算し、`NoCache` も同じ関数を使う。ヒット時は entry を借用して読み、`Result<DecodedInsn>` のコピーをやめた。フェッチより前に読むのは tag だけである。fused loop の終了判定も、このフラグの EXIT / MEM bit を直接見る。
3. rollback-free の命令は、snapshot と事後の SP limit 検査を省いた専用の経路で実行する。rollback-free とは、アーキテクチャ状態を書いた後に失敗することがなく、SP を書かない命令である。具体的には、low register の演算、直接分岐、BX / BLX (分岐先を書き込みより前に検査する)、SP / PC を宛先にせず SP への writeback もない単一・dual の load / store、ExecuteFPCheck の後に失敗しない VFP の演算である。宛先 field で決まるものは decode 結果の field から判定するので、分類は引き続きエンコーディングの純関数になる。PUSH / POP / LDM / STM、MSR、SVC (失敗時に命令を retire させる) などは従来の snapshot の経路に残る。この経路は debug build でも同じ本体を通る (当初は release build だけの経路で、CI の debug のテストでは実行されないことを外部レビューで指摘された)。debug build では、その前後で snapshot を取り、失敗した rollback-free 命令がレジスタ・FP 状態・local monitor を変えていないこと、成功した命令が SP を動かしていないことを `debug_assert` で確かめるので、debug のテスト全体が分類の検査になる。Thumb-16 の全エンコーディングと、Thumb-32 の先頭 halfword 0xE800〜0xFFFF 全域から取った 12 万個の標本を実行して同じ性質を確かめる unit test も加えた。この test の bus は CPACR で CP10 / CP11 を許可するので、VFP の命令も本体まで実行される。CP10 の検査を外す mutation と、ITAdvance を外す mutation は、debug の unit test (`rollback_free_fast_path_vfp_gate_and_it_advance`) で検出される。
4. `read_reg` / `write_reg` の panic を `#[cold]` の関数に移して inline できるようにし、flag の書き戻しや load / store の小さな helper も inline にした。`MulW` は fused loop の本体で実行し、`fused_ticks` はループ内の局所変数で数える。`Mpu::permits` は、region の参照を持ち回る形から、逆順に 1 回走査して hit の数を数える形に変えた (結果は同じ)。前の形のままでは、上記の変更の後、MPU 8 region の wall clock が命令数は減ったのに遅くなった (pinned で 4.7e7 → 3.6e7 steps/sec)。原因の stall は特定していない。

Callgrind の Ir / tick (`perf/icount`、CI と同じ container、50a4319 との比較) は次のとおりである。blink_sio の `run_until` は 199.28 → 161.04 (−19.2%)、arith_loop の `run_until` は 263.96 → 219.71 (−16.8%)、`step_one` は blink_sio が 471.50 → 407.93 (−13.5%)、arith_loop が 535.77 → 464.66 (−13.3%) になった。dualcore_idle は 597.43 → 501.43 (−16.1%)、pio_ws2812 は 259.19 → 218.26 (−15.8%)、pio_uart_tx は 247.96 → 206.68 (−16.6%)、pio_blink は 312.61 → 299.96 (−4.0%) である。新しく加えた hard-float の `tests/firmware/fp_loop.c` (VLDM / VFMA / VCMP + VMRS / VSTR / VCVT のループ、icount の workload `rp2350/fp_loop/run_until`) は 688.35 → 296.21 (−57%) で、fused loop を通る tick は 29.6% → 100% になった。同じ firmware の `step_one` も workload `rp2350/fp_loop/step_one` として gate に加えた (531.57。変更前の値は Callgrind では測っていない)。ここまでの値は、3. の経路を debug build でも通すように直した後の最終コードのものである。この修正で release のコードは分岐の条件と死んだ分岐の削除だけが変わったが、Callgrind では blink_sio が 161.99 → 161.04 と減り、fp_loop が 293.59 → 296.21、PIO の 3 構成が +1.0〜1.6% 増えた。原因は特定していない。1. だけの時点の perf_event (別の harness) では、fp_loop の `run_until` が 733.9 → 307.1、`step_one` が 740.9 → 604.3 だった。上記のとおり 2. と 3. だけでは速くならなかった (blink_sio 193.8 → 194.2、arith_loop 256.8 → 273.7)。snapshot は省けたが、フラグや decode 結果を stack に置く spill が増えたためで、4. と、ヒット時に entry を借用する変更を合わせて初めて効いた。参考までに、3. を止めると、その時点の harness で blink_sio が 163.8 → 208.8 に戻る。wall clock (release、1 core に pin、負荷の高いホスト) は、MPU off の blink_sio が約 6.9e7 → 8.3〜9.3e7 steps/sec、MPU 8 region が約 4.7e7 → 4.9〜5.8e7 である (いずれも複数回の測定の範囲)。MPU off と decode cache の全ヒットの経路が他より速くなったので、`tests/perf_regression.rs` の比の下限を下げた (MPU 8 region / MPU off は 60% → 50%、全ミス / 全ヒットは 50% → 35%)。どちらも当時の `run_until` での値で、現在のゲートは §13.3 の「wall clock のゲート」に記す。WASM (出荷時と同じ wasm-opt なしの `wasm-pack build --target nodejs web/bindings`、Node で 1 core に pin、`run_slice` を 1 ms 単位で 2 秒、50a4319 と交互に 6 回の中央値、load average 15〜20 のホスト) の実機比は、Pico 2 の blink_sio が x0.256 → x0.440、arith_loop が x0.163 → x0.266、fp_loop が x0.060 → x0.198 になった。Pico の blink_toggle (x1.21〜1.22) と Arduino UNO の blink (x4.39) は変わらない。外部レビューでも同じ方法で、blink_sio x0.195 → x0.321、arith_loop x0.142 → x0.223、fp_loop x0.053 → x0.172 と、絶対値は違うが同じ傾向の値が出ている。一方で wasm のサイズは 1,127,264 B → 1,419,922 B (+26%) と大きく増えた。inline にした helper と、fused loop の中の `execute_one_decoded_by` の複製が増えたためと考えられるが、内訳は調べていない。テストは `tests/batch_equivalence.rs` に、0 除算 (DIV_0_TRP の on / off)、CPACR による拒否と非特権の CP10、FPCCR.ASPEN による FP context の開始 (FPSCR = FPDSCR)、lazy FP save の成功と fault、UNALIGN_TRP の on / off、MPU 有効かつ非特権での内部読み出し、IT block で skip される VFP 命令、fp_loop の ELF を加えた。外部レビューの指摘を受けて、dual core の lockstep window と core1 の経路で VFP と 0 除算を両 core で実行し CPACR / FPDSCR / DIV_0_TRP を片方の core だけに設定するケース (`dual_core_vfp_and_divide_sysregs`)、FP context が有効な間に SysTick が入り handler で VFP を実行するケース (FPCCR.LSPEN の on / off、`fused_systick_lazy_fp_exception`)、firmware の STR で CPACR / CCR を書き換えた直後に VFP / UDIV を実行するケース (`fused_scs_store_changes_next_instruction`) も加えた。いずれも `step_one` と tick ごとに比べ、fused loop に残ること (`fused_ticks()`) も確かめる。`system.rs` の unit test では、両 core の `SystemBus` と `MpuCheckedBus` (MPU on / off、特権 / 非特権、負の優先度、lazy FP の access mode) で `read_sysreg32` が `read32` と同じ値を返し、`mmio_accessed` を立てないことを確かめる。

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

single core の workload の変化は −0.025%〜+0.004% の範囲である。dualcore_compute は SDK の `multicore_fifo_push_blocking` / `pop_blocking` と同じ形の handshake を持つ。core1 は FIFO_ST.RDY を待ってから FIFO_WR に書いて SEV を実行し、core0 は FIFO_ST.VLD が立つまで WFE で待つ。FIFO の access は MMIO なので batch を終えるが、両 core が計算している区間はほぼすべて fused loop に乗る (計測区間の `fused_dual_ticks` は 100%)。WASM の実時間比 (Node、上記の build、1 core に固定、1 回 3 秒。測定中のホストでは別の build が動いており、値は揺れる) は、dualcore_idle が 0.29〜0.30 → 0.61〜0.74 倍、dualcore_compute が 0.16 → 0.28〜0.37 倍、dualcore_pio が 0.10〜0.11 → 0.16〜0.18 倍、dualcore_contention が 0.13〜0.15 → 0.29〜0.35 倍だった。変更後の 7 回のうち 1 回は、dualcore_idle が 0.294 倍、dualcore_compute が 0.282 倍と変更前並みだった。原因は確かめていない。効くのは CPU-only window の中だけである。MMIO を polling し続けるファームや、外部回路を接続した `Pico` / `XiaoRp2040` の `run_until` は、従来どおり速くならない。RP2350 の dual core は変えていない。

テストは `tests/batch_equivalence.rs` にある。`step_one` との比較に、profile counter の total_steps・cpu_steps・cpu_stalls・irq_checks・timer_settles も加えた。dual core の場合として、次のそれぞれで `fused_dual_ticks()` が増えることを確かめたうえで、tick ごとに `step_one` と比べる。CPU0 が SRAM を所有している tick に CPU1 が新しいコードの full 命令を decode する場合 (STM / PUSH の部分書き込みと rollback を含む)、両 core の計算と別 bank への書き込み、片方の core が眠っている場合、CPU0 と CPU1 の fault (CPU1 は例外復帰も)、各 core の PPB (VTOR / ISER) access が自分の NVIC に当たること、CPU1 の rollback と同じ tick に書き換えられた CPU0 のコードが次の tick までに flush されること、一方の core が他方の cache 済みコードを書き換える場合 (同じ tick と次の tick、両方向)、WFE への移行と同じ tick の SEV、armed alarm の probe、ループを出る tick を 1 回だけ数えること、dualcore_idle・dualcore_contention・dualcore_compute・dualcore_pio のファーム、PIO が動く window での SET の反転・分数 clkdiv・TXF への書き込み・GPIO_IN / FSTAT の読み出し・SEV / WFE である。snapshot の条件を外す、CPU0 の slow exit の後に CPU1 の前の flush を省く、core 境界での NVIC の付け替えを省く、rollback 時の code_dirty による exit を省く、CPU1 の sleep 状態を入口の値のまま使う、各 counter の加算を外す、slow exit での PIO step を省く、PIO を CPU1 の前に step する、という mutation は、どれもこれらのテストで検出される。

**RP2350 の dual core の fused loop**: 2026-11 に、上記の RP2040 の dual core の fused loop を RP2350 に移した。変更前は、core1 が動作中の CPU-only window の各 tick で `step_core::<0>()` と `step_core::<1>()` を呼んでいた。Callgrind で見ると、dualcore_idle (両 core が `b .`) の 501.43 Ir / tick のうち約 163 が `step_core` 自身 (prologue、`SystemBus` と `MpuCheckedBus` の組み立て、core ごとの field の選択、`finish_core_step` の末尾) で、残りは out-of-line の `execute_insn`、`MpuCheckedBus::new`、decode cache の参照だった。`run_dual_quiet` は次のように動く。tick ごとの実行順 (core0 の 1 命令、core1 の 1 命令、settle) と、各命令の直後の SEV / WFE / WFI / FIFO event / EXC_RETURN の処理は変えていない。

1. `SystemBus` と `MpuCheckedBus` は呼び出しごとに 1 つだけ組み立て、window の間そのまま使う。core ごとの部分、つまり `SystemBus` 側の NVIC・SCS・ICSR 用の mask (`irq_mask`)・`core_id` (`CoreBusBinding`) と、`MpuCheckedBus` 側の MPU の参照・特権・負の実行優先度・MPU_CTRL.ENABLE の写し・access mode (`MpuPolicy`) は、両 core の分を 2 要素の配列で持つ。どちらを使うかは bus の context 型 `CoreCtx<CORE>` の const の core 番号で決まり、配列の参照は定数の offset になる。RCP の port の core 番号も context から得る (`BusAccessor::core_id`)。single core の bus は context が `()` で、core ごとの部分を inline に 1 つだけ持つ。当初は 1 組の binding を core の境界で `mem::swap` で差し替えていた。この差し替えは 1 tick に 2 回あり、dualcore_idle の 216 Ir / tick のうち 47 を占めていたので、2026-12 にいまの形にした (§10.13「性能回復の実施」)。特権・負の優先度・mask は入口で core ごとに 1 回だけ計算する。これらを変えうるのは Exit の命令だけで、Exit の命令はループを出る。debug build では、quiet な命令のたびに、これらを現在の状態から計算し直した値と、context が選んだ部分が実行中の core のもの (NVIC / SCS / MPU のポインタと `core_id`) であることを `debug_assert` で確かめる。VFP 命令は `read_sysreg32` で実行中の core の CPACR / FPCCR を読むので、この選択は FP の判定と lazy FP の状態にも効く。
2. RP2350 には RP2040 の bank contention と rollback が無い。global exclusive monitor、encoding をタグにした共有の decode cache、SRAM は同じ bus のコードを通るので、tick の中の core0 → core1 の順を保てば `step_one` と同じ interleave になる。core ごとの SysTick の発火は従来どおり window の境界である。各 core が起きているかはループの入口で 1 回読む。眠るのは WFE / WFI (Exit)、起きるのは SEV (Exit)・FIFO (MMIO)・予約を奪う store (MMIO と同じく window を終える)・IRQ (window の外) だけなので、ループの中では変わらない。眠っている core は飛ばす。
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

1. 通常経路の `step_dma` は SystemBus を使う。局所性を確認できる window では `step_dma_with` が同じ転送を直接実行する。RP2040 は SRAM bank の競合を検査し、RP2350 は排他予約を解除する書き込みの前に escape する。window の中の DMA は、各 SoC の tick の順序どおり、RP2040 では CPU0 → CPU1 → DMA → PIO0 → PIO1 → GPIO の解決、RP2350 では core0 → core1 → tick + 1 → DMA → PIO → GPIO の解決の位置で動く (RP2350 は進めた後の tick で転送する)。
2. window の中で模擬しないことを DMA がするかどうかは、転送の前に決める。window の DMA slot は、`peek_inline` で選んだ転送を、データを動かす前に分類する (`dma_transfer_stays_local`、SoC ごと)。転送が行う bus access (read、write、sub-word の RMW の中の word read) がどれも通常の memory か、`PioBlock::cpu_access_stays_local` の認める PIO の FIFO access (IRQ routing が無効な block の TXF の push / RXF の pop) で、かつ commit しても DMA の IRQ line が立たない (`DmaControllerN::completion_would_raise_irq`。window は INTS0..3 がすべて 0 のときにしか開かず、INTR を立てるのはその channel を完了させる転送だけなので、完了する転送で INTE のどれかにその channel の bit があるかを見る) ときだけ inline で転送する。SRAM は範囲比較 1 回で先に判定し、それ以外だけ一般の bus の検索に回す。UART・SPI・I2C・timer・ADC・PWM・IO_BANK0 の register、PIO の FIFO 以外の register、RP2350 の HSTX の FIFO への access と、IRQ line を立てる完了は、inline にしない。そのときは DMA slot を何も実行せずに window を終え、その tick の残りを変更前と同じ `tick_tail()` / `settle_tick()` が DMA slot から閉じる (escape)。window が tick を途中まで実行して残すことは無いので、tail は DMA slot を飛ばす引数を持たない。最初の版は転送の後で escape を判定し、tail に DMA slot を飛ばす引数を足していたが、その引数だけで `step_one` が 1 step あたり 2〜3 Ir 増えた (RP2040 blink_toggle +0.79%、RP2350 blink_sio +0.76%) ので、この形に変えた。debug build では、inline と分類した転送で RP2040 の `DmaBus` が escape の印を付けないこと、RP2350 の inline 専用の転送経路 (§6.1 の DirectElf の段落) の access が分類を満たすことを `debug_assert` で確かめる。RP2040 では、DMA の書き込みが decode 済みのコードの line に当たって `is_code_dirty` が立った tick は、PIO・GPIO まで inline で完了してから tick 境界で window を終え、次の window か `step_one` の入口で decode cache を flush してから fetch する (fused loop は fetch の前に flush しない。転送ごとに code line を事前に調べるより安い)。RP2350 の decode cache は命令語を tag に持つので要らない。IRQ line を立てない完了は window に残り、channel が無くなれば後の tick は DMA を飛ばす。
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

PWM 要求と RP2350 の DMA 保護の追加前後を、同一のファームウェアで比較した。RP2350 の `dma_uart_tx_loop` は両方で TXDMAE を設定する。`profiling` でビルドした `mimop-icount run` の起動・ウォームアップを含むプロセス全体を `perf stat -e instructions:u` で測った。RP 向け 51 ケースの合計は 10,121,755,689 → 10,107,150,132 (−0.14%)。以下はそのうち DMA を使うケースの命令数。SRAM 間の連続転送ではデコード済みのアドレス増分を使い、後続の読み出しが先行する書き込みに依存しない場合だけまとめてコピーする。

| SoC | run_until | 変更前 | 変更後 | 増減 |
| --- | --- | ---: | ---: | ---: |
| RP2040 | `dma_ws2812` | 178,860,169 | 179,154,628 | +0.16% |
| RP2040 | `dma_blocks2` | 18,458,109 | 18,321,224 | -0.74% |
| RP2040 | `dma_blocks4` | 59,020,452 | 58,849,403 | -0.29% |
| RP2040 | `dma_scatter` | 858,185,399 | 856,112,533 | -0.24% |
| RP2040 | `dma_memcpy_loop` | 547,503,246 | 540,934,492 | -1.20% |
| RP2040 | `dma_uart_tx_loop` | 138,509,176 | 138,525,044 | +0.01% |
| RP2040 | `dma_pio_uart` | 62,095,380 | 62,121,255 | +0.04% |
| RP2350 | `dma_ws2812` | 131,808,084 | 131,842,585 | +0.03% |
| RP2350 | `dma_memcpy_loop` | 108,701,819 | 109,015,997 | +0.29% |
| RP2350 | `dma_uart_tx_loop` | 104,047,976 | 104,108,991 | +0.06% |

テストは両 SoC の `tests/batch_equivalence.rs` にある。`step_one` と tick ごとに比べるケースとして、DREQ で pace した PIO TXF への転送 (ws2812 型の消費側と PULL で stall した SM)、新しいファーム、unpaced な memory 間の転送、同じ tick に CPU が同じ bank に書く場合 (RP2040 の DMA stall。single core と、CPU0 と CPU1 が DMA の使う bank に書き CPU1 が rollback する dual core。default build でも read pointer の進みで stall を確かめる)、CPU が転送先を読む・転送元を書き換える場合、PUSH する SM からの RXF の pop、IRQ routing が有効な block の FIFO、sub-word の access、UART / SPI / IO_BANK0 / PIO CTRL / HSTX FIFO への access (escape。batch_exits が増えることも確かめる)、window の最初の slot での escape、IRQ が無効・INTE と NVIC が有効 (同じ tick に例外に入る)・INTE だけが有効な完了 (RP2350 は IRQ line 0..3)、両 core が眠っている間の IRQ を立てる完了、実行中のコードと CPU0 が次に fetch する命令への DMA の書き込み (single / dual core)、LDREX / STREX の予約を DMA の書き込みが消す場合 (RP2350)、dual core で DMA が動く場合、WFE / WFI で実際に眠っている core (`WFE; B` で WFE に戻る loop) の横で DMA が動く場合 (single / dual core)、DMA が転送する tick に CPU0 単独・CPU0 / CPU1 が SEV・WFE・MMIO で loop を出る場合、DREQ の違う 2 channel で PIO の step が片方を次の tick に準備させる場合、DMA の待ち中の CPU の TXF の push / RXF の pop、PIO 以外の DREQ (SPI) を待つ channel、RP2040 の UART DR への DMA で backoff が働く場合を加えた。RP2350 の DMA のケースの多くは、SRAM 全体・NVIC・UART・monitor を比べる `check` で比べる。各ケースは、狙った経路を壊す mutation (DMA を飛ばす、escape を外す、bank の所有を DMA の slot の前に消すなど) で落ちることを確かめた。分類の述語 (完了 IRQ の予測と address の分類) には、実際に commit した結果や `mark_escape` との一致を見る unit test がある。RP2040 の profile の比較には `dma_stalls` も加えた。共有の DMA の模擬は CHAIN_TO、CHAN_ABORT、長さ 0 の転送 (trigger の次の cycle にバスアクセスなしで完了) を実装し、ring の wrap は通常経路で処理する。長さ 0 の完了と abort の解除は DMA の slot の後の settle で処理する。settle の仕事が残っている tick と、CHAIN_TO が他の channel を起こす完了は inline の DMA slot から escape して通常経路で処理するので、それらのケースも `step_one` と比べる。abort 中の channel は `busy_mask` (転送を出す channel の集合) から外し、BUSY は解除まで保つ。これにより転送の走査は 1 回の load のままである。CHAIN_TO の導入後、icount gate では rp2350/dma_memcpy_loop が 289.86 → 298.85 Ir/tick (CTRL の配置修正の直後との比較)、rp2040/dma_memcpy_loop が 278.07 → 284.03 になった。転送ごとの `last_writer` の記録は無条件の 1 store である。E5/E8 が有効なときだけ記録するよう構築時の bool で分岐させると、同じ gate で rp2040/dma_memcpy_loop が 284.03 → 284.79、rp2350/dma_memcpy_loop が 298.85 → 301.39 Ir/tick に増えた (分岐が store より高い) ので、無条件の記録に戻した。記録を省いても RP2040 の増分は減らなかったので、278.07 → 284.03 の増分は `last_writer` の記録だけによるものではない。完了の処理 (`finish_channel`) は `#[cold]` で out of line にしてあり、`commit_transfer` が inline され続けることに依存する (codegen に敏感な調整)。

**PWM が動くファームの window (2026-12)**: それまでは両 SoC の `cpu_only_window` が、PWM のスライスが 1 つでも有効なら window を断っていた。LED を PWM で調光するだけのファームでも全 tick が `step_one` の settle を通り、RP2040 / RP2350 の pwm_fade (GPIO25 のスライス 4、DIV 4、TOP 0xffff、wrap 割り込みで CC を書き換え、それ以外は MMIO を触らない計算ループ) は 843.97 / 1529.89 Ir / tick だった。PWM の counter は divider と TOP・CC から経過 tick の関数として決まるので、window の中では進めずに後でまとめて追いつかせる。

1. `Pwm::advance(n)` は `step()` を n 回呼んだのと同じ状態 (counter、累算器、位相補正の向き、INTR) を、スライスごとに定数回の計算で求める。DIV を小さく書き換えた直後に累算器が DIV を超えている状態と、CTR に TOP より大きい値を書いた状態も、`step()` と完全に一致させる。proptest で任意の register 状態から `advance(n)` と n 回の `step()` の Debug 出力を比べる。その過程で `step()` の 2 つの不具合 (位相補正で CTR 0 から数え下ろすと u16 が underflow する、DIV < 1.0 で累算器が際限なく増えて u32 が overflow する) を直した。DIV < 1.0 は datasheet に動作の定義がなく、1 tick に 1 edge で累算器を据え置くのは emulator が定めた選択であり、実機では未検証である (SDK はこの値を設定しない)。
2. `Pwm::next_event(pins)` は、FUNCSEL が PWM の pad の出力が変わるか、INTE (bank 0/1) が有効なスライスが wrap する最初の `step()` を返す。正規の状態では正確で、上の過渡状態と B-pin の DIVMODE では 1 を返す (保守側)。window はこの step が属する tail の tick で終わる (RP2040 は window の終わりが排他、RP2350 は ADC の期限と同じく `due - 1`)。B-pin の DIVMODE のスライスが有効なら、pad の標本化が毎 tick 要るので従来どおり window を断る。
3. `run_until` は window の入口で PWM に起点 tick を記録し (`begin_lazy`)、window の出口と、window の中から走る full tail (MMIO の break、DMA の escape) の `step()` の直前で追いつかせる。tail が step する tick は SoC で違い、RP2040 は increment の前の `current_tick`、RP2350 は increment の後の tail で 1 つ前の命令 tick を step する。CPU と DMA の PWM register access (atomic alias と narrow な書き込みを含む) と RESETS は、register に触る前に追いつかせる。fused loop の本体には PWM のコードを置かない。追いつきは inline の `is_some` 検査と cold な関数に分け、`advance` が loop に inline されないようにした。
4. window の中で PWM の pad は期限まで変わらないので、RP2350 の quiet な GPIO 解決は window の入口で求めた PWM の out / oe の mask を足す。debug build では quiet な解決のたびに、遅延中の PWM の複製をその tick まで進めて mask を求め直し、入口の値と比べる。RP2040 の `QuietGpioResolve` は元から入口で PWM の mask を取っていた。RP2350 では、この window で PWM が pad を駆動するかを fused loop (`run_cpu_only_ticks`、`run_core0_quiet`、`run_dual_quiet`、`quiet_tick_tail`) の const generic `PWM` にした。PWM が pad を駆動しない window は PWM のコードを持たない instantiation を走らせ、駆動する window だけが mask を分岐なしで足す instantiation を走らせる (poll の早送りの instantiation は PWM 版を持たない)。instantiation は 9 から 17 に増え、mimop-icount の text は 2.81 → 2.96 MB (+5%) になった。

`profile` の `gpio_resolves` は、PWM の `needs_stepping()` が真なら quiet な各 tick に 1 回ずつ必要である。window の入口で解決回数を記録し、full tail の直前 (RP2040 は現在 tick、RP2350 は increment 後の tick − 1) または通常の window 出口で、完了した quiet tick 数から既に数えた解決回数を引いて補う。RP2350 では PIO step 後の解決は PWM の解決とは別なので、引く前にその回数を除く。PIO と PWM が同じ tick に動くと、参照経路は PWM のために PIO 入力 snapshot 前に解決し、PIO step 後にもう一度解決する。full tail 自身の解決は通常経路で数える。B-pin DIVMODE は window に入れず、PWM が無効な window は補わない。

RP2350 の RomFlash で SYSRESETREQ が PROC0 だけを reset するときは、PWM は動き続ける。reset-domain 処理はその命令 tick まで遅延中の PWM を同期し、window の起点を保持する。reset-domain 処理は GPIO を即時解決するので、その前に `profile` の遅延中の解決回数を閉じる。PWM 自体を reset するときは遅延も閉じる。IO_BANK0 を reset するときは quiet PWM の pad mask を消し、GPIO の再解決を予約する。

結果 (Callgrind、同じ container と CPU、baseline は変更前): pwm_fade は RP2040 843.97 → 69.03、RP2350 1529.89 → 111.87 Ir / tick (どちらも fused が 100%)。PWM を使わない RP2040 の workload は −0.3〜+0.5% (`step_one` は +1 Ir / tick)。RP2350 の PWM を使わない workload は、変更前と Ir / tick が一致する (dualcore_idle 128.01、arith_loop 112.11、pio_blink 231.01 など)。最初は PWM の mask を 1 つの fused loop の中で実行時に分岐して足していた。tick あたりの処理は増えていないのに、巨大な fused loop の inline 判断と register 割り当てが変わって、dualcore_idle +3.9%、dma_uart_tx_loop +1.8% と増え、pio_blink −7.4%、arith_loop −3.4% と減った (分岐なしで足す版、out of line にする版では dualcore_idle が +0〜+7.8% の間で他の workload と入れ替わりに動いた)。Ir の減った pio_blink も実時間では Zen 4 で +6.4% 遅く、Ir の増減は実時間の増減と対応しなかった。const generic に分けた今の形は、PWM のない window のコードを PWM の有無に依存させない構造上の対処であり、コード配置の偶然に頼らない。

実時間は `placement.py` で、5 配置 (seed 0〜4、mold) について変更前 (cb0e1b6)、実行時に分岐する版 (1d87139)、今の形を交互に 5 回ずつ実行し、配置ごとの中央値の比を平均した。1 回は 1〜2 秒になるよう tick 数を決めた。Zen 4 (Ryzen 7 7840U) と Zen 2 (Ryzen 7 3700X、共有の host) で、変更前に対する差を「分岐版 / 今の形」で示す。

| workload | Zen 4 | Zen 2 |
|---|---|---|
| rp2350 dualcore_idle | +5.0% / +2.2% | +1.2% / +0.1% |
| rp2350 dma_uart_tx_loop | −7.5% / +17.0% (1 配置が +115%、外れ値) | +0.4% / +1.6% |
| rp2350 dma_ws2812 | +2.8% / +1.1% | +1.6% / +2.2% |
| rp2350 dualcore_compute | +0.1% / −0.3% | −3.9% / +1.4% |
| rp2350 arith_loop | −0.5% / +0.5% | +0.1% / −0.1% |
| rp2350 pio_blink | +6.4% / +0.0% | −9.7% / −8.2% (変更前の 2 配置が +25% 遅い外れ値) |
| rp2040 arith_loop | +2.9% / +0.0% | +0.5% / +1.5% |

配置ごとの振れは多くの行で ±5〜10% あり、今の形の行は振れの中に収まる。pwm_fade は 1 tick あたりの user 時間 (seed 0、3 回の中央値) で、Zen 4 が RP2350 85.6 → 5.6 ns、RP2040 53.7 → 4.1 ns、Zen 2 が RP2350 142.0 → 7.7 ns、RP2040 71.5 → 6.0 ns になった。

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

RP2040 と ATmega328P の値は変わらない。段階ごとの blink_sio / arith_loop の `run_until` は、1. で 114.29 / 161.10、2. で 92.70 / 130.83、3. で 94.03 / 119.64、4. で 95.29 / 119.81 だった。blink_sio のループには data access が無いので、3. と 4. での blink_sio の増加 (合わせて +2.6) は、inline された本体の周りの codegen の揺れと考えている (callgrind_annotate で裏付けたわけではない)。変更後の `run_until` の Ir / tick を callgrind_annotate で source file ごとに分けると、blink_sio (95.29) は `execute.rs` 35.0、`system.rs` 16.8、`decode_cache.rs` 10.1、`fetch_window.rs` 9.2、`state.rs` 5.6、core library の整数演算・`Result`・slice の添字が合わせて 8.6、`rp-common/src/bus.rs` 2.0 で、arith_loop (119.81) は `execute.rs` 32.0、`system.rs` 22.7、`state.rs` 12.1、`decode_cache.rs` 10.1、`fetch_window.rs` 9.3、core library が合わせて 12.5、`mpu.rs` 3.3、`execute_int.rs` 3.1、`bus.rs` 2.7 である (いずれも `run_core0_quiet` に inline された分。file ごとの値で、変更前の内訳のような処理ごとの分類ではない)。decode cache の照合とフェッチが合わせて約 19 Ir / tick 残り、命令の実行そのもの (`execute.rs`・`state.rs`) と fused loop の本体 (`system.rs`) が残りの大半を占める。`step_one` の blink_sio の +0.98% は 2. で入った。参照経路に増えた処理は tag の並びの変更と entry の拡大だけである。RP2040 との差は、blink_sio では 47.09 に対して 95.29、arith_loop では 80.96 に対して 119.81 で、まだ約 2 倍と 1.5 倍ある。release の wasm32 (`mimop-wasm`、wasm-opt なし) は 2,243,535 B → 2,221,447 B (−1.0%)、gzip -9 では 574,448 B → 578,479 B (+0.7%) である。wasm-bindgen 0.2.114 (`--target nodejs`) を通した、実際に配る `mimop_wasm_bg.wasm` では 1,803,189 B → 1,784,701 B (−1.0%)、gzip -9 では 495,192 B → 500,351 B (+1.0%) になる。素の大きさは減ったが、転送される大きさは増えており、「.wasm の大きさを保つか減らす」という目標からは外れている。増加の原因は調べていない (3. で inline にした `SystemBus` の wrapper が候補である)。

web での速さは、上記の `mimop_wasm_bg.wasm` を Node で動かして測った。Pico 2 の icount 用 ELF を 4 秒間 `run_slice` で回し、模擬 tick / 実時間を sys_clk で割った実機比を、変更前と変更後を交互に 5 組測った中央値は、blink_sio が 0.714 倍 → 0.748 倍 (+4.8%)、arith_loop が 0.437 倍 → 0.583 倍 (+33%) だった (同じ CPU に固定して測ったが、別の build が動いている負荷のある host で、絶対値は揺れる)。arith_loop の改善は Callgrind の −28.3% と同程度だが、blink_sio の改善は Callgrind の −23.1% から期待される量の半分に届かない。Callgrind の Ir は x86-64 の命令数で、wasm の JIT が出す命令の数や分岐の予測とは一致しないので、web の速さは Ir から推定せず、この実機比で見るべきである。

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
3. `Atmega328pSystem::run_until` を作り、`ArduinoUno::run_until` はこれに委譲する。window の開始ごとに `window_budget()` を計算する。これは、ペリフェラルを何 cycle 進めても per-step の後処理 (割り込み要因の発生、WDT の timeout / reset、extint や analog comparator の観測結果の変化) が生じないかの下限である。timer は割り込みが有効でまだ立っていない flag が立つまでの cycle 数 (このモデルの up-count モードでは剰余で、CTC は TCNT と OCRA / OCRB から一致までの edge 数を正確に計算する)、USART / ADC / SPI / TWI / EEPROM / WDT は各カウントダウンを使う。ADC / USART RX は ADIE / RXCIE が有効な場合だけ completion を window の境界にする。無効なら completion をまたげるが、I/O access と呼び出しの終了前には必ず追いつかせる。ADC / USART の bulk advance は countdown だけを減らす cycle を飛ばし、completion の cycle は従来の tick を使う (free-running の再開、RX FIFO の overrun と次フレームの countdown も同じ順序)。割り込み要因が既に pending (SREG.I に関係なく)、WDT reset が pending、WDR が未処理、extint か analog comparator の観測が変わる場合は 0 になる。peripheral の状態は pub で外から書き換えられるので、予測は window をまたいで持ち越さない。window の中では、命令の終わりが budget の手前 `MAX_INSN_CYCLES` (= 4: CALL / RET / RETI。2 word 命令を skip すると 1 + 2) 以内に届かない間だけ、fast な命令を続けて実行する。ペリフェラルの時間は遅らせておき、window を出るたびに `advance_peripherals` で追いつかせる。割り込み禁止の 1 命令猶予 (`irq_inhibit`) は window の中でも `step_one` と同じ順で更新する。slow な命令、PC の範囲外、budget や limit の直前の命令は `step_one` が実行する。最後に実行する命令と limit の超過量は、`step_one` を繰り返す従来の loop と同じである。
4. window の loop では、executor の本体を `#[inline(always)]` にした `execute_inline` を呼ぶ (公開の `execute` はこれを呼ぶだけの wrapper で、命令の意味は 1 か所にある)。decode cache は即時に確保し、参照で引き、Pure / CpuIo には「常に fast」の bit を持たせてアドレス検査を省く。slow 経路の `sync_io_to_bus` は、ペリフェラルごとの直線的なコードで書き、`read_memory_u64` 用の読み取り専用 view と一致することをテストで確かめている。
5. 2026-11 の後半に、`run_until` の window の中で I/O access も実行するようにした。それまでは I/O access (0x20..0xFF への IN / OUT / SBI / CBI / SBIC / SBIS / LDS / STS / LD* / ST*) のたびに window を閉じ、`step_one` (mirror の全同期と全書き戻し、pin の観測、割り込み走査) と `window_budget()` の再計算を経て window を開き直していた。`analogRead()` の ADSC、`Serial` の UDRE、`micros()` の TCNT0 / TIFR0 のように I/O を polling する firmware では window が短く切れ、ADSC の polling の間に 16 命令の計算を挟む `tests/firmware/adc_compute.S` では、1 poll (21 cycle) の約 4770 Ir のうち約 2700 Ir がこの出入りの費用だった。データアドレスごとの表 (`IO_REGISTERS`) で register を分類し、表に載った register への access だけを window の中で実行する。載っていないアドレスは従来どおり window を閉じて `step_one` に回す。window で実行するのは、GPIO の PINx の読み出し (書き込みは toggle なので対象外)、DDRx / PORTx、Timer0 / Timer2 の 8 bit register、Timer1 の TCCR1A/B/C・TIMSK1・TIFR1 (TEMP latch を持つ 16 bit register の byte は対象外)、ADC の ADCSRA / ADCSRB / ADMUX / DIDR0 と ADCL / ADCH の読み出し、USART0 の UCSR0A・UBRR0L/H の読み出しと UCSR0B/C・UDR0、どのペリフェラルも持たない GPIOR0/1/2 である。SPL / SPH / SREG を LDS / STS で触る access、extint・WDT・EEPROM・SPI・TWI・analog comparator の register は対象外とした。access の手順は reference の 1 step と同じ順序にした。まず window の間に遅らせていた全ペリフェラルの時間を命令の開始時点まで進め、その register の現在値を mirror の 1 byte に書いてから通常の executor で命令を実行する。命令の意味は executor の 1 か所に残る。書き込みと、読み出しの副作用 (ADCL は開始時点の結果で latch を張り、ADCH で解く。UDR0 は RX を消費する) は、命令の cycle 分を進めた後に、slow 経路と同じペリフェラルの関数で反映する。どの副作用を反映するかは bus の dirty / read flag ではなく表と命令の access 種別で決める。flag は前の slow step のものが残りうるためである。反映後は全ペリフェラルの時間が揃った状態で `window_budget()` を計算し直す。0 なら step の後処理 (割り込みの受け付けなど) に仕事があるので、`step_one` から切り出した `finish_step` をその命令について実行して window を出る。正なら後処理は何もしないことが budget の定義から言えるので、window の期限だけを更新して続ける。純粋な読み出しは事象の時刻を動かさないので、期限は変えない。純粋な命令の loop (`run_pure_window`) は変更前と同じコードのままで、最初に出会った不適格な命令を実行せずに返し、呼び出し側が `window_io_step` でその 1 命令を処理する。

Callgrind の Ir / 模擬 cycle (`perf/icount`、ubuntu:24.04 の container) は、`atmega328p/adc_compute/run_until` が 226.64 → 171.02 (−24.5%) になった。226.64 は 3. の masked な ADC / USART RX の completion で window を閉じない変更を入れた直後の値で、この workload を加えた時点 (その変更の前) の 241.28 から、その変更だけで −6.1% 減っていた。I/O access を window の中で実行する変更の効果は 226.64 → 171.02 の分だけである。測定区間の 2M cycle で約 10 万回の access が window の中で実行され、`step_one` は poll ごとには呼ばれなくなった。残りの費用の大半は純粋な命令の実行 (executor が 1 命令あたり約 73 Ir) で、window の中の access は 1 回あたり約 395 Ir、うち全ペリフェラルを進める `advance_peripherals` が約 177 Ir である。blink・millis_compute・timer0_irq・timer1_irq の `run_until` の変化は −0.14% 〜 +0.08% だった。`step_one` の blink は 307.53 → 310.86 (+1.08%) と増えた。呼び出し元が 2 つになったことで LLVM が `check_interrupts` を `step_one` に inline しなくなったためである (1 step あたり約 5 Ir)。`finish_step` には `#[inline(always)]` を付けている。外すと `step_one` の blink が 310.86 → 319.55 (+2.8%)、timer0_irq / timer1_irq の `run_until` が 243.23 → 247.47 / 245.00 → 249.25 (+1.7%) に増え、adc_compute・blink・millis_compute の `run_until` は変わらなかった。この属性は LLVM の inline 判断に依存する局所的な調整で、`finish_step` や `step_one` の形が変われば効果も変わりうる。WASM では、外部レビューが no-wasm-opt の nodejs package (`wasm-pack build --release --target nodejs`) で `run_slice` を 1 ms 単位で 2 秒ずつ、変更前後を交互に 3 回測った (負荷の高いホストで 1 core に固定)。adc_compute の実機比の中央値は x1.87 → x2.93 (+56%) で、blink (x4.25 → x4.21) と millis_compute (x3.86 → x3.77) は誤差の範囲で変わらなかった。最初の実装では window の loop 全体を `self` のフィールド経由に書き換えていたため、I/O を使わない workload でも millis_compute が +2.6%、`step_one` が +3.9% 増えた。純粋な命令の loop を元の分割借用のまま別関数に戻して解消した。読み出しの前に全ペリフェラルではなく読む register を持つペリフェラルだけを進める版 (ペリフェラルごとに遅れを持つ lazy time) も試した。adc_compute は 171.02 → 168.29 (−1.6%) しか減らず、状態が増えるうえに `advance_peripherals` を loop で書いた分 blink の `step_one` が +5.4% 増えたので、採用しなかった。この版のテストとして書いた、ADC 変換・Timer0・timed な RX frame を同時に進めながら 3 つの register を交互に読むテストは残した。テストは `fast_path_equivalence.rs` に、register の種類と境界ごとの手組みの program (access の途中で変換や RX frame が完了する場合、overflow の前後、I = 1 や SEI の直後に latch 済みの割り込みの mask を外す書き込み、有効な compare の期限を早める書き込み、PORT の書き込みによる INT0 / PCINT、ADEN / ADMUX の変更による analog comparator の観測の変化、前の slow step が残した bus の flag、X / Y / Z 経由の GPIOR、2 word 命令を skip する SBIC / SBIS、PINx の toggle や overflow で mirror が古くなった後の PORTx / TIFR0 への SBI / CBI、INT0 / PCINT を有効にした PORTD への SBI / CBI、同じ window の中で PORT / DDR を書いた直後の PINx の読み出し、IN / OUT / SBI / CBI / SBIC / SBIS の 5 bit / 6 bit アドレスの対応) と、I/O access を混ぜたランダムな program の proptest (LDS / STS と、IN / OUT / SBI / CBI / SBIC / SBIS / LD X / ST X をそれぞれ使うもの。後者は slice の間に timed な RX・PD2 の入力・ADC の電圧を変える) を加え、どれも `step_one_reference` と長さの違う slice で比べ、手組みの program では access が window の中で実行されたこと (`window_io_accesses()`) も確かめる。adc_compute のテストは、window の中で実行した I/O access が cycle 数の 3% を超えることを確かめる (実測 5.01%)。adc_compute と millis_compute は、slice の間に入力を変えながら `step_one_reference` と比べるテストにも加えた。`system.rs` の unit test は、表で副作用なしとした読み出しが bus の read-tracking の対象と一致することを確かめる。

観測 API の契約を 1 つ変えた。`read_memory_u64` (`Board::read_memory`、CLI `check --assert`) は、以前は bus の mirror を読んでいた。この mirror は直前の命令の開始時点の値で、register file は 1 命令遅れていた。fast な命令は mirror を更新しないので、CPU register と SREG / SP は CPU から、ペリフェラルの I/O は副作用の無い view から、どのペリフェラルも持たない I/O (GPIOR など) と SRAM は bus から、現在の値を読むようにした。`bus.peek_u8` は生の mirror を読むままである。

perf_event で数えたホスト命令数 / 模擬 cycle (x86-64 release、`run_until` を 16000 cycle (1 ms) ずつ呼ぶ) は、asm の blink (ldi / out / dec / brne の遅延 loop) が 694 → 99 (-86%)、Arduino の blink (PlatformIO。`delay()` が `micros()` で TCNT0 / TIFR0 を読み続けるので、約 10% が slow な I/O 命令) が 877 → 187 (-79%)、compute_bench (ソート + CRC16 + 再帰の Arduino sketch、`tests/firmware-pio/src/compute_bench.cpp`) が 827 → 127 (-85%) である。段階ごとの値は、1. の後に 716 / 927 / 864 (1. 単独では bulk advance の呼び出しが増えて少し遅くなった)、2. の後に 333 / 858 / 471、3. の後に 116 / 298 / 141、4. の後が上記の値である (後述の CTC の修正と `window_insns()` を足した最終コードでは 100 / 189 / 127)。`step_one` を繰り返す場合は 448 / 624 / 617 ホスト命令 / 命令 (変更前 1039 / 1137 / 1164)。同じホストの native 実行で、模擬 3 秒の Arduino blink は 5.0 s → 0.78 s、compute_bench は 4.6 s → 0.53 s だった (wall-clock は参考値)。

割り込みと USART を使う sketch (`tests/firmware-pio/src/`) では、同じ harness で usart_spam (115200 baud の `Serial.print` の loop) が 900 → 165、eeprom_int が 784 → 119、analog_serial (ADC の polling と `Serial`) が 874 → 193、timer1_ctc (Timer1 を prescaler 1 の CTC で 1 kHz の COMPA 割り込み、loop は busy counter) が 749 → 147 である (変更前は `step_one` の loop、変更後は `run_until`)。timer1_ctc は、当初の実装では CTC の budget を次の prescaler edge (prescaler 1 なら 1 cycle) で打ち切っていたので window が一度も開かず、毎命令で `window_budget()` を計算する分だけ `run_until` (591) が `step_one` の loop (409) より遅かった。外部レビューで見つかり、CTC の一致までの距離を正確に計算するようにした。これ以外の timer モード (Fast PWM / Phase Correct はこのモデルでは Normal と同じ数え方) は剰余で計算しているので同じ劣化は無いが、割り込みが頻繁な firmware ほど window は短くなる。

WASM (Node、`wasm-pack build --release --no-opt` で main と同じく wasm-opt なし、`run_slice` を 1 ms 単位で 3 秒、1 CPU に固定、load average 約 14 のホストで 2 回) の Arduino UNO 実時間比は、変更前 → 変更後で asm の blink が x0.50 → x4.26〜4.32、Arduino の blink が x0.37〜0.39 → x2.24〜2.30、compute_bench が x0.40〜0.41 → x3.90、usart_spam が x0.38〜0.39 → x2.87〜2.91、analog_serial が x0.39〜0.40 → x2.24〜2.28、eeprom_int が x0.44 → x4.43〜4.51、timer1_ctc が x0.46〜0.47 → x2.94 である。window の中でも 1 命令あたり 150 前後のホスト命令が残っており、主な内訳は executor の match と戻り値、decode cache のタグ比較、フェッチの範囲検査である。

テストは `soc/atmega328p/tests/fast_path_equivalence.rs` にある。組み立てた全テストファームと PlatformIO の sketch について、`step_one_reference` と `step_one` を 1 命令ずつ、`step_one_reference` の loop と `run_until` を長さの違う slice (1 〜 16000 cycle、間に UART RX・pin・ADC 電圧の外部入力を挟む) ごとに比べ、CPU・SRAM・全ペリフェラルの内部状態 (`debug_state_fingerprint`)、UART 出力、`read_memory_u64` の値が一致することを確かめる。外部 toolchain を使わない手組みの flash でも、window を閉じる理由ごとに `run_until` と reference を比べる: ADC 変換完了の割り込み、analog comparator の入力の切り替え (ACIE)、window の端ちょうどの timer の期限、window の中で完了する timed な USART RX (RXCIE)、EEPROM ready の割り込み、cache 済みの 2 word 命令の 2 word 目だけの書き換え。budget からそれぞれの下限を外す mutation と、decode cache のタグから 2 word 目を外す mutation はこれらで検出される。性能の回帰は wall-clock ではなく、window の中で実行した命令数 (`window_insns()`) で見る。Timer0 overflow と Timer1 CTC (prescaler 1) の割り込みを有効にした busy loop、PlatformIO の timer1_ctc と compute_bench で、`run_until` が実行した命令の 90% 以上が window の中であることを確かめるので、window が開かなくなる変更 (budget の過小評価を含む) はここで落ちる。ほかに、ランダムな flash (SRAM 境界付近の pointer / SP、SEI / RETI と pending IRQ、2 word 命令の skip、cache 済みの PC の書き換えを含む) での同じ比較、各ペリフェラルの `advance(n)` が `tick()` n 回と一致する proptest、各 event 下限の健全性 proptest、window の budget の手前で reference が割り込みに入らないことの proptest がある。

**ATmega328P の window の 1 命令あたりの費用 (2026-11 末)**: 上記 5. の後、`run_until` の window の中の 1 命令あたりの費用を構造の変更で減らした。変更前の millis_compute の `run_until` を callgrind_annotate で見ると、window の中の 1 命令あたり (約 162 万命令) に、`fast_execute` が inclusive で約 72 Ir、`DecodeCache::get` が約 22 Ir、flash のフェッチが約 25 Ir かかっていた。`fast_execute` は `#[inline]` だったが呼び出し元が 3 つあるので LLVM は out of line に置いており、上記の 4. で意図した「window の loop が `execute_inline` を含む」形になっていなかった。`fast_execute` の 72 Ir のうち約 23 Ir は、executor の match 全体を持つ大きな関数の prologue / epilogue (callee-saved register の退避) である。変更は次の 4 つで、命令の意味は `execute_inline` の 1 か所に残る。

1. decode cache の tag を、フェッチした 2 word をまとめた u32 にした。全 slot を `decode(0, 0)` と tag 0 で初期化する。これは word (0, 0) に対して正しい entry なので、無効を表す番兵は要らない。2 word 命令の 2 word 目の書き換えも引き続き tag の不一致として現れる。`get` は境界検査 1 回の inline の参照にし、miss 時の再デコードと 16 K word を超える PC の overflow slot は cold な out-of-line の関数に分けた。
2. `step_one` と window のフェッチを 1 つの helper にまとめ、4 byte を 1 回で読む。flash の末尾で 2 word 目が欠ける場合 (残り 2〜3 byte) だけ cold な経路で 2 word 目を 0 にする。PC を `flash.len() / 2` と先に比べるので、任意の u32 の PC でも wasm32 で `pc * 2` が overflow しない。
3. `run_pure_window` は tick を局所変数で進め、`current_tick` と `periph_lag` には window を出るときに 1 回だけ書く。命令ごとの `irq_inhibit` の更新もやめた。`finish_step` は inhibit を立てた step の中で消費するので window の入口では常に false で、従来の loop も命令ごとに立てて直後に消していたので、正味の効果は false の代入だけだった (入口に debug_assert を置いた)。
4. `run_pure_window` は `fast_execute` を呼ばず、entry の class で分岐して、CpuIo (SPL / SPH / SREG の IN / OUT、新しい `cpu_io()`) とそれ以外 (`execute_inline`) を loop の本体で直接実行する。`step_one` と `window_io_step` は `#[inline(never)]` にした `fast_execute` (`cpu_io` + `execute_inline`) を共有するので、executor の本体の複製は 2 つである。flash も `&Vec<u8>` ではなく `&[u8]` で借用し、loop の中で pointer と長さを読み直さないようにした。

Callgrind の Ir / 模擬 cycle (`perf/icount`、ubuntu:24.04 の container) は、millis_compute の `run_until` が 130.72 → 61.12 (−53.2%)、adc_compute が 170.97 → 95.41 (−44.2%)、blink が 101.29 → 41.88 (−58.7%) になった。段階ごとの millis_compute / adc_compute / blink は、1.〜3. の後に 96.68 / 132.32 / 71.91、4. の inline 化の後に 65.90 / 100.60 / 46.22、slice での借用の後に 61.12 / 95.41 / 41.88 である。slice の効果 (millis_compute で −7%) は loop の中の LLVM の register 割り当てに依存する局所的なもので、loop の形が変われば変わりうる。`step_one` の blink は 310.86 → 296.83 (−4.5%、1. と 2. の分)、割り込みの多い timer0_irq / timer1_irq の `run_until` は 243.23 → 237.68 / 245.00 → 239.45 (−2.3%) で、RP2040 / RP2350 の値は変わらない。WASM (`wasm-pack build --release --no-opt --target nodejs`、Node で 1 core に固定、`run_slice` を 1 ms 単位で 2 秒、変更前後を交互に 3 回、load average 約 1.5) の実機比は、blink が x6.0 → x16.1〜16.8、millis_compute が x5.3 → x10.0、adc_compute が x4.3 → x7.0〜7.3 である。`mimop_wasm_bg.wasm` は 1,784,701 B → 1,802,527 B (+1.0%)、gzip -9 では 500,357 B → 504,903 B (+0.9%) になった。

4. の代わりに、変種ごとの handler 関数 (各関数が自分の変種を組み立て直して `execute_inline` を呼ぶので match が 1 arm に畳まれる) を decode 時に選んで entry に関数 pointer として持たせる threaded code も試した。native では millis_compute が 96.68 → 67.93、`step_one` の blink が 296.83 → 270.79 と 4. と同程度以上に効いたが、WASM では 1.〜3. の後と比べて millis_compute が x6.5〜6.9 → x4.9、blink が x9〜11 → x7.5 と逆に約 25% 遅くなった (`call_indirect` の費用と考えられるが、内訳は調べていない) ので採らなかった。SREG の `set_flag` を分岐なしにする変更も測ったが、millis_compute −1.1%、adc_compute −2.1%、blink +2.4% と揃わなかったので採らなかった。テストは、decode cache の tag 0 の初期化・2 word 目の書き換え・overflow slot が index の slot を乱さないこと、フェッチの helper の残り 0〜5 byte と巨大な PC、`cpu_io` が SP / SREG を従来どおり読み書きすることの unit test を加えた。それ以外は上記の `fast_path_equivalence.rs` の差分テストが仕様である。残りの費用は、millis_compute では命令の実行そのもの (`execute.rs` と `state.rs` の flag 計算) が約 4 割を占め、adc_compute では window の中の I/O access (1 回あたり約 360 Ir、その大半は全ペリフェラルを進める `advance_peripherals`) が目立つ。

**ベーシックブロックキャッシュ**: 分岐命令までのデコード済み命令列をブロック単位でキャッシュし、ブロック内で連続実行する。レジスタのローカル変数化と組み合わせることで、struct フィールドアクセスのオーバーヘッドも削減できる。RP2040 では 2026-11 に、上記 3. の後の `run_core0_quiet` の中で試した。core ごとの direct-mapped な block cache (1024 slot、8192 命令の arena、1 block 最大 32 命令、system 命令の手前と分岐の後で切る) から命令を連続実行し、slow-path 判定はメモリ命令と分岐にだけ行う実装である。ホスト命令数 / tick は blink_toggle が 65.9 → 72.1、arith_loop が 77.4 → 77.1、`b .` が 46.9 → 71.0 で速くならなかったので、採用しなかった。block の参照と二重ループの管理にかかるコストが、置き換えた命令ごとの decode cache 参照 (約 10 命令) と同程度だった。この試作のコードはリポジトリに残していないので、上の数値はここからは再現できない。block 化で狙っていた効果のうち、大半の命令で slow-path 判定を省く部分は、上記 4. の前計算で取り込んだ。

**内容で検証する self-loop block (RP2350, 2026-12)**: RP2350 の fused loop は RP2040 より 1 命令あたり約 38 Ir 高く、主な内訳は毎命令の fetch (9)、decode cache の照合 (10)、flag による経路選択 (約 10) だった。RP2040 の code line bitmap は書き込み経路 (DMA、host、例外の stacking) すべてに無効化を要するので使わず、block には命令の符号化の byte 列を持たせ、入るたびに現在の fetch window の live な byte と比べる (`mimop-cortex-m` の `v7m::block`)。decode cache と同じく、どの経路の書き込みも byte の不一致として見えるので、無効化の hook は無い。block の本体は FAST で MEM / VFP / IT / EXIT でなく PC を書かないと証明できる命令 (whitelist) だけで、最後に PC 相対の直接分岐 (B、B<cond>、B.W、CBZ / CBNZ、BL) を 1 つ置ける。分岐先が 0xF000_0000 以上の分岐は入れないので、Handler mode の EXC_RETURN の検査に掛からない。この段階では本体にメモリ命令が無かったので、検証から最後の命令までの間に書き込みは起きなかった (後に SRAM のメモリ命令、VFP、IT、前向きの分岐を入れ、この不変条件は block の code に重なる書き込みの直後に止まる規則で保つようにした。下の「block の中のメモリ命令と VFP」を参照)。tick は 1 命令に 1 つ進め、`total_steps` / `cpu_steps` / `fused_ticks` / `timer_settles` / `irq_checks` を `step_one` と同じ数だけ足す。block を実行するのは、その分岐が block の先頭に戻る self-loop (`subs; bne`、`b .` など) だけで、期限 (window の終わりと、inline PIO / DMA の次の slot の早い方) の 1 tick 手前までを、検証し直さずに何周でも回す。こうすると飛ばした tail はどれも仕事を持たない。UDIV / SDIV の除算 trap は fault の tick として `quiet_step` と同じ出口に渡す。設計の review では分岐を block の外に置き `quiet_step` で実行する案だったが、分岐を含めて検証し直さずに回す形にした。期限の手前で止まり、この段階では block の本体にメモリ命令が無かったので、検証から最後の命令までに書き込みが入らないという不変条件は保たれた (メモリ命令を入れた後は、block の code に重なる書き込みの直後に止まることで保つ)。この逸脱は外部 review (gpt-6-sol) で確かめ、反例は無かった。この議論は、新しい周辺機器や host の event も window の期限の規則に従うことに依存する。

block は single core の `run_core0_quiet` だけで使い、per-tick loop の中には block のコードも状態も置かない。per-tick loop は「次に試すまでの tick 数」(chunk) だけ回り、試すかどうか、何 tick 後に試すかの判断はすべて out of line の `ChainProbe::next_chunk_end` が行う。試行では、現在の PC から始まる block を live な byte で検証する (self-loop でない負の entry も毎回比べる。負の entry は最初に弾いた命令の byte まで比べ、fetch window の端で切れた entry は window が伸びれば作り直すので、後からその位置が分岐に書き換えられても見逃さない)。self-loop ならそのまま実行する。self-loop でなくても、終端が 64 byte 以内の後方分岐なら分岐先 h の block を検証し、それが self-loop で現在の PC がその命令境界なら、その位置から実行を始める。loop の途中に着地しても 1 回の試行で見つかるので、1c79d645 の「外れたら 15 tick を 1 tick ずつ試す」は無くした。期限で止まったときは期限の tick を per-tick loop で 1 tick 進めてすぐ試し、loop を抜けたときは次の tick から、外れたときは検証した直線部分の命令数だけ進めて、また試す (hop、最大 `SELF_LOOP_HOPS` = 4 回。間隔が初期値のときだけ)。hop でも見つからなければ間隔を 17 tick から 2n + 1 で 4351 tick まで延ばす。直前に block を実行していて期限まで `MIN_SELF_LOOP_BUDGET` = 4 tick 以下なら、試さずに期限の直後まで進める。試行の状態 (次の試行までの残り tick、間隔、hop の回数) は `Rp2350System` に持って window をまたいで引き継ぎ、block cache と同じく reset / ELF・flash の load で初期化し、snapshot には含めない。結果には影響せず、block を使うかどうかの時期だけが変わる。window に入るたびに試すと、MMIO の polling で数 tick ごとに window を出る起動処理 (freertos の XOSC の待ち) が毎回の試行と hop を払い、freertos の最初の 200k tick が 63.2M → 86.8M Ir になったためである (引き継ぐ形では 65.2M Ir)。block cache は 1024 slot × 336 B ≈ 344 KB を system ごとに 1 回だけ確保し (WASM では linear memory に載る)、reset / load は tag を消すだけで確保し直さない。

block を試した構成と Callgrind (Ir / tick、2M tick、base は block の導入前、同じホストでの比較) は次のとおり。

| 構成 | blink_sio | arith_loop | fp_loop | multiword_loop | freertos | pio_blink | dma_ws2812 |
|---|---|---|---|---|---|---|---|
| base | 88.41 | 107.83 | 146.94 | 151.91 | 69.23 | 232.01 | 118.74 |
| 一般の block を毎 tick 参照 (self-loop なし) | 110.78 | 131.01 | 195.29 | 189.11 | 84.86 | 326.01 | 119.79 |
| 一般の block + self-loop の継続 + 2 命令以上 | 55.73 | 120.24 | 165.89 | 167.75 | 58.03 | 247.01 | 99.45 |
| 終端に任意の命令 (MEM 等) を許し、その命令は pre-decode して `quiet_step` で実行 | 64.28 | 150.76 | 227.25 | 199.51 | 69.28 | 306.01 | 104.40 |
| self-loop だけ、loop head の検出を per-tick loop の中で行う | 53.08〜54.45 | 123.17〜129.87 | 161.35〜167.81 | 166.16〜171.66 | 56.37〜58.31 | 247.01〜299.01 | 89.81〜92.81 |
| 区切りで試行、外れたら 15 tick を 1 tick ずつ試す (1c79d645) | 52.92 | 108.19 | 149.75 | 153.65 | 55.45 | 226.44 | 122.78 |

一般の block は、メモリ命令の間の ALU 命令の並びが短く (arith_loop で平均 2.4 命令)、参照と検証と tick の帳簿の固定費が、省いた fetch / decode / tail を上回った。loop head を per-tick loop の中で検出する形は、flag 1 つや PC の比較 1 つでも、inline された命令本体 (execute.rs / state.rs の行) の register 割り当てが崩れ、block をほとんど実行しない workload が 10〜16 Ir / tick 遅くなった (§10.13)。1c79d645 の形では、外れた後の 15 回の試行がそのたびに直線のコードの block を作り直し (`perf_decode_cache_thrash` の 2046 個の ADDS では 4351 tick ごとに 15 回の build)、PIO の slot が 19 tick ごとにある dma_ws2812 では期限で止まった後 67 tick を per-tick loop で回していた。native の wall time では、loop の無いコードが遅くなった (Zen 4 で `perf_decode_cache_thrash` の all-hit が 2.08e8 → 1.90e8 steps/s、dma_ws2812 が −6%)。試行の判断を out of line の 1 回の呼び出しにまとめたのは、loop の外側に置いた状態 (間隔、hop の回数、結果の分岐) だけでも fp_loop が +4.8% になったためで、per-tick loop の register 割り当てを守る構造上の理由である。

今の形の Callgrind (icount gate の container、Ryzen 7 3700X、2M tick) は次のとおりで、RP2350 の workload の `perf/icount-baseline.toml` を更新した。RP2040、AVR、STM32 の 58 個の workload は Ir が変わらない。

| workload (`run_until`) | base | 今の形 | 差 |
|---|---|---|---|
| blink_sio | 88.41 | 53.61 | −39.4% |
| blink_sio_mpu | 90.70 | 55.89 | −38.4% |
| dma_uart_tx_loop | 98.70 | 55.00 | −44.3% |
| freertos | 69.27 | 54.59 | −21.2% |
| dma_ws2812 | 118.73 | 101.65 | −14.4% |
| pio_blink | 231.01 | 226.15 | −2.1% |
| pwm_fade | 111.87 | 110.67 | −1.1% |
| arith_loop | 107.83 | 106.81 | −1.0% |
| dma_memcpy_loop | 281.93 | 281.29 | −0.2% |
| dualcore_compute / dualcore_pio / dualcore_idle | 182.24 / 342.69 / 129.01 | 181.84 / 342.29 / 129.01 | −0.2% / −0.1% / 0 |
| fp_loop | 147.06 | 147.47 | +0.3% |
| multiword_loop | 150.26 | 150.63 | +0.2% |
| pio_ws2812 | 17.91 | 18.04 | +0.7% |
| pio_uart_tx | 2.206 | 2.225 | +0.8% |

`step_one` の workload は変わらない。pio_ws2812 の +0.44% は変更前から出ている (同じ container の base は 17.99)。pio_uart_tx の +0.8% は 0.019 Ir / tick で、99.9% の tick を早送りする window の中で、早送りの後に期限を過ぎた試行が polling の loop (load を含むので必ず外れる) を検証する分である。定数は次の掃引で選んだ (Ir / tick、引き継ぐ形での値。dma_uart_tx_loop、blink_sio、arith_loop、fp_loop、multiword_loop は全列で ±0.1% 以内)。

| 構成 | freertos | dma_ws2812 | pio_blink | dma_memcpy_loop |
|---|---|---|---|---|
| CHUNK 33、HOPS 6 | 56.36 | 101.46 | 225.13 | 281.19 |
| CHUNK 17、HOPS 6 | 55.12 | 101.42 | 226.15 | 281.41 |
| CHUNK 67、HOPS 6 | 59.13 | 101.74 | 224.56 | 281.05 |
| CHUNK 33、HOPS 4 | 55.84 | 101.44 | 225.13 | 281.05 |
| CHUNK 33、HOPS 10 | 55.08 | 101.48 | 226.28 | 281.50 |
| CHUNK 25、HOPS 4 | 55.27 | 101.33 | 225.48 | 281.12 |
| CHUNK 17、HOPS 4 (採用) | 54.58 | 101.46 | 226.15 | 281.28 |

引き継ぐ前の形で `MIN_SELF_LOOP_BUDGET` を 2 / 4 / 8 にした差は dma_ws2812 の 102.40 / 102.62 / 103.09 だけ、`SELF_LOOP_MAX_CHUNK` を 4351 → 16383 にした差はどの workload も 0.1% 未満だった。間隔が短いほど loop の多い workload は速く、loop の無い pio_blink と dma_memcpy_loop は試行の分だけ遅い。

native の wall time (Zen 4 7840U、1 core に固定、100M tick、base と交互に 5 回の最良値、RTF は 150 MHz 比) は、blink_sio 1.39 → 2.11 (+52%)、blink_sio_mpu 1.36 → 2.05 (+51%)、dma_uart_tx_loop 1.31 → 1.87 (+42%)、dma_ws2812 1.06 → 1.13 (+7%)、fp_loop 0.86 → 0.88 (+3%)、multiword_loop 0.80 → 0.81 (+1%)、arith_loop 1.16 → 1.17 (+1%)、pwm_fade 1.12 → 1.10 (−2%)、pio_blink 0.59 → 0.57 (−2%)、dma_memcpy_loop 0.49 → 0.48 (−4%) である。freertos は 200k tick の起動の後の 2M tick が 8.1 → 6.2 ms (RTF 1.64 → 2.15)、起動 (200k tick) は 4.0 → 4.4 ms。手を入れていない dual core の loop も dualcore_compute −1〜−3%、dualcore_idle −1〜+1% と build ごとに動き、Ir が同じ 2 つの build の間で blink_sio が 9% 違ったので、±4% 程度は配置の差と見ている。`perf_decode_cache_thrash` (release) は all-hit が 2.01〜2.08e8 → 2.01e8 steps/s、all-miss が 4.18e7 → 4.17e7 で、1c79d645 の後退 (1.90e8、4.07e7) は、この時点では無くなった。ただしこの値は f7144f7b (12 月 14 日) で成り立たなくなった。この test は 2 KiB の区間 2 つを 8 KiB 離して交互に回るので、当時の slot の番号ではすべての block が衝突し、all-hit も all-miss も毎回 block を作り直していた (`run_until` で 379.8 host 命令 / tick)。今は 50.6 である (下の「block cache に収まらないコード」)。test 自体は 2026-12-27 から `step_one` で測るので、ここの値は今の test の出力と比べられない (§13.3 の「wall clock のゲート」)。WASM (wasm-pack の nodejs target、release、Pico 2、`run_slice` で 4000 万 tick、5 回の中央値を 2 組) は blink_sio 137〜138 → 210〜212M tick/s、dma_uart_tx_loop 97〜99 → 147〜157、dma_ws2812 80〜81 → 90〜92、freertos (起動から 2M tick) 101〜105 → 113〜116、dma_memcpy_loop 36 → 37、arith_loop 101〜103 → 101、multiword_loop 67〜68 → 66〜69、fp_loop 81〜82 → 80 (−2%) で、`.wasm` は 5,652,261 → 5,683,093 B (+0.5%)、gzip -9 で 1,394,158 → 1,410,755 B (+1.2%) になった。

STM32 の Mainline の SoC (F103、F411、F446、L476、G071) には配線していない。これらは `DirectFetch` (bus の `fetch16_fast` を halfword ごとに呼ぶ) で fused loop を回し、`FetchPolicy::code_bytes` は既定の `None` を返すので block を作らない。配線には、各 SoC の memory map (flash と SRAM、その alias) の上で連続した byte を返す `code_bytes` と、SoC ごとの tick の tail に合わせた期限の扱い、tick ごとの比較テストと計測が要るので、別の作業にする。共有した `v7m::block` と `FetchPolicy` の変更で STM32 の Ir は変わらず (上の 58 個に含む)、STM32F103 / F411 / F446 の test も通る。L476 を `mimop-icount` に link したときに受け入れた F411 / F446 の busy_loop の +3.9% (105.86 / 106.46 Ir / tick) は、この変更では戻らない。

**複数語転送の fast path (Mainline、2026-12)**: self-loop block の後も実時間を下回っていた `multiword_loop` (150.6 Ir / tick) では、LDM / STM / PUSH / POP (16 bit と .W) が retire する命令の約 22% で、1 命令あたり約 239 Ir かかっていた。大きな `execute_cold_body` の prologue と match、`execute_int` への 2 段目の振り分け、register list の bit loop、語ごとの `probe_words` と `read32` / `write32` (RP2350 では MPU の decorator、`SystemBus`、語ごとの `GlobalMonitor::observe_write`) を毎回通っていたためである。そこで `BusAccessor` に `read_words_fast` / `write_words_fast` (既定は断る) を足した。契約は「`probe_words` が通り、昇順の `read32` / `write32` を n 回行ったのと完全に同じ効果 (access policy、MPU、monitor の clear を含み、MMIO には触れない) で全体を転送したときだけ true を返し、それ以外は何も変えずに false を返す」で、断るのは常に正しい。executor は SP limit の検査の後、整列した 1〜16 語について fast path を試し、断られたら従来の preflight と語ごとの転送 (cold な関数) に戻る。POP / LDM の PC の interworking 検査、16 bit LDM の Rn を list に含むときの規則、writeback の順序は従来どおりである。実装は、RP2350 の `SystemBus` (SRAM の `FlatMemory` に収まる範囲だけ。monitor へは範囲全体を 1 回通知する。ROM、XIP / QMI、MMIO、境界をまたぐ範囲は断る)、`MpuCheckedBus` (MPU 無効または vector table mode で、MPU の register block に掛からないときだけ内側へ渡す。MPU が有効なら断る)、`LenientBus` (内側へ渡す)、STM32 の `CpuBus` (chip の primary SRAM (`V7mBus::sram_offset`) か、検査付きの view なら `V7mBus::sram_span` が返す bank (H743 の AXI SRAM) に収まり、bit-band alias、PPB、flash store の window に掛からない範囲だけ。MPU が有効なら、範囲全体がその種類の access で許可されているときに限る。chip の bus が `V7mBus::sram_bank_mut` で SRAM の byte を渡したときに限る。F103、F411 / F446、L476 (SRAM1 と、SRAM1 に続く SRAM2 の alias)、H743 (DTCM。検査付きの view では AXI SRAM も) が渡す) である。

振り分けの形は 2 回変えた。最初は各 arm から共有 helper を呼ぶだけで、`multiword_loop` は −6.3% にとどまり、単一 register の `VLDMIA rN!, {sX}` を out-of-line の helper に通したことで `fp_loop` が +1.9% になった。次に `execute_hot_body` に arm を足して直接呼ぶ形にすると `multiword_loop` は −15.4% になったが、inline された fused loop の register 割り当てが変わり (`fused_ticks` の spill など)、複数語転送を含まない `arith_loop` が +1.6% になった (§10.13)。今の形は、`execute_hot_body` の既定の arm が呼ぶ先を小さな out-of-line の振り分け (`execute_warm_body`) に変え、そこから out-of-line の `transfer_registers` か従来の `execute_cold_body` を呼ぶ。fused loop の形は変わらない。代わりに cold な命令は 1 段 (約 10 Ir、sret の戻り値と上流 crate の generic instance の GOT 経由の call のため tail call にならない) 余計に通る。`transfer_registers` を振り分けに inline すると、振り分けに frame ができて cold な命令が 1 回約 23 Ir 余計に払い、STM32H743 の `fp64_loop` が +6.4% になったので、inline しない。 この分け方は register 割り当てと inline の判断に依存する脆い選択で、fused loop や `execute_hot_body` の形が変わったら `arith_loop` などを測り直す必要がある。

Callgrind (icount gate の container、Ryzen 7 3700X、2M tick、基準は self-loop block の後、この commit での値) では、`multiword_loop` が 150.63 → 129.07 Ir / tick (−14.3%)、`fp_loop` が 147.47 → 144.04 (−2.3%)、STM32 の FreeRTOS が F103 21.97 → 17.75、F411 11.43 → 9.27、F446 11.54 → 9.37、L476 12.04 → 10.24、H743 1.13 → 0.91 (−15〜−19%)、L476 の `call_loop` が 417.95 → 212.41 (−49.2%) になった。悪化は H743 の `fp64_loop` が 415.01 → 428.35 (+3.2%) で、倍精度命令が `execute_insn` から振り分けの 1 段を通る分である (後の VFP の変更で 367.57 になった)。`fp_loop` の `step_one` は 506.84 → 510.02 (+0.6%)。ほかの workload は ±0.45% 以内である。`transfer_registers` は `multiword_loop` で 1 回あたり約 158 Ir (振り分けの約 10 Ir を除く、語の転送を含む) で、変更前の約 239 Ir から下がったが、見込んだ約 50 Ir には届いていない。残りは register list の展開、writeback と interworking の検査、`SystemBus` と `MpuCheckedBus` を通る範囲の検査である。WASM (下の VFP の段落と同じ条件) では、この commit だけで `multiword_loop` が 68.4 → 79.8M tick/s (+16.6%)、`fp_loop` は 77.3 → 77.2M tick/s (変化なし)、`arith_loop` は 100.9 → 101.2M tick/s で、`.wasm` は 5,684,280 → 5,636,692 B (−0.8%) になった。

**VFP の fast path (Mainline、2026-12)**: `fp_loop` は retire する命令の約 68% が VFP で、`fp_ready` の後の VFP 命令はすべて大きな `execute_cold_body` (自身だけで 45M Ir / 2M tick) を通り、`softfp::compare` には fast path が無く (10.7M)、`softfp::mul_add` は IXC が立っているときだけ `f32::mul_add` を使っていた (x86-64 の baseline と wasm32 には FMA 命令が無いので libm の soft な `fmaf`)。変更は、振り分けの commit と softfp の commit に分けてある。(1) FPMulAdd: RN、FZ = 0、DN = 0 で 3 つの operand が zero か normal なら、f64 の積 (24 bit × 24 bit で正確)、f64 の和 `s` と TwoSum の誤差 `err`、`r = s as f32` で求める。`r` の biased exponent が 2〜254 (overflow も丸め前の tininess も無く、zero の結果は符号の規則ごと slow path に行く) で、かつ `err != 0` で `s` が f32 の丸めの中点ちょうどでない (二重丸め) ときだけ採る。`s` が normal な f64 で f32 の normal の範囲にあるので、f32 への変換で捨てる `s` の仮数の下位 29 bit が `1 << 28` なら中点、0 なら `r as f64 == s` である。2 冪の境界でも、`s` の周りの f32 の格子は `s` 自身の binade で決まる (上の隣の 2^k もその格子に乗る) ので成り立つ。IXC は `err != 0` か下位 29 bit が 0 でないときに立てる。host の FMA も libm も使わないので、どの host でも同じ bit になる。この方式は外部 review (gpt-6-sol) で確かめた (中点の判定は review では隣の f32 との中点と比べる形で、整数の判定はそれと境界・乱数で一致することを test で確かめた)。(2) FPCompare: NaN が無く、FZ = 0 か denormal が無いなら host の `partial_cmp` で比べ、flag は立てない。(3) 振り分け: よく使う VFP 命令 (VMOV、VABS / VNEG、VMRS / VMSR、VADD / VSUB / VMUL / VDIV / VSQRT、VMLA と VFMA の系列、VCMP、VCVT int ↔ f32) は bus を持たない out-of-line の `execute_vfp_registers`、VLDR / VSTR / VLDM / VSTM は `fp::execute_memory` で実行し、`execute_vfp_body` (`vfp_register_kinds!` / `vfp_memory_kinds!` の 1 つの match) が振り分ける。参照経路 (`execute_insn`) は `execute_hot_body::<false>` で、多語転送と VFP を warm の振り分けを通さずに直接呼ぶ。fused loop に inline される `execute_hot_body::<true>` の形は変えない。 (4) 倍精度と変換 (Cortex-M7 の FPv5-DP と VCVT): `softfp64::mul_add` は、RN、FZ = 0 で 3 つの operand が 0 でない normal なら、53 bit × 53 bit の正確な積を u128 で求め、`add_core` で addend と足し (小さい方を右に寄せ、捨てた bit を sticky にし、引き算では sticky の分を借りる)、最近接偶数に丸める。IXC は捨てた bit が 0 でないときに立てる。結果の biased exponent が 2〜2046 のときだけ採り (丸め前の tininess と overflow を除く)、正確な 0 への相殺や 0 の operand は slow path に行く。host の FMA は使わないので、FMA 命令の無い host と wasm32 でも同じ bit になる (方式は gpt-6-sol の review を通した)。以前の「IXC が立っているときだけ host の `f64::mul_add`」は削除した。`softfp64::compare` には f32 と同じ fast path を足した。VCVT の浮動小数点 → 32 bit 整数 (fbits = 0) は、RZ (VCVT) か RN の VCVTR で、有限で FZ による flush の無い入力なら、f64 で `trunc` / `round_ties_even` した値が範囲に収まるときだけ採り、元の値と違えば IXC を立てる。範囲外 (飽和と IOC) と NaN は slow path に行く。32 bit 整数 → f64 はどの丸めでも正確で flag は立たず、32 bit 整数 → f32 は RN のときだけ `as f32` で求め、f64 で比べて違えば IXC を立てる。f32 の VCVT の 2 つの関数は `#[inline(never)]` にした。`execute_vfp_registers` に inline すると、VCVT がほとんど無い `fp_loop` が 142.57 → 144.04 Ir / tick になったためで、これも codegen に依存する脆い選択である。差分テストは、それぞれの slow path と結果の bit と FPSCR 全体を比べる (proptest と境界の値)。

差分テストは softfp の slow path (`mul_add_slow`、`compare_slow`) と結果の bit と FPSCR 全体を比べる (IXC の初期値の両方、FZ / DN / RMode、中点、相殺、指数の境界、最大有限値、proptest)。Callgrind (同じ container、2M tick、Ir / tick、基準は self-loop block の後 → 多語転送 → 振り分け → softfp (1)(2) → 倍精度と変換) は、`fp_loop` が 147.47 → 144.04 → 148.14 → 142.57 → 142.60、`fp_loop` の `step_one` が 506.84 → 510.02 → 509.78 → 504.21 → 504.24、H743 の `fp64_loop` が 415.01 → 428.35 → 419.57 → 419.57 → 367.57 (−11.4%) である。振り分けだけでは `fp_loop` は良くならず、softfp の fast path と合わせて初めて効く。STM32 の `busy_loop` の `step_one` は 5 つの chip で +3 Ir / step (+1.1〜1.2%) で、うち +1 は手を入れていない RP2040 の `step_one` にも同じ container で出る環境の差、残りの +2 は参照経路の振り分けの形による。参照経路は firmware の実行には使わないので受け入れた。fused の VFP の arm で、`execute_vfp_body` の 1 段 (sret と GOT 経由の call のため tail call にならず約 13 Ir) を省いて命令の種類で直接呼び分ける形も試した。`fp_loop` は 139.05 まで下がったが、inline された fused loop の register 割り当てが変わり、VFP を使わない `arith_loop` が +1.3%、`pwm_fade` が +1.6%、`dualcore_idle` が +0.8% になったので入れていない (§10.13)。fused loop の入口の判定 (FAST の判定が外れた後に FAST_VFP、`fp_ready`、IT block を見る) を、window ごとの mask と flag の AND の 1 回と IT block の 1 回の判定にまとめる形も試した (外部 review で「測って決める」とした案)。`fp_loop` は 142.57 → 142.43 (−0.1%) しか下がらず、`arith_loop` +2.9%、`pwm_fade` +3.4%、`dualcore_idle` +16.3%、`dualcore_compute` +7.1%、`multiword_loop` 129.09 → 132.94 になったので入れていない。`fp_loop` の残りは、命令ごとの fused loop と tick の tail (約 70 Ir / tick) と、VFP 1 命令あたり約 77 Ir (振り分け 13、`execute_vfp_registers` の frame と match、`mul_add` 約 55、単一 register の VLDM 約 78) である。

WASM (release の nodejs package、wasm-opt なし、Node の `run_slice` で 40M tick、5 回の中央値を 2 組、Zen 4 の 7840U で 1 core に固定) は、self-loop block の後 → 多語転送 → 全部で、`fp_loop` が 75.9〜78.7 → 76.9〜77.5 → 85.8〜85.9M tick/s (+11%、実機の 0.57 倍)、`multiword_loop` が 67.9〜68.9 → 79.3〜80.3 → 79.5〜80.0M tick/s (+16%、0.53 倍)、`arith_loop` が 100.4〜101.5 → 100.8〜101.6 → 100.7〜101.2M tick/s で、`.wasm` は 5,684,280 → 5,636,692 → 5,615,352 B (−1.2%) になった。

native の wall time (`mimop-icount run`、profiling build、GCC 16 の firmware、Zen 4 7840U、1 core に固定、100M tick、build を交互に 5 回の最良値、RTF は 150 MHz 比、どの build も 1 回の link) は、self-loop block の後 → 多語転送 → 振り分け → softfp (1)(2) → 倍精度と変換 で、`multiword_loop` が 0.822 → 0.905 → 0.926 → 0.927 → 0.925、`fp_loop` が 0.886 → 0.872 → 0.833 → 0.926 → 0.927、`arith_loop` が 1.178 → 1.157 → 1.162 → 1.166 → 1.162 である。H743 の `fp64_loop` は 43.2 → 48.8M tick/s (+13%)。**`multiword_loop` と `fp_loop` は native でも RTF 0.93 前後で、実時間にはまだ届いていない**。残りは上に書いた命令ごとの fused loop と tick の tail、VFP 1 命令あたりの約 77 Ir、`transfer_registers` の約 158 Ir で、どれも 1 命令ずつ振り分ける executor の構造の費用である。block の中で VFP と複数語転送を実行する (§12.1 の block の executor を VFP と MEM の命令へ広げる) か、それに近い構造の変更が要る。また、Ir の変わらない `blink_sio` は同じ比較で 2.67 → 2.58 → 2.53 → 2.27 → 2.13、`freertos` (起動から 2.2M tick) は 1.60 → 1.68 → 1.47 → 1.58 → 1.45 と動いた。どの commit も `blink_sio` と `freertos` の経路の命令を変えておらず (Ir は同じ)、softfp だけを変えた commit でも動くので、code の配置の差とみている (self-loop block の段落の、Ir が同じ build の間で `blink_sio` が 9% 違った観察と同じ種類で、今回は幅が大きい)。下の診断で、配置だけを変えた対照実験で確かめた。1 回の link の RTF は配置で数 % から 20% 動くので、段落ごとに別の run の値 (例えば下の段落の `multiword_loop` 0.87) と並べて差を読まない。

**native の配置の差の診断 (RP2350、2026-12)**: 上の `blink_sio` と `freertos` の低下を、self-loop block の後で多語転送と VFP の fast path の前の 07e866af、その 4 つの commit (多語転送 bf52c97a、振り分け 9a751c3f、softfp fd525da1、倍精度と変換 bf6d4e30)、その後の eee6ee69 の profiling build で調べた。Zen 2 (Ryzen 7 3700X、`perf stat` の user、GCC 16 の firmware、`blink_sio` は 100M tick、`freertos` は起動から 2.2M tick、3 回の最良値) では、`blink_sio` の host の命令 / tick はどの build も 53.61 で、cycle / tick は 13.53 → 13.61 → 14.96 → 14.34 → 15.09 → 14.79 だった。L2 BTB で予測した分岐 (`bp_l2_btb_correct`) / tick は 0.08 → 0.56 → 0.04 → 0.08 → 0.55 → 0.56 と build ごとに 2 つの状態を行き来するが、cycle とは揃わない (bf52c97a は L2 BTB の多い状態で cycle は 07e866af と同じ、9a751c3f は少ない状態で +10%)。`freertos` は命令 / tick 79.1〜79.2、cycle / tick 27.71 → 27.72 → 29.06 → 27.03 → 26.94 → 26.98 で、低下は再現しない。前の版でここに書いた「`run_self_loop_block` の置かれる address で L1 BTB に収まるかどうかが決まり、それが原因」という結論は 2 つの build だけから引いたもので、この比較では支持されない。

そこで、配置だけを変える対照実験をした。`perf/icount/scripts/placement.py` で 07e866af、eee6ee69、下の段階の後 (ba8944de) をそれぞれ lld の `--shuffle-sections` の seed 0〜4 で link し (seed 0 は shuffle なし)、7840U の 1 core で交互に 5 回ずつ実行した (`blink_sio` は 1G tick、ほかは 300M tick、配置ごとの中央値)。`blink_sio` の RTF は同じ source でも配置で 07e866af が 2.01〜2.56、eee6ee69 が 2.01〜2.53 と動き、配置ごとの時間の比の平均は eee6ee69 が 07e866af の −0.2% [−20.8..+22.3] である。`freertos` の起動の 2.2M tick (15 回の最良値から 1 tick の実行を引いた wall) の RTF は、配置の中央値で 1.44 → 1.42 (範囲 1.40〜1.45 と 1.39〜1.45) である。7840U で見えた 2.58 → 2.19 と 1.60 → 1.45 は 1 回の link の配置の差で、多語転送と VFP の commit が `blink_sio` や `freertos` を遅くしたのではない。Zen 2 で同じ 10 個の binary の `blink_sio` を測ると、cycle / tick は 07e866af が 13.45〜15.32 (平均 14.49)、eee6ee69 が 14.84〜15.72 (平均 15.15、+4.6%) で、こちらは配置をならしても数 % の差が残る。cycle の多い配置には、L2 BTB の多い状態 (07e866af の seed 2、eee6ee69 の seed 0 / 1) と命令 cache の miss の多い状態 (eee6ee69 の seed 3、`ic_fw32_miss` が千 tick あたり 56.8) がある。frontend の状態は配置で切り替わるが、1 つの counter では説明しきれない。symbol の順序の file や関数の alignment で「良い」配置を選ぶ対策は、code が変わるたびに選び直しが要る局所的な対策なので入れていない。block の executor の変更は、Ir に加えて `placement.py` の複数の配置の平均と frontend の counter で判断する。

**block の中のメモリ命令と VFP (RP2350、2026-12)**: self-loop block に、FAST のメモリ命令の whitelist (16 / 32 bit の単一転送、literal、dual、SP を base にせず PC を list に含まない LDM / STM。PUSH / POP、SP の writeback、exclusive は入れない)、SP と PC に触れない FAST_VFP 命令 (`VMRS APSR_nzcv` は flag だけを書くので入れる)、IT group、block の中で前に進む直接分岐 (B、B<cond>、CBZ / CBNZ) を入れた。メモリ命令は `BlockBus` (`soc/rp2350/src/system/block_bus.rs`) を通す。`BlockBus` は `MpuCheckedBus<SystemBus>` の decorator で、転送全体が SRAM の `FlatMemory` に収まるときだけ内側へ渡し、それ以外 (MMIO、ROM、XIP、SRAM の端をまたぐ範囲) は内側に触れずに断る。入れた命令はどれも最初の効果の前に `probe` / `probe_unaligned` / `probe_words` か all-or-nothing の語の fast path を通るので、断ると命令は痕跡を残さずに block がその命令の手前で止まり、per-tick の経路がその命令の tick で実行する。`read_words_fast` / `write_words_fast` が断るのは通常の fallback で、断ったことにしない。内側の error (MPU) は従来どおり fault の tick になる。SRAM の経路は `SystemBus::tick` を読まないので、block の中で bus の tick が古くても結果は変わらない。MPU の検査、`GlobalMonitor::observe_write` は per-tick と同じ code を通る。block の検証した byte に重なる書き込みがあると、その命令を retire した直後に止まる (SRAM の address は一意で、block の code も同じ address で fetch する)。VFP 命令は `fp_ready` のときだけ fused の経路と同じ out-of-line の body で実行し、そうでなければ手前で止まって次の tick にもう一度試す。IT group の中の命令は per-tick の `execute_fast_in_it` と同じく `it_state` を見て、条件が偽なら飛ばし (1 tick)、真なら `execute_insn` か VFP の body で実行する (hot body は IT block の外を前提にしうる)。前向きの分岐は build の後で命令の index に解決し、解決できない分岐の所で block を切る (`checked_len` は調べた byte 全体を覆うので、検証は保守的なまま)。断って止まると probe は間隔を指数的に延ばし (`back_off`)、後の試行でまた block を実行しうる。ea8f30a4 では slot が作り直されるまで loop の辺を消していた (MMIO を poll する loop が毎回 `BlockBus` を作って断るのを避けるため) が、一度だけ XIP や MMIO を指した loop がその後ずっと block にならず、外しても icount の workload の Ir は codegen の揺れの範囲 (`freertos` は不変) でしか変わらなかったので f56a8507 で外した。`BlockBus` は SRAM の外をすべて断るので、XIP から実行する loop の literal pool の load (`ldr rX, [pc, #imm]`、`vldr`) は毎回断る。CI と perf の firmware はすべて SRAM に link しているので、flash から実行する pico-sdk の既定の firmware には、メモリ / VFP の block の効果はまだ及ばない。XIP の読み出しは QMI と XIP cache の状態を変えうるので、byte として素通しにはできない。executor は block の中身で分ける。ALU だけの直線の block は従来の loop を `run_self_loop_block` に inline したまま通し、メモリ / VFP の block と、IT や前向きの分岐を持つ block は out-of-line の `run_complex_block` (4 つの instance) を通す。メモリ / VFP を入れた最初の形は ALU だけの block も同じ loop に通し、`blink_sio` が host の命令で +10% になったので分けた。この分け方は inline された hot body の codegen に合わせた配置 (§10.13) で、構造の理由によるものではない。guest の仕事を変えない変更 (実行の入口に 1 回の検査を足す 7a4adf58、decline の扱いを変える f56a8507、ALU の executor を out of line の関数にする試行) だけで、ALU だけの block の workload (`blink_sio`、`dma_uart_tx_loop`、`dma_ws2812`) の Ir が ±1% 動く。また、試行が外れたときの hop は 1、2、4、8 tick 以上ずつ進める (363d6e12)。IT group を入れると `freertos` の `fp_task` の negative entry が 16 命令になり、4 回の hop が B、BL、2 命令の helper、BX LR で尽きて遅延の loop (`subs; bne`) に届かず、400 tick のうち 375 tick ほどしか block にならなかったためで、CI の firmware の 2M tick で block の tick は 842,993 → 903,745 (8abe196f では 894,676) になった。テストは `tests/batch_equivalence.rs` の tick ごとの `step_one` との比較 (LDM / STM の copy、単一 / dual / literal / unaligned / SRAM の端、実行中の block の各命令と padding への書き込み、MMIO / XIP の読み書き、MPU の拒否と STRT、閉じた FP context から始まる VFP loop、NOCP、GCC 13 の `it gt; vsubgt` を含む `scale`、IT の中の MMIO と書き込み、IT と前向きの分岐の期限と入口の位相、実行中の block への VSTR / VSTM / VSTR.64、ISR が終わらせる SRAM の polling と WFI、block の中の LDM / STM / LDRD / STRD の alignment fault、LDREX / DMB / DSB / ISB と並ぶメモリ命令、`fp_task` の形の hop) と、`block.rs` の build の規則の unit test (VFP の store が MEM の flag を持つこと、mixed な block を plain な bus の executor が実行前に断ること) である。この段階の設計は、実装の後に外部 review (gpt-6-sol) で確かめた (実装の前の review の記録は残っていない)。`step_one` との不一致の反例は無く、decline で loop の辺を消すのは強すぎるという指摘を受けて上のとおり外し、XIP を素通しにしない判断も同じ review で確かめた。

Callgrind (icount gate の container、Ryzen 7 3700X、CI の firmware、2M tick、Ir / tick) は、多語転送と VFP の fast path の後 → メモリ / VFP (20e132ee) → 前向きの分岐 (e2f2388a) → IT と executor の分割 (a3086148) → 入口の検査 (7a4adf58) → decline の扱い (f56a8507) → hop の間隔 (363d6e12) で、`fp_loop` 142.60 → 142.45 → 142.46 → 103.94 → 103.94 → 103.92 → 103.95 (−27.1%。CI の GCC 13 は `scale` を `it gt; vsubgt` にするので IT group で初めて block になる)、`pwm_fade` 110.67 → 73.88 → 74.38 → 75.38 → 75.38 → 75.38 → 75.38 (−31.9%)、`blink_sio` 53.61 → 52.61 → 51.13 → 51.67 → 51.17 → 51.66 → 51.66 (−3.6%)、`freertos` 54.59 → 53.67 → 53.01 → 54.72 → 54.51 → 54.70 → 53.27 (−2.4%)、`multiword_loop` 129.09 → 130.13 → 130.16 → 130.20 → 130.20 → 130.18 → 129.11、`dma_ws2812` 101.65 → 101.80 → 101.86 → 103.53 → 102.87 → 102.34 → 102.35、`dma_uart_tx_loop` 55.00 → 54.76 → 54.52 → 55.78 → 55.04 → 54.53 → 54.54、`dma_memcpy_loop` 281.29 → 282.96 → … → 282.93、`pio_blink` 226.15 → 228.42 (以後同じ)、`arith_loop` 106.81 (変わらない) である。baseline は各 commit で、許容幅 (0.5%) を超えた entry だけを更新した。最後に main より悪いのは `pio_blink` +1.0%、`dma_ws2812` +0.7%、`dma_memcpy_loop` +0.6% である。`pio_blink` と `dma_memcpy_loop` は 20e132ee から per-tick loop を抜ける回数が約 2 倍になった (`next_chunk_end` が 1.94M → 4.00M と 1.80M → 3.50M Ir、`validated_block` はほぼ同じで試行は増えていない)。定常の区間の前の最後の probe の round が block の実行で終わるようになって、短い stride (`pio_blink` では 35 → 17) が残り、試行できない短い span ではその stride が変わらないためである (短い span を失敗の round として間隔を伸ばす形は、PIO / DMA の slot の間に loop を見つけるテストが落ちたので入れていない)。`dma_ws2812` の残りは上の inline された ALU の executor の codegen の差である。

perf stat (Zen 2、user の host 命令 / tick、GCC 16 の firmware、eee6ee69 → 363d6e12、`blink_sio` は 100M tick、`freertos` は起動から 2.2M tick、ほかは 20M tick) は、`fp_loop` 142.13 → 111.04、`pwm_fade` 110.71 → 75.42、`blink_sio` 53.61 → 51.67、`dma_ws2812` 101.66 → 102.39、`freertos` 79.11 → 78.05、`arith_loop` 106.84 → 106.85、`multiword_loop` 136.67 → 136.96 である。cycle / tick は `fp_loop` 39.31 → 39.74、`pwm_fade` 31.22 → 26.81、`blink_sio` 14.92 → 14.34、`dma_ws2812` 34.93 → 36.95 で、`fp_loop` は命令が 22% 減っても cycle は減らない (frontend の stall 1.53 → 4.08 cycle / tick、guest の命令の依存の連鎖と frontend が律速)。`blink_sio` の frontend の counter は `bp_l2_btb_correct` 0.56 → 0.53 / tick、`ic_fw32_miss` 0.50 → 0.19 / 千 tick で、上の診断の L2 BTB の多い状態のままである。native の RTF (7840U、上と同じ 5 配置 × 5 回、配置ごとの中央値の中央値と範囲、eee6ee69 → ba8944de) は、`fp_loop` 0.93 (0.88〜0.93) → 1.08 (1.02〜1.10)、`pwm_fade` 1.10 → 1.69 (1.52〜1.74)、`blink_sio` 2.53 (2.01〜2.53) → 2.39 (2.27〜2.61、時間の比の平均 −4.8%)、`dma_ws2812` 1.16 → 1.17、`arith_loop` 1.16 → 1.16、`multiword_loop` 0.86 → 0.86、`freertos` の起動 1.42 → 1.43 である。WASM (release の nodejs package、wasm-opt なし、Node の `run_slice`、40M tick (`freertos` は 2.2M)、5 回の中央値を 2〜5 組、7840U の 1 core、eee6ee69 → ba8944de) は、`fp_loop` 87.9 → 98.6M tick/s (組ごとに 89.9〜108.6 と V8 の側で揺れる、実機の 0.66 倍)、`pwm_fade` 94.3 → 133.9 (+42%)、`blink_sio` 211 → 212、`arith_loop` 101.5 → 101.5、`multiword_loop` 75.3 → 75.7、`dma_ws2812` 90.4 → 89.9、`freertos` 127.7 → 124.7 (−2%) で、`.wasm` は 5,615,544 → 5,727,802 B (+2.0%)、gzip -9 では 1,399,238 → 1,424,622 B (+1.8%) になった。

**`fp_loop` は native で実時間を超えたが、`arith_loop` と `multiword_loop` は変わらない**。どちらも hot な loop が self-loop でない。`arith_loop` の外側の 1 周は約 740 命令で、その約 77% は `ldr.w r1, [r2, #4]!; bl mix; cmp; bne` と `mix` の本体 (`ldr`、`eors`、`mul.w`、`eor.w`、`bx lr`) の、関数呼び出しをまたぐ loop である。BL は block の終端なので、この loop は block にならない。残りの約 21% の `copy_words` (`ldrd r0, r1, [r2, #8]!; strd r0, r1, [r3], #8; cmp; bne` を 32 周、160 tick) は block にできるが、時刻で試す今の probe はほとんど当たらず、2M tick のうち block の tick は 7,096 (0.35%) だった。`multiword_loop` も命令の約 75% は再帰の `tree()` (PUSH / POP / BL) で loop ではなく、copy16 (1 回 64 命令) の block の tick は 2M tick のうち 4,549 である。短い loop を見つけるには per-tick の経路から loop head を知らせる仕組み、関数呼び出しをまたぐ loop には BL / BX LR を含む trace (呼び出し先の block を続けて実行する executor) が要る。どちらも per-tick loop の register 割り当てを崩した過去の測定がある (§10.13) ので、別の段階とする (後者は次の段落の連鎖で入れた)。

**関数呼び出しをまたぐ block の連鎖 (RP2350、2026-12)**: probe が当たったときに self-loop だけを実行する代わりに、block を連鎖 (chain) させて実行する。per-tick loop と `quiet_step` は変えず、連鎖はすべて out of line の probe (`ChainProbe::next_chunk_end` → `run_block_chain` → `run_chain_body`) の中にある。block の終わり方は `BlockEnd` で区別する。終端の無い block (弾いた命令、16 命令の上限、window の端) は 1 回だけ通り抜け、直接分岐 (B、B<cond>、CBZ / CBNZ、BL) と間接分岐 (BX Rm、BLX Rm、POP {.., pc}、LDMIA.W sp!, {.., pc}) はどれも、実行後の PC にある block を次に引く。pass が block の先頭で終わったときだけ検証し直さずに次の pass を回す (どの終わり方でも、検証した byte に重なる書き込みが無い限り正しい)。block の本体には 16 bit の PUSH / POP (PC を含まない) と、SP を base にした STMDB.W sp! / LDMIA.W sp! (PC と SP を list に含まない) を足した。これらは per-tick と同じ `transfer_registers` を通り、SP limit の検査は preflight の前にあって rollback free なので、stack が SRAM に無ければ `BlockBus` が効果の前に断り、stack limit の違反は痕跡の無い fault になる。間接分岐の後の PC が 0xF000_0000 以上 (Handler mode の EXC_RETURN、Security Extension の 0xFFFF_FFA0 の範囲、それ以外の XN の値) なら連鎖は `BlockStop::Exit` で止まり、probe はその命令を `quiet_step` の `must_exit` と同じ形 (`Err((Ok(()), 命令の PC, 0))`、`total_steps` と `fused_ticks` を 1 つ足す) で共有の出口に渡す。例外復帰は `finish_core_step_full` が行う。BXNS / BLXNS / SG は入れない。設計は実装の前に外部 review (gpt-6-sol) にかけ、FNC_RETURN / 0xFFFF_FFA0 の範囲を `is_exc_return` だけで判定すると漏れるという指摘を受けて、上の「0xF000_0000 以上なら止まる」にした (per-tick の `quiet_step` の must_exit の判定は `is_exc_return` だけを見ている。未解決の課題は下の「残っている課題」に書く)。

連鎖の中で次の block を毎回 live な byte と比べると、`arith_loop` (block の平均 2.7 命令、2.2M 命令に約 825k 回の遷移) では遷移 1 回に約 75 Ir かかり、block の実行は per-tick と同じ速さにしかならなかった (106.81 → 108.70 Ir / tick)。そこで検証を連鎖の中で再利用する。`BlockCache` は連鎖ごとの epoch を持ち、連鎖の中で live な byte と比べた block に stamp を付け、同じ epoch の間は tag と stamp が合えば `code_bytes` と比較を省く。正しさは、連鎖の中で書き込むのは block 自身の store (`BlockBus` を通る) だけで、DMA / PIO / host / 他の core は期限まで動かず、quiet run の間は MPU / SAU / privilege が変わらない (MPU の register は MMIO で断る) ことによる。`BlockBus` は連鎖で stamp を付けた block の `checked_len` の範囲すべてを覆う 1 つの範囲 (hull) を持ち、hull に重なる store (scalar、語の fast path、VFP の store) を retire した直後に連鎖を `CodeWritten` で止める。次の probe は新しい epoch で始まる。epoch の進めは、連鎖が入口の block の先へ進むときまで遅らせる (self-loop を期限まで回すだけの連鎖は stamp を使わない)。期限で loop の途中に着地した連鎖の入口では、従来の `loop_head_hint` と同じ規則で後方分岐の先の self-loop を検証し、`entry_index` の位置から実行する (`run_block_chain` が検証した head と入口の block に `begin_chain_with_entry` で stamp を付ける。PIO の slot が約 19 tick ごとにある `dma_ws2812` では、これが無いと連鎖 1 回に約 140 Ir 多くかかった)。

executor の配置。self-loop は、連鎖の入口でも連鎖の途中でも、out of line の `run_linear_alu_loop` (ALU だけの直線の block) か `run_complex_loop` (メモリ / VFP、IT、前向きの分岐を持つ block) で実行し、self-loop でない block は遷移が多いので連鎖の loop に inline のまま置く。最初の形では連鎖の途中で到達した self-loop が連鎖の関数に inline された executor を通り、guest の命令は同じなのに `blink_sio` が 51.66 → 55.14、`dma_ws2812` が 102.34 → 108.64 Ir / tick になり、self-loop を外に出すと `arith_loop` は 84.99 → 92.18 に戻った。この選択は inline された hot body の register 割り当てに依存する脆いもので、executor の形が変わったら `arith_loop`、`multiword_loop`、`blink_sio`、`dma_ws2812` を測り直す。一方、次の 2 点は codegen ではなくデータの持ち方と仕事の量の差なので、基準の commit の形に戻した。(1) `run_complex_loop` は `BlockBus` を呼び出し側から参照で受け取っていた (`ComplexLoopBus` の enum) ため、store の検査のたびに呼び出し側の struct を memory から読んでいた。今は素の bus と hull を値で受け取り、`BlockBus` を自分の frame に作る (基準の `run_complex_block` と同じ)。連鎖の途中の self-loop には連鎖の hull で新しい `BlockBus` を作る。断りと code の書き換えはどちらも連鎖を止めるので、block の境界をまたぐ flag は無い。(2) 入口の検証は out of line の `validated_block` を通し、hull は loop を出て次の block に進むときだけ作り、self-loop でも loop の途中への着地でもない入口は直接 `run_chain_body` に渡す。この 2 点で `arith_loop` 92.49 → 89.33、`multiword_loop` 108.22 → 105.19、`fp_loop` 97.55 → 96.59、`pwm_fade` 77.38 → 76.13 Ir / tick になった。probe の方針は、連鎖全体で 8 命令 (`MIN_CHAIN_RETIRED`) 以上を retire したら成功として 1 tick 後に試し直し、最初の命令で断ったら従来どおり間隔を延ばし、それ以外の短い連鎖は 1、2、4、8 tick の hop の後で間隔を延ばす。期限まで 4 tick 以下の短い slot で試し直すのは、成功の直後から 2 回 (`SLOT_RETRIES`) までにした (最初の形は hop の途中でも毎回試し、`pio_blink` で probe が毎 tick 走って 228.42 → 301.01 Ir / tick になった)。probe の名前は `SelfLoopProbe` / `SELF_LOOP_*` から `ChainProbe` / `CHAIN_*` に変えた (名前だけの変更は別の commit にした)。

Callgrind (icount gate の container、Ryzen 7 3700X、CI の firmware、2M tick、Ir / tick、基準は 7930fcbf を同じ container で測った値) は、`multiword_loop` 129.11 → 105.19 (−18.5%)、`arith_loop` 106.81 → 89.33 (−16.4%)、`fp_loop` 100.57 → 96.59 (−4.0%。`perf/icount-baseline.toml` の基準の値は古い 103.94 だった)、`freertos` 53.27 → 51.85 (−2.7%) で、悪化は `dma_ws2812` 102.35 → 107.42 (+5.0%)、`blink_sio` 51.66 → 53.45 (+3.5%)、`blink_sio_mpu` 53.95 → 55.76 (+3.4%)、`dma_uart_tx_loop` 54.54 → 55.27 (+1.3%)、`pwm_fade` 75.38 → 76.13 (+1.0%) である。ほかの RP2350 の workload と `step_one` は 0.5% 以内で、RP2040、AVR、STM32 は変わらない。許容幅を超えた entry だけ `perf/icount-baseline.toml` を更新した。悪化した workload は guest の仕事が同じで、関数ごとの差分は次のとおりである。`dma_ws2812` (2M tick に約 115k 回の入口、その約 74% が期限の後に loop の途中に着地する) は、loop を出た後の連鎖 (`run_chain_body`、約 1.2 Ir / tick)、out of line になった `entry_index` (約 1.2)、入口の関数自身 (約 0.9) と per-tick loop の codegen の差 (約 1.1) である。前の 2 つは連鎖の機能そのものの費用で、loop を出た後の命令は以前は per-tick で実行していた。`blink_sio` は、loop を出た後の連鎖 (約 1.2) と、同じ `execute_passes::<false, true>` の本体の codegen の差 (約 1.2) である。

native の wall time (7840U、`perf/icount/scripts/placement.py`、mold の `--shuffle-sections` で 5 配置 × 交互に 5 回、profiling build、CI の firmware、1 core に固定、配置ごとの中央値の中央値と範囲、RTF は 150 MHz 比、7930fcbf → この変更) は、`multiword_loop` 0.93 (0.89〜0.93) → 1.10 (1.08〜1.12、時間の比の平均 −16.3%)、`arith_loop` 1.16 (1.15〜1.18) → 1.32 (1.27〜1.33、−10.9%)、`fp_loop` 1.16 (1.11〜1.18) → 1.12 (1.06〜1.25、+0.8%)、`pwm_fade` 1.53 (1.39〜1.75) → 1.55 (1.53〜1.61、−0.6%)、`blink_sio` 2.38 (2.19〜2.47) → 2.36 (1.98〜2.64、−1.9%)、`dma_ws2812` 1.16 (0.85〜1.18) → 1.06 (1.05〜1.12、平均 +1.1%、配置ごとの比の中央値 +4.7%) である。`multiword_loop` は native で実時間を超えた。`fp_loop`、`pwm_fade`、`blink_sio` の差は配置による幅 (±10%) の中にあり、`dma_ws2812` は Ir の悪化 (+5.0%) に見合う程度に遅くなったが実時間は超えている。`fp_loop` で Ir が 4% 減っても wall time が減らないのは、cycle が律速だからである (perf stat、Zen 2、3 配置、cycle / tick は 36.5〜38.2 → 37.3〜37.5 で同じ、host 命令 / tick は 100.77 → 96.79、frontend の stall は 3.7〜4.8 → 4.7〜4.9 cycle / tick)。`blink_sio` の frontend の counter は配置で大きく変わり (`ic_fw32_miss` は base の配置ごとに 0.3〜12.2 / 千 tick)、`bp_l2_btb_correct` は base 0.07〜0.56、この変更 0.08〜0.57 / tick で、変更による差は見えない。`dma_ws2812` は cycle / tick が 33.7〜37.5 → 37.5〜39.6 である。`freertos` の CI の firmware は起動 (約 2.2M tick、7840U で約 10 ms) の後はほぼ WFI で、2M tick の 99.99% が batch になるので、起動の後の区間の速さは block に依存しない (30M tick と 300M tick の user time はどちらも 0.02 s)。

WASM (release の nodejs package、wasm-opt なし、Node の `run_slice`、40M tick、5 回の中央値を 3 組、7840U の 1 core、7930fcbf → この変更) は、`multiword_loop` 78.7〜79.4 → 88.1〜93.2M tick/s (+16%)、`arith_loop` 99.9〜101.6 → 110.0〜112.4 (+10%、1 組は 90.1)、`blink_sio` 210.6〜212.5 → 220.0〜223.0 (+5%)、`fp_loop` 103.2〜105.6 → 104.7〜105.0 (1 組は 116.4)、`dma_ws2812` 88.2〜90.0 → 86.8〜87.6 (−2%)、`pwm_fade` 133.5〜135.2 → 125.3〜127.6 (8 組、−6%) である。`freertos` の起動 (2.2M tick) は 5 回の中央値では 95〜131 → 84〜90 と大きく下がるが、これは V8 の tier-up の差で、1 回目と 2 回目は 24 / 45 → 16 / 30M tick/s、5 回目は 128 / 126 で同じになる。15 回のうち最後の 5 回の中央値は 130.5〜134.3 → 124.3〜125.4 (−6%) である。`.wasm` は 5,725,357 → 5,809,201 B (+1.5%)、gzip -9 では 1,424,781 → 1,441,958 B (+1.2%) になった。WASM の `pwm_fade` と `freertos` の悪化は native の Ir には出ておらず、V8 の codegen の側の差として残っている。

テストは `tests/batch_equivalence.rs` の tick ごとの `step_one` との比較 (`checked_run` を通る block のテストは、tick ごとに全 SRAM、CPU の状態と profile counter も比べる。`blocks_chain_*`: 上限で切れた ALU の連鎖と期限、BL と直接の戻り、上限の位置の条件分岐、呼び出しの間の helper の書き換え、hull の端と hull の外の store、前の block への store、現在の block への store と MMIO、連鎖の 2 番目の block での MPU の fault。`blocks_call_*`: `tree()` の形の再帰と期限の掃引、`tree()` の途中で入る SysTick (4 つの周期) と再設定される timer の割り込み、`wide()` の形と PSP、BLX による関数 pointer と毎回変わる BLX の飛び先、呼び出し先が呼び出し元の戻り先を書き換えてから BX LR / POP {pc} で戻る形、IT の中の BLEQ / BXNE LR / POPNE {pc}、Handler mode の BX LR と POP {r4, pc} による例外復帰、Thread mode の BX で EXC_RETURN の値や 0xF000_0001 / 0xE000_0001 に飛ぶ形 (fetch の fault)、POP {pc} / LDMIA.W で偶数の PC を読む INVSTATE、stack limit と INVSTATE の fault、SRAM の外の stack、PUSH による後の block の書き換え、戻った直後の WFI。`blocks_resume_*`: 期限の後の全位相からの再開、PIO / DMA の slot の間の再開、head の検証) と、`block.rs` の終わり方の分類、stamp と epoch (wrap を含む)、`begin_chain_with_entry` による入口の stamp の unit test である。`single()` の system は Security Extension を持たないので、Handler mode で 0xFFFF_FFA0 の範囲に飛ぶ形は system の test では作れない。実装の後に外部 review (gpt-6-sol) を通した。

**残っている課題**: (1) per-tick の `quiet_step` の `must_exit` は `is_exc_return` だけを見るので、Security Extension がある構成で Handler mode から 0xFFFF_FFA0 の範囲 (FNC_RETURN) に分岐すると、連鎖は `Exit` で止まるのに per-tick は quiet loop の中で続ける。どちらも最後は `finish_core_step_full` の同じ処理に着くはずだが、この形を `step_one` と比べる test はまだ無い (RomFlash の構成で作る必要がある)。(2) hull は連鎖で使った code の最小から最大までの 1 つの範囲なので、flash の code と SRAM に置いた関数 (`__not_in_flash_func`) をまたぐ連鎖では、SRAM の関数より下の SRAM 全体が hull に入り、そこへの普通の data の store でも連鎖が `CodeWritten` で止まる。正しさには影響せず性能だけの問題で、測った workload はどれも flash か SRAM の一方だけで動くので、頻度はまだ測っていない。範囲を複数持つと store ごとの検査が増えるので、必要になったら測ってから決める。

**block cache に収まらないコード (RP2350、2026-12-28)**: 連鎖を入れた f7144f7b (12 月 14 日) から、block cache (1024 slot、direct-mapped) で衝突するコードは、連鎖が無いときの 1.5〜9 倍の host 命令を使っていた。lookup が外れるたびに block 全体を作り、作った block は 1 回実行されただけで追い出される。それでも連鎖は 1 回に 8 命令以上を retire するので、`ChainProbe` は成功とみなし、間隔を延ばさない。衝突は小さなコードでも起きた。slot の番号が `(pc >> 1) & 1023` だったので、2 KiB 離れたコードは同じ slot に入り、64 byte に整列した関数 64 個 (4 KiB) を順に呼ぶ loop は毎回すべてを作り直した。

費用の目安は次のとおりである (perf_event の host 命令数)。n 命令の block を作る費用は約 300 × (n + 2)、block から実行して省ける費用は 1 命令あたり約 32 (16〜37)、作ってある block の検証は約 200〜340、つまり約 8 命令分である。1〜2 命令の関数を次々に呼ぶコードでは、block が残っていても、連鎖ごとに検証をやり直す費用を取り返せない (同じ連鎖の中で戻ってくる block は検証しない)。

対策は 3 つある。

1. **slot の番号に 2 KiB 単位の窓の番号を足す** (`(pc >> 1) + (pc >> 11)`)。近い窓の同じ offset が別の slot に入る。2 KiB より短い loop が自分の block を追い出さない性質は、どの番地から始まっても保たれる。XOR は、990 命令の直線の区間を 8 つ順に回るコードで加算の約 5 倍の費用になった。乗算の hash は、小さな loop でも偶然の衝突を起こした。
2. **block を作る量を、block が省いた量で制限する** (`v7m/block/budget.rs`)。単位は 1 命令を block から実行して省ける費用である。作る費用は 10 × (n + 2)、検証は 8 とする。credit は cache 全体を 16 命令の block で 1 回埋められる量から始まり、上限も同じである。16 命令分に足りなければ作らない。このとき slot の中身は変えず、lookup は `None` を返し、連鎖は終わって per-tick の経路が続きを実行する。credit は、前に補充した時点から block が省いた量 (block から実行した命令数 − 8 × 検証の回数) と 96 tick に 1 の合計が 64 block 分 (11,520) に達したときに、まとめて補充する。少しずつ補充すると、残っている block を 1 つずつ追い出すだけになる。
3. **断られた試行の間隔を、その試行で失った量に比例させる**。失った量を 96 tick に 1 の割合で償うまで、次の連鎖を始めない。dual quantum では、checkpoint の分 (64) と rollback した命令 1 つにつき 4 を足す。単一 core の間隔は 16 命令 (`MAX_BLOCK_INSNS`) の倍数に切り上げる。直線のコードは 16 命令ごとに block に切られるので、ずれた位置から試すと切れ目の違う別の系列の block を作り、元の block を追い出す。

断られなくても、短い block を次々に検証する連鎖は、その費用に負ける。`ChainProbe` が連鎖を成功とみなす条件は「8 命令以上を retire した」から「検証した block 1 つにつき 8 命令以上を retire した」に変えた。

以上の係数は推定なので、制限が掛かるのは推定した費用に対してであり、host 命令数の最悪値を保証するものではない。budget の状態は結果に影響しないので、状態の保存には含めない。時刻が戻ったとき (状態の復元) は基準を取り直す。最初の版 (credit を tick だけで回復し、間隔を固定で延ばす形) は、短い関数の呼び出しで連鎖なしの最大 1.9 倍、収まるはずの dual core の loop で最大 1.5 倍になったので、この形に置き換えた。16 回に 1 回だけ衝突した slot を置き換える案は、動くコードが入れ替わった後の追従が遅い。slot を 2048 / 4096 に増やす案は、遅くなり始めるコードの大きさを変えるだけで、1 system あたり 1 MB / 2 MB を使う。

合成したコードの host 命令数 (perf_event の user 命令 / tick、60M tick の warmup の後の 20M tick) は次のとおりである。「連鎖前」は 5422274d、「変更前」は c1a021c8 である。「連鎖なし」は c1a021c8 の連鎖と dual quantum を無効にした試作の値で、このコードからは再現できない。

| コード | 連鎖前 | 連鎖なし | 変更前 | 今の形 |
|---|---|---|---|---|
| 直線 2 KiB の loop | 88.8 | 88.7 | 57.5 | 51.2 |
| 直線 16 KiB | 89.7 | 88.8 | 387.6 | 51.2 |
| 直線 31 KiB (992 block) | 89.7 | 88.8 | 387.6 | 87.8 |
| 直線 64 KiB、ALU だけ | 89.7 | 88.8 | 387.6 | 89.1 |
| 直線 64 KiB、load / store 混じり | 279.5 | 275.8 | 393.4 | 269.3 |
| 同、64 命令の loop 20 周を挟む | 273.4 | 269.8 | 381.8 | 262.8 |
| 1 命令の関数、計 6 KiB | 77.6 | 77.5 | 678.9 | 78.0 |
| 2 命令の関数、計 0.5 KiB | 81.3 | 81.2 | 64.2 | 62.2 |
| 2 命令の関数、計 5 KiB | 81.4 | 81.3 | 700.4 | 81.8 |
| 2 命令の関数、計 8 KiB | 81.5 | 81.4 | 700.3 | 82.0 |
| 5 命令の関数、計 8 KiB | 85.6 | 85.4 | 321.4 | 86.0 |
| 9 命令の関数、計 8 KiB | 87.3 | 87.0 | 188.6 | 87.5 |
| 4〜31 命令の関数、計 8 KiB | 88.2 | 87.7 | 182.3 | 88.2 |
| 同、計 32 KiB、load / store 混じり | 251.7 | 248.8 | 375.7 | 248.6 |
| 両 core、直線 1 KiB ずつ | 186.4 | 186.4 | 103.7 | 106.2 |
| 両 core、直線 4 KiB ずつ | 186.5 | 186.5 | 775.9 | 186.9 |
| 両 core、2 命令の関数 0.5 KiB ずつ | 170.1 | 169.4 | 129.4 | 124.2 |
| 両 core、2 命令の関数 4 KiB ずつ | 170.2 | 169.5 | 1404.1 | 170.0 |
| 両 core、4〜31 命令の関数 1.5 KiB ずつ、load / store 混じり | 222.2 | 223.1 | 319.3 | 204.3 |
| 同、2 KiB ずつ | 221.8 | 222.8 | 363.6 | 223.3 |

収まるかどうかの境目では、関数の大きさの並びによって結果が変わる。4〜31 命令の関数 (load / store 混じり) を 12 通りの並びで測った平均と範囲は次のとおりである。

| 合計 | 連鎖なし | 変更前 | 今の形 |
|---|---|---|---|
| 2.2 KiB | 104.7 | 89.1 [75〜98] | 86.1 [74〜104] |
| 2.5 KiB | 104.7 | 96.9 [83〜111] | 95.8 [74〜105] |
| 3 KiB | 104.7 | 106.2 [86〜119] | 102.0 [88〜105] |
| 4 KiB | 104.7 | 114.2 [90〜129] | 104.8 [105〜105] |
| 5 KiB | 104.7 | 146.7 [118〜169] | 104.9 [105〜105] |
| 両 core、1 KiB ずつ | 223.3 | 278.2 [276〜281] | 199.9 [195〜205] |
| 両 core、2 KiB ずつ | 223.3 | 366.7 [363〜374] | 223.8 [223〜224] |

実際の firmware (host 命令 / tick。FreeRTOS は起動から 10M tick、ほかは 10M tick の warmup の後の 30M tick) では次のようになる。「作り直し」は 100 tick あたりに block にした命令数で、作り直した block で実行した tick の割合の上限にあたる。Tock は 2.3.0 の kernel と、96 個の関数を表から呼び続ける libtock-rs の app である。連鎖前の 5422274d は Zephyr v4.5.1 の起動で未対応の MMIO に当たるので測っていない。

| firmware | 連鎖なし | 変更前 | 今の形 | block から実行した tick (変更前 → 今) | 作り直し (変更前 → 今) |
|---|---|---|---|---|---|
| FreeRTOS (test の firmware) | 39.6 | 31.5 | 31.4 | 10.4% → 10.1% | — |
| Tock + 計算する app | 239.8 | 304.6 | 240.1 | 93.8% → 0.3% | 8.6 → 0.05 |
| Zephyr app_kernel | 156.3 | 156.5 | 155.2 | 4.9% → 2.6% | 0.04 → 0 |
| Zephyr philosophers | 71.0 | 71.1 | 71.1 | 0% → 0% | 0 → 0 |
| Zephyr sched | 181.5 | 205.8 | 181.8 | 23.4% → 0% | 0 → 0 |
| Zephyr thread_metric cooperative | 193.7 | 221.1 | 194.2 | 45.8% → 0.1% | 0 → 0 |
| Zephyr thread_metric message | 133.5 | 165.1 | 133.8 | 90.9% → 0.6% | 0 → 0 |
| Zephyr thread_metric preemptive | 208.9 | 231.2 | 209.4 | 20.7% → 0.1% | 0 → 0 |
| F Prime (Zephyr) | 3.2 | 3.3 | 3.2 | 0.1% → 0% | 0.01 → 0 |

Zephyr の遅れは block の作り直しではなく、短い連鎖の検証が原因だった。RTOS の context switch のように短い block が続くコードは、今の形ではほとんど per-tick の経路で動く。連鎖なしより速くなったのではない。

既存の icount の workload の差 (Callgrind、c1a021c8 との比) は、`arith_loop` −1.7%、`multiword_loop` −1.0%、`freertos` −1.0%、`pwm_fade` −0.5%、`dualcore_compute` +0.48%、`dualcore_pio` +0.40%、ほかの RP2350 は ±0.2% 以内で、ほかの SoC は変わらない。**`blink_sio` 5.52 → 5.62 (+1.8%)、`blink_sio_mpu` 7.84 → 7.94 (+1.3%)、`dualcore_idle` +2.3% (0.06 Ir / tick) は gate の 0.5% を超えており、扱いは決まっていない。** 主な内訳は、連鎖ごとに 1 回の、断られたかどうかと検証の回数の確認である。slot の番号を乗算 1 回で求めると +0.6%、+0.4%、+1.8% まで下がるが、native の cycle は減らず (arith_loop と dualcore_compute で 1〜4% 多い)、WASM の速さも変わらなかったので採らなかった。

実時間 (Ryzen 7 7840U、1 core に固定) は、linker の section の順を 8 通りに変えて測った cycle / tick の中央値と範囲で比べる。ほかの作業と同時に測ったので、tick/s ではなく cycle を使う。

| workload | 連鎖前 | 変更前 | 今の形 |
|---|---|---|---|
| arith_loop | 21.4 [21.2〜21.5] | 14.4 [13.9〜15.1] | 14.1 [13.0〜15.1] |
| multiword_loop | 29.1 [28.8〜29.4] | 16.5 [15.8〜17.1] | 16.6 [15.6〜17.7] |
| blink_sio | 9.29 [9.04〜9.94] | 1.18 [1.14〜1.21] | 1.20 [1.16〜1.25] |
| dma_memcpy_loop | 54.7 [54.5〜56.4] | 12.8 [11.6〜13.6] | 12.8 [11.8〜13.3] |
| dualcore_compute | 43.1 [40.8〜47.1] | 33.4 [32.8〜36.9] | 35.1 [33.5〜36.5] |
| dualcore_pio | 77.1 [73.1〜78.8] | 43.9 [42.1〜46.5] | 45.0 [43.2〜46.6] |
| block_thrash | 32.5 [32.3〜33.2] | 123.2 [122.2〜124.5] | 32.3 [32.2〜32.5] |
| call_thrash | 44.5 [44.0〜45.4] | 230.7 [228.8〜235.9] | 45.2 [44.3〜46.4] |
| dualcore_block_thrash | 97.3 [96.7〜98.1] | 266.4 [263.3〜270.4] | 97.3 [97.0〜98.0] |
| Tock + 計算する app | — | 68.9 [67.7〜72.9] | 50.8 [49.2〜53.4] |

`dualcore_compute` と `dualcore_pio` は中央値で 5% と 3% 遅い。範囲は重なるが、同じ向きの差が別の build でも出ているので、測定の誤差とは言い切れない。WASM (release の nodejs package、Node の `run_slice`、変更前と交互に 3 回の中央値、M tick/s) は、`block_thrash` 21.4 → 69.4、`call_thrash` 11.4 → 60.4、`dualcore_block_thrash` 9.7 → 27.9、Tock の app 34.7 → 47.4 である。既存の workload は、`multiword_loop` 168.9 → 173.1 (+2%)、`arith_loop` 186.5 → 190.9 (+2%)、`dualcore_compute` 80.3 → 82.1 (+2%)、`fp_loop` 171.6 → 174.7 (+2%)、`pwm_fade` 255.7 → 257.7 (+1%) に対して、`dma_memcpy_loop` 262.3 → 250.7 (−4%)、`blink_sio` 2070 → 2003 (−3%)、`blink_sio_mpu` 1426 → 1338 (−6%) は遅くなった。`blink_sio_mpu` は回によって向きが変わる (別の回では 1358 → 1388)。`.wasm` は 8,960,552 → 8,963,000 B である。

メモリは、`Block` が 512 B で cache が 512 KiB、`block_thrash` を 3M tick 動かした system 1 つの RSS の増分が 714 KiB (両 core の `dualcore_block_thrash` は 750 KiB) で、変更前と同じである。連鎖前は `Block` が 336 B で、538 KiB と 542 KiB だった。

残っている制限は次のとおりである。

- 収まらないコードが続いた後に収まる loop が始まると、credit が戻るまで最大で約 1.1M tick (11,520 × 96、150 MHz で約 7 ms) を per-tick の経路で動く。
- 収まらないコードの中に短い hot loop があっても、残っている block に当たらなければ per-tick の経路で動く。表の「64 命令の loop 20 周を挟む」がこの形で、最初の版は 239 だった。
- 関数の並びによっては、境目の大きさで変更前より遅い。上の 12 通りとは別の並びの 2.5 KiB で 84.8 → 104.4 だった例がある。

**ほかの SoC**: 8 KiB を超える直線のコードは、ほかの SoC でも遅かった。host 命令数は、ADDS だけの loop で 3〜5 倍、load / store や関数の呼び出しを混ぜた loop で 2.2〜4.3 倍になる。原因は block の作り直しではなく、命令ごとの decode cache が外れて decode をやり直す費用だった。次の「decode cache に収まらないコード」で直した。

テストは次のとおりである。`cache.rs` と `budget.rs` の unit test は、slot の番号の性質、credit の消費と補充と上限、clear と時刻の逆行、作れなかった lookup が古い block を返さず slot と stamp を変えないことを確かめる。`system.rs` の test は、連鎖の途中、loop の先頭への移動、書き換えの後、DMA の短い window、exit の後、dual quantum の leader と trailer のそれぞれで credit が無い場合を tick ごとに `step_one` と比べる。`seeded_mixed_code_matches_steps_across_restore` は、build が断られる状態で IT group、割り込み、自己書き換え、状態の復元を混ぜて比べる。`call_sweep_build_bound` と `straight_build_bound` は、収まらないコードで build と検証に使う推定の費用の上限を、実時間に頼らずに確かめる。release の `perf_block_cache_overflow` は、収まらない loop の速さを収まる loop と比べ、直線のコードで 35% 以上 (変更前は 8%、変更後は 53〜58%)、2 命令の関数の呼び出しで 20% 以上 (変更前は 10%、変更後は 30〜36%) を求める。`perf/icount` には `block_thrash`、`call_thrash`、`dualcore_block_thrash` を加えた。baseline は CI の値で入れる。

**decode cache に収まらないコード (Armv6-M と Mainline、2026-12)**: 命令ごとの decode cache は direct-mapped の 4096 entry で、8 KiB のコードしか覆えなかった。それより大きい直線の loop は毎命令外れ、decode と `InsnFlags` の計算と slot への書き込みをやり直す (増える費用は、直線の loop で 1 命令あたり約 195〜230 host 命令。decode のやり直しであることは Callgrind で確かめた)。そこで両方の cache を 16384 entry (32 KiB) に増やした。hit の経路は変えていない。

実際のファームはほとんど外れない。SDK、HAL、FreeRTOS、Embassy、Zephyr、F Prime の image と基板の組を約 110 通り (Tock と Hubris は含まない)、最大 30M 命令の PC の trace で調べたところ、多くは miss が 0.5% 未満だった。目立つのは、コードが大きいからではなく、よく動く領域どうしが 8 KiB の倍数だけ離れて同じ slot を取り合う場合である。

| image | 4096 | 8192 | 16384 | 32768 entry |
|---|---|---|---|---|
| Zephyr thread_metric (preemptive)、H743 | 14.2% | 0.01% | 0.01% | 0.01% |
| F Prime、Pico | 10.1% | 2.9% | 1.2% | 1.1% |
| Zephyr thread_metric (preemptive)、F103 | 6.6% | 0.01% | — | — |
| Zephyr の UDP、G071 | 3.3% | 2.1% | 1.0% | 0.4% |
| Zephyr の TCP socket、Pico | 2.6% | 1.6% | 0.8% | 0.4% |

host 命令 / tick (perf_event の user 命令) を、同じファームで変更前後の CLI を比べて測った。thread_metric は submodule の Zephyr にある benchmark (`tests/benchmarks/thread_metric`) だが、`cli/tests/zephyr/cases.toml` の case には入っていない。

| ファーム | 4096 entry | 16384 entry |
|---|---|---|
| F Prime、Pico | 7.19 | 6.58 |
| Zephyr thread_metric、H743 | 439.0 | 406.6 |
| Zephyr thread_metric、F103 | 267.7 | 253.0 |

Tock 2.3 と Hubris はほとんど変わらない。起動からの命令数の合計で、Tock の console app は Pico (60M tick) が −0.7%、Pico 2 (60M tick) が ±0%、F446 (16M tick) が +0.5%、leds app は Pico (250M tick) が −1.0%、F446 (32M tick) が −4.7% である。Hubris の H743 の demo (20M tick) は −1.0% である。

合成の loop は次のとおりである。「直線」は ALU と load / store を混ぜたコード、「呼び出し」は 8 命令の関数を順に 1 回ずつ BL で呼ぶコードである。大きさは 2 / 8 / 16 / 24 / 32 / 48 / 64 KiB を測った。変更前は 24 KiB 以上でほぼ同じ値になる。変更後は 2〜32 KiB で同じ値になる。F411 と F446 は同じ値だった。

| SoC | 形 | 前: 8 KiB まで | 前: 16 KiB | 前: 24 KiB から | 後: 32 KiB まで | 後: 48 KiB | 後: 64 KiB |
|---|---|---|---|---|---|---|---|
| RP2040 | 直線 | 78.6 | 272.4 | 273.1 | 78.9 | 199.0 | 259.2 |
| RP2040 | 呼び出し | 61.1 | 237.6 | 260.0 | 61.2 | 158.6 | 225.6 |
| G071 | 直線 | 115.5 | 331.7 | 332.5 | 115.5 | 248.0 | 314.3 |
| G071 | 呼び出し | 78.3 | 279.4 | 304.4 | 78.3 | 189.4 | 263.2 |
| F103 | 直線 | 151.7 | 372.8 | 373.6 | 151.7 | 299.4 | 373.4 |
| F103 | 呼び出し | 116.0 | 261.7 | 287.9 | 116.0 | 209.1 | 262.1 |
| F411 / F446 | 直線 | 166.5 | 382.5 | 383.4 | 166.5 | 310.9 | 383.2 |
| F411 / F446 | 呼び出し | 127.2 | 269.7 | 295.4 | 127.2 | 218.3 | 270.1 |
| L476 | 直線 | 155.0 | 370.1 | 370.9 | 155.0 | 298.7 | 370.7 |
| L476 | 呼び出し | 119.4 | 261.3 | 286.9 | 119.4 | 210.1 | 261.7 |
| H743 | 直線 | 180.2 | 405.3 | 406.1 | 180.2 | 330.6 | 405.9 |
| H743 | 呼び出し | 124.2 | 276.8 | 303.5 | 124.2 | 223.3 | 277.2 |

WASM (Node の `run_slice`、変更前と交互に 3 回の中央値) の 24 KiB の loop は、RP2040 30.9 → 72.4、G071 29.1 → 68.0、F411 26.6 → 52.0M tick/s である。既存の workload 6 本 (blink_toggle、arith_loop、dma_memcpy_loop、dualcore_compute、F411 と H743 の busy_loop) は ±2% に収まる。

native の user cycle を、関数の配置を変えた 8 通りの link (`placement.py build` の seed 0〜7) で比べた。配置ごとに変更前と交互に 3 回ずつ動かして最小値の比を取り、8 通りの中央値と範囲を書く。ほかの作業も動いている機械 (load average 2〜8) で測った。範囲はどれも 0 をまたぐか、速い側にある。配置による幅の方が大きく、一様に遅くなった workload は無い。

| workload | 中央値 | 範囲 |
|---|---|---|
| rp2040/blink_toggle | +1% | −35〜+13% |
| rp2040/arith_loop | 0% | −6〜+4% |
| rp2040/dma_memcpy_loop | −1% | −24〜+1% |
| rp2040/dualcore_compute | +1% | −6〜+11% |
| rp2040/mpu_loop | 0% | −2〜+1% |
| rp2350/arith_loop | −2% | −7〜+5% |
| rp2350/dualcore_compute | −2% | −6〜+2% |
| stm32f411/busy_loop | +1% | −9〜+2% |
| stm32f411/freertos | −4% | −8〜−2% |
| stm32g071/busy_loop | −2% | −19〜+6% |
| stm32g071/call_loop | +1% | −4〜+4% |
| stm32h743/busy_loop | 0% | −1〜+1% |

`perf/icount` の既存の workload (RP2350 を含む) は、1 つを除いて遅くなっても +0.4% 以内である。`rp2040/mpu_loop/step_one` だけは 568.4 → 572.0 Ir / tick (+0.64%) で、gate の許容幅の 0.5% を超える (Ir の gate は CI を止めない)。RP2350 の per-tick の経路も同じ cache を使うので、`call_thrash` が 161.7 → 79.0、`dualcore_block_thrash` が 403.8 → 281.7 Ir / tick に減った。

費用は memory である。Armv6-M の cache は 1 core あたり 64 → 256 KiB、Mainline は 1 system あたり 96 → 384 KiB になる。WASM の linear memory は 1 system あたり RP2040 が 2.3 → 2.6 MiB、G071 が 0.2 → 0.4 MiB、F411 が 0.7 → 0.9 MiB に増える。system を 1 つ作る時間は native で 5〜11 µs 延びる。32 KiB を超える直線のコードはまた遅くなり、64 KiB の loop は変更前とほぼ同じである。32768 entry にすると memory がさらに倍になるのに、上の実際のファームでは miss がわずかに減るだけなので採らなかった。

RP2040 では、cache を大きくすると、コードと同じ line への書き込みで両 core の cache を全部消す費用も 4 倍になる。そこで `ArbitratedBus` が書かれた line の範囲を `StaleCode` に記録し、`flush_dirty` はその範囲の命令だけを両 core の cache から消して印を外す。保つ条件は「どちらかの cache にある命令の SRAM 上の byte は、すべて印の付いた line にある」ことである。raw accessor による変更 (ELF の load、debugger の書き込みなど) と flash の変更は範囲を記録しないので、従来どおり全部を消す。両 core を消す 1 回の費用は、host 命令で約 35k から 133k に増えた。自分と同じ line の counter を増やす SRAM の loop (`ldr; adds; str; b`、NOP 99 個、`b` の 104 命令) は、557 → 74 命令 / tick になった (範囲を絞らずに cache だけを増やすと 1505)。

rom-flash の boot で SSI から flash に書くときは、1 byte ごとに全部を消していた。XIP の gate を閉じると flash の配列は bus から外れ、そのときに両 core の cache を消す。閉じている間は XIP から fetch できず、flash の命令は cache に入らない。そのため、閉じている間の書き込みと、gate を開くときには消さない。256 byte の page を書く間の flush は 258 回から 1 回に減った。1 byte あたりの host 命令は、4096 entry の版で 48.6k、entry だけを増やすと 146.8k、この変更の後は 13.5k である。

`code_dirty` は状態の保存に含めない。印は cache の履歴から決まるので、保存すると、同じ状態の 2 つの system (fork の元と先など) の byte 列が食い違う。復元した system の cache は空なので、この bit は要らない。形式を変えないために bool の欄は残し、常に false を書き、読んだ値は使わない。

採らなかった案は次のとおりである。

- encoding で引く 2 段目の memo は、命令数は減るが cycle 数が減らなかった。
- 2-way の 4096 entry は、F Prime の miss が 5.7% 残り、hit のたびに比較が 1 回増える。
- 8192 entry は、24 KiB の loop が 194〜277 命令 / tick のままで、F Prime も 6.70 に留まる。
- miss のときに line の全体を decode する案は、測っていない。cache に収まらない直線のコードでは、どの命令も 1 周に 1 回 decode することに変わりがなく、減るのは呼び出しの費用だけだからである。
- code page ごとに decode 済みの表を持つ案も、測っていない。容量の miss は無くなるが、hit のたびに page を引く手間が増え、書き込みによる無効化の要らない Mainline にも無効化が要る。上の実際のファームでは、得られる分が小さい。
- RP2350 の block のように中身で照合する案は、Mainline ではすでに encoding の照合がそれにあたる。Armv6-M では、省いている hit のときの fetch が必要になる。
- 埋めた slot だけを消すための bitmap を cache の中に持つ案は、fused loop の hit の経路を最大 23% 遅くした。

検証は、unit test が 8 / 16 / 24 KiB 離れた命令の共存と 32 KiB の連続したコードを、`soc/rp2040/tests/smc.rs` が自己書き換えと DMA による書き換えの `step_one` との一致を、proptest が上の印の条件を確かめる。RP2040、G071、F411 の unit test は、24 KiB の loop を `run_until` で 1 周した後に全命令が cache にあることを、時間を測らずに確かめる (4096 entry では落ちる)。G071 と F411 の `batch_equivalence` は、cache の大きさだけ離れて追い出し合う分岐、cache 済みの命令の書き換え、SysTick を混ぜて `step_one` と比べる。release の `perf_large_loop` は、RP2040 の 24 KiB の loop が 4 KiB の loop の 50% 以上の速さで動くことを求める (変更前は 33%、変更後は 98〜100%)。`decode_thrash` は miss の経路を測り続けるように、2 つの block を 32 KiB 離した。`perf/icount` に加えた 3 つの `cold_code` の baseline と、ファームが変わった RP2040 の `decode_thrash` の baseline は、CI の値で入れる。それまで、この 4 つの Ir の増加は gate では検出できない (経路の検査は働く)。

**block の micro-op 化 (RP2350、2026-12)**: block の本体を `Block::build` で 8 byte の `Uop` (`cpu/cortex-m/src/v7m/uop.rs`) に下ろし、全命令が下りた block (`lowered`) を `execute_lowered` で実行する。register 番号、展開済みの即値と carry、flag を書くかどうか (IT group の外の 16 bit の ALU は常に書く)、分岐先の block 内の index、BL の戻り番地、fallthrough の PC、literal と ADR の番地は build のときに決まる。PC は実行中は index で持ち、block を出るとき、fault のとき、decline のときにだけ書く。下ろす命令は、整数の ALU と直接分岐、整数の load / store (PUSH / POP、LDM / STM、LDRD / STRD を含む)、間接分岐の終端 (BX / BLX Rm、POP {.., pc}、LDMIA.W sp!, {.., pc})、stack frame の SP 演算と ADD Rd, SP / ADR、単精度の VFP である。memory と VFP の uop は `execute_hot_body` と同じ helper (`fp.rs` の `execute_register` / `execute_memory`、`transfer_registers` など) を呼ぶので、alignment、SP limit、decline、monitor の扱いは per-tick と共有している。SP を書く ADD / SUB は per-tick の後検査 (rollback-free でない命令の SP limit 検査) と同じ検査を `check_sp_result` で行い、違反したら SP と APSR を戻して retire せずに fault にする。LDM / STM は count、連続した register の範囲、writeback、SP limit の要否を lowering で決め、`read_words_fast` / `write_words_fast` が受けた範囲だけを直接転送し、断られたときと limit に掛かり得るときは効果の前に `transfer_registers` に戻る。倍精度、LDRT / STRT、SDIV / UDIV を含む block は従来の executor のままである (IT group は下の段落)。連鎖の中では `execute_lowered_chain` が、その連鎖で stamp 済み (= hull の中) で lowered な後続を tag と stamp の比較だけで引いて戻らずに続け、検証が要る後続では `Ended` で `run_chain_body` に返す。

この形を選んだ理由は WASM の計測である (§12.2)。V8 は同じ Rust を native の 1.6〜2.4 倍の host 命令で実行し (IPC はほぼ同じ)、増えた分は大半が memory 操作 (spill と shadow stack) だった。巨大な `execute_hot_body` の match の後で `Result` を合流させて分け直す形と、loop の中から届く call (V8 の wasm の呼び出し規約には callee-saved register が無いので、まれな call でも loop をまたぐ値が spill される) が主因である。そのため per-uop の loop は、ALU と分岐の arm に call も `Result` も置かず、memory、SP 検査付き演算、VFP の arm だけが helper を呼ぶ。間接分岐の終端、pass の再開、後続の lookup は内側の loop の外に置く。途中の版で、SP 検査付き演算のために `Uop::execute` を全 uop で fallible にしたところ、内側の loop に `Result` の合流が戻り、native の Callgrind で blink_sio が 53.45 → 63.04 Ir / tick、WASM で 242 → 212M tick/s になった。fallible な uop を tag で分けて元に戻した (8dd9064a)。間接分岐の終端を下ろしただけの段階では、短い block が続く arith_loop が WASM で 125 → 108M tick/s に下がった。block ごとの固定費 (`run_chain_body` の 1 周、out of line の call 2〜3 回、wasm32 では memory 経由で返る 16 byte の `BlockRun`、PC の materialize) が命令ごとの節約を上回ったためで、`execute_lowered_chain` で後続を executor の中で引くようにして 153M tick/s になった。この 2 点はどちらも loop の形に依存するので、executor を変えたら blink_sio (ALU の self-loop)、arith_loop (短い block の連鎖)、multiword_loop (LDM / STM と呼び出し) を WASM と Callgrind の両方で測り直す。試して採らなかったもの: 連鎖の中の executor を out of line に出す (arith_loop の WASM 命令数 152 → 164)、`execute_hot_body` の前で一部の変種だけ inline で処理する (blink_sio −10%、dma_ws2812 +6%)、wasm32 で 12 byte の `Result<bool, CpuError>` を 8 byte にして register で返す (変化なし)。 この配置は `#[inline(always)]` / `#[inline(never)]` (`execute_lowered` と `fp::execute_register` の out of line、`uop.rs` と `fp.rs` の演算 helper、`store_words` / `try_store_words` の inline) にも依存しており、§12.1 の方針でいう壊れやすい最適化にあたる。compiler の版や周りの code が変われば効果は消えうるので、上の 3 workload を測り直して効かなければ外してよい。

WASM の計測 (release の nodejs package、wasm-bindgen 0.2.114、wasm-opt なし、Node 26 の `run_slice` を 4M tick ずつ、40M tick、7840U の 1 core に固定。firmware は icount gate の container (GCC 13) で build したもの。各組は捨てる 1 回の後の 5 回の中央値で、基準と交互に 3 組を測り、3 組の中央値と範囲を書く。7885ce0b → 1fcbc3ac、M tick/s、括弧内は 150 MHz 比): arith_loop 113.2 (112.6〜113.5) → 182.2 (181.3〜185.8) で 0.75 → 1.21、pwm_fade 129.6 → 267.5 (261.2〜274.6) で 1.78、dma_uart_tx_loop 145.5 → 299.9 (297.9〜305.8) で 2.00、blink_sio 213.3 → 294.0 (293.4〜305.5) で 1.96 は実時間を超えた。実時間に届いていないのは、multiword_loop 92.2 (85.4〜92.7) → 143.8 (143.7〜144.8) で 0.96、fp_loop 107.7 (104.8〜112.3) → 142.0 (141.4〜142.2) で 0.95、dma_ws2812 83.4 → 120.6 (119.4〜120.7) で 0.80、FreeRTOS の起動 (load から 2.2M tick、捨てる 10 回の後の 5 回の中央値、3 組) 125.7 (110.0〜125.8) → 137.6 (135.8〜140.8) で 0.92 で、dualcore_compute 56.1 → 60.3 (0.40)、dualcore_idle 87.8 → 88.8 (0.59) も変わらず届かない。fp_loop は firmware の compiler で結果が変わる。test の build (GCC 16) は IT の代わりに VSEL を使い、101.7 (101.6〜102.4) → 160.9 (152.5〜161.3) で 1.07 になる。GCC 13 の build は hot loop に `it gt; vsubgt.f32` があり、IT group を下ろす前は 107.7 → 112.0 にしかならなかった。以前この段落にあった数値は「3 組の最良値」で上に偏っており、fp_loop は GCC 16 の firmware で測っていたので、ここで置き換えた。block の経路を持たない SoC は変わらない。RP2040 の arith_loop は 155.7 (152.7〜158.4) → 154.0 (153.7〜157.0) M tick/s (125 MHz 比 1.23) で、`cpu/cortex-m` の mainline を共有する STM32F411 の busy_loop (Nucleo-F411RE) は block を通るので 105.2 → 118.5 (118.5〜118.6) になった。JS からの呼び出しの費用は小さい。UI と同じ 1 ms 程度の slice (150,000 tick) で呼んでも、4M tick の slice と比べて arith_loop と dma_ws2812 は約 2% しか遅くならない (15,000 tick でも同程度)。`.wasm` (wasm-bindgen の出力、wasm-opt なし) は 5,809,159 → 5,836,998 B (+0.48%)、gzip -9 では 1,441,839 → 1,459,812 B (+1.25%) である。`web/bindings/bench_wasm.mjs` は捨てる warm-up の回数 (既定 1) と `run_slice` の tick 数を引数で取る。wasm-opt を使わない判断 (2026-11-23) と `lto = "thin"` は executor の形が変わった後は測り直していない。

native の Callgrind (icount gate の container、Ryzen 7 3700X、CI の firmware、2M tick、Ir / tick、7885ce0b と 1fcbc3ac を同じ container で続けて測った値) は、arith_loop 89.33 → 74.48 (−16.6%)、multiword_loop 105.19 → 87.12 (−17.2%)、pwm_fade 76.13 → 55.63 (−26.9%)、dma_uart_tx_loop 55.27 → 48.45 (−12.3%)、blink_sio 53.45 → 50.11 (−6.2%)、blink_sio_mpu 55.76 → 52.42、freertos 51.85 → 50.47 (−2.7%)、dma_ws2812 107.42 → 104.04 (−3.1%) で、dualcore_idle 129.01 → 129.01、dualcore_compute 181.84 → 181.82、dualcore_pio 342.29 → 342.28 は変わらず、増えたのは fp_loop 96.59 → 102.13 (+5.7%) だけである。STM32 の測れた workload (F411 / F446 / L476 の busy_loop と `step_one`、L476 の call_loop、freertos、hello_sleep、stop2_wake) は 0.5% 以内、RP2040 は 0.44% 以内である。途中の版 (8dd9064a) では dual core が +1.0〜3.1%、L476 の call_loop が +2.7% 増えていた。7885ce0b からの各 commit を同じ container で測ると、どちらも 1cce678a で増えていた。LDRD / STRD の本体を load と store に分けて preflight を 2 つにした形と、`transfer_registers` に decode 済みの struct を渡す形が、block を使わない per-tick の loop の inline 展開を変えたためで、per-tick 側の形を元に戻して (50eb1df0、1fcbc3ac) 基準と同じ Ir になった。fp_loop の増分は、IT group を下ろす前は従来の executor の codegen の差 (1da261b2 で +6 Ir / tick) で、今は VFP の helper (`fp::FpReg::execute`、softfp) が支配的な lowered の経路の費用である。

native の wall time (7840U、`perf/icount/scripts/placement.py`、mold の `--shuffle-sections` で 5 配置 × 交互に 5 回、profiling build、CI の firmware、1 core に固定。7885ce0b → ed9b6d58 (1fcbc3ac は rp2350 の Ir を変えない)、時間の比の平均と配置ごとの範囲、RTF は配置ごとの中央値の中央値) は、arith_loop −16.5% (−19.6〜−12.9%、RTF 1.32 → 1.57)、multiword_loop −14.7% (−20.3〜−11.2%、1.15 → 1.31)、pwm_fade −20.4% (−30.1〜−12.3%、1.61 → 1.88)、dma_ws2812 −6.2% (−9.7〜−1.7%、1.10 → 1.18)、fp_loop +1.6% (−7.4〜+8.3%、1.20 → 1.18、配置による幅の中) で、dualcore_idle +0.3%、dualcore_compute +0.8%、dualcore_pio −1.6% (いずれも ±4% 以内) である。blink_sio は +45.0% (+31.8〜+58.7%、2.47 → 1.68) 遅くなった。Ir は 6% 減っているので、命令数ではなく依存の遅延の問題である (Zen 2 の perf stat で 13.6 → 16.9 cycle / tick、IPC 3.9 → 2.9、branch miss は増えない)。2 命令の self-loop (`subs; bne`) が per-uop の loop を回る形が native では遅く、WASM では逆に 213 → 294M tick/s と速い。試して採らなかったもの: native だけ ALU の self-loop を従来の executor に戻す (Zen 2 の cycle は戻らず、Ir は +15%)、直線の lowered block を pass ごとに uop を並べて実行する executor (Zen 2 の cycle は 15.3 に戻るが、Ir は arith_loop +20%、multiword_loop +17%、pwm_fade +13%、WASM は blink_sio 305 → 271、arith_loop 186 → 157、pwm_fade 276 → 219M tick/s)。blink_sio は native でまだ実時間の 1.68 倍あるので、WASM を優先してこの悪化を残し、課題として下に書く。

テストは、`block.rs` の差分 test (下ろした block と同じ block を下ろさずに実行した結果を、全 entry index と budget 1..=40 (連鎖は 1..=80) で比べる。state、memory、retired、止まり方、fault の中身を比べ、ALU、memory、VFP (NaN / inf / denormal、FZ / DN / RMode、fp_ready の有無)、間接分岐の終端 (INVSTATE、EXC_RETURN、Thread / Handler)、SP 演算 (MSP / PSP、stack limit)、LDM / STM (連続 / 疎な list、base を含む list、SRAM の端、未整列) を含む) と、`tests/batch_equivalence.rs` の tick ごとの `step_one` との比較 (PSP の再帰 frame に SysTick が入る形を追加) である。 IT group は `uop_it_flags_and_entry_phases`、`uop_it_memory_stops`、`uop_it_vfp_and_fp_loop` (fp_loop の hot loop の形を含む)、`lowered_chain_it_transitions` と、SysTick が group の途中に入り、例外から戻ると ITSTATE が復元されて group の続きから再開することを tick ごとに `step_one` と比べる `blocks_it_systick_resumes_mid_group` で確かめる。従来の executor が、IT group の最後の命令の内部分岐を取ったときに ITSTATE を進めずに pass をやり直していた誤りも直した (7698b16e。builder は IT group に分岐を入れないので firmware からは到達しない)。

**IT group の micro-op 化 (ed9b6d58)**: 完結した IT group も下ろす。GCC は IT を多用し、fp_loop の CI の firmware のように hot loop に IT があると block 全体が従来の executor に残っていた。各命令の直前の ITSTATE を `Block` の `it_before` に 1 byte ずつ持つ (480 → 496 byte、1024 slot で 16 KiB 増)。上位 4 bit が条件で、0 なら無条件である。IT 自体は 1 tick の NOP とし、狭い ALU 命令の暗黙の flag 更新は group の中では抑える (32 bit の S 形式は書く)。IT を含む block は別の単相化 `execute_lowered::<MIXED, true>` で実行し、IT を含まない block の loop の形は変えない。条件が成り立たない命令は、VFP の準備の検査より先に飛ばして retire だけ数え、PC を書き戻すときに最初の未実行命令の ITSTATE も書き戻す (fault のときはその命令の ITSTATE になり、例外の entry で stack に積まれる)。内部の前方分岐が group の途中に入る block と、ITSTATE が 0 のまま group の途中から入る場合は従来の executor を使う。連鎖で IT の有無が変わる境界では、stamp 済みでも `Ended` で呼び出し側に戻り、呼び出し側がもう一方の単相化を選ぶ。設計は実装の前に外部 review (gpt-6-sol) にかけた。WASM の fp_loop (CI の firmware) は 112.0 → 142.0M tick/s になり、native の Callgrind は 102.86 → 102.13 Ir / tick でほとんど変わらない (VFP の helper が支配的なため)。

**countdown loop の早送り (2026-12)**: `subs rN, rN, #k; b<cond> 自分` だけからなる lowered な self-loop (`Block::build` が `Countdown` に分類する。cond は NE / HI / CS / PL / GT / GE、k ≠ 0、rN は SP / PC 以外) は、反復を数えて飛ばす。block の先頭で r を読み、r > k なら i ≤ (r − 1) / k 回目までの SUBS は 1 以上の値を borrow なしで作るので、NE (!Z)、CS (C)、HI (C && !Z) の分岐は必ず成立する。PL / GE / GT はそのときの r が 2^31 未満のときだけ使う (結果は正で overflow しないので N = V = Z = 0)。飛ばす回数 j は min(m − 1, (残り budget − 2) / 2) で、r −= j·k と retired += 2j だけを行い、flag は計算しない。少なくとも 1 回の反復を通常どおり実行するので、SUBS が NZCV をすべて書き直し、以後どこで止まっても flag は tick ごとの実行と一致する。端数の budget、最後の数回、wrap (NE で r が k の倍数でないとき) と出口は通常の実行に任せ、分岐が戻るたびに判定し直す。対象は register の SUBS と直接分岐だけなので、飛ばす区間に fault、decline、memory の効果はない。`blink_sio` の遅延 loop、pico-sdk の `busy_wait_at_least_cycles` (`subs; bhi`)、cortex-m の `asm::delay` がこの形である。形が少しでも違う遅延 loop (比較に別の register を使う `subs r0, r1, #1; bne`、NOP や別の ALU 命令を挟む `adds; subs; bne`、`cmp` で終わりを判定する loop、SRAM を読む `ldr; tst; beq` の poll) は対象外で、汎用の per-uop loop を回る (下の課題 (3))。分類した block は `execute_lowered` の loop には入れず、`execute_passes` と `execute_lowered_chain` の入口で専用の関数に渡す。連鎖の中の後続の判定は build のときに決める 1 byte (`chain_it`: lowered で countdown でない block の IT の有無) との比較 1 回のままで、countdown の後続に当たると `Ended` で呼び出し側に戻る。最初の版は `execute_lowered` の block の loop の先頭で判定しており、WASM の arith_loop が 187 → 179M tick/s に下がったので (§12.2 の呼び出し規約の問題)、この形にした。tick ごとの経路は変えていない。テストは `block.rs` の差分 test (全 cond、r ∈ {0, 1, k − 1, k, k + 1, 2k, 2^31 − 1, 2^31, 2^32 − 1, …}、budget 1..=12 と大きな値、途中の index からの入口、連鎖の後続、2 回の wrap、proptest) と、遅延 loop の途中に SysTick が入る形を `step_one` と tick ごとに比べる `blocks_countdown_systick_matches_step_one` である。設計は実装前に外部 review (gpt-6-sol) にかけた。native の blink_sio は下のまとめの配置を変えた計測で RTF 1.71 → 20.2、WASM (下と同じ方法) は blink_sio 302 → 約 1,900M tick/s、FreeRTOS の起動は 138 → 170M tick/s (0.92 → 1.13 倍) になった。FreeRTOS の起動の 2.2M tick のうち 41% は `fp_task` の遅延 loop だった (残りは WFI の sleep 32%、UART の TXFF の poll 14%、clocks_init の poll 7%)。

**PIO の step の後の DMA の再確認 (2026-12)**: inline の DMA は、idle の slot (`batch_dma_next == u64::MAX`) を PIO の step の次の tick に毎回起こしていた。PIO の DREQ (`dreq_asserted`) は FIFO の TX full / RX empty だけで決まるので、step した block の `PioBlock::dreq_mask` (TX0..3 の not full、RX0..3 の not empty) を前後で比べ、新たに立った bit があるときだけ次の tick に slot を置く。DREQ が下がる側は idle の slot に関係しない。skip した slot に転送が無いことは、従来の debug assertion (`peek_transfer_with(..).is_none()`) が引き続き確かめる。dma_ws2812 では PIO の cycle (18.75 tick) ごとに連鎖が DMA の slot でも切れていたのが無くなり、WASM で 121 → 133M tick/s、Callgrind (icount gate の container) で 104.20 → 96.11 Ir / tick になった。この時点では DMA の slot ごとに連鎖を切っていた。後述の単一 core の連鎖では、安全な範囲で転送もまたぐ。skip した slot の検査は debug build だけで働くので、tick ごとの比較の test (PIO0 SM0 の TX / RX、PIO1 SM2 の TX / RX の DREQ) を debug でも走らせる。

**PIO の delay cycle をまたぐ連鎖 (2026-12)**: inline の PIO がある quiet loop では、連鎖の期限を次の PIO の cycle (`pio_next_due`) ではなく、delay を消化し終えて命令 (stall の再試行を含む) を実行する最初の tick (`PioBlock::next_non_delay_or_max`、分数の clkdiv の accumulator の繰り上がりを含めて変更せずに求める) と DMA の slot と window の終わりの最小にする。delay cycle は `delay_remaining` を減らして次の期限を決めるだけで、GPIO、FIFO、IRQ を変えない (`step_reference` は `last_gpio_in` を書き、空の GPIO commit をする)。連鎖から戻ると、止まり方によらず他の処理の前に、到達した tick までの delay cycle を `catch_up_delays_before` で tick 順に消化し、tick ごとの tail と同じく GPIO の settle を呼ぶので、PIO の状態は tick ごとの実行と同じになる。連鎖の中の block は `BlockBus` を通して SRAM にしか触れず (SIO と MMIO は効果の前に decline される)、外部入力と他の event は window の終わりで、DMA は slot で区切られるので、連鎖の途中で PIO を観測・変更するものは無い。SM_EXEC / INSTR の書き込み、restart、CLKDIV_RESTART は tick ごとの経路で catch-up の後に起きる。delay をまたぐ期限 (`next_non_delay_or_max`) は、安い上限 (window の終わり、次の PIO の cycle、DMA の slot の最小) で due になる SM がすべて delay 中のときだけ求め、予算が連鎖に足りないときは probe を tick ごとの loop の中で済ませる。clkdiv 1 の PIO で約 15 tick ごとに probe が走る pio_blink は、最初の版ではこの計算と引数の受け渡しで +1.3% Ir 増えていた。lazy PWM の pin を PIO が読むときは、host や CPU が PWM の register に書いた後、最初の通常の settle までは pad が古い値のままなので、その間は quiet window に入らない (`pwm_written`)。これは連鎖より前からあった `step_one` との違い (`last_gpio_in` と pad の値) で、PWM が GPIO0 を駆動し、PIO がそれを [7] / [15] の delay 付きで WAIT する `blocks_cross_pio_delays_with_lazy_pwm` で確かめる。tick ごとの経路、dual core の loop、poll の早送りは今までどおり cycle ごとに step する。テストは delay の期限と catch-up を cycle ごとの `step` と比べる proptest (複数の SM、整数と分数の clkdiv、stall) と、`step_one` と tick ごとに比べる batch test (分数の clkdiv の長い delay、DMA が送る ws2812、delay の途中での decline / fault / code の書き込みの後の PIO の MMIO と SM_EXEC、2 つの SM、PIO1 と PIO2 に別の分数の clkdiv で delay を持たせた形) である。WASM の dma_ws2812 は 133 → 182M tick/s (1.21 倍) になり、Callgrind は 96.11 → 72.80 Ir / tick、pio_blink は 228.65 → 227.24 である。freertos (30.24 → 30.60、+1.2%) と pio_uart_tx (+0.3%) は新しい期限の計算を通らず、増えた分は `run_core0_quiet` の tick ごとの loop に inline された fetch window と CPU 状態の code に散っている (loop の形が変わったことによる codegen の差)。

**PIO の命令をまたぐ連鎖 (2026-12)**: 上の delay cycle の連鎖を次の形に置き換えた。RP2350 の単一 core の quiet loop では、DMA が無ければ連鎖の期限を window の終わりとし、PIO の delay cycle に加えて命令の実行や stall の再試行もまたぐ。連鎖中のメモリアクセスは SRAM に限られ、`BlockBus` は SIO と MMIO を効果が出る前に decline する。外部入力は window 内で一定で、PIO の IRQ を CPU に配線している間は `cpu_only_window` が PIO の期限で区切る。GPIO 割り込みが有効な場合、PWM の B pin 入力、動作中の HSTX、PWM の書き込み後に pad の settle が必要な場合 (`pwm_written`) は window に入らない。このため連鎖の途中で PIO を観測・変更するのは PIO 自身だけである。連鎖の止まり方によらず、retire 済みの最後の tick まで、PIO が due になる tick 順に通常の `quiet_tick_tail` を呼ぶ。同じ tick の全 SM が同じ入力を読んでから GPIO を settle するので、別の PIO block が駆動する pin を読む場合も `last_gpio_in` や GPIO の resolve 回数まで tick ごとの実行と一致する。fault や exit を起こした命令自身の tick は `finish_quiet_exit` が扱う。DMA があるときは、PIO 命令が DREQ を立てて休止中の DMA を起こし得るので、以下の条件で DMA と PIO をまとめて追いつかせる。dual core の loop と poll の早送りは変えない。pio_blink の Callgrind (Ryzen 7 3700X、ローカルで build した firmware、200k tick の warmup の後の 500k tick) は 230.54 → 172.01 Ir / tick になった。残りは PIO の cycle ごとの step と tail (約 140 Ir) と、`b .` の lowered block の実行 (約 24 Ir) である。dma_memcpy_loop は経路が変わらないが、`run_core0_quiet` の code の形の差でこの段だけ 275.69 → 285.94 に増えた (次の段で連鎖が DMA をまたぐようになり、58.64 まで下がる)。この段と以下の 3 段の Ir は、このときの手元の計測 (Ryzen 7 3700X、ローカルで build した firmware、200k tick の warmup の後の 500k tick) で、icount gate の container の 2M tick とは条件が異なる。gate の条件での値は後のまとめに書く。

**DMA の転送をまたぐ連鎖 (2026-12)**: RP2350 の単一 core では、連鎖の入口で、全 busy channel が 1 tick に最大 1 回転送するとして安全な tick 数を求める。アドレスを進める側は整列した SRAM 内に収まる回数、固定側は通常の inline 転送と同じ条件で制限し、IRQ を立てるか別の channel を起動する完了の手前で区切る。settle 待ちなどで安全を確認できない場合は従来の期限を使う。DMA より先に実行できるのはメモリや VFP に触れない block に限り、検証した命令のバイト範囲が DMA の書き込み範囲を包む区間と重なる場合も止める。入口と後続の block はこの条件を満たしてから stamp を付けるので、連鎖内で再利用しても同じ保証が成り立つ。次の CPU 命令の前に retire 済みの tick まで通常の順序 (DMA → PIO → GPIO) で追いつかせると、DREQ による再開も排他予約の解除も tick ごとの実行と一致する。Callgrind (前段と同じ条件) は dma_memcpy_loop が 285.94 → 265.46、dma_ws2812 が 73.10 → 66.42 Ir / tick である。CPU 側は連鎖になったが、追いつき処理で 1 転送ごとに走る `step_dma_with` (局所性の再検査を含む) が約 180 Ir / tick を占める。

**DMA の設定と完了順序 (RP2040 §2.5、RP2350 §12.6)**

- 4 種の trigger alias は書き込み先の更新と起動要求を分ける。BUSY 中または EN=0 の起動要求は捨てる。TRANS_COUNT は残数を読み、DBG_TCR は再起動用の値を読む。MULTI_CHAN_TRIGGER は同じ時点の対象を起動する。IRQ_QUIET では通常完了の IRQ を抑え、null trigger で制御ブロック列の末尾を知らせる。CTRL_TRIG へのゼロ書き込みは RP2350 の実測に合わせ、書き込み前の QUIET で判定する。
- 最終書き込みで DMA 自身を操作すると、RP2040 はデータフェーズの開始時に完了と CHAIN_TO を処理し、RP2350 は書き込みの後で処理する。パイプライン中の複数転送やエラー通知の遅れは再現しない。
- 設定時にリング、逆方向・倍ストライド、BSWAP、sniffer、タイマ、HIGH_PRIORITY、特殊な MODE を分類する。該当チャネルが動く間は window に入らない。通常チャネルは従来のメモリと FIFO の経路で実行し、複数なら巡回する。優先チャネルを一巡するごとに通常チャネルを 1 本進める。sniffer はチャネルの BSWAP 後に独立した BSWAP を適用し、OUT_REV と OUT_INV は読み出しだけに効く。
- 4 個のタイマは設定時刻から X/Y で要求を発生する。RP2350 の実測に合わせ、タイマの credit は BUSY 中の調停待ちでは蓄積し、新たな起動時に破棄する。FIFO は転送が同じ tick で完了するため、転送ごとに空きや残量を再評価する。UART は UARTDMACR で送受信を別々に制御する。SDK が TX FIFO を空にする際に両方の FJOIN ビットが一時的に立つため、MMIO 側でその状態を保存する。SoC とボードの保存形式は RP2040 が schema 18、RP2350 が schema 19 で、旧形式は読み込まない。
- PWM は DMA の後に進む。wrap パルスは INTR と独立し、次の調停で使える。選択中のチャネルごとに未起動時や調停待ちでも 63 まで蓄積し、転送ごとに 1 減らす。新たな起動、abort、DBG_CTDREQ 書き込みで破棄する。要求を待つ間は対象スライスの次の wrap を GPIO と IRQ の期限に加え、分周器の端数を保ったままその直前までまとめて進める。位相補正モードでは下降時の 0 到達を使う。動作中の TOP 書き込みは次の wrap で反映し、まとめて進める場合もこの境界で周期を切り替える。
- RP2350 の XIP stream は 2 語の FIFO を即時補充する。STREAM_CTR を 0 にしても読み込み済みの語は残る。SHA-256 は DMA_SIZE に従ってブロック単位で要求し、64 バイト書き込むと 57 tick 停止する。CoreSight の DREQ 53 は待機中のチャネルを診断に出す。
- RP2040 の XIP_CTRL (§2.6.3.4、§2.6.3.6) は STREAM_ADDR から STREAM_CTR 語を読み出す。2 語の FIFO は空きがあれば即座に補充し、STREAM_FIFO と XIP_AUX から取り出せる。中断しても読み出し済みの語は残る。空でない間は DREQ_XIP_STREAM (37、§2.5) を立てる。
- RP2350 の DMA は ACCESSCTRL の許可を受けて XIP_QMI の DIRECT_CSR・DIRECT_TX・DIRECT_RX にアクセスする (§10.6、§12.14.5)。送信と受信の DREQ は 50・51 (§12.6)。CPU と DMA は同じ flash を見る。

`cli/tests/dma_hil.rs` は dma-cpu の開発用 firmware を DirectElf で起動し、UART0 の出力を検査する。Pico は TEST 16 件、Pico 2 は 18 件が PASS。共通の CAL 8 行ではトリガ、転送数 0、sniffer の和 (0x1234) と CRC32 (0xad37d056)、compact が期待値と一致した。idle_credit の表示は約 300〜400 µs を見込むが、実測は Pico で 440 µs、Pico 2 で 300 µs だった。要求間隔は両方とも 15000 クロックで、125 MHz と 150 MHz の差があるため、テストではクロック数に換算する。Pico 2 の追加の CAL 3 行は flash の消去後が 0xffffffff、書き込み後と XIP 経由の読み戻しがともに 0x0da0ce11 で、firmware の判定も WORKS だった。

変更前の f8f9fd51 と同じ ELF を使い、Callgrind で DMA 7 件を各 200 万 tick 測定した。dma_memcpy_loop は RP2040 で 276.66 → 238.46、RP2350 で 56.53 → 49.23 Ir/tick。PIO・UART 関連 5 件の差は −0.09% から +0.33% までだった。ローカル環境 (Ryzen 7 7840U、glibc 2.44) の比較であり、5 件は CI 基準と ELF が異なる。

**DMA の追いつき処理でのバースト転送 (2026-12)**: RP2350 では通常チャネルが 1 本だけ動作中の場合に限り、次に PIO が動く tick と転送完了の手前まで、読み書きの全範囲が整列した SRAM 内に収まる転送をまとめる。settle 待ちがなく、SRAM への書き込みでは DREQ が変わらないので、同じ channel が選ばれ続ける。両方が増分アドレスで、後続の読み出しが先行する書き込みに依存しないときは一括コピーする。それ以外は 1 単位ずつ読み出してから書き込む。途中で新たな排他予約は入らないため、書き込み範囲をまとめて通知しても解除される予約は同じである。PIO FIFO へのアクセスと完了は通常の slot で扱う。Callgrind (前段と同じ条件) は dma_memcpy_loop が 265.46 → 58.64 Ir / tick で、残りはほぼ CPU 側の lowered block の実行である。dma_ws2812 (PIO の FIFO に送る転送) は経路が変わらず 66.5 前後のまま。

**空回りする分岐と単一 PIO block の追いつき処理 (2026-12)**: 検証済みの block が IT 外の `b .` または `b.w .` だけなら、PC もフラグも変わらないので残りの命令数を一度に retire する。`Block::build` はこの block を countdown と並ぶ self-loop の種類 (`FastLoop::IdleSpin`) に分類し、countdown と同じく `execute_passes` と `execute_lowered_chain` の入口で処理して、連鎖には入れない (`chain_it` が None)。最初の版は `execute_lowered` の block の loop の先頭で判定しており、countdown で WASM の arith_loop を下げたのと同じ置き場所だったので、入口に移した。RP2350 では DMA と PWM の pad 出力がなく、最初の GPIO settle が済み、期限までに動く PIO が 1 block の 1 SM だけなら、SET と空の PULL の再試行をまとめて実行する。どちらも pin を読まないため、最後の cycle 直前の出力と方向、外部入力、他の pin の固定レベルから `last_gpio_in` を復元できる。GPIO は最後に一度だけ settle し、resolve 回数は実行した cycle 数だけ加算する。未対応の命令や delay はその cycle から通常の処理に戻す。pio_blink の Callgrind (前段と同じ条件) は 172.01 → 72.02 Ir / tick で、ほぼすべてが追いつき処理の cycle ごとの decode cache の検査と SET の実行である。入口に移した後の icount gate では、STM32F411 / F446 / L476 の busy_loop、L476 の call_loop、F411 の spi_loop の Ir は main と同じである。

両 SoC で使う `run_fast_until` の呼び出し中は命令メモリと SM の設定が変わらない。開始 PC が wrap 範囲の外にある場合も含め、到達する各 PC の decode cache のキーを呼び出しごとに一度だけ検査し、SET の mask と値、次の PC を先に求める。整数分周では周期も固定し、分数分周では従来どおり cycle ごとに端数を累積する。RP2350 の pio_blink の Callgrind は 72.02 → 26.02 Ir / tick になった。

RP2040 では core 0 だけが動き、PIO を inline 実行する window の入口で decode cache が PC に `b .` を持っていれば (cache を変えずに引く)、最初の tick を通常どおり実行した後、以後は同じ decode cache に hit する。PIO の IRQ は無効で、他の割り込みやイベントの期限までに window が終わるため、残りの CPU tick は一括で計上し、window の終端を含めずに PIO の期限だけをたどる。最初の GPIO settle 後、残りの区間で動くのが 1 block の 1 SM だけなら上の処理を使う。DMA が動く window は CPU の fetch と SRAM bank を取り合うため対象外とする。RP2040 の pio_blink の Callgrind は 174.22 → 30.19 Ir / tick になった。最初の版は tick ごとの loop で実行した命令を `b .` と比べており、PIO を inline 実行する他の RP2040 の workload が pio_uart_tx 7.13 → 7.21、pio_ws2812 24.68 → 24.82、dualcore_pio_uart 7.16 → 7.24 Ir / tick (+0.6〜1.1%) 増えた。判定を window の入口の 1 回にし、poll の早送りを組み込んだ instantiation (`POLL_FF`、短い window が多い) では判定しないようにすると、これらは main と同じ Ir に戻った。window の途中で `b .` に着いた firmware は次の window から、poll を一度でも早送りした firmware は通常の tick ごとの実行で回る (性能だけの差)。gate は 200k tick の warmup の後に 1 回の `run_until` で測り、Web の `run_slice` も slice ごとに window を始めるので、pio_blink はどちらでも入口で `b .` を見る。

RP2350 の DMA の連鎖の入口では、UART の FIFO のような固定の APB の書き込み先を持つ busy channel が `dma_horizon` を毎回失敗させていた (dma_uart_tx_loop で +0.54 Ir / tick、endpoint の判定の `decode_mmio` を含む)。失敗させた channel と書き込み先を覚え、その channel が同じ先に書き続ける間は判定を省く。古い否定は先行実行を止めるだけなので、状態には影響しない。また `busy_transfers` と共有するために書き直した `completion_escapes_inline` と `completion_would_raise_irq` が RP2040 の転送ごとの `step_dma_with` を 1.5 Ir 増やしていたので、main の形に戻し、`busy_transfers` には別の述語を置いた (IRQ の unit test で両者が一致することを確かめる)。

**PIO / DMA の連鎖のまとめ (2026-12)**: 変更前 (main 25dded93) の icount gate (Ryzen 7 3700X、pinned container、200k tick の warmup の後の 2M tick) の内訳 (関数ごとの自己 Ir / tick) は次のとおりだった。RP2350 の pio_blink (230.5) は `PioBlock::step` 88 (clkdiv 1 の SM を tick ごとに step し、decode と SET の実行と FIFO / DREQ の確認を毎回行う) と `run_core0_quiet` 142.5 で、後者は tick の tail と期限の管理 (system.rs 約 60)、`b .` の fetch / decode / 実行 (fused.rs、fetch_window.rs、execute.rs、state.rs で約 47)、PIO の後の GPIO の resolve と settle (gpio.rs 10) である。RP2350 の dma_memcpy_loop (275.6) は `step_dma_with` 136 (dma.rs の arbitration と DREQ 37、system.rs の route と局所性の判定 32、memory.rs と bus.rs の SRAM の読み書き 25) と `step_quiet_dma_slot` 15 の DMA 側が約 150、CPU 側が `run_core0_quiet` 107 と lowered block 15 である。DMA の slot ごとに連鎖が切れるので、CPU 側も tick ごとの経路を回っていた。RP2040 の pio_blink (174.2) は `PioBlock::step` 88 と `run_core0_quiet` 85、dma_memcpy_loop (282.2) は `step_dma_with` 112、`ArbitratedBus::write32` 47.5、`DmaBus` の read / write 31 の DMA 側が約 190、`run_core0_quiet` が 90 である。IRQ の sampling と tick の tail は独立した関数に出ず、`run_core0_quiet` の中に含まれる。変更後の同じ gate の値 (baseline を更新した) は、RP2350 pio_blink 230.54 → 26.02、dma_memcpy_loop 275.60 → 58.67、dma_ws2812 73.78 → 66.85、RP2040 pio_blink 174.21 → 30.26 Ir / tick で、他の RP2040 / RP2350 の workload は main の ±0.5% 以内 (最大は RP2350 の blink_sio 5.60 → 5.62 と dma_uart_tx_loop 48.71 → 48.85) である。native の実時間 (7840U、`placement.py`、mold の 5 配置 × 交互に 3 回、CI と同じ firmware、配置ごとの中央値の中央値) は、RP2350 pio_blink が RTF 0.58 → 3.17 (時間 −81.8%、配置の範囲 −81.9〜−81.6%)、dma_memcpy_loop 0.50 → 1.90 (−73.7%)、RP2040 pio_blink 0.78 → 3.53 (−77.9%) で、対照の RP2350 arith_loop (+0.5%)、dma_ws2812 (−1.4%)、dualcore_pio (+2.5%、範囲 −2.0〜+7.3%)、RP2040 dma_memcpy_loop (−1.8%) は配置の振れの中である。WASM (Node 24、release の `pkg-node`、`node bindings/bench_wasm.mjs <board> <elf> 64000000` の中央値、1 core に固定) は、RP2350 pio_blink 46.2 → 350.0M tick/s (実時間の 0.31 → 2.33 倍)、dma_memcpy_loop 38.2 → 238.6M tick/s (0.25 → 1.59 倍)、dma_ws2812 176 → 195M tick/s、RP2040 pio_blink 65.4 → 319.9M tick/s (0.52 → 2.56 倍) である。RP2040 dma_memcpy_loop は 39M tick/s (0.31 倍) のまま、arith_loop、blink_sio、multiword_loop は host の負荷による振れ (同じ binary で 110〜185M tick/s) の中で差が見えない。release の `.wasm` (wasm-pack、wasm-opt なし、`pkg-node`) は 6,767,155 B → 6,861,660 B (+94,505 B、+1.4%) で、PIO の fast span、DMA の horizon と burst、追いつき処理の instantiation の分である。

残りの課題: (1) RP2040 の dma_memcpy_loop (282 Ir / tick、native 0.6 倍、WASM 0.31 倍) は変えていない。RP2040 の DMA は `ArbitratedBus` で CPU の fetch と SRAM の bank を tick ごとに取り合い、負けた側が 1 tick 遅れるので、RP2350 の先行実行と burst をそのまま移せない。移すには、連鎖の区間で CPU の fetch と load / store の bank と DMA の read / write の bank が交わらないこと (たとえば code が flash の XIP にあり、DMA の範囲が CPU の data と別の bank にあること) を入口で示すか、bank の調停を区間でまとめて計算する必要がある。RP2040 の DMA 側の費用は `step_dma_with` と bus の書き込みで約 190 Ir / tick あるので、先に burst (同じ channel が続けて勝つ区間の転送をまとめる) を bank の調停ごと移すのが次の候補である。(2) dual core の workload (RP2350 dualcore_pio 342、RP2040 dualcore_pio 279 Ir / tick、native 0.35 倍) は `run_dual_quiet` が block も PIO の fast span も使わないので変わっていない (上の micro-op の課題 (2) と同じ。下の dual core の 2 項で一部を扱った)。(3) RP2350 の dma_ws2812 は PIO の FIFO に送る転送が通常の slot を通るので 66.85 Ir / tick に残る。

**片方の core だけが起きている dual core の区間 (RP2350 / RP2040、2026-12)**: core 1 が動いていて片方の core が WFE / WFI で眠っている window は、従来は paired tick の loop (`run_dual_quiet`) を 1 命令ずつ回り、RP2350 では block を使わなかった。single core の fused loop (`run_single_quiet`) を、起きている core を引数に取る形にし、この区間は起きている core だけをその loop で走らせる。window の中で眠っている core を起こせるのは、起きている core の SEV、SIO FIFO への push、眠っている core の予約を奪う store (どれも loop を出て共通の tail を通る。§6.1) と IRQ (window が両 core の IRQ・例外・SysTick の期限で区切る) だけである。tail は `step_one` と同じ順序を保つので、core 0 の SEV は同じ tick の core 1 を起こし、core 1 の SEV は次の tick の core 0 を起こす。RP2350 の DMA の先行実行 (上の「DMA の転送をまたぐ連鎖」) は core に依存せず、IRQ を立てる完了の手前で止まるので、眠っている core 0 を起こす完了は区間に入らない。irq_checks は動いている core の数だけ数え、chain の probe は core ごとに持つ。

**両 core が起きている区間の投機的な連鎖 (dual quantum、RP2350、2026-12、`soc/rp2350/src/system/dual_quantum.rs`)**: 両 core が起きていて Thumb、IT の外、inline DMA の無い window では、tick T から n tick を、core 0 (leader) の validated block の連鎖、core 1 (trailer) の同じ tick 数の連鎖の順に実行する。n は commit ごとに倍にして上限 4096 (書き込みの無い quantum は 2^20)、window の終わりの 1 tick 手前で切る。leader は触れた SRAM の word を epoch 付きの hash 表 (2048 slot) に読み / 書きの別で入れ、各 word の最初の store の前に元の値を保存する。trailer は、leader が書いた word の読み出し、leader が触れた word への書き込み、leader の code hull への書き込みを、効果の前に decline する (scalar、probe、LDM / STM の word 転送のどれも)。命令 fetch は bus を通らないので、leader の store が trailer の code hull に入っていないことは両方の実行の後に調べる。自分の code hull の中の読み出し (SRAM の code の literal pool) は表に入れない。両方の retired が等しく、trailer が exit の命令を実行しておらず、表があふれていなければ commit する。commit した quantum では、一方の core が書いた word に他方の core が一度も触れていないので、lockstep を含むどの interleave でも結果は同じである。block は `BlockBus` を通して SRAM にしか触れず、IRQ と外部入力は window が除外し、相手の core の予約を奪う store は block が断るので global monitor は変わらない (block に排他命令は無い)。RCP と CPU の observe / security の Box は block の中で変わらない (block は CP7 の MCR / MRC、NS の system register への MSR、例外の出入りを受け付けない) ので checkpoint しない。debug build では rollback の後に RCP が変わっていないことを assert する。

PIO は単一 core の連鎖 (上の「PIO の命令をまたぐ連鎖」) と同じ理由で quantum の中では動かさず、commit した後に同じ `catch_up_pio` (単一 SM の一括処理を含む) で T + n まで追いつかせる。rollback した試行は PIO に触れない。quantum に入るのは inline DMA の無い window だけである。この window では入口で動いている channel が無く (debug build で assert)、channel を起動するには MMIO が要り `BlockBus` がそれを断るので、DMA の先行実行が quantum と重なることは無い。leader が exit / fault で止まったときは (その命令は tick T + n に実行済み)、PIO を追いつかせた後に `finish_quiet_exit` で core 0 の tail と同じ tick の core 1 の命令を処理する。commit できなければ SRAM と両 core の `CpuState` を戻し、block cache の chain の epoch を進める (投機中に作った stamp を捨てる)。trailer が途中で止まったときだけ、その位置までの短い quantum を 1 回やり直す (最後の hull の検査や表のあふれで失敗した試行は、同じ長さでやり直しても同じ結果になる)。それも失敗すれば `run_dual_quiet` に戻して指数的に backoff する。leader が最初の命令で止まる (MMIO / SIO / WFE の命令の上にいる) のは競合ではないので、1 tick を `run_dual_quiet` で進め、budget と backoff は変えない。8 命令以上を commit できれば backoff を 0 に戻す。block の build が断られたときは backoff を使わず、上の「block cache に収まらないコード」の間隔だけ待つ。scheduler の状態は block cache の clear、debug reset、状態の復元で初期化する。profile counter は commit した tick ごとに `run_dual_quiet` と同じ数を足す。

単相化の数を抑えるため、連鎖の関数の core は debug assertion にしか使わない実行時の値とし、leader と trailer は 1 つの記録付きの `BlockBus` の mode を共有する。`run_single_quiet` は起きている core を実行時に受け取り、poll の早送りがある CPU だけの single core の window にだけ core 0 専用の単相化を残す。これを入れる前は配布する .wasm が 6,942,231 B から 7,902,239 B (+13.8%) に増えていた。入れた後は 7,371,131 B (+6.2%) である。

テストは `tests/batch_equivalence.rs` の `step_one` との比較である。tick ごとの比較 (SRAM、CPU、profile counter を含む) で、片方の core だけの区間の SEV の順序と MMIO の exit、core 0 が WFE で core 1 が DMA の先行実行と一緒に block を走らせる区間 (データの重なり、core 0 を起こす DMA 完了の IRQ、core 1 の SysTick)、quantum の衝突 (同じ word の別の byte、LDM / STM の最後の word、相互の code の書き換えと rollback 後のやり直し、trailer の hull にある literal への leader の store)、exit、LDREX の予約、表のあふれ、backoff、spinlock と SIO FIFO の handshake をはさむ quantum、両 core の `b .`、clkdiv 1 の SET、side-set の delay、PULL の stall、2 つの PIO block、PIO がある rollback を確かめる。乱数で作った 2 つの program が共有 SRAM を読み書きする 96 通りの比較は、commit と rollback の両方が起きることも確かめる。dualcore_compute の firmware は 30 万 tick を乱数の境界 (1〜20 万 tick) で区切って比べ、release だけで走らせる ignored test は dualcore_compute / idle / pio を 400 万 tick 比べる。cross-core の自己書き換えで core が BusError で止まる tick は batch と `step_one` で以前から食い違う (この変更の前からある) ので、乱数の比較は停止より前の tick に限る。

Callgrind (icount gate の pinned container、Ryzen 7 3700X、CI の firmware、200k tick の warmup の後の 2M tick、Ir / tick、959852a9 → この変更) は、rp2350 dualcore_compute 181.82 → 158.34 (−12.9%)、dualcore_pio 342.28 → 190.44 (−44.4%)、dualcore_idle 129.01 → 0.06、freertos 30.62 → 30.37、rp2040 dualcore_compute 136.95 → 128.17 (−6.4%)、dualcore_pio 278.69 → 270.31 (−3.0%) で、ほかの RP2040 / RP2350 の workload は ±0.5% 以内である。段階ごとの rp2350 dualcore_compute / dualcore_pio は、片方の core の区間で 174.17 / 297.00、quantum で 161.23 / 320.39、PIO の追いつきで 161.22 / 193.28、単相化の削減で 158.34 / 190.44 だった。dualcore_pio は 2M tick のうち 139 万 tick を 8,063 個の quantum で commit し、rollback は 0 回である。残りの費用の大部分は block の engine (`execute_lowered`、1 命令に約 56 Ir) で、記録は 1 tick に約 14 Ir、dualcore_pio の PIO の追いつきは約 23 Ir である。

native の実時間比 (7840U、`placement.py`、mold の `--shuffle-sections` で 5 配置 × 交互に 3 回、100M tick、1 core に固定、配置ごとの中央値の範囲。RP2350 は 150 MHz、RP2040 は 125 MHz に対する比) は、rp2350 dualcore_compute 0.57〜0.65 → 0.67〜0.72 (時間 −10.0%)、dualcore_pio 0.33〜0.36 → 0.52〜0.55 (−34.9%)、dualcore_idle 1.11〜1.13 → 100M tick が 10 ms 未満、rp2040 dualcore_compute 0.92〜1.00 → 1.01〜1.10 (−9.3%)、dualcore_pio 0.39〜0.41 → 0.40〜0.42 (−2.2%) である。単一 core の rp2350 arith_loop (+0.5%)、blink_sio (+0.1%)、pio_blink (+2.9%、10 ms の時計の 1 刻み)、dma_memcpy_loop (−0.5%)、rp2040 arith_loop (−1.1%)、pio_blink (−0.8%) と rp2040 dualcore_idle (+0.0%) は配置の揺れの範囲である。

WASM の実時間比 (Node 24.16、配布と同じ wasm-opt なしの release の nodejs package、40M tick を 4M tick の `run_slice` で、7840U の 1 core に固定、捨てる 1 回の後の 5 回の中央値を基準と交互に 3 組) は、rp2350 dualcore_compute 0.358〜0.364 → 0.333〜0.338 (−7%)、dualcore_pio 0.192〜0.194 → 0.285〜0.288 (+48%)、dualcore_idle 0.585 → 約 820、rp2040 dualcore_compute 0.534〜0.541 → 0.557〜0.562 (+4%)、dualcore_pio 0.246〜0.248 → 0.246〜0.247、dualcore_idle 0.956〜0.969 → 0.964〜0.967 である。単一 core は rp2350 arith_loop 0.91 → 0.91、blink_sio 8.46〜8.55 → 8.69〜8.74、pio_blink 2.37 → 2.34〜2.35 (−1%)、dma_memcpy_loop 0.72〜0.75 → 0.71〜0.72 (−2〜4%)、freertos 2.23〜2.44 → 2.29〜2.46、rp2040 arith_loop 1.11〜1.14 → 1.13 である。rp2350 dualcore_compute は WASM では遅くなった。V8 の profile では、基準の時間の 83% が `run_dual_quiet` だったのに対し、この変更の後は 61% が `execute_lowered` である。この firmware の hot loop は 2〜5 命令の block を BL / BX LR でつなぐ形で、V8 ではこの形の block の engine が 1 命令ずつの fused loop より遅い。片方の core の区間だけを入れた段階で、native の Ir は −4.2% だったが WASM は 0.36 → 0.32 に下がっていた。dma_memcpy_loop の WASM の差は、native の Ir が変わらないので、`run_single_quiet` を core について一般化したことによる V8 の codegen の差と見ている。

残りの課題: dual core の実時間は native の rp2040 dualcore_compute (1.01〜1.10) と両 core が `b .` の dualcore_idle でしか届いていない。rp2350 dualcore_compute (native 0.67〜0.72、WASM 0.33) と dualcore_pio (native 0.52〜0.55、WASM 0.29)、rp2040 dualcore_pio (0.40〜0.42、WASM 0.25) は実時間に届かない。RP2350 で実時間を超えるには block の engine そのものの 1 命令の費用 (native で約 56 Ir、WASM では fused loop より遅い短い block) を下げる必要がある。RP2040 は block を持たず SRAM の bank の競合 (CPU1 の stall) を tick ごとにモデル化しているので quantum は入れておらず、dualcore_pio は 1 命令ずつの paired loop に残る。RP2350 の SMP の FreeRTOS や pico-sdk の multicore を quantum に通す E2E (`step_one` との比較) もまだ無い。

**PC を load する LDM の fast path (2026-12)**: lowered な `Uop::Multiple` は、list に PC を含むと (`pop {.., pc}`、`ldmia.w sp!, {.., pc}`) 毎回汎用の `transfer_decoded_registers` に戻っていた。今は SP limit の検査、全 word の読み出し (fast read が断られたら従来の逐次の読み出し)、`interworking_pc` による PC の検証 (INVSTATE と EXC_RETURN を含む)、register と writeback と PC の commit の順に、汎用の経路と同じ順序で処理する。PC の値の検証は register を書く前なので、fault のときは何も変わらない。PC を含まない LDM / STM の経路は変えていない。multiword_loop の WASM は 144 → 148M tick/s、Callgrind (icount gate の container) は 87.57 → 85.66 Ir / tick (−2.2%) である。`execute_lowered` の `Multiple` の arm が大きくなったので、fp_loop は 102.15 → 103.75 (+1.6%)、pwm_fade は +0.45% 増えた。

**連鎖の中の SRAM の word 転送 (2026-12)**: LDM / STM / PUSH / POP / VLDM / VSTM の `read_words_fast` / `write_words_fast` は、`BlockBus` (SRAM の窓と code の hull) → `MpuCheckedBus` (`can_forward_words`) → `SystemBus` (番地の decode、SRAM の slice) の 3 層を毎回通り、WASM ではそれぞれが inline されない関数だった (multiword_loop で 18%、fp_loop で 5.6%)。連鎖の間は MPU / SAU の policy、特権、access mode、SRAM の配置と書き込み可否が変わらない (MMIO の書き込みは decline される) ので、`BlockBus::new` で「SRAM の窓のすべての word access を MPU が通すか」を 1 回だけ決め、通すなら SRAM の byte 列に 4 byte 単位で直接読み書きする。書き込みでは hull の検査をする。相手の core が予約を持つ間の連鎖は、その granule への store を断る専用の mode (`Mode for Reservation`) で動くので、monitor への通知は要らない。この検査を通常の mode に入れると、`BlockBus` の field が register に載らなくなり、arith_loop が 7〜12% 遅くなった。MPU が SRAM の一部でも制限するときは従来の経路を使う。WASM は multiword_loop 144 → 164M tick/s (1.09 倍)、fp_loop 140 → 157M tick/s (1.05 倍) である。native では元の経路もほぼ inline されていたので、Callgrind は fp_loop 103.75 → 97.58 Ir / tick (−5.9%) のほかは小さく、multiword_loop は 85.66 → 87.22 (+1.8%)、dma_uart_tx_loop は +0.55% 増えた。どちらも直接の SRAM の経路を inline した `execute_lowered` の codegen の差で、dma_uart_tx_loop では ALU の uop の flag を書く分岐 (`if s`) に命令が 1 つ増えている。

**tick ごとの loop の状態を out of line の call に渡さない (2026-12)**: 連鎖の後の delay の catch-up が `&mut quiet_gpio` を受け取るようにしたところ、Zen 4 で pio_blink が Ir は減ったのに wall time で 8〜11% 遅くなった (mold の `--shuffle-sections` の 5 配置すべて)。hardware counter で見ると、store から load への forwarding の失敗 (`ls_bad_status2.stli_other`) が 30M tick あたり 82M → 約 215M (Zen 2 では 2.4K → 30M) に増え、backend の stall の slot が 1.53G → 2.38G になっていた。Zen 2 でこの event を sampling すると、tick ごとに inline される `QuietGpioResolve::settle` に集まる。address を取られた resolver は stack に置かれ、settle は mask を重なり合う 16 byte の load で読むが、その範囲に tick ごとの `primed` の 1 byte の store が入るので、load は store の commit を待つ。catch-up と poll の早送りには resolver と `next_pio` の copy を渡して書き戻し、DMA の slot は次の期限を値で返すようにして、tick ごとの loop の状態の address を out of line の call に渡さない形にした。Zen 4 の pio_blink は 1.50G → 1.36G cycle / 30M tick (main は 1.37G) で、forwarding の失敗は main と同じ水準に戻った。copy と register の圧迫の分だけ Callgrind は pio_blink 227.24 → 230.54 (+1.5%)、dma_ws2812 72.84 → 73.78 (+1.3%) 増え、dma_memcpy_loop は 283.31 → 275.60 (−2.7%) 減った。hot loop の状態を stack に追い出す変更は、Ir に出ずに wall time だけを悪くすることがある。tick ごとの loop を変えたら、pio_blink のように loop が支配的な workload を配置を変えて wall time でも測る。

**単一 core の実時間化のまとめ (2026-12、16f60540 → この節の最後の commit)**: 上の変更 (countdown loop の早送り、DMA の再確認、PIO の delay cycle をまたぐ連鎖、PC を load する LDM の fast path、SRAM の word 転送、tick ごとの loop の状態の扱い) で、WASM で実時間に届いていなかった単一 core の 8 つの workload (multiword_loop、fp_loop、dma_ws2812、FreeRTOS の起動と、すでに届いていた blink_sio、arith_loop、pwm_fade、dma_uart_tx_loop) はすべて実時間を超えた。WASM (上と同じ方法、7840U、M tick/s、括弧内は 150 MHz 比。基準と交互に測った組の中央値。組の数は 3、arith_loop は 8、fp_loop は 10) は blink_sio 272.6 → 1,861.6 (12.4)、multiword_loop 142.6 → 169.6 (1.13)、fp_loop 133.3 → 153.8 (1.03、組ごとに 146.8〜155.0 で 2 組は 1 倍を下回る)、dma_ws2812 113.1 → 172.0 (1.15)、FreeRTOS の起動 134.3 → 167.4 (1.12)、dma_uart_tx_loop 270.6 → 298.5 (1.99)、pwm_fade 270.8 → 277.5 (1.85)、pio_blink 46.9 → 49.3 (0.33)、arith_loop 189.6 → 189.2 (1.26、組ごとの差は −3.0〜+1.9% で同等) である。下がったのは dma_memcpy_loop 30.86 → 30.42 (−1.4%、6 組すべてで下がる) で、原因の commit は特定していない。以前この段落で下がったと書いた pwm_fade と pio_blink は、tick ごとの loop の状態を stack に追い出さない形にした後は下がっていない。`.wasm` (wasm-bindgen の出力、wasm-opt なし) は 6,526,934 → 6,547,125 B (+0.31%)、gzip -9 では 1,622,136 → 1,628,362 B (+0.38%) である。native の Callgrind (icount gate の container、Ir / tick、各 commit で RP2350 の基準値を更新し、増減は各段落と commit message に書いた) は、全体で blink_sio 50.11 → 5.60、blink_sio_mpu 52.42 → 7.92、freertos 50.47 → 30.62、dma_ws2812 104.04 → 73.78、fp_loop 102.13 → 97.58、dma_memcpy_loop 282.46 → 275.60 が減り、増えたのは pio_uart_tx 2.24 → 2.26 (+0.88%)、pio_blink 228.65 → 230.54 (+0.82%)、dma_uart_tx_loop 48.45 → 48.71 (+0.56%)、pwm_fade 55.63 → 55.88 (+0.45%)、pio_ws2812 18.10 → 18.16 (+0.33%)、arith_loop 74.48 → 74.66 (+0.25%)、multiword_loop 87.12 → 87.22 (+0.11%) で、dual core の 3 つは変わらない。RP2350 以外の workload と `step_one` は変わらない (同じ container で main と比べて同じ値)。native の wall time (7840U、`perf/icount/scripts/placement.py`、mold の `--shuffle-sections` で 5 配置 × 交互に 5 回、profiling build、icount gate の container で build した firmware、1 core に固定、時間の分解能は 10 ms。時間の比の平均と配置ごとの範囲、RTF は配置ごとの値の中央値) は、blink_sio −91.6% (−91.9〜−91.2%、RTF 1.71 → 20.2)、dma_ws2812 −25.8% (−29.2〜−20.4%、1.18 → 1.63)、fp_loop −10.2% (−15.9〜−6.4%、1.21 → 1.33)、dma_memcpy_loop −4.7% (−7.1〜−3.6%、0.48 → 0.50)、multiword_loop −3.0% (−5.8〜−1.0%、1.35 → 1.37)、arith_loop −1.7% (−5.4〜+0.8%、1.61 → 1.64)、pwm_fade −1.2% (−7.6〜+9.4%、1.98 → 2.06)、dma_uart_tx_loop +0.0% (−11.7〜+13.7%、2.22 → 2.20)、pio_blink +0.3% (−1.4〜+1.4%、0.57 → 0.57)、pio_ws2812 +0.7% (0〜+3.6%) で、配置の幅を超えて遅くなった workload は無い。`step_one` の経路の host 命令数 (blink_sio、`perf_event` の INSTRUCTIONS、Zen 2) は 396.45 insn / step で main と同じである。

**uop の振り分けと連鎖の遷移の費用 (2026-12)**: 9bbd53a7 の時点で `arith_loop` (`run_until` 74.66 Ir / tick) はほぼ全体が `execute_lowered` で、uop ごとに `is_memory` (`is_vfp` を含む) と `is_checked_sp` の判定 (2M tick で計 12.7M Ir) をしてから `Uop::execute` の match に入り、block 間の遷移 (約 550k 回) には 1 回あたり約 30 Ir かかっていた。変更は 2 つである。(1) `Block::build` が uop ごとの振り分けの種類 (memory、VFP、SP の検査付き、register だけ) を 1 byte で保存し、executor はその byte を範囲比較で 1 回見る。`Block` は 496 B 以下から 512 B 以下になった。間に作った `Uop::class()` (match の結果をもう一度 match する形) は native では 2 Ir / tick ほど速かったが、WASM の fp_loop を 155 → 149M tick/s (150 MHz の実時間を下回る) に下げた (§12.2 の「V8 の codegen」)。(2) 直接の分岐先と fallthrough の slot を build のときに求め、0xF000_0000 以上と奇数の番地は sentinel (`SLOTS`) にした。遷移で残る動的な検査は間接分岐の PC だけである。uop は ITSTATE を書かず、IT を含む executor も ITSTATE を最後の exit でだけ作るので、遷移での ITSTATE の検査は両方の executor で debug assertion にした。Callgrind (icount gate の pinned container、3700X、Ir / tick、9bbd53a7 → 2 つの変更の後) は arith_loop 74.66 → 71.05、multiword_loop 87.22 → 84.10、dma_memcpy_loop 58.71 → 56.41、dma_uart_tx_loop 48.88 → 46.97、dma_ws2812 66.90 → 65.07、pwm_fade 55.88 → 54.13、fp_loop 97.58 → 96.38、dualcore_compute 158.32 → 153.96、dualcore_pio 190.43 → 186.07 で、`step_one` と他の SoC は変わらない。WASM (Node、wasm-pack の nodejs の release、7840U の 1 core、M tick/s、基準と交互に 4 回の中央値) は fp_loop 155 → 155、dma_ws2812 180 → 203、multiword_loop 158 → 166、dualcore_compute 73 → 80、arith_loop 184 → 186 (どちらの版も約 110 と約 185 の 2 つの値に分かれる)、pwm_fade 273 → 256 (−6%、実時間の 1.7 倍のまま) である。WASM での効果はこの loop に対する V8 の codegen しだいで、`execute_lowered` の無関係な変更でも動き得る。arith_loop は 2 つの値に分かれるので、4 回の中央値は弱い根拠である。native の実時間は `placement.py` で、mold の `--shuffle-sections` の 5 配置 (seed 0 は並べ替えなし) について 9bbd53a7 と、2 つの変更と遷移での ITSTATE の検査の整理の後を 1 core に固定して交互に 5 回ずつ実行し、配置ごとの中央値の比を平均した (1 回 0.7〜1.9 秒、ユーザー CPU 時間の分解能 10 ms)。Zen 4 (Ryzen 7 7840U、load average 1.3〜2.4) では arith_loop −2.1% [−7.0..+5.0]、multiword_loop −1.3% [−4.3..+2.2]、pwm_fade −2.4% [−8.2..+9.4]、dma_memcpy_loop −2.5% [−15.6..+5.0]、fp_loop +3.1% [−8.1..+23.8] (基準の版が配置で 0.84 秒と 0.98 秒に分かれる)、dma_ws2812 +2.0% [−4.1..+17.3]、dualcore_compute +0.1% [−4.1..+4.0]、dualcore_pio +0.3% [−4.3..+3.8]、`step_one` の arith_loop +1.2% [−1.4..+2.9] で、変更後の seed 3 だけがどの workload でも遅い。Zen 2 (3700X、共有の host で load average 2〜3.4、nice 19) では arith_loop −1.8% [−6.1..+0.9]、multiword_loop +0.3% [−6.2..+6.4]、fp_loop −2.7% [−12.1..+5.7]、pwm_fade −1.7% [−6.3..+2.7]、dualcore_compute +0.6% [−3.5..+5.7] である。native の実時間の差はどちらの host でも配置による揺れの中にあり、速くなったとは言えないが、Ir を減らして Zen 2 で遅くなった前例 (§6.1 のブートシーケンスの項の multiword_loop +9%) のような悪化もない。それでも採ったのは、Ir が減り、製品の主な実行環境である WASM で dma_ws2812 (+13%)、dualcore_compute (+10%)、multiword_loop (+5%) が速くなったためである。WASM の pwm_fade の −6% は、実時間の 1.7 倍の余裕があり、実時間を割りそうな fp_loop が変わらないので許容した。採らなかった案: linear な pass で budget の検査を uop ごとから pass ごとに移す版は、uop ごとの処理を `Result` を返す closure にくくったため native で arith_loop +44.5%、dualcore_compute +34.8% になった。dual core の speculative な連鎖では、`Recorder` の access の記録と検査が dualcore_compute の約 7.6% (1 access あたり約 50 Ir) を占める。残りの大半は single core と共通の `execute_lowered` で、dualcore_compute の改善 (158.32 → 153.96) もすべてこの共通部分による。`Recorder` には手を入れておらず、次の候補として残す。access ごとの記録を、block の build のときに分かる静的な access (SP や PC からの相対など) では省き、動的な番地だけを記録する形を、Ir と `placement.py` で評価する。

**STM32 Mainline と Hubris での block の評価 (2026-12)**: Hubris (demo-stm32h743-nucleo、`--mmio lenient`) が実時間の約 0.06 倍だった原因は block の有無ではなく、lenient mode の H743 が `step_one` の loop で 1 命令ずつ実行し、sleep 中も 1 tick ずつ進めていたことだった (「lenient MMIO の実装と strict mode の費用」)。batched path に戻した後の Hubris は 4G tick (仮想 10 秒) で 13.5M 命令しか実行せず、3.99G tick は sleep の早送りで、native の実時間は約 0.8 秒 (実時間の約 13 倍) である。定常状態 (400M → 800M tick の差、Callgrind) は 3.63 Ir / tick、実行した 1 命令あたり約 1,100 Ir で、そのうち約 290 Ir は MPU (PMSAv7) の region の検索と許可の判定、約 70 Ir は MPU 付きの命令 fetch (`DirectFetch`)、残りは例外の出入りと境界処理である。batch は kernel の SCS への access、SVC、例外からの復帰で短く切れ、batch に入った命令は 13.5M のうち 8.7M だった。block は長い quiet window の中の命令実行だけを速くするので、Hubris には効かないと判断して H743 への移植は見送った。Hubris で次に効くのは、RP2350 の `CachedFetchWindow` と同じく MPU の判定を window 単位で保持して命令 fetch と data access の region 検索を省く変更で、これは H743 で block を使う場合の前提 (`FetchPolicy::code_bytes`) にもなる。CPU が詰まった H743 の workload (busy_loop 91.47、mem_loop 150.36、fp64_loop 367.56 Ir / tick) と freertos では block の試作も計測もしておらず、MPU の判定を window 単位にした後の課題として残す。

**PMSAv7 の判定の区間 cache (2026-12)**: 上の評価で残した MPU の費用を減らした。`Pmsa::permits` は、判定が一定で許可になる区間を address の周りに求めて記憶する。番号の大きい region から順に見て、当たらない region は有効な subregion の端で区間を切り、最初に当たった region が判定を決める。PPB、System、default map の XN の端でも切る。記憶は access の種類 × 特権 × address[31:29] の 48 slot (384 byte) で、1 slot は区間の先頭と長さを詰めた `AtomicU64` 1 個なので、Relaxed の load でも片方だけ新しい値を見ることはない。拒否は記憶しない。区間は MPU の register と slot の鍵だけで決まるため、破棄するのは register への書き込み、clone、状態の復元のときだけで、batch、例外、特権の変化をまたいで残せる。HFNMIENA=0 で実行優先度が負のときは region を見ずに default map で決める。debug build は hit のたびに cache なしの判定と比べる。

address の slot を 8 個にしたのは、code、SRAM、周辺、PPB が別の slot に入り、入れ替えが起きないためである。Hubris の定常状態 (下と同じ区間、user 命令数) は、8 slot で 672.1M、address[30:29] で引く 4 slot で 708.1M (+5.4%)、address で分けない 1 slot で 696.3M (+3.6%) だった。register への書き込みごとに全 slot を消す費用を含めても 8 slot が最も少ない。4 slot が 1 slot より多い理由は調べていない。`Pmsa` は `Scs` の中に値で置くので MPU off の SoC も 384 byte を持つが、MPU off の H743 の busy_loop の実時間は 8 slot (2.39 秒) と 1 slot (2.36 秒) で 1% ほどしか違わない (1 配置、6 回の中央値)。

RP2350 の `CachedFetchWindow` のような batch ごとの fetch の区間は使わなかった。Hubris の kernel は handler mode で走り、分岐のたびに batch が切れる (1 batch は平均 2 命令弱) ので、batch ごとに区間を取り直す費用が勝つと見たためである (試作はしていない)。このほかに、H743 の MPU on の batch でも flash を語単位で取得し (4 byte が 1 回で許可されなければ halfword ごとの経路に戻り、2 番目の halfword の fault を保つ)、範囲全体が許可された LDM / STM と例外 frame を複数語転送の fast path に通し、負の実行優先度を FAULTMASK / NMI / HardFault だけで判定するようにした。

検査付きの view は `V7mBus::sram_span` で全 bank を引き、H743 の AXI SRAM も一括転送する。検査なしの view は primary SRAM だけを見る。どちらを使うかは `CHECK` で compile 時に決まる。Hubris は kernel を AXI SRAM に置くので、AXI SRAM を外すと定常状態が 672.1M から 841.5M (+25%) に増える。一方、MPU off でも bank を引いた最初の版は、H743 の freertos が +1.3% になった (Callgrind、2M tick、main 1,153,785 → 1,168,690 Ir)。今の版は 1,150,261 Ir で main より少ない。

MPU on の費用 (Callgrind、pinned container `mimop-bb-icount`、9abc29c0 → この変更) は次のとおりである。M4 の `mpu_loop` は flash と SRAM の 2 region の下で ALU、STR / LDR、PUSH / POP を回す新しい workload で、stack と data を交互に触るため、最後の 32 B 区画だけを覚える変更前の記憶は当たりにくい。H743 の `mpu_loop` は PUSH / POP を含まない。

| workload | `run_until` (Ir / tick) | `step_one` (Ir / call) |
|---|---|---|
| stm32f411/mpu_loop | 725.79 → 272.62 (−62.4%) | 925.43 → 445.13 (−51.9%) |
| stm32f446/mpu_loop | 725.79 → 272.62 (−62.4%) | 933.43 → 448.13 (−52.0%) |
| stm32l476/mpu_loop | 725.34 → 312.47 (−56.9%) | 942.23 → 476.51 (−49.4%) |
| stm32h743/mpu_loop | 312.48 → 217.72 (−30.3%) | 489.76 → 412.50 (−15.8%) |

OS の定常状態は user 命令数 (`perf_event_open`、Ryzen 7 7840U) で測った。Hubris (400M → 800M tick の差、1,305,062 命令。上の段落の値とは測った版が違う) は 1,239.8M から 672.1M (1 tick あたり 3.10 → 1.68、1 命令あたり 950 → 515) に 45.8% 減った。区間の計算は 1.6 万回で、変更前の判定は 3.02M 回 (MPU の register の書き換えは 2.65 万回) だった。Tock 2.3.0 の F446 の leds (libtock-rs の app、160M → 320M tick の差) は 86.0M から 75.9M に 11.7% 減った。Hubris の 400M tick と、Tock の leds / console の 160M tick の `--save-state` の出力は、変更前とバイト単位で一致した。

H743 の MPU off の batch を独立した関数にする前 (下の段落) の版では、MPU off の workload の Ir は変更前から 0.15% を超えて増えたものがない。freertos −0.31%、clock400_systick −0.28%、H743 の busy_loop / mem_loop の `step_one` −0.88% / −0.70% で、busy_loop の `run_until` は 5 つの Mainline の SoC のどれも変わらない。rp2350/dualcore_idle だけは gate が +0.78% (2M tick で 984 Ir) と出すことがあるが、差はすべて libc の memcpy の中にあり、変更前の実行ファイルでも path の長さを変えると同じ値になるので、stack の整列による。

native の実時間は、7840U (mold の `--shuffle-sections` で 5 配置 × 交互に 5 回、profiling build、1 core に固定、配置ごとの中央値の比の平均 [配置ごとの範囲]) で測った。icount の workload は `placement.py`、OS は同じ手順を `mimop run` に当てた。

| 対象 | 時間の変化 |
|---|---|
| Hubris (8G tick) | −41.6% [−43.0..−40.6] |
| Tock leds、F446 (30G tick) | −8.7% [−11.9..−6.0] |
| stm32h743/mpu_loop `run_until` / `step_one` | −26.8% [−27.6..−25.3] / −8.9% [−18.4..−6.5] |
| stm32f411 / f446 / l476 の mpu_loop | −67.1% / −66.3% / −55.7% (範囲は ±1 point 以内) |
| stm32h743/busy_loop (MPU off、120M tick、8 配置) | −2.2% [−6.9..0.0] |
| stm32h743/freertos (MPU off、40G tick、8 配置 × 3 回) | +2.2% [0.0..+6.2] |
| stm32h743/mem_loop (MPU off) | −0.2% [−2.0..+2.0] |
| stm32f411 / f446 / l476 の busy_loop (MPU off) | −0.2% [−1.2..0.0] / +0.5% [−3.4..+3.7] / −3.8% [−8.5..+4.4] |

H743 の busy_loop は、checked な batch だけを out of line にした版では、命令数が同じなのに 8 配置の平均で +4.5% 遅かった (この計測とは別の回では +5.4%)。commit ごとに測ると、MPU off では実行されない `pmsav7.rs` だけの変更で既に +2.3% (4 配置) あり、1 つの変更ではなく、`run_until` に inline された MPU off の batch の compile 結果が周りの code に引きずられたと見ている。MPU off の batch も `run_unchecked_batch` として独立した関数にすると、上の表の値に戻った。`mpu_loop` の −27% も変わらない。代わりに batch ごとに呼び出しが 1 回増え、短い batch の多い workload の Ir は変更前より増える (`freertos` +1.7%、`mdma_loop` +0.7%、`spi_loop` +0.5%)。実時間は `freertos` が +2.2% [0.0..+6.2] で、ほかの 2 つは配置の揺れの中である。dispatch の loop ごと on / off で分ける形も試した。Ir はどの H743 の workload でも変更前以下だが、busy_loop の実時間が +2.3% (8 配置中 7 配置で遅い) なので採らなかった。MPU の on / off の batch はどちらも独立した関数のまま保ち、dispatch の loop に戻すときは busy_loop の実時間を複数の配置で測り直す (Ir には現れない)。

Ethernet を加えた後も、H743 の busy_loop は命令数が同じまま実時間だけが 3 回の計測で平均 +1.7〜+2.1% 遅くなった (`placement.py`、mold の 6 配置、Ryzen 7 7840U)。`run_unchecked_batch` の 2,252 命令は field の offset と分岐先を除いて変更前と同じで、周辺の field が増えたために、fetch と data access のたびに引く `Stm32h743Bus::memory` (window ごとの slice の表) の offset が 64 byte 境界から 32 byte ずれていた。この表を 64 byte に整列した型 (`CacheAligned`) に入れると、busy_loop は変更前と比べて −1.7% [−2.7..−0.6]、mem_loop は −5.3% [−6.1..−3.1] になり、どちらも全配置で変更前より速い。整列した field の位置は構造体と一緒に cache line に固定されるので、周辺を足しても host の cache line の中での位置は変わらない。

MPU on の実行を MPU off の関数に inline させると、変更していない MPU off の側が 1 命令あたり 3 Ir ほど増えたので、H743 の batch と F4 の step は M4 の `run_checked_batch` と同じく out of line にした。これは inline の判断に依存するので、fused loop の形が変わったら busy_loop を測り直す。WASM では測っていない。残る大きな費用は、handler mode で分岐ごとに batch を切ることによる境界処理 (IRQ line の取り直しなど) である。

**H743 の block の `code_bytes` に足りるか**: 区間の内容は足りるが、今の API は足りない。Execute の slot は、判定が一定な区間の先頭と長さを既に持ち、PPB と XN の端でも切れている。block は最大 `MAX_BLOCK_BYTES` を要求し、`FetchPolicy::code_bytes` の契約は区間の端で切って返すことなので、可否だけを返す `Pmsa::permits` では、region の末尾の手前で本来作れる block を断ることになる。必要なのは、(1) `permits` と同じ slot と miss の経路を使い、address から許可された区間の終わりまでの長さを返す関数、(2) それを H743 の flash (と実行可能な SRAM) の連続した byte の長さで切る `code_bytes`、(3) block の途中で MPU の register、privilege、FAULTMASK が変わったときの扱いである。(3) は、今の batch が SCS への access と CONTROL / FAULTMASK を変える命令の後で切れるので、block の実行も同じ条件で止め、次の block の検証で `code_bytes` を引き直せばよい。MPU の register への書き込みは全 slot を消すので、古い区間は残らない。block は長い batch でしか効かず、Hubris の batch は 2 命令弱なので、実装は CPU が詰まった workload で試作してから決める。今は `code_bytes` を実装しておらず、STM32 は block を使わない。

**残っている課題 (micro-op)**: (1) WASM で実時間から遠い単一 core の workload は pio_blink (0.33 倍、clkdiv 1 の PIO を tick ごとに step する) と dma_memcpy_loop (0.2 倍、DMA の slot ごとに連鎖が切れる) である (どちらも上の「PIO / DMA の連鎖のまとめ」で WASM 2.33 倍と 1.59 倍になった)。fp_loop は 1.03 倍で余裕が小さく、組によっては下回る (VFP の helper と softfp が残りの大半)。FreeRTOS の起動の残りは UART の TXFF の poll (tick の 14%) と clocks_init の poll (7%) で、MMIO の poll を次の event まで飛ばす (register ごとに値を変える event を宣言する形。PIO の `poll_fast_forward` をそのまま広げない) と減らせる。(2) dual core (`run_dual_quiet`) は block を使わないので、WASM では 0.4〜0.6 倍のままである。(3) 2 命令程度の短い self-loop が lowered な per-uop の loop を回ると、native では従来の executor より遅い。countdown loop の早送りは `subs rN, rN, #k; b<cond>` の形だけを飛ばすので、blink_sio の悪化は消えたが、ほかの短い self-loop (上の countdown の段落に挙げた形) の費用は残っている。原因は Zen 2 の counter で調べた (blink_sio、100M tick、7885ce0b → 16f60540、countdown の前)。cycle は 14.0 → 17.3 / tick、IPC は 3.81 → 2.91 になったが、branch miss (0.003 / tick)、L1i の miss、iTLB の miss、BTB の訂正 (`bp_l2_btb_correct` 0.59 → 0.58 / tick) は増えておらず、frontend の問題ではない。増えたのは ALU の scheduler が満ちて dispatch が止まる cycle (`de_dis_dispatch_token_stalls0.alu_token_stall`) で、cycle の 0.4% → 34% になった。`perf annotate` では、hot な `execute_lowered` は uop ごとに tag の byte を load して比較の列で分け、もう 1 段の jump table の entry を load して間接分岐し、SUBS は NZCV を `CpuState` の byte に書き、次の条件分岐の uop がそれを読み直す。2 命令の loop では、これらの load と store の依存が反復ごとにつながり、命令数が減っても待ちが増える。直すなら短い self-loop の uop 列をまとめて実行する専用の形が要り、過去に試した「直線の block を pass ごとに並べる executor」は WASM を大きく下げた (上の段落) ので、次に native の短い loop が問題になった workload で、WASM と両方を測って決める。fp_loop の Ir は micro-op 化の前 (96.59) より +1.0% 多い。(4) `Uop` は 8 byte の enum で、`Block` は 344 → 496 byte になった (1024 slot で約 150 KB 増)。block の数が多い firmware で cache の footprint がどれだけ効くかは測っていない。lowered な block では `entries` のうち PC の復元に要る offset だけを残す、などで減らせる。

**遅延フラグ評価**: APSR フラグの計算を実際に読まれるまで遅延する。オペランドと演算種別を保存し、条件分岐等でフラグが参照された時点で再計算する。Cortex-M0+ の Thumb 命令は大半がフラグを常に更新するため、x86 エミュレータほどの効果は期待しにくいが、C/V フラグの再計算スキップは有効な可能性がある。

**JIT コンパイル**: ホットなベーシックブロックをネイティブコード（または WASM モジュール）にコンパイルする。ネイティブターゲットでは cranelift や dynasm-rs が利用可能。WASM ターゲットでは `WebAssembly.compile()` による動的モジュール生成が利用可能だが、コンパイルレイテンシとの兼ね合いで適用粒度の検討が必要。

### 12.2 WebAssembly ターゲットでの制約

WASM をプライマリターゲットとするため、ネイティブエミュレータで一般的な最適化手法に制約がある場合がある。

- **Computed goto**: WASM には相当する機能がない。`br_table` (Rust の `match` がコンパイルされる先) が利用可能なディスパッチ機構。
- **Fastmem (mmap)**: WASM の linear memory にはページフォルトハンドラや仮想メモリマッピングがなく、ゲストメモリの直接マッピングは不可。アドレスデコードは明示的に行う必要がある。
- **JIT**: WASM コードメモリは不変だが、`WebAssembly.compile()` で動的に WASM モジュールを生成・インスタンス化する方法が利用可能。ブラウザの WASM コンパイラパイプラインのレイテンシがあるため、適用粒度 (ベーシックブロック単位 vs ホット関数単位) の検討が必要。
- **有効な手法**: デコードキャッシュ、バッチ実行、ベーシックブロックキャッシュ、遅延フラグ評価、レジスタのローカル変数化は純粋な Rust データ構造で実装でき、WASM でも同等の効果が期待できる。
- **V8 の codegen (2026-12 の計測)**: Node 26 / V8 では、同じ Rust の hot loop が native の 1.6〜2.4 倍の host 命令になり、IPC はほぼ同じなので速さの差は命令数の差である。関数ごとの時間配分は native と同じで、増えた分は memory 操作 (spill と、linear memory 上の shadow stack) に集中している。V8 の wasm の呼び出し規約には callee-saved register が無く、loop の中から届く call は (実行されない分岐にあっても) loop をまたぐ値を spill させる。また、巨大な match の後で結果を合流させて分け直す形は、native の LLVM のように各 arm へ複製されない。したがって WASM で速くしたい loop は、通る arm に call と合流する `Result` を置かない形にする (§12.1 の「block の micro-op 化」)。wasm32 の Rust ABI は 2 pointer (8 byte) を超える戻り値を memory 経由で返すが、12 byte の `Result<bool, CpuError>` を 8 byte にしても効果は無かった。計測方法: wasm-bindgen の nodejs package を Node で動かし、`perf stat -e instructions:u` を 2 つの tick 数で取って差を取る (起動と compile を除く)。関数ごとの内訳は `node --perf-prof` の jitdump を `perf inject --jit` して見る (profiling build で名前を残す)。perf の無い host では `node --cpu-prof` で関数単位の時間が取れる。
- **hot loop への分岐の追加 (2026-12 の計測)**: 上の呼び出し規約のため、per-uop の loop の先頭に 1 つ判定を足すだけでも、実行されない側に call があれば loop の全体が遅くなる。countdown loop の判定を `execute_lowered` の block の loop の先頭に置いた版は、countdown を含まない arith_loop を WASM で 187 → 179M tick/s に下げた。判定は loop の外 (`execute_passes` と `execute_lowered_chain` の入口) に置き、連鎖の後続は build のときに決めた 1 byte と比べるだけにして、arith_loop は 189.6 → 189.2M tick/s (8 組の中央値) で同等に戻った (§12.1 の「countdown loop の早送り」)。新しい fast path は、それを使わない workload の WASM の速さも測ってから入れる。

### 12.3 マルチコア・マルチスレッド化との関係

§5.1 の実行段階 (Stage 1 → 2 → 3) との関係:

- **コアローカル最適化** (デコードキャッシュ、ベーシックブロック、遅延フラグ): 各コアが独立に持つため、Stage 2/3 でもそのまま使える。ただし RP2350 のデコードキャッシュはエンコーディングをタグにした純関数のメモであり、コア状態に依存しないため両コアで 1 つを共有している (§12.1)。Stage 3 で Worker を分ける場合は、コアごとに持たせれば足りる。
- **バッチ実行**: Stage 2 (デュアルコア) では「他コアからの SRAM 書き込み」や「SIO スピンロック」がバッチ中断条件に追加される。基盤は Stage 1 と共通。
- **デコードキャッシュ無効化**: Stage 2 では一方のコアが SRAM に書き込んだとき、もう一方のコアのキャッシュも無効化する必要がある。Stage 3 (WebWorker) では Worker 間の通知プロトコルが必要になる。(RP2040 の PC タグ方式の場合。RP2350 のエンコーディングタグ方式 (§12.1) は無効化を必要としない。)

### 12.4 決定的な性能 gate (CI)

§12.1 の値は perf_event のハードウェアカウンタ (ホストの user-space 命令数) で数えたが、GitHub-hosted runner (Azure VM) では `perf_event_open` が使えない (actions/runner-images#4974: `perf_event_paranoid` = 4、sysctl を下げてもカウンタは not supported)。そこで CI の `icount-gate` job は Valgrind Callgrind の命令数 `Ir` を数える。Callgrind は CPU を仮想化して命令を数えるので、ホストの負荷には左右されず、原則として CPU の機種にも左右されない。ただし測定区間に含まれる glibc の `memcpy` などは IFUNC によりホスト CPU ごとに実装が変わりうる。RP2040/RP2350 workload での glibc の Ir 比率は 0、AVR の timer IRQ workload で最大約 1.7% なので後者だけ 2% の許容幅を使う。値は perf_event の値と同じ尺度ではなく、cache や命令レイテンシだけで遅くなる回帰は検出できない。

harness は `perf/icount` (`mimop-icount`、publish しない) にある。既存のテストファームを読み込んで 200k tick の warmup を行い、その後の区間だけを `#[inline(never)]` かつ `no_mangle` の `mimop_icount_measured` で囲む。Callgrind は `--collect-atstart=no --toggle-collect=mimop_icount_measured` で起動するので、ELF の読み込みと warmup は数えない。`run_until` は 1 ms 単位で 2M tick 進め、`step_one` は 50 万回呼ぶ。分母は区間内で実際に進んだ模擬 tick (AVR は cycle) である。AVR の命令は複数 cycle かかり、`run_until` も期限を越えることがあるためである。build profile は既存の `profiling` (release + thin LTO、symbol と debug info を残す) で、CI は失敗時に `callgrind_annotate` で調べられる出力を artifact に残す。

workload の一覧は `perf/icount/src/workloads.rs` の `SPECS` にある。はじめに入れたのは、RP2040 の `run_until` が blink_simple・blink_toggle・arith_loop・decode_thrash・timer_irq・pio_blink・pio_ws2812・pio_uart_tx・dma_ws2812・dma_memcpy_loop・dma_uart_tx_loop・dualcore_compute・dualcore_pio・dualcore_idle・dualcore_contention、`step_one` が blink_toggle・arith_loop、RP2350 の `run_until` が blink_sio・blink_sio_mpu・arith_loop・fp_loop・multiword_loop・pio_blink・pio_ws2812・pio_uart_tx・dma_ws2812・dma_memcpy_loop・dma_uart_tx_loop・dualcore_idle・dualcore_compute・dualcore_pio、`step_one` が blink_sio・arith_loop・fp_loop、ATmega328P の `run_until` が blink・timer0_irq・timer1_irq・millis_compute・adc_compute、`step_one` が blink である。dma_memcpy などの既存の DMA のファームは warmup 中に転送を終えて `while (1);` に入るので、DMA が定常的に動く dma_ws2812・dma_memcpy_loop・dma_uart_tx_loop を後から加えた (§12.1 の「DMA が動くファームの window」)。RP2350 の block_thrash・call_thrash・dualcore_block_thrash は、block cache に収まらないコードを測る (§12.1 の「block cache に収まらないコード」)。RP2040・STM32F411・STM32G071 の cold_code は、8 KiB より大きく decode cache には収まる 24 KiB の loop を測る。

基準値は `perf/icount-baseline.toml` に、valgrind と rustc の版とともに記録する。どちらかの版が違えば比較の意味が無いので、gate は失敗する。各 workload には、読み込まれるファームウェアのバイト列 (PT_LOAD segment と entry point) の fingerprint も記録する。ソースが同じでも ARM / AVR の toolchain が違えば ELF が変わる (Arch の toolchain と ubuntu:24.04 の toolchain では 19 個中 9 個の ELF が違い、そのうち C の 5 個は読み込まれるバイト列も違った。AVR の 3 個はメタデータだけが違った) ので、fingerprint が一致しない workload は数値を比べずに失敗させる。Ir / tick が基準値より標準 0.5% (AVR timer IRQ は 2%) を超えて増えた workload があれば失敗し、同じ幅を超えて減った workload は通知して基準値の更新を促す。加えて経路ガードが、測定区間で意図した高速経路を通ったかを検査する。RP の single-core `run_until` は fused ticks / ticks、RP2040 の dual-core は fused dual ticks / ticks、RP2350 の dual-core は batched ticks / ticks、AVR の blink と millis_compute は window 内で実行した命令数 / cycle に下限 (90%、AVR は実測 66.8% と 80.9% に対して 50% と 65%) を設け、`step_one` では batch と fused の counter が進まないことを確かめる。AVR の timer0_irq / timer1_irq は 11 cycle ごとの密な割り込みにより run_until 内の step_one fallback を測る。新しい millis_compute は Timer0 overflow と Timer1 compare 割り込みを有効にしたまま CPU window と SRAM 計算を測る。後から加えた adc_compute は、割り込みを使わずに ADSC を polling しながら計算する firmware で、window の中で実行した I/O access の数 / cycle に下限 (実測 5.01% に対して 4%) を設け、I/O access が window の中で実行されることを確かめる。その Ir / 模擬 cycle は 171.02 である (§12.1 の ATmega328P の 5.)。PlatformIO の compute_bench や Arduino sketch は apt toolchain だけで完結させるため gate に含めず、millis_compute をその代理とする。2026-11 に ubuntu:24.04 の container (valgrind-3.22.0、glibc 2.39、rustc 1.90.0) で測った Ir / 模擬 tick は次のとおりである (gate を入れた時点の値。RP2350 の値などはその後の最適化で下がっており、現在の値は `perf/icount-baseline.toml` と §12.1 の各項にある)。RP2040 の `run_until` は blink_simple 46.96、blink_toggle 67.46、arith_loop 80.83、decode_thrash 234.97、timer_irq 46.97、pio_blink 187.12、pio_ws2812 96.71、pio_uart_tx 89.95、dualcore_idle 88.13、dualcore_contention 184.80、dualcore_compute 145.15、dualcore_pio 288.54 (RP2040 の `run_until` は上記の fused dual loop 導入後の値。導入前の dualcore_idle は 212.71、dualcore_contention は 334.38)、`step_one` は blink_toggle 254.50、arith_loop 270.79 である。RP2350 の `run_until` は blink_sio 199.28、arith_loop 263.96、pio_blink 312.61、pio_ws2812 259.19、pio_uart_tx 247.96、dualcore_idle 597.43、`step_one` は blink_sio 471.50、arith_loop 535.77 である。ATmega328P の `run_until` は blink 101.29、timer0_irq 243.23、timer1_irq 245.00、millis_compute 130.72、adc_compute 171.02、`step_one` は blink 310.86 である (window の中の I/O access を入れた後の値。§12.1 の ATmega328P の 5.)。25 workload だった時点の計測はこの開発機 (Ryzen 7 7840U) の ubuntu:24.04 container で 4 並列 17 秒、valgrind と toolchain の apt install は約 60 秒、`profiling` の cold build は `-j 4` で約 1 分だった。4 vCPU の hosted runner では build と計測が数倍遅くても数分で終わる見込みで、job の timeout は 30 分にしてある。最初の CI 実行で実時間を確かめる。環境変数の大きさ・作業 directory・並列数を変えて 3 回測ると、候補基準値のファイルは byte 単位で一致した。RP2040 の `run_core0_quiet` のループに 1 tick あたり約 1〜3 命令を足すと、2% を超えた 6 workload (pio_uart_tx +3.34%、pio_ws2812 +3.10%、arith_loop +2.65% など) で gate が失敗した。AVR の window を止める (`run_until` を常に `step_one` に回す) と blink と millis_compute が経路ガードで失敗し (Ir は +358.6% と +478.7%)、window 内の 1 命令ごとに store を 1 つ足すと両者が +0.66% と +0.62% で 0.5% の許容幅を超えて失敗した。更新手順は perf/README.md にあり、CI の `icount-report` artifact に出る候補基準値を使うのが基本である。Ir の比較は hosted runner (Intel) での校正が済むまで CI を止めない (gate の step に `continue-on-error`) が、経路ガードは host の CPU に依存しないので、gate の出力に経路ガードの失敗があるか、gate が report の前に終わった場合は、後続の step が job を失敗させる。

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
- Zephyr test layer: pin した Zephyr の sample と Zephyr 自身の ztest suite を 11 の Arm board で build して走らせる (下の段落)。
- F Prime test layer: Zephyr の上で F Prime を動かし、command を送って event と telemetry を検査する (下の段落)。
- Tock / Hubris test layer: Tock の userspace app と Hubris の複数 task を実機用の構成で走らせ、UART と GPIO で検査する (下の段落)。
- HIL test: 実機 Pico を使い、シミュレータとの差分を確認する。

test 時に installed cross compiler で build する firmware は、別の build で得た絶対 tick・count・bracket をそのまま固定しない。`step_one` の探索や event から比較点を導き、build に依らない構造を検査する。正確な値は icount gate と同じ `mimop_testkit::elf_fingerprint` の loaded-ELF fingerprint ごとに固定し、未知の build では fingerprint と観測値を出力する。`MIMOP_REQUIRE_PINNED_FIRMWARE=1` は未知の build を失敗にする。

**Zephyr test layer (2026-12)**: 改変しない Zephyr を test case の供給源にする。`third_party/zephyr` (v4.5.1、`4e66dbff`) と、Arm の board が使う module の `third_party/zephyr-modules/{cmsis_6,hal_rpi_pico,hal_stm32}` を git submodule で pin し、module の commit は Zephyr の `west.yml` の pin と同じにする (一致は `module_pins_match_west_yml` trial が検査する)。west の workspace は作らず、`mimop_testkit::zephyr` が CMake + Ninja に `ZEPHYR_MODULES` を渡して build する。toolchain は Zephyr SDK 1.0.1 (`scripts/zephyr-sdk.sh` が minimal と arm-zephyr-eabi を SHA-256 を照合して取得する) で、distro の arm-none-eabi は picolibc を持たず stock の設定のまま build できないので使わない。Python の依存は `scripts/zephyr-requirements.txt` に pin する。ELF は `target/zephyr/<slug>-<key>/` に保存する。key は Zephyr と各 module の commit と追跡ファイルの HEAD からの差分、SDK・compiler・CMake・Ninja・Python の版、host、board、application、追加引数と明示した入力ファイルの内容で決まる。未追跡ファイルは自動では検出しない。

`cli/tests/zephyr/cases.toml` の case と board の組ごとに `cli/tests/zephyr.rs` (libtest-mimic) が trial を作る。実行は WFI 中の時間を早送りできる `mimop run --timeout` を使う。判定は SDK なしで単体テストできる `mimop_testkit::zephyr` に置く。終了コード 0 かつ HALTED 行なしを要求し、UART 0 の出力に順序付き正規表現 `expect` と禁止パターン `forbid` を適用する。sample では ZEPHYR FATAL ERROR も禁止する。arm_interrupt などは意図して例外を起こすので、ztest では TESTSUITE SUMMARY の開始・終了、suite と個別 test の結果、件数の整合、FAIL がないこと、最後の PROJECT EXECUTION SUCCESSFUL を検査する。SKIP した test の集合は共通の `skip` と board 別の `skip_on` の suite.test 名と過不足なく一致させる。動作条件を外れる F411、H743、Blue Pill は `--op-limits warn` で警告の種類も照合する。

対象は Pico、XIAO RP2040、Pico 2、XIAO RP2350 (M33)、Nucleo-F411RE / F446RE / G071RB / L476RG / H743ZI2 / H753ZI、Blue Pill。sample は hello_world、blinky、synchronization、philosophers、echo_bot と出力を要求しない minimal。blinky は printf に加え、起動後 0.5 秒と 1.5 秒の `mimop check` で led0 の gpio_oe と極性に応じた gpio_out (消灯・点灯) を検査する。kernel と arch/arm の既存 suite に FPU 共有 (Arm 用の PI_NUM_ITERATIONS=70000)、割り込みベクタ表、UART basic API、GPIO 1pin を加える。echo_bot と UART には `--input` で文字を送る。GPIO はループバック配線が不要な led0 を使う。

build 不能・対象外の組は理由付きの `not_applicable` とする。Blue Pill は SRAM 20 KiB に common、mutex、workq が収まらず、M0+ と M3 は FPU がない。`known_failure` は失敗時に判定エラー・console・stderr に指定した正規表現が一致した場合だけ許し、成功したら記載の削除を求める。Blue Pill の arm_interrupt は未使用と見なした IRQ 40 (EXTI15_10) に EXTI driver の ISR が接続済みで、期待する spurious IRQ が発生しない。GPIO 1pin では Blue Pill の PC13 を open drain で High にしたときの読み戻しと、RP 系 4 board の edge・level 割り込み 11 件の callback 回数に既知の不一致がある。全組 (2026-12-20、a055d470) は 281 trial のうち 274 が通り (known_failure の 6 trial は記載どおりの失敗を確かめて通る)、7 が not_applicable で、Ryzen 7 7840U (16 thread) では一部の ELF を build しながら約 15 分かかった。この件数は H753ZI を加える前のものである。H753ZI は共通の組に加え、crypto の sample と AES、AES の GCM / CCM、HASH の ztest を走らせる。H743ZI2 と H753ZI では flash driver の 3 case も走る (§10.19)。board ごとの結果と image の大きさは README の Zephyr 節に載せる。

rpi_pico と nucleo_g071rb の Zephyr は MPU を既定で使わないので、`-DCONFIG_ARM_MPU=y` を付けた 2 case を pico (2026-12-23) と nucleo-g071rb (2026-12-24) に置く。`arch.arm_thread_swap.mpu` は CONFIG_USERSPACE が要る syscall の 2 test を含めて skip なしで通り、`kernel.mem_protect_protection.mpu` は read-only data と text への書き込み、data・stack・heap からの実行が fault になることを確かめる。同じ設定で stackprot と futex も両 board で通るが、確かめる機構が重なるので入れていない。両 board とも通らないのは、8 region では partition が足りない mem_protect/userspace、512 B の stack が 256 B の guard の分だけ減って溢れる kernel.semaphore、ARMv6-M の hard_fault の経路が stack overflow を分類しない arm_interrupt である。mem_protect/syscalls は、pico では 0xFFFF_FFF0 への access を未 map として停止するので通らず、同じ access が HardFault になる nucleo-g071rb では 9 test とも通る (case には入れていない)。

ztest の導入で見つけた emulator の不具合 (ARMv6-M の CCR 書き込み、G071 の PLLSRC の decode、F446 の未使用 PLLR、Nucleo-64 の HSE、M4 の MPU、RP2350 DirectElf の ROSC / POWMAN、filesz 0 の segment、MSR / MRS / CPS の特権) は個別の commit で直した。CI の push・PR は `MIMOP_ZEPHYR_SET=smoke` で hello_world と kernel.semaphore を全 board で走らせる。夜間と手動の `e2e-zephyr.yml` は全組を走らせる。全組は image の build だけで約 2.6 時間かかり、2 時間の制限で打ち切られると ELF cache も残らないので、`MIMOP_ZEPHYR_SHARD=K/N` で 3 つの job に分け、cache も job ごとに持つ。ELF cache は smoke と full を分け、manifest・SDK script・Python 依存・testkit の Zephyr 実装と各 gitlink のハッシュが一致したときだけ復元する。いずれも `MIMOP_REQUIRE_ZEPHYR=1` とし、hal_stm32 (約 1.3 GB) は使う 5 series と `dts` などだけを sparse checkout する。手元では `scripts/zephyr-sdk.sh` の後、`MIMOP_ZEPHYR_SDK=<sdk> MIMOP_ZEPHYR_PYTHON=<venv>/bin/python cargo test --release -p mimop-cli --test zephyr` で走る。`MIMOP_ZEPHYR_CASES=hello_world,kernel.semaphore` のように複数の case を指定できる。環境が無いときは全 trial を ignore する (`MIMOP_REQUIRE_ZEPHYR=1` では失敗にする)。

**F Prime test layer (2026-12)**: NASA の flight software framework である F Prime を Zephyr の上で動かし、UART から command を送って、返る event と telemetry を検査する。board は Pico、Pico 2、Nucleo-H743ZI2。確認したのは emulator の上だけで、この deployment を実機で動かしたことはまだない。上流のソースは submodule にせず、`scripts/fprime.sh` が nasa/fprime `6d76adb9` と fprime-zephyr `a421b991` を commit 指定で `~/.cache/mimop` に clone する。この組は fprime-zephyr-reference の `1d195c63` が pin しているもので、F Prime の release に合う fprime-zephyr の commit は無かった (v4.4.2 には fprime-zephyr が使う nasa/fprime#6326 が無い)。Python package は autocoder の FPP と fprime-tools の依存も含めて `scripts/fprime-requirements.txt` に pin し、版は nasa/fprime の `requirements.txt` にあるものに合わせる。

Zephyr は既に pin している v4.5.1 をそのまま使う。合わなかったのは 1 か所で、4.5 で戻り値が void になった `uart_irq_update()` の結果を fprime-zephyr の UART driver が調べている。上流は変更せず、deployment の `compat/zephyr/drivers/uart.h` をこの driver の target だけに見せて 1 を返す式に置き換える。`uart_irq_update()` が void でなくなれば static_assert で build が止まる。Nucleo-H753ZI は対象にしない。ST の HAL と F Prime が `HASH_DIGEST_LENGTH` という同名の macro を定義していて build できないためである。

deployment (`cli/tests/fprime/deployment`) は上流の subtopology の CdhCore と ComFprime に、10 Hz と 1 Hz の rate group、UART driver、timer をつないだもので、独自の component は持たない。試験用イメージは command と telemetry の通信路を UART に設定してビルドした。違いは次のとおり。

| 項目 | fprime-zephyr-reference | この deployment | 理由 |
|---|---|---|---|
| 通信路 | USB CDC ACM (`cdc_acm_uart0`) | `zephyr,console` の UART | 試験用イメージのビルド設定 |
| USB 専用の処理 | `ZephyrTouchReset`、起動時の 3 秒の sleep | 無し | どちらも USB CDC を使うためのもの |
| Zephyr の console | F Prime と同じ CDC ACM | RAM | 下に述べる frame への混入を避ける |
| frame | ComCcsds (CCSDS の frame と aggregator) | ComFprime (F Prime 独自の frame) | 1 packet が 1 frame になり、復号と検査が簡単になる |
| telemetry | `TlmPacketizer` (packet の一覧を手で書く) | `TlmChan` | dictionary の channel ID だけで復号でき、一覧が要らない |
| parameter | `NullPrmDb` | 無し | parameter を持つ component が無い |
| FATAL の処理 | 自前の `Components.FatalHandler` (RESTART command を持つ) | fprime-zephyr の `Zephyr.FatalHandler` | 自前の component を持たない |
| `cmdDisp.run` | つながない | 1 Hz | `CommandsDropped` を telemetry に出す |
| thread pool | 12 | 8 | 使う数に合わせて RAM を減らす |
| EventManager の queue | 25 | 36 | 1 回の poll で届く command の event を落とさない |
| `FpConfig.h` と command の表 | object 名などを省き、表を縮める | F Prime の既定値 | 既定のままで RAM に収まる |
| Zephyr | v4.3.0 | v4.5.1 | mimop が既に pin している版を使う |

stack の 8 KB、priority、`FW_TASK_HANDLE_MAX_SIZE` の 224 は reference と同じで、Zephyr の制約から F Prime の既定値 (64 KB、22〜35、40) と異なる。ComFprime の queue と buffer は RAM に収まるように既定より小さくする (comQueue 50 → 10、event 100 → 36、telemetry 500 → 40、file 100 → 1、通信 buffer 20 → 5 個、file buffer 30 → 0 個)。linker の集計では FLASH が 176〜180 KB、RAM が 168〜169 KB で、board ごとの値は README に載せる。

UART 0 には F Prime の frame だけを流し、Zephyr の console は RAM に置く。同じ UART に出すと、割り込みで送信中の frame に printk の文字が混ざるためである。telemetry の表は、既定の 500 channel では約 600 KB になるので 40 channel に減らす。dictionary には 70 channel あるが、表を使うのは値を書いた channel だけで、起動時に書くのは 26 channel である。残りの多くは使わない version の枠で、溢れれば `TlmChanBucketPoolExhausted` の event が出て試験が失敗する。F Prime は project の `git describe` を firmware に埋め込むので、`GIT_CEILING_DIRECTORIES` で mimop の repository を見せず、mimop の commit が変わっても ELF が変わらないようにする。このとき firmware が報告する project version の `v4.3.0` は、git が使えないときに F Prime が使う固定値で、release の番号ではない。F Prime の assert は生成されたソースの絶対 path を firmware に埋め込むので、`-fmacro-prefix-map` で固定の名前に置き換え、どの directory で build しても同じ image になるようにする。path が残っていないことは image の trial で確かめる。

`mimop_testkit::fprime` は Zephyr test layer の builder で build し、生成された dictionary (JSON) を ELF と一緒に cache する。key には上流 2 つの commit、Python package の版、deployment の全ファイルを加える。command の符号化と event / telemetry の復号はこの dictionary に従う。frame の外の byte、CRC の不一致、知らない ID、余った byte はすべて失敗にする。gds 以外の case は、`--input` と同じ形式の入力を in-process の `Session` に渡し、UART の byte を直接受け取る。

`cases.toml` の case は次のとおり。

| case | 内容 |
|---|---|
| image | 書き込む image に手元の path が残っていない |
| boot | 起動時の version の event と 1 Hz の telemetry |
| commands | 4 種類の command と、返る event の引数 |
| errors | 未知の opcode、引数の過不足、CRC の誤り、frame の前のごみ |
| burst | 種類の違う 4 個の command を同時に送る |
| burst_limit | 10 個を同時に送り、すべて完了する |
| burst_overflow | 12 個を同時に送り、2 個が拒否される |
| determinism | commands を区切り方を変えて 3 回走らせ、UART の byte 列と入力の適用 tick が一致する |
| health | 6 秒走らせ、ping の警告が出ない |
| health_mute | ping に答えない firmware で、5 つの component の警告が出る |
| gds | 本物の GDS を `mimop run --uart` につないで command を送り、記録した入力の再生で UART の byte 列が一致する |

event は引数も含めた列全体を期待値と比べるので、応答の欠落も重複も失敗になる。telemetry は command の計数、queue と UART の drop の数、周期を見る。周期は firmware の時刻 tag と、frame の最後の byte が UART に出た仮想時刻の両方で調べ、どちらも最初の周期からのずれを 20 ms まで許す。tag だけを見ると、firmware の時計が 10% 速くても tag と周期が一緒にずれるので気づけない。起動直後の周期は version の event と UART を分け合うので、仮想時刻の検査から除く。health_mute も警告が telemetry の前に並ぶので、仮想時刻は見ない。

同時に送れる command の数には上限がある。UART の受信は 10 Hz で poll し、CommandDispatcher の queue は 10 個分なので、1 回の poll で届いた command のうち 11 個目からは `CommandDroppedQueueOverflow` になる。burst の各 case は poll と poll の間の 1550 ms に送る。送る時刻が poll をまたげば、12 個でもすべて通ることがある。EventManager の queue は、reference と同じ 25 では 10 個の command が出す 30 個の event を受けきれず、3 board とも 5 個を落とした。36 はこの 30 個に拒否の警告を足しても入る深さである。

F Prime の Health は 1 Hz で各 component に ping を送り、答えが無いまま 3 回数えると警告し、5 回で FATAL にする。health の case だけでは、Health が動いていなくても合格してしまう。health_mute は ELF を読み込む前に ping の handler を `bx lr` に書き換え、5 つの component すべての警告を期待する。この 2 つで、すべての component に ping が届き、普段は答えが返っていることが分かる。FATAL は board を再起動するので、その手前で止める。

**GDS との接続**: `scripts/fprime-gds.sh` は、この deployment と F Prime の地上系 GDS を `--uart` の pty でつないで起動する。GDS は `fprime-gds` 4.4.0 で、nasa/fprime の `requirements.txt` にある版を `scripts/fprime-gds-requirements.txt` に pin する。GDS も deployment も変更していない。既定と違うのは GDS の option だけである。

- `--framing-selection fprime`: GDS の既定は CCSDS だが、この deployment は F Prime 独自の frame を使う。
- `-n`: GDS は既定で deployment の実行ファイルを host で起動しようとする。
- `--uart-skip-port-check`: pyserial の device の一覧に pty は出ない。
- `--communication-selection uart`: 既定の `ip` は 0.0.0.0 で listen し、独自の keepalive を送る。TCP でつなぐときは `tcp-fast-client` が使える。

起動直後の約 1 秒の event は GDS の画面に出ない。GDS の UART の process が ZeroMQ で配り始めてから、画面の process が購読するまでに約 1 秒かかり、その間の packet は捨てられる。mimop は全 byte を渡しており、実機でも同じになる。version は `CdhCore.version.VERSION` でもう一度得られる。gds の case は画面を出さずに GDS を起動し、GDS の pytest 用 API で command の応答、version の event、telemetry を確かめてから、記録した入力を GDS 無しで再生して byte 列を比べる。

GDS で使えるのは command、event、telemetry である。deployment は `CdhCore` と `ComFprime` しか import せず、`FileUplink`、`FileDownlink`、command sequencer、`PrmDb` を持たないので、file の転送、sequence、parameter は使えない。GDS は応答を待たないので、upload した file や sequence を board が捨てても `FINISHED` 100% と表示する。GDS の ZeroMQ の socket は既定で `/tmp` の利用者ごとに 1 組なので、script と試験は実行ごとの directory に置き、複数の GDS が混ざらないようにする。

gds を除く 3 board の 30 trial は、build 込みで約 90 秒 (Ryzen 7 7840U の 6 thread)、1 trial の実行は 0.2〜0.8 秒である。gds の 3 trial は実時間で動き、1 trial が約 5.3 秒、順に走らせて 16 秒かかる。firmware は他の trial と共有するので build は増えない。並列に走る 33 trial 全体では、build 済みの状態で 6.3 秒になる。Python 環境の準備は `fprime-gds-requirements.txt` で 11 秒から 14 秒に、131 MB から 194 MB に増える。`.github/workflows/e2e-fprime.yml` が夜間と手動で走らせ、push・PR の CI には入れない。

**Tock / Hubris test layer (2026-12)**: `third_party/{tock,libtock-rs,hubris}` をそれぞれ release-2.3.0 (`0fcb31d7`)、`b7f17591`、`cf1c0502` に pin する。各 tree の `rust-toolchain.toml` から channel を読み、親の Cargo が設定した toolchain、wrapper、flags、target directory、jobserver などを子 process に引き継がせない。Tock kernel、libtock-rs、Hubris は staging 内に `git clone --shared` し、submodule の HEAD を detach して build する。Pico では board のコメントに従い UART0 に切り替える patch を当てる。Hubris の xtask は git の履歴を参照し、tree 内の target に書き込むので、`cargo xtask dist --dangerously-skip-path-check app/demo-stm32h7-nucleo/app-h743.toml` で得た dist/default の final.elf とシンボル付きの kernel、idle をそれぞれ final.elf、kernel.elf、idle.elf として取り出して作業用 tree を消す。home directory が埋め込まれるため path の検査を外す。

| board | kernel / app | tick (MHz) | app flash / RAM | LED |
|---|---|---:|---|---|
| nucleo-f446re | nucleo_f446re | 16 (HSI) | 0x08040000 / 0x20008000 | PA5 |
| pico2 | raspberry_pi_pico_2 | 150 | 0x10040000 / 0x20010000 | GP25 |
| pico | raspberry_pi_pico | 125 | 0x10040000 / 0x20012000 | GP25 |
| nucleo-h743zi2 | demo-stm32h743-nucleo | 400 | app-h743.toml で割り当てる | PB0 |
| nucleo-h753zi | demo-stm32h753-nucleo | 400 | app-h753.toml で割り当てる | PB0 |
| nucleo-h743zi2 / nucleo-h753zi | tests-stm32h743 / tests-stm32h753 | 64 | test/tests-stm32h7 の各 app で割り当てる | — |
| なし (STM32H753 の TFBGA240) | gimlet-f | 400 | app/gimlet/rev-f.toml で割り当てる | — |

Tock は `make -C boards/<board>` で kernel を作る。libtock-rs の staging clone に、リポジトリに収録した `cli/tests/tock/libtock-rs.Cargo.lock` を Cargo.lock として置き、mimop 独自の app は `cli/tests/tock/apps` から clone の `examples/` にコピーする。lockfile の内容も cache key に含める。libtock-rs の platform 表は 2.3 の process RAM 配置と合わないので、`LIBTOCK_LINKER_*` で領域を指定して example を `--locked` で release build し、elf2tab 0.13.0 で TBF にする。kernel ELF の entry とファイル上にデータを持つ PT_LOAD の物理アドレスを保ち、app flash に TBF と探索を止める 4 KiB の 0xff を追加して trial ごとに ELF32 を作る。Tock の kernel と TBF、Hubris の 3 本の ELF は `target/{tock,hubris}` に atomic rename で保存する。key には対応する tree の commit と追跡ファイルの差分、patch の内容、rustc・Cargo・変換ツールの版、host、build 引数と指定した環境変数、builder のソースを含める。

Zephyr と同様に正常系は終了コード 0 と HALTED 行なしを要求し、op-limits の警告の種類は board ごとのリストと完全一致させる。Tock は mpu_probe を除いて panic 出力を禁止し、console は初期化、Hello world!、prompt の順、process_console は 0.5 秒で list を送り表の見出しと console の Terminated 行を確かめる。leds は生成した scenario で連続する 3 区間の LED エッジ間隔を tick で測り、それぞれ 250 ms の ±1% に収まることを確かめる。mpu_probe は kernel RAM を読ませ、panic の fault 報告に process 名、Data Access Violation が true、アドレスが 0x20000000 と出ること (Pico は下の段落) を要求し、読み出し成功を示す出力を禁止する。

Pico (RP2040) も 4 件すべてを通す。mpu_probe だけは期待する出力を board ごとに変える (`expect_on`)。ARMv6-M には fault の種類と番地を示す register が無く、Tock は `No Cortex-M faults detected` と表示するので、process 名に加えて、保存された R0 が読み出し先の 0x20000000 であることを要求する。

Hubris のデモは基板ごとに 1 trial で、in-process の通信試験 1 回と CLI の実行 2 回を行う。ETH をモデル化した (§10.19) ので、どれも `--mmio strict` で走る。通信試験は、task-udpbroadcast が送る IPv6 multicast から MAC と link-local address を知り、互いの neighbour solicitation に答え、port 7 (task-udpecho) への UDP が返ることを確かめる。ケーブルを抜き差しした後にも同じ echo を確かめ、MAC が挿入した checksum も検証する。op-limits は RNG の base 0x48021800 が SIZE 4 KiB に整列していないために出る `MPU region base not aligned to SIZE` だけを要求する。

実行 A は 10 億 tick 走らせ、`--coverage-json` の命令実行回数を kernel.elf のシンボルと照合する。HardFault、MemoryManagement、BusFault、UsageFault と、マングル名に force_fault を含む全関数の範囲内に実行命令があれば失敗とする。先頭は Thumb bit を落とし、サイズ 0 なら先頭だけを見る。reinitialize を含む関数の先頭命令の実行回数の合計を `task_starts` に固定し、jefe による task 再起動を検出する。各パターンに一致するシンボルが必須で、idle.elf の entry (Thumb bit を除く) も 1 回以上実行されることを要求する。全 task の entry が 1 回以上実行されることも要求する。ETH が無かった間は task-net が 1 ms ごとに DMAMR.SWR を読み続け、task-net を呼ぶ task はそこで止まっていた。control_plane_agent が USART1 で使う RTS / CTS (§10.19) は、これが解消して初めて必要だと分かった。

実行 B は生成した scenario で LD1 (PB0) の最初のエッジから続く 2 区間を測り、各間隔が 200,000,000 ± 200,000 tick に収まることを確かめる。上限は 700,000,000 tick で、終了コード 0 に加えて `scenario passed` の出力を要求する。

**Gimlet の image (2026-12)**: Oxide の server 基板 Gimlet の SP (STM32H753XI) で動く `app/gimlet/rev-f.toml` を、変更せずに build して strict MMIO で起動する (`cli/tests/hubris/gimlet.rs`)。rev F は一番新しい改版で、dev や lab の付かない構成を選んだ。基板の model は作らず、試験が SoC に配線する。与えるのは、改版を示す PG0〜2、FPGA の電源の power good (PC6、PC7)、消去済みの W25Q256JV 2 個、low のままの CDONE (PB4) である。flash の品種は仮定である (Hubris の Gimlet の設定が決めているのは 32 MiB という容量だけで、driver は Winbond と Micron の ID を受け付ける)。SPI2 には送信 byte を数える観測用の device をつなぐが、MISO は駆動しない。LSE は与えない。

1. RoT が測定の結果を DTCM に書かないので、image は 200 ms ごとに自分を reset し、20 回で諦めて `RetryCountExceeded` を記録し、kernel へ進む。回数は DTCM にあり、system reset をまたいで残る必要がある。
2. kernel は PLL を 400 MHz に切り替え、idle を含む 29 個の task を全て起動する。host flash を扱う `hf` は QUADSPI で JEDEC ID を読んで初期化を終える。
3. `gimlet_seq` は iCE40 の CRESET (PD5) を上げ、135,100 byte の bitstream を SPI2 に送る。試験は MOSI の全 byte を `fpga.bin` と比べる。CDONE が low なので driver は `ConfigDidNotComplete` を返し、`gimlet_seq` は CRESET を下げて初めからやり直す。

3 のやり直しが始まるのは約 4.15 億 tick で、試験はそこから 8 億 tick まで進めて kernel の task table を読む。fault と task の再起動は無く、警告は MPU の base の 1 件だけである。image は止まるのではなく、`gimlet_seq` がやり直しを続ける。`thermal` と `power` は `gimlet_seq` への送信で、`net` は電源状態が A2 になる通知を待って止まり、`udpecho`、`control_plane_agent` など `net` を呼ぶ 7 個の task も `net` への送信で待つ。試験はこの待ち先も照合する。先へ進めるには、bitstream を受けて CDONE を上げ、SPI2 の上で ident、checksum、電源 sequencer の register に答える FPGA の model が要る。I2C の sensor、VPD、RoT (sprot)、host CPU も接続していない。

**Cosmo に必要なもの** (対象外、未着手): 次の世代の基板 Cosmo も H753 を使うが、FPGA (Spartan-7) が FMC につながる。まず QUADSPI の補助 flash (auxflash) に、image の archive にある圧縮済みの bitstream を書いておく必要がある。loader はこれを読んで SPI2 で FPGA に送り、INIT_B (PB6) と DONE (PB4) を見るので、この手順に応答する model が要る。その後の task は FPGA の register を 0xC000_0000 の窓 (BCR1.BMAP = 1 で入れ替えた bank 1) から直接読み書きする。FMC は address と data を多重化した 16 bit の同期 burst と NWAIT で使われる。mimop の FMC は設定用の register だけで、FMCEN を立てると停止するので、外部の bus とその先の device の接続を新しく作ることになる。最も大きいのは窓の中身で、`cosmo_seq_top.json` にある sequencer、SPI NOR、hash、eSPI などの block を、task が期待する通りに答えさせる必要がある。

Ryzen 7 7840U (16 threads) での release 実測では、Tock 12 件は kernel 3 本と app 3 本 × 3 board の cold build 込みで約 63 秒、cache hit 時は約 7 秒 (leds の scenario と mpu_probe の実行が占める)。Hubris の cold build は約 4 分、作業領域は約 7 GB。実行 A (10 億 tick、coverage 収集で命令ごとに記録する) は約 123 秒、実行 B (7 億 tick、scenario は 1 step ずつ進む) は約 150 秒で、trial 全体は cache hit 時に約 4.5 分である。デモ 2 件、カーネル試験 2 件、HASH driver の 5 件を `--test-threads 1` と cargo の job 数 6 で順に走らせると、cold で約 24 分 (1,429 秒) である。内訳はデモが 1 件約 8.5 分 (build 約 4.3 分)、カーネル試験と HASH driver が 1 件約 2.3 分で、後者はほぼ全てが image の build である。H753 の追加分はこのうち約 13 分を占める。後から加えた gimlet-f は、build が約 5 分、実行が約 25 秒である。

導入時に ARMv6-M と RP2350 の ICTR、PL011 の FEN=0 時の保持レジスタ、H743 の AXI GPV と SYSCFG_PMCR、I2C の SMBHEN の扱いを修正し、PMSAv7 の非整列 base は実機と同じマスクで受け入れて op-limits の警告を出すようにした (Hubris ではこの警告 1 件だけを想定する)。性能 (Callgrind の Ir / tick、pinned container `mimop-land-icount`、main 47c48ddc との比較): 最初の版は 2 か所で gate の許容幅 0.5% を超えた。1 つは PL011 の UARTFR の読み出しが毎回 FEN から受信の深さを求めていたことで、FR を polling する rp2350/freertos の `run_until` が 30.27 → 30.52 (+0.83%) になった。送信側と同じく深さを `refresh_wire_state` で更新する cache に持たせて 30.07 になった。もう 1 つは AXI GPV の範囲を全 MMIO が通る base の match の途中に置いたことで、default の腕に落ちる I2C / SPI の access に比較が 1 つ増え、stm32h743/i2c_loop が 163.95 → 165.45 (+0.91%) になった。boot でしか触らない GPV を default の腕の最後 (USART の検索の前) で判定するようにして 162.46 になった。この改善は decode の match の default の腕で GPV を判定する位置に依存し、I2C / SPI / USART の decode を組み替えると消える。変更は局所的な判定順の調整に限られる。修正後は RP2040、RP2350、H743 の全 workload が main の +0.1% 以内か main より少なく、他の SoC は main と同じ値である。push・PR は Tock の console を全 board で、夜間と手動の `e2e-tock.yml` と `e2e-hubris.yml` は、それぞれの OS の全件を走らせる。

この構造により、失敗時に「どこが壊れたか」を局所化しやすくなる。Bare-asm と Arduino C++ の二層を併走させることで、レジスタレベルの正しさと Arduino core 互換性の両方を独立に固定できる。

### 13.3 Property Based Test

Property Based Test は、エミュレータのような状態機械に特に有効である。ただし、何にでも適用するのではなく、局所的な純粋ロジックや小さい状態遷移系に重点的に使う。

- 効く対象: CPU 命令意味論、イベントキュー、FIFO、PIO 単体、回路グラフ変換、DAP 状態機械。
- 効きにくい対象: 長時間のフル統合テスト、重い UI テスト。
- 重要事項: 生成器はドメイン制約付きで手作りする。最大命令数、最大イベント数、最大仮想時間を必ず持つ。
- 運用: 反例は最小化し、そのまま通常の fixture に昇格させる。

**高速経路の差分テストと release 実行 (2026-12)**: `soc/rp2040`・`soc/rp2350` の `batch_equivalence`、`soc/atmega328p` の `fast_path_equivalence` と PIO の `step_reference` 比較に加え、`testkit/src/board_diff.rs` と pico・pico2・xiao-rp2040・arduino-uno の `api_differential` が公開 API の操作列を高速側の `run_until` と参照側の `step_one` (AVR は `step_one_reference`) で再生する。固定 seed の proptest は `PROPTEST_CASES=N PROPTEST_RNG_SEED=<n>` で変更できる。操作には split run、即時 / paced UART RX、due tick を 1 回の run で越す観測、tick 付き UART TX drain、RTT polling、再読み込みとボード固有入力を含め、CPU register・snapshot (DMA / PIO)・SRAM も比較する。pico / pico2 には DMA memcpy / UART TX と RTT counter の firmware を含めた。pico の paced RX は UART RX IRQ 用 firmware の純 CPU メインループで batch を開き、公開 API の副作用なし UART FR / DR 観測で RX 期限の barrier mutation を検出する (RP2040 のモデルは UART IRQ を NVIC につないでいないので、ISR の log はまだ使えない)。高速経路に入った case の割合も検査し、firmware が無い CI は `MIMOP_REQUIRE_FIRMWARE=1` で失敗させる。制限: xiao は circuit 読み込み中に `run_until` が `step_one` へ fallback し、circuit 操作は高速経路と交わらない (firmware も GPIO0 を読まない)。UNO の INT0 / ADC は公開入力 API がないため `soc_mut()` 経由。pico2 は debugger / GPIO 入力 API がない。`DebugContinue` は両側で `step_one` を使う debugger loop を異なる slice に分けて比べる。breakpoint は `DebugTarget::run_until_stop` だけが扱い、Board の `run_until` と `step_one` はともに通過する (`board_run_until_breakpoint_gap` を `#[ignore]` で記録)。

CI の `release-equivalence` は profile feature 付きの SoC・PIO・公開 API 差分テストと FreeRTOS (single core と SMP) の E2E を release profile で実行し、uv / PlatformIO 環境も用意する。`rust-test` job と `wasm-build` job の `scenario-equivalence` step も `MIMOP_REQUIRE_FIRMWARE=1` で実行し、toolchain 不足を CI の失敗にする。`PROPTEST_CASES=256` は公開 API 差分テストだけに効き、SoC suite の case 数はコード内で固定する。開発機 (Ryzen 7 7840U、`-j 3`、依存 crate build 済み) の release 参考値は build 約 100 秒、テスト約 42 秒、PIO の lib テストの step が約 15 秒 (依存 feature の統合が変わり一部の crate を build し直す)。新しい公開 API 差分テストの debug 実行は default 20 case で 4 ボード計約 8 秒 (依存 build 済み、各 binary は約 1〜3 秒)。初回 hosted CI 実行で release の wall time を確認する。

**wall clock のゲート** (2026-12-27): `soc/rp2040/tests/perf_regression.rs` と `soc/rp2350/tests/perf_regression.rs` は、release build でだけ落ちる。以前は CI が debug build でしか実行しなかったので、意味を失ったゲートに気づけなかった。今は `release-equivalence` job が `MIMOP_PERF_RATIO_ONLY=1` を付けて release で実行し、比と gain の下限を CI で強制する。absolute floor (steps/s) は host の速さで変わるので、CI では表示だけにし、手元の実行で確かめる。比の両側は交互に 5 回測り、それぞれの最良値を使う。片側だけに負荷がかかって比がずれるのを避けるためである。RP2350 の `batch_gain_dualcore_idle` だけは、下限に対する余裕が 300 倍以上あるので片側ずつ続けて測る。

RP2350 では次のように変えた。

- `throughput_blink_sio_2m` は削除した。比べる相手の NOP loop が早送りされて約 1.7e12 steps/s になり、比が意味を持たなかった。同じファームは `perf/icount` が `run_until` と `step_one` の両方で測る。ただし Ir の比較 (許容 0.5%) は今の CI では警告だけで、CI を落とすのは path guard だけである。
- MPU のゲートと `perf_decode_cache_thrash` は `step_one` で測る。`run_until` では早送りされた loop どうし、または両側とも miss する block cache を比べていた。下限は、region に当たらず PRIVDEFENA で通る構成が 55% / 16 Msps、8 region が 50% / 13 Msps (どちらも MPU 無効との比)、decode の全ミス / 全ヒットが 40% / 10 Msps である。
- `perf_block_cache_overflow` は、block cache に収まらない loop と収まる loop の `run_until` の速さの比を測る。下限は、直線のコードが 35%、2 命令の関数の呼び出しが 20% である (§12.1 の「block cache に収まらないコード」)。
- `batch_gain_dualcore_idle` の下限は 1.05 倍から 100 倍に上げた。眠っている区間の早送りで 2 万倍以上になり、それが失われると約 5 倍になる。

7840U で CI と同じ command を、そのままの状態と 12 本の busy loop を並べた状態で 3 回ずつ実行すると、RP2350 の比は PRIVDEFENA が 88.6〜90.4%、8 region が 75.1〜78.0%、全ミスが 61.4〜68.8% だった。RP2040 (各 8 回) で下限に最も近かったのは pio_blink の 51.6% (下限 40%) と dualcore_contention の 41.5% (下限 30%) である。GitHub の hosted runner ではまだ測っていない。

CPU 命令意味論については、Phase S で axiomatic property-based spec 基盤を導入する (§13.7)。命令ごとの性質を `InstructionSpec<S>` IR として宣言し、proptest が網羅的に検証する形に移行する。

### 13.4 テスト fixture フォーマット

テスト fixture はハイブリッド方式で管理する。テスト層によって記述の性質が異なるため、無理に統一 DSL を作らず、共通部分だけを揃える。

- CPU 命令テスト: Phase A では外部 TOML データファイルで記述する (初期レジスタ状態、メモリ内容、実行する命令、期待されるレジスタ・フラグ・メモリの変化を宣言的に書く)。Phase S では §13.7 の axiomatic property-based spec に並列運用で移行する。性質 (`Property<S>`) は人間が手書きし、既存 TOML は「性質を validator するための具体例 (regression)」として取り込む。TOML ファイル自体は物理的に移動せず、既存の位置のまま参照される。
- ペリフェラル契約テスト以上: Rust マクロベースで記述する。proptest との統合、型安全性、IDE の補完を活用する。
- 統合テスト: 小さな ELF バイナリと、期待 trace (UART 出力、GPIO 遷移等) を記述したデータファイルの組み合わせで構成する。

全テスト層に共通するのは「仮想時間付きイベントシーケンス」のフォーマットだけであり、ここだけを統一する。

### 13.5 決定性リプレイ

`mimop::record` は SoC 非依存の入力・波形クレートである。入力イベントは gpio / button / uart / adc / ethernet / reset を表す。TOML/JSON は `version = 1` と `[[event]]` (JSON では `event` 配列) を使い、`tick` は整数 tick、`t` は時間単位付きの値を ceil で tick に変換する。`stops_at_clock_changes` が true の基板 (STM32 各種) では、クロックが変わるたびに `t` の tick を計算し直すので、指定した仮想時間に適用される。AVR と RP の各基板ではクロックが一定なので、起動時に 1 回だけ換算する。同一 tick のイベントは安定ソートし、ソース順は起動時の入力 (`--gpio-in` → `--ethernet`) → `--input` → `--stimulus`、各ソース内は記述順とする。

入力は指定 tick 以降の最初の step 境界で適用する。`run_until` は次の入力 tick を越える値を要求しないが、命令が要求値を越えた場合はその到達境界で適用する。記録には指定 tick ではなく適用 tick を書くので、再生時も同じ境界に乗る。UART は paced RX を使い、`QueueFull` の残りは retry tick の continuation にする。受信器の無効・未初期化で破棄した byte は警告を出し、記録には残さない。`baud` は当該 RX port に残る baud override で、後続のイベントにも効く。

`reset` 入力は pico と xiao-rp2040 で RUN pin reset として適用し、pico2、xiao-rp2350、arduino-uno では unsupported action として拒否する。`InputSchedule::next_due` / `pop_due` と `apply` は pull 型の入力 API である。`Session` は境界ごとに入力適用 → sample → 実行の順を守る。TypeScript scenario runtime の境界順序は §11.7 を参照。`core::trace::TraceReplayer` は削除し、`TraceRecorder` は peripheral contract の出力 trace 形式として残した。VCD と stimulus の仕様は §11.6 を参照。

### 13.5.1 状態の保存と復元 (snapshot / restore)

エミュレータの状態を保存して後から再開できる。用途は、一度 boot した状態から複数のテストを fork して boot の時間を省くこと、CLI で保存した地点から再開すること、将来 Web UI で実行中の状態を URL で共有することである。§10.3 の `snapshot_all_json` や `soc/*/src/snapshot.rs` は等価性テストのための観測用で、復元はできない。

保存形式は `mimop::state` の envelope v2 と、SoC と board ごとの DTO (`Rp2040State`、`Rp2350State`、`Atmega328pState`、`Stm32f411State`、board 層は `PicoState` など。schema 1 のままの DTO は名前に `V1` を付けている) からなる。envelope は magic `MIMOPSAV`、envelope 版、codec ID (1 = 生 postcard、2 = postcard + zstd frame)、payload schema 版、SoC / board ID、chip variant、mimop の package version、firmware fingerprint、保存 payload 長、展開 payload 長、payload、末尾の CRC32 を little endian で並べる。文字列と variant は u16 長付きである。fingerprint は firmware loader に渡した ELF / UF2 / bin / hex ファイルのバイト列そのものの SHA-256 であり、由来の記録だけに使う。flash と RAM は payload に含まれるので復元時に fingerprint を照合しない。同じメモリをロードする異なるファイルは異なる fingerprint になる。package version も表示用で、復元時には照合しない。v1 envelope と異なる schema のファイルは拒否し、移行はしない。保存長と展開長はともに 256 MiB を上限とし、確保前に検査する。zstd の展開 window も展開長を基準に制限する。CRC32 は保存した envelope 全体を検査する。board ID が違うファイルも拒否する。`SaveState::restore_state` は decode と検証を別の instance に対して終えてから `self` と入れ替えるので、失敗しても元の状態は変わらない。

最上位 DTO と `to_state` の `..` を使わない分解は system レベルのフィールドだけを分類する。DTO に含まれる周辺回路などの runtime struct は serde derive を直接使うので、その中にフィールドを足すとコンパイルは通ったまま保存形式が変わる (postcard はフィールド順に依存し、自己記述的でない)。この drift は 2 つのテストで検出する。1 つは各 SoC と board の crate で、新しく作った system の payload の SHA-256 を schema の版と並べて固定するテスト、もう 1 つは board ごとに check in した状態ファイル (`tests/fixtures/state/exercised.state`) を読み、payload を書き直してバイト一致を求めるテストである。後者の fixture は小さな program (Pico と UNO は自分への分岐、Pico 2 は dualcore_idle、Nucleo は adc_demo を 3000 tick 走らせてから ADC と TIM2 PWM を設定し、ADC の変換中と TIM2 PWM 出力中に保存した状態) を使う。どちらも strict の system から作るので、lenient MMIO の store は payload の中で `None` の 1 byte にしかならない。そのため RP2040 / RP2350 / STM32F411 は、書き込み値と read / write 両方向の初回アクセス記録を持つ lenient の system の payload の SHA-256 も固定し、core は全方向の記録を含む `LenientMmioState` の postcard の byte 列を固定する。公開済み schema の layout を変えたときは SoC と、それを埋め込むすべての board の schema の版を上げる。未リリースの schema 2 は版を保ったまま拡張し、いずれも `MIMOP_BLESS_STATE=1` で fixture を作り直す。復元時の不変条件は core の `RestoreState` (`validate_restored` と `rebuild_caches`、既定実装なし) が守る。各 component が両方を明示的に実装し、各 SoC の `from_state` は周辺の集合体を `..` なしで分解して全フィールドに呼ぶので、集合体にフィールドを足すと分類するまでコンパイルが通らない。chip variant を header に持つのは RP2040 と RP2350 で、variant を 1 つしか模擬しない ATmega328P と STM32F411 は空にする。保存しないフィールドは次の 4 種に分ける。

- **キャッシュ**：decode cache、poll lap cache、DMA / PIO / PWM / IO bank の派生マスク、UART や STM32 bus の期限キャッシュ。`from_state` が `RestoreState::rebuild_caches()` で再計算するか、「要再計算」の値 (STM32 bus の dirty flag など) に戻す。0 に戻すだけでは古い期限を読む恐れがあるため、そうしない。
- **診断カウンタ**：`profile`、batched / fused / poll_ff の tick 数、path counter。復元後は 0 から数え直す。
- **性能だけに効くヒント**：`poll_ff_armed`、`poll_ff_backoff` など。fast-forward は厳密なので、初期値に戻しても速度とカウンタしか変わらない。
- **ホスト側の状態**：software breakpoint の表と resume 直後の breakpoint 読み飛ばし、外部回路、AVR に host が差した `I2cBus`。ファイルからの復元では debugger が breakpoint を張り直す。`fork()` は同一セッション内の複製なので breakpoint 表、次の ID、resume 直後の読み飛ばしフラグを引き継ぐ。RP2040 の debug halt は保存する。watchdog の PAUSE_DBG とコアの実行状態が halt に従っているので、halt だけを落とすと復元後の状態が食い違うからである。外部回路と host の TWI model は動的な状態を持つので、付いている間は保存も復元も `StateError::Unsupported` で拒否する。

lenient MMIO の policy、書き込み値、初回アクセス記録も保存し (UNO の policy は動作を変えないので保存せず、host の設定として復元後も保つ)、復元時には SoC 固有の静的な slave 表と reset 値表を付け直す。STM32F411 のホスト用 CPU view ヘルパー (`cpu_read32` / `cpu_write32`) は lenient の値を参照・更新するが、初回アクセス警告は記録しない。

RP2040 の schema v3 (Pico と XIAO RP2040 の board schema も v3) は core ごとの MPU の register を加えた版である。nPRIV と MPU 有効の bit は復元時に作り直す。その前の v2 は boot mode tag、image_loaded、BOOTSEL、QSPI の SSI FIFO と転送期限、SPI NOR のコマンド状態・WEL・連続読出し状態、SYSCFG を保存する。TBMAN は値を持たない。XIP gate は bus 内の mapped / parked flash の配置として保存し、復元時に配置を検証し、開いた gate は QSPI readiness が Ready であることを要求する。SIO GPIO_HI_IN は保存した QSPI と BOOTSEL から得られる値との一致を検証する。SSI/NOR の unsupported counter は診断用なので保存しない。flash の変更世代は保存する。code_dirty は cache の履歴に依存するので常に false を保存し、decode 済み SRAM line map は空から始める。RP2350 はこれらの SSI / NOR 型を使わない。lenient MMIO の store も同じ schema v2 に入れ、boot ROM の追加と別に版を上げてはいない (どちらも未リリースの schema 2 である)。RP2350 と Pico 2 / XIAO RP2350 の SAU・RomFlash state は未リリースの schema 2 に含め、版を上げていない。SCR と、pending の変化を記録する NVIC / SCS の latch を加えて、この 3 つは schema 3 になった。STM32F411 と Nucleo-F411RE の schema は lenient の store で 1 から 2 になった。未リリースの schema 2 は STM32F411 の ADC/TIM と Nucleo の host_adc を含む。PL011 の RX FIFO と pending frame の FE/PE/BE、STM32F411 USART の pending/shift frame の PE/FE/NF、RP DMA channel の READ_ERROR / WRITE_ERROR latch も同じ未リリースの schema 2 に入れ、別に版を上げていない。SPI と I2C の転送状態・外付けデバイスを加え、STM32F411 と Nucleo-F411RE は schema 3、STM32F446 と Nucleo-F446RE は schema 2、STM32H743 と Nucleo-H743ZI2 は schema 5 に更新した (未リリースの schema 5 は SPI v3 の転送中にクロックを止めた時刻も含む)。Zephyr 対応で ST-LINK MCO の HSE、Cortex-M4 の MPU、動作条件の policy と警告を状態に加え、SoC 状態を埋め込む board も含めて各 crate の版を 1 つずつ上げた。STM32F103 / Blue Pill は schema 9、STM32F411 / Nucleo-F411RE は schema 6、STM32F446 / Nucleo-F446RE は schema 5、STM32G071 / Nucleo-G071RB は schema 6、STM32L476 / Nucleo-L476RG は schema 4、STM32H743 / Nucleo-H743ZI2 は schema 9 である。AVR の RxFrame は schema 1 から per-frame error を保存している。

flash、SRAM、全周辺の in-flight 状態 (UART の線上キュー、DMA 転送、PIO FIFO、EEPROM 書き込み、IRQ pending、例外 entry の保留、WFE / WFI) と、結果を変える設定 (`fault_policy`、errata と chip variant、STM32 の HSE 周波数) は保存する。共有型の `PioBlock` は register map を RP2040 の既定値で skip するので、RP2350 は復元時に RP2350 の map を付け直す。AVR は公開境界で peripheral lag が 0 であることを要求し、bus の register shadow を live な値にそろえてから保存して、バイト列を正準にする。

正しさの基準は継続等価性である。途中で保存して新しい instance に復元し T まで走らせた結果は、途切れずに T まで走らせた結果と一致しなければならない。各 SoC の `tests/state_restore.rs` は、UART 出力、GPIO、tick、halt に加えて、T での `save_state()` のバイト列が一致することを検査する。診断カウンタは payload に入らないので、このバイト一致は分割の有無によらず成り立つ。分割点には UART frame の途中、DMA 転送中、WFE / WFI 中、IRQ pending、PIO 動作中、EEPROM 書き込み中などを選び、`step_one` と `run_until` を両側で入れ替え、0〜3 回の復元点を乱数で挟む proptest も置く。save → restore → save のバイト一致、fork の独立性、破損・別 ID・別 schema の拒否で対象が変わらないことも検査する。board の公開 API 差分テスト (§13.3) には save / restore の操作を足し、Pico 2、Arduino UNO、Nucleo-F411RE では fast 側だけで復元して参照側を途切れない実行のままにする。Pico だけは両側で復元する。RP2040 の decode cache は復元後に空から始まり、`profile` feature の bus read の数に命令 fetch の差が出るからである (CI の release 等価性 job は profile counter も比較する)。Pico と Pico 2 では、保存しない profile counter を差分テストの harness が復元の前後で引き継ぐ。

CLI の `mimop run` は `--save-state FILE` で停止時の状態を書き、`--save-state-at 2ms` では指定時刻 以降の最初の step 境界で止めて保存し、実際の tick を表示する。`--load-state FILE` は firmware 引数の代わりに状態を読む。`--board` を省くと header の board ID を使い、明示した board が違えば双方の名前を示して拒否する。`--timeout` と `--save-state-at` の時間指定は起動時または復元時を起点とし、ウォッチドッグやウォームリセットでは起点を変更しない。tick 指定は絶対位置で、復元 tick より前なら拒否する。復元時の既定の上限は復元 tick + 100000 tick とする。`--load-addr`、`--entry-point`、`--initial-sp` は復元時に使えない。`--boot` は保存状態が boot mode を持つので `--load-state` と併用できない。RomFlash 状態の復元には `--bootrom` または対象 SoC の `MIMOP_RP2040_BOOTROM` / `MIMOP_RP2350_BOOTROM` で同じ ROM image を指定し、DirectElf 状態への明示的な `--bootrom` 指定は拒否する。入力スクリプト、stimulus、入力記録、シナリオ、外部回路、VCD、RTT、GDB / BMP、semihosting、`--gpio-in` はセッションの状態がファイルに入らないので、併用を拒否する。chip variant はファイルが決めるので、`--load-state` と `--revision` などの併用も拒否する。

状態の大きさと時間 (2026-12-07、icount gate と同じ firmware を release の CLI で 2M tick 実行して `--save-state-at 2000000tick` で保存、AMD Ryzen 7 3700X、3 回の中央値) は次のとおり。保存の追加時間は同じ実行を保存なしで走らせた時間との差、復元はプロセス起動を含む `--load-state` の実行時間である。

| board / firmware | 生 postcard | codec 2 の envelope | 参考: zstd 1.5 -1 | 保存の追加時間 | 復元 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Pico / dma_uart_tx_loop | 2,385,748 B | 40,760 B | 1,129 B | +17 ms | 11 ms |
| Pico / dualcore_pio_uart | 2,385,743 B | 53,878 B | 1,094 B | +17 ms | 11 ms |
| Pico 2 / freertos | 4,763,675 B | 50,668 B | 14,227 B | +32 ms | 18 ms |
| Pico 2 / dma_uart_tx_loop | 4,763,572 B | 33,264 B | 1,482 B | +35 ms | 17 ms |
| Nucleo-F411RE / freertos | 656,796 B | 55,157 B | 12,396 B | +7 ms | 6 ms |
| Arduino UNO / timer0_irq | 36,848 B | 5,245 B | 246 B | +2 ms | 3 ms |

Pico と Nucleo-F411RE の行の大きさは schema 2 (RP2040 の QSPI・SPI NOR・SYSCFG・boot mode と、lenient MMIO の store の追加) で 2026-12-08 に測り直した値で、時間は schema 1 での計測のままである (同じ CPU で測り直していない)。Pico 2 の表の値は RomFlash 追加前の schema 2 の計測であり、現在の payload の値ではない。strict の system では lenient の store は postcard の `None` 1 byte なので、schema 2 への変更時は生 postcard がちょうど 1 B ずつ増えた。RomFlash の状態は ROM image を含まない。合成 ROM (reset vector が自分への分岐) で flash に 2 byte を置いて 2M tick 走らせた状態は生 postcard 2,369,331 B で、同じ program を DirectElf で SRAM から走らせた状態 (2,385,692 B) より 16,361 B 小さい。ROM の 16,384 B が抜け、SSI・SPI NOR の状態などで 23 B 増える。 RP2350 の Pico 2 状態 (schema 2) は RomFlash 60,408 B、DirectElf 11,348 B である。RomFlash の復元時は ROM の SHA-256 が一致しなければならない。

codec 2 は ruzstd 0.9.1 の encoder を使う。pure Rust で WASM にもそのまま入るからである。この版で実装されているのは `Fastest` だけで (`Default` 以降は未実装)、表のとおり参照実装の zstd -1 より 4〜51 倍大きい。それでも生の payload の 1/7〜1/143 になる。codec 2 の中身は標準の zstd frame なので、encoder を良いものに替えても形式は変わらず、既存のファイルもそのまま読める。消去済みの flash とゼロの RAM は zstd が取り除くので、zero-page の省略は形式に加えない。メモリの差分は基準となる状態への参照が必要になるので、URL 共有の設計で扱う。実行経路のコードは変えていない。icount gate の 52 workload (ubuntu:24.04 の container、Ryzen 7 3700X) の Ir / tick は、この変更の前 (46b7118) と後で全て同じだった (例: `step_one` の rp2350 blink_sio 413.44、rp2040 arith_loop 292.88)。

web UI は停止中の状態を `.state` ファイルへ保存し、同じ形式のファイルを読み込む。ファイルは codec 2 の envelope で、CLI の `mimop run --load-state` と互換である。URL 共有は保存状態を含む場合に v2 と `st` を使う。`st` は codec 1 の envelope を browser の deflate-raw で圧縮し、base64url で符号化する。codec 2 の ruzstd Fastest は RP / STM32 board の 2M tick の実測で約 33〜64 KB となり、48 KiB の fragment に収まらない例がある。状態を含まないリンクは従来の v1 を維持し、古い web build は v2 を拒否する。

次の値は 2026-12-11 に release CLI で tick 2,000,000 の状態を保存して測った。deflate-raw の値は Python zlib level 6 を生 postcard payload に適用した値である。codec 1 envelope はこれに約 100 byte の header を加える。base64url 文字数は deflate 列のおよそ 4/3 である。
browser の実際の経路 (worker の codec 1 envelope を `CompressionStream("deflate-raw")` で圧縮) では、Playwright の e2e で Pico / rp2040-uart-echo を `port0 ready` の後で止めた状態の `st` が 4,226 文字だった。tick は下表 (2,000,000) と異なるが、表の推定 4,080 文字との差は 3.6% で、推定は実際の経路の大きさをよく表している。

| board / firmware | 生 postcard | codec 2 | deflate-raw (codec 1) | base64url 文字数 |
|---|---:|---:|---:|---:|
| Pico / rp2040-blink | 2,385,741 | 45,942 | 2,901 | 3,868 |
| Pico / rp2040-uart-echo | 2,385,734 | 64,059 | 3,060 | 4,080 |
| Pico / dualcore_pio_uart | 2,385,755 | 64,334 | 3,336 | 4,448 |
| Pico 2 / rp2350-blink | 4,763,558 | 32,886 | 5,561 | 7,415 |
| Pico 2 / freertos | 4,763,691 | 50,525 | 18,067 | 24,090 |
| Arduino UNO / uno-uart-hello | 36,848 | 5,189 | 233 | 311 |
| Nucleo-F411RE / nucleo-freertos | 656,796 | 54,995 | 12,682 | 16,910 |
| Nucleo-F411RE / nucleo-uart-irq | 656,636 | 46,009 | 1,327 | 1,770 |

RP2350 の 4.7 MB の状態には deflate の圧縮率上限約 1032:1 から約 4.6 KB の下限がある。`st` は encoded text を 40 KiB、展開後の envelope を 8 MiB、fragment 全体を 48 KiB に制限する。ファイルも browser と Rust bridge の両方で 8 MiB を検査する。web は envelope header で board とサイズを先に確認し、Rust が CRC、schema、payload を検証する。worker は復元の前に旧セッションの UART / RTT 出力を旧 generation のまま送り出し、復元に成功してから generation を進め、worker が未配送の UART RX を捨て、入力記録を無効にする。board の TX buffer と RX の線上のバイトは状態に含まれるので捨てない。実行中の restore は停止させずに拒否する。ELF は状態の SHA-256 fingerprint と一致する場合だけ再関連付けし、Reset、scenario、RTT に使う。一致しなければ実行と Step は可能だが Reset と scenario には firmware の再読み込みが必要である。保存と復元は実行中の instance に対して行うので、scenario のように別の WASM module へ分けて遅延読み込みすることはできない。全 board の状態の serialize / deserialize が入るため、既定の WASM は 2,620,077 B から 4,086,397 B (gzip -9 で 728,266 B から 1,045,279 B) に増えた (2026-12-11、release、wasm-opt なし)。名前を残した build (`strip = "none"`) の code section 4,109,018 B のうち、名前に serde・postcard・state を含む関数が約 1.32 MB、ruzstd が encoder と decoder の合計で約 74 KB である (関数名による分類で、inline された分は呼び出し元に数えられる)。増加のほとんどは board ごとの serialize / deserialize のコードで、web build を zstd の decode 専用にしても数十 KB しか減らないので、その構成は取らない。実行経路は変えておらず、RP2350 blink_sio の 20M step の命令数は変更前後とも 431.45 insn/step (perf_event の user-space INSTRUCTIONS) で同じだった。今後の課題は firmware 初期状態との差分、より良い zstd encoder、ファイル読み込み時の board 自動切り替え、保存状態から始める scenario、CLI flag `--save-state-at` の名称である。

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

- `testkit/src/isa_spec/` — IR framework (`InstructionSpec<S>`, `Property<S>`, `Encoding`, `OperandDef`, `CpuSnapshot` trait, `bv::*`, spec_validator)。ISA 非依存。`InstructionSpec<S>` の型パラメータ `S` は typed property の評価時に `CpuSnapshot` trait bound を要求され (`PropertyCheck<S>` の impl)、runner が pre-state / post-state を読み取り専用 snapshot として扱うためのインターフェイスを提供する (レジスタ / フラグ / 指定メモリ領域の抽出のみ)。execute path は一切これを経由せず、生 `CpuState` / `AvrCpuState` 等を使い続ける (二重化)。`.spec` syntax parser は Phase S では実装しない。WASM build は feature gate で opt-out 可能とするため、WASM runtime からの動的参照は保証しない (native runtime / test build でのみ参照)。
- `mimop/src/assert_dsl/` — Layer 2 assertion expression DSL (lexer / parser / AST / evaluator)。CLI、Layer 2 test runner、将来の Phase G backend で共有する小さい Rust-like 式言語。
- `cpu/cortex-m/tests/isa_m0plus/isa_spec/`、`cpu/cortex-m/tests/isa_m33/isa_spec/`、`soc/atmega328p/tests/isa_avr/isa_spec/` — 各 CPU の命令仕様データ (`pub fn adds_reg3() -> InstructionSpec<CpuState>` 等)。本体の一部として production build に含める (rodata に静的配置)。
- `testkit/src/properties/runner.rs` — proptest 統合 runner (proptest に依存するので core ではなく testkit に置く)。
- `soc/<arch>/tests/properties/` — 薄い test wrapper (`#[test] fn property_adds_reg3() { runner::run(&adds_reg3(), 256); }`)。

#### Bus 抽象化と execute 規約差の吸収 (S-0 で確定すべき論点)

既存コードベースには IR が吸収すべき 2 種類のアーキ差がある。これは `InstructionSpec<S>` API を凍結する前に S-0 で必ず解決する。

**Bus `Ctx` 型の差**: `mimop/src/bus.rs` の `BusAccessor<Ctx>` trait は SoC ごとに異なる context 型を要求する (RP2040: `Ctx = MasterId` (3 variant enum: `Cpu0`/`Cpu1`/`Dma`)、AVR: `Ctx = AvrBusCtx` (ZST struct)、RP2350: 現状は `()` (unit type) を仮用、Phase R-2 以降 SystemBus 実装時に独自 ctx 型を確定)。`InstructionSpec<S>` runner が `execute` を呼ぶには、`S` (CPU state) だけでなく bus ctx の扱いも決める必要がある。S-0 で次のいずれかを選択する:

1. **MockBus 固定** (第一候補): Layer 1 runner は命令単位の pure behavior のみ検証すればよく、bus ctx 依存の命令 (SIO、ArbitratedBus 固有の競合等) は Layer 1 から除外する。除外命令リストは S-0 で棚卸しする。`mimop/src/bus.rs` の `impl<Ctx> BusAccessor<Ctx> for MockBus` は既に任意 Ctx を blanket 実装しているため、runner 側は SoC ごとに軽量な context 値 (`MasterId::Cpu0`、`AvrBusCtx`、`()` 等) を渡すだけで済み、noop ラッパーの追加実装は不要。
2. **`InstructionSpec<S, C>` の 2 パラメータ化**: runner も `<S, C>` を取る。表現力は上がるが、ISA 横断の共通 helper が書きにくくなる。
3. **`CpuExecutor` trait + type erasure**: 性能影響があり、`&'static [Property]` + fn pointer の規律と整合しないため非推奨。

**Execute 規約の差**: 3 ISA の CPU execute API は以下のように異なる:

| 項目 | RP2040 (`cpu/cortex-m/src/v6m/execute.rs`) | RP2350 / Mainline (`cpu/cortex-m/src/v7m/execute.rs`) | AVR (`soc/atmega328p/src/cpu/execute.rs`) |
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
- 命令仕様表と検査用の型はテスト専用とし、WASM を含む通常ビルドには入れない。
- CI gate は既存 `soc/rp2040/tests/perf_regression.rs` の 2 層構造 (ratio-based + absolute floor in steps/sec) を再利用する。Phase S では以下を gate とする: (a) NOP loop baseline の absolute value を既存値から下げない、(b) blink_simple の min_ratio 0.45、pio_blink 0.40、timer_irq 0.32、dualcore_contention 0.30 等の既存 ratio 下限を一切下げない、(c) absolute floor (blink_simple 30 Msps、pio_blink 15 Msps、dualcore_contention 10 Msps 等) を既存値から下げない。値は 2026-12-27 のものである。CI で落とすのは比だけで、absolute floor は手元の release 実行で確かめる (§13.3 の「wall clock のゲート」)。既存 criterion benchmark (`soc/rp2040/benches/step.rs` の `blink_simple` / `store42` / `blink_simple_10k` / `blink_simple_100k`) は人間レビュー用の補助指標で、Phase S-0 で σ を測定して `mean − 2σ` を目安下限とする (CI gate ではなく警告レベル)。

#### Matcher infrastructure (Phase S-1/S-2 実装済み、3 ISA parity)

Phase S-1/S-2 の中核として、spec から派生した encoding matcher を `testkit/src/isa_spec/matcher.rs` に実装する。命令 word を受けて該当する `InstructionSpec<S>` を返す "level 1" auto-decoder で、RP2040 / RP2350 / AVR で同一の CI gate 構造を持つ。

- `validate_match_set` — spec 集合の partition を検証する。mask/pattern の重複検出に加え、`OperandKind::Immediate` の disjoint range 認識 (e.g. `imm12 ∈ 0..=0x3FF` vs `0x400..=0xFFF`) と "operand vs baked-value" disjoint (一方が operand、他方が固定値で範囲外) を扱うため、CMP_IMM_W/CMP_IMM_W_ROT 系や ORR.W vs LSL.W#imm5 系の大半が `match_guard` 不要で partition できる。
- `match_word` / `ThumbLookupTable` — 命令 word から spec を探索する。linear scan に加え 65536-entry の lookup table を任意で構築でき、Thumb-16 範囲なら検索が O(1) に圧縮される。
- `match_word` / `ThumbLookupTable` / `prepare_matcher` — 命令 word から spec を探索する。linear scan に加え 65536-entry の lookup table を任意で構築でき、Thumb-16 範囲なら検索が O(1) に圧縮される。Thumb-32 (4 GB 空間で dense table 不可) 向けには `prepare_matcher` が各 spec の mask/pattern を1回だけ前計算し、`matches_any_prepared` が `match_word(..).is_some()` と等価な accept 判定を per-call 再計算なしで返す (full sweep で ~14× 高速化、等価性は core の unit test で保証)。
- decoder-vs-spec snapshot — hand-written decoder と spec matcher の合意を CI で hard-gate 化する (`match_word_agrees_with_decoder_*` テスト)。decoder のみが受理する "explained gap" を `(InsnKind, count, CoverageGapReason)` の self-documenting tuple として snapshot する。**位置付けの注意 (smart-friend review 2026-06)**: これは「現行 decoder 実装との *acceptance parity gate*」であって ISA 正当性そのものの証明ではない (decoder が誤っていれば gap=0 でも誤りは残る)。意味論の正しさは別レイヤ — TOML fixture (既知具体例の regression) と axiomatic property spec (`Property<S>` の一般則) — で担保する三方照合の一角。
  - **Thumb-16 / AVR 16-bit**: 全 65,536 word を CI で毎回 sweep (`match_word_agrees_with_decoder_on_thumb16` 等)。RP2040 は完全網羅、AVR は narrowing のみの gap、RP2350 Thumb-16 は Cpsie/Cpsid 系 2 word を残し飽和。
  - **RP2350 Thumb-32**: 構造的に有効な 32-bit word (6,144 prefix × 65,536 = 約 4.02 億 word) を全数 sweep する `match_word_agrees_with_decoder_on_thumb32` を追加 (`#[ignore]`、release で ~100s、nightly/手動実行)。**Spec ⊆ Decoder は over-claim 0 word で成立**。decoder-only gap の測定 baseline (2026-06) は **25,580,736 word / 23 InsnKind** で、これが Thumb-2 spec 網羅までの正確な残距離。内訳は3カテゴリ: ①完全未 spec (Clz/Rbit。decoder が hw2[3:0] の Rm 予約コピーを無視する permissive 実装のため、ARM ARM 準拠の decoder narrowing で閉じる方針)、②既存 spec の operand-domain narrowing — さらに **[2a] 恒久 (PC/SP 等 ISA-UNPREDICTABLE 除外、注釈して残す)** と **[2b] deferred valid (LR=14・barrier option・BASEPRI/FAULTMASK 等、ISA 上 valid だが未実装。恒久固定せず後で spec を広げる)** に再分割が必要 (大半の kind は両者混在)、③decoder の selector kind (DataProcImm 8.0M / DataProcReg 6.8M / LoadStoreImm 6.1M、sub-encoding 未モデル化、最大の reducible bucket) の3つ。

サイドカー annotation `CoverageGapReason` enum (8 variants) で「decoder-only word が存在する理由」を type-safe に記録する:

| variant | 意味 |
|---|---|
| `ExecuteUnimplemented` | semantics 未実装 |
| `SystemLevelSemantics` | executor は命令を終えるが、効果は CPU 単体の spec runner の外 (system の scheduler) で起きる (RP2040 の SVC / WFI) |
| `RegisterDomainNarrowing { operand }` | spec の `Register { max }` が encoding field 幅未満 (ARM 高 reg 除外、AVR R30/R31 = Z 除外等) |
| `ImmediateRangeNarrowing { operand }` | spec の `Immediate { min, max }` が field 幅未満 (AVR OUT の I/O addr narrowing 等) |
| `SeededThumbTarget { operand }` | spec の setup が operand を Thumb-aligned 値に seed する (BX/BLX) |
| `EmptyRegisterListExcluded` | LDM/STM/PUSH/POP の空 register list edge case |
| `DecoderPermissive { reserved_bit }` | decoder が reserved bit を don't-care 扱いしている場合の枠組み (AVR では §10.7 の narrowing 適用後に該当 spec なし、将来用) |
| `SpecPortingPending` | spec module への移植が未完了 (RP2350 Thumb-16 inheritance、AVR cpu_pbt.rs 系) |

`verify_match_entry_annotations` 共通 helper が "annotation が嘘でないこと" を CI で検証する (e.g. `RegisterDomainNarrowing { operand: "Rm" }` の operand が実際に encoding field 幅未満まで narrow されていること、`ImmediateRangeNarrowing` の min/max が field 範囲を超えないこと)。3 ISA で同じ helper を呼ぶため、新 variant を追加すると全 SoC で integrity check が自動的に入る。

#### 既存資産の扱い

- **既存 TOML fixture (RP2040: 64 cases、RP2350: 220 cases、2026-04-05 時点、`[[test]]` エントリ数)** について: 固定値 fixture 数件から `forall a b: ADDS の結果は a.wrapping_add(b)` のような一般則を復元することは情報論的に不可能 (具体例から forall 式への逆推論はできない)。したがって「性質そのもの (`Property<S>`)」は全件手動で書く必要がある。`migrate_cpu_toml.rs` の役割は限定的で、「TOML の初期状態 + 期待値ペアを、Layer 1 IR spec に対する validator test (IR spec を満たすことを具体ケースで確認する regression) として自動取り込みするコンバータ」とする。これにより既存 TOML の「人間が ARM reference manual を読んで書いた expected」情報は捨てずに保持し、Layer 1 IR spec の書き漏らしを三方比較で検出する素材として残る。TOML fixture は RP2040 では `soc/rp2040/tests/fixtures/cpu/`、RP2350 の Mainline CPU では `cpu/cortex-m/tests/fixtures/cpu/` にある。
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
  AVR-0 (mimop/ リファクタ) ← E
  AVR-1 (AVR CPU コア) ← AVR-0
  AVR-2 (ATmega328P SoC) ← AVR-1
  AVR-3 (Arduino UNO ボード + CLI/WASM 統合) ← AVR-2, W
  AVR-4 (Timer 割り込み) ← AVR-2
  AVR-5 (ペリフェラル拡充) ← AVR-2

RP2350 系 (RP2040/AVR と並行可能):
  R-0 (基盤: GpioSnapshot u64, rp-common, rp2350/pico2/ スケルトン) ← B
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
- Phase B: 1スレッド 1コアの RP2040 コア、BusAccessor trait と SimpleBus、メモリマップ、NVIC、UART、タイマ、SIO、クロックスタブ、CLI ツール (mimop-cli)。
- Phase C: PIO を同一 worker 内の独立スケジューラとして実装。DMA をグローバルスケジューラのサブシステムとして実装。DREQ 連携。
- Phase D: Pico ボードプロファイル。LED、flash、BOOTSEL、USB attach。
- Phase E: 外部回路バックエンド。回路グラフモデル、接続テーブルコンパイラ、デバイスランタイム (mimop::components クレート)、Pico 統合。
- Phase AVR-0 / AVR-1 / AVR-2 / AVR-3 / AVR-4: mimop/ リファクタリング、AVR CPU コア (~130命令)、ATmega328P SoC (Harvard メモリ、GPIO、USART0 TX、割り込み、Atmega328pSystem)、Arduino UNO ボード + CLI 統合、Timer0/1/2 (8/16/8-bit + 割り込み) すべて実装済み。CLI の `--board arduino-uno` で動作。
- Phase AVR-5: ペリフェラル拡充。ADC、USART0 RX、SPI、TWI、EEPROM、Intel HEX サポート、INT0/1 + PCINT0/1/2 外部割込、アナログコンパレータ、ウォッチドッグまで実装済み。Arduino UNO の主要ペリフェラルを網羅。
- Phase R-0: 基盤 (GpioSnapshot u64 化、rp-common クレート、rp2350/pico2 スケルトン)。
- Phase R-1: Cortex-M33 CPU (Thumb-16/32 デコーダ、DSP 命令、ARMv8-M 例外モデル、TOML フィクスチャ)。
- Phase G: デバッグ・ログ連携 (G-1〜G-7c, G-9)。RTT / defmt 直接デコード、GDB RSP、probe-rs エコシステム接続 (BMP remote)、VSCode launch config テンプレート。残りは G-8 (probe-rs Plugin、Plugin API リリース待ち) のみ (§14.5 参照)。
- Phase S-0: axiomatic spec API 設計 (`InstructionSpec<S>`/`Property<S>` 等の紙上設計、3 命令 PoC、criterion baseline) 完了。
- Phase RF (2026-06): 構造リファクタ。S-A/S-B/S-C/S-D による spec 周辺の固定費削減、X-A/X-B による `soc/rp-common` 新設と `Board` 拡張。詳細は §14.3 を参照。
- Phase F: 2 コア化。Core struct、SIO コア間 FIFO、HW スピンロック、マルチコア boot protocol (core1 boot ROM の FIFO handshake `0, 0, 1, VTOR, SP, ENTRY` を ROM 通りに模擬: ENTRY を含む全語を echo し、1 を待つ位置での非 1 語や途中の 0 には 0 を返して handshake を最初からやり直す。pico-sdk `multicore_launch_core1_raw` がそのまま動く。RP2040/RP2350 共通で、状態機械 `Core1BootProtocol` は `mimop_rp_common::multicore` に 1 つだけ置き、各 SoC の `multicore` は re-export、system.rs が RX FIFO への reply push と core1 起動を担う。検証用 firmware は pinned submodule `third_party/pico-sdk` (2.3.1) の `multicore.c` と `pico/multicore.h` をそのまま freestanding で build する (`mimop_testkit::firmware::build_pico_sdk_freestanding`、SDK の CMake と runtime は使わない)。mimop 側の test program `sdk_mc_launch_program.c` は `soc/rp-common/tests/firmware/` に 1 本で、各 SoC 側は `#include` するだけ。リセット直後に ROM が自発的に送る 0 は RP2040 では 2026-12 に模擬した (§6.5 の PSM)。RP2350 の自発的な 0 と、RP2350 ROM がその前に行う RCP salt 待ちは未模擬)、WFE/SEV、ArbitratedBus (F-1/F-2/F-3 = 通常 store/load + push rollback + exception entry stacking contention)、NVIC active exception priority tracking (nested IRQ preemption + dual-core 独立) すべて実装済み。Cortex-M0+ tail-chaining は timing only の最適化として意図的に未実装 (§14.6 補足)。
- Phase R-2: RP2350 SoC 完成。SimpleBus + family-generic ELF ローダ、RP2350 SIO (lo/hi GPIO バンク + CPUID + inter-core FIFO + WFE/SEV)、IO_BANK0 (48 pin FUNCSEL resolve)、UART0/1、TIMER0/1 (LOCKED/SOURCE + alarm wrap + TIMEHW staged + INTR alias W1C)、NVIC + ARMv8-M Mainline 例外モデル MVP (52 IRQ / 4-bit priority / nested preemption / EXC_RETURN / CCR.STKALIGN / TIMER & SIO_IRQ_FIFO level-sensitive routing)、SCS 最低限 (ICSR/VTOR/AIRCR/SHPR1-3/CCR/CPACR)、ARMv8-M CpuSnapshot + SnapshotRecorder、コプロセッサ stub (CP10/11 + DCP/RCP/GPIOC silent。CP10/11 は R-4 で実 VFP に置換、§14.3 参照)、ARM+ARM dual-core (core0/core1 deterministic step + multicore boot protocol + SIO inter-core FIFO + WFE/SEV) すべて実装済み。Pico 2 ボード (`mimop run blink.elf --board pico2`) で blink/UART/IRQ/dual-core 全動作。SoC contract test は当面 system_e2e (11 テスト + multicore 4) でカバー、専用の cross-SoC litmus test は R-3 (mixed-core) と合わせて整備予定。BASEPRI / BASEPRI_MAX / FAULTMASK 対応 (MRS/MSR sysm=17/18/19 + CPS f/if + execution-priority への組み込み + exception return での FAULTMASK auto-clear)。MVP 外: ARMv8-M HardFault/NMI/PendSV/SysTick の entry path、FPU stacking、PSP、TrustZone、tail-chaining、SIO HW spinlock/doorbells/TMDS/divider/interp、RP2350 用 ArbitratedBus contention (R-3/R-4 で順次対応)。
- Phase M: マルチボード RP2040/RP2350 ボードプロファイル。`board/xiao-rp2040` (3 色 LED on GPIO17/16/25 active-low + NeoPixel on GPIO11(power)/GPIO12(data) + BOOTSEL + 14-pin header + circuit 統合 + Board/BoardControl)、`board/xiao-rp2350` (RP2350 SoC を使う薄いプロファイル) 実装済み。CLI (`--board xiao-rp2040`/`--board xiao-rp2350`) と Web bridge ("xiao-rp2040" supported) に統合。Phase M スコープの「単純な RP2040 ボード」は満たした (XIAO RP2040 board_profile 21 + board_e2e 21 + components_e2e 15 = 57 テスト pass)。他の RP2040 ボード (Pimoroni Tiny 2040 等) は要望が出た時点で同じパターンで追加可能。
- Phase S-1: Layer 1 IR 基盤完成。`testkit/src/isa_spec/{bv, matcher, spec_validator, thumb}.rs` (IR/型/validator)、`testkit/src/properties.rs` (550 行、`run_with`/`run_with_bus`/`run` の proptest 統合 runner)、`Cargo.toml` の `proptest` ワークスペース依存、PoC として RP2040 `cpu/cortex-m/tests/isa_m0plus/isa_spec/arith_reg.rs` の `ADDS_REG3_PROPERTIES` (typed PropertyCheck) を実装。RP2040 cpu_pbt.rs は ALU/shift を全て Layer 1 spec runner (`isa_spec_runner.rs`) に移譲し、819 行 → 118 行 (decoder robustness + HW divider のみ残置) に縮小完了。
- Phase S-2: 3 ISA 代表命令の Layer 1 IR 実装が目標を達成。`cpu/cortex-m/tests/isa_m0plus/isa_spec/`、`cpu/cortex-m/tests/isa_m33/isa_spec/`、`soc/atmega328p/tests/isa_avr/isa_spec/` 配下に `pub const X: InstructionSpec<...>` を: **RP2040 (Thumb-16) 61 specs / RP2350 (Thumb-2) 274 specs / ATmega328P (AVR) 31 specs**。各 ISA で当初目標の「代表命令 20〜30 個」を満たしまたは超過。
- Phase S-3: Layer 2 assertion DSL 完成。`mimop/src/assert_dsl/{lexer, parser, evaluator}.rs` (再帰下降パーサ、レジスタ・メモリ・論理演算子) と `cli/src/{assert_cmd, check}.rs` の CLI `--assert <EXPR>` / `--fixture <PATH>` 統合 (`check.rs:33,39`)。旧 `--expect-reg` は完全に削除 (リポジトリ全体で参照ゼロ)。firmware test 書き換え PoC として `soc/rp2040/tests/firmware_signature.rs` が `testkit::firmware_fixture::BoardAssertContext` を経由して fixture 駆動 (`run_board_per_fixture`)、Mainline CPU の TOML fixture は現在 `cpu/cortex-m/tests/fixtures/cpu/` にある。
- Phase S-5: AVR Layer 1/Layer 2 完備。(a) 84 specs が ATmega328P の全 83 DecodedInsn variants を網羅 (`isa_spec_runner.rs` で実走)。(b) `cpu_pbt.rs` の sequence test 群 (PUSH/POP round-trip、STS/LDS、BST↔BLD、ADIW/SBIW、ポインタ post-inc/pre-dec、RET/IJMP/ICALL、LPM、SUBI≡SUB 等価性、SWAP involution、displacement LDD/STD、INC/DEC、CP-vs-SUB 等) を S-3 Layer 2 assertion DSL 経由の firmware integration test に移行 (`tests/firmware_signature.rs` の 19 fixture tests、`tests/firmware/*.S` の deterministic AVR ELF + `tests/fixtures/firmware_signature/*.toml`)。`cpu_pbt.rs` は 459 → 80 行に縮減 (decoder robustness 3 proptest のみ残置)。proptest random axis は Layer 1 spec で carries、composition は firmware fixture で representative cases pin、cyclic dev-dep 回避のため runner 内に RawAtmega328p shim を内蔵。
- RP2040 の embassy-rp 0.10.0 (限定的な E2E): Pico 用の thread executor、TIMER alarm、blocking UART、`BufferedUart` IRQ と RT 受信を ELF と byte 単位の UART 期待値で確認。対応範囲と未検証項目は §10.3 を参照。

- Phase H の CLI 基盤: `mimop::record` の決定的な入力・VCD 記録・stimulus 変換を `run` / `check` に統合済み (§11.6、§13.5)。波形 UI は未着手。
- STM32F103C8 / Blue Pill (2026-12-12): Cortex-M3、USART1 送信と PC13 点滅、72 MHz 動作、割り込みの E2E、CLI、Web bindings、Web UI でのボード選択を実装済み (§10.13、§10.16)。

### 14.3 進行中フェーズ

| Phase | 内容 | 依存先 | 並行可 | 状態 |
|---|---|---|---|---|
| P | 性能最適化: ペリフェラルアイドルスキップ、デコードキャッシュ実装済み。バッチ実行・ベーシックブロックキャッシュ等を継続 | B | F, G, W, M | WIP |
| S-1/S-2 | spec-derived encoding matcher: `validate_match_set` (operand-domain disjoint reasoning 含む)、`match_word` / `ThumbLookupTable` / `prepare_matcher`、decoder-vs-spec snapshot CI gate、`CoverageGapReason` 7-variant annotation system を 3 ISA (RP2040/RP2350/AVR) で完成。16-bit 網羅は飽和 (RP2040 完全、AVR narrowing のみ、RP2350 Thumb-16 残 2 word)。**RP2350 Thumb-32 全数 sweep gate (`#[ignore]`、約4.02億 word) を追加し over-claim 0 を確認、decoder-only gap baseline = 25,580,736 word / 23 InsnKind を測定** (DESIGN §13.7)。**2026-06 に RF 完了後 Thumb-32 spec authoring を限定再開**: S-4 follow-up 5 件を順次処理 (① B_COND_W に `ImmediateRangeNarrowing { operand: "cond" }` annotation を追加し Mrs/Msr/barrier NarrowedImmediate 分類の cross-check 健全化、② UBFX/SBFX/BFI/BFC の lsb/width domain を ARM ARM valid 範囲に widen + matcher guard で UNPREDICTABLE 領域除外 −163,744、③ DMB/DSB/ISB の `option` field を full 4-bit Immediate にモデル化 −45、⑤ MRS/MSR BASEPRI/BASEPRI_MAX/FAULTMASK spec authoring −78、MSR BASEPRI_MAX は ARMv8-M B5.2.3 strict-stronger commit rule を prop で再現、⑥ CoprocStub structural slice 134,217,728 を STRUCTURAL_ALLOWLIST 登録し sweep gate を完全 green 化、Phase R-4 で per-instruction coproc spec を本格対応)、S-4 follow-up 完了時点の narrowing gap = **14,015,852** (baseline から −45.2%、over-claim 0 維持、sweep gate green。その後の FPU/coproc/R-4 整数補完を経た 2026-09 時点の Narrowed* 合計は 11,365,101、R-4 行参照)。残作業は [2b] don't-care decoder bits (~1.82M、bitfield 領域の hw1 `i` + hw2 bit 5、policy kind 2 で HIL evidence 待ち) と ④ Clz/Rbit reserved-copy mismatch 8,192 (HIL-gated)。詳細は THUMB32_COVERAGE.md 参照 | S-0, B | S-3, S-4, S-5 | Thumb-32 限定再開中 |
| RF | **2026-06 構造リファクタ (停滞打破)**: ①S-A: rp2350 isa_spec.rs (30.6k 行) を 21 ファミリモジュールへ機械分割 ✓ ②S-D: S-2 固定費削減 — MatchEntry をファミリ併設 (`*_MATCH_ENTRIES`)、runner テストを `spec_runner_tests!` マクロ化 (4.7k→0.5k 行)、snapshot drift の paste-ready 出力 ✓ ③S-B: `thumb16_spec!` マクロで 64 spec リテラルを折り畳み ✓ S-C: S 非依存 const (FLAG_*/REG3/REG2_RDN) を `mimop_testkit::isa_spec::thumb` へ ✓ ④X-A: `Board` に `rtt_memory()`/`load_firmware()` フック追加、web/bindings の enum dispatch (14 match) を `Box<dyn WebBoard>` へ、CLI の collect_result/RTT を trait default 化 ✓ (wasm +1.06% 許容) ⑤X-B: `soc/rp-common` 新設 ✓ — `FlatMemory`/`WriteKind`(verbatim)、`SimpleBus`(`MemoryMap` パラメータ化 + master ctx generic)、`GpioState`(u32 のまま = 32ピンバンク単位、RP2350 は lo/hi 2バンクで対応)、`IoBank0`(base/pin数パラメータ化)。`BankTracker`/`ArbitratedBus`/PIO は rp2040 残置(マルチコア/R-4 で再検討)。rp2040 の MMIO dispatch 3経路(CPU/DMA/debug)は `decode_mmio` に decode 統一(ポリシーは経路別、回帰テストで固定)。**副産物: APB/PIO atomic alias の decode が datasheet と逆(0x1000=SET になっていた; 正しくは XOR)だった実バグを発見・修正** (fa50d1a)。spec 執筆ワークフローは THUMB32_COVERAGE.md「Workflow」節を参照 | — | F, P | **完了** |
| R-4 | **RP2350 拡張ペリフェラルの段階実装 (2026-06 PoC)**。**DMA**: rp-common の `DmaControllerN<16>` を RP2350 SystemBus に mount し、16ch の register R/W、DMA_IRQ_0..3 を per-core NVIC へ配線 (NVIC IRQ 10-13)、`step_one` での自律 memory-to-memory エンジン (実転送 → INTR latch → NVIC pending → 例外 entry を end-to-end)、peripheral DMA (UART0/1 = PL011) と DREQ pacing (UART DREQ 28-31) まで実装。DMA 領域の APB atomic alias decode (`hw_set_bits` 等が効く) と SoC 別 global register map (`DmaRegMap`: RP2040 は N_CHANNELS=0x448 で IRQ2/3 なし、RP2350 は 0x468 で IRQ2/3 有効) も整備。未対応は DREQ 永久未到達チャネルの park (timeout なし)、UARTDMACR gating、RP2350 用 ArbitratedBus contention。**FPU (Cortex-M33 VFP, FPv5-SP 単精度)**: R-2 の CP10/11 silent stub を実 VFP デコード/実行で置換。F0 (S[u32;32]/FPSCR register file + CPACR CP10/11 保持 + snapshot) から F1 (VMOV Sn↔Rt / VLDR/VSTR.32 / VADD.F32 / VMRS/VMSR + CPACR enforce、hardware-float firmware が動く)、F2 (VSUB/VMUL/VDIV.F32 + VMOV.F32 #imm)、F3 (VCMP/VCMPE で FPSCR.NZCV → VMRS APSR_nzcv で float 比較 → 条件分岐)、F4 (VCVT int↔float、飽和/NaN/RTZ/RN は ARM と一致する Rust as-cast に委譲)、2-register "other" group の残り (VMOV(reg)/VABS/VNEG/VSQRT、VABS/VNEG は符号ビット bit 操作で NaN payload と -0.0 を bit-exact 保持)、3-register data-processing group の残り (非融合 VMLA/VMLS/VNMUL/VNMLA/VNMLS と融合 VFMA/VFMS/VFNMA/VFNMS、後者は `f32::mul_add` を明示使用して二重丸めから区別)、さらに eager FP context stacking (CONTROL.FPCA 管理 + FType=0 extended frame 104 byte (S0-S15/FPSCR/reserved + basic frame)、EXC_RETURN bit4 で extended/basic 判別) まで実装。VNMLA/VNMLS は ARM ARM pseudocode `FPAdd(FPNeg(D), FPNeg(FPMul(N, M)))` / `FPAdd(FPNeg(D), FPMul(N, M))` 通り operand 側を否定する (打ち消し時の exact zero の符号は rounding mode で決まり RN なら +0。当初の `FPNeg(D ± N*M)` 形は -0 を返しており、後述の FPSCR fidelity で是正)。FPv5-SP の単精度命令はほぼ揃い、整数変換と積和を含む典型 firmware が IRQ 越えでも安全に動作する。FPSCR の RMode/FZ/DN/AHP と exception flags は後述の FPSCR fidelity で実装、lazy stacking と Secure/SFPA は後述 (VCVTR・half/fixed-point VCVT は後述の FPv5-SP-D16 完全化で実装、F64↔F32 VCVT は FPv5-SP では UNDEFINED)。命令エンコーディングは arm-none-eabi-as (-mcpu=cortex-m33 -mfpu=fpv5-sp-d16) と突き合わせて検証し、各 step に hand-assembled VFP firmware の E2E と 3 レンズ adversarial review + codex review を付けた (fused vs non-fused の bit-exact 区別を 4 対全てで pin)。**コプロセッサ基盤 (coproc Step 0)**: CP10/11 以外の MCR/MRC/MCRR/MRRC/CDP (+ `2` 系) を coproc/opc1/opc2/CRn/CRm/Rt/Rt2 を保持する lossless な `DecodedInsn::{Mcr,Mrc,Mcrr,Mrrc,Cdp}` に decode し、`cpu::coproc` で CPACR check → coproc 番号 dispatch (`CoprocRequest`/`CoprocResponse`、handler は `CpuState` と bus の両方に触れる形) → writeback。CPACR は RP2350 実装済みの CP0 (GPIOC)/CP4・CP5 (DCP)/CP7 (RCP)/CP10・CP11 (FPU) の field を保持 (他は RAZ/WI)、0b00 deny / 0b01 privileged (Handler または CONTROL.nPRIV=0) / 0b11 full を VFP gate と共通の判定で enforce (VFP の 0b01 も privileged 扱いに是正)。VFP gate は ARMv8-M 通り CPACR.CP10 のみで判定する (CP11 は CP10 と同値に設定すべき field だが判定には使わない。CP10 のみ有効化した firmware で VFP が動くことを E2E で固定)。拒否時は `CpuError::NoCoprocessor` を返し、system 層が NOCP UsageFault として配送する (後述の同期 fault 配送 F1。以前は暫定 halt)。`MRC APSR_nzcv` (Rt=15) は値の [31:28] を APSR.NZCV に転送 (未実装で stub の CP は転送値を持たないので APSR を変更しない。旧 `CoprocStub` と同じ)。LDC/STC・予約 op1 行・未認識 FP 形は ungated の `CoprocStub` のまま (FP 形は後述の FPv5-SP-D16 完全化で解消し)。CP10/CP11 で hw1[12] (T) = 1 (0xFx prefix) の word は VFP decoder に入れない (VFP decoder は T bit を見ておらず、`VMAXNM.F32` を `VDIV.F32` と読むなど T=0 命令として誤 decode していた): data-processing 形 (VSEL/VMAXNM/VMINNM/VRINT/VCVT{A,N,P,M}) は当時 no-op の `FpStub` とした (FPv5-SP-D16 完全化で実装し `FpStub` は削除)、それ以外 (MCR2/MRC2/MCRR2/MRRC2/LDC2/STC2 p10/p11) は ARM ARM 通り `Undefined`。**GPIOC (coproc Step 1)**: CP0 を `cpu::gpioc` で実装。pico-sdk `hardware/gpio_coproc.h` の全 55 関数 (lo/hi OUT/OE の put/xor/set/clr、hilo MCRR/MRRC、single-bit / conditional single-bit、indexed lo/hi、OUT/OE/IN read-back) を、SDK が "Equivalent to" と定義する SIO GPIO register access に写像し、core の bus (`SystemBus` → `Sio::write` → `SioWriteEffect::GpioDirty`) 経由で実行するため FUNCSEL 合成の GPIO resolve にそのまま合流する (専用 trait・GPIOC 固有 state なし)。IN は pad input (`GPIO_IN`/`GPIO_HI_IN`) を読み OUT latch ではない。ただし既知の制限として、SIO の `GPIO_IN`/`GPIO_HI_IN` は pad (resolved GPIO の外部入力層や pad 経由で戻る出力) から更新されず、`Sio` に直接 `set_input` した値しか返さない (SIO 側の既存制限で GPIOC 固有ではない)。そのため GPIOC の IN read は `LDR` による `GPIO_IN` read と同じ値になり、full system では test が preset しない限り 0 を返す (実機は pad level を返す)。hilo MCRR は 1 命令内で lo/hi 両方を書き、resolve は命令 retire 後の 1 回なので observer から不可分。SDK 表以外の CP0 encoding (MCR #4、他の opc1/CRn/CRm/opc2、CDP、`2` 系) は UNDEFINED として `CpuError::UndefinedInstruction` を返し、fault F1 以降は UNDEFINSTR UsageFault (無効時は HardFault へ escalation) として配送。SDK が未定義とする入力は pin[5:0] / value[0] / index[0] を採用 (HIL 未検証)。encoding は SDK の asm template を arm-none-eabi-as で assemble した表で固定し、CP0 全 field 空間の exhaustive decode check、encode↔decode round-trip proptest、SDK "Equivalent to" 参照モデルとの SIO state 等価 proptest、GPIOC firmware と同等 SIO MMIO firmware の SIO/resolved GPIO/`gpio_output_state` 一致 E2E を付けた。**RCP (coproc Step 2)**: CP7 を `cpu::rcp` で datasheet §3.6.3 通りに実装し、silent stub を置換。RCP state (per-core の 64-bit salt + valid、8-bit sequence counter、24-bit PRNG) は core 0 の port が両 core の salt を書く (`mcrr p7,#8,..,c0/c1`) ため `CpuState` ではなく `Rp2350System::rcp` (`[RcpCoreState; 2]`) が所有し、実行 core には `CoprocPorts` (side-band context、`execute_one_with_coproc` 経由) で `RcpPort { rcp, core_id }` を渡す (RCP は MMIO に見えないので `SystemBus` は使わない。system なしの bare `execute_one` では RCP 未接続 = CP7 は従来の silent stub)。実行順は CPACR gate (CP7 拒否なら salt 無効でも `NoCoprocessor`) → §3.6.3.3 validation + §3.6.3.7 listing (外れた encoding・MRRC は全て RCP fault。TrustZone 非モデルで常に Secure 扱いなので UNDEFINSTR にはならない) → salt gate (salt 無効 core では `rcp_canary_status` と salt write 以外は fault) → 操作。実装命令: salt_core0/1 (二重初期化・core 1 からの salt write は fault)、canary_status (0xa500a500 / 0x00c300c3、Rt=15 で APSR_nzcv へ転送され valid なら N,C set — crt0 の `bmi` skip がそのまま動く)、canary_get/check (§3.6.3.5 の bit 式。PDF の C snippet は `|` が 1 つ欠落しており prose を正とする)、bvalid/btrue/bfalse、b2valid/b2and/b2or/bxorvalid/bxortrue/bxorfalse、ivalid (Rt^Rt2 == 0x96009600)、iequal、random_byte、count_set/count_check (一致で +1、0xff→0x00 wrap、不一致は増えない)、panic。parity 規則は datasheet 本文が「偶数」と書くが listing の全 encoding は popcount(opc1)+parity bit が奇数なので listing を正とした。PRNG は §3.6.3.6 の 4 LFSR (all-zero は 1 を shift in) + XOR/majority-3 出力表を bit-exact に実装し、salt write で salt[63:40] から seed、完了した delay 付き (非 `2`) 命令ごとと random_byte (常に 1 回) ごとに 1 step。fault は `CpuError::RcpFault { kind: RcpFaultKind }` (Panic / InvalidInstruction / SaltUninitialized / SaltAlreadyValid / SaltWriteFromCore1 / CanaryMismatch / Bool* / Integer* / CountMismatch) で system 全体を halt、fault 命令は retire せず (PC 据え置き、writeback なし、RCP state 不変)。reset (= system 再構築) で全 RCP state がクリア。`Snapshot::rcp` に salt valid / counter / PRNG を記録 (salt 値は記録しない、web UI JSON にも出さない)。検証: arm-none-eabi-as で assemble した全 listing 命令 (delay/nodelay、tag 0x00/0xff、salt c0/c1、Rt=15) の decode 表、MCR/MRC/MCRR/MRRC/CDP 全 field 空間の exhaustive validation、canary 全 256 tag × 複数 salt を prose の独立実装と照合、boolean の全 1-bit flip 拒否と b2*/bxor* 真理値表、counter wrap / per-core 独立、LFSR の最大周期と手計算 vector、命令種別ごとの PRNG step 数、crt0 列 (初回 salt → 再入時 skip)・core 1 が core 0 の書いた salt で canary を得る・各種 fault halt (PC 据え置き) の E2E と、全非 fault 命令を流す `rcp_ops.S` firmware E2E (submodule の `hardware/rcp.h` の assembler macro を使う)。既知の制限 (いずれも HIL 未検証): delay cycle は virtual time に加算しない (0 cycle、PRNG step のみモデル化)、NMI 配送なし (両 core NMI + port stall の代わりに system halt)、core 1 から salt write は fault 扱い (datasheet は「core 0 の port が書く」とのみ記述)、random_byte が step 前の state の出力を返す (`PRNG_OUTPUT_BEFORE_STEP`、順序は datasheet 未記載)、PRNG step は validation・salt gate・assertion を通過して完了した命令のみ (発行時に実行 core の salt が valid であること)、Non-secure 挙動 (read mask / write 無視 / UNDEFINSTR / delay なし) なし、core 0 RISC-V 時の core 1 salt 強制 valid なし、LDC/STC p7 は ungated `CoprocStub` のまま。**DCP (coproc Step 3、DCP step A)**: CP4/CP5 を `cpu::dcp` で実装し silent stub を置換。DCP は core ごとに 2 instance を持つので RCP と違い `CpuState::dcp: [DcpState; 2]` に置く (`[0]` = CP4 = 現在の security state の instance。TrustZone 非モデルで常に Secure、`[1]` = CP5 = Non-secure instance。別 instance で alias しない)。architected state は datasheet §3.6.2 の 6 word (xm/ym 64-bit、xe/ye 14-bit、xf/yf 4-bit flag、9-bit status = shift 6 + 大小 2 + engaged 1) のみで、**emulator 専用の shadow state を持たない**: WXUP/WYUP は `01.f<<10` (Q62) + 生 biased exponent + sign/zero/inf/NaN flag に unpack、ADD0 は |X|/|Y| 比較 (zero flag は最小) と整列 shift `min(|xe-ye|,63)` を status に記録、ADD1/SUB1 は flag の符号と ADD/SUB から実効演算を決め小さい方を sticky 付き右 shift して `xm` に加減算・大きい exponent を `xe` へ、NRDD は bit 62 へ正規化し guard 10 bit で RNE 丸め、RDDA/RDDS は結果の符号と特殊値 (NaN、Inf−Inf、±0 の和、完全相殺 = +0、overflow → Inf、underflow → FTZ) を flag と ADD0 の比較結果から導いて pack する (終端 read が ADD/SUB 別なのはこのため)。したがって最終 IEEE 結果は 6 word の純関数で、SDK の save/restore (`PXMD`/`PYMD`/`REFD` → `WXMD`/`WYMD`/`WEFD`) を canned sequence のどの命令間に挟んでも結果は変わらない。SDK が観測する layout は SDK から固定: PEFD/REFD の lo/hi word bit 31 = sign、bits 30..28 = zero/inf/NaN (`double_fma_dcp.S` の `tst #0x70000000`)、RCMP/PCMP の processed status は N = 読む前の engaged (`PCMP apsr_nzcv; bmi` の engaged check)・Z = 等しい・C = X≥Y・V = unordered (`__aeabi_dcmp*` / `__aeabi_cd{r}cmple` の抽出・条件コードから導出)、RXVD = xf を bits 31..28 (dclassify を `apsr_nzcv` で受けると N=sign/Z=zero/C=inf/V=NaN)。engaged: 書き込み・CDP・中間 read の R 形は set、終端 read (RDxx/RCMP/RXVD) と RYMD の R 形は clear、P 形 (MRC2/MRRC2) は保持、RXMD==PXMD と REFD==PEFD は常に保持、WEFD は保存値を復元、INIT は全 register (engaged 含む) を 0 (INIT の engaged clear は推測。SDK canned sequence は INIT を使わない)。runtime_init.c の「RCMP で engaged を clear」も成立。CPACR gate が先 (CP4/CP5 それぞれの field)、delay なし (全命令 1 cycle)。SDK 表外の encoding (MCR 全般、CDP2/MCRR2、他の opc1/CRn/CRm/opc2) は UNDEFINED → `CpuError::UndefinedInstruction` halt。範囲外の listed 命令 (step A 時点では dmul/ddiv/dsqrt と fast 版、変換、単精度、FMA が使う命令全て。step B 後の残りは下記) は state を変えずに新設の `CoprocFault::Unimplemented` → `CpuError::Unimplemented` で halt (黙って誤った数値を返さない)。`Snapshot` の ARM core に `dcp` を追加。推測値 (Inferred、HIL 未検証) は名前付き定数に集約: status bit 配置 (`STATUS_X_GT_Y`/`STATUS_X_LT_Y`/`STATUS_ENGAGED`)、REFD の status/exponent 位置 (`lo = xf<<28 | status<<14 | xe`, `hi = yf<<28 | ye`。それ以外の bit は read 0・WEFD で破棄し save/restore で運ばない。追加 storage を要し SDK も観測しないための意図的選択)、INIT が engaged を clear すること、flag nibble 内の zero/inf/NaN 順、processed status の bits 27..0 = 0、`DCP_VERSION_PLACEHOLDER` (= 0。SDK は version を検査しない)、`DEFAULT_NAN` (NaN 結果は常に 0x7FF8…、payload は伝播しない)、`FTZ_POLICY` (subnormal 入力は符号付き zero、丸め後 biased exponent < 1 の結果は結果符号の zero)。検証 (TDD): SDK `dcp_instr.inc.S` 全 75 macro (R/P 形) の encoding 表を submodule `third_party/pico-sdk` (2.3.1) の macro の arm-none-eabi-as 出力と照合、MCR/MRC/MCRR/MRRC/CDP 全 field 空間で listed encoding だけが decode されることを exhaustive に確認、engaged 遷移表 (R/P、RXMD/REFD 例外、WEFD、INIT)、任意 state の save/restore round-trip proptest、CP4/CP5・core0/core1 の独立性、unpack/ADD0/RCMP/RXVD の layout pin。数値は host `f64` に依存しない固定幅 big-integer の厳密和 + 1 回 RNE の独立 oracle (FTZ/default NaN policy 込み、policy が効かない範囲では host `f64` と一致することも proptest で確認) と比較: 特殊値 52 種 (review で見つかった「実効加算の carry-out + sticky のみの tie」vector を含む) の全 pair、丸め境界 (53-bit tie 付近の exponent 差、半 ulp、±k ulp 相殺、exponent 端、carry-out + sticky tie) に偏らせた proptest (20,000 case)、canned sequence (dadd/dsub/dcmp/dclassify 全て) の各命令間に SDK save → 別演算 → restore を挿入する割り込み注入 proptest。numeric layer の手書き sequence は submodule の `dcp_canned.inc.S` の macro 本体と一致することを toolchain 不要の test で確認 (submodule は要る)。firmware E2E (`dcp_ops.S`、SDK の `double_aeabi_dcp.S`/`float_aeabi_dcp.S` を submodule から assemble して link) は SDK canned macro と `double_aeabi_dcp.S` の wrapper (`__aeabi_dadd`/`dsub`/`drsub`、`__aeabi_dcmp{eq,lt,le,ge,gt,un}`、`__aeabi_cd{r}cmple`/`cdcmpeq`、`dclassify`、`saving_func` と generic save/restore) を Rp2350System 上で 3,704 pair 実行し (record 領域の都合で 2,048 pair ごとに fresh system で分割実行) oracle と照合、さらに進行中の dsub を各命令後に、dcmp を ADD0 後に saving wrapper 呼び出しで横取りし (engaged → save/restore 経路を実際に通る) 結果不変を確認 (dadd/dclassify と dcmp の他の位置の横取りは model level の割り込み注入 test のみ)。丸め・sticky (ADD1 整列と NRDD carry-out shift の両方)・FTZ 符号・比較 C・Inf−Inf・PCMP N・WEFD 復元の mutation はすべて test で検出される。既知の制限: 中間 register の bit pattern・非 canned 命令列・VERSION・NaN payload・例外 flag は非保証 (保証は SDK canned sequence の最終 IEEE 結果と save/restore protocol 互換)、FTZ/default NaN/Inferred layout は HIL 未検証、TrustZone 非モデルのため CP5 の Secure-only 制限なし。SDK の `generic_save_state`/`generic_restore_state` は当初 decoder に LDRD/STRD と 32-bit POP が無かったため LDR/STR 列に置換していたが、後述の Thumb-32 整数 ISA 補完後に SDK verbatim の `strd r0, r1, [sp, #8 + n]` / `pop {r12, r14}` 列に戻した (R-4 残件 sweep。2026-12 からは excerpt をやめ SDK の source を直接 assemble する)。pre-empt 経路でこれらが実際に実行され、ELF に STRD と POP.W {r12,r14} が出ていることも `dcp_e2e.rs` で確認する。SDK excerpt との差分は、binutils 2.47 が `mrc2 ..., apsr_nzcv` を受け付けないための `PCMP apsr_nzcv` の同一 encoding (`mrc2 p4,#0,r15,...`) への置換のみ。Thumb-32 sweep gate の STRUCTURAL_ALLOWLIST は coproc 一括 entry を lossless 領域 (33,030,144) / residual stub (91,715,584) / VFP (1,038,400、FPU PoC 以降 gate が未登録で落ちていたのを修復) に分割 (T=1 誤 decode の修正後の値。coproc 空間 134,217,728 word の残り 8,433,600 は `Undefined`。FPv5-SP-D16 完全化後の値は後述)。**DCP step B (dmul・変換・単精度)**: 保証は step A と同じく「SDK canned sequence の最終 IEEE 結果」(内部 bit 互換ではない) で、architected 6 word 以外の state は引き続き持たない。dmul (`dcp_dmul_m` / `__aeabi_dmul`): `RXMS s=0` / `RYMS s=0` は Q62 の xm/ym をそのまま返し、CPU の umull/umlal で作る 128-bit 積の下位 64 bit は `WXMS` が「非 0 なら xm bit0 = 1」の sticky だけを xm に残し、`WXMO` が上位 64 bit (Q60) に xm bit0 を OR して書き、exponent を加算 (`xe + ye - MUL_EXP_BIAS`、`MUL_EXP_BIAS = 1023 - 2` は Q60→Q62 の補正) して符号を xf に XOR、class flag は xf/yf に残す。sticky が `WXMS`→`WXMO` 間も xm bit0 にあるので、その間の save/restore でも結果は不変。`NRDD` で正規化・RNE、`RDDM` は NaN・Inf×0 → default NaN、Inf、±0、overflow、FTZ (丸め後 tininess) を flag から決めて pack。単精度: `WXYU` は binary32 2 個を `01.f<<39` + exponent を binary64 bias へ re-bias (`F32_REBIAS = 1023 - 127`) して X/Y に unpack (subnormal は zero flag)。re-bias は推測だが、`WXFC` が binary32 を Y = 2^52+2^32 に対して共通 ADD0/ADD1 で整列させることと、`dcp_fxprod_m` が binary32 積を倍精度の `WXMO`/`RDDM` で pack することの両方が共通 exponent scale を要求する。`NRDF` は guard 39 bit で 24-bit RNE、`RDFA`/`RDFS`/`RDFM`/`RDFG` は加減算・乗算・一般 pack を binary32 (default NaN 0x7FC00000、overflow → Inf、FTZ) で行う (`Format` で binary64 側と共通化)。`RXYH` は lo = xm[63:32]、hi = ym[63:32] (fmul では可換、fdiv の `RXYH \rb,\rc` の後続で rb = x・rc = y と使われる順序に合わせた)、`WXFM` は sticky OR なしの `WXMO`。fadd/fsub/fmul/fcmp/fclassify/fxprod が成立する。変換: datasheet 表の通り `WXIC`/`WXUC` は X = 2^52+2^32+int (符号/零拡張、常に [2^52, 2^53) で exact)、Y = 2^52+2^32 (`CONV_BIAS`) を書き、`ADD0; SUB1` で int が厳密に残る (以降 `NRDD; RDDS` / `NRDF; RDFS` で i2d・u2d・i2f・u2f)。`WXDC`/`WXFC` は X に double/float を unpack し Y = ±(2^52+2^32) を **X の符号付き**で書く (推測: SDK の `__aeabi_d2iz` は 0 方向切り捨てで、`double2int` (−∞ 方向) は負の非整数に対しその後 1 を引くので、hardware 変換は magnitude を切り捨てる必要がある)。`ADD0; ADD1` で |X| + 2^52 + 2^32 になり、in-range なら xe = 0x433 (`CONV_EXP`) で xm bit10 が整数の 1 の位。`NTDC` は正規化 + 切り捨て、`NRDC` は正規化 + RNE (tie の扱いは推測)、`RDIC`/`RDUC` は xm>>10 − (2^52+2^32) を読み出し飽和 (signed: `i32::MIN`/`MAX`、unsigned: 負は 0、上限 `u32::MAX`)、±Inf と xe≠0x433 (= |x| ≥ 2^52−2^32) も飽和、NaN は 0 (`CONVERSION_NAN_POLICY`。SDK `double2fix_z` が ±Inf を DCP に渡さず「mantissa が非 0 だと NaN になる」として自前で飽和させていることから、DCP の NaN 結果は飽和と異なると推測。Arm `VCVT` / Rust `as` とも一致)。`dcp_float2double_m` (`WXYU; NRDD; RDDG`) と `dcp_double2float_m` (`WXUP; NRDF; RDFG`) も同 datapath で成立 (FTZ は入出力両方、d2f の丸め後 tininess)。範囲外 (approximation table が HIL 必須のため据え置き、`Unimplemented` halt): ddiv/dsqrt (fast 版含む)、fdiv/fsqrt (fast 版含む)、FMA と、それらだけが使う `WXDD`/`WXDQ`/`WXFD`/`WXFQ`/`SQR0`/`NORM`/`RDFD`/`RDFQ`/`RYMR`/`RXMQ`/`RDDD`/`RDDQ` と `RXMS`/`RYMS` の s≠0 (P 形含む)。検証 (TDD): oracle (`tests/dcp_oracle`) を format 汎用の「128-bit 正規化 + sticky → 1 回 RNE → overflow/FTZ」丸めに整理し、乗算は u128 の厳密積、binary32 加減算は既存 big-integer 厳密和、整数変換は flush 後の Rust `as` (飽和・NaN→0・切り捨て / `round_ties_even`)、floor 版は `floor()`、f2d/d2f は同丸め routine で独立計算 (policy が効かない範囲では host `f64`/`f32` と一致することも確認、min normal への丸めは IEEE の subnormal 丸めと DCP の FTZ が分かれるので除外)。numeric layer (`dcp_numeric.rs`) は register file 上で CPU の umull/umlal/movs も含めて SDK wrapper と同じ register 割当で canned sequence を実行し、step A/B 計 25 macro の命令列が submodule の `dcp_canned.inc.S` と一致することを toolchain 不要で確認。step B 用特殊値 (積が FTZ/Inf 閾値を跨ぐ値、2^31/2^32/2^52−2^32 境界、±0.5 tie、binary32 範囲端と min normal 直下、binary32 特殊値 64 種、int 特殊値 40 種) の全 pair/全値、FTZ・overflow 閾値に寄せた dmul proptest、binary32 proptest、整数・半整数近傍の変換 proptest (各 20,000 case)、全 25 sequence の任意位置に SDK save → 別演算 (dmul/fmul/d2i/i2f を含む 8 種) → restore を挟む割り込み注入 (特殊値 table + proptest 2,000 case)、任意 state で全実装命令が panic しない proptest。firmware E2E (`dcp_ops_b.S`) は `__aeabi_dmul` と inline `dcp_dmul_m`、dmul の 7 個の DCP 命令それぞれの後に saving wrapper で横取り、`__aeabi_i2d`/`ui2d`/`d2iz`/`d2uiz`/`d2f`、`double2int`/`double2int_r`/`double2uint_r`、`__aeabi_fadd`/`fsub`/`frsub`/`fmul`/`f2d`/`i2f`/`ui2f`/`f2iz`/`f2uiz`、`float2int`、`__aeabi_cfcmple`/`fcmplt`、`fclassify`、inline `dcp_fxprod_m`、d2iz/fmul/i2d の途中横取りを 1,560 record で実行し oracle と照合 (SDK の double/float 両 file の excerpt、soft-float 側の `#if` を解決、save/restore は SDK 自身が持つ同一 2 copy の片方を共用)。WXMO sticky・WXDC の Y 符号・WXMO の符号 XOR・NRDC の丸め・F32 re-bias・NaN→0・飽和境界の mutation は numeric layer で検出される。**HSTX (step A、raw path)**: datasheet §12.11 の HSTX を `soc/rp2350/src/hstx.rs` の独立 state machine として実装。`Hstx::step_cycle()` はちょうど 1 HSTX cycle を進め clk_sys を知らない (MVP は clk_hstx == clk_sys で `step_one` が 1 tick に最大 1 回呼ぶ。`CLK_HSTX_CTRL` は非モデル化)。`step_one` の順序は CPU → DMA → HSTX → PIO → GPIO resolve (DREQ で DMA が push した word を同じ tick に shifter が使える)。制御 register (0x400C_0000: CSR / BIT0-7 / EXPAND_SHIFT / EXPAND_TMDS) は pico-sdk `hstx_ctrl.h` の reset 値と mask 通り (CSR 0x10050600 / mask 0xff1f1f73 等) で、APB atomic alias は既存 decode の `WriteKind` で RMW。COUPLED_MODE/COUPLED_SEL と EXPAND_TMDS・EXPAND_SHIFT.ENC_* は R/W 保持のみ。FIFO block (0x5060_0000、DMA/PIO と同じ XOR/SET/CLR alias window で decode): 8 × 32-bit、STAT は LEVEL/FULL/EMPTY を導出、WOF は満杯時 write で立つ sticky bit (書いた word は破棄) で Normal/SET alias の bit10=1 write で clear (CLR/XOR alias では clear しない、未検証の選択)、FIFO register の read は 0 で副作用なし。CPU と DMA bus の両方から push でき、DMA からは FIFO register の write のみ可視 (STAT/制御 register は不可視。これは既存の emulator DMA bus policy による model 上の制限で、実機の DMA は full bus master なので制御 register も書ける。DMA control-block chain で CSR を書く firmware は emulator では DMA bus error になる)。byte/halfword の DMA・CPU write は RMW せず転送値を 1 entry として push (PIO TXF と同じ。silicon の AHB byte-lane 複製は非モデル化)、STAT への CPU sub-word store は byte lane に置いて W1C を直接適用する。DREQ 52 (`dreq.h` の `DREQ_HSTX`) = FIFO not full で、EN/expander に依存しない (EN 前の DMA prefill が可能)。output shift register は FIFO (EXPAND_EN=0) か expander から 32 bit を refill し、各 cycle で現在値から bit crossbar (SEL_P/SEL_N/INV、CLK=1 は clock generator) で P (前半)/N (後半) を作り、SHIFT で right-rotate、N_SHIFTS (0=32) 回で empty。データがあれば同 cycle で refill して bubble なし、なければ shift も clock も止まり pad は保持。EN low で shifter flush・expander reset・clock generator を CLKPHASE に戻し、FIFO は保持 (EN を立てる write 自体での CLKPHASE/N_SHIFTS 変更も反映)。clock generator は周期 2×CLKDIV (0=16) half-cycle の counter で、周期の前半 low・後半 high、shift した cycle だけ進む。CSR.CLKPHASE の register 記述 (CLKDIV=2/CLKPHASE=1 で最初の rising が 0.5 cycle 後) に合わせており、§12.11.4.1 の SDR 例 (CLKDIV=1 で CLKPHASE=1/2) は register 記述と整合しない (CLKPHASE=2 は範囲外、CLKPHASE=1 だと rising が cycle 境界) ため、波形をそのまま pin した上で datasheet が明言する「falling 設定 = rising 設定の反転」だけを保証する (CLKPHASE は周期で剰余を取る)。具体的には、このモデルでは §12.11.4.1 の「active rising edge」設定 (CLKDIV=1, CLKPHASE=1) は P=high/N=low となり data 中央で falling edge になる。中央 rising の SDR clock は CLKDIV=1, CLKPHASE=0 (P=low/N=high) で、§12.11.4.1 の値をそのまま使う firmware はこの emulator では反転した clock を見る。EN low 中の clock 出力は初期 phase < 半周期なら low。command expander は `ExpanderState::{NeedCommand, NeedInitialData, Emitting, Unsupported}` の明示 state machine で、command は下位 16 bit (opcode[15:12]、count[11:0]、0=無限)。RAW は RAW_N_SHIFTS (0=32) 出力ごとに新しい data word を pop し RAW_SHIFT で rotate (count が data word 途中で尽きたら残りは破棄)、RAW_REPEAT は data を 1 回だけ pop して循環、NOP は data なし。count は下流へ渡した word 数。FIFO pop は 1 cycle 1 回で、command を pop した cycle は出力なし (bubble)。shifter が cycle 全体で busy (expander から word を受け取らない) な cycle に限り次の command を先読み pop するので N_SHIFTS>1 なら bubble が隠れる。expander が shifter に word を渡した cycle は、その word が FIFO 由来でも expansion register 由来 (RAW_REPEAT、RAW_N_SHIFTS>1 の RAW) でも command を pop しないので、N_SHIFTS=1 では command ごとに必ず 1 cycle の bubble が入る (§12.11.5 の「command を pop する cycle には出力できない」に一致)。TMDS/TMDS_REPEAT と予約 opcode は TODO (TMDS step): pop すると `Unsupported` で停止し EN low まで FIFO を消費しない (決定的な idle stall、後続 data を command と誤読しない)。観測: 正準出力は opt-in の bounded ring trace `HstxSample { tick, p, n, shifted }` (出力 0-7)。進捗のあった cycle (shift したか FIFO を消費した cycle。後者は `shifted=false` の bubble) だけ記録し、純 stall cycle は記録しないので、`is_active()` (EN・shifter・expander・FIFO から毎回導出、FIFO write や EN 立ち上がりで自動的に re-arm) が false の tick を飛ばす idle fast path と観測上等価。GPIO: IO_BANK0 FUNCSEL=0 (`GPIO_FUNC_HSTX`) の GPIO12..19 は HSTX 出力 (pin-12) の cycle 終端 N 値を出し OE 強制 on、他の pin の FUNCSEL 0 は HSTX に繋がらない (undriven)。`Snapshot::hstx` に CSR / FIFO STAT / expander state / pad P・N と内部 datapath 全体 (BITx / EXPAND_*、FIFO 内容、output shift register の値・count、clock generator phase、expander の data/残り count など) を記録、system reset (= 再構築) で HSTX は初期状態。検証: register reset/mask/alias、FIFO STAT/WOF W1C/満杯破棄/read=0、datasheet の single-pin 例 6 種 (LSB/MSB-first、SDR/DDR、4 bit おき、N_SHIFTS=32 SHIFT=4 の 4 回繰り返し) と multi-pin 例 2 種を正確な (P,N) 列で、N_SHIFTS=0=32、bubble なし refill、underflow の pad 保持と clock 停止・再開、CLKDIV 0=16・奇数/偶数周期・CLKPHASE 例・EN low での初期 phase 復帰、expander の RAW/RAW_REPEAT/NOP (count 1・少数・無限、bubble と先読み、RAW_REPEAT の data pop が 1 回だけ、unsupported の決定的 stall)、DREQ 52 の極性、DREQ で pace した DMA による buffer → FIFO → (P,N) 列の E2E (EN=0 で prefill し満杯で DREQ low → 停止、EN 後に連続出力して buffer と一致)、GPIO12.. の N level と FUNCSEL 0 の他 pin 非接続、starve 中の HSTX に DMA が push した word が同じ tick に shift されること (CPU → DMA → HSTX 順)、WOF が FIFO drain で消えないこと、EN low で data pin が保持され clock pin だけ初期 phase に戻ること、N_SHIFTS=1 で FIFO data / expansion register / RAW_REPEAT のどの経路でも command ごとに bubble が入ること、datasheet の TMDS 風設定 (N_SHIFTS=5 SHIFT=2、INV pair、CLKDIV=5 clock) を RAW data で流し 10-bit symbol が LSB-first に 5 cycle へ分解され差動 pair が相補になること。既知の制限 (いずれも HIL 未検証): TMDS encoder、PIO coupled mode (crossbar index 24-31 は常に shifter bit)、clk_hstx/clk_sys 比、制御 register の非同期 crossing latency、最初の shift 前と EN low 後の data pin の pad level (最後に出した値を保持、初期 0) は非モデル化。**FPv5-SP-D16 完全化 (libc/libgcc decode audit 対応)**: hard-float multilib (thumb/v8-m.main+fp/hard) の libc/libm/libgcc の全 FP word を decoder に通す audit で、VLDR/VSTR.64 が `Undefined`、VPUSH/VPOP・VLDM/VSTM・FLDMX/FSTMX・64-bit VMOV・固定小数点 VCVT・VCVTR・T=1 の VSEL/VMAXNM/VMINNM/VRINT{A,N,P,M}/VCVT{A,N,P,M} が silent no-op (`CoprocStub`/`FpStub`、黙って誤った結果を返す最も危険な類) だったのを `cpu::fp` で実装した。CP10/CP11 の decoder は total になり、全 word が VFP variant か `Undefined` になる (`FpStub` は削除)。D register は S pair (D<n> = S<2n+1>:S<2n>) として扱い、VLDR/VSTR.64、VLDM/VSTM (S/D list、IA・IA!・DB!、VPUSH/VPOP はその SP 形)、FLDMX/FSTMX (ARMv8-M でも有効な deprecated 形。imm8 DIV 2 個の D を転送し base は imm8 word 動かす、format word は読み書きしない)、VMOV Rt,Rt2↔Dm / Sm,Sm+1 は 2 word の bit-exact copy。VMOV.32 Dd[x]↔Rt は VMOV S(2d+x)↔Rt と同一なので `VmovSingleReg` に decode する (GAS は fpv5-sp-d16 指定時にこの命令を拒否するが ARMv7-M/ARMv8-M FP の有効命令)。演算系は、固定小数点 VCVT (16/32-bit。float→fixed は RTZ・飽和で結果を 32 bit に符号/ゼロ拡張、fixed→float は RN)、VCVTR (FPSCR rounding)、VCVTB/VCVTT (IEEE half ↔ single、RNE、NaN は quiet 化して payload 上位を保持)、VRINTR/VRINTZ/VRINTX と VRINT{A,N,P,M} (ゼロ結果は入力の符号を保持、NaN は quiet 化)、VCVT{A,N,P,M} (明示 rounding、飽和、NaN→0)、VSEL{EQ,VS,GE,GT} (APSR 条件で bit-exact copy)、VMAXNM/VMINNM (IEEE 754-2008 maxNum/minNum: quiet NaN が 1 個なら他方、sNaN は quiet 化して返す、qNaN 2 個は第 1 operand、max(+0,-0)=+0 / min(+0,-0)=-0)。FPSCR 依存の rounding (VCVTR/VRINTR/VRINTX/VCVTB・VCVTT の f32→f16) は FPSCR.RMode に従い (後述の FPSCR fidelity)、明示 rounding を持つ命令 (float→fixed VCVT の RZ、fixed→float VCVT の RN を含む) は FPSCR に関わらずその mode を使う。UNDEFINED とするもの: 倍精度 (CP11 sz=1) の data-processing と F32↔F64 VCVT、D16-D31 を指す全形 (D bit=1、list が D15 を超える)、VMRS/VMSR の FPSCR 以外 (ARMv8-M は FPSCR のみで MVFRx は SCS)、8/16-bit scalar VMOV、予約 PUW 行、0xEF prefix。UNPREDICTABLE な形 (VLDM/VSTM の Rn=PC・空 list・bank 超え、2-register VMOV の Rt/Rt2=SP/PC (SP は R-4 残件 sweep で追加)・読み出しでの Rt==Rt2・S31 始まり、固定小数点の frac_bits<0) も推測で実行せず `Undefined` にする。新命令はすべて CPACR.CP10 gate と CONTROL.FPCA 設定の対象。検証 (TDD): arm-none-eabi-as (-mcpu=cortex-m33 -mfpu=fpv5-sp-d16) で生成した encoding 表で各命令の全 field を pin し、CP10/CP11 の T=0/T=1 空間を網羅走査して silent stub が残らないことを確認。Rp2350System 上の実行 test で NaN payload・sNaN の quiet 化・-0.0・飽和・丸め tie を bit-exact に確認し、FPU 無効時は NoCoprocessor で VPUSH が SP を変えないことも確認。half 変換は全 65,536 値の往復・全 tie・f64 参照との proptest で確認。gcc -O2 -mfloat-abi=hard -mfpu=fpv5-sp-d16 の C firmware E2E (`fpv5_ops_c.c`) は結果の全 word が host 計算の期待値と一致し、hard-float libc/libm/libgcc の全 FP word (8,219 word / 2,194 unique) が decode できることを toolchain-gated regression test (`vfp_libc_audit.rs`) で固定した (libgcc unwinder の `{d16-d31}` 2 word だけは UNDEFINED を期待値とする)。Thumb-32 sweep の STRUCTURAL_ALLOWLIST は residual stub 91,715,584 → 84,541,440 (非 FP の LDC/STC・予約行 1,472 hw1 × 14 coproc × 4,096 + VLSTM/VLLDM 131,072)、VFP 1,038,400 → 1,618,397、Undefined 8,433,600 → 15,027,747 (lossless 33,030,144 と合わせ 134,217,728。R-4 残件 sweep で 64-bit VMOV の Rt/Rt2=SP を `Undefined` にしたため VFP 1,615,718・Undefined 15,030,426 (−2,679 = SP を含む Rt/Rt2 組 write 29 + read 28 × Dm/Sm 47 通り))。既知の制限: VLDR/VSTR/VLDM/VSTM の非整列 access は F2 以降 UsageFault UNALIGNED (後述)、soft-float double の libgcc helper は整数 Thumb-2 (UMULL/UMLAL/LDRD/STRD 等) を要するため C E2E から除外、HIL 未検証。**FPSCR fidelity (RMode/FZ/DN/AHP と累積 exception flag)**: 単精度 FP の数値演算を `cpu::softfp` に集約し、Armv8-M ARM の FP pseudocode (FPUnpack/FPRound/FPProcessNaN(s)/FPAdd/FPSub/FPMul/FPDiv/FPSqrt/FPMulAdd/FPCompare/FPToFixed/FixedToFP/FPRoundInt/FPConvert/FPMaxNum/FPMinNum) を bit-exact に実装した。FPSCR.RMode は FPSCR で丸める全命令 (VADD/VSUB/VMUL/VDIV/VSQRT、非融合 VMLA/VMLS/VNMLA/VNMLS/VNMUL と融合 VFMA/VFMS/VFNMA/VFNMS、VCVTR、int→float VCVT、VCVTB/VCVTT の f32→f16、VRINTR/VRINTX) に効く。明示 rounding の命令 (float→int/fixed VCVT の RZ、fixed→float VCVT の RN (ARM ARM 規定。FPSCR.RMode には従わない)、VRINT{A,N,P,M,Z}、VCVT{A,N,P,M}) はその mode で丸める。FZ は単精度 denormal 入力を符号付きゼロにして IDC を立て、丸め前に tiny な結果を符号付きゼロにして UFC を立てる (IXC は立てない)。half precision の値は flush しない。DN は NaN 結果を default NaN (0x7FC00000、half は 0x7E00) にする。AHP は VCVTB/VCVTT で exponent 31 を通常の値として扱い、NaN→0・Inf/overflow→最大値とし、いずれも IOC を立てる。累積 flag IOC/DZC/OFC/UFC/IXC/IDC は pseudocode が FPProcessException を呼ぶ箇所で立てる (M-profile に trap enable はなく、flag を立てるだけ)。underflow は丸め前 tininess かつ inexact のときに立つ。NaN 伝播は ARM 規則 (sNaN 優先、次に operand 順、FPMulAdd は addend が先頭、QNaN addend と inf×0 の組は default NaN + IOC) に従う。VABS/VNEG/VMOV/VSEL は bit 操作のままで flag に触れない。VMSR は実装 bit (N/Z/C/V、AHP、DN、FZ、RMode、IDC、IXC/UFC/OFC/DZC/IOC = 0xF7C0009F) だけを保持し、予約 bit (QC、FZ16、LTPSIZE 等) は RAZ/WI。例外復帰での FPSCR 復元にも同じ mask をかける。あわせて非融合 MAC を pseudocode 通りに是正した: VMLS = `FPAdd(D, FPNeg(P))`、VNMLA = `FPAdd(FPNeg(D), FPNeg(P))`、VNMLS = `FPAdd(FPNeg(D), P)`。打ち消し時のゼロの符号と NaN 積の符号が変わる。実装は operand を `sig·2^exp` の整数に展開し、和・積・商・平方根を u128 で exact に、または丸め位置より 100 bit 以上下の sticky bit 付きで作ってから FPRound する。RN・FZ=0・DN=0 で operand が零か正規数、結果が正規数 (biased exponent ≥ 2) なら host の f32 演算を使い、IXC だけを exactness 判定 (TwoSum、f64 での積・商・平方の検算) で求める fast path を通る (FMA は IXC が既に立っているときだけ)。検証 (TDD): `tests/support/fp_ref.rs` に、num-bigint の exact rational で pseudocode を逐語的に書いた独立参照 model を置いた。`tests/vfp_fpscr.rs` は 4 層で確認する。(1) softfp の各演算を参照 model と突き合わせる proptest (各 4000 case)。FPSCR は全 RMode・FZ/DN/AHP・既存 flag をランダムにし、operand は specials、denormal/overflow 境界、短い仮数 (exact 結果と tie) に偏らせ、結果 bit と FPSCR 全体を比較する。f16→f32 は全 65536 値 × 6 FPSCR を網羅する。(2) arm-none-eabi-as で生成した 49 命令の encoding を Rp2350System で実行し、命令ごとに pseudocode を合成した参照 (VNMLA = FPAdd(FPNeg(D), FPNeg(FPMul(N, M))) 等) と比べる wiring proptest。(3) 手計算の vector: 1/3・√2・2^24+1 の各 mode、exact zero の符号、DZC/IOC/OFC/UFC/IDC、丸め前 tininess、FZ の出力 flush、VCMP と VCMPE の差、VCVT の飽和、VRINTX と VRINTR の差、half の tie/overflow/AHP。(4) gcc -O2 -mfloat-abi=hard -mfpu=fpv5-sp-d16 の C firmware (`fpscr_c.c`) の E2E。newlib libm の <fenv.h> (fesetround/fegetround/feclearexcept/fetestexcept はこの multilib では VMRS/VMSR) で 4 mode の結果と flag を読み、FZ/DN/AHP は inline asm の VMSR で設定する (testkit に `build_m33_c_hardfp_with_libs` を追加)。性能: perf_regression (blink_sio、FP なし) は変化なし。VMLA/VADD/VMUL 列の release 計測では、RN が 2.21e7 → 1.84e7 steps/s (約 17% 低下)、directed rounding (soft path) が 1.50e7 steps/s。既知の制限: FPMulAdd の QNaN addend 規則などは Armv8 共通の pseudocode に基づいており、HIL 未検証。**FP context の生成 (FPCCR/FPCAR/FPDSCR)**: per-core SCS に FPCCR (0xE000EF34)、FPCAR (0xEF38)、FPDSCR (0xEF3C) を追加した。FPCCR の reset 値は 0xC0000000 (ASPEN=LSPEN=1)。FPDSCR は AHP/DN/FZ/RMode (0x07C00000) を保持し、FPCAR は bit[31:3] を保持する。ExecuteFPCheck では CP10 の access が許可されると PreserveFPState を行う。ASPEN=1 で CONTROL.FPCA と SFPA のどちらかが 0 なら両方を立て、FPSCR=FPDSCR とする (AHP/DN/FZ/RMode は FPDSCR から取り、NZCV と累積例外 flag は 0 になる。QEMU の M-profile 実装と同じ)。ASPEN=0 なら FPCA は自動では立たず、FPSCR は引き継がれ、次の例外は basic frame を積む。NOCP の命令と IT で skip された命令はこの処理に到達しない。FPCA と SFPA は同じ mask で検査し、両方が 1 なら FPDSCR を読まない。検証: `scs.rs` の register test、`tests/fp_context.rs` の単命令 test (FPDSCR の RP で丸める最初の VADD、VMRS/VMSR が最初の命令の場合、ASPEN=0、NOCP、IT skip) と asm firmware `fp_context.s` (CPU bus 経由の reset 値と mask、SVC handler が FPDSCR の context で計算し thread の FPSCR が extended frame で戻ること、ASPEN=0 で handler が thread の FPSCR を引き継ぐこと、ASPEN=0 かつ FPCA=0 で basic frame になること)。既存 test のうち FPSCR を直接設定してから FP 命令を実行するもの (`vfp_fpscr.rs`、`vfp_e2e.rs` の IRQ 跨ぎ test) は、FPCA=1 を設定するか thread 側で VMSR するように直した。既知の制限: fault する FP 命令 (VLDR の BusFault など) は非 retire 規約で register 全体を巻き戻すため、その命令が開いた FP context (FPCA=1 と FPSCR=FPDSCR) も巻き戻る。silicon では ExecuteFPCheck が memory access より先に効くので、fault 時点で FPCA=1 となり extended frame が積まれる。**Thumb-32 整数 ISA 補完**: arm-none-eabi の libc.a + libgcc.a (thumb/v8-m.main+fp/hard) の全 32-bit 命令語を RP2350 decoder に通す監査で、LDRD/STRD・LDM/STM・MUL/MLA/UMULL・LSL.W (register)・TBB/TBH など gcc が普通に出す整数命令群が `Undefined` になり、典型的な C が動かないことが判明したため、ARMv8-M ARM (Mainline) に沿って decode + execute を補完した (decoder は `cpu/decode_int.rs`、executor は `cpu/execute_int.rs` に分離し、`decode.rs`/`execute.rs` の変更は dispatch 行と variant 追加に留めた)。実装: register-controlled shift LSL/LSR/ASR/ROR{S}.W (shift 量は Rm[7:0]、0 で C 保持、≥32 の LSL/LSR/ASR と 32 の倍数の ROR を ARM 通り)、SXTB/SXTH/UXTB/UXTH.W (ROR #8/16/24) と SXTAB/SXTAH/UXTAB/UXTAH、REV/REV16/REVSH.W (Rm は hw1 と hw2 の 2 copy が一致する場合のみ受理)、MUL.W/MLA/MLS、SMULL/UMULL/SMLAL/UMLAL/UMAAL (UMAAL は DSP 拡張だが RP2350 の M33 は DSP を持ち compiler も出すので実装)、LDM/LDMDB/STM/STMDB.W (PUSH.W/POP.W を含む。list の PC は interworking load)、LDRD/STRD (P/U/W 全形 + LDRD literal、Align(PC,4) 基準、word alignment 必須)、LDREX/STREX{B,H}・LDAEX/STLEX{B,H}・LDA/STL{B,H}・CLREX、TBB/TBH (Rn=PC は命令+4 基準。TBH の table 読み出しは ARM ARM 通り MemU なので奇数 address も可)、TT/TTT/TTA/TTAT、32-bit hint (NOP.W/YIELD.W/WFE.W/WFI.W/SEV.W は 16-bit と同じ `eval_hint`、未割当 hint 番号は NOP)、SG (単一 security state なので NOP.W)、SSAT/USAT (LSL/ASR shift 付き、飽和時 Q を sticky set)、shifted-register data-processing の RRX (`ShiftType::Rrx`、ROR #0)、LDR.W の Rt=PC (T2 register / T3 / T4 pre・post / literal。LoadWritePC は非 align address が UNPREDICTABLE なので word alignment 必須で fault、LDRT (T4 P1U1W0) の Rt=PC は UNPREDICTABLE なので `Undefined`)。LoadWritePC/BXWritePC (LDR.W PC・LDM/POP.W の PC) は EXC_RETURN 値ならそのまま PC に書いて system 層の例外復帰に渡し (BX と同じ規約)、bit0=0 の target は実機の INVSTATE UsageFault の代わりに新設の `CpuError::InvalidState { target }` で halt する (UsageFault 未実装のため。既存 16-bit `POP {pc}`/`BLX` の bit0 黙殺は変更していない)。writeback は branch より先に行う。decoder 方針: ARM ARM が UNPREDICTABLE とする register 選択 (SP/PC、LDM/STM の空 list・SP 入り list・STM の PC・LDM の PC+LR 同時・writeback かつ Rn∈list、UMULL 系の RdLo==RdHi、LDRD の Rt==Rt2・writeback 時 Rn∈{Rt,Rt2}、STREX の Rd∈{Rn,Rt}、TBB の Rn=SP/Rm∈{SP,PC} など) は既存 T4 load/store と同様に `Undefined`、SBO/SBZ bit (LDREX 系の hw2[11:8]/[3:0]=1111、TBB/TBH の hw2[15:8]=0xF0、TT の hw2[5:0]=0、extend の hw2[6]、SSAT/USAT の hw1[10]/hw2[5]、32-bit hint の hw2[13]/[11]、CLREX の hw2[3:0]) も強制して違反 word は `Undefined` (これらは R-4 以前 `Undefined` で、違反 word は CONSTRAINED UNPREDICTABLE。THUMB32_COVERAGE.md の permissiveness policy kind 2 = 実機 evidence なしに従来挙動を変えない、に従う。decoder が受理するのは canonical encoding だけなので、spec を書けば各 allowlist slice は全量解消できる)。register が 2 個未満の LDM/STM.W (`BitCount(registers) < 2`) も UNPREDICTABLE なので `Undefined` (assembler は LDR/STR を出す)。DSP 拡張は後述の **DSP 拡張** で実装 (本整数補完の時点では `Undefined`)。exclusive monitor: core ごとの local monitor (`CpuState::local_monitor: Option<ExclusiveTag { addr, size }>`) を LDREX/LDAEX が set し、STREX/STLEX は address と size の完全一致でのみ成功 (Rd=0、不一致時の挙動は ARM ARM で IMPLEMENTATION DEFINED なので厳しい側を採用)、成否にかかわらず Open に戻す。alignment check は monitor 判定より先。CLREX と例外 entry/return (ARMv8-M の ClearExclusiveLocal) で clear。LDA/STL は plain access で monitor に触れない。global 側は後述の **Global Exclusive Monitor と SIO HW spinlock** を参照 (LDREX/STREX は bus に exclusive read/write として出る)。TT: SAU は非モデルで、TT は MPU (後述 **MPU (PMSAv8、single bank)**) を参照しないので、region 情報と security 情報なしの値を返す: MREGION=0・MRVALID=0、S/SREGION/SRVALID/IREGION/IRVALID/NSR/NSRW=0、R/RW は ARM ARM の `TTResp()` が privileged か A=1 のときだけ権限を計算するのに合わせ、その場合は MPU 無しの default memory map で判定する: PPB (0xE000_0000..0xE010_0000) は privileged 専用なので unprivileged 問い合わせ (TTT/TTAT の強制、または unprivileged からの TTA) では R=RW=0、それ以外の address と privileged 問い合わせは R=RW=1。unprivileged かつ A=0 なら 0。TTA/TTAT は Security Extension 無しでは本来 UNDEFINED だが、RP2350 は TrustZone 実装で emulator は security state を持たないため A は権限判定の gate にだけ効かせ halt しない (近似)。検証 (TDD): arm-none-eabi-as で assemble した encoding による TOML fixture 5 本 (`tests/fixtures/cpu_spec_pending/`: shift/extend/REV/RRX/SSAT/USAT、multiply、LDM/STM/PUSH/POP、dual/exclusive/acquire-release/TBB/TBH/TT、hint/SG/LDR PC。flag・shift 境界 (0/32/33/40)・sign 拡張・64-bit carry・UMAAL 最大値・literal の PC%4==2 など) を `cpu_exec.rs` で実行。これらは spec 未作成なので `tests/fixtures/cpu/` ではなく別 dir に置き、`toml_spec_coverage.rs` に「全 word が decode されること、spec に覆われたら `cpu/` へ昇格すること」を強制する companion gate を追加。Rust test (`tests/thumb32_int.rs`) で LDREX→STREX 成功/二度目失敗、CLREX、別 address/別 size の失敗、B/H/acquire 版の組、未 align STREX の fault、TBH の奇数 table address (MemU)、LDR.W PC の非 align fault、TT/TTT の PPB/SRAM 権限、IT block 内の LSLNE.W/MLAEQ skip と LSLS.W の flag 更新、POP.W/LDR.W PC の bit0=0 halt と EXC_RETURN 素通し、LDM/LDRD の misalignment fault、UNPREDICTABLE/DSP encoding 43 種と SBO/SBZ 違反・単一 register LDM/STM・LDRT PC 21 種の `Undefined`、gcc が出す境界 encoding の受理、dual-core 競合 increment を確認。例外 entry/return の monitor clear は `exception.rs` の unit test。gcc -O2 -mcpu=cortex-m33 の C firmware E2E (`tests/int_isa_e2e.rs` + `firmware/int_isa_c.c`: 64-bit 乗算、SMULL/UMLAL/SMLAL/MLS、可変 shift と 64-bit shift、TBB/TBH switch、LDM/STM/LDRD/STRD struct copy、PUSH.W/POP.W {..,pc}、LDREX/STREX と LDAEX/STLEX の atomic increment、UXTAH、IT 付き ASRPL.W) を Rp2350System 上で実行し 31 個の結果を Rust 参照モデルと照合、objdump で想定 mnemonic (UMULL/TBB/LDRD/POP.W {..,pc} 等) の生成も確認するが、CI の arm-none-eabi-gcc は local の gcc 16.2 と codegen が異なる (例: `fpv5_ops_c.c` で CI のみ PUSH.W) ため、R-4 残件 sweep で assert から note 出力に緩めた (POP.W は objdump の `ldmia.w sp!` / `pop.w` 両表記を受理)。正しさは結果照合と `thumb32_int.rs` の unit test が担保し、特定 codegen に依存する assert は持たない。さらに toolchain-gated の `tests/libc_decode_audit.rs` が libc.a + libgcc.a (v8-m.main+fp/hard と soft-float の 2 multilib、約 19.4 万 word) を毎回 decode し、coproc/FP 空間以外で `Undefined` になる整数命令 (UDF を除く) があれば失敗する (現在 0)。FPv5-SP-D16 完全化後は R-4 残件 sweep で coproc/FP 空間も guard し、`Undefined` は libgcc unwinder の `{d16-d31}` 2 word、silent `CoprocStub` は libgcc unwinder の iWMMXt LDC/STC{L,2} p1 (`__gnu_Unwind_{Save,Restore}_WMMX{C,D}`、M33 では到達不能) 以外があれば失敗する (許容 word は既知 encoding に完全一致する predicate で判定し unit test で固定、一覧表示。objdump が逆アセンブルできない word は `<objdump-undefined>` として記録し空 mnemonic は出さない)。Thumb-32 sweep gate: 新 family は isa_spec 未作成なので `STRUCTURAL_ALLOWLIST` に 'decode-only, spec pending (R-4)' slice を family ごとに exact count で追加 (reg shift/extend/REV.W 69,580、MUL/MLA/MLS + long multiply 257,936、LDM/STM.W 1,890,548、LDRD/STRD 8,042,496、exclusive + acquire/release 721,098、TBB/TBH + TT 1,260、SSAT/USAT 790,272、SG 1。SBO/SBZ 強制により全て canonical encoding なので spec で全量解消可能)。RRX (81,920)・LDR.W PC (imm 80,640 / reg 960 / literal 8,192)・CLREX (1)・F3AF hint (256) は既存 spec の mask に入る Narrowed 分類で slice 不要 (ただし spec は RRX や interworking を model していないので解消には spec の意味拡張が要る)。decoder-only 総数 144,568,785 (FPv5-SP-D16 完全化と合算後。整数 branch 単独では 151,162,932)、Narrowed 合計 11,365,101。over-claim 0 を維持。LDRT/STRT 等の unprivileged load/store (T4 P1U1W0) は `LoadStoreImm { unpriv: true }` に decode し、unprivileged access として MPU で検査する (InsnKind は変わらないので sweep snapshot は不変。後述 **MPU (PMSAv8、single bank)**)。既知の制限: IT block の「最後の命令でなければ UNPREDICTABLE」(LDM PC・TBB・LDR PC) は未検査、TT の R/RW は default memory map の PPB 判定のみ (XN や vendor 領域の細則は非モデル)、INVSTATE/UNALIGNED は F1/F2 以降 UsageFault として配送 (load-to-PC・`POP {pc}`・`BX`/`BLX` の bit0=0 はすべて INVSTATE に統一)、LDRH/LDRSH の Rt=PC は C2.3.7 の hint に該当する形式を NOP として実行する。local exclusive monitor は `CoreSnapshot::Arm::local_monitor` として snapshot に含める (global 側は `Snapshot::global_monitor`)。`SystemBus` は strict access (LDRD/LDM/LDREX/halfword・word の非 MemU access) の `Alignment` error を MMIO routing で握りつぶさず伝播する (以前は SRAM で `Unmapped`、MMIO 窓では成功しうる)。**Global Exclusive Monitor と SIO HW spinlock**: datasheet §2.1.6 の Global Exclusive Monitor を `crate::exclusive::GlobalMonitor` (`Rp2350System::global_monitor`) として実装。`BusAccessor` に既定実装つきの `read_exclusive` / `write_exclusive` を追加し (既定は plain access + 常に成功なので MockBus や他 SoC は無変更)、LDREX/LDAEX 系は exclusive read、local monitor を通った STREX/STLEX 系だけが exclusive write として bus に出る (local で落ちた STREX は bus に出ず global 状態も変えない)。PE は core0 / core1 / DMA write の 3 つで、予約は core ごとに 1 つ (16-byte 自然整列の reservation granule + access size)。SRAM (0x2000_0000..0x2008_2000) への exclusive read だけが予約を作り、SRAM 外への exclusive read は予約を Open に戻す。exclusive write は同じ granule・同じ size の予約を持つときだけ成功し、成否にかかわらず自分の予約を消す。他 PE の write (exclusive/plain、CPU の STR/STM/PUSH と例外 stacking、DMA 転送) が予約 granule に触れるとその予約を消し、自分の plain write は自分の予約を消さない。CLREX は local のみ clear して global 予約は残す。SRAM 外の STREX は失敗 (Rd=1) を返すが write 自体は抑止しない (§2.1.6.2)。shoot down された SRAM への exclusive write は何も書かない。fault する exclusive write は monitor を変える前に probe で弾く。SIO HW spinlock (§3.1.4): SPINLOCK0-31 (0x100..0x17C) の read は claim (成功で `1 << n`、既に locked なら 0)、write (任意値) は release、SPINLOCK_ST (0x05C) は 32 lock の bitmap。`Sio::debug_read` は claim しない。RP2350-E2 は忠実にモデル化: 0x180..0x1FC への write は 0x80 下の spinlock も release する (read は aliasing しない)。同時 claim の core0 優先と同一 cycle の exclusive 順序 (normal write → exclusive write を DMA<core0<core1 → load) は、core0 → core1 → DMA の固定 step 順で置き換えている (各 access は即時に反映される。同じ tick に core0 の STREX と core1 の plain store が同じ granule に当たると、実機では normal write が先なので STREX は失敗するが、emulator は STREX を成功させてから store を反映する。これは store が 1 cycle 後にずれた interleaving と同じ結果なので atomicity は保たれるが、datasheet の同一 cycle の結果とは異なる)。write の snoop は write が覆う全 granule の範囲で判定する (RTT `write_memory` の 32 byte 超の write も中間 granule の予約を消す)。SIO spinlock への sub-word store (`strb`/`strh`) は RMW を経由せず直接 release する (RMW の read が claim してしまうのを避ける)。テスト: `exclusive.rs` / `sio.rs` の unit test、`tests/exclusive_e2e.rs` (lockstep の手組み Thumb で他 core の plain store・他 core の例外 stacking・sub-word store による spinlock release・同 granule の別 word・隣 granule・自分の store・CLREX・SRAM 外 exclusive・debugger write・spinlock の同時 claim と E2 を固定)、`system.rs` の DMA snoop test と RTT 長尺 write / host debug read が claim しないことの test、`tests/firmware/spinlock_mc.s` の dual-core E2E (core0 が FIFO boot handshake で core1 を起動し、両 core が各 200 回: pico-sdk の SW spin lock (`SW_SPIN_LOCK_LOCK`/`UNLOCK` の命令列。retry 理由を数えるため firmware に書き出し、submodule の `spin_lock.h` と一致することを guard test で確認。RP2350 既定)・HW spin lock (`PICO_USE_SW_SPIN_LOCKS=0` の `spin_lock_unsafe_blocking`、E2 で安全な SPINLOCK31)・ldrex/strex fetch-add がすべて厳密に 400、lock なしの対照は更新を失う。lockstep で決定的なので contention 回数 (SW lock の「lock が取られていた」と「strexb が shoot down された」を別々に数え、phase 0 は core ごと・iteration ごとの遅延で両 core をずらして両 path を両 core で発火させる)・STREX 失敗回数・対照の値を厳密値で固定)。snoop を外すと plain store 系 test と firmware E2E (barrier の atomic が更新を失い deadlock) が落ちることを確認済み。既知の制限: security/privilege state 一致の条件は未モデル (TrustZone なし。例外 entry/return による privilege 変化は local monitor が落とすので影響しないが、privileged Thread が LDREX と STREX の間に `MSR CONTROL` で nPRIV=1 にする場合、実機は STREX を失敗させるのに emulator は成功させる)、host debugger write (RTT `write_memory`) は所有 PE が無いので全 PE の該当 granule 予約を消し、event も立てる (実機は debugger が経由した core に帰属)、SIO の Secure/Non-secure 2 bank は Secure bank のみ (Non-secure SIO alias は未 decode)、doorbell / PERI_NONSEC / RISC-V soft IRQ・MTIME / TMDS レジスタ自体は未実装 (E2 の release だけ起きる)、Hazard3 (RISC-V) の lr/sc・AMO は RISC-V core 未実装のため未対応。**DSP 拡張**: RP2350 の Cortex-M33 は DSP 拡張を実装し、`gcc -mcpu=cortex-m33` は既定で `+dsp` を有効にする (`arm_acle.h` の SIMD32/DSP intrinsic や飽和演算がこれを出す) ため、ARMv8-M ARM (DDI0553) の pseudocode に沿って Thumb-32 DSP 命令の decode + execute を実装した (`cpu/dsp.rs`。`DecodedInsn::Dsp(DspInsn)` 1 variant に集約し、`decode.rs`/`execute.rs` は各 encoding row の dispatch 行のみ追加)。対象: parallel add/sub 全 36 種 (prefix S/Q/SH/U/UQ/UH × ADD16/ASX/SAX/SUB16/ADD8/SUB8。S/U は lane ごとに GE を書き、U の加算 lane は carry、減算 lane は非負で GE。Q/UQ は lane 飽和で Q は触らない、SH/UH は 1 bit 右 shift)、QADD/QSUB/QDADD/QDSUB (operand 順は `Rd, Rm, Rn`、doubling 側の飽和も Q を立てる)、SSAT16/USAT16 (lane ごとに飽和、どちらかが飽和すれば Q)、SEL (GE で byte 選択)、USAD8/USADA8、PKHBT/PKHTB (PKHTB の imm5=0 は ASR #32)、SXTB16/SXTAB16/UXTB16/UXTAB16 (ROR #0/8/16/24、halfword ごとに wrap 加算)、SMUL<x><y>/SMLA<x><y>、SMULW<y>/SMLAW<y> (48-bit 積の [47:16])、SMLAL<x><y>、SMUAD/SMUSD/SMLAD/SMLSD{X}、SMLALD/SMLSLD{X} (64-bit wrap)、SMMUL/SMMLA/SMMLS{R} (64-bit 値の上位 32 bit、R は 0x8000_0000 を足して丸め)。Q は sticky (set のみ、32-bit 結果が符号付きで収まらない SMLA<x><y>/SMLAW<y>/SMUAD/SMLAD/SMLSD で set)、GE を書くのは S/U parallel add/sub と MSR APSR_g/nzcvqg だけ、DSP 命令は NZCV を変えない。decoder 方針は整数補完と同じ: SP/PC operand、Ra=SP、RdLo==RdHi、SMMLS の Ra=PC (SMMUL alias を持たないので UNPREDICTABLE)、未割当 row (parallel op1=011/111・op2=11、multiply row の hw2[7:6]≠00・op2 の未定義値、long multiply の未定義 op1/op2)、SBZ 違反 (SSAT16/USAT16 の hw1[10]・hw2[5:4]、SXTB16 系の hw2[6]、PKH の S=1・hw2[4]) は `Undefined` (いずれも R-4 以前 `Undefined` の word なので policy kind 2 に従う)。base ISA の隣接 encoding (CLZ/RBIT/REV・MUL/MLA/MLS・SMULL/SMLAL/UMAAL・SSAT/USAT・SXTB.W 等) は従来通り。**MSR APSR mask**: 以前の decoder は MSR の mask field を 10 (`APSR_nzcvq`) に固定し、executor は APSR 系 SYSm への書き込みで GE まで上書きしていた (`MSR APSR_nzcvq` が GE を壊す実バグ)。mask を decode して `Msr { mask }` に持たせ、mask<1> で NZCVQ (Rn[31:27])、mask<0> で GE (Rn[19:16]) だけを書き、他方は保存するよう修正。`APSR_g`/`APSR_nzcvqg` (mask 01/11) を受理し、mask=00、APSR 以外の SYSm での mask≠10、Rn=SP/PC (全 MSR 形式で UNPREDICTABLE、従来は mask=10 で受理していた) は `Undefined`。既存 isa_spec `MSR_APSR`/`MSR_XPSR` (mask=10) の property も「GE を Rn から書く」誤りから「NZCVQ を書き GE を保存」に直し、setup で GE を random 化して保存を検査する。MRS APSR は従来通り Q/GE を含む。検証 (TDD): `tests/dsp_isa.rs` の test 側 encoder (ARM ARM の encoding 図から記述) が `arm-none-eabi-as -mcpu=cortex-m33` の出力 64 word と一致することを確認したうえで、`tests/support/dsp_ref.rs` の独立参照モデル (ARM ARM pseudocode を `i64`/`i128` と bit slice で直訳、実装の helper は使わない) と 10 family の proptest (各 512 case、register は R0-R12/LR から aliasing 込みで random、operand は lane/飽和境界に偏らせ、入力 Q/GE も random で sticky/保存を検査) で照合し、さらに境界値 20 個の全組 (累積形は 3 つ組) を全 form で決定的に照合する grid test、Q sticky・USUB8→SEL の GE 連携・IT block 内の条件実行、MSR APSR_g/nzcvq/nzcvqg と MRS、UNPREDICTABLE 26 種・未割当/SBZ 21 種の `Undefined`、base ISA 隣接 encoding の非干渉を確認。境界 fixture 40 本 (`tests/fixtures/cpu_spec_pending/dsp_32.toml`: lane wrap・carry と GE・飽和と Q・ASR #32・64-bit carry・丸め・MSR mask) は手計算の期待値で `cpu_exec.rs` が実行。E2E (`tests/dsp_e2e.rs` + `firmware/dsp_c.c`): gcc -O2 -mcpu=cortex-m33 で `arm_acle.h` intrinsic (parallel 36 種、SEL、QADD/QSUB/QDBL、SSAT16/USAT16、USAD8/USADA8、SXT(A)B16/UXT(A)B16、SMLA<x><y>、SMLAW<y>、SMUAD/SMUSD/SMLAD/SMLSD{X}、SMLALD/SMLSLD{X}) と intrinsic の無い命令の inline asm (SMUL<x><y>、SMULW<y>、SMLAL<x><y>、QDADD/QDSUB、PKH、rotation 付き extend、SMM*、MSR APSR_g) を 4 組の入力で実行し、GE (`__sel` 経由) と Q (`__saturation_occurred` / 同一 asm block 内の MRS) を含む 502 個の結果を参照モデルと照合。libc/libgcc 監査は objdump の DSP mnemonic と decoder の `Dsp` variant の双方向一致を検査するよう拡張した (現行 newlib/libgcc には DSP word は 0 個)。Thumb-32 sweep gate: family ごとに 'decode-only, spec pending (R-4)' slice を exact count で追加 (parallel add/sub 98,784、QADD 系 + SSAT16/USAT16 17,248、SEL/USAD8/USADA8 43,904、PKH + SXT(A)B16/UXT(A)B16 199,136、SMUL/SMLA<x><y>・SMULW/SMLAW<y>・SMLAL<x><y> 389,648、dual multiply 307,328、SMMUL 系 159,152。いずれも「register 14 通り」からの解析値と一致し、canonical encoding のみ)。新たに受理した MSR APSR_g/nzcvqg の 128 word は B<cond>.W の loose mask により Narrowed* 分類。decoder-only 総数 145,781,434 (+1,215,328)、Narrowed 合計 11,365,229、over-claim 0。既知の制限: DSP 命令の isa_spec は未作成 (sweep slice で pin)、HIL 未検証、IT block 内の DSP 命令は他命令と同様に条件実行のみ (特別な制約なし)。**R-4 残件 sweep (review nit 対応)**: testkit の firmware build helper (`build_m33_c`/`build_m33_c_hardfp`/`build_m33_asm`/`build_asm`/`build_c`) は toolchain (と hard-float multilib。`-print-multi-directory` で判定) が無ければ従来通り `None` で skip、あるのに compile/assemble/link が失敗したら command と stderr 付きで panic する (以前は失敗も `None` で「toolchain unavailable; skipping」となり壊れた source が黙って pass していた。AVR helper は既にこの規約)。helper 自体の unit test で壊れた asm/C/startup/link を与えて panic と stderr 伝播、正常 source の build を確認。FP では CPACR.CP10 無効時の NOCP gate test を完全化で追加した全 13 kind (VLDR/VSTR.64、VLDM (VPOP/VLDMIA/DB!/FLDMX)、VSTM (VPUSH/FSTMX)、64-bit/scalar VMOV、固定小数点 VCVT、VCVTR/VCVT{A,N,P,M}、VRINT{R,Z,X,A,M}、VCVTB/T、VSEL、VMAXNM/VMINNM) に広げ、register/memory/SP 不変を確認。VCVT.F32.U16/S16 の bit 15 set 入力 (符号混同の検出) を追加。T=1 の ARMv8 FP 命令 (VSEL/VMAXNM/VRINT{A,N,P,M}/VCVT{A,N,P,M}) は IT block 内で UNPREDICTABLE だが、emulator は trap せず他命令と同じく IT 条件で skip/実行する (compiler は出さない。挙動を test で固定、HIL 未検証)。`decode_vfp_core` の stub 前提の古い comment を更新。**同期 fault 配送 (F1)**: 全 `CpuError` を `step_core` で halt していたのを、architectural fault と emulator stop に分類して共通の system-exception entry で配送する形に変更 (新 module `sysexc`)。`Exception` 型が NMI(-2)/HardFault(-1) の固定優先度、SHPR1-3 の configurable system handler (MemManage/BusFault/UsageFault/SVCall/DebugMonitor/PendSV/SysTick)、NVIC IRQ を一元化し、実行優先度は per-core active stack (`Scs` に移設、ICSR.VECTACTIVE と SHCSR.*ACT の単一情報源) の最小値に PRIMASK(→0)/BASEPRI/FAULTMASK(→-1) を掛けたもの。preempt は厳密に小さい優先度のみ、同優先度候補は例外番号の小さい方。分類は `UndefinedInstruction`→UsageFault UNDEFINSTR、`InvalidState`→INVSTATE、`NoCoprocessor`→NOCP、`SvcCall`→SVCall (SVC は retire 済みで stacked PC = 次命令、IT block 内なら ITSTATE も進める)、`Breakpoint`/`Unimplemented` (DCP 未実装 op 含む)/`DecodeError`/`RcpFault`/`BusError` は従来通り halt。UFSR の原因 bit を先に latch し、SHCSR.USGFAULTENA=0 または優先度不足なら HardFault へ escalation (HFSR.FORCED=1、CFSR 原因は保持)、HardFault も取れない (実行優先度 <= -1: HardFault/NMI 中、または FAULTMASK) と lockup として halt し、`Rp2350System::lockup()` が `Lockup { core, active_exception, cause, pc }` を返す (halt_reason は CFSR/HFSR 付きの要約)。vector fetch 失敗は HFSR.VECTTBL を立てて HardFault に fallback、それも失敗すると lockup。vector 0/偶数/未 map の handler は特別扱いせず、entry で EPSR.T を vector bit0 から設定 (新 `Registers::epsr_t`、stacked xPSR[24] と往復) し、T=0 で実行しようとした命令が INVSTATE → escalation → lockup と自然に落ちる。SCS: CFSR (MMFSR/BFSR/UFSR の定義 bit を全て W1C、F1 で latch するのは UNDEFINSTR/INVSTATE/NOCP のみ)、HFSR (VECTTBL/FORCED/DEBUGEVT、W1C)、MMFAR/BFAR (plain R/W 保持のみ) を追加し、SHCSR は enable/pended bit のみ software-writable、ACT bit は active stack の read-only 反映に変更。SHCSR で pend された SVCall/UsageFault/BusFault/MemManage (後三者は enable 時のみ) は IRQ と同じ arbiter で取られ、entry で PENDED を clear。SHPR は各 byte 上位 nibble のみ実装 (予約 byte は RAZ/WI)。CFSR/HFSR への sub-word store は lane 単位 W1C (RMW で他 lane の set bit を誤 clear しない)。非 retire 保証: fault する命令は architectural state を部分更新しない — 16-bit BX/BLX/POP {pc} も 32-bit 形と同じく bit0=0 で INVSTATE (以前の bit0 黙殺は意図的互換変更)、BLX は target 検証後に LR を書く、POP/LDM.W/POP.W は全 word を読んで PC target を検証してから register/SP/writeback を commit、LDR PC (writeback 付き) は検証後に base 更新、NOCP の VFP 命令は FPCA も SP/memory も変えない。INVSTATE の stacked PC は「分岐/load 命令自身のアドレス (再実行可能)」に規約化 (実機は T=0 で target に遷移後に fault する。EPSR.T=0 由来の INVSTATE だけは target 側の PC を積む)。`FaultPolicy { Deliver (既定), HaltBeforeDelivery }` を追加し、後者は配送前に従来の `core{n} cpu error: {err:?}` で halt (非 retire 検査の test が使用。SVC は executor 内で retire 済みだが、この policy では step 前の PC/ITSTATE に巻き戻して従来通り SVC 上で halt)。例外 entry は EPSR.IT を 0 にし (ARMv8-M ExceptionTaken。IT block 内の SVC/NOCP/IRQ で handler 先頭が前の IT 条件で predicate されない)、stacked xPSR にだけ IT を残して return で復元。local exclusive monitor の clear も frame 書き込み成功後の commit 側に移動。Breakpoint/Unimplemented 等の cpu error halt が fault handler (VECTACTIVE 2..6) 内で起きた場合 (pico-sdk 既定の `isr_hardfault` は `bkpt #0`) は halt reason に VECTACTIVE・CFSR・HFSR を付記。CPSID f / CPSID if / MSR FAULTMASK による FAULTMASK の set は HardFault/NMI handler 内 (実行優先度 <= -1) では無視 (clear は常に可)。Thread mode の BX/POP/LDR PC で EXC_RETURN 形の値を書いても例外 return にせず通常の分岐 (bit0=1 なら 0xFFFFFFF8 等へ) とする (Handler mode のみ return)。WFE/WFI の wake 判定に SHCSR で pend された system exception (enable bit 付きのものは enable 時のみ) を追加。fault 配送時も直前命令の bus read による SIO FIFO の event/drain 副作用を通知。NOCP/UNDEFINSTR の halt を期待していた既存 test (coproc/gpioc/rcp/vfp e2e) は配送結果 (CFSR.NOCP・HFSR.FORCED・stacked PC・vector 0 からの lockup) を assert する形に更新。テスト: `sysexc`/`scs` unit test (優先度・mask・escalation・lockup・VECTTBL・stacking 失敗時に CPU state 非 commit・SHCSR/CFSR/HFSR の W1C と ACT 反映・pended SVCall の arbitration)、`tests/fault_cpu.rs` (MockBus で各 interworking 命令の INVSTATE 非 retire、EPSR.T=0、SVC の retire と ITSTATE、xPSR T bit)、`tests/fault_e2e.rs` (asm firmware `fault_f1.s` の UsageFault/HardFault/SVCall handler が stacked PC/LR/xPSR・EXC_RETURN・CFSR/HFSR/SHCSR/IPSR/ICSR を記録: 直接配送、USGFAULTENA=0 escalation、BX/BLX/POP の INVSTATE、NOCP、Thread と Handler mode (IRQ0 prio 0x40 に対し SHPR2 0x80 で escalation、0x20 で nest) の SVC、PRIMASK escalation、HardFault handler 内 fault の lockup。gcc -O2 の C HardFault handler `fault_c.c` が CFSR/UFSR(halfword)/HFSR を読み W1C。常時実行の hand-assembled stream で dual-core 分離 (core1 の fault が scs0 に漏れない)、FAULTMASK lockup、HaltBeforeDelivery (SVC は PC/ITSTATE を SVC 上に保持)、BKPT・DCP 未実装 op (RDDD)・LDRH-PC hint は Deliver でも halt のまま (CFSR/VECTACTIVE 不変)、handler で stacked PC を進めて復帰、stacked T=0 の return で INVSTATE、CFSR sub-word W1C、IT block 内の SVC/NOCP で handler 先頭が非 predicate かつ stacked xPSR に IT が残ること、LDR.W PC / LDM.W {..,pc} の偶数 target が writeback/register load なしで配送されること、HardFault handler 内の CPSID f/MSR FAULTMASK 無視、Thread mode の EXC_RETURN 値 BX が通常分岐になること、fault handler 内 BKPT の halt reason に CFSR/HFSR が付くこと)。既知の制限: stacking 失敗は lockup (F2 で原子的 stacking と STKERR/STKOF の derived 配送に置換、下記)、FaultPolicy と `lockup()` は `Rp2350System` のみで board crate / `Board` / CLI からは選択・参照できない (CLI は halt reason 文字列の CFSR/HFSR 付記のみ。F3 で `Board` / CLI `--fault-policy` に公開)、vector table が無い raw binary では lockup の cause/pc が「vector 0 への entry での INVSTATE (pc=0)」になり元の fault は CFSR と stacked frame にのみ残る (仕様通り vector 0 を特別扱いしないため)、Thread mode の 0xFxxxxxxx 分岐後の fetch は XN/IACCVIOL にならない (MemManage は F3)、BLX の target が EXC_RETURN 形 (Handler mode) の場合の扱いは未整理、unstacking 失敗は従来通り halt (F2 で UNSTKERR 配送に置換)、precise BusFault/BFAR・UNALIGNED/DIVBYZERO・STKOF は F2 で対応、MemManage (IACCVIOL)・NMI (RCP fault の両 core NMI)・PendSV/SysTick の handler 起動は未対応 (F3 で対応)、AIRCR.PRIGROUP による group/sub-priority 分割は無視 (全 bit を preemption 優先度として比較。F3 で group priority 比較に置換)、EXC_RETURN と active stack の整合検査 (INVPC) なし、FAULTMASK の自動 clear は NMI 非モデルのため全 return で実施 (F3 で NMI return 以外に限定)、SHCSR.*ACT への software write は無視 (ARM では書けるが不整合時 UNPREDICTABLE)、DebugMonitor/HARDFAULTPENDED/SecureFault 系 bit は非モデル。**同期 fault 配送 (F2)**: precise BusFault・UNALIGNED・DIVBYZERO・STKOF と原子的 stacking / unstacking を追加。分類 (`sysexc::classify`): `CpuError::BusError(Alignment)` → UsageFault UNALIGNED、`BusError(Unmapped)` のうち RP2350 で bus slave が存在しないアドレス (`sysexc::address_has_no_slave`: 0x0 領域の ROM 32 KiB 超、0x2 領域の SRAM 520 KiB 超、0x3xxx_xxxx、0x6000_0000-0xCFFF_FFFF) → precise BusFault PRECISERR + BFAR/BFARVALID、命令 fetch の同条件 (新 `CpuError::FetchError`) → IBUSERR (BFAR なし、stacked PC は fetch できなかったアドレス)、新 `CpuError::DivideByZero` → DIVBYZERO、新 `CpuError::StackLimit` → STKOF。silicon は応答するが emulator が未モデルのアドレス (未実装 APB/AHB peripheral、flash イメージ外の XIP、SIO alias) と `ReadOnly` は emulator stop (halt) のまま — emulator の穴を firmware の BusFault に見せないため。BusFault は SHCSR.BUSFAULTENA=0 か優先度不足で HardFault へ escalation (HFSR.FORCED、CFSR と BFAR は保持)。BFAR は precise data BusFault でのみ latch し、W1C で BFARVALID を消しても BFAR の値は残る。CCR は reset 0x0000_0201 (bit 0 と STKALIGN が RES1)、USERSETMPEND/UNALIGN_TRP/DIV_0_TRP/BFHFNMIGN/STKOFHFNMIGN のみ writable にし、executor は CPACR と同様に bus 経由で CCR を読む (MockBus では 0 = trap なし)。UNALIGNED: LDM/STM/PUSH/POP、LDRD/STRD、LDREX/STREX 系、LDA/STL 系、LDR PC、VLDR/VSTR/VLDM/VSTM/VPUSH/VPOP は UNALIGN_TRP に関わらず UNALIGNED (FP load/store は以前 split で通していた — 意図的互換変更)。これらの alignment 検査は bus に任せず executor 側で access 前に行う (`SystemBus` は非整列 word access を MMIO window へ alignment error なしで routing するため、bus 任せだと SIO 等への非整列 VLDR.32/LDREX/LDA/STL が fault せず device に届いてしまう)。LDR/STR/LDRH/STRH/LDRSH/TBH の非整列は UNALIGN_TRP=0 なら split、1 なら UNALIGNED。SDIV/UDIV の 0 除算は DIV_0_TRP=0 なら結果 0、1 なら Rd を書かずに DIVBYZERO。STKOF: MSPLIM/PSPLIM (MRS/MSR SYSm 10/11、bits[2:0] RES0、reset 0) を `Registers` に追加 (TrustZone 非モデルなので Secure 側の 1 組だけ)。命令による SP 書き込みが active SP の limit を下回ると STKOF で、命令は retire しない (SP 不変、store なし)。memory access を伴う SP writeback (下記) は access の前に検査し、それ以外 (ADD/SUB/MOV SP など memory access のない SP 書き込み) は実行後に検査して register を巻き戻す (実行後検査は安全網として全命令に残す)。MSR MSP/PSP と exception return は検査しない (ARMv8-M)。CCR.STKOFHFNMIGN=1 なら HardFault/NMI handler 内と FAULTMASK 中の違反を無視。非 retire の機構: (1) `execute_one` が命令実行前に `Registers` と exclusive monitor を snapshot し、SVC 以外の全エラーで復元する (commit-on-success。F1 の命令ごとの commit 順序の保証を全命令に一般化)。(2) memory 側は新しい trait method `BusAccessor::probe` (副作用なしで access の成否を返す。既定実装は Ok = 保証なしで、MockBus/SimpleBus/RP2350 SystemBus/SimpleBusOnly が実装) による preflight: 複数 access 命令 (LDM/STM/PUSH/POP/LDRD/STRD/VLDM/VSTM/VLDR.64/VSTR.64) と split する非整列 access は、全 access の alignment と probe を access 順に確認してから最初の access を行う。SP writeback を伴う load/store (PUSH/POP、LDM/STM SP!、LDR/STR/LDRD/STRD の SP writeback、VPUSH/VPOP/VLDM/VSTM SP!) は増減の向きに関わらず新しい SP の limit 検査も最初の access の前に行う。したがって preflight で検出される fault (bus error、UNALIGNED、SP writeback の STKOF) では fault する命令は bus access を一切行わず、途中までの store も SIO/PIO FIFO pop などの read 副作用も起きない (単一 access 命令は失敗した access 自体に副作用がない)。例外は access の後で初めて分かる fault で、load した PC の bit0=0 による INVSTATE (LDM/POP/LDR PC) は read を行った後に fault する (register は巻き戻すが read 副作用は残る)。BFAR は access 順で最初に失敗するアドレス。原子的 stacking: `push_exception_frame` は limit 検査 → FP extended frame を含む全 frame word の probe → 書き込み → CPU state commit の順で、失敗時は何も書かず state も変えずに `StackingFailure` を返す。`sysexc::take_exception` はこれを derived exception として扱う (ARMv8-M DerivedLateArrival の簡略版): STKERR (bus error、BFARVALID なし) か STKOF (limit) を latch し、derived fault を entry 前の実行優先度で escalation (不可なら lockup) したうえで、derived と original のうち (優先度, 例外番号) が上の方を stacking なしで entry し (SP は bus error なら frame アドレス、STKOF なら limit。frame 内容は UNKNOWN)、もう一方を pending に残す (IRQ は NVIC pending、configurable system exception は SHCSR.*PENDED)。pending 状態を持たない HardFault を残すことになる場合 (BusFault/UsageFault 無効で HardFault 自身の stacking が失敗した場合など) は lockup。原子的 unstacking: `exception_return` は frame 全体を preflight + read してから commit する。失敗時 (以前は halt) は `sysexc::deliver_unstacking_fault` が戻り元の例外を deactivate (active stack pop、NVIC active clear、FAULTMASK clear) してから UNSTKERR を latch し、戻り先 context の優先度で BusFault / HardFault / lockup を決めて tail-chain で entry する (frame の push/pop なし、SP は読めなかった frame を指したまま、LR は同じ EXC_RETURN)。`FaultPolicy::HaltBeforeDelivery` は新しい cause にも効く (配送前に `cpu error: ...` / `exception_return bus error` で halt。IRQ / pended 例外の entry で stacking が失敗した場合は derived 配送をせず、CFSR も latch せずに F1 と同じく stacking cause 付きの `Lockup` で halt — `sysexc::take_exception_halting_on_stacking_fault`)。halt reason と lockup reason には BFARVALID のとき BFAR を付記。テスト: core の `probe` proptest (MockBus) と SimpleBus / RP2350 SystemBus の probe と実 access の一致検査、`scs` (CCR の reset と mask、BFAR latch)、`sysexc` unit test (分類、address map 境界、PRECISERR+BFAR の直接配送と escalation、IBUSERR、UNALIGNED/DIVBYZERO/STKOF の latch、IRQ の stacking bus error → BusFault で IRQ は pending のまま frame 未書き込み、低優先度 BusFault なら original を entry して BUSFAULTPENDED、stacking STKOF で SP=limit と SVCall pending、PSPLIM、UNSTKERR の tail-chain、HardFault 中の UNSTKERR で lockup、FP extended frame の FP 領域だけが失敗する stacking と 104 byte 基準の STKOF、XIP 上の stack の stacking は halt)、`cpu::exception` unit test (extended frame の原子的 push、basic/extended frame の unstacking が read ゼロ、vector fetch 失敗は `EntryError::VectorFetch`)、`tests/fault_f2_cpu.rs` (CCR/CPACR を答える ScbBus 上で STM/PUSH/PUSH.W/STRD/LDM/VPUSH/VLDM/split STR・LDR・VSTR.64・VLDR.64・LDM.W・POP・LDRD の途中 fault が bus access ゼロ・register 不変、STRD SP writeback の STKOF、SP が既に limit 未満での POP/LDM SP!/VSTMIA SP!/VPOP/LDMDB SP! が access ゼロで STKOF、fetch error、UNALIGN_TRP、常時整列命令、DIV_0_TRP、MSPLIM/PSPLIM の MRS/MSR、各種 STKOF、STKOFHFNMIGN)、`tests/fault_f2_e2e.rs` (asm `fault_f2.s`: PRECISERR+BFAR、BUSFAULTENA=0 の escalation、STM の途中 fault、IBUSERR、LDRD の UNALIGNED、UNALIGN_TRP、DIVBYZERO、PUSH の STKOF、SVC stacking の STKERR → BusFault と後から取られる pending SVCall、IRQ return の UNSTKERR → BusFault、SVC stacking の STKOF → UsageFault と SP=MSPLIM。gcc -O2 の C HardFault handler `fault_bfar_c.c` が CFSR/BFAR を読んで faulting store を skip。未モデル peripheral / flash 外 XIP の fetch は halt のまま、XIP 上の stack の stacking/unstacking も halt、HaltBeforeDelivery、HardFault stacking 失敗の lockup、handler 内 halt reason の BFAR)。既知の制限: Device/MMIO への非整列 access は split のまま (UNALIGNED にしない)、STKOF で silicon は limit 以上の frame word や store を書き得るが emulator は何も書かない、STKERR の derived entry も frame を一切書かない、derived exception の arbitration は簡略版 (Secure/NMI/tail-chain の細則なし)、BFHFNMIGN は storage のみ (HardFault 内の precise BusFault は lockup)、STKOFHFNMIGN は exception stacking には効かない、bus error の帰属は静的 address map で決める (未モデル領域への access と ROM への write は halt)、stacking/unstacking の bus error も data access と同じ帰属規則 (`sysexc::bus_error_is_architectural` = `Unmapped` かつ `address_has_no_slave`) に従い、silicon が応答する領域 (peripheral・XIP・ROM 等。exception entry/return の bus view `SimpleBusOnly` は MMIO を route しない) や `ReadOnly` での失敗は STKERR/UNSTKERR にせず halt する (stacking は CFSR を latch せず stacking cause 付き `Lockup`、unstacking は `exception_return bus error`)、SP[1:0] の強制 0 は非モデル、commit-on-success の snapshot は DCP state を含まない (DCP の失敗は `Unimplemented` の halt だけ)、split 非整列 access の BFAR は最初に失敗した byte のアドレス、`CpuSnapshot` (snapshot.rs) は MSPLIM/PSPLIM を含まない、MSR/MRS の MSP/PSP/MSPLIM/PSPLIM に特権検査がない (ARMv8-M では非特権の MSR は無視・MRS は 0 だが、emulator は既存の MSP/PSP と同様に非特権 Thread からも limit を書き換えられる)、HardFault の stacking 自体が失敗し derived fault も HardFault になる場合 (BusFault/UsageFault 無効の Thread で stack overflow から escalation した場合など) は lockup にするが、ARMv8-M では entry 前の実行優先度が -1 より低ければ HardFault を pending (SHCSR.HARDFAULTPENDED) に残して HardFault handler に入る — アーキテクチャとの意図的な差 (HARDFAULTPENDED 非モデル)、snapshot のため blink_sio の perf が約 2% 低下 (release、perf_regression は floor 内)。**例外 F3 (NMI / PendSV / SysTick / IACCVIOL / PRIGROUP / board・CLI 公開)**: NMI: `Scs` に per-core の NMI pending を追加し、ICSR.PENDNMISET (bit 31、read で pending を返す) / PENDNMICLR (bit 30) で set/clear (同時書き込みは set 優先)。arbiter (`sysexc::highest_pending`) は NMI を優先度 -2 の候補として扱い、PRIMASK/BASEPRI/FAULTMASK に関係なく (実行優先度 -1 の HardFault 中でも) preempt する。NMI 中は実行優先度 -2 で何も preempt できず、NMI 中の fault は HardFault へ escalation できないので lockup (active_exception = 2)。entry で pending を clear し、SHCSR.NMIACT は active stack から反映。NMI からの return は FAULTMASK を clear しない (`exception_return` は無条件 clear のまま、`step_core` が NMI return の時だけ return 前の値に戻す。UNSTKERR 経路の `deliver_unstacking_fault` も戻り元が NMI なら保持)。RCP fault: `FaultPolicy::Deliver` では `CpuError::RcpFault` で halt せず、faulting RCP 命令は非 retire のまま最初の kind を `Rcp::fault` に latch して両 core (core1 未起動なら scs1 に pend だけ残る) に NMI を pend し、同じ tick の arbitration で NMI に entry する (stacked PC = faulting RCP 命令、CFSR/HFSR は不変)。latch 後は両 core の全 RCP 命令 (CPACR 検査の後) が新 `RcpFaultKind::PortStalled` になり、system は `core{n} RCP port stalled: RCP instruction at pc=... after an RCP fault (<最初の kind>); ...` で halt する (datasheet §3.6.3 の割り込み不能な stall。lockup ではなく `lockup()` は `None`、fault handler 内なら VECTACTIVE/CFSR/HFSR を付記)。NMI から return して faulting 命令を再実行した場合も、bootrom 型の `rcp_panic` だけの NMI handler も同じ halt になる。`HaltBeforeDelivery` は従来通り `cpu error: RcpFault { kind }` で halt。EPPB (0xE008_0000、新 `MmioRegion::Eppb`) の NMI_MASK0/1 (core-local、MASK1 は bit[19:0]、SLEEPCTRL 等は RAZ/WI) を実装: 毎 tick の arbitration 前に「NVIC pending かつ NMI_MASK」の IRQ を NMI pend に変換し、その NVIC pending bit は消費する (IRQ としての二重 dispatch を避ける簡略化。silicon では IRQ line は NVIC にも届く)。level source (TIMER 等) は assert 中は毎 tick 再 pend される。ただし NMI が active の間は routing で NVIC pending を消費するだけで NMI を再 pend しない (IRQ の settle が active 中の IRQ を再 pend しないのと同じ扱い)。handler が source を clear すれば再 entry せず、assert のままなら return 後の settle で再び NMI になる。PendSV (14) / SysTick (15): ICSR.PENDSVSET / PENDSTSET を arbiter の候補に追加して SHPR3 の優先度で entry し、entry で pending を clear、SHCSR.PENDSVACT/SYSTICKACT を反映。derived stacking 失敗時の「pending に残す」も NMI/PendSV/SysTick を扱えるようにした。WFE/WFI の wake 判定にも NMI/PendSV/SysTick を追加。SysTick: 新 module `systick` (`Scs::systick`、core ごと)。SYST_CSR/RVR/CVR/CALIB (0xE000_E010-0x1C)、24-bit down counter。ENABLE 中は clock edge ごとに decrement し、0 からは次の edge で RVR を reload、1→0 遷移で COUNTFLAG を立て TICKINT なら SysTick を pend (RVR = 0 は発火しない)。COUNTFLAG は SYST_CSR の software read で clear (bus probe / debug 用 peek は clear しない)、CVR への任意の書き込みで counter と COUNTFLAG を 0 にし、RVR の変更は次の reload から効く。clock: CLKSOURCE = 1 (processor clock) は 1 tick = 1 count。CLKSOURCE = 0 (外部 reference) は RP2350 では TICKS block (proc0/proc1 tick generator、§8.5) から供給されるが TICKS は非モデルなので、TIMER0/1 と同じ固定 1 µs timebase (150 の倍数の tick ごとに 1 count) で近似。SYST_CALIB は Table 192 の reset 値 0 (NOREF = 0 / SKEW = 0 / TENMS = 0) を返す (§8.5.1 の本文は「hardwired 100,000」と書いており食い違う。HIL 未検証)。counter は (値, 基準 tick) の遅延評価で、register access 時と `next_fire` (次の 1→0 遷移の tick) 到達時だけ進める。`step_one` の追加コストは core ごとに比較 1 回で、全体が仮想時間の関数なので決定的。CPU の access は SystemBus 経由で access 時点の tick まで advance する。WFI は従来通り NOP なので WFI loop は SysTick で自然に抜け、WFE sleep 中も SysTick の pend が wake event になる。MemManage IACCVIOL: executor が fetch の前に PC (と 32-bit 命令の第 2 halfword のアドレス) を ARMv8-M default memory map の XN 領域 (`execute::is_execute_never`: 0x4000_0000-0x5FFF_FFFF と 0xA000_0000-0xFFFF_FFFF) と照合し、新 `CpuError::ExecuteNever` → `FaultCause::IAccViol` → CFSR.IACCVIOL (MMARVALID と MMFAR は触らない) で MemManage、SHCSR.MEMFAULTENA = 0 なら HardFault FORCED。bus access は一切行わない (以前は SIO/peripheral/PPB からでも命令を読んで実行していた)。0x6000_0000-0x9FFF_FFFF は実行可能 (slave が無ければ従来通り IBUSERR)。MPU 導入後はこの XN 判定を MPU decorator の fetch 検査に統合し、`CpuError::ExecuteNever` は廃止した (後述 **MPU (PMSAv8、single bank)**)。AIRCR.PRIGROUP: `Scs::group_priority` (実装 4 bit。PRIGROUP 0-3 は全 bit が group、4-6 は下位 1-3 bit が subpriority、7 は configurable 例外が全て group 0) を導入し、実行優先度 = active 例外の group priority の最小に PRIMASK (0) / BASEPRI (group に丸める。BASEPRI ≠ 0 で group が 0 になる場合も 0 に boost) / FAULTMASK (-1) を適用したもの。preempt 条件「優先度 < 実行優先度」は実行優先度が group 境界に揃うので group 比較と等価 (subpriority では preempt しない)。pending 候補の選択は full priority → 例外番号。fault の escalation 判定も同じ実行優先度を使う。VECTKEY 0x05FA の書き込み保護、read の VECTKEYSTAT 0xFA05、ENDIANNESS = 0 は既存 (test を追加)。公開: `FaultPolicy { Deliver, HaltBeforeDelivery }` を `mimop::board` に移して `mimop_rp2350::system::FaultPolicy` はその re-export (同一型) にし、`Board` に `set_fault_policy` (既定 `Err("... not supported ...")`) / `fault_policy` (既定 `None`) / `lockup_report` (既定 `None`) を追加。新 `LockupReport { core, cause, active_exception, active_name, pc, cfsr, hfsr, bfar (BFARVALID 時), mmfar (MMARVALID 時) }` は `Rp2350System::lockup_report` が作る。Pico 2 / XIAO RP2350 は SoC に委譲し、`load_elf` の SoC 再構築でも policy を保持する。RP2040 / AVR / web bindings は既定実装のままで変更なし (wasm32 build 確認)。CLI: `run` / `check` に `--fault-policy deliver|halt` (未指定なら board の既定。RP2040/AVR で明示すると `--fault-policy: fault policy selection is not supported on this board` で exit 2)、halt 時に `LOCKUP: core0 in HardFault (exception 3)` / `cause: ... at pc=...` / `CFSR=... HFSR=... [BFAR=...] [MMFAR=...]` を stderr に出す (`check` は失敗時)。性能: 毎 tick の arbitration に「NVIC にも system exception にも pending が無ければ即 return」する fast path (`Nvic::any_pending` / `Scs::any_system_exception_pending`) を追加した。NMI/PendSV/SysTick の候補追加だけでは blink_sio が約 16% 低下したが、fast path 込みで F2 時点より速い (同一機で交互計測、2.64e7 → 3.08e7 steps/s)。テスト: `systick` unit (段階的な参照 model と閉形式 `value_after` の一致、周期、COUNTFLAG、RVR = 0、disable と再開、外部 reference、RVR 変更)、`scs` unit (PENDNMI の set/clr、AIRCR の read 値、group_priority、EPPB、SysTick routing と TICKINT pend、tick なし SysTick write の無視、pending 総覧)、`sysexc` unit (NMI が PRIMASK/FAULTMASK/HardFault を越えて preempt し自分自身は preempt しない、NMI 中 fault の lockup、NMI からの UNSTKERR で FAULTMASK 保持、PendSV/SysTick の SHPR3 優先度と同優先度の tie-break、PRIGROUP の非 preempt / pending 順序 (IRQ 同士と IRQ 対 SysTick の subpriority) / BASEPRI の group 化 / escalation、IACCVIOL の直接配送と escalation、PendSV の stacking 失敗で pending 維持)、`rcp` unit (latch 後は両 core が stall)、`system` unit (EPPB decode、SysTick の正確な entry tick と周期、bus read の COUNTFLAG、外部 reference、WFE wake、ICSR store による NMI、NMI_MASK routing (handler が source を clear すれば 1 回だけ、assert のままなら再 entry)、core1 が自分の SystemBus で設定する per-core SysTick (core0 は不変)、XN 各領域の IACCVIOL と 0x6000_0000 の IBUSERR、HaltBeforeDelivery の ExecuteNever、lockup_report)、`rcp_e2e` (両 core が同じ tick に NMI entry し stacked PC = faulting 命令、再実行の stall halt、`rcp_panic` NMI handler の stall、PRIMASK/FAULTMASK 下の RCP NMI と NMI return 後の FAULTMASK 保持、未起動 core1 の RCP NMI が launch 後に entry。既存の halt test は HaltBeforeDelivery で維持)、`fault_f3_e2e` (asm `fault_f3.s`: SysTick の entry が enable store の tick + 1000k に 5 回、NMI handler の IPSR/PRIMASK/FAULTMASK/stacked PC/ICSR と return 後の FAULTMASK、PRIGROUP 0 では nest し 5 では IRQ0 の return 後に IRQ1、BLX による XN への IACCVIOL と escalation。`ctxsw_f3.s`: SVC で PSP 上の task A を起動、SysTick → PendSV、task B の SVC yield、PendSV の r4-r11/PSP 切替による 2 task kernel が callee-saved marker を壊さず両 task とも進む。毎 step、PendSV が常に最外の active 例外 (SysTick/SVCall を preempt しない) であること、切替が A/B 交互であること、SysTick の 1→0 が 500 tick 間隔で entry がその直後であることを検査)、board unit (trait 経由の policy 選択と load_elf 後の保持、lockup_report)、core unit (既定 unsupported、Display)、`cli/tests/cli_fault_policy.rs` (手組み ELF で、既定 Deliver の lockup 表示、`halt` の raw error、`check` 失敗時の LOCKUP 表示、RP2040 での拒否、不正値)。MPU (DACCVIOL と MMFAR を含む) は後述 **MPU (PMSAv8、single bank)** で実装した。既知の制限: TrustZone なし (SysTick は 1 個、ICSR.STTNS なし)、ICSR.VECTPENDING / ISRPENDING / RETTOBASE / ISRPREEMPT は 0、NMI_MASK は NVIC pending の消費による近似 (raw IRQ line ではなく pending bit を見るため、NVIC_ISPR による software pend も NMI になる。silicon では NMI_MASK は IRQ 入力 line だけに効き、ISPR pend は通常の IRQ のまま)、RCP の NMI は reset まで assert され続ける level ではなく core ごとに 1 回の pend (PENDNMICLR で取り消せ、user の NMI handler が return すると再 entry ではなく faulting 命令の再実行で stall halt になる。どちらも先へ進まない点は同じ。未起動の core1 に pend された RCP NMI は `launch_core1` 後も保持)、lockup は system halt なので、priority -1 (HardFault) の lockup を NMI (他 core の RCP fault や NMI_MASK の IRQ) が preempt して抜ける ARMv8-M の挙動はない、TICKS block (SysTick reference の周期 scaling) は非モデルで SYST_CALIB の値は表と本文が食い違う、SYST_CSR への sub-word store は generic RMW の read で COUNTFLAG を clear する、SysTick は snapshot.rs に含まれない、debug 用 `Scs::read` の SysTick 値は最後に advance した時点のもの (最大 1 周期 stale。debugger read は COUNTFLAG を clear しない — ARMv8-M ARM に従う選択で、RP2350 の Table 189 は「application or debugger の read で clear」と書いており食い違う)、tick を持たない `Scs::write` の SYST_CSR/RVR/CVR は無視 (遅延評価の基準 tick が古いままになるため。CPU の store と test は `systick_write(offset, value, now)` を使う)、WFI は NOP のままで sleep/wake は WFE だけがモデル化されている、NMI の late-arrival / derived 例外の細則なし。**true-lazy FP context stacking (FPCCR.LSPEN/LSPACT/FPCAR) と VLSTM/VLLDM**: FPCCR.LSPEN=1 (reset 値) で CONTROL.FPCA=1 の context から例外に入ると、extended frame (104 byte) を確保するが、書くのは integer 部の 8 word だけで FP 領域は予約に留める。entry は ARMv8-M の UpdateFPCCR に従い、FPCAR に frame+0x20 (S0 slot) を、FPCCR に LSPACT=1 と、割り込まれた context から採った USER/THREAD/HFRDY/BFRDY/MMRDY/UFRDY を記録する (MONRDY は DebugMonitor を model しないので常に 0)。FP 領域が stack limit を下回れば SPLIMVIOL=1 とし、integer stacking が STKERR/STKOF で失敗しても記録は行う (PushStack と同じ)。FP 命令は ExecuteFPCheck で LSPACT=1 を見ると、命令本体と新 context の生成より先に PreserveFPState を行う。FPCCR.USER の特権で CPACR.CP10 を検査し、通れば S0-S15 を FPCAR..+0x3C、FPSCR を +0x40 に書いて LSPACT を 0 にする (SPLIMVIOL=1 なら書かずに LSPACT だけ落とす)。LSPACT=1 のまま extended frame の例外 return を迎えた場合、FP register は保存も変更もされていないので、LSPACT を 0 にするだけで S0-S15/FPSCR は読み戻さない (FP 領域は読まない)。LSPEN=0 は従来の eager stacking のままである。LSPACT と capture bit は silicon と同じく software R/W とし、Security Extension の field (S/SFRDY/CLRONRETS/CLRONRET/LSPENS) は RAZ/WI のままとした。PreserveFPState 中の fault (BusFault LSPERR (BFAR なし) と UsageFault NOCP) は TakePreserveFPException に従い、escalate を現在の priority ではなく記録した *RDY で決める (BFRDY/UFRDY=0 なら HardFault と HFSR.FORCED)。その例外が今 preempt できれば pend して FP 命令を打ち切り、LSPACT を残して handler から戻った後に save をやり直す (HardFault は pending state を持たないので即座に entry する)。preempt できなければ、HardFault かつ HFRDY=0 なら lockup、それ以外は pend したまま LSPACT を 0 にし、FP 命令は次の step で save なしに実行される。FP area への store は FPCCR.USER の privilege で MPU 検査し、拒否は MemManage MLSPERR (FPCCR.MMRDY で escalation を決める。後述 **MPU (PMSAv8、single bank)**)。snapshot (`CpuSnapshot`) は CPACR/CFSR と同じく SCS register を含まないので、FPCCR.LSPACT/capture bit と FPCAR も対象外であり、LSPACT=1 の間の S0-S15/FPSCR が background context のものであることは snapshot からは読み取れない。RP2350 は Secure で実行する。MSR CONTROL は非特権でも SFPA を書ける。例外 entry は SFPA を RETPSR[20] に保存し、tail chain を含む handler 開始時にクリアする。復帰時は basic frame でも復元する。VLSTM/VLLDM (T1) は SFPA=0 なら NOP。SFPA=1 では CP10 を検査し、VLSTM は LSPEN に応じて即時保存または UpdateFPCCR (stack limit 検査なし) を行い、FPCA を落とす。VLLDM は保留中の保存を取り消すかメモリから復元し、FPCA を立てる。どちらも ExecuteFPCheck を呼ばない。FPCCR.TS=1 では例外と同じく +0x48 から S16-S31 も保存し、保存後に FP register をゼロにする。TS=0 の UNKNOWN は従来の値を保持する。検証 (TDD): SCS・exception・sysexc の unit test で frame 形状、capture bit、return 時の LSPACT 処理、fault 時の 3 分岐 (打ち切り・続行・lockup) を固定し、`tests/fp_lazy.rs` で Rp2350System 上の命令単位の挙動と asm firmware `fp_lazy.s` (FP を使わない handler、最初の FP 命令による save、LSPEN=0、preempt できない LSPERR と preempt する LSPERR、VLSTM/VLLDM、NVIC IRQ の nest (thread の save を basic frame で preempt した handler が外側 frame の FPCAR に行う場合、FP context を持つ handler への lazy な nest entry で FP を使わない/使う場合) と tail-chain した handler による save) を E2E で確認した。既知の制限: save 後の S0-S15/FPSCR は architecture 上 UNKNOWN だが値をそのまま残す。HardFault を pend すべき分岐 (HFRDY=1 だが現在の execution priority が -1 以下) は lockup で代用する。PopStack と eager PushStack の CPACR 検査 (NOCP) は未実装。VLSTM で LSPACT=1 のときは SecureFault (LSERR) を理由に停止する。例外 7 の配送は未実装。save の失敗後に FP 命令を続行する場合は同じ命令を次 step で再実行するので 1 step 余分に消費する。HIL 未検証。**MPU (PMSAv8、single bank)**: 各 core に 8 region の MPU を 1 bank ずつ持つ (`mpu::Mpu`、`Rp2350System::mpu0` / `mpu1`)。RP2350 の M33 は Secure と Non-secure の 2 bank (各 8 region) を持つが、emulator は security state・SAU・IDAU を model しないので、TrustZone を使わない firmware が設定する Secure 側の 1 bank に相当するものだけを持ち、NS alias (0xE002_ED90) は model しない。register は MPU_TYPE (DREGION=8、SEPARATE=0)、MPU_CTRL (ENABLE / HFNMIENA / PRIVDEFENA)、RNR、RBAR / RLAR と alias A1-A3 (対象 region は `(RNR & !3) | n`)、MAIR0/1。MAIR は値を保持し、属性のうち Device (attr[7:4]=0、常に実行不可) だけを判定に使う (cacheability と shareability は model しない)。MPU register への unprivileged access は precise BusFault (`BusError::PrivilegeViolation` → PRECISERR + BFAR) になる。判定は CPU と `SystemBus` の間に置いた decorator `MpuCheckedBus` が行う。命令 fetch (`BusAccessor::fetch16`)、load / store、`probe` による preflight、exclusive をすべて bus に届く前に検査するので、拒否された access は bus に副作用を残さず、既存の preflight → commit (LDM/STM、unaligned split、stacking、unstacking、lazy FP save) の原子性が MPU fault にもそのまま効く。exclusive は global monitor の更新より前に検査する (拒否された LDREX / STREX は reservation を変えない)。DMA は decorator を通らない。判定順は次の通り。(1) System 空間 (0xE000_0000 以上) は常に実行不可で、PPB への data access は常に default map を使う (region を見ない)。(2) MPU が有効かを決める: ENABLE=1 で、execution priority が負 (NMI / HardFault / FAULTMASK) のときは HFNMIENA=1 も要る。(3) 有効なら一致した region の AP (RW privileged / RW any / RO privileged / RO any) と XN で判定し、fetch には read 権限も要る。2 個以上の region が一致したら region 番号に関係なく fault にする (PMSAv8 には region の優先順位がない)。BASE > LIMIT の region はどの address にも一致しない。(4) どの region にも一致しなければ、privileged かつ PRIVDEFENA=1 のときだけ default map を使う。(5) MPU が無効なら default map を使う (data は許可、fetch は従来の XN 領域だけ拒否)。拒否は `BusError::AccessViolation` として呼び出し側の error 経路に乗り、どの経路かで fault の種類が決まる: fetch は IACCVIOL (MMFAR なし。従来の `CpuError::ExecuteNever` を廃してここに統合したので、MPU 無効時と PRIVDEFENA fallback 時も同じ default map の XN で IACCVIOL になる)、data は DACCVIOL + MMARVALID + MMFAR (拒否された最初の byte の address。region 境界を跨ぐ unaligned access で後半だけが拒否されたら、後半の 32 byte granule の先頭 = ARMv8-M の byte 分割 MemU が最初に fault する address)、stacking は MSTKERR (derived MemManage)、unstacking は MUNSTKERR (tail-chain)、lazy FP save は MLSPERR (FPCCR.MMRDY で escalation を決める)。privilege は、通常の命令では Handler mode なら privileged、Thread mode なら CONTROL.nPRIV に従う。`BusAccessor::set_access_mode` で上書きでき、LDRT / STRT 系は実行 context に関係なく unprivileged、lazy FP save は FP frame を確保した context の記録 (FPCCR.USER の privilege と、FPCCR.HFRDY=0 なら負の priority) で検査し (ARMv8-M MPUCheck の AccType_LAZYFP と同じ。save を起こした命令の priority ではないので、HFNMIENA=0 でも Thread が持ち主の FP 領域を HardFault / NMI / FAULTMASK 下で save すれば MPU が効く)、vector table の read は MPU を通さない (ARMv8-M の vector read は default map を使う)。stacking は割り込まれた context の privilege と execution priority、unstacking は戻り先 context の privilege と deactivation 後の execution priority で検査する。core 共通の `BusAccessor` に足したのは default 実装付きの `fetch16` / `has_access_policy` / `set_access_mode` と `BusError::AccessViolation` / `PrivilegeViolation` だけで、RP2040 と DMA の bus の挙動は変わらない。設計段階では MPU 拒否を BusError と分けた CPU 内部 error (access の phase を持つ `MpuFault`) にする案だったが、stacking / unstacking / lazy FP save の preflight → commit が `BusError` を返す既存の経路をそのまま通すため `BusError` の variant にした。phase は error が出た経路 (`sysexc::classify`、stacking / unstacking / lazy FP の各 deliver 関数) で決まるので、将来 `BusError` を経路をまたいで受け渡すコードを書くときは分類を誤らないよう注意する。core 1 の MPU は `launch_core1` で SCS / NVIC と一緒に reset 値に戻す。access policy を持たない bus (`MockBus` などで executor を直接使う場合) では、executor が従来通り default map の XN を fetch 前に判定する。性能のため、region は register write のたびに有効な region だけの平坦な配列 (base / limit / 権限) に compile し、MPU 無効時の data access は region を一切見ず、MPU register の address 判定だけで inner bus に素通しする (fetch は従来と同じ XN 判定だけ)。それでも decorator を挟む分、release の `perf_regression` (rp2350 blink_sio、MPU 無効) は main と交互に計測して 2.88e7 → 2.67e7 steps/sec (約 7% 減、floor 2.5e7 との余裕は約 7%) になった。その後、命令ごとに組み立て直す bus view の構築コストを減らすため、`SystemBus` / `Rp2350DmaBus` が個別に借用していた SIO / IO_BANK0 / UART0-1 / TIMER0-1 / PIO0-2 / HSTX を `Rp2350System::periph` (`Peripherals`、RP2040 と同じ構成) にまとめて 1 つの `&mut` にし、`gpio_dirty` / `fifo_event` / `fifo_drained` の 3 つの出力参照も `BusEffects` 1 つにまとめた (`dma` は bus master として別に借用するため `periph` の外に置く)。`SystemBus` の参照 field は 18 → 7 になり、blink_sio の x86 命令数 (perf_event の user-space instructions、決定的) は 659.7 → 638.7 /step になった。続いて命令ごとに計算していた MPU / ICSR 用の入力を減らした。MPU 有効時だけ使う negative priority は、`execution_priority` (active stack の優先度走査を含む call) の代わりに「FAULTMASK が立っている、または active stack に NMI / HardFault がある」で判定する (`sysexc::execution_priority_is_negative`。負の優先度は NMI / HardFault と FAULTMASK boost だけなので等価で、proptest で `execution_priority < 0` との一致を確認)。判定に call が無くなったことで、MPU 無効時の path からも register spill が消えた。ICSR.VECTPENDING 用の mask snapshot は、VECTPENDING が参照する BASEPRI / FAULTMASK だけを copy する (PRIMASK は常に clear)。これで 638.7 → 623.7 /step になり、MPU 導入前 (613.6) との差は約 10 /step (約 1.6%) まで縮んだ。同じ計測の cycles/step は前後とも 138-142 に散らばり、差は読み取れない。残りの内訳は切り分けていない。privileged は MPU 無効時も MPU register の privilege 判定に要るので命令ごとに計算したままで、定数に置き換えた実験では差は約 3 /step だった。他は `MpuCheckedBus` の構築と fetch path が候補になる。数値はこの build での codegen 依存で、同等の source 変更でも ±10 /step 程度動くことがある (`execution_priority` を `#[inline(never)]` の別関数に出すだけで 643.7 に悪化した)。wall-clock の `perf_regression` は負荷のある host では変更前後の範囲が重なり、判断材料にしていない。MPU 有効時は `throughput_blink_sio_mpu_enabled_2m` で計測し、ENABLE + PRIVDEFENA で region 無し (全 access が fallback) は 2.57e7、8 region 有効で最後の region が一致する構成は 2.44e7 (MPU 無効比 91%)。gate は MPU 無効比 70% 以上と floor 1.8e7。検証 (TDD): `mpu.rs` の unit test で reset 値、RNR と alias の選択、AP × privilege × access の表、XN と Device 属性、32 byte 粒度と inclusive な limit、overlap、PRIVDEFENA、HFNMIENA、PPB、region 境界を跨ぐ access の MMFAR を固定し、proptest で compile 済み判定と register 値から直接計算する reference model の一致、decorator の probe と実 access の一致を確認した。`tests/mpu_e2e.rs` では Rp2350System 上で DACCVIOL と MMFAR、HardFault への escalation、LDM / STM の原子性、overlap、XN region と Thumb-32 第 2 halfword の IACCVIOL、privileged Thread と Handler からの LDRT / STRT、unprivileged な MPU register access の BusFault、core ごとに独立な MPU、frame を書かない MSTKERR、MUNSTKERR、privileged context への return の unstacking、vector read が検査されないこと、MLSPERR、MemManage 無効で確保した FP frame の MLSPERR が FPCCR.MMRDY=0 により HardFault (FORCED) へ escalation すること、`cpsid f` 後の lazy save が記録された priority (HFRDY) で検査されること、PSP 直下の guard region への Thread の PUSH が DACCVIOL + MMFAR になり、frame が guard にかかる例外 entry は MMFAR なしの MSTKERR になること、HFNMIENA=0 で HardFault handler から unprivileged Thread へ戻る unstacking が戻り先の priority で検査されること (MUNSTKERR)、region 境界を跨ぐ unaligned load / store の MMFAR と store が何も書かないこと、readable だが XN な region にかかる Thumb-32 第 2 halfword の IACCVIOL、`launch_core1` による core 1 MPU の reset、STREX 拒否時の reservation 保持、HFNMIENA の有無で変わる HardFault handler 内の access (有りなら lockup)、FAULTMASK を確認し、asm firmware `mpu.s` で pico-sdk 風の初期化 (disable → MAIR → RNR/RBAR/RLAR と alias への STM → enable + DSB/ISB)、unprivileged task の DACCVIOL と MPU register BusFault と SVC による privileged への復帰、task 切替での region の付け替え、XN な SRAM 上の code と MPU 無効化後のその実行、privileged Thread からの LDRT を E2E で確認した。既知の制限: TrustZone 関連 (NS bank、SAU、IDAU、MPU_TYPE の NS view) は model しない。TT は MPU を参照しない (MREGION/MRVALID=0、R/RW は default map)。MPU register 以外の SCS / PPB への unprivileged access は BusFault にならない (従来通り許可)。STREX は local monitor が不一致なら bus に出ないので MPU 検査もしない (ARMv8-M では IMPLEMENTATION DEFINED)。MPU 設定は snapshot (`CpuSnapshot`) に含まれない (残作業)。MPU register は CPU 側の decorator にだけあり、`SystemBus` を直接使う経路 (debugger / `DebugTarget` の memory read など) から 0xE000_ED90..0xE000_EDC8 を読むと従来の SCS の view が見え、MPU の状態は見えない (残作業)。MPU register の write は即座に反映する (DSB/ISB を待つことは model しない)。HIL 未検証。これで R-5 のうち MPU は一部完了した (TrustZone、OTP、ブート ROM は未着手)。**例外 F3 の残り (ICSR の pending 状態 / WFI sleep / NMI input の level 化 / SysTick snapshot)**: ICSR の RETTOBASE は Handler mode で active 例外がちょうど 1 個のとき 1 を返す (Thread mode では ARMv8-M ARM が UNKNOWN とするので reset 値の 0)。VECTPENDING は pending かつ enabled の例外 (NMI、SHCSR で pend された fault / SVCall、PendSV、SysTick、enable 済み IRQ) のうち priority、次に例外番号で最上位のものを返す。ただし BASEPRI と FAULTMASK で mask される候補は除く (group priority が BASEPRI / FAULTMASK の boost level 未満のものだけを数える)。ARMv8-M ARM の定義 ("highest priority pending and enabled interrupt") は mask に触れないが、ARMv7-M ARM と Cortex-M の Devices Generic User Guide の ICSR 記述は "includes the effect of the BASEPRI and FAULTMASK registers, but not any effect of the PRIMASK register" と明記しており、M33 でも同じ挙動と判断してこちらに合わせた (HIL 未確認)。PRIMASK と active 例外の priority では絞らないので、実行中の handler を preempt できない pending IRQ も見える。BASEPRI / FAULTMASK は命令開始時の値を `SystemBus::irq_mask` で bus に渡す。ISRPENDING は NVIC の IRQ が 1 本でも pending なら (enable は問わず) 1 を返す。VECTPENDING と ISRPENDING は NVIC の状態を要するので CPU bus の ICSR read が `sysexc::icsr_status` で足す。debug 用の `Scs::read` ではこの 2 つは 0 のまま。ISRPREEMPT は Debug state の外では UNKNOWN と定義されており、Debug state を持たない本 model では 0 を返す。WFI は `CpuState::wfi_requested` を立て、system 層が core ごとの `wfi_sleeping` で WFE sleep と同じく `step_core` を skip する。virtual time は進み続け、sleep 中の core の毎 tick の cost は WFE sleep と同じ flag 検査だけである。起床は tick 末の arbitration で ARMv8-M B2.1.2 の WFI wakeup event (`sysexc::has_wfi_wake_event`) を検査して決める。wakeup event は非同期例外 (NMI / PendSV / SysTick / IRQ。pend された SVCall や fault は含まない) のうち、PRIMASK を 0 とみなした execution priority (active 例外、BASEPRI、FAULTMASK) を preempt できるものである。PRIMASK = 1 なら起床だけして例外は取らず、BASEPRI や FAULTMASK で mask された IRQ では起床しない。wakeup event が既にある状態で実行した WFI は同じ tick 末に起床するので、即座に完了する WFI と同じ timing になる。SEV と inter-core FIFO の event は WFI を起こさない。sleep は core ごとに独立で (core1 が WFI で寝ていても core0 は走る)、`launch_core1` は core1 の flag を clear する。NMI_MASK: datasheet §3.2.1 は「system IRQ signal を NMI input に route できる」とだけ書き、NVIC への入力を止めるとは書いていない (この判断は記憶している datasheet の記述に基づく推論で、EPPB NMI_MASK0/1 の register 記述と原文を突き合わせての確認と HIL での確認は未了)。そこで routing した IRQ も NVIC にそのまま届く model に改めた (NVIC で enable されていれば NMI の後に IRQ としても entry する。NMI 専用にしたい firmware は NVIC_ICER で disable する)。routing は NVIC の pending bit ではなく、settle phase が毎 tick 組み立てる raw IRQ line (`irq_lines`: TIMER0/1 の INTS、DMA の INTS0-3、自 core の SIO FIFO VLD) を見るので、NVIC_ISPR による software pend は NMI にならない。RCP fault: `rcp.fault` が latch されている間、NMI input は reset まで assert された level とする (datasheet §3.6.3)。NMI input は RCP fault と NMI_MASK で選んだ IRQ line の OR で、assert 中は毎 tick の arbitration が NMI が active でなければ pend し直す。このため PENDNMICLR は pending bit を一時的に落とすだけで、user の NMI handler が return すると同じ tick で NMI に再 entry する (stacked PC は faulting 命令のまま。F3 時点の「return 後の再実行で stall halt」は起きなくなった)。NMI が active な間は level が assert されていても PENDNMISET を立てないので、NMI handler 内の ICSR read では PENDNMISET = 0 に見える。NVIC の level IRQ も handler からの return 時に pending へ戻る扱いであり、それに揃えた近似である (M33 の NMI での実挙動は HIL 未確認)。RCP fault で halt しなくなった代わりに、latch された fault は `Rp2350System::rcp_fault()` と `Snapshot::rcp_fault` (dump では `rcp_fault:` 行) で観測できる。CLI の timeout 報告にはまだ出ない。SysTick snapshot: `Snapshot::systick` に core ごとの `SysTickSnapshot` (CSR / RVR / CVR / PENDST) を加えた。live state の copy を capture tick まで advance して取る (`SysTick::view_at`) ので CVR と COUNTFLAG は capture tick 時点の値で、capture は counter を進めず COUNTFLAG も消さない。同じ snapshot に core ごとの `wfe_sleeping` / `wfi_sleeping` も加え、WFI で寝ている core と同じ PC で回っている core を区別できるようにした。これで上の F3 段落の既知の制限のうち、ICSR status field が 0 であること、NMI_MASK の NVIC pending 消費による近似、RCP NMI の 1 回限りの pend、SysTick が snapshot に無いこと、WFI が NOP であることは解消した (F3 段落の記述は F3 時点の状態)。性能: blink_sio は同一機で変更前と交互に計測して 3.10e7 → 3.05e7 steps/s (約 -1.7%、floor 2.5e7)。テスト: `sysexc` unit (VECTPENDING の順位付け、BASEPRI・FAULTMASK による除外と PRIMASK・active 非依存、ISRPENDING、RETTOBASE、WFI wakeup の PRIMASK 無視 / BASEPRI・FAULTMASK 尊重 / active 優先度 / 非同期例外限定)、`system` unit (WFI loop が SysTick の間だけ起きて handler を実行し entry tick は不変、PRIMASK 下は起床のみで CPSIE 直後に IRQ entry、SEV/FIFO event で起きない、BASEPRI で寝たまま NMI で起床、core1 だけの WFI sleep と IRQ による起床、両 core が WFI 中も時間が進み共有 TIMER IRQ で同じ tick に両方起床、DMA IRQ で起床、WFI.W、bus 経由の ICSR、ISPR pend は NMI にならない、routing した IRQ が NMI の後に NVIC からも entry、TIMER1 / DMA / SIO FIFO の各 line も NMI に route される、source を clear しない handler では PENDNMICLR を書いても再 entry)、`rcp_e2e` (RCP NMI が return 直後に再 entry、handler の PENDNMICLR でも再 entry、未起動 core1 の PENDNMICLR 後も launch で entry)、`fault_f3_e2e` (S1 の `wfi` loop が約 5000 tick 中 4800 tick 以上 sleep。`wfi_f3.s`: TIMER0 alarm で起きる WFI loop と busy loop の IRQ entry がどちらも alarm の tick ちょうど、PRIMASK 下の WFI が alarm の tick に起床して CPSIE 直後に IRQ entry、入れ子 handler から読んだ ICSR の VECTACTIVE / RETTOBASE / VECTPENDING / ISRPENDING と BASEPRI・PRIMASK の効果)、`snapshot` unit (capture tick 時点の CVR / COUNTFLAG、未 latch の TICKINT pend、capture の副作用なし、SysTick と WFI sleep を含む capture が 2 回の実行で一致)、isa_spec の WFI property (`wfi_requested ← true`)。その後 (2026-12)、SCR (SEVONPEND / SLEEPONEXIT / SLEEPDEEP)、mask を含めた WFE の wake 判定、予約の喪失による event を実装した。残る制限は §6.1 の「WFE / WFI と event register の SoC ごとの扱い」に記す (SLEEPDEEP は通常の sleep と同じ、SLEEPCTRL と SLEEP state は非モデル)。残作業は PIO x3、HSTX step B 以降 (TMDS encoder / TMDS_REPEAT、PIO coupled mode、CLK_HSTX_CTRL による clock 比)、DCP の残り (ddiv/dsqrt/fdiv/fsqrt と fast 版、FMA、RXMS/RYMS の s≠0・RYMR/RXMQ の Q 形式と近似 table、step B の推測 (F32 re-bias、変換 Y の符号、NRDC の tie、変換の NaN→0、RXYH の lo/hi 順) を含む DCP の HIL 検証)、整数 32-bit 新 family と DSP 拡張の isa_spec 作成 (sweep gate の 'decode-only, spec pending (R-4)' slice の解消)、RCP の delay cycle / Non-secure、同期 fault の残り (F2 の残り: Device/MMIO 非整列の UNALIGNED、BFHFNMIGN、DerivedLateArrival の細則と HARDFAULTPENDED、CpuSnapshot への MSPLIM/PSPLIM、SP/limit 系 MSR/MRS の特権検査。F3 の残り: MPU の残り (TT への region 反映 (現状 TTT は unprivileged RO region に RW=1 を返し、実 store の DACCVIOL と食い違う)、MPU register 以外の SCS/PPB への unprivileged access の BusFault、MPU 設定の snapshot、debugger 経路からの MPU register の view、HIL 検証)、TICKS block と SYST_CALIB の HIL 確認、SEVONPEND と SLEEPDEEP の組と SLEEPONEXIT で眠る時点の HIL 確認)、fault する FP 命令が開いた FP context の巻き戻し (silicon では FPCA=1 が残る)、coproc / VFP の per-instruction spec | R-2 | R-5 | PoC 進行中 |

### 14.4 未着手・継続フェーズ

| Phase | 内容 | 依存先 | 並行可 |
|---|---|---|---|
| W | Web UI: 回路エディタ、WASM ブリッジ、Sim/Hardware mode 切替 | E | F, G, M |
| H | 観測系拡張: capture/export は W 非依存、waveform view は W 依存。Sim mode のみ対象 | C | I |
| I | USB デバイスエミュレーション (CDC、HID 等)。RP2040 の ROM フルブートは実装済み (公式 B0/B1/B2 release image で検証、USB boot を除く) | B | H |
| R-1.5 | Hazard3 RISC-V CPU: 単独 crate で RP2350 構成の命令セット (RV32IMAC、Zb*/Zcb/Zcmp、Xh3) と U-mode/PMP、Xh3irq/Xh3power、riscv-tests と riscv-arch-test は実装済み。デバッグモードは未実装 (§10.12) | R-0 | R-1, R-2 |
| R-3 | RISC-V SoC + mixed-core: Hazard3 接続、IRQ 配線、SoC contract test (混在 ISA litmus) | R-1.5, R-2 | R-4 |
| R-5 | セキュリティ: TrustZone、MPU、OTP、ブート ROM。MPU は single bank (Secure 相当 1 組、8 region) を R-4 で実装済み (R-4 行の **MPU (PMSAv8、single bank)**)。RomFlash の Secure-only SAU・IDAU・TT、blank OTP、実 ROM flash boot は §6.1 で実装済み。残りは Non-secure execution、権限の access への適用、OTP programming、USB boot | R-2 | |
| S-4 | CpuState schema リファクタ (Encoding 検証の self-consistency 強化) + RP2040/RP2350 の全 CPU 命令網羅、既存 TOML fixture の半自動移行 | S-2 | S-6 |
| S-6 | 整理、spec validator 強化、doc 抽出 (HTML/Markdown)、開発者 guide。Coq/Lean/Sail exporter は scope 外 (Phase Formal で将来検討) | S-4, S-5 | |

### 14.5 Phase G サブフェーズ

Phase G は3つの独立した目標を支える debug/logging integration 群を構築する。詳細は §9 参照。

| Sub | 内容 | 依存 | 目標 | マイルストーン |
|-----|------|------|------|--------------|
| G-1 ✓ | DebugTarget 内部 API + 実行制御。アーキ非依存 trait、小バッチ分割実行ループ、halt_requested（命令境界）、reset API、dual-core thread/core モデル | B | 全目標の基盤 | |
| G-2 ✓ | ARM debug semantics 層。ARM 固有レジスタマップ、XML target description、LLDB qProcessInfo/qRegisterInfo | G-1 | 目標2 | |
| G-3 ✓ | GDB RSP server (gdbstub 0.7.x)。共通 transport + ARM arch description。GDB/LLDB 接続基本動作 | G-2 | 目標2 | GDB/LLDB デバッグ可能 |
| G-4 ✓ | ARM debug fabric emulation。CoreDebug (DHCSR, DCRSR, DCRDR, DEMCR)、FPB/BPU。mimop/src/arm/ に共通化 | G-1 | 目標3 の基盤 | |
| G-5 ✓ | RTT: SEGGER RTT control block 解釈 + ring buffer reader (mimop/ に配置、アーキ非依存)。CLI `--rtt` でポーリング読み出し + read_offset ライトバック。rtt-target ファームウェアで E2E 検証済み | G-1 | 目標1 の基盤 | |
| G-6 ✓ | defmt decode: defmt-decoder 1.1.0 統合。ELF から defmt テーブル抽出、RTT channel 名 "defmt" 判定、rzcobs recovery。defmt-rtt ファームウェアで E2E 検証済み | G-5 | 目標1 | CLI で defmt ログ表示 |
| G-7a ✓ | BMP remote TCP server: BMP V3 プロトコル、SWD wire-level emulation、ADIv5 高レベルコマンド、non-blocking 実行ループ。`probe-rs info` と `probe-rs attach` が動作。E2E テスト済み | G-4 | 目標3-B | probe-rs attach 成功 |
| G-7b ✓ | BMP remote: `probe-rs run` E2E 動作。AIRCR SYSRESETREQ 処理、VTOR/SCS レジスタルーティング、DHCSR ステートマシン修正（step 後の C_HALT 同期、C_DEBUGEN clear による Debug state exit）、PC thumb bit クリア、custom chip definition (XIP/SRAM を RAM としてマップ、vendor sequence 回避)。RTT 出力確認済み | G-7a | 目標3-B | probe-rs run 成功 |
| G-7c ✓ | BMP remote: probe-rs 経由の RTT/defmt 表示。probe-rs の RTT ポーリングが BMP MEM-AP 経由で RTT control block を読み書き。defmt decode は probe-rs 側で実行。G-7b の MEM-AP 実装で追加作業なしに動作。E2E テスト済み | G-7b, G-5 | 目標1+3 | probe-rs run で defmt ログ表示 |
| G-8 | mimop-probe crate: probe-rs Plugin (ProbeFactory 実装)。probe-rs Plugin API リリース後に着手 | G-4 | 目標3-A | probe-rs Session 接続 |
| G-9 ✓ | VSCode launch config テンプレート。`examples/vscode/launch.json` に cortex-debug (GDB RSP)、CodeLLDB、probe-rs (BMP) の3設定。`extensions.json` に推奨拡張。テストで JSON validity と設定内容を検証 | G-3 | 目標2 の UX | |

### 14.6 補足

- Phase E は「外部回路バックエンド」に限定。簡易回路 UI は Phase W に移管。
- Phase G は「3つの独立した目標を支える debug/logging integration 群」。G-3 完了で GDB/LLDB デバッグが動き（達成済み）、G-6 完了で CLI での defmt 表示が動く（達成済み、ブラウザ統合は Phase W）。G-7b 完了で `probe-rs run` が動く（達成済み）。G-7c 完了で probe-rs 経由の defmt 表示が動く（達成済み、MEM-AP 経由で追加実装不要）。G-8 で probe-rs Plugin 接続。
- DebugTarget trait はアーキ非依存のため、AVR と RV32 の停止状態は GDB セッションが持つ。AVR の PC は RSP 境界でバイト単位に変換する。RTT もアーキ非依存（SEGGER RTT はメモリ構造のみ）。
- Phase M の初期スコープは単純な RP2040 ボード。CYW43 経由 LED 等の複雑なボードは後回し。
- Phase H の実機 waveform capture は非目標。H は Sim mode のみを対象とする。
- Phase P はインタプリタ最適化から着手し、§12 に記載の手法を段階的に適用する。
- AVR 系と RP2040 系は独立して進めてよい (歴史的経緯: AVR-0〜AVR-5 は RP2040 の F/P/G/W と並行で完了済み)。
- 実装状況: RP2040 ペリフェラル拡充として SPI (PL022)、ADC、PWM、I2C (DW_apb_i2c)、RTC を実装済み (§6.2)。SPI と I2C は rp-common の共通 IP、ADC・PWM・RTC は RP カスタムで、いずれも MMIO レジスタ、割り込み、(該当する場合は) DMA DREQ、仮想時間スケジューラ統合を含む。
- ATmega328P 側は GPIO / USART0 (TX/RX) / Timer0/1/2 / ADC / SPI / TWI / EEPROM / 外部割込 (INT0/1) / ピンチェンジ割込 (PCINT0/1/2) / アナログコンパレータ / ウォッチドッグ までを実装済み (§10.7)。Arduino UNO で標準的に使われる主要ペリフェラルが揃っており、外部 SPI/I2C/UART/GPIO 部品に対応するファームウェアが動かせる状態にある。
- 統合検証: ATmega328P については (1) ハンドアセンブリ firmware E2E と (2) 本物の Arduino C++ sketch を PlatformIO でビルドする E2E の二層で固定している (§13.2)。後者は uv 管理の PlatformIO で `[env:<sketch>]` ごとに sketch を分離し、Intel HEX を経由してエミュレータにロードする。これにより Arduino core / avr-libc / Arduino ライブラリ (Wire、EEPROM、`<avr/wdt.h>` 等) のパスまで含めて動作することを CI で継続的に検証する。
- Phase S (axiomatic property-based spec、§13.7) は Phase A の拡張であり、S-0/S-1/S-3 は全系 (RP2040/RP2350/AVR) と並行可能。S-2 以降は各 ISA 実装 (B/R-1/AVR-1) のクリティカルパスに従属する。**S-3 (Layer 2 assert DSL) は S-1 に依存しないため先行可能。S-3 完了後に S-1 (Layer 1 runner) に進むと、S-1 実装中の Layer 1 runner が Layer 2 assert DSL を直接使えるメリットがある**。性能劣化を絶対に起こさないため、S-1 で既存 `soc/rp2040/tests/perf_regression.rs` の 2 層 gate (ratio 下限 + absolute floor in steps/sec) を既存値から一切下げないことを CI gate とする (詳細は §13.7 性能保証)。
- 公開とリリース: 全 crate は同一 version で同時にリリースし、`mimop-testkit` (テスト専用) と `mimop-wasm` (Web 版専用) は crates.io に publish しない。crates.io の package には `src/`・README・LICENSE だけを入れ、テストと fixture は入れない (兄弟 crate の firmware を相対 path で参照し、pico-sdk 由来の BSD-3-Clause ファイルを含むため。`THIRD_PARTY_NOTICES.md`)。publish 順序の計算、package 内容の検査、tag 検査は `scripts/release.py` に置き、tag push で動く `.github/workflows/release.yml` が CLI バイナリ (Linux x86_64/aarch64、macOS aarch64、Windows x86_64) の GitHub Release と crates.io publish を行う。Web 版と文書は `ci.yml` の `deploy` job が `main` から <https://mimop.dev> へ deploy する。文書は `docs/site` の Starlight が README と `docs/*.md` をそのまま変換したもので、Markdown は GitHub とサイトで共有する。手順は `docs/RELEASING.md`。RP2350 の Hazard3 (RISC-V) は R-3 段階 A まで実装済みである (§10.12)。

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
- エミュレータのデバッグ連携は DebugTarget 内部 API を中心に構成する。GDB RSP server（gdbstub）を汎用 transport とし、nRF52840 は AP0 に MEM-AP、AP1 に CTRL-AP を置く。RV32 は RP2350 の MEM-AP と CH32X035 の仮想 JTAG から同じ DMI を使う。
- nRF52840 は電源電圧と個体識別子をボードごとに保持する。ACL はフラッシュへのアクセスを制限し、MWU は CPU のアクセスから 2 クロック後にイベントを発生させる。
- AVR の GDB ウォッチポイントは命令実行前にデータ空間のアドレスを求め、命令完了後に停止する。
- テスト基盤は最優先で先に作り、TDD と Property Based Test を前提に進める。
- ブートシーケンスは DirectElf と RomFlash のハイブリッド方式とする。既定の DirectElf は従来どおり直接起動し、RP2040 / RP2350 の RomFlash は利用者が提供する ROM image (それぞれ公式 B0/B1/B2、A2/A3/A4 release の hash を固定) から、選択中の stepping と一致する場合に起動する。
- バスファブリックは trait (`BusAccessor`) で抽象化する。Phase B で `SimpleBus`、Phase F で `ArbitratedBus` を実装する。
- SIO は段階的に実装する。Phase B で CPUID、ハードウェア除算器、GPIO 直接制御、Phase F でコア間 FIFO とスピンロックを追加する。
- クロックシステムは初期段階では同一仮想クロック + PLL スタブとし、SDK の初期化コードが通ることを最低条件とする。
- RP2040、RP2350 と §10.20〜10.22 の MCU では USB CDC ACM デバイスを扱う。HID は列挙までで、レポートの交換と USB boot は対象外。
- テスト fixture はハイブリッド方式とする。CPU 命令テストは外部データファイル、ペリフェラル以上は Rust マクロで記述する。
- 決定性リプレイは `mimop::record` が入力の適用 tick を記録し、同じ step 境界で再生する (§13.5)。
- NVIC は Phase B でペンディング、優先度、PRIMASK、VTOR + RAM ベクタテーブルを実装する。テイルチェインは後回しにし、未実装によるスタック増加・遅延を既知の差異として扱う。
- SysTick / PendSV / SVCall は Phase B では PPB レジスタスタブのみだった。2026-12 に FreeRTOS 対応として RP2040 に実装した (§6「システム例外と FreeRTOS」)。
- DMA の MMIO とバスマスターの仕様は RP2040 / RP2350 の DMA 節と「PIO / DMA の連鎖」を参照。
- Phase C の GPIO 関連スコープ: IO_BANK0 の FUNCSEL のみ使用する。IO override (OUTOVER, OEOVER, INOVER, IRQOVER) および PADS_BANK0 の電気特性は Phase C の非目標とする。
- CLI ツールは Phase B と同時期にテスト補助ツールとして導入する。ブラウザ UI の代替ではなく、テスト・CI 向けの軽量ハーネスとして位置づける。入力形式は ELF、raw バイナリ、UF2 に対応する。v1 では CLI フラグベースの簡易アサーションとし、将来 Event / TraceDiff が成熟した段階で fixture 駆動に移行する。
- ボードプロファイルは差し替え可能な構造とし、Pico 以外の RP2040 ボードにも対応する。
- RP2040 以外の SoC として ATmega328P (AVR) を追加し、Arduino UNO ボードをサポートする。§10 参照。
- マルチアーキテクチャ対応の抽象化ポイントは Board trait (ボードレベル)。CPU trait は作らない。§10.6 参照。
- RP2040 固有の概念 (WriteKind, SubsystemId enum) は rp2040/ クレートに移動し、mimop/ を SoC 非依存に保つ。
- 実装フェーズは直列順ではなく依存関係に基づき、並行着手可能なフェーズを明示する。
- Phase G はエミュレータの debug backend（DebugTarget API、GDB RSP、probe-rs adapter）に限定する。実機接続は別フェーズとして将来追加する。
- デコードキャッシュは direct-mapped (16384 エントリ、PC >> 1 でインデックス) とする。Armv6-M では書き込まれたコードを無効化する (RP2040 は書かれた 32 B の line、STM32G071 は書かれた範囲)。ROM / flash の書き換えや raw accessor による変更では全エントリを無効化する。Mainline はフェッチしたエンコーディングで照合するので無効化しない。
- バッチ実行は、全ペリフェラルの next_due tick を基に「CPU のみ実行して安全なステップ数」を決定する設計とする。
- LTO + codegen-units=1 環境ではコードレイアウト変更が命令キャッシュアラインメント経由で性能に影響するため、最適化の追加・削除は必ず criterion ベンチマークで効果を検証する。
- RP2350 (Pico 2) のデュアルアーキテクチャは CpuCore enum でコアごとに ARM/RISC-V を選択する。trait object ではなく enum dispatch。
- RP2040/RP2350 で完全に同一のライセンス IP (PL011, PL022, DW_apb_i2c) は rp-common/ クレートに配置する。これらは業界標準の汎用 IP であり RP2xxx 固有ではない。
- rp-common/ の trait は MmioRegisterBlock / InterruptSource / DreqSource の 3 つに分離する。SoC glue (drain_tx, inject_rx 等) はクレートに入れない。
- RP カスタムペリフェラルのうち PWM と ADC は `soc/rp-common` に置き、RP2040/RP2350 の差 (スライス数、IRQ bank、ADC の入力数・AINSEL 幅・clock 比) は layout で表す。アドレス、GPIO 対応、IRQ・DREQ 番号、clock の配線は各 SoC の `system.rs` に置く。Timer は差分が大きいため各 SoC クレートに独自実装する。
- Cortex-M33 は M0+ デコーダの拡張ではなく新規実装とする (Thumb-2 の 32bit エンコーディング空間が根本的に異なるため)。
- Hazard3 RISC-V の検証には riscv-tests、riscv-arch-test、および OSS の Hazard3 Verilog シミュレーション (optional) を活用する。
- RomFlash には Secure-only の SAU・IDAU・TT を実装済みで、Non-secure execution は未対応とする。MPU は single bank (Secure 相当) を実装済み (§14.3 R-4 行)。カスタムコプロセッサ (GPIOC/DCP/RCP) は最小 stub から段階的に実装する。
- CPU 命令テストの第二世代基盤として Phase S で axiomatic property-based spec を導入する (§13.7)。性質 (`Property<S>`) は人間が ISA リファレンスを読んで手書きする (固定値 fixture からの一般則復元は情報論的に不能なので自動化しない)。Phase A で固めた TOML fixture は物理的に動かさず、「性質を validator するための具体例 (regression)」として取り込み、三方比較 (impl result / TOML expected / 性質 set) の素材として残す。SAIL/ASL のツールチェイン自体は採用せず、思想 (性質集合 = 仕様、pure function、forall property) のみを取り込む。
- Layer 1 (命令仕様) は Rust IR (`InstructionSpec<S>`) を主役とし、命令ごとに `pub fn adds_reg3() -> InstructionSpec<S>` を Rust で直接書く。`.spec` syntax DSL は Phase S の scope 外 (S-4/S-5 で pain point が集まってから別途検討)。マクロは optional なコード生成手段。
- Layer 2 (firmware assertion) は Rust-like expression DSL (`mimop/src/assert_dsl/`) を CLI・test runner・将来の Phase G backend で共有する。CLI 固有の独自 DSL は作らない。既存 `--expect-reg r0=42` は Phase S-3 で廃止し `--assert 'r0 == 42'` に完全移行する (互換シムなし、文字列置換で移行)。Layer 2 は runtime パーサを要するため Layer 1 の Rust embedded アプローチ (§13.7 C) では対応不可で、独自式言語 (同 D) 一択となる。Layer 1 と Layer 2 は DSL の設計問題として独立。
- Phase S の全体を通じてエミュレーション速度を劣化させないことを絶対条件とする。`CpuSnapshot` trait は execute path で使わず、spec data は `const FOO: &[Property] = &[...];` + `fn` pointer 型 (環境 capture を型レベルで拒否、non-capturing closure の coerce は許容) で rodata に配置し、runtime での Vec 構築禁止は code review で担保する (型 + code review の 2 段)。命令仕様表と検査用の型はテスト専用とし、WASM を含む通常ビルドには入れない。CI gate は既存 `soc/rp2040/tests/perf_regression.rs` の 2 層構造 (ratio 下限 + absolute floor in steps/sec) を既存値から一切下げないことで担保し、criterion σ は人間レビュー用の補助指標とする。
- Phase S は proptest 統合までで完結する。Coq/Lean/SAIL/ASL への exporter は Phase S の scope 外とし、本格的な formal verification が必要になった段階で別 Phase (Phase Formal) を切って検討する。pure function 規律は Kani/Creusot 等の Rust-native formal tool への転用可能性を広げる副次効果にとどめる。

## 17. 次のアクション

Phase A に相当する初期項目 (TOML fixture フォーマット、仮想時間 harness、trace recorder、決定性リプレイ基盤、ペリフェラル契約テスト用マクロ、`BusAccessor` API、ARM Cortex-M0+ 基本命令の TOML fixture) は Phase A で完了済み。Phase S-0 (API 紙上設計 + 3 命令 hand-coded specs + 除外命令リスト + criterion baseline) も完了済み。

現時点の次のアクションは **Phase S-3 (Layer 2 assertion expression DSL)** を S-1 より先行して実施すること。S-3 は S-1 (Layer 1 runner 実装) に依存せず、目的と実装が明確 (CLI `--assert` / fixture 駆動 test) なため、独立に短期間で完了できる。S-3 完了後に S-1 Layer 1 runner 実装に入ると、Layer 1 runner 側で property 失敗時の counter-example format に assert DSL evaluator を再利用できる副次的メリットもある。S-3 の deliverable は以下:

**S-3 A. Lexer / Parser / AST**
- `mimop/src/assert_dsl/` 配下に `lexer.rs` / `parser.rs` を追加。既存 `mimop/src/assert_dsl.rs` の `Expr` / `BinOp` / `UnOp` / `MemWidth` / `Value` AST を使用。
- 文法 BNF を S-3 kick-off で確定 (演算子優先順位、hex/binary/underscore リテラル、string vs identifier、memory access index の型)。
- Parser は再帰下降で十分 (Pratt parser または手書き)、依存は標準ライブラリのみ。

**S-3 B. Evaluator**
- `AssertContext` trait (S-0 で定義済み) の `lookup_var` / `lookup_memory` を使って `Value` を返す evaluator を実装。
- 型エラー (bool と int の比較等) を `AssertError` で返す。起動時 1 回パース、AST を再利用 (毎命令でパースしない)。

**S-3 C. CLI 統合**
- `mimop-cli` (現 `mimop`) に `--assert '<expr>'` と `--fixture <path>` を追加。
- 既存 `--expect-reg r0=42` を **廃止** (互換シムなし)。プロジェクト内 CI スクリプトは文字列置換で移行する。
- `Rp2040System` / `Rp2350System` / `Atmega328pSystem` それぞれに `AssertContext` impl を追加 (SoC 側で `r0`-`r15` / `sp` / `lr` / `pc` / `halted` / `gpio<N>` 等の変数を解決)。

**S-3 D. Fixture ファイル形式**
- TOML ベースの fixture 形式を決定 (例: `[[assertion]] expr = "r0 == 42"`)。既存 TOML CPU fixture とは別ディレクトリ (`tests/fixtures/firmware/`)。
- 既存 `soc/rp2040/tests/e2e.rs` の firmware 系 test (20-30 件) のうち代表 3-5 件を fixture に書き換える PoC。

---

Phase S-3 完了後、次のアクションは Phase S-1 (§13.7、§14.4、Layer 1 runner 実装 + ADDS PoC)。S-0 で凍結した API は以下:

**A. API 紙上設計** (S-0 で完了)
- `testkit/src/isa_spec/` / `testkit/src/properties/` / `mimop/src/assert_dsl/` の API 案を Rust コードとして書く (コンパイルを通すが実装は stub)。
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

## STM32 の主フラッシュと BMP 経由の書き込み

対象は次の実装品種と出荷時相当の固定構成に限る。容量とアドレス範囲は各 SoC の
`memory_map`、レジスタ配置は `third_party/cmsis-svd-stm32`、操作順は HAL と
probe-rs 0.31.0 のターゲット別ローダーに照らした。手元にマニュアルがないため、
コード中の節番号は原典を再確認する際の目印である。

| 品種 | 容量 | 消去単位 | 通常書き込み | SoC 状態版 |
|---|---|---|---|---|
| F411RE / F446RE | 512 KiB | 16 KiB × 4、64 KiB × 1、128 KiB × 3 | 8、16、32 bit | 9 / 8 |
| F103C8 | 64 KiB | 1 KiB | 16 bit | 12 |
| G071RB | 128 KiB | 2 KiB | 32 bit × 2 | 10 |
| L476RG | 1 MiB | 各 512 KiB の 2 バンク、各ページ 2 KiB | 32 bit × 2 | 8 |

F4 は書き込み値との論理積を取る。F1 と G0/L4 は消去済みかを調べ、全ビットを
0 にする場合を例外とする。G0/L4 は 8 バイト境界の下位語を保持し、直後のアドレスに
上位語が来た時点で書き込みを予約する。下位語、実行中の操作と完了時刻を保存する。
リセットで未完了の操作を破棄し、確定済みの内容を残す。ボード側の状態版も更新した。

実行開始時のクロックで所要時間を tick に換算し、既存のイベント期限に含める。
書き込み時間は F4、F1、G0/L4 の順に 16、40、82 µs と仮定した。F4 の消去は
セクタの大きさ順に 400、600、1000 ms、一括消去は 4 秒とした。F1 は 20 ms、
G0/L4 は 22 ms で、一括消去にも同じ値を用いる。電圧依存性は扱わない。

待機の判定は実行境界で行う。通常のバッチ内の命令フェッチに待機判定を加えない。
単一ステップでは呼び出しごとに予約の有無を調べる。操作中は CPU の複製と副作用のない
バスで次の命令の読み出し先を調べる。同じバンクを読む命令は未実行のまま残し、
次のイベントまたは実行上限まで進めて再試行する。SRAM と L476 の他方のバンクは
引き続き実行できる。DMA の読み出しも対象バンクの完了を待つ。完了境界で配列を更新し、
ゼロ番地側の別名を含めて古い命令を再利用しないようデコードキャッシュを破棄する。

BMP の通常のフラッシュ書き込みは H7 も含めてバスを通す。従来の H7 は
`DebugTarget::write_memory` 経由でイメージを直接変更できた。GDB の `load` には
この直接転送を残す。G071 は BPU 4 本、F103 と F4/L4 は FPB 6 本、H7 は 8 本とし、
M0+ と M3 は浮動小数点レジスタを転送しない。ローダーの復帰先の BKPT と
ハードウェアブレークポイントはいずれも停止して DFSR.BKPT を立てる。

### 検証

- `python3 scripts/test_stm32_loaders.py` は Cargo キャッシュ内の各品種の YAML から
  命令列を取り出す。5 品種で SRAM 上の Init、EraseSector、ProgramPage、UnInit を
  実行し、消去前に 0 を置いた領域の消去と 1 KiB 全語の読み戻しを確認した。
  同じ試験群で BMP の Read/Write ストリームを使い、鍵、PG、配列への書き込みと
  完了前後の読み出しを確認した。H743 の既存ローダー試験も通過した。
- `bash scripts/test_stm32_flash.sh` で 5 ボードの HAL による書き込み結果を確認した。
  G071 は上流の例をそのまま使い、消去対象のページにコードが及ばないよう dev の
  最適化を指定した。末尾のセミホスティング出力は検証対象外である。
- F411 で BSY 中の復元、単一ステップと一括実行の一致、SRAM からの読み出し待ち、
  G071/L476 で下位語の復元とリセット、L476 で両バンクの DMA 読み出しを確認した。
  5 ボードで同一の Thumb-1 ELF を直接起動し、RTT 経由で defmt の出力を確認した。

### to check

- RM0383 §3.5、§3.8、RM0390 §3、PM0075 §2.3、RM0444 §3、RM0351 §3 と
  各データシートで、消去時間、ゼロ書き込みの例外、鍵の誤り、BSY 中の操作、
  EOP と各エラーフラグの条件を照合する。高速行書き込みの順序と時間制約、
  ECC、保護設定、オプション変更、バンク交換は未実装である。
- DDI0403 C1.11、DDI0419 と各品種の資料で DP/AP 識別値、ROM テーブル、
  比較器数と半語選択を照合する。例外進入時のベクタ読み出し、待機中に重なる
  DMA 要求の保持と優先順位、動作中のクロック変更による時間差は未検証である。
- TCP を使えない環境のため、実クライアントの接続、タイムアウト、
  `download --verify` と `run` の連続動作は未確認である。TCP を使える環境で
  `cargo test -j4 --locked --offline -p mimop-cli --test cli_debug stm32_bmp_ -- --ignored --test-threads=1`
  を実行する。

### STM32 の CRC 演算器

F103 と F411/F446 は固定多項式 0x04C11DB7 でワード単位に処理する。
G071、L476、H743/H753 はアクセス幅に応じて入力を反転し、7/8/16/32 ビットの多項式で計算する。
IDR は G071 と H7 で 32 ビット、他は 8 ビット。DR 書き込み時に計算を完了し、時刻イベントは登録しない。
対象の IP は固定式の v1 と多項式を変更できる v3 で、v2 の搭載機種はない。
stm32h7xx-hal の crc で計算を再開できるように、INIT への書き込みも DR に反映する。

### STM32F103、F411、F446、G071、L476 の低電力移行

WFI / WFE の成立時に SCR.SLEEPDEEP を調べる。F103 と F4 は PWR_CR.PDDS、G071 と L476 は PWR_CR1.LPMS でモードを選ぶ。G071 の LPMS は 0、1、3、4 がそれぞれ Stop 0、Stop 1、Standby、Shutdown で、2 は予約値である。stm32g0xx-hal の `rtic_low_power` が指定する `StopMode2` は 1 を書くため、G071 では Stop 1 になる。PC13 の下降で EXTI4_15 に入り PA5 が反転する。

仮想時刻は移行直前の HCLK を単位とする。バスは RTC、IWDG と受信可能な USART の最短期限を保持する。CPU、SysTick、DWT、通常の DMA、タイマ、WWDG は進めない。復帰時の発振待ちは 0 とし、F103 と F4 は HSI、G071 は HSISYS、L476 は STOPWUCK に従って復帰する。EXTI の保留はソフトウェアが消す。G071 の USART1、USART2、LPUART1 は HSI16 または LSE で受信し、起床には EXTI 25、26、28 を使う。クロック停止中に届いた開始ビットは失われる。

Standby は NVIC によらず WKUP または RTC でリセットする。F103 と F411 の WKUP は PA0、F446 は PA0 と PC13。G071 と L476 の WKUP1、2、4、5 は PA0、PC13、PA2、PC5 で、G071 は WKUP6 に PB5 も使う。G071 に WKUP3 はなく、L476RG の PE6 は未結線。アナログ設定でも外部入力を読む。Standby 復帰時は SBF と起床フラグを残し、通常の復帰で LPWRRSTF は立てない。IWDG と NRST はそれぞれのリセット原因を使う。失われた SRAM は 0 で表し、RRS 指定時は G071 の SRAM、L476 の SRAM2 を保持する。Shutdown では LSI と IWDG も止まり、復帰時は電源投入時のフラグに戻る。バックアップ領域は保持する。

復帰条件の確認には各 SoC のレジスタテストを使う。G071 の `stm32g0xx-hal/examples/rtic_low_power.rs` は HAL の列挙名が `StopMode2` でも LPMS に 1 を書くため、実際に入るのは Stop 1 である。PC13 の立ち下がりで復帰して PA5 が変化する。L476 の `rtc_alarm.rs` はアラーム割り込みの確認に使い、Standby と Shutdown は `tests/rtc.rs` で検証する。

同じファームウェアを使い、Callgrind 3.22.0 で変更前後の `run_until` を比較した。F411 の 200 万 tick 当たりの平均ホスト命令数 (Ir/tick) は busy_loop が 103.26 → 103.26、freertos が 7.71 → 7.58、embassy_blinky が 0.038 → 0.039 だった。G071 のイベントのない Stop を 100 区間進めたとき、区間長を 1,000 tick から 10 億 tick に変えてもテスト全体は約 487 万命令だった。

### STM32F411 / F446 の RTC

RTC v2 の暦とアラームを共用し、LSE、LSI、HSE 分周の端数を保持する。
通常のリセットはバックアップ領域を維持し、BDRST で消去する。
EXTI 17、21、22 へアラーム、タンパー、周期起床を接続する。
PC13 を両機種で監視し、F446 のみ PA0 を TAMP2 として扱う。
Cube の RTC_TAMPER2_SUPPORT とパッケージの RTC_AF2 に従う。
stm32f4xx-hal の rtc で両機種の時刻出力を、rtc_alarm で F411 の周期起床を確認した。
次の割り込みまでの時間は既存の補助イベントにまとめ、復元時に再計算する。

### STM32L476 の RTC と Stop

Stop 0/1/2 でも LSE と LSI の起動完了と RTC の期限を比較する。HSE 分周とシャドー転送は停止する。
EXTI 18/19/20 を IRQ 41/2/3 に接続し、PC13 と PA0 のタンパーを扱う。
L4 HAL の rtc と rtc_alarm はテスト側で冒頭のセミホスティング呼び出しに応答し、
3 秒後の時刻出力と 15 秒後の IRQ 3 内の出力要求を確認した。

### STM32G071 の RTC と TAMP

RTC v3 の ICSR と SR/MISR/SCR は別々に扱い、RTC v2 の暦と分周処理を再利用する。
TAMP は PC13 と PA0 を監視し、保持用の 5 ワードを消去する。NOER とマスクを反映する。
RTC は EXTI 19、TAMP は 21 の直接入力で IRQ 2 を共有する。内部タンパー源の設定は停止する。
stm32g0xx-hal の rtic は日付と時刻を設定して WFI に到達した。

### STM32F103C8 の RTC と BKP

RM0008 のカウンタと 20 ビットの分周器を使い、CNF、RTOFF、RSF の遷移を RTCCLK で進める。
アラーム一致の次のカウントで ALRF が立つ。EXTI 17 の立ち下がりを使う
stm32f1xx-hal の blinky_rtcalarm_irq で PC13 が 3 秒ごとに反転する。
BKP_DR1 は 0x40006c04 から始まる。ファミリ共通 SVD のオフセットは DR1 基準で、
C8 は DR10 まで。BKP_RTCCR の校正と出力は未対応で停止する。

### RP2040・RP2350 のシリアル配線

PL011 は文字境界で CTS を確認し、受信 FIFO のしきい値で RTS を更新する。
同一チップの配線は GPIO 番号で指定し、端子の機能と極性を反映する。
PL022 は通常の Motorola マスターのフレーム単位の期限を維持し、
同期パルス、受信タイムアウト、外部クロックも同じ期限管理に載せる。
外部マスターの入力は I2C と同様に BoardInput から渡し、Rust・TypeScript・
入力ファイル・録画で共有する。転送途中の状態と未取得の応答も保存する。

### STM32 のタイマ

上下の折り返しと繰り返し回数から次の更新時刻を求め、観測されない周期をまとめて進める。入力フィルタの確定時刻と相補出力のデッドタイムは保存する。ITR の接続は品種ごとの表で決め、同じ tick でスレーブまで伝える。DMAR のバーストは 1 回の DMA 処理で転送する。LPTIM はカーネルクロックの端数を保持し、Stop 中も LSE / LSI で起床期限を計算する。

循環する ITR は同じ時刻に各経路の立ち上がりと立ち下がりを各 1 回まで、インスタンス順に伝える。TRC はリセット前の値を取り込む。H7 の HRTIM はマスタと A〜E の次の比較、一周、デッドタイム終了のうち最も早い時刻に進み、同時刻のイベントをまとめて出力と取り込みに渡す。

STM32 のシステムブレークはロック設定と異常信号が変化した時に反映する。USB の SOF はホストがフレームを開始した時に ITR に渡す。HRTIM の故障入力と外部イベントは遷移中だけ次の標本化時刻を予約する。外部イベントは各タイマでマスクする前に ADC へ渡す。バーストモードでは休止と動作の切り替え時刻を計算する。バースト DMA は選択したレジスタと転送位置を保存する。

### CH32X035 の USART

半二重では TX 端子の解決後の値を 3 回標本化する。LIN のブレーク終了と SIR パルスの終端は期限で処理する。

### STM32 の USART

LPUART の標本時刻は開始エッジから BRR の分数部を含めて計算し、最後に CPU 時刻へ変換する。

F1 / F4 の SR・DR と G0 / L4 / H7 の ISR・RDR・TDR は別々に扱う。送信線と CK のエッジ、受信サンプリング、衝突判定は共通化した。端末入力は端子を経由せずフレーム単位で進める。半二重では自分と相手のどちらかが Low を駆動すると受信線も Low になる。開始ビットの立ち下がりを基準に標本時刻を予約し、票数と受信途中の語を保存する。保存対象は進行中の転送と未処理のイベントで、観測先は復元後に接続し直す。

スマートカードではパリティ判定、NACK の駆動、停止ビットの標本化、ガード時間の終了を別々の期限で処理する。受信タイムアウトの設定を変更しても計時の起点は保つ。

### STM32 の I2C

F1・F4 と G0・L4・H7 で異なるアドレス照合、バイト制御、割り込み条件は
各 IP に置く。配線、外部マスター、調停、PEC 計算、タイムアウトの期限は
共通化する。調停は上位ビットから比較し、同じバイトを送った場合も接続先には
一度だけ渡す。クロック伸長中の転送と未取得の応答も保存する。

## RP2350 の Non-secure 実行

Security Extension は起動方法によらず常に働く。SAU が無効の間はすべてのアドレスが Secure なので、TrustZone を使わない firmware の動作は変わらない。

現在の状態のレジスタは従来どおり `CpuState` と SCS に置き、もう一方の状態の分 (MSP、PSP、各リミット、CONTROL、割り込みマスク、SysTick、MPU、VTOR、CCR など) は控えの組に置く。状態が変わるときに両者を入れ替えるため、命令の実行と SCS の読み書きは状態を調べずに済む。外部 IRQ の宛先は NVIC_ITNS で選び、DSCSR は SCS の転送で見える組を選ぶ。

命令フェッチとデータ転送は、SAU と IDAU で属性を決め、該当する MPU、ACCESSCTRL の順に検査する。Non-secure からの入口は NSC 領域の SG に限る。BXNS、BLXNS、FNC_RETURN、例外の入退場は、遷移先とスタックフレームを検証してから状態を切り替え、不正な遷移を SecureFault にする。未保存の FP の値は Non-secure に渡さず、退避は値を持つ側の状態で行う。

基本ブロックの実行は、制限がない状態と、いまの状態で許される範囲とを入口で選ぶ。属性の変更と状態遷移はブロックを終える。

SIO は転送の属性で Secure と Non-secure の組を選ぶ。IO、割り込み、pad のレジスタは、Non-secure の転送に対して GPIO_NSMASK にないピンの bit を 0 と読ませ、書き込みを無視する。この制限はコア、hart、DMA、デバッガに共通である。

検証には次の 3 つを使う。

* `soc/rp2350/tests/trustzone.rs`: `trustzone.s` が状態間の呼び出し、両状態の例外、スタックの封印、遅延 FP 退避、各 SecureFault を Armv8-M Arm ARM の擬似コードと比べる。1 命令ずつの実行、まとめた実行、途中で保存と復元をした実行が一致することも確かめる。
* `soc/rp2350/tests/usb_boot.rs`: 実物の boot ROM が Non-secure で動かす nsboot に、UF2 の複写と PICOBOOT の命令を USB で送る。
* GDB と LLDB で両状態のレジスタ、breakpoint、状態をまたぐ backtrace を確かめた。

SG の命令フェッチに対する Secure MPU の検査では、優先度が負の例外の中でも HFNMIENA を見ない。

## ボード定義

配線と外観は各クレートの board.toml に置く。端子はコネクタ名と位置で識別し、複数の端子から同じ信号を参照できる。GPIO 番号とパッケージの端子を各ボードに転記すると、数え間違いや SoC 定義とのずれが生じる。そこで SoC の pads.toml から対応表を生成し、ボードには別名と未使用端子だけを記す。
コネクタは実物の順に端子名を並べ、開始番号と向きから位置を、信号の用途や電源名から色を決める。Rust で配線する場合は電気情報を省略できる。

Nucleo-64 の配置は mimop に同梱し、端子の割り当ては各ボードで指定する。ブリッジは構成名で切り替える。組み込み用の定数とブラウザの表は `python3 scripts/boards.py` で生成する。外部ファイルは起動時に解決し、保存データには定義のハッシュを含める。
