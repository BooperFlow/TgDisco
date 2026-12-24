#!/usr/bin/env bash
# Ставит cargo-tauri и trunk проверенных версий: файл с чужим хешем не запустится.
set -euo pipefail
bin="${CARGO_HOME:-$HOME/.cargo}/bin"
tmp="$(mktemp -d)"
tauri=https://github.com/tauri-apps/tauri/releases/download/tauri-cli-v2.12.6
trunk=https://github.com/trunk-rs/trunk/releases/download/v0.22.2

fetch() { # адрес, sha256
  curl -fsSL --retry 3 -o "$tmp/file" "$1"
  echo "$2  $tmp/file" | sha256sum -c - >/dev/null
}

# В Git Bash на Windows нет unzip, зато на машинах GitHub есть 7-Zip.
unpack() {
  (cd "$bin" && 7z x -y "$(cygpath -w "$tmp/file")" >/dev/null)
}

case "$(uname -s)" in
  Linux)
    fetch "$tauri/cargo-tauri-x86_64-unknown-linux-gnu.tgz" 057983293b14d88b29331f96b2e57ce9780f887e7a0b76e255844924f83118dc
    tar -xzf "$tmp/file" -C "$bin"
    fetch "$trunk/trunk-x86_64-unknown-linux-gnu.tar.gz" 26fca8a9952e46cd7d8b8b9a2e2c1786c090fc14b8e10b6678ab4d0f9f1a385f
    tar -xzf "$tmp/file" -C "$bin"
    ;;
  *)
    fetch "$tauri/cargo-tauri-x86_64-pc-windows-msvc.zip" 39636fa68bc00f13dd610fb57688f292e93742978cc35395f2f1be7c540b88a1
    unpack
    fetch "$trunk/trunk-x86_64-pc-windows-msvc.zip" d8bb35a396c6bc3df97ce108b945cb4b2f15f71b8be0972efd48b5e02664bcef
    unpack
    ;;
esac
rustup target add wasm32-unknown-unknown
cargo tauri --version
trunk --version
