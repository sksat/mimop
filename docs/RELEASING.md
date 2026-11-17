# リリース手順

essiun の公開とリリースの手順をまとめる。前半は公開前に 1 度だけ行う設定、後半は各リリースで行う手順である。

リリースで動く仕組みは次の 3 つ。

| 仕組み | 契機 | 実行内容 |
|---|---|---|
| `.github/workflows/release.yml` | `v*` tag の push | tag と version の検査、CLI バイナリ 4 種のビルド、GitHub Release の作成、crates.io への publish |
| `.github/workflows/pages.yml` | `main` への push | WASM と Web UI をビルドし GitHub Pages (<https://sksat.github.io/essiun/>) へ deploy |
| `scripts/release.py` | 上記 workflow と手元 | publish 順序の計算、tag 検査、metadata lint、package 内容の検査、CHANGELOG 抽出、再開可能な publish |

`release.yml` は手動実行 (workflow_dispatch) もできる。手動実行はリハーサルで、検査と 4 platform のビルドだけを行い、GitHub Release の作成と crates.io への publish は行わない。

## publish する crate と順序

workspace の全 crate は同じ version を持ち、同時にリリースする。`publish = false` の `essiun-testkit` (テスト専用) と `essiun-wasm` (Web 版専用) は crates.io に出さない。

publish 順は `python3 scripts/release.py order` が `cargo metadata` の依存関係から計算する (依存の深さ順、同じ深さの中では名前順)。0.1.0 時点の順序は次の通り。

1. `essiun-circuit`, `essiun-core`, `essiun-peripheral-ip`
2. `essiun-atmega328p`, `essiun-rp-common`
3. `essiun-arduino-uno`, `essiun-rp2040`, `essiun-rp2350`
4. `essiun-rp-pico`, `essiun-rp-pico2`, `essiun-xiao-rp2040`, `essiun-xiao-rp2350`
5. `essiun-cli`

各 crate の package には `src/`、`README.md` (workspace の README)、`LICENSE` (各 crate の `LICENSE` は root の `LICENSE` への symlink) と manifest だけを入れる。テストと fixture は兄弟 crate のディレクトリにある firmware を参照し、pico-sdk 由来のファイル (BSD-3-Clause、`THIRD_PARTY_NOTICES.md`) も含むので、package には入れない。この allow-list は CI の `Publish dry-run (crates.io)` job が `scripts/release.py check-package` で検査する。

## 公開前の 1 回限りの設定

### 1. 公開前の確認

- [ ] 履歴に秘密情報が無いことを確認する (例: `gitleaks detect --source .`)。repository を public にすると全 commit が公開される。
- [ ] `main` の CI が green であることを確認する。
- [ ] `Release` workflow を `main` で手動実行し、4 platform のビルドと smoke test (`essiun --version`) が通ることを確認する。Windows と macOS のビルドはこの手動実行で初めて検証される。

### 2. GitHub repository の設定

- [ ] Settings → General → Danger Zone → Change visibility → **Public**
- [ ] Settings → Pages → Build and deployment → Source = **GitHub Actions**。その後 `Pages` workflow を手動実行するか `main` へ push し、<https://sksat.github.io/essiun/> が表示されることを確認する。custom domain を使う場合は `web/package.json` の `build:pages` の `--base=/essiun/` を `/` に変える。
- [ ] Settings → Advanced Security (または Code security) → **Private vulnerability reporting** を Enable。`SECURITY.md` はこの経路を案内している。併せて Dependabot alerts も有効にする。
- [ ] Settings → Rules → Rulesets で `main` 用の branch ruleset を作る。
  - Restrict deletions、Block force pushes
  - Require a pull request before merging
  - Require status checks to pass: `Rust (fmt, clippy, test)`、`WASM build`、`Frontend (lint, vitest, build)`、`Playwright E2E`、`Publish dry-run (crates.io)`、`cargo-deny (licenses, advisories, bans, sources)`
- [ ] tag ruleset を作り、`v*` tag の作成・更新・削除を maintainer だけに制限する。
- [ ] Settings → Actions → General → Fork pull request workflows → 外部 contributor の workflow 実行に承認を必須にする (public 化で選べるようになる)。
- [ ] Settings → Environments → **`crates-io`** を作る。
  - Deployment branches and tags: tag `v*` のみ
  - Required reviewers: maintainer 自身 (publish 前に手動承認を挟む)

### 3. crates.io の設定 (初回 release 用の token)

crates.io の Trusted Publishing は、crate が crates.io に既に存在しないと設定できない。そのため 0.1.0 は API token で publish し、以後を Trusted Publishing に切り替える。

- [ ] crates.io (GitHub アカウントでログイン) → Account Settings → API Tokens で token を作る。
  - Scopes: `publish-new`、`publish-update`
  - Crates: `essiun-*`
  - Expiration: 初回 release の数日後
- [ ] GitHub の environment `crates-io` に secret `CARGO_REGISTRY_TOKEN` として登録する (repository secret ではなく environment secret にする)。

## 各リリースの手順

`X.Y.Z` は新しい version。

### 1. 準備 (PR)

- [ ] version を上げる。`Cargo.toml` の `[workspace.package] version` と、各 crate の `Cargo.toml` にある workspace 内依存の `version = "X.Y.Z"` を全部変える。

  ```sh
  old=0.1.0 new=X.Y.Z
  sed -i "s/^version = \"$old\"/version = \"$new\"/" Cargo.toml
  grep -rl "version = \"$old\"" --include=Cargo.toml . | grep -v '^./examples/' \
    | xargs sed -i "s/\(essiun-[a-z0-9-]* = { path = [^}]*version = \"\)$old\"/\1$new\"/"
  cargo update --workspace
  python3 scripts/release.py version   # X.Y.Z が 1 つだけ表示されること
  ```

- [ ] `CHANGELOG.md` の `## [Unreleased]` の内容を `## [X.Y.Z] - YYYY-MM-DD` へ移し、空の `## [Unreleased]` を残す。末尾の比較 link も更新する。日付が無いまま (`Unreleased` のまま) tag を打つと `verify` job が失敗する。
- [ ] 手元で検査する。

  ```sh
  python3 -m unittest discover -s scripts/tests
  python3 scripts/release.py lint
  python3 scripts/release.py check-package
  rm -rf target/package && cargo publish --workspace --dry-run --locked
  ```

  `target/package` を消すのは、前回の package が残っていると cargo 1.90 の local registry が `no hash listed for <crate>` で失敗するため。

- [ ] PR を作り、CI が green になったら merge する。

### 2. tag の push

- [ ] (任意) merge 後の `main` で `Release` workflow を手動実行し、リハーサルする。
- [ ] merge commit に tag を打って push する。

  ```sh
  git switch main && git pull --ff-only
  git tag -s vX.Y.Z -m "essiun vX.Y.Z"
  git push origin vX.Y.Z
  ```

- [ ] `Release` workflow の進行を見る。
  1. `verify`: tag が workspace version と一致すること、tag の commit が `main` 上にあること、CHANGELOG の該当節に日付があること、metadata・package 内容・`cargo publish --workspace --dry-run` を検査する。
  2. `build`: Linux x86_64 / aarch64、macOS aarch64、Windows x86_64 の `essiun` を `--locked` でビルドし、`essiun --version` で smoke test してから archive にする。
  3. `github-release`: archive と `SHA256SUMS` を添付し、CHANGELOG の該当節を本文にして GitHub Release を作る。`-` を含む tag (`v0.2.0-rc.1` 等) は prerelease になる。
  4. `publish-crates`: environment `crates-io` の承認を待ち、`scripts/release.py publish --execute --no-verify` で上の順に publish する。crates.io に既にある version は skip する。

### 3. 失敗したとき

- `verify` / `build` で失敗した場合: 何も公開されていない。原因を直して tag を付け直す (`git push --delete origin vX.Y.Z` してから打ち直す)。
- `publish-crates` が途中で失敗した場合: crates.io の version は取り消せないので tag は付け直さない。原因を直してから job を Re-run する。publish 済みの crate は skip されるので続きから再開する。手元から `python3 scripts/release.py publish --execute` を実行しても同じく続きから publish する。
- crates.io は新しい crate 名の作成を rate limit する。初回 release では 13 個の crate 名を新しく作るので、途中で拒否されることがある。script は失敗した crate を 11 分間隔で最大 9 回 retry する (job の timeout は 180 分)。

### 4. リリース後の確認

- [ ] crates.io で 13 crate すべてが新しい version になっている (`python3 scripts/release.py publish` を `--execute` なしで実行すると、全 crate が `skip` と表示される)。
- [ ] docs.rs で各 crate の document build が成功している (`https://docs.rs/crate/essiun-core/X.Y.Z/builds` など)。
- [ ] 素の環境で `cargo install essiun-cli --locked` が通り、`essiun --version` が `essiun X.Y.Z` を表示する。
- [ ] GitHub Release の archive を 1 つ download し、`sha256sum -c SHA256SUMS --ignore-missing` が通り、展開した `essiun --version` が動く。
- [ ] <https://sksat.github.io/essiun/> で board を選び、firmware (例: `soc/rp2040/tests/firmware/blink_simple.elf`) を load して動く。
- [ ] README の badge (CI、crates.io、docs.rs) が正しく表示される。

### 5. 初回 release (0.1.0) の後だけ行うこと

- [ ] crates.io で 13 crate それぞれの Settings → Trusted Publishing → Add に次を登録する。
  - Publisher: GitHub
  - Repository owner: `sksat`、Repository name: `essiun`
  - Workflow filename: `release.yml`
  - Environment: `crates-io`
- [ ] GitHub の repository variable `CRATES_IO_TRUSTED_PUBLISHING` を `true` にする (Settings → Secrets and variables → Actions → Variables)。以後 `publish-crates` は `rust-lang/crates-io-auth-action` で OIDC から短命 token を得る。
- [ ] environment secret `CARGO_REGISTRY_TOKEN` を削除し、crates.io の API token を revoke する。
- [ ] (任意) 各 crate の Trusted Publishing 設定で、token による publish を禁止する。
