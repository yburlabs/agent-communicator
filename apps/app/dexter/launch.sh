#!/bin/sh
# Start the Dexter worker in a sandbox. The app runs it as
# `/bin/sh launch.sh <folder of the pack> <folder of the pictures>`. The pack
# holds `venv` (made by uv from the CPython in `<data>/python`), `src` (the code
# of Dexter-1 at one revision) and `model` (the weights).
set -eu
pack="$1"
frames="$2"
here=$(cd "$(dirname "$0")" && pwd -P)
# The pack is `<data>/voices/<id>`, and the shared Python is `<data>/python`.
pythons=$(cd "$pack/../../python" && pwd -P)
# The worker writes only here, and the folder goes away with the pack.
scratch="$pack/scratch"
# The Metal compiler of MLX keeps its module cache in two folders of the user cache.
cache=$(/usr/bin/getconf DARWIN_USER_CACHE_DIR)
mkdir -p "$scratch"
cd "$pack"
exec /usr/bin/sandbox-exec -D "PACK=$pack" -D "PYTHONS=$pythons" -D "SCRIPT=$here" \
  -D "FRAMES=$frames" -D "SCRATCH=$scratch" -D "CACHE=$cache" -f "$here/profile.sb" \
  /usr/bin/env HOME="$scratch" TMPDIR="$scratch" HF_HUB_OFFLINE=1 TRANSFORMERS_OFFLINE=1 \
  PYTHONDONTWRITEBYTECODE=1 \
  "$pack/venv/bin/python3" -I -B "$here/worker.py" "$pack"
