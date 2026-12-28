#!/bin/sh
# What `wrangler` runs before `dev` and `deploy`: the Worker, and the back office's files.
# The back office is packaged first, with `nsh package --target web` in apps/pos.
set -eu
command -v worker-build >/dev/null || cargo install --locked worker-build --version 0.10.0
worker-build --release
site="../pos/.nsh/out/Sale OS"
rm -rf build/site
mkdir -p build/site
if [ -f "$site/index.html" ]; then
  cp -R "$site/." build/site/
  # Cloudflare compresses by itself.
  find build/site \( -name '*.br' -o -name '*.gz' \) -delete
elif [ "${WITHOUT_BACK_OFFICE:-}" != 1 ]; then
  echo "no back office in $site: package it first, or set WITHOUT_BACK_OFFICE=1" >&2
  exit 1
fi
cp _headers build/site/_headers
