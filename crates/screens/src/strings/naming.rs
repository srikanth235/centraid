//! Words for a name that exists already: the line at the field, renaming and merging.

catalog! {
    plain exists = ("“{name}” already exists.", "“{name}” already exists.");
    plain use_it = ("Use it", "Use it");
    plain merge = ("Merge", "Merge");
    plain field_name = ("Name", "Name");
    plain name_required = ("Enter a name.", "Enter a name.");
    plain rename = ("Rename", "Rename");
    plain rename_tag = ("Rename tag", "Rename tag");
    plain rename_notebook = ("Rename notebook", "Rename notebook");
    plain rename_album = ("Rename album", "Rename album");
    plain rename_folder = ("Rename folder", "Rename folder");
    plain rename_place = ("Rename place", "Rename place");
    plain rename_workout_kind = ("Rename workout kind", "Rename workout kind");
    plain rename_touch_kind = ("Rename catch-up kind", "Rename catch-up kind");
    plain rename_relation = ("Rename relation", "Rename relation");
    plain merge_into = ("Merge {from} into", "Merge {from} into");
    plain merge_tag_title = ("Merge {from} into {into}?", "Merge {from} into {into}?");
    plain merge_tag_body = ("{from} becomes {into} on {items}. This can’t be undone.", "{from} becomes {into} on {items}. This can’t be undone.");
    plain merged = ("Merged into {into}", "Merged into {into}");
    plain merge_title = ("Merge “{from}” into “{into}”?", "Merge “{from}” into “{into}”?");
    plain merge_body = ("Everything in “{from}” moves to “{into}”, and “{from}” is gone. This can’t be undone.", "Everything in “{from}” moves to “{into}”, and “{from}” is gone. This can’t be undone.");
}
