# UN-UIT 3.x → 4.0.0 移行ガイド

保守が終了した `ttf-parser` と `rustybuzz` を、保守されている `read-fonts` と `harfrust` に置き換えました。文字の形と速さはほぼ変わりません（2.3.1 以前の `unuit-canvas` から上げると、和文の縦位置が少し変わります。1 節を参照）。フォントの部品を公開 API の外に隠したので、今後の置き換えでは互換性を保てます。

あわせて、流れ図の操作と一覧の「決定」の API を改め、文字組み・窓・画像の機能を足しました。

## 1. 互換表（4.0.0 時点）

| クレート | 版 | 変更 |
|---|---|---|
| `unuit-canvas` | **`3.0.0`** | フォントと文字の並びの API。書式つきの文字、画像の縮小 |
| `unuit-ui` / `unuit-shell` | **`4.0.0`** | 一覧の決定、窓の拡張。公開 API に `unuit-canvas` の型を含む |
| `unuit-flow` | **`3.0.0`** | 道具・グループの移動・選択の API |
| `unuit-workbench` | **`3.0.0`** | 公開 API に `unuit-canvas` の型を含むため |
| `unuit-text` | `2.1.0` | API の変更なし。`cosmic-text` 0.19 に更新 |
| `unuit-line` | `2.1.0` | `Plan::wrapped`（行数の上限つきの折り返し）を追加 |
| `unuit` / `unuit-d2d` / `unuit-fontconfig` | `2.0.0` | 無変更 |

**MSRV** は Rust `1.100.0` のままです。`unuit-canvas`・`unuit-ui`・`unuit-shell` は同時に更新してください。

**`unuit-canvas` 2.3.1 以前から上げる場合**、和文などの代替書体の文字が 1〜2 画素ほど上下に動きます。2.3.2（UN-UIT 3.1.1）で、代替書体も先頭の書体の基準線にそろえたためです。高さを決め打ちして文字を縦中央に置いている所を確かめ、画像を比べる試験は見本を作り直してください。

**2.x から直接上げる場合**は、先に [MIGRATION-3.0.md](MIGRATION-3.0.md) の変更を当ててから、このガイドを読んでください。版は一度に 4.0 へ上げて構いません。

## 2. `FontArc::try_from_vec` だけを使う場合

コードの変更は不要です。版だけを上げてください。

## 3. `ab_glyph` を直接使っていた場合

`FontArc` は `ab_glyph` の型ではなく `unuit-canvas` の型になりました。依存から `ab_glyph` を外し、次のように置き換えます。

```rust
// Before (3.x)
let mut font = ab_glyph::FontVec::try_from_vec_and_index(data, index)?;
font.set_variation(b"wght", 600.);
fonts.add_fallback(font.into());

// After (4.0)
let font = FontArc::try_from_vec_and_index(data, index)?;
fonts.add_fallback(font.with_variations(&[("wght", 600.)]));
```

| 3.x | 4.0 |
|---|---|
| `font.glyph_id(c).0` | `font.glyph_id(c)`（`u16`。文字がなければ 0） |
| `font.as_scaled(..).h_advance(id)` | `font.advance(id, size)` |
| `Fonts::char_advance(c, size, natural)` | `Fonts::char_advance(c, size)` |
| `Fonts::scaled_face_for` と `Canvas::blend_outlined` | `Canvas::turned_char(c, size, at, [cos, sin], ink)` |

`FontArc::advance` と `Fonts::char_advance` は、渡した `size` と同じ単位で幅を返します。`Canvas` の描画と `TextStyle` の長さは論理単位なので、倍率を掛けずに渡します。`Canvas::turned_char` だけは、大きさも位置も物理画素で指定します。

## 4. `shaping` を使う場合

フォントの生データの代わりに `FontArc` を渡します。`ShapedLine` と `ShapedParagraph` の寿命引数はなくなりました。

```rust
// Before (3.x)
let line = ShapedLine::with_fallbacks(&[(latin, 0), (japanese, 0)], text, 22.)?;

// After (4.0)
let line = ShapedLine::with_fallbacks(&[latin, japanese], text, 22.)?;
```

## 5. 一覧の「選んだ」と「決めた」

一覧と表で、選んである行をもう一度クリック（0.5 秒以内）するか Enter を押すと、`Outcome::Decided { list, row }` が届きます。別の行を選んだ時は、これまでどおり `Changed` です。

- `Outcome` は `#[non_exhaustive]` になりました。すべての場合を書いた `match` には `_ => {}` を足します。
- ボタンや編集欄のある表と `grid` で、選んである行の Enter は `Changed` ではなく `Decided` になりました。複数選択はそのまま残ります。
- コマンドパレットの一覧で押した Enter は `Submit` ではなく `Decided` です。`Palette::input` に渡していれば変更は不要です。
- 2 回のクリックの間にフォームを作り直すと、2 回目は 1 回目として数えます。

## 6. `unuit-flow`

```rust
// Before (2.x)
for (bounds, label) in ctrl.hud_buttons(rect) { /* "Fit" などの文字で見分ける */ }
ctrl.selected_nodes = vec![id];
FlowCommand::CommitGroupMove { group_id, dx, dy } => { /* 全員の位置を計算する */ }

// After (3.0)
ctrl.set_hud_label(HudTool::Fit, "全体");
for b in ctrl.hud_buttons(rect) { /* b.tool, b.bounds, b.label, b.on */ }
ctrl.select_nodes([id]);
FlowCommand::CommitGroupMove { group_id, moves } => { /* moves は全員の新しい位置 */ }
```

- 道具を描かない時は `ctrl.hud_visible = false` にします。自前のボタンからは `use_tool` を呼びます。
- 選択は `selected_nodes()`・`selected_edges()`・`selected_group()` で読み、`select_nodes`・`select_edges`・`select_group`・`clear_selection` で変えます。どれか一種類を選ぶと、ほかの種類の選択は外れます。
- `prune_selection` は、文書から消えたものを選択から外します。
- `FlowCommand` は `#[non_exhaustive]` になりました。

## 7. 追加した機能

- **書式つきの文字**：`Canvas::styled_text` と `TextStyle`。揃え、最大行数、末尾か中央の省略をまとめて指定します。大きさは `Fonts::text_extent` で測れます。幅を限らない時は `f32::INFINITY` を渡します。型はすべて `unuit_ui::software` からも使えます。
- **フォントの役割**：`Fonts::set_role` で太字と見出しの書体を一つの `Fonts` に入れ、描く時に `FontRole` で選びます。`Fonts::system_typeface` は、太字と明朝を OS から選びます。
- **画像の縮小**：`shrink_rgba` は、大きく縮めても粗くなりません。
- **窓の拡張**：`WindowExtension` は、開いたままの窓を左右へ広げます。反対側の端は動きません。画面の端では逆側へ広げます。Wayland では常に右へ広げます。
- **多角形**：`polygon_alpha` が速くなりました。結果は同じです。

## 8. 依存と容量

- 依存クレートは増えます。`unuit-canvas` の既定構成は 9 から 23 になり、そのうち 8 は組み立て時だけ使います。
- 実行ファイルは、小さなアプリで約 0.1 MB、実際のアプリ 2 本で約 0.2 MB 増えました。
- `unuit-text` には、`cosmic-text` が使う `fontdb` を通じて `ttf-parser` が残ります。

## 9. 4.1 で追加した機能

`unuit-canvas` 3.1.0、`unuit-ui` と `unuit-shell` 4.1.0 です。ほかのクレートは変わりません。追加だけなので、4.0 のコードはそのまま使えます。

- **自分で描く画面**：`unuit-shell` の `stage` を有効にして、`run_screen` に `Screen` を渡します。描きながら `Frame::press`、`slider`、`scroll`、`field` で操作できる場所を登録すると、焦点移動、重なり、スクロール、文字の入力と日本語変換を引き受け、結果を `Signal` で知らせます。窓を自分で持つ場合は、`unuit-ui` の `stage` にある `Stage` だけを使えます。例は [screen.rs](adapters/unuit-shell/examples/screen.rs) です。
- **選んで写せる文字**：`Frame::selectable` は、幅で折り返した文章を描き、使った高さを返します。
- **窓の位置の復元**：`Options::restore` に、前回 `on_placement_exit` で受け取った `WindowPlacement` を渡します。位置が今の画面の外なら、位置だけ OS に任せます。
- **知らせの帯**：`Form::notice_band(true)` で、`Form::notice` を画面の下端に固定します。知らせがない間も場所を空けておきます。`Form::scrollable` を使う時は、高さから `Form::reserved_height` を引きます。
- **描画の下請け**：`Canvas::inside` と `reborrow` は、描画先を値として渡せる形で返します。`Canvas::text_extent` は、描いている途中で文字の大きさを測ります。

直した不具合：

- 左右に割った `Workspace` の仕切り線が、知らせと説明の行を貫かなくなりました。
- 区画の中のフォームで知らせや説明を使っても、描画に失敗しなくなりました。

## 10. 4.2 で追加した機能

`unuit` 2.1.0 と `unuit-ui` 4.2.0 です。ほかのクレートは変わりません。追加だけなので、4.1 のコードはそのまま使えます。

- **標準の操作**：`unuit` の `controls` を有効にすると、検索、保存、取り消し、3D 視点などの標準の割り当て `STANDARD` を使えます。左ボタンをほかに使わない 3D 画面には `VIEWER` があります。どちらも `const` で、追加の依存も常駐処理もありません。

  ```rust
  use unuit::controls::*;
  const CONTROLS: Controls = STANDARD
      .pick(&[Act::Find, Act::Save, Act::View(View::Orbit), Act::View(View::Pan)])
      .without(Input::drag(Button::Middle), "中ボタンは線の作図に使う");
  ```

  表は必ず `const` に置いてください。同じ入力に二つの意味を割り当てたり、理由なしに標準から外したりすると、コンパイルエラーになります。標準から外れた所は `departures` で一覧にできます。
- **キーの行き先**：`Controls::key` は、日本語変換中、入力欄、アプリのどこがキーを受けるかを決めます。入力欄が受ける分は `Target::Field(Edit)` で返ります。
- **3D 視点のドラッグ**：`Pointer` は、ボタンの上げ下げと移動を、回転、平行移動、視点の初期化に変えます。間に動かした2度押しは、初期化になりません。位置は論理ピクセルで渡します。
- **winit からの読み替え**：`unuit-ui` の `controls` にある `key` と `drag` は、winit の入力を標準の入力に変えます。`chord` は、利用者が変更できるショートカットの既定値を作ります。

標準は既定値です。利用者が変えたキーは、これまでどおりアプリの設定を優先してください。ほかのアプリにも効くホットキーは対象外です。

## 11. 4.3 で追加した機能と移行時の注意

更新するのは `unuit-ui` 4.3.0、`unuit-shell` 4.3.0、`unuit-workbench` 3.1.0 です。コアは 2.1.0 のままです。`unuit-ui` だけを使う製品に Shell や Workbench は不要です。

### キーを二重に処理しない

`unuit-ui` の `routing` で個別の入力欄を扱う場合、フォーカスがある欄の `Field::window_event` にキーの押下と解放、IME、フォーカス喪失を渡します。同じイベントを `keyboard` や `ime` に再送しないでください。`Reply::Forward` だけを後続のショートカットへ渡し、`Submit` は製品側で確定の可否を判断します。`Changed` は検索結果の更新などに使います。未確定文字列やキャレットの表示は値が変わらないときも更新します。

IME 確定に使った Enter がアプリにも届く場合に備え、既定の `ImeEnter::MayEcho` はキーを離すまで送信を抑えます。確定キーを IME が消費することを確認済みの入力経路では、変換開始前に `set_ime_enter(ImeEnter::ConsumedByIme)` を指定できます。OS 名だけで決めず実際の配送順で確認してください。

フォームでは `Form::intent` に `Intent::Escape`、`Undo`、`Redo`、`Tab`、`Invoke` を渡せます。モーダル表示中は最前面を対象にし、背後に同じ入力を再送しません。`Keymap::diagnose` では、製品が実際に持つ操作経路と使用中のキー配列を指定します。既存の割り当ては自動で変更しません。

### 開発用の接続を分ける

配布用は `unuit-workbench` をビルド時だけ使い、`generate_application`、`generate_binary` などで生成してください。Cargo の release ビルドスクリプトから `generate_live_*` を呼ぶとエラーになります。これまで常にライブ生成していた場合は、開発機能を明示的に選んだときだけ呼ぶよう変更してください。

- `unuit-shell` の `live` を有効にした開発用ホストでは、`Desktop::observe` で複数の窓を追跡できます。受動窓は対象外です。窓の世代・モーダル・ペイン・IME のため、観測用の ID は `u32::MAX - 3` から `u32::MAX` を避けます。
- Git 版の Workbench で `--watch FILE` は実行中の観測、`--timeline FILE` は編集と再生、`--batch DIR OUT` は一括回帰試験です。試験用ドライバーは `tools` で有効になります。信頼できる隔離環境でのみ実行し、操作には許可した ID だけを使います。
- 画像比較は `--frames` を指定した場合だけ行います。機密欄を取得前に遮蔽し、フォントと倍率を揃えた基準画面を別に保管してください。ログに本文や個人情報を含めないでください。

更新を戻す場合は、移行前のホストコード、マニフェスト、ロックファイルを一緒に復元し、生成し直します。製品の設定形式を一括変更する必要はありません。
