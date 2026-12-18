import { readFileSync, realpathSync, statSync } from "node:fs";
import path from "node:path";
import {
  KazixConfigError,
  evalConfig,
  initSync,
  parseEvaluatedConfig,
  schemaVersion,
  type EvalConfigOptions,
  type KazixConfig,
} from "./core.js";
import { withHostFileReader } from "./host.js";
import { evalConfigWithHostReaderRaw, registerDefaultWasmLoader } from "./runtime.js";

registerDefaultWasmLoader(() =>
  readFileSync(new URL("./kazix_config_wasm_bg.wasm", import.meta.url)),
);

export type {
  AppConfig,
  BranchCheckConfig,
  BumpTiming,
  CascadeBump,
  CommitBump,
  CommitTypeRule,
  EvalConfigOptions,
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
} from "./core.js";
export { KazixConfigError, evalConfig, initSync, schemaVersion };

export interface LoadConfigOptions {
  readonly entry?: string;
}

function isRegularFile(targetPath: string): boolean {
  try {
    return statSync(targetPath).isFile();
  } catch {
    return false;
  }
}

function toContainedRelativePosix(canonRoot: string, canonTarget: string): string | null {
  const rel = path.relative(canonRoot, canonTarget);
  if (rel === "" || rel.startsWith("..") || path.isAbsolute(rel)) {
    return null;
  }
  return rel.split(path.sep).join("/");
}

export function loadConfig(rootDir: string, options?: LoadConfigOptions): KazixConfig {
  const entry = options?.entry ?? "kazix.pkl";

  let canonRoot: string;
  try {
    canonRoot = realpathSync(rootDir);
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    throw new KazixConfigError(`failed to resolve Pkl root ${rootDir}: ${detail}`, entry);
  }

  if (entry === "kazix.pkl") {
    if (isRegularFile(path.join(canonRoot, "kazix.json"))) {
      throw new KazixConfigError(
        `${rootDir}: kazix.json is no longer supported; migrate to kazix.pkl (Kazix evaluates kazix.pkl natively without an external pkl binary) and remove kazix.json`,
        "kazix.json",
      );
    }
    if (isRegularFile(path.join(canonRoot, ".kazix", "config.json"))) {
      throw new KazixConfigError(
        `${rootDir}: .kazix/config.json snapshots are no longer supported; Kazix evaluates kazix.pkl natively without snapshots — delete .kazix/config.json`,
        ".kazix/config.json",
      );
    }
  }

  const entryPath = path.resolve(canonRoot, entry);
  let canonEntry: string;
  try {
    canonEntry = realpathSync(entryPath);
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    throw new KazixConfigError(`failed to read ${entryPath}: ${detail}`, entry);
  }

  const normalizedEntry = toContainedRelativePosix(canonRoot, canonEntry);
  if (normalizedEntry === null) {
    throw new KazixConfigError(
      `Pkl config \`${entry}\` escapes repository root \`${rootDir}\``,
      entry,
    );
  }

  let source: string;
  try {
    source = readFileSync(canonEntry, "utf8");
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    throw new KazixConfigError(`failed to read ${entryPath}: ${detail}`, normalizedEntry);
  }

  return withHostFileReader(
    (relImport) => {
      try {
        const canonImport = realpathSync(path.resolve(canonRoot, relImport));
        if (toContainedRelativePosix(canonRoot, canonImport) === null) {
          return undefined;
        }
        return readFileSync(canonImport, "utf8");
      } catch {
        return undefined;
      }
    },
    () => {
      const rawJson = evalConfigWithHostReaderRaw(normalizedEntry, source);
      return parseEvaluatedConfig(rawJson, normalizedEntry);
    },
  );
}
