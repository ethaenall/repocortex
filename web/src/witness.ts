// Shared, deterministic input generator. The later revision is never an input.
import { RelateDb } from "@relate/relate-wasm";
import { parseEnvelope } from "@relate/relate-wasm/envelope.js";

export type Example = { value: string; line: number };
export type Gap = { left: string; right: string };
export type Probe = Gap & { input: string; from: Example; to: Example };
export type Output = string | boolean | number | null;
export type Reading = { value: Output } | { error: true };

export const missing = `MATCH (x:Example)-[l:SUPPLIES]->(a:Kind),
      (y:Example)-[r:SUPPLIES]->(b:Kind)
WHERE a.name <> b.name
  AND NOT EXISTS { MATCH (a)-[:NEXT]->(b) }
RETURN a.name AS left, b.name AS right,
       x.id AS first, y.id AS second,
       l.ch AS prefix, r.ch AS suffix,
       l.seq AS i, r.seq AS j
ORDER BY left, right, i, j`;

const classify = (c: string) =>
  /\p{Nd}/u.test(c)
    ? "digit"
    : /\p{Ll}/u.test(c)
      ? "lowercase"
      : /\p{Lu}/u.test(c)
        ? "uppercase"
        : /\p{L}/u.test(c)
          ? "letter"
          : /\s/u.test(c)
            ? "space"
            : /[-_.]/.test(c)
              ? "separator"
              : "symbol";

export function plan(examples: Example[]) {
  const letters = new Map<string, Map<string, Example>>();
  const transitions = new Map<string, { left: string; right: string }>();
  const originals = new Set<string>();
  for (const example of examples) {
    originals.add(example.value);
    let prev = "";
    for (const ch of example.value) {
      const kind = classify(ch);
      if (!letters.has(kind)) letters.set(kind, new Map());
      const chars = letters.get(kind)!;
      if (chars.size < 12 && !chars.has(ch)) chars.set(ch, example);
      if (prev && prev !== kind)
        transitions.set(prev + " " + kind, { left: prev, right: kind });
      prev = kind;
    }
  }
  if (letters.size < 2)
    throw Error("Need examples with at least two character classes.");
  const db = new RelateDb();
  function query(sql: string, params: object = {}) {
    const env = parseEnvelope(db.execute(sql, JSON.stringify(params)));
    if (env.error !== null) throw Error(env.error);
    return env.rows as (Gap & {
      first: number;
      second: number;
      prefix: string;
      suffix: string;
    })[];
  }
  const kinds = [...letters.keys()].sort();
  try {
    query("UNWIND $kinds AS k CREATE (:Kind {name:k})", { kinds });
    query(
      "UNWIND $rows AS r MATCH (a:Kind {name:r.left}), (b:Kind {name:r.right}) CREATE (a)-[:NEXT]->(b)",
      { rows: [...transitions.values()] },
    );
    const ids = new Map(examples.map((e, i) => [e, i]));
    const rows = [...letters].flatMap(([kind, m]) =>
      [...m].map(([ch, e], seq) => ({ kind, ch, seq, id: ids.get(e)! })),
    );
    query("UNWIND $ids AS n CREATE (:Example {id:n})", {
      ids: [...new Set(rows.map((r) => r.id))],
    });
    query(
      "UNWIND $rows AS r MATCH (x:Example {id:r.id}), (k:Kind {name:r.kind}) CREATE (x)-[:SUPPLIES {ch:r.ch,seq:r.seq}]->(k)",
      { rows },
    );
    const probes: Probe[] = [];
    const absent = new Map<string, Gap>();
    for (const { left, right, first, second, prefix, suffix } of query(
      missing,
    )) {
      const input = prefix + suffix;
      absent.set(left + " " + right, { left, right });
      if (!originals.has(input))
        probes.push({
          input,
          left,
          right,
          from: examples[first],
          to: examples[second],
        });
    }
    const gaps = [...absent.values()];
    if (gaps.length + transitions.size !== kinds.length * (kinds.length - 1))
      throw Error("Transition graph is incomplete");
    // Include every proper subsequence to distinguish a boundary effect
    // from an output change that already affects a single character.
    const inputs = [
      "",
      ...[...letters.values()].flatMap((group) => [...group.keys()]),
      ...probes.map((p) => p.input),
    ];
    return { kinds, gaps, probes, inputs, observed: transitions.size };
  } finally {
    db.free();
  }
}

export function read(fn: (x: string) => unknown, input: string): Reading {
  try {
    const value = fn(input);
    if (
      value === null ||
      (typeof value === "string" && value.length <= 2048) ||
      typeof value === "boolean" ||
      (typeof value === "number" &&
        Number.isFinite(value) &&
        !Object.is(value, -0))
    )
      return { value };
  } catch {
    /* exceptions are not treated as evidence */
  }
  return { error: true };
}
export function compare(
  p: ReturnType<typeof plan>,
  before: Reading[],
  after: Reading[],
) {
  if (before.length !== p.inputs.length || after.length !== before.length)
    throw Error("Incomplete execution");
  const readings = new Map(
    p.inputs.map((input, i) => [input, { a: before[i], b: after[i] }]),
  );
  const same = (input: string) => {
    const { a, b } = readings.get(input)!;
    return "value" in a && "value" in b && a.value === b.value;
  };
  const differences = [];
  let excluded = 0;
  for (const probe of p.probes) {
    const { a, b } = readings.get(probe.input)!;
    if (
      !("value" in a && "value" in b) ||
      !same("") ||
      ![...probe.input].every(same)
    ) {
      excluded++;
      continue;
    }
    if (a.value !== b.value)
      differences.push({ ...probe, before: a.value, after: b.value });
  }
  return { differences, excluded };
}
export function generate(
  module: string,
  name: string,
  input: string,
  expected: Output,
) {
  const quote = JSON.stringify;
  const path = "./" + module.split("/").map(encodeURIComponent).join("/");
  return `import test from "node:test";
import assert from "node:assert/strict";
import * as api from ${quote(path)};

test("preserves the previous output", () => {
  const transform = api[${quote(name)}];
  assert.strictEqual(transform(${quote(input)}), ${quote(expected)});
});
`;
}
