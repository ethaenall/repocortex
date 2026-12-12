import "@fontsource-variable/geist";
import "@fontsource-variable/geist-mono";
import "./presentation.css";
import { $, base, esc, icon, short } from "./ui";
import { drawCortex } from "./cortex";
import trace from "./agent-trace.json";
import film from "../../docs/RepoCortex-demo.mp4?url";
import captions from "../../docs/RepoCortex-demo.vtt?url";

const chapters = [
  "Overview",
  "Hidden files",
  "Test replay",
  "Agent memory",
  "Validation",
];
const review = "./?workspace#review";
const trial = review + "&agent=trial";
const validation = "./?workspace#validation";
const github = "https://github.com/ethaenall/repocortex";
const arrow = icon("ArrowRight", 19);
const external = icon("ArrowUpRight", 17);
const wire = base(trace.picks[0].file),
  keys = base(trace.picks[1].file);
const producer = short(trace.file);

document.documentElement.classList.add("m-enter");
document.body.innerHTML = `
  <header class="nav">
    <a class="skip" href="#presentation">Skip to presentation</a>
    <a class="brand" href="./"><img src="./mark.svg" width="34" height="34" alt="">RepoCortex</a>
    <a class="github" href="${github}" target="_blank" rel="noopener" aria-label="GitHub repository">
      <svg viewBox="0 0 24 24" width="20" height="20" fill="currentColor" aria-hidden="true"><path d="M12 .3a12 12 0 0 0-3.8 23.4c.6.1.8-.3.8-.6v-2.3c-3.3.7-4-1.4-4-1.4-.5-1.4-1.3-1.8-1.3-1.8-1.1-.7.1-.7.1-.7 1.2.1 1.8 1.2 1.8 1.2 1 1.9 2.8 1.3 3.5 1 .1-.7.4-1.3.8-1.6-2.7-.3-5.5-1.3-5.5-6A4.7 4.7 0 0 1 5.6 8c-.1-.3-.5-1.6.2-3.3 0 0 1-.3 3.3 1.3a11.5 11.5 0 0 1 6 0c2.3-1.6 3.3-1.3 3.3-1.3.7 1.7.3 3 .1 3.3a4.7 4.7 0 0 1 1.3 3.4c0 4.6-2.8 5.6-5.5 5.9.5.4.8 1.1.8 2.2v3.6c0 .3.2.7.8.6A12 12 0 0 0 12 .3"/></svg>
      <span>GitHub</span>
    </a>
    <a class="workspace" href="${review}" aria-label="Open workspace"><span>Open </span>workspace ${external}</a>
  </header>
  <main aria-label="RepoCortex presentation">
    <section class="hero" data-enter><div class="wrap">
      <div class="hero-text" id="presentation" tabindex="-1"></div>
  <div class="navigation">
    <div class="announcement" role="status"></div>
    <nav aria-label="Chapters">${chapters.map((name, i) => `<button data-slide="${i}" aria-label="Chapter ${i + 1}, ${name}"><b>0${i + 1}</b><span data-count="0${i + 1}">${name}</span></button>`).join("")}</nav>
    <div class="controls">
      <button id="back" title="Previous chapter (←)" aria-label="Previous chapter">${icon("ArrowLeft", 20)}</button>
      <button id="next" title="Next chapter (→)" aria-label="Next chapter">${icon("ArrowRight", 20)}</button>
      <button id="expand" hidden></button>
    </div>
  </div>
    </div></section>
  </main>
  <dialog aria-label="RepoCortex walkthrough">
    <div>RepoCortex walkthrough<button aria-label="Close walkthrough" autofocus>${icon("X", 22)}</button></div>
    <video controls playsinline preload="none" aria-label="RepoCortex walkthrough">
      <track kind="captions" srclang="en" label="English" default>
    </video>
    <p hidden>Playback unavailable. <a href="${film}" download>Download the video</a> or <a href="${captions}">read the captions</a>.</p>
  </dialog>`;

const main = $("presentation");
const dialog = document.querySelector("dialog")!;
const video = document.querySelector("video")!;
const canvas = document.createElement("canvas");
canvas.setAttribute("aria-hidden", "true");
const back = $("back") as HTMLButtonElement;
const next = $("next") as HTMLButtonElement;
const expand = $("expand");
document.querySelector<HTMLAnchorElement>(".skip")!.onclick = (event) => {
  event.preventDefault();
  main.focus();
};
let chapter = 0;
let attempt = 0;
let showGit = true;
let project = 0;
const replayActions = [
  "Restore key table",
  "Restore decoder",
  "See the lesson",
];

function intro() {
  return `<button class="cortex" data-slide="1" aria-label="Explore how ${producer} connects to ${wire} and ${keys}">
    <svg viewBox="0 0 900 780" aria-hidden="true">
      <defs><filter id="blur" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="7"/></filter></defs>
      <g fill="none" stroke="currentColor">
        <path id="routes" d="M341 332 Q430 170 604 233 M341 332 Q316 544 548 542" />
        <use href="#routes" stroke-width="8" filter="url(#blur)"/>
        <use href="#routes" stroke="white" stroke-width="2.5" class="signal"/>
        <path d="M341 332 274 265H198 M604 233 653 184H711 M548 542 606 600H675" stroke-width="1.6"/>
      </g>
    </svg>
    ${[
      [341, 332],
      [604, 233],
      [548, 542],
    ]
      .map(([x, y]) => `<i style="left:${x / 9}%;top:${y / 7.8}%"></i>`)
      .join("")}
    ${[producer, wire, keys].map((file, i) => `<span class="tag tag${i}">${icon("FileCode2", 16)}${file}</span>`).join("")}
  </button>`;
}

function evidence() {
  return `<div class="panel">
    <div class="panelTop">${icon("GitBranch", 18)} relatedb / relate <span>${trace.parent.slice(0, 8)}</span></div>
    <div class="inner">
      <div class="switch" aria-label="Relationship source" role="group">
        <button data-git="off" aria-pressed="${!showGit}">Code only</button>
        <button data-git="on" aria-pressed="${showGit}">${icon("GitBranch")}With Git</button>
      </div>
      <div class="tree">
        <strong>${icon("FileCode2", 20)}${producer}</strong>
        ${trace.picks.map(({ file, commits }) => `<div class="partner ${showGit ? "" : "off"}"><code>${base(file)}</code><span>${showGit ? commits + " joint commits" : "No direct link"}</span></div>`).join("")}
      </div>
      <p>${showGit ? "Both files topped the list of suggestions from Git history." : "Neither file imports or calls the producer directly."}</p>
    </div>
  </div>`;
}

const attempts = [
  [
    "Neither edit",
    "Build failed",
    trace.control + " · expected 3 entries, found 4",
    "The producer added a fourth route. The key table still expected three.",
  ],
  [
    "Key table only",
    "Decoder failed",
    trace.partial,
    "The build passed, but the decoder rejected the new route at runtime.",
  ],
  [
    "Both edits",
    "Both checks passed",
    trace.passed[0],
    "The decoder and Relate’s upstream PROFILE integration test both passed.",
  ],
];
function results() {
  const [, title, output, detail] = attempts[attempt];
  const passed = attempt === 2;
  return `<div class="panel">
    <div class="panelTop">${icon("Terminal", 18)} Cargo <span>Recorded results</span></div>
    <div class="inner">
      <div class="switch" role="group" aria-label="Edits restored">${attempts.map(([label], i) => `<button data-attempt="${i}" aria-pressed="${i === attempt}">${label}</button>`).join("")}</div>
      <div class="outcome">
        <strong class="${passed ? "" : "failed"}">${icon(passed ? "Check" : "X", 25)}${title}</strong>
        <code>${esc(output)}</code><p>${detail}</p>
      </div>
    </div></div>`;
}

function memory() {
  return `<div class="panel">
    <div class="panelTop">${icon("Database", 18)} Agent recall <span>Recorded MCP query</span></div>
    <div class="inner">
      <strong>${icon("FileCode2", 20)}${producer}</strong>
      <div class="oldNote"><span>Original</span><s>Check the PROFILE key count.</s></div>
      <blockquote>${esc(trace.lesson)}</blockquote>
      <div class="rank">${icon("Check", 18)} Re-indexed · Recall #${trace.recallRank}</div>
    </div></div>`;
}

// Small, pinned summary of docs/VALIDATION.md. The presentation test
// compares it against the parent-graph trials without downloading them here.
const benchmarks = [
  ["All projects", 477, 119, 210, 233, 247],
  ["axum", 125, 33, 49, 53, 57],
  ["httpx", 139, 59, 54, 75, 71],
  ["got", 128, 24, 56, 54, 58],
  ["cobra", 85, 3, 51, 51, 61],
] as const;
function bars() {
  const [name, total, imports, git, original, local] = benchmarks[project];
  const difference = local - original;
  const summary =
    project === 0
      ? "Local fit beat the original on three projects. On HTTPX it found four fewer files."
      : `On ${name}, local fit found ${Math.abs(difference)} ${difference > 0 ? "more" : "fewer"} files than the original model.`;
  return `<div class="barTitle">Files found in five guesses <span>${total} trials</span></div>
    ${[imports, git, original, local].map((n, i) => `<div class="bar">${["Imports only", "Git only", "Original model", "Local fit"][i]}<b>${n}</b><div><i style="width:${(n / total) * 100}%"></i></div></div>`).join("")}
    <p>${summary}</p>`;
}
function chart() {
  return `<div class="panel">
    <div class="panelTop">${icon("ChartNoAxesColumn", 18)} Validation
      <select aria-label="Held-out project" id="project">${benchmarks.map(([name], i) => `<option value="${i}" ${i === project ? "selected" : ""}>${name}</option>`).join("")}</select>
    </div>
    <div class="inner" id="bars" aria-live="polite">${bars()}</div></div>`;
}

function render() {
  const slides = [
    [
      "GitBranch",
      "Git-aware code review",
      "Catch the files<br>your agent<br><em>missed.</em>",
      "RepoCortex reads Git history to show your coding agent which files change together, even when no imports connect them.",
      "Replay a real PR",
      `<button id="watch">${icon("Play", 16)}Watch demo <small>1:50</small></button>`,
      intro,
    ],
    [
      "GitPullRequest",
      "Relate · PR #1400",
      "Two files.<br><em>No code links.</em>",
      `We held back two edits from a real pull request. Before the change, RepoCortex searched ${trace.history.toLocaleString("en-US")} earlier commits for files that changed with <code>${producer}</code>.`,
      "See what broke",
      `<a href="https://github.com/relatedb/relate/commit/${trace.change}" target="_blank" rel="noopener">View commit ${external}</a>`,
      evidence,
    ],
    [
      "Terminal",
      "Test replay · PR #1400",
      "One fix wasn’t<br><em>enough.</em>",
      `We restored the original edits from Git, first the key table in <code>${keys}</code>, then the decoder in <code>${wire}</code>. Compare the recorded runs.`,
      replayActions[attempt],
      `<a href="${trial}">Inspect replay ${external}</a>`,
      results,
    ],
    [
      "Database",
      "Agent memory",
      "The next agent<br><em>remembers.</em>",
      "We saved a review note, corrected it and rebuilt the index. A new MCP session retrieved the correction first. The original is still in the history.",
      "Check the numbers",
      `<a href="${trial}">Try the lesson ${external}</a>`,
      memory,
    ],
    [
      "ChartNoAxesColumn",
      "Validation · 4 held-out projects",
      "247 of 477<br><em>files found.</em>",
      "We hid one file per trial and gave each method five guesses. Imports alone found 119 files. The results measure file recovery, not bugs prevented.",
      "Verify the results",
      `<a href="${review}">Open review ${external}</a>`,
      chart,
    ],
  ] as const;
  const [glyph, label, title, copy, action, secondary, visual] =
    slides[chapter];
  main.classList.toggle("intro", chapter === 0);
  main.innerHTML = `
    <div class="copy">
      <div class="eyebrow">${icon(glyph, 17)}${label}</div>
      <h1>${title}</h1>
      <p>${copy}</p>
      <div class="actions">
        ${chapter === 4 ? `<a class="primary" href="${validation}">${action}${arrow}</a>` : `<button class="primary" id="advance">${action}${arrow}</button>`}
        ${secondary}
      </div>
    </div>
    <div class="visual">${visual()}</div>
  `;
  if (chapter === 0) {
    if (!canvas.parentElement) drawCortex(canvas);
    main.querySelector(".cortex")!.prepend(canvas);
    $("watch").onclick = play;
  }
  if (chapter === 4)
    $("project").onchange = (event) => {
      project = (event.target as HTMLSelectElement).selectedIndex;
      $("bars").innerHTML = bars();
    };
  document.querySelectorAll("nav button").forEach((btn, i) => {
    if (i === chapter) btn.setAttribute("aria-current", "step");
    else btn.removeAttribute("aria-current");
  });
  back.disabled = chapter === 0;
  next.disabled = chapter === chapters.length - 1;
  document.title =
    "RepoCortex · " +
    (chapter === 0
      ? "Git-aware code review for coding agents"
      : chapters[chapter]);
}

function go(i: number, focus = false) {
  if (i < 0 || i >= chapters.length || chapter === i) return;
  chapter = i;
  history.replaceState(
    null,
    "",
    i ? "#slide-" + (i + 1) : location.pathname + location.search,
  );
  render();
  if (
    focus ||
    document.activeElement === document.body ||
    (document.activeElement as HTMLButtonElement).disabled
  )
    main.focus({ preventScroll: true });
  window.scrollTo(0, 0);
}

function play() {
  if (!video.src) {
    video.querySelector("track")!.src = captions;
    video.src = film;
  }
  dialog.showModal();
  void video.play().catch(() => {
    /* Native controls remain available. */
  });
}
video.onerror = () => {
  dialog.querySelector("p")!.hidden = false;
};
dialog.onclose = () => video.pause();
dialog.querySelector("button")!.onclick = () => dialog.close();
dialog.onclick = (e) => {
  if (e.target === dialog) dialog.close();
};
function fullscreen() {
  const active = !!document.fullscreenElement;
  expand.hidden = !document.fullscreenEnabled;
  expand.setAttribute(
    "aria-label",
    (expand.title = active ? "Exit fullscreen" : "Enter fullscreen"),
  );
  expand.innerHTML = icon(active ? "Minimize" : "Maximize", 18);
}
document.onfullscreenchange = fullscreen;
expand.onclick = async () => {
  try {
    if (document.fullscreenElement) await document.exitFullscreen();
    else await document.documentElement.requestFullscreen();
  } catch {
    expand.hidden = true;
  }
};
document.addEventListener("click", (e) => {
  const button = (e.target as Element).closest("button");
  if (!button) return;
  const { slide, git, attempt: run } = button.dataset;
  if (slide !== undefined) go(+slide, main.contains(button));
  else if (button === next || button === back)
    go(chapter + (button === next ? 1 : -1));
  else if (
    git !== undefined ||
    run !== undefined ||
    (button.id === "advance" && chapter === 2 && attempt < 2)
  ) {
    if (git !== undefined) showGit = git === "on";
    else attempt = run !== undefined ? +run : attempt + 1;
    const visual = main.querySelector(".visual")!;
    visual.innerHTML = chapter === 1 ? evidence() : results();
    if (chapter === 2) $("advance").innerHTML = replayActions[attempt] + arrow;
    document.querySelector(".announcement")!.textContent =
      visual.querySelector(".tree, .outcome")!.textContent +
      " " +
      (visual.querySelector(".tree + p")?.textContent ?? "");
    if (git !== undefined || run !== undefined)
      visual
        .querySelector<HTMLButtonElement>('[aria-pressed="true"]')!
        .focus({ preventScroll: true });
  } else if (button.id === "advance") go(chapter + 1, true);
});
document.addEventListener("keydown", (e) => {
  if (
    dialog.open ||
    e.target instanceof HTMLSelectElement ||
    e.altKey ||
    e.ctrlKey ||
    e.metaKey
  )
    return;
  if (e.key === "ArrowRight" || e.key === "ArrowLeft")
    go(chapter + (e.key === "ArrowRight" ? 1 : -1), true);
});
// A vertical gesture keeps its native scroll, including on short screens.
let touch: Touch | undefined;
main.addEventListener(
  "touchstart",
  (e) => {
    touch =
      e.touches.length === 1 && !(e.target as Element).closest("select")
        ? e.touches[0]
        : undefined;
  },
  { passive: true },
);
main.addEventListener(
  "touchend",
  (e) => {
    if (!touch) return;
    const dx = e.changedTouches[0].clientX - touch.clientX;
    const dy = e.changedTouches[0].clientY - touch.clientY;
    touch = undefined;
    if (Math.abs(dx) > Math.max(60, Math.abs(dy) * 2))
      go(chapter + (dx < 0 ? 1 : -1), true);
  },
  { passive: true },
);

function fromHash() {
  const n = Number(location.hash.match(/^#slide-(\d+)$/)?.[1]);
  return n >= 1 && n <= chapters.length ? n - 1 : 0;
}
window.onhashchange = () => {
  if (location.hash === "#presentation") return;
  if (location.hash && !location.hash.startsWith("#slide-")) location.reload();
  else go(fromHash());
};
chapter = fromHash();
fullscreen();
render();
