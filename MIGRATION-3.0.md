# UN-UIT 2.x → 3.0.0 移行ガイド

`UN-UIT 3.0.0` は、`2.x` 系で段階的に維持していた互換負債を解消する計画的なメジャー更新です。独立 SemVer の方針により、**破壊的変更のある `unuit-ui` と `unuit-shell` のみを `3.0.0` に更新**し、Tier 0/1 ほか残り 8 クレートは据え置いています。

## 1. 互換表（3.0.0 時点）

| クレート | 版 | 互換性 |
|---|---|---|
| `unuit` | `2.0.0` | 無変更 |
| `unuit-line` | `2.0.0` | 無変更 |
| `unuit-canvas` | `2.3.0` | 無変更（`unuit-ui 3.0` の `canvas` feature 有効時・`unuit-shell 3.0` は `^2.3.0`［`>=2.3.0, <3.0.0`］を要求） |
| `unuit-text` | `2.0.0` | 無変更 |
| `unuit-flow` | `2.0.0` | 無変更 |
| `unuit-workbench` | `2.0.0` | 無変更 |
| `unuit-d2d` | `2.0.0` | 無変更 |
| `unuit-fontconfig` | `2.0.0` | 無変更 |
| `unuit-ui` | **`3.0.0`** | **破壊的変更あり（旧内部ブリッジ 30 本削除、`ClipboardError` 導入）** |
| `unuit-shell` | **`3.0.0`** | **破壊的変更あり（`Event`/`Signal` `#[non_exhaustive]`、`ClipboardError`）** |

**MSRV**: Rust `1.100.0`。`unuit-ui 3.0` と `unuit-shell 3.0` は必ず同時に更新してください（`unuit-shell 2.x` × `unuit-ui 3.0` は非互換）。

---

## 2. 主な破壊的変更と Before / After

### (1) 旧内部ブリッジ 30 本の削除（`unuit-ui`）

`2.2.x`〜`2.3.0` で `#[doc(hidden)] #[deprecated]` として維持していた `Form` / `Item` / `Router` / `DialogHost` の内部転送メソッド 30 本を削除し、`pub(crate)` へ戻しました（`unuit-shell 3.0` は `unuit_ui::__shell` 経由で接続します）。通常の公開 API 利用者への影響はありません。

### (2) `Event` / `Signal` の `#[non_exhaustive]` 化（`unuit-shell`）

ホストからアプリへ通知する enum に `#[non_exhaustive]` を付与しました。アプリから返す `Response` / `Effect` は従来どおり網羅マッチできます。

```rust
// Before (2.x)
match event {
    Event::Ready(wake) => { /* ... */ }
    Event::Refresh => {}
    Event::Input(out) => { /* ... */ }
    Event::Shortcut(_, _) => {}
    Event::Rejected(err) => eprintln!("{err:?}"),
    Event::CloseRequested => return Response::Exit(()),
}

// After (3.0)
match event {
    Event::Ready(wake) => { /* ... */ }
    Event::CloseRequested => return Response::Exit(()),
    _ => {} // 将来のバリアント追加を非破壊で受け入れる
}
```

`unuit_shell::shell::Signal` も同様に `_ => Effect::Keep` 等のワイルドカードアームを追加してください。

### (3) `ClipboardError` による `arboard::Error` 露出の解消（`unuit-ui` / `unuit-shell`）

`SystemClipboard::Failure` と `Event::Rejected(Failure<ClipboardError>)` のエラー型を、不透明な `ClipboardError`（`Debug` / `Display` / `std::error::Error` 実装、`source()` は `None` で実行時の `arboard::Error` 露出も防止）へ置換しました。`unuit-shell` から `arboard` 直接依存も削除しています。

```rust
// Before (2.x)
fn on_rejected(err: unuit_ui::Failure<arboard::Error>) { /* ... */ }

// After (3.0)
fn on_rejected(err: unuit_ui::Failure<unuit_shell::ClipboardError>) {
    // または unuit_ui::ClipboardError
    if let unuit_ui::Failure::Clipboard(e) = err {
        eprintln!("clipboard error: {e}");
    }
}
```

---

## 3. 外部型露出ポリシー（3.0 以降）

- **隠蔽する外部型**: クリップボードバックエンド（`arboard`）等の内部エラー型は不透明なラッパー型で包みます。
- **意図的に露出する外部型**: `Options::on_window_created` / `try_on_window_created` は `&winit::window::Window` をそのまま渡します（`HasWindowHandle` 経由で OS 固有設定を利用側で安全に適用し、`unuit-shell` 内の `#![forbid(unsafe_code)]` を維持するため）。

## 4. `Surface::clipped` の契約

`Surface::clipped` の型レベル分離は見送り、現行の `Result<R, Error>` 契約を維持します。スクロール領域および `TabStyle::Folder` タブ描画には `clipped` 実装が必須です（既定実装は `Err(Error::InvalidMetric)`）。
