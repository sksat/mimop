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

1. profiling プロファイルでビルド:
   ```bash
   cargo build --profile profiling -p essiun-cli
   ```

2. perf record で計測データを取得:
   ```bash
   perf record -g --call-graph dwarf -o /tmp/perf.data -- \
     target/profiling/essiun run rp2040/tests/firmware/blink_simple.elf --timeout 10000000
   ```

3. flamegraph を生成:
   ```bash
   perf script -i /tmp/perf.data | inferno-collapse-perf | \
     inferno-flamegraph --title "essiun profile" > /tmp/essiun-flamegraph.svg
   ```

4. collapsed stacks からホットスポットを特定:
   ```bash
   perf script -i /tmp/perf.data | inferno-collapse-perf | sort -t' ' -k2 -rn | head -20
   ```

5. flamegraph SVG をユーザーに提示し、ボトルネックの分析結果を報告する。
   cycle 数の大きい順に上位 5-10 個の関数を列挙し、なぜそれがホットなのか（毎ステップ呼ばれている、不要な計算をしている等）を説明する。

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

# WASM ビルド + ベンチマーク
web/build-wasm.sh
node web/bench_wasm.mjs
```

## 重要ファイル

| ファイル | 用途 |
|---|---|
| `Cargo.toml` | `[profile.profiling]` 定義 |
| `rp2040/benches/step.rs` | criterion ベンチマーク |
| `rp2040/tests/perf_regression.rs` | パフォーマンス回帰テスト |
| `web/build-wasm.sh` | WASM ビルドスクリプト |
| `web/bench_wasm.mjs` | WASM ベンチマーク |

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