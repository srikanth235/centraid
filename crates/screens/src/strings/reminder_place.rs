//! Words for a reminder that rings at a place: the Place sheet, what the alert says and what stops
//! one from ringing.

catalog! {
    plain title = ("Place", "Place");
    plain noun = ("place", "place");
    plain when = ("When", "When");
    plain arrive = ("When I arrive", "When I arrive");
    plain leave = ("When I leave", "When I leave");
    plain search = ("Search your places", "Search your places");
    plain here = ("Where I am now", "Where I am now");
    plain here_hint = ("Give it a name to use it again", "Give it a name to use it again");
    plain finding = ("Finding where you are…", "Finding where you are…");
    plain not_found = ("This phone could not say where it is. Try again in a moment.", "This phone could not say where it is. Try again in a moment.");
    counted found = ("Found, to within 1 metre", "Found, to within {n} metres");
    plain rough = ("This phone only said roughly where it is. Let Centraid see the precise location, then try again.", "This phone only said roughly where it is. Let Centraid see the precise location, then try again.");
    plain name = ("Name", "Name");
    plain name_hint = ("What you call it", "What you call it");
    plain name_first = ("Give this place a name first.", "Give this place a name first.");
    counted reminders_here = ("1 reminder here", "{n} reminders here");
    plain from_reminder = ("From a reminder", "From a reminder");
    plain from_event = ("From an event", "From an event");
    plain from_photos = ("From Photos", "From Photos");
    plain named = ("A place you named", "A place you named");
    plain no_match = ("No place of yours has that name. “Where I am now” adds one while you are there.", "No place of yours has that name. “Where I am now” adds one while you are there.");
    plain near = ("How near", "How near");
    counted metres = ("1 metre", "{n} metres");
    plain one_kilometre = ("1 km", "1 km");
    plain remove = ("Remove place", "Remove place");
    plain about = ("The phone watches for this place by itself, even with Centraid closed, and Centraid never sends where you are anywhere. It asks for location access the first time you choose a place, and needs the precise location. For somewhere new, use “Where I am now” while you are there.", "The phone watches for this place by itself, even with Centraid closed, and Centraid never sends where you are anywhere. It asks for location access the first time you choose a place, and needs the precise location. For somewhere new, use “Where I am now” while you are there.");
    plain android_late = ("With Centraid closed, Android looks about every half hour. An alert can come that much later, and a short visit can be missed.", "With Centraid closed, Android looks about every half hour. An alert can come that much later, and a short visit can be missed.");
    plain arrived = ("You’ve arrived at {place}", "You’ve arrived at {place}");
    plain arrived_there = ("You’ve arrived", "You’ve arrived");
    plain left = ("You’ve left {place}", "You’ve left {place}");
    plain left_there = ("You’ve left", "You’ve left");
    plain not_asked = ("This will ring once Centraid may see where this phone is.", "This will ring once Centraid may see where this phone is.");
    plain allow = ("Allow location", "Allow location");
    plain refused = ("This will not ring. Centraid may not see where this phone is.", "This will not ring. Centraid may not see where this phone is.");
    plain imprecise = ("This will not ring until Centraid may see the precise location. It only has the rough one.", "This will not ring until Centraid may see the precise location. It only has the rough one.");
    plain switched_off = ("This will not ring while location is off on this phone.", "This will not ring while location is off on this phone.");
    plain while_open = ("This rings only while Centraid is open. Choose “Allow all the time” to hear it with Centraid closed.", "This rings only while Centraid is open. Choose “Allow all the time” to hear it with Centraid closed.");
    plain always = ("Allow all the time", "Allow all the time");
    plain open_settings = ("Open Settings", "Open Settings");
    counted waits = ("This phone watches 1 place at a time, the soonest due first. This one waits its turn.", "This phone watches {n} places at a time, the soonest due first. This one waits its turn.");
}
