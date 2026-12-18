import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { gzipSync } from "node:zlib";
import { KazixConfigError, evalConfig, schemaVersion } from "../dist/index.node.js";
import { loadConfig } from "../dist/node.js";

const testDir = path.dirname(fileURLToPath(import.meta.url));
const pkgDir = path.resolve(testDir, "..");
const repoRoot = path.resolve(pkgDir, "..", "..");
const distDir = path.join(pkgDir, "dist");
const tmpBaseDir = path.join(repoRoot, ".tmp");
const pkgJson = JSON.parse(readFileSync(path.join(pkgDir, "package.json"), "utf8"));

const emitSchemaBin = (() => {
  execFileSync(
    "cargo",
    [
      "build",
      "-q",
      "--manifest-path",
      path.join(repoRoot, "Cargo.toml"),
      "-p",
      "kazix-config-wasm",
      "--example",
      "emit_schema",
    ],
    { cwd: repoRoot, stdio: "inherit" },
  );
  const ext = process.platform === "win32" ? ".exe" : "";
  return path.join(repoRoot, "target", "debug", "examples", `emit_schema${ext}`);
})();

function evalNativeRust(rootDir, entryRelPath) {
  const stdout = execFileSync(emitSchemaBin, ["--eval", rootDir, entryRelPath], {
    cwd: repoRoot,
    encoding: "utf8",
  });
  return JSON.parse(stdout);
}

function withTempDir(prefix, fn) {
  mkdirSync(tmpBaseDir, { recursive: true });
  const dir = mkdtempSync(path.join(tmpBaseDir, prefix));
  try {
    return fn(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function buildTrappingTestWasmBytes() {
  const sec = (id, body) => [id, body.length, ...body];
  const vec = (items) => [items.length, ...items.flat()];
  const str = (s) => [s.length, ...Buffer.from(s, "utf8")];

  const typeSection = sec(
    1,
    vec([
      [0x60, 0, 2, 0x7f, 0x7f],
      [0x60, 6, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 4, 0x7f, 0x7f, 0x7f, 0x7f],
      [0x60, 2, 0x7f, 0x7f, 1, 0x7f],
      [0x60, 4, 0x7f, 0x7f, 0x7f, 0x7f, 1, 0x7f],
      [0x60, 3, 0x7f, 0x7f, 0x7f, 0],
    ]),
  );
  const funcSection = sec(3, vec([[0], [1], [2], [3], [4]]));
  const memorySection = sec(5, vec([[0x00, 1]]));
  const globalSection = sec(6, vec([[0x7f, 0x01, 0x41, 48, 0x0b]]));
  const exportSection = sec(
    7,
    vec([
      [...str("memory"), 0x02, 0],
      [...str("schema_version"), 0x00, 0],
      [...str("eval_config_json"), 0x00, 1],
      [...str("__wbindgen_malloc"), 0x00, 2],
      [...str("__wbindgen_realloc"), 0x00, 3],
      [...str("__wbindgen_free"), 0x00, 4],
    ]),
  );

  const body = (expr) => [expr.length + 1, 0, ...expr];
  const codeSection = sec(
    10,
    vec([
      body([
        0x41, 0x00,
        0x23, 0x00,
        0x3a, 0x00, 0x00,
        0x23, 0x00,
        0x41, 0x01,
        0x6a,
        0x24, 0x00,
        0x41, 0x00,
        0x41, 0x01,
        0x0b,
      ]),
      body([0x00, 0x0b]),
      body([0x41, 0x10, 0x0b]),
      body([0x41, 0x10, 0x0b]),
      body([0x0b]),
    ]),
  );

  return Uint8Array.from([
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
    ...typeSection,
    ...funcSection,
    ...memorySection,
    ...globalSection,
    ...exportSection,
    ...codeSection,
  ]);
}

test("schemaVersion matches package.json version", () => {
  assert.equal(schemaVersion(), pkgJson.version);
});

test("loadConfig matches native Rust serialization for kazix.pkl and all pkl/examples/*.pkl", (t) => {
  const entries = [
    "kazix.pkl",
    "pkl/examples/cargo-workspace.pkl",
    "pkl/examples/go-module.pkl",
    "pkl/examples/jsr-package.pkl",
    "pkl/examples/multi-package-npm.pkl",
    "pkl/examples/npm-extra-version-files.pkl",
    "pkl/examples/per-package-release-branches.pkl",
    "pkl/examples/python-package.pkl",
    "pkl/examples/single-release.pkl",
  ];

  const startWarm = performance.now();
  for (const entry of entries) {
    const wasmConfig = loadConfig(repoRoot, { entry });
    const nativeConfig = evalNativeRust(repoRoot, entry);
    assert.deepStrictEqual(wasmConfig, nativeConfig, `mismatch for ${entry}`);
  }
  const elapsedMs = (performance.now() - startWarm).toFixed(2);
  t.diagnostic(`evaluated ${entries.length} repo Pkl configs in ${elapsedMs}ms`);
});

test("evalConfig handles standalone source and nested virtual files with path normalization", () => {
  const config = evalConfig(
    `amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.4.0#/Kazix.pkl"
import "../shared/meta.pkl" as meta
import "./paths.pkl" as localPaths

base = meta.baseBranch

packages {
  ["app"] {
    paths { localPaths.srcGlob }
  }
}
`,
    {
      path: "./config\\kazix.pkl",
      files: {
        "./shared\\meta.pkl": 'baseBranch = "develop"\n',
        "config/paths.pkl": 'srcGlob = "src/**"\n',
      },
    },
  );

  assert.equal(config.base, "develop");
  assert.deepStrictEqual(config.packages.app?.paths, ["src/**"]);
});

test("evalConfig rejects duplicate normalized virtual keys, escaping paths, invalid templates, and network imports", () => {
  assert.throws(
    () =>
      evalConfig(
        `amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.4.0#/Kazix.pkl"
packages { ["app"] { paths { "src/**" } } }
`,
        {
          files: {
            "shared.pkl": "x = 1\n",
            "./shared.pkl": "x = 2\n",
          },
        },
      ),
    (err) => {
      assert.ok(err instanceof KazixConfigError);
      assert.ok(err instanceof Error);
      assert.equal(err.sourceName, "kazix.pkl");
      assert.match(err.message, /duplicate/i);
      return true;
    },
  );

  assert.throws(
    () =>
      evalConfig(
        `amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.4.0#/Kazix.pkl"
packages { ["app"] { paths { "src/**" } } }
`,
        { path: "../escape.pkl" },
      ),
    (err) => {
      assert.ok(err instanceof KazixConfigError);
      assert.equal(err.sourceName, "../escape.pkl");
      assert.match(err.message, /escapes repository root/i);
      return true;
    },
  );

  assert.throws(
    () =>
      evalConfig(
        `amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.4.0#/Kazix.pkl"
packages { ["app"] { paths { "src/**" } } }
release {
  templates {
    prTitle = "{{ unknown_helper }}"
  }
}
`,
      ),
    (err) => {
      assert.ok(err instanceof KazixConfigError);
      assert.match(err.message, /template|unknown_helper/i);
      return true;
    },
  );

  assert.throws(
    () =>
      evalConfig(
        `amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.4.0#/Kazix.pkl"
import "https://example.invalid/remote.pkl" as remote
packages { ["app"] { paths { remote.glob } } }
`,
      ),
    (err) => {
      assert.ok(err instanceof KazixConfigError);
      return true;
    },
  );
});

function buildFailingStartWasmBytes() {
  const sec = (id, body) => [id, body.length, ...body];
  const vec = (items) => [items.length, ...items.flat()];
  const str = (s) => [s.length, ...Buffer.from(s, "utf8")];
  const body = (expr) => [expr.length + 1, 0, ...expr];

  return Uint8Array.from([
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
    ...sec(1, vec([[0x60, 0, 0]])),
    ...sec(3, vec([[0]])),
    ...sec(7, vec([[...str("__wbindgen_start"), 0x00, 0]])),
    ...sec(10, vec([body([0x00, 0x0b])])),
  ]);
}

test("runtime replaces a trapped WASM instance and recovers from a failed reinitialization", () => {
  const indexUrl = pathToFileURL(path.join(distDir, "index.js")).href;
  const wasmBytes = Array.from(buildTrappingTestWasmBytes());
  const failingStartBytes = Array.from(buildFailingStartWasmBytes());

  const stdout = execFileSync(
    process.execPath,
    [
      "--input-type=module",
      "-e",
      `
import assert from "node:assert/strict";
import { KazixConfigError, evalConfig, initSync, schemaVersion } from ${JSON.stringify(indexUrl)};

const bytes = Uint8Array.from(${JSON.stringify(wasmBytes)});
initSync({ module: new WebAssembly.Module(bytes) });

const first = schemaVersion();
const second = schemaVersion();

let trappedCauseIsRuntimeError = false;
assert.throws(
  () => evalConfig("packages {}"),
  (err) => {
    assert.ok(err instanceof KazixConfigError);
    trappedCauseIsRuntimeError = err.cause instanceof WebAssembly.RuntimeError;
    return true;
  },
);

const afterTrap = schemaVersion();

const badStartBytes = Uint8Array.from(${JSON.stringify(failingStartBytes)});
assert.throws(
  () => initSync({ module: new WebAssembly.Module(badStartBytes) }),
  (err) => err instanceof WebAssembly.RuntimeError,
);

const afterFailedReinit = schemaVersion();
console.log(JSON.stringify({ first, second, trappedCauseIsRuntimeError, afterTrap, afterFailedReinit }));
`,
    ],
    { encoding: "utf8" },
  );

  const result = JSON.parse(stdout);
  assert.equal(result.first, "0");
  assert.equal(result.second, "1");
  assert.equal(result.trappedCauseIsRuntimeError, true);
  assert.equal(result.afterTrap, "0");
  assert.equal(result.afterFailedReinit, "0");
});

test("loadConfig resolves triple-dot ancestor imports and dot-dot-prefixed directory names identically to native Rust", () => {
  withTempDir("kazix-config-imports-", (root) => {
    mkdirSync(path.join(root, "shared"), { recursive: true });
    mkdirSync(path.join(root, "..shared"), { recursive: true });
    mkdirSync(path.join(root, "packages", "web"), { recursive: true });

    writeFileSync(
      path.join(root, "shared", "defaults.pkl"),
      'defaultBase = "trunk"\n',
      "utf8",
    );
    writeFileSync(
      path.join(root, "..shared", "paths.pkl"),
      'webGlob = "packages/web/**"\n',
      "utf8",
    );
    writeFileSync(
      path.join(root, "packages", "web", "kazix.pkl"),
      `amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.4.0#/Kazix.pkl"
import ".../shared/defaults.pkl" as defaults
import "../../..shared/paths.pkl" as sharedPaths

base = defaults.defaultBase

packages {
  ["web"] {
    paths { sharedPaths.webGlob }
  }
}
`,
      "utf8",
    );

    const wasmConfig = loadConfig(root, { entry: "packages/web/kazix.pkl" });
    const nativeConfig = evalNativeRust(root, "packages/web/kazix.pkl");
    assert.deepStrictEqual(wasmConfig, nativeConfig);
    assert.equal(wasmConfig.base, "trunk");
    assert.deepStrictEqual(wasmConfig.packages.web?.paths, ["packages/web/**"]);
  });
});

test("loadConfig refuses symlink escapes, invalid UTF-8, retired json configs (including ./kazix.pkl), and missing entries", () => {
  withTempDir("kazix-config-sec-", (outer) => {
    const repo = path.join(outer, "repo");
    mkdirSync(repo, { recursive: true });
    const secretFile = path.join(outer, "secret.pkl");
    writeFileSync(secretFile, 'leaked = "nope"\n', "utf8");

    symlinkSync(secretFile, path.join(repo, "escape-import.pkl"));
    writeFileSync(
      path.join(repo, "kazix.pkl"),
      `amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.4.0#/Kazix.pkl"
import "./escape-import.pkl" as leaked
packages { ["app"] { paths { leaked.leaked } } }
`,
      "utf8",
    );

    assert.throws(
      () => loadConfig(repo),
      (err) => err instanceof KazixConfigError,
    );

    symlinkSync(secretFile, path.join(repo, "escape-entry.pkl"));
    assert.throws(
      () => loadConfig(repo, { entry: "escape-entry.pkl" }),
      (err) => {
        assert.ok(err instanceof KazixConfigError);
        assert.match(err.message, /escapes repository root/i);
        return true;
      },
    );

    writeFileSync(
      path.join(repo, "bad-utf8-entry.pkl"),
      Buffer.concat([
        Buffer.from(
          'amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.4.0#/Kazix.pkl"\nbase = "',
        ),
        Buffer.from([0xff, 0xfe]),
        Buffer.from('"\npackages { ["app"] { paths { "src/**" } } }\n'),
      ]),
    );
    assert.throws(
      () => loadConfig(repo, { entry: "bad-utf8-entry.pkl" }),
      (err) => err instanceof KazixConfigError && err.sourceName === "bad-utf8-entry.pkl",
    );

    writeFileSync(
      path.join(repo, "bad-utf8-import.pkl"),
      Buffer.concat([Buffer.from('label = "'), Buffer.from([0xff, 0xfe]), Buffer.from('"\n')]),
    );
    writeFileSync(
      path.join(repo, "uses-bad-utf8.pkl"),
      `amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.4.0#/Kazix.pkl"
import "./bad-utf8-import.pkl" as bad
base = bad.label
packages { ["app"] { paths { "src/**" } } }
`,
      "utf8",
    );
    assert.throws(
      () => loadConfig(repo, { entry: "uses-bad-utf8.pkl" }),
      (err) => err instanceof KazixConfigError,
    );

    assert.throws(
      () => loadConfig(repo, { entry: "does-not-exist.pkl" }),
      (err) => err instanceof KazixConfigError && err.sourceName === "does-not-exist.pkl",
    );

    writeFileSync(path.join(repo, "kazix.json"), "{}\n", "utf8");
    for (const entry of ["kazix.pkl", "./kazix.pkl"]) {
      assert.throws(
        () => loadConfig(repo, { entry }),
        (err) => {
          assert.ok(err instanceof KazixConfigError);
          assert.equal(err.sourceName, "kazix.json");
          assert.match(err.message, /no longer supported/i);
          return true;
        },
      );
    }

    rmSync(path.join(repo, "kazix.json"));
    mkdirSync(path.join(repo, ".kazix"), { recursive: true });
    writeFileSync(path.join(repo, ".kazix", "config.json"), "{}\n", "utf8");
    for (const entry of ["kazix.pkl", "./kazix.pkl"]) {
      assert.throws(
        () => loadConfig(repo, { entry }),
        (err) => {
          assert.ok(err instanceof KazixConfigError);
          assert.equal(err.sourceName, ".kazix/config.json");
          assert.match(err.message, /no longer supported/i);
          return true;
        },
      );
    }
  });
});

test("pure default entrypoint resolves zero node: modules at runtime and supports precompiled WebAssembly.Module initSync", () => {
  const indexUrl = pathToFileURL(path.join(distDir, "index.js")).href;
  const wasmPath = path.join(distDir, "kazix_config_wasm_bg.wasm");
  const kazixPklPath = path.join(repoRoot, "kazix.pkl");

  const stdout = execFileSync(
    process.execPath,
    [
      "--input-type=module",
      "-e",
      `
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import moduleApi from "node:module";

const wasmBytes = readFileSync(${JSON.stringify(wasmPath)});
const kazixPkl = readFileSync(${JSON.stringify(kazixPklPath)}, "utf8");

moduleApi.registerHooks({
  resolve(specifier, context, nextResolve) {
    if (specifier.startsWith("node:")) {
      throw new Error(\`pure entry must not import \${specifier} (from \${context.parentURL})\`);
    }
    return nextResolve(specifier, context);
  },
});

const { KazixConfigError, evalConfig, initSync } = await import(${JSON.stringify(indexUrl)});

assert.throws(() => evalConfig('base = "main"'), (err) => err instanceof KazixConfigError);

const compiled = new WebAssembly.Module(wasmBytes);
initSync({ module: compiled });
const cfg = evalConfig(kazixPkl);
console.log(JSON.stringify(cfg));
`,
    ],
    { encoding: "utf8" },
  );

  assert.deepStrictEqual(JSON.parse(stdout), evalNativeRust(repoRoot, "kazix.pkl"));
});

test("packed npm tarball works via root-only ESM, root-only CJS, /node subpath, and TypeScript declarations", (t) => {
  withTempDir("kazix-config-pack-", (tmp) => {
    const tgzName = execFileSync("npm", ["pack", "--pack-destination", tmp, "--silent"], {
      cwd: pkgDir,
      encoding: "utf8",
    })
      .trim()
      .split(/\r?\n/)
      .at(-1);
    assert.ok(tgzName, "npm pack did not output a tarball name");

    const tgzPath = path.join(tmp, tgzName);
    const consumerDir = path.join(tmp, "consumer");
    const installedPkgDir = path.join(consumerDir, "node_modules", "@kazix", "config");
    mkdirSync(installedPkgDir, { recursive: true });
    execFileSync("tar", ["-xzf", tgzPath, "--strip-components=1", "-C", installedPkgDir]);

    const tgzBytes = readFileSync(tgzPath).byteLength;
    t.diagnostic(`packed npm tarball: ${(tgzBytes / 1024).toFixed(1)} KiB`);

    const rootEsmOut = execFileSync(
      process.execPath,
      [
        "--input-type=module",
        "-e",
        `
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { evalConfig, schemaVersion } from "@kazix/config";
const t0 = performance.now();
const cfg = evalConfig(readFileSync(${JSON.stringify(path.join(repoRoot, "kazix.pkl"))}, "utf8"));
const coldMs = performance.now() - t0;
const t1 = performance.now();
const cfg2 = evalConfig('amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.4.0#/Kazix.pkl"\\npackages { ["a"] { paths { "a/**" } } }');
const warmMs = performance.now() - t1;
assert.equal(cfg2.packages.a.paths[0], "a/**");
console.log(JSON.stringify({ version: schemaVersion(), cfg, coldMs, warmMs }));
`,
      ],
      { cwd: consumerDir, encoding: "utf8" },
    );

    const parsedRootEsm = JSON.parse(rootEsmOut);
    const nativeKazix = evalNativeRust(repoRoot, "kazix.pkl");
    assert.equal(parsedRootEsm.version, pkgJson.version);
    assert.deepStrictEqual(parsedRootEsm.cfg, nativeKazix);
    t.diagnostic(
      `root-only cold init+eval: ${parsedRootEsm.coldMs.toFixed(1)}ms, warm eval: ${parsedRootEsm.warmMs.toFixed(1)}ms`,
    );

    const rootCjsOut = execFileSync(
      process.execPath,
      [
        "-e",
        `
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const rootPkg = require("@kazix/config");
const cfg = rootPkg.evalConfig(readFileSync(${JSON.stringify(path.join(repoRoot, "kazix.pkl"))}, "utf8"));
assert.equal(rootPkg.schemaVersion(), ${JSON.stringify(pkgJson.version)});
console.log(JSON.stringify(cfg));
`,
      ],
      { cwd: consumerDir, encoding: "utf8" },
    );
    assert.deepStrictEqual(JSON.parse(rootCjsOut), nativeKazix);

    const nodeCjsOut = execFileSync(
      process.execPath,
      [
        "-e",
        `
const { loadConfig } = require("@kazix/config/node");
console.log(JSON.stringify(loadConfig(${JSON.stringify(repoRoot)})));
`,
      ],
      { cwd: consumerDir, encoding: "utf8" },
    );
    assert.deepStrictEqual(JSON.parse(nodeCjsOut), nativeKazix);

    writeFileSync(
      path.join(consumerDir, "package.json"),
      JSON.stringify({ name: "consumer", type: "module" }),
      "utf8",
    );
    writeFileSync(
      path.join(consumerDir, "tsconfig.json"),
      JSON.stringify({
        compilerOptions: {
          target: "ES2022",
          module: "NodeNext",
          moduleResolution: "NodeNext",
          strict: true,
          noEmit: true,
        },
        include: ["consumer.ts"],
      }),
      "utf8",
    );
    writeFileSync(
      path.join(consumerDir, "consumer.ts"),
      `import {
  KazixConfigError,
  evalConfig,
  initSync,
  schemaVersion,
  type InitSyncOptions,
  type KazixConfig,
  type WasmInitInput,
} from "@kazix/config";
import { loadConfig } from "@kazix/config/node";

declare const compiled: WebAssembly.Module;
declare const rawBytes: Uint8Array;

const opts: InitSyncOptions = { module: compiled };
const direct: WasmInitInput = rawBytes;
initSync(opts);
initSync(direct);

const fromSource: KazixConfig = evalConfig('packages {}', { path: "kazix.pkl", files: {} });
const fromDisk: KazixConfig = loadConfig(".", { entry: "kazix.pkl" });
const ver: string = schemaVersion();
const err: Error = new KazixConfigError(ver, fromSource.base + fromDisk.base);
void err;
`,
      "utf8",
    );
    const tscBin = path.join(pkgDir, "node_modules", ".bin", "tsc");
    execFileSync(tscBin, ["--noEmit", "-p", path.join(consumerDir, "tsconfig.json")], {
      cwd: consumerDir,
      stdio: "pipe",
    });
  });
});

test("optimized WASM artifact stays within size budget", (t) => {
  const wasmBytes = readFileSync(path.join(distDir, "kazix_config_wasm_bg.wasm"));
  const gzipped = gzipSync(wasmBytes, { level: 9 });
  const rawMiB = wasmBytes.byteLength / (1024 * 1024);
  const gzMiB = gzipped.byteLength / (1024 * 1024);
  t.diagnostic(
    `kazix_config_wasm_bg.wasm: ${rawMiB.toFixed(2)} MiB raw (${wasmBytes.byteLength} B), ${gzMiB.toFixed(2)} MiB gzipped (${gzipped.byteLength} B)`,
  );
  assert.ok(
    wasmBytes.byteLength <= 3.5 * 1024 * 1024,
    `raw .wasm exceeded 3.5 MiB budget: ${rawMiB.toFixed(2)} MiB`,
  );
  assert.ok(
    gzipped.byteLength <= 1.5 * 1024 * 1024,
    `gzipped .wasm exceeded 1.5 MiB budget: ${gzMiB.toFixed(2)} MiB`,
  );
});
