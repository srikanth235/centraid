# Font provenance and native optical weight

Instrument Sans is © 2022 The Instrument Sans Project Authors, under [SIL OFL 1.1](OFL.txt). The license must accompany redistributed fonts. The family has no Reserved Font Name; the modified native face is nevertheless renamed **Instrument Sans Book** so it is distinguishable from upstream.

Native's 400 register uses an optical 470 face because phone grayscale antialiasing made 400 read too thin; 500 was judged too heavy ([owner ruling #1029](https://github.com/srikanth235/centraid/issues/1029)). This is a native lowering, not a third design weight. The [emitter](../../crates/xtask/src/design_emit.rs) and [FontRegistrationTests](../../mobile/iosApp/Tests/FontRegistrationTests.swift) own registration.

The native source is [Instrument/instrument-sans at 7fa22308a3d0c94ee2b3cd537a1196b65db34a3e](https://github.com/Instrument/instrument-sans/tree/7fa22308a3d0c94ee2b3cd537a1196b65db34a3e): SemiBold from `fonts/ttf`, Book derived from the variable face in `fonts/variable`. Web subsets came from `@fontsource/instrument-sans@5.2.5`. The upstream has no tagged release; a branch would let line boxes change beneath us.

Regeneration uses external fontTools in a throwaway environment. Instantiate `wght=470 wdth=100`; leaving the width axis variable requires native variation plumbing that static registration does not supply. Rename the family/full name to `Instrument Sans Book`, PostScript name to `InstrumentSans-Book`, and subfamily to `Regular`; nameID 2 is restricted to Regular/Italic/Bold/Bold Italic, so putting Book there is invalid. The STAT weight value must name Book as well. Keep the derivation and upstream revision in nameID 10.

[FontRegistrationTests](../../mobile/iosApp/Tests/FontRegistrationTests.swift) reads the shipped face rather than trusting its filename. Use a real app bundle to check a replacement; a host-only font parser cannot prove `UIFont(name:)` resolves it.
