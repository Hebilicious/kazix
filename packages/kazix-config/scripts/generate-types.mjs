import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { text } from "node:stream/consumers";
import { fileURLToPath } from "node:url";
import { compile } from "json-schema-to-typescript";

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const pkgRoot = path.resolve(scriptDir, "..");
const schemaPath = path.join(pkgRoot, "dist", "schema.json");
const outPath = path.join(pkgRoot, "src", "config.ts");
const checkMode = process.argv.includes("--check");
const readFromStdin = process.argv.includes("--schema-stdin");

function stripRefSiblingDefaults(node) {
  if (Array.isArray(node)) {
    return node.map(stripRefSiblingDefaults);
  }
  if (node !== null && typeof node === "object") {
    const out = {};
    const hasRef = "$ref" in node;
    for (const [key, value] of Object.entries(node)) {
      if (hasRef && key === "default") {
        continue;
      }
      out[key] = stripRefSiblingDefaults(value);
    }
    return out;
  }
  return node;
}

const rawSchema = JSON.parse(
  readFromStdin ? await text(process.stdin) : readFileSync(schemaPath, "utf8"),
);
const schema = {
  ...stripRefSiblingDefaults(rawSchema),
  title: "KazixConfig",
};

const generated = await compile(schema, "KazixConfig", {
  bannerComment:
    "/* eslint-disable */\n// Generated from kazix-core Config JSON Schema (`for_serialize()`). Do not edit by hand.",
  additionalProperties: false,
  unreachableDefinitions: true,
});

if (checkMode) {
  const existing = readFileSync(outPath, "utf8");
  if (existing !== generated) {
    console.error(
      `packages/kazix-config/src/config.ts is out of date with kazix-core's Config schema; run \`moon run kazix-config:generate-types\` and commit the updated file.`,
    );
    process.exit(1);
  }
} else {
  writeFileSync(outPath, generated, "utf8");
}
