# push から配備までを自動で回す（GitLab CI/CD）

`main` に push すると、**ビルド → 検査 → 配備**が順に走る。配備先は
`10.69.134.21` を制御ノードとする Kubernetes クラスタ。

パイプラインの中身は [`.gitlab-ci.yml`](../.gitlab-ci.yml)。ここには、
**それを動かすために1度だけやること**を書く。

## 全体の流れ

```
push（main）
  │
  ├─ build   Dockerfile の runtime 段を組み、レジストリへ push
  │          タグはコミットの短縮SHA。latest は使わない
  │
  ├─ test    Dockerfile の test 段を組む＝fmt・clippy・テストが走る
  │          ビルド段のキャッシュを共有するので依存は組み直さない
  │
  └─ deploy  kustomization の取得元と版を差し替えて apply
             rollout status で**起動を見届ける**まで終わらない
```

**検査が落ちれば配備は走らない。** build が先なのは、検査がビルド成果物
（`target/`）を使い回すため。push 済みのイメージが必ず配備されるわけではない。

準備は §1〜§3。**CI を入れる前から cobalt が動いていたなら、初回だけ §4 が
要る**——既存の Deployment を人が一度消す必要がある。2回目からは push だけで
回る。詰まったら「[詰まったとき](#詰まったとき--症状から原因を引く)」を先に
見ること。**この工程で出る症状は、どれも原因を指していない。**

## 1. Runner を用意する

**専用の VM を1台立てて、そこに置くことを勧める。** クラスタ内に置くと、
Rust のビルド（RocksDB と WASM を含む）がアプリと CPU とメモリを奪い合う。

要るもの：4 vCPU / 8GB 以上、ディスク 50GB 以上、`git.yumewaka.pgw.jp` と
crates.io へ到達できること、そして **`10.69.134.21:6443` へ到達できること**。

```sh
# Docker を入れる
curl -fsSL https://get.docker.com | sh

# Runner を常駐させる
docker run -d --name gitlab-runner --restart always \
  -v /srv/gitlab-runner/config:/etc/gitlab-runner \
  -v /var/run/docker.sock:/var/run/docker.sock \
  gitlab/gitlab-runner:latest
```

GitLab の「Settings → CI/CD → Runners」でプロジェクト用のトークンを取り、

```sh
docker exec -it gitlab-runner gitlab-runner register \
  --non-interactive \
  --url https://git.yumewaka.pgw.jp/ \
  --token <登録トークン> \
  --executor docker \
  --docker-image docker:27-cli \
  --docker-volumes /var/run/docker.sock:/var/run/docker.sock \
  --docker-volumes /cache \
  --run-untagged=true
```

### タグを使うなら、**両方**直すこと

`--run-untagged=true` は「**タグの付いていないジョブも拾う**」という意味。
`.gitlab-ci.yml` のジョブに `tags:` を書いていないので、これが無いと
**条件に合う Runner が1台も無い**状態になり、ジョブは永久に保留になる。

そのとき画面に出るのは「プロジェクトにオンラインの Runner が割り当てられて
いないため、ジョブは停止しています」だが、**この文は原因を指していない**
——Runner はオンラインで、割り当ても済んでいる。合っていないのはタグの条件
だけである。登録をやり直す方向に探しに行くと遠回りになる
（事前検査 2026-09-18 RUN-01）。

Runner を増やして振り分けたいなら、代わりに次の**対で**設定する。
**片方だけでは動かない。**

| どちらか | Runner 側 | `.gitlab-ci.yml` 側 |
|---|---|---|
| 専用1台（推奨） | `--run-untagged=true` | `tags:` は書かない |
| 振り分ける | `--tag-list "cobalt"` | **3ジョブすべて**に `tags: [cobalt]` |

**画面からタグを入れると `run_untagged` は `false` になる**——つまりタグ付き
ジョブ専用に変わる。入れるときは区切りにも注意すること。`auto deploy` と
書くと「空白を含む1個のタグ」になり、`auto` と `deploy` の2個にはならない。

**`docker.sock` を渡しているのは、BuildKit のキャッシュをホストに残すため。**
`dind` にすると毎回まっさらになり、Rust を全部組み直して30分を超える。
渡した以上、このホストは実質このプロジェクト専用になる——ジョブはホストの
Docker を操れる。共用したいなら `dind` にして、遅さを受け入れること。

### キャッシュを刈り取る（置かないと、いずれ溢れる）

残す設計にした以上、**減らす手立ても要る**。cobalt の依存は SurrealDB・
RocksDB・Leptos を含み、`target/` と cargo の取得物は**数十GBに達する**。
押し出すたびに積み上がるので、放っておくと
`no space left on device` でビルドが落ちる（事前検査 2026-09-18 RUN-06）。

Runner ホストに週次で置く。

```sh
# /etc/cron.weekly/gitlab-runner-prune （実行権を付けること）
#!/bin/sh
docker builder prune --filter until=168h -f
docker image prune -a --filter until=168h -f
```

**間隔は「消すとまた30〜40分かかる」ことと引き換えに決める。** 毎日消せば
ディスクは空くが、毎回まっさらから組むのと変わらなくなる。1週間残すのは、
その週に触っている依存が生き残る程度の長さとして選んでいる。

空きが足りているかは、次で見る。

```sh
docker system df          # Build Cache の行が積み上がっていないか
df -h /var/lib/docker
```

## 2. クラスタ側を用意する

制御ノード（`10.69.134.21`）で、あるいは `kubectl` の通る端末で行う。

### 2.0 先に済んでいる必要があること（運用側）

この2つが未了だと、直しようのない止まり方をする
（事前検査 2026-09-17 OPS-01・OPS-02）。

| 何 | 未了だとどうなる | 見分け方 |
|---|---|---|
| GitLab のコンテナレジストリが**有効**であること | `build` の `docker login` で失敗する。`$CI_REGISTRY` 系の変数は**レジストリが有効なときだけ**入るため | 画面にレジストリが見えても当てにならない。`registry.enabled` と `container_registry` が食い違っていた前例がある |
| `cobalt-secrets` のキー名が `COBALT_ENCRYPTION_KEY` であること | 配備は成功するが Pod が `CreateContainerConfigError` で起動しない | `kubectl -n cobalt get secret cobalt-secrets -o jsonpath='{.data}'` |

```sh
# キー名を確かめる（値は出さない）
kubectl -n cobalt get secret cobalt-secrets -o jsonpath='{.data}' | tr ',' '
' | cut -d'"' -f2
```

### 2.1 名前空間と暗号化鍵

**鍵は CI に作らせない。** 人が1度だけ作る。CI に Secret の権限は与えていない。

```sh
kubectl create namespace cobalt

kubectl -n cobalt create secret generic cobalt-secrets \
  --from-literal=COBALT_ENCRYPTION_KEY="$(openssl rand -base64 32)"
```

鍵を失うと、保存済みのメール接続・SSO・メディアサーバの設定は読めなくなる。
**控えを別の場所に保管すること**（`design/05_non_functional.md` §6.1）。

初回だけ、管理者も明示して作る。与えないと仮パスワードが起動記録に1度出る
だけで、Pod を作り直すと消えて誰も入れなくなる（配備報告 F-09）。

```sh
kubectl -n cobalt create secret generic cobalt-bootstrap \
  --from-literal=COBALT_ADMIN_EMAIL=admin@example.jp \
  --from-literal=COBALT_ADMIN_PASSWORD='(十分に長い値)'
```

### 2.2 イメージを取るための資格

**2.0 のレジストリ有効化を先に済ませること。** 無効のままだと、作成画面に
`read_registry` の選択肢が出ない。気づかず別のスコープで作ると、**認証は
通るのにアクセスだけ拒まれる**（`403 access forbidden`）——資格情報の誤りに
見えるが、実際はスコープ不足である。**デプロイトークンのスコープは後から
変更できない**ので、作り直しになる（事前検査 2026-09-18 RUN-03）。

GitLab で「Settings → Repository → Deploy tokens」を作る（スコープは
`read_registry` だけ）。**CI の job token は使わない**——パイプラインが
終われば無効になり、次に Pod が作り直されたとき取得できない。

```sh
kubectl -n cobalt create secret docker-registry gitlab-registry \
  --docker-server=registry.yumewaka.pgw.jp \
  --docker-username='<deploy token のユーザ名>' \
  --docker-password='<deploy token>'
```

トークンが使えるかは、クラスタに入れる前に確かめられる。

```sh
curl -sS -u '<ユーザ名>:<トークン>' \
  "https://git.yumewaka.pgw.jp/jwt/auth?service=container_registry&scope=repository:rust/cobalt:pull" \
  -o /dev/null -w '%{http_code}\n'      # 200 なら通る。403 はスコープ不足
```
### 2.3 CI 用の権限

```sh
kubectl apply -f deploy/k8s/ci-rbac.yaml
```

`cobalt` 名前空間の中だけで、Deployment・Service・Ingress・PVC を扱える
ServiceAccount を作る。**Secret の権限は与えていない。**

### 2.4 kubeconfig を作る

```sh
SERVER=https://10.69.134.21:6443
TOKEN=$(kubectl -n cobalt get secret gitlab-deployer-token -o jsonpath='{.data.token}' | base64 -d)
CA=$(kubectl -n cobalt get secret gitlab-deployer-token -o jsonpath='{.data.ca\.crt}')

cat > gitlab-deployer.kubeconfig <<EOF
apiVersion: v1
kind: Config
clusters:
  - name: cobalt
    cluster:
      server: ${SERVER}
      certificate-authority-data: ${CA}
contexts:
  - name: cobalt
    context:
      cluster: cobalt
      namespace: cobalt
      user: gitlab-deployer
current-context: cobalt
users:
  - name: gitlab-deployer
    user:
      token: ${TOKEN}
EOF
```

通るか確かめる。

```sh
KUBECONFIG=./gitlab-deployer.kubeconfig kubectl -n cobalt get deployment
```

## 3. GitLab 側の設定

### 3.1 CI/CD 変数

「Settings → CI/CD → Variables」で1つだけ登録する。

| キー | 種別 | 値 | 印 |
|---|---|---|---|
| `KUBECONFIG` | **File** | 上で作った `gitlab-deployer.kubeconfig` の中身 | Protected / Masked は**外す**（改行を含むため） |

種別を **File** にすると、GitLab が一時ファイルへ書き出して `KUBECONFIG` に
そのパスを入れる。`kubectl` はそのまま拾う。

レジストリの資格（`CI_REGISTRY*`）は GitLab が自動で入れるので登録は要らない。

### 3.2 コンテナレジストリ

「Settings → General → Visibility」でコンテナレジストリが有効なこと。
イメージは `registry.yumewaka.pgw.jp/rust/cobalt` に入る。

**クラスタの各ノードがこのレジストリへ到達でき、証明書を信用できること。**
自己署名なら、各ノードの containerd にその CA を入れる必要がある。ここが
抜けていると `ImagePullBackOff` になる。

### 3.3 配備先の設定が実環境と合っているか確かめる

**CI は取得元と版しか書き換えない。** 残りはリポジトリに書いてある値が
そのまま当たる。稼働中のクラスタと食い違うと、`apply` が途中で失敗して
**壊れた状態で止まる**（事前検査 2026-09-17 CI-03）。

`deploy/k8s/` の次は、2026-09-17 時点の実環境に合わせてある。クラスタを
作り直したり増やしたりしたら、ここも見直すこと。

| 何を | どこで | いまの値 | 食い違うと |
|---|---|---|---|
| ホスト名と証明書 | `ingress.yaml` の `host` / `tls` | `cobalt.yumewaka.pgw.jp` / `cobalt-tls` | 誰にも当たらず、HTTPS も失われる |
| DB のボリューム | `pvc.yaml` の `cobalt-data` | longhorn 10Gi RWO | 増やすと Longhorn の空きに拒まれ apply ごと落ちる |
| ストレージ | `pvc.yaml` の `cobalt-storage` | 静的NFS `cobalt-storage-nfs` 1Ti RWX | PVC の spec は変更不可なので拒まれる |
| kubectl の版と画像 | `.gitlab-ci.yml` の `KUBECTL_IMAGE` | `alpine/k8s:1.35.8`（クラスタと同じ版） | ±1マイナーを超えると保証の外。**シェルの無い画像は使えない**（下記） |
| 名前空間 | `kustomization.yaml` | `cobalt` | — |

**当たるかどうかは、当てる前に確かめられる。**

```sh
kubectl apply -k deploy/k8s --dry-run=server
```

`deploy` 段はこれを本番の `apply` の前に必ず通す。admission webhook も
変更不可項目の検査もここで効くので、壊す手前で止まる。

## 4. 初回だけ要ること — 既にある Deployment を消す

**CI を入れる前から cobalt が動いていたなら、初回は必ずここで詰まる。**

```
The Deployment "cobalt" is invalid: spec.selector:
  Invalid value: {"matchLabels":{"app.kubernetes.io/name":"cobalt"}}:
  field is immutable
```

`deploy/k8s/` は `app.kubernetes.io/name: cobalt` を使う（Deployment の
selector・Pod ラベル・Service の selector の3箇所で揃えてある）。CI 導入前の
配備が別のラベル（たとえば `app: cobalt`）で作られていると、**`spec.selector`
は変更できない**ので `apply` では移せない（事前検査 2026-09-18 RUN-02）。

「変更できない項目」という文面からラベルの命名の話だと気づきにくい。**初回に
一度だけ、人が消す。**

```sh
kubectl -n cobalt delete deployment cobalt
```

**PVC は別のオブジェクトなので残る。データは失われない。** CI の
ServiceAccount に `delete` の権限は無く（意図どおり）、CI では行えない。
cobalt はどのみち `Recreate` で入れ替わるたびに止まるので、一度きりの削除は
通常の配備と同じ重さである。

### 止まる時間を短くする順序

初回ビルドは30〜40分かかる。**先に消すと、その間ずっと止まる。**
次の順なら1〜2分で済む。

| 順 | すること | 状態 |
|---|---|---|
| 1 | `main` へ push | 稼働したまま。`deploy` は dry-run で止まる |
| 2 | `build` の成功を確認 | 稼働したまま |
| 3 | `kubectl -n cobalt delete deployment cobalt` | **ここから停止** |
| 4 | GitLab で `deploy` ジョブだけ再実行 | イメージは組み上がっているので約1分 |

**この順が成り立つのは、`deploy` が本番の `apply` の前に
`--dry-run=server` を通しているからである。** selector の食い違いは検証の
段階で捕まり、実際の `apply` へ進まないので、稼働中の Ingress や Service に
は触れない。

2回目以降は要らない。ここから先は push だけで回る。

## 5. 動かす

```sh
git push origin main
```

GitLab の「Build → Pipelines」で3段が緑になれば配備済み。

```sh
kubectl -n cobalt get pods
kubectl -n cobalt rollout status deployment/cobalt
```

## 詰まったとき — 症状から原因を引く

**ここに挙げた症状は、どれも原因を指していない。** 文面どおりに探すと
遠回りになるので、先にこの表を見ること（事前検査 2026-09-18）。

| 症状 | 読めてしまう原因 | 実際の原因 | どこを見るか |
|---|---|---|---|
| ジョブが永久に保留。「オンラインの Runner が割り当てられていない」 | Runner の登録が失敗している | **タグの条件が合っていない。** Runner は割り当て済みで稼働中 | `--run-untagged=true`、または `tags:` との対（§1） |
| `docker login` で失敗。`$CI_REGISTRY` が空 | 資格情報の設定漏れ | **レジストリが無効。** 変数は有効なときだけ入る。画面に見えていても当てにならない | §2.0 |
| レジストリへ `403 access forbidden`。認証自体は通る | トークンの値が違う | **スコープ不足。** レジストリ無効時に作ると `read_registry` を選べない。後から変更できない | §2.2 |
| `field is immutable`（`spec.selector`） | マニフェストの書き間違い | **既存の配備とラベルの命名が違う。** `apply` では移せない | §4（初回だけ人が消す） |
| Pod が `CreateContainerConfigError` | イメージが壊れている | **Secret のキー名が違う。** `COBALT_ENCRYPTION_KEY` が要る | §2.0 |
| Pod が `ImagePullBackOff` | ビルドの失敗 | **取得元か資格。** 手で `apply -k` した場合は `localhost/cobalt:latest` を掴んでいる（既定値は意図的に成立しない値） | §2.2、`kustomization.yaml` |
| PVC が `Pending` のまま。Pod は `FailedScheduling` | クラスタの容量不足 | **`storageClassName` の指定漏れか、稼働中との食い違い** | §3.3 |
| 層は全部 `Pushed` なのに `blob unknown to registry` | 押し出しの取りこぼし | **言われている `blob` は実はマニフェスト。** BuildKit が作る attestation をレジストリが受け取れない | `--provenance=false --sbom=false`（`.gitlab-ci.yml`） |
| ビルドが `no space left on device` | イメージが大きすぎる | **キャッシュの積み上がり。** 残す設計なので、刈り取りを置いていないと溢れる | §1 のキャッシュを刈り取る |
| `test` 段で `'cargo-fmt' is not installed for the toolchain` | イメージの作り損ね | **版を据え置くと component が付いてこない。** 同梱されているのは stable 用 | `rust-toolchain.toml` の `components` |
| `deploy` 段で `unknown command "sh" for "kubectl"` | kubectl の使い方の誤り | **ジョブ画像にシェルが無い。** Runner はスクリプトをシェル経由で起動する | `KUBECTL_IMAGE`（下記） |

## 覚えておくこと

- **初回のビルドは30〜40分かかる。** 依存と工具鎖を1から組むため。2回目
  以降はキャッシュが効いて数分で終わる。Runner を作り直すとキャッシュも
  消えるので、また初回の時間がかかる。
- **入れ替えの間、短い停止時間が出る。** 組み込みの RocksDB は同時に1つしか
  開けないため `replicas: 1` かつ `Recreate`——古い Pod が止まってから新しい
  のが起きる。無停止にはできない。
- **`/readyz` が 200 になるまで `rollout status` は終わらない。** データベース
  に実際に問うているので、起動に失敗していればパイプラインも失敗する
  （改善計画 2026-09-10 型1）。
- **戻したいとき**は、GitLab のパイプライン一覧から前のコミットの `deploy`
  ジョブを再実行する。イメージはコミットSHAで残っているので、その版がそのまま
  戻る。データベースの中身は戻らない——入れ替えで壊れる変更を入れたなら、
  復旧はアプリの F-16（バックアップ・復旧）で行う。
  **ただし戻せるのはレジストリに残っている版まで。** 保持ポリシー
  （`keep_n` / `older_than`）より古い版は消えている。どこまで戻せる必要が
  あるかは、保持期間を決めるときに運用と揃えておくこと。
- **ジョブ画像にはシェルが要る。** GitLab Runner はスクリプトをシェル経由で
  起動するので、`registry.k8s.io/kubectl` のような distroless は使えない
  ——`kubectl sh -c "…"` となって1行も走らずに落ちる。`entrypoint: [""]` で
  上書きしても直らない（シェルそのものが無いため）。`alpine/k8s` を使っている
  のはそのため（事前検査 2026-09-18 RUN-08）。
- **配るイメージから記号表を落としている**（`Cargo.toml` の
  `[profile.release] strip = true`）。220MB が 133MB になる代わりに、
  panic の backtrace から関数名が消える。名前が要る事態になったら、その行を
  外して組み直せば戻る（事前検査 2026-09-18 RUN-05）。
- **鍵と管理者パスワードは CI の外にある。** 意図してそうしている。CI に
  Secret の権限は与えていない。
- **配備の管理元がリポジトリ側へ移る。** 稼働中の cobalt は運用側の
  オーバーレイから配備されていた。CI を通した後は**そちらから当てないこと**
  ——両方から当てると設定が行き来する（事前検査 2026-09-17）。
- **`apply` の前に `--dry-run=server` を通している。** `apply` は途中で
  失敗しても、そこまでに通った分は残る。Ingress だけ書き換わって Pod が
  立たない、という壊れ方を防ぐため（CI-03）。
