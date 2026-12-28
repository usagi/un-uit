# UNUIT · U.N. User Interface Toolkit

レイアウトと入力を描画から分離した Rust の UI ツールキットです。
コアは `no_std`、外部依存なし、ヒープ確保なし。必要な機能だけを選べます。

```toml
[dependencies]
unuit = { version = "2.1", features = ["layout", "input"] }
```

## 用途に合わせて選ぶ（UNUIT 4.3 クレート・feature 一覧）

| やりたいこと | クレート | 主な feature | 主な入口 |
|---|---|---|---|
| コアの配置・入力計算（`no_std`・無依存） | `unuit` | `layout`, `input` | [src/lib.rs](src/lib.rs) |
| 検索・保存・取り消し・3D 視点の標準操作（コンパイル時に決まる・無依存） | `unuit` | `controls` | [controls::STANDARD / VIEWER](src/controls.rs) |
| 単行編集・折り返し | `unuit-line` | `edit`, `wrap` | [adapters/unuit-line/](adapters/unuit-line/) |
| 日本語禁則・省略付きテキスト組版（`cosmic-text`） | `unuit-text` | `ellipsis`, `kinsoku` | [adapters/unuit-text/](adapters/unuit-text/) |
| 単体 CPU 2D 描画・フォント・物理画素グリッド | `unuit-canvas` | `system-fonts` | [adapters/unuit-canvas/](adapters/unuit-canvas/) |
| 角丸グラデーション・発光・多角形・高速ポリライン（追加依存ゼロ） | `unuit-canvas` | `expressive` | `Canvas::rect_radii_gradient` / `polyline_alpha` / `Fonts::shrink_scratch` |
| 揃え・行数・省略つきの文字、太字・明朝の切り替え | `unuit-canvas` | `system-fonts` | `Canvas::styled_text` / `Fonts::set_role` / `Fonts::system_typeface` |
| カラー絵文字・旗・ZWJ リガチャ（Win/Linux/macOS） | `unuit-canvas` | `color-emoji` | `Fonts::add_color_fallback` / `color_emoji_status` |
| 再利用可能なノードグラフ描画・配置・操作 | `unuit-flow` | `software` | [adapters/unuit-flow/](adapters/unuit-flow/) |
| 標準操作を winit の入力から読む・変更できるキーの既定値にする | `unuit-ui` | `controls` | [controls](adapters/unuit-ui/src/controls.rs) |
| テキスト欄・フォーム・2 ペイン分割 | `unuit-ui` | `(default)`, `forms` | [adapters/unuit-ui/](adapters/unuit-ui/) |
| 画面の下端に固定した知らせの帯 | `unuit-ui` | `forms`, `routing` | [Form::notice_band](adapters/unuit-ui/src/form/guidance.rs) |
| 等高の表・行右クリック・3 状態秘密入力 | `unuit-ui` | `data`, `secret` | [Grid / GridEvent::Menu](adapters/unuit-ui/src/form/grid.rs) / [SecretEdit](adapters/unuit-ui/src/secret.rs) |
| イベントルーティング・ダイアログ・Folder/Flat タブ（分数 DPI・仕様注入） | `unuit-ui` | `routing`, `workspace` | [routing::Router](adapters/unuit-ui/src/routing.rs) / [Workspace::with_tab_sheet_spec](adapters/unuit-ui/src/workspace.rs) |
| ネイティブ窓・位置復元・常駐トレイ小窓・観測フック | `unuit-shell` | `(default)` / `--no-default-features` | [Wake / Options::{hide_on_blur, on_window_created, try_on_window_created, on_visibility_changed}](adapters/unuit-shell/src/native.rs) |
| 開いたまま左右へ広げる窓 | `unuit-shell` | `(default)` / `--no-default-features` | [WindowExtension](adapters/unuit-shell/src/native/extension.rs) |
| 画面をすべて自分で描く窓（入力欄・日本語変換・焦点・スライダー・スクロール付き） | `unuit-shell` | `stage` | [run_screen](adapters/unuit-shell/src/native/stage.rs) / [stage::Stage](adapters/unuit-ui/src/stage.rs)（窓なし） / [例](adapters/unuit-shell/examples/screen.rs) |
| 複数画面・独自描画との合成シェル・設定アプリ | `unuit-shell` | `desktop` | [shell::Desktop](adapters/unuit-shell/src/native/shell.rs) / [app::App](adapters/unuit-shell/src/app.rs) |
| 変換確定・Undo・Redo・キー割り当ての競合診断 | `unuit-ui` | `routing` | [Field::window_event](adapters/unuit-ui/src/host.rs) / [Keymap::diagnose](adapters/unuit-ui/src/form/shortcuts/keymap.rs) |
| 画面コード生成・配置推定（`[build-dependencies]`） | `unuit-workbench` | `data`, `canvas`, `live` | [adapters/unuit-workbench/](adapters/unuit-workbench/) |
| Windows Direct2D / DirectWrite 描画 | `unuit-d2d` | `widgets` | [adapters/unuit-d2d/](adapters/unuit-d2d/) |
| Linux Fontconfig 探索 | `unuit-fontconfig` | （既定） | [adapters/unuit-fontconfig/](adapters/unuit-fontconfig/) |

`unuit-canvas` と `unuit-ui` は既定 feature を空（`default = []`）とし、`expressive` / `color-emoji` / `shaping` などの任意機能は既定や `canvas` / `desktop` から自動で有効化されません。各クレートは独立 SemVer で管理し、MSRV は Rust `1.100.0` です。

Wayland では `xdg_toplevel` の `set_visible(false)` が無効なため、常駐小窓の `hide()` はネイティブサーフェスを破棄してイベントループを維持し、`show()` / `show_at()` で再生成します（`on_window_created` / `try_on_window_created` は再生成ごとに呼ばれ、`show_at()` の座標配置はコンポジター管理です）。

1.x（`unuit-field` / `unuit-desktop`）からの移行は [MIGRATION-2.0.md](MIGRATION-2.0.md)、2.x からの移行・3.0 互換表は [MIGRATION-3.0.md](MIGRATION-3.0.md)、3.x からの移行・4.0 互換表と 4.1〜4.3 の追加は [MIGRATION-4.0.md](MIGRATION-4.0.md) を参照してください。

## 動かしてみる

リポジトリー直下で次の例を実行できます。

```sh
cargo run --locked --example package_list --features layout,input
cargo run --locked --manifest-path adapters/unuit-shell/Cargo.toml --example profiles
cargo run --locked --manifest-path adapters/unuit-shell/Cargo.toml --example tray_popup -- <font.ttf>
cargo run --locked --manifest-path adapters/unuit-shell/Cargo.toml --example folder_tabs --features desktop
cargo run --locked --manifest-path adapters/unuit-shell/Cargo.toml --example screen --features stage
```

[一覧の例](examples/package_list.rs) はウィンドウを開かずに配置と入力を試せます。
[フォームの例](adapters/unuit-shell/examples/profiles.rs) は複数列の入力欄と確認画面を表示します。
後者にはデスクトップ環境と欧文・日本語フォントが必要です。GNU/Linux では標準のフォント探索に `fc-match` を使います。

## Workbench と既存画面への部分組み込み

Git リポジトリーのルートで実行します。視覚的な設計は [Workbench](adapters/unuit-shell/examples/workbench/) が入口です。

```sh
cargo run --locked --manifest-path adapters/unuit-shell/Cargo.toml --example workbench --features desktop -- --new-app viewer
cargo test --manifest-path viewer/Cargo.toml
cargo run --manifest-path viewer/Cargo.toml
```

生成先には新しいディレクトリーを指定します。SDK はローカルのパス依存です。画面は `home.unui`、表示設定は `viewer.unapp` で編集します。再ビルド時の自動生成先は Cargo の `OUT_DIR` で、手書きの `product.rs` は維持されます。
配布用のビルドでは `workbench` と `live` を無効にし、`unuit-workbench` は `[build-dependencies]` だけに置きます。`generate_live_*` は release のビルドスクリプトから呼び出すと失敗します。観測用の `live`、試験ドライバーを起動できる `tools` は開発専用です。

実窓と接続する開発時だけ、最後のコマンドに `--features workbench -- --workbench <信頼するWorkbench実行ファイルの絶対パス>` を追加します。

### 既存の画面に一部だけ組み込む

上記の `--new-app viewer` を `--export-form viewer/home.unui 1 panel.rs` に替えると、指定グループのフォームだけを新規ファイルに出力できます。`mod panel;` で読み込み、`MountedForm::new(panel::form())` を保持して、親の描画面と矩形を `paint` に渡します。必要な feature は `unuit-ui` の `forms`、表・ツリーには `data` です。

ボタンだけのグループには `--export-actions FILE.unui GROUP_ID buttons.rs` も使えます。生成物は依存のない Rust です。`ACTIONS` の順序で描画し、非表示項目は描画・当たり判定の前に除外します。押下と解放で `button.target(対象ID)` が同じ `Some` のときだけ、製品側で命令を実行します。定期的に再生成する場合は `[build-dependencies]` に `unuit-workbench` を指定し、[generate_region](adapters/unuit-workbench/src/codegen.rs) で接続を検査します。

既存の矩形も移す場合は、先頭に `UNRECT 1 基準幅 基準高 最小幅 最小高`、以降に `ID 基準辺 X Y 幅 高さ` を空白区切りで記録します。単位は親領域内の DIP です。横は左・右・伸縮・中央（L/R/X/C）、縦は上・下・伸縮・中央（T/B/Y/C）を組み合わせます。例えば `3 RT 640 20 120 36` は右上基準です。

自動推定には `unuit_ui::LayoutCapture::from_placements(parent, region.placements(), |hit| Some(hit.id))`（ID が u32 の場合）、独自描画には `LayoutCapture::new([幅, 高さ])` と `record(id, [x, y, 幅, 高さ])` を使います。同じ画面状態で基準・幅変更・高さ変更の各 `encode()?` を保存し、`--infer-layout home.unui home.unrect base.frame wide.frame tall.frame` に渡します。最小寸法は採取した各軸の最小値です。列の切替など配置規則が変わる区間は別々に採取し、未使用の寸法でも照合してください。

Workbench の `--import-layout home.unui capture.txt home.unrect` で部品に結び付け、`--layout home.unui home.unrect` でドラッグ編集します。保存した新しい版を `--export-layout home.unui workbench_form_000001.unrect geometry.rs` または `codegen::generate_layout` に渡します。生成した `geometry::bounds(id, 幅, 高さ)` の結果を描画と入力で共有し、未移行の ID は親で配置します。

## ライセンス

> この配布物に含まれる UNUIT のコード、関連文書、標準テーマは、同梱の MIT License に従って利用できます。商用利用、改変、再配布も可能です。本ソフトウェアの複製物または実質的な部分には、著作権表示と許諾表示を含めてください。別管理の公式アートワークやロゴは本配布物に含まれていません。UNUIT の利用は USAGI.NETWORK による認定や推薦を示すものではありません。

[MIT License](LICENSE) · 任意の [unuit-fontconfig](adapters/unuit-fontconfig/) を利用する場合は[第三者表示](adapters/unuit-fontconfig/THIRD_PARTY_NOTICES.txt)も参照してください。
