// The owner's back office in a real browser, against the real cloud API: sign in, every page,
// reload and back, in a desktop and a phone window. Any error in the console, a refused file or
// a content-policy violation fails it.
//
//   nsh package --target web                       (in apps/pos)
//   cargo build -p cloud-api
//   TEST_DATABASE_URL=postgres://... node scripts/web-smoke.mjs [folder for screenshots]
//
// Needs Playwright with Chromium.
import { spawn, spawnSync } from "node:child_process";
import { randomBytes, randomUUID } from "node:crypto";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import path from "node:path";

const { chromium } = createRequire(import.meta.url)("playwright");
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const shots = process.argv[2];
const database = process.env.TEST_DATABASE_URL;
if (!database) throw new Error("set TEST_DATABASE_URL");
const port = process.env.WEB_SMOKE_PORT ?? "18090";
const base = `http://127.0.0.1:${port}`;
const server = path.join(root, "target/debug/cloud-api");
const env = {
  ...process.env,
  DATABASE_URL: database,
  POS_BIND_ADDR: `127.0.0.1:${port}`,
  POS_JWT_SIGNING_KEY: randomBytes(32).toString("base64"), // for this run only
  POS_ARGON2_MEMORY_KIB: "1024",
  POS_ARGON2_PASSES: "1",
  POS_WEB_DIR: process.env.POS_WEB_DIR ?? path.join(root, "apps/pos/.nsh/out/Sale OS"),
};

const call = async (route, body, token) => {
  const answer = await fetch(base + route, {
    method: "POST",
    headers: { "content-type": "application/json", ...(token && { authorization: `Bearer ${token}` }) },
    body: JSON.stringify(body),
  });
  if (!answer.ok) throw new Error(`${route}: ${answer.status} ${await answer.text()}`);
  return answer.status === 204 ? null : answer.json();
};

const owner = { email: `smoke-${randomUUID()}@example.com`, password: "correct horse battery" };

async function shop() {
  await call("/v1/auth/signup", owner);
  const { userAccessToken: token } = await call("/v1/auth/login", owner);
  const businessId = randomUUID();
  await call(
    "/v1/businesses",
    { businessId, name: "Smoke Café", countryCode: "LK", timezone: "Asia/Colombo", currencyCode: "LKR", currencyExponent: 2, pricesIncludeTax: true },
    token,
  );
  await call(
    "/v1/devices/register",
    { businessId, registerId: randomUUID(), registerName: "Front", registerCode: "R01", locationId: randomUUID(), locationName: "Main", installationId: randomUUID(), appVersion: "0.1.0", osInfo: "linux" },
    token,
  );
}

const problems = [];

async function walk(browser, name, viewport) {
  const context = await browser.newContext({ viewport, locale: "en" });
  const page = await context.newPage();
  page.on("console", (m) => ["error", "warning"].includes(m.type()) && problems.push(`${name}: ${m.text()}`));
  page.on("pageerror", (e) => problems.push(`${name}: ${e}`));
  page.on("response", (r) => r.status() >= 400 && problems.push(`${name}: ${r.status()} ${r.url()}`));
  const shot = (what) => shots && page.screenshot({ path: path.join(shots, `${name}-${what}.png`) });
  const titled = (word) => page.waitForFunction((w) => document.title.includes(w), word, { timeout: 15_000 });

  // A deep link asks for sign-in and then opens what was asked for.
  await page.goto(`${base}/products`);
  await page.locator("input").nth(0).fill(owner.email);
  await page.locator("input").nth(1).fill(owner.password);
  await page.keyboard.press("Enter");
  await titled("Products");
  await shot("products");
  for (const [button, route] of [["Registers", "/registers"], ["Account", "/account"], ["Sales", "/"]]) {
    await page.getByRole("button", { name: button, exact: true }).or(page.getByRole("tab", { name: button, exact: true })).first().click();
    await titled(button);
    if (new URL(page.url()).pathname !== route) problems.push(`${name}: ${button} is at ${page.url()}`);
    await page.waitForTimeout(500);
    await shot(button.toLowerCase());
  }
  await page.goBack();
  await titled("Account");
  await context.close();
}

if (spawnSync(server, ["migrate"], { env, stdio: "inherit" }).status !== 0) throw new Error("migrate failed");
const api = spawn(server, ["serve"], { env, stdio: ["ignore", "ignore", "inherit"] });
let browser;
try {
  for (let i = 0; ; i++) {
    if (await fetch(`${base}/v1/health`).then((r) => r.ok, () => false)) break;
    if (i > 50) throw new Error("cloud-api did not start");
    await new Promise((r) => setTimeout(r, 200));
  }
  await shop();
  browser = await chromium.launch();
  await walk(browser, "desktop", { width: 1280, height: 860 });
  await walk(browser, "phone", { width: 390, height: 844 });
} finally {
  await browser?.close();
  api.kill();
}
if (problems.length) {
  console.error(problems.join("\n"));
  process.exit(1);
}
console.log("the back office opens, signs in and moves between its pages; the console is clean");
