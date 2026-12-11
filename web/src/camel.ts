import current from "../fixtures/camelcase/change.js";
import { run } from "../fixtures/camelcase/suite.js";
import type { Example } from "./witness.ts";

// Tiny AVA adapter for the two assertion types in this pinned file.
// Capture examples from actual calls, independently from the CLI's AST reader.
export function suite(source: string) {
  const examples: Example[] = [];
  const lines = source.split("\n");
  let next = 0,
    assertions = 0;
  run(
    (_title, body) =>
      body({
        is(a, b) {
          if (!Object.is(a, b)) throw Error("A pinned equality failed");
          assertions++;
        },
        throws(fn, pattern) {
          try {
            fn();
          } catch (e) {
            if (e instanceof Error && pattern.test(e.message)) {
              assertions++;
              return;
            }
          }
          throw Error("A pinned exception check failed");
        },
      }),
    function (input: string, ...args: unknown[]) {
      if (typeof input === "string" && !args.length) {
        while (
          next < lines.length &&
          !lines[next].includes("camelCase('" + input + "')")
        )
          next++;
        if (next === lines.length)
          throw Error("Cannot locate a pinned assertion");
        // Two import lines were replaced by a comment and the adapter signature.
        examples.push({ value: input, line: ++next });
      }
      return Reflect.apply(current, undefined, [input, ...args]);
    },
  );
  return { assertions, examples };
}
