// Browser port of src/embed.rs: the same deterministic 256-dim code-aware
// embedder (identifier tokenization + synonyms + char 3-grams + signed FNV-1a
// feature hashing), so semantic recall runs fully client-side against the
// FLOAT32 vectors exported from data/relate-repo.rl.

export const DIM = 256;

const STOP = new Set([
  "the", "a", "an", "and", "or", "of", "to", "in", "on", "for", "is", "are", "be", "it", "this",
  "that", "with", "as", "at", "by", "from", "fn", "pub", "self", "mut", "let", "impl", "use",
  "crate", "super", "return", "if", "else", "when", "into", "not", "we", "do", "does", "can",
  "should", "must", "will", "its", "was", "has", "have", "how", "what", "why", "which", "where",
]);

const SYNONYMS: [string, string][] = [
  ["fsync", "durability"], ["sync", "durability"], ["durable", "durability"], ["wal", "log"],
  ["journal", "log"], ["tx", "transaction"], ["txn", "transaction"], ["commit", "transaction"],
  ["rollback", "transaction"], ["mvcc", "isolation"], ["snapshot", "isolation"],
  ["conflict", "isolation"], ["lock", "concurrency"], ["mutex", "concurrency"],
  ["thread", "concurrency"], ["parallel", "concurrency"], ["race", "concurrency"],
  ["parse", "parser"], ["parsing", "parser"], ["lexer", "parser"], ["grammar", "parser"],
  ["plan", "planner"], ["planning", "planner"], ["optimizer", "planner"], ["exec", "executor"],
  ["execute", "executor"], ["execution", "executor"], ["wasm", "browser"], ["wasm32", "browser"],
  ["memory", "allocation"], ["alloc", "allocation"], ["oom", "allocation"], ["heap", "allocation"],
  ["checkpoint", "persistence"], ["parquet", "persistence"], ["storage", "persistence"],
  ["disk", "persistence"], ["vector", "embedding"], ["knn", "embedding"],
  ["similarity", "embedding"], ["panic", "crash"], ["unwrap", "crash"], ["err", "error"],
  ["errors", "error"], ["bug", "error"], ["fail", "error"], ["failure", "error"],
  ["bolt", "protocol"], ["http", "protocol"], ["mcp", "protocol"], ["test", "testing"],
  ["tests", "testing"], ["flaky", "testing"],
];

const isLower = (c: string) => c !== c.toUpperCase() && c === c.toLowerCase();
const isUpper = (c: string) => c !== c.toLowerCase() && c === c.toUpperCase();
const isAlpha = (c: string) => /\p{L}/u.test(c);
const isDigit = (c: string) => c >= "0" && c <= "9";

export function tokenize(text: string): string[] {
  const out: string[] = [];
  for (const raw of text.split(/[^\p{L}\p{N}]/u)) {
    if (!raw) continue;
    const chars = Array.from(raw);
    let cur = "";
    for (let i = 0; i < chars.length; i++) {
      const c = chars[i];
      let boundary = false;
      if (i > 0) {
        const p = chars[i - 1];
        boundary =
          (isLower(p) && isUpper(c)) ||
          (isAlpha(p) && isDigit(c)) ||
          (isDigit(p) && isAlpha(c)) ||
          (isUpper(p) && isUpper(c) && i + 1 < chars.length && isLower(chars[i + 1]));
      }
      if (boundary && cur) {
        out.push(cur.toLowerCase());
        cur = "";
      }
      cur += c;
    }
    if (cur) out.push(cur.toLowerCase());
  }
  const enc = new TextEncoder();
  return out.filter((t) => enc.encode(t).length > 1 && !STOP.has(t));
}

const M64 = (1n << 64n) - 1n;
const enc = new TextEncoder();

function fnv1a(s: string): bigint {
  let h = 0xcbf29ce484222325n;
  for (const b of enc.encode(s)) {
    h ^= BigInt(b);
    h = (h * 0x100000001b3n) & M64;
  }
  h ^= h >> 30n;
  h = (h * 0xbf58476d1ce4e5b9n) & M64;
  h ^= h >> 27n;
  h = (h * 0x94d049bb133111ebn) & M64;
  return h ^ (h >> 31n);
}

function addFeature(v: Float32Array, feature: string, weight: number) {
  const h = fnv1a(feature);
  const idx = Number(h % BigInt(DIM));
  const sign = (h >> 63n) & 1n ? -1 : 1;
  v[idx] = Math.fround(v[idx] + Math.fround(sign * weight));
}

export function embed(text: string): number[] {
  const tokens = tokenize(text);
  const baseLen = tokens.length;
  const extra: string[] = [];
  for (const t of tokens) for (const [k, v] of SYNONYMS) if (t === k) extra.push(v);
  tokens.push(...extra);
  const tf = new Map<string, number>();
  for (const t of tokens) tf.set(t, (tf.get(t) ?? 0) + 1);
  const v = new Float32Array(DIM);
  for (const tok of [...tf.keys()].sort()) {
    const w = Math.fround(1 + Math.fround(Math.log(tf.get(tok)!)));
    addFeature(v, `w:${tok}`, w);
    const padded = Array.from(`^${tok}$`);
    if (padded.length >= 3) {
      const grams = padded.length - 2;
      const gw = Math.fround(Math.fround(0.6 * w) / Math.fround(Math.sqrt(grams)));
      for (let i = 0; i < grams; i++) addFeature(v, `c:${padded.slice(i, i + 3).join("")}`, gw);
    }
  }
  for (let i = 0; i + 1 < baseLen; i++) addFeature(v, `b:${tokens[i]}_${tokens[i + 1]}`, 0.5);
  let norm = 0;
  for (const x of v) norm = Math.fround(norm + Math.fround(x * x));
  norm = Math.fround(Math.sqrt(norm));
  if (norm <= 1.1920929e-7) {
    const out = new Array(DIM).fill(0);
    out[0] = 1;
    return out;
  }
  return Array.from(v, (x) => Math.fround(x / norm));
}

export function cosine(a: ArrayLike<number>, b: ArrayLike<number>): number {
  let s = 0;
  for (let i = 0; i < a.length; i++) s += a[i] * b[i];
  return s;
}
