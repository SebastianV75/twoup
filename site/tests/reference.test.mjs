import assert from "node:assert/strict";
import { globSync } from "node:fs";
import { test } from "node:test";
import AxeBuilder from "@axe-core/playwright";
import { open } from "./browser.mjs";

test("the reference page is not published", () => {
  assert.deepEqual(globSync("dist/**/*.html").sort(), ["dist/404.html", "dist/index.html"]);
});

test("the reference page shows every component, in light and dark", async () => {
  const site = await open({ reducedMotion: "reduce" }, "dev");
  try {
    for (const colorScheme of ["light", "dark"]) {
      const context = await site.browser.newContext({ colorScheme, reducedMotion: "reduce" });
      const page = await context.newPage();
      const errors = [];
      page.on("pageerror", (e) => errors.push(e.message));
      await page.goto(new URL("components", site.url).href, { waitUntil: "networkidle" });
      const focus = page.locator("[data-is=focus-visible][data-slot=button]").first();
      assert.notEqual(await focus.evaluate((e) => getComputedStyle(e).boxShadow), "none", "states can be forced");
      const links = await page.locator("#twoup #install a[href*='/releases/']").evaluateAll((all) => all.map((a) => a.href));
      assert.deepEqual(
        links.map((href) => href.split("/releases/download/")[1]),
        ["v0.3.0/twoup-0.3.0-linux-x86_64.tar.gz", "v0.3.0/twoup-0.3.0-macos-universal.dmg"],
      );
      assert.equal(await page.locator("#twoup #install h2").innerText(), "Install");
      // The same form is there more than once, so its id is too.
      const { violations } = await new AxeBuilder({ page })
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
        .disableRules(["duplicate-id", "duplicate-id-aria"])
        .analyze();
      assert.deepEqual(violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.html.slice(0, 160)).join(" | ")}`), []);
      assert.deepEqual(errors, []);
      await context.close();
    }
  } finally {
    await site.close();
  }
});
