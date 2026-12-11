import { test, expect } from "@playwright/test";
import { readFileSync } from "node:fs";

for (const width of [320, 390, 1440]) {
  test(
    "live generation and a separate later fix at " + width,
    async ({ page }) => {
      const fixRequests: string[] = [];
      page.on("pageerror", (e) => {
        throw e;
      });
      page.on("request", (req) => {
        if (req.url().includes("/fix-")) fixRequests.push(req.url());
      });
      await page.setViewportSize({ width, height: 900 });
      await page.goto("./#witness");
      await expect(page.locator("#showSuite")).toContainText("95 passed");
      await expect(page.locator("#typed")).toHaveValue("6F");
      await expect(page.locator("#versions .delta")).toContainText('"6f"');
      expect(fixRequests).toEqual([]);
      await page.click("#labMethod");
      await expect(page.locator("dialog")).toContainText("SUPPLIES");
      await page.keyboard.press("Escape");
      const download = page.waitForEvent("download");
      await page.click("#saveTest");
      expect(readFileSync(await (await download).path(), "utf8")).toContain(
        'strictEqual(transform("6F"), "6F")',
      );
      await page.click("#followFix");
      await expect(page.locator("#laterResult")).toContainText("Restored");
      expect(fixRequests).toHaveLength(1);
      await page.click('[data-probe="1"]');
      await expect(page.locator("#laterResult")).toContainText(
        "Still different",
      );
      await page.fill("#typed", "account2Id");
      await expect(page.locator("#versions")).toContainText("account2id");
      await page.fill("#typed", "<input>");
      await expect(page.locator("#finding input")).toHaveCount(0);
      await page.click("#pickMore");
      await expect(page.locator("[data-example]")).toHaveCount(194);
      await page.click("[data-example='1']");
      await page.click("#historyCheck");
      await expect(page.locator(".releaseTable>div")).toHaveCount(18);
      await page.keyboard.press("Escape");
      expect(
        await page.evaluate(() =>
          [document.body, document.querySelector("main")!].every(
            (el) => el.scrollWidth <= el.clientWidth + 1,
          ),
        ),
      ).toBeTruthy();
      await page.click("#toFlask");
      await expect(page.locator("#scoreLab")).toContainText("3 / 4");
      await page.click("#toWitness");
      await expect(page.locator("#typed")).toHaveValue("6F");
    },
  );
}
