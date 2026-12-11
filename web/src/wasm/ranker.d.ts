/* tslint:disable */
/* eslint-disable */

export class Ranker {
    free(): void;
    [Symbol.dispose](): void;
    diagnose(picks: string, failed: string): string;
    junit(before: string, after?: string | null): string;
    local(paths: string): string;
    constructor(input: string);
    replay(commit: number, hidden: number): string;
    review(paths: string): string;
}

/**
 * Same hook envelope and MCP result as the native transports.
 */
export function agent_payloads(input: string): string;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_ranker_free: (a: number, b: number) => void;
    readonly agent_payloads: (a: number, b: number, c: number) => void;
    readonly ranker_diagnose: (a: number, b: number, c: number, d: number, e: number, f: number) => void;
    readonly ranker_junit: (a: number, b: number, c: number, d: number, e: number, f: number) => void;
    readonly ranker_local: (a: number, b: number, c: number, d: number) => void;
    readonly ranker_new: (a: number, b: number, c: number) => void;
    readonly ranker_replay: (a: number, b: number, c: number, d: number) => void;
    readonly ranker_review: (a: number, b: number, c: number, d: number) => void;
    readonly __wbindgen_add_to_stack_pointer: (a: number) => number;
    readonly __wbindgen_export: (a: number, b: number) => number;
    readonly __wbindgen_export2: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_export3: (a: number, b: number, c: number) => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
