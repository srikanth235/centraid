use crate::common::{self, world::World};
use centraid_vault::action_key::KeyMark;
use centraid_vault::blob::StagedDerivative;
use centraid_vault::commands::Registry;
use centraid_vault::pdf::{Drawing, FieldKind, FieldValue, SignatureKey, painted};
use centraid_vault::{Command, CommandStatus, Principal, VaultError};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary, text_string};
use serde_json::{Value, json};
use std::io::{Cursor, Write};

fn world(seed: &str) -> World {
    World {
        scratch: common::Scratch::founded_with_blobs(seed).expect("vault"),
        registry: Registry::with_system_commands().expect("commands"),
    }
}

fn add(w: &World, bytes: &[u8], mime: &str) -> String {
    let hash = w.vault().blobs().unwrap().put(bytes).unwrap();
    w.ok("blob.stage", json!({"hash":hash, "size":bytes.len()}));
    let output = if mime == "application/pdf" {
        w.ok(
            "document.add",
            json!({"blob":hash,"media_type":mime,"title":"Original"}),
        )
    } else {
        w.ok("photo.add", json!({"blob":hash,"media_type":mime}))
    };
    output["id"].as_str().unwrap().to_owned()
}

fn rev(w: &World, id: &str) -> i64 {
    w.one("SELECT edit_version FROM entity WHERE id = ?1", &[id])
}

fn bytes(w: &World, id: &str) -> Vec<u8> {
    let hash: String = w.one("SELECT blob FROM document WHERE id = ?1", &[id]);
    w.vault().blobs().unwrap().get(&hash).unwrap()
}

fn source(w: &World, id: &str) -> Value {
    json!({"id":id, "expected_rev":rev(w,id)})
}

fn edit(w: &World, id: &str, changes: Value) -> Value {
    json!({"id":id, "expected_rev":rev(w,id),"changes":changes})
}

fn refuse(w: &World, name: &str, args: Value) -> String {
    let cmd = Command::new(name, args);
    match w
        .vault()
        .execute(&w.registry, &Principal::owner("phone"), &cmd)
    {
        Err(VaultError::Refused { sentence }) => sentence,
        Ok(outcome) if outcome.status == CommandStatus::Failed => common::said(&outcome).unwrap(),
        other => panic!("unexpected result: {other:?}"),
    }
}

fn numbers(values: [i32; 4]) -> Vec<Object> {
    values.map(Object::from).into()
}

fn fixture(turns: &[i32]) -> Document {
    let mut doc = Document::with_version("1.7");
    let root = doc.new_object_id();
    let mut pages: Vec<Object> = Vec::new();
    for (i, &rotation) in turns.iter().enumerate() {
        let content = format!("q % original-page-{}\nQ\n", i + 1);
        let contents = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        let page = doc.add_object(dictionary! {
            "Type"=>"Page", "Parent"=>root, "Rotate"=>rotation, "Contents"=>contents,
        });
        pages.push(page.into());
    }
    doc.set_object(root, dictionary! {
        "Type"=>"Pages","Kids"=>pages,"Count"=>turns.len() as i64,
        "MediaBox"=>numbers([0,0,300,420]),"CropBox"=>numbers([10,20,210,320]),"Resources"=>dictionary!{}
    });
    let catalog = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>root});
    doc.trailer.set("Root", catalog);
    doc
}

fn serialize(mut doc: Document) -> Vec<u8> {
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

fn box_appearance(doc: &mut Document, name: &str) -> Dictionary {
    let mut part = |content: &[u8]| {
        doc.add_object(Stream::new(dictionary! {
        "Type"=>"XObject","Subtype"=>"Form","BBox"=>numbers([0,0,12,12]), "Resources"=>dictionary!{}
    }, content.to_vec()))
    };
    dictionary! {"N"=>dictionary!{"Off"=>part(b"0 0 12 12 re S"),name=>part(b"0 0 12 12 re f")}}
}

fn widget(page: ObjectId, rect: [i32; 4]) -> Dictionary {
    dictionary! {"Type"=>"Annot","Subtype"=>"Widget","P"=>page,"Rect"=>numbers(rect),"F"=>4}
}

fn form() -> Document {
    let mut doc = fixture(&[0, 90]);
    let page = doc.get_pages()[&1];
    let mut name = widget(page, [20, 260, 150, 300]);
    name.set("FT", "Tx");
    name.set("T", text_string("name"));
    name.set("TU", text_string("Your name"));
    name.set("MaxLen", 12);
    let name = doc.add_object(name);
    let mut choice = widget(page, [20, 210, 150, 240]);
    choice.set("FT", "Ch");
    choice.set("T", text_string("role"));
    choice.set("Ff", 1 << 17);
    choice.set(
        "Opt",
        vec![
            Object::Array(vec![text_string("M"), text_string("Member")]),
            text_string("Guest"),
        ],
    );
    let choice = doc.add_object(choice);
    let mut tick = widget(page, [20, 180, 32, 192]);
    tick.set("FT", "Btn");
    tick.set("T", text_string("terms"));
    tick.set("AP", box_appearance(&mut doc, "Agree"));
    tick.set("AS", "Off");
    tick.set("V", "Off");
    let tick = doc.add_object(tick);
    let radio = doc.new_object_id();
    let mut kids: Vec<Object> = Vec::new();
    for (name, left) in [("A", 20), ("B", 50)] {
        let mut button = widget(page, [left, 140, left + 12, 152]);
        button.set("Parent", radio);
        button.set("AS", "Off");
        button.set("AP", box_appearance(&mut doc, name));
        kids.push(doc.add_object(button).into());
    }
    doc.set_object(
        radio,
        dictionary! {"T"=>text_string("group"),"FT"=>"Btn","Ff"=>32768,"Kids"=>kids.clone()},
    );
    let roots: Vec<Object> = vec![radio.into(), tick.into(), choice.into(), name.into()];
    kids.extend_from_slice(&roots[1..]);
    doc.get_dictionary_mut(page).unwrap().set("Annots", kids);
    doc.catalog_mut().unwrap().set("AcroForm",dictionary!{
        "Fields"=>roots, "DA"=>Object::string_literal("/Helv 10 Tf 0 g"),
        "DR"=>dictionary!{"Font"=>dictionary!{"Helv"=>dictionary!{
            "Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"
        }}}
    });
    doc
}

fn annotations(doc: &Document, page: u32) -> Vec<&Dictionary> {
    let id = doc.get_pages()[&page];
    doc.get_dictionary(id)
        .unwrap()
        .get(b"Annots")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|item| doc.get_dictionary(item.as_reference().unwrap()).unwrap())
        .collect()
}

fn appearance<'a>(doc: &'a Document, annot: &Dictionary) -> &'a Stream {
    let normal = annot
        .get(b"AP")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"N")
        .unwrap();
    doc.get_object(normal.as_reference().unwrap())
        .unwrap()
        .as_stream()
        .unwrap()
}

#[test]
fn form_values_and_appearances_change_together_in_one_replayable_version() {
    let w = world("pdf-form");
    let original = serialize(form());
    let id = add(&w, &original, "application/pdf");
    let before = rev(&w, &id);
    let inspect = w.vault().pdf_form(&id, before).unwrap();
    assert_eq!(inspect.filled, 0);
    assert_eq!(
        inspect
            .fields
            .iter()
            .map(|f| (f.name.as_str(), f.kind))
            .collect::<Vec<_>>(),
        [
            ("name", FieldKind::Text),
            ("role", FieldKind::Choice),
            ("terms", FieldKind::Tick),
            ("group", FieldKind::Radio)
        ]
    );
    assert_eq!(inspect.fields[0].label, "Your name");
    assert_eq!(inspect.fields[0].max_length, Some(12));
    assert_eq!(inspect.fields[0].widgets[0].rect, [10., 20., 130., 40.]);
    assert_eq!(inspect.fields[1].options[0].label, "Member");
    let changes = json!([
        {"op":"fill","field":"name","value":"Jane"},
        {"op":"fill","field":"role","value":"M"},
        {"op":"fill","field":"terms","value":true},
        {"op":"fill","field":"group","value":"B"}
    ]);
    let input = edit(&w, &id, changes);
    let cmd = Command::new("document.edit_pdf", input.clone());
    let mark = KeyMark {
        key: "form-save",
        asked: "form-edits",
    };
    let apply = || {
        w.vault()
            .execute_keyed(&w.registry, &Principal::owner("phone"), &cmd, Some(&mark))
            .unwrap()
    };
    let outcome = apply();
    assert_eq!(
        outcome.status,
        CommandStatus::Executed,
        "{:?}",
        outcome.detail
    );
    assert_eq!(outcome.output["replaced"], true);
    let after = rev(&w, &id);
    assert_eq!(after, before + 1);
    assert_eq!(outcome.output["rev"], after);
    assert!(apply().replayed);
    assert!(!refuse(&w, "document.edit_pdf", input).is_empty());
    assert!(w.vault().pdf_form(&id, before).is_err());
    let inspect = w.vault().pdf_form(&id, after).unwrap();
    assert_eq!(inspect.filled, 4);
    let values = inspect
        .fields
        .iter()
        .map(|f| serde_json::to_value(&f.value).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(json!(values), json!(["Jane", "M", true, "B"]));
    let edited = bytes(&w, &id);
    let saved = Document::load_mem(&edited).unwrap();
    let fields = annotations(&saved, 1);
    assert_eq!(fields.len(), 5);
    for (index, value) in [(0, "Off"), (1, "B"), (2, "Agree")] {
        assert_eq!(
            fields[index].get(b"AS").unwrap().as_name().unwrap(),
            value.as_bytes()
        );
    }
    for (index, visible) in [(3, "Member"), (4, "Jane")] {
        let commands = &appearance(&saved, fields[index]).content;
        assert!(String::from_utf8_lossy(commands).contains(&hex::encode(visible)));
    }
    assert_eq!(
        w.one::<i64>(
            "SELECT count(*) FROM revision_blob WHERE entity_id=?1",
            &[&id]
        ),
        1
    );
    w.ok("history.undo", json!({"id":id}));
    assert_eq!(bytes(&w, &id), original);
}

#[test]
fn marks_and_field_rectangles_use_the_rotated_visible_crop_in_both_directions() {
    let w = world("pdf-rotation");
    let mut doc = fixture(&[0, 90, 180, 270]);
    let rects = [
        [20, 260, 50, 300],
        [30, 30, 70, 60],
        [170, 40, 200, 80],
        [150, 280, 190, 310],
    ];
    let mut fields = Vec::<Object>::new();
    let mut changes = Vec::new();
    for (index, rect) in rects.into_iter().enumerate() {
        let n = index as u32 + 1;
        let page = doc.get_pages()[&n];
        let mut field = widget(page, rect);
        field.set("FT", "Tx");
        field.set("T", text_string(&format!("page-{n}")));
        let field = doc.add_object(field);
        fields.push(field.into());
        doc.get_dictionary_mut(page)
            .unwrap()
            .set("Annots", vec![Object::Reference(field)]);
        changes.push(json!({"op":"highlight","page":n,"rect":[10,20,30,40],"colour":"yellow"}));
        changes.push(json!({"op":"pen","page":n,"strokes":[[[100,45],[101,43],[102,46]],[[100,46],[101,44]]],"width":1.5,"colour":"blue"}));
        changes.push(json!({"op":"text","page":n,"rect":[25,70,130,25],"text":"Reviewed","size":12,"colour":"black"}));
        changes.push(json!({"op":"signature","page":n,"rect":[30,110,70,28],"drawing":{"strokes":[[[0,1],[0.5,0],[1,1]]]}}));
    }
    doc.catalog_mut()
        .unwrap()
        .set("AcroForm", dictionary! {"Fields"=>fields});
    let id = add(&w, &serialize(doc), "application/pdf");
    w.ok("document.edit_pdf", edit(&w, &id, Value::Array(changes)));
    let output = bytes(&w, &id);
    let doc = Document::load_mem(&output).unwrap();
    let read = w.vault().pdf_form(&id, rev(&w, &id)).unwrap();
    assert_eq!(read.fields.len(), 4);
    for (index, &rect) in rects.iter().enumerate() {
        let size = read.pages[index];
        assert_eq!(size.rotation, 90 * index as i32);
        assert_eq!(
            (size.width, size.height),
            if index % 2 == 0 {
                (200., 300.)
            } else {
                (300., 200.)
            }
        );
        assert_eq!(read.fields[index].widgets[0].rect, [10., 20., 30., 40.]);
        let list = annotations(&doc, index as u32 + 1);
        assert_eq!(list.len(), 5);
        for (&entry, subtype) in list[1..]
            .iter()
            .zip(["Highlight", "Ink", "FreeText", "Ink"])
        {
            assert_eq!(
                entry.get(b"Subtype").unwrap().as_name().unwrap(),
                subtype.as_bytes()
            );
            assert!(!appearance(&doc, entry).content.is_empty());
            assert_eq!(entry.get(b"F").unwrap().as_i64().unwrap(), 4);
        }
        let coords = list[1]
            .get(b"Rect")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_float_f64().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(coords, rect.map(f64::from));
        assert_eq!(
            list[1]
                .get(b"QuadPoints")
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            8
        );
        assert_eq!(
            list[2].get(b"InkList").unwrap().as_array().unwrap().len(),
            2
        );
        assert_eq!(
            lopdf::decode_text_string(list[3].get(b"Contents").unwrap()).unwrap(),
            "Reviewed"
        );
        assert_eq!(
            list[4].get(b"InkList").unwrap().as_array().unwrap()[0]
                .as_array()
                .unwrap()
                .len(),
            6
        );
    }
}

fn png() -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(80, 50)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .unwrap();
    cursor.into_inner()
}

fn page_sizes(w: &World, id: &str) -> Vec<(i32, i32, i32)> {
    w.vault()
        .pdf_form(id, rev(w, id))
        .unwrap()
        .pages
        .iter()
        .map(|s| (s.width as i32, s.height as i32, s.rotation))
        .collect()
}

#[test]
fn page_copies_and_combinations_are_independent_documents_and_page_changes_are_one_edit() {
    let w = world("pdf-pages");
    let original = serialize(fixture(&[0, 90, 180]));
    let id = add(&w, &original, "application/pdf");
    let other = add(&w, &serialize(fixture(&[270])), "application/pdf");
    let picture = add(&w, &png(), "image/png");
    let mut chosen = source(&w, &id);
    chosen["pages"] = json!([3, 1]);
    let copy = w.vault().ids().next();
    let make_copy = json!({"id":copy,"title":"Two pages","sources":[chosen]});
    w.ok("document.create_pdf", make_copy.clone());
    assert!(!refuse(&w, "document.create_pdf", make_copy).is_empty());
    assert_eq!(page_sizes(&w, &copy), [(200, 300, 180), (200, 300, 0)]);
    let extracted = bytes(&w, &copy);
    let raw = String::from_utf8_lossy(&extracted);
    assert!(raw.contains("original-page-3") && raw.contains("original-page-1"));
    assert!(!raw.contains("original-page-2"));
    let merged = w.vault().ids().next();
    w.ok("document.create_pdf",json!({"id":merged,"title":"Combined","sources":[source(&w,&picture),source(&w,&copy),source(&w,&other)]}));
    assert_eq!(
        page_sizes(&w, &merged),
        [(80, 50, 0), (200, 300, 180), (200, 300, 0), (300, 200, 270)]
    );
    w.ok("entity.trash", json!({"id":copy}));
    assert!(w.vault().pdf_form(&copy, rev(&w, &copy)).is_err());
    w.ok("entity.restore", json!({"id":copy}));
    assert_eq!(bytes(&w, &copy), extracted);
    let changes = json!([
        {"op":"turn","page":2,"degrees":-90},
        {"op":"move","page":3,"to":1},
        {"op":"remove","page":2},
        {"op":"insert","at":2,"source":source(&w,&other)},
        {"op":"insert","at":4,"source":source(&w,&picture)}
    ]);
    assert_eq!(bytes(&w, &id), original);
    w.ok("document.edit_pdf", edit(&w, &id, changes));
    assert_eq!(
        page_sizes(&w, &id),
        [(200, 300, 180), (300, 200, 270), (200, 300, 0), (80, 50, 0)]
    );
    w.ok("history.undo", json!({"id":id}));
    assert_eq!(bytes(&w, &id), original);
}

#[test]
fn a_photograph_joins_a_pdf_as_its_kept_preview() {
    let w = world("pdf-photo");
    let photo = add(&w, b"\0\0\0\x18ftypheic a camera original", "image/heic");
    let id = add(&w, &serialize(fixture(&[0])), "application/pdf");
    let insert = |w: &World| {
        edit(
            w,
            &id,
            json!([{"op":"insert","at":2,"source":source(w,&photo)}]),
        )
    };
    assert!(!refuse(&w, "document.edit_pdf", insert(&w)).is_empty());
    let preview = {
        let mut cursor = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2048, 1536)
            .write_to(&mut cursor, image::ImageFormat::Jpeg)
            .unwrap();
        cursor.into_inner()
    };
    let original: String = w.one("SELECT blob FROM photo WHERE id = ?1", &[&photo]);
    let hash = w.vault().blobs().unwrap().put(&preview).unwrap();
    w.vault()
        .stage_derivative(&StagedDerivative {
            variant_of: original,
            variant: "preview".to_owned(),
            hash,
            byte_size: preview.len() as i64,
            media_type: "image/jpeg".to_owned(),
        })
        .unwrap();
    w.ok("document.edit_pdf", insert(&w));
    assert_eq!(page_sizes(&w, &id), [(200, 300, 0), (2048, 1536, 0)]);
}

#[test]
fn marks_and_form_values_are_painted_into_a_copy_for_a_renderer_that_skips_them() {
    let w = world("pdf-painted");
    let plain = serialize(fixture(&[0, 90]));
    assert!(painted(&plain).is_none());
    assert!(painted(b"%PDF-broken %%EOF").is_none());
    let id = add(&w, &serialize(form()), "application/pdf");
    w.ok(
        "document.edit_pdf",
        edit(
            &w,
            &id,
            json!([
                {"op":"fill","field":"name","value":"Asha"},
                {"op":"fill","field":"terms","value":true},
                {"op":"highlight","page":1,"rect":[10,20,30,40],"colour":"yellow"},
                {"op":"pen","page":2,"strokes":[[[10,20],[30,40]]],"width":2,"colour":"red"}
            ]),
        ),
    );
    let copy = painted(&bytes(&w, &id)).expect("a painted copy");
    let doc = Document::load_mem(&copy).unwrap();
    assert!(doc.catalog().unwrap().get(b"AcroForm").is_err());
    let marks: Vec<usize> = doc
        .get_pages()
        .values()
        .map(|&page| {
            let dict = doc.get_dictionary(page).unwrap();
            assert!(dict.get(b"Annots").is_err());
            let words = String::from_utf8_lossy(&doc.get_page_content(page)).into_owned();
            assert!(words.contains("original-page"));
            words.matches("/CentraidMark").count()
        })
        .collect();
    assert_eq!(marks, [5, 1]);
}

#[test]
fn a_form_value_that_came_without_a_drawing_is_painted_too() {
    let mut doc = form();
    for object in doc.objects.values_mut() {
        let Ok(field) = object.as_dict_mut() else {
            continue;
        };
        match field.get(b"FT").and_then(Object::as_name) {
            Ok(b"Tx") => field.set("V", text_string("Asha")),
            Ok(b"Ch") => field.set("V", text_string("M")),
            _ => {}
        }
    }
    let copy = Document::load_mem(&painted(&serialize(doc)).expect("a painted copy")).unwrap();
    let drawn: Vec<String> = copy
        .objects
        .values()
        .filter_map(|object| object.as_stream().ok())
        .map(|stream| {
            let words = stream.decompressed_content();
            String::from_utf8_lossy(&words.unwrap_or_else(|_| stream.content.clone())).into_owned()
        })
        .collect();
    for words in ["Asha", "Member"] {
        let shown = format!("<{}> Tj", hex::encode(words));
        assert!(
            drawn.iter().any(|stream| stream.contains(&shown)),
            "{words}"
        );
    }
}

#[test]
fn removing_a_page_removes_its_fields_and_combining_does_not_alias_form_names() {
    let w = world("pdf-form-pages");
    let id = add(&w, &serialize(form()), "application/pdf");
    let copy = w.vault().ids().next();
    let mut one = source(&w, &id);
    one["pages"] = json!([2]);
    w.ok(
        "document.create_pdf",
        json!({"id":copy,"title":"Blank","sources":[one]}),
    );
    assert!(
        w.vault()
            .pdf_form(&copy, rev(&w, &copy))
            .unwrap()
            .fields
            .is_empty()
    );
    assert!(!String::from_utf8_lossy(&bytes(&w, &copy)).contains("Your name"));
    let mut first = source(&w, &id);
    first["pages"] = json!([1]);
    w.ok(
        "document.edit_pdf",
        edit(&w, &copy, json!([{"op":"insert","at":2,"source":first}])),
    );
    assert_eq!(
        w.vault().pdf_form(&copy, rev(&w, &copy)).unwrap().fields[0].widgets[0].page,
        2
    );
    let combine = json!({"id":w.vault().ids().next(),"title":"Aliased fields","sources":[source(&w,&id),source(&w,&copy)]});
    assert!(refuse(&w, "document.create_pdf", combine).contains("conflicting"));
}

#[test]
fn a_failed_change_or_stale_source_leaves_the_file_and_its_history_alone() {
    let w = world("pdf-refused");
    let mut doc = form();
    let name = annotations(&doc, 1)[4].clone();
    let page = doc.get_pages()[&1];
    let mut locked = name;
    locked.set("Ff", 1);
    let name = doc
        .get_dictionary(page)
        .unwrap()
        .get(b"Annots")
        .unwrap()
        .as_array()
        .unwrap()[4]
        .as_reference()
        .unwrap();
    doc.set_object(name, locked);
    let original = serialize(doc);
    let id = add(&w, &original, "application/pdf");
    let before = rev(&w, &id);
    let mut stale = source(&w, &id);
    stale["expected_rev"] = json!(before + 1);
    let blobs = || w.one::<i64>("SELECT count(*) FROM blob", &[]);
    let count = blobs();
    let invalid = [
        (
            json!({"op":"fill","field":"name","value":"Jane"}),
            "read-only",
        ),
        (
            json!({"op":"fill","field":"role","value":"Invented"}),
            "field",
        ),
        (json!({"op":"fill","field":"group","value":"C"}), "field"),
        (json!({"op":"fill","field":"terms","value":"Yes"}), "field"),
        (json!({"op":"turn","page":1,"degrees":45}), "changes"),
        (json!({"op":"move","page":1,"to":0}), "page"),
        (json!({"op":"remove","page":1}), "one page"),
        (json!({"op":"insert","at":1,"source":stale}), "changed"),
        (
            json!({"op":"highlight","page":1,"rect":[10,10,202,40],"colour":"pink"}),
            "inside",
        ),
        (
            json!({"op":"signature","page":1,"rect":[10,10,20,40],"drawing":{"strokes":[[[1,1],[2,2]]]}}),
            "signature",
        ),
    ];
    for (change, reason) in invalid {
        let input = edit(&w, &id, json!([{"op":"remove","page":2},change]));
        let sentence = refuse(&w, "document.edit_pdf", input);
        assert!(sentence.contains(reason), "{sentence}");
        assert_eq!(rev(&w, &id), before);
        assert_eq!(bytes(&w, &id), original);
    }
    let count_docs = || w.one::<i64>("SELECT count(*) FROM document", &[]);
    let combine =
        json!({"id":w.vault().ids().next(),"title":"Stale","sources":[source(&w,&id),stale]});
    assert!(refuse(&w, "document.create_pdf", combine).contains("changed"));
    assert_eq!(count_docs(), 1);
    assert_eq!(blobs(), count);
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM revision WHERE entity_id=?1", &[&id]),
        0
    );
}

fn protected() -> Vec<u8> {
    let mut doc = fixture(&[0]);
    doc.trailer.set(
        "ID",
        vec![
            Object::string_literal("0123456789abcdef"),
            Object::string_literal("0123456789abcdef"),
        ],
    );
    let version = lopdf::EncryptionVersion::V2 {
        document: &doc,
        owner_password: "owner",
        user_password: "reader",
        key_length: 128,
        permissions: lopdf::Permissions::PRINTABLE,
    };
    doc.encrypt(&lopdf::EncryptionState::try_from(version).unwrap())
        .unwrap();
    serialize(doc)
}

#[test]
fn locked_signed_damaged_cyclic_and_oversized_files_are_refused_without_rewriting_them() {
    let w = world("pdf-hostile");
    let mut signed = fixture(&[0]);
    signed.catalog_mut().unwrap().set(
        "Perms",
        dictionary! {"DocMDP"=>dictionary!{"Type"=>"Sig","ByteRange"=>numbers([0,10,20,100])}},
    );
    let mut flags = form();
    flags
        .catalog_mut()
        .unwrap()
        .get_mut(b"AcroForm")
        .unwrap()
        .as_dict_mut()
        .unwrap()
        .set("SigFlags", 3);
    let mut xfa = fixture(&[0]);
    xfa.catalog_mut()
        .unwrap()
        .set("AcroForm", dictionary! {"XFA"=>text_string("unsupported")});
    let mut cycle = fixture(&[0]);
    let root = cycle
        .catalog()
        .unwrap()
        .get(b"Pages")
        .unwrap()
        .as_reference()
        .unwrap();
    cycle
        .get_dictionary_mut(root)
        .unwrap()
        .set("Kids", vec![Object::Reference(root)]);
    let mut self_parent = fixture(&[0]);
    let root = self_parent
        .trailer
        .get(b"Root")
        .unwrap()
        .as_reference()
        .unwrap();
    self_parent.catalog_mut().unwrap().set("Parent", root);
    let mut missing = fixture(&[0]);
    missing
        .catalog_mut()
        .unwrap()
        .set("Metadata", Object::Reference((700, 0)));
    let mut deep = fixture(&[0]);
    let mut nested = Object::Null;
    for _ in 0..40 {
        nested = Object::Array(vec![nested]);
    }
    deep.catalog_mut().unwrap().set("Test", nested);
    let mut too_many = fixture(&[0]);
    for _ in 0..8200 {
        too_many.add_object(Object::Integer(1));
    }
    let mut large = fixture(&[0]);
    let mut compressor = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    for _ in 0..1025 {
        compressor.write_all(&[0_u8; 4096]).unwrap();
    }
    let stream = large.add_object(Stream::new(
        dictionary! {"Filter"=>"FlateDecode"},
        compressor.finish().unwrap(),
    ));
    let page = large.get_pages()[&1];
    large
        .get_dictionary_mut(page)
        .unwrap()
        .set("Contents", stream);
    let mut truncated = serialize(fixture(&[0]));
    truncated.truncate(truncated.len() - 8);
    let samples = [
        (protected(), "locked"),
        (serialize(signed), "digital signature"),
        (serialize(flags), "digital signature"),
        (serialize(xfa), "feature"),
        (serialize(cycle), "damaged"),
        (serialize(self_parent), "damaged"),
        (serialize(missing), "damaged"),
        (truncated, "damaged"),
        (serialize(deep), "large"),
        (serialize(too_many), "large"),
        (serialize(large), "large"),
    ];
    for (original, reason) in samples {
        let id = add(&w, &original, "application/pdf");
        let before = rev(&w, &id);
        let count = w.one::<i64>("SELECT count(*) FROM blob", &[]);
        let input = edit(&w, &id, json!([{"op":"turn","page":1,"degrees":90}]));
        let sentence = refuse(&w, "document.edit_pdf", input);
        assert!(sentence.contains(reason), "{reason} yielded {sentence}");
        assert_eq!(sentence.matches('.').count(), 1);
        assert_eq!(bytes(&w, &id), original);
        assert_eq!(rev(&w, &id), before);
        assert_eq!(w.one::<i64>("SELECT count(*) FROM blob", &[]), count);
        assert!(w.vault().pdf_form(&id, before).is_err());
    }
}

#[test]
fn saved_signature_is_owner_only_sealed_reopenable_and_clearable_with_a_guarded_inverse() {
    let w = world("docs-signature");
    let key = SignatureKey::derive(&[23; 32]);
    let owner = Principal::owner("phone").with_signature_key(key.clone());
    let other = SignatureKey::derive(&[24; 32]);
    let drawing = Drawing {
        strokes: vec![vec![[0., 0.5], [0.345678, 1.], [1., 0.2]]],
    };
    let sealed = key.seal(&drawing).unwrap();
    let set = |body| Command::new("document.set_signature", body);
    let run = |body| w.vault().execute(&w.registry, &owner, &set(body));
    let read = || w.vault().pdf_signature(&key).unwrap();
    assert!(read().drawing.is_none());
    let input = json!({"expected_rev":0,"sealed":sealed});
    let denied = set(input.clone()).by("assist");
    let denied = w.vault().execute(&w.registry, &owner, &denied).unwrap();
    assert_eq!(denied.status, CommandStatus::Failed);
    assert!(run(json!({"expected_rev":0,"sealed":"unsealed value"})).is_err());
    assert!(run(json!({"expected_rev":0,"sealed":other.seal(&drawing).unwrap()})).is_err());
    let count = |table: &str| w.one::<i64>(&format!("SELECT count(*) FROM {table}"), &[]);
    let tables = [
        "entity",
        "photo",
        "document",
        "revision",
        "search_entry",
        "blob",
    ];
    let before = tables.map(count);
    let saved = run(input.clone()).unwrap();
    assert_eq!(saved.status, CommandStatus::Executed, "{:?}", saved.detail);
    assert_eq!(
        saved.output["replaced"],
        json!({"expected_rev":1,"sealed":null})
    );
    assert!(run(input).is_err());
    assert_eq!(read().drawing.unwrap().strokes, drawing.strokes);
    assert!(w.vault().pdf_signature(&other).is_err());
    let stored: String = w.one("SELECT sealed FROM pdf_signature", &[]);
    assert_eq!(stored, sealed);
    assert!(!stored.contains("0.345678"));
    assert!(!format!("{owner:?}").contains(&hex::encode([23; 32])));
    assert_eq!(tables.map(count), before);
    let reopened = centraid_vault::Vault::open(w.vault().path()).unwrap();
    let restored = reopened.pdf_signature(&key).unwrap();
    assert_eq!(restored.rev, 1);
    assert_eq!(restored.drawing.unwrap().strokes, drawing.strokes);
    reopened.close().unwrap();
    let removed = run(saved.output["replaced"].clone()).unwrap();
    assert_eq!(removed.output["rev"], 2);
    assert!(read().drawing.is_none());
    run(removed.output["replaced"].clone()).unwrap();
    assert_eq!(read().rev, 3);
    assert_eq!(read().drawing.unwrap().strokes, drawing.strokes);
    assert_eq!(tables.map(count), before);
}

#[test]
fn clear_form_answers_updates_values_and_button_appearances() {
    let w = world("clear-pdf");
    let id = add(&w, &serialize(form()), "application/pdf");
    for choice in [json!("A"), Value::Null] {
        let checked = !choice.is_null();
        w.ok(
            "document.edit_pdf",
            edit(
                &w,
                &id,
                json!([
                    {"op":"fill","field":"group","value":choice},
                    {"op":"fill","field":"terms","value":checked}
                ]),
            ),
        );
    }
    let read = w.vault().pdf_form(&id, rev(&w, &id)).unwrap();
    assert_eq!(read.filled, 0);
    assert!(matches!(read.fields[2].value, FieldValue::Tick(false)));
    assert!(matches!(read.fields[3].value, FieldValue::Empty));
    let doc = Document::load_mem(&bytes(&w, &id)).unwrap();
    for field in &annotations(&doc, 1)[..3] {
        assert_eq!(field.get(b"AS").unwrap().as_name().unwrap(), b"Off");
    }
}

#[test]
fn a_locker_file_is_unavailable_as_an_edit_or_copy_source_even_when_only_a_version_holds_it() {
    use common::locker;
    let w = world("pdf-locker");
    let item = locker::item_id(&w);
    locker::add(
        &w,
        &item,
        "passport",
        "Passport",
        vec![locker::plain("full_name", "A Holder")],
    );
    let field = common::id_text("file-field");
    let key = locker::key_id(&w);
    let sealed = centraid_vault::custody::sealed_file::seal_bytes(
        &serialize(fixture(&[0])),
        &locker::K,
        &key,
        &field,
    )
    .unwrap();
    let hash = w.vault().blobs().unwrap().put(&sealed).unwrap();
    let cell = locker::seal(
        &w,
        &field,
        &json!({"name":"scan.pdf","media_type":"application/pdf"}).to_string(),
    );
    w.ok("locker.set_field",json!({"item_id":item,"field_id":field,"label":"Scan","kind":"file","value":cell,"blob":hash,"key_id":key}));
    let doc = w.ok(
        "document.add",
        json!({"blob":hash,"media_type":"application/pdf","title":"Test"}),
    );
    let id = doc["id"].as_str().unwrap();
    let blocked = || {
        assert!(w.vault().pdf_form(id, rev(&w, id)).is_err());
        let input = edit(&w, id, json!([{"op":"turn","page":1,"degrees":90}]));
        assert!(refuse(&w, "document.edit_pdf", input).contains("live PDF"));
        let copy = json!({"id":w.mint(),"title":"Copy","sources":[source(&w,id)]});
        assert!(refuse(&w, "document.create_pdf", copy).contains("live PDF"));
    };
    blocked();
    w.ok(
        "locker.remove_field",
        json!({"item_id":item,"field_id":field}),
    );
    blocked();
}

#[test]
fn a_valid_compressed_structure_survives_an_edit_and_a_broken_content_stream_does_not() {
    let w = world("pdf-content-streams");
    let mut modern = Vec::new();
    fixture(&[0]).save_modern(&mut modern).unwrap();
    let id = add(&w, &modern, "application/pdf");
    w.ok(
        "document.edit_pdf",
        edit(&w, &id, json!([{"op":"turn","page":1,"degrees":90}])),
    );
    assert_eq!(page_sizes(&w, &id), [(300, 200, 90)]);
    let mut damaged = fixture(&[0]);
    let page = damaged.get_pages()[&1];
    let stream = damaged.add_object(Stream::new(
        dictionary! {"Filter"=>"FlateDecode"},
        vec![0x78, 0x9c, 0, 1],
    ));
    damaged
        .get_dictionary_mut(page)
        .unwrap()
        .set("Contents", stream);
    let original = serialize(damaged);
    let id = add(&w, &original, "application/pdf");
    let input = edit(&w, &id, json!([{"op":"turn","page":1,"degrees":90}]));
    assert!(refuse(&w, "document.edit_pdf", input).contains("damaged"));
    assert_eq!(bytes(&w, &id), original);
    assert_eq!(
        w.one::<i64>("SELECT count(*) FROM revision WHERE entity_id=?1", &[&id]),
        0
    );
}

#[test]
fn the_saved_signature_survives_a_vault_restore_but_only_sealed() {
    use crate::backup_support::{Rig, T0};
    use centraid_vault::backup::{restore::Restore, store::MemoryStore};
    let rig = Rig::new("pdf-signature-backup");
    let store = MemoryStore::new("desk");
    rig.pair(&store);
    let key = SignatureKey::derive(&[0x42; 32]);
    let drawing = Drawing {
        strokes: vec![vec![[0., 0.], [0.125, 0.952], [0.995, 0.2378]]],
    };
    let token = key.seal(&drawing).unwrap();
    let registry = Registry::with_system_commands().unwrap();
    let owner = Principal::owner("phone").with_signature_key(key.clone());
    let cmd = Command::new(
        "document.set_signature",
        json!({"expected_rev":0,"sealed":token}),
    );
    let outcome = rig.vault().execute(&registry, &owner, &cmd).unwrap();
    assert_eq!(outcome.status, CommandStatus::Executed);
    let taken = rig.snapshot(T0);
    let output = tempfile::tempdir().unwrap();
    let path = output.path().join("restored.db");
    Restore::open(&rig.keys, &[&store], &taken.root.name)
        .unwrap()
        .records(&path)
        .unwrap();
    let restored = centraid_vault::Vault::open(path).unwrap();
    assert!(
        restored
            .pdf_signature(&SignatureKey::derive(&[1; 32]))
            .is_err()
    );
    let reopened = restored.pdf_signature(&key).unwrap();
    assert_eq!(reopened.rev, 1);
    assert_eq!(reopened.drawing.unwrap().strokes, drawing.strokes);
}

#[test]
fn docs_archive_and_import_preserve_a_new_pdf_and_skip_the_saved_signature() {
    let w = world("pdf-archive");
    let id = add(&w, &serialize(form()), "application/pdf");
    let copy = w.mint();
    let mut subset = source(&w, &id);
    subset["pages"] = json!([1]);
    w.ok(
        "document.create_pdf",
        json!({"id":copy,"title":"Application","sources":[subset]}),
    );
    w.ok(
        "document.edit_pdf",
        edit(
            &w,
            &copy,
            json!([{"op":"fill","field":"name","value":"Jane"}]),
        ),
    );
    let key = SignatureKey::derive(&[0x20; 32]);
    let drawing = Drawing {
        strokes: vec![vec![[0., 0.5], [1., 0.25]]],
    };
    let token = key.seal(&drawing).unwrap();
    let owner = Principal::owner("phone").with_signature_key(key);
    let cmd = Command::new(
        "document.set_signature",
        json!({"expected_rev":0,"sealed":token}),
    );
    let saved = w.vault().execute(&w.registry, &owner, &cmd).unwrap();
    assert_eq!(saved.status, CommandStatus::Executed);
    assert_eq!(
        w.one::<String>(
            "SELECT display_title FROM search_entry WHERE id=?1",
            &[&copy]
        ),
        "Application"
    );
    w.ok("entity.trash", json!({"id":id}));
    let archive = w.ok("document.export_zip", json!({}));
    let archive = std::fs::read(archive["path"].as_str().unwrap()).unwrap();
    let files = centraid_vault::portable::zip::stored_entries(&archive).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].0, "Application.pdf");
    assert_eq!(files[0].1, bytes(&w, &copy));
    assert!(!String::from_utf8_lossy(&archive).contains(&token));
    let other = world("pdf-reimport");
    let id = add(&other, &files[0].1, "application/pdf");
    let imported = other.vault().pdf_form(&id, rev(&other, &id)).unwrap();
    assert_eq!(imported.pages.len(), 1);
    assert_eq!(imported.filled, 1);
    assert!(matches!(&imported.fields[0].value, FieldValue::Text(s) if s=="Jane"));
    assert_eq!(
        other.one::<i64>("SELECT count(*) FROM pdf_signature", &[]),
        0
    );
}
