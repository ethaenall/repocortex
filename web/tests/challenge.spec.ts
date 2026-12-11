import { test, expect } from "@playwright/test";
import { readFileSync } from "node:fs";

for (const width of [1440, 390, 320]) {
  test("replay, isolate and remove a check at " + width, async ({ page }) => {
    page.on("pageerror", (e) => {
      throw e;
    });
    await page.setViewportSize({ width, height: 820 });
    await page.goto("./#lab");
    await expect(page.locator("#scoreLab")).toHaveText("3 / 4 caught");
    await expect(page.locator(".pixels i")).toHaveCount(648);
    await expect(page.locator(".missed")).toContainText("templating.py");
    await page.click("#labInspect");
    await expect(page.locator("dialog")).toContainText(
      'assert "Cookie" not in response.vary',
    );
    await page.keyboard.press("Escape");
    await page.click("#labNext");
    await expect(page.locator("#scoreLab")).toHaveText("4 / 4 caught");
    await expect(page.locator(".pixels i")).toHaveCount(652);
    await page.click("#labNext");
    await expect(page.locator(".pixels i")).toHaveCount(8);
    for (const [id, file] of [
      [0, "sessions.py"],
      [1, "templating.py"],
    ]) {
      await page.click('[data-check="' + id + '"]');
      await expect(page.locator(".missed")).toContainText(String(file));
      await expect(page.locator("#scoreLab")).toHaveText("3 / 4 caught");
      await page.click('[data-check="' + id + '"]');
      await expect(page.locator("#scoreLab")).toHaveText("4 / 4 caught");
    }
    expect(
      await page.evaluate(() =>
        [document.body, document.querySelector("main")!].every(
          (el) => el.scrollWidth <= el.clientWidth + 1,
        ),
      ),
    ).toBeTruthy();
    await page.click("#labMethod");
    await expect(page.locator("dialog")).toContainText("DETECTS");
    await page.keyboard.press("Escape");
    await page.click("#reviewLink");
    await expect(page.locator("#summary h2")).toHaveText("5 hidden links");
    await page.click("#labLink");
    await page.click("#toFlask");
    await expect(page.locator("#scoreLab")).toHaveText("3 / 4 caught");
  });
}
test("open a CLI report and recompute its smallest set", async ({ page }) => {
  await page.goto("./#lab");
  await page.click("#customLab");
  const data = JSON.parse(
    readFileSync("public/challenge/flask-probe.json", "utf8"),
  );
  const upload = () =>
    page.setInputFiles("#labFile", {
      name: "lab.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(data)),
    });
  const original = data.minimum;
  data.minimum = [68];
  await upload();
  await expect(page.locator("#labError")).toContainText("disagree");
  data.minimum = original;
  await upload();
  await expect(page.locator("#scoreLab")).toHaveText("4 / 4 caught");
  await page.click("#labSubset");
  await expect(page.locator(".pixels i")).toHaveCount(8);
  await page.click("[data-check='130']");
  await expect(page.locator(".missed")).toContainText("templating.py");
  await page.click("#labSubset");
  await expect(page.locator(".pixels i")).toHaveCount(652);
  await page.click("#backFlask");
  await expect(page.locator("#scoreLab")).toHaveText("3 / 4 caught");
});
