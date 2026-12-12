import { expect, test } from "@playwright/test";
import { readFileSync } from "node:fs";

for (const [width, height] of [
  [320, 650],
  [390, 844],
  [820, 1180],
  [1440, 900],
]) {
  test(`replay recorded edits, then open validation at ${width}px`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    page.on("pageerror", (e) => {
      throw e;
    });
    await page.goto("./");
    await expect(page.locator("canvas")).toBeVisible();
    await page.evaluate(() => document.fonts.ready);
    const checkFit = async () => {
      expect(
        await page.evaluate(() =>
          [...document.querySelectorAll("button,a,select,h1")]
            .filter((el) => {
              const rect = el.getBoundingClientRect();
              return rect.left < -1 || rect.right > innerWidth + 1;
            })
            .map((el) => el.outerHTML),
        ),
      ).toEqual([]);
    };
    await checkFit();
    await expect(page.locator("#next")).toBeInViewport();
    await page.getByRole("button", { name: "Replay a real PR" }).click();
    await expect(page.locator(".tree")).toContainText("10 joint commits");
    await page.getByText("Code only").click();
    await expect(page.locator(".tree").getByText("No direct link")).toHaveCount(
      2,
    );
    await page.getByText("With Git").click();
    await expect(page.locator(".tree")).toContainText("9 joint commits");
    await checkFit();
    await page.click("#advance");
    await expect(page.locator(".outcome")).toContainText("E0308");
    await page.getByText("Restore key table").click();
    await expect(page.locator(".outcome")).toContainText("Decoder failed");
    await page.getByText("Restore decoder").click();
    await expect(page.locator(".outcome")).toContainText("Both checks passed");
    await checkFit();
    await page.click("#advance");
    await expect(page.locator("blockquote")).toContainText("plan_wire.rs");
    await checkFit();
    await page.click("#advance");
    await expect(page.locator("#bars")).toContainText("477 trials");
    await checkFit();
    await page.click(".primary");
    await expect(page.locator(".headline")).toContainText("247 of 477");
    await page.goBack();
    await expect(page.locator("#project")).toBeVisible();
  });
}

test("chapter links, arrow keys, and the live agent handoff", async ({
  page,
}) => {
  await page.goto("./");
  await page.click(".tag0");
  await page.keyboard.press("ArrowRight");
  await expect(page).toHaveURL(/#slide-3$/);
  await page.reload();
  await expect(page.locator(".outcome")).toContainText("Build failed");
  await page.keyboard.press("ArrowLeft");
  await expect(page.locator("nav [aria-current]")).toContainText(
    "Hidden files",
  );
  await page.getByRole("button", { name: "Chapter 3, Test replay" }).click();
  await page.getByText("Inspect replay").click();
  await expect(page.locator(".trialEvidence")).toContainText(
    "2 of 2 confirmed",
  );
});

test("walkthrough is on demand and does not advance the presentation", async ({
  page,
}) => {
  await page.goto("./");
  const video = page.locator("video");
  await expect(video).not.toHaveAttribute("src", /.+/);
  await video.evaluate((el) => {
    el.muted = true;
  });
  await page.click("#watch");
  await expect(video).toHaveAttribute("src", /\.mp4/);
  await expect(page.locator("track")).toHaveAttribute("src", /vtt/);
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Escape");
  await expect(page.locator("dialog")).not.toBeVisible();
  await expect(page.locator("#watch")).toBeFocused();
  await page.getByRole("link", { name: "Open workspace" }).click();
  await expect(page.locator("#maptitle")).toHaveText("Impact map");
});

test("each chart matches its held-out trials", async ({ page }) => {
  await page.goto("./#slide-5");
  type Trial = Record<string, number | null>;
  const totals = [0, 0, 0, 0, 0];
  for (const name of ["axum", "httpx", "got", "cobra"]) {
    const file = JSON.parse(
      readFileSync(`public/validation/${name}.json`, "utf8"),
    );
    const trials: Trial[] = file.cases.flatMap(
      (entry: { trials: Trial[] }) => entry.trials,
    );
    const hits = ["imports", "git", "model", "local"].map(
      (key) =>
        trials.filter((t) => Number(t[key]) > 0 && Number(t[key]) <= 5).length,
    );
    [trials.length, ...hits].forEach((n, i) => {
      totals[i] += n;
    });
    await page.selectOption("#project", { label: name });
    await expect(page.locator(".barTitle span")).toHaveText(
      trials.length + " trials",
    );
    await expect(page.locator(".bar b")).toHaveText(hits.map(String));
  }
  await page.selectOption("#project", "0");
  await expect(page.locator(".barTitle span")).toHaveText(
    totals[0] + " trials",
  );
  await expect(page.locator(".bar b")).toHaveText(totals.slice(1).map(String));
});
