import { Engine, type Seed } from "./engine";
import { $, esc, icon, short, num } from "./ui";
import { investigate, FAILURE_QUERY } from "./failures";
import { testDownload } from "./stream-test";
import "./proof.css";

const rev = "d89c8c8d700544deda79c2c7cc13f17171cfb398";
const file = "source/utils/body.ts";
const test = "test/stream.ts";
const github = "https://github.com/sindresorhus/ky/";
const link = (sha: string) =>
  `<a class="sha" href="${github}commit/${sha}" target="_blank" rel="noopener noreferrer">${sha.slice(0, 8)} ${icon("ArrowUpRight", 13)}</a>`;

interface Change {
  sha: string;
  parent: string;
  snapshot: Seed["snapshot"];
  nodes: number;
  edges: number;
  trials: { file: string; imports: number | null; new?: boolean }[];
}

export async function proof(
  main: HTMLElement,
  open: (title: string, body: string) => void,
  signal: AbortSignal,
) {
  const res = await fetch(import.meta.env.BASE_URL + "validation/ky.json", {
    signal,
  });
  if (!res.ok) throw Error("Could not open the Ky graph.");
  const cases: Change[] = (await res.json()).cases;
  if (signal.aborted) return;
  const c = cases.find((row) => row.sha === rev)!;
  const engine = new Engine({
    snapshot: c.snapshot,
    revisions: [],
    lessons: [],
    trials: [],
    meta: { full_store: { nodes: c.nodes, edges: c.edges } },
  });
  signal.addEventListener("abort", () => engine.close(), { once: true });
  const given = c.trials
    .filter((t) => !t.new && t.file !== file)
    .map((t) => t.file);
  const review = engine.review(given);
  const imports = c.trials.find((t) => t.file === file)!.imports;
  const standings = investigate(engine, review, [test]).top;
  const focus = standings.find((t) => t.file === file)!;
  const pos = standings.indexOf(focus) + 1;
  let chunks = 8,
    restored = false,
    running = false;
  $("counts").textContent =
    `${given.length} changed paths · ${review.local.samples} training examples · ${c.snapshot.commits.length} earlier commits`;
  $("engine").innerHTML =
    "<i></i>Relate WASM <span>/</span> Ky regression test";
  main.innerHTML = `<div class="proof-wrap">
    <div class="proof-head"><div class="eyebrow ok">${icon("GitBranch")}sindresorhus / ky · ${link(rev)}</div><a class="plain" href="#review">${icon("X", 14)} Exit test</a></div>
    <div class="proof-grid"><section><h1>Why does this download<br>hit <em>100%</em> so early?</h1>
    <p>We left one file out of a real Ky change. The browser runs Ky against a simulated response, one kilobyte at a time.</p>
    <div class="capture">
      <div class="stream-head"><strong id="testState" role="status">Running…</strong><div class="toggle" aria-label="Number of chunks">${[4, 8, 16].map((n) => `<button data-chunks="${n}" aria-pressed="${n === chunks}">${n} KB</button>`).join("")}</div></div>
      <div id="metrics"></div>
      <div id="chart"></div>
      <div class="stream-foot"><span id="chunk"></span><span id="reported"></span></div>
      <div class="checks" id="checks"></div>
    </div>
    <div class="proof-source"><button id="explainTest" class="plain">${icon("CodeXml", 16)} Inspect test &amp; patch</button><a class="plain" href="${github}blob/${rev}/test/stream.ts#L1325" target="_blank" rel="noopener noreferrer">Upstream test ${icon("ArrowUpRight", 14)}</a></div>
    </section>
    <section class="diagnosis"><div class="eyebrow">${icon("Orbit")} Failure analysis</div>
    <h2>Follow the failing test</h2>
    <p>Which of the model’s five picks changed most often with <code>test/stream.ts</code> before this commit?</p>
    <div class="rank-head"><span>Local rank</span><span>Shared commits</span></div>
    <div class="leaders">${standings.map((t, i) => `<button class="${t === focus ? "suspect" : ""}" data-history="${i}" aria-label="Inspect ${esc(t.file)}, ${t.commits.length} shared commits"><small>#${t.rank}</small><span>${esc(short(t.file))}</span><i><u style="width:${(100 * t.commits.length) / Math.max(1, standings[0].commits.length)}%"></u></i><b>${t.commits.length}</b>${icon("ChevronRight", 14)}</button>`).join("")}</div>
    <div class="rank-proof"><span>Imports <b>#${imports}</b></span>${icon("ArrowRight", 15)}<span>Local fit <b>#${focus.rank}</b></span>${icon("ArrowRight", 15)}<span>With test <b>#${pos}</b></span></div>
    <div id="conclusion" aria-live="polite"></div>
    <button class="solid" id="repair" disabled>Running test…</button>
    <button class="plain" id="showQuery">${icon("CodeXml")} View live Cypher &amp; inputs</button>
    </section></div>
    <p class="proof-disclosure">Selected example from the development set. The omitted file is deliberate. The test adds information beyond the benchmark. No project files are edited.</p>
  </div>`;
  const button = $("repair") as HTMLButtonElement;
  function methodology() {
    open(
      "How the test works",
      `<p>We build Ky twice at ${link(rev)}. In the first build only <code>source/utils/body.ts</code> comes from the parent ${link(c.parent)}. The second uses the complete change. Both call Ky’s public API with a mock fetch. No network or user code runs.</p><h3>Compressed response</h3><p>Adapted from Ky’s MIT-licensed stream regression. The upstream fixture has eight 1,024-byte chunks. The gzip header says 64 encoded bytes. Ky receives decoded bytes, so the final size stays unknown until the stream ends. The control uses an accurate length without compression.</p><pre>for (const event of events.slice(0, -1)) {
  assert(event.percent === 0)
  assert(event.totalBytes === 0)
}
assert(events.at(-1).percent === 1)
assert(events.at(-1).totalBytes === ${chunks * 1024})</pre><h3>Change in body.ts</h3><pre>- const totalBytes = Math.max(0, Number(response.headers.get('content-length')) || 0);
+ const isContentCoded = response.headers.get('content-encoding') !== null;
+ const totalBytes = isContentCoded ? 0 : Math.max(0, Number(response.headers.get('content-length')) || 0);</pre>
    <a class="plain" href="${github}blob/${rev}/source/utils/body.ts#L198" target="_blank" rel="noopener noreferrer">Read Ky source ${icon("ArrowUpRight", 14)}</a>`,
    );
  }
  $("explainTest").onclick = methodology;
  $("showQuery").onclick = () =>
    open(
      "Why this file?",
      `<p>Using the graph at ${link(c.parent)}, the Rust model sees nine indexed files. The failing test reorders the five candidates by distinct earlier commits shared with the test. Ties keep local model order. This extra clue is separate from the validation scores.</p><pre>${esc(FAILURE_QUERY)}</pre><h3>Files sent to the ranker</h3>${given.map((f) => `<code class="full">${esc(f)}</code>`).join("")}`,
    );
  main.querySelectorAll<HTMLButtonElement>("[data-history]").forEach(
    (b, i) =>
      (b.onclick = () => {
        const t = standings[i];
        open(
          "Earlier commits",
          `<code class="full">${esc(t.file)}</code><p>${t.commits.length} shared with test/stream.ts, before ${link(rev)}.</p>${t.commits.map((sha) => `<div class="revision">${link(sha)}</div>`).join("")}`,
        );
      }),
  );
  async function run() {
    if (running || signal.aborted) return;
    running = true;
    button.disabled = true;
    const controls = main.querySelectorAll<HTMLButtonElement>("[data-chunks]");
    controls.forEach((b) => {
      b.disabled = true;
      b.setAttribute(
        "aria-pressed",
        String(Number(b.dataset.chunks) === chunks),
      );
    });
    try {
      const [original, control, fixed] = await Promise.all([
        testDownload(false, true, chunks),
        testDownload(restored, false, chunks),
        restored ? testDownload(true, true, chunks) : undefined,
      ]);
      if (signal.aborted) return;
      const result = fixed ?? original;
      const issues = result.errors.filter(Boolean).length;
      const success = result.pass && control.pass;
      const early = original.events[0];
      const pct = (n: number) => +(n * 100).toFixed(1) + "%";
      const actual = (e: typeof early) => e.transferredBytes / result.length;
      const state = $("testState");
      state.className = success ? "success" : "fail";
      state.innerHTML =
        icon(success ? "Check" : "X", 16) +
        (success ? "2 tests passed" : "Test failed");
      $("metrics").innerHTML =
        `<div><span>${fixed ? "After restore" : "Ky reported"}</span><strong>${result.events[0].totalBytes === 0 ? "Unknown" : pct(result.events[0].percent)}</strong></div><div><span>Delivered</span><strong>${pct(actual(early))}</strong></div><div><span>At first event</span><strong>1 / ${chunks} KB</strong></div>`;
      const x = (i: number) => 16 + (i * 568) / (chunks - 1);
      const y = (p: number) => 147 - 126 * p;
      const trace = (points: number[]) =>
        points.map((p, i) => (i ? "L" : "M") + x(i) + " " + y(p)).join(" ");
      const delivered = trace(result.events.map(actual));
      const reported = trace(original.events.map((e) => e.percent));
      $("chart").innerHTML =
        `<svg viewBox="0 0 600 168" role="img" aria-label="First build reported ${pct(early.percent)} when ${pct(actual(early))} had arrived. ${fixed ? "After restoring body.ts, total size stays unknown until the final event." : ""}">
      <defs><linearGradient id="streamShade" x2="0" y2="1"><stop stop-color="#50e8bc" stop-opacity=".24"/><stop offset="1" stop-color="#50e8bc" stop-opacity=".01"/></linearGradient></defs>
      ${[0, 0.25, 0.5, 0.75, 1].map((n) => `<path d="M16 ${y(n)}H584" stroke="#27303b" stroke-dasharray="4 6"/>`).join("")}
      <path d="${delivered}V147H16Z" fill="url(#streamShade)"/>
      <g opacity="${fixed ? 0.36 : 1}"><path d="${reported}" stroke="#ff887f" fill="none" stroke-width="3" stroke-dasharray="${fixed ? "5 7" : "none"}"/>
      ${original.events
        .slice(0, -1)
        .map(
          (e, i) =>
            `<circle cx="${x(i)}" cy="${y(e.percent)}" r="4" fill="#ff887f"/>`,
        )
        .join("")}</g>
      <path d="${delivered}" stroke="#66ecc4" stroke-width="3" fill="none"/>
      ${result.events.map((e, i) => `<circle cx="${x(i)}" cy="${y(actual(e))}" r="4" fill="#66ecc4"/>`).join("")}
      <line id="eventLine" x1="16" x2="16" y1="5" y2="158" stroke="white" stroke-opacity=".7" stroke-dasharray="2 3"/></svg>
      <input id="streamEvent" aria-label="Progress event" type="range" value="1" min="1" max="${chunks}">`;
      const slider = $("streamEvent") as HTMLInputElement;
      const inspect = () => {
        const i = slider.valueAsNumber - 1,
          e = result.events[i];
        $("eventLine").setAttribute(
          "transform",
          "translate(" + (x(i) - 16) + " 0)",
        );
        $("chunk").textContent =
          "Event " + (i + 1) + " · " + num(e.transferredBytes) + " bytes";
        $("reported").textContent =
          (fixed
            ? "Before " + pct(original.events[i].percent) + " → "
            : "Reported ") + (e.totalBytes === 0 ? "unknown" : pct(e.percent));
        slider.setAttribute(
          "aria-valuetext",
          $("chunk").textContent + " " + $("reported").textContent,
        );
      };
      slider.oninput = inspect;
      inspect();
      const check = (pass: boolean, title: string, desc: string) =>
        `<div class="${pass ? "success" : "fail"}">${icon(pass ? "Check" : "X")}<b>${title}</b><span>${desc}</span></div>`;
      $("checks").innerHTML =
        check(
          result.pass,
          "Gzip response",
          issues ? issues + " wrong events" : "All events correct",
        ) +
        check(
          control.pass,
          "Plain response",
          control.pass ? "Control passed" : "Control failed",
        );
      $("conclusion").innerHTML = success
        ? `<h3>${icon("Check")} Both tests pass</h3><p>Only body.ts changed. Ky now waits for the final chunk to report the total. The plain response still reports progress.</p>`
        : `<h3>${icon("FileCode2")} source/utils/body.ts</h3><p>The header says 64 compressed bytes. Ky counts decoded bytes. Does restoring this file fix the mismatch?</p>`;
      main.classList.toggle("repaired", success);
      main.querySelector("h1")!.innerHTML = success
        ? "The final chunk<br>now marks <em>100%.</em>"
        : "Why does this download<br>hit <em>100%</em> so early?";
      button.innerHTML = restored
        ? icon("RotateCcw") + "Remove file &amp; rerun"
        : icon("Play") + "Restore body.ts &amp; rerun";
    } catch (e) {
      if (!signal.aborted) {
        $("testState").textContent = "Test unavailable";
        $("conclusion").textContent = String(e);
        button.textContent = "Try again";
        restored = !restored;
      }
    } finally {
      running = false;
      button.disabled = false;
      controls.forEach((b) => (b.disabled = false));
    }
  }
  button.onclick = () => {
    restored = !restored;
    void run();
  };
  main.querySelectorAll<HTMLButtonElement>("[data-chunks]").forEach(
    (b) =>
      (b.onclick = () => {
        chunks = Number(b.dataset.chunks);
        void run();
      }),
  );
  await run();
}
