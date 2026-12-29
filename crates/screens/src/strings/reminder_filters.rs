//! Words for Reminders' saved filters: the form, a filter's row and its page.

catalog! {
    plain section = ("Filters", "Filters");
    plain new_filter = ("New filter", "New filter");
    plain edit_filter = ("Edit filter", "Edit filter");
    plain saved = ("Filter saved", "Filter saved");
    plain gone = ("This filter is no longer here.", "This filter is no longer here.");
    plain field_name = ("Name", "Name");
    plain name_required = ("Enter a name for the filter.", "Enter a name for the filter.");
    plain show = ("Show reminders", "Show reminders");
    plain field_in = ("In", "In");
    plain any_list = ("Any list", "Any list");
    plain field_due = ("Due", "Due");
    plain due_any = ("Any time", "Any time");
    plain due_overdue = ("Overdue", "Overdue");
    plain due_today = ("Today", "Today");
    plain due_week = ("In the next 7 days", "In the next 7 days");
    plain due_month = ("In the next 30 days", "In the next 30 days");
    plain due_none = ("No date", "No date");
    plain field_tags = ("Tags", "Tags");
    plain any_tag = ("Any", "Any");
    plain no_tags = ("Tags you add to anything appear here.", "Tags you add to anything appear here.");
    plain tags_note = ("A reminder with any of these tags matches.", "A reminder with any of these tags matches.");
    plain starred_only = ("Starred only", "Starred only");
    plain with_place = ("With a place", "With a place");
    plain sort = ("Sort", "Sort");
    plain sort_by = ("By", "By");
    plain sort_date = ("Date", "Date");
    plain sort_priority = ("Priority", "Priority");
    plain sort_name = ("Name", "Name");
    counted match_now = ("1 matches now", "{n} match now");
    plain none_match = ("None match now", "None match now");
    plain empty = ("No open reminders match this filter.", "No open reminders match this filter.");
    plain says_any_list = ("any list", "any list");
    plain says_overdue = ("overdue", "overdue");
    plain says_today = ("due today", "due today");
    plain says_week = ("due in 7 days", "due in 7 days");
    plain says_month = ("due in 30 days", "due in 30 days");
    plain says_undated = ("no date", "no date");
    plain says_starred = ("starred", "starred");
    plain says_place = ("with a place", "with a place");
    counted list_gone_any = ("A list this filter used is gone. It now looks in every list.", "{n} lists this filter used are gone. It now looks in every list.");
    counted list_gone_some = ("A list this filter used is gone. It now looks in the others.", "{n} lists this filter used are gone. It now looks in the others.");
    counted tag_gone_any = ("A tag this filter used is gone. It now takes any tag.", "{n} tags this filter used are gone. It now takes any tag.");
    counted tag_gone_some = ("A tag this filter used is gone. It now looks for the others.", "{n} tags this filter used are gone. It now looks for the others.");
}
