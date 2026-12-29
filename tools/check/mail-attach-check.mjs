// メールの添付送信（C-08-10）をブラウザで確かめる。ファイルは CDP の
// DOM.setFileInputFiles で入れる（JS からは <input type=file> に値を入れられない）。
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync, readdirSync, existsSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";

const args = {};
for (let i = 2; i < process.argv.length; i++) {
  const a = process.argv[i];
  if (a.startsWith("--")) args[a.slice(2)] = process.argv[++i];
}
const base = args.base ?? "http://127.0.0.1:3100";
const shots = args.shots ?? "D:/tmp/cobalt-check/shots-mail";
const port = Number(args.port ?? 9360);
const outboxRoot = args.outbox ?? "D:/tmp/cobalt-check/db/mail-outbox";
const small = args.small ?? "D:/tmp/cobalt-check/files/memo.txt";
const big = args.big ?? "D:/tmp/cobalt-check/files/big.bin";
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
  if (msg.method === "Runtime.consoleAPICalled" && (msg.params.type === "error" || msg.params.type === "warning")) {
    consoleLog.push(msg.params.type + ": " + msg.params.args.map((a) => a.value ?? a.description ?? "").join(" ").slice(0, 300));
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
const TOOLS = `
  const $ = (s) => document.querySelector(s);
  const $$ = (s) => [...document.querySelectorAll(s)];
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const setter = (el) => Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value").set;
  const setValue = (sel, v) => { const el = typeof sel === "string" ? $(sel) : sel; if (!el) throw new Error("missing " + sel); setter(el).call(el, v); el.dispatchEvent(new Event("input", { bubbles: true })); el.dispatchEvent(new Event("change", { bubbles: true })); };
  const byText = (text, tag) => $$(tag ?? "button, a").find((b) => b.textContent.trim() === text);
  const clickText = (text, tag) => { const el = byText(text, tag); if (!el) throw new Error("no element with text " + text); el.click(); };
  const has = (text) => document.body.innerText.includes(text);
  const waitFor = async (pred, ms) => { const until = Date.now() + (ms ?? 8000); while (Date.now() < until) { try { if (pred()) return true; } catch {} await wait(200); } return false; };
  const alerts = () => $$(".alert-error").map((a) => a.textContent.trim());
  const listed = () => $$("section.compose .attachment-list li").map((li) => li.textContent.trim());
`;
async function run(expr) { return evaluate(`(async () => { ${TOOLS}\n${expr} })()`); }
async function setFiles(selector, files) {
  const { root } = await send("DOM.getDocument", { depth: 0 });
  const { nodeId } = await send("DOM.querySelector", { nodeId: root.nodeId, selector });
  if (!nodeId) throw new Error("file input not found: " + selector);
  await send("DOM.setFileInputFiles", { files, nodeId });
}
function outboxFiles() {
  if (!existsSync(outboxRoot)) return [];
  const out = [];
  for (const user of readdirSync(outboxRoot)) {
    for (const f of readdirSync(`${outboxRoot}/${user}`)) out.push(`${user}/${f}`);
  }
  return out;
}
const results = [];
async function step(name, body) {
  consoleLog.length = 0;
  let outcome;
  try { outcome = await body(); } catch (error) { outcome = { ok: false, note: "例外: " + error.message }; }
  const shot = await send("Page.captureScreenshot", { format: "png" });
  writeFileSync(`${shots}/${String(results.length + 1).padStart(2, "0")}_${name}.png`, Buffer.from(shot.data, "base64"));
  const entry = { name, ok: !!outcome?.ok, note: outcome?.note ?? "", console: [...consoleLog] };
  results.push(entry);
  console.error(`${entry.ok ? "OK " : "NG "} ${name}: ${entry.note}${entry.console.length ? "  console=" + entry.console.length : ""}`);
}

await send("Page.enable");
await send("Runtime.enable");
await send("DOM.enable");
await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await goto("/login");
try {
  await run(`setValue("#identifier", ${JSON.stringify(args.email)}); setValue("#password", ${JSON.stringify(args.password)}); $("form button[type=submit]").click(); await wait(300); return 1;`);
} catch {}
let where = "/login";
for (let i = 0; i < 60 && where === "/login"; i++) { await sleep(500); try { where = await evaluate("location.pathname"); } catch {} }
await sleep(2000);
console.error("login -> " + where);

// アカウントが無ければ、接続テストなしで1つ作る（E-13-10 の確認を経る）。
await goto("/account?view=mail");
await step("ensure_account", async () => run(`
  if (has("admin@cobalt.test") && !byText("＋ 追加")) return { ok: true, note: "既にある" };
  if (!byText("＋ 追加")) return { ok: false, note: "一覧も追加釦も無い: " + document.body.innerText.slice(0, 100) };
  if (has("admin@cobalt.test")) return { ok: true, note: "既にある" };
  clickText("＋ 追加");
  await waitFor(() => $("#mail-display"));
  setValue("#mail-display", "検証");
  setValue("#mail-address", "admin@cobalt.test");
  setValue($('input[aria-label="受信サーバ"]'), "imap.invalid");
  setValue($('input[aria-label="受信ポート"]'), "993");
  setValue($('input[aria-label="受信のユーザ名"]'), "admin");
  setValue($$('input[type=password]')[0], "dummy-password");
  setValue($('input[placeholder="smtp.example.jp"]'), "smtp.invalid");
  const outPort = $('input[aria-label="送信ポート"]'); if (outPort) setValue(outPort, "465");
  clickText("保存");
  const asked = await waitFor(() => has("接続を確認せずに"), 5000);
  if (asked) { const go = $$(".modal button, [role=dialog] button").find((b) => b.textContent.includes("保存")); if (go) go.click(); }
  const saved = await waitFor(() => has("admin@cobalt.test") && !$("#mail-display"), 10000);
  return { ok: saved, note: saved ? "アカウントを保存（確認: " + asked + "）" : "保存できない " + alerts().join(" / ") };
`));

await goto("/mail");
await step("open_compose", async () => {
  const opened = await run(`clickText("✉ 新規作成"); const ok = await waitFor(() => $("section.compose input[type=file]")); return { ok, note: ok ? "作成フォームが開き、添付の入力がある" : "作成フォームが開かない: " + document.body.innerText.slice(0, 120) };`);
  return opened;
});
const before = outboxFiles().length;
await step("attach_small", async () => {
  await setFiles("section.compose input[type=file]", [small]);
  const r = await run(`const ok = await waitFor(() => listed().some((t) => t.includes("memo.txt"))); return { ok, listed: listed(), total: $$("section.compose .caption").map((c) => c.textContent).find((t) => t.includes("合計")) ?? "" };`);
  const after = outboxFiles().length;
  return { ok: r.ok && after === before + 2, note: `一覧=${JSON.stringify(r.listed)} ${r.total.trim()} 置き場のファイル ${before}→${after}` };
});
await step("attach_too_big", async () => {
  await setFiles("section.compose input[type=file]", [big]);
  const r = await run(`const ok = await waitFor(() => has("添付ファイルの合計サイズが上限を超えています"), 5000); return { ok, listed: listed() };`);
  return { ok: r.ok && r.listed.length === 1 && outboxFiles().length === before + 2, note: `上限超過の文言 ${r.ok ? "あり" : "なし"}、一覧は ${r.listed.length} 件のまま、置き場 ${outboxFiles().length}` };
});
await step("detach", async () => {
  const r = await run(`$("section.compose .attachment-list button").click(); const ok = await waitFor(() => listed().length === 0); await wait(1500); return { ok };`);
  const after = outboxFiles().length;
  return { ok: r.ok && after === before, note: `一覧から消え、置き場 ${after}（元 ${before}）` };
});
await step("send_fails_keeps_files", async () => {
  await setFiles("section.compose input[type=file]", [small]);
  await run(`await waitFor(() => listed().length === 1);`);
  const r = await run(`setValue("#mail-to", "someone@example.invalid"); setValue("#mail-subject", "添付の検証"); clickText("送信"); const failed = await waitFor(() => alerts().length > 0 || has("メールを送信しました"), 30000); return { failed, alerts: alerts(), sent: has("メールを送信しました"), listed: listed() };`);
  const after = outboxFiles().length;
  const note = r.sent ? `送信できた（置き場 ${after}）` : `送信は失敗（想定どおり: ${r.alerts.join(" / ").slice(0, 80)}）、添付は残る ${r.listed.length} 件、置き場 ${after}`;
  return { ok: r.sent ? after === before : (r.failed && r.listed.length === 1 && after === before + 2), note };
});
await step("discard_on_close", async () => {
  const r = await run(`clickText("✕"); const asked = await waitFor(() => byText("破棄")); if (!asked) return { ok: false, note: "閉じる確認が出ない" }; clickText("破棄"); await wait(2000); return { ok: !$("section.compose") };`);
  const after = outboxFiles().length;
  return { ok: r.ok && after === before, note: `フォームが閉じ、置き場 ${after}（元 ${before}）` };
});
console.log(JSON.stringify(results, null, 1));
ws.close();
if (process.platform === "win32") spawnSync("taskkill", ["/PID", String(browser.pid), "/T", "/F"], { stdio: "ignore" }); else browser.kill();
