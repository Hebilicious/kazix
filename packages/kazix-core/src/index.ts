import type { KazixConfig } from "./config.js";
import { KazixConfigError } from "./error.js";
import {
  evalConfigJsonRaw,
  initSync,
  parseEvaluatedConfig,
  schemaVersion,
  type InitSyncOptions,
  type WasmInitInput,
} from "./runtime.js";

export type * from "./config.js";
export { KazixConfigError, initSync, schemaVersion, type InitSyncOptions, type WasmInitInput };

export interface EvalConfigOptions {
  readonly path?: string;
  readonly files?: Readonly<Record<string, string>>;
}

export function evalConfig(source: string, options?: EvalConfigOptions): KazixConfig {
  const entryPath = options?.path ?? "kazix.pkl";
  const filesJson = options?.files === undefined ? undefined : JSON.stringify(options.files);
  const rawJson = evalConfigJsonRaw(source, entryPath, filesJson);
  return parseEvaluatedConfig(rawJson, entryPath);
}
