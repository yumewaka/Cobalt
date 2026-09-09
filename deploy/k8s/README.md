# cobalt を Kubernetes に置く

単一バイナリで、外に要るのは**書き込めるボリューム2つ**だけ。Web会議を使う
なら、別に [`deploy/media/`](../media/) のメディア基盤が要る。

```sh
kubectl apply -k deploy/k8s/
```

`kustomization.yaml` の `namespace` と `images` を先に自分の環境に合わせること。

## 先に決めること

| 何を | どこで | 既定のままだと |
|---|---|---|
| namespace | `kustomization.yaml` | `default` に入る |
| イメージの取得元 | `kustomization.yaml` の `images:` | **`docker.io/library/cobalt:latest` を取りに行く**（下記） |
| ストレージクラス | `pvc.yaml` の `storageClassName` | 既定クラスの無いクラスタでは PVC が永久に `Pending` |
| ホスト名 | `ingress.yaml` の `host` | 何にも当たらない |
| 暗号化鍵 | `secret.yaml` | **起動しない**（意図した動作） |

## イメージ名には取得元を書く

`cobalt:latest` のように書くと、Kubernetes は
**`docker.io/library/cobalt:latest`** と解釈する。ノードに無ければ Docker Hub
の同名の別物を取りに行く経路が開いたままになる（配備報告 2026-09-09 F-06）。

`kustomization.yaml` の `images:` で、自分のレジストリを必ず指定すること。

## 初回起動と、初期管理者

**`COBALT_ADMIN_PASSWORD` を与えて起こすこと。** 与えないと仮パスワードが
自動で作られ、**起動記録に1度だけ**出る。Kubernetes では Pod を作り直すと
その記録ごと消え、誰も入れなくなる（配備報告 2026-09-09 F-09）。

```sh
kubectl create secret generic cobalt-bootstrap \
  --from-literal=COBALT_ADMIN_EMAIL=admin@example.jp \
  --from-literal=COBALT_ADMIN_PASSWORD='(十分に長い値)'
```

初回ログイン後にパスワードの変更を求められる（S-01-2）。落ち着いたら
`deployment.yaml` からこの Secret の参照を外してよい。

## 書き込みの権限

イメージは `USER cobalt`（uid 10001）で動く。Longhorn などが用意する
ボリュームは root 所有で来るので、**`fsGroup` を与えないと RocksDB が
`/data` に書けない**（配備報告 2026-09-09 F-08）。`deployment.yaml` に
書いてあるので、消さないこと。

## Ingress は既定値では動かない

4つ変える必要がある（配備報告 2026-09-09 F-05）。`ingress.yaml` に注釈として
書いてあるが、別の Ingress Controller を使うなら読み替えること。

| 設定 | 値 | 外すとどうなるか |
|---|---|---|
| `proxy-buffering` | `off` | Chat の `/chat/stream` は SSE。溜められるとメッセージが届かず、画面が止まって見える |
| `proxy-read-timeout` | `3600` | 張り続ける接続を切られ、切断と再接続を繰り返す |
| `proxy-body-size` | `2g` | 1ファイルの上限は 2GB（`05_non_functional.md`）。超える前に 413 で失敗する |
| `proxy-request-buffering` | `off` | 大きなアップロードを一度ディスクに溜める |

## 生死確認

`/healthz` はデータベースに実際に問う。**`/` や TCP では足りない**——
「プロセスは生きているが全要求が失敗する」状態を見分けられない
（配備報告 2026-09-09 F-01・F-03）。
