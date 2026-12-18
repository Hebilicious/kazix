# `@kazix/core`

Pure-WebAssembly JavaScript and TypeScript bindings for `kazix-core`, including offline `kazix.pkl` evaluation (`pklr` + bundled `Kazix.pkl`) with zero native `pkl` binary and zero network fetches.

## Usage

### Evaluate Pkl source directly

```ts
import { evalConfig } from "@kazix/core";

const config = evalConfig(`
amends "kazix:/Kazix.pkl"
packages {
  ["core"] = module.npmPackage("packages/core")
}
`);
```

With virtual repo-relative imports:

```ts
import { evalConfig } from "@kazix/core";

const config = evalConfig(entrySource, {
  path: "kazix.pkl",
  files: {
    "config/shared.pkl": sharedSource,
  },
});
```

### Load from a repository directory in Node.js

```ts
import { loadConfig } from "@kazix/core/node";

const config = loadConfig(process.cwd());
```

`loadConfig` resolves repo-relative and `...` Pkl imports lazily inside `rootDir` (rejecting symlinks or paths that escape `rootDir`, and refusing retired `kazix.json` / `.kazix/config.json` files).

### Custom runtimes (precompiled `WebAssembly.Module`)

```ts
import { evalConfig, initSync } from "@kazix/core";

initSync({ module: compiledWasmModule });
const config = evalConfig(source);
```

Pin `@kazix/core` to the same version as your `kazix` CLI: the bundled `Kazix.pkl` schema always matches `schemaVersion()`.

## Development

```sh
moon run kazix-core-js:build
moon run kazix-core-js:test
```
