# リリース手順

mimop の公開とリリースの手順をまとめる。前半は公開前に 1 度だけ行う設定、後半は各リリースで行う手順である。

リリースで動く仕組みは次の 3 つ。

| 仕組み | 契機 | 実行内容 |
|---|---|---|
| `.github/workflows/release.yml` | `v*` tag の push | tag と version の検査、CLI バイナリ 4 種のビルド、GitHub Release の作成、crates.io への publish |
| `.github/workflows/site.yml` | repository variable `SITE_DEPLOY_ENABLED=true` のときだけ、`main` への push で CI が成功した後 | CI がビルドした Web 版を <https://mimop.dev> へ deploy |
| `ci.yml` の `preview` job | repository variable `PREVIEW_DEPLOY_ENABLED=true` のときだけ、同じ repository の branch からの pull request | 同じビルドを pull request ごとの URL へ deploy。閉じると `preview-cleanup.yml` が削除 |
| `scripts/release.py` | 上記 workflow と手元 | publish 順序の計算、tag 検査、metadata lint、package 内容の検査、CHANGELOG 抽出、再開可能な publish |
| `scripts/third_party_licenses.py` | 上記 workflow と CI | バイナリと Web 版に同梱する第三者 license 文書 `THIRD-PARTY-LICENSES.txt` の生成 (cargo-about) |

`release.yml` は手動実行 (workflow_dispatch) もできる。手動実行はリハーサルで、検査と 4 platform のビルドだけを行い、GitHub Release の作成と crates.io への publish は行わない。

## publish する crate と順序

workspace の全 crate は同じ version を持ち、同時にリリースする。`publish = false` の `mimop-testkit` (テスト専用) と `mimop-wasm` (Web 版専用) は crates.io に出さない。

publish 順は `python3 scripts/release.py order` が `cargo metadata` の依存関係から計算する (依存の深さ順、同じ深さの中では名前順)。0.1.0 時点の順序は次の通り。

1. `mimop-circuit`, `mimop-core`, `mimop-nrf-ip`, `mimop-atmega328p`
2. `mimop-cortex-m`, `mimop-coverage`, `mimop-hazard3`, `mimop-peripheral-ip`
3. `mimop-project`, `mimop-wave`, `mimop-arduino-uno`, `mimop-bmp`
4. `mimop-gdb`, `mimop-nrf52840`, `mimop-qingke-v4`, `mimop-rp-common`
5. `mimop-st-ip`, `mimop-stm32-common`, `mimop-ch32x035`, `mimop-nrf52840-dk`
6. `mimop-rp2040`, `mimop-rp2350`, `mimop-stm32f103`, `mimop-stm32f4`
7. `mimop-stm32g071`, `mimop-stm32h743`, `mimop-stm32l476`, `mimop-xiao-nrf52840`
8. `mimop-blue-pill`, `mimop-nucleo-f411re`, `mimop-nucleo-f446re`, `mimop-nucleo-g071rb`
9. `mimop-nucleo-h743zi2`, `mimop-nucleo-l476rg`, `mimop-rp-pico`, `mimop-rp-pico2`
10. `mimop-xiao-ch32x035`, `mimop-xiao-rp2040`, `mimop-xiao-rp2350`, `mimop-emulator`
11. `mimop-scenario`, `mimop`

versioned な dev-dependency (`version` を書いた dev-dependency) は package の manifest に残り、crates.io は upload 時にその crate の存在を要求する。そのため `order` は versioned dev-dependency も依存として順序に含め、path だけの dev-dependency (cargo が package 時に削除する) は無視する。

## バイナリと Web 版の第三者 license

CLI バイナリと Web 版 (wasm + npm package) は第三者の Rust crate を静的に含む。MIT / Apache-2.0 / BSD は著作権表示と license 文の同梱を、MPL-2.0 は source の入手先の告知を求める。`scripts/third_party_licenses.py` が `about.toml` と `about.hbs` を使って cargo-about で全文入りの `THIRD-PARTY-LICENSES.txt` を作る。

- `release.yml` の `verify` job が `cli` 用を生成し、各 archive に同梱する。
- `ci.yml` が `web` 用を `dist/` に置き、画面の "Licenses" link から辿れる。link は build 時に `VITE_THIRD_PARTY_LICENSES=1` を与えたときだけ出る。手元の `pnpm build` は notice を作らないので link も出さない。
- CI の `Third-party license notices` job が両方を生成し、許可外 license や license file の無い npm package を release 前に検出する。許可する license は `deny.toml`、`about.toml`、`scripts/third_party_licenses.py` の 3 箇所で一致させる (unit test で検査)。

手元での生成には `cargo install cargo-about --locked` (CI は 0.9.0) が要る。

## package の内容

各 crate の package には `src/`、`README.md` (workspace の README)、`LICENSE` (各 crate の `LICENSE` は root の `LICENSE` への symlink) と manifest だけを入れる。テストと fixture は兄弟 crate のディレクトリにある firmware を参照し、pico-sdk 由来のファイル (BSD-3-Clause、`THIRD_PARTY_NOTICES.md`) も含むので、package には入れない。この allow-list は CI の `Publish dry-run (crates.io)` job が `scripts/release.py check-package` で検査する。

## 公開前の 1 回限りの設定

### 1. 公開前の確認

- [ ] 履歴に秘密情報が無いことを確認する (例: `gitleaks detect --source .`)。repository を public にすると全 commit が公開される。
- [ ] `main` の CI が green であることを確認する。
- [ ] `Release` workflow を `main` で手動実行し、4 platform のビルドと smoke test (`mimop --version`) が通ることを確認する。Windows と macOS のビルドはこの手動実行で初めて検証される。
  - GitHub-hosted の arm64 Linux runner (`ubuntu-24.04-arm`) は plan によっては private repository で使えない。private のうちは aarch64-linux の job が queue されたまま、または失敗することがあるので、その場合はほかの 3 platform だけ確認し、public 化した後にもう一度手動実行して aarch64-linux を確認する。

### 2. GitHub repository の設定

- [ ] Settings → General → Danger Zone → Change visibility → **Public**
- [ ] Web 版の deploy を設定する (次の節)。
- [ ] Settings → Advanced Security (または Code security) → **Private vulnerability reporting** を Enable。`SECURITY.md` はこの経路を案内している。併せて Dependabot alerts も有効にする。
- [ ] Settings → Rules → Rulesets で `main` 用の branch ruleset を作る。
  - Restrict deletions、Block force pushes
  - Require a pull request before merging
  - Require status checks to pass: `Rust (fmt, clippy, test)`、`WASM build`、`Frontend (lint, vitest, build)`、`Playwright E2E`、`Publish dry-run (crates.io)`、`Third-party license notices`、`cargo-deny (licenses, advisories, bans, sources)`
- [ ] tag ruleset を作り、`v*` tag の作成・更新・削除を maintainer だけに制限する。
- [ ] Settings → Actions → General → Fork pull request workflows → 外部 contributor の workflow 実行に承認を必須にする (public 化で選べるようになる)。
- [ ] Settings → Environments → **`crates-io`** を作る。
  - Deployment branches and tags: tag `v*` のみ
  - Required reviewers: maintainer 自身 (publish 前に手動承認を挟む)

### 3. mimop.dev の設定

Web 版は Cloudflare Workers の静的ファイル配信で公開する。設定は `web/deploy/` にあり、GitHub Actions から [`cloudflare/wrangler-action`](https://github.com/cloudflare/wrangler-action) で deploy する。本番と pull request の確認用は Worker、API token、GitHub environment を分け、pull request 側の token では本番を変更できないようにする。

| | 本番 | pull request |
|---|---|---|
| URL | <https://mimop.dev> | `workers.dev` の下の pull request ごとの URL |
| Worker | `mimop` | `mimop-staging` |
| GitHub environment | `production` (`main` だけ) | `staging` |
| 有効にする variable | `SITE_DEPLOY_ENABLED` | `PREVIEW_DEPLOY_ENABLED` |

- [ ] 手元で `mimop-staging` を作る。token の権限を Worker 単位に絞るには、その Worker が先に必要である。

  ```sh
  pnpm -C web build
  cd web/deploy
  npm ci
  cp _headers ../dist/_headers
  npx wrangler login
  npx wrangler deploy --config wrangler.staging.jsonc
  ```

- [ ] pull request の URL は、知っていれば誰でも開ける。repository が private の間は、Cloudflare Access で `mimop-staging` の閲覧者を制限してから有効にする。
- [ ] Cloudflare の API token を 2 つ作る。
  - `staging`：`mimop-staging` だけに対する Editor。Worker 単位の token で preview の作成と削除ができることを、最初の pull request で確認する。
  - `production`：Worker `mimop` の作成と更新、zone `mimop.dev` の Workers Routes の Write。
- [ ] GitHub の Settings → Environments に `production` と `staging` を作り、それぞれに secret `CLOUDFLARE_API_TOKEN` と `CLOUDFLARE_ACCOUNT_ID` を登録する。repository secret にはしない。
  - `production` の Deployment branches は `main` だけにする。必要なら Required reviewers に maintainer を加え、deploy の前に承認を挟む。
- [ ] `PREVIEW_DEPLOY_ENABLED` を `true` にし、pull request で確認する。
- [ ] 公開するときに `SITE_DEPLOY_ENABLED` を `true` にする。次に `main` の CI が成功すると deploy される。

fork からの pull request には secret が渡らないため、preview を作らない。
preview をやめるときは、`PREVIEW_DEPLOY_ENABLED` を消したうえで、残った preview を Worker `mimop-staging` ごと Cloudflare で削除する。variable を消した後は、pull request を閉じても自動では削除されない。

### 4. crates.io の設定 (初回 release 用の token)

crates.io の Trusted Publishing は、crate が crates.io に既に存在しないと設定できない。そのため 0.1.0 は API token で publish し、以後を Trusted Publishing に切り替える。

- [ ] crates.io (GitHub アカウントでログイン) → Account Settings → API Tokens で token を作る。
  - Scopes: `publish-new`、`publish-update`
  - Crates: `mimop` と `mimop-*` (pattern を 2 つ登録する。`mimop-*` は `mimop` 自体に一致しない)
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
    | xargs sed -i "s/\(mimop-[a-z0-9-]* = { path = [^}]*version = \"\)$old\"/\1$new\"/"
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
  git tag -s vX.Y.Z -m "mimop vX.Y.Z"
  git push origin vX.Y.Z
  ```

- [ ] `Release` workflow の進行を見る。
  1. `verify`: tag が workspace version と一致すること、tag の commit が `main` 上にあること、CHANGELOG の該当節に日付があること、metadata・package 内容・`cargo publish --workspace --dry-run` を検査する。
  2. `build`: Linux x86_64 / aarch64、macOS aarch64、Windows x86_64 の `mimop` を `--locked` でビルドし、`mimop --version` で smoke test してから archive にする。
  3. `github-release`: archive と `SHA256SUMS` を添付し、CHANGELOG の該当節を本文にして GitHub Release を作る。`-` を含む tag (`v0.2.0-rc.1` 等) は prerelease になる。
  4. `publish-crates`: environment `crates-io` の承認を待ち、`scripts/release.py publish --execute --no-verify` で上の順に publish する。crates.io に既にある version は skip する。

### 3. 失敗したとき

- `verify` / `build` で失敗した場合: 何も公開されていない。原因を直して tag を付け直す (`git push --delete origin vX.Y.Z` してから打ち直す)。
- `publish-crates` が途中で失敗した場合: crates.io の version は取り消せないので tag は付け直さない。原因を直してから job を Re-run する。publish 済みの crate は skip されるので続きから再開する。手元から `python3 scripts/release.py publish --execute` を実行しても同じく続きから publish する。
- crates.io は新しい crate 名の作成を rate limit する。初回 release では 42 個の crate 名を新しく作るので、途中で拒否されることがある。token で publish するとき、script は失敗した crate を 11 分間隔で最大 9 回 retry する (job の timeout は 180 分)。Trusted Publishing では全 crate 名が既に存在して rate limit に当たらず、OIDC の token が約 30 分で失効するので、retry は 60 秒間隔で 2 回だけにしている。token の失効で失敗したら job を Re-run すれば新しい token で続きから publish する。

### 4. リリース後の確認

- [ ] crates.io で 42 crate すべてが新しい version になっている (`python3 scripts/release.py publish` を `--execute` なしで実行すると、全 crate が `skip` と表示される)。
- [ ] docs.rs で各 crate の document build が成功している (`https://docs.rs/crate/mimop-core/X.Y.Z/builds` など)。
- [ ] 素の環境で `cargo install mimop --locked` が通り、`mimop --version` が `mimop X.Y.Z` を表示する。
- [ ] GitHub Release の archive を 1 つ download し、`sha256sum -c SHA256SUMS --ignore-missing` が通り、展開した `mimop --version` が動く。archive に `THIRD-PARTY-LICENSES.txt` が入っている。
- [ ] <https://mimop.dev> で board を選び、firmware (例: README の Quick start でビルドする `rp2040-rtt-hello`、または `soc/rp2040/tests/firmware/blink_simple.elf`) を load して動く。header の "Licenses" link が `THIRD-PARTY-LICENSES.txt` を開く。
- [ ] README の badge が正しく表示される。
- [ ] 0.1.0 の公開後だけ: 公開前の README は存在しない配布先を案内しないので、crates.io と docs.rs の badge、`cargo install mimop --locked`、GitHub Releases のバイナリ、Web 版の URL を Quick start に足す。

### 5. 初回 release (0.1.0) の後だけ行うこと

- [ ] crates.io で 42 crate それぞれの Settings → Trusted Publishing → Add に次を登録する。
  - Publisher: GitHub
  - Repository owner: `sksat`、Repository name: `mimop`
  - Workflow filename: `release.yml`
  - Environment: `crates-io`
- [ ] GitHub の repository variable `CRATES_IO_TRUSTED_PUBLISHING` を `true` にする (Settings → Secrets and variables → Actions → Variables)。以後 `publish-crates` は `rust-lang/crates-io-auth-action` で OIDC から短命 token を得る。
- [ ] environment secret `CARGO_REGISTRY_TOKEN` を削除し、crates.io の API token を revoke する。
- [ ] (任意) 各 crate の Trusted Publishing 設定で、token による publish を禁止する。
