# デザイントークン：cobalt

| 項目 | 内容 |
|---|---|
| ドキュメントバージョン | 0.1 |
| 最終更新日 | 2026-08-08 |
| ステータス | ドラフト |

色・余白・フォントなどを一元管理し、画面仕様から参照する。実装時はこの値を単一の情報源（Single Source of Truth）とする。

**方針**：ライトテーマを基本とし、ダークテーマは同じトークン名で値を差し替える形で提供する。プロダクト名にちなみ、アクセントはコバルトブルー系を用いる。長時間の業務利用を前提に、彩度の高い色は主要アクションと状態表示に限定し、面積の大きい領域は無彩色に近い色で構成する。

## 1. カラー

### 1.1 基本（ライトテーマ）

| トークン名 | 用途 | 値 |
|---|---|---|
| color.primary | 主要アクション（送信・保存・参加） | #1F4FD8 |
| color.primary-hover | 主要アクションのホバー | #1A43B8 |
| color.primary-weak | 選択中の行の背景、強調の下地 | #E8EEFC |
| color.on-primary | primary 上の文字 | #FFFFFF |
| color.bg | アプリ全体の背景 | #FFFFFF |
| color.bg-subtle | ペイン2・カードの背景 | #F6F7F9 |
| color.bg-nav | 機能切替バーの背景 | #16233D |
| color.on-nav | 機能切替バーのアイコン | #9FB0CC |
| color.on-nav-active | 機能切替バーの選択中アイコン | #FFFFFF |
| color.text | 本文 | #1B1F27 |
| color.text-muted | 補助テキスト（日時・件数・注記） | #5C6473 |
| color.text-disabled | 無効状態の文字 | #9AA1AE |
| color.border | 罫線・区切り | #E3E6EB |
| color.border-strong | 入力欄の枠線 | #C4C9D2 |
| color.focus | フォーカスリング | #1F4FD8 |
| color.danger | エラー・破壊的操作 | #C6262E |
| color.danger-weak | エラーの下地 | #FDECEC |
| color.warning | 警告（容量逼迫・接続不安定） | #B26A00 |
| color.warning-weak | 警告の下地 | #FDF3E3 |
| color.success | 成功・接続OK | #17803D |
| color.success-weak | 成功の下地 | #E7F5EC |
| color.info | 情報・進行中 | #1F6FB2 |
| color.overlay | モーダルの背面 | rgba(16, 22, 34, .45) |

### 1.2 ダークテーマ（差し替え値）

| トークン名 | 値 |
|---|---|
| color.primary | #5B87F5 |
| color.primary-hover | #7BA0F8 |
| color.primary-weak | #1B2740 |
| color.on-primary | #0C1220 |
| color.bg | #12161F |
| color.bg-subtle | #1A1F2B |
| color.bg-nav | #0C1018 |
| color.on-nav | #7E8CA6 |
| color.on-nav-active | #FFFFFF |
| color.text | #E7EAF0 |
| color.text-muted | #9AA3B2 |
| color.text-disabled | #666E7D |
| color.border | #2A303C |
| color.border-strong | #3B4353 |
| color.danger | #F0736F |
| color.danger-weak | #33191A |
| color.warning | #E0A233 |
| color.warning-weak | #302518 |
| color.success | #4FBE7B |
| color.success-weak | #16291D |
| color.info | #63A8DC |
| color.overlay | rgba(0, 0, 0, .6) |

### 1.3 機能の識別色

機能切替バーのバッジ、通知の種別アイコン、カレンダー上の予定などで使う。面積を持たせず、点・線・アイコンに用いる。

| トークン名 | 機能 | 値 |
|---|---|---|
| color.feature.chat | Chat | #2F80ED |
| color.feature.storage | Webストレージ | #7A5AF8 |
| color.feature.mail | メール | #0E9F9F |
| color.feature.schedule | スケジュール | #E2725B |
| color.feature.meeting | Web会議 | #C2478E |
| color.feature.wiki | Wiki | #4B8C3B |
| color.feature.admin | 管理・システム設定 | #5C6473 |

### 1.4 ユーザ識別色（カレンダーの重ね表示・アバター）

順に割り当てる8色。地の色に対して十分なコントラストを持たせる。

| # | 値 |
|---|---|
| 1 | #2F6FD0 |
| 2 | #C2478E |
| 3 | #0E8F73 |
| 4 | #B4761E |
| 5 | #6B57C7 |
| 6 | #B5453F |
| 7 | #40808C |
| 8 | #7A8A2E |

## 2. タイポグラフィ

| トークン名 | 用途 | サイズ / 行間 / 太さ |
|---|---|---|
| font.title | 画面タイトル | 20px / 1.4 / 600 |
| font.heading | セクション見出し | 16px / 1.5 / 600 |
| font.body | 本文・入力欄 | 14px / 1.7 / 400 |
| font.body-strong | 強調（未読・メンション） | 14px / 1.7 / 600 |
| font.caption | 補助（日時・件数・注記） | 12px / 1.5 / 400 |
| font.mono | コード・ID・パス | 13px / 1.6 / 400（等幅） |

| 項目 | 内容 |
|---|---|
| 書体（和文） | システムの日本語UIフォントを優先し、指定できない場合はゴシック体にフォールバックする |
| 書体（欧文・数字） | システムのUIフォント |
| 書体（等幅） | システムの等幅フォント |
| 行長 | 本文の1行は最大80文字程度に収める（Wiki・メール本文の描画領域に上限幅を設ける） |

> 本文の行間を 1.7 と広めに取る。チャット・Wiki・メールなど、まとまった量の日本語を読む時間が長いため。

## 3. スペーシング（余白）

| トークン名 | 値 | 主な用途 |
|---|---|---|
| space.xs | 4px | アイコンと文字の間 |
| space.sm | 8px | 部品内部の余白、チップの間隔 |
| space.md | 16px | 部品間、カード内部の余白 |
| space.lg | 24px | セクション間 |
| space.xl | 32px | ペインの内側余白 |
| space.2xl | 48px | 空状態の中央配置まわり |

## 4. レイアウト

| トークン名 | 値 | 用途 |
|---|---|---|
| layout.nav-width | 56px | 機能切替バー（ペイン1）の幅 |
| layout.pane2-width | 280px | 機能内リスト（ペイン2）の既定幅。240〜400px で変更可 |
| layout.header-height | 48px | ヘッダーの高さ |
| layout.content-max | 960px | 本文の最大幅（Wiki・メール本文） |
| layout.min-width | 1024px | **広い画面での**最小幅。1023px以下では解除し、幅なりに畳む（2026-09-20） |
| layout.row-height | 36px | 一覧の1行の高さ。表示密度「高密度」（S-13-5 C-13-15）では 28px（2026-12-25） |
| layout.touch-target | 32px | クリック可能領域の最小寸法。「高密度」では 28px、640px 以下では 44px が優先する |

## 5. 角丸・影・線

| トークン名 | 用途 | 値 |
|---|---|---|
| radius.sm | 入力欄・ボタン | 4px |
| radius.md | カード・モーダル | 8px |
| radius.full | アバター・チップ | 9999px |
| border.width | 標準の罫線 | 1px |
| focus.ring | フォーカス表示 | 0 0 0 2px color.bg, 0 0 0 4px color.focus |
| elevation.1 | ドロップダウン・ポップオーバー | 0 1px 3px rgba(16,22,34,.12) |
| elevation.2 | モーダル・トースト | 0 8px 24px rgba(16,22,34,.18) |

## 6. モーション

| トークン名 | 値 | 用途 |
|---|---|---|
| motion.fast | 120ms | ホバー・押下の反応 |
| motion.normal | 200ms | パネルの開閉、モード切替 |
| motion.slow | 320ms | モーダルの出現 |
| motion.easing | cubic-bezier(.2, 0, .2, 1) | 全般 |

- 利用者のOS設定で「動きを減らす」が有効な場合、装飾的なアニメーションを行わない（状態変化は即座に反映する）。

## 7. アイコン・その他

| 項目 | 内容 |
|---|---|
| アイコンセット | 線幅の揃った単一のセットを用いる（塗りと線を混在させない） |
| 標準アイコンサイズ | 20px（機能切替バーは24px） |
| アバター | 円形。画像が無い場合は氏名の頭文字＋ユーザ識別色 |
| 状態の表し方 | 色のみで区別せず、必ずアイコンまたは文言を併用する |
| 未読の表し方 | 太字＋行頭の●（color.primary） |
| メンションの表し方 | 太字＋左端の縦線（color.primary、幅3px） |
| 削除済みの表し方 | color.text-muted ＋ 名称の後ろに「（削除済み）」 |
| 空状態 | 中央に説明文（font.body・color.text-muted）と、可能なら主要アクション |
| トースト | 画面右下。成功は4秒で自動的に消え、エラーは手動で閉じるまで残る |

## 8. 適用の原則

- **面積の大きい領域に彩度の高い色を使わない**。背景は color.bg / color.bg-subtle、機能切替バーのみ color.bg-nav を使う。
- **primary は1画面に1つの主要アクション**に限る。副次的な操作は枠線のみのボタンとする。
- **danger は破壊的操作にのみ**使う。エラーの表示は danger-weak を下地に、文字は color.text とする。
- 権限が無い操作は表示しないため、無効状態（color.text-disabled）は主に「処理中」「入力条件を満たしていない」場合に用いる。
- ダークテーマではコントラストが過剰にならないよう、純白（#FFFFFF）を本文に用いない。
