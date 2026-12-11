import type { Engine, Review } from "./engine";
import { $, esc, icon, plural } from "./ui";

export const FAILURE_QUERY = `MATCH (t:File)<-[:MODIFIED]-(c:Commit)-[:MODIFIED]->(f:File)
WHERE t.path IN $tests AND f.path IN $picks AND t.path <> f.path AND c.size <= 40
RETURN f.path AS path, t.path AS test, c.sha AS sha ORDER BY c.seq DESC`;

// Use the same five picks as the original review. A single commit counts
// once even when several failures or test files point to the same candidate.
export function investigate(engine: Engine, review: Review, tests: string[]) {
  const picks = review.local.top.map((t) => t.file);
  const rows =
    tests.length && picks.length
      ? engine.query<{ path: string; test: string; sha: string }>(
          FAILURE_QUERY,
          { tests, picks },
        )
      : [];
  const diagnosis = JSON.parse(
    engine.model.diagnose(JSON.stringify(picks), JSON.stringify(tests)),
  ) as Diagnosis;
  // Cross-check the portable projection against the live graph before showing evidence.
  for (const t of diagnosis.top) {
    const ids = new Set(
      rows.filter((r) => r.path === t.file).map((r) => r.sha),
    );
    if (ids.size !== t.commits.length || t.commits.some((sha) => !ids.has(sha)))
      throw Error("Graph evidence disagrees with the review snapshot.");
  }
  return diagnosis;
}

interface Diagnosis {
  top: {
    file: string;
    rank: number;
    commits: string[];
    tests: string[];
    import_paths: string[][];
  }[];
  inspect: string[];
  unexplained: string[];
}
interface Run {
  passed: number;
  failed: number;
  skipped: number;
  unmatched: number;
  failed_tests: string[];
  comparison?: {
    fixed: number;
    still_failing: number;
    new_failures: number;
    unverified: number;
  };
}

export class TestReports {
  // The baseline stays in this tab only. Neither report is part of a snapshot.
  private first?: string;
  private current?: Run;
  get needsReview() {
    return Boolean(
      this.current?.failed || this.current?.comparison?.unverified,
    );
  }
  summary() {
    if (!this.current) return "";
    const { passed, failed, skipped } = this.current;
    return passed + " passed · " + failed + " failed · " + skipped + " skipped";
  }
  comparison() {
    const d = this.current?.comparison;
    return d
      ? d.fixed +
          " now passing · " +
          d.still_failing +
          " still failing · " +
          d.new_failures +
          " new failures · " +
          d.unverified +
          " skipped or absent from rerun"
      : "";
  }
  trace(engine: Engine, report: Review) {
    const files = this.current?.failed_tests ?? [];
    if (!files.length) return { linked: [], inspect: [], unexplained: [] };
    const { top, inspect, unexplained } = investigate(engine, report, files);
    return {
      linked: top.filter((t) => t.commits.length || t.import_paths.length),
      inspect,
      unexplained,
    };
  }
  lines(engine: Engine, report: Review) {
    if (!this.current) return [];
    const { linked, inspect, unexplained } = this.trace(engine, report);
    return [
      "Imported JUnit results · " + this.summary(),
      this.comparison(),
      ...(inspect.length
        ? ["Minimum inspection set · " + inspect.join(", ")]
        : []),
      ...unexplained.map((f) => "- No link in top five · " + f),
      ...linked.map(
        (t) =>
          "- Check " +
          t.file +
          " with " +
          [...new Set([...t.tests, ...t.import_paths.map((p) => p[0])])].join(
            ", ",
          ) +
          " · " +
          t.commits.length +
          " joint commits · " +
          t.commits.slice(0, 3).join(", ") +
          t.import_paths
            .map((p) => "\n  - Import path · " + p.join(" → "))
            .join(""),
      ),
      ...this.current.failed_tests.map((t) => "- Failed test file · " + t),
      "Unmatched failures · " + this.current.unmatched,
      "",
    ];
  }
  panel(engine: Engine, report: Review) {
    const { linked, inspect, unexplained } = this.trace(engine, report);
    const unmatched = this.current?.unmatched ?? 0;
    return `<section class="junit">
    <div class="eyebrow">Test results</div>
    ${
      this.current
        ? `<strong>${this.summary()}</strong>
    ${this.current.comparison ? `<p>${this.comparison()}</p>` : ""}
    ${unmatched ? `<p>${plural(unmatched, "failure")} without an indexed file match. Include a repo-relative file attribute in the report.</p>` : ""}
    ${linked.length ? `<p>Smallest set linked to all reachable failures<br><strong>${inspect.map(esc).join(", ")}</strong></p><p>Inspect shared commits and import paths.</p>${linked.map((t, i) => `<button class="outline" data-failure="${i}">${esc(t.file)}<b>${t.commits.length} Git · ${plural(t.import_paths.length, "path")}</b>${icon("ChevronRight", 14)}</button>`).join("")}` : this.current.failed ? "<p>No links found in the top five.</p>" : ""}`
        : "<p>Connect failures to the top five suggestions. Import a rerun to see which tests recovered.</p>"
    }
    ${unexplained.length ? `<p>No linked candidate for ${unexplained.map(esc).join(", ")}.</p>` : ""}<div class="actions"><button class="outline" id="loadJUnit">${icon("Upload", 15)}${this.first ? "Compare rerun" : "Load JUnit XML"}</button>${this.first ? '<button id="clearJUnit">Clear</button>' : '<a class="plain" href="#proof">Try an example</a>'}</div>
    <input id="testFile" hidden type="file" accept=".xml,application/xml,text/xml"><div id="reportError" role="alert"></div></section>`;
  }
  bind(
    engine: Engine,
    report: Review,
    refresh: () => void,
    commit: (sha: string) => string,
    open: (title: string, body: string) => void,
  ) {
    const chooser = $("testFile") as HTMLInputElement;
    $("loadJUnit").onclick = () => chooser.click();
    const clear = $("clearJUnit");
    if (clear)
      clear.onclick = () => {
        this.first = undefined;
        this.current = undefined;
        refresh();
      };
    chooser.onchange = async () => {
      const f = chooser.files?.[0];
      if (!f) return;
      chooser.value = "";
      try {
        if (f.size > 8 * 1024 * 1024)
          throw Error("Select a JUnit XML report up to 8 MB.");
        const text = await f.text();
        if (!chooser.isConnected) return;
        const run = JSON.parse(
          engine.model.junit(this.first ?? text, this.first ? text : undefined),
        ) as Run;
        if (!this.first) this.first = text;
        this.current = run;
        refresh();
      } catch (e) {
        if (chooser.isConnected) $("reportError").textContent = String(e);
      }
    };
    document.querySelectorAll<HTMLButtonElement>("[data-failure]").forEach(
      (b, i) =>
        (b.onclick = () => {
          const row = this.trace(engine, report).linked[i];
          open(
            "Failure evidence",
            `<h3>${esc(row.file)}</h3><p>Links to failing tests. These links help prioritize investigation and do not prove the cause.</p>${row.import_paths.map((p) => `<pre>${p.map(esc).join(" → ")}</pre>`).join("")}${row.tests
              .map(
                (t) =>
                  `<code class="full">${esc(t)}</code><p>${engine
                    .evidence(t, row.file)
                    .map((c) => commit(c.sha))
                    .join(" ")}</p>`,
              )
              .join("")}<pre>${esc(FAILURE_QUERY)}</pre>`,
          );
        }),
    );
  }
}
