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
  --docker-volumes /cache
```

**`docker.sock` を渡しているのは、BuildKit のキャッシュをホストに残すため。**
`dind` にすると毎回まっさらになり、Rust を全部組み直して30分を超える。
渡した以上、このホストは実質このプロジェクト専用になる——ジョブはホストの
Docker を操れる。共用したいなら `dind` にして、遅さを受け入れること。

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

GitLab で「Settings → Repository → Deploy tokens」を作る（スコープは
`read_registry` だけ）。**CI の job token は使わない**——パイプラインが
終われば無効になり、次に Pod が作り直されたとき取得できない。

```sh
kubectl -n cobalt create secret docker-registry gitlab-registry \
  --docker-server=registry.yumewaka.pgw.jp \
  --docker-username='<deploy token のユーザ名>' \
  --docker-password='<deploy token>'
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
| kubectl の版 | `.gitlab-ci.yml` の `KUBECTL_IMAGE` | v1.35.7（クラスタと同じ） | ±1マイナーを超えると保証の外 |
| 名前空間 | `kustomization.yaml` | `cobalt` | — |

**当たるかどうかは、当てる前に確かめられる。**

```sh
kubectl apply -k deploy/k8s --dry-run=server
```

`deploy` 段はこれを本番の `apply` の前に必ず通す。admission webhook も
変更不可項目の検査もここで効くので、壊す手前で止まる。

## 4. 動かす

```sh
git push origin main
```

GitLab の「Build → Pipelines」で3段が緑になれば配備済み。

```sh
kubectl -n cobalt get pods
kubectl -n cobalt rollout status deployment/cobalt
```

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
- **鍵と管理者パスワードは CI の外にある。** 意図してそうしている。CI に
  Secret の権限は与えていない。
- **配備の管理元がリポジトリ側へ移る。** 稼働中の cobalt は運用側の
  オーバーレイから配備されていた。CI を通した後は**そちらから当てないこと**
  ——両方から当てると設定が行き来する（事前検査 2026-09-17）。
- **`apply` の前に `--dry-run=server` を通している。** `apply` は途中で
  失敗しても、そこまでに通った分は残る。Ingress だけ書き換わって Pod が
  立たない、という壊れ方を防ぐため（CI-03）。
