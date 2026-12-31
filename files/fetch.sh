#!/usr/bin/env bash
# Gets the loaders that build.rs puts into the desktop app, from our own release.
set -euo pipefail
cd "$(dirname "$0")/.."
release=$(tr -d '\r' < src/files.rs | sed -n 's/^const RELEASE: &str = "\(.*\)";$/\1/p')
mkdir -p target/files
tr -d '\r' < files/SHA256SUMS | grep '\.zip$' | while read -r sum name; do
    file="target/files/$name"
    if ! echo "$sum  $file" | sha256sum --check --status 2>/dev/null; then
        curl -fsSL --retry 5 --retry-all-errors "$release/$name" -o "$file.part"
        echo "$sum  $file.part" | sha256sum --check --status
        mv "$file.part" "$file"
    fi
    echo "$name"
done
