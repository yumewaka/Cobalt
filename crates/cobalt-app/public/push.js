// ブラウザプッシュの登録（S-13-4、E-12-11）。Rust 側から呼ぶ薄い層。
//
// サービスワーカー（/sw.js）を登録し、PushManager で購読を作って、サーバへ渡す
// 値（endpoint・p256dh・auth）を JSON の文字列で返す。失敗は日本語の理由で投げる。
(function () {
  const SW = "/sw.js";

  function keyBytes(base64url) {
    const padded = base64url + "=".repeat((4 - (base64url.length % 4)) % 4);
    const raw = atob(padded.replace(/-/g, "+").replace(/_/g, "/"));
    const out = new Uint8Array(raw.length);
    for (let i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i);
    return out;
  }

  function supported() {
    return "serviceWorker" in navigator && "PushManager" in window && "Notification" in window;
  }

  function label() {
    const ua = navigator.userAgent;
    const browser = /Edg\//.test(ua) ? "Edge" : /Chrome\//.test(ua) ? "Chrome" : /Firefox\//.test(ua) ? "Firefox" : /Safari\//.test(ua) ? "Safari" : "ブラウザ";
    const os = /Windows/.test(ua) ? "Windows" : /Android/.test(ua) ? "Android" : /iPhone|iPad/.test(ua) ? "iOS" : /Mac OS/.test(ua) ? "macOS" : /Linux/.test(ua) ? "Linux" : "";
    return (browser + " " + os).trim();
  }

  async function registration() {
    const existing = await navigator.serviceWorker.getRegistration(SW);
    if (existing) return existing;
    return navigator.serviceWorker.register(SW);
  }

  window.cobaltPush = {
    // "unsupported" | "denied" | "subscribed" | "granted" | "default"
    async status() {
      if (!supported()) return "unsupported";
      if (Notification.permission === "denied") return "denied";
      const reg = await navigator.serviceWorker.getRegistration(SW);
      const sub = reg ? await reg.pushManager.getSubscription() : null;
      if (sub) return "subscribed";
      return Notification.permission === "granted" ? "granted" : "default";
    },

    // 購読を作り（既にあればそれを）、{endpoint, p256dh, auth, label} を返す。
    async subscribe(publicKey) {
      if (!supported()) throw new Error("このブラウザはプッシュ通知に対応していません");
      if (!window.isSecureContext) throw new Error("プッシュ通知は https（または localhost）でのみ使えます");
      const reg = await registration();
      await navigator.serviceWorker.ready;
      let sub = await reg.pushManager.getSubscription();
      if (!sub) {
        try {
          sub = await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: keyBytes(publicKey) });
        } catch (error) {
          if (error && error.name === "NotAllowedError") throw new Error("ブラウザで通知が許可されませんでした");
          if (error && error.name === "InvalidStateError") throw new Error("別の鍵で登録済みです。一度解除してから登録し直してください");
          throw new Error("プッシュの登録に失敗しました（" + (error && error.message ? error.message : error) + "）");
        }
      }
      const json = sub.toJSON();
      return JSON.stringify({ endpoint: json.endpoint, p256dh: json.keys.p256dh, auth: json.keys.auth, label: label() });
    },

    // この端末の購読を解く。返り値は解いた endpoint（無ければ空）。
    async unsubscribe() {
      if (!supported()) return "";
      const reg = await navigator.serviceWorker.getRegistration(SW);
      const sub = reg ? await reg.pushManager.getSubscription() : null;
      if (!sub) return "";
      const endpoint = sub.endpoint;
      await sub.unsubscribe();
      return endpoint;
    },
  };
})();
