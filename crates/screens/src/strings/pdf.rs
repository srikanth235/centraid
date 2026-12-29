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

    plain page_of = ("Page {n} of {count}", "Page {n} of {count}");
    plain page_said = ("{title}, page {n}", "{title}, page {n}");
    plain previous_page = ("Previous page", "Previous page");
    plain next_page = ("Next page", "Next page");

    plain find_hint = ("Find in this document", "Find in this document");
    plain find_place = ("{n} of {count}", "{n} of {count}");
    counted find_found = ("1 found", "{n} found");
    plain find_none = ("None found", "None found");
    plain previous_match = ("Previous match", "Previous match");
    plain next_match = ("Next match", "Next match");
    plain close_find = ("Close find", "Close find");
    plain find_unread = ("This phone hasn’t read this PDF’s words yet. Try again in a little while.", "This phone hasn’t read this PDF’s words yet. Try again in a little while.");
    plain find_no_words = ("This PDF is a scan with no words to find.", "This PDF is a scan with no words to find.");
    plain find_picture = ("The words are in a picture on this page, so they can’t be marked.", "The words are in a picture on this page, so they can’t be marked.");

    plain tool_highlight = ("Highlight", "Highlight");
    plain tool_pen = ("Pen", "Pen");
    plain tool_text = ("Text", "Text");
    plain colour_highlight = ("Highlight colour", "Highlight colour");
    plain colour_pen = ("Pen colour", "Pen colour");
    plain colour_text = ("Text colour", "Text colour");
    plain yellow = ("Yellow", "Yellow");
    plain green = ("Green", "Green");
    plain pink = ("Pink", "Pink");
    plain blue = ("Blue", "Blue");
    plain red = ("Red", "Red");
    plain black = ("Black", "Black");
    plain mark_highlight = ("{colour} highlight on “{words}”", "{colour} highlight on “{words}”");
    plain mark_highlight_bare = ("{colour} highlight", "{colour} highlight");
    plain mark_pen = ("{colour} pen line", "{colour} pen line");
    plain mark_text = ("Text “{words}”", "Text “{words}”");
    plain mark_text_empty = ("Text", "Text");
    plain mark_signature = ("Your signature", "Your signature");
    plain remove_mark = ("Remove {mark}", "Remove {mark}");
    plain text_hint = ("Type here", "Type here");
    plain text_where = ("Tap the page where the words go.", "Tap the page where the words go.");
    plain sign_where = ("Tap the page where your signature goes.", "Tap the page where your signature goes.");
    plain place_hint = ("Drag to move, pull the corner to resize. Saving keeps the unsigned one in History.", "Drag to move, pull the corner to resize. Saving keeps the unsigned one in History.");
    plain move_left = ("Move left", "Move left");
    plain move_right = ("Move right", "Move right");
    plain nudge_up = ("Move up", "Move up");
    plain nudge_down = ("Move down", "Move down");
    plain smaller = ("Smaller", "Smaller");
    plain larger = ("Larger", "Larger");
    plain letters_only = ("Only English and Western European letters can be written on a PDF", "Only English and Western European letters can be written on a PDF");

    plain fill_filled = ("{n} of {count} filled", "{n} of {count} filled");
    plain fill_place = ("Field {n} of {count}", "Field {n} of {count}");
    plain previous_field = ("Previous field", "Previous field");
    plain next_field = ("Next field", "Next field");
    plain fill_none = ("This PDF has no fields to fill in", "This PDF has no fields to fill in");
    plain fill_none_note = ("Mark up can write on it instead.", "Mark up can write on it instead.");
    plain field_choose = ("Not chosen", "Not chosen");

    plain signature = ("Your signature", "Your signature");
    plain signature_use = ("Use", "Use");
    plain signature_pad = ("Sign with a finger", "Sign with a finger");
    plain signature_clear = ("Clear", "Clear");
    plain signature_keep = ("Keep it for next time", "Keep it for next time");
    plain signature_keep_note = ("Kept in your vault, and added only when you tap it.", "Kept in your vault, and added only when you tap it.");
    plain signature_saved = ("Saved", "Saved");
    plain signature_saved_use = ("Use your saved signature", "Use your saved signature");
    plain signature_remove = ("Remove saved signature", "Remove saved signature");

    plain signature_kept = ("Signature kept for next time", "Signature kept for next time");
    plain signature_gone = ("Saved signature removed", "Saved signature removed");

    plain pick_search = ("PDFs, pictures and photos", "PDFs, pictures and photos");
    plain pick_documents = ("Documents", "Documents");
    plain pick_photos = ("Photos", "Photos");
    plain pick_none = ("No PDFs or pictures yet", "No PDFs or pictures yet");
}
