#!/usr/bin/env nu

let repo_root = ($env.FILE_PWD | path join ".." ".." | path expand)
cd $repo_root

print "1. Checking workflow and fixture actionlint..."
actionlint .github/workflows/*.yml action/tests/fixture-workflow.yml

print "2. Checking POSIX shell syntax on scripts/install.sh..."
sh -n scripts/install.sh

print "3. Checking root action.yml and action/action.yml parity, inputs, and outputs..."
let root_action_raw = (open --raw action.yml)
let action_raw = (open --raw action/action.yml)
if $root_action_raw != $action_raw {
  error make { msg: "root action.yml must match action/action.yml byte-for-byte" }
}
let action = (open action.yml)
let required_inputs = ["version", "command", "base", "token", "oidc-url", "oidc-audience", "post-version-command", "args"]
for name in $required_inputs {
  if not ($name in ($action.inputs | columns)) {
    error make { msg: $"action.yml missing input ($name)" }
  }
}
let required_outputs = ["has_pending", "bumped_packages", "pr_url", "released", "tags", "packages", "publications", "binary"]
for name in $required_outputs {
  if not ($name in ($action.outputs | columns)) {
    error make { msg: $"action.yml missing output ($name)" }
  }
}

print "4. Checking proto/kazix.toml (format = 2) platform and install rules..."
let proto = (open proto/kazix.toml)
if $proto.format != "2" {
  error make { msg: "proto/kazix.toml must use format = \"2\"" }
}
for plat in ["linux", "macos", "windows"] {
  if not ($plat in ($proto.platform | columns)) {
    error make { msg: $"proto/kazix.toml missing platform.($plat)" }
  }
}
if $proto.install.checksum_name != "SHA256SUMS.txt" {
  error make { msg: "proto/kazix.toml install.checksum_name must be SHA256SUMS.txt" }
}
if ($proto.install.checksum_url | str contains "{checksum_name}") == false {
  error make { msg: "proto/kazix.toml install.checksum_url must include {checksum_name}" }
}
if ($proto.install.download_url | str contains "{download_name}") == false {
  error make { msg: "proto/kazix.toml install.download_url must include {download_name}" }
}
if $proto.platform.linux.download_name != "kazix-v{version}-linux-{arch}.tar.gz" {
  error make { msg: "proto/kazix.toml linux download_name mismatch" }
}
if $proto.platform.macos.download_name != "kazix-v{version}-macos-{arch}.tar.gz" {
  error make { msg: "proto/kazix.toml macos download_name mismatch" }
}
if $proto.platform.windows.download_name != "kazix-v{version}-windows-{arch}.zip" {
  error make { msg: "proto/kazix.toml windows download_name mismatch" }
}

print "5. Checking release workflow tag triggers, Pkl URLs, and asset naming consistency..."
let release_yml = (open --raw .github/workflows/release.yml)
let pkl_project = (open --raw pkl/PklProject)
let install_raw = (open --raw scripts/install.sh)

if not ($release_yml | str contains "\"v*.*.*\"") {
  error make { msg: ".github/workflows/release.yml must trigger on semver tags v*.*.*" }
}
if not ($release_yml | str contains "kazix@*.zip") {
  error make { msg: ".github/workflows/release.yml must package and checksum kazix@*.zip" }
}
if not ($release_yml | str contains "PKL_TAG=\"kazix@") {
  error make { msg: ".github/workflows/release.yml must publish the kazix@<version> Pkl package release" }
}
if not ($pkl_project | str contains "releases/download/v\\(version)/\\(name)@\\(version).zip") {
  error make { msg: "pkl/PklProject packageZipUrl must reference release tag v(version)" }
}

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

print "All Kazix distribution checks passed."
