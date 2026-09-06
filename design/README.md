# cobalt 設計ドキュメント

グループウェア **cobalt** の仕様一式。`../system-image.md`（要件のラフスケッチ）を出発点に、仕様駆動フォーマットで起こしたもの。
「何を(What)/なぜ(Why)」を記述し、「どう作るか(How)」は実装に委ねる。仕様がそのまま受け入れ基準・E2Eテストの根拠になる。

**まず読むもの：[HANDOFF.md](HANDOFF.md)**（進捗・確定事項ログ・再開ポイント・残課題）

## ファイル構成

### 全体

| ファイル | 役割 |
|---|---|
| [HANDOFF.md](HANDOFF.md) | 進捗／確定事項ログ／再開ポイント／残課題。**常時更新する** |
| [00_traceability.md](00_traceability.md) | F↔US↔AC↔画面↔ドキュメントの対応表、方針変更の波及記録、ギャップ一覧 |

### 要件〜受け入れ基準

| ファイル | 役割 |
|---|---|
| [01_requirements.md](01_requirements.md) | 目的・ターゲット・スコープ・機能一覧（F-01〜F-16、将来拡張 F-90〜93）・想定規模 |
| [02_usecases.md](02_usecases.md) | アクター・ユースケース図・ユーザーストーリー（US-01〜US-59）・UC詳細3件 |
| [04_acceptance_criteria.md](04_acceptance_criteria.md) | 受け入れ基準（AC-01〜AC-59）。US と1:1。Given/When/Then |
| [05_non_functional.md](05_non_functional.md) | 基準環境・規模・性能・対応環境・信頼性・セキュリティ・容量上限・運用・制約 |
| [06_design_tokens.md](06_design_tokens.md) | 色（ライト／ダーク）・タイポグラフィ・余白・レイアウト寸法・モーション |

### 画面仕様（7セクション形式）

| ファイル | 画面ID | 内容 |
|---|---|---|
| [screen_common.md](screen_common.md) | S-00 | **アプリシェル＋共通CRUDパターン**。全画面の前提（状態9種・共通文言・ショートカット） |
| [screen_login.md](screen_login.md) | S-01 | ログイン（ローカル／SSO）、パスワードの強制変更 |
| [screen_home.md](screen_home.md) | S-02 | ホーム（今日の予定・未読・通知） |
| [screen_org.md](screen_org.md) | S-03 | 組織・部署管理 |
| [screen_user.md](screen_user.md) | S-04 | ユーザ管理・管理権限 |
| [screen_search.md](screen_search.md) | S-05 | メンバー検索／ピッカー（全機能から共通利用） |
| [screen_chat.md](screen_chat.md) | S-06 | Chat |
| [screen_storage.md](screen_storage.md) | S-07 | Webストレージ |
| [screen_mail.md](screen_mail.md) | S-08 | メールクライアント |
| [screen_schedule.md](screen_schedule.md) | S-09 | スケジュール |
| [screen_meeting.md](screen_meeting.md) | S-10 | Web会議 |
| [screen_wiki.md](screen_wiki.md) | S-11 | Wiki |
| [screen_notification.md](screen_notification.md) | S-12 | 通知センター |
| [screen_account.md](screen_account.md) | S-13 | 個人設定 |
| [screen_settings.md](screen_settings.md) | S-14 | システム設定（バックアップ・復旧を含む） |
| [screen_audit.md](screen_audit.md) | S-15 | 監査ログ |
| [03_screen_spec.md](03_screen_spec.md) | - | 画面仕様のひな型（新規画面を追加するときのコピー元） |

### データと実行の仕様

| ファイル | 役割 |
|---|---|
| [07_data_model.md](07_data_model.md) | データ種別27種のフィールド定義＋共有構造7種＋**参照関係マップ（削除影響の逆引き）** |
| [08_authz.md](08_authz.md) | **権限の解決**（管理権限とリソース権限の2階層、実効権限の合成、越境の判定） |
| [08_notification.md](08_notification.md) | 通知の生成契機・抑制・配信経路の決定・既定設定・時刻に基づく通知 |
| [09_runtime_spec.md](09_runtime_spec.md) | 実行意味論（起動・ストレージ実体との整合・変更の波及・繰り返しの展開・定期処理・バックアップ／復旧） |
| [10_standard_ui.md](10_standard_ui.md) | 標準UI部品カタログ・状態の標準表示・共通のふるまい・文言の原則 |

## 読む順序

- **全体を把握する**：HANDOFF → 01 → 02 → 00_traceability
- **画面を作る**：screen_common（S-00）→ 対象の screen_* → 10_standard_ui → 06
- **サーバ側を作る**：07 → 08_authz → 09 → 08_notification
- **テストを書く**：04（AC）→ 対象の screen_* の §3 状態・§4 イベント

## 記述の原則

- 実装手段（フレームワーク・関数名など）は書かない。
- UIは「レイアウト＋状態の列挙＋イベント表＋遷移図」で記述する。
- 状態（空／読込中／正常／エラー／検証エラー／権限なし／未検出／接続断／セッション切れ）を必ず網羅する。
- エラーメッセージの文言は仕様に直接確定して書く。
- 「データの中身（07）」と「データの解釈ルール（08／09）」を分けて両方書く。
- 機能を追加・統合・削除したら 01／02／04 と 00_traceability を同期する。

> 進め方の全体像・判断の型・チェックリストは `D:\dev\rust\skills\spec_driven_migration_playbook.md` を参照。
