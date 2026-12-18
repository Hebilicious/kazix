import {
  eval_config_json,
  eval_config_with_host_reader,
  initSync as wasmInitSync,
  schema_version,
  type InitInput,
  type SyncInitInput,
} from "./kazix_config_wasm.js";
import { KazixConfigError, toKazixConfigError } from "./error.js";

export type WasmModuleLoader = () => InitInput;

type RuntimeState =
  | { readonly kind: "uninitialized" }
  | { readonly kind: "needs_reinit"; readonly module: InitInput }
  | { readonly kind: "ready"; readonly module: InitInput };

let state: RuntimeState = { kind: "uninitialized" };
let defaultLoader: WasmModuleLoader | null = null;

export function registerDefaultWasmLoader(loader: WasmModuleLoader): void {
  defaultLoader = loader;
}

export function initSync(input: SyncInitInput | InitInput): void {
  const moduleInput =
    typeof input === "object" && input !== null && "module" in input ? input.module : input;
  wasmInitSync({ module: moduleInput });
  state = { kind: "ready", module: moduleInput };
}

function ensureInitialized(): void {
  if (state.kind === "ready") {
    return;
  }
  if (state.kind === "needs_reinit") {
    wasmInitSync({ module: state.module });
    state = { kind: "ready", module: state.module };
    return;
  }
  if (defaultLoader === null) {
    throw new KazixConfigError(
      "@kazix/config WebAssembly module is not initialized; call initSync({ module }) with the compiled .wasm module or bytes first",
      "@kazix/config",
    );
  }
  const loaded = defaultLoader();
  wasmInitSync({ module: loaded });
  state = { kind: "ready", module: loaded };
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

export function readSchemaVersion(): string {
  return runWithTrapRecovery("@kazix/config", () => schema_version());
}

export function evalConfigJsonRaw(
  source: string,
  entryPath: string,
  filesJson?: string,
): string {
  return runWithTrapRecovery(entryPath, () =>
    eval_config_json(source, entryPath, filesJson ?? null),
  );
}

export function evalConfigWithHostReaderRaw(entryPath: string, source: string): string {
  return runWithTrapRecovery(entryPath, () => eval_config_with_host_reader(entryPath, source));
}
