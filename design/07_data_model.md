# データモデル：cobalt

| 項目 | 内容 |
|---|---|
| ドキュメントバージョン | 0.1 |
| 最終更新日 | 2026-08-08 |
| ステータス | ドラフト |

「何を持つか」を定義する。「どう解釈・実行するか」は `08_authz.md`／`09_runtime_spec.md` に分けて記述する。

## 0. 記述の約束

- 全種別に**共通フィールド**（§2.1）が付く。各種別の定義では**再掲しない**。
- 型は論理的な種類を示す（実装上の型は実装フェーズで決める）：`ID` / `文字列` / `整数` / `真偽` / `日時` / `列挙` / `参照` / `構造` / `配列`。
- 「必須」は値が無い状態を許さないことを示す。
- 削除は原則**無効化（論理削除）**とする（確定事項 2026-08-08）。物理削除する種別は個別に明記する。

## 1. データ種別の全体像

| # | 種別 | 分類 | 概要 | 関連機能 |
|---|---|---|---|---|
| 1 | 組織（Organization） | 基盤 | テナント境界。組織名・ML・メンバー | F-02 |
| 2 | 部署（Department） | 基盤 | 組織配下の階層単位 | F-03 |
| 3 | ユーザ（User） | 基盤 | 利用者。氏名・肩書・連絡先 | F-04 |
| 4 | 所属（Affiliation） | 基盤 | ユーザ↔組織／部署の結びつき | F-04 |
| 5 | 管理権限付与（AdminGrant） | 基盤 | ユーザまたは部署が持つ管理権限の範囲 | F-05 |
| 6 | ローカル資格情報（LocalCredential） | 基盤 | パスワードのハッシュと状態 | F-01 |
| 7 | SSO連携（SsoLink） | 基盤 | 外部識別子とユーザの対応 | F-01 |
| 8 | セッション（Session） | 基盤 | ログイン状態。DBに永続化 | F-01 |
| 9 | チャットスペース（ChatSpace） | Chat | 会話の場。メンバーと権限を持つ | F-07 |
| 10 | メッセージ（Message） | Chat | 発言。スレッド・編集・取消の状態を持つ | F-07 |
| 11 | リアクション（Reaction） | Chat | メッセージへの絵文字反応 | F-07 |
| 12 | 既読（ReadMark） | Chat | どのユーザがどこまで読んだか | F-07 |
| 13 | ストレージノード（StorageNode） | ストレージ | ディレクトリまたはファイル | F-08 |
| 14 | メールアカウント（MailAccount） | メール | ユーザ個別の接続設定 | F-09 |
| 15 | メールボックス（MailFolder） | メール | サーバ上のフォルダの写し | F-09 |
| 16 | メール要約（MailHeader） | メール | 一覧表示に必要なヘッダ情報のみ | F-09 |
| 17 | 予定（Event） | スケジュール | 単発または繰り返しの予定 | F-10 |
| 18 | 予定の例外（EventException） | スケジュール | 繰り返しのうち変更・削除された回 | F-10 |
| 19 | Web会議（Meeting） | 会議 | 会議の実体。URL・録画・参加者 | F-11 |
| 20 | 会議参加（MeetingParticipation） | 会議 | 誰がどう参加したか（ゲスト含む） | F-11 |
| 21 | Wikiページ（WikiPage） | Wiki | 本文と公開状態 | F-12 |
| 22 | 通知（Notification） | 横断 | 発生した通知1件 | F-13 |
| 23 | 通知設定（NotificationPreference） | 横断 | 種類×経路の受け取り設定 | F-13 |
| 30 | プロジェクト（Project） | プロジェクト | 名称・単価・期間・参加者 | F-90 |
| 31 | プロジェクト参加（ProjectMember） | プロジェクト | 役割つきの参加 | F-90 |
| 32 | 課題チケット（Issue） | 課題 | 担当・期限・進捗・添付 | F-91 |
| 33 | 勤怠（Attendance） | 勤怠 | 1人1日の勤務時間と確定状態 | F-92 |
| 34 | 作業明細（WorkDetail） | 勤怠 | 従事したプロジェクトと時間、休憩 | F-92 |
| 35 | 申請様式（RequestForm） | 申請 | 種別・段数・入力項目の定義 | F-93 |
| 36 | 申請（Request） | 申請 | 焼き付けた経路と入力値、状態 | F-93 |
| 37 | 承認段（ApprovalStep） | 申請 | 段ごとの候補者と結果 | F-93 |
| 38 | 委任（Delegation） | 申請 | 不在時の代理 | F-93 |
| 24 | プッシュ購読（PushSubscription） | 横断 | ブラウザプッシュの宛先 | F-13 |
| 25 | システム設定（SystemSetting） | 横断 | 単一のシステム全体設定 | F-14 |
| 26 | バックアップ世代（BackupGeneration） | 横断 | 取得したバックアップの記録 | F-16 |
| 27 | 監査ログ（AuditLog） | 横断 | 追記のみの操作記録 | F-15 |

> **将来拡張（F-90〜F-93）**：プロジェクト・課題・勤怠・申請の各種別は本フェーズでは定義しない。追加時は §2 の共有構造（主体参照・権限エントリ・共通フィールド）をそのまま使う想定とする。

## 2. 共有構造（複数の種別が使う）

### 2.1 共通フィールド（全種別に付く）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| id | ID | ○ | 自動採番・変更不可 | 種別ごとの接頭辞を持つ（例：`USER-`、`ORG-`、`DEPT-`、`SPACE-`、`MEET-`） |
| created_at | 日時 | ○ | 作成時に自動設定 | |
| created_by | 参照(User) | ○ | 作成時に自動設定 | システムによる自動生成の場合は「システム」を示す固定値 |
| updated_at | 日時 | ○ | 更新時に自動設定 | |
| updated_by | 参照(User) | ○ | 更新時に自動設定 | |
| disabled | 真偽 | ○ | 初期値 false | true が「無効化（論理削除）」の状態 |
| disabled_at | 日時 | - | disabled=true のとき設定 | |
| disabled_by | 参照(User) | - | disabled=true のとき設定 | |

> 監査ログ（27）は追記のみのため `updated_*` と `disabled_*` を持たない。セッション（8）は物理削除する。

### 2.2 主体参照（PrincipalRef）

権限や宛先の対象を「組織／部署／ユーザ」のいずれかで表す。

| 項目 | 型 | 必須 | 制約 | 説明 |
|---|---|---|---|---|
| kind | 列挙 | ○ | `organization` / `department` / `user` | 主体の種類 |
| ref | 参照 | ○ | kind に対応する種別のID | |

### 2.3 権限エントリ（PermissionEntry）（確定事項 2026-08-08）

ストレージACL・チャットスペースのメンバー・Wikiの公開範囲を**同一の構造**で表す。

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| principal | 構造(PrincipalRef) | ○ | | 権限を与える相手 |
| level | 列挙 | ○ | `edit` / `view` | 編集権限／参照権限 |
| granted_at | 日時 | ○ | 付与時に自動設定 | |
| granted_by | 参照(User) | ○ | | |
| inherited_from | 参照 | - | 継承元のノードID | ストレージで「配下へ適用」した場合の由来。直接付与なら空 |

- **解決規則**（同一ユーザに複数のエントリが当たる場合の優先など）は `08_authz.md` で定義する。データ側は付与の事実のみを持つ。
- `principal.kind` が組織・部署の場合、実際の対象者は**その時点の所属で解決**する（動的追従）。

### 2.4 時間範囲（TimeRange）

| 項目 | 型 | 必須 | 制約 | 説明 |
|---|---|---|---|---|
| start_at | 日時 | ○ | | UTCで保持する |
| end_at | 日時 | ○ | start_at より後 | |
| all_day | 真偽 | ○ | 初期値 false | 終日の予定 |

### 2.5 繰り返し規則（RecurrenceRule）（確定事項 2026-08-08）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| frequency | 列挙 | ○ | `daily` / `weekly` / `monthly` / `yearly` | |
| interval | 整数 | ○ | 1以上。初期値 1 | 「2週間ごと」なら 2 |
| by_weekday | 配列(列挙) | - | 月〜日 | frequency=weekly のとき使う |
| by_monthday | 整数 | - | 1〜31 | frequency=monthly のとき使う |
| end_kind | 列挙 | ○ | `count` / `until` / `never` | 終了条件の種類 |
| count | 整数 | - | 1〜500 | end_kind=count のとき必須 |
| until | 日時 | - | 開始日より後 | end_kind=until のとき必須 |

### 2.6 メールサーバ接続（MailServerConfig）

受信用・送信用で同じ構造を使う。

| 項目 | 型 | 必須 | 制約 | 説明 |
|---|---|---|---|---|
| protocol | 列挙 | ○ | `imap` / `pop3`（受信）、`smtp`（送信） | |
| host | 文字列 | ○ | ホスト名またはIPアドレス | |
| port | 整数 | ○ | 1〜65535 | |
| encryption | 列挙 | ○ | `none` / `ssl_tls` / `starttls` | |
| username | 文字列 | ○ | 1〜256文字 | |
| password_enc | 暗号化文字列 | ○ | 暗号化して保存。復号して画面に返さない | `05_non_functional.md` §6.1 |

### 2.7 添付参照（AttachmentRef）

チャットの添付、メールからストレージへ保存した実体などを指す。

| 項目 | 型 | 必須 | 説明 |
|---|---|---|---|
| node | 参照(StorageNode) | ○ | 実体のストレージノード |
| display_name | 文字列 | ○ | 表示上の名称（実体の改称に影響されない） |
| size | 整数 | ○ | バイト数 |

## 3. 基盤（組織・ユーザ・権限・認証）

### 3.1 組織（Organization）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| name | 文字列 | ○ | 1〜100文字。全組織で一意。ファイルシステムで使用できない文字を含まない | ストレージのディレクトリ名になる |
| mailing_list | 文字列 | - | メールアドレス形式 | |
| is_system_admin_org | 真偽 | ○ | 初期値 false・変更不可 | 「管理者」組織を示す。true は1件のみ存在する |
| storage_quota_bytes | 整数 | - | 0で無制限 | 未設定ならシステム設定の既定値 |

- 「管理者」組織は初期構築時に自動生成し、**削除できない**。部署を持てない。
- 「管理者」組織にも組織名ディレクトリを作る（そこにのみ所属するユーザの個人用領域の置き場所になるため）。
- メンバー（部署・ユーザ）は 部署（3.2）と 所属（3.4）から解決する。組織側に一覧は持たない。

### 3.2 部署（Department）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| organization | 参照(Organization) | ○ | 作成後変更不可 | |
| name | 文字列 | ○ | 1〜100文字。同一 parent の直下で一意 | |
| parent | 参照(Department) | - | 同一組織内。自身と子孫は不可 | 空なら組織直下 |
| mailing_list | 文字列 | - | メールアドレス形式 | |
| extra_info | 文字列 | - | 0〜200文字 | 部署番号など |

- 「管理者」組織に属する部署は作成できない。
- 部署が持つ管理権限は 管理権限付与（3.5）で表す。

### 3.3 ユーザ（User）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| family_name | 文字列 | ○ | 1〜50文字 | 姓 |
| given_name | 文字列 | ○ | 1〜50文字 | 名 |
| title | 文字列 | - | 0〜50文字 | 肩書 |
| email | 文字列 | ○ | メールアドレス形式。全ユーザで一意 | 通知の宛先にもなる |
| extra_info | 文字列 | - | 0〜200文字 | 社員番号など |
| locale_timezone | 文字列 | - | 未設定ならブラウザに従う | 表示用のタイムゾーン |

- 所属は 所属（3.4）で表す。**1つ以上の有効な所属が必要**。主たる所属は
  `Affiliation.is_primary` で表し、ユーザ側には項目を持たない——所属という
  結びつきの性質であって、人の属性ではないため。
- 無効化されたユーザは、ログイン・検索・選択候補から除外される。過去の記録における参照は残る（表示は「（削除済み）」を添える）。

### 3.4 所属（Affiliation）

| 項目 | 型 | 必須 | 制約 | 説明 |
|---|---|---|---|---|
| user | 参照(User) | ○ | | |
| organization | 参照(Organization) | ○ | | |
| department | 参照(Department) | - | organization に属すること | 空なら組織直下に所属 |
| is_primary | 真偽 | ○ | 初期値 false | **主たる所属**。ユーザごとに最大1件 |

- 同一ユーザ・同一組織・同一部署の重複は許さない。
- 有効な所属が0件になる操作は拒否する。
- **主たる所属は表示の優先に加えて、36協定の判定基準を決める**（第2フェーズ・
  `09_runtime_spec.md` §12）。所属が1件ならそれが主たる所属であり、`is_primary`
  が立っているかは問わない。
- **所属が2件以上あって主たる所属が決まっていない場合、勤怠の入力を始める前に
  本人に選ばせる**（S-18）。黙って1つを選ぶと、残業の上限がなぜその値なのかを
  誰も説明できなくなる。

### 3.5 管理権限付与（AdminGrant）

| 項目 | 型 | 必須 | 制約 | 説明 |
|---|---|---|---|---|
| holder | 構造(PrincipalRef) | ○ | kind は `user` または `department` | 権限を持つ側 |
| target_department | 参照(Department) | ○ | holder が所属する組織内の部署 | 権限が及ぶ範囲 |
| include_descendants | 真偽 | ○ | 初期値 true | 配下の部署を含めるか |

- holder が `user` の場合、**そのユーザが所属していない組織の部署は指定できない**。
- holder が `department` の場合、その部署に所属する全ユーザに適用される（継承）。
- 「管理者」組織に所属するユーザは、本種別のデータに関わらず全組織・全ユーザへの管理権限を持つ（`08_authz.md`）。

### 3.6 ローカル資格情報（LocalCredential）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| user | 参照(User) | ○ | ユーザごとに最大1件 | |
| password_hash | 文字列 | ○ | ソルト付きハッシュ。復号不可 | |
| must_change | 真偽 | ○ | 初期値 false | 仮パスワード発行時に true |
| failed_attempts | 整数 | ○ | 初期値 0 | 連続失敗回数 |
| locked_until | 日時 | - | | ロック解除時刻 |
| password_updated_at | 日時 | ○ | | |

### 3.7 SSO連携（SsoLink）

| 項目 | 型 | 必須 | 制約 | 説明 |
|---|---|---|---|---|
| user | 参照(User) | ○ | ユーザごとに最大1件 | |
| subject | 文字列 | ○ | 発行者内で一意 | SSO側の識別子 |
| issuer | 文字列 | ○ | | 発行者URL |
| linked_at | 日時 | ○ | | |

- 突合キー（メールアドレス／ユーザID／外部識別子）はシステム設定に従う。自動でのユーザ作成は行わない。

### 3.8 セッション（Session）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| user | 参照(User) | ○ | | |
| issued_at | 日時 | ○ | | |
| expires_at | 日時 | ○ | | 「保持」指定の有無で長さが変わる |
| persistent | 真偽 | ○ | 初期値 false | 「ログイン状態を保持する」 |
| auth_method | 列挙 | ○ | `local` / `sso` | |
| client_label | 文字列 | - | | 端末の表示名（個人設定の一覧用） |
| last_seen_at | 日時 | ○ | | |
| remote_addr | 文字列 | - | | 接続元 |

- 本種別は**物理削除**する（ログアウト・失効・パスワード変更時）。

## 4. Chat

### 4.1 チャットスペース（ChatSpace）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| name | 文字列 | ○ | 1〜100文字 | |
| owner_organization | 参照(Organization) | ○ | 作成者の所属組織 | 添付ディレクトリの配置先を決める |
| members | 配列(PermissionEntry) | ○ | `edit` が1件以上 | メンバーと権限。組織・部署を含められる |
| attachment_dir | 参照(StorageNode) | ○ | 作成時に生成 | `<組織名>/<スペースID>/` |

- 越境メンバー（他組織のユーザ・部署）を含められる。
- 作成者には作成時に `edit` のエントリを付与する。

### 4.2 メッセージ（Message）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| space | 参照(ChatSpace) | ○ | | |
| author | 参照(User) | ○ | | |
| body | 文字列 | 添付が無ければ○ | 0〜10,000文字。Markdown | |
| parent | 参照(Message) | - | 同一スペース内。1階層のみ | スレッド返信の親 |
| mentions | 配列(PrincipalRef) | - | | 送信時点で解決した対象 |
| attachments | 配列(AttachmentRef) | - | | |
| edited_at | 日時 | - | | 設定されていれば「編集済み」を表示 |
| revoked | 真偽 | ○ | 初期値 false | 取り消し |
| sent_at | 日時 | ○ | | 表示上の送信時刻 |

- 取り消したメッセージは本文・添付・リアクションを表示しない（データは保持し、表示側で伏せる）。
- スレッドは1階層まで（返信への返信は同じスレッドに並ぶ）。

### 4.3 リアクション（Reaction）

| 項目 | 型 | 必須 | 制約 | 説明 |
|---|---|---|---|---|
| message | 参照(Message) | ○ | | |
| user | 参照(User) | ○ | | |
| emoji | 文字列 | ○ | 絵文字1つ | 同一メッセージ・同一ユーザ・同一絵文字は1件 |

- 本種別は**物理削除**する（反応の取り消し）。

### 4.4 既読（ReadMark）

| 項目 | 型 | 必須 | 制約 | 説明 |
|---|---|---|---|---|
| space | 参照(ChatSpace) | ○ | | |
| user | 参照(User) | ○ | | |
| last_read_message | 参照(Message) | ○ | | ここまで読んだ |
| read_at | 日時 | ○ | | |

- 「既読 8/12」の分母は、その時点でスペースを参照できるユーザ数から解決する（`08_authz.md`）。

## 5. Webストレージ

### 5.1 ストレージノード（StorageNode）

ディレクトリとファイルを1つの種別で表し、`kind` で区別する。

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| kind | 列挙 | ○ | `directory` / `file` | |
| name | 文字列 | ○ | 1〜255文字。使用不可文字を含まない。同一 parent 内で一意 | |
| parent | 参照(StorageNode) | - | ディレクトリのみ | 空は root（1件のみ） |
| organization | 参照(Organization) | - | | 組織名ディレクトリ配下は必須。root は空 |
| node_role | 列挙 | ○ | `normal` / `root` / `org_root` / `chat_attachment` / `meeting_recording` / `personal_root` / `personal_user` | 一覧に出すか等の扱いを決める |
| owner_user | 参照(User) | - | node_role=personal_user のとき必須 | 個人用領域の持ち主 |
| acl | 配列(PermissionEntry) | - | | 権限エントリ（§2.3） |
| size | 整数 | ファイルのみ○ | バイト数 | |
| content_type | 文字列 | ファイルのみ○ | 保存時に確定する | ダウンロード時の応答に使う |
| editable_text | 真偽 | ○ | 初期値 false | 直接編集の対象か |
| fs_path | 文字列 | ○ | root からの相対パス | 実体の位置 |
| content_hash | 文字列 | ファイルのみ - | | 編集競合の検出に使う |

- `node_role` が `root` / `chat_attachment` / `personal_root` のノードは**一覧に表示しない**。
- 「管理者」組織のユーザは、ACL に関わらず全ノードに `edit` を持つものとして扱う（`08_authz.md`）。
- 実体（ファイルシステム）と本種別の不整合の扱いは `09_runtime_spec.md`。

## 6. メール

### 6.1 メールアカウント（MailAccount）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| user | 参照(User) | ○ | | 持ち主。他ユーザーからは参照できない |
| display_name | 文字列 | ○ | 1〜100文字 | 差出人の表示名 |
| address | 文字列 | ○ | メールアドレス形式 | |
| incoming | 構造(MailServerConfig) | ○ | protocol は imap / pop3 | |
| outgoing | 構造(MailServerConfig) | ○ | protocol は smtp | |
| use_incoming_auth_for_smtp | 真偽 | ○ | 初期値 false | 送信でも受信の認証情報を使う |
| last_sync_at | 日時 | - | | 最終の定期受信 |
| last_error | 文字列 | - | | 直近の接続失敗の内容（画面のバッジに使う） |
| sync_interval_minutes | 整数 | ○ | 初期値 5 | 定期受信の間隔 |

### 6.2 メールボックス（MailFolder）

| 項目 | 型 | 必須 | 制約 | 説明 |
|---|---|---|---|---|
| account | 参照(MailAccount) | ○ | | |
| remote_name | 文字列 | ○ | | サーバ上のフォルダ名 |
| role | 列挙 | ○ | `inbox` / `sent` / `drafts` / `trash` / `other` | |
| unread_count | 整数 | ○ | 初期値 0 | |

### 6.3 メール要約（MailHeader）（確定事項 2026-08-08）

**ヘッダ情報のみ**を保持し、本文と添付はサーバから都度取得する。

| 項目 | 型 | 必須 | 制約 | 説明 |
|---|---|---|---|---|
| folder | 参照(MailFolder) | ○ | | |
| remote_uid | 文字列 | ○ | フォルダ内で一意 | サーバ上の識別子 |
| from_address | 文字列 | ○ | | |
| from_name | 文字列 | - | | |
| to_addresses | 配列(文字列) | - | | |
| subject | 文字列 | - | | |
| sent_at | 日時 | ○ | | |
| has_attachment | 真偽 | ○ | 初期値 false | |
| seen | 真偽 | ○ | 初期値 false | 既読 |
| size | 整数 | - | | |

- 本文・添付の実体は保持しない。表示のたびにサーバから取得する。
- 添付をWebストレージへ保存した場合のみ、実体がストレージノードとして残る。
- アカウント削除時の本種別の扱いは `09_runtime_spec.md`。

## 7. スケジュール・Web会議

### 7.1 予定（Event）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| organizer | 参照(User) | ○ | | 主催者 |
| organization | 参照(Organization) | ○ | 主催者の所属組織 | 参照範囲の判定に使う |
| title | 文字列 | ○ | 1〜200文字 | |
| period | 構造(TimeRange) | ○ | | 単発、または繰り返しの初回 |
| location | 文字列 | - | 0〜200文字 | |
| note | 文字列 | - | 0〜5,000文字 | |
| visibility | 列挙 | ○ | `title` / `private`。初期値 `title` | 「表題まで公開」／「非公開」 |
| recurrence | 構造(RecurrenceRule) | - | | 空なら単発 |
| participants | 配列(PrincipalRef) | - | 自組織のユーザ・部署のみ | 招待した相手 |
| notify_by_mail | 真偽 | ○ | 初期値 false | 招待時のメール通知 |
| meeting | 参照(Meeting) | - | | 紐づく Web会議 |

- 非公開の予定でも、**主催者と参加者には全内容が見える**。それ以外の同組織ユーザには時間帯のみを返す。
- 繰り返しは規則で保持し、各回を実体化しない（確定事項 2026-08-08）。

### 7.2 予定の例外（EventException）

| 項目 | 型 | 必須 | 制約 | 説明 |
|---|---|---|---|---|
| event | 参照(Event) | ○ | recurrence を持つ予定 | |
| occurrence_start | 日時 | ○ | 規則から算出される回の開始時刻 | どの回か |
| kind | 列挙 | ○ | `modified` / `cancelled` | 変更／削除 |
| override | 構造 | - | kind=modified のとき | 上書きする項目（period・title・location・note・participants） |

- 「この回のみ」の操作は本種別を1件作る。「この回以降すべて」は、元の予定の繰り返しを打ち切り、新しい予定を作る（`09_runtime_spec.md`）。

### 7.3 Web会議（Meeting）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| host | 参照(User) | ○ | | 開催者 |
| organization | 参照(Organization) | ○ | 開催者の所属組織 | 録画の保存先を決める |
| title | 文字列 | ○ | 1〜200文字 | |
| join_url_token | 文字列 | ○ | 推測困難な値・一意 | 参加URLに含める |
| invited | 配列(PrincipalRef) | - | 越境招待が可能 | 招待した相手 |
| status | 列挙 | ○ | `scheduled` / `active` / `ended`。初期値 scheduled | |
| started_at | 日時 | - | | |
| ended_at | 日時 | - | | |
| recording_dir | 参照(StorageNode) | ○ | 作成時に生成 | `<組織名>/<会議ID>/` |
| recordings | 配列(参照 StorageNode) | - | | 保存された録画 |

### 7.4 会議参加（MeetingParticipation）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| meeting | 参照(Meeting) | ○ | | |
| user | 参照(User) | ○ | | ゲストもログイン済みユーザであるため User を指す |
| role | 列挙 | ○ | `host` / `invited` / `guest` | |
| state | 列挙 | ○ | `waiting` / `admitted` / `rejected` / `left` | ゲストの待機・許可の状態 |
| joined_at | 日時 | - | | |
| left_at | 日時 | - | | |

- 録画保存時、`host` に `edit`、`admitted` の参加者に `view` の権限エントリを録画ノードへ付与する。

## 8. Wiki

### 8.1 Wikiページ（WikiPage）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| organization | 参照(Organization) | ○ | 作成者の所属組織 | 公開範囲の上限 |
| author | 参照(User) | ○ | | 作成者。公開設定と削除の権限を持つ |
| title | 文字列 | ○ | 1〜200文字 | 重複を許す（警告のみ） |
| body | 文字列 | - | 上限は 05 に従う。Markdown | |
| status | 列挙 | ○ | `private` / `published`。初期値 private | |
| publish_scope | 列挙 | - | `organization` / `departments` | status=published のとき必須 |
| publish_departments | 配列(PermissionEntry) | - | level は `view` 固定。自組織の部署のみ | publish_scope=departments のとき必須 |
| include_descendant_departments | 真偽 | ○ | 初期値 true | 指定部署の配下を含めるか |
| editors | 配列(PermissionEntry) | - | level は `edit` 固定。自組織のユーザのみ | 編集権を委譲した相手 |
| body_updated_at | 日時 | - | | 本文の最終更新（競合検出に使う） |

- 公開範囲・編集権ともに §2.3 の権限エントリで表す。`publish_scope=organization` の場合は個別のエントリを持たず、組織全体を対象とする。
- 参照可否の解決は `08_authz.md`。

## 9. 横断（通知・設定・監査）

### 9.1 通知（Notification）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| recipient | 参照(User) | ○ | | 宛先 |
| category | 列挙 | ○ | `mention` / `thread_reply` / `event_invite` / `event_change` / `event_reminder` / `event_start` / `meeting_invite` / `meeting_guest_request` / `mail_new` / `permission_granted` / `account` / `system` | `screen_notification.md` §3 と対応 |
| source_kind | 列挙 | ○ | 発生元の種別 | |
| source | 参照 | ○ | source_kind に対応するID | 遷移先の決定に使う |
| actor | 参照(User) | - | | 発生させた相手（システム発の場合は空） |
| summary | 文字列 | ○ | | 表示文言（`screen_notification.md` §3 の書式で生成） |
| read | 真偽 | ○ | 初期値 false | |
| read_at | 日時 | - | | |
| occurred_at | 日時 | ○ | | |
| delivered_channels | 配列(列挙) | - | `in_app` / `mail` / `push` | 実際に配信した経路 |

### 9.2 通知設定（NotificationPreference）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| user | 参照(User) | ○ | ユーザごとに1件 | |
| rules | 配列(構造) | ○ | category × {mail:真偽, push:真偽} | アプリ内は常に有効のため保持しない |
| quiet_hours_enabled | 真偽 | ○ | 初期値 false | |
| quiet_from | 時刻 | - | 有効時は必須 | |
| quiet_to | 時刻 | - | 有効時は必須 | 日をまたぐ指定を許す |

> 表示設定（テーマ・表示密度・週の開始曜日）も本種別に持つ。

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| theme | 列挙 | ○ | `system` / `light` / `dark`。初期値 `system` | 外観（S-13-5） |
| density | 列挙 | ○ | `normal` / `compact`。初期値 `normal` | 一覧の行の高さ |
| week_start | 列挙 | ○ | `sunday` / `monday`。初期値 `monday` | カレンダーの週の開始曜日 |

### 9.3 プッシュ購読（PushSubscription）

| 項目 | 型 | 必須 | 制約 | 説明 |
|---|---|---|---|---|
| user | 参照(User) | ○ | | |
| endpoint | 文字列 | ○ | 一意 | 配信先 |
| keys_enc | 暗号化文字列 | ○ | 暗号化して保存 | 配信に必要な鍵 |
| client_label | 文字列 | - | | 端末の表示名 |
| last_success_at | 日時 | - | | |

- 配信に失敗し続けた購読は削除する（**物理削除**）。

### 9.4 システム設定（SystemSetting）

システム全体で1件のみ存在する。

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| storage_root_path | 文字列 | ○ | 絶対パス。書き込み可能 | Webストレージ root |
| max_file_size_gb | 整数 | ○ | 1〜100。初期値 2 | |
| default_org_quota_gb | 整数 | ○ | 0で無制限。初期値 500 | |
| sso_enabled | 真偽 | ○ | 初期値 false | |
| sso_issuer_url | 文字列 | - | https で始まる | sso_enabled=true のとき必須 |
| sso_client_id | 文字列 | - | | 同上 |
| sso_client_secret_enc | 暗号化文字列 | - | | 同上 |
| sso_match_key | 列挙 | - | `email` / `user_id` / `external_id` | 同上 |
| password_min_length | 整数 | ○ | 8〜128。初期値 12 | |
| password_require | 構造 | ○ | 大文字・小文字・数字・記号の各真偽 | |
| session_hours | 整数 | ○ | 1〜24。初期値 8 | |
| session_persistent_days | 整数 | ○ | 1〜90。初期値 30 | |
| login_attempt_limit | 整数 | ○ | 3〜20。初期値 5 | |
| login_lock_minutes | 整数 | ○ | 初期値 15 | |
| smtp | 構造(MailServerConfig) | - | | システム共通の送信設定 |
| smtp_from_address | 文字列 | - | メールアドレス形式 | 通知メールの差出人 |
| push_keys_enc | 暗号化文字列 | - | | プッシュ配信の鍵 |
| media_server_url | 文字列 | - | | Web会議のメディア中継先（SFU） |
| media_server_api_key | 文字列 | - | | どの鍵で署名したかを示す識別子。秘密ではない。**メディアサーバ側の設定と一致していないと参加トークンが拒まれる** |
| media_server_secret_enc | 暗号化文字列 | - | | 参加トークンの署名と、メディアサーバからの通知の署名検証に用いる（`09_runtime_spec.md` §6.2・§6.3） |
| turn_endpoints | 配列(TurnEndpoint) | - | | 中継サーバの接続先。1台構成でも UDP／TCP／TLS で複数になる |
| turn_secret_enc | 暗号化文字列 | - | | 中継の資格情報の生成に使う共有秘密。SFU のものとは**別に持つ**（`09_runtime_spec.md` §6.4） |
| media_credential_ttl_hours | 整数 | - | 既定 4／1〜24 | 参加トークン（§6.3）と中継の資格情報（§6.4）の有効期間。両者で共通 |

**TurnEndpoint**

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| url | 文字列 | ○ | `turn:` または `turns:` で始まる | 例 `turn:turn.example.jp:3478?transport=udp` |

> 接続先を文字列ではなく**構造の配列**として定義するのは、拠点や優先度といった項目を
> 後から足すときに、既存のデータを壊さずに済ませるため（`09_runtime_spec.md` §6.4）。
| recording_enabled | 真偽 | ○ | 初期値 true | 録画の可否 |
| recording_egress_path | 文字列 | - | | 録画の書き出し先。**メディアサーバから見たパス** |
| recording_exchange_path | 文字列 | - | | 同じ場所を **cobalt から見たパス**。容器の割り当てが違えば別の値になる |
| recording_retention_days | 整数 | - | 0で無期限 | |
| backup_path | 文字列 | - | 絶対パス。storage_root_path の配下は不可 | |
| backup_targets | 配列(列挙) | - | `database` / `storage` | |
| backup_schedule_enabled | 真偽 | ○ | 初期値 false | |
| backup_time | 時刻 | - | 有効時は必須 | |
| backup_keep_generations | 整数 | ○ | 1〜100。初期値 7 | |
| audit_retention_days | 構造 | ○ | 種別ごとの保持日数 | 既定は `05_non_functional.md` §6.5 |
| setup_completed | 真偽 | ○ | 初期値 false | 初期セットアップの完了 |

### 9.5 バックアップ世代（BackupGeneration）

| 項目 | 型 | 必須 | 制約 | 説明 |
|---|---|---|---|---|
| label | 文字列 | ○ | 一意 | 例：`2026-08-08_020000` |
| targets | 配列(列挙) | ○ | `database` / `storage` | 実際に取得した対象 |
| size_bytes | 整数 | - | | 成功時のみ |
| started_at | 日時 | ○ | | |
| finished_at | 日時 | - | | |
| status | 列挙 | ○ | `running` / `succeeded` / `failed` | |
| trigger | 列挙 | ○ | `manual` / `scheduled` | |
| error_message | 文字列 | - | | 失敗時 |
| path | 文字列 | - | | 保存先 |

### 9.6 監査ログ（AuditLog）

**追記のみ**。画面・APIから更新・削除できない（保持期間による自動削除のみ）。

| 項目 | 型 | 必須 | 制約 | 説明 |
|---|---|---|---|---|
| occurred_at | 日時 | ○ | | |
| actor | 参照(User) | - | | 操作者。ログイン失敗など特定できない場合は空 |
| actor_label | 文字列 | ○ | | 記録時点の表示名・識別子（後の改称に影響されない） |
| category | 列挙 | ○ | `login` / `organization` / `department` / `user` / `permission` / `file` / `system_setting` / `backup` | `screen_audit.md` §3 と対応 |
| action | 文字列 | ○ | | 例：`create` / `update` / `disable` / `download` / `restore` |
| target_kind | 列挙 | - | | 対象の種別 |
| target | 参照 | - | | 対象のID |
| target_label | 文字列 | - | | 記録時点の対象名 |
| result | 列挙 | ○ | `success` / `failure` | |
| detail | 文字列 | - | | 変更前後の値など。秘密情報は伏字にする |
| remote_addr | 文字列 | - | | 接続元 |

- 記録しないもの：メッセージ本文、メール本文、ファイルの中身、パスワード・秘密情報。

## 12. プロジェクト・課題・勤怠（第2フェーズ）

### 12.1 プロジェクト（Project）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| organization | 参照(Organization) | ○ | 作成者の所属組織 | テナント境界。作成後は変更不可 |
| department | 参照(Department) | - | 自組織の部署のみ | 部署に紐づける場合 |
| name | 文字列 | ○ | 1〜200文字 | |
| monthly_rate | 整数 | - | 0以上。単位は円 | **月額単価。金額情報**（`08_authz.md` §12） |
| starts_on | 日付 | - | | 期間の開始 |
| ends_on | 日付 | - | `starts_on` 以降 | 期間の終了 |
| disclose_rate | 真偽 | ○ | 初期値 false | メンバーに月額単価を見せるか |
| disclose_period | 真偽 | ○ | 初期値 false | メンバーに期間を見せるか |
| members | 配列(ProjectMember) | ○ | 1件以上 | 役割つきの参加者 |

- **マネージャーが0人になる操作は認めない。** 誰も編集できないプロジェクトが残り、
  単価も期間も直せなくなるため。組織のメンバーを0人にできないのと同じ理由
  （`09_runtime_spec.md` §3.3）。
- 作成者は自動的にマネージャーになる。

### 12.2 プロジェクト参加（ProjectMember）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| user | 参照(User) | ○ | プロジェクトの組織に所属する者 | |
| role | 列挙 | ○ | `manager` / `member` | |

- 越境は認めない。プロジェクトは組織の内側のものであり、単価という金額情報を
  抱えるため（`08_authz.md` §10 の越境規則をここには広げない）。

### 12.3 課題チケット（Issue）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| project | 参照(Project) | ○ | | 属するプロジェクト。変更不可 |
| title | 文字列 | ○ | 1〜200文字 | |
| body | 文字列 | - | 上限は 05 に従う。Markdown | |
| starts_on | 日付 | - | | 開始日 |
| due_on | 日付 | - | `starts_on` 以降 | 期限 |
| finished_on | 日付 | - | | 終了日 |
| primary_assignee | 参照(User) | ○ | プロジェクトの参加者 | 主担当。1人 |
| assignees | 配列(参照 User) | - | プロジェクトの参加者 | 担当者。複数可 |
| progress | 整数 | ○ | 0〜100。初期値 0 | 進捗率（％） |
| status | 列挙 | ○ | `open` / `in_progress` / `resolved` / `closed`。初期値 open | |
| attachments | 配列(参照 StorageNode) | - | | 添付ファイル |

- **添付の実体は Webストレージに置く**（Chat の添付と同じ扱い。`09_runtime_spec.md` §2）。
  課題ごとのディレクトリを持ち、一覧には出さない。
- `status=closed` のものは期限の通知の対象外（`08_notification.md` §8）。
- 担当から外れた人の記録は残す。過去の割り当てを消すと、経緯が読めなくなる。

### 12.4 勤怠（Attendance）

1人・1日で1件。日付を選んで詳細を入力する形に対応する。

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| user | 参照(User) | ○ | | 本人 |
| organization | 参照(Organization) | ○ | 本人の**主たる所属**（§3.2） | 36協定の判定に使う |
| work_date | 日付 | ○ | user と合わせて一意 | 対象の日 |
| started_at | 時刻 | - | | 勤務開始 |
| ended_at | 時刻 | - | `started_at` 以降 | 勤務終了。日をまたぐ場合は翌日の時刻として扱う |
| details | 配列(WorkDetail) | - | | 作業明細 |
| status | 列挙 | ○ | `draft` / `fixed`。初期値 draft | 確定したか |
| on_leave | 真偽 | ○ | 初期値 false | 受理された休暇がある日（§12.6） |
| fixed_at | 日時 | - | | 確定した時刻 |

- **`status=fixed` にできるのは、勤務時間の合計と作業明細の合計が一致するときだけ**
  （`09_runtime_spec.md` §12.2）。
- `on_leave=true` の日は入力できない。勤務時間は組織の標準勤務時間として計算する。

### 12.5 作業明細（WorkDetail）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| kind | 列挙 | ○ | `project` / `break` | 従事か休憩か |
| project | 参照(Project) | - | kind=project のとき必須 | 本人が参加しているもの |
| minutes | 整数 | ○ | 1以上 | 従事した時間（分） |
| note | 文字列 | - | 0〜200文字 | |

- 明細は**時刻ではなく長さ**で持つ。順序を問わないため、開始・終了を書かせると
  入力の手間だけが増える。合計が勤務時間と合うかだけを見る。

### 12.6 休暇との接点

勤怠が休暇について知る必要があるのは**一点だけ**である。

> その利用者のその日に、**受理された休暇があるか**。

```
on_leave(U, D) =
  status=approved かつ form_kind=leave の Request が存在し、
  applicant = U かつ leave_from <= D <= leave_to
```

申請の形・経路・承認者は F-93 の決めごとであり（§13）、勤怠側はこの問い合わせの
答えだけを使って `Attendance.on_leave` に反映する。**様式が何段でも、誰が承認しても、
勤怠側は変わらない。** F-93 を止めた運用では常に false となり、勤怠は単独で成立する。

### 12.7 36協定の設定（Organization に追加）

`§3.1 組織（Organization）` に次を加える。

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| standard_daily_minutes | 整数 | ○ | 1〜1440。初期値 480 | 1日の標準勤務時間 |
| standard_weekly_minutes | 整数 | ○ | 1〜10080。初期値 2400 | 週の標準勤務時間 |
| max_daily_overtime_minutes | 整数 | - | 0以上 | 1日の最大残業時間 |
| special_clause | 真偽 | ○ | 初期値 false | 特別条項の締結有無 |

- 上限を超える入力は**拒まない**。警告を出し、通知を送る（`09_runtime_spec.md` §12.4）。
  実際に働いた時間を記録できないと、実態と記録がずれる方が危うい。

## 13. ワークフロー・申請（F-93）

### 13.0 定義と実体を分ける（確定事項 2026-08-20）

**様式は変わりうる。申請は変わらない。**

```
申請様式 RequestForm  ── 管理者が編集する。変わる
      │ 申請の瞬間にコピーする
      ▼
申請 Request          ── 経路も項目も焼き付ける。二度と変わらない
```

様式を直したときに、**進行中や過去の申請の意味まで変わる**のがワークフローで最も
痛い壊れ方である。「あの申請は誰の承認で通ったのか」が後から読めなくなる。
バックアップの世代（§9.5）や会議（§7.3）と同じく、実体は作られた時点の姿を保つ。

### 13.1 申請様式（RequestForm）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| organization | 参照(Organization) | ○ | | テナント境界 |
| name | 文字列 | ○ | 1〜100文字 | 「有給休暇申請」など |
| kind | 列挙 | ○ | `leave` / `expense` / `general` | **種別が意味を決める**（§13.6） |
| steps | 整数 | ○ | 1〜5。初期値 1 | 承認の段数 |
| fields | 配列(FormField) | ○ | 1件以上 | 入力項目の定義 |
| remind_after_days | 整数 | - | 1以上 | 滞留の催促を始めるまでの日数 |
| description | 文字列 | - | 0〜500文字 | 申請者への案内 |

- **条件分岐を持たない。** 金額でルートを変えたい場合は様式を分ける
  （「10万円以上の稟議」という様式を別に作る）。分岐を汎用に作ると、
  設定できる人がいなくなる。
- 様式の編集・無効化は、その組織に管理権限を持つ者のみ（`08_authz.md` §15）。

### 13.2 入力項目の定義（FormField）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| key | 文字列 | ○ | 様式内で一意。英数字と `_` | 値の対応づけに使う |
| label | 文字列 | ○ | 1〜50文字 | 画面に出す名前 |
| field_type | 列挙 | ○ | `text` / `number` / `date` / `date_range` / `choice` / `attachment` | |
| required | 真偽 | ○ | 初期値 false | |
| choices | 配列(文字列) | - | field_type=choice のとき必須 | 選択肢 |
| order | 整数 | ○ | | 表示順 |

- **型はこの6つに限る。** 計算式も条件も持たせない。型を絞ることが、そのまま
  「誰でも様式を作れる」ことになる。

### 13.3 申請（Request）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| form | 参照(RequestForm) | ○ | | どの様式から作られたか（記録用） |
| form_name | 文字列 | ○ | | **焼き付け**。様式名 |
| form_kind | 列挙 | ○ | | **焼き付け**。種別 |
| form_fields | 配列(FormField) | ○ | | **焼き付け**。項目の定義 |
| applicant | 参照(User) | ○ | | 申請者 |
| organization | 参照(Organization) | ○ | 申請者の主たる所属 | |
| values | 構造 | ○ | key → 値 | 入力値 |
| attachments | 配列(参照 StorageNode) | - | | field_type=attachment の実体 |
| steps | 配列(ApprovalStep) | ○ | 1件以上 | **焼き付けた経路** |
| current_step | 整数 | ○ | 初期値 1 | いま誰の番か |
| status | 列挙 | ○ | `draft` / `pending` / `approved` / `rejected` / `withdrawn`。初期値 draft | |
| leave_from | 日付 | - | kind=leave のとき必須 | 休暇の開始（§13.6） |
| leave_to | 日付 | - | kind=leave のとき必須。`leave_from` 以降 | 休暇の終了 |
| submitted_at | 日時 | - | | 提出した時刻 |
| decided_at | 日時 | - | | 決着した時刻 |

- **差し戻しは状態にしない。** `status=pending` のまま `current_step` が前に戻る。
  差し戻された申請はまだ生きているためである。
- **編集できるのは `draft` のとき、および差し戻されたときだけ**（`09_runtime_spec.md` §13.3）。
  承認が進んだ申請の内容が変わると、何を承認したのかが揺らぐ。

### 13.4 承認段（ApprovalStep）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| order | 整数 | ○ | 1から | 段番号 |
| candidates | 配列(参照 User) | ○ | 1件以上 | **焼き付けた候補者**。誰か1人が決めればよい |
| decision | 列挙 | ○ | `pending` / `approved` / `rejected` / `returned` / `skipped`。初期値 pending | |
| decided_by | 参照(User) | - | | 実際に決めた人。委任なら代理人 |
| on_behalf_of | 参照(User) | - | | 委任で代わりに決めた場合の、本来の候補者 |
| decided_at | 日時 | - | | |
| comment | 文字列 | - | 0〜500文字 | 差し戻し・却下の理由 |
| skipped_reason | 文字列 | - | | 候補者が全員無効化された場合の記録 |

- **同じ段の承認は誰か1人でよい**（確定事項 2026-08-20）。全員の承認を要する形は
  第1版では作らない。既定にすると1人の不在で止まる。
- 候補者が全員無効化された段は自動で飛ばし、理由を残す（`09_runtime_spec.md` §13.4）。
  退職・異動で永久に止まるのを防ぐ。**自動で承認はしない**——飛ばした事実を残す。

### 13.5 委任（Delegation）

| 項目 | 型 | 必須 | 制約・初期値 | 説明 |
|---|---|---|---|---|
| user | 参照(User) | ○ | | 委任する人 |
| delegate | 参照(User) | ○ | user と同じ組織 | 代理人 |
| valid_from | 日付 | ○ | | |
| valid_to | 日付 | ○ | `valid_from` 以降 | |

- 期間の重なる委任は1人につき1件まで。
- 代理人が決めた場合、`ApprovalStep.decided_by` に代理人、`on_behalf_of` に本来の
  候補者を残す。**誰の権限で誰が決めたか**が読めなくなってはならない。

### 13.6 種別が意味を決める

器は1つだが、**種別だけが意味を持つ**。

| 種別 | 約束 | 読む側 |
|---|---|---|
| `leave` | 様式は `date_range` の項目を**必ず1つ持つ**。提出時にその値を `leave_from` / `leave_to` へ写す | 勤怠（F-92） |
| `expense` | 約束を持たない（第1版） | — |
| `general` | 約束を持たない | — |

- **`leave_from` / `leave_to` を専用の項目として持つ**のは、読む側が様式の中身を
  理解しなくて済むようにするためである。勤怠は「その日に受理された leave があるか」
  だけを見る（§12.6）。様式が何段でも、誰が承認しても、勤怠側は変わらない。

## 10. 参照関係マップ

### 10.1 参照元 → 参照先

| 参照元 | 参照先 | 必須 | 意味 |
|---|---|---|---|
| Department | Organization | ○ | 所属組織（変更不可） |
| Department | Department（parent） | - | 親部署 |
| Affiliation | User / Organization / Department | ○ / ○ / - | 所属 |
| AdminGrant | User または Department（holder） | ○ | 権限の保持者 |
| AdminGrant | Department（target） | ○ | 権限の対象範囲 |
| LocalCredential / SsoLink / Session | User | ○ | 本人 |
| ChatSpace | Organization | ○ | 添付ディレクトリの配置先 |
| Project | Organization / Department | ○ / - | テナント境界と紐づけ先 |
| ProjectMember | Project / User | ○ | 役割つきの参加 |
| Issue | Project | ○ | 属するプロジェクト（変更不可） |
| Issue | User（primary_assignee / assignees） | ○ / - | 主担当と担当者 |
| Issue | StorageNode（attachments） | - | 添付の実体 |
| Attendance | User / Organization | ○ | 本人と、36協定の判定に使う組織 |
| WorkDetail | Project | - | kind=project のとき |
| RequestForm | Organization | ○ | テナント境界 |
| Request | RequestForm / User（applicant） | ○ | 由来の様式と申請者 |
| Request | StorageNode（attachments） | - | 添付の実体 |
| ApprovalStep | User（candidates / decided_by / on_behalf_of） | ○ / - / - | 焼き付けた候補者と、決めた人 |
| Delegation | User（user / delegate） | ○ | 委任する人と代理人 |
| ChatSpace.members | Organization / Department / User | ○ | 権限エントリの相手 |
| ChatSpace | StorageNode（attachment_dir） | ○ | 添付の格納先 |
| Message | ChatSpace / User | ○ | スペース・送信者 |
| Message | Message（parent） | - | スレッドの親 |
| Message.mentions | Organization / Department / User | - | メンション対象 |
| Message.attachments | StorageNode | - | 添付の実体 |
| Reaction / ReadMark | Message / User / ChatSpace | ○ | |
| StorageNode | StorageNode（parent） | - | 親ディレクトリ |
| StorageNode | Organization / User | - | 所属組織・個人用の持ち主 |
| StorageNode.acl | Department / User | - | 権限エントリの相手 |
| MailAccount / MailFolder / MailHeader | User / MailAccount / MailFolder | ○ | 持ち主・親子 |
| Event | User（organizer）/ Organization | ○ | 主催者・組織 |
| Event.participants | User / Department | - | 招待相手 |
| Event | Meeting | - | 紐づく会議 |
| EventException | Event | ○ | 対象の予定 |
| Meeting | User（host）/ Organization | ○ | 開催者・組織 |
| Meeting | StorageNode（recording_dir・recordings） | ○ / - | 録画の保存先 |
| MeetingParticipation | Meeting / User | ○ | |
| WikiPage | Organization / User（author） | ○ | |
| WikiPage.publish_departments | Department | - | 公開範囲 |
| WikiPage.editors | User | - | 編集権 |
| Notification | User（recipient）/ 各種別（source） | ○ | 宛先・発生元 |
| NotificationPreference / PushSubscription | User | ○ | |
| BackupGeneration | （参照なし） | - | |
| AuditLog | User（actor）/ 各種別（target） | - | 記録対象（**弱い参照**：対象が消えても記録は残る） |

### 10.2 参照先 → 参照元（削除時に再検証するもの）

| 削除・無効化される対象 | 検証すべき参照元 | 振る舞い |
|---|---|---|
| **Organization** | Department / Affiliation / ChatSpace / Event / Meeting / WikiPage / StorageNode | 所属ユーザが他組織に所属していない場合は**拒否**。無効化後、配下の部署も無効化し、組織のディレクトリは残す（参照不可にする） |
| **Department** | Department（子）/ Affiliation / AdminGrant / PermissionEntry（ACL・Wiki公開範囲・Chatメンバー） | 子部署の扱いを操作時に選ばせる。所属ユーザは組織直下の所属に移す。当該部署を指す権限エントリは効力を失う（データは残す） |
| **User** | Affiliation / AdminGrant / ChatSpace.members / Message.author / StorageNode（作成者・個人用）/ MailAccount / Event / Meeting / WikiPage / Notification | 「管理者」組織の最後の1人なら**拒否**。無効化後：ログイン不可、検索・候補から除外、過去の記録の表示は「（削除済み）」付きで残す。個人用領域は残す（システム管理者のみ到達可） |
| **ChatSpace** | Message / Reaction / ReadMark / StorageNode（添付ディレクトリ） | 無効化。メッセージは参照不可になる。添付ディレクトリの扱いは `09_runtime_spec.md` |
| **Message** | Reaction / ReadMark / Message（子）/ Notification | 取り消し（revoked）で表示を伏せる。スレッドの子は残る |
| **StorageNode（ディレクトリ）** | StorageNode（子）/ Message.attachments / WikiPage 本文中のリンク / Meeting.recordings | 配下ごと無効化。添付・リンクからの参照は**リンク切れ**として扱い、参照元は壊さない |
| **StorageNode（ファイル）** | Message.attachments / WikiPage 本文中のリンク | 同上。添付は「参照できません」と表示 |
| **MailAccount** | MailFolder / MailHeader | 併せて削除する（本文はもともと保持していない） |
| **Event** | EventException / Notification / Meeting | 例外も削除。紐づく会議は残す（会議単体で利用できるため） |
| **Meeting** | MeetingParticipation / Event.meeting / StorageNode（録画） | 無効化。録画はストレージに残り、付与済みの権限も維持する |
| **WikiPage** | 他 WikiPage 本文中のリンク | 無効化。リンクは**リンク切れ**として扱う |
| **SystemSetting.storage_root_path の変更** | 全 StorageNode | 既存ノードの実体位置が変わるため、変更時に警告し、整合の扱いは `09_runtime_spec.md` に従う |

### 10.3 弱い参照（削除しても壊れないもの）

- **AuditLog の target**：対象が削除されても記録は残る。表示は `target_label`（記録時点の名称）を使い、対象が存在すればリンクにする。
- **Message.mentions**：メンション対象が無効化されても、本文中の表記はそのまま残す。
- **PermissionEntry.principal**：相手が無効化された場合、エントリは残るが効力を持たない（`08_authz.md`）。
- **WikiPage 本文中のリンク**：本文はテキストであり、参照の整合をデータ側で保証しない。表示時に到達可否を判定する。

## 11. 未確定（実装フェーズ送り）

1. **ID の具体的な書式**（接頭辞と桁数、採番方式）。画面上に表示され利用者が伝達に使うため、読みやすさと衝突しにくさの両立を実装時に決める。
2. **チャットスペース削除時の添付ディレクトリ**の扱い（残す／隔離する／削除する）。→ `09_runtime_spec.md` で決める。
3. **メールアカウント削除時の MailHeader** の即時削除か遅延削除か。
4. **組織名の変更**に伴うストレージ側ディレクトリの改称の扱い。→ `09_runtime_spec.md`。
5. **全文検索のための索引**をデータとして持つか、都度走査するか（対象：チャットのスペース内検索、Wiki の表題検索、監査ログ）。
6. **繰り返し予定の展開上限**（`end_kind=never` のとき、どこまで先を計算して返すか）。→ `09_runtime_spec.md`。
