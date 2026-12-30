import SwiftUI

/// The video as a row of its frames, with a handle at each end of the part that is kept.
struct FilmStrip: View {
    let trim: Centraid_Core_V1_RoomVideoTrim
    let selectorID: String
    let callbacks: RoomCallbacks

    @Environment(FilmPreview.self) private var film: FilmPreview?
    @Environment(\.appAccent) private var accent
    @Environment(\.displayScale) private var displayScale
    @State private var held: Held?
    @State private var sent: Span?
    @State private var width: CGFloat = 0

    private enum Handle { case start, end }

    private struct Span: Equatable {
        var start: UInt64
        var end: UInt64
    }

    private struct Held {
        /// Nil while the playhead is moved.
        var handle: Handle?
        var slip: CGFloat
        var span: Span
    }

    private static let height: CGFloat = 56
    private static let grip: CGFloat = 16
    private static let reach: CGFloat = 28
    private static let tile: CGFloat = 45
    private static let hop: UInt = 100

    private var kept: Span { held?.span ?? Span(start: trim.startMs, end: trim.endMs) }
    private var tiles: Int { max(1, Int((width / Self.tile).rounded())) }
    private var ready: Bool { trim.lengthMs > 0 && width > Self.grip * 2 }

    var body: some View {
        VStack(spacing: 8) {
            strip
                .frame(height: Self.height)
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
            times
        }
        .environment(\.layoutDirection, .leftToRight)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 8)
        .task(id: Filling(count: width > 0 ? tiles : 0, opened: film?.player != nil)) {
            guard width > 0 else { return }
            await film?.fill(tiles, height: Self.height * displayScale)
        }
    }

    private var strip: some View {
        ZStack(alignment: .topLeading) {
            HStack(spacing: 0) {
                ForEach(0..<tiles, id: \.self) { index in
                    Surface.fill.overlay {
                        if let frames = film?.frames, frames.indices.contains(index) {
                            Image(decorative: frames[index], scale: 1).resizable().scaledToFill()
                        }
                    }
                    .clipped()
                }
            }
            .accessibilityHidden(true)
            if ready { window }
        }
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .contentShape(Rectangle())
        .highPriorityGesture(drag, including: ready ? .all : .subviews)
        .accessibilityElement(children: .contain)
    }

    @ViewBuilder private var window: some View {
        let left = across(kept.start)
        let right = across(kept.end)
        FilmWindow(left: left - Self.grip, right: right + Self.grip, part: .outside)
            .fill(Color.black.opacity(0.5))
            .accessibilityHidden(true)
        if let at = film?.position, at >= Double(kept.start), at <= Double(kept.end) {
            RoundedRectangle(cornerRadius: 2)
                .fill(Color.white)
                .frame(width: 3, height: Self.height)
                .offset(x: across(UInt64(at)) - 1.5)
                .accessibilityHidden(true)
        }
        FilmWindow(left: left - Self.grip, right: right + Self.grip, part: .border(Self.grip))
            .fill(accent.fill, style: FillStyle(eoFill: true))
            .accessibilityHidden(true)
        handle(.start, at: left - Self.grip)
        handle(.end, at: right)
    }

    private func handle(_ handle: Handle, at left: CGFloat) -> some View {
        let start = handle == .start
        return Color.clear
            .frame(width: Self.grip, height: Self.height)
            .contentShape(Rectangle())
            .focusable()
            .onKeyPress(keys: [.leftArrow, .rightArrow]) { press in
                step(handle, later: press.key == .rightArrow)
                return .handled
            }
            .accessibilityElement()
            .accessibilityLabel(start ? trim.startName : trim.endName)
            .accessibilityValue(start ? trim.startSpoken : trim.endSpoken)
            .accessibilityAdjustableAction { step(handle, later: $0 == .increment) }
            .accessibilityIdentifier("\(selectorID)-\(start ? "start" : "end")")
            .offset(x: left)
    }

    private var times: some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                time(trim.startLabel)
                Spacer(minLength: 8)
                total
                Spacer(minLength: 8)
                time(trim.endLabel)
            }
            VStack(spacing: 4) {
                HStack(spacing: 8) {
                    time(trim.startLabel)
                    Spacer(minLength: 8)
                    time(trim.endLabel)
                }
                total.multilineTextAlignment(.center)
            }
        }
        .padding(.horizontal, 2)
        .opacity(trim.lengthMs > 0 ? 1 : 0)
    }

    private func time(_ label: String) -> some View {
        Text(label)
            .kitType(.meta)
            .monospacedDigit()
            .foregroundStyle(Surface.meta)
            .accessibilityHidden(true)
    }

    private var total: some View {
        Text(trim.keptLabel)
            .kitType(.meta)
            .fontWeight(.semibold)
            .foregroundStyle(Surface.ink)
    }

    /// The handles lie outside the times they stand for, so they never cover each other.
    private var track: CGFloat { max(width - Self.grip * 2, 1) }

    private func across(_ milliseconds: UInt64) -> CGFloat {
        Self.grip + track * CGFloat(milliseconds) / CGFloat(max(trim.lengthMs, 1))
    }

    private func milliseconds(at across: CGFloat) -> UInt64 {
        let share = min(max((across - Self.grip) / track, 0), 1)
        return UInt64((Double(share) * Double(trim.lengthMs)).rounded())
    }

    private var drag: some Gesture {
        DragGesture(minimumDistance: 0)
            .onChanged { value in
                if held == nil { held = taken(value.startLocation.x) }
                move(to: value.location.x)
            }
            .onEnded { _ in
                if let held, held.handle != nil { send(held.span, moving: false) }
                held = nil
                sent = nil
            }
    }

    private func taken(_ place: CGFloat) -> Held {
        let span = Span(start: trim.startMs, end: trim.endMs)
        let start = across(span.start)
        let end = across(span.end)
        let toStart = abs(place - (start - Self.grip / 2))
        let toEnd = abs(place - (end + Self.grip / 2))
        guard min(toStart, toEnd) < Self.reach else { return Held(handle: nil, slip: 0, span: span) }
        let handle: Handle = toStart < toEnd ? .start : .end
        return Held(handle: handle, slip: place - (handle == .start ? start : end), span: span)
    }

    private func move(to place: CGFloat) {
        guard var next = held else { return }
        let time = milliseconds(at: place - next.slip)
        let shortest = min(trim.shortestMs, trim.lengthMs)
        switch next.handle {
        case .start?:
            next.span.start = min(time, next.span.end - min(shortest, next.span.end))
            film?.show(Double(next.span.start))
        case .end?:
            next.span.end = min(max(time, next.span.start + shortest), trim.lengthMs)
            film?.show(before: Double(next.span.end))
        case nil:
            film?.show(Double(min(max(time, next.span.start), next.span.end)))
        }
        held = next
        guard next.handle != nil else { return }
        let before = sent ?? Span(start: trim.startMs, end: trim.endMs)
        let moved = max(
            before.start.distance(to: next.span.start).magnitude, before.end.distance(to: next.span.end).magnitude
        )
        if moved >= Self.hop { send(next.span, moving: true) }
    }

    private func send(_ span: Span, moving: Bool) {
        sent = span
        callbacks.canvas(.with {
            $0.selectorID = selectorID
            $0.videoTrimmed.startMs = span.start
            $0.videoTrimmed.endMs = span.end
            $0.videoTrimmed.moving = moving
        })
    }

    private func step(_ handle: Handle, later: Bool) {
        let action = switch (handle, later) {
        case (.start, false): trim.startEarlier
        case (.start, true): trim.startLater
        case (.end, false): trim.endEarlier
        case (.end, true): trim.endLater
        }
        if action.enabled { callbacks.tap(action.selectorID) }
    }

    private struct Filling: Equatable {
        let count: Int
        let opened: Bool
    }
}

/// The part of the strip between `left` and `right`: its border, or everything outside it.
private struct FilmWindow: Shape {
    enum Part {
        case outside
        case border(CGFloat)
    }

    let left: CGFloat
    let right: CGFloat
    let part: Part

    func path(in rect: CGRect) -> Path {
        var path = Path()
        switch part {
        case .outside:
            path.addRect(CGRect(x: rect.minX, y: rect.minY, width: max(left, 0), height: rect.height))
            path.addRect(CGRect(x: right, y: rect.minY, width: max(rect.maxX - right, 0), height: rect.height))
        case .border(let grip):
            let whole = CGRect(x: left, y: rect.minY, width: right - left, height: rect.height)
            path.addRoundedRect(in: whole, cornerSize: CGSize(width: 10, height: 10), style: .continuous)
            path.addRect(whole.insetBy(dx: grip, dy: 4))
        }
        return path
    }
}
