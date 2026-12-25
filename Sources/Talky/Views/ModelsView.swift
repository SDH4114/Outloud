import SpeechCore
import SpeechEngine
import SwiftUI

/// The speech models as one table: on this Mac first, then those to download.
struct ModelsView: View {
    let app: AppModel
    @State private var query = ""
    @State private var order = Order.best
    @State private var deleting: SpeechModel?
    @State private var asksForRepository = false
    @State private var repository = ""

    enum Order: Equatable { case best, language(String), speed, size }

    /// Languages show up as they are spoken.
    private var languages: [String] {
        var codes = app.spoken.map(\.code)
        for code in app.preferences.languages where !codes.contains(code) { codes.append(code) }
        return Array(codes.prefix(4))
    }

    private var isFiltering: Bool { !query.trimmingCharacters(in: .whitespaces).isEmpty }

    private func models(onThisMac: Bool) -> [SpeechModel] {
        app.models
            .filter { model in
                let isHere = if case .ready = app.state(of: model.id) { true } else { false }
                return isHere == onThisMac && (!isFiltering || model.name.localizedStandardContains(query.trimmingCharacters(in: .whitespaces)))
            }
            .sorted { rank($0) < rank($1) }
    }

    /// Smaller comes first. What was never measured goes last.
    private func rank(_ model: SpeechModel) -> Double {
        switch order {
        case .best: model.averageError(in: languages)
        case .language(let code): model.errors[code] ?? .infinity
        case .speed: model.speed == 0 ? .infinity : -model.speed
        case .size: Double(model.megabytes)
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                SpokenLanguages(app: app)
                VStack(spacing: 0) {
                    HStack(spacing: 10) {
                        Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                        TextField("Search models", text: $query).textFieldStyle(.plain)
                        if app.isAddingModel { ProgressView().controlSize(.small) }
                        Menu("Add your own", systemImage: "plus") {
                            Button("From a folder…", action: pickFolder)
                            Button("From Hugging Face…") { asksForRepository = true }
                        }
                        .fixedSize()
                    }
                    .padding(.horizontal, 16).padding(.vertical, 12)
                    Divider()
                    section("On this Mac", models(onThisMac: true), showsHeads: true)
                    let others = models(onThisMac: false)
                    if !others.isEmpty {
                        Divider().padding(.top, 6)
                        section("To download", others, showsHeads: false)
                    }
                }
                .padding(.bottom, 6)
                .background(.background.secondary.opacity(0.6), in: .rect(cornerRadius: 14))
                .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(.separator))
                Text("Drop a folder with a Whisper model here to add it.").font(.callout).foregroundStyle(.secondary)
            }
            .frame(maxWidth: 860)
            .padding(.horizontal, 28).padding(.vertical, 20)
            .frame(maxWidth: .infinity)
        }
        .navigationTitle("Models")
        .task { await app.findModels() }
        .confirmationDialog(
            "Delete “\(deleting?.name ?? "")”?", isPresented: Binding { deleting != nil } set: { if !$0 { deleting = nil } }
        ) {
            Button(deleting?.isFolder == true ? "Remove from the list" : "Delete", role: .destructive) {
                if let deleting { app.deleteModel(deleting.id) }
            }
        } message: {
            if deleting?.isFolder == true {
                Text("The folder itself stays where it is.")
            } else {
                Text("This frees \(deleting?.size ?? ""). Other apps that share the Hugging Face cache lose it too.")
            }
        }
        .alert("Add a model from Hugging Face", isPresented: $asksForRepository) {
            TextField("Repository", text: $repository, prompt: Text(verbatim: "mlx-community/whisper-small-asr-8bit"))
            Button("Add") {
                app.addModel(repository: repository)
                repository = ""
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Its name or address. Any multilingual Whisper model with .safetensors files works.")
        }
    }

    @ViewBuilder private func section(_ title: LocalizedStringKey, _ models: [SpeechModel], showsHeads: Bool) -> some View {
        HStack(spacing: ModelRow.spacing) {
            Text(title).textCase(.uppercase).frame(maxWidth: .infinity, alignment: .leading).padding(.leading, ModelRow.markWidth + 12)
            if showsHeads {
                ForEach(languages, id: \.self) { code in head(Text(verbatim: code.uppercased()), .language(code), ModelRow.gradeWidth).help(languageName(code)) }
                head(Text("Speed"), .speed, ModelRow.speedWidth)
                head(Text("Size"), .size, ModelRow.sizeWidth)
                Legend().frame(width: ModelRow.actionWidth)
            }
        }
        .font(.caption.weight(.medium)).foregroundStyle(.secondary)
        .padding(.horizontal, 16).padding(.top, 14).padding(.bottom, 4)
        if models.isEmpty {
            Text(isFiltering ? "Nothing matches" : "Nothing yet. Download one below.")
                .foregroundStyle(.secondary).padding(.vertical, 10).frame(maxWidth: .infinity)
        }
        ForEach(models) { model in ModelRow(app: app, model: model, languages: languages) { deleting = model } }
    }

    /// A column's name sorts by it; once more goes back to the best first.
    private func head(_ name: Text, _ column: Order, _ width: CGFloat) -> some View {
        Button { order = order == column ? .best : column } label: {
            name.textCase(.uppercase).foregroundStyle(order == column ? AnyShapeStyle(Color.voice) : AnyShapeStyle(.secondary))
                .frame(width: width)
        }
        .buttonStyle(.plain)
    }

    private func pickFolder() { FolderPicker.choose { app.addModel(folder: $0) } }
}

/// What the user speaks, learned from their dictations.
private struct SpokenLanguages: View {
    let app: AppModel

    var body: some View {
        if app.spoken.isEmpty {
            Text("Your languages will appear here, with a mark for each model, once you’ve dictated a few times.")
                .font(.callout).foregroundStyle(.secondary)
        } else {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .firstTextBaseline, spacing: 22) {
                    ForEach(app.spoken.prefix(4)) { use in
                        VStack(alignment: .leading, spacing: 1) {
                            Text(languageName(use.code)).font(.page(19))
                            Text("\(use.share.formatted(.percent.precision(.fractionLength(0)))) · \(use.words) words")
                                .font(.caption).foregroundStyle(.secondary).monospacedDigit()
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
                GeometryReader { space in
                    HStack(spacing: 3) {
                        ForEach(Array(app.spoken.prefix(4).enumerated()), id: \.element.id) { i, use in
                            Capsule().fill(Color.voice.opacity(1 - Double(i) * 0.28)).frame(width: max(5, (space.size.width - 9) * use.share))
                        }
                    }
                }
                .frame(height: 5).accessibilityHidden(true)
            }
        }
    }
}

private struct ModelRow: View {
    static let spacing: CGFloat = 10
    static let markWidth: CGFloat = 24, gradeWidth: CGFloat = 38, speedWidth: CGFloat = 82, sizeWidth: CGFloat = 66, actionWidth: CGFloat = 24

    let app: AppModel
    let model: SpeechModel
    let languages: [String]
    let delete: () -> Void
    @State private var isHovered = false

    private var state: AppModel.ModelState { app.state(of: model.id) }
    private var isUsed: Bool { app.preferences.model == model.id }
    /// Files being transcribed keep the model they started with.
    private var isLocked: Bool { app.files.isRunning || app.dictation.isBusy }

    var body: some View {
        HStack(spacing: Self.spacing) {
            mark.frame(width: Self.markWidth).padding(.trailing, 2)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 8) {
                    Text(verbatim: model.name).fontWeight(.semibold).lineLimit(1)
                    if model == .standard {
                        Text("Recommended").font(.caption2.weight(.medium)).padding(.horizontal, 7).padding(.vertical, 1)
                            .overlay(Capsule().strokeBorder(.tertiary)).foregroundStyle(.secondary)
                    }
                }
                line.font(.callout).foregroundStyle(.secondary).lineLimit(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            ForEach(languages, id: \.self) { code in GradeMark(language: code, errors: model.errors[code]).frame(width: Self.gradeWidth) }
            SpeedBars(speed: model.speed).frame(width: Self.speedWidth)
            Text(verbatim: model.size).font(.callout).foregroundStyle(.secondary).monospacedDigit().frame(width: Self.sizeWidth)
            action.frame(width: Self.actionWidth)
        }
        .padding(.horizontal, 10).padding(.vertical, 9)
        .background(isUsed || isHovered ? AnyShapeStyle(.quaternary.opacity(isUsed ? 0.8 : 0.4)) : AnyShapeStyle(.clear), in: .rect(cornerRadius: 10))
        .padding(.horizontal, 6)
        .contentShape(.rect)
        .onHover { isHovered = $0 }
        .onTapGesture(perform: press)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isUsed ? [.isButton, .isSelected] : .isButton)
        .accessibilityAction(.default, press)
        .contextMenu {
            if case .ready = state, !isUsed {
                Button("Use", action: press).disabled(isLocked)
                Button("Delete", role: .destructive, action: delete).disabled(isLocked)
            }
        }
    }

    private func press() {
        switch state {
        case .ready where isUsed, .downloading, .unknown: break
        case .ready: if !isLocked { app.use(model.id) }
        case .missing, .failed: app.use(model.id)
        }
    }

    @ViewBuilder private var line: some View {
        switch state {
        case .downloading(let share):
            let percent = share.formatted(.percent.precision(.fractionLength(0)))
            Text(app.wanted == model.id ? "\(percent) downloaded, then it’s used" : "\(percent) downloaded").monospacedDigit()
        case .failed(let reason): Text(verbatim: reason).foregroundStyle(.red).help(reason)
        default: Text(LocalizedStringKey(model.detail)).help(Text(LocalizedStringKey(model.detail)))
        }
    }

    @ViewBuilder private var mark: some View {
        switch state {
        case .ready where isUsed: Image(systemName: "checkmark.circle.fill").font(.title3).foregroundStyle(.white, Color.voice)
        case .ready: Image(systemName: "circle").font(.title3).foregroundStyle(.tertiary)
        case .downloading(let share):
            Circle().stroke(.quaternary, lineWidth: 2.5)
                .overlay { Circle().trim(from: 0, to: share).stroke(Color.voice, style: .init(lineWidth: 2.5, lineCap: .round)).rotationEffect(.degrees(-90)) }
                .frame(width: 17, height: 17)
        case .unknown: ProgressView().controlSize(.small)
        case .missing: Image(systemName: isHovered ? "arrow.down.circle.fill" : "arrow.down.circle").font(.title3).foregroundStyle(isHovered ? AnyShapeStyle(Color.voice) : AnyShapeStyle(.tertiary))
        case .failed: Image(systemName: "arrow.clockwise.circle").font(.title3).foregroundStyle(.red)
        }
    }

    @ViewBuilder private var action: some View {
        switch state {
        case .ready where !isUsed:
            Button("Delete", systemImage: "trash", action: delete).disabled(isLocked)
                .labelStyle(.iconOnly).buttonStyle(.borderless).foregroundStyle(.secondary).opacity(isHovered ? 1 : 0.4)
        case .downloading:
            Button("Cancel", systemImage: "xmark") { app.cancelDownload(model.id) }
                .labelStyle(.iconOnly).buttonStyle(.borderless).foregroundStyle(.secondary)
        default: Color.clear.frame(height: 1)
        }
    }
}

/// A–F, the better the bolder.
private struct GradeMark: View {
    let language: String
    let errors: Double?

    var body: some View {
        if let errors {
            let letter = Grade.letter(errors: errors)
            let shape = RoundedRectangle(cornerRadius: 7)
            Text(verbatim: letter)
                .font(.system(.callout, design: .rounded, weight: .bold))
                .foregroundStyle(letter.hasPrefix("A") ? AnyShapeStyle(.background) : AnyShapeStyle(.primary))
                .frame(width: 34, height: 25)
                .background {
                    switch letter.first {
                    case "A": shape.fill(.primary)
                    case "B": shape.fill(.quaternary)
                    case "C": shape.strokeBorder(.tertiary, lineWidth: 1.5)
                    case "D": shape.strokeBorder(.tertiary, style: .init(lineWidth: 1.5, dash: [3, 3]))
                    default: EmptyView()
                    }
                }
                .help("\(languageName(language)): \(max(0, Int((100 - errors).rounded())))% of words right")
        } else {
            Text(verbatim: "—").foregroundStyle(.tertiary).help("\(languageName(language)): not measured")
        }
    }
}

private struct SpeedBars: View {
    let speed: Double
    private var level: Int { [5, 9, 20, 45].count { speed >= $0 } }

    var body: some View {
        if speed > 0 {
            HStack(alignment: .bottom, spacing: 2.5) {
                ForEach(1...4, id: \.self) { i in
                    RoundedRectangle(cornerRadius: 1.5).fill(i <= level ? AnyShapeStyle(.primary) : AnyShapeStyle(.quaternary))
                        .frame(width: 4, height: 3 + CGFloat(i) * 3.5)
                }
            }
            .help("\(Int(speed.rounded())) seconds of speech in one second")
            .accessibilityElement().accessibilityLabel("Speed \(level) of 4")
        } else {
            Text(verbatim: "—").foregroundStyle(.tertiary).help("Speed: not measured")
        }
    }
}

private struct Legend: View {
    @State private var isOpen = false

    var body: some View {
        Button("What the marks mean", systemImage: "questionmark.circle") { isOpen.toggle() }
            .labelStyle(.iconOnly).buttonStyle(.plain).font(.body)
            .popover(isPresented: $isOpen, arrowEdge: .bottom) {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Accuracy").font(.headline)
                    Text("The share of words written correctly in 12 public test recordings per language.").foregroundStyle(.secondary)
                    Grid(alignment: .leading, horizontalSpacing: 14, verticalSpacing: 5) {
                        ForEach([("A", "92.5%"), ("B", "82%"), ("C", "73%"), ("D", "65%")], id: \.0) { letter, share in
                            GridRow {
                                Text(verbatim: letter).fontWeight(.bold)
                                Text("from \(share)").foregroundStyle(.secondary)
                            }
                        }
                    }
                    Text("Speed").font(.headline).padding(.top, 4)
                    Text("Measured on a MacBook Pro M3 Pro on battery. A dash means it was never measured.").foregroundStyle(.secondary)
                }
                .font(.callout).textCase(nil).frame(width: 270).padding(16)
            }
    }
}

extension SpeechModel {
    /// Over `languages` where any was measured, otherwise over all that were.
    func averageError(in languages: [String]) -> Double {
        let own = languages.compactMap { errors[$0] }
        let used = own.isEmpty ? Array(errors.values) : own
        return used.isEmpty ? .infinity : used.reduce(0, +) / Double(used.count)
    }
    var size: String { megabytes == 0 ? "—" : Int64(megabytes * 1_000_000).formatted(.byteCount(style: .file)) }
}

/// Where the chosen model stands, with the button that moves it along. For the first run.
struct ModelStatus: View {
    let app: AppModel

    var body: some View {
        switch app.model {
        case .unknown: ProgressView().controlSize(.small)
        case .ready: Label("Ready", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
        case .missing: Button("Download") { app.download(app.preferences.model) }.buttonStyle(.borderedProminent).tint(.voice)
        case .downloading(let share):
            HStack {
                ProgressView(value: share).tint(.voice)
                Text(share, format: .percent.precision(.fractionLength(0))).monospacedDigit().foregroundStyle(.secondary)
            }
        case .failed(let reason):
            VStack(alignment: .leading) {
                Text(reason).foregroundStyle(.red)
                Button("Try again") { app.download(app.preferences.model) }
            }
        }
    }
}
