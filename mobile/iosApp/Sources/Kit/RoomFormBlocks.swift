import SwiftUI

struct RoomFormBlock: View {
    let form: Centraid_Core_V1_RoomForm
    let callbacks: RoomCallbacks

    @Environment(\.saveInHeader) private var saveInHeader
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    private var iconRowLayout: AnyLayout {
        dynamicTypeSize >= Theme.reflowSize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8))
            : AnyLayout(HStackLayout(alignment: .center, spacing: 12))
    }

    /// THE INLINE ADD ROW: a row of the list, its note line under the title, no form around it.
    private var isCaptureRow: Bool { form.fields.first?.infoSelectorID.isEmpty == false }

    var body: some View {
        if isCaptureRow {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(form.fields.enumerated()), id: \.offset) { index, _ in line(index) }
            }
        } else {
            formBody
                .environment(\.roomStacked, form.stacked)
                .environment(\.roomPickedHue, form.fields.first(where: \.hasPreview)?.preview.hueKey ?? "")
        }
    }

    private var formBody: some View {
        VStack(alignment: .leading, spacing: 14) {
            if form.fields.contains(where: \.hasIcon) {
                ForEach(Array(Self.iconCards(form.fields).enumerated()), id: \.offset) { _, card in
                    VStack(spacing: 0) {
                        ForEach(Array(card.enumerated()), id: \.offset) { at, index in
                            iconRowLayout {
                                if form.fields[index].hasIcon {
                                    RoomMarkView(mark: mark(form.fields[index].icon), onTap: callbacks.tap, size: 32)
                                }
                                line(index)
                                    .environment(\.roomCardField, true)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, 12)
                            .padding(.vertical, form.fields[index].hasIcon ? 10 : 2)
                            if at < card.count - 1 { KitHairline(inset: 0).padding(.leading, dynamicTypeSize >= Theme.reflowSize || !form.fields[card[at + 1]].hasIcon ? 12 : 56) }
                        }
                    }
                    .kitCard()
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                }
            } else {
                ForEach(Array(Self.runs(form.fields, upTo: leadCount, split: dynamicTypeSize >= Theme.reflowSize).enumerated()), id: \.offset) { _, run in
                    if run.carded {
                        VStack(spacing: 0) {
                            ForEach(Array(run.indices.enumerated()), id: \.offset) { at, index in
                                line(index)
                                    .environment(\.roomCardField, true)
                                    .padding(.horizontal, 16)
                                    .padding(.vertical, 6)
                                if at < run.indices.count - 1 { KitHairline(inset: 16) }
                            }
                        }
                        .kitCard()
                        .padding(.horizontal, CentraidGeometry.pageMargin)
                        ForEach(run.indices.filter { RoomFieldAnswer.stands(in: form.fields[$0]) }, id: \.self) { index in
                            RoomFieldAnswer(field: form.fields[index], onTap: callbacks.tap)
                        }
                    } else {
                        ForEach(run.indices, id: \.self) { index in line(index) }
                    }
                }
            }
            ForEach(form.repeats, id: \.selectorID) { rep in
                RoomRepeatView(repeatGroup: rep, callbacks: callbacks)
            }
            if form.lead > 0 {
                let rows = Array(form.fields.indices.dropFirst(leadCount).prefix { Self.isRow(form.fields[$0]) })
                if !rows.isEmpty {
                    VStack(spacing: 0) {
                        ForEach(Array(rows.enumerated()), id: \.offset) { at, index in
                            line(index)
                                .environment(\.roomCardField, true)
                                .padding(.horizontal, 16)
                            if at < rows.count - 1 { KitHairline(inset: 16) }
                        }
                    }
                    .kitCard()
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                }
                ForEach(Array(form.fields.indices.dropFirst(leadCount + rows.count)), id: \.self) { index in
                    if !form.fields[index].inlineWithPrevious { line(index) }
                }
            }
            switch form.save {
            case .autosave(let autosave)?:
                RoomAutosaveRow(autosave: autosave, onTap: callbacks.tap)
            case .explicit(let explicit)?:
                if !saveInHeader {
                    RoomExplicitSaveRow(explicit: explicit, onTap: callbacks.tap)
                }
            case nil:
                EmptyView()
            }
        }
        .padding(.vertical, 8)
    }

    struct Run {
        var carded: Bool
        var indices: [Int]
    }

    /// THE ONE FORM RULE: fields that are a value under a label stand together in one white card with a
    /// hairline between them; a control with a track of its own (segments, colours, icons) stands bare
    /// between cards. At the largest text each field is its own card, so no row is cut to fit.
    static func runs(_ fields: [Centraid_Core_V1_RoomField], upTo count: Int, split: Bool) -> [Run] {
        var runs: [Run] = []
        for index in fields.indices.prefix(count) where index == 0 || !fields[index].inlineWithPrevious {
            let carded = isCardable(fields[index])
            if carded, !split, !fields[index].startsGroup, let last = runs.last, last.carded {
                runs[runs.count - 1].indices.append(index)
            } else {
                runs.append(Run(carded: carded, indices: [index]))
            }
        }
        return runs
    }

    static func isCardable(_ field: Centraid_Core_V1_RoomField) -> Bool {
        switch field.input {
        case .text(let text)?: return text.kind != .search
        case .choice(let choice)?: return choice.style == .menu
        case .money?, .moment?, .toggle?, .item?, .file?, .secret?: return true
        case nil: return false
        }
    }

    private static func isRow(_ field: Centraid_Core_V1_RoomField) -> Bool {
        switch field.input {
        case .choice(let choice)?: return choice.style == .menu
        case .toggle(let toggle)?: return toggle.disclosure
        case .text(let text)?: return text.row
        default: return false
        }
    }

    private var leadCount: Int { form.lead == 0 ? form.fields.count : min(Int(form.lead), form.fields.count) }

    private func line(_ index: Int) -> some View {
        RoomFieldView(field: form.fields[index], callbacks: callbacks)
            .environment(\.choiceInline, inside(index))
    }

    private func mark(_ glyph: Centraid_Core_V1_RoomGlyph) -> Centraid_Core_V1_RoomMark {
        var mark = Centraid_Core_V1_RoomMark()
        mark.glyph = glyph
        return mark
    }

    /// The fields' cards: each one that starts a group opens the next.
    static func iconCards(_ fields: [Centraid_Core_V1_RoomField]) -> [[Int]] {
        var cards: [[Int]] = []
        for index in fields.indices where index == 0 || !fields[index].inlineWithPrevious {
            if cards.isEmpty || fields[index].startsGroup { cards.append([]) }
            cards[cards.count - 1].append(index)
        }
        return cards
    }

    /// The field drawn under the list above it ("On a date  Thursday 31 December").
    private func inside(_ index: Int) -> AnyView? {
        guard index + 1 < form.fields.count, form.fields[index + 1].inlineWithPrevious else { return nil }
        return AnyView(RoomFieldView(field: form.fields[index + 1], callbacks: callbacks).environment(\.choiceInline, nil))
    }
}

private struct RoomCardFieldKey: EnvironmentKey {
    static let defaultValue = false
}

private struct RoomLabelHiddenKey: EnvironmentKey {
    static let defaultValue = false
}

private struct RoomStackedKey: EnvironmentKey {
    static let defaultValue = false
}

private struct RoomPickedHueKey: EnvironmentKey {
    static let defaultValue = ""
}

extension EnvironmentValues {
    /// The form stands every value under its label and draws its amount large.
    var roomStacked: Bool {
        get { self[RoomStackedKey.self] }
        set { self[RoomStackedKey.self] = newValue }
    }
}

extension EnvironmentValues {
    /// The colour the form has chosen: a glyph picker draws its chosen icon in it.
    var roomPickedHue: String {
        get { self[RoomPickedHueKey.self] }
        set { self[RoomPickedHueKey.self] = newValue }
    }
}

extension EnvironmentValues {
    /// The row's label is spoken, not drawn: a repeated phone or email wears its kind and its value only.
    var roomLabelHidden: Bool {
        get { self[RoomLabelHiddenKey.self] }
        set { self[RoomLabelHiddenKey.self] = newValue }
    }
}

extension EnvironmentValues {
    /// The field is a row of an icon card: it draws on the card, with no box of its own.
    var roomCardField: Bool {
        get { self[RoomCardFieldKey.self] }
        set { self[RoomCardFieldKey.self] = newValue }
    }
}

private struct ChoiceInlineKey: EnvironmentKey {
    static var defaultValue: AnyView? { nil }
}

extension EnvironmentValues {
    var choiceInline: AnyView? {
        get { self[ChoiceInlineKey.self] }
        set { self[ChoiceInlineKey.self] = newValue }
    }
}

struct RoomFieldAnswer: View {
    let field: Centraid_Core_V1_RoomField
    let onTap: (String) -> Void

    static func stands(in field: Centraid_Core_V1_RoomField) -> Bool {
        guard case .text? = field.input else { return false }
        return field.hasAccessory && !field.note.isEmpty
    }

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) {
                words
                Spacer(minLength: 0)
                action
            }
            VStack(alignment: .leading, spacing: 0) {
                words
                action
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, CentraidGeometry.pageMargin + 16)
    }

    private var words: some View {
        Text(field.note)
            .kitType(.meta)
            .foregroundStyle(Surface.body)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier("\(field.selectorID)-note")
    }

    private var action: some View {
        Button { onTap(field.accessory.selectorID) } label: {
            Text(field.accessory.label)
                .kitType(.action)
                .foregroundStyle(Surface.ink)
                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(field.accessory.selectorID)
    }
}

struct RoomFieldView: View {
    let field: Centraid_Core_V1_RoomField
    let callbacks: RoomCallbacks

    @State private var seq: UInt64 = 0
    @Environment(\.roomCardField) private var inCard

    private var captureRow: Bool { !field.infoSelectorID.isEmpty }
    private var captureNote: Bool { field.selectorID == "field/capture_notes" }
    private var margin: CGFloat { captureRow || captureNote ? 14 : inCard ? 0 : CentraidGeometry.pageMargin }

    /// A switch or a choice has no placeholder to carry its hint, so it is a line under it.
    @ViewBuilder
    private var fieldHint: some View {
        if !field.hint.isEmpty {
            Text(field.hint)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, margin)
                .accessibilityIdentifier("\(field.selectorID)-hint")
        }
    }

    private var isNotice: Bool {
        if case .text? = field.input { return false }
        return field.hasAccessory && !field.note.isEmpty
    }

    /// THE NOTIFICATION NOTICE lives inside the Alert row's card: amber words over a hairline pill.
    private var notice: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(field.note)
                .kitType(.meta)
                .foregroundStyle(StateColor.amber.text)
                .fixedSize(horizontal: false, vertical: true)
            Button { callbacks.tap(field.accessory.selectorID) } label: {
                Text(field.accessory.label)
                    .kitType(.action)
                    .foregroundStyle(Surface.ink)
                    .padding(.horizontal, 14)
                    .frame(minHeight: CentraidGeometry.targetMinCoarse)
                    .background(Surface.card, in: Capsule())
                    .overlay(Capsule().strokeBorder(Surface.border, lineWidth: 1))
                    .contentShape(Capsule())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier(field.accessory.selectorID)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .accessibilityIdentifier("\(field.selectorID)-notice")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            fieldStack
            if isNotice { notice }
        }
            .overlay(alignment: .bottomTrailing) {
                if field.hasAccessory && !isNotice && !RoomFieldAnswer.stands(in: field) {
                    Button { callbacks.tap(field.accessory.selectorID) } label: {
                        Text(field.accessory.label)
                            .kitType(.meta)
                            .fontWeight(.semibold)
                            .foregroundStyle(AppAccent.shell.text)
                            .padding(.horizontal, 12)
                            .frame(minHeight: CentraidGeometry.targetMinCoarse)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .padding(.trailing, CentraidGeometry.pageMargin - 4)
                    .accessibilityIdentifier(field.accessory.selectorID)
                }
            }
    }

    private var fieldStack: some View {
        VStack(alignment: .leading, spacing: 4) {
            switch field.input {
            case .text(let text)?:
                RoomTextField(
                    selectorID: field.selectorID,
                    label: field.label,
                    hint: field.hint,
                    note: RoomFieldAnswer.stands(in: field) ? "" : field.note,
                    infoSelectorID: field.infoSelectorID,
                    infoLabel: field.infoLabel,
                    error: field.error,
                    focusedOnAppear: field.focused,
                    text: text,
                    onEdit: { nextSeq, value in
                        callbacks.change(field.selectorID, nextSeq, .text(value))
                    },
                    suffix: field.suffix,
                    preview: field.hasPreview ? field.preview : nil,
                    prominent: field.title,
                    bare: captureRow || captureNote,
                    quiet: captureNote,
                    onTap: callbacks.tap
                )
                .padding(.leading, captureNote ? 14 + 44 + 12 : margin)
                .padding(.trailing, margin)

            case .money(let money)?:
                RoomMoneyField(
                    selectorID: field.selectorID,
                    label: field.label,
                    error: field.error,
                    focusedOnAppear: field.focused,
                    money: money,
                    onEntry: { nextSeq, entry in
                        callbacks.change(field.selectorID, nextSeq, .text(entry))
                    }
                )
                .padding(.horizontal, margin)

            case .moment(let moment)?:
                RoomMomentField(
                    selectorID: field.selectorID,
                    label: field.label,
                    error: field.error,
                    moment: moment,
                    onChange: { nextSeq, value in
                        callbacks.change(field.selectorID, nextSeq, .moment(value))
                    }
                )
                .padding(.horizontal, margin)

            case .choice(let choice)?:
                RoomChoiceBlock(choice: choice, callbacks: callbacks)
                fieldHint

            case .toggle(let toggle)? where toggle.disclosure:
                Button {
                    seq &+= 1
                    callbacks.change(field.selectorID, seq, .flag(!toggle.on))
                } label: {
                    HStack {
                        Text(field.label)
                            .kitType(.row)
                            .foregroundStyle(Surface.ink)
                        Spacer(minLength: 8)
                        CentraidIconView(iconKey: toggle.on ? "ChevronUp" : "ChevronDown", tint: Surface.meta, size: 14)
                    }
                    .padding(.horizontal, margin)
                    .frame(minHeight: CentraidGeometry.targetMinCoarse)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(.isButton)
                .accessibilityIdentifier(field.selectorID)

            case .toggle(let toggle)?:
                Toggle(
                    isOn: Binding(
                        get: { toggle.on },
                        set: { value in
                            seq &+= 1
                            callbacks.change(field.selectorID, seq, .flag(value))
                        }
                    )
                ) {
                    Text(field.label)
                        .kitType(.row)
                        .foregroundStyle(Surface.ink)
                }
                .kitToggle()
                .padding(.horizontal, margin)
                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                .accessibilityIdentifier(field.selectorID)
                fieldHint

            case .item(let pick)?:
                RoomPickField(
                    selectorID: field.selectorID,
                    label: field.label,
                    display: pick.display.isEmpty ? field.hint : pick.display,
                    clearSelectorID: pick.clearSelectorID_p,
                    error: field.error,
                    onTap: callbacks.tap
                )
                .padding(.horizontal, margin)

            case .file(let pick)?:
                RoomPickField(
                    selectorID: field.selectorID,
                    label: field.label,
                    display: pick.display.isEmpty ? field.hint : pick.display,
                    clearSelectorID: pick.clearSelectorID_p,
                    error: field.error,
                    onTap: callbacks.tap
                )
                .padding(.horizontal, margin)

            case .secret(let secret)?:
                RoomSecretField(
                    selectorID: field.selectorID,
                    label: field.label,
                    hint: field.hint,
                    error: field.error,
                    focusedOnAppear: field.focused,
                    secret: secret,
                    onEdit: { nextSeq, value in
                        callbacks.change(field.selectorID, nextSeq, .text(value))
                    },
                    onTap: callbacks.tap
                )
                .padding(.horizontal, margin)

            case nil:
                EmptyView()
            }
        }
    }
}

enum RoomMomentCodec {
    private static func makeFormatter(_ format: String, zone: String) -> DateFormatter {
        let formatter = DateFormatter()
        formatter.calendar = Calendar(identifier: .gregorian)
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = zone.isEmpty ? .current : (TimeZone(identifier: zone) ?? .current)
        formatter.dateFormat = format
        return formatter
    }

    static func parse(_ value: String, kind: Centraid_Core_V1_RoomMomentKind, zone: String) -> Date? {
        guard !value.isEmpty else { return nil }
        let format: String
        switch kind {
        case .time: format = "HH:mm"
        case .dayTime: format = "yyyy-MM-dd'T'HH:mm"
        case .day, .unspecified, .UNRECOGNIZED: format = "yyyy-MM-dd"
        }
        return makeFormatter(format, zone: zone).date(from: value)
    }

    static func encode(_ date: Date, kind: Centraid_Core_V1_RoomMomentKind, zone: String) -> String {
        let format: String
        switch kind {
        case .time: format = "HH:mm"
        case .dayTime: format = "yyyy-MM-dd'T'HH:mm"
        case .day, .unspecified, .UNRECOGNIZED: format = "yyyy-MM-dd"
        }
        return makeFormatter(format, zone: zone).string(from: date)
    }
}

private struct RoomMomentField: View {
    let selectorID: String
    let label: String
    let error: String
    let moment: Centraid_Core_V1_RoomMoment
    let onChange: (UInt64, String) -> Void

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var date = Date()
    @State private var sync = RoomTextSync()
    @Environment(\.roomStacked) private var stacked

    private var components: DatePickerComponents {
        switch moment.kind {
        case .time: return [.hourAndMinute]
        case .dayTime: return [.date, .hourAndMinute]
        case .day, .unspecified, .UNRECOGNIZED: return [.date]
        }
    }

    private var selection: Binding<Date> {
        Binding(
            get: { date },
            set: { next in
                date = next
                let encoded = RoomMomentCodec.encode(next, kind: moment.kind, zone: moment.zone)
                let seq = sync.nextSeq()
                onChange(seq, encoded)
            }
        )
    }

    private func momentChip(_ words: String, components: DatePickerComponents, suffix: String) -> some View {
        Text(words)
            .kitType(.row)
            .foregroundStyle(Surface.ink)
            .padding(.horizontal, 12)
            .frame(minHeight: CentraidGeometry.targetMinCoarse - 4)
            .background(Surface.fill, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay {
                DatePicker("", selection: selection, displayedComponents: components)
                    .labelsHidden()
                    .colorMultiply(.clear)
                    .accessibilityLabel("\(label), \(words)")
                    .accessibilityIdentifier("\(selectorID)-\(suffix)")
            }
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    @ViewBuilder
    private var clearButton: some View {
        if moment.clearable, !moment.value.isEmpty {
            KitIconKey(
                iconKey: "X",
                label: KitWords.DISMISS,
                identifier: "\(selectorID)-clear",
                action: {
                    let seq = sync.nextSeq()
                    onChange(seq, "")
                }
            )
        }
    }

    /// The compact picker is a pill that cannot shrink: at the largest sizes its own text is capped so
    /// the row never grows wider than the card.
    private var reflowedPicker: some View {
        DatePicker("", selection: selection, displayedComponents: components)
            .labelsHidden()
            .kitType(.row)
            .dynamicTypeSize(...DynamicTypeSize.accessibility1)
            .foregroundStyle(Surface.ink)
            .accessibilityLabel(label)
            .accessibilityIdentifier(selectorID)
    }

    /// The board's row: the label over the value, the system's picker under the words.
    private var stackedRow: some View {
        HStack(spacing: 8) {
            RoomStackedValue(label: label, value: moment.display)
                .accessibilityHidden(true)
                .overlay(alignment: .leading) {
                    DatePicker("", selection: selection, displayedComponents: components)
                        .labelsHidden()
                        .colorMultiply(.clear)
                        .accessibilityLabel("\(label), \(moment.display)")
                        .accessibilityIdentifier(selectorID)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            clearButton
            CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 14)
                .accessibilityHidden(true)
        }
        .frame(minHeight: CentraidGeometry.targetMinCoarse)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if moment.value.isEmpty, stacked, !moment.chips {
                stackedRow
                    .onTapGesture {
                        date = Date()
                        onChange(sync.nextSeq(), RoomMomentCodec.encode(date, kind: moment.kind, zone: moment.zone))
                    }
            } else if moment.value.isEmpty {
                Button {
                    let now = Date()
                    date = now
                    let seq = sync.nextSeq()
                    onChange(seq, RoomMomentCodec.encode(now, kind: moment.kind, zone: moment.zone))
                } label: {
                    HStack(spacing: 8) {
                        Text(moment.display.isEmpty ? KitWords.setMoment(label: label) : label)
                            .kitType(.row)
                            .foregroundStyle(Surface.ink)
                        Spacer(minLength: 8)
                        if !moment.display.isEmpty {
                            Text(moment.display)
                                .kitType(.row)
                                .foregroundStyle(Surface.meta)
                        }
                    }
                    .frame(minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier(selectorID)
            } else if stacked, !moment.chips {
                stackedRow
            } else if moment.chips {
                VStack(alignment: .leading, spacing: 8) {
                    Text(label)
                        .kitType(.row)
                        .foregroundStyle(Surface.ink)
                        .accessibilityHidden(true)
                    HStack(spacing: 8) {
                        momentChip(moment.dayLabel, components: [.date], suffix: "day")
                        if !moment.timeLabel.isEmpty {
                            momentChip(moment.timeLabel, components: [.hourAndMinute], suffix: "time")
                        }
                        Spacer(minLength: 0)
                        clearButton
                    }
                }
            } else if dynamicTypeSize >= Theme.reflowSize {
                VStack(alignment: .leading, spacing: 6) {
                    Text(label)
                        .kitType(.row)
                        .foregroundStyle(Surface.ink)
                        .accessibilityHidden(true)
                    ViewThatFits(in: .horizontal) {
                        HStack {
                            reflowedPicker
                            Spacer(minLength: 0)
                            clearButton
                        }
                        VStack(alignment: .leading, spacing: 4) {
                            reflowedPicker
                            clearButton
                        }
                    }
                }
            } else {
                HStack {
                    DatePicker(
                        label,
                        selection: selection,
                        displayedComponents: components
                    )
                    .kitType(.row)
                    .foregroundStyle(Surface.ink)
                    .accessibilityLabel(label)
                    .accessibilityIdentifier(selectorID)
                    clearButton
                }
            }
            if !error.isEmpty {
                Text(error)
                    .kitType(.meta)
                    .foregroundStyle(StateColor.red.text)
            }
        }
        .onAppear {
            if !moment.value.isEmpty {
                if let parsed = RoomMomentCodec.parse(moment.value, kind: moment.kind, zone: moment.zone) {
                    date = parsed
                }
            }
        }
        .onChange(of: moment.value) { _, next in
            if !next.isEmpty {
                if let parsed = RoomMomentCodec.parse(next, kind: moment.kind, zone: moment.zone) {
                    date = parsed
                }
            }
        }
    }
}

struct RoomStackedValue: View {
    let label: String
    let value: String

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(label)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
            Text(value)
                .kitType(.row)
                .foregroundStyle(Surface.ink)
        }
    }
}

private struct RoomPickField: View {
    let selectorID: String
    let label: String
    let display: String
    let clearSelectorID: String
    let error: String
    let onTap: (String) -> Void

    @Environment(\.roomCardField) private var inCard

    @ViewBuilder
    private var cardRow: some View {
        Button { onTap(selectorID) } label: {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(label)
                        .kitType(.row)
                        .foregroundStyle(Surface.ink)
                    if !display.isEmpty {
                        Text(display)
                            .kitType(.meta)
                            .foregroundStyle(Surface.meta)
                            .lineLimit(1)
                    }
                }
                Spacer(minLength: 8)
                CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 14)
            }
            .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(selectorID)
    }

    var body: some View {
        if inCard { cardRow } else { boxed }
    }

    private var boxed: some View {
        VStack(alignment: .leading, spacing: 6) {
            if !label.isEmpty {
                Text(label)
                    .kitType(.meta)
                    .foregroundStyle(Surface.body)
            }
            HStack(spacing: 8) {
                Button { onTap(selectorID) } label: {
                    HStack {
                        Text(display)
                            .kitType(.row)
                            .foregroundStyle(Surface.ink)
                            .lineLimit(1)
                        Spacer(minLength: 8)
                        CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 14)
                    }
                    .padding(.horizontal, 12)
                    .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
                    .background(Surface.card, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline)
                    )
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier(selectorID)

                if !clearSelectorID.isEmpty {
                    KitIconKey(
                        iconKey: "X",
                        label: KitWords.DISMISS,
                        identifier: clearSelectorID,
                        action: { onTap(clearSelectorID) }
                    )
                }
            }
            if !error.isEmpty {
                Text(error)
                    .kitType(.meta)
                    .foregroundStyle(StateColor.red.text)
            }
        }
    }
}

private struct RoomSecretField: View {
    let selectorID: String
    let label: String
    let hint: String
    let error: String
    let focusedOnAppear: Bool
    let secret: Centraid_Core_V1_RoomSecret
    let onEdit: (UInt64, String) -> Void
    let onTap: (String) -> Void

    @State private var typed = ""
    @State private var sync = RoomTextSync()
    @FocusState private var isFocused: Bool
    @Environment(\.roomCardField) private var inCard

    var body: some View {
        VStack(alignment: .leading, spacing: inCard ? 0 : 6) {
            if !label.isEmpty {
                Text(label)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .accessibilityHidden(true)
            }
            HStack(spacing: 8) {
                Group {
                    if secret.masked {
                        // A vault secret must never be offered to the system's password store:
                        // a secure field is read as a password and iOS asks to save it.
                        SecureField(hint, text: $typed.onTyping(edited))
                            .textContentType(.oneTimeCode)
                    } else {
                        TextField(hint, text: $typed.onTyping(edited))
                            .autocorrectionDisabled(true)
                            .textInputAutocapitalization(.never)
                    }
                }
                .focused($isFocused)
                .kitType(.row)
                .foregroundStyle(Surface.ink)
                .padding(.horizontal, inCard ? 0 : 12)
                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                .background {
                    if !inCard { RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Surface.card) }
                }
                .overlay {
                    if !inCard {
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline)
                    }
                }
                .accessibilityLabel(label)
                .accessibilityIdentifier(selectorID)

                if !secret.revealSelectorID.isEmpty {
                    KitIconKey(
                        iconKey: "Eye",
                        label: KitWords.reveal(label: label),
                        identifier: secret.revealSelectorID,
                        action: { onTap(secret.revealSelectorID) }
                    )
                }
            }
            if !error.isEmpty {
                Text(error)
                    .kitType(.meta)
                    .foregroundStyle(StateColor.red.text)
            }
        }
        .onAppear {
            if sync.appear(remoteValue: secret.value, acceptedSeq: secret.acceptedSeq) != nil {
                typed = secret.masked ? "" : secret.value
            }
            if focusedOnAppear { isFocused = true }
        }
        .onChange(of: secret) { _, _ in take() }
    }

    private func edited(_ next: String) {
        guard next != sync.sent else { return }
        onEdit(sync.send(next), next)
    }

    private func take() {
        guard sync.shouldAdoptSecret(
            remoteValue: secret.value,
            acceptedSeq: secret.acceptedSeq,
            localText: typed,
            masked: secret.masked
        ) else { return }
        sync.adopted(secret.value)
        typed = secret.value
    }
}

private struct RoomRepeatView: View {
    /// What the X deletes, spoken with it: the kind and the value of its row ("Delete mobile, +44 20 7946 0000").
    static func deleteLabel(_ group: Centraid_Core_V1_RoomFieldGroup) -> String {
        let named: [String] = group.fields.compactMap { field in
            switch field.input {
            case .choice(let choice)?: choice.options.first(where: \.selected)?.label
            case .text(let text)?: text.value
            default: nil
            }
        }.filter { !$0.isEmpty }
        return named.isEmpty ? KitWords.DELETE : "\(KitWords.DELETE) \(named.joined(separator: ", "))"
    }

    let repeatGroup: Centraid_Core_V1_RoomRepeat
    let callbacks: RoomCallbacks

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.colorScheme) private var scheme
    @Environment(\.appAccent) private var accent

    private var stackLayout: AnyLayout {
        dynamicTypeSize >= Theme.reflowSize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
            : AnyLayout(HStackLayout(alignment: .center, spacing: 12))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if !repeatGroup.label.isEmpty {
                Text(repeatGroup.label)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .padding(.horizontal, CentraidGeometry.pageMargin)
            }
            if !repeatGroup.rows.isEmpty {
                VStack(spacing: 0) {
                    ForEach(Array(repeatGroup.rows.enumerated()), id: \.element.selectorID) { at, group in
                        HStack(alignment: .center, spacing: 8) {
                            VStack(alignment: .leading, spacing: 4) {
                                if group.row, group.fields.count >= 2 {
                                    stackLayout {
                                        RoomFieldView(field: group.fields[0], callbacks: callbacks)
                                            .fixedSize(horizontal: dynamicTypeSize < Theme.reflowSize, vertical: false)
                                        RoomFieldView(field: group.fields[1], callbacks: callbacks)
                                    }
                                }
                                ForEach(group.fields.dropFirst(group.row ? 2 : 0), id: \.selectorID) { field in
                                    RoomFieldView(field: field, callbacks: callbacks)
                                }
                            }
                            .environment(\.roomCardField, true)
                            .environment(\.roomLabelHidden, true)
                            if !group.removeSelectorID.isEmpty {
                                KitIconKey(
                                    iconKey: "X",
                                    label: Self.deleteLabel(group),
                                    identifier: group.removeSelectorID,
                                    action: { callbacks.tap(group.removeSelectorID) }
                                )
                            }
                        }
                        .padding(.horizontal, 16)
                        .padding(.vertical, 6)
                        .modifier(OptionalIdentifier(identifier: group.selectorID))
                        if at < repeatGroup.rows.count - 1 { KitHairline(inset: 16) }
                    }
                }
                .kitCard()
                .padding(.horizontal, CentraidGeometry.pageMargin)
            }
            if !repeatGroup.note.isEmpty {
                Text(repeatGroup.note)
                    .kitType(.meta)
                    .foregroundStyle(RoomToneStyle.color(repeatGroup.noteTone, scheme: scheme, accent: accent, neutral: Surface.meta))
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .accessibilityIdentifier("\(repeatGroup.selectorID)/note")
            }
            if repeatGroup.hasAdd, !repeatGroup.add.label.isEmpty {
                Button { callbacks.tap(repeatGroup.add.selectorID) } label: {
                    HStack(spacing: 8) {
                        CentraidIconView(iconKey: repeatGroup.add.icon, tint: Surface.ink, size: 18)
                        Text(repeatGroup.add.label)
                            .kitType(.action)
                            .foregroundStyle(Surface.ink)
                    }
                    .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: repeatGroup.add.quiet ? .center : .leading)
                    .overlay { if repeatGroup.add.quiet { Capsule().stroke(Surface.border, lineWidth: 1) } }
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(.isButton)
                .disabled(!repeatGroup.add.enabled)
                .accessibilityIdentifier(repeatGroup.add.selectorID)
            }
        }
        .modifier(OptionalIdentifier(identifier: repeatGroup.selectorID))
    }
}

private struct RoomAutosaveRow: View {
    let autosave: Centraid_Core_V1_RoomAutosave
    let onTap: (String) -> Void

    var body: some View {
        if !autosave.label.isEmpty || !autosave.reloadLabel.isEmpty {
            HStack(spacing: 8) {
                if autosave.phase == .saving {
                    KitSpinner(label: autosave.label)
                } else if !autosave.label.isEmpty {
                    Text(autosave.label)
                        .kitType(.meta)
                        .foregroundStyle(autosave.refused ? StateColor.red.text : Surface.meta)
                }
                Spacer(minLength: 0)
                if !autosave.reloadLabel.isEmpty, !autosave.reloadSelectorID.isEmpty {
                    KitLink(label: autosave.reloadLabel, dense: true, identifier: autosave.reloadSelectorID) {
                        onTap(autosave.reloadSelectorID)
                    }
                }
            }
            .padding(.horizontal, CentraidGeometry.pageMargin)
        }
    }
}

private struct RoomExplicitSaveRow: View {
    let explicit: Centraid_Core_V1_RoomExplicitSave
    let onTap: (String) -> Void

    var body: some View {
        VStack(spacing: 8) {
            if !explicit.saveLabel.isEmpty {
                KitInkButton(
                    label: explicit.saveLabel,
                    identifier: explicit.saveSelectorID,
                    action: { onTap(explicit.saveSelectorID) }
                )
                .disabled(!explicit.saveEnabled)
            }
            if !explicit.cancelLabel.isEmpty {
                KitLink(
                    label: explicit.cancelLabel,
                    rung: .key,
                    tint: Surface.ink,
                    identifier: explicit.cancelSelectorID,
                    action: { onTap(explicit.cancelSelectorID) }
                )
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 8)
    }
}
