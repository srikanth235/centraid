//! THE ONE PERMISSION VOICE (#1185): what every ask and every refusal of a phone grant says, for every
//! resource that has one. `kit::permission` picks the sentence; the shells report the state and word nothing.
//!
//! Four states, one shape each: not asked ("Centraid needs access to ..."), refused (it is off; Settings
//! turns it on), restricted (the phone itself does not allow it; there is no Settings pointer, because
//! no button here can change it) and limited (a grant that is not enough for what the resource is for).

catalog! {
    plain photos_not_asked = ("Centraid needs access to your photos.", "Centraid needs access to your photos.");
    plain photos_refused = ("Photo access is off. Turn it on in Settings.", "Photo access is off. Turn it on in Settings.");
    plain photos_unseen = ("Photo library access is off. Photos and videos you add here stay visible.", "Photo library access is off. Photos and videos you add here stay visible.");
    plain photos_restricted = ("This phone does not allow photo access.", "This phone does not allow photo access.");
    plain calendar_not_asked = ("Centraid needs access to your calendar.", "Centraid needs access to your calendar.");
    plain calendar_refused = ("Calendar access is off. Turn it on in Settings.", "Calendar access is off. Turn it on in Settings.");
    plain calendar_unseen = ("Access to your phone calendar is off. Events you add here stay visible.", "Access to your phone calendar is off. Events you add here stay visible.");
    plain calendar_restricted = ("This phone does not allow calendar access.", "This phone does not allow calendar access.");
    plain contacts_not_asked = ("Centraid needs access to your contacts.", "Centraid needs access to your contacts.");
    plain contacts_refused = ("Contacts access is off. Turn it on in Settings.", "Contacts access is off. Turn it on in Settings.");
    plain contacts_unseen = ("Access to phone contacts is off. People you add here stay visible.", "Access to phone contacts is off. People you add here stay visible.");
    plain contacts_restricted = ("This phone does not allow contacts access.", "This phone does not allow contacts access.");
    plain reminders_not_asked = ("Centraid needs access to your reminders.", "Centraid needs access to your reminders.");
    plain reminders_refused = ("Reminders access is off. Turn it on in Settings.", "Reminders access is off. Turn it on in Settings.");
    plain reminders_unseen = ("Centraid can’t see your reminders.", "Centraid can’t see your reminders.");
    plain reminders_restricted = ("This phone does not allow reminders access.", "This phone does not allow reminders access.");
    plain health_not_asked = ("Centraid needs access to Health.", "Centraid needs access to Health.");
    plain health_refused = ("Health access is off. Turn it on in Settings.", "Health access is off. Turn it on in Settings.");
    plain health_unseen = ("Centraid can’t see your health data.", "Centraid can’t see your health data.");
    plain health_restricted = ("This phone does not allow Health access.", "This phone does not allow Health access.");
    plain camera_not_asked = ("Centraid needs access to the camera.", "Centraid needs access to the camera.");
    plain camera_refused = ("Camera access is off. Turn it on in Settings.", "Camera access is off. Turn it on in Settings.");
    plain camera_restricted = ("This phone does not allow camera access.", "This phone does not allow camera access.");
    plain files_not_asked = ("Centraid needs access to your files.", "Centraid needs access to your files.");
    plain files_refused = ("File access is off. Turn it on in Settings.", "File access is off. Turn it on in Settings.");
    plain files_restricted = ("This phone does not allow file access.", "This phone does not allow file access.");
    plain storage_full = ("The phone is full. Free up space and try again.", "The phone is full. Free up space and try again.");
    plain photos_limited = ("Centraid sees only the photos you chose.", "Centraid sees only the photos you chose.");
    plain calendar_limited = ("Centraid needs full calendar access, not only adding events. Turn it on in Settings.", "Centraid needs full calendar access, not only adding events. Turn it on in Settings.");
    plain contacts_limited = ("Centraid sees only the contacts you chose. Allow all of them in Settings.", "Centraid sees only the contacts you chose. Allow all of them in Settings.");
    plain reminders_limited = ("Centraid needs full access to your reminders. Turn it on in Settings.", "Centraid needs full access to your reminders. Turn it on in Settings.");
    plain notifications_not_asked = ("Centraid needs to send notifications to remind you.", "Centraid needs to send notifications to remind you.");
    plain notifications_refused = ("Notifications are off.", "Notifications are off.");
    plain notifications_inexact = ("Alerts may arrive a few minutes late. Allow exact timing in Settings.", "Alerts may arrive a few minutes late. Allow exact timing in Settings.");
    plain notifications_channel_off = ("{channel} alerts are off. Turn them on in Settings.", "{channel} alerts are off. Turn them on in Settings.");
    plain notifications_reminders_off = ("The Reminders channel is off.", "The Reminders channel is off.");
    plain notifications_backup_channel_fallback = ("Backup", "Backup");
    plain notifications_open_settings = ("Open Settings", "Open Settings");
    plain notifications_restricted = ("This phone does not allow notifications.", "This phone does not allow notifications.");
}
