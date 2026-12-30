// 承認の流れ（E-19-01〜E-19-06）を、組織の用意から通して確かめる。
//   管理者: 組織と部署を作る → 申請者A（営業部）と承認者B（組織直下）を登録 →
//           B に営業部への管理権限を付与 → 検証組織の様式を作る
//   A:      仮パスワードを変えて入り、申請を提出する
//   B:      理由なしの却下が止められること、差し戻し、承認を確かめる
//   A:      自分の申請の状態を見る
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";

const args = {};
for (let i = 2; i < process.argv.length; i++) {
  const a = process.argv[i];
  if (a.startsWith("--")) args[a.slice(2)] = process.argv[++i];
}
const base = args.base ?? "http://127.0.0.1:3100";
const shots = args.shots ?? "D:/tmp/cobalt-check/shots-push";
const stamp = args.stamp ?? new Date().toISOString().slice(11, 19).replace(/:/g, "");
const edge = "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe";
mkdirSync(shots, { recursive: true });

const TOOLS = `
  const $ = (s) => document.querySelector(s); const $$ = (s) => [...document.querySelectorAll(s)];
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const setter = (el) => Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value").set;
  const setValue = (sel, v) => { const el = typeof sel === "string" ? $(sel) : sel; if (!el) throw new Error("missing " + sel); setter(el).call(el, v); el.dispatchEvent(new Event("input", { bubbles: true })); el.dispatchEvent(new Event("change", { bubbles: true })); };
  const selectValue = (sel, v) => { const el = typeof sel === "string" ? $(sel) : sel; if (!el) throw new Error("missing " + sel); el.value = v; el.dispatchEvent(new Event("input", { bubbles: true })); el.dispatchEvent(new Event("change", { bubbles: true })); };
  const norm = (t) => t.replace(/\\s+/g, " ").trim();
  const clickUntil = async (find, pred, tries) => { for (let i = 0; i < (tries ?? 5); i++) { const el = find(); if (el) el.click(); if (await waitStable(pred, 5000)) return true; } return false; };
  const byText = (text, tag) => $$(tag ?? "button, a").find((b) => norm(b.textContent) === norm(text));
  const byTextLike = (text, tag) => $$(tag ?? "button, a, li, tr, div[role=button]").find((b) => b.textContent.includes(text));
  // 要素が「見えたが次の瞬間に消える」（詳細の読み直しで骨組みに戻る）ことがあるので、
  // 3回続けて見えてから押す。
  const waitStable = async (pred, ms) => { const until = Date.now() + (ms ?? 15000); let hits = 0; while (Date.now() < until) { let ok = false; try { ok = !!pred(); } catch {} hits = ok ? hits + 1 : 0; if (hits >= 3) return true; await wait(300); } return false; };
  const clickText = async (text, tag) => { if (!(await waitStable(() => byText(text, tag)))) throw new Error("no element with text " + text); byText(text, tag).click(); };
  const optionLike = (sel, part) => { const el = typeof sel === "string" ? $(sel) : sel; const o = [...el.options].find((o) => o.textContent.includes(part)); if (!o) throw new Error("no option like " + part); return o.value; };
  const has = (t) => document.body.innerText.includes(t);
  const waitFor = async (pred, ms) => { const until = Date.now() + (ms ?? 15000); while (Date.now() < until) { try { if (pred()) return true; } catch {} await wait(200); } return false; };
  const alerts = () => $$(".alert-error, .field-error").map((a) => a.textContent.trim());
  const mainText = () => norm(($(".pane-main") ?? $("main") ?? document.body).innerText);
  const toasts = () => $$(".toast").map((t) => norm(t.textContent));
`;
const results = [];

async function session(port) {
  const profile = `${(process.env.TEMP ?? "/tmp").split(String.fromCharCode(92)).join("/")}/cobalt-check-profile-${port}`;
  spawnSync("cmd", ["/c", "rmdir", "/s", "/q", profile.split("/").join(String.fromCharCode(92))], { stdio: "ignore" });
  const browser = spawn(edge, ["--headless=new", `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check", "--disable-gpu", "--window-size=1440,900", "about:blank"], { stdio: "ignore" });
  let wsUrl;
  for (let i = 0; i < 50 && !wsUrl; i++) {
    try { const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json(); wsUrl = list.find((t) => t.type === "page")?.webSocketDebuggerUrl; } catch { await sleep(200); }
  }
  if (!wsUrl) throw new Error("Edge の CDP に繋がらない");
  const ws = new WebSocket(wsUrl);
  await new Promise((resolve, reject) => { ws.addEventListener("open", resolve); ws.addEventListener("error", () => reject(new Error("CDP の WebSocket に繋がらない（古い Edge が port を握っている）"))); });
  let seq = 0; const pending = new Map(); const consoleLog = []; let loadEvents = 0;
  ws.addEventListener("message", (ev) => {
    const msg = JSON.parse(ev.data);
    if (msg.id && pending.has(msg.id)) { pending.get(msg.id)(msg); pending.delete(msg.id); return; }
    if (msg.method === "Runtime.consoleAPICalled" && (msg.params.type === "error" || msg.params.type === "warning")) consoleLog.push(msg.params.args.map((a) => a.value ?? a.description ?? "").join(" ").slice(0, 200));
    else if (msg.method === "Runtime.exceptionThrown") consoleLog.push("exception: " + (msg.params.exceptionDetails.exception?.description ?? msg.params.exceptionDetails.text).slice(0, 200));
    else if (msg.method === "Page.loadEventFired") loadEvents++;
  });
  // 応答が来ない命令（描画側が落ちた等）で永久に待たない。
  const send = (method, params = {}) => { const id = ++seq; ws.send(JSON.stringify({ id, method, params })); return new Promise((resolve, reject) => { const timer = setTimeout(() => { pending.delete(id); reject(new Error(method + ": 応答が 90 秒以内に来ない")); }, 90000); pending.set(id, (m) => { clearTimeout(timer); m.error ? reject(new Error(method + ": " + JSON.stringify(m.error))) : resolve(m.result); }); }); };
  const evaluate = async (expression) => { const r = await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true }); if (r.exceptionDetails) throw new Error("evaluate: " + (r.exceptionDetails.exception?.description ?? r.exceptionDetails.text)); return r.result.value; };
  const goto = async (path) => {
    const before = loadEvents; await send("Page.navigate", { url: `${base}${path}` });
    for (let i = 0; i < 100 && loadEvents === before; i++) await sleep(100);
    for (let i = 0; i < 300; i++) { if (await evaluate(`performance.getEntriesByType("resource").some((e) => e.name.endsWith(".wasm") && e.responseEnd > 0)`)) break; await sleep(200); }
    await sleep(2500);
  };
  const run = (expr) => evaluate(`(async () => { ${TOOLS}\n${expr} })()`);
  await send("Page.enable"); await send("Runtime.enable");
  await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
  const login = async (email, password, newPassword) => {
    await goto("/login");
    try { await run(`setValue("#identifier", ${JSON.stringify(email)}); setValue("#password", ${JSON.stringify(password)}); $("form button[type=submit]").click(); await wait(300); return 1;`); } catch {}
    await sleep(3000);
    if (newPassword) {
      const must = await run(`return !!$("#new-password");`).catch(() => false);
      if (must) {
        try { await run(`setValue("#new-password", ${JSON.stringify(newPassword)}); setValue("#confirm-password", ${JSON.stringify(newPassword)}); $("form button[type=submit]").click(); await wait(300); return 1;`); } catch {}
      }
    }
    let where = "/login";
    for (let i = 0; i < 60 && where === "/login"; i++) { await sleep(500); try { where = await evaluate("location.pathname"); } catch {} }
    await sleep(2000);
    return where;
  };
  const step = async (name, path, body) => {
    consoleLog.length = 0;
    if (path) await goto(path);
    let outcome;
    try { outcome = await run(body); } catch (error) { outcome = { ok: false, note: "例外: " + error.message }; }
    const shot = await send("Page.captureScreenshot", { format: "png" });
    writeFileSync(`${shots}/${String(results.length + 1).padStart(2, "0")}_${name}.png`, Buffer.from(shot.data, "base64"));
    const entry = { name, ok: !!outcome?.ok, note: outcome?.note ?? "", console: [...consoleLog] };
    results.push(entry);
    console.error(`${entry.ok ? "OK " : "NG "} ${name}: ${entry.note}${entry.console.length ? "  console=" + entry.console.length : ""}`);
    return outcome;
  };
  const close = () => { ws.close(); if (process.platform === "win32") spawnSync("taskkill", ["/PID", String(browser.pid), "/T", "/F"], { stdio: "ignore" }); else browser.kill(); };
  return { goto, run, login, step, close, send };
}

setTimeout(() => { console.error("watchdog: 8 分を超えたので打ち切る"); process.exit(2); }, 8 * 60 * 1000).unref();


// ブラウザプッシュ（S-13-4 の登録、S-14-3 の鍵）。
// 引数: --email/--password（管理者）、--a-email/--a-password（登録する利用者）
spawnSync("powershell", ["-NoProfile", "-Command", "Get-CimInstance Win32_Process -Filter \"Name='msedge.exe'\" | Where-Object { $_.CommandLine -like '*cobalt-check-profile*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }"], { stdio: "ignore" });

// ---------- 管理者：鍵が生成済みと出る ----------
const admin = await session(9401);
console.error("admin login -> " + await admin.login(args.email, args.password));
await admin.step("settings_keys", "/settings", `
  const item = $$(".settings-menu-item").find((b) => b.textContent.includes("通知・メール送信"));
  if (!item) return { ok: false, note: "設定の項目に 通知・メール送信 が無い" };
  item.click();
  const shown = await waitFor(() => has("配信用の鍵"), 10000);
  const line = $$("p").map((p) => norm(p.textContent)).find((t) => t.includes("配信用の鍵")) ?? "";
  return { ok: shown && line.includes("生成済み"), note: line || "鍵の行が無い" };
`);
admin.close();

// ---------- 利用者：この端末で受け取る ----------
const a = await session(9402);
// 通知の許可を自動で与える（CDP）。実機では利用者がブラウザのダイアログで許可する。
await a.send("Browser.grantPermissions", { permissions: ["notifications"], origin: base }).catch(() => {});
console.error("A login -> " + await a.login(args["a-email"], args["a-password"]));
await a.step("open_notification_settings", "/account", `
  const item = $$(".settings-menu-item").find((b) => b.textContent.includes("通知"));
  if (!item) return { ok: false, note: "個人設定の項目に 通知 が無い: " + $$(".settings-menu-item").map((b) => norm(b.textContent)).join(",") };
  item.click();
  const shown = await waitFor(() => has("ブラウザプッシュ"), 10000);
  await wait(2000);
  const state = has("この端末で受け取る") ? "登録できる" : has("登録済み") ? "登録済み" : has("対応していません") ? "非対応" : has("拒否") ? "拒否" : "不明";
  return { ok: shown, note: "この端末の状態: " + state };
`);
await a.step("subscribe", null, `
  if (has("登録済み")) { await clickText("この端末の登録を解除"); await waitFor(() => has("この端末で受け取る"), 10000); }
  await clickText("この端末で受け取る");
  const done = await waitFor(() => toasts().length > 0 || has("登録済み"), 30000);
  await wait(1000);
  const said = toasts().join(" / ");
  const count = ($$("p").map((p) => norm(p.textContent)).find((t) => t.includes("登録された端末")) ?? "");
  return { ok: has("登録済み") && said.includes("登録しました"), note: (said || "応答なし") + " / " + count };
`);
const sub = await a.run(`
  const reg = await navigator.serviceWorker.getRegistration("/sw.js");
  const s = reg ? await reg.pushManager.getSubscription() : null;
  return s ? s.endpoint.slice(0, 60) : "";
`);
console.error("endpoint -> " + (sub || "(なし)"));
await a.step("unsubscribe", null, `
  if (!has("登録済み")) return { ok: false, note: "登録済みになっていない" };
  await clickText("この端末の登録を解除");
  const done = await waitFor(() => has("この端末で受け取る"), 15000);
  return { ok: done && toasts().some((t) => t.includes("解除")), note: toasts().join(" / ") || "応答なし" };
`);
// 配信の確認のために、もう一度登録しておく。
await a.step("subscribe_again", null, `
  await clickText("この端末で受け取る");
  const done = await waitFor(() => has("登録済み"), 30000);
  return { ok: done, note: done ? "再登録した（配信の確認用）" : toasts().join(" / ") };
`);

// ---------- B：A の申請を承認して、A に通知を起こす（RequestDecided はプッシュ既定あり） ----------
if (args["b-email"]) {
  const b = await session(9403);
  console.error("B login -> " + await b.login(args["b-email"], args["b-password"]));
  await b.step("B_approves", "/requests", `
    await waitFor(() => $$("li button").length > 0, 10000);
    const row = $$("li button").find((x) => x.closest("li").textContent.includes("検証 太郎"));
    if (!row) return { ok: false, note: "承認待ちに A の申請が無い: " + mainText().slice(0, 120) };
    row.click();
    await waitFor(() => byText("承認"), 8000);
    setValue("#r-comment", "プッシュの確認");
    await clickText("承認");
    const approved = await waitFor(() => has("承認済") || has("承認しました"), 8000);
    return { ok: approved, note: approved ? "承認した" : "反映が見えない " + alerts().join(" / ") };
  `);
  b.close();
  await a.step("push_received", null, `
    // 配信の見回りは 15 秒ごと。サービスワーカーが出した通知を数える。
    const reg = await navigator.serviceWorker.getRegistration("/sw.js");
    let shown = [];
    const until = Date.now() + 90000;
    while (Date.now() < until) { shown = reg ? await reg.getNotifications() : []; if (shown.length) break; await wait(2000); }
    return { ok: shown.length > 0, note: shown.length ? "届いた: " + shown.map((n) => n.title + "／" + n.body + "／" + JSON.stringify(n.data)).join(" | ") : "90 秒待っても届かない" };
  `);
}
a.close();
console.log(JSON.stringify({ stamp, results }, null, 1));
