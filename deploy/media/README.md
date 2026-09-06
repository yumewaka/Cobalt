# メディア基盤（F-11 Web会議）

cobalt 本体とは別に動かす、Web会議のためのメディア基盤。
**LiveKit**（Apache 2.0）を前提とする（`design/HANDOFF.md`「F-11 が前提とする
メディアサーバ」）。仕様側には製品名を書かず、`design/09_runtime_spec.md` §6.1 の
「メディアサーバに求める機能」で規定している。

```
  cobalt本体 ──(トークン発行・webhook受信)── LiveKit ──── Redis ──── Egress
       │                                       │                      │
       └──── クライアントへ接続先を渡す ────────┘                      │
                                                                      │
       録画ファイル ◀─────────────────────────────────────────────────┘
```

## 構成要素

| 要素 | 役割 | 無しで済むか |
|---|---|---|
| LiveKit | 映像・音声の中継、参加の受付、通知の送出 | 必須 |
| Redis | Egress との仕事のやり取り | 録画を使わないなら不要 |
| Egress | サーバ側での録画（`09_runtime_spec.md` §6.5） | 録画を使わないなら不要 |
| webhook-echo | 届く通知を目で見るための受け口 | **検証専用**。本番には置かない |

## ローカルで動かす

```sh
cd deploy/media
cp .env.example .env
docker run --rm livekit/livekit-server:v1.9 generate-keys   # 秘密を作って .env に書く
docker compose up -d
docker compose ps
```

`LIVEKIT_API_KEY` は `cobalt-dev` 固定にしてある。キーは「どの鍵で署名したか」を
示す識別子で秘密ではないため、設定ファイルに書いてよい。秘密だけを生成する。

### 動作の確かめ方

```sh
# 参加トークンを作る（cobalt が §6.3 でやることと同じ）
docker run --rm --network cobalt-media_default \
  -e LIVEKIT_URL=ws://livekit:7880 -e LIVEKIT_API_KEY=cobalt-dev \
  -e LIVEKIT_API_SECRET=<秘密> \
  livekit/livekit-cli:latest token create --join --room shindan --identity USER-XXXX --valid-for 4h

# 実際に映像を流す
docker run --rm --network cobalt-media_default \
  -e LIVEKIT_URL=ws://livekit:7880 -e LIVEKIT_API_KEY=cobalt-dev \
  -e LIVEKIT_API_SECRET=<秘密> \
  livekit/livekit-cli:latest load-test --room shindan --video-publishers 2 --subscribers 2 --duration 3m

# 届いた通知を見る（§6.2）
docker compose logs -f webhook-echo

# 録画する（§6.5）。停止すると ./out に mp4 が残る
docker run --rm --network cobalt-media_default \
  -e LIVEKIT_URL=ws://livekit:7880 -e LIVEKIT_API_KEY=cobalt-dev \
  -e LIVEKIT_API_SECRET=<秘密> \
  livekit/livekit-cli:latest egress start --type room-composite \
  '{"room_name":"shindan","layout":"grid","file_outputs":[{"filepath":"/out/shindan.mp4"}]}'
```

ブラウザから触るなら、同じ端末で `https://meet.livekit.io` を開き、接続先に
`ws://localhost:7880` とトークンを入れる。サーバはローカルだが、繋ぐのは
ブラウザ自身なので届く。

## 確かめた結果（2026-08-14）

| 仕様 | 確認できたこと |
|---|---|
| §6.3 参加トークン | HS256 の JWT。`identity` にユーザID、`room` に会議ID、`video.roomJoin` で参加を許す。**共有秘密で署名する形は仕様どおり** |
| §6.2 通知 | `room_started` / `participant_joined` / `participant_left` / `room_finished` / `track_published` が届く。`participant.identity` にトークンへ入れた値が返る |
| §6.2 署名の検証 | `Authorization` が JWT で、payload に本文の SHA256 が入る。**署名の検証＋本文ハッシュの照合**で成り立つ |
| §6.5 録画 | 合成録画が `/out` にファイルとして残る（35MB の mp4 を確認）。`<egress_id>.json` に開始・終了時刻とファイル名が付く |
| §6.2 通知が cobalt へ届く | LiveKit → `/meeting/events` で会議の状態が動く（予定→開催中→終了）。**宛先は環境依存**——仮想機械の中で動く構成では `host.docker.internal` がホストに届かないことがあり、その場合はホストのLANアドレスを書く（`livekit.yaml` の注記を参照） |
| §6.3 トークンを実物が受理する | `GET /rtc/validate?access_token=…` が 200 を返す。**APIキーがメディアサーバ側と一致していることが要**（S-14-4 で設定する） |
| §6.4 内蔵 TURN | **LiveKit は TURN を内蔵している**（`turn.udp_port` / `turn.tls_port`）。有効にすると資格情報は LiveKit が作るため、§6.4 の HMAC は使わない。外部 coturn を立てるならこの設定を無効のままにする |

## Kubernetes

```sh
kubectl -n cobalt-media create secret generic livekit-keys \
  --from-literal=api_key=cobalt \
  --from-literal=api_secret='<秘密>' \
  --from-literal=keys='cobalt: <秘密>'

kubectl apply -k k8s/
```

`kubeconform -strict` で9リソースの検証を通してある。**クラスタでの実行は未確認**。

### compose とわざと違えている点

| | docker compose | Kubernetes |
|---|---|---|
| ICE/UDP | 1ポートに集約（7882） | ポート範囲（50000-50200） |
| 理由 | Docker Desktop で範囲を publish すると起動が極端に遅い | `hostNetwork` で直接届くので範囲を使える。参加者1人あたり2ポート |

`hostNetwork: true` は省けない。オーケストレータのネットワーク抽象を挟むと多数の
UDP ポートが通らないため（`design/05_non_functional.md` §8.1）。

本番では LiveKit が配布している Helm チャートも選べる。ここの manifest は、
**何が必要かが読めること**を優先した最小構成である。

## 注意

- **これは本番の構成ではない。** TLS を張っておらず、`insecure: true` で動かしている。
- 録画の置き場（k8s の PVC）は cobalt 本体も読む必要があるため `ReadWriteMany` を
  要求している。対応するストレージクラスが無い環境では、Egress と cobalt を同じノードへ
  寄せるか、Egress の出力をオブジェクトストレージへ向ける。
- Linux ホストでは、起動時に UDP 受信バッファが小さいという警告が出ることがある。
  実運用では `net.core.rmem_max` を上げる。
- 版は固定してある。上げるときは、上表の確認をやり直すこと。
