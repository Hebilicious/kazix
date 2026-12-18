import { readFileSync } from "node:fs";
import { registerDefaultWasmLoader } from "./runtime.js";

registerDefaultWasmLoader(() =>
  readFileSync(new URL("./kazix_config_wasm_bg.wasm", import.meta.url)),
);

export {
  KazixConfigError,
  evalConfig,
  initSync,
  schemaVersion,
  type AppConfig,
  type BranchCheckConfig,
  type BumpTiming,
  type CascadeBump,
  type CommitBump,
  type CommitTypeRule,
  type EvalConfigOptions,
  type KazixConfig,
  type NoteKind,
  type PackageConfig,
  type PreMajorConfig,
  type PrStrategy,
  type Publish,
  type ReleaseConfig,
  type ReleaseLanguage,
  type ReleaseMode,
  type ReleaseSource,
  type ReleaseTemplates,
  type VersionConfig,
  type VersionFile,
  type VersionGroupConfig,
  type VersionGroupMode,
} from "./core.js";
