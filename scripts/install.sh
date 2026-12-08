#!/bin/sh
set -eu

REPO="${KAZIX_REPO:-Hebilicious/kazix}"
INSTALL_DIR="${KAZIX_INSTALL_DIR:-${HOME}/.local/bin}"

uname_s="$(uname -s)"
case "$uname_s" in
  Linux*) os="linux" ;;
  Darwin*) os="macos" ;;
  *)
    echo "Unsupported OS for shell installer: $uname_s" >&2
    exit 1
    ;;
esac

uname_m="$(uname -m)"
case "$uname_m" in
  x86_64|amd64) arch="x86_64" ;;
  aarch64|arm64) arch="aarch64" ;;
  *)
    echo "Unsupported architecture: $uname_m" >&2
    exit 1
    ;;
esac

case "${os}-${arch}" in
  linux-x86_64|linux-aarch64|macos-aarch64) ;;
  *)
    echo "Unsupported Kazix target for shell installer: ${os}-${arch}" >&2
    exit 1
    ;;
esac

version="${KAZIX_VERSION:-latest}"
version="${version#v}"
if [ "$version" = "latest" ] || [ -z "$version" ]; then
  tag="$(curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest" \
    | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
    | head -n 1)"
  version="${tag#v}"
fi

if [ -z "$version" ]; then
  echo "Failed to resolve Kazix version from ${REPO}" >&2
  exit 1
fi

asset="kazix-v${version}-${os}-${arch}.tar.gz"
base_url="https://github.com/${REPO}/releases/download/v${version}"

tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT

curl -fsSL "${base_url}/${asset}" -o "${tmp_dir}/${asset}"
curl -fsSL "${base_url}/SHA256SUMS.txt" -o "${tmp_dir}/SHA256SUMS.txt"

expected="$(grep "  ${asset}$" "${tmp_dir}/SHA256SUMS.txt" | awk '{print $1}')"
if [ -z "$expected" ]; then
  echo "No checksum found for ${asset} in SHA256SUMS.txt" >&2
  exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then
  actual="$(sha256sum "${tmp_dir}/${asset}" | awk '{print $1}')"
else
  actual="$(shasum -a 256 "${tmp_dir}/${asset}" | awk '{print $1}')"
fi

if [ "$actual" != "$expected" ]; then
  echo "Checksum verification failed for ${asset}" >&2
  exit 1
fi

mkdir -p "$INSTALL_DIR"
tar -xzf "${tmp_dir}/${asset}" -C "$tmp_dir"
chmod +x "${tmp_dir}/kazix"
mv "${tmp_dir}/kazix" "${INSTALL_DIR}/kazix"

echo "Installed kazix v${version} to ${INSTALL_DIR}/kazix"
