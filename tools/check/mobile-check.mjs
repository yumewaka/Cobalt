// スマホ幅での版面確認。Edge を headless で立て、CDP で画面幅を上書きし、
// ログイン後に各経路を開いて「はみ出し」「コンソールの誤り」「資源の重複」を数える。
//
// 使い方:
//   node mobile-check.mjs --base http://127.0.0.1:3000 --width 390 \
//        --email admin@cobalt.test --password '...' [--new-password '...'] \
//        --paths /,/chat,/storage --shots ./shots [--tap "selector"]...
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";

const args = {};
const taps = [];
for (let i = 2; i < process.argv.length; i++) {
  const a = process.argv[i];
  if (a === "--tap") { taps.push(process.argv[++i]); continue; }
  if (a.startsWith("--")) args[a.slice(2)] = process.argv[++i];
}
const base = args.base ?? "http://127.0.0.1:3000";
const width = Number(args.width ?? 390);
const height = Number(args.height ?? 844);
const paths = (args.paths ?? "/").split(",");
const shots = args.shots ?? "./shots";
const port = Number(args.port ?? 9333);
const edge = args.browser ?? "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe";
mkdirSync(shots, { recursive: true });

const profile = `${(process.env.TEMP ?? "/tmp").split(String.fromCharCode(92)).join("/")}/cobalt-check-profile-${port}`;
const browser = spawn(edge, [
  "--headless=new", `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`,
  "--no-first-run", "--no-default-browser-check", "--disable-gpu", "about:blank",
], { stdio: "ignore" });

let wsUrl;
for (let i = 0; i < 50 && !wsUrl; i++) {
  try {
    const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    wsUrl = list.find((t) => t.type === "page")?.webSocketDebuggerUrl;
  } catch { await sleep(200); }
}
if (!wsUrl) { browser.kill(); throw new Error("Edge の CDP に繋がらない"); }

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
    const text = msg.params.args.map((a) => a.value ?? a.description ?? "").join(" ");
    consoleLog.push({ level: msg.params.type, text });
  } else if (msg.method === "Runtime.exceptionThrown") {
    consoleLog.push({ level: "exception", text: msg.params.exceptionDetails.text + " " + (msg.params.exceptionDetails.exception?.description ?? "") });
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
  if (r.exceptionDetails) throw new Error("evaluate: " + JSON.stringify(r.exceptionDetails));
  return r.result.value;
}
async function navigate(url) {
  const before = loadEvents;
  await send("Page.navigate", { url });
  for (let i = 0; i < 100 && loadEvents === before; i++) await sleep(100);
  // 水和を待つ。開発ビルドの WASM は 89MB あり、取得と初期化に数秒かかる。
  // 先に値を入れると、水和した瞬間に空の信号で上書きされる。
  for (let i = 0; i < 300; i++) {
    const ready = await evaluate(`performance.getEntriesByType("resource").some((e) => e.name.endsWith(".wasm") && e.responseEnd > 0)`);
    if (ready) break;
    await sleep(200);
  }
  await sleep(Number(args.settle ?? 2500));
}
async function setValue(selector, value) {
  await evaluate(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)});
    if (!el) return "missing";
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
    setter.call(el, ${JSON.stringify(value)});
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
    return "ok";
  })()`);
}
async function click(selector) {
  return evaluate(`(() => { const el = document.querySelector(${JSON.stringify(selector)}); if (!el) return "missing"; el.click(); return "ok"; })()`);
}

await send("Page.enable");
await send("Runtime.enable");
await send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 2, mobile: true });
await send("Emulation.setTouchEmulationEnabled", { enabled: true });

// ログイン
await navigate(`${base}/login`);
if (args.email) {
  await setValue("#identifier", args.email);
  await setValue("#password", args.password ?? "");
  await click("form button[type=submit], form .btn-primary");
  await sleep(2500);
  let url = await evaluate("location.pathname");
  if (url === "/login" && args["new-password"]) {
    const has = await evaluate("!!document.querySelector('#new-password')");
    if (has) {
      await setValue("#new-password", args["new-password"]);
      await setValue("#confirm-password", args["new-password"]);
      await click("form button[type=submit], form .btn-primary");
      await sleep(2500);
      url = await evaluate("location.pathname");
    }
  }
  console.error(`login -> ${url}`);
}

const inspect = `(() => {
  const vw = window.innerWidth;
  const over = [];
  for (const el of document.querySelectorAll("body *")) {
    const r = el.getBoundingClientRect();
    if (r.width === 0 && r.height === 0) continue;
    if (r.right > vw + 1 || r.left < -1) {
      over.push({ tag: el.tagName.toLowerCase(), cls: el.className?.toString?.().slice(0, 80) ?? "", left: Math.round(r.left), right: Math.round(r.right), w: Math.round(r.width) });
    }
  }
  const res = window.__RESOLVED_RESOURCES ?? [];
  const seen = new Map(); let dup = 0;
  for (const v of res) { const k = JSON.stringify(v); seen.set(k, (seen.get(k) ?? 0) + 1); }
  for (const n of seen.values()) if (n > 1) dup += n - 1;
  return { vw, docWidth: document.documentElement.scrollWidth, over: over.slice(0, 12), overCount: over.length, resources: res.length, duplicateResources: dup, path: location.pathname };
})()`;

const results = [];
for (const path of paths) {
  consoleLog.length = 0;
  await navigate(`${base}${path}`);
  for (const t of taps) { await click(t); await sleep(Number(args["tap-pause"] ?? 800)); }
  const r = await evaluate(inspect);
  if (args.eval) r.eval = await evaluate(args.eval);
  r.console = consoleLog.filter((c) => c.level === "error" || c.level === "exception" || c.level === "warning").slice(0, 10);
  const shot = await send("Page.captureScreenshot", { format: "png", captureBeyondViewport: false });
  const name = path.replace(/[^a-z0-9]+/gi, "_") || "root";
  writeFileSync(`${shots}/${width}${name}.png`, Buffer.from(shot.data, "base64"));
  results.push(r);
  console.error(`${path}: doc ${r.docWidth}/${r.vw} over=${r.overCount} res=${r.resources} dup=${r.duplicateResources} errs=${r.console.length}` + (args.eval ? ` eval=${JSON.stringify(r.eval)}` : ""));
}
console.log(JSON.stringify(results, null, 1));
ws.close();
// Edge は子プロセスを何個も持ち、親だけ殺すと残る（実測：71個たまってサーバが
// 重くなった）。Windows では木ごと落とす。
if (process.platform === "win32") {
  spawnSync("taskkill", ["/PID", String(browser.pid), "/T", "/F"], { stdio: "ignore" });
} else {
  browser.kill();
}
