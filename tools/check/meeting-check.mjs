// Web会議（F-11）：会議の作成 → ロビー（機器の確認）→ 入室 → 2人目の参加要求と許可
// → 録画の開始と停止 → 退出。ブラウザは偽のカメラとマイクを持つ。
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";

const args = {};
for (let i = 2; i < process.argv.length; i++) {
  const a = process.argv[i];
  if (a.startsWith("--")) args[a.slice(2)] = process.argv[++i];
}
const base = args.base ?? "http://127.0.0.1:3000";
const shots = args.shots ?? "D:/tmp/cobalt-check/shots-meeting-room";
const stamp = args.stamp ?? new Date().toISOString().slice(11, 19).replace(/:/g, "");
const edge = "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe";
mkdirSync(shots, { recursive: true });

const TOOLS = `
  const $ = (s) => document.querySelector(s); const $$ = (s) => [...document.querySelectorAll(s)];
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const norm = (t) => t.replace(/\\s+/g, " ").trim();
  const setter = (el) => Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value").set;
  const setValue = (sel, v) => { const el = typeof sel === "string" ? $(sel) : sel; if (!el) throw new Error("missing " + sel); setter(el).call(el, v); el.dispatchEvent(new Event("input", { bubbles: true })); el.dispatchEvent(new Event("change", { bubbles: true })); };
  const byText = (text, tag) => $$(tag ?? "button, a").find((b) => norm(b.textContent) === norm(text));
  const has = (t) => document.body.innerText.includes(t);
  const waitFor = async (pred, ms) => { const until = Date.now() + (ms ?? 15000); while (Date.now() < until) { try { if (pred()) return true; } catch {} await wait(250); } return false; };
  const waitStable = async (pred, ms) => { const until = Date.now() + (ms ?? 15000); let hits = 0; while (Date.now() < until) { let ok = false; try { ok = !!pred(); } catch {} hits = ok ? hits + 1 : 0; if (hits >= 3) return true; await wait(300); } return false; };
  const clickText = async (text, tag) => { if (!(await waitStable(() => byText(text, tag)))) throw new Error("no element with text " + text); byText(text, tag).click(); };
  const alerts = () => $$(".alert-error").map((a) => norm(a.textContent));
  const mainText = () => norm($("main")?.innerText ?? document.body.innerText);
`;
const results = [];

// 前回までの headless Edge が残っていると（実測 177 個）、スクリプトの読み込みが
// 落ちて「会議の部品を読み込めません」になる。始める前に木ごと片付ける。
spawnSync("powershell", ["-NoProfile", "-Command", "Get-CimInstance Win32_Process -Filter \"Name='msedge.exe'\" | Where-Object { $_.CommandLine -like '*cobalt-check-profile*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }"], { stdio: "ignore" });

async function session(port) {
  const profile = `${(process.env.TEMP ?? "/tmp").split(String.fromCharCode(92)).join("/")}/cobalt-check-profile-${port}`;
  spawnSync("cmd", ["/c", "rmdir", "/s", "/q", profile.split("/").join(String.fromCharCode(92))], { stdio: "ignore" });
  const browser = spawn(edge, [
    "--headless=new", `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`,
    "--no-first-run", "--no-default-browser-check", "--disable-gpu", "--window-size=1440,900",
    "--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", "--autoplay-policy=no-user-gesture-required",
    "about:blank",
  ], { stdio: "ignore" });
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
    if (msg.method === "Runtime.consoleAPICalled" && (msg.params.type === "error" || msg.params.type === "warning")) consoleLog.push(msg.params.args.map((a) => a.value ?? a.description ?? "").join(" ").slice(0, 240));
    else if (msg.method === "Runtime.exceptionThrown") consoleLog.push("exception: " + (msg.params.exceptionDetails.exception?.description ?? msg.params.exceptionDetails.text).slice(0, 240));
    else if (msg.method === "Page.loadEventFired") loadEvents++;
  });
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
  const login = async (email, password) => {
    await goto("/login");
    try { await run(`setValue("#identifier", ${JSON.stringify(email)}); setValue("#password", ${JSON.stringify(password)}); $("form button[type=submit]").click(); await wait(300); return 1;`); } catch {}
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
  return { goto, run, login, step, close, consoleLog };
}

const meeting = `検証会議-${stamp}`;

// ---------- 開催者 ----------
const host = await session(9430);
console.error("host login -> " + await host.login(args.email, args.password));
// --rec-exchange <cobalt から見た受け渡し先> を渡すと、録画を許可して書き出し先を
// 設定してから始める（メディアサーバから見たパスは --rec-egress、既定 /out）。
if (args["rec-exchange"]) {
  await host.step("settings_recording", "/settings", `
    const item = $$(".settings-menu-item").find((b) => b.textContent.includes("Web会議"));
    if (!item) return { ok: false, note: "設定の項目に Web会議 が無い: " + $$(".settings-menu-item").map((b) => norm(b.textContent)).join(",") };
    item.click();
    if (!(await waitFor(() => $("#rec-egress"), 15000))) return { ok: false, note: "録画の設定欄が出ない" };
    const check = $$("label.field-check").find((l) => l.textContent.includes("録画を許可する"))?.querySelector("input");
    if (check && !check.checked) { check.click(); }
    setValue("#rec-egress", ${JSON.stringify(args["rec-egress"] ?? "/out")});
    setValue("#rec-exchange", ${JSON.stringify(args["rec-exchange"])});
    await clickText("保存");
    await wait(2500);
    const bad = alerts();
    return { ok: bad.length === 0 && check?.checked, note: bad.length ? bad.join(" / ") : "録画を許可し、書き出し先を設定した" };
  `);
}
await host.step("create", "/meeting", `
  setValue("#meeting-title", ${JSON.stringify(meeting)});
  await clickText("会議を作成");
  const listed = await waitFor(() => $$("td, h2").some((e) => norm(e.textContent) === ${JSON.stringify(meeting)}), 15000);
  return { ok: listed, note: listed ? "作成され、一覧か詳細に出た" : "反映が見えない " + alerts().join(" / ") + " | " + mainText().slice(0, 160) };
`);
await host.step("lobby", null, `
  if (!has("カメラとマイク")) { const row = $$("tr").find((r) => r.textContent.includes(${JSON.stringify(meeting)})); if (row) row.click(); }
  const opened = await waitFor(() => has("カメラとマイク"), 15000);
  if (!opened) return { ok: false, note: "ロビーが開かない: " + mainText().slice(0, 160) };
  const devices = await waitFor(() => has("台を使用できます") || $$(".alert-warning").length > 0, 20000);
  const text = mainText();
  const m = text.match(/カメラ ([0-9]+) 台／マイク ([0-9]+) 台/);
  return { ok: devices && !!m, note: m ? m[0] : "機器の判定: " + $$(".alert-warning").map((a) => norm(a.textContent)).join(" / ") };
`);
// 参加URL（E-10-01）はロビーに相対の形で出る。ゲストはそれを開く。
const joinUrl = await host.run(`const m = mainText().match(/[/]meeting[?]join=MEET-[A-Z0-9]+/); return m ? m[0] : "";`);
console.error("join url -> " + (joinUrl || "(表示なし)"));
await host.step("join_url", null, `
  const shown = ${JSON.stringify(joinUrl)};
  return { ok: shown.startsWith("/meeting?join=MEET-"), note: shown ? "参加URL " + shown : "参加URLが出ていない" };
`);
await host.step("enter_room", null, `
  await clickText("参加する");
  const inRoom = await waitFor(() => $("#meeting-stage") && !has("接続しています…"), 45000);
  const failed = alerts();
  return { ok: inRoom && failed.length === 0, note: inRoom ? "会議室に入った。参加者: " + norm($$(".participant-list li").map((li) => li.textContent).join(" / ")).slice(0, 120) : "入室できない " + failed.join(" / ") + " | " + mainText().slice(0, 200) };
`);

// ---------- 2人目（別の利用者）が参加を求め、開催者が許可する ----------
const guest = await session(9431);
console.error("guest login -> " + await guest.login(args["guest-email"], args["guest-password"]));
await guest.step("guest_lobby", joinUrl || "/meeting", `
  const opened = await waitFor(() => has("カメラとマイク") || has("許可を待っています") || has("参加する"), 20000);
  await wait(1500);
  const btn = byText("参加する");
  if (btn) { btn.click(); }
  const waiting = await waitFor(() => has("許可を待っています") || $("#meeting-stage"), 20000);
  return { ok: opened && waiting, note: has("許可を待っています") ? "開催者の許可を待っている" : ($("#meeting-stage") ? "許可なしで入室（メンバーとして）" : "状態が読めない: " + mainText().slice(0, 160)) };
`);
await host.step("host_admits", null, `
  const asked = await waitFor(() => byText("許可"), 30000);
  if (!asked) return { ok: has("参加者") && $$(".participant-list li").length >= 2, note: "参加の要求が出ない（ゲストが直接入ったなら正常）。参加者 " + $$(".participant-list li").length + " 人" };
  await clickText("許可");
  const two = await waitFor(() => $$(".participant-list li").length >= 2, 30000);
  return { ok: two, note: two ? "許可し、参加者が2人になった" : "2人目が現れない: " + mainText().slice(0, 160) };
`);
await guest.step("guest_in_room", null, `
  const inRoom = await waitFor(() => $("#meeting-stage") && !has("接続しています…"), 45000);
  return { ok: inRoom, note: inRoom ? "ゲストも会議室に入った" : "入室できない " + alerts().join(" / ") + " | " + mainText().slice(0, 160) };
`);

await host.step("two_in_room", null, `
  const two = await waitFor(() => $$(".participant-list li").length >= 2, 30000);
  return { ok: two, note: "開催者の参加者一覧: " + $$(".participant-list li").map((li) => norm(li.textContent)).join(" / ") };
`);

// ---------- 録画 ----------
await host.step("recording", null, `
  const btn = byText("録画を開始");
  if (!btn) return { ok: false, note: "録画の釦が無い（録画先が未設定なら正常）: " + $$("main button").map((b) => norm(b.textContent)).join(",") };
  // 録画（room composite）は誰かが映像か音声を出すまで始まらない。先にカメラを入れる。
  if (byText("カメラを入れる")) { byText("カメラを入れる").click(); await waitFor(() => byText("カメラを切る"), 15000); await wait(2000); }
  btn.click();
  const on = await waitFor(() => $(".recording-badge"), 30000);
  if (!on) return { ok: false, note: "録画中の印が出ない " + alerts().join(" / ") };
  await wait(20000);
  await clickText("録画を停止");
  const off = await waitFor(() => !$(".recording-badge"), 30000);
  return { ok: on && off, note: "録画を開始して停止した" };
`);

// ---------- 退出 ----------
await guest.step("guest_leave", null, `if (!$("#meeting-stage")) return { ok: false, note: "入室していないので退出もない" }; await clickText("退出"); await wait(2000); return { ok: !$("#meeting-stage"), note: "ゲストが退出" };`);
guest.close();
await host.step("host_leave", null, `await clickText("退出"); await wait(2000); return { ok: !$("#meeting-stage"), note: "開催者が退出" };`);
// 部屋は最後の1人が出てから departureTimeout（20秒）後に閉じ、room_finished が届いて
// 「終了」になる。待ってから一覧を開き直す。
await sleep(30000);
await host.step("status_after", "/meeting", `
  await wait(3000);
  const row = $$("tr").find((r) => r.textContent.includes(${JSON.stringify(meeting)}));
  const text = row ? norm(row.textContent) : "";
  return { ok: !!row && text.includes("終了"), note: "一覧の行: " + (row ? text : "無い") };
`);
host.close();
console.log(JSON.stringify({ stamp, meeting, results }, null, 1));
