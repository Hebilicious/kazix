#!/usr/bin/env nu

let repo_root = ($env.FILE_PWD | path join ".." ".." | path expand)
cd $repo_root

print "1. Checking workflow and fixture actionlint..."
actionlint .github/workflows/*.yml action/tests/fixture-workflow.yml

print "2. Checking POSIX shell syntax on scripts/install.sh..."
sh -n scripts/install.sh

print "3. Checking action/action.yml inputs and outputs..."
let action = (open action/action.yml)
let required_inputs = ["version", "command", "base", "token", "oidc-url", "oidc-audience", "post-version-command", "args"]
for name in $required_inputs {
  if not ($name in ($action.inputs | columns)) {
    error make { msg: $"action/action.yml missing input ($name)" }
  }
}
let required_outputs = ["has_pending", "bumped_packages", "pr_url", "binary"]
for name in $required_outputs {
  if not ($name in ($action.outputs | columns)) {
    error make { msg: $"action/action.yml missing output ($name)" }
  }
}

print "4. Checking proto/kazix.toml platform and install rules..."
let proto = (open proto/kazix.toml)
for plat in ["linux", "macos", "windows"] {
  if not ($plat in ($proto.platform | columns)) {
    error make { msg: $"proto/kazix.toml missing platform.($plat)" }
  }
}
if ($proto.install.checksum-url | str contains "SHA256SUMS.txt") == false {
  error make { msg: "proto/kazix.toml checksum-url must reference SHA256SUMS.txt" }
}
if ($proto.install.download-url | str contains "{download_file}") == false {
  error make { msg: "proto/kazix.toml download-url must include {download_file}" }
}

print "5. Checking release asset naming consistency across release workflow, action, installer, and proto plugin..."
let release_yml = (open --raw .github/workflows/release.yml)
let action_raw = (open --raw action/action.yml)
let install_raw = (open --raw scripts/install.sh)

for target_pair in [
  { os: "linux", asset: "linux-x86_64", ext: "tar.gz" },
  { os: "linux", asset: "linux-aarch64", ext: "tar.gz" },
  { os: "macos", asset: "macos-aarch64", ext: "tar.gz" },
  { os: "windows", asset: "windows-x86_64", ext: "zip" }
] {
  if not ($release_yml | str contains $target_pair.asset) {
    error make { msg: $".github/workflows/release.yml missing ($target_pair.asset)" }
  }
}

for marker in ["SHA256SUMS.txt", "kazix-v${version}-${os}-${arch}.${ext}"] {
  if not ($action_raw | str contains $marker) {
    error make { msg: $"action/action.yml missing ($marker)" }
  }
}
if not ($install_raw | str contains "kazix-v${version}-${os}-${arch}.tar.gz") {
  error make { msg: "scripts/install.sh missing tarball pattern" }
}
if not ($install_raw | str contains "SHA256SUMS.txt") {
  error make { msg: "scripts/install.sh missing SHA256SUMS.txt check" }
}
if ($proto.platform.linux.download-file != "kazix-v{version}-linux-{arch}.tar.gz") {
  error make { msg: "proto/kazix.toml linux download-file mismatch" }
}
if ($proto.platform.macos.download-file != "kazix-v{version}-macos-{arch}.tar.gz") {
  error make { msg: "proto/kazix.toml macos download-file mismatch" }
}
if ($proto.platform.windows.download-file != "kazix-v{version}-windows-{arch}.zip") {
  error make { msg: "proto/kazix.toml windows download-file mismatch" }
}

print "All Kazix distribution checks passed."
