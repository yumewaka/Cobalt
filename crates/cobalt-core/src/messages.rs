//! User-facing wording.
//!
//! `design/05_non_functional.md` §9 requires the phrasing to live outside the
//! logic so it can be swapped without touching behaviour; the screen
//! specifications fix the exact sentences, so they are gathered here and
//! referenced by name from both the server and the UI.

// --- 共通の状態（screen_common.md §3） ---

/// 参照権限のない対象を直接指定したとき。対象の存在は明かさない。
pub const FORBIDDEN: &str = "この情報を参照する権限がありません";
/// 対象が存在しないとき。
pub const NOT_FOUND: &str = "指定された情報は見つかりませんでした";
/// 取得に失敗したとき。
pub const LOAD_FAILED: &str = "読み込みに失敗しました。時間をおいて再試行してください";
/// 一覧が0件のとき。
pub const EMPTY: &str = "表示できるものがありません";
/// 絞り込みの結果が0件のとき。
pub const NO_MATCH: &str = "一致するものがありません";
/// サーバとの接続が切れたとき。
pub const OFFLINE: &str = "サーバに接続できません。再接続しています…";
/// セッションが無効になったとき。
pub const SESSION_EXPIRED: &str = "セッションの有効期限が切れました。もう一度ログインしてください";
/// 権限のない操作をサーバが拒否したとき。
pub const OPERATION_FORBIDDEN: &str = "この操作を行う権限がありません";
/// 保存に成功したとき。
pub const SAVED: &str = "保存しました";
/// 保存に失敗したとき。
pub const SAVE_FAILED: &str = "保存に失敗しました。時間をおいて再試行してください";
/// 削除（無効化）に成功したとき。
pub const DELETED: &str = "削除しました";
/// 編集中の内容を捨てる確認。
pub const DISCARD_CONFIRM: &str = "編集中の内容を破棄しますか？";
/// 識別子の書式が不正なとき。
pub const INVALID_ID: &str = "IDの形式が正しくありません";

// --- 共通の入力検証（screen_common.md §5） ---

/// 名称の長さ違反。
pub const NAME_LENGTH: &str = "名称は1〜100文字で入力してください";
/// メールアドレスの書式違反。
pub const EMAIL_FORMAT: &str = "メールアドレスの形式が正しくありません";
/// 付加情報の長さ違反。
pub const EXTRA_INFO_LENGTH: &str = "付加情報は200文字以内で入力してください";
/// 同一スコープ内での名称重複。
pub const NAME_DUPLICATE: &str = "同じ名称が既に存在します";

/// 「<項目名>は必須です」を組み立てる。
pub fn required(field_label: &str) -> String {
    format!("{field_label}は必須です")
}

// --- ログイン（screen_login.md §3） ---

/// 識別子またはパスワードが一致しないとき。どちらが誤りかは示さない。
pub const LOGIN_FAILED: &str = "ユーザIDまたはパスワードが正しくありません";
/// SSO 認証は成功したが cobalt にユーザが存在しないとき。
pub const LOGIN_NOT_REGISTERED: &str =
    "このアカウントは cobalt に登録されていません。管理者に登録を依頼してください";
/// SSO の認可フローが失敗・中断したとき。
pub const LOGIN_SSO_UNREGISTERED: &str =
    "このアカウントは cobalt に登録されていません。管理者に登録を依頼してください";
pub const LOGIN_SSO_FAILED: &str = "SSO でのログインに失敗しました。時間をおいて再試行してください";
/// サーバに到達できないとき。
pub const LOGIN_UNREACHABLE: &str = "サーバに接続できません。ネットワークを確認してください";
/// ユーザIDが未入力のとき。
pub const LOGIN_ID_REQUIRED: &str = "ユーザIDを入力してください";
/// パスワードが未入力のとき。
pub const LOGIN_PASSWORD_REQUIRED: &str = "パスワードを入力してください";
/// 認証失敗が連続してロックされたとき。残りの待ち時間を添える。
pub const LOGIN_LOCKED: &str = "試行回数の上限に達しました。しばらく待ってから再試行してください";
/// 新パスワードと確認が一致しないとき。
pub const PASSWORD_MISMATCH: &str = "新しいパスワードが一致しません";
/// 新パスワードが現在のものと同一のとき。
pub const PASSWORD_UNCHANGED: &str = "新しいパスワードは現在のものと異なる必要があります";
/// 個人設定でのパスワード変更で、現在のものが合わないとき（S-13-2 E-13-04）。
pub const CURRENT_PASSWORD_WRONG: &str = "現在のパスワードが正しくありません";

/// パスワードの要件を満たさないときの文言を、実際の設定値から組み立てる。
pub fn password_policy(min_length: usize, requirements: &str) -> String {
    format!("パスワードは{min_length}文字以上で、{requirements}を含む必要があります")
}

// --- 組織・ユーザ（08_authz.md §3・09_runtime_spec.md §3） ---

/// 所属していない組織への管理権限を付与しようとしたとき。
pub const GRANT_OUTSIDE_ORG: &str = "所属していない組織に対する管理権限は付与できません";
/// 有効な所属が0件になる操作。
pub const AFFILIATION_REQUIRED: &str = "ユーザは1つ以上の組織に所属している必要があります";
/// 「管理者」組織のメンバーを0人にする操作。
pub const LAST_SYSTEM_ADMIN: &str = "「管理者」組織のメンバーを0人にすることはできません";
/// 「管理者」組織そのものへの変更。
pub const SYSTEM_ORG_IMMUTABLE: &str = "「管理者」組織は変更・削除できません";
/// 「管理者」組織に部署を作ろうとしたとき。
pub const SYSTEM_ORG_NO_DEPARTMENT: &str = "「管理者」組織に部署は作成できません";
/// 自分自身を無効化しようとしたとき。
pub const CANNOT_DISABLE_SELF: &str = "自分自身を無効化することはできません";
/// 越境検索で存在しない組織IDを指定したとき。組織名は返さない。
pub const CROSS_ORG_NOT_FOUND: &str = "指定された組織IDは存在しません";

/// 削除済みの対象に添える接尾辞（`design/06_design_tokens.md` §7）。
pub const DELETED_SUFFIX: &str = "（削除済み）";

// --- スケジュール（screen_schedule.md §5） ---

/// 件名の長さ違反。
pub const EVENT_TITLE_LENGTH: &str = "件名は1〜200文字で入力してください";
/// 開始日時が空。
pub const EVENT_START_REQUIRED: &str = "開始日時は必須です";
/// 終了が開始より前・同時。
pub const EVENT_END_BEFORE_START: &str = "終了日時は開始日時より後にしてください";
/// 場所の長さ違反。
pub const EVENT_LOCATION_LENGTH: &str = "場所は200文字以内で入力してください";
/// メモの長さ違反。
pub const EVENT_NOTE_LENGTH: &str = "メモは5,000文字以内で入力してください";
/// 繰り返しの終了日が開始より前。
pub const RECURRENCE_UNTIL_BEFORE_START: &str = "終了日は開始日より後にしてください";
/// 繰り返し回数の範囲違反。
pub const RECURRENCE_COUNT_RANGE: &str = "繰り返し回数は1〜500の範囲で入力してください";
/// 他組織のユーザを招待しようとしたとき（08_authz §8.2）。
pub const EVENT_INVITE_OUTSIDE_ORG: &str = "他組織のユーザーは招待できません";
/// 他組織のユーザの予定を指定したとき。
pub const EVENT_OTHER_ORGANIZATION: &str = "他の組織のユーザーの予定は参照できません";

// --- Chat（screen_chat.md §3・§5） ---

/// 本文が長すぎるとき。
pub const MESSAGE_TOO_LONG: &str = "メッセージは10,000文字以内で入力してください";
/// 本文も添付も無いまま送ろうとしたとき。E-06-06 は送信自体を止めるので、
/// これは画面を経由しない経路への保険。
pub const MESSAGE_EMPTY: &str = "メッセージを入力してください";
/// 添付用のディレクトリを用意できずスペースを作れなかったとき（E-06-03）。
pub const SPACE_DIR_FAILED: &str = "添付用の領域を作成できませんでした。管理者に連絡してください";
/// 編集権限保持者が0人になる操作（E-06-21・E-06-22）。
pub const SPACE_NEEDS_EDITOR: &str = "編集権限を持つメンバーが必要です";
/// 自分以外のメッセージを編集・取り消ししようとしたとき（`08_authz.md` §4.2）。
pub const MESSAGE_NOT_YOURS: &str = "自分のメッセージだけを編集・取り消しできます";
/// 取り消し済みのメッセージへの操作。
pub const MESSAGE_REVOKED: &str = "このメッセージは取り消されました";

// --- システム設定（screen_settings.md §5） ---

/// root パス・バックアップ保存先が使えないとき（E-14-02・E-14-18）。
pub const PATH_NOT_WRITABLE: &str = "指定されたパスに書き込めません。パスと権限を確認してください";
/// 1ファイルの上限・保持世代数の範囲違反。
pub const RANGE_1_TO_100: &str = "1〜100 の範囲で入力してください";
/// 組織ごとの上限の範囲違反（0は無制限）。
pub const NOT_NEGATIVE: &str = "0以上の値を入力してください";
/// 発行者URLの綴り違反。`http` を許すと資格情報が平文で飛ぶ。
pub const SSO_ISSUER_SCHEME: &str = "発行者URLは https で始まる必要があります";
/// SSO 有効時にクライアントIDが空。
pub const SSO_CLIENT_ID_REQUIRED: &str = "クライアントIDを入力してください";
/// SSO 有効時にクライアント秘密が空。
pub const SSO_CLIENT_SECRET_REQUIRED: &str = "クライアント秘密を入力してください";
/// SSO 有効時に突合キーが未選択。
pub const SSO_MATCH_KEY_REQUIRED: &str = "ユーザ突合キーを選択してください";
/// パスワード最小文字数の範囲違反。
pub const RANGE_8_TO_128: &str = "8〜128 の範囲で入力してください";
/// セッション有効期間（通常）の範囲違反。
pub const RANGE_1_TO_24: &str = "1〜24 の範囲で入力してください";
/// セッション有効期間（保持時）の範囲違反。
pub const RANGE_1_TO_90: &str = "1〜90 の範囲で入力してください";
/// ログイン試行の上限の範囲違反。
pub const RANGE_3_TO_20: &str = "3〜20 の範囲で入力してください";
/// SMTP サーバ名の形式違反。
pub const HOST_NAME_INVALID: &str = "サーバ名の形式が正しくありません";
/// ポート番号の範囲違反。§5 はポートを「1〜65535」と定めるが文言を挙げていない
/// ため、範囲を数字で言う形に揃えた。
pub const PORT_RANGE: &str = "ポートは1〜65535の範囲で入力してください";
/// バックアップ保存先がストレージ root の配下（§5）。root ごと失う置き方を防ぐ。
pub const BACKUP_INSIDE_STORAGE: &str =
    "バックアップ保存先にストレージ root の配下は指定できません";

// --- Wiki（screen_wiki.md §5） ---

/// 表題の長さ違反。
pub const WIKI_TITLE_LENGTH: &str = "表題は1〜200文字で入力してください";
/// 本文が上限（1MB、`05_non_functional.md` §2）を超えたとき。
pub const WIKI_BODY_TOO_LONG: &str = "本文が長すぎます";
/// 公開にしたのに範囲が空。
pub const WIKI_SCOPE_REQUIRED: &str = "公開範囲を指定してください";
/// 他組織の部署を公開範囲に入れようとしたとき（08_authz §6）。
pub const WIKI_SCOPE_OUTSIDE_ORG: &str = "他組織の部署は公開範囲に指定できません";
/// 他組織のユーザに編集権を渡そうとしたとき。
pub const WIKI_EDITOR_OUTSIDE_ORG: &str = "他組織のユーザーには編集権を付与できません";
/// 挿入する外部URLの綴り違反。
pub const URL_SCHEME_INVALID: &str = "URL の形式が正しくありません";
/// 他者が先に保存していたとき（§3 編集競合）。
pub const WIKI_CONFLICT: &str = "この Wiki は他のユーザーによって更新されました";

// --- プロジェクト・課題・勤怠・申請（第2フェーズ） -------------------------

/// プロジェクト名の綴り違反（07 §12.1）。
pub const PROJECT_NAME_LENGTH: &str = "プロジェクト名は200文字以内で入力してください";
/// マネージャーが0人になる操作（08_authz §12）。誰も単価を直せなくなる。
pub const PROJECT_NEEDS_MANAGER: &str = "マネージャーを0人にはできません";
/// 他組織のユーザをプロジェクトに入れようとしたとき。越境しない。
pub const PROJECT_MEMBER_OUTSIDE_ORG: &str = "他組織のユーザーはプロジェクトに追加できません";
/// 他組織の部署に紐づけようとしたとき。
pub const PROJECT_DEPARTMENT_OUTSIDE_ORG: &str = "他組織の部署は指定できません";
/// 同じ人を二度並べたとき。役割がどちらか読めない。
pub const PROJECT_MEMBER_DUPLICATE: &str = "同じユーザを二重に追加できません";
/// 期間の終わりが始まりより前。
pub const PERIOD_REVERSED: &str = "終了日は開始日以降を指定してください";
/// 課題の表題の綴り違反（07 §12.3）。
pub const ISSUE_TITLE_LENGTH: &str = "タイトルは200文字以内で入力してください";
/// 進捗率が範囲外。
pub const ISSUE_PROGRESS_RANGE: &str = "進捗率は0〜100で入力してください";
/// 期限が開始日より前。
pub const ISSUE_DUE_BEFORE_START: &str = "期限は開始日以降を指定してください";
/// プロジェクトの参加者でない相手を担当にしようとしたとき。
pub const ISSUE_ASSIGNEE_OUTSIDE_PROJECT: &str =
    "プロジェクトに参加していないユーザは指定できません";
/// 主たる所属が決まっていない状態で勤怠を始めようとしたとき（09 §12.1）。
pub const PRIMARY_AFFILIATION_REQUIRED: &str =
    "主たる所属の組織を選んでください。残業の基準がこの組織の36協定で決まります";
/// 休暇が受理されている日を触ろうとしたとき。
pub const ATTENDANCE_ON_LEAVE: &str = "休暇が受理されている日は入力できません";
/// 作業明細の時間が空。
pub const WORK_DETAIL_EMPTY: &str = "作業時間を入力してください";
/// 作業明細の対象が未選択。
pub const WORK_DETAIL_NO_TARGET: &str = "作業の対象を選んでください";
/// 様式名の綴り違反（07 §13.1）。
pub const FORM_NAME_LENGTH: &str = "様式名は100文字以内で入力してください";
/// 段数が範囲外。
pub const FORM_STEPS_RANGE: &str = "段数は1〜5で指定してください";
/// 入力項目が空。
pub const FORM_FIELDS_REQUIRED: &str = "入力項目を1つ以上定義してください";
/// 項目のキーが重複。値の対応づけができない。
pub const FORM_KEY_DUPLICATE: &str = "項目のキーが重複しています";
/// 休暇の様式に日付範囲が無い（07 §13.6）。受理されても何日を休むのか読めない。
pub const FORM_LEAVE_NEEDS_RANGE: &str = "休暇の様式には日付範囲の項目が必要です";
/// 経路を組み立てられない（09 §13.1）。無関係な部署へ回さず、設定の不備を示す。
pub const REQUEST_NO_APPROVER: &str =
    "承認者が決まりません。所属部署または管理権限の設定を確認してください";
/// 既に決着している申請への操作。
pub const REQUEST_ALREADY_SETTLED: &str = "この申請は既に決着しています";
/// 差し戻されていない申請を出し直そうとしたとき（E-19-07）。
pub const REQUEST_NOT_RETURNED: &str = "差し戻された申請だけを直して出し直せます";
/// 却下・差し戻しに理由が無い。
pub const DECISION_REASON_REQUIRED: &str = "理由を入力してください";
/// 項目のキーに使えない字が混じっている。値の対応づけの鍵になるため。
pub const FORM_KEY_CHARSET: &str = "項目のキーは英数字と _ で入力してください";
/// 期間の重なる委任（09 §13.5）。どちらが効くのか読めなくなる。
pub const DELEGATION_OVERLAP: &str = "期間の重なる委任は設定できません";
/// 代理人が別の組織の人（08_authz §15.2）。
pub const DELEGATION_OTHER_ORGANIZATION: &str = "代理人は同じ組織の人から選んでください";
/// 自分を自分の代理にしようとした。委任にならない。
pub const DELEGATION_SELF: &str = "自分を代理人にはできません";
