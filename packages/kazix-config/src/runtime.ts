import * as bg from "./kazix_config_wasm_bg.js";
import type { KazixConfig } from "./config.js";
import { KazixConfigError, toKazixConfigError } from "./error.js";

export type WasmInitInput = BufferSource | WebAssembly.Module;

export interface InitSyncOptions {
  readonly module: WasmInitInput;
}

export type WasmModuleLoader = () => WasmInitInput;

type RuntimeState =
  | { readonly kind: "uninitialized" }
  | { readonly kind: "needs_reinit"; readonly module: WebAssembly.Module }
  | { readonly kind: "ready"; readonly module: WebAssembly.Module };

let state: RuntimeState = { kind: "uninitialized" };
let defaultLoader: WasmModuleLoader | null = null;

function toCompiledModule(input: WasmInitInput): WebAssembly.Module {
  return input instanceof WebAssembly.Module ? input : new WebAssembly.Module(input);
}

function instantiate(compiled: WebAssembly.Module): void {
  const imports: WebAssembly.ModuleImports = {};
  for (const [key, value] of Object.entries(bg)) {
    if (typeof value === "function") {
      imports[key] = value;
    }
  }
  const instance = new WebAssembly.Instance(compiled, {
    "./kazix_config_wasm_bg.js": imports,
  });
  bg.__wbg_set_wasm(instance.exports);
  const start = instance.exports.__wbindgen_start;
  if (typeof start === "function") {
    start();
  }
}

export function registerDefaultWasmLoader(loader: WasmModuleLoader): void {
  defaultLoader = loader;
}

export function initSync(input: InitSyncOptions | WasmInitInput): void {
  const moduleInput =
    typeof input === "object" && input !== null && "module" in input ? input.module : input;
  const compiled = toCompiledModule(moduleInput);
  if (state.kind === "ready") {
    state = { kind: "needs_reinit", module: state.module };
  }
  instantiate(compiled);
  state = { kind: "ready", module: compiled };
}

function ensureInitialized(): void {
  if (state.kind === "ready") {
    return;
  }
  if (state.kind === "needs_reinit") {
    instantiate(state.module);
    state = { kind: "ready", module: state.module };
    return;
  }
  if (defaultLoader === null) {
    throw new KazixConfigError(
      "@kazix/config WebAssembly module is not initialized; call initSync({ module }) with the compiled .wasm module or bytes first",
      "@kazix/config",
    );
  }
  const compiled = toCompiledModule(defaultLoader());
  instantiate(compiled);
  state = { kind: "ready", module: compiled };
}

function runWithTrapRecovery<T>(sourceName: string, run: () => T): T {
  ensureInitialized();
  try {
    return run();
  } catch (error) {
    if (
      (error instanceof WebAssembly.RuntimeError || error instanceof RangeError) &&
      state.kind === "ready"
    ) {
      state = { kind: "needs_reinit", module: state.module };
    }
    throw toKazixConfigError(error, sourceName);
  }
}

function isKazixConfig(value: unknown): value is KazixConfig {
  if (typeof value !== "object" || value === null) {
    return false;
  }
  return (
    "base" in value &&
    typeof value.base === "string" &&
    "packages" in value &&
    typeof value.packages === "object" &&
    value.packages !== null
  );
}

export function parseEvaluatedConfig(rawJson: string, sourceName: string): KazixConfig {
  const parsed: unknown = JSON.parse(rawJson);
  if (!isKazixConfig(parsed)) {
    throw new KazixConfigError(
      "invalid serialized Kazix config returned by WASM evaluator",
      sourceName,
    );
  }
  return parsed;
}

export function schemaVersion(): string {
  return runWithTrapRecovery("@kazix/config", () => bg.schema_version());
}

export function evalConfigJsonRaw(
  source: string,
  entryPath: string,
  filesJson?: string,
): string {
  return runWithTrapRecovery(entryPath, () =>
    bg.eval_config_json(source, entryPath, filesJson ?? null),
  );
}

export function evalConfigWithHostReaderRaw(entryPath: string, source: string): string {
  return runWithTrapRecovery(entryPath, () => bg.eval_config_with_host_reader(entryPath, source));
}
