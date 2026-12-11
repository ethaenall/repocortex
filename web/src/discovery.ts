import { $, esc, icon } from "./ui";
import {
  generate,
  plan,
  read,
  compare,
  missing,
  type Example,
} from "./witness.ts";
import base from "../fixtures/camelcase/base.js";
import release from "../fixtures/camelcase/change.js";
import source from "../fixtures/camelcase/suite.js?raw";
import revisions from "../fixtures/camelcase/revisions.json";
import { suite } from "./camel";
import "./challenge.css";
import "./discovery.css";

const upstream = "https://github.com/sindresorhus/camelcase";
const external = (path: string, text: string) =>
  `<a href="${upstream}/${path}" target="_blank" rel="noopener noreferrer">${text} ${icon("ArrowUpRight", 12)}</a>`;
const revision = (sha: string) => external("commit/" + sha, sha.slice(0, 7));
const print = (s: string) => esc(JSON.stringify(s));
export function discovery(
  main: HTMLElement,
  open: (title: string, body: string) => void,
  signal: AbortSignal,
) {
  const { assertions, examples } = suite(source);
  const search = plan(examples);
  const run = (fn: typeof base) =>
    search.inputs.map((input) => read(fn, input));
  const { differences, excluded } = compare(search, run(base), run(release));
  const choices = differences.filter(
    (d, i) =>
      differences.findIndex((t) => t.left === d.left && t.right === d.right) ===
      i,
  );
  if (!choices.length) throw Error("No output changed in the pinned example.");
  let later: typeof base | undefined;
  $("repo").innerHTML =
    icon("GitBranch") + "camelcase · v5.3.0" + icon("ChevronDown", 14);
  $("engine").innerHTML = "<i></i> Relate WASM <span>/</span> Test lab";
  $("counts").textContent =
    `${examples.length} calls · ${search.probes.length} generated inputs · ${differences.length} output changes`;
  main.innerHTML = `<div class="labBody discovery">
    <div class="labTools"><div class="eyebrow">${icon("GitBranch")}camelcase · v5.3.0 <span>/</span> Live replay</div><div>
    <button class="plain" id="labMethod">${icon("Orbit")} Explore the graph</button><button class="outline" id="useWitness">${icon("CodeXml")}Try your repo</button></div></div>
    <div id="introLab"><h1>${assertions} assertions passed.<br><em>A regression shipped.</em></h1><p>In 2019, camelcase started changing IDs like “account2Id” to “account2id”. RepoCortex finds the missing test using only release-day evidence.</p></div>
    <div class="discoveryGrid">
    <section class="lineage">
      <div class="labStrip"><h2>From tests to a new input</h2><button class="plain" id="showSuite">${icon("Check", 16)}${assertions} passed</button></div>
      <div class="flow"><div class="seedPair" id="seedPair"></div>
      <svg class="funnel" viewBox="0 0 600 46" preserveAspectRatio="none" aria-hidden="true"><path d="M150 0 V8 C150 30 300 14 300 41 V46 M450 0 V8 C450 30 300 14 300 41"/><circle cx="300" cy="40" r="3"/></svg>
      <label class="userProbe"><span>camelCase(</span><input aria-label="Test input" id="typed" spellcheck="false" maxlength="48" autocomplete="off"><span>)</span></label>
      <svg class="funnel fork" viewBox="0 0 600 46" preserveAspectRatio="none" aria-hidden="true"><path d="M150 0 V8 C150 30 300 14 300 41 V46 M450 0 V8 C450 30 300 14 300 41"/></svg>
      <div class="versions" id="versions"></div></div>
      <div id="probePicker"><span>Try another</span>${choices.map((d, i) => `<button data-probe="${i}">${esc(d.input)}</button>`).join("")}<button id="pickMore">Browse ${search.probes.length} inputs ${icon("ChevronRight", 14)}</button></div>
    </section>
    <section id="finding"></section></div>
    <div class="labFoot"><span>Historical replay · ${external("releases/tag/v5.3.0", "Release")} · <button class="plain" id="historyCheck">17 release comparisons</button></span><div><a href="#lab" id="toFlask">${icon("FlaskConical", 15)} Test Flask rollbacks</a><a href="#proof">Run a live Ky test ${icon("ArrowRight", 14)}</a></div></div>
  </div>`;
  const input = $("typed") as HTMLInputElement;
  function seed(e: Example, ch: string) {
    const at = e.value.indexOf(ch);
    return external(
      `blob/${revisions.change}/test.js#L${e.line}`,
      `<span>test.js · line ${e.line}</span><code>${esc(e.value.slice(0, at))}<mark>${esc(ch)}</mark>${esc(e.value.slice(at + ch.length))}</code>`,
    );
  }
  function select(s: string) {
    input.value = s;
    render();
  }
  function render() {
    const x = input.value,
      orig = base(x),
      next = release(x),
      changed = orig !== next;
    const probe = search.probes.find((p) => p.input === x);
    const src = generate("index.js", "default", x, orig);
    $("seedPair").innerHTML = probe
      ? seed(probe.from, [...x][0]) + seed(probe.to, [...x][1])
      : `<div class="customSeed">Your input <button class="plain" id="resetProbe">${icon("RotateCcw", 14)}Use generated example</button></div>`;
    if (!probe) $("resetProbe").onclick = () => select(choices[0].input);
    input.style.width = Math.max(2.5, Math.min(10, [...x].length + 1)) + "ch";
    $("versions").innerHTML =
      `<div><span>Before · ${revision(revisions.base)}</span><strong>${print(orig)}</strong></div><div class="${changed ? "delta" : ""}"><span>Released · ${revision(revisions.release)}</span><strong>${print(next)}</strong></div>`;
    main.querySelectorAll<HTMLButtonElement>("[data-probe]").forEach((b, i) => {
      b.setAttribute("aria-pressed", String(x === choices[i].input));
      b.onclick = () => select(choices[i].input);
    });
    const message = probe
      ? `None of the ${examples.length} calls we checked had this sequence. Relate paired two existing examples to test it.`
      : "You’re comparing the same input on two real revisions. Edit it to explore a different case.";
    $("finding").innerHTML =
      `<div class="eyebrow ${changed ? "" : "ok"}">${icon("Scan")}${changed ? "Behavior changed" : "Same output"}</div>
      <h2>${changed ? "Would this break your code?" : "Both versions agree."}</h2><p>${message}</p>
      <div class="autoTest"><div><span>Generated Node test</span><button class="plain" id="saveTest" aria-label="Download generated test">${icon("Download", 15)} .mjs</button></div>
      <pre><span>assert.strictEqual</span>(\n  transform(<b>${print(x)}</b>),\n  <b>${print(orig)}</b>\n)</pre>
      <div class="statusPair"><span>${icon("Check", 14)} Before</span><span class="${changed ? "fails" : ""}">${icon(changed ? "X" : "Check", 14)} Release</span></div></div>
      <div id="laterResult" role="status"></div>
      <button class="solid" id="followFix">Test the upstream fix ${icon("ArrowRight", 16)}</button>`;
    $("saveTest").onclick = () => {
      const url = URL.createObjectURL(
        new Blob([src], { type: "text/javascript" }),
      );
      const a = document.createElement("a");
      a.href = url;
      a.download = "camelcase.regression.test.mjs";
      a.click();
      setTimeout(() => URL.revokeObjectURL(url), 5000);
    };
    const button = $("followFix") as HTMLButtonElement;
    function reveal() {
      if (!later) return;
      const value = later(x),
        passed = value === orig;
      $("laterResult").innerHTML =
        `<div class="answerLine ${passed ? "" : "warnValue"}">${icon(passed ? "Check" : "CircleHelp")}<b>${print(value)}</b> ${passed ? (changed ? "Restored" : "Still matches") : "Still different"} · ${revision(revisions.fix)}</div><p>${passed && changed ? "The upstream fix restored this output about 50 hours after release." : passed ? "The later revision agrees too." : "The fix left this output changed. Review intent before adopting the test."}</p>`;
      button.innerHTML = icon("Download") + "Download generated test";
      button.onclick = () => $("saveTest").click();
    }
    button.onclick = async () => {
      button.disabled = true;
      button.textContent = "Running the fix…";
      try {
        const m = await import("../fixtures/camelcase/fix.js");
        if (signal.aborted || !button.isConnected) return;
        later = m.default;
        reveal();
      } catch {
        button.textContent = "Retry loading the fix";
      } finally {
        button.disabled = false;
      }
    };
    reveal();
  }
  input.oninput = render;
  $("showSuite").onclick = () =>
    open(
      "What ran in your browser?",
      `<p>The pinned release includes 94 equality checks and one exception check. We run the original test bodies against its actual JavaScript, using a small adapter for AVA’s two assertions.</p><p>The search uses ${examples.length} direct calls with one string argument. Arrays, option objects and the invalid input check are outside this search.</p><a class="plain" href="${upstream}/blob/${revisions.release}/test.js" target="_blank" rel="noopener">View the original tests ${icon("ArrowUpRight", 14)}</a><pre>${esc(source)}</pre>`,
    );
  $("labMethod").onclick = () =>
    open(
      "How Relate finds the gaps",
      `<p>Examples supply characters. A NEXT edge records a change of character class within a string. Cypher finds pairs with no such edge and returns the examples that supply each half.</p>
    <h3>${search.gaps.length} unseen transitions · ${search.probes.length} inputs</h3>
    <div class="kindGrid"><i></i>${search.kinds.map((k) => `<span>${k}</span>`).join("")}${search.kinds
      .map(
        (a) =>
          `<b>${a}</b>` +
          search.kinds
            .map((b) => {
              const p = search.probes.find(
                (t) => t.left === a && t.right === b,
              );
              const n = differences.filter(
                (t) => t.left === a && t.right === b,
              ).length;
              return `<i title="${a} to ${b}" class="${p ? (n ? "drift" : "gap") : ""}">${a === b ? "—" : n || (p ? "?" : "✓")}</i>`;
            })
            .join(""),
      )
      .join("")}</div>
    <p>Read across each row. A check means observed, a question mark means unobserved, and orange counts are changed outputs. Same-class pairs are excluded.</p>
    <pre>${esc(missing)}</pre><p>${differences.length} of ${search.probes.length} inputs differed. ${excluded} were excluded. The old and released revisions also agree on the empty string and each individual character of every reported change.</p>
    <p>We selected this historical case knowing a later fix existed. Only the first two versions participate in the search. The later code loads on request. The browser compares return values and generates a Node test. The CLI also executes each generated test in fresh clones.</p>`,
    );
  $("pickMore").onclick = () => {
    open(
      "Generated examples",
      `<p>${differences.length} inputs changed output. Choose any input to compare versions. These are examples of behavior, not independent bugs.</p><div class="allExamples">${search.probes.map((p, i) => `<button class="${differences.some((d) => d.input === p.input) ? "drift" : ""}" data-example="${i}">${print(p.input)}</button>`).join("")}</div>`,
    );
    $("dialog")
      .querySelectorAll<HTMLButtonElement>("[data-example]")
      .forEach(
        (b, i) =>
          (b.onclick = () => {
            ($("dialog") as HTMLDialogElement).close();
            select(search.probes[i].input);
          }),
      );
  };
  $("useWitness").onclick = () =>
    open(
      "Generate tests in your project",
      `<p>For trusted, dependency-free JavaScript modules with a synchronous export from strings to primitive values. In RepoCortex’s web folder, install dependencies with <code>npm ci</code> and run on Node 22.23 or later.</p>
    <pre>npm run witness -- --repo /path/to/repo --base origin/main --module index.js --tests test.js --callee transform --out /tmp/new-report</pre>
    <p>Set the module, test file and function name to match your project. Set <code>--export</code> for a named export. This runs code with your local permissions in disposable clones. Use a trusted repository and environment.</p>
    <p>To bring a trusted report into an indexed project for later reviews, run the command below. It records the test sources, input and revision.</p>
    <pre>repocortex remember-tests --db repo.rl /tmp/new-report/report.json</pre>
    <p>Test files are saved with a report outside the clones. Review the expected behavior before copying a test into the project root and running it with <code>node --test</code>.</p>`,
    );
  $("historyCheck").onclick = async () => {
    const rows = (await import("../fixtures/witness-history.json")).default;
    if (signal.aborted) return;
    open(
      "17 consecutive release comparisons",
      `<p>We used the same generator on camelcase and decamelize, across 7,606 inputs. Only one comparison produced changes that met the two-character rule. This retrospective sample includes our featured example.</p>
    <div class="releaseTable"><div><b>Release</b><b>Inputs</b><b>Excluded</b><b>Changed</b></div>
    ${rows.map((r) => `<div><a href="https://github.com/sindresorhus/${r.project}/compare/${r.baseSha}...${r.headSha}" target="_blank" rel="noopener">${r.project} ${r.head}</a><span>${r.probes}</span><span>${r.excluded}</span><strong>${r.changed}</strong></div>`).join("")}</div>
    <p>Exclusions include unsupported results and changes to a character on its own. A zero means the search found no qualifying example. Other behavior can still differ.</p>`,
    );
  };
  select(choices[0].input);
}
