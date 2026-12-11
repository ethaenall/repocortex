import type { Candidate, Review, Seed } from "./engine";
import { esc, short } from "./ui";

interface Point {
  x: number;
  y: number;
}
const tau = Math.PI * 2;
function arc(a: Point, b: Point, bend: number) {
  const x = (a.x + b.x) / 2 + (b.y - a.y) * bend,
    y = (a.y + b.y) / 2 - (b.x - a.x) * bend;
  return `M${a.x} ${a.y} Q${x} ${y} ${b.x} ${b.y}`;
}
function circle(p: Point, r: number, cls: string) {
  return `<circle cx="${p.x}" cy="${p.y}" r="${r}" class="${cls}"/>`;
}
function title(p: string, max: number) {
  const s = short(p);
  return esc(s.length > max ? s.slice(0, max - 2) + "…" : s);
}

// Layout only real neighbours. Use stable polar slots so toggling history
// never moves the import/call baseline or invents links to fill the frame.
export class ImpactMap {
  private observer: ResizeObserver;
  private zoom = 1;
  private dx = 0;
  private dy = 0;
  private drag?: { x: number; y: number };
  private graph: SVGSVGElement;
  private paths: string[];
  private groups = new Map<number, Set<number>>();
  private direct: number[];
  private indirect: [number, number][];
  private center: Point = { x: 0, y: 0 };
  private hidden: Candidate[];
  private changed: Set<number>;
  constructor(
    private el: HTMLElement,
    snapshot: Seed["snapshot"],
    private review: Review,
    private selected: string,
    private codeOnly: boolean,
  ) {
    this.paths = snapshot.paths;
    this.changed = new Set(review.files.map((p) => this.paths.indexOf(p)));
    this.hidden = review.hidden_partners.slice(0, 8);
    this.graph = el.querySelector("svg")!;
    const add = (a: number, b: number) => {
      if (!this.groups.has(a)) this.groups.set(a, new Set());
      this.groups.get(a)!.add(b);
    };
    for (const [a, b] of [...snapshot.imports, ...snapshot.calls]) {
      add(a, b);
      add(b, a);
    }
    const direct = new Set<number>();
    this.changed.forEach((a) =>
      this.groups.get(a)?.forEach((b) => {
        if (!this.changed.has(b)) direct.add(b);
      }),
    );
    this.direct = [...direct].slice(0, 110);
    const seen = new Set([
      ...direct,
      ...this.changed,
      ...review.hidden_partners.map((h) => this.paths.indexOf(h.file)),
    ]);
    this.indirect = [];
    for (let pass = 0; pass < 3; pass++) {
      for (const a of this.direct) {
        const b = [...(this.groups.get(a) ?? [])].find((b) => !seen.has(b));
        if (b !== undefined) {
          this.indirect.push([a, b]);
          seen.add(b);
        }
      }
    }
    this.observer = new ResizeObserver(() => this.draw());
    this.observer.observe(el);
    this.graph.onpointerdown = (e) => {
      if ((e.target as Element).closest("[data-node]")) return;
      this.drag = { x: e.clientX - this.dx, y: e.clientY - this.dy };
      this.graph.setPointerCapture(e.pointerId);
    };
    this.graph.onpointermove = (e) => {
      if (this.drag) {
        this.dx = e.clientX - this.drag.x;
        this.dy = e.clientY - this.drag.y;
        this.transform();
      }
    };
    this.graph.onlostpointercapture = () => {
      this.drag = undefined;
    };
    this.graph.onwheel = (e) => {
      if (e.ctrlKey || e.metaKey) return;
      e.preventDefault();
      this.scale(e.deltaY > 0 ? -1 : 1);
    };
    this.draw();
  }
  select(file: string, codeOnly: boolean) {
    this.selected = file;
    this.codeOnly = codeOnly;
    this.draw();
  }
  destroy() {
    this.observer.disconnect();
  }
  scale(d: number) {
    if (!d) {
      this.zoom = 1;
      this.dx = this.dy = 0;
    } else
      this.zoom = Math.min(
        2.5,
        Math.max(0.55, this.zoom * (d > 0 ? 1.18 : 1 / 1.18)),
      );
    this.transform();
  }
  transform() {
    const { x, y } = this.center;
    this.graph
      .querySelector(".scene")
      ?.setAttribute(
        "transform",
        `translate(${this.dx + x},${this.dy + y}) scale(${this.zoom}) translate(${-x},${-y})`,
      );
    this.el.querySelector(".zoom")!.textContent =
      Math.round(this.zoom * 100) + "%";
  }
  private touched: Set<string> | null = null;
  highlight(files: string[] | null) {
    this.touched = files ? new Set(files) : null;
    this.paintRevision();
  }
  private paintRevision() {
    this.graph.classList.toggle("tracing", !!this.touched);
    for (const node of this.graph.querySelectorAll<SVGElement>(
      "[data-node],[data-pick]",
    )) {
      const path =
        node.dataset.pick !== undefined
          ? this.hidden[+node.dataset.pick].file
          : this.paths[Number(node.dataset.node)];
      node.classList.toggle("touched", this.touched?.has(path) ?? false);
    }
  }
  draw() {
    const w = this.graph.clientWidth,
      h = this.graph.clientHeight;
    if (!w || !h) return;
    const c = (this.center = { x: w / 2, y: h / 2 });
    const compact = w < 540;
    const rx = Math.min(w * 0.385, h * 0.66),
      ry = Math.min(h * 0.412, w * 0.415);
    const at = (t: number, r: number) => ({
      x: c.x + Math.cos(t) * rx * r,
      y: c.y + Math.sin(t) * ry * r,
    });
    const size = Math.min(rx, ry);
    const polar = (a: number, r: number) => ({
      x: c.x + Math.cos(a) * size * r,
      y: c.y + Math.sin(a) * size * r,
    });
    let lines = "",
      dots = "",
      tags = "",
      traps = "",
      rings = "";
    const positions = new Map<number, Point>();
    const point = (i: number) => {
      const t = i * 2.3999632 + 0.35;
      return at(t, 0.34 + 0.89 * Math.sqrt(((i * 71 + 13) % 113) / 113));
    };
    this.direct.forEach((id, i) => {
      const p = point(i);
      positions.set(id, p);
      lines += `<path class="spoke" d="${arc(c, p, 0.12 + Math.sin(i) * 0.12)}"/>`;
      const r =
        (compact ? 0.68 : 1) *
        (1.8 + Math.min(4, Math.sqrt(this.groups.get(id)!.size) * 0.27));
      dots += `<g data-node="${id}"><title>${esc(this.paths[id])}</title>${circle(p, r * 3.8, "haze")}${circle(p, r, "star")}${circle(p, 9, "hit")}</g>`;
    });
    for (const [i, [a, b]] of this.indirect.entries()) {
      const from = positions.get(a)!;
      const p = {
        x: from.x + Math.cos(i * 1.7) * size * (0.13 + (0.41 * (i % 7)) / 7),
        y: from.y + Math.sin(i * 1.7) * size * (0.13 + (0.44 * (i % 5)) / 5),
      };
      lines += `<path class="twig" d="${arc(from, p, 0.23)}"/>`;
      dots += `<g data-node="${b}"><title>${esc(this.paths[b])}</title>${circle(p, 1.4 + (i % 4) * 0.38, "satellite")}${circle(p, 6, "hit")}</g>`;
    }
    for (const [a, p] of positions) {
      let n = 0;
      for (const b of this.groups.get(a) ?? [])
        if (b > a && positions.has(b) && n++ < 4)
          lines += `<path class="twig" d="${arc(p, positions.get(b)!, -0.16)}"/>`;
    }
    for (const r of [0.48, 0.82, 1.17, 1.57])
      rings += circle(c, r * size, "orbit");
    for (let i = 0; i < 120; i++) {
      const t = (i * tau) / 120,
        a = polar(t, 0.824),
        b = polar(t, i % 5 ? 0.84 : 0.865);
      rings += `<path class="tick" d="M${a.x} ${a.y}L${b.x} ${b.y}"/>`;
    }
    const label = (
      name: string,
      p: Point,
      cls: string,
      below: number,
      idx?: number,
    ) => {
      const len = Math.min(name.length, compact ? 17 : 24),
        width = len * (compact ? 6.3 : 7.25) + 20;
      const x = Math.max(width / 2 + 3, Math.min(w - width / 2 - 3, p.x));
      const y = Math.min(h - 15, Math.max(16, p.y + below));
      return `<g class="maplabel ${cls}" ${idx != null ? 'data-pick="' + idx + '"' : ""} transform="translate(${x},${y})"><rect x="${-width / 2}" y="-13" width="${width}" height="26" rx="6"/><text y="4" text-anchor="middle">${title(name, len)}</text></g>`;
    };

    if (!this.codeOnly)
      this.hidden.forEach((e, i) => {
        const chosen = e.file === this.selected;
        const a = -0.64 + (tau * i) / this.hidden.length;
        const p = at(a, [0.91, 0.91, 0.84, 0.87, 0.87][i] ?? 0.89);
        const d = arc(c, p, 0.145);
        traps += `<g data-pick="${i}" class="partner ${chosen ? "chosen" : ""}"><title>${esc(e.file)}</title>
        <path class="beam" d="${d}"/><path class="coupled" d="${d}"/>
        ${circle(p, chosen ? 55 : 32, "aura")}${circle(p, chosen ? 17 : 12, "shell")}${chosen ? circle(p, 24, "focus") : ""}${circle(p, chosen ? 8 : 6, "core")}${circle(p, 20, "hit")}</g>`;
        const offset =
          compact && Math.abs(p.y - c.y) < 24
            ? -30
            : p.y < c.y - 40
              ? chosen
                ? -44
                : -32
              : 32;
        tags += label(
          short(e.file),
          p,
          chosen ? "hot active" : "hot",
          offset,
          i,
        );
        if (chosen && !compact) {
          const mid = {
            x: (c.x + p.x) / 2 + (p.y - c.y) * 0.0725,
            y: (c.y + p.y) / 2 - (p.x - c.x) * 0.0725,
          };
          tags += label(e.commits + "×", mid, "weight", 0, i);
        }
      });
    const name =
      this.review.files.length === 1
        ? short(this.review.files[0])
        : this.review.files.length + " files";
    tags += label(name, c, "target", compact ? 34 : 48);
    this.graph.innerHTML = `<defs>${[
      ["mint", "#2df4bc"],
      ["gold", "#ff964c"],
      ["blue", "#54adff"],
    ]
      .map(
        ([id, color]) =>
          `<radialGradient id="${id}"><stop stop-color="${color}" stop-opacity=".56"/><stop offset="1" stop-color="${color}" stop-opacity="0"/></radialGradient>`,
      )
      .join("")}</defs>
      <g class="scene">${rings}<g class="links">${lines}</g><g class="neighbours">${dots}</g>${traps}
      <g class="origin" data-act="search">${circle(c, compact ? 50 : 90, "glow")}${circle(c, compact ? 20 : 32, "outline")}${circle(c, compact ? 14 : 22, "rim")}${circle(c, compact ? 8 : 13, "center")}${circle(c, compact ? 4 : 7, "nucleus")}</g>${tags}</g>`;
    this.transform();
    if (this.touched) this.paintRevision();
  }
}
