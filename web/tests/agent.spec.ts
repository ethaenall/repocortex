import { expect, test } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { copyFileSync, readFileSync } from "node:fs";
const trace = JSON.parse(readFileSync("src/agent-trace.json", "utf8"));

for (const width of [320, 390, 1440]) {
  test(
    "inspect an edit, correct its lesson, and ask what was known at " + width,
    async ({ page }) => {
      page.on("pageerror", (e) => {
        throw e;
      });
      await page.setViewportSize({ width, height: 860 });
      await page.goto("./#review");
      await expect(page.locator("#maptitle")).toHaveText("Impact map");
      await page.click(".agentReplay");
      await expect(page.locator(".trialEvidence")).toContainText(
        "2 of 2 confirmed",
      );
      await page.click("#useTrace");
      await expect(page.locator("#agentNote")).toHaveValue(trace.lesson);
      await page.click("#sendNote");
      await expect(page.locator("#hookOutput")).toContainText(trace.lesson);
      const correction =
        "Require a round-trip test for the PROFILE key table and decoder.";
      await page.fill("#agentNote", correction);
      await page.click("#sendNote");
      await expect(page.locator("[data-version='0']")).toContainText(
        "SUPERSEDES",
      );
      await page.click("[data-pane=recall]");
      await expect(page.locator("[data-hit='0']")).toContainText(correction);
      await expect(page.locator("#recalled")).not.toContainText(trace.lesson);
      await page.click("[data-version='1']");
      await expect(page.locator("#belief")).toContainText(trace.lesson);
      await expect(page.locator("#belief")).not.toContainText(correction);
      await page.click("[data-pane=mcp]");
      const result = JSON.parse(await page.innerText("#agentPayload"));
      expect(
        result.warnings.map((w: { summary: string }) => w.summary),
      ).toContain(correction);
      expect(JSON.stringify(result)).not.toContain(trace.lesson);
      await page.click("#showRaw");
      const full = JSON.parse(await page.innerText("#agentPayload"));
      expect(full.result.structuredContent).toEqual(result);
      expect(JSON.parse(full.result.content[0].text)).toEqual(result);
      await page.click("[data-pane=hook]");
      await page.click("#showRaw");
      const hook = JSON.parse(await page.innerText("#agentPayload"));
      expect(hook.hookSpecificOutput.additionalContext).toContain(correction);
      expect(hook.hookSpecificOutput.additionalContext).not.toContain(
        trace.lesson,
      );
      expect(
        await page
          .locator("dialog")
          .evaluate((e) => e.scrollWidth - e.clientWidth),
      ).toBeLessThanOrEqual(1);
      await page.reload();
      await expect(page.locator("#hookOutput")).toContainText(correction);
      await page.click("#chooseAgentFile");
      await page.fill("#findAgentFile", "plan_wire.rs");
      await page
        .locator("#agentMatches button")
        .filter({ hasText: trace.picks[0].file })
        .first()
        .click();
      await expect(page.locator("#chooseAgentFile")).toContainText(
        trace.picks[0].file,
      );
      await page.keyboard.press("Escape");
      await expect(page.locator("#dialog")).not.toBeVisible();
      await page.click(".detail [data-act=agent]");
      await expect(page.locator("#chooseAgentFile")).toHaveText(
        trace.picks[0].file,
      );
    },
  );
}

// The web-only CI job has no Rust build. The full round trip runs when the
// caller supplies a release executable. Always operate on a private copy.
if (process.env.REPOCORTEX_BIN) {
  test("match native transports, import the download, and see the next native hook", async ({
    page,
  }, info) => {
    test.setTimeout(90_000);
    const db = info.outputPath("notes.rl");
    copyFileSync("../data/relate-repo.rl", db);
    const command = (args: string[], input = "") =>
      execFileSync(process.env.REPOCORTEX_BIN!, [...args, "--db", db], {
        input,
        encoding: "utf8",
      });
    const hook = () =>
      JSON.parse(
        command(
          ["hook"],
          JSON.stringify({ tool_input: { file_path: trace.file } }),
        ),
      );
    await page.goto("./#review&agent=hook");
    await page.click("#showRaw");
    expect(JSON.parse(await page.innerText("#agentPayload"))).toEqual(hook());
    await page.click("[data-pane=mcp]");
    const mcp = JSON.parse(
      command(
        ["mcp"],
        JSON.stringify({
          id: 1,
          jsonrpc: "2.0",
          method: "tools/call",
          params: {
            name: "review_changes",
            arguments: { files: [trace.file] },
          },
        }) + "\n",
      ),
    ).result.structuredContent;
    const actual = JSON.parse(await page.innerText("#agentPayload"));
    expect({ ...actual, compute_ms: 0 }).toEqual({ ...mcp, compute_ms: 0 });
    for (const note of ["First note", trace.lesson]) {
      await page.fill("#agentNote", note);
      await page.click("#sendNote");
    }
    await page.click(".transferNotes summary");
    const download = page.waitForEvent("download");
    await page.click("#saveAgent");
    const file = await (await download).path();
    expect(JSON.parse(readFileSync(file, "utf8")).notes.length).toBe(2);
    expect(JSON.parse(command(["apply-notes", file])).written).toBe(2);
    await page.click("[data-pane=hook]");
    await page.click("#showRaw");
    const after = hook();
    expect(after.hookSpecificOutput.additionalContext).toContain(trace.lesson);
    expect(after.hookSpecificOutput.additionalContext).not.toContain(
      "First note",
    );
    expect(JSON.parse(await page.innerText("#agentPayload"))).toEqual(after);
    const saved = info.outputPath("imported.json");
    command(["export-web", "--out", saved]);
    await page.keyboard.press("Escape");
    await page.click("#repo");
    await page.setInputFiles("#upload", saved);
    await page.click("dialog [data-act=close].solid");
    await page.click("#agentButton");
    await page.click("#chooseAgentFile");
    await page.fill("#findAgentFile", trace.file);
    await page.locator("#agentMatches button").first().click();
    await expect(page.locator("#agentNote")).toHaveValue(trace.lesson);
    await page.fill("#agentNote", "Latest test");
    await page.click("#sendNote");
    await expect(page.locator("#hookOutput")).not.toContainText(trace.lesson);
    await expect(page.locator("#hookOutput")).toContainText("Latest test");
  });
}

test("prior measured checks are linked from Tests and the edit hook", async ({
  page,
}) => {
  // A tiny exported projection, so no demo lessons can account for the link.
  const SHA = "1234567890abcdef1234567890abcdef12345678";
  const at = "2026-01-01T00:00:00Z";
  const file = "index.js";
  const seed = {
    meta: { changed: [file], full_store: { nodes: 5, edges: 7 } },
    snapshot: {
      paths: [file, "tests/a.js"],
      imports: [],
      calls: [],
      commits: [[SHA, [0, 1]]],
    },
    trials: [],
    revisions: [],
    episodes: [{ id: "e", agent_id: "example", file, recordedAt: at }],
    lessons: [
      {
        file,
        id: "l",
        episode: "e",
        source: "witness",
        slot: "generated",
        recordedAt: at,
        validFrom: at,
        severity: "medium",
        summary: "Check case changes",
        commits: [SHA],
        embedding: [1, ...Array(255).fill(0)],
      },
    ],
    observations: [
      {
        id: "l",
        sha: SHA,
        test: "tests/a.js",
        firstLine: 50,
        secondLine: 11,
        kind: "output-change",
        file,
      },
    ],
  };
  await page.goto("./#review");
  await expect(page.locator("#agentButton")).toBeVisible();
  await page.click("#repo");
  await page.setInputFiles("#upload", {
    name: "local.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(seed)),
  });
  await expect(page.locator("#repo")).toContainText("local.json");
  await page.click("[data-tab=tests]");
  await expect(page.locator("#list")).toContainText("Recorded · output-change");
  await page.click("#agentButton");
  await expect(page.locator("#hookOutput")).toContainText(
    "tests/a.js lines 50, 11",
  );
  await expect(page.locator("#hookOutput")).toContainText("1234567890ab");
  expect(page.url()).not.toContain("index.js");
});
