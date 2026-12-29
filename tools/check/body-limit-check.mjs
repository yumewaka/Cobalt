// 2MB を超えるファイルが、ストレージのアップロードとチャットの添付で通るかを見る。
// axum の既定の本文上限（2MB）が効いたままなら、413 で落ちる。
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";

const args = {};
for (let i = 2; i < process.argv.length; i++) {
  const a = process.argv[i];
  if (a.startsWith("--")) args[a.slice(2)] = process.argv[++i];
}
const base = args.base ?? "http://127.0.0.1:3100";
const shots = args.shots ?? "D:/tmp/cobalt-check/shots-limit";
const port = Number(args.port ?? 9370);
const file = args.file ?? "D:/tmp/cobalt-check/files/limit-3mb.bin";
const waitMs = Number(args.wait ?? 15000);
const edge = "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe";
mkdirSync(shots, { recursive: true });
const profile = `${(process.env.TEMP ?? "/tmp").split(String.fromCharCode(92)).join("/")}/cobalt-check-profile-${port}`;
const browser = spawn(edge, ["--headless=new", `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check", "--disable-gpu", "--window-size=1440,900", "about:blank"], { stdio: "ignore" });
let wsUrl;
for (let i = 0; i < 50 && !wsUrl; i++) {
  try { const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json(); wsUrl = list.find((t) => t.type === "page")?.webSocketDebuggerUrl; } catch { await sleep(200); }
}
if (!wsUrl) throw new Error("Edge の CDP に繋がらない");
const ws = new WebSocket(wsUrl);
await new Promise((resolve, reject) => { ws.addEventListener("open", resolve); ws.addEventListener("error", () => reject(new Error("CDP の WebSocket に繋がらない（古い Edge が port を握っている）"))); });
let seq = 0; const pending = new Map(); const consoleLog = []; let loadEvents = 0;
const network = [];
ws.addEventListener("message", (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.id && pending.has(msg.id)) { pending.get(msg.id)(msg); pending.delete(msg.id); return; }
  if (msg.method === "Network.responseReceived") {
    const u = msg.params.response.url;
    if (u.includes("/files/upload") || u.includes("/chat/attach")) network.push({ url: u.replace(base, ""), status: msg.params.response.status });
  } else if (msg.method === "Runtime.consoleAPICalled" && (msg.params.type === "error" || msg.params.type === "warning")) {
    consoleLog.push(msg.params.args.map((a) => a.value ?? a.description ?? "").join(" ").slice(0, 200));
  } else if (msg.method === "Page.loadEventFired") loadEvents++;
});
function send(method, params = {}) { const id = ++seq; ws.send(JSON.stringify({ id, method, params })); return new Promise((resolve, reject) => pending.set(id, (m) => m.error ? reject(new Error(method + ": " + JSON.stringify(m.error))) : resolve(m.result))); }
async function evaluate(expression) { const r = await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true }); if (r.exceptionDetails) throw new Error("evaluate: " + (r.exceptionDetails.exception?.description ?? r.exceptionDetails.text)); return r.result.value; }
async function goto(path) {
  const before = loadEvents; await send("Page.navigate", { url: `${base}${path}` });
  for (let i = 0; i < 100 && loadEvents === before; i++) await sleep(100);
  for (let i = 0; i < 300; i++) { if (await evaluate(`performance.getEntriesByType("resource").some((e) => e.name.endsWith(".wasm") && e.responseEnd > 0)`)) break; await sleep(200); }
  await sleep(2500);
}
const TOOLS = `
  const $ = (s) => document.querySelector(s); const $$ = (s) => [...document.querySelectorAll(s)];
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const setter = (el) => Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value").set;
  const setValue = (sel, v) => { const el = typeof sel === "string" ? $(sel) : sel; setter(el).call(el, v); el.dispatchEvent(new Event("input", { bubbles: true })); el.dispatchEvent(new Event("change", { bubbles: true })); };
  const has = (t) => document.body.innerText.includes(t);
  const waitFor = async (pred, ms) => { const until = Date.now() + (ms ?? 8000); while (Date.now() < until) { try { if (pred()) return true; } catch {} await wait(200); } return false; };
`;
async function run(expr) { return evaluate(`(async () => { ${TOOLS}\n${expr} })()`); }
async function setFiles(selector) {
  const { root } = await send("DOM.getDocument", { depth: 0 });
  const { nodeId } = await send("DOM.querySelector", { nodeId: root.nodeId, selector });
  if (!nodeId) throw new Error("file input not found: " + selector);
  await send("DOM.setFileInputFiles", { files: [file], nodeId });
}
async function shot(name) { const s = await send("Page.captureScreenshot", { format: "png" }); writeFileSync(`${shots}/${name}.png`, Buffer.from(s.data, "base64")); }

await send("Page.enable"); await send("Runtime.enable"); await send("DOM.enable"); await send("Network.enable");
await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await goto("/login");
try { await run(`setValue("#identifier", ${JSON.stringify(args.email)}); setValue("#password", ${JSON.stringify(args.password)}); $("form button[type=submit]").click(); await wait(300); return 1;`); } catch {}
let where = "/login";
for (let i = 0; i < 60 && where === "/login"; i++) { await sleep(500); try { where = await evaluate("location.pathname"); } catch {} }
await sleep(2000);
console.error("login -> " + where);

// ストレージ：ツールバーのアップロード入力へ 3MB を入れる。
await goto("/storage");
await run(`await waitFor(() => $('.toolbar input[type=file]'));`);
await setFiles(".toolbar input[type=file]");
await run(`await waitFor(() => has(${JSON.stringify(file.split("/").pop())}) && !has("アップロードしています"), ${waitMs}); await wait(1500);`);
const storageText = await run(`return { listed: has(${JSON.stringify(file.split("/").pop())}), alerts: $$(".alert, .toast, [role=alert], [role=status]").map((a) => a.textContent.trim()).filter(Boolean).slice(0, 3) };`);
await shot("storage");
console.error("storage: " + JSON.stringify(storageText) + " network=" + JSON.stringify(network.filter((n) => n.url.includes("/files/upload"))));

// チャット：最初のスペースを開き、作成欄の添付入力へ入れる。
await goto("/chat");
await run(`await waitFor(() => $('.composer input[type=file]'), 15000);`);
await setFiles(".composer input[type=file]");
await run(`await waitFor(() => $$(".attachment-list li").some((li) => li.textContent.includes(${JSON.stringify(file.split("/").pop())})) || $$(".toast").length > 0, ${waitMs}); await wait(1500);`);
const chatText = await run(`return { listed: $$(".attachment-list li").map((li) => li.textContent.trim()), alerts: $$(".toast, [role=alert]").map((a) => a.textContent.trim()).filter(Boolean).slice(0, 3) };`);
await shot("chat");
console.error("chat: " + JSON.stringify(chatText) + " network=" + JSON.stringify(network.filter((n) => n.url.includes("/chat/attach"))));
console.log(JSON.stringify({ storageText, chatText, network }, null, 1));
ws.close();
if (process.platform === "win32") spawnSync("taskkill", ["/PID", String(browser.pid), "/T", "/F"], { stdio: "ignore" }); else browser.kill();
