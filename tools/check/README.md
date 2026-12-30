# 画面を機械的に確かめるスクリプト

実機確認（`design/HANDOFF.md` の「実機で通した」）に使っている Node のスクリプト。
Windows の Edge を headless で起動し、CDP で操作する。**試験ではない**——
サーバを立てた状態で人が押す操作を代わりに押し、結果を標準エラーに1行ずつ出す。

## 前提

- Node 22（`fetch`・`WebSocket` を内蔵で使う）。依存パッケージは無い。
- Microsoft Edge（`C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe`）。
- 動いている cobalt（既定 `http://127.0.0.1:3100`。`--base` で変える）。
- 既定の出力先は `D:/tmp/cobalt-check/shots-*`（画面写真）。`--shots` で変える。

## 使い方

```
node tools/check/<script>.mjs --base http://127.0.0.1:3000 --email <管理者> --password <…> [個別の引数]
```

| スクリプト | 見るもの | 主な引数 |
|---|---|---|
| `mobile-check.mjs` | スマホ幅で全画面を開き、横はみ出しと崩れを見る | `--email` `--password` |
| `chat-flip.mjs` | /storage → /chat の順で開いたときにスペース一覧が消えないか | 同上 |
| `flow-check.mjs` | F-90〜F-93 の作成・編集・確定・提出 | 同上 |
| `approval-check.mjs` | 組織・部署・申請者・承認者を作り、承認・差し戻し・出し直しを通す | 同上（利用者は自分で作る） |
| `dup-check.mjs` | 申請の「複製して出し直す」（E-19-09） | `--email` `--password`（提出済みの申請を持つ人） |
| `attach-check.mjs` | 課題と申請の添付（E-17-05／06、`attachment` 項目） | `--email` `--password` `--a-email` `--a-password` `--b-email` `--b-password` `--org` `--file` |
| `mail-attach-check.mjs` | メールの添付送信（作成画面から 300MB まで） | `--email` `--password` |
| `body-limit-check.mjs` | 2MB 超のアップロードがストレージとチャットで通るか | 同上 |
| `overtime-fill.mjs` | 残業超過の通知（E-18-11）のために勤怠を埋める | 同上 |
| `sso-check.mjs` | SSO（OIDC）ログイン：設定→初回ログインで結び付け→2回目→未登録→「連携済み」。発行者は `deploy/dev-sso`（Dex） | `--email` `--password` `--issuer` `--client` `--secret` `--sso-user` `--sso-pass` `--stranger` `--org` |
| `push-check.mjs` | ブラウザプッシュ：鍵の表示→この端末で受け取る→解除→再登録→承認で配信→サービスワーカーの通知 | `--email` `--password` `--a-email` `--a-password` `--b-email` `--b-password` |
| `meeting-check.mjs` | Web会議：作成→ロビー→入室→ゲストの要求と許可→録画→退出。LiveKit（`deploy/media`）が要る | `--email` `--password` `--guest-email` `--guest-password` `--rec-exchange` `--rec-egress` |

スクリプトの中のパスワードらしき文字列（`Check-A-<時刻>-Passw0rd` など）は、
そのスクリプトが**その場で作る**検証用の利用者のもの。実在の資格情報は含めない。

## 落とし穴

- **Edge は木ごと止める**（`taskkill /T`）。それでも残ることがあり、百以上たまると
  `<script>` の読み込みが落ちて「会議の部品を読み込めません」になる。各スクリプトは
  冒頭で `cobalt-check-profile` を持つ msedge を全部止める。
- **Git Bash から `/out` のような引数を渡すと `C:/Program Files/Git/out` に化ける**
  （MSYS のパス変換）。`MSYS_NO_PATHCONV=1 node D:/…/x.mjs` のように、スクリプトの
  パスも Windows 形式で渡す。
- 画面の文言で要素を探している。文言を変えたらスクリプトも直す。
