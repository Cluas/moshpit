#!/bin/bash
# Fetch, verify (SHA-256), decompress and cache the bundled TinyASR weights
# from TelegramMessenger/TinyASR into build/tinyasr-models/, optionally
# copying the uncompressed files into an app bundle directory (--copy-to).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
CACHE_DIR="${TINYASR_CACHE_DIR:-$ROOT/build/tinyasr-models}"
HF_REV="0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239"
BASE_URL="https://huggingface.co/TelegramMessenger/TinyASR/resolve/${HF_REV}/models"

# Tuple format: "<gz-name>|<out-name>|<sha256-of-gz>"
FILES=(
    "zh.tzf.gz|zh.tzf|533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59"
    "en-es-it-pt.tzf.gz|en-es-it-pt.tzf|7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20"
    "silero_vad.onnx.gz|silero_vad.onnx|4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13"
    "tinylid.bin.gz|tinylid.bin|40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876"
)

DEST_DIR=""
while [ "$#" -gt 0 ]; do
    case "$1" in
        --copy-to)
            DEST_DIR="${2:?--copy-to requires a directory}"
            shift 2
            ;;
        *)
            echo "error: unknown argument $1" >&2
            exit 1
            ;;
    esac
done

mkdir -p "$CACHE_DIR"

fetch_one() {
    local gz_name="$1"
    local out_name="$2"
    local expected_sha="$3"
    local out_path="$CACHE_DIR/$out_name"
    local stamp_path="$CACHE_DIR/$out_name.sha256"

    if [ -s "$out_path" ] && [ -f "$stamp_path" ] && [ "$(cat "$stamp_path")" = "$expected_sha" ]; then
        return 0
    fi

    if [ "${MOSHPIT_SKIP_TINYASR_FETCH:-0}" = "1" ]; then
        echo "error: $out_path missing and MOSHPIT_SKIP_TINYASR_FETCH=1" >&2
        exit 1
    fi

    local tmp_gz
    local tmp_out
    tmp_gz="$(mktemp "$CACHE_DIR/${gz_name}.XXXXXX")"
    tmp_out="$(mktemp "$CACHE_DIR/${out_name}.XXXXXX")"
    trap 'rm -f "$tmp_gz" "$tmp_out"' RETURN

    echo "Fetching $gz_name (${HF_REV:0:8})..."
    curl -fsSL --retry 3 "${BASE_URL}/${gz_name}" -o "$tmp_gz"

    local actual_sha
    actual_sha="$(shasum -a 256 "$tmp_gz" | awk '{print $1}')"
    if [ "$actual_sha" != "$expected_sha" ]; then
        echo "error: SHA-256 mismatch for $gz_name (got $actual_sha, expected $expected_sha)" >&2
        exit 1
    fi

    gzip -dc "$tmp_gz" > "$tmp_out"
    chmod 0644 "$tmp_out"
    mv -f "$tmp_out" "$out_path"
    rm -f "$tmp_gz"
    printf '%s\n' "$expected_sha" > "$stamp_path"
    trap - RETURN
}

file_size() {
    stat -f '%z' "$1" 2>/dev/null || stat -c '%s' "$1" 2>/dev/null
}

for spec in "${FILES[@]}"; do
    IFS='|' read -r gz_name out_name expected_sha <<< "$spec"
    fetch_one "$gz_name" "$out_name" "$expected_sha"
done

if [ -n "$DEST_DIR" ]; then
    mkdir -p "$DEST_DIR"
    for spec in "${FILES[@]}"; do
        IFS='|' read -r _ out_name _ <<< "$spec"
        src="$CACHE_DIR/$out_name"
        dst="$DEST_DIR/$out_name"
        if [ ! -f "$dst" ] || [ "$(file_size "$src")" != "$(file_size "$dst")" ]; then
            cp -f "$src" "$dst"
        fi
    done
fi
