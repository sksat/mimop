---
name: perf-tune
description: |
  essiun エミュレータのパフォーマンスチューニングワークフロー。
  flamegraph でボトルネックを特定し、TDD で1つずつ最適化し、
  criterion ベンチマークと perf regression テストで効果を計測する。
  「パフォーマンスチューニング」「速度改善」「ボトルネック調査」
  「遅い」「高速化」「最適化したい」「プロファイルして」などの
  発話で使うこと。perf/flamegraph/criterion に関する質問でも発火する。
---

# essiun パフォーマンスチューニング

## 原則

- **1つずつ**: 最適化は1つずつ実施し、毎回計測する。一度に複数の変更を入れると何が効いたかわからなくなる。
- **TDD**: テストを先に書き、Red → Green → Refactor のサイクルで進める。
- **データ駆動**: 推測ではなくプロファイラの結果に基づいて最適化対象を選ぶ。
- **回帰防止**: perf regression テストの閾値を最適化のたびに確認・更新する。

## ワークフロー

### Phase 1: プロファイル

**重要**: criterion ベンチマークバイナリを直接 perf にかけるとサンプルが `ld-linux` に誤帰属される。
必ず **essiun-cli** を profiling プロファイルでビルドし、ファームウェア実行をプロファイルすること。

1. profiling プロファイルでビルド（`debug = true` + 最適化あり）:
   ```bash
   cargo build --profile profiling -p essiun-cli
   ```

2. perf record で計測データを取得（`--timeout` を十分大きくしてサンプル数を確保）:
   ```bash
   perf record -F 9999 -g --call-graph dwarf -o perf.data -- \
     target/profiling/essiun run soc/rp2040/tests/firmware/blink_simple.elf --timeout 200000000
   ```
   - `-F 9999`: サンプリング周波数を高く設定
   - **`--timeout` は仮想 tick 数**（壁時計 ms ではない）。2億 tick ≈ 数秒の実行
     ≈ 4万サンプル。5万 tick では 3ms で終わってしまいサンプル不足になる
   - 最低100サンプル以上を目標にする（dwarf コールグラフは ~8KB/サンプルなので
     perf.data のサイズにも注意）

3. **perf report でインライン関数を含むホットスポットを確認**:
   ```bash
   perf report --stdio --no-children --sort=dso,sym --percent-limit=1 -i perf.data
   # ソース行レベルの帰属（インライン箇所の特定に最も有効）:
   perf report --stdio --no-children --sort=dso,sym,srcline --percent-limit=0.8 -i perf.data
   # 命令レベル（lea/store 連鎖・スピルの確認）:
   perf annotate --stdio -i perf.data -s <symbol> | sort -rn | head -25
   ```
   LTO + codegen-units=1 により関数は `step_one` にインライン化されるが、
   perf report は DWARF 情報から `(inlined)` としてインライン元を正しく表示する。
   **注意**: `--sort=sym` だけだとインライン関数が見えない。`--sort=dso,sym` を使うこと。
   **注意**: essiun-cli は `default = ["profile"]` でプロファイルカウンタが有効。
   CLI の perf プロファイルには ~2-3% のカウンタオーバーヘッドが乗る
   （criterion ベンチ・perf_regression テストには乗らない）。

4. flamegraph を生成（オプション）:
   ```bash
   perf script -i perf.data | inferno-collapse-perf | \
     inferno-flamegraph --title "essiun profile" > /tmp/essiun-flamegraph.svg
   ```

5. ホットスポットの分析結果を報告する。
   self% の大きい順に上位 5-10 個の関数を列挙し、なぜそれがホットなのか（毎ステップ呼ばれている、不要な計算をしている等）を説明する。

#### プロファイリングの注意点

- **criterion バイナリを直接 perf にかけない**: criterion のフォーク/イテレーション制御が perf のアドレスマッピングを壊し、サンプルが `ld-linux-x86-64.so.2` に誤帰属される
- **`cargo flamegraph --bench` も同様の問題**: gnuplot サブプロセス等が計測に混入する
- **正しい方法**: `essiun-cli` の `run` コマンドでファームウェアを実行し、そのプロセスを perf で計測する
- **サンプル数**: 57 サンプルでもインライン関数レベルの self% は十分信頼できる（±2-3%程度の誤差）

### Phase 2: 最適化対象の選定

- ホットスポットを効果が大きい順にランク付けする
- ユーザーに最適化候補を提示し、どれから着手するか確認する
- 1つ選んだら、そのコードを読んで最適化方針を決める
- **smart-friend に相談**: 方針を決めたら smart-friend skill で外部レビューを受ける。
  特にデータ構造変更や分岐追加を伴う最適化は、layout 感度やサイズ肥大化の
  リスクを事前に指摘してもらう
- **上限測定実験**: 構造的コスト（構造体の構築、関数呼び出し等）が対象の場合、
  本命リファクタの前に `#[inline(always)]` 等の1行実験で「そのコストが消えたら
  何%出るか」の上限を測る。上限が小さければリファクタ自体を見送れる。
  実験コードは採用せず必ずリバートする
  （例: SystemBus 構築 — inline 実験 -8.9% → Peripherals 構造化で -6.5% を獲得）

### Phase 3: TDD で最適化

1. **テスト先行**: 最適化に必要な新しいメソッドやフラグのテストをまず書く
2. **最適化不変条件テスト**: 最適化の fast-path が正しく機能することを検証するテストを追加する（後述）
3. **Red 確認**: テストがコンパイルエラーまたは失敗することを確認
4. **実装**: 最小限の変更で最適化を実装
5. **Green 確認**: `cargo test -p essiun-rp2040` で全テスト pass を確認
6. **fmt/clippy**: `cargo fmt && cargo clippy` を実行

### Phase 4: 計測

1. **criterion ベンチマーク**で before/after を比較:
   ```bash
   cargo bench --bench step 2>&1 | grep -E "time:|step_one|run_until"
   ```

2. **perf regression テスト**を実行:
   ```bash
   cargo test --release -p essiun-rp2040 --test perf_regression
   ```

3. 計測結果をユーザーに報告する。以下の形式で:
   - 関数名: before → after (改善率%)
   - run_until/blink_simple_100k: before → after
   - steps/sec と realtime 比を計算

4. 改善が有意（5%以上）であれば、perf regression テストの閾値更新を検討する。
   `soc/rp2040/tests/perf_regression.rs` の `budget_ms()` や `min_steps_per_sec()` を調整。

5. **board/CLI 層の最適化は SoC criterion ベンチに乗らない**ことに注意
   （ベンチは `Rp2040System` を直接呼ぶ）。その場合は CLI wall-clock で計測する:
   `git stash` で before を3回、戻して after を3回、
   `target/profiling/essiun run ... --timeout 1000000000`（≈20秒）の中央値を比較。

### Phase 5: リバート判断

- criterion で before と誤差範囲内（目安 ±数%）なら「効果なし」としてリバートする
- 悪化は即リバート — コードレイアウト感度による回帰の可能性が高い
- 効果があっても perf regression テストで回帰が出たらリバート

### Phase 6: コミット

- `cargo fmt && cargo clippy` を確認
- **code-review**: code-review skill で外部レビューを受ける（CLAUDE.md 必須）
- 最適化内容、計測結果（before/after）をコミットメッセージに含める
- 1つの最適化 = 1つのコミット

### Phase 7: 次の最適化へ

- Phase 1 に戻り、再度プロファイルを取る（前回のボトルネックが解消されたことを確認）
- 新しいホットスポットが見つかれば Phase 2 へ
- ユーザーが満足するまで繰り返す

## 最適化テスト戦略

最適化を実装したら、**正しさのテスト**と**速度のテスト**の両方を追加する。
他の変更で最適化が壊れたとき、正しさテストが挙動の破壊を、速度テストがパフォーマンス回帰を検出する。

### テストの置き場所

- **正しさテスト**: 最適化を実装したモジュールの `#[cfg(test)]` 内に書く
- **速度テスト**: `perf_regression.rs` にシナリオ別テストとして書く。最適化対象のペリフェラルが
  アクティブなファームウェアを使い、steps/sec の閾値で回帰を検出する

### 正しさテスト（最適化不変条件）

最適化の fast-path ガードが正しく機能することを検証する。

1. **Fast-path ガードの検証**: ガード条件（`armed == 0`, `active_count == 0` 等）が
   正しい状態を返すことをテスト。デフォルト状態、有効化後、無効化後の3パターン。

2. **キャッシュ整合性テスト**: キャッシュフィールド（`irq_any_enabled`, `active_sm_count` 等）が
   レジスタ書き込み（Normal/Set/Clr/Xor）を通じて正しく更新されることをテスト。

3. **システムレベル不変条件**: `idle_peripherals_fast_paths` のように、アイドル状態の
   ペリフェラルが全て fast-path 条件を満たすことを end-to-end で検証。

| 最適化 | テスト | ファイル |
|---|---|---|
| Timer armed==0 早期リターン | `next_due_none_when_no_alarms_armed`, `next_due_returns_none_after_*` | `timer.rs` |
| Timer has_irq_enabled | `has_irq_enabled_*` (4テスト) | `timer.rs` |
| DMA active_count | `has_active_channels_tracks_busy`, `active_count_multi_channel_lifecycle` | `dma.rs` |
| DMA irq_any_enabled キャッシュ | `irq_cache_tracks_all_four_registers`, `irq_cache_survives_set_clr_aliases` | `dma.rs` |
| PIO active_sm_count | `active_sm_count_tracks_enable_disable`, `next_due_none_after_all_four_sms_disable` | `pio/block.rs` |
| PIO irq_any_enabled キャッシュ | `irq_cache_tracks_all_four_registers`, `irq_cache_survives_set_clr_aliases` | `pio/registers.rs` |
| gpio_dirty スキップ | `gpio_dirty_cleared_after_step_without_gpio_write` | `system.rs` |
| 全 fast-path 統合 | `idle_peripherals_fast_paths` | `system.rs` |

### 速度テスト（パフォーマンス回帰検出）

`perf_regression.rs` にシナリオ別テストを配置。閾値は二重チェック:

1. **基準比率**: `B .` 無限ループ (0xE7FE) の steps/sec を基準とし、各シナリオが
   基準の N% 以上であることを検証。マシン性能に自動スケールする。
2. **絶対下限**: どんなに遅いマシンでも満たすべき最低 steps/sec。
   release: 5M (idle) / 500k (active)、debug: 1/20 に緩和。

- **基準ラン**: `B .` (0xE7FE) の SRAM 実行。CPU decode+execute のみ、ペリフェラルなし
- **キャリブレーション**: `OnceLock` でテストプロセス起動時に1回だけ計測（ウォームアップ付き）

| テスト | ファームウェア | 基準比率 | 絶対下限(release) | 検出対象 |
|---|---|---|---|---|
| `throughput_blink_simple_500k` | blink_simple | ≥50% | 30M sps | 全体スループット |
| `throughput_blink_simple_2m` | blink_simple | ≥50% | 30M sps | 持続スループット |
| `perf_idle_peripherals` | blink_simple | ≥50% | 30M sps | gpio_dirty, PIO/DMA/Timer idle skip, IRQ settle skip |
| `perf_timer_irq_active` | timer_irq | ≥40% | 25M sps | Timer next_due, settle_timer_irqs, NVIC |
| `perf_pio_active` | pio_blink | ≥8% | 7M sps | PIO active_sm_count, step, gpio resolve |
| `perf_dma_active` | dma_memcpy | ≥40% | 25M sps | DMA active_count, step_dma, bus access |
| `perf_dualcore_idle` | dualcore_idle | ≥30% | 15M sps | dual-core overhead, has_prior_sram_owner skip |
| `perf_dualcore_contention` | dualcore_contention | ≥0.3% | 300k sps | CPU1 snapshot+rollback |
| `perf_decode_cache_thrash` | decode_thrash | ≥35% | 15M sps | decode cache miss penalty |

## WASM パフォーマンス計測

Native と WASM の両方で計測する場合:

```bash
# Native criterion
cargo bench --bench step

# WASM ビルド + Node.js ベンチマーク
web/build-wasm.sh
node web/bench_wasm.mjs

# ブラウザベンチマーク (Playwright, Chromium)
# 前提: pnpm dev が起動済み、WASM ビルド済み
web/bench_browser.sh
```

## 重要ファイル

| ファイル | 用途 |
|---|---|
| `Cargo.toml` | `[profile.profiling]` 定義 |
| `soc/rp2040/benches/step.rs` | criterion ベンチマーク |
| `soc/rp2040/tests/perf_regression.rs` | パフォーマンス回帰テスト |
| `web/bindings/build-wasm.sh` | WASM ビルドスクリプト |
| `web/bindings/bench_wasm.mjs` | WASM ベンチマーク (Node.js) |
| `web/bench_browser.sh` | ブラウザベンチマーク (Playwright) |
| `web/e2e/bench.spec.ts` | ブラウザベンチマーク本体 |

## 過去の最適化履歴

計測環境の参考値として記録（数値は環境依存）:

| 最適化 | step_one (ns) | 効果 |
|---|---|---|
| ベースライン | ~65 | — |
| feature-gated profiling | ~60 | -7% |
| gpio_dirty flag | ~42 | -36% |
| find_memory top-nibble | ~41 | ~0% |
| timer post-settle skip | ~42 | ~0% |
| PIO IRQ settle skip | ~37 | -14% |
| timer IRQ settle skip | ~33 | -10% |
| DMA active_count | ~31 | -6% |
| find_earliest_due 除去 | ~26 | -17% |
| DMA IRQ settle skip | ~26 | ~0% |
| Timer next_due early exit | ~24 | -6% |
| NVIC pending ガード | ~24 | ~0% |
| PIO has_irq_enabled キャッシュ | ~24 | ~0% |
| DMA has_irq_enabled キャッシュ | ~23 | ~0% |
| PIO active_sm_count | ~20 | -14% |
| **decode cache** | **~14** | **-34%** |
| Tick advance_one (unchecked) | ~14 | ~0% (profile 3.7% だが layout 相殺) |
| CPU1 snapshot conditional | ~14 | ~0% (single-core ベンチには効果なし) |
| **is_pc_modifying 除去** | **~13** | **-5〜10%** |

2026-06-12 セッション（別マシン、baseline 21.4ns）:

| 最適化 | step_one (ns) | 効果 |
|---|---|---|
| board run_until no-circuit fast path | 21.4 (SoCベンチ対象外) | CLI wall-clock -5.1% |
| **SystemBus/DmaBus periph/effects グループ化 (19→8, 11→4 fields)** | **~20.0** | **-6.5%** (inline 上限実験 -8.9% の7割を獲得) |
| CLI profile feature opt-in 化 | ~20.0 (SoCベンチ対象外) | CLI ±0% (wall-clock はノイズ内)。主目的は計測ノイズ除去 |
| **BankTracker dirty-tracked reset** | **~19.1** | **-4.1%** (run_until -6.9%)。store42 は +2.4% (SRAM 書き込み毎 tick の最悪ケース、許容) |

### 失敗した最適化と教訓

効果がなかった・逆効果だった最適化は、同じ轍を踏まないために記録する。

| 試みた最適化 | 結果 | 教訓 |
|---|---|---|
| contention tracking 条件スキップ | ±0% | hot path への分岐追加は layout shift で相殺される。「分岐を減らす」のではなく「コードを減らす」方向が安全 |
| BankTracker epoch-based reset | ±0%〜悪化 | `Option<MasterId>` (1B) → `BankEntry{master, epoch}` (8B) で配列 6B→48B に肥大化。アルゴリズム改善がキャッシュ効率低下で帳消し |
| find_memory top-nibble dispatch | ~0% | 既にコンパイラが最適化していたパス。プロファイル上のホットスポットが必ずしも最適化可能とは限らない |

### コードレイアウト感度に関する注意

LTO + codegen-units=1 環境では、`step_one` へのコード追加（分岐の追加、メソッド追加等）が
命令キャッシュアラインメントを変え、無関係な箇所に大幅な性能回帰を引き起こすことがある。
例: PioBlock に `has_enabled_sm()` を追加しただけで 25ns → 32ns に悪化（+28%）。

#### 対策の優先順位

1. **コードを減らす方向の最適化を優先する**: 二重 dispatch 除去、不要な match arm 削除など。
   コード量が減ればレイアウト感度は改善方向に働く
2. **参照のグループ化も「コードを減らす」方向**: 毎ステップ構築されるバス view
   （SystemBus/DmaBus）のフィールド数は、そのまま構築時の lea+store 命令数になる
   （アウトオブライン関数に `&mut` で渡る構造体は SROA で消えない）。
   個別の `&mut` をサブ構造体1本にまとめると構築コストが直接減る
3. **データ構造のサイズを変えない**: 構造体サイズの増加はキャッシュ効率を直接悪化させる。
   フィールド追加は必ずサイズ影響を確認する
4. **分岐追加は最後の手段**: `if guard { fast_path } else { slow_path }` パターンは
   アルゴリズム的には正しくても、layout shift で効果が相殺されることが多い
5. **変更は必ず criterion で検証し、悪化したら即リバート**
