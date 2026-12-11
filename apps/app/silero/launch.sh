#!/bin/sh
# Start the Silero worker in a sandbox with no network. The app runs it as
# `/bin/sh launch.sh <folder of the pack>`. The pack holds `venv`, which uv made
# from the CPython in `<data>/python`, a folder that the pack shares.
set -eu
pack="$1"
here=$(cd "$(dirname "$0")" && pwd)
# The pack is `<data>/voices/<id>`, and the shared Python is `<data>/python`.
pythons=$(cd "$pack/../../python" && pwd)
# The interpreter reads its working directory, which must be inside the sandbox.
cd "$pack"
exec /usr/bin/sandbox-exec -D "PACK=$pack" -D "PYTHONS=$pythons" -D "SCRIPT=$here" -f "$here/profile.sb" \
  "$pack/venv/bin/python3" -I -B "$here/worker.py"
