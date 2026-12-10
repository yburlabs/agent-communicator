#!/bin/sh
# Start the Silero worker in a sandbox with no network. The app runs it as
# `/bin/sh launch.sh <folder of the pack>`.
set -eu
pack="$1"
here=$(cd "$(dirname "$0")" && pwd)
# The interpreter reads its working directory, which must be inside the sandbox.
cd "$pack"
exec /usr/bin/sandbox-exec -D "PACK=$pack" -D "SCRIPT=$here" -f "$here/profile.sb" \
  "$pack/python/bin/python3" -I -B "$here/worker.py"
