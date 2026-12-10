// Cut a text into the sentences that the worker reads one by one. The rule is
// that of `speech_out::split_sentences`: a sentence ends after `.`, `!`, `?`
// or `…` (one or more, with closing quotes) followed by a space or the end of
// the line. A piece with no letter or digit is dropped.
import Foundation

func splitSentences(_ text: String) -> [String] {
    var result: [String] = []
    for line in text.split(whereSeparator: \.isNewline) {
        var current = ""
        let chars = Array(line)
        var index = 0
        while index < chars.count {
            let c = chars[index]
            current.append(c)
            index += 1
            guard isMark(c) else { continue }
            while index < chars.count, isMark(chars[index]) || isCloser(chars[index]) {
                current.append(chars[index])
                index += 1
            }
            if index == chars.count || chars[index].isWhitespace {
                push(&result, current)
                current = ""
            }
        }
        push(&result, current)
    }
    return result
}

private func isMark(_ c: Character) -> Bool { ".!?…".contains(c) }
private func isCloser(_ c: Character) -> Bool { "\"»)'”".contains(c) }

private func push(_ result: inout [String], _ piece: String) {
    let trimmed = piece.trimmingCharacters(in: .whitespaces)
    if trimmed.contains(where: { $0.isLetter || $0.isNumber }) {
        result.append(trimmed)
    }
}
