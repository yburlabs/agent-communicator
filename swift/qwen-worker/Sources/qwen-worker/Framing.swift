// The bytes between the app and the speech worker. The Rust side is
// `speech_out_adapters::framing`; all numbers are little-endian.
import Foundation

enum Request {
    case speak(id: UInt64, language: String, text: String)
    case cancel
    /// `folder` is the path of the model files. The app sends a path, not the
    /// files: the model is gigabytes, and MLX reads it from the disk.
    case load(language: String, folder: String, voice: String)
}

struct Reader {
    let handle: FileHandle

    /// Read exactly `count` bytes, or nil at the end of the pipe.
    func bytes(_ count: Int) -> Data? {
        var data = Data()
        while data.count < count {
            guard let part = try? handle.read(upToCount: count - data.count), !part.isEmpty else {
                return nil
            }
            data.append(part)
        }
        return data
    }

    func u32() -> UInt32? {
        bytes(4).map { $0.withUnsafeBytes { UInt32(littleEndian: $0.loadUnaligned(as: UInt32.self)) } }
    }

    func u64() -> UInt64? {
        bytes(8).map { $0.withUnsafeBytes { UInt64(littleEndian: $0.loadUnaligned(as: UInt64.self)) } }
    }

    func blob() -> Data? {
        guard let length = u32() else { return nil }
        return bytes(Int(length))
    }

    func text() -> String? {
        blob().flatMap { String(data: $0, encoding: .utf8) }
    }

    /// The next request, or nil when the app closed the pipe or sent garbage.
    func request() -> Request? {
        guard let tag = bytes(1)?.first else { return nil }
        switch tag {
        case 1:
            guard let id = u64(), let language = text(), let text = text() else { return nil }
            return .speak(id: id, language: language, text: text)
        case 2:
            return .cancel
        case 3:
            guard let language = text(), let config = blob(), blob() != nil,
                  let voice = text(), let extra = u32(), extra == 0
            else { return nil }
            return .load(language: language, folder: String(decoding: config, as: UTF8.self), voice: voice)
        default:
            return nil
        }
    }
}

final class Writer {
    private let handle: FileHandle

    init(_ handle: FileHandle) { self.handle = handle }

    private func put(_ tag: UInt8, _ fields: Data = Data()) {
        var data = Data([tag])
        data.append(fields)
        try? handle.write(contentsOf: data)
    }

    private static func le<T: FixedWidthInteger>(_ value: T) -> Data {
        withUnsafeBytes(of: value.littleEndian) { Data($0) }
    }

    func ready() { put(0) }

    func failed(_ reason: String) {
        let bytes = Data(reason.utf8)
        put(1, Writer.le(UInt32(bytes.count)) + bytes)
    }

    func sentence(id: UInt64, index: UInt32, count: UInt32) {
        put(2, Writer.le(id) + Writer.le(index) + Writer.le(count))
    }

    func audio(id: UInt64, rate: UInt32, samples: [Float]) {
        let body = samples.withUnsafeBufferPointer { Data(buffer: $0) }
        put(3, Writer.le(id) + Writer.le(rate) + Writer.le(UInt32(samples.count)) + body)
    }

    func done(id: UInt64) { put(4, Writer.le(id)) }
}
