import {
  createElement,
  GitBranch,
  GitCommitHorizontal,
  GitPullRequest,
  Orbit,
  Play,
  Pause,
  Plus,
  Minus,
  Scan,
  FileCode2,
  ChevronRight,
  ChevronDown,
  ArrowRight,
  ArrowLeft,
  Maximize,
  Minimize,
  Database,
  ChartNoAxesColumn,
  X,
  Search,
  Copy,
  BookOpen,
  History,
  Check,
  Download,
  ArrowUpRight,
  FlaskConical,
  Terminal,
  CodeXml,
  Upload,
  RotateCcw,
  CircleHelp,
  Shuffle,
  Link2Off,
  CircleDot,
} from "lucide";
const icons = {
  GitBranch,
  GitCommitHorizontal,
  GitPullRequest,
  Orbit,
  Play,
  Pause,
  Plus,
  Minus,
  Scan,
  FileCode2,
  ChevronRight,
  ChevronDown,
  ArrowRight,
  ArrowLeft,
  Maximize,
  Minimize,
  Database,
  ChartNoAxesColumn,
  X,
  Search,
  Copy,
  BookOpen,
  History,
  Check,
  Download,
  ArrowUpRight,
  FlaskConical,
  Terminal,
  CodeXml,
  Upload,
  RotateCcw,
  CircleHelp,
  Shuffle,
  Link2Off,
  CircleDot,
};
export function icon(name: keyof typeof icons, size = 16) {
  return createElement(icons[name], {
    width: size,
    height: size,
    "stroke-width": 1.75,
    "aria-hidden": "true",
  }).outerHTML;
}
export const $ = (id: string) => document.getElementById(id)!;
export const esc = (s: string) =>
  String(s)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
export const base = (p: string) => p.split("/").pop()!;
export const short = (p: string) =>
  /^(mod|lib|main|index)\./.test(base(p))
    ? p.split("/").slice(-2).join("/")
    : base(p);
export const num = (n: number) => n.toLocaleString("en-US");
export const plural = (n: number, s: string) =>
  num(n) + " " + s + (n === 1 ? "" : "s");
export const date = (iso: string) => esc(String(iso ?? "").slice(0, 10));
export const rank = (n: number | null) => (n ? "#" + num(n) : "Unranked");
export function fileName(p: string) {
  return `<span class="path" title="${esc(p)}">${esc(short(p))}</span>`;
}
