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
const shots = args.shots ?? "D:/tmp/cobalt-check/shots-sso";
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

// 番犬：どこかで固まっても 8 分で終わる（CDP の応答待ちが尽きないことがある）。
setTimeout(() => { console.error("watchdog: 8 分を超えたので打ち切る"); process.exit(2); }, 8 * 60 * 1000).unref();


// SSO（OIDC）ログイン（E-01-07〜E-01-09）。検証用の発行者は deploy/dev-sso の Dex。
// 引数: --email/--password（管理者）、--issuer（既定 http://127.0.0.1:5556/dex）、
//       --client（既定 cobalt）、--secret（既定 cobalt-dev-secret）、
//       --sso-user（Dex の利用者。既定 a-081523@cobalt.test）、--sso-pass（既定 password）、
//       --stranger（cobalt に居ない Dex の利用者。既定 nobody@cobalt.test）
spawnSync("powershell", ["-NoProfile", "-Command", "Get-CimInstance Win32_Process -Filter \"Name='msedge.exe'\" | Where-Object { $_.CommandLine -like '*cobalt-check-profile*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }"], { stdio: "ignore" });
const issuer = args.issuer ?? "http://127.0.0.1:5556/dex";
const client = args.client ?? "cobalt";
const secret = args.secret ?? "cobalt-dev-secret";
const ssoUser = args["sso-user"] ?? "a-081523@cobalt.test";
const ssoPass = args["sso-pass"] ?? "password";
const stranger = args.stranger ?? "nobody@cobalt.test";

// ---------- 管理者：S-14-2 に発行者を設定して有効にする ----------
const admin = await session(9398);
console.error("admin login -> " + await admin.login(args.email, args.password));
await admin.step("settings_sso", "/settings", `
  const item = $$(".settings-menu-item").find((b) => b.textContent.includes("認証・SSO"));
  if (!item) return { ok: false, note: "設定の項目に 認証・SSO が無い" };
  item.click();
  if (!(await waitFor(() => $("#sso-issuer"), 10000))) return { ok: false, note: "SSO の設定欄が出ない" };
  setValue("#sso-issuer", ${JSON.stringify(issuer)});
  setValue("#sso-client", ${JSON.stringify(client)});
  setValue("#sso-secret", ${JSON.stringify(secret)});
  selectValue("#sso-key", "email");
  await wait(300);
  const check = $$("label.field-check").find((l) => l.textContent.includes("SSO(OIDC) を有効にする"))?.querySelector("input");
  if (!check) return { ok: false, note: "有効化のチェックが無い" };
  if (check.disabled) return { ok: false, note: "有効化のチェックが押せない（接続設定が揃っていない扱い）" };
  if (!check.checked) check.click();
  await clickText("接続テスト");
  const probed = await waitFor(() => has("接続できました") || has("到達") || alerts().length > 0 || $$(".probe-line, .alert").length > 0, 15000);
  const probeText = $$(".alert, .probe-line, p").map((p) => norm(p.textContent)).filter((t) => /接続|発行者|取得|応答/.test(t)).slice(0, 2).join(" / ");
  await clickText("保存");
  await wait(2500);
  const bad = alerts();
  return { ok: bad.length === 0 && check.checked, note: (bad.length ? bad.join(" / ") : "SSO を有効にして保存") + "（接続テスト: " + (probeText || (probed ? "応答あり" : "応答なし")) + "）" };
`);
admin.close();

// ---------- 利用者：SSO でログイン（初回＝メールで結び付く） ----------
async function ssoLogin(who, user, pass) {
  await who.goto("/login");
  const started = await who.run(`
    const link = await waitFor(() => $$("a").find((a) => norm(a.textContent) === "SSO でログイン"), 10000);
    if (!link) return { ok: false, note: "SSO の釦が無い: " + mainText().slice(0, 120) };
    $$("a").find((a) => norm(a.textContent) === "SSO でログイン").click();
    return { ok: true };
  `);
  if (!started.ok) return started;
  // Dex のログイン画面（別オリジン）。
  let at = "";
  for (let i = 0; i < 60; i++) { await sleep(500); try { at = await who.run(`return location.href;`); } catch {} if (/5556/.test(at)) break; }
  if (!/5556/.test(at)) return { ok: false, note: "発行者の画面へ遷移しない: " + at };
  await sleep(1500);
  const filled = await who.run(`
    const ok = await waitFor(() => $("#login") && $("#password"), 10000);
    if (!ok) return { ok: false, note: "発行者のログイン欄が無い: " + document.body.innerText.slice(0, 160) };
    $("#login").value = ${JSON.stringify(user)};
    $("#password").value = ${JSON.stringify(pass)};
    ($("#submit-login") ?? $("button[type=submit]")).click();
    return { ok: true };
  `);
  if (!filled.ok) return filled;
  for (let i = 0; i < 60; i++) { await sleep(500); try { at = await who.run(`return location.href;`); } catch {} if (/127\.0\.0\.1:3[01]00/.test(at) && !/5556/.test(at)) break; }
  await sleep(3000);
  return { ok: true, note: "戻り先 " + at, at };
}

const user = await session(9399);
const first = await user.step("sso_first_login", null, `return { ok: true, note: "（SSO の手順は別に進める）" };`);
const r1 = await ssoLogin(user, ssoUser, ssoPass);
await user.step("sso_arrived", null, `
  const who = norm(document.body.innerText);
  const home = location.pathname === "/" || location.pathname === "";
  const named = who.includes("検証 太郎");
  return { ok: ${JSON.stringify(r1.ok)} && home && named, note: ${JSON.stringify(r1.note ?? "")} + " / 画面に 検証 太郎: " + named + " / path=" + location.pathname + (alerts().length ? " / " + alerts().join(" / ") : "") };
`);
await user.send("Network.clearBrowserCookies");
// 2回目：結び付け済み（sub だけで判定される）
const r2 = await ssoLogin(user, ssoUser, ssoPass);
await user.step("sso_second_login", null, `
  const named = norm(document.body.innerText).includes("検証 太郎");
  return { ok: ${JSON.stringify(r2.ok)} && location.pathname === "/" && named, note: ${JSON.stringify(r2.note ?? "")} + " / 検証 太郎: " + named };
`);
await user.send("Network.clearBrowserCookies");
// 未登録の人（E-01-09）
const r3 = await ssoLogin(user, stranger, ssoPass);
await user.step("sso_unregistered", null, `
  const text = norm(document.body.innerText);
  const told = text.includes("登録されていません");
  return { ok: location.pathname === "/login" && told, note: "path=" + location.pathname + " " + (told ? "未登録の案内が出た" : "案内が無い: " + text.slice(0, 160)) };
`);
user.close();

// ---------- 管理者：利用者の画面に「SSO 連携済み」 ----------
const admin2 = await session(9400);
console.error("admin login -> " + await admin2.login(args.email, args.password));
await admin2.step("admin_sees_link", "/admin/users", `
  // 一覧は組織で絞られている。SSO の利用者の組織に切り替え、メールで絞る。
  const org = $('select[aria-label="組織で絞り込む"]');
  await waitFor(() => org && [...org.options].some((o) => o.textContent.includes(${JSON.stringify(args.org ?? "検証組織-081523")})), 10000);
  selectValue(org, optionLike(org, ${JSON.stringify(args.org ?? "検証組織-081523")}));
  await wait(800);
  setValue($('input[aria-label="ユーザの絞り込み"]'), ${JSON.stringify(ssoUser.split("@")[0])});
  const row = await waitFor(() => $$("li.list-row").find((e) => e.textContent.includes("検証 太郎")), 10000);
  if (!row) return { ok: false, note: "一覧に居ない: " + $$("li.list-row").map((e) => norm(e.textContent)).join(",").slice(0, 120) };
  $$("li.list-row").find((e) => e.textContent.includes("検証 太郎")).click();
  const shown = await waitFor(() => has("SSO 連携済み"), 10000);
  return { ok: shown, note: shown ? "「SSO 連携済み」が出た" : "出ない: " + mainText().slice(0, 160) };
`);
admin2.close();
console.log(JSON.stringify({ stamp, results }, null, 1));
