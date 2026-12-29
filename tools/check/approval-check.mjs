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

const org = `検証組織-${stamp}`;
const dept = "営業部";
const emailA = `a-${stamp}@cobalt.test`;
const emailB = `b-${stamp}@cobalt.test`;
const form = `検証申請-${stamp}`;
const passA = `Check-A-${stamp}-Passw0rd`;
const passB = `Check-B-${stamp}-Passw0rd`;

// ---------- 管理者 ----------
const admin = await session(9380);
console.error("admin login -> " + await admin.login(args.email, args.password));

await admin.step("org_create", "/admin", `
  await clickText("＋ 組織");
  await waitFor(() => $("#new-org-name"));
  setValue("#new-org-name", ${JSON.stringify(org)});
  await clickText("保存");
  const shown = await waitFor(() => $$(".list-row").some((r) => r.textContent.includes(${JSON.stringify(org)})), 10000);
  return { ok: shown && alerts().length === 0, note: shown ? "組織を作成" : "木に出ない " + alerts().join(" / ") };
`);
await admin.step("dept_create", null, `
  // 作成直後は木が引き直されて行が差し替わるので、開くまで押し直す。
  const opened = await clickUntil(() => $$(".list-row").find((r) => r.textContent.includes(${JSON.stringify(org)})), () => byText("＋ 部署"));
  if (!opened) return { ok: false, note: "組織の詳細が開かない" };
  await clickText("＋ 部署");
  await waitFor(() => $("#new-dept-name"));
  setValue("#new-dept-name", ${JSON.stringify(dept)});
  await clickText("保存");
  const shown = await waitFor(() => $$(".list-row").some((r) => r.textContent.includes(${JSON.stringify(dept)})) || has(${JSON.stringify(dept)}), 10000);
  return { ok: shown && alerts().length === 0, note: shown ? "部署を作成" : "部署が見えない " + alerts().join(" / ") };
`);
const register = (family, given, email, deptPart) => `
  await clickText("＋ ユーザ登録");
  await waitFor(() => $("#new-user-family"));
  setValue("#new-user-family", ${JSON.stringify(family)});
  setValue("#new-user-given", ${JSON.stringify(given)});
  setValue("#new-user-email", ${JSON.stringify(email)});
  await waitFor(() => $("#new-user-org") && [...$("#new-user-org").options].some((o) => o.textContent.includes(${JSON.stringify(org)})), 8000);
  selectValue("#new-user-org", optionLike("#new-user-org", ${JSON.stringify(org)}));
  await wait(1500);
  ${deptPart ? `await waitFor(() => $("#new-user-dept") && [...$("#new-user-dept").options].some((o) => o.textContent.includes(${JSON.stringify(deptPart)})), 8000); selectValue("#new-user-dept", optionLike("#new-user-dept", ${JSON.stringify(deptPart)}));` : ""}
  await clickText("保存");
  const issued = await waitFor(() => has("仮パスワードを発行しました"), 10000);
  if (!issued) return { ok: false, note: "仮パスワードが出ない " + alerts().join(" / ") };
  const password = $$(".mono").map((m) => m.textContent.trim()).find((t) => t.length >= 8 && !t.includes("-") || /^[A-Za-z0-9!-~]{8,}$/.test(t)) ?? $$(".mono").at(-1)?.textContent.trim();
  await clickText("閉じる");
  await wait(500);
  return { ok: !!password, note: "登録、仮パスワードを受領", password };
`;
const a = await admin.step("register_A", "/admin/users", register("検証", "太郎", emailA, dept));
const b = await admin.step("register_B", null, register("検証", "部長", emailB, null));
await admin.step("grant_B", null, `
  setValue($('input[aria-label="ユーザの絞り込み"]'), ${JSON.stringify(emailB)});
  await wait(800);
  const opened = await clickUntil(() => $$(".list-row").find((r) => r.textContent.includes("検証 部長") || r.textContent.includes(${JSON.stringify(emailB)})), () => $$("button").filter((b) => norm(b.textContent) === "＋ 追加").length >= 2);
  if (!opened) return { ok: false, note: "B の詳細が開かない" };
  // 「管理権限」の見出しに続く「＋ 追加」を押す（所属の「＋ 追加」と区別する）。
  // 「＋ 追加」は所属と管理権限の2つある。管理権限の節は後ろにある。
  const adds = $$("button").filter((b) => norm(b.textContent) === "＋ 追加");
  const button = adds.at(-1);
  if (!button || adds.length < 2) return { ok: false, note: "管理権限の追加釦が無い（＋ 追加 は " + adds.length + " 個）" };
  button.click();
  const picker = await waitFor(() => $('input[aria-label="検索"]'), 5000);
  if (!picker) return { ok: false, note: "ピッカーが開かない" };
  setValue($('input[aria-label="検索"]'), ${JSON.stringify(dept)});
  const found = await waitFor(() => $$(".modal .list-row, [role=dialog] .list-row, .picker .list-row").some((r) => r.textContent.includes(${JSON.stringify(dept)})), 8000);
  if (!found) return { ok: false, note: "候補に営業部が出ない" };
  $$(".modal .list-row, [role=dialog] .list-row, .picker .list-row").find((r) => r.textContent.includes(${JSON.stringify(dept)})).click();
  await wait(500);
  const confirm = byText("追加");
  if (confirm) confirm.click();
  const granted = await waitFor(() => has("管理権限を付与しました"), 8000);
  return { ok: granted, note: granted ? "B に営業部の管理権限を付与" : "付与の確認が出ない " + alerts().join(" / ") };
`);
await admin.step("form_create", "/requests", `
  selectValue($('select[aria-label="表示する内容"]'), "forms");
  await waitFor(() => byText("＋様式"));
  await clickText("＋様式");
  await waitFor(() => $("#f-name"));
  await waitFor(() => $("#f-org") && [...$("#f-org").options].some((o) => o.textContent.includes(${JSON.stringify(org)})), 8000);
  selectValue("#f-org", optionLike("#f-org", ${JSON.stringify(org)}));
  setValue("#f-name", ${JSON.stringify(form)});
  setValue("#f-steps", "1");
  setValue($$('input[placeholder^="キー"]').at(-1), "reason");
  setValue($$('input[placeholder="表示名"]').at(-1), "理由");
  await clickText("保存");
  const saved = await waitFor(() => has(${JSON.stringify(form)}) && !$("#f-name"), 10000);
  return { ok: saved && alerts().length === 0, note: saved ? "様式を保存" : "保存が見えない " + alerts().join(" / ") };
`);
admin.close();

// ---------- 申請者 A ----------
const userA = await session(9381);
const whereA = await userA.login(emailA, a?.password ?? "", passA);
console.error("A login -> " + whereA);
await userA.step("A_submit", "/requests", `
  selectValue($('select[aria-label="表示する内容"]'), "new");
  await waitFor(() => $("#r-form") && [...$("#r-form").options].some((o) => o.textContent.includes(${JSON.stringify(form)})), 8000);
  selectValue("#r-form", optionLike("#r-form", ${JSON.stringify(form)}));
  await wait(1000);
  const text = $$("input[type=text], textarea, input:not([type])").filter((i) => i.id !== "r-form").at(-1);
  if (text) setValue(text, "検証のための申請");
  await clickText("提出");
  const done = await waitFor(() => has("提出しました") || alerts().length > 0 || has("承認者が決まりません"), 10000);
  return { ok: done && !has("承認者が決まりません") && alerts().length === 0, note: has("提出しました") ? "提出できた" : "結果: " + alerts().join(" / ") + " " + (has("承認者が決まりません") ? "承認者が決まりません" : "") };
`);
await userA.step("A_submit_second", null, `
  selectValue($('select[aria-label="表示する内容"]'), "new");
  await waitFor(() => $("#r-form"));
  selectValue("#r-form", optionLike("#r-form", ${JSON.stringify(form)}));
  await wait(1000);
  const text = $$("input[type=text], textarea, input:not([type])").filter((i) => i.id !== "r-form").at(-1);
  if (text) setValue(text, "差し戻しの検証");
  await clickText("提出");
  const done = await waitFor(() => has("提出しました"), 10000);
  return { ok: done, note: done ? "2件目を提出" : "提出が見えない " + alerts().join(" / ") };
`);
userA.close();

// ---------- 承認者 B ----------
const userB = await session(9382);
console.error("B login -> " + await userB.login(emailB, b?.password ?? "", passB));
await userB.step("B_awaiting", "/requests", `
  const rows = await waitFor(() => $$("li").filter((li) => li.textContent.includes(${JSON.stringify(form)})).length >= 2, 10000);
  return { ok: rows, note: "承認待ちに " + $$("li").filter((li) => li.textContent.includes(${JSON.stringify(form)})).length + " 件" };
`);
await userB.step("B_reject_without_reason", null, `
  $$("li button").find((b) => b.textContent.includes(${JSON.stringify(form)})).click();
  await waitFor(() => byText("却下"), 8000);
  await clickText("却下");
  const refused = await waitFor(() => has("理由を入力してください"), 4000);
  return { ok: refused, note: refused ? "理由なしの却下を止めた" : "止まらなかった: " + alerts().join(" / ") };
`);
await userB.step("B_return", null, `
  setValue("#r-comment", "記載を直してください");
  await clickText("差し戻し");
  const returned = await waitFor(() => has("差し戻し") && (has("差し戻しました") || !byText("差し戻し")), 8000);
  await wait(1000);
  return { ok: returned, note: returned ? "差し戻した" : "差し戻しの反映が見えない " + alerts().join(" / ") };
`);
await userB.step("B_approve", "/requests", `
  await waitFor(() => $$("li button").some((b) => b.textContent.includes(${JSON.stringify(form)})), 8000);
  $$("li button").find((b) => b.textContent.includes(${JSON.stringify(form)})).click();
  await waitFor(() => byText("承認"), 8000);
  setValue("#r-comment", "確認しました");
  await clickText("承認");
  const approved = await waitFor(() => has("承認済") || has("承認しました"), 8000);
  return { ok: approved, note: approved ? "承認した" : "承認の反映が見えない " + alerts().join(" / ") };
`);
userB.close();

// ---------- A が差し戻しを直して出し直す ----------
const userA2 = await session(9383);
console.error("A login -> " + await userA2.login(emailA, passA));
await userA2.step("A_sees_returned", "/requests", `
  selectValue($('select[aria-label="表示する内容"]'), "mine");
  await waitFor(() => $$("li").some((li) => li.textContent.includes(${JSON.stringify(form)})), 8000);
  const lines = $$("li").filter((li) => li.textContent.includes(${JSON.stringify(form)})).map((li) => norm(li.textContent));
  return { ok: lines.some((l) => l.includes("承認済")) && lines.some((l) => l.includes("差し戻し")), note: "自分の申請: " + JSON.stringify(lines) };
`);
await userA2.step("A_resubmit", null, `
  const row = $$("li button").find((b) => b.closest("li").textContent.includes("差し戻し"));
  if (!row) return { ok: false, note: "差し戻しの行が無い" };
  row.click();
  await clickText("直して出し直す");
  await waitFor(() => $$("input.input").some((i) => i.value === "検証のための申請" || i.value === "差し戻しの検証"), 8000);
  const field = $$("input.input").find((i) => i.value === "検証のための申請" || i.value === "差し戻しの検証");
  if (!field) return { ok: false, note: "元の値が入った欄が無い" };
  setValue(field, "直した記載");
  await clickText("出し直す");
  const done = await waitFor(() => has("出し直しました") || (has("直した記載") && has("未決")), 8000);
  return { ok: done && alerts().length === 0, note: done ? "直して出し直した（元の値が入っていた）" : "出し直しの反映が見えない " + alerts().join(" / ") };
`);
userA2.close();

// ---------- B が出し直された申請を承認する ----------
const userB2 = await session(9384);
console.error("B login -> " + await userB2.login(emailB, passB));
await userB2.step("B_approve_resubmitted", "/requests", `
  const shown = await waitFor(() => $$("li button").some((b) => b.textContent.includes(${JSON.stringify(form)})), 8000);
  if (!shown) return { ok: false, note: "承認待ちに戻ってこない" };
  $$("li button").find((b) => b.textContent.includes(${JSON.stringify(form)})).click();
  await waitFor(() => has("直した記載") && byText("承認"), 8000);
  setValue("#r-comment", "直りました");
  await clickText("承認");
  const approved = await waitFor(() => has("承認済"), 8000);
  return { ok: approved && has("直した記載"), note: approved ? "直した内容で承認した" : "承認の反映が見えない " + alerts().join(" / ") };
`);
userB2.close();

// ---------- A が結果を見る ----------
const userA3 = await session(9385);
console.error("A login -> " + await userA3.login(emailA, passA));
await userA3.step("A_sees_result", "/requests", `
  selectValue($('select[aria-label="表示する内容"]'), "mine");
  await waitFor(() => $$("li").some((li) => li.textContent.includes(${JSON.stringify(form)})), 8000);
  const lines = $$("li").filter((li) => li.textContent.includes(${JSON.stringify(form)})).map((li) => norm(li.textContent));
  const approved = lines.filter((l) => l.includes("承認済")).length;
  return { ok: approved === 2, note: "自分の申請: " + JSON.stringify(lines) };
`);
userA3.close();

console.log(JSON.stringify({ stamp, results }, null, 1));
