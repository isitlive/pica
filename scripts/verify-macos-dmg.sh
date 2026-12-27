#!/usr/bin/env bash
# Shared verification for packaged macOS DMGs (codesign, Info.plist, lipo archs,
# and optional native CLI/self-test smoke checks).
set -euo pipefail

ARCH=""
SKIP_SMOKE=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --arch)
      ARCH="${2:?--arch requires x86_64 or arm64}"
      shift 2
      ;;
    --skip-smoke)
      SKIP_SMOKE=1
      shift
      ;;
    *)
      echo "usage: $0 --arch <x86_64|arm64> [--skip-smoke]" >&2
      exit 2
      ;;
  esac
done

if [[ "$ARCH" != "x86_64" && "$ARCH" != "arm64" ]]; then
  echo "invalid --arch '$ARCH' (expected x86_64 or arm64)" >&2
  exit 2
fi

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"

WORK_TMP="${RUNNER_TEMP:-${TMPDIR:-/tmp}}"
version="$(cargo pkgid --locked -p pica-desktop | sed -E 's/.*[#@]//')"
(cd dist && shasum -a 256 -c "Pica-$version-$ARCH.dmg.sha256")

mount_dir="$WORK_TMP/pica-mount"
export PICA_CONFIG_DIR="${PICA_CONFIG_DIR:-$WORK_TMP/pica-ci-config}"
export PICA_DATA_DIR="${PICA_DATA_DIR:-$WORK_TMP/pica-ci-data}"
mkdir -p "$mount_dir" "$PICA_CONFIG_DIR" "$PICA_DATA_DIR"

image="dist/Pica-$version-$ARCH.dmg"
python3 -I scripts/macos_image.py attach "$image" "$mount_dir"
trap 'python3 -I scripts/macos_image.py detach "$mount_dir"' EXIT

app="$mount_dir/Pica.app/Contents"
test -x "$app/MacOS/pica-desktop"
test -x "$app/MacOS/pica"
test -x "$app/Resources/export-runtime/bin/pandoc"
test -x "$app/Resources/export-runtime/bin/typst"
codesign --verify --deep --strict "$mount_dir/Pica.app"
python3 -I scripts/check_macos_info_plist.py "$app/Info.plist"
[[ "$(plutil -extract CFBundleShortVersionString raw "$app/Info.plist")" == "$version" ]]

for exe in \
  "$app/MacOS/pica-desktop" \
  "$app/MacOS/pica" \
  "$app/Resources/export-runtime/bin/pandoc" \
  "$app/Resources/export-runtime/bin/typst"; do
  archs="$(lipo -archs "$exe")"
  [[ " $archs " == *" $ARCH "* ]]
done

if [[ "$SKIP_SMOKE" -eq 1 ]]; then
  exit 0
fi

[[ "$("$app/MacOS/pica" --version)" == "pica $version" ]]
[[ "$("$app/MacOS/pica-desktop" --version)" == "pica-desktop $version" ]]
python3 -I scripts/check_skill_version.py --pica-bin "$app/MacOS/pica"
mkdir -p "$WORK_TMP/pica-self-test"
"$app/MacOS/pica-desktop" --self-test "$WORK_TMP/pica-self-test" | grep -Fq '"ok": true'
"$app/MacOS/pica" --help >/dev/null
"$app/MacOS/pica" export export-runtime/acceptance/fixture.md --to pdf --output "$WORK_TMP/pica-mac.pdf"
grep -aF '%PDF' "$WORK_TMP/pica-mac.pdf" >/dev/null
printf '# Release smoke\n\n你好，Pica。\n' > "$WORK_TMP/pica-smoke.md"
"$app/MacOS/pica" export "$WORK_TMP/pica-smoke.md" --to html --output "$WORK_TMP/pica-smoke.html"
grep -F '你好，Pica。' "$WORK_TMP/pica-smoke.html" >/dev/null
