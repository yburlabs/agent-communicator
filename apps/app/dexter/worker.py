"""The Dexter worker: it finds where to click in a picture.

The app starts it with `/bin/sh launch.sh <pack folder>` inside a sandbox with
no network except the loopback. It reads one JSON object per line on stdin and
writes one on stdout:

  {"op": "load"}                                  -> {"ok": true}
  {"op": "decide", "image": "<path of a PNG or JPEG>",
   "instruction": "<text>", "seconds": 20}        -> {"click": [x, y]} | {"done": true}

The picture is the whole screen of the model: a click is in pixels of that
picture. The worker posts no mouse event and no key. A virtual desktop only
RECORDS the first press that the model makes. The pack holds the code of
Dexter-1 (Apache-2.0) at one pinned revision, in `src/`, and the weights.
"""

import asyncio
import io
import json
import socket
import sys
import threading
from pathlib import Path

PACK = Path(sys.argv[1]).resolve()
sys.path.insert(0, str(PACK / "src"))

from PIL import Image  # noqa: E402
from vla_client.screen import MouseCommand, ScreenPoint, WindowInfo  # noqa: E402
from vla_client.session import EndRule, FixedEndpoint, ThinSession  # noqa: E402
from vla_protocol import Platform, Rect  # noqa: E402


def out(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class Server:
    """The model server of Dexter, on the loopback, in a thread."""

    def __init__(self):
        from dexter_server.runner import require_model_dir  # noqa: PLC0415
        from dexter_server.server import SessionServer, load_runner  # noqa: PLC0415

        self.port = free_port()
        runner = load_runner(require_model_dir(PACK / "model"), "mlx")
        ready = threading.Event()

        async def serve():
            # The server makes its futures here, inside the loop of the thread.
            await SessionServer(runner, None).run("127.0.0.1", self.port, ready.set)

        self.thread = threading.Thread(target=lambda: asyncio.run(serve()), daemon=True)
        self.thread.start()
        if not ready.wait(timeout=300):
            raise RuntimeError("the model server did not start")


class Virtual:
    """A desktop that only records. No event goes to the system."""

    def __init__(self, width, height):
        self.width, self.height = width, height
        self.x, self.y = width // 2, height // 2
        self.left = False
        self.press = None

    def display_rects(self):
        return (Rect(0, 0, self.width, self.height),)

    def list_windows(self):
        return (WindowInfo(1, "Chrome", "page", Rect(0, 0, self.width, self.height)),)

    def position(self):
        return ScreenPoint(self.x, self.y)

    def apply(self, command):
        point = command.position
        self.x = max(0, min(self.width - 1, point.x))
        self.y = max(0, min(self.height - 1, point.y))
        if command.left_down and not self.left and self.press is None:
            self.press = (self.x, self.y)
        self.left = command.left_down

    def release_all(self):
        self.left = False

    def type_text(self, text):
        pass  # The model never types.

    def press_keys(self, keys):
        pass  # The model never presses a key.


class Still:
    def __init__(self, jpeg):
        self.jpeg = jpeg

    def start(self, display):
        pass

    def newest(self, rect):
        return self.jpeg

    def check(self):
        pass

    def stop(self):
        pass

    def restarts(self):
        return ()


def decide(server, request):
    picture = Image.open(request["image"]).convert("RGB")
    width, height = picture.size
    buffer = io.BytesIO()
    picture.save(buffer, "JPEG", quality=85)
    jpeg = buffer.getvalue()
    desktop = Virtual(width, height)
    session = ThinSession(
        FixedEndpoint(f"ws://127.0.0.1:{server.port}/ws", None),
        desktop,
        Still(jpeg),
        Platform.MACOS,
        "agent-communicator",
    )
    stopped = threading.Event()
    timer = threading.Timer(float(request.get("seconds", 20)), stopped.set)
    timer.start()
    try:
        session.open()
        while session.state().phase.name != "READY" and not stopped.is_set():
            stopped.wait(0.2)
        # The first press ends the run: the app clicks, never the model.
        session.play_pointer(request["instruction"], None, float(request.get("seconds", 20)), stopped, EndRule.RELEASE)
    finally:
        timer.cancel()
        session.close()
    if desktop.press is None:
        return {"done": True}
    return {"click": list(desktop.press)}


def main():
    server = None
    for line in sys.stdin:
        request = json.loads(line)
        try:
            if request["op"] == "load":
                server = Server()
                out({"ok": True})
            elif request["op"] == "decide" and server is not None:
                out(decide(server, request))
            else:
                out({"error": "bad request"})
        except Exception as error:  # noqa: BLE001
            out({"error": f"{type(error).__name__}: {error}"})


if __name__ == "__main__":
    main()
