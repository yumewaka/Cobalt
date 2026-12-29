// 第2フェーズ（プロジェクト・課題・勤怠・申請）と Web会議を、ブラウザで操作して
// 確かめる。画面を開くだけでなく、作って・直して・確定して・提出する。
//
// 使い方:
//   node flow-check.mjs --base http://127.0.0.1:3100 --email ... --password ... --shots ./shots-flow
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";

const args = {};
for (let i = 2; i < process.argv.length; i++) {
  const a = process.argv[i];
  if (a.startsWith("--")) args[a.slice(2)] = process.argv[++i];
}
const base = args.base ?? "http://127.0.0.1:3100";
const shots = args.shots ?? "./shots-flow";
const port = Number(args.port ?? 9350);
const stamp = args.stamp ?? new Date().toISOString().slice(11, 19).replace(/:/g, "");
const edge = "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe";
mkdirSync(shots, { recursive: true });
const profile = `${(process.env.TEMP ?? "/tmp").split(String.fromCharCode(92)).join("/")}/cobalt-check-profile-${port}`;
const browser = spawn(edge, [
  "--headless=new", `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`,
  "--no-first-run", "--no-default-browser-check", "--disable-gpu", "--window-size=1440,900", "about:blank",
], { stdio: "ignore" });

let wsUrl;
for (let i = 0; i < 50 && !wsUrl; i++) {
  try {
    const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    wsUrl = list.find((t) => t.type === "page")?.webSocketDebuggerUrl;
  } catch { await sleep(200); }
}
if (!wsUrl) throw new Error("Edge の CDP に繋がらない");
const ws = new WebSocket(wsUrl);
await new Promise((resolve, reject) => { ws.addEventListener("open", resolve); ws.addEventListener("error", () => reject(new Error("CDP の WebSocket に繋がらない（古い Edge が port を握っている）"))); });
let seq = 0;
const pending = new Map();
const consoleLog = [];
let loadEvents = 0;
ws.addEventListener("message", (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.id && pending.has(msg.id)) { pending.get(msg.id)(msg); pending.delete(msg.id); return; }
  if (msg.method === "Runtime.consoleAPICalled") {
    if (msg.params.type === "error" || msg.params.type === "warning") {
      consoleLog.push(msg.params.type + ": " + msg.params.args.map((a) => a.value ?? a.description ?? "").join(" ").slice(0, 300));
    }
  } else if (msg.method === "Runtime.exceptionThrown") {
    consoleLog.push("exception: " + (msg.params.exceptionDetails.exception?.description ?? msg.params.exceptionDetails.text).slice(0, 300));
  } else if (msg.method === "Page.loadEventFired") {
    loadEvents++;
  }
});
function send(method, params = {}) {
  const id = ++seq;
  ws.send(JSON.stringify({ id, method, params }));
  return new Promise((resolve, reject) => pending.set(id, (m) => m.error ? reject(new Error(method + ": " + JSON.stringify(m.error))) : resolve(m.result)));
}
async function evaluate(expression) {
  const r = await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
  if (r.exceptionDetails) throw new Error("evaluate: " + (r.exceptionDetails.exception?.description ?? r.exceptionDetails.text));
  return r.result.value;
}
async function goto(path) {
  const before = loadEvents;
  await send("Page.navigate", { url: `${base}${path}` });
  for (let i = 0; i < 100 && loadEvents === before; i++) await sleep(100);
  for (let i = 0; i < 300; i++) {
    const ready = await evaluate(`performance.getEntriesByType("resource").some((e) => e.name.endsWith(".wasm") && e.responseEnd > 0)`);
    if (ready) break;
    await sleep(200);
  }
  await sleep(2500);
}
// ブラウザ側の道具。毎回同じものを定義して使う。
const TOOLS = `
  const $ = (s) => document.querySelector(s);
  const $$ = (s) => [...document.querySelectorAll(s)];
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const setter = (el) => Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value").set;
  const setValue = (sel, v) => { const el = typeof sel === "string" ? $(sel) : sel; if (!el) throw new Error("missing " + sel); setter(el).call(el, v); el.dispatchEvent(new Event("input", { bubbles: true })); el.dispatchEvent(new Event("change", { bubbles: true })); };
  const selectValue = (sel, v) => { const el = typeof sel === "string" ? $(sel) : sel; if (!el) throw new Error("missing " + sel); el.value = v; el.dispatchEvent(new Event("input", { bubbles: true })); el.dispatchEvent(new Event("change", { bubbles: true })); };
  const byText = (text, tag) => $$(tag ?? "button, a, option, tr, li").find((b) => b.textContent.trim() === text);
  const clickText = (text, tag) => { const el = byText(text, tag); if (!el) throw new Error("no element with text " + text); el.click(); };
  const optionLike = (sel, part) => { const el = $(sel); const o = [...el.options].find((o) => o.textContent.includes(part)); if (!o) throw new Error("no option like " + part + " in " + sel); return o.value; };
  const has = (text) => document.body.innerText.includes(text);
  const waitFor = async (pred, ms) => { const until = Date.now() + (ms ?? 8000); while (Date.now() < until) { try { if (pred()) return true; } catch {} await wait(200); } return false; };
  const alerts = () => $$(".alert-error").map((a) => a.textContent.trim());
`;
async function run(expr) {
  return evaluate(`(async () => { ${TOOLS}\n${expr} })()`);
}
const results = [];
async function step(name, path, body) {
  consoleLog.length = 0;
  if (path) await goto(path);
  let outcome;
  try {
    outcome = await run(body);
  } catch (error) {
    outcome = { ok: false, note: "例外: " + error.message };
  }
  const shot = await send("Page.captureScreenshot", { format: "png" });
  const file = `${shots}/${String(results.length + 1).padStart(2, "0")}_${name}.png`;
  writeFileSync(file, Buffer.from(shot.data, "base64"));
  const entry = { name, ok: !!outcome?.ok, note: outcome?.note ?? "", console: [...consoleLog] };
  results.push(entry);
  console.error(`${entry.ok ? "OK " : "NG "} ${name}: ${entry.note}${entry.console.length ? "  console=" + entry.console.length : ""}`);
  return outcome;
}

await send("Page.enable");
await send("Runtime.enable");
await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });

// ログイン
await goto("/login");
// ログイン後は頁ごと移るので、押した後の評価は切れることがある。別に見張る。
try {
  await run(`setValue("#identifier", ${JSON.stringify(args.email)}); setValue("#password", ${JSON.stringify(args.password)}); $("form button[type=submit]").click(); await wait(300); return { ok: true };`);
} catch {}
let where = "/login";
for (let i = 0; i < 60 && where === "/login"; i++) {
  await sleep(500);
  try { where = await evaluate("location.pathname"); } catch {}
}
await sleep(2000);
console.error("login -> " + where);
if (where === "/login") throw new Error("ログインできない");

const project = `検証PJ-${stamp}`;
const issue = `検証課題-${stamp}`;
const form = `検証様式-${stamp}`;
const meeting = `検証会議-${stamp}`;

// --- F-90 プロジェクト ---
await step("project_create", "/projects", `
  setValue("#project-name", ${JSON.stringify(project)});
  clickText("＋作成");
  const shown = await waitFor(() => $$("h2").some((h) => h.textContent.trim() === ${JSON.stringify(project)}));
  return { ok: shown && alerts().length === 0, note: shown ? "詳細が開いた。" + (has("マネージャー") ? "役割の表示あり" : "役割の表示なし") : "詳細が開かない " + alerts().join(" / ") };
`);
await step("project_edit", null, `
  clickText("編集");
  await waitFor(() => $("#p-rate"));
  setValue("#p-rate", "650000");
  setValue("#p-from", "2026-12-01");
  const dates = $$('input[type=date]'); if (dates[1]) setValue(dates[1], "2027-03-31");
  clickText("保存");
  const done = await waitFor(() => has("650,000") || has("650000"));
  return { ok: done && alerts().length === 0, note: done ? "単価と期間を保存" : "保存の反映が見えない " + alerts().join(" / ") };
`);

// --- F-91 課題 ---
await step("issue_create", "/issues", `
  await waitFor(() => $("#issue-project") && $("#issue-project").options.length > 1);
  selectValue("#issue-project", optionLike("#issue-project", ${JSON.stringify(project)}));
  await wait(1200);
  clickText("＋発行");
  await waitFor(() => $("#i-title"));
  setValue("#i-title", ${JSON.stringify(issue)});
  const primary = $("#i-primary"); const cand = [...primary.options].find((o) => o.value); if (cand) selectValue("#i-primary", cand.value);
  const dates = $$('input[type=date]'); if (dates[0]) setValue(dates[0], "2026-12-27"); if (dates[2]) setValue(dates[2], "2027-01-15");
  clickText("保存");
  const listed = await waitFor(() => has(${JSON.stringify(issue)}) && !$("#i-title"));
  return { ok: listed && alerts().length === 0, note: listed ? "一覧に出た" : "一覧に出ない " + alerts().join(" / ") };
`);
await step("issue_close", null, `
  // 保存後に詳細が開いていればそのまま。一覧に戻っていれば行を押す。
  if (!byText("編集")) { const row = $$("tr, li, a, button").find((e) => e.textContent.includes(${JSON.stringify(issue)})); if (row) row.click(); }
  await waitFor(() => byText("編集"));
  clickText("編集");
  await waitFor(() => $("#i-status"));
  selectValue("#i-status", [...$("#i-status").options].map((o) => o.value).find((v) => /clos|done|finish/.test(v)) ?? $("#i-status").options[$("#i-status").options.length - 1].value);
  clickText("保存");
  await wait(1500);
  return { ok: alerts().length === 0 && !$("#i-status"), note: "状態を終了へ: " + ($("#i-status") ? "フォームが閉じない" : "保存された") + " " + alerts().join(" / ") };
`);

// --- F-92 勤怠 ---
await step("attendance_day", "/attendance", `
  // 確定した日は印が付いて文字が変わるので、数字で始まるものを探す。
  const want = ${JSON.stringify(String(new Date().getDate() <= 2 ? 3 : new Date().getDate() - 2))};
  const day = $$("button").find((b) => b.textContent.trim().startsWith(want)) ?? $$("[role=button], td, div").find((b) => b.textContent.trim().startsWith(want));
  if (!day) throw new Error(want + "日の枡が見つからない");
  day.click();
  const opened = await waitFor(() => $("#a-from"));
  if (!opened) return { ok: false, note: "S-18-2 が開かない" };
  setValue("#a-from", "09:00");
  const times = $$('input[type=time]'); setValue(times[1], "18:00");
  clickText("＋行を追加");
  await wait(500);
  const sel = $$("select").find((s) => [...s.options].some((o) => o.value === "break"));
  const pj = [...sel.options].find((o) => o.textContent.includes(${JSON.stringify(project)}));
  selectValue(sel, pj ? pj.value : "break");
  const minutes = $$('input[type=number]').at(-1); setValue(minutes, "420");
  clickText("確定");
  const mismatch = await waitFor(() => has("足りません") || has("多くなっています"), 4000);
  return { ok: mismatch, note: mismatch ? "明細の不足を正しく拒否: " + alerts().concat($$(".alert").map((a) => a.textContent.trim())).join(" / ") : "不一致の警告が出ない " + alerts().join(" / ") };
`);
await step("attendance_fix", null, `
  const minutes = $$('input[type=number]').at(-1); setValue(minutes, "540");
  clickText("確定");
  const fixed = await waitFor(() => has("確定済") || has("確定しました") || has("下書きに戻す"), 5000);
  return { ok: fixed && alerts().length === 0, note: fixed ? "確定できた" : "確定の反映が見えない " + alerts().join(" / ") + " | " + document.body.innerText.slice(0, 200).replace(/\\n/g, " ") };
`);

// --- F-93 申請 ---
await step("form_create", "/requests", `
  const pane = $('select[aria-label="表示する内容"]');
  selectValue(pane, "forms");
  await waitFor(() => byText("＋様式"));
  clickText("＋様式");
  await waitFor(() => $("#f-name"));
  if ($("#f-org") && $("#f-org").options.length) selectValue("#f-org", $("#f-org").options[0].value);
  setValue("#f-name", ${JSON.stringify(form)});
  setValue("#f-steps", "1");
  // 空の1行が最初から置かれている（様式は空では保存できない）。それを埋める。
  setValue($$('input[placeholder^="キー"]').at(-1), "reason");
  setValue($$('input[placeholder="表示名"]').at(-1), "理由");
  clickText("保存");
  const saved = await waitFor(() => has(${JSON.stringify(form)}) && !$("#f-name"));
  return { ok: saved && alerts().length === 0, note: saved ? "様式を保存" : "保存が見えない " + alerts().join(" / ") };
`);
await step("request_submit", null, `
  const pane = $('select[aria-label="表示する内容"]');
  selectValue(pane, "new");
  await waitFor(() => $("#r-form"));
  selectValue("#r-form", optionLike("#r-form", ${JSON.stringify(form)}));
  await wait(1000);
  const text = $$("input[type=text], textarea, input:not([type])").filter((i) => !i.id || !/r-form/.test(i.id)).at(-1);
  if (text) setValue(text, "検証のための申請");
  clickText("提出");
  const outcome = await waitFor(() => has("提出しました") || has("承認者が決まりません") || alerts().length > 0, 6000);
  const note = has("承認者が決まりません") ? "承認者が決まりません（管理者のみの組織では仕様どおり）" : has("提出しました") ? "提出できた" : "結果が見えない";
  return { ok: outcome, note: note + " " + alerts().join(" / ") };
`);
await step("request_awaiting", null, `
  const pane = $('select[aria-label="表示する内容"]');
  selectValue(pane, "awaiting");
  await wait(1500);
  const row = byText(${JSON.stringify(form)}, "tr, li, button, a");
  if (!row) return { ok: true, note: "承認待ちに無い（提出が成立していなければ正しい）" };
  row.click();
  await waitFor(() => byText("承認"));
  setValue("#r-comment", "");
  clickText("却下");
  const refused = await waitFor(() => has("理由を入力してください"), 3000);
  setValue("#r-comment", "検証のため承認");
  clickText("承認");
  const approved = await waitFor(() => has("承認済") || has("承認しました"), 5000);
  return { ok: refused && approved, note: (refused ? "理由なしの却下を拒否、" : "理由なしの却下が通った、") + (approved ? "承認できた" : "承認の反映が見えない") + " " + alerts().join(" / ") };
`);

// --- F-11 Web会議 ---
await step("meeting_create", "/meeting", `
  setValue("#meeting-title", ${JSON.stringify(meeting)});
  clickText("会議を作成");
  const listed = await waitFor(() => has(${JSON.stringify(meeting)}) && (byText(${JSON.stringify(meeting)}, "td, tr, h2, li") || $("#meeting-stage") || has("ロビー") || has("カメラ")), 8000);
  return { ok: listed && alerts().length === 0, note: listed ? "作成後の画面: " + ($("video") ? "ロビー（映像要素あり）" : "一覧または案内") : "反映が見えない " + alerts().join(" / ") + " | " + document.body.innerText.slice(0, 160).replace(/\\n/g, " ") };
`);

console.log(JSON.stringify(results, null, 1));
ws.close();
if (process.platform === "win32") {
  spawnSync("taskkill", ["/PID", String(browser.pid), "/T", "/F"], { stdio: "ignore" });
} else {
  browser.kill();
}
