#!/usr/bin/env nu

def main [--check-types] {
  let pkg_dir = ($env.FILE_PWD | path dirname)
  let repo_root = ($pkg_dir | path dirname | path dirname)
  let dist_dir = ($pkg_dir | path join "dist")

  let metadata = (
    cargo metadata --manifest-path ($repo_root | path join "Cargo.toml") --format-version 1 --locked
    | from json
  )
  let lock_wb = (
    $metadata.packages
    | where name == "wasm-bindgen"
    | get version
    | first
  )
  let cli_wb_raw = (^wasm-bindgen --version | str trim)
  let expected_wb = $"wasm-bindgen ($lock_wb)"
  if $cli_wb_raw != $expected_wb {
    error make {
      msg: $"wasm-bindgen CLI version mismatch: expected '($expected_wb)' from Cargo.lock, found '($cli_wb_raw)'"
    }
  }

  let cargo_home = ($env.CARGO_HOME? | default ($env.HOME | path join ".cargo"))
  let existing_rustflags = ($env.RUSTFLAGS? | default "")
  let remap_flags = $"--remap-path-prefix=($cargo_home)=cargo --remap-path-prefix=($repo_root)=kazix"
  let rustflags = if ($existing_rustflags | is-empty) {
    $remap_flags
  } else {
    $"($existing_rustflags) ($remap_flags)"
  }

  with-env { RUSTFLAGS: $rustflags } {
    ^cargo build --manifest-path ($repo_root | path join "Cargo.toml") -p kazix-config-wasm --profile wasm-release --target wasm32-unknown-unknown
  }

  rm -rf $dist_dir
  mkdir $dist_dir

  let wasm_in = ($repo_root | path join "target" "wasm32-unknown-unknown" "wasm-release" "kazix_config_wasm.wasm")
  ^wasm-bindgen --target web --out-dir $dist_dir $wasm_in

  let wasm_out = ($dist_dir | path join "kazix_config_wasm_bg.wasm")
  ^wasm-opt -Oz --strip-debug --strip-producers --strip-dwarf --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals --enable-reference-types --enable-multivalue -o $wasm_out $wasm_out

  let schema_json = (
    ^cargo run -q --manifest-path ($repo_root | path join "Cargo.toml") -p kazix-config-wasm --example emit_schema
  )
  $schema_json | save -f ($dist_dir | path join "schema.json")

  let gen_script = ($pkg_dir | path join "scripts" "generate-types.mjs")
  if $check_types {
    ^node $gen_script --check
  } else {
    ^node $gen_script
  }

  cd $pkg_dir
  ^pnpm exec tsc -p tsconfig.json
  cp ($repo_root | path join "LICENSE") ($pkg_dir | path join "LICENSE")
}
