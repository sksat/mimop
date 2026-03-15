---
name: perf-tune
description: >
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
     target/profiling/essiun run rp2040/tests/firmware/blink_simple.elf --timeout 50000
   ```
   - `-F 9999`: サンプリング周波数を高く設定
   - `--timeout 50000` 以上を推奨（短すぎるとサンプル数が不足する）
   - 最低100サンプル以上を目標にする

3. **perf report でインライン関数を含むホットスポットを確認**:
   ```bash
   perf report --stdio --no-children --sort=dso,sym --percent-limit=1 -i perf.data
   ```
   LTO + codegen-units=1 により関数は `step_one` にインライン化されるが、
   perf report は DWARF 情報から `(inlined)` としてインライン元を正しく表示する。
   **注意**: `--sort=sym` だけだとインライン関数が見えない。`--sort=dso,sym` を使うこと。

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

### Phase 3: TDD で最適化

1. **テスト先行**: 最適化に必要な新しいメソッドやフラグのテストをまず書く
2. **Red 確認**: テストがコンパイルエラーまたは失敗することを確認
3. **実装**: 最小限の変更で最適化を実装
4. **Green 確認**: `cargo test -p essiun-rp2040` で全テスト pass を確認
5. **fmt/clippy**: `cargo fmt && cargo clippy` を実行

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
   `rp2040/tests/perf_regression.rs` の `budget_ms()` や `min_steps_per_sec()` を調整。

### Phase 5: コミット

- `cargo fmt && cargo clippy` を確認
- 最適化内容、計測結果（before/after）をコミットメッセージに含める
- 1つの最適化 = 1つのコミット

### Phase 6: 次の最適化へ

- Phase 1 に戻り、再度プロファイルを取る（前回のボトルネックが解消されたことを確認）
- 新しいホットスポットが見つかれば Phase 2 へ
- ユーザーが満足するまで繰り返す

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
| `rp2040/benches/step.rs` | criterion ベンチマーク |
| `rp2040/tests/perf_regression.rs` | パフォーマンス回帰テスト |
| `web/build-wasm.sh` | WASM ビルドスクリプト |
| `web/bench_wasm.mjs` | WASM ベンチマーク (Node.js) |
| `web/bench_browser.sh` | ブラウザベンチマーク (Playwright) |
| `web/frontend/e2e/bench.spec.ts` | ブラウザベンチマーク本体 |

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

### コードレイアウト感度に関する注意

LTO + codegen-units=1 環境では、`step_one` へのコード追加（分岐の追加、メソッド追加等）が
命令キャッシュアラインメントを変え、無関係な箇所に大幅な性能回帰を引き起こすことがある。
例: PioBlock に `has_enabled_sm()` を追加しただけで 25ns → 32ns に悪化（+28%）。
対策: 変更は必ず criterion で効果を検証し、悪化した場合は即リバートする。
