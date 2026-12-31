// Runs the browser tests against one development server, with its pages compiled first.
// The test files that need it read TWOUP_DEV_URL from browser.mjs, so each one no longer starts
// its own server and compiles the same pages at once.
import { spawn } from "node:child_process";
import { readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { compile, serve } from "./browser.mjs";

const routes = ["", "components", "components/line", "components/sections"];
const tests = readdirSync(new URL(".", import.meta.url))
  .filter((name) => name.endsWith(".test.mjs"))
  .sort()
  .map((name) => `tests/${name}`);

const server = await serve("dev");
try {
  await compile(server.url, routes);
  const child = spawn(process.execPath, ["--test", ...tests], {
    cwd: fileURLToPath(new URL("..", import.meta.url)),
    env: { ...process.env, TWOUP_DEV_URL: server.url },
    stdio: "inherit",
  });
  process.exitCode = await new Promise((done) => child.on("exit", (code, signal) => done(code ?? (signal ? 1 : 0))));
} finally {
  server.stop();
}
