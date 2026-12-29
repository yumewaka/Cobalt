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
const shots = args.shots ?? "D:/tmp/cobalt-check/shots-attach";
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


// 課題と申請の添付（E-17-05／E-17-06、field_type=attachment）。
// 引数: --email/--password（管理者）、--a-email/--a-password（申請者・課題の担当）、
//       --b-email/--b-password（別の利用者。参照の可否を見るだけ）、--org（様式を置く組織名）
spawnSync("powershell", ["-NoProfile", "-Command", "Get-CimInstance Win32_Process -Filter \"Name='msedge.exe'\" | Where-Object { $_.CommandLine -like '*cobalt-check-profile*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }"], { stdio: "ignore" });
const memo = args.file ?? "D:/tmp/cobalt-check/files/memo.txt";
async function setFiles(who, selector, files) {
  const { root } = await who.send("DOM.getDocument", { depth: 0 });
  const { nodeId } = await who.send("DOM.querySelector", { nodeId: root.nodeId, selector });
  if (!nodeId) throw new Error("file input not found: " + selector);
  await who.send("DOM.setFileInputFiles", { files, nodeId });
}
const form = `添付検証-${stamp}`;
const issueTitle = `添付の課題-${stamp}`;

// ---------- 管理者：添付の項目を持つ様式 ----------
const admin = await session(9395);
console.error("admin login -> " + await admin.login(args.email, args.password));
await admin.step("form_with_attachment", "/requests", `
  selectValue($('select[aria-label="表示する内容"]'), "forms");
  await waitFor(() => byText("＋様式"));
  await clickText("＋様式");
  await waitFor(() => $("#f-name"));
  await waitFor(() => $("#f-org") && [...$("#f-org").options].some((o) => o.textContent.includes(${JSON.stringify(args.org)})), 8000);
  selectValue("#f-org", optionLike("#f-org", ${JSON.stringify(args.org)}));
  setValue("#f-name", ${JSON.stringify(form)});
  setValue("#f-steps", "1");
  setValue($$('input[placeholder^="キー"]').at(-1), "reason");
  setValue($$('input[placeholder="表示名"]').at(-1), "理由");
  await clickText("＋項目");
  await wait(300);
  setValue($$('input[placeholder^="キー"]').at(-1), "files");
  setValue($$('input[placeholder="表示名"]').at(-1), "内訳");
  selectValue($$(".field-row select").at(-1), "attachment");
  await clickText("保存");
  const saved = await waitFor(() => has(${JSON.stringify(form)}) && !$("#f-name"), 10000);
  return { ok: saved && alerts().length === 0, note: saved ? "添付の項目を持つ様式を保存" : "保存が見えない " + alerts().join(" / ") };
`);
admin.close();

// ---------- A：申請に添付して提出 ----------
const a = await session(9396);
console.error("A login -> " + await a.login(args["a-email"], args["a-password"]));
await a.step("request_pick_form", "/requests", `
  selectValue($('select[aria-label="表示する内容"]'), "new");
  await waitFor(() => $("#r-form") && [...$("#r-form").options].some((o) => o.textContent.includes(${JSON.stringify(form)})), 8000);
  selectValue("#r-form", optionLike("#r-form", ${JSON.stringify(form)}));
  const shown = await waitFor(() => $("section.settings-form input[type=file]") && byText("ファイルを追加", "label, button"), 8000);
  const text = $$("input.input[type=text]").find((i) => i.id !== "r-form");
  if (text) setValue(text, "添付の検証");
  return { ok: shown, note: shown ? "添付の項目が描かれた" : "添付の入力が無い: " + mainText().slice(0, 160) };
`);
await setFiles(a, "section.settings-form input[type=file]", [memo]);
await a.step("request_attach", null, `
  const listed = await waitFor(() => $$("section.settings-form .attachment-list li").some((li) => li.textContent.includes("memo.txt")), 15000);
  return { ok: listed, note: listed ? "memo.txt が項目に載った" : "載らない " + alerts().join(" / ") };
`);
const submitted = await a.step("request_submit", null, `
  await clickText("提出");
  const done = await waitFor(() => has("提出しました") || $$('a[href^="/attachments/request/"]').length > 0, 10000);
  await waitFor(() => $$('a[href^="/attachments/request/"]').length > 0, 8000);
  const links = $$('a[href^="/attachments/request/"]').map((x) => ({ href: x.getAttribute("href"), text: norm(x.textContent) }));
  return { ok: done && links.length === 1 && alerts().length === 0, note: "提出後の詳細の添付: " + JSON.stringify(links), links };
`);
const requestHref = submitted?.links?.[0]?.href ?? "";
await a.step("request_download", null, `
  const r = await fetch(${JSON.stringify(requestHref)});
  const body = await r.text();
  return { ok: r.status === 200 && body.length > 0, note: "GET " + ${JSON.stringify(requestHref)} + " -> " + r.status + " " + (r.headers.get("content-type") ?? "") + " " + body.length + " bytes" };
`);

// ---------- A：課題を発行して添付 ----------
await a.step("issue_create", "/issues", `
  await waitFor(() => $("#issue-project") && $("#issue-project").options.length > 0, 8000);
  await wait(800);
  await clickText("＋発行");
  await waitFor(() => $("#i-title"), 8000);
  setValue("#i-title", ${JSON.stringify(issueTitle)});
  await waitFor(() => $("#i-primary") && [...$("#i-primary").options].some((o) => o.value), 8000);
  const primary = $("#i-primary");
  const option = [...primary.options].find((o) => o.value);
  if (option) selectValue(primary, option.value);
  await clickText("保存");
  const listed = await waitFor(() => $$("tr").some((r) => r.textContent.includes(${JSON.stringify(issueTitle)})) || has("添付"), 10000);
  return { ok: listed && alerts().length === 0, note: listed ? "発行した" : "反映が見えない " + alerts().join(" / ") + " | " + mainText().slice(0, 160) };
`);
await a.step("issue_open", null, `
  if (!has("ファイルを添付")) { const row = $$("tr").find((r) => r.textContent.includes(${JSON.stringify(issueTitle)})); if (row) row.click(); }
  const opened = await waitFor(() => has("ファイルを添付") && $("input[type=file]"), 8000);
  return { ok: opened, note: opened ? "詳細を開いた" : "添付の入口が無い: " + mainText().slice(0, 160) };
`);
await setFiles(a, "input[type=file]", [memo]);
const attached = await a.step("issue_attach", null, `
  const shown = await waitFor(() => $$('a[href^="/attachments/issue/"]').some((x) => x.textContent.includes("memo.txt")), 15000);
  const links = $$('a[href^="/attachments/issue/"]').map((x) => x.getAttribute("href"));
  return { ok: shown, note: shown ? "memo.txt が課題に載った" : "載らない " + alerts().join(" / "), links };
`);
const issueHref = attached?.links?.[0] ?? "";
await a.step("issue_download", null, `
  const r = await fetch(${JSON.stringify(issueHref)});
  const body = await r.text();
  return { ok: r.status === 200 && body.length > 0, note: "GET " + ${JSON.stringify(issueHref)} + " -> " + r.status + " " + body.length + " bytes" };
`);
a.close();

// ---------- B：到達できない人からの参照（結果を記録する） ----------
if (args["b-email"]) {
  const b = await session(9397);
  console.error("B login -> " + await b.login(args["b-email"], args["b-password"]));
  await b.step("other_user_fetch", "/", `
    const issue = await fetch(${JSON.stringify(issueHref)});
    const request = await fetch(${JSON.stringify(requestHref)});
    return { ok: true, note: "課題の添付 -> " + issue.status + "、申請の添付 -> " + request.status + "（この人が記録に到達できるなら 200、できなければ 403）" };
  `);
  b.close();
}
console.log(JSON.stringify({ stamp, form, issueTitle, results }, null, 1));
