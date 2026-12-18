import { readFileSync, realpathSync, statSync } from "node:fs";
import path from "node:path";
import "./index.node.js";
import type { KazixConfig } from "./config.js";
import { KazixConfigError } from "./error.js";
import { withHostFileReader } from "./host.js";
import { evalConfigWithHostReaderRaw, parseEvaluatedConfig } from "./runtime.js";

export * from "./index.js";

export interface LoadConfigOptions {
  readonly entry?: string;
}

const strictUtf8Decoder = new TextDecoder("utf-8", { fatal: true });

function readUtf8Strict(filePath: string): string {
  return strictUtf8Decoder.decode(readFileSync(filePath));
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
  if (rel === "" || rel === ".." || rel.startsWith(`..${path.sep}`) || path.isAbsolute(rel)) {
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

  const entryPath = path.resolve(canonRoot, entry);
  if (toContainedRelativePosix(canonRoot, entryPath) === "kazix.pkl") {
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
    source = readUtf8Strict(canonEntry);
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
        return readUtf8Strict(canonImport);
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
