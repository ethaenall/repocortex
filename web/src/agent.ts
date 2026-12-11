import type { Engine } from "./engine";
import { RECALL_QUERY, REVIEW_SLOT } from "./engine";
import capture from "./agent-trace.json";
import { $, base, esc, icon, short } from "./ui";
import "./agent.css";

type View = "hook" | "mcp" | "recall" | "trial";
type Inspector = {
  engine: Engine;
  path: string;
  bundled: boolean;
  initial: string;
  open: (title: string, body: string) => void;
  refresh: () => void;
  save: () => void;
  commit: (sha: string) => string;
};

// Only the native trace is recorded. All other views query this tab's graph.
export function agentInspector({
  engine,
  path,
  bundled,
  initial,
  open,
  refresh,
  save,
  commit,
}: Inspector) {
  const panes = [
    ["hook", "PreToolUse"],
    ["mcp", "MCP"],
    ["recall", "Recall"],
    ...(bundled ? [["trial", "A/B replay"]] : []),
  ];
  let view = (panes.some(([k]) => k === initial) ? initial : "hook") as View;
  const files = engine.seed.snapshot.paths;
  let live = engine.agent(path);
  const drafts = new Map<string, string>();
  let raw = false;
  const dialog = $("dialog") as HTMLDialogElement;
  open(
    "Agent inspector",
    `<div id="agent">
    <div class="agentTabs">${panes.map(([key, title]) => `<button data-pane="${key}">${title}</button>`).join("")}</div>
    <div id="agentBody"></div></div>`,
  );
  const body = $("agentBody");
  function url() {
    if (!bundled) return;
    const q = new URLSearchParams(location.hash.slice(1));
    if (dialog.open) {
      q.set("agent", view);
      q.set("target", path);
    } else {
      q.delete("agent");
      q.delete("target");
    }
    history.replaceState(null, "", "#" + q);
  }
  dialog.addEventListener("close", url, { once: true });
  const switchView = (next: View) => {
    view = next;
    raw = false;
    draw();
    dialog.scrollTop = 0;
  };
  for (const b of document.querySelectorAll<HTMLButtonElement>("[data-pane]"))
    b.onclick = () => switchView(b.dataset.pane as View);
  function draw(status = "") {
    url();
    for (const b of document.querySelectorAll<HTMLButtonElement>("[data-pane]"))
      b.setAttribute("aria-pressed", String(b.dataset.pane === view));
    if (view === "trial") {
      trial();
      return;
    }
    body.innerHTML = `<div class="agentFile">
      <button id="chooseAgentFile" aria-expanded="false" title="Change the inspected file">${icon("FileCode2")}<span>${esc(path)}</span>${icon("ChevronDown")}</button>
      <span>Live · Relate WASM</span></div>
      <div id="agentSearch" hidden><label class="input">${icon("Search")}<input type="search" id="findAgentFile" aria-label="Find an indexed file" name="file" placeholder="Filter indexed paths…" autocomplete="off" spellcheck="false"></label><div id="agentMatches"></div></div>
      <div class="agentColumns"><section class="agentRead" id="agentRead"></section><section class="agentWrite" id="agentWrite"></section></div>`;
    $("chooseAgentFile").onclick = () => {
      const el = $("agentSearch");
      el.hidden = !el.hidden;
      $("chooseAgentFile").setAttribute("aria-expanded", String(!el.hidden));
      if (el.hidden) return;
      const input = $("findAgentFile") as HTMLInputElement;
      function list() {
        const q = input.value.trim().toLowerCase();
        const choices = q
          ? files.filter((f) => f.toLowerCase().includes(q)).slice(0, 24)
          : [
              ...new Set(
                [
                  ...live.mcp.structuredContent.hidden_partners,
                  ...live.mcp.structuredContent.local.top,
                ]
                  .map((r) => r.file)
                  .concat(files.slice(0, 10)),
              ),
            ];
        $("agentMatches").innerHTML =
          choices
            .map((p, i) => `<button data-choice="${i}">${esc(p)}</button>`)
            .join("") || "<p>No matching files.</p>";
        for (const item of $(
          "agentMatches",
        ).querySelectorAll<HTMLButtonElement>("button"))
          item.onclick = () => {
            path = choices[Number(item.dataset.choice)];
            live = engine.agent(path);
            draw();
            $("chooseAgentFile").focus();
          };
      }
      input.oninput = list;
      list();
      input.focus();
    };
    const history = engine.timeline(path);
    const active = history.find((h) => !h.closed);
    const log = $("agentWrite");
    const report = live.mcp.structuredContent;
    const pair = report.hidden_partners;
    const lead = pair[0]?.file ?? report.local.top[0]?.file;
    const suggestion = lead
      ? `Check ${short(lead)}${active && pair[1] ? " and " + short(pair[1].file) : ""} when editing ${short(path)}.${active && report.test_plan.tests[0] ? " Run " + short(report.test_plan.tests[0].file) + " before merging." : ""}`
      : "";
    log.innerHTML = `<div class="agentLabel">${icon("BookOpen")} record_lesson</div>
      <h3>${active ? "Correct the lesson" : "Tell the next agent"}</h3>
      <form id="writeAgent">
        <label for="agentNote">What should they check?</label>
        <textarea name="lesson" id="agentNote" rows="4" maxlength="800" required placeholder="Add a check for this file…"></textarea>
        <div>${suggestion ? `<button type="button" id="suggestNote" class="plain">Use ${active ? "revision" : "example"}</button>` : ""}<button type="submit" class="solid" id="sendNote">${active ? "Save correction" : "Record lesson"}${icon("ArrowRight", 14)}</button></div>
      </form>
      <div id="agentStatus" role="status">${esc(status)}</div>
      <p class="agentHint">Lessons stay ${engine.storage ? "in this browser" : "in this tab"} for this file. Corrections keep the earlier version.</p>
      ${engine.notes.length ? `<details class="transferNotes"><summary>Use in a native agent</summary><p>Save this review, then apply its notes to the matching store.</p><button id="saveAgent" class="outline">${icon("Download", 14)}Save snapshot</button><pre>repocortex apply-notes review-with-lessons.json --db ${bundled ? "copy-of-relate-repo.rl" : ".repocortex/cortex.rl"}</pre></details>` : ""}
      ${
        history.length
          ? `<div class="agentVersions"><div class="agentLabel">${icon("History")} ${esc(REVIEW_SLOT)}</div>
         ${history.map((v, i) => `<button data-version="${i}"><strong>${v.closed ? "Superseded" : "Active"}${v.supersedes ? " · SUPERSEDES" : ""}</strong>${esc(v.summary)}<small>As of ${esc(new Date(v.at).toLocaleString())} ${icon("ChevronRight", 12)}</small></button>`).join("")}
         <div id="belief" role="status"></div></div>`
          : ""
      }
      ${bundled ? `<button class="trialLink" id="toTrial">${icon("Play", 14)}Replay the two missing edits ${icon("ArrowRight", 14)}</button>` : ""}`;
    if (engine.notes.length) $("saveAgent").onclick = save;
    const text = $("agentNote") as HTMLTextAreaElement;
    text.value = drafts.get(path) ?? active?.summary ?? "";
    text.oninput = () => drafts.set(path, text.value);
    if (suggestion)
      $("suggestNote").onclick = () => {
        text.value = suggestion;
        drafts.set(path, suggestion);
        text.focus();
      };
    if (bundled) $("toTrial").onclick = () => switchView("trial");
    $("writeAgent").onsubmit = (e) => {
      e.preventDefault();
      const summary = text.value.trim();
      if (!summary || summary === active?.summary) {
        $("agentStatus").textContent = summary
          ? "Edit the lesson before saving a correction."
          : "Write a lesson first.";
        text.focus();
        return;
      }
      try {
        engine.remember(path, summary, "high");
        drafts.delete(path);
        refresh();
        live = engine.agent(path);
        raw = false;
        draw(
          active
            ? "Correction saved. Only the new lesson returns."
            : "Lesson saved. Review the next edit.",
        );
        $("agentStatus").setAttribute("tabindex", "-1");
        $("agentStatus").focus({ preventScroll: true });
        $("agentStatus").scrollIntoView({ block: "nearest" });
      } catch (err) {
        $("agentStatus").textContent = String(err);
      }
    };
    for (const b of log.querySelectorAll<HTMLButtonElement>("[data-version]"))
      b.onclick = () => {
        const selected = history[Number(b.dataset.version)];
        const prior = engine.asOf(path, selected.at);
        $("belief").innerHTML =
          `<h4>Known at that moment</h4>${prior.map((v) => `<p>${esc(v.summary)}</p>`).join("")}`;
        $("belief").scrollIntoView({ block: "nearest" });
      };
    if (view === "recall") {
      recall(active?.summary);
      return;
    }
    const hook = view === "hook";
    const context = live.hook?.hookSpecificOutput.additionalContext;
    const value = hook
      ? live.hook
      : raw
        ? { jsonrpc: "2.0", id: 1, result: live.mcp }
        : report;
    const serialized = value ? JSON.stringify(value, null, 2) : "";
    const read = $("agentRead");
    read.innerHTML = `<div class="agentTools">
      <span>${hook ? "PreToolUse · Edit" : "review_changes"}</span>
      <button id="showRaw" aria-pressed="${raw}">${icon("CodeXml", 15)}${hook ? (raw ? "Text" : "JSON") : raw ? "Result" : "Full RPC"}</button>
      <button id="copyPayload">${icon("Copy", 14)}Copy JSON</button>
      </div>
      ${
        hook && !context
          ? `<p>No output. This file has no ranked partners, linked tests or active lessons.</p>`
          : hook && !raw
            ? `<div class="hookOutput" id="hookOutput" tabindex="0">${context!
                .split("\n")
                .map(
                  (line, i) =>
                    `<div class="${i === 0 ? "hookHead" : line.startsWith("- ") ? "hookRow" : line.startsWith("[") ? "hookNote" : i === 1 ? "hookSub" : "hookGroup"}">${esc(line)}</div>`,
                )
                .join("\n")}</div>`
            : `<pre id="agentPayload" tabindex="0">${esc(serialized)}</pre>`
      }
      <p class="agentHint">${hook ? "The native hook and this preview share the Rust renderer." : "MCP " + (raw ? "JSON-RPC example with request ID 1." : "structuredContent. Full RPC includes the text copy.") + " Timing is measured here."}</p>`;
    if (!value) {
      ($("showRaw") as HTMLButtonElement).disabled = true;
      ($("copyPayload") as HTMLButtonElement).disabled = true;
    }
    $("showRaw").onclick = () => {
      raw = !raw;
      draw();
      $("showRaw").focus({ preventScroll: true });
    };
    $("copyPayload").onclick = async () => {
      try {
        await navigator.clipboard.writeText(serialized);
        $("copyPayload").textContent = "Copied";
      } catch {
        if (!raw) {
          raw = true;
          draw();
        }
        $("copyPayload").textContent = "Select JSON below";
      }
    };
    if (status && hook) {
      const output = $("hookOutput");
      const note = Array.from(
        output?.querySelectorAll<HTMLElement>(".hookNote") ?? [],
      ).find((el) => el.textContent?.includes(REVIEW_SLOT));
      if (note && output)
        output.scrollTop +=
          note.getBoundingClientRect().top -
          output.getBoundingClientRect().top -
          24;
    }
  }
  function recall(note?: string) {
    $("agentRead").innerHTML =
      `<div class="agentLabel">${icon("Search")} Active lessons · vector search</div>
    <form id="recallForm"><input id="askMemory" aria-label="Search active lessons" name="query" required type="search" placeholder="Describe the next edit…" maxlength="800" autocomplete="off"><button class="outline">Search</button></form>
    <div id="recalled" role="status"></div><details><summary>See the Cypher</summary><pre>${esc(RECALL_QUERY)}</pre></details>`;
    const input = $("askMemory") as HTMLInputElement;
    input.value = note ?? short(path).replace(/[./_]/g, " ");
    function search() {
      const hits = input.value.trim() ? engine.recall(input.value) : [];
      $("recalled").innerHTML =
        hits
          .map(
            (hit, i) =>
              `<button data-hit="${i}"><strong>${esc(short(hit.file))} · ${hit.score.toFixed(3)}</strong>${esc(hit.summary)}</button>`,
          )
          .join("") || "<p>No active matches. Try a more specific check.</p>";
      for (const button of $("recalled").querySelectorAll<HTMLButtonElement>(
        "[data-hit]",
      ))
        button.onclick = () => {
          path = hits[Number(button.dataset.hit)].file;
          live = engine.agent(path);
          switchView("hook");
        };
    }
    $("recallForm").onsubmit = (e) => {
      e.preventDefault();
      search();
    };
    search();
  }
  function trial() {
    const { picks, file, change, parent } = capture;
    const matches = engine.query<{ file: string }>(
      `MATCH (:File {path:$path})<-[:MODIFIED]-(:Commit {sha:$sha})-[:MODIFIED]->(f:File)
       WHERE f.path IN $picks RETURN DISTINCT f.path AS file`,
      { path: file, sha: change, picks: picks.map((p) => p.file) },
    );
    body.innerHTML = `<article class="agentTrial"><div class="trialMeta">Relate · PR #1400 · ${commit(change)}<span>Recorded native run</span></div>
      <h3>One missing file broke the build.<br> The other broke the decoder.</h3>
      <p>We held back two files from a PROFILE change. The hook reviewed <code>plan_node/mod.rs</code> on parent ${commit(parent)} using 1,000 earlier commits. Both files were its first two hidden partners.</p>
      <div class="trialSteps">
        <div><small>01 &nbsp; Without RepoCortex</small><b>Build failed</b><code>${esc(capture.control)} · expected 3, found 4</code><p>The list of supported routes grew. The key table stayed at three.</p></div>
        <div><small>02 &nbsp; Only plan_keys.rs restored</small><b>Decoder failed</b><code>${esc(capture.partial)}</code><p>Rust compiled, but the decoder rejected the new value.</p></div>
        <div><small>03 &nbsp; With RepoCortex</small><b>${icon("Check", 18)} 2 checks passed</b><code>Decoder + upstream test</code><p>We restored both suggested files from the original commit.</p></div>
      </div>
      <div class="trialEvidence">
        <section><h4>First two hidden partners</h4>
        ${picks.map((p) => `<div><strong>${esc(base(p.file))}</strong>${p.commits} prior commits ${commit(p.sha)}</div>`).join("")}
        <p>${matches.length} of 2 confirmed in the shipped change by this graph.</p></section>
        <section><h4>Next agent after re-index · recall #${capture.recallRank}</h4><p>${esc(capture.lesson)}</p><button class="plain" id="useTrace">Try this lesson in the live graph ${icon("ArrowRight", 14)}</button></section>
      </div>
      <details><summary>Inspect the recorded hook and test names</summary>
      <p>This deterministic replay uses a fixed top-two policy. The script ran Cargo, the CLI hook, MCP review_changes and why_coupled. It recorded and corrected a lesson, rebuilt the store, then opened another MCP process for recall. A single historical example cannot estimate an LLM’s success rate.</p>
      <pre>${esc(capture.passed.join("\n") + "\n\n" + capture.hook)}</pre></details>
    </article>`;
    $("useTrace").onclick = () => {
      path = file;
      live = engine.agent(path);
      drafts.set(path, capture.lesson);
      switchView("hook");
      $("agentNote").focus();
    };
  }
  draw();
}
