import SwiftUI

struct RoomFieldFrame: ViewModifier {
    var horizontal: CGFloat = 0
    var vertical: CGFloat = 0
    var icon: Centraid_Core_V1_RoomGlyph?
    var topAligned = false

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    @ViewBuilder func body(content: Content) -> some View {
        if let icon {
            let layout = dynamicTypeSize >= Theme.reflowSize
                ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8))
                : AnyLayout(HStackLayout(alignment: topAligned ? .top : .center, spacing: 12))
            layout {
                RoomMarkView(mark: mark(icon), onTap: { _ in }, size: 32)
                content
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, horizontal)
            .padding(.vertical, vertical)
        } else {
            content.padding(.horizontal, horizontal).padding(.vertical, vertical)
        }
    }

    private func mark(_ glyph: Centraid_Core_V1_RoomGlyph) -> Centraid_Core_V1_RoomMark {
        var mark = Centraid_Core_V1_RoomMark()
        mark.glyph = glyph
        return mark
    }
}

struct RoomFormBlock: View {
    let form: Centraid_Core_V1_RoomForm
    let callbacks: RoomCallbacks

    @Environment(\.saveInHeader) private var saveInHeader
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.roomReveal) private var reveal
    @Environment(\.roomPageHeight) private var pageHeight

    /// THE INLINE ADD ROW: a row of the list, its note line under the title, no form around it.
    private var isCaptureRow: Bool { form.fields.first?.infoSelectorID.isEmpty == false }

    var body: some View {
        if isCaptureRow {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(form.fields.enumerated()), id: \.offset) { index, _ in line(index) }
            }
            .id("capture-row")
            .onChange(of: dynamicTypeSize) { _, _ in reveal?.show("capture-row") }
            .onChange(of: pageHeight) { was, now in
                if now < was { reveal?.show("capture-row") }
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
                            let field = form.fields[index]
                            cardLine(index, frame: RoomFieldFrame(
                                horizontal: 12,
                                vertical: field.hasIcon ? 10 : 2,
                                icon: field.hasIcon ? field.icon : nil,
                                topAligned: field.text.kind == .paragraph
                            ))
                            if at < card.count - 1 { KitHairline(inset: 0).padding(.leading, dynamicTypeSize >= Theme.reflowSize || !form.fields[card[at + 1]].hasIcon ? 12 : 56) }
                        }
                    }
                    .kitCard()
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                }
            } else {
                carded(0 ..< leadCount)
            }
            ForEach(form.repeats, id: \.selectorID) { rep in
                RoomRepeatView(repeatGroup: rep, callbacks: callbacks)
            }
            carded(leadCount ..< form.fields.count)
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

    private func carded(_ range: Range<Int>) -> some View {
        let runs = Self.runs(form.fields, in: range, split: dynamicTypeSize >= Theme.reflowSize)
        return ForEach(Array(runs.enumerated()), id: \.offset) { _, run in
            if run.carded {
                VStack(spacing: 0) {
                    ForEach(Array(run.indices.enumerated()), id: \.offset) { at, index in
                        cardLine(index, frame: RoomFieldFrame(horizontal: 16, vertical: 6))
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

    struct Run {
        var carded: Bool
        var indices: [Int]
    }

    /// THE ONE FORM RULE: fields that are a value under a label stand together in one white card with a
    /// hairline between them; a control with a track of its own (segments, colours, icons) stands bare
    /// between cards. At the largest text each field is its own card, so no row is cut to fit.
    static func runs(_ fields: [Centraid_Core_V1_RoomField], in range: Range<Int>, split: Bool) -> [Run] {
        var runs: [Run] = []
        for index in range where index == range.lowerBound || !fields[index].inlineWithPrevious {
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
        case .money?, .moment?, .toggle?, .item?, .file?, .secret?, .slider?: return true
        case nil: return false
        }
    }

    private var leadCount: Int { form.lead == 0 ? form.fields.count : min(Int(form.lead), form.fields.count) }

    private func line(_ index: Int) -> some View {
        RoomFieldView(field: form.fields[index], callbacks: callbacks)
            .environment(\.choiceInline, inside(index))
    }

    private func cardLine(_ index: Int, frame: RoomFieldFrame) -> some View {
        let single = Self.hasSingleTarget(form.fields, at: index)
        return RoomFieldView(field: form.fields[index], callbacks: callbacks, buttonFrame: single ? frame : RoomFieldFrame())
            .environment(\.choiceInline, inside(index))
            .environment(\.roomCardField, true)
            .modifier(single ? RoomFieldFrame() : frame)
    }

    static func hasSingleTarget(_ fields: [Centraid_Core_V1_RoomField], at index: Int) -> Bool {
        let field = fields[index]
        guard !field.hasAccessory, field.infoSelectorID.isEmpty, !field.inlineWithPrevious,
              index + 1 == fields.count || !fields[index + 1].inlineWithPrevious else { return false }
        switch field.input {
        case .choice(let choice)?: return choice.style == .menu && field.hint.isEmpty
        case .toggle(let toggle)?: return toggle.disclosure
        case .item(let pick)?:
            return pick.clearSelectorID_p.isEmpty && (!pick.valueAtEnd || field.hint.isEmpty)
        case .file(let pick)?: return pick.clearSelectorID_p.isEmpty
        default: return false
        }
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

private struct RoomOneLineKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    /// The field shares one line with another: what was picked alone, or an amount at the line's end.
    var roomOneLine: Bool {
        get { self[RoomOneLineKey.self] }
        set { self[RoomOneLineKey.self] = newValue }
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
    var buttonFrame = RoomFieldFrame()

    @State private var seq: UInt64 = 0
    @Environment(\.roomCardField) private var inCard
    @Environment(\.roomReveal) private var reveal

    private func revealIfFocused() {
        if field.focused { reveal?.show(field.selectorID) }
    }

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

    private var isSecret: Bool {
        if case .secret? = field.input { return true }
        return false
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
        .padding(.horizontal, margin)
        .padding(.bottom, inCard ? 8 : 0)
        .accessibilityIdentifier("\(field.selectorID)-notice")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            fieldStack
            if isNotice { notice }
        }
            .overlay(alignment: .bottomTrailing) {
                if field.hasAccessory && !isNotice && !isSecret && !RoomFieldAnswer.stands(in: field) {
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
                    onTap: callbacks.tap,
                    onSend: { callbacks.send(text.submitSelectorID, field.selectorID, $0) }
                )
                .id(field.selectorID)
                .padding(.leading, captureNote ? 14 + 32 + 12 : margin)
                .padding(.trailing, margin)
                .padding(.bottom, captureNote ? 12 : 0)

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
                .id(field.selectorID)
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
                .id(field.selectorID)
                .onChange(of: field.focused, initial: true, revealIfFocused)

            case .choice(let choice)?:
                RoomChoiceBlock(choice: choice, callbacks: callbacks, buttonFrame: buttonFrame)
                    .id(field.selectorID)
                    .onChange(of: field.focused, initial: true, revealIfFocused)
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
                    .modifier(buttonFrame)
                    .contentShape(Rectangle())
                }
                .buttonStyle(KitRowPress())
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

            case .item(let pick)? where pick.valueAtEnd:
                RoomValueRow(
                    selectorID: field.selectorID,
                    label: field.label,
                    value: pick.display,
                    onTap: callbacks.tap,
                    buttonFrame: buttonFrame
                )
                .padding(.horizontal, margin)
                fieldHint
            case .item(let pick)?:
                picker(display: pick.display, clear: pick.clearSelectorID_p)
            case .file(let pick)?:
                picker(display: pick.display, clear: pick.clearSelectorID_p)

            case .secret(let secret)?:
                RoomSecretField(
                    field: field,
                    secret: secret,
                    onEdit: { nextSeq, value in
                        callbacks.change(field.selectorID, nextSeq, .text(value))
                    },
                    onTap: callbacks.tap
                )
                .id(field.selectorID)
                .padding(.horizontal, margin)

            case .slider(let slider)?:
                RoomSliderField(field: field, slider: slider) { nextSeq, value in
                    callbacks.change(field.selectorID, nextSeq, .integer(value))
                }
                .id(field.selectorID)
                .padding(.horizontal, margin)

            case nil:
                EmptyView()
            }
        }
    }

    private func picker(display: String, clear: String) -> some View {
        RoomPickField(
            selectorID: field.selectorID,
            label: field.label,
            display: display.isEmpty ? field.hint : display,
            clearSelectorID: clear,
            error: field.error,
            onTap: callbacks.tap,
            buttonFrame: buttonFrame
        )
        .padding(.horizontal, margin)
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

struct RoomFactDay: Identifiable {
    let id = UUID()
    let fact: Centraid_Core_V1_RoomFact

    var calendar: Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: fact.moment.zone) ?? .current
        return calendar
    }

    var selected: DateComponents? {
        let moment = fact.moment
        guard let date = RoomMomentCodec.parse(String(moment.value.prefix(10)), kind: .day, zone: moment.zone) else { return nil }
        return calendar.dateComponents([.year, .month, .day], from: date)
    }

    func value(for components: DateComponents?) -> String? {
        guard let components, components.year != nil, components.month != nil, components.day != nil,
              let date = calendar.date(from: components) else { return nil }
        let day = RoomMomentCodec.encode(date, kind: .day, zone: fact.moment.zone)
        return day == fact.moment.value.prefix(10) ? nil : day
    }
}

struct RoomFactDaySheet: View {
    let day: RoomFactDay
    let finish: (String?) -> Void

    var body: some View {
        SheetRoom(title: "", fit: true) {
            HStack(alignment: .firstTextBaseline) {
                Text(day.fact.label).kitType(.section)
                Spacer(minLength: 8)
                Text(day.fact.moment.display).kitType(.meta).foregroundStyle(Surface.meta)
                    .multilineTextAlignment(.trailing)
            }
            .foregroundStyle(Surface.ink)
            .padding(.top, 20)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
            .accessibilityIdentifier("fact/calendar")
            RoomFactCalendar(day: day, finish: finish)
            if day.fact.moment.clearable {
                KitHairline()
                Button { finish("") } label: {
                    Text(KitWords.REMOVE_DATE)
                        .kitType(.action)
                        .foregroundStyle(Surface.ink)
                        .frame(maxWidth: .infinity, minHeight: sheetButtonHeight, alignment: .leading)
                        .contentShape(Rectangle())
                }
                .buttonStyle(KitRowPress())
                .accessibilityIdentifier("fact/calendar/clear")
            }
        }
        .accessibilityAction(.escape) { finish(nil) }
    }
}

private struct RoomFactCalendar: UIViewRepresentable {
    let day: RoomFactDay
    let finish: (String?) -> Void

    func makeCoordinator() -> Coordinator { Coordinator { finish(day.value(for: $0)) } }

    func makeUIView(context: Context) -> UICalendarView {
        let view = UICalendarView()
        view.calendar = day.calendar
        view.timeZone = day.calendar.timeZone
        view.tintColor = UIColor(Surface.ink)
        view.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        view.setContentCompressionResistancePriority(.required, for: .vertical)
        let selection = UICalendarSelectionSingleDate(delegate: context.coordinator)
        view.selectionBehavior = selection
        if let selected = day.selected {
            view.setVisibleDateComponents(selected, animated: false)
            selection.setSelected(selected, animated: false)
        }
        return view
    }

    func updateUIView(_ view: UICalendarView, context: Context) {}

    final class Coordinator: NSObject, UICalendarSelectionSingleDateDelegate {
        private let choose: (DateComponents?) -> Void

        init(choose: @escaping (DateComponents?) -> Void) { self.choose = choose }

        func dateSelection(_ selection: UICalendarSelectionSingleDate, didSelectDate dateComponents: DateComponents?) {
            choose(dateComponents)
        }
    }
}

private struct RoomMomentField: View {
    let selectorID: String
    let label: String
    let error: String
    let moment: Centraid_Core_V1_RoomMoment
    let onChange: (UInt64, String) -> Void

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.appAccent) private var accent
    @State private var date = Date()
    @State private var sync = RoomTextSync()

    private var selection: Binding<Date> {
        Binding(get: { date }, set: { send($0) })
    }

    private func send(_ next: Date) {
        date = next
        onChange(sync.nextSeq(), RoomMomentCodec.encode(next, kind: moment.kind, zone: moment.zone))
    }

    private func setEmptyMoment() {
        if moment.suggestedValue.isEmpty {
            send(Date())
        } else {
            onChange(sync.nextSeq(), moment.suggestedValue)
        }
    }

    private func chipFace(_ words: String, ink: Color, @ViewBuilder control: () -> some View) -> some View {
        ZStack {
            Text(words)
                .kitType(.row)
                .foregroundStyle(ink)
                .padding(.horizontal, 12)
                .accessibilityHidden(true)
            control()
        }
        .frame(minHeight: CentraidGeometry.targetMinCoarse - 8)
        .background(Surface.fill, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .frame(minHeight: CentraidGeometry.targetMinCoarse)
        .contentShape(Rectangle())
    }

    private func momentChip(_ words: String, components: DatePickerComponents, suffix: String) -> some View {
        chipFace(words, ink: Surface.ink) {
            DatePicker("", selection: selection, displayedComponents: components)
                .datePickerStyle(.compact)
                .labelsHidden()
                .fixedSize()
                .colorMultiply(.clear)
                .accessibilityLabel("\(label), \(words)")
                .accessibilityIdentifier("\(selectorID)-\(suffix)")
        }
    }

    @ViewBuilder private var keys: some View {
        if moment.value.isEmpty {
            Button(action: setEmptyMoment) {
                chipFace(moment.display.isEmpty ? KitWords.setMoment(label: label) : moment.display, ink: Surface.meta) {
                    EmptyView()
                }
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(label), \(moment.display)")
            .accessibilityIdentifier(selectorID)
        }
        if moment.monthOpen {
            Text(moment.dayLabel)
                .kitType(.row)
                .kitStrong()
                .foregroundStyle(Surface.ink)
        } else if !moment.dayLabel.isEmpty {
            momentChip(moment.dayLabel, components: [.date], suffix: "day")
        }
        if !moment.timeLabel.isEmpty {
            momentChip(moment.timeLabel, components: [.hourAndMinute], suffix: "time")
        }
        if moment.clearable, !moment.value.isEmpty {
            KitIconKey(
                iconKey: "X",
                label: "\(label), \(KitWords.REMOVE_DATE)",
                identifier: "\(selectorID)-clear",
                action: { onChange(sync.nextSeq(), "") }
            )
        }
    }

    private var keyRow: some View {
        HStack(spacing: 8) { keys }.fixedSize()
    }

    private var name: some View {
        Text(label)
            .kitType(.row)
            .foregroundStyle(Surface.ink)
    }

    private var stacked: some View {
        VStack(alignment: .leading, spacing: 6) {
            name
            ViewThatFits(in: .horizontal) {
                keyRow
                VStack(alignment: .leading, spacing: 8) { keys }
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if dynamicTypeSize >= Theme.reflowSize {
                stacked
            } else {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 0) {
                        name.fixedSize()
                        Spacer(minLength: 8)
                        keyRow
                    }
                    stacked
                }
            }
            if moment.monthOpen {
                DatePicker("", selection: selection, displayedComponents: [.date])
                    .datePickerStyle(.graphical)
                    .labelsHidden()
                    .tint(accent.fill)
                    .accessibilityLabel(label)
                    .accessibilityIdentifier("\(selectorID)-month")
            }
            if !error.isEmpty {
                Text(error)
                    .kitType(.meta)
                    .foregroundStyle(StateColor.red.text)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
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

/// A setting's row: its label, then its value at the end of the line, or under it when they do not fit.
private struct RoomValueRow: View {
    let selectorID: String
    let label: String
    let value: String
    let onTap: (String) -> Void
    let buttonFrame: RoomFieldFrame

    private var words: some View {
        Text(value).kitType(.row).foregroundStyle(Surface.meta)
    }

    var body: some View {
        Button { onTap(selectorID) } label: {
            HStack(spacing: 8) {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 12) {
                        name.fixedSize()
                        Spacer(minLength: 0)
                        words.fixedSize()
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        name
                        words.fixedSize(horizontal: false, vertical: true)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 14)
            }
            .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
            .modifier(buttonFrame)
            .contentShape(Rectangle())
        }
        .buttonStyle(KitRowPress())
        .accessibilityLabel(label)
        .accessibilityValue(value)
        .accessibilityIdentifier(selectorID)
    }

    private var name: some View {
        Text(label).kitType(.row).foregroundStyle(Surface.ink)
    }
}

private struct RoomPickField: View {
    let selectorID: String
    let label: String
    let display: String
    let clearSelectorID: String
    let error: String
    let onTap: (String) -> Void
    let buttonFrame: RoomFieldFrame

    @Environment(\.roomCardField) private var inCard
    @Environment(\.roomStacked) private var stacked
    @Environment(\.roomOneLine) private var oneLine

    private var pickedAlone: some View {
        Button { onTap(selectorID) } label: {
            Text(display)
                .kitType(.row)
                .foregroundStyle(Surface.ink)
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityValue(display)
        .accessibilityIdentifier(selectorID)
    }

    @ViewBuilder
    private var cardRow: some View {
        Button { onTap(selectorID) } label: {
            HStack(spacing: 8) {
                if stacked, !display.isEmpty {
                    RoomStackedValue(label: label, value: display)
                } else {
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
                }
                Spacer(minLength: 8)
                CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 14)
            }
            .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
            .modifier(buttonFrame)
            .contentShape(Rectangle())
        }
        .buttonStyle(KitRowPress())
        .accessibilityIdentifier(selectorID)
    }

    var body: some View {
        if oneLine { pickedAlone } else if inCard { cardRow } else { boxed }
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

/// What a secret field shows of the text typed in it. The page and the app's front end it.
struct RoomSecretSight: Equatable {
    let lines: Bool
    private(set) var shown: Bool
    private var taken: UInt64 = 0

    init(lines: Bool) {
        self.lines = lines
        shown = lines
    }

    mutating func turn() { shown.toggle() }

    mutating func left(holding text: String) { shown = lines && text.isEmpty }

    /// The text Rust put in the field itself, once.
    mutating func take(_ secret: Centraid_Core_V1_RoomSecret, after sent: UInt64) -> String? {
        guard secret.rev > taken, !secret.value.isEmpty, secret.acceptedSeq >= sent else { return nil }
        taken = secret.rev
        shown = secret.shown
        return secret.value
    }
}

private struct RoomSecretField: View {
    let field: Centraid_Core_V1_RoomField
    let secret: Centraid_Core_V1_RoomSecret
    let onEdit: (UInt64, String) -> Void
    let onTap: (String) -> Void

    @State private var typed = ""
    @State private var sync = RoomTextSync()
    @State private var sight: RoomSecretSight
    @FocusState private var isFocused: Bool
    @Environment(\.roomCardField) private var inCard
    @Environment(\.roomLabelHidden) private var labelHidden
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    init(
        field: Centraid_Core_V1_RoomField,
        secret: Centraid_Core_V1_RoomSecret,
        onEdit: @escaping (UInt64, String) -> Void,
        onTap: @escaping (String) -> Void
    ) {
        self.field = field
        self.secret = secret
        self.onEdit = onEdit
        self.onTap = onTap
        _sight = State(initialValue: RoomSecretSight(lines: secret.lines))
    }

    private var prompt: Text { Text(field.hint).foregroundStyle(Surface.meta) }

    private var stands: AnyLayout {
        dynamicTypeSize >= Theme.reflowSize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0))
            : AnyLayout(HStackLayout(alignment: .center, spacing: 4))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            stands {
                VStack(alignment: .leading, spacing: 0) {
                    if !field.label.isEmpty, !labelHidden {
                        Text(field.label)
                            .kitType(.meta)
                            .foregroundStyle(Surface.meta)
                            .accessibilityHidden(true)
                    }
                    input
                        .focused($isFocused)
                        .kitType(.row)
                        .foregroundStyle(Surface.ink)
                        .frame(maxWidth: .infinity, minHeight: inCard ? 0 : CentraidGeometry.targetMinCoarse, alignment: .leading)
                        .accessibilityLabel(field.label)
                        .accessibilityIdentifier(field.selectorID)
                }
                HStack(spacing: 4) { keys }
            }
            .padding(.leading, inCard ? 0 : 12)
            .background {
                if !inCard { RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Surface.card) }
            }
            if !field.error.isEmpty {
                Text(field.error)
                    .kitType(.meta)
                    .foregroundStyle(StateColor.red.text)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("\(field.selectorID)-error")
            }
        }
        .onAppear {
            sync.resume(after: secret.acceptedSeq)
            take()
            if field.focused { isFocused = true }
        }
        .onChange(of: secret) { _, _ in take() }
        .onChange(of: scenePhase) { _, phase in
            if phase != .active { sight.left(holding: typed) }
        }
        .onDisappear { sight.left(holding: typed) }
    }

    @ViewBuilder
    private var input: some View {
        if sight.shown {
            TextField("", text: $typed.onTyping(edited), prompt: prompt, axis: secret.lines ? .vertical : .horizontal)
                .lineLimit(secret.lines ? 1 ... 8 : 1 ... 1)
                .autocorrectionDisabled(true)
                .textInputAutocapitalization(.never)
                .textContentType(.oneTimeCode)
        } else if secret.lines {
            Text(verbatim: "••••••••••••")
        } else {
            // A vault secret must never be offered to the system's password store:
            // a secure field is read as a password and iOS asks to save it.
            SecureField("", text: $typed.onTyping(edited), prompt: prompt)
                .textContentType(.oneTimeCode)
        }
    }

    @ViewBuilder
    private var keys: some View {
        if !typed.isEmpty {
            KitIconKey(
                iconKey: sight.shown ? "EyeOff" : "Eye",
                label: sight.shown ? KitWords.hide(label: field.label) : KitWords.reveal(label: field.label),
                identifier: "\(field.selectorID)-sight",
                action: turn
            )
        } else if !secret.clearSelectorID_p.isEmpty {
            KitIconKey(
                iconKey: "X",
                label: "\(KitWords.DELETE) \(field.label)",
                identifier: secret.clearSelectorID_p,
                action: { onTap(secret.clearSelectorID_p) }
            )
        }
        if field.hasAccessory {
            Button { onTap(field.accessory.selectorID) } label: {
                Text(field.accessory.label)
                    .kitType(.action)
                    .foregroundStyle(Surface.ink)
                    .frame(minWidth: CentraidGeometry.targetMinCoarse, minHeight: CentraidGeometry.targetMinCoarse)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier(field.accessory.selectorID)
        }
    }

    private func turn() {
        let typing = isFocused
        sight.turn()
        if typing { DispatchQueue.main.async { isFocused = true } }
    }

    private func edited(_ next: String) {
        guard next != sync.sent else { return }
        onEdit(sync.send(next), next)
    }

    private func take() {
        guard let value = sight.take(secret, after: sync.lastSentSeq) else { return }
        sync.adopted(value)
        typed = value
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

    private static func endsInAmount(_ group: Centraid_Core_V1_RoomFieldGroup) -> Bool {
        if case .money? = group.fields.last?.input { true } else { false }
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
                                            .fixedSize(horizontal: dynamicTypeSize < Theme.reflowSize && !Self.endsInAmount(group), vertical: false)
                                        RoomFieldView(field: group.fields[1], callbacks: callbacks)
                                    }
                                }
                                ForEach(group.fields.dropFirst(group.row ? 2 : 0), id: \.selectorID) { field in
                                    RoomFieldView(field: field, callbacks: callbacks)
                                }
                            }
                            .environment(\.roomCardField, true)
                            .environment(\.roomLabelHidden, true)
                            .environment(\.roomOneLine, group.row && Self.endsInAmount(group))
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

struct RoomAutosaveRow: View {
    let autosave: Centraid_Core_V1_RoomAutosave
    let onTap: (String) -> Void
    var inset: CGFloat = CentraidGeometry.pageMargin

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
            .padding(.horizontal, inset)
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
