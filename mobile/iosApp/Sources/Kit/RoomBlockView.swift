import SwiftUI

struct RoomBlockView: View {
    @Environment(\.photoLibraryFiltered) private var photoLibraryFiltered
    let block: Centraid_Core_V1_RoomBlock
    let callbacks: RoomCallbacks

    var body: some View {
        switch block.kind {
        case .hero(let hero)?:
            RoomHeroBlock(hero: hero, onTap: callbacks.tap, onChange: callbacks.change)
        case .section(let section)?:
            RoomSectionBlock(section: section, callbacks: callbacks)
        case .row(let row)?:
            RoomRowBlock(row: row, onTap: callbacks.tap)
        case .facts(let facts)?:
            RoomFactsBlock(facts: facts, onTap: callbacks.tap, onChange: callbacks.change)
        case .tags(let tags)?:
            RoomTagsBlock(tags: tags, callbacks: callbacks)
        case .notice(let notice)?:
            RoomNoticeBlock(notice: notice)
        case .banner(let banner)?:
            RoomBannerBlock(banner: banner, onTap: callbacks.tap)
        case .form(let form)?:
            RoomFormBlock(form: form, callbacks: callbacks)
        case .choice(let choice)?:
            if choice.style == .menu {
                RoomMenuCard(choice: choice, callbacks: callbacks)
            } else {
                RoomChoiceBlock(choice: choice, callbacks: callbacks)
            }
        case .figure(let figure)?:
            RoomFigureBlock(figure: figure, onTap: callbacks.tap)
        case .prose(let prose)?:
            RoomProseBlock(prose: prose, onTap: callbacks.tap, onCanvas: callbacks.canvas)
        case .media(let media)?:
            RoomMediaBlock(media: media, onTap: callbacks.tap)
        case .progress(let progress)?:
            RoomProgressBlock(progress: progress, onTap: callbacks.tap)
        case .empty(let empty)?:
            RoomEmptyBlock(empty: empty, onTap: callbacks.tap)
        case .wall(let wall)?:
            RoomWallBlock(wall: wall, onTap: callbacks.tap)
        case .tiles(let tiles)?:
            RoomTilesBlock(tiles: tiles, onTap: callbacks.tap)
        case .widgets(let widgets)?:
            RoomWidgetsBlock(widgets: widgets, callbacks: callbacks)
        case .categoryGrid(let smart)?:
            RoomCategoryGridBlock(smart: smart, onTap: callbacks.tap)
        case .intro(let intro)?:
            RoomIntroBlock(intro: intro, onTap: callbacks.tap)
        case .photoShelves(let shelves)?:
            RoomPhotoShelvesBlock(shelves: shelves, callbacks: callbacks)
        case .docCards(let cards)?:
            RoomDocCardsBlock(cards: cards, callbacks: callbacks)
        case .actions(let pills)?:
            RoomActionsBlock(pills: pills, onTap: callbacks.tap)
        case .setup(let setup)?:
            RoomSetupBlock(setup: setup, onTap: callbacks.tap)
        case .healthMetrics(let metrics)?:
            RoomHealthMetricsBlock(metrics: metrics, onTap: callbacks.tap)
        case .month(let month)?:
            RoomMonthBlock(month: month, onTap: callbacks.tap)
        case .sets(let sets)?:
            RoomSetsBlock(sets: sets, callbacks: callbacks)
        case .trash(let trash)?:
            RoomTrashBlock(trash: trash, onTap: callbacks.tap)
        case .confirm(let confirm)?:
            RoomConfirmBlock(confirm: confirm, onTap: callbacks.tap)
        case .menu(let menu)?:
            RoomMenuBlock(menu: menu, onTap: callbacks.tap)
        case .attachments(let attachments)?:
            RoomAttachmentsBlock(attachments: attachments, onTap: callbacks.tap)
        case .says(let says)?:
            RoomSaysBlock(says: says, onTap: callbacks.tap)
        case .earlierVersions(let earlier)?:
            RoomEarlierVersionsBlock(earlier: earlier, onTap: callbacks.tap)
        case .origin(let origin)?:
            RoomOriginBlock(origin: origin, onTap: callbacks.tap)
        case .calendarGrid(let grid)?:
            CalendarGridCanvasView(grid: grid, onTap: callbacks.tap, onCanvas: callbacks.canvas)
        case .photoGrid(let grid)?:
            if grid.library {
                // A filtered list and its empty state must not overwrite the library's saved offset.
                let place = photoLibraryFiltered ? "photo-filtered" : "photo-library"
                PhotoGridCanvasView(grid: grid, callbacks: callbacks, place: place)
                    .id(place)
            } else {
                PhotoGridCanvasView(grid: grid, callbacks: callbacks)
            }
        case .noteEditor(let editor)?:
            NoteEditorCanvasView(editor: editor, onTap: callbacks.tap, onCanvas: callbacks.canvas, callbacks: callbacks)
        case .chart(let chart)?:
            ChartCanvasView(chart: chart, onCanvas: callbacks.canvas)
        case .photoCrop(let crop)?:
            PhotoEditBlock(crop: crop, callbacks: callbacks)
        case .pdfPages(let grid)?:
            RoomPdfPagesBlock(grid: grid, callbacks: callbacks)
        case .pdfPage(let page)?:
            PdfPageCanvasView(page: page, callbacks: callbacks)
        case .signature(let signature)?:
            RoomSignatureBlock(signature: signature, callbacks: callbacks)
        case .photoCircle(let circle)?:
            PhotoCircleCanvasView(circle: circle, callbacks: callbacks)
        case .widgetPreview(let card)?:
            MemberPreview(source: card)
        case .widgetGallery(let gallery)?:
            MemberGallery(gallery: gallery, onTap: callbacks.tap)
        case .made(let made)?:
            RoomMadeBlock(made: made, onTap: callbacks.tap)
        case .lockerCode(let code)?:
            RoomLockerCodeBlock(code: code, onTap: callbacks.tap)
        case .chatThread(let thread)?:
            RoomChatThreadBlock(thread: thread, callbacks: callbacks)
        case nil:
            EmptyView()
        }
    }
}
