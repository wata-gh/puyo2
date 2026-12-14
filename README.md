# puyo2

Rust で実装した、ぷよぷよ通の解析ライブラリと CLI 群です。

## Install

推奨導線は Git install です。必要な binary だけを個別に入れます。

```bash
cargo install --git https://github.com/wata-gh/puyo2 --locked -p puyo2 --bin pnsolve
cargo install --git https://github.com/wata-gh/puyo2 --locked -p puyo2 --bin pnconv
cargo install --git https://github.com/wata-gh/puyo2 --locked -p puyo2 --bin nazo
```

利用できる binary:

- `dfield`
- `dpuyo`
- `nazo`
- `pnconv`
- `pnsolve`
- `pnsolve2simus`

GitHub Releases では prebuilt archive も配布します。archive には binary と install note のみを含み、sprite assets は同梱しません。

## Assets

画像出力は `puyos.png`、`puyos_transparent.png`、`puyos_shape.png` を使います。

- `PUYO2_CONFIG` が設定されていれば、そのディレクトリを優先して参照します
- 未設定の場合は作業ディレクトリ直下の `images/` を参照します

`dfield` と `dpuyo` を install 後に使う場合も、この external assets 前提は変わりません。

## Project Layout

- `crates/puyo2/src/lib.rs`: 公開 library crate `puyo2`
- `crates/puyo2/src/bin/*.rs`: CLI binaries
- `crates/puyo2/tests/*.rs`: library と CLI の integration tests
- `.github/workflows/rust.yml`: Rust build/test CI
- `.github/workflows/release.yml`: release archive packaging

## Build And Test

```bash
cargo build --workspace --all-targets
cargo test --workspace
```

個別 install のローカル確認:

```bash
tmpdir="$(mktemp -d)"
cargo install --path crates/puyo2 --locked --root "$tmpdir" --bin pnsolve
"$tmpdir/bin/pnsolve" -param '800F08J08A0EB_8161__270' -pretty=false
```

## ベンチマーク

ベンチマークでは `pnsolve -expand-equivalent-hands` を使い、プロセスの起動から終了までをミリ秒で計測します。
毎回、`elapsedMs` を除く JSON 全体を `test/pnsolve` の正解データと照合し、探索数と解の順序も確認します。

### 8手の全問と全373問

レベル1〜9の問題リストから `haipuyo` が16文字の問題（現在8問）を選び、ウォームアップなしで各3回実行します。
`--eight` の代わりに `--all` を指定すると、同じ条件で全373問を計測できます。
ワーカー数は既定で利用可能な並列数です。比較時は `PUYO2_PNSOLVE_JOBS` で固定できます。

```bash
cargo bench --locked -p puyo2 --bench pnsolve -- --eight
PUYO2_PNSOLVE_JOBS=1 cargo bench --locked -p puyo2 --bench pnsolve -- --eight --once
PUYO2_PNSOLVE_JOBS=4 cargo bench --locked -p puyo2 --bench pnsolve -- --all
```

`runs_ms` は各回の実測値、`median_ms` は中央値、`max_ms` は最大値です。
最後の集計の `at_least_60s=0` は全試行が60秒未満だったことを示します。`--once` を付けると各問1回だけ実行します。

全373問の回帰テストは次のコマンドで実行できます（`zsh`、`jq`、`jd` が必要です）。

```bash
cargo build --release --locked -p puyo2 --bin pnsolve
test/pnsolve/check -bin target/release/pnsolve level1 level2 level3 level4 level5 level6 level7 level8 level9
```

### 代表6問

連鎖・全消し・同時消しを含む6問を1ワーカーで各1回ウォームアップしてから5回実行し、中央値を表示します。

```bash
cargo bench --locked -p puyo2 --bench pnsolve
```

### 変更前との比較

変更前のバイナリを保存しておくと、各ベンチマークで新旧の実行順を毎回入れ替えて比較できます。
各問の `speedup` は変更前の中央値を変更後の中央値で割った値です。
最終行は各問の中央値の合計（`baseline_total_ms`、`current_total_ms`）と、その比を表示します。

```bash
# 変更前
cargo build --release --locked -p puyo2 --bin pnsolve
mkdir -p bench-results
cp target/release/pnsolve bench-results/pnsolve-before

# 変更後
PUYO2_BENCH_BASELINE="$PWD/bench-results/pnsolve-before" cargo bench --locked -p puyo2 --bench pnsolve
PUYO2_BENCH_BASELINE="$PWD/bench-results/pnsolve-before" PUYO2_PNSOLVE_JOBS=4 cargo bench --locked -p puyo2 --bench pnsolve -- --eight
```

盤面操作や探索単体の測定には `cargo run --release --locked -p puyo2 --example search_bench` を使います。

## Example Commands

```bash
cargo run -p puyo2 --bin pnconv -- -url 'https://ips.karou.jp/simu/pn.html?800F08J08A0EB_8161__270'
cargo run -p puyo2 --bin pnsolve -- -param '800F08J08A0EB_8161__270'
cargo run -p puyo2 --bin pnsolve2simus -- result.json
cargo run -p puyo2 --bin nazo -- -param a78 -hands rgby
cargo run -p puyo2 --bin dfield -- -param a78 -out field.png
```

## Library Use

library として使う場合は source dependency 前提です。

```toml
[dependencies]
puyo2 = { git = "https://github.com/wata-gh/puyo2", package = "puyo2" }
```

## pnconv

`ips.karou.jp/simu/pn.html?...` のクエリを `Initial Field` と `Haipuyo` に変換します。

```bash
cargo run -p puyo2 --bin pnconv -- -param '80080080oM0oM098_4141__u03'
```

出力例:

```text
Initial Field: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaececeacecececececececece
Haipuyo: gbgbgb
Condition: 6連鎖する
ConditionCode: q0=30 q1=0 q2=6
```

`jjgqqqqqqqqq_q1q1q1__u06`（問2）は URL 実装準拠で `...ecece...` 系の盤面として解釈されます。

## pnsolve

`pnsolve` は条件一致解を JSON で出力します。

```bash
cargo run -p puyo2 --bin pnsolve -- -param '800F08J08A0EB_8161__270'
cargo run -p puyo2 --bin pnsolve -- -url 'http://ips.karou.jp/simu/pn.html?jjgqqqqqqqqq_q1q1q1__u06'
```

主なオプション:

- `-url`: IPS なぞぷよ URL（`-param` より優先）
- `-param`: クエリ文字列
- `-disablechigiri`: ちぎり禁止で探索
- `-pretty=false`: 1行 JSON 出力
- `-expand-equivalent-hands`: `dedup=off` で等価手順を全深さ探索します
  - 途中の連鎖では枝を止めません
  - 条件一致解は途中手でも終端手でも出力されます

JSON フィールド:

- `input`: 入力文字列
- `initialField`: 初期盤面（Mattulwan 78 文字）
- `haipuyo`: はいぷよ列（`rgbyp`）
- `condition`: `q0/q1/q2/text`
- `status`: `ok` / `no_solution` / `search_failed`
- `error`: `status=search_failed` のときのエラー内容
- `searched`: 探索対象の手順数。通常は最終手、`-expand-equivalent-hands` では途中手も含みます。同じ盤面からの探索結果を再利用した場合も、各手順を個別に数えます。
- `elapsedMs`: 探索本体にかかった時間（ミリ秒）
- `matched`: 条件一致した解数
- `solutions[]`: 各解（`hands/chains/score/clear/initialField/finalField`）
  - `clear` は `finalField` が全消しかどうかを表します

## pnsolve2simus

`pnsolve2simus` は `pnsolve` の JSON 出力を `/simus` URL に変換します。

```bash
cargo run -p puyo2 --bin pnsolve -- -param '800F08J08A0EB_8161__270' -pretty=false \
  | cargo run -p puyo2 --bin pnsolve2simus --
```

```bash
cargo run -p puyo2 --bin pnsolve2simus -- --local result.json
```

入力は `pnsolve` の JSON object、出力は解ごとに 1 行の URL です。

## Scheduled maintenance

Dependency and Rust update automation, dry runs, credentials, limits, and recovery
are documented in [docs/maintenance.md](docs/maintenance.md). Scheduled execution
is disabled until explicitly configured. Updates create draft PRs; they never
merge or publish releases automatically.
