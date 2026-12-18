# Instrument Sans

The [design tokens](../tokens.toml) define two weights. On phones the regular role (400) uses a custom **Book** face at 470. A true 400 looked thin on the phone and 500 was too heavy. Keep the role at 400. The web uses the regular 400 subset and both platforms use 600 for semibold.

Run `cargo xtask design` from the repository root to distribute the fonts and `cargo xtask design --check` to verify generated files. Edit source files here and review changes to the generated platform assets.

## Sources and licence

Instrument Sans is © 2022 The Instrument Sans Project Authors. Keep the [SIL Open Font License 1.1](OFL.txt) with every redistributed copy. The derived Book face is a modified version.

| File | Origin |
| --- | --- |
| [Book](InstrumentSans_470Book.ttf) | Derived from the [upstream variable face](https://github.com/Instrument/instrument-sans/tree/7fa22308a3d0c94ee2b3cd537a1196b65db34a3e/fonts/variable) at weight 470 and default width 100. |
| [SemiBold](InstrumentSans-SemiBold.ttf) | [Static face at the same revision](https://github.com/Instrument/instrument-sans/tree/7fa22308a3d0c94ee2b3cd537a1196b65db34a3e/fonts/ttf). |
| Latin and Latin Extended WOFF2 files | `@fontsource/instrument-sans@5.2.5` at weights 400 and 600. |

## Rebuilding the Book face

Use an isolated environment with FontTools installed and the pinned variable font in a scratch directory. FontTools is only needed to derive a new instance. Run the following there.

```sh
fonttools varLib.instancer -o InstrumentSans_470Book.ttf \
  "InstrumentSans[wdth,wght].ttf" wght=470 wdth=100
```

Name the family Instrument Sans Book and leave the subfamily Regular. iOS resolves the PostScript name `InstrumentSans-Book`. The second pass below retains that distinction and records the weight in the STAT table.

```python
from fontTools.ttLib import TTFont
from fontTools.ttLib.tables import otTables as ot

f = TTFont("InstrumentSans_470Book.ttf")
for nid, value in {
    1: "Instrument Sans Book", 2: "Regular", 3: "1.000;NONE;InstrumentSans-Book",
    4: "Instrument Sans Book", 6: "InstrumentSans-Book",
    5: "Version 1.000; derived static instance of Instrument Sans at wght=470",
    10: ("Instrument Sans Book, derived at wght=470 wdth=100 with fonttools varLib.instancer "
         "from Instrument/instrument-sans commit 7fa22308a3d0c94ee2b3cd537a1196b65db34a3e. "
         "Licensed under the SIL Open Font License 1.1."),
}.items():
    f["name"].setName(value, nid, 3, 1, 0x409)   # Windows
    f["name"].setName(value, nid, 1, 0, 0)       # Macintosh
for nid in (16, 17):
    f["name"].removeNames(nameID=nid)            # they exist only to disagree with 1/2
f["OS/2"].usWeightClass = 470
# STAT lost its weight row — the instancer drops every axis value the instance
# does not sit on, and 470 is none of 400/500/600/700. A wght axis record with
# no value elides to the fallback name, i.e. reports itself as "Regular".
stat = f["STAT"].table
i = next(n for n, a in enumerate(stat.DesignAxisRecord.Axis) if a.AxisTag == "wght")
v = ot.AxisValue()
v.Format, v.AxisIndex, v.Flags, v.Value = 1, i, 0, 470.0
v.ValueNameID = f["name"].addName("Book")
stat.AxisValueArray.AxisValue.append(v)
stat.AxisValueCount = len(stat.AxisValueArray.AxisValue)
f.save("InstrumentSans_470Book.ttf")
```

## Verification

Check the font metadata before replacing the committed instance. Serialization and timestamps can change the hash of a rebuilt file. These are the values for the committed bytes.

```
filename          : InstrumentSans_470Book.ttf
OS/2.usWeightClass: 470
family (id 1)     : Instrument Sans Book
subfamily (id 2)  : Regular
full (id 4)       : Instrument Sans Book
PostScript (id 6) : InstrumentSans-Book
version (id 5)    : Version 1.000; derived static instance of Instrument Sans at wght=470
glyph count       : 501
variable axes left: False      (fvar dropped)
avar left         : False      (avar dropped)
sha256            : bf0b48e6e4c4b98b9b1fa88b8ed3baa3ae333524b91e020247dec11c107eeae1
```
