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
const shots = args.shots ?? "D:/tmp/cobalt-check/shots-approval";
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
  return { goto, run, login, step, close };
}


// 残業超過の通知（E-18-11）：申請者Aに今月の残業を 30 時間以上入れる。
// 見回り（日次、起動直後に1回）が走れば、営業部に管理権限を持つBへ届く。
const project = `残業検証-${stamp}`;
const email = args["user-email"];
const password = args["user-password"];
const userA = await session(9400);
console.error("A login -> " + await userA.login(email, password));
await userA.step("project_create", "/projects", `
  setValue("#project-name", ${JSON.stringify(project)});
  await clickText("＋作成");
  const shown = await waitFor(() => $$("h2").some((h) => norm(h.textContent) === ${JSON.stringify(project)}));
  return { ok: shown, note: shown ? "プロジェクトを作成（明細の対象にする）" : "作成が見えない " + alerts().join(" / ") };
`);
const days = (args.days ?? "1,2,3,4,5,6,7").split(",");
for (const day of days) {
  await userA.step("attendance_day_" + day, day === days[0] ? "/attendance" : null, `
    const cell = $$("button").find((b) => norm(b.textContent).startsWith(${JSON.stringify(day)}) && /^[0-9]+/.test(norm(b.textContent)));
    if (!cell) return { ok: false, note: "日の枡が無い" };
    cell.click();
    const opened = await waitFor(() => $("#a-from"), 8000);
    if (!opened) return { ok: false, note: "S-18-2 が開かない" };
    await wait(500);
    setValue("#a-from", "08:00");
    setValue($$('input[type=time]')[1], "22:00");
    await clickText("＋行を追加");
    await wait(500);
    const sel = $$("select").find((s) => [...s.options].some((o) => o.value === "break"));
    const pj = [...sel.options].find((o) => o.textContent.includes(${JSON.stringify(project)}));
    if (!pj) return { ok: false, note: "明細の対象にプロジェクトが無い" };
    selectValue(sel, pj.value);
    setValue($$('input[type=number]').at(-1), "840");
    await clickText("確定");
    const fixed = await waitFor(() => has("確定済") || has("確定しました") || has("下書きに戻す"), 8000);
    return { ok: fixed, note: fixed ? "08:00〜22:00 を確定" : "確定の反映が見えない " + alerts().join(" / ") + " " + $$(".alert").map((a) => norm(a.textContent)).join(" / ") };
  `);
}
await userA.step("month_summary", null, `
  const text = norm($("aside")?.innerText ?? document.body.innerText);
  const m = text.match(/残業 ([0-9]+:[0-9]+)/);
  return { ok: !!m, note: "月の表示: " + (m ? m[0] : text.slice(0, 120)) };
`);
userA.close();
console.log(JSON.stringify({ stamp, project, results }, null, 1));
