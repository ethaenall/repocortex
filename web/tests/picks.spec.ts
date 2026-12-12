import { test, expect } from "@playwright/test";

for (const width of [320, 390, 1366]) {
  test(`model comparisons, evidence and filters at ${width}px`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 820 });
    await page.goto("/#validation");
    await page.locator(".compare-picks").click();
    const panel = page.locator("#pick-trial");
    const bars = page.locator(".paired");
    const metric = async (paths: number, rc: number, count: number) => {
      await expect(page.locator("[data-position]")).toHaveCount(count);
      await expect(bars.locator(".arm").first()).toContainText(
        paths + " / " + count,
      );
      await expect(bars.locator(".arm").last()).toContainText(
        rc + " / " + count,
      );
      await expect(panel).toContainText("Shortlist checked");
      expect(
        await page
          .locator("main")
          .evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
      ).toBe(true);
    };
    await metric(26, 43, 120);
    await expect(bars).toContainText("91.9% fewer input tokens");
    await expect(page.locator('[data-kind="0"]')).toContainText("Gained 21");
    await page.locator('[data-kind="1"]').click();
    await expect(panel).toContainText("Lost · 1 / 4");
    await page.getByRole("button", { name: "Next pair" }).click();
    await expect(panel).toContainText("Lost · 2 / 4");
    const path = await panel.locator("h2").innerText();
    await page.reload();
    await expect(panel.locator("h2")).toHaveText(path);
    await page.locator(".pick-answer summary").first().click();
    await expect(panel.locator("pre").first()).toContainText(
      "Candidates (alphabetical)",
    );
    await page.getByText("Git top five", { exact: true }).click();
    await metric(43, 43, 120);
    await panel.locator("summary").first().click();
    await expect(panel.locator("pre").first()).toContainText(
      "ranked by prior Git changes,",
    );
    await page.getByText("30 failing cases", { exact: true }).click();
    await metric(11, 16, 30);
    await page.getByText("Full list", { exact: true }).click();
    await metric(9, 16, 30);
    await panel.locator("summary").last().click();
    await expect(panel.locator("pre").last()).toContainText("Failing tests:");
    await page.getByText("477 files", { exact: true }).click();
    await metric(119, 147, 477);
    const cells = page.locator("[data-position]");
    await cells.first().focus();
    await page.keyboard.press("ArrowRight");
    await expect(cells.nth(1)).toHaveClass(/selected/);
    await expect(panel).toContainText("2 / 477");
    await page.getByText("Inspect ranks", { exact: true }).click();
    await expect(page.locator(".headline")).toContainText("247 of 477");
  });
}
