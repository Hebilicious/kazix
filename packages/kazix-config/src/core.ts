import type { KazixConfig } from "./config.js";
import { KazixConfigError } from "./error.js";
import {
  evalConfigJsonRaw,
  initSync,
  readSchemaVersion,
  type InitSyncOptions,
  type WasmInitInput,
} from "./runtime.js";

export type {
  AppConfig,
  BranchCheckConfig,
  BumpTiming,
  CascadeBump,
  CommitBump,
  CommitTypeRule,
  KazixConfig,
  NoteKind,
  PackageConfig,
  PreMajorConfig,
  PrStrategy,
  Publish,
  ReleaseConfig,
  ReleaseLanguage,
  ReleaseMode,
  ReleaseSource,
  ReleaseTemplates,
  VersionConfig,
  VersionFile,
  VersionGroupConfig,
  VersionGroupMode,
} from "./config.js";
export { KazixConfigError, initSync, type InitSyncOptions, type WasmInitInput };

export interface EvalConfigOptions {
  readonly path?: string;
  readonly files?: Readonly<Record<string, string>>;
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
    throw new KazixConfigError("invalid serialized Kazix config returned by WASM evaluator", sourceName);
  }
  return parsed;
}

export function schemaVersion(): string {
  return readSchemaVersion();
}

export function evalConfig(source: string, options?: EvalConfigOptions): KazixConfig {
  const entryPath = options?.path ?? "kazix.pkl";
  const filesJson = options?.files === undefined ? undefined : JSON.stringify(options.files);
  const rawJson = evalConfigJsonRaw(source, entryPath, filesJson);
  return parseEvaluatedConfig(rawJson, entryPath);
}
