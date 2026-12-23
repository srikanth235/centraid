//! Sentences of `backup.check`, "Check my backup" (#1188, B6, ruling 18). One line per device
//! says what was found; a second says how; a failure says what is wrong in words a member can
//! act on, and no sentence names a command.

catalog! {
    plain check_back = ("Backup", "Backup");
    plain check_title = ("Check my backup", "Check my backup");
    counted check_waiting = ("{count} file is still waiting to back up.", "{count} files are still waiting to back up.");
    plain check_videos_excluded = ("Videos weren’t checked.", "Videos weren’t checked.");
    plain check_photos_so_far = ("{photos} are backed up so far.", "{photos} are backed up so far.");
    plain check_intro = ("Opens your backup in a spare copy and reads files from it. Your vault isn’t touched.", "Opens your backup in a spare copy and reads files from it. Your vault isn’t touched.");
    plain check_heading_running = ("Checking", "Checking");
    plain check_heading_repair = ("Backing up", "Backing up");
    // WHAT A BACKUP THAT WAS CHECKED SAYS. `{when}` is the backup's own date, in the member's
    // zone: "Tuesday 10 November, 21:40".
    plain check_opens = ("Your backup from {when} opens.", "Your backup from {when} opens.");
    plain check_opens_whole = ("Your backup from {when} opens. Everything in it was read.", "Your backup from {when} opens. Everything in it was read.");
    plain check_wont_open = ("The newest backup is damaged.", "The newest backup is damaged.");
    plain check_missing_one = ("Your backup from {when} is missing 1 file.", "Your backup from {when} is missing 1 file.");
    plain check_missing_many = ("Your backup from {when} is missing {n} files.", "Your backup from {when} is missing {n} files.");
    plain check_damaged = ("Your backup from {when} has a damaged file.", "Your backup from {when} has a damaged file.");
    plain check_older_opens = ("The one from {when} is fine.", "The one from {when} is fine.");
    counted check_read_parts = ("{read} was read, and parts of {parts} more.", "{read} were read, and parts of {parts} more.");
    counted check_there = ("{count} file is there.", "{count} files are there.");
    counted check_read = ("{read} was read.", "{read} were read.");

    // NOT RUN IS NOT A PASS AND NOT A FAILURE.
    plain check_not_run = ("Not checked", "Not checked");
    plain check_not_paired = ("It isn’t paired with this phone.", "It isn’t paired with this phone.");
    plain check_no_answer = ("It didn’t answer.", "It didn’t answer.");
    plain check_too_old = ("It needs an update. Update Centraid on {name}, then check again.", "It needs an update. Update Centraid on {name}, then check again.");
    plain check_pair_again = ("It doesn’t recognize this phone. Pair it again.", "It doesn’t recognize this phone. Pair it again.");
    plain check_moved = ("Another phone took over this backup.", "Another phone took over this backup.");
    plain check_wifi = ("Checking needs Wi-Fi.", "Checking needs Wi-Fi.");
    plain check_space = ("This phone needs more free space.", "This phone needs more free space.");
    plain check_stopped = ("It was stopped before it finished.", "It was stopped before it finished.");
    plain check_nothing_yet = ("Nothing is backed up here yet.", "Nothing is backed up here yet.");

    // WHILE IT RUNS: the bar's words.
    plain check_part = ("{percent}%", "{percent}%");
    plain check_pausing = ("Pausing the backup first", "Pausing the backup first");
    plain check_repair_foot = ("Sending a fresh copy, then checking it.", "Sending a fresh copy, then checking it.");
    plain check_foot_done = ("Checked {when}", "Checked {when}");
    plain check_foot_unpaired = ("No backup device is paired.", "No backup device is paired.");
    plain check_failed = ("The check didn’t finish.", "The check didn’t finish.");
    plain check_retry = ("Try again", "Try again");
    plain check_foot_problem = ("Found a problem {when}", "Found a problem {when}");
    plain check_row_never = ("Opens a copy to prove it restores", "Opens a copy to prove it restores");
    plain check_start = ("Check my backup", "Check my backup");
    plain check_again = ("Check again", "Check again");
    plain check_stop = ("Stop", "Stop");
    // THE ROW ON BACKUP that opens the page.
    plain check_row = ("Check my backup", "Check my backup");

    // THE STALE NOTICE (`backup::stale`), written before the day comes: no reason is claimed.
    plain stale_title = ("Backup is {n} days old", "Backup is {n} days old");
    plain stale_body = ("Nothing has reached {device} since {since}. Open Centraid to see why.", "Nothing has reached {device} since {since}. Open Centraid to see why.");
    plain stale_backlog_title = ("Some files are not backed up", "Some files are not backed up");
    plain stale_backlog_body = ("Items added {since} still haven’t reached a backup device. Open Centraid to see why.", "Items added {since} still haven’t reached a backup device. Open Centraid to see why.");
    plain stale_never_title = ("Not backed up yet", "Not backed up yet");
    plain stale_never_body = ("Nothing has reached {device} since it was paired on {since}. Open Centraid to see why.", "Nothing has reached {device} since it was paired on {since}. Open Centraid to see why.");
}
