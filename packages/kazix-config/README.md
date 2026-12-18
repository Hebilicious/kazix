# `@kazix/config`

Pure-WebAssembly evaluator for `kazix.pkl`, compiled from `kazix-core` (`pklr` + bundled `Kazix.pkl`). Runs offline in Node.js with zero native `pkl` binary and zero network fetches.

## Usage

### Evaluate Pkl source directly

```ts
import { evalConfig } from "@kazix/config";

const config = evalConfig(`
amends "kazix:/Kazix.pkl"
packages {
  ["core"] = module.npmPackage("packages/core")
}
`);
```

With virtual repo-relative imports:

```ts
import { evalConfig } from "@kazix/config";

const config = evalConfig(entrySource, {
  path: "kazix.pkl",
  files: {
    "config/shared.pkl": sharedSource,
  },
});
```

### Load from a repository directory in Node.js

```ts
import { loadConfig } from "@kazix/config/node";

const config = loadConfig(process.cwd());
```

`loadConfig` resolves repo-relative and `...` Pkl imports lazily inside `rootDir` (rejecting symlinks or paths that escape `rootDir`, and refusing retired `kazix.json` / `.kazix/config.json` files).

### Custom runtimes (precompiled `WebAssembly.Module`)

```ts
import { evalConfig, initSync } from "@kazix/config";

initSync({ module: compiledWasmModule });
const config = evalConfig(source);
```

Pin `@kazix/config` to the same version as your `kazix` CLI: the bundled `Kazix.pkl` schema always matches `schemaVersion()`.

## Development

```sh
moon run kazix-config:build
moon run kazix-config:test
moon run kazix-config:check
```
