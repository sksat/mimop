# リリース手順

mimop をリリースする手順と、リリースと Web 版の deploy で動く仕組みを説明する。

| 仕組み | 契機 | 実行内容 |
|---|---|---|
| `.github/workflows/release.yml` | `v*` tag の push | tag と version の検査、ブラウザクライアントと CLI バイナリ 5 種のビルド、GitHub Release の作成 |
| `ci.yml` の `deploy` job | repository variable `SITE_DEPLOY_ENABLED=true` のときだけ、`main` への push でほかの job が全部成功した後 | CI がビルドした Web 版を <https://mimop.dev> へ deploy |
| `ci.yml` の `preview` job | repository variable `PREVIEW_DEPLOY_ENABLED=true` のときだけ、同じ repository の branch からの pull request | 同じビルドを pull request ごとの URL へ deploy。閉じると `preview-cleanup.yml` が削除 |
| `scripts/release.py` | 上記 workflow と手元 | publish 順序の計算、tag 検査、metadata lint、package 内容の検査、CHANGELOG 抽出、再開可能な publish |
| `scripts/third_party_licenses.py` | 上記 workflow と CI | CLI 用の npm package と Web 版の第三者 license 表示を生成 |

`release.yml` は手動実行 (workflow_dispatch) もできる。手動実行はリハーサルで、検査とビルドだけを行い、GitHub Release は作らない。

crates.io と npm への publish は GitHub Actions では行わず、maintainer が手元で実行する。

## publish する crate と順序

workspace の全 crate は同じ version を持ち、同時にリリースする。`publish = false` の `mimop-testkit` (テスト専用)、`mimop-icount` (性能測定用) と `mimop-wasm` (Web 版専用) は crates.io に出さない。

各 crate の package description と rustdoc 冒頭は単独で読める説明にする。
`scripts/tests/test_public_docs.py` で書式を確認し、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` でリンクを検査する。

publish 順は依存関係で決まり、`python3 scripts/release.py order` で表示できる。

versioned な dev-dependency (`version` を書いた dev-dependency) は package の manifest に残り、crates.io は upload 時にその crate の存在を要求する。そのため `order` は versioned dev-dependency も依存として順序に含め、path だけの dev-dependency (cargo が package 時に削除する) は無視する。

## バイナリと Web 版の第三者 license

CLI バイナリと Web 版 (wasm + npm package) は第三者の Rust crate を静的に含む。MIT / Apache-2.0 / BSD は著作権表示と license 文の同梱を、MPL-2.0 は source の入手先の告知を求める。

- `release.yml` の `web-ui` job で `scripts/third_party_licenses.py cli` を使い、ブラウザクライアントの npm package の表示だけを `cli/web-ui/THIRD-PARTY-LICENSES.txt` に配置する。
- 各 target のビルドで `license-notice` feature を有効にする。`cli/build.rs` が notalawyer と `about.toml` で Rust crate の一覧と license 本文を生成し、npm の表示があれば末尾に加えてバイナリに埋め込む。`cargo binstall` でバイナリだけを入れても `mimop --license-notice` で全文を読める。archive の `THIRD-PARTY-LICENSES.txt` はこの出力から作り、`mimop serve` の "Licenses" link も同じ内容を返す。通常のビルドでは生成時間を省くため feature は無効で、オプションは表示されない。
- Web 版は `scripts/third_party_licenses.py web` が cargo-about (`about.toml` と `about.hbs`)、npm、firmware の表示をまとめる。`ci.yml` が `web` 用を `dist/` に置き、画面の "Licenses" link から辿れる。link は build 時に `VITE_THIRD_PARTY_LICENSES=1` を与えたときだけ出る。手元の `pnpm build` は notice を作らないので link も出さない。
- notalawyer は許可外 license でも生成を続けるため、cargo-deny と CI の `License notices of the CLI` job の cargo-about で検査する。同じ job で npm package の license とファイルを検査し、CLI の出力に clap と react があることを確認する。許可する license は `deny.toml`、`about.toml`、`scripts/third_party_licenses.py` の 3 箇所で一致させる (unit test で検査)。

手元で Web 版の表示を生成するには `cargo install cargo-about --locked` (CI は 0.9.3) が要る。

## package の内容

各 crate の package には `src/`、`README.md` (workspace の README)、`LICENSE` (各 crate の `LICENSE` は root の `LICENSE` への symlink) と manifest だけを入れる。テストと fixture は兄弟 crate のディレクトリにある firmware を参照し、pico-sdk 由来のファイル (BSD-3-Clause、`THIRD_PARTY_NOTICES.md`) も含むので、package には入れない。`mimop-cli` にはさらに `build.rs`、`about.toml` (root のものの写し。Windows の checkout では symlink が使えないため)、`mimop serve` が使うブラウザクライアント (`web-ui/`) を含める。Cargo は Node.js を呼ばないので、`release.yml` の `web-ui` job がビルドし、`scripts/stage-web.py` で配置したものを package とバイナリの両方に使う。この allow-list は CI の `Publish dry-run (crates.io)` job が `scripts/release.py check-package` で検査する。

## Web 版と文書の deploy

Web 版と文書 (`docs/site` でビルドし、`/docs/` に置く) は Cloudflare Workers の静的ファイル配信で公開する。設定は `web/deploy/` にあり、GitHub Actions から [`cloudflare/wrangler-action`](https://github.com/cloudflare/wrangler-action) で deploy する。本番と pull request の確認用は Worker、API token、GitHub environment が別で、pull request 側の token では本番を変更できない。

| | 本番 | pull request |
|---|---|---|
| URL | <https://mimop.dev> | `workers.dev` の下の pull request ごとの URL |
| Worker | `mimop` | `mimop-staging` |
| GitHub environment | `production` (`main` だけ) | `staging` |
| 有効にする repository variable | `SITE_DEPLOY_ENABLED` | `PREVIEW_DEPLOY_ENABLED` |
| API token の権限 | `mimop` だけの Editor | `mimop-staging` だけの Editor |

2 つの Worker と custom domain は、このリポジトリの外の Terraform で管理する。deploy は Worker の中身だけを置き換える。
`CLOUDFLARE_API_TOKEN` と `CLOUDFLARE_ACCOUNT_ID` は、repository secret ではなくそれぞれの environment の secret に置く。
pull request の URL は、知っていれば誰でも開ける。
fork からの pull request には secret が渡らないため、preview を作らない。
`PREVIEW_DEPLOY_ENABLED` を消した後は、pull request を閉じても preview が自動では削除されない。残った preview は Cloudflare で削除する。

## crates.io への publish

`python3 scripts/release.py publish` は、publish するコマンドを依存の順に表示する。`--execute` を付けると実際に publish する。

- crates.io に同じ version がある crate は飛ばす。途中で止めても、同じコマンドで続きから進む。
- `--before CRATE` を付けると、CRATE とそれより後の crate を出さずに終わる。
- tag `vX.Y.Z` が付いた commit でなければ始めない。`mimop-cli` に同梱するブラウザクライアントが `cli/web-ui/` に無いときも始めない。
- crates.io が拒否した crate は、約 10 分間隔で最大 9 回 retry する。

crates.io は publish の回数を制限している。

| | 続けて publish できる数 | その後 |
|---|---|---|
| 新しい名前の crate | 5 | 10 分に 1 個 |
| 既にある crate の新しい version | 30 | 1 分に 1 個 |

新しい crate を多く含むリリースは数時間かかる。`mimop-cli` はほかの crate に依存するので最後になり、それまで `cargo install mimop-cli` は新しい version にならない。

token は `cargo login` で登録する。必要な scope は `publish-update` で、crate を足すリリースでは `publish-new` も要る。

## npm への publish

ボードと部品の表示 `@sksat/mimop-component-view` (`web/packages/component-view/`) を npm で配布する。version は crate と同じにする。

`npm publish` ではなく `pnpm publish` を使う。公開する入口は `package.json` の `publishConfig.exports` にあり、pnpm だけがこれを `exports` に反映する。`npm publish` では、package に入っていない `src/` を指したまま公開される。

## 各リリースの手順

`X.Y.Z` は新しい version。

### 1. 準備 (PR)

- [ ] version を上げる。`Cargo.toml` の `[workspace.package] version` と、各 crate の `Cargo.toml` にある workspace 内依存の `version = "X.Y.Z"` を全部変える。

  ```sh
  old=0.1.0 new=X.Y.Z
  sed -i "s/^version = \"$old\"/version = \"$new\"/" Cargo.toml
  grep -rl "version = \"$old\"" --include=Cargo.toml . | grep -v '^./examples/' \
    | xargs sed -i "s/\(mimop[-a-z0-9]* = { path = [^}]*version = \"\)$old\"/\1$new\"/"
  cargo update --workspace
  sed -i "s/^  \"version\": \"$old\"/  \"version\": \"$new\"/" web/package.json web/packages/component-view/package.json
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
  2. `build`: Linux x86_64 / aarch64、macOS aarch64、Windows x86_64 の `mimop` を `--locked --features license-notice` でビルドする。Linux の glibc 版は `cross` と `Cross.toml` で固定した image でビルドし、要求する glibc の symbol version が 2.23 以下であることを検査する。x86_64 には静的リンクした musl 版もある。
  3. `package`: それぞれの OS と CPU の runner で version、ブラウザクライアント、license 表示を確認してから archive にする。Linux 版は Ubuntu 16.04 (musl 版は Alpine) のコンテナでも起動する。
  4. `github-release`: archive と `SHA256SUMS` を添付し、CHANGELOG の該当節を本文にして GitHub Release を作る。`-` を含む tag (`v0.2.0-rc.1` 等) は prerelease になる。
  5. `binstall` は Linux、macOS、Windows で checkout の `cli/Cargo.toml` を `--manifest-path` に渡し、`--strategies crate-meta-data` で GitHub Release からインストールする。version と license 表示を確認する。

### 3. crates.io への publish

- [ ] tag の commit で、`Release` workflow がビルドしたブラウザクライアントを `cli/web-ui/` に置く。GitHub Release のバイナリに入っているものと同じになる。

  ```sh
  git switch --detach vX.Y.Z
  rm -rf cli/web-ui
  gh run download RUN_ID -n web-ui -D cli/web-ui   # RUN_ID は tag の Release workflow
  python3 scripts/release.py check-package --require-web-ui
  ```

- [ ] publish する。package のビルドは `verify` が確認済みなので省く。

  ```sh
  python3 scripts/release.py publish                         # 対象と順序の確認
  python3 scripts/release.py publish --execute --no-verify
  ```

  新しい crate が多いリリースでは、`--before mimop-cli` を付けて先にほかの crate を出しておくと、公開日に `mimop-cli` をすぐ出せる。先に出した crate も取り消せないので、tag を打った後に始める。

### 4. npm への publish

- [ ] tag の commit で、内容を確認してから publish する。

  ```sh
  npm login   # @sksat に publish できるアカウント
  cd web && pnpm install --frozen-lockfile
  cd packages/component-view
  pnpm pack --dry-run          # dist/、LICENSE、NOTICE.md、README.md、package.json だけが入ること
  pnpm publish
  ```

### 5. 失敗したとき

- `verify` / `build` で失敗した場合: 何も公開されていない。原因を直して tag を付け直す (`git push --delete origin vX.Y.Z` してから打ち直す)。
- publish が途中で失敗した場合: crates.io の version は取り消せないので tag は付け直さない。通信や回数制限が原因なら、同じコマンドで続きから publish する。code の修正が要るなら、次の version を出す。

### 6. リリース後の確認

- [ ] crates.io ですべての crate が新しい version になっている (`python3 scripts/release.py publish` を `--execute` なしで実行すると、全 crate が `skip` と表示される)。
- [ ] docs.rs で各 crate の document build が成功している (`https://docs.rs/crate/mimop/X.Y.Z/builds` など)。
- [ ] 対応環境で `cargo binstall mimop-cli` (cargo-binstall 1.21 以降) が GitHub Release からインストールし、`mimop --version` が `mimop X.Y.Z` を表示する。`mimop --license-notice` に clap と react の表示がある。
- [ ] 素の環境で `cargo install mimop-cli --locked` が通り、`mimop --version` が `mimop X.Y.Z` を表示する。
- [ ] <https://www.npmjs.com/package/@sksat/mimop-component-view> が `X.Y.Z` を表示する。
- [ ] GitHub Release の archive を 1 つ download し、`sha256sum -c SHA256SUMS --ignore-missing` が通り、展開した `mimop --version` が動く。展開したディレクトリで `./mimop --license-notice | cmp THIRD-PARTY-LICENSES.txt -` が通る。
- [ ] <https://mimop.dev> で board を選び、firmware (例: README の Quick start でビルドする `rp2040-rtt-hello`、または `soc/rp2040/tests/firmware/blink_simple.elf`) を load して動く。header の "Licenses" link が `THIRD-PARTY-LICENSES.txt` を開く。
- [ ] README の badge が正しく表示される。
