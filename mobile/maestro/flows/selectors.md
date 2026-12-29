# Maestro selectors

Use the control that performs the action. Rust assigns most IDs in [the shared screens](../../../crates/screens/src/room/). Compose exposes test tags as resource IDs and SwiftUI sets accessibility identifiers. [Room snapshots](../../../crates/screens/tests/rooms/) show shared selectors as `#id`. Check the native accessibility tree for each platform too, especially around menus and scroll views.

## Launch and navigation

| Control | Android | iOS |
| --- | --- | --- |
| Welcome actions | `welcome/start`, `welcome/restore` | Same |
| Welcome points | `welcome/point/0` through `welcome/point/3` | The four spoken headings in [first-launch.yaml](first-launch.yaml) |
| Connect your apps | `connect/calendar`, `connect/people`, `connect/continue` | Same |
| Home | `block-widgets` | `home-grid` |
| Home actions | `home/courtyard` or `home/status`, `tile/<app>`, `tab/home`, `tab/chat`, `tab/backup` | Same |
| Back to Home and More | `band/home`, `band/more` | Same |
| Search key | `band-search` | `band/search` |
| Search field and close key | `search/input/.*`, `search/close` | Same |
| Empty state | `block-empty` | `kit-empty` |
| Failed read | `kit-failure` | Same |

The Android shell adds wrappers such as `room-home`, `room-calendar` and `room-welcome`. Restrict assertions on those wrappers to Android. The shared search-key pattern is `band[-/]search`. Each time search opens it receives a fresh input ID.

[Onboarding](onboarding.yaml) runs [first launch](first-launch.yaml) on a disposable installation. Both flows clear app state. The iOS Keychain survives that reset. A new vault keeps its recovery key privately and proceeds to Connect your apps. The separate recovery key screen uses `words-shown`, `words-save-copy` and `words-show-primary`.

## Mini apps

- Calendar opens its menu with `key/view`. Both phones use `key/view/menu/<view>` for `day`, `week`, `month`, `year` and `list`. Reopen the menu and check the selected row. Android exposes `canvas-calendar-grid` and `calendar-view-<view>`. iOS exposes `cal/grid`. List has no grid. Year has no `header/period` button. `key/today` appears away from the current period.
- Docs offers `first/docs/action` when empty. People offers `first/people/action` to connect Contacts, or `access/settings` after a refusal. Locker exposes `wall/unlock` while locked.
- In Reminders, `key/add` starts quick entry. Match `field/quick(-input)?` on both phones. Return adds a reminder and starts another. `key/done` finishes, and `capture/info` opens details.
- Photos uses `tile/<assetId>` for a grid cell. Menu and filter selectors depend on the screen. Read the exact IDs from the room and confirm them on the phone.
