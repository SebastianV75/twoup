import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

// Serves the built site and opens it. CHROME takes the path of the browser if it isn't in the
// usual place.
const chrome = [
  process.env.CHROME,
  "/usr/bin/chromium",
  "/usr/bin/google-chrome",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
].find((p) => p && existsSync(p));

// With --ignore-lock the server is this process and no other. Astro would send it to the background when
// an agent runs the tests, and nothing would stop it.
export async function serve(command = "preview") {
  const server = spawn(process.execPath, ["node_modules/astro/bin/astro.mjs", command, "--port", "0", "--ignore-lock"], {
    cwd: fileURLToPath(new URL("..", import.meta.url)),
    env: { ...process.env, NO_COLOR: "1", FORCE_COLOR: "0" },
  });
  const url = await new Promise((ok, fail) => {
    let said = "";
    const hear = (d) => {
      said += d;
      const at = said.match(/http:\/\/localhost:\d+[\w/.-]*/);
      if (at) ok(at[0]);
    };
    server.stdout.on("data", hear);
    server.stderr.on("data", hear);
    server.on("exit", () => fail(new Error(`astro ${command} stopped:\n${said}`)));
  });
  return { url, stop: () => server.kill() };
}

/** Visits each route once, so the development server compiles it before a test waits for it. */
export async function compile(url, routes) {
  if (!chrome) throw new Error("No Chrome or Chromium found. Set CHROME to its path.");
  const browser = await chromium.launch({ executablePath: chrome });
  try {
    const page = await browser.newPage();
    for (const route of routes) await page.goto(new URL(route, url).href, { waitUntil: "networkidle" });
  } finally {
    await browser.close();
  }
}

export async function open(options, command) {
  if (!chrome) throw new Error("No Chrome or Chromium found. Set CHROME to its path.");
  // The whole run shares one development server, started and compiled by tests/run.mjs.
  // Without it (one file run by hand), this opens its own.
  const shared = command === "dev" ? process.env.TWOUP_DEV_URL : undefined;
  const server = shared ? { url: shared, stop: () => {} } : await serve(command);
  let browser;
  const close = async () => {
    try {
      await browser?.close();
    } finally {
      server.stop();
    }
  };
  try {
    browser = await chromium.launch({ executablePath: chrome });
    const page = await browser.newPage(options);
    await page.goto(server.url, { waitUntil: "networkidle" });
    return { page, browser, url: server.url, close };
  } catch (e) {
    await close().catch(() => {});
    throw e;
  }
}

/** The size of letter that a person sets in the browser. It is not zoom: the window stays as wide. */
export async function setLetters(page, size) {
  const session = await page.context().newCDPSession(page);
  await session.send("Page.enable");
  await session.send("Page.setFontSizes", { fontSizes: { standard: size, fixed: Math.round((size * 13) / 16) } });
}
