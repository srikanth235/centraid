# Backup measurement boundaries

The outstanding physical-phone checks are tracked in [#1080](https://github.com/srikanth235/centraid/issues/1080) and [#1188](https://github.com/srikanth235/centraid/issues/1188). Simulator background scheduling cannot establish what iOS grants a phone; an emulator is not a performance reference device.

Use synthetic assets and a disposable vault on named reference iOS/Android devices, a reachable gateway, and the same build/corpus for comparisons. Include paired Live Photos, edited images, cloud-only iOS originals and files spanning several chunks. Record unfinished and refused items separately from successful durations; a duration from completed items alone hides failures.

For an overnight run, leave iOS in the app switcher rather than force-quitting it. A force-quit prevents background execution until the next launch. Collect OS logs before opening the app in the morning so the foreground pass does not overwrite the evidence of overnight work. The current backup runs in-process; `nsurlsessiond` activity is not evidence for this transport.

For restore, use a second disposable phone and preserve the old phone until its refusal after takeover has been observed. A mounted restored grid and an independently checked fetched original prove different things. Never erase a member's device to conduct this check.

Store measurements, OS logs and screenshots as issue/CI artifacts, not tracked evidence files. Record device, OS, build, corpus counts/bytes, network and power state, completed/waiting/refused counts, and observed durations. Durations are observations, never repository gate thresholds.
