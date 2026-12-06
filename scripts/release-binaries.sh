#!/usr/bin/env bash
# The native Linux files of a release, made from its published images, so the flakyfy in them is
# the very binary Docker runs, byte for byte:
#
#   flakyfy-<tag>-linux-amd64.tar.gz   flakyfy-<tag>-linux-amd64/: the flakyfy binary and what it reads
#   flakyfy-<tag>-linux-arm64.tar.gz   beside itself (wwwroot/, Assets/, data/places.bin), the
#                                   native-install.txt marker, the licenses, and an example
#                                   systemd unit
#   flakyfy-yt-dlp-shim-<tag>.tar.gz   flakyfy-yt-dlp-shim-<tag>/: the shim's Python source as its
#                                   image runs it, its pinned requirements.txt and a unit
#   SHA256SUMS                      sha256sum of the three
#
# Usage: scripts/release-binaries.sh <flakyfy image> <tag> <out dir> [<repository checkout>]
#   for example: scripts/release-binaries.sh ghcr.io/dedeham/flakyfy 2026.11.15 dist .
# The shim's image is <flakyfy image>-yt-dlp-shim. Needs docker, tar, gzip and sha256sum; pulls
# both platforms of the flakyfy image and never runs either.
set -euo pipefail

if [ "$#" -lt 3 ]; then
  sed -n '2,17p' "$0" >&2
  exit 64
fi
image=$1
tag=$2
out=$3
repo=${4:-.}
repo=$(cd "$repo" && pwd)
mkdir -p "$out"
out=$(cd "$out" && pwd)
work=$(mktemp -d)
created=()
cleanup() {
  for id in "${created[@]}"; do docker rm -f "$id" >/dev/null 2>&1 || true; done
  rm -rf "$work"
}
trap cleanup EXIT

# The machine an ELF binary is built for, from its header: 3e 00 is x86-64, b7 00 is AArch64.
elf_machine() {
  od -An -tx1 -j18 -N2 "$1" | tr -d ' \n'
}

# Copies /app out of one platform's image into $2, the image's files as they are.
copy_app() {
  local ref=$1 platform=$2 into=$3 id
  docker pull --quiet --platform "$platform" "$ref" >/dev/null
  id=$(docker create --platform "$platform" "$ref")
  created+=("$id")
  mkdir -p "$into"
  docker cp "$id:/app/." "$into/"
  docker rm "$id" >/dev/null
}

# A reproducible gzip'd tar of $2 (a folder in $1): files in name order, owned by root.
pack() {
  local parent=$1 name=$2 file=$3
  tar -C "$parent" --sort=name --owner=0 --group=0 --numeric-owner \
    --mtime="@${SOURCE_DATE_EPOCH:-0}" -cf - "$name" | gzip -n -9 > "$file"
}

for arch in amd64 arm64; do
  name="flakyfy-$tag-linux-$arch"
  dir="$work/$arch/$name"
  copy_app "$image:$tag" "linux/$arch" "$dir"
  # The image's empty downloads/ and config/ are where the container keeps its state; a native
  # install keeps it where its unit says.
  rm -rf "$dir/downloads" "$dir/config"
  # The marker that tells the flakyfy beside it that it runs from these files, not from the image
  # (whose /app never has it): its update card then shows these files' update steps instead of
  # the docker compose commands.
  printf '%s\n' "Flakyfy $tag for Linux $arch, from $name.tar.gz." \
    "Flakyfy reads this file to know it runs without Docker, so its dashboard shows how to update" \
    "these files instead of the docker compose commands. Keep it beside the flakyfy binary." \
    > "$dir/native-install.txt"
  for need in flakyfy wwwroot Assets; do
    [ -e "$dir/$need" ] || { echo "$image:$tag ($arch) has no /app/$need" >&2; exit 1; }
  done
  want=$([ "$arch" = amd64 ] && echo 3e00 || echo b700)
  got=$(elf_machine "$dir/flakyfy")
  [ "$got" = "$want" ] || { echo "the $arch flakyfy is built for machine $got, not $want" >&2; exit 1; }
  cp "$repo/LICENSE" "$dir/LICENSE"
  cp "$repo/deploy/native/flakyfy.service" "$dir/flakyfy.service"
  pack "$work/$arch" "$name" "$out/$name.tar.gz"
  echo "made $name.tar.gz ($(du -h "$out/$name.tar.gz" | cut -f1)): flakyfy $(sha256sum "$dir/flakyfy" | cut -c1-16)..."
  # The newest glibc the binary asks for is the oldest glibc it starts on (README, Run without
  # Docker, says 2.35).
  if command -v objdump >/dev/null 2>&1; then
    floor=$(objdump -T "$dir/flakyfy" 2>/dev/null | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1 || true)
    echo "  the $arch flakyfy needs ${floor:-an unknown glibc}"
  fi
done

# The shim is Python, the same on both platforms: its source as the amd64 image runs it.
shim="flakyfy-yt-dlp-shim-$tag"
copy_app "$image-yt-dlp-shim:$tag" linux/amd64 "$work/shim-app"
mkdir -p "$work/shim/$shim"
cp "$work/shim-app/"*.py "$work/shim/$shim/"
# An image older than the pinned requirements has none in /app; the checkout's go with it.
if [ -f "$work/shim-app/requirements.txt" ]; then
  cp "$work/shim-app/requirements.txt" "$work/shim/$shim/"
else
  cp "$repo/yt-dlp-shim/requirements.txt" "$work/shim/$shim/"
fi
[ -f "$work/shim/$shim/app.py" ] || { echo "$image-yt-dlp-shim:$tag has no /app/app.py" >&2; exit 1; }
cp "$repo/LICENSE" "$work/shim/$shim/LICENSE"
cp "$repo/deploy/native/flakyfy-yt-dlp-shim.service" "$work/shim/$shim/flakyfy-yt-dlp-shim.service"
pack "$work/shim" "$shim" "$out/$shim.tar.gz"
echo "made $shim.tar.gz: $(cd "$work/shim/$shim" && ls | tr '\n' ' ')"

(cd "$out" && sha256sum "flakyfy-$tag-linux-amd64.tar.gz" "flakyfy-$tag-linux-arm64.tar.gz" "$shim.tar.gz" > SHA256SUMS)
cat "$out/SHA256SUMS"
