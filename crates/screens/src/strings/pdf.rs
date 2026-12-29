//! Working inside a PDF: its pages, combining, finding words, marks, forms and signatures.

catalog! {
    plain menu_edit = ("Edit PDF", "Edit PDF");
    plain menu_find = ("Find in document", "Find in document");
    plain menu_mark = ("Mark up", "Mark up");
    plain menu_fill = ("Fill in", "Fill in");
    plain menu_sign = ("Sign", "Sign");
    plain menu_pages = ("Pages", "Pages");
    plain menu_combine = ("Combine with…", "Combine with…");

    plain still_readable = ("You can still open and read it.", "You can still open and read it.");

    counted pages = ("1 page", "{n} pages");
    counted pages_picked = ("1 page selected", "{n} pages selected");
    plain page_n = ("Page {n}", "Page {n}");
    plain page_from = ("Page {n}, from {title}", "Page {n}, from {title}");
    plain page_turned = ("{page}, turned", "{page}, turned");
    plain page_place = ("Now page {n}", "Now page {n}");
    plain pages_hint = ("Hold a page and drag it to move it. Save keeps the earlier version in History.", "Hold a page and drag it to move it. Save keeps the earlier version in History.");
    plain turn = ("Turn", "Turn");
    plain move_label = ("Move", "Move");
    plain copy_out = ("Copy out", "Copy out");
    plain add = ("Add", "Add");
    plain add_pages = ("Add pages", "Add pages");
    plain remove = ("Remove", "Remove");
    plain move_earlier = ("Move earlier", "Move earlier");
    plain move_later = ("Move later", "Move later");
    plain keep_one = ("Keep at least one page in the document", "Keep at least one page in the document");
    plain too_many_changes = ("Too many changes for one save. Undo some, save, then make the rest.", "Too many changes for one save. Undo some, save, then make the rest.");
    plain too_many_files = ("Choose pages from 32 files or fewer", "Choose pages from 32 files or fewer");
    plain copy_turned = ("Save first, then copy out the pages you turned", "Save first, then copy out the pages you turned");
    plain copied_page = ("{title}, page {n}", "{title}, page {n}");
    plain copied_pages = ("{title}, {pages}", "{title}, {pages}");

    plain combine = ("Combine", "Combine");
    plain create = ("Create", "Create");
    plain combined_name = ("{title} combined", "{title} combined");
    plain in_this_order = ("In this order", "In this order");
    plain add_another = ("Add another", "Add another");
    plain move_up = ("Move up", "Move up");
    plain move_down = ("Move down", "Move down");
    plain leave_out = ("Leave out {title}", "Leave out {title}");
    plain pdf_pages = ("PDF · {pages}", "PDF · {pages}");
    plain picture_page = ("Picture · 1 page", "Picture · 1 page");
    plain photo_page = ("Photo · 1 page", "Photo · 1 page");
    plain combine_note = ("Makes a new document. The files you picked stay where they are.", "Makes a new document. The files you picked stay where they are.");
    plain folder = ("Folder", "Folder");
    plain no_folder = ("None", "None");
    plain untitled_photo = ("Photo", "Photo");
    plain not_usable = ("Only PDFs and pictures can be combined", "Only PDFs and pictures can be combined");
    plain not_found = ("This file is no longer here", "This file is no longer here");

    plain pick_search = ("PDFs, pictures and photos", "PDFs, pictures and photos");
    plain pick_documents = ("Documents", "Documents");
    plain pick_photos = ("Photos", "Photos");
    plain pick_none = ("No PDFs or pictures yet", "No PDFs or pictures yet");
}
