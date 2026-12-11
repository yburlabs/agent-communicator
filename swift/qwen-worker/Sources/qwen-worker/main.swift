// The Qwen3-TTS speech process. It speaks the same bytes as `tts-worker`
// (see Framing.swift), so the app runs it through the same `ProcessSpeaker`.
// It runs in the App Sandbox with no network. It reads the model folder that
// the app names, and nothing else (see worker.entitlements).
import Foundation
import MLX
import MLXAudioCore
import MLXAudioTTS

// MLX keeps freed buffers in a cache that grows to the size of the weights.
// A small limit keeps the memory of the worker near the weights.
Memory.cacheLimit = 256 * 1024 * 1024

let reader = Reader(handle: .standardInput)
let writer = Writer(.standardOutput)

/// The requests that the reader thread took off the pipe.
final class Queue: @unchecked Sendable {
    private let lock = NSCondition()
    private var items: [Request] = []
    private var closed = false

    func push(_ request: Request?) {
        lock.lock()
        if let request { items.append(request) } else { closed = true }
        lock.signal()
        lock.unlock()
    }

    /// The next request. Nil when the pipe is closed and the queue is empty.
    func next() -> Request? {
        lock.lock()
        defer { lock.unlock() }
        while items.isEmpty, !closed { lock.wait() }
        return items.isEmpty ? nil : items.removeFirst()
    }

    /// Take a waiting request without blocking. A `cancel` ends the speech; a
    /// new `speak` or `load` replaces it.
    func peek() -> Request? {
        lock.lock()
        defer { lock.unlock() }
        return items.isEmpty ? nil : items.removeFirst()
    }
}

let queue = Queue()
Thread.detachNewThread {
    while let request = reader.request() { queue.push(request) }
    queue.push(nil)
}

func languageName(_ code: String) -> String {
    switch code {
    case "ru": "russian"
    case "en": "english"
    default: "auto"
    }
}

var model: Qwen3TTSModel?
var loadedFolder: String?
var speaker = "ryan"

/// A folder in the temporary folder of the sandbox with a link to each file of
/// `folder`. The library writes `tokenizer.json` next to the model files, and
/// the sandbox lets the worker read `folder` but not write there.
func linkedCopy(of folder: String) throws -> URL {
    let fm = FileManager.default
    let copy = fm.temporaryDirectory.appendingPathComponent("qwen-model-\(ProcessInfo.processInfo.processIdentifier)")
    try? fm.removeItem(at: copy)
    try link(from: URL(fileURLWithPath: folder), to: copy)
    return copy
}

/// Make `target` a folder, with a real folder for each folder of `source` and a
/// link for each file.
func link(from source: URL, to target: URL) throws {
    let fm = FileManager.default
    try fm.createDirectory(at: target, withIntermediateDirectories: true)
    for name in try fm.contentsOfDirectory(atPath: source.path) where name != ".ready" {
        let from = source.appendingPathComponent(name)
        let to = target.appendingPathComponent(name)
        var isFolder: ObjCBool = false
        fm.fileExists(atPath: from.path, isDirectory: &isFolder)
        if isFolder.boolValue {
            try link(from: from, to: to)
        } else {
            try fm.createSymbolicLink(at: to, withDestinationURL: from)
        }
    }
}

func load(folder: String, voice: String) async throws {
    if loadedFolder != folder {
        model = nil
        model = try await Qwen3TTSModel.fromModelDirectory(try linkedCopy(of: folder))
        loadedFolder = folder
        Memory.clearCache()
    }
    speaker = voice
}

/// Speak one request. Returns a request that arrived during the speech and
/// replaced it, if any.
func speak(id: UInt64, language: String, text: String) async -> Request? {
    guard let model else {
        writer.failed("no voice is loaded")
        writer.done(id: id)
        return nil
    }
    let sentences = splitSentences(text)
    let rate = UInt32(model.sampleRate)
    for (index, sentence) in sentences.enumerated() {
        if let waiting = queue.peek() {
            if case .cancel = waiting { break }
            writer.done(id: id)
            return waiting
        }
        writer.sentence(id: id, index: UInt32(index), count: UInt32(sentences.count))
        do {
            let stream = model.generateStream(
                text: sentence,
                voice: speaker,
                refAudio: nil,
                refText: nil,
                language: languageName(language),
                generationParameters: model.defaultGenerationParameters
            )
            for try await event in stream {
                if case .audio(let chunk) = event {
                    writer.audio(id: id, rate: rate, samples: chunk.asArray(Float.self))
                }
                if let waiting = queue.peek() {
                    if case .cancel = waiting { writer.done(id: id); return nil }
                    writer.done(id: id)
                    return waiting
                }
            }
        } catch {
            writer.failed("\(error)")
            break
        }
    }
    writer.done(id: id)
    Memory.clearCache()
    return nil
}

writer.ready()
var pending: Request?
while let request = pending ?? queue.next() {
    pending = nil
    switch request {
    case .cancel:
        break
    case .load(_, let folder, let voice):
        do {
            try await load(folder: folder, voice: voice)
        } catch {
            writer.failed("the voice does not load: \(error)")
            exit(1)
        }
        // The app waits for this reply to know that the voice is loaded.
        writer.ready()
    case .speak(let id, let language, let text):
        pending = await speak(id: id, language: language, text: text)
    }
}
