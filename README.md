# UNUIT · U.N. User Interface Toolkit

レイアウトと入力を描画から分離した Rust の UI ツールキットです。
コアは `no_std`、外部依存なし、ヒープ確保なし。必要な機能だけを選べます。

```toml
[dependencies]
unuit = { version = "1.0", features = ["layout", "input"] }
```

## 動かしてみる

リポジトリー直下で次の例を実行できます。

```sh
cargo run --locked --example package_list --features layout,input
cargo run --locked --manifest-path adapters/unuit-field/Cargo.toml --features native,system-fonts --example profiles
```

[一覧の例](examples/package_list.rs) はウィンドウを開かずに配置と入力を試せます。
[フォームの例](adapters/unuit-field/examples/profiles.rs) は複数列の入力欄と確認画面を表示します。
後者にはデスクトップ環境と欧文・日本語フォントが必要です。GNU/Linux では標準のフォント探索に `fc-match` を使います。

## 表示言語を切り替える

```toml
[dependencies]
unuit-field = { version = "1.1", features = ["i18n-toml"] }
```

[Catalog](adapters/unuit-field/src/i18n.rs) に既定文を登録し、起動時に `load_dir` で利用者の辞書を読み込めます。例えば `fr-FR.toml` に `nav.open = "Ouvrir"` を置くと、登録済みの `nav.open` をフランス語で表示できます。既存言語の部分的な変更も可能です。未知のキーや変数の不一致があるファイルは全体を拒否し、理由を `Report::rejected` に返します。

言語の列挙には `locales`、OS言語と使える書体に応じた選択には `resolve` を使います。選択の保存先はアプリケーションで決めます。組み込み辞書だけなら `i18n` を選ぶとTOMLの依存は増えません。

## Workbench からアプリを作る

```sh
cargo run --locked --manifest-path adapters/unuit-field/Cargo.toml --example workbench --features shell,data -- --new-app viewer
cargo test --manifest-path viewer/Cargo.toml
cargo run --manifest-path viewer/Cargo.toml
```

生成先には新しいディレクトリーを指定します。SDK はローカルのパス依存です。画面は `home.unui`、表示設定は `viewer.unapp` で編集します。再ビルド時の自動生成先は Cargo の `OUT_DIR` で、手書きの `product.rs` は維持されます。
実窓と接続する開発時だけ、最後のコマンドに `--features workbench -- --workbench <信頼するWorkbench実行ファイルの絶対パス>` を追加します。

### 既存の画面に一部だけ組み込む

上記の `--new-app viewer` を `--export-form viewer/home.unui 1 panel.rs` に替えると、指定グループのフォームだけを新規ファイルに出力できます。`mod panel;` で読み込み、`MountedForm::new(panel::form())` を保持して、親の描画面と矩形を `paint` に渡します。必要な feature は `standard`、表・ツリーには `data`、数値には `numeric` です。

ボタンだけのグループには `--export-actions FILE.unui GROUP_ID buttons.rs` も使えます。生成物は依存のない Rust です。`ACTIONS` の順序で描画し、非表示項目は描画・当たり判定の前に除外します。押下と解放で `button.target(対象ID)` が同じ `Some` のときだけ、製品側で命令を実行します。定期的に再生成する場合はビルド依存に `codegen` を指定し、[generate_region](adapters/unuit-field/src/codegen.rs) で接続を検査します。

既存の矩形も移す場合は、先頭に `UNRECT 1 基準幅 基準高 最小幅 最小高`、以降に `ID 基準辺 X Y 幅 高さ` を空白区切りで記録します。単位は親領域内の DIP です。横は左・右・伸縮・中央（L/R/X/C）、縦は上・下・伸縮・中央（T/B/Y/C）を組み合わせます。例えば `3 RT 640 20 120 36` は右上基準です。

自動推定には `unuit_field::LayoutCapture::from_placements(parent, region.placements(), |hit| Some(hit.id))`（ID が u32 の場合）、独自描画には `LayoutCapture::new([幅, 高さ])` と `record(id, [x, y, 幅, 高さ])` を使います。同じ画面状態で基準・幅変更・高さ変更の各 `encode()?` を保存し、`--infer-layout home.unui home.unrect base.frame wide.frame tall.frame` に渡します。最小寸法は採取した各軸の最小値です。列の切替など配置規則が変わる区間は別々に採取し、未使用の寸法でも照合してください。

Workbench の `--import-layout home.unui capture.txt home.unrect` で部品に結び付け、`--layout home.unui home.unrect` でドラッグ編集します。保存した新しい版を `--export-layout home.unui workbench_form_000001.unrect geometry.rs` または `codegen::generate_layout` に渡します。生成した `geometry::bounds(id, 幅, 高さ)` の結果を描画と入力で共有し、未移行の ID は親で配置します。

## 用途に合わせて選ぶ

- 単一のフォームは [Form::build と native::run_system](adapters/unuit-field/src/native.rs) で起動できます。自前のフォントには同じフォームを `native::run` に渡します。
- 設定画面は [App](adapters/unuit-field/src/app.rs)、複数の画面や独自描画との組み合わせは [Page::stage と Desktop](adapters/unuit-field/src/native/shell.rs)、視覚的な設計は [Workbench](adapters/unuit-field/examples/workbench/) が入口です。
- イベントループをアプリが管理する場合は [Router](adapters/unuit-field/src/routing.rs) と `Form::paint_all` で同じフォームを組み込めます。
- 既存の描画器に組み込むときは [コア](src/lib.rs) の配置と入力、[unuit-line](adapters/unuit-line/) の単行編集や折り返しを個別に使えます。
- 文字組みと描画には [unuit-desktop](adapters/unuit-desktop/)、Windows の Direct2D と DirectWrite には [unuit-d2d](adapters/unuit-d2d/) があります。

## ライセンス

> この配布物に含まれる UNUIT のコード、関連文書、標準テーマは、同梱の MIT License に従って利用できます。商用利用、改変、再配布も可能です。本ソフトウェアの複製物または実質的な部分には、著作権表示と許諾表示を含めてください。別管理の公式アートワークやロゴは本配布物に含まれていません。UNUIT の利用は USAGI.NETWORK による認定や推薦を示すものではありません。

[MIT License](LICENSE) · 任意の [unuit-fontconfig](adapters/unuit-fontconfig/) を利用する場合は[第三者表示](adapters/unuit-fontconfig/THIRD_PARTY_NOTICES.txt)も参照してください。
