// 会議室（S-10-3）と LiveKit の間に挟む薄い層。
//
// Rust 側から SDK の部品を1つずつ触るのは苦しいので、ここで細い口に
// まとめる。守っている約束は2つ。
//
//   1. **状態は毎回まるごと渡す。** 差分を Rust と JS の両側で持つと必ずずれる。
//   2. **映像のタイルは JS が持ち、それ以外は Rust が持つ。** #meeting-stage の
//      中身だけがこちらの領分で、その外は触らない。Leptos と DOM の取り合いを
//      起こさないための線引き。
//
// 参加そのものは決めない。トークンはサーバが発行済みのものを受け取るだけで、
// 誰が入れるかは cobalt 側で決着している（design/09_runtime_spec.md §6.3）。

(function () {
  "use strict";

  const STAGE_ID = "meeting-stage";

  let room = null;
  let report = null;
  let onData = null;
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();

  /** いま見えているものを、まるごと1つの形にして返す。 */
  function snapshot() {
    if (!room) {
      return { connected: false, participants: [], recording: false, sharing: null };
    }
    const people = [];
    const add = (participant, isSelf) => {
      people.push({
        identity: participant.identity,
        name: participant.name || participant.identity,
        self: isSelf,
        speaking: participant.isSpeaking === true,
        microphone: participant.isMicrophoneEnabled === true,
        camera: participant.isCameraEnabled === true,
        sharing: participant.isScreenShareEnabled === true,
      });
    };
    add(room.localParticipant, true);
    room.remoteParticipants.forEach((participant) => add(participant, false));

    const sharer = people.find((person) => person.sharing);
    return {
      connected: room.state === "connected",
      participants: people,
      // 録画中は全参加者に常時見せる（design/screen_meeting.md §7）。
      recording: room.isRecording === true,
      sharing: sharer ? sharer.name : null,
    };
  }

  function tell() {
    if (report) {
      report(JSON.stringify(snapshot()));
    }
  }

  function stage() {
    return document.getElementById(STAGE_ID);
  }

  /** 1人ぶんのタイル。無ければ作る。 */
  function tileFor(identity, name) {
    const parent = stage();
    if (!parent) return null;
    let tile = parent.querySelector('[data-identity="' + CSS.escape(identity) + '"]');
    if (!tile) {
      tile = document.createElement("div");
      tile.className = "video-tile";
      tile.dataset.identity = identity;
      const caption = document.createElement("span");
      caption.className = "video-tile-name";
      caption.textContent = name;
      tile.appendChild(caption);
      parent.appendChild(tile);
    }
    return tile;
  }

  function dropTile(identity) {
    const parent = stage();
    if (!parent) return;
    const tile = parent.querySelector('[data-identity="' + CSS.escape(identity) + '"]');
    if (tile) tile.remove();
  }

  function show(track, participant) {
    if (track.kind !== "video" && track.kind !== "audio") return;
    const tile = tileFor(participant.identity, participant.name || participant.identity);
    if (!tile) return;
    const element = track.attach();
    if (track.kind === "video") {
      element.className = "video-tile-media";
      element.autoplay = true;
      element.playsInline = true;
    }
    tile.appendChild(element);
  }

  function hide(track) {
    track.detach().forEach((element) => element.remove());
  }

  const api = {
    /**
     * 会議室に入る。
     *
     * iceServers を渡すのは、中継の資格情報を cobalt が発行しているため
     * （design/09_runtime_spec.md §6.4）。空なら SDK の既定に任せる。
     */
    async connect(url, token, iceServersJson, onState, onDataMessage) {
      const LK = window.LivekitClient;
      if (!LK) throw new Error("会議の部品を読み込めていません");

      report = onState;
      onData = onDataMessage;
      const iceServers = iceServersJson ? JSON.parse(iceServersJson) : [];
      const options = { adaptiveStream: true, dynacast: true };
      if (iceServers.length > 0) {
        options.rtcConfig = { iceServers: iceServers };
      }

      room = new LK.Room(options);
      const E = LK.RoomEvent;
      room
        .on(E.TrackSubscribed, (track, _publication, participant) => {
          show(track, participant);
          tell();
        })
        .on(E.TrackUnsubscribed, (track) => {
          hide(track);
          tell();
        })
        .on(E.LocalTrackPublished, (publication) => {
          if (publication.track) show(publication.track, room.localParticipant);
          tell();
        })
        .on(E.LocalTrackUnpublished, (publication) => {
          if (publication.track) hide(publication.track);
          tell();
        })
        .on(E.ParticipantDisconnected, (participant) => {
          dropTile(participant.identity);
          tell();
        })
        .on(E.ParticipantConnected, tell)
        .on(E.ActiveSpeakersChanged, tell)
        .on(E.TrackMuted, tell)
        .on(E.TrackUnmuted, tell)
        .on(E.RecordingStatusChanged, tell)
        .on(E.ConnectionStateChanged, tell)
        // ホワイトボードはここを通る（design/09_runtime_spec.md §6.7）。
        // 中身は読まずに渡す。意味づけは Rust 側の仕事。
        .on(E.DataReceived, (payload, participant) => {
          if (!onData) return;
          try {
            onData(decoder.decode(payload), participant ? participant.identity : "");
          } catch (error) {
            // 壊れた1通で部屋を止めない。
          }
        })
        .on(E.Disconnected, () => {
          room = null;
          tell();
        });

      await room.connect(url, token);
      tell();
    },

    async leave() {
      if (room) {
        await room.disconnect();
        room = null;
      }
      const parent = stage();
      if (parent) parent.replaceChildren();
      tell();
    },

    async setMicrophone(on) {
      if (!room) return;
      await room.localParticipant.setMicrophoneEnabled(on === true);
      tell();
    },

    async setCamera(on) {
      if (!room) return;
      await room.localParticipant.setCameraEnabled(on === true);
      tell();
    },

    /**
     * ホワイトボードの1通を配る。
     *
     * destinations に相手を挙げると、その人にだけ届く。遅れて入った人へ
     * 追いつきを送るときに使う——全員に配ると、既に持っている人の分が無駄になる。
     */
    async sendData(payload, destinationsJson) {
      if (!room) return;
      const destinations = destinationsJson ? JSON.parse(destinationsJson) : [];
      const options = { reliable: true };
      if (destinations.length > 0) {
        options.destinationIdentities = destinations;
      }
      await room.localParticipant.publishData(encoder.encode(payload), options);
    },

    async setScreenShare(on) {
      if (!room) return;
      await room.localParticipant.setScreenShareEnabled(on === true);
      tell();
    },
  };

  window.cobaltRoom = api;
})();
