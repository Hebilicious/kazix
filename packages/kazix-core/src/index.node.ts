import { readFileSync } from "node:fs";
import { registerDefaultWasmLoader } from "./runtime.js";

registerDefaultWasmLoader(() =>
  readFileSync(new URL("./kazix_core_wasm_bg.wasm", import.meta.url)),
);

export * from "./index.js";
