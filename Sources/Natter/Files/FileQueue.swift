import Foundation
import NatterCore
import NatterEngine
import Observation

/// Transcribes files one after another, giving way whenever someone dictates.
@Observable
final class FileQueue {
    struct Job: Identifiable {
        enum State: Equatable { case waiting, reading, transcribing(Double), failed(String) }
        let id = UUID()
        let url: URL
        var state = State.waiting
        var text = ""
        var name: String { url.lastPathComponent }
    }

    private(set) var jobs: [Job] = []
    @ObservationIgnored private unowned let app: AppModel
    @ObservationIgnored private var runner: Task<Void, Never>?
    @ObservationIgnored private var current: (id: UUID, task: Task<Void, any Error>)?

    init(app: AppModel) { self.app = app }

    var isRunning: Bool { runner != nil }

    func add(_ urls: [URL]) {
        jobs += urls.map { Job(url: $0) }
        if runner == nil { runner = Task { await run(); runner = nil } }
    }

    func remove(_ id: UUID) {
        if current?.id == id { current?.task.cancel() }
        jobs.removeAll { $0.id == id }
    }

    private func run() async {
        while let job = jobs.first(where: { $0.state == .waiting }) {
            let task = Task { try await transcribe(job) }
            current = (job.id, task)
            do {
                try await task.value
                jobs.removeAll { $0.id == job.id }
            } catch is CancellationError {
                jobs.removeAll { $0.id == job.id }
            } catch {
                update(job.id) { $0.state = .failed(error.localizedDescription) }
            }
            current = nil
        }
        app.engineIsIdle()
    }

    private func transcribe(_ job: Job) async throws {
        update(job.id) { $0.state = .reading }
        let url = job.url
        let samples = try await Task.detached { try await MediaDecoder.samples(from: url) }.value
        try Task.checkCancellation()
        update(job.id) { $0.state = .transcribing(0) }
        app.engineIsNeeded()
        guard await app.loadEngine() else { throw EngineError.notLoaded }
        let options = DecodeOptions(
            languages: app.preferences.languages, prompt: app.preferences.words.joined(separator: ", "), timestamps: true)
        let transcript = try await app.engine.transcribe(
            samples, options: options,
            beforeBatch: { [weak app] in
                while await app?.dictation.isBusy == true, !Task.isCancelled {
                    try? await Task.sleep(for: .milliseconds(150))
                }
            },
            progress: { [weak self] share, partial in
                Task { @MainActor in
                    self?.update(job.id) {
                        $0.state = .transcribing(share)
                        $0.text = partial.segments.suffix(3).map(\.text).joined(separator: " ")
                    }
                }
            })
        app.record(HistoryEntry(
            kind: .file, transcript: transcript, source: job.name, bookmark: try? job.url.bookmarkData(), duration: Double(samples.count) / 16_000))
    }

    private func update(_ id: UUID, _ change: (inout Job) -> Void) {
        if let index = jobs.firstIndex(where: { $0.id == id }) { change(&jobs[index]) }
    }
}
