# 同梱している第三者のコード

| ファイル | 出所 | 版 | ライセンス |
|---|---|---|---|
| `livekit-client.umd.js` | npm `livekit-client` | 2.21.0 | Apache-2.0 |

`sha256:a77a2f4c363e93099d7c135721c9ec81d6c5bacc691796dad799222e33cbfb31`

**なぜ同梱するのか**：cobalt は自社設置を前提とし、実行時に外部へ取りに行かない
（`design/01_requirements.md` §7）。CDN から読む形にすると、閉じた網では会議だけが
使えなくなる。npm を挟まないのは、Rust の構築だけで完結させるため——UMD 版は
`window.LivekitClient` を生やすので、bundler を要さない。

**上げ方**：`design/HANDOFF.md` の「F-11 が前提とするメディアサーバ」に従い、
サーバ側の版と合わせて上げる。上げたらこの表と上のハッシュを書き換え、
`deploy/media/README.md` の確認をやり直すこと。
