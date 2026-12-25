import NatterEngine
import SwiftUI

/// The speech models on offer, with what was measured for each.
struct ModelsView: View {
    let app: AppModel
    @State private var order = Order.accuracy
    @State private var deleting: SpeechModel?

    enum Order: String, CaseIterable { case accuracy = "Accuracy", speed = "Speed", size = "Size" }

    private var models: [SpeechModel] {
        SpeechModel.all.sorted {
            switch order {
            case .accuracy: $0.averageError < $1.averageError
            case .speed: $0.speed > $1.speed
            case .size: $0.megabytes < $1.megabytes
            }
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                HStack {
                    Text("Every model runs on this Mac and knows about a hundred languages.").foregroundStyle(.secondary)
                    Spacer()
                    Picker("Sort by", selection: $order) { ForEach(Order.allCases, id: \.self) { Text($0.rawValue) } }
                        .fixedSize()
                }
                ForEach(models) { model in
                    ModelCard(app: app, model: model) { deleting = model }
                }
                Text("Accuracy is the share of words written correctly in 12 public test recordings per language. Speed is how many seconds of speech are written in one second on a MacBook Pro M3 Pro, running on battery. Yours will differ; the order should not.")
                    .font(.callout).foregroundStyle(.secondary).padding(.top, 6)
            }
            .frame(maxWidth: 760)
            .padding(.horizontal, 28).padding(.vertical, 20)
            .frame(maxWidth: .infinity)
            .animation(.spring(response: 0.35, dampingFraction: 1), value: order)
        }
        .navigationTitle("Models")
        .confirmationDialog(
            "Delete “\(deleting?.name ?? "")”?", isPresented: Binding { deleting != nil } set: { if !$0 { deleting = nil } }
        ) {
            Button("Delete", role: .destructive) { if let deleting { app.deleteModel(deleting.id) } }
        } message: {
            Text("This frees \(deleting?.size ?? ""). You can download it again. Other apps that share the Hugging Face cache lose it too.")
        }
    }
}

private struct ModelCard: View {
    let app: AppModel
    let model: SpeechModel
    let delete: () -> Void

    private var state: AppModel.ModelState { app.state(of: model.id) }
    private var isUsed: Bool { app.preferences.model == model.id }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .top, spacing: 12) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 8) {
                        Text(model.name).font(.page(20))
                        if model == .standard { Text("Recommended").font(.caption).foregroundStyle(.secondary) }
                    }
                    Text(model.detail).font(.callout).foregroundStyle(.secondary)
                }
                Spacer()
                action
            }
            HStack(alignment: .top, spacing: 26) {
                ForEach(["en", "ru", "az"], id: \.self) { code in
                    if let error = model.errors[code] {
                        // Made-up words can take the errors past 100%.
                        let right = max(0, 100 - error)
                        Stat(name: languageName(code), value: "\(Int(right.rounded()))%", share: right / 100)
                    }
                }
                Stat(name: "Speed", value: "\(Int(model.speed.rounded()))×", share: model.speed / SpeechModel.fastest)
                VStack(alignment: .leading, spacing: 4) {
                    Text("Size").font(.caption).foregroundStyle(.secondary)
                    Text(model.size).font(.callout.weight(.medium)).monospacedDigit()
                }
                .frame(width: 70, alignment: .leading)
            }
            if case .failed(let reason) = state { Text(reason).font(.callout).foregroundStyle(.red) }
        }
        .padding(18)
        .background(.background.secondary, in: .rect(cornerRadius: 18))
        .overlay { if isUsed { RoundedRectangle(cornerRadius: 18).strokeBorder(Color.voice, lineWidth: 1.5) } }
    }

    @ViewBuilder private var action: some View {
        switch state {
        case .ready where isUsed:
            Label("In use", systemImage: "checkmark").font(.callout.weight(.medium)).foregroundStyle(Color.voice)
        case .ready:
            HStack {
                Button("Delete", systemImage: "trash", action: delete)
                    .labelStyle(.iconOnly).buttonStyle(.borderless).foregroundStyle(.secondary)
                Button("Use") { app.use(model.id) }
            }
            // Files being transcribed keep the model they started with.
            .disabled(app.files.isRunning || app.dictation.isBusy)
        case .downloading(let share):
            HStack {
                ProgressView(value: share).tint(.voice).frame(width: 110)
                Text(share, format: .percent.precision(.fractionLength(0))).monospacedDigit().foregroundStyle(.secondary)
                Button("Cancel", systemImage: "xmark") { app.cancelDownload(model.id) }
                    .labelStyle(.iconOnly).buttonStyle(.borderless).foregroundStyle(.secondary)
            }
        case .unknown: ProgressView().controlSize(.small)
        case .missing: Button("Download") { app.use(model.id) }
        case .failed: Button("Try again") { app.use(model.id) }
        }
    }
}

private struct Stat: View {
    let name: String
    let value: String
    let share: Double

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(name).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            Text(value).font(.callout.weight(.medium)).monospacedDigit()
            Capsule().fill(.quaternary).frame(height: 4)
                .overlay(alignment: .leading) {
                    GeometryReader { Capsule().fill(Color.voice).frame(width: $0.size.width * min(max(share, 0), 1)) }
                }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

extension SpeechModel {
    var averageError: Double { errors.values.reduce(0, +) / Double(max(1, errors.count)) }
    var size: String { Int64(megabytes * 1_000_000).formatted(.byteCount(style: .file)) }
    static let fastest = all.map(\.speed).max() ?? 1
}
