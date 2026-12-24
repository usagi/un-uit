# unuit-fontconfig

GNU/Linux 用の任意アダプター。MIT。配布時はリポジトリーの LICENSE と THIRD_PARTY_NOTICES.txt を参照。OS の libfontconfig.so.1 とフォントは同梱しない。

Linux 限定の依存に追加し、`unuit-canvas`（または `unuit-ui` / `unuit-shell`）の `system-fonts` 機能と組み合わせて使う。

```rust
let fonts = unuit_canvas::Fonts::with_fontconfig(unuit_fontconfig::resolve)?;
```

システムの設定を適用し、ファイルパスとフェイス番号を返す。ライブラリーやシンボルの解決に失敗した場合だけ fc-match を起動する。両方とも使えない場合は双方の原因を返す。完全欠落時は fc-match 自体も動かないことがある。製品でフォントを用意できる場合は Fonts::new と add_fallback を利用できる。従来経路に戻すには Fonts::system() を使用し、この依存を外す。

検証は cargo test --locked と、Fontconfig・fc-match を導入した環境で cargo test --locked -- --ignored。
