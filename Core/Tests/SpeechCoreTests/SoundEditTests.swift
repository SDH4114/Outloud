import Foundation
import Testing
@testable import SpeechCore

struct SoundEditTests {
    private let second = SoundSource.rate

    /// Stereo sound whose left channel is `left` and right its negative.
    private func source(_ count: Int, _ left: (Int) -> Float) -> SoundSource {
        SoundSource(samples: (0..<count).flatMap { [left($0), -left($0)] })
    }

    /// Left channel only.
    private func left(_ edit: SoundEdit, _ range: Range<Int>? = nil) -> [Float] {
        let range = range ?? 0..<edit.count
        var out = [Float](repeating: 9, count: range.count * 2)
        out.withUnsafeMutableBufferPointer { edit.render(range, into: $0) }
        return stride(from: 0, to: out.count, by: 2).map { out[$0] }
    }

    /// Speech-like: a tone where `isLoud` says so, faint noise elsewhere.
    private func speech(_ seconds: Double, _ isLoud: @escaping (Double) -> Bool) -> SoundEdit {
        SoundEdit(source(Int(seconds * Double(second))) { i in
            isLoud(Double(i) / Double(second)) ? 0.1 * sin(Float(i) * 0.05) : (i % 2 == 0 ? 0.0005 : -0.0005)
        })
    }

    @Test func untouchedSoundComesOutTheSame() {
        let edit = SoundEdit(source(5000) { Float($0) })
        #expect(left(edit) == (0..<5000).map(Float.init))
        #expect(left(edit, 4998..<5002) == [4998, 4999, 0, 0], "silence past the end")
        #expect(!edit.isMono)
        #expect(SoundEdit(SoundSource(samples: [1, 1, 2, 2])).isMono)
    }

    @Test func cutsAndPastesGoWhereTheyShould() {
        let edit = SoundEdit(source(10_000) { Float($0) })
        let cut = edit.replacing(2000..<5000)
        #expect(cut.count == 7000)
        #expect(left(cut)[1000] == 1000 && left(cut)[4000] == 7000)
        let back = cut.replacing(2000..<2000, with: edit.copy(2000..<5000))
        #expect(back.count == 10_000)
        #expect(left(back) == left(edit), "put back, the pieces join without a trace")
        #expect(edit.replacing(0..<10_000).count == 0)
        #expect(edit.silencing(1000..<3000).count == 10_000)
        #expect(left(edit.silencing(1000..<3000))[1000..<3000].allSatisfy { $0 == 0 })
    }

    @Test func cutsDontClick() {
        let samples = left(SoundEdit(source(10_000) { _ in 1 }).replacing(2000..<5000))
        let jump = zip(samples, samples.dropFirst()).map { abs($0 - $1) }.max()!
        #expect(jump <= 1 / Float(SoundEdit.edge) * 1.01)
        #expect(samples[1500] == 1 && samples[2500] == 1 && samples.first == 1 && samples.last == 1)
    }

    @Test func piecesRenderLikeTheWhole() {
        let edit = SoundEdit(source(20_000) { sin(Float($0) * 0.01) })
            .replacing(3000..<4000).fading(1000..<9000, in: true).amplifying(5000..<12_000, by: 0.5).silencing(9000..<9100)
        let whole = left(edit)
        var pieces: [Float] = []
        for start in stride(from: 0, to: edit.count, by: 777) { pieces += left(edit, start..<min(start + 777, edit.count)) }
        #expect(zip(whole, pieces).allSatisfy { abs($0 - $1) < 1e-4 })
        #expect(whole.count == pieces.count)
    }

    @Test func fadesSurviveBeingCut() {
        let edit = SoundEdit(source(10_000) { _ in 1 }).fading(0..<10_000, in: true)
        #expect(abs(left(edit)[5000] - 0.5) < 0.001)
        #expect(abs(left(edit.replacing(0..<2500))[2500] - 0.5) < 0.001)
        let both = edit.fading(0..<10_000, in: false)
        #expect(abs(left(both)[5000] - 0.25) < 0.001)
    }

    @Test func loudnessFollowsTheEdit() {
        let edit = SoundEdit(source(100_000) { ($0 / 50) % 2 == 0 ? 0.5 : -0.5 })
        for range in [0..<100, 0..<5000, 0..<100_000, 99_999..<100_000] {
            #expect(abs(edit.loudness(range).peak - 0.5) < 1e-4)
            #expect(abs(edit.loudness(range).level - 0.5) < 1e-3)
        }
        #expect(abs(edit.amplifying(0..<100_000, by: 2).loudness(0..<100_000).peak - 1) < 1e-4)
        #expect(edit.silencing(0..<50_000).loudness(0..<40_000) == Loudness())
        #expect(SoundEdit().loudness(0..<10) == Loudness())
    }

    @Test func longPausesAreShortened() {
        // Two words a second and a half apart, and a short breath that must stay.
        let edit = speech(6) { (1..<2).contains($0) || (3.5..<4).contains($0) || (4.3..<5).contains($0) }
        #expect(edit.pauses(0.7).count == 3)
        let short = edit.shorteningPauses()
        #expect(abs(short.seconds - (0.35 * 3 + 1 + 0.5 + 0.3 + 0.7)) < 0.1)
        #expect(short.shorteningPauses() == short, "a second time changes nothing")
        let silenced = edit.silencing(0..<second)
        #expect(silenced.pauses(0.7) == edit.pauses(0.7), "silence made by editing doesn't hide the other pauses")
        let music = speech(6) { _ in true }
        #expect(music.shorteningPauses() == music)
        #expect(SoundEdit().shorteningPauses() == SoundEdit())
    }

    @Test func aPhraseIsFoundAroundAPlace() {
        let edit = speech(6) { (1..<2).contains($0) || (3.5..<5).contains($0) }
        let phrase = edit.phrase(at: 4 * second)
        #expect(abs(phrase.lowerBound - 3 * second - second / 2) < second / 10)
        #expect(abs(phrase.upperBound - 5 * second) < second / 10)
        #expect(edit.phrase(at: 3 * second).contains(5 * second / 2), "in a pause, the pause itself")
    }

    @Test func normalisingRaisesQuietSpeechWithoutDistortion() {
        let edit = speech(4) { $0 > 1 && $0 < 3 }
        let louder = edit.amplifying(0..<edit.count, by: edit.gainToNormalise(0..<edit.count))
        #expect(abs(louder.loudness(2 * second..<5 * second / 2).level - 0.126) < 0.01)
        #expect(louder.loudness(0..<edit.count).peak <= 0.9)
        #expect(SoundEdit().gainToNormalise(0..<0) == 1)
    }

    @Test func timesReadWell() {
        #expect(SoundClock.text(second * 83 + second / 2) == "1:23.5")
        #expect(SoundClock.text(second * 3723, decimals: 0) == "1:02:03")
        #expect(SoundClock.text(second / 100 * 7, decimals: 2) == "0:00.07")
        #expect(SoundClock.step(3) == 5 && SoundClock.step(9999) == 3600)
    }
}
