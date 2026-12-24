/// Finds the point where a decoder got stuck repeating itself.
public enum RepetitionGuard {
    /// If `tokens` ends in the same group of 1...`maxPeriod` tokens repeated over
    /// and over, the count of tokens to keep: everything before the loop plus one
    /// copy of the group. `nil` when it doesn't.
    public static func loopCut(in tokens: [Int], maxPeriod: Int = 24, minTokens: Int = 18) -> Int? {
        for period in 1...maxPeriod {
            // Short groups need more copies: "no no no" is ordinary speech.
            let copies = max(4, (minTokens + period - 1) / period)
            let length = period * copies
            guard tokens.count >= length else { continue }
            let tail = tokens.suffix(length)
            let first = tail.startIndex
            guard tail.indices.dropFirst(period).allSatisfy({ tokens[$0] == tokens[$0 - period] }) else { continue }
            var start = first
            while start > 0, tokens[start - 1] == tokens[start - 1 + period] { start -= 1 }
            return start + period
        }
        return nil
    }
}
