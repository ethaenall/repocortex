// Run only in an explicit trusted checkout. Keep library logging off the
// results channel. No dependencies or lifecycle scripts are installed.
import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { resolve } from "node:path";
import { read } from "../src/witness.ts";

const { module, name, inputs } = JSON.parse(readFileSync(0, "utf8"));
const fn = (await import(pathToFileURL(resolve(module)).href))[name];
if (typeof fn !== "function" || fn.constructor.name === "AsyncFunction")
  throw Error("Expected a synchronous export");
writeFileSync(3, JSON.stringify(inputs.map((x) => read(fn, x))));
