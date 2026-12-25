# UNUIT 1.x → 2.0 移行ガイド

UNUIT 2.0 では、最小構成（Tier 0/1）からリッチなデスクトップ GUI まで、用途に応じて不要な依存や常駐処理を持ち込まないよう、クレートと feature を責務ごとに分離しました。

既存の `1.x` 系クレートは crates.io にそのまま残るため、利用側のペースで段階的に移行できます。

## 1. クレート対応表（1.x → 2.0）

| 1.x クレート | 2.0 での移行先 | 役割 |
|---|---|---|
| `unuit` | `unuit` | コア配置・入力・テーマ（`no_std`・無依存） |
| `unuit-line` | `unuit-line` | 単行編集・折り返し |
| `unuit-field`（描画・フォント） | [`unuit-canvas`](adapters/unuit-canvas/) | 単体 CPU 2D 描画・フォント・絵文字・シェーピング |
| `unuit-field`（部品・フォーム・表・ルーティング） | [`unuit-ui`](adapters/unuit-ui/) | テキスト欄・フォーム・表・ダイアログ・ワークスペース |
| `unuit-field`（ネイティブ窓・シェル・`app`） | [`unuit-shell`](adapters/unuit-shell/) | 単一窓・複数ペインデスクトップシェル・`App` |
| `unuit-field`（`codegen` / `flow_codegen`） | [`unuit-workbench`](adapters/unuit-workbench/) | 画面コード生成・配置推定（`[build-dependencies]` 用） |
| `unuit-desktop`（`TextEngine` / 禁則 / 省略） | [`unuit-text`](adapters/unuit-text/) | `cosmic-text` ベースの整形・省略・日本語禁則 |
| `unuit-desktop`（窓ホスト / `PixelGrid`） | [`unuit-shell`](adapters/unuit-shell/) + `PixelGrid` | デスクトップ窓ホストを `unuit-shell` に一本化 |
| `unuit-d2d` | `unuit-d2d` | Windows Direct2D / DirectWrite 描画 |
| `unuit-fontconfig` | `unuit-fontconfig` | Linux Fontconfig フォント探索 |

> **`unuit-desktop` の統合について**
>
> 1.x の `unuit-desktop` は「テキスト組版エンジン」と「もう 1 つのネイティブ窓ホスト」を同一クレートに同居させていました。2.0 では単一の情報源（Single Source of Truth）を保つため、組版・禁則を [`unuit-text`](adapters/unuit-text/) へ、物理画素グリッド `PixelGrid` を [`unuit-canvas`](adapters/unuit-canvas/)（および `unuit-shell` 再公開）へ、ネイティブ窓ホストを [`unuit-shell`](adapters/unuit-shell/) へ統合しました。

## 2. `unuit-field` 1.x feature → 2.0 対応表

`unuit-field` の 34 個の feature を、目的別の明確な feature に整理しました。

| 1.x (`unuit-field`) | 2.0 クレート | 2.0 feature |
|---|---|---|
| `(default)` | `unuit-ui` | `(default)`（`unuit-line` のみ） |
| `clipboard` | `unuit-ui` | `clipboard` |
| `declarative`, `standard`, `numeric`, `commands`, `jobs` | `unuit-ui` | `forms` |
| `data` | `unuit-ui`（または `unuit-shell`） | `data` |
| `secret` | `unuit-ui`（または `unuit-shell`） | `secret` |
| `i18n`, `i18n-toml` | `unuit-ui`（または `unuit-shell`） | `i18n`, `i18n-toml` |
| `winit`, `routing`, `guidance`, `shortcuts`, `keymap`, `command-ui`, `palette`, `settings` | `unuit-ui` | `routing` |
| `workspace`, `menu-bar`, `studio`, `binding` | `unuit-ui` | `workspace` |
| `software` | `unuit-canvas` / `unuit-ui` | `(default)` / `canvas` |
| `system-fonts` | `unuit-canvas` / `unuit-ui` / `unuit-shell` | `system-fonts` |
| `expressive` | `unuit-canvas` / `unuit-ui` / `unuit-shell` | `expressive` |
| `color-emoji` | `unuit-canvas` / `unuit-ui` / `unuit-shell` | `color-emoji` |
| `shaping` | `unuit-canvas` / `unuit-ui` / `unuit-shell` | `shaping` |
| `native` | `unuit-shell` | `--no-default-features`（`system-fonts` 無し）または既定 |
| `shell`, `app` | `unuit-shell` | `desktop` |
| `repeat`, `live` | `unuit-shell` | `repeat`, `live` |
| `codegen` | `unuit-workbench` | `data`（`[build-dependencies]` に配置） |

任意 feature の `expressive` / `color-emoji` / `shaping` は、引き続き既定や `desktop` / `canvas` から自動で有効化されません。

## 3. 用途別 Before / After 例

### (a) CPU 2D 描画・カラー絵文字のみ（窓・ウィジェット不要）

Before:

```toml
[dependencies]
unuit-field = { version = "1.4", features = ["software", "system-fonts", "color-emoji"] }
```

```rust
use unuit_field::software::{Canvas, Fonts};
```

After:

```toml
[dependencies]
unuit-canvas = { version = "2.0", features = ["system-fonts", "color-emoji"] }
```

```rust
use unuit_canvas::{Canvas, Fonts};
```

### (b) フォーム・表・ワークスペース・ルーティング（自前イベントループ）

Before:

```toml
[dependencies]
unuit-field = { version = "1.4", features = ["standard", "data", "workspace", "software"] }
```

```rust
use unuit_field::{Form, Grid, workspace::Workspace, software::Canvas};
```

After:

```toml
[dependencies]
unuit-ui = { version = "2.0", features = ["data", "workspace", "canvas"] }
```

```rust
use unuit_ui::{Form, Grid, workspace::Workspace, software::Canvas};
```

### (c) ネイティブ単一窓・複数ペインデスクトップアプリ

Before:

```toml
[dependencies]
unuit-field = { version = "1.4", features = ["shell", "data"] }
```

```rust
use unuit_field::{
    native::{Options, run_system, shell::Desktop},
    software::Canvas,
    Form,
};
```

After:

```toml
[dependencies]
unuit-shell = { version = "2.0", features = ["desktop"] }
unuit-ui = { version = "2.0", features = ["forms", "data"] }
```

```rust
use unuit_shell::{Options, PixelGrid, run_system, shell::Desktop};
use unuit_ui::{Form, software::Canvas};
```

### (d) 日本語禁則・省略付きテキスト組版（`unuit-desktop` から移行）

Before:

```toml
[dependencies]
unuit-desktop = { version = "1.x", default-features = false, features = ["ellipsis", "kinsoku"] }
```

```rust
use unuit_desktop::{TextCache, TextEngine, TextMode, TextStyle};
```

After:

```toml
[dependencies]
unuit-text = { version = "2.0", features = ["ellipsis", "kinsoku"] }
```

```rust
use unuit_text::{TextCache, TextEngine, TextMode, TextStyle};
```

`unuit-desktop` の単一窓ホスト機能を使っていた場合は `unuit-shell` へ移行してください。物理画素グリッド合わせの `PixelGrid` は `unuit_canvas::PixelGrid` および `unuit_shell::PixelGrid` で提供されます。

### (e) Workbench コード生成（`build.rs`）

Before:

```toml
[build-dependencies]
unuit-field = { version = "1.4", features = ["codegen"] }
```

```rust
unuit_field::codegen::generate_application("viewer.unapp").unwrap();
```

After:

```toml
[build-dependencies]
unuit-workbench = { version = "2.0", features = ["data", "canvas"] }
```

```rust
unuit_workbench::codegen::generate_application("viewer.unapp").unwrap();
```

`flow_codegen` および `PictureCanvas` も `unuit_workbench` から直接インポートします。

## 4. 主な API 配置変更・追加

| API | 2.0 での配置 |
|---|---|
| `SplitRule`（`Horizontal` / `Stack(u16)` / `Fold(u16)`） | `unuit::layout::SplitRule`（`unuit-ui` でも再公開） |
| `PixelGrid`（共有辺 DPI スナップ） | `unuit_canvas::PixelGrid`（`unuit-shell` / `unuit_ui::software` でも再公開） |
| `Wake::bring_to_front()` / `ReplyTo::bring_to_front()` | `unuit_shell::{Wake, shell::ReplyTo}` |
| `Tone::Unverified` | `unuit::widgets::Tone::Unverified` |
| `Column::min_width` | `unuit_ui::Column` |
| `Catalog::apply_gate` / `apply_gate_checked` / `actions` | `unuit_ui::commands::Catalog` |
| `Fonts::color_emoji_status()` / `ColorEmojiStatus` | `unuit_canvas::{Fonts, ColorEmojiStatus}` |
| `Host<K>` | `unuit_shell::Host<K>` |
