"""The Silero speech process. It speaks the bytes of `speech_out_adapters::framing`
(all numbers little-endian) on stdin and stdout, as `tts-worker` does.

The app downloads the Silero model and its Python runtime on request and starts
this script with `launch.sh` inside a sandbox with no network. The script runs
only the official model package. The Load request carries the folder of the
model as a path and the speaker as the voice name.
"""

import queue
import re
import struct
import sys
import threading

RATE = 24000
MAX_BLOB = 1 << 30


def read_exact(stream, count):
    data = b""
    while len(data) < count:
        part = stream.read(count - len(data))
        if not part:
            raise EOFError
        data += part
    return data


def read_u32(stream):
    return struct.unpack("<I", read_exact(stream, 4))[0]


def read_blob(stream):
    length = read_u32(stream)
    if length > MAX_BLOB:
        raise ValueError("blob too long")
    return read_exact(stream, length)


def read_request(stream):
    """The next request as a tuple, or None when the app closed the pipe."""
    try:
        tag = read_exact(stream, 1)[0]
    except EOFError:
        return None
    if tag == 1:
        ident = struct.unpack("<Q", read_exact(stream, 8))[0]
        language = read_blob(stream).decode()
        text = read_blob(stream).decode()
        return ("speak", ident, language, text)
    if tag == 2:
        return ("cancel",)
    if tag == 3:
        read_blob(stream)  # the language code
        folder = read_blob(stream).decode()
        read_blob(stream)  # the model bytes: empty for a load by path
        voice = read_blob(stream).decode()
        for _ in range(read_u32(stream)):
            read_blob(stream)
            read_blob(stream)
        return ("load", folder, voice)
    raise ValueError("unknown request")


class Writer:
    def __init__(self, stream):
        self.stream = stream

    def put(self, tag, body=b""):
        self.stream.write(bytes([tag]) + body)
        self.stream.flush()

    def ready(self):
        self.put(0)

    def failed(self, reason):
        data = reason.encode()
        self.put(1, struct.pack("<I", len(data)) + data)

    def sentence(self, ident, index, count):
        self.put(2, struct.pack("<QII", ident, index, count))

    def audio(self, ident, samples):
        self.put(3, struct.pack("<QII", ident, RATE, len(samples) // 4) + samples)

    def done(self, ident):
        self.put(4, struct.pack("<Q", ident))


def split_sentences(text):
    """The rule of `speech_out::split_sentences`: cut after `.`, `!`, `?` or `…`
    that a space follows. Drop a piece with no letter or digit."""
    pieces = []
    for line in text.splitlines():
        for piece in re.split(r"(?<=[.!?…])[\"»)'”]*\s+", line):
            piece = piece.strip()
            if any(c.isalnum() for c in piece):
                pieces.append(piece)
    return pieces


def main():
    import numpy
    import torch

    torch.set_num_threads(2)
    reader = sys.stdin.buffer
    writer = Writer(sys.stdout.buffer)
    requests = queue.Queue()

    def pump():
        while True:
            try:
                request = read_request(reader)
            except (EOFError, ValueError):
                request = None
            requests.put(request)
            if request is None:
                return

    threading.Thread(target=pump, daemon=True).start()
    model = None
    loaded = None
    speaker = "xenia"
    writer.ready()
    pending = None
    while True:
        request = pending if pending is not None else requests.get()
        pending = None
        if request is None:
            return
        if request[0] == "load":
            _, folder, voice = request
            try:
                if loaded != folder:
                    importer = torch.package.PackageImporter(folder + "/v5_ru.pt")
                    model = importer.load_pickle("tts_models", "model")
                    model.to("cpu")
                    loaded = folder
                speaker = voice
            except Exception as error:  # noqa: BLE001 - tell the app, then stop
                writer.failed("the voice does not load: %s" % error)
                return
            # The app waits for this reply to know that the voice is loaded.
            writer.ready()
        elif request[0] == "speak":
            _, ident, _, text = request
            pending = speak(model, writer, requests, speaker, ident, text, numpy)


def speak(model, writer, requests, speaker, ident, text, numpy):
    """Speak one request. Returns a request that replaced it, if any."""
    if model is None:
        writer.failed("no voice is loaded")
        writer.done(ident)
        return None
    sentences = split_sentences(text)
    for index, sentence in enumerate(sentences):
        try:
            waiting = requests.get_nowait()
        except queue.Empty:
            waiting = None
        if waiting is not None:
            writer.done(ident)
            return None if waiting[0] == "cancel" else waiting
        writer.sentence(ident, index, len(sentences))
        try:
            samples = model.apply_tts(text=sentence, speaker=speaker, sample_rate=RATE)
        except Exception as error:  # noqa: BLE001 - tell the app, then stop this speech
            writer.failed("%s" % error)
            break
        writer.audio(ident, numpy.asarray(samples, dtype="<f4").tobytes())
    writer.done(ident)
    return None


if __name__ == "__main__":
    main()
