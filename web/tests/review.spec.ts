import { test, expect } from "@playwright/test";
import { readFileSync } from "node:fs";
test.beforeEach(async ({ page }) => {
  page.on("pageerror", (e) => {
    throw e;
  });
  await page.goto("./#review");
  await expect(page.locator("#summary h2")).toHaveText("5 hidden links");
});
test("trace shared commits and rerun with the partner", async ({ page }) => {
  await page.click("[data-act=code]");
  await expect(page.locator(".maplabel.hot")).toHaveCount(0);
  await page.click(".toggle [data-act=git]");
  await page.click("[data-evidence]");
  await expect(page.locator(".revision")).toHaveCount(13);
  await expect(page.locator(".revision").first()).toContainText("ea7cd5ce");
  await page.click("dialog [data-add]");
  await expect(page.locator(".chip")).toHaveCount(2);
  await expect(page.locator(".partners")).not.toContainText("plan_wire.rs");
  await page.reload();
  await expect(page.locator(".chip")).toHaveCount(2);
  await page.click("[data-remove='1']");
  await expect(page.locator("#summary h2")).toHaveText("5 hidden links");
  await page.click("#tabs [data-tab=tests]");
  await expect(page.locator("#list")).toContainText("subject_test.rs");
  await page.click("#tabs [data-tab=memory]");
  await expect(page.locator("#list")).toContainText("27 h later");
  const download = page.waitForEvent("download");
  await page.getByText("Export review").click();
  const md = readFileSync(await (await download).path(), "utf8");
  for (const s of ["plan_wire.rs", "subject_test.rs", "ea7cd5ce", "git-mined"])
    expect(md).toContain(s);
});
test("keyboard search, unknown paths and model order", async ({ page }) => {
  await page.getByText("Add file").click();
  await page.click("summary");
  await page.fill("#batch", "not-indexed");
  await page.click("[data-act=batch]");
  await expect(page.locator("#mismatch")).toContainText("not-indexed");
  await page.fill("#search", "plan_wire.rs");
  await page.press("#search", "Enter");
  await expect(page.locator(".chip")).toHaveCount(2);
  await page.click("#tabs [data-tab=ranked]");
  await page.locator(".rankrow").first().click();
  await expect(page.locator("dialog")).toContainText("Model rank");
});
test("guided demo, hit and miss replays", async ({ page }) => {
  await page.click("#guide");
  for (let i = 0; i < 3; i++) await page.click("[data-act=step]");
  await expect(page.locator(".matrix button")).toHaveCount(532);
  await page.click("[data-guess='0']");
  await expect(page.locator(".answer")).toContainText("You found it");
  await page.click("[data-filter=miss]");
  await page.getByText("Reveal answer").click();
  await expect(page.locator(".answer")).toContainText("Top-five miss");
  await expect(page.locator(".answer")).not.toContainText("differs");
  await page.click("[data-act=next]");
  await expect(page.locator(".answer")).toHaveCount(0);
});
test("local changes stay out of URL", async ({ page }) => {
  const seed = JSON.parse(readFileSync("public/relate-repo.seed.json", "utf8"));
  seed.meta.changed = ["relate/relate-model/src/plan_keys.rs"];
  await page.click("#repo");
  await page.setInputFiles("#upload", {
    name: "local.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(seed)),
  });
  await expect(page.locator(".chip")).toContainText("plan_keys.rs");
  expect(page.url()).not.toContain("plan_keys");
  await page.click("#replayLink");
  await expect(page.locator(".benchmark")).toContainText("frozen Relate model");
});
test("graph explorer, custom Cypher and recall", async ({ page }) => {
  await page.click("#exploreLink");
  await expect(page.locator("#boot")).toContainText("WASM ready");
  await page.fill("#cypher", "MATCH (f:File) RETURN count(f) AS files");
  await page.click("#run");
  await expect(page.locator("#results")).toContainText("184");
  await page.locator("#recall-form button").click();
  await expect(page.locator("#results")).toContainText(/WAL/i);
});
for (const width of [320, 390, 768, 1024, 1440]) {
  test("review at " + width + "px", async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    await page.locator(".partner-row").nth(1).click();
    await expect(page.locator(".detail h3")).toHaveText("plan_keys.rs");
    await page.click("[data-evidence]");
    await expect(page.locator(".revision")).toHaveCount(12);
    await page.keyboard.press("Escape");
    await page.click(".detail [data-add]");
    await expect(page.locator(".chip")).toHaveCount(2);
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth),
    ).toBeLessThanOrEqual(width);
    await page.click("#replayLink");
    await page.click("[data-act=reveal]");
    await expect(page.locator(".answer")).toBeVisible();
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth),
    ).toBeLessThanOrEqual(width);
  });
}
test("correct a live lesson, reload, clear and reopen the saved history", async ({
  page,
}) => {
  await page.click("#tabs [data-tab=memory]");
  await page.click("[data-act=learn]");
  await page.fill("#lessonText", "First reviewer note");
  await page.selectOption("#priority", "high");
  await page.click("#record");
  await expect(page.locator("#list")).toContainText("First reviewer note");
  await page.click(".note [data-act=learn]");
  await page.fill("#lessonText", "New reviewer note");
  await page.click("#record");
  await expect(page.locator("#list")).toContainText("New reviewer note");
  await expect(page.locator("#list")).not.toContainText("First reviewer note");
  await page.reload();
  await expect(page.locator("#list")).toContainText("New reviewer note");
  const download = page.waitForEvent("download");
  await page.click("[data-act=snapshot]");
  const path = await (await download).path();
  await page.click("[data-act=erase]");
  await page.click("[data-act=confirm-erase]");
  await expect(page.locator("#list")).not.toContainText("New reviewer note");
  await page.click("#repo");
  await page.setInputFiles("#upload", path);
  await page.click("#tabs [data-tab=memory]");
  await page.click(".note [data-act=learn]");
  await expect(page.locator("#timeline")).toContainText("Superseded");
  await expect(page.locator("#timeline")).toContainText("First reviewer note");
  await expect(page.locator("#timeline")).toContainText("New reviewer note");
});
for (const width of [320, 390, 1024, 1440]) {
  test("reconstruct pre-change reviews at " + width, async ({ page }) => {
    await page.setViewportSize({ width, height: 820 });
    await page.click("#validationLink");
    test.setTimeout(60000);
    await expect(page.locator(".headline")).toContainText("247 of 477");
    await page.click('[data-mode="gain"]');
    await expect(page.locator(".outcome")).toContainText("Top-five hit");
    await page.click('[data-mode="loss"]');
    await expect(page.locator(".outcome")).toContainText("Top-five miss");
    async function verify(count: number) {
      await page.click("#runAll");
      await expect(page.locator("#runStatus")).toContainText(
        "All " + count + " top-five results matched",
        { timeout: 45000 },
      );
    }
    if (width === 1440) await verify(477);
    await page.click('[data-cohort="dev"]');
    await expect(page.locator(".headline")).toContainText("293 of 505");
    if (width === 1024) await verify(505);
    await page.click('[data-project="2"]');
    await expect(page.locator('[data-mode="loss"]')).toBeDisabled();
    await page.click('[data-project="3"]');
    await expect(page.locator(".headline")).toContainText("125 of 230");
    await page.click('[data-mode="new"]');
    await expect(page.locator(".outcome")).toContainText("New file");
    await page.click('[data-mode="miss"]');
    await expect(page.locator(".outcome")).toContainText(/miss/);
    await page.click("[data-next]");
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth),
    ).toBeLessThanOrEqual(width);
    expect(
      await page.locator("main").evaluate((el) => el.scrollWidth),
    ).toBeLessThanOrEqual(width);
    await page.click('[data-mode="hit"]');
    const popup = page.waitForEvent("popup");
    await page.getByText("Open graph").click();
    const graph = await popup;
    await expect(graph.locator("#repo")).toContainText("sindresorhus/ky");
    await expect(graph.locator(".chip").first()).toBeVisible();
    await graph.close();
    await page.click("#reviewLink");
    await expect(page.locator("#summary h2")).toHaveText("5 hidden links");
  });
}
test("PR declaration and caller links with original diff restore", async ({
  page,
}) => {
  const seed = JSON.parse(readFileSync("public/relate-repo.seed.json", "utf8"));
  const [file, caller] = seed.snapshot.paths;
  seed.meta.changed = [file];
  seed.meta.range = {
    base: "11111111",
    head: "22222222",
    impacts: [
      {
        file,
        name: "declaration",
        line: 9,
        callers: [{ file: caller, name: "caller", line: 13, included: false }],
      },
    ],
  };
  await page.click("#repo");
  await page.setInputFiles("#upload", {
    name: "pr.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(seed)),
  });
  await page.click(".branch");
  await expect(page.locator("dialog")).toContainText("Outside original diff");
  await page.click("dialog [data-add]");
  await expect(page.locator(".chip")).toHaveCount(2);
  await page.click(".branch");
  await page.click("[data-act=original]");
  await expect(page.locator(".chip")).toHaveCount(1);
});
test("rebuild a real PR, reveal the later fix and inspect the callers", async ({
  page,
}) => {
  await page.click(".rewind");
  await expect(page.locator("#summary h2")).toHaveText("6 hidden links");
  await page.click('.partner-row[data-pick="1"]');
  await page.click("[data-show=answer]");
  await expect(page.locator("#summary")).toContainText("Correct");
  await expect(page.locator("#summary")).toContainText("#58");
  await expect(page.locator(".proof-links a")).toHaveCount(2);
  await page.click("[data-show=after]");
  await expect(page.locator("dialog")).toContainText("33809c47");
  await page.keyboard.press("Escape");
  const opened = page.waitForEvent("popup");
  await page.click(".sample");
  const review = await opened;
  await expect(review.locator("dialog")).toContainText("17 caller links");
  await review.keyboard.press("Escape");
  await expect(review.locator(".chip")).toHaveCount(30);
  await expect(review.locator(".partner-row")).toHaveCount(6);
  await review.close();
  await page.click("#reviewLink");
  await expect(page.locator("#summary h2")).toHaveText("5 hidden links");
});

test("inspect a revision and compare the two ranking methods", async ({
  page,
}) => {
  await page.click("[data-act=trace]");
  await expect(page.locator("#counter")).toHaveText("13 / 13");
  await expect(page.locator("#commitInfo")).toContainText("ea7cd5ce");
  await page.press("#traceRange", "Home");
  await expect(page.locator("#counter")).toHaveText("1 / 13");
  await page.click("#playTrace");
  await expect(page.locator("#counter")).toHaveText("2 / 13");
  await page.click("#traceFiles");
  await expect(page.locator("#playTrace")).toHaveAttribute(
    "aria-label",
    "Play commits",
  );
  await expect(page.locator("dialog")).toContainText("Selected pair");
  await page.click("dialog [data-act=close]");
  await page.click("#dismissTrace");
  await expect(page.locator("#trace")).toBeHidden();
  await page.click("#tabs [data-tab=ranked]");
  await expect(page.locator("[data-local-rank]")).toHaveCount(5);
  await page.click('[data-local-rank="0"]');
  await expect(page.locator("dialog")).toContainText("before fitting");
  await page.click("dialog [data-act=close]");
  await page.click("[data-act=oldRank]");
  await expect(page.locator("[data-local-rank]")).toHaveCount(0);
  await page.click("[data-act=localRank]");
  await expect(page.locator("[data-local-rank]")).toHaveCount(5);
});

for (const width of [320, 1440]) {
  test(
    "rerun real Ky with and without body.ts at " + width,
    async ({ page }) => {
      await page.setViewportSize({ width, height: 850 });
      await page.click(".liveProof");
      await expect(page.locator("#testState")).toContainText("Test failed");
      await expect(page.locator("#metrics")).toContainText("12.5%");
      await expect(page.locator(".leaders button").first()).toContainText(
        "body.ts",
      );
      await page.click('[data-history="0"]');
      await expect(page.locator("dialog .revision")).toHaveCount(11);
      await page.keyboard.press("Escape");
      await page.click("#repair");
      await expect(page.locator("#testState")).toContainText("2 tests passed");
      await page.click('[data-chunks="16"]');
      await expect(page.locator("#metrics")).toContainText("1 / 16 KB");
      await page.press("#streamEvent", "End");
      await expect(page.locator("#chunk")).toContainText("16,384");
      await page.click("#repair");
      await expect(page.locator("#checks")).toContainText("15 wrong events");
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth),
      ).toBeLessThanOrEqual(width);
      await page.click("#reviewLink");
      await expect(page.locator("#summary h2")).toHaveText("5 hidden links");
    },
  );
}
test("combine a JUnit failure with prior commits and compare reruns", async ({
  page,
}) => {
  await page.click("#tabs [data-tab=tests]");
  const load = async (body: string) =>
    page.setInputFiles("#testFile", {
      name: "tests.xml",
      mimeType: "application/xml",
      buffer: Buffer.from(body),
    });
  const suite = (rows: string) =>
    '<testsuite name="stream" file="./relate/relate/src/plan_node/subject_test.rs">' +
    rows +
    "</testsuite>";
  await load("<html/>");
  await expect(page.locator("#reportError")).toContainText("Expected JUnit");
  await load(
    suite(
      '<testcase name="one"><failure>ignored detail</failure></testcase><testcase name="two"><error/></testcase>',
    ),
  );
  await expect(page.locator(".junit strong").first()).toContainText("2 failed");
  await page.locator("[data-failure]").first().click({ timeout: 4500 });
  await expect(page.locator("dialog")).toContainText("Failure evidence");
  await page.keyboard.press("Escape");
  await load(
    suite('<testcase name="one"/><testcase name="two"><skipped/></testcase>'),
  );
  await expect(page.locator(".junit")).toContainText("1 now passing");
  await expect(page.locator(".junit")).toContainText("1 skipped or absent");
  await page.click("#clearJUnit");
  await expect(page.locator("#loadJUnit")).toContainText("Load JUnit XML");
});
