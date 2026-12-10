// Parity check: the browser embedder must match the Rust embedder
// (`repocortex embed <text>`). Run: npm run test:embed
import { embed, cosine } from "../src/embed.ts";
import { execFileSync } from "node:child_process";

const bin = process.env.REPOCORTEX_BIN ?? "../target/release/repocortex";
const cases = [
  "fsync ordering before acknowledging a commit",
  "parseWalSegment HTTPServer2 snake_case",
  "wasm trap recovery after a panic",
  "Adding an Error variant is a three-file change",
];
let worst = 1;
for (const text of cases) {
  const rust: number[] = JSON.parse(execFileSync(bin, ["embed", text], { encoding: "utf8" }));
  const ts = embed(text);
  const sim = cosine(rust, ts);
  const maxDiff = Math.max(...rust.map((x, i) => Math.abs(x - ts[i])));
  worst = Math.min(worst, sim);
  console.log(`${sim.toFixed(7)}  maxΔ=${maxDiff.toExponential(2)}  ${text}`);
}
if (worst < 0.99999) {
  console.error(`embedder parity FAILED (worst cosine ${worst})`);
  process.exit(1);
}
console.log("embedder parity OK");
