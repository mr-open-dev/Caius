// Drives the web version in Chromium against tests/mock.mjs, which stands in for Composio and a model.
//   node tests/mock.mjs &
//   CAIUS_TEST=1 CAIUS_TEST_COMPOSIO=http://127.0.0.1:4010 npx next start -p 3100 &
//   node tests/e2e.mjs
// With Caius Link running for this address (--code testcode12345678), OmniRoute is tested as well.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { chromium } from "playwright";

const at = process.env.CAIUS_URL ?? "http://127.0.0.1:3100";
const mock = process.env.MOCK_URL ?? "http://127.0.0.1:4010";
const shots = process.env.SHOTS;
const KEY = "sk-mock-key-1234";

const browser = await chromium.launch({ args: ["--use-angle=swiftshader", "--enable-webgl", "--ignore-gpu-blocklist", "--enable-unsafe-swiftshader"] });
const context = await browser.newContext({ viewport: { width: 1280, height: 860 }, colorScheme: "dark" });
// Artifacts run in frames without storage, where this fails as it should.
await context.addInitScript(() => { try { localStorage.setItem("caius-motion", "less"); } catch {} });
const page = await context.newPage();
// A shared CI runner paints this app more slowly than a laptop does; two seconds short looks
// like a broken page rather than a loaded one.
page.setDefaultTimeout(20_000);
const trouble = [];
let now = "start";
page.on("pageerror", (e) => trouble.push(`${now}: ${e}`));
page.on("console", (m) => m.text().startsWith("Caius crashed") && trouble.push(`${now}: ${m.text()}`));
const shot = (n) => shots && page.screenshot({ path: `${shots}/${n}.png` });
const step = async (name, f) => { const t = Date.now(); now = name; try { await f(); console.log(`ok   ${name} (${Date.now() - t} ms)`); } catch (e) { console.log(`FAIL ${name}`); await shot("fail"); console.log(String(e).slice(0, 900)); throw e; } };
const nav = (name) => page.locator(`.side .nav[title="${name}"]`).click();
const send = async (text) => { await page.fill("#message", text); await page.keyboard.press("Enter"); };
const said = (text) => page.locator(".said", { hasText: text }).last().waitFor();

try {
  await step("the interface opens and the chat looks as before", async () => {
    await page.goto(at);
    await page.locator("html[data-open]").waitFor({ state: "attached" });
    await page.locator(".hero h1").waitFor();
    assert.equal(await page.locator(".starters button").count(), 3);
    assert.equal(await page.locator(".cow-line").count(), 0, "nothing of Cowork shows before it is chosen");
    await shot("home");
  });
  await step("a key that names no company is not sent anywhere until the user says where", async () => {
    await page.locator(".pick .model").click();
    await page.getByRole("button", { name: "Add a model" }).click();
    await page.fill('[aria-label="API key"]', KEY);
    await page.getByRole("button", { name: "Add key" }).click();
    await page.getByRole("dialog", { name: "Custom provider" }).waitFor();
    assert.equal((await (await fetch(`${mock}/log`)).json()).length, 0);
    await page.getByLabel("Provider name").fill("Mock");
    await page.getByLabel("Base URL").fill(`${mock}/v1`);
    await page.getByRole("button", { name: "Connect provider" }).click();
    await page.locator('.provider[aria-label="Mock"]').waitFor();
    assert.match(await page.locator(".provider small").first().innerText(), /Key ending in 1234 · Active/);
    assert.equal(await page.locator(".provider .toggle").count(), 4, "models that do not write are left out");
    await shot("account");
  });
  await step("the key never comes back to the page", async () => {
    const me = await page.evaluate(async () => (await fetch("/api/cloud/me", { headers: { "x-caius": "1" } })).text());
    assert.ok(me.includes("Mock") && !me.includes(KEY));
    assert.equal((await fetch(`${at}/api/cloud/me`)).status, 403, "other sites are refused");
    const other = await fetch(`${at}/api/cloud/me`, { headers: { "x-caius": "1" } });
    assert.deepEqual((await other.json()).providers, [], "another browser sees nothing");
    assert.match(other.headers.get("set-cookie"), /HttpOnly/);
  });
  await step("a real model answers", async () => {
    await nav("New chat");
    await send("hello there");
    await said("You said: hello there");
  });
  await step("an artifact opens beside the chat and keeps its own data", async () => {
    await send("make a clock app");
    await page.frameLocator("iframe[data-artifact]").getByText("saved: yes").waitFor();
    await shot("artifact");
  });
  await step("errors of a provider are shown", async () => {
    await send("please fail");
    await page.locator(".bad", { hasText: "ran out of credit" }).first().waitFor();
  });
  await step("Gmail: sign in to Composio, allow the app, connected", async () => {
    await nav("Plugins");
    const row = page.locator('.plug-row[data-app="gmail"]');
    const popup = context.waitForEvent("page");
    await row.getByRole("button", { name: "Connect Gmail" }).click();
    const window = await popup;
    await window.locator("#google").click();
    // The same small window goes on from the account to the app.
    await window.locator("#allow").click();
    await row.locator('[aria-label="Connected"]').waitFor({ timeout: 25_000 });
    assert.ok(window.isClosed(), "the small window closes by itself");
    await shot("plugins");
    const log = await (await fetch(`${mock}/log`)).json();
    assert.equal(log.filter((l) => l.path === "/oauth2/register").length, 1, "the client registers once");
    assert.ok(log.filter((l) => l.path === "/mcp").every((l) => l.auth?.startsWith("Bearer at_")), "every call uses the person's own token");
  });
  await step("reading an app needs no question, sending does", async () => {
    await nav("New chat");
    await send("read my mail");
    await said("Lunch on Friday");
    await send("send a mail");
    await page.locator(".card h2", { hasText: "gmail send email?" }).waitFor();
    await shot("approval");
    await page.getByRole("button", { name: "Reject" }).click();
    await said("The user refused this");
    await send("send a mail again");
    await page.getByRole("button", { name: "Allow once" }).click();
    await said("Result: {");
  });
  await step("a blocked action never runs", async () => {
    await nav("Plugins");
    await page.locator('.plug-row[data-app="gmail"] .plug-open').click();
    await page.getByRole("group", { name: "Send and change" }).getByRole("button", { name: "Block" }).click();
    await shot("app");
    await nav("New chat");
    await send("send a mail");
    await said("blocked this on the Plugins page");
  });
  await step("Cowork adds its own parts, works in steps and leaves files", async () => {
    await nav("New chat");
    await page.locator(".way button", { hasText: "Cowork" }).click();
    await page.locator(".cow-line").waitFor();
    assert.equal(await page.locator(".cow-ideas button").count(), 6);
    await shot("cowork");
    await send("tidy my notes");
    await page.getByRole("button", { name: "Allow for this session" }).click();
    await said("The plan is in plan.md");
    assert.equal(await page.locator(".cow-steps li.done").count(), 2);
    await page.locator(".cow-side .lib-row", { hasText: "plan.md" }).waitFor();
    await shot("cowork-done");
  });
  await step("a project keeps its goal, instructions and files", async () => {
    await nav("Projects");
    await page.locator(".heading .btn.ink").click();
    await page.getByLabel("What are you working on?").fill("eat");
    await page.getByLabel("What are you trying to achieve?").fill("more eating");
    await shot("new-project");
    await page.getByRole("button", { name: "Create project" }).click();
    await page.locator(".sprout").waitFor();
    await shot("project");
    await page.setInputFiles('input[type="file"]', { name: "menu.txt", mimeType: "text/plain", buffer: Buffer.from("soup ".repeat(400)) });
    await page.locator(".split", { hasText: "menu.txt" }).waitFor();
    await page.fill(".proj-box textarea", "what is in the menu?");
    await page.locator(".proj-box .send").click();
    await said("You said: what is in the menu?");
    const log = await (await fetch(`${mock}/log`)).json();
    assert.ok(log.length > 0);
    assert.ok(Number((await page.locator(".said").last().innerText()).match(/has (\d+) characters/)[1]) > 4000, "the file goes to the model");
  });
  await step("the library shows artifacts, and a shared one is cut off from Caius", async () => {
    await nav("Artifacts");
    await page.locator(".art", { hasText: "Clock" }).click();
    await page.getByRole("dialog", { name: "Clock" }).getByRole("button", { name: "Share" }).click();
    await page.getByRole("button", { name: "Stop sharing" }).waitFor();
    const id = await (await page.waitForFunction(async () => {
      const s = await (await fetch(`/api/caius/state/${localStorage.getItem("caius-workspace")}`)).json();
      return s.artifacts.find((a) => a.name === "Clock")?.shared;
    })).jsonValue();
    const shared = await fetch(`${at}/a/${id}`);
    assert.equal(shared.status, 200);
    assert.match(shared.headers.get("content-security-policy"), /^sandbox allow-scripts/);
    await page.getByRole("button", { name: "Stop sharing" }).click();
    await page.getByRole("button", { name: "Share", exact: true }).waitFor();
    assert.equal((await fetch(`${at}/a/${id}`)).status, 404);
    await page.getByRole("dialog", { name: "Clock" }).getByRole("button", { name: "Close" }).click();
    await shot("library");
  });
  await step("an app can be disconnected, and the account signed out", async () => {
    await nav("Plugins");
    await page.getByRole("button", { name: "Back" }).click().catch(() => {});
    await nav("Plugins");
    await page.getByRole("button", { name: "Manage connectors" }).click();
    await page.getByText("Signed in as person@example.com").waitFor();
    await shot("connections");
    await page.locator('.plug-row[data-app="gmail"]').getByRole("button", { name: "Disconnect" }).click();
    await page.getByText("No app is connected yet.").waitFor();
  });
  const link = await fetch("http://127.0.0.1:20129/status", { headers: { authorization: "Bearer testcode12345678" } }).then((r) => r.ok, () => false);
  if (link) await step("OmniRoute opens inside Caius and answers there", async () => {
    await page.evaluate(() => { localStorage.setItem("caius-link", "testcode12345678"); localStorage.setItem("caius-linked", "1"); });
    await page.reload();
    await page.locator(".hero h1").waitFor();
    await page.locator(".pick .model").click();
    await page.getByRole("button", { name: "Add a model" }).click();
    await page.locator(".acc-row", { hasText: "OmniRoute" }).getByRole("button", { name: "Open" }).click();
    const inside = page.frameLocator('iframe[title="OmniRoute dashboard"]');
    await inside.locator("nav, aside, main").first().waitFor({ timeout: 40_000 });
    await page.waitForTimeout(2500);
    await shot("omniroute");
    await page.getByRole("button", { name: "Use OmniRoute in Caius" }).click();
    await page.getByText("Connected. Close this window and write a message.").waitFor({ timeout: 30_000 });
    await page.locator(".omni-pop").getByRole("button", { name: "Close" }).click();
    await page.locator('.provider[aria-label="OmniRoute"]').waitFor();
  });
  if (link) await step("a model on this device is found and answers without a detour", async () => {
    const ollama = createServer((r, a) => {
      if (r.url === "/v1/models") return a.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ data: [{ id: "qwen-local:8b" }] }));
      r.resume().on("end", () => { a.writeHead(200, { "content-type": "text/event-stream" }); a.end(`data: ${JSON.stringify({ choices: [{ delta: { content: "Local hello" } }] })}\n\ndata: [DONE]\n\n`); });
    });
    await new Promise((ok, no) => ollama.once("error", no).listen(11434, "127.0.0.1", ok));
    try {
      await page.getByRole("button", { name: "Find" }).click();
      await page.locator(".found", { hasText: "Ollama" }).getByRole("button", { name: "Add" }).click();
      await page.locator('.provider[aria-label="Ollama"]').waitFor();
      await nav("New chat");
      await send("hi");
      await said("Local hello");
    } finally { ollama.close(); }
  });
  assert.deepEqual(trouble, [], "no script errors");
  console.log("All good.");
} finally {
  await browser.close();
}
