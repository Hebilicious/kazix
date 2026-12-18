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
import os from "node:os";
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
  const dir = mkdtempSync(path.join(os.tmpdir(), prefix));
  try {
    return fn(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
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

test("evalConfig stays usable after a deep recursion failure", () => {
  assert.throws(
    () =>
      evalConfig(
        `amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.4.0#/Kazix.pkl"
function loop(n: Int): String = loop(n + 1)
base = loop(0)
packages { ["app"] { paths { "src/**" } } }
`,
      ),
    (err) => err instanceof KazixConfigError,
  );

  const recovered = evalConfig(
    `amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.4.0#/Kazix.pkl"
packages { ["app"] { paths { "src/**" } } }
`,
  );
  assert.equal(recovered.base, "origin/main");
  assert.deepStrictEqual(recovered.packages.app?.paths, ["src/**"]);
});

test("loadConfig resolves triple-dot ancestor imports identically to native Rust", () => {
  withTempDir("kazix-config-tripledot-", (root) => {
    mkdirSync(path.join(root, "shared"), { recursive: true });
    mkdirSync(path.join(root, "packages", "web"), { recursive: true });

    writeFileSync(
      path.join(root, "shared", "defaults.pkl"),
      'defaultBase = "trunk"\n',
      "utf8",
    );
    writeFileSync(
      path.join(root, "packages", "web", "kazix.pkl"),
      `amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.4.0#/Kazix.pkl"
import ".../shared/defaults.pkl" as defaults

base = defaults.defaultBase

packages {
  ["web"] {
    paths { "packages/web/**" }
  }
}
`,
      "utf8",
    );

    const wasmConfig = loadConfig(root, { entry: "packages/web/kazix.pkl" });
    const nativeConfig = evalNativeRust(root, "packages/web/kazix.pkl");
    assert.deepStrictEqual(wasmConfig, nativeConfig);
    assert.equal(wasmConfig.base, "trunk");
  });
});

test("loadConfig refuses symlink escapes, retired json configs, and missing entries", () => {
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

    assert.throws(
      () => loadConfig(repo, { entry: "does-not-exist.pkl" }),
      (err) => err instanceof KazixConfigError && err.sourceName === "does-not-exist.pkl",
    );

    writeFileSync(path.join(repo, "kazix.json"), "{}\n", "utf8");
    assert.throws(
      () => loadConfig(repo),
      (err) => {
        assert.ok(err instanceof KazixConfigError);
        assert.equal(err.sourceName, "kazix.json");
        assert.match(err.message, /no longer supported/i);
        return true;
      },
    );

    rmSync(path.join(repo, "kazix.json"));
    mkdirSync(path.join(repo, ".kazix"), { recursive: true });
    writeFileSync(path.join(repo, ".kazix", "config.json"), "{}\n", "utf8");
    assert.throws(
      () => loadConfig(repo),
      (err) => {
        assert.ok(err instanceof KazixConfigError);
        assert.equal(err.sourceName, ".kazix/config.json");
        assert.match(err.message, /no longer supported/i);
        return true;
      },
    );
  });
});

test("pure default entrypoint has zero node: imports and supports precompiled WebAssembly.Module initSync", () => {
  const pureFiles = [
    "index.js",
    "core.js",
    "error.js",
    "host.js",
    "runtime.js",
    "kazix_config_wasm.js",
  ];
  for (const file of pureFiles) {
    const content = readFileSync(path.join(distDir, file), "utf8");
    assert.doesNotMatch(content, /from\s+["']node:/, `${file} must not import node: modules`);
  }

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
import { KazixConfigError, evalConfig, initSync } from ${JSON.stringify(indexUrl)};

assert.throws(() => evalConfig('base = "main"'), (err) => err instanceof KazixConfigError);

const wasmBytes = readFileSync(${JSON.stringify(wasmPath)});
const compiled = new WebAssembly.Module(wasmBytes);
const t0 = performance.now();
initSync({ module: compiled });
const tInit = performance.now() - t0;

const t1 = performance.now();
const cfg = evalConfig(readFileSync(${JSON.stringify(kazixPklPath)}, "utf8"));
const tEval = performance.now() - t1;

console.log(JSON.stringify({ cfg, tInit, tEval }));
`,
    ],
    { encoding: "utf8" },
  );

  const { cfg } = JSON.parse(stdout);
  assert.deepStrictEqual(cfg, evalNativeRust(repoRoot, "kazix.pkl"));
});

test("packed npm tarball works via ESM import and CJS require(esm) for both entrypoints", (t) => {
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

    const esmOut = execFileSync(
      process.execPath,
      [
        "--input-type=module",
        "-e",
        `
import assert from "node:assert/strict";
import { evalConfig, schemaVersion } from "@kazix/config";
import { loadConfig } from "@kazix/config/node";
const t0 = performance.now();
const cfg = loadConfig(${JSON.stringify(repoRoot)});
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

    const parsedEsm = JSON.parse(esmOut);
    assert.equal(parsedEsm.version, pkgJson.version);
    assert.deepStrictEqual(parsedEsm.cfg, evalNativeRust(repoRoot, "kazix.pkl"));
    t.diagnostic(
      `cold init+eval: ${parsedEsm.coldMs.toFixed(1)}ms, warm eval: ${parsedEsm.warmMs.toFixed(1)}ms`,
    );

    const cjsOut = execFileSync(
      process.execPath,
      [
        "-e",
        `
const assert = require("node:assert/strict");
const rootPkg = require("@kazix/config");
const nodePkg = require("@kazix/config/node");
const cfg = nodePkg.loadConfig(${JSON.stringify(repoRoot)});
assert.equal(rootPkg.schemaVersion(), ${JSON.stringify(pkgJson.version)});
console.log(JSON.stringify(cfg));
`,
      ],
      { cwd: consumerDir, encoding: "utf8" },
    );
    assert.deepStrictEqual(JSON.parse(cjsOut), evalNativeRust(repoRoot, "kazix.pkl"));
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
