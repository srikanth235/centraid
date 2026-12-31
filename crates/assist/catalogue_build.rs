use crate::manifest::{ActionCard, CatalogManifest, FieldCard, FieldType, GuideCard, ReadCard};
use centraid_domain::action::{ActionDecl, Chat, Confirm, Handoff, Inverse};
use centraid_domain::chat::{ChatKind, KINDS as CHAT_KINDS, enum_cues_for};
use std::collections::BTreeSet;

pub(super) fn from_domain() -> CatalogManifest {
    let mut actions = Vec::new();
    let mut seen_ops = BTreeSet::new();
    for decl in centraid_domain::ACTIONS {
        let raw_op = decl.name();
        let op = if raw_op.starts_with("txn.") {
            raw_op.replacen("txn.", "transaction.", 1)
        } else {
            raw_op
        };
        if !is_chat_reachable_action(decl, &op) {
            continue;
        }
        if !seen_ops.insert(op.clone()) {
            continue;
        }
        actions.push(action_card_from_decl(decl, op));
    }

    let mut reads = Vec::new();
    for kind in CHAT_KINDS {
        // Locker items never enter query reads or prompts.
        if kind.id == "locker_item" {
            continue;
        }
        reads.push(read_card_from_kind(kind));
    }

    let guides = default_guides();
    CatalogManifest {
        protocol_hash: String::new(),
        catalog_hash: String::new(),
        actions,
        reads,
        guides,
    }
}

fn is_chat_reachable_action(decl: &ActionDecl, op: &str) -> bool {
    const ACTIVE_IN_CHAT_OPEN_EXCEPTIONS: &[&str] = &[
        "transaction.link_transfer",
        "place.add",
        "place.edit",
        "person.add_date",
        "person.add_relationship",
        "person.save_contact_point",
        "touch.edit",
    ];
    match decl.chat {
        Chat::Handoff(Handoff::PickFile | Handoff::OwnerCheck | Handoff::Reveal) => return false,
        Chat::Handoff(Handoff::Open) if !ACTIVE_IN_CHAT_OPEN_EXCEPTIONS.contains(&op) => {
            return false;
        }
        _ => {}
    }
    // Locker secrets stay confined behind guide routes; internal graph/import/export ops stay out of chat tools.
    if matches!(
        decl.kind,
        "locker" | "locker_item" | "edge" | "link" | "follow" | "history" | "concept"
    ) {
        return false;
    }
    if decl.verb.starts_with("import")
        || decl.verb.starts_with("export")
        || decl.verb.starts_with("asset_")
        || decl.verb.starts_with("reorder_")
        || matches!(
            decl.verb,
            "restore_version"
                | "confirm_match"
                | "dismiss_match"
                | "reconsider_match"
                | "mark_gone"
                | "keep_here"
                | "set_avatar"
                | "organize"
                | "edit_occurrence"
        )
    {
        return false;
    }
    !matches!(
        op,
        "photo.add"
            | "document.add"
            | "document.replace"
            | "person.save"
            | "event.propose/ics"
            | "event.split"
            | "account.edit/currency"
            | "task.edit/reschedule"
            | "person.edit/cadence"
    )
}

fn is_chat_hidden_field(name: &str, has_id_slot: bool) -> bool {
    if name == "ids" && has_id_slot {
        return true;
    }
    matches!(
        name,
        "expected_rev"
            | "expected_current"
            | "arrived_label"
            | "arrived_via"
            | "lat"
            | "lon"
            | "location_lat"
            | "location_lon"
            | "location_proximity"
            | "location_radius_m"
            | "preserve_exact"
            | "original_amount_minor"
            | "original_currency"
            | "value_date"
            | "phonetic"
            | "sort_name"
            | "external_ref"
            | "check_number"
            | "attachments"
            | "availability"
            | "busy"
            | "timing"
            | "zone"
            | "offset_min"
            | "recorded_by"
            | "edit_params"
            | "edited_from"
            | "anchor"
            | "position"
            | "reminders"
            | "defer_collect"
            | "limit"
    )
}

fn app_for_kind(kind: &str) -> String {
    if let Some(chat_kind) = CHAT_KINDS.iter().find(|k| k.id == kind || k.entity == kind) {
        return chat_kind.app.to_owned();
    }
    match kind {
        "touch" | "person" | "contact_point" => "people",
        "event" | "reminder" | "calendar" => "calendar",
        "task" | "list" => "reminders",
        "note" | "notebook" => "notes",
        "document" | "folder" => "docs",
        "photo" | "album" => "photos",
        "account" | "budget" | "category" | "checkpoint" | "rule" | "transaction" | "txn" => {
            "money"
        }
        "workout" | "daily_figure" | "measurement" => "health",
        _ => "vault",
    }
    .to_owned()
}

fn format_enum_with_cues(kind: &str, field_name: &str, values: &[String]) -> Option<String> {
    let cues = enum_cues_for(kind, field_name);
    if cues.is_empty() {
        return None;
    }
    let parts: Vec<String> = values
        .iter()
        .map(|val| {
            if let Some(found) = cues.iter().find(|c| c.value == val) {
                format!("{}({})", val, found.cues.join(","))
            } else {
                val.clone()
            }
        })
        .collect();
    Some(parts.join("|"))
}

fn infer_action_field(
    op: &str,
    decl: &ActionDecl,
    field: &centraid_domain::action::Field,
) -> FieldCard {
    let name = crate::manifest::v35_fields(op)
        .iter()
        .find_map(|&(spoken, input)| (input == field.name).then_some(spoken))
        .unwrap_or(field.name);
    if decl.kind == "account" && name == "type" {
        let values = CHAT_KINDS
            .iter()
            .find(|k| k.id == "account")
            .and_then(|k| k.fields.iter().find(|f| f.name == "type"))
            .map(|f| {
                f.values
                    .iter()
                    .map(|(val, _)| (*val).to_owned())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let rendered_cue = format_enum_with_cues(decl.kind, name, &values);
        return FieldCard {
            name: name.to_owned(),
            field_type: FieldType::Enum(values),
            required: field.required,
            cue: rendered_cue,
        };
    }
    if decl.kind == "task" && name == "priority" {
        return FieldCard {
            name: name.to_owned(),
            field_type: FieldType::Enum(vec![
                "high".to_owned(),
                "medium".to_owned(),
                "low".to_owned(),
                "none".to_owned(),
            ]),
            required: field.required,
            cue: Some("high(urgent,important)|medium(normal)|low|none".to_owned()),
        };
    }
    if decl.kind == "workout" && name == "with" {
        return FieldCard {
            name: name.to_owned(),
            field_type: FieldType::EntityRef,
            required: field.required,
            cue: None,
        };
    }
    if matches!(decl.kind, "container" | "entity") && name == "parent" {
        return FieldCard {
            name: name.to_owned(),
            field_type: FieldType::EntityRef,
            required: field.required,
            cue: None,
        };
    }
    if matches!(decl.kind, "person" | "place") && name == "into" {
        return FieldCard {
            name: name.to_owned(),
            field_type: FieldType::EntityRef,
            required: field.required,
            cue: None,
        };
    }
    if decl.kind == "event" && name == "address" {
        return FieldCard {
            name: name.to_owned(),
            field_type: FieldType::Email,
            required: field.required,
            cue: None,
        };
    }
    if decl.kind == "workout" && name == "moving_s" {
        return FieldCard {
            name: name.to_owned(),
            field_type: FieldType::Number,
            required: field.required,
            cue: Some("duration,minutes".to_owned()),
        };
    }
    if decl.kind == "workout" && name == "distance_m" {
        return FieldCard {
            name: name.to_owned(),
            field_type: FieldType::Number,
            required: field.required,
            cue: Some("distance,km,miles".to_owned()),
        };
    }
    let cues = enum_cues_for(decl.kind, name);
    let (field_type, cue) = match centraid_domain::action::semantic_type(decl, field) {
        centraid_domain::action::SemanticType::Enum(vals) => {
            let list: Vec<String> = vals.iter().map(|v| (*v).to_owned()).collect();
            let rendered_cue = format_enum_with_cues(decl.kind, name, &list);
            (FieldType::Enum(list), rendered_cue)
        }
        centraid_domain::action::SemanticType::Bool => (FieldType::Bool, None),
        centraid_domain::action::SemanticType::MoneyMinor => (FieldType::Money, None),
        centraid_domain::action::SemanticType::Number => (FieldType::Number, None),
        centraid_domain::action::SemanticType::Date
        | centraid_domain::action::SemanticType::DateTime => (FieldType::Date, None),
        centraid_domain::action::SemanticType::Phone => (FieldType::Phone, None),
        centraid_domain::action::SemanticType::Email => (FieldType::Email, None),
        centraid_domain::action::SemanticType::ContactValue => (FieldType::ContactValue, None),
        centraid_domain::action::SemanticType::EntityRef => (FieldType::EntityRef, None),
        centraid_domain::action::SemanticType::SetRef => (FieldType::Set, None),
        centraid_domain::action::SemanticType::Text => {
            if !cues.is_empty() {
                let list: Vec<String> = cues.iter().map(|c| c.value.to_owned()).collect();
                let rendered_cue = format_enum_with_cues(decl.kind, name, &list);
                (FieldType::Enum(list), rendered_cue)
            } else {
                (FieldType::Text, None)
            }
        }
    };

    FieldCard {
        name: name.to_owned(),
        field_type,
        required: field.required,
        cue,
    }
}

fn action_gloss(decl: &ActionDecl, op: &str) -> String {
    match op {
        "task.add" => "create task or reminder to-do".to_owned(),
        "task.reopen" => "uncheck or reopen completed task".to_owned(),
        "reminder.add" => "add alarm offset before an existing event or task".to_owned(),
        "event.propose" => "schedule calendar event or meeting".to_owned(),
        "touch.log" => "log past interaction with a person".to_owned(),
        "person.add_note" => "attach a note about a person".to_owned(),
        "container.create" => "create album, notebook, folder, list, or calendar".to_owned(),
        "entity.move" => "move item into another folder or parent".to_owned(),
        "transaction.add" => "log money expense, purchase, or income".to_owned(),
        "workout.log" => "log physical exercise or workout session".to_owned(),
        "reading.add" => "log health vital or body metric reading".to_owned(),
        "measurement.log" => "log body weight or measurement".to_owned(),
        "category.delete" | "workout_kind.add" => String::new(),
        _ => match decl.qualifier {
            Some(q) => format!("{} {} ({})", decl.verb.replace('_', " "), decl.kind, q),
            None => format!("{} {}", decl.verb.replace('_', " "), decl.kind),
        },
    }
}

fn action_card_from_decl(decl: &ActionDecl, op: String) -> ActionCard {
    let has_id_slot = decl.input.iter().any(|f| !f.minted && f.name == "id");
    let has_ids_slot = decl.input.iter().any(|f| !f.minted && f.name == "ids");
    let mut fields: Vec<FieldCard> = decl
        .input
        .iter()
        .filter(|f| {
            !f.minted
                && !decl.chat_fixed.iter().any(|(k, _)| *k == f.name)
                && !f.screen
                && !matches!(f.name, "expected_rev" | "expected_owed_minor" | "sealed")
                && (f.required || !is_chat_hidden_field(f.name, has_id_slot))
        })
        .map(|f| {
            let mut card = infer_action_field(&op, decl, f);
            if has_id_slot && has_ids_slot && card.name == "id" {
                card.required = true;
            }
            card
        })
        .collect();
    if matches!(op.as_str(), "event.propose" | "event.edit")
        && !fields.iter().any(|f| f.name == "duration_min")
    {
        fields.push(FieldCard {
            name: "duration_min".to_owned(),
            field_type: FieldType::Number,
            required: false,
            cue: Some("minutes,duration".to_owned()),
        });
    }
    if op == "note.edit" {
        fields.retain(|f| f.name != "body");
        for (name, cue) in [
            ("append", "add item,put on list,append"),
            ("remove_item", "remove item,drop from list,cross off"),
            ("toggle_item", "check off,tick,mark done on list"),
        ] {
            if !fields.iter().any(|f| f.name == name) {
                fields.push(FieldCard {
                    name: name.to_owned(),
                    field_type: FieldType::Text,
                    required: false,
                    cue: Some(cue.to_owned()),
                });
            }
        }
    }

    let destructive = matches!(decl.confirm, Confirm::Outlined | Confirm::Owner)
        || matches!(decl.inverse, Inverse::None)
        || matches!(decl.verb, "delete" | "purge" | "empty_trash" | "remove");

    let gloss = action_gloss(decl, &op);

    ActionCard {
        op,
        app: app_for_kind(decl.kind),
        command: decl.command.to_owned(),
        gloss,
        destructive,
        fields,
    }
}

fn read_card_from_kind(kind: &ChatKind) -> ReadCard {
    let mut fields = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push_field = |card: FieldCard| {
        if seen.insert(card.name.clone()) {
            fields.push(card);
        }
    };

    if kind.name_source.0 == "entity" {
        push_field(FieldCard {
            name: "id".to_owned(),
            field_type: FieldType::EntityRef,
            required: false,
            cue: None,
        });
    }
    push_field(FieldCard {
        name: "query".to_owned(),
        field_type: FieldType::Text,
        required: false,
        cue: None,
    });

    if let Some((date_name, _)) = kind.date {
        let base = date_name.replace(' ', "_");
        push_field(FieldCard {
            name: base.clone(),
            field_type: FieldType::Date,
            required: false,
            cue: None,
        });
        let before_cue = if base == "due" {
            Some("overdue,before".to_owned())
        } else {
            Some("before".to_owned())
        };
        push_field(FieldCard {
            name: format!("{base}_before"),
            field_type: FieldType::Date,
            required: false,
            cue: before_cue,
        });
        if base == "due" {
            push_field(FieldCard {
                name: "due_through".to_owned(),
                field_type: FieldType::Date,
                required: false,
                cue: Some("on or before,through,by".to_owned()),
            });
        }
        push_field(FieldCard {
            name: format!("{base}_after"),
            field_type: FieldType::Date,
            required: false,
            cue: Some("after".to_owned()),
        });
    }
    if kind.id == "transaction" {
        push_field(FieldCard {
            name: "flow".to_owned(),
            field_type: FieldType::Enum(vec!["outflow".to_owned(), "inflow".to_owned()]),
            required: false,
            cue: Some("outflow(spent,expense)|inflow(income,salary)".to_owned()),
        });
        push_field(FieldCard {
            name: "sort".to_owned(),
            field_type: FieldType::Enum(vec![
                "newest".to_owned(),
                "oldest".to_owned(),
                "amount_desc".to_owned(),
                "amount_asc".to_owned(),
            ]),
            required: false,
            cue: Some(
                "amount_desc(largest,biggest,top,highest)|amount_asc(smallest,lowest)".to_owned(),
            ),
        });
        push_field(FieldCard {
            name: "limit".to_owned(),
            field_type: FieldType::Number,
            required: false,
            cue: Some("top N,first N".to_owned()),
        });
    }
    if kind.id == "person" {
        push_field(FieldCard {
            name: "due_reconnect".to_owned(),
            field_type: FieldType::Bool,
            required: false,
            cue: Some("reconnect,catch up,overdue touch".to_owned()),
        });
        push_field(FieldCard {
            name: "birthday".to_owned(),
            field_type: FieldType::Date,
            required: false,
            cue: None,
        });
        push_field(FieldCard {
            name: "phone".to_owned(),
            field_type: FieldType::Text,
            required: false,
            cue: None,
        });
        push_field(FieldCard {
            name: "email".to_owned(),
            field_type: FieldType::Text,
            required: false,
            cue: None,
        });
    }
    if matches!(kind.id, "event" | "task") {
        push_field(FieldCard {
            name: "repeating".to_owned(),
            field_type: FieldType::Bool,
            required: false,
            cue: None,
        });
    }
    if kind.id == "budget" {
        push_field(FieldCard {
            name: "spent".to_owned(),
            field_type: FieldType::Money,
            required: false,
            cue: None,
        });
        push_field(FieldCard {
            name: "remaining".to_owned(),
            field_type: FieldType::Money,
            required: false,
            cue: None,
        });
    }
    if kind.id == "account" {
        push_field(FieldCard {
            name: "balance".to_owned(),
            field_type: FieldType::Money,
            required: false,
            cue: None,
        });
    }
    if kind.name_source.0 == "entity" {
        push_field(FieldCard {
            name: "updated".to_owned(),
            field_type: FieldType::Date,
            required: false,
            cue: Some("edited,modified".to_owned()),
        });
    }
    for f in kind.fields {
        if matches!(f.name, "body" | "description") {
            continue;
        }
        let (field_type, cue) = match f.kind {
            "date" => {
                let cue = if kind.id == "task" && f.name == "completed" {
                    Some("finished,done on".to_owned())
                } else {
                    None
                };
                (FieldType::Date, cue)
            }
            "money" => (FieldType::Money, None),
            "number" => (FieldType::Number, f.unit.map(str::to_owned)),
            "bool" => (FieldType::Bool, None),
            "enum" => {
                let vals: Vec<String> = f.values.iter().map(|(m, _)| (*m).to_owned()).collect();
                let cue = format_enum_with_cues(kind.id, f.name, &vals);
                (FieldType::Enum(vals), cue)
            }
            _ => (FieldType::Text, None),
        };
        push_field(FieldCard {
            name: f.name.to_owned(),
            field_type,
            required: false,
            cue,
        });
    }
    if kind.name_source.0 == "entity" {
        push_field(FieldCard {
            name: "tag".to_owned(),
            field_type: FieldType::Text,
            required: false,
            cue: (kind.id == "task").then(|| "work,personal,errands".to_owned()),
        });
    }
    push_field(FieldCard {
        name: "within".to_owned(),
        field_type: FieldType::Set,
        required: false,
        cue: None,
    });
    push_field(FieldCard {
        name: "exclude".to_owned(),
        field_type: FieldType::EntityRef,
        required: false,
        cue: None,
    });

    ReadCard {
        kind: kind.id.to_owned(),
        app: kind.app.to_owned(),
        gloss: format!("find or filter {}", kind.plural),
        fields,
    }
}

fn default_guides() -> Vec<GuideCard> {
    vec![
        GuideCard {
            id: "locker.wall".to_owned(),
            app: "locker".to_owned(),
            title: "Open Locker".to_owned(),
            route: "@screen.locker".to_owned(),
            gloss: "open Locker for secrets, passwords, 2FA/TOTP codes, passkeys".to_owned(),
        },
        GuideCard {
            id: "locker.create".to_owned(),
            app: "locker".to_owned(),
            title: "Add to Locker".to_owned(),
            route: "@screen.locker.create".to_owned(),
            gloss: "create password secret or totp in Locker".to_owned(),
        },
        GuideCard {
            id: "locker.export".to_owned(),
            app: "locker".to_owned(),
            title: "Export Locker".to_owned(),
            route: "@screen.locker.export".to_owned(),
            gloss: "export sealed Locker items after owner check".to_owned(),
        },
        GuideCard {
            id: "backup.troubleshoot".to_owned(),
            app: "settings".to_owned(),
            title: "Backup Troubleshooting".to_owned(),
            route: "@screen.backup".to_owned(),
            gloss: "check sealed backup status and troubleshoot sync".to_owned(),
        },
        GuideCard {
            id: "gateway.setup".to_owned(),
            app: "settings".to_owned(),
            title: "Gateway Setup".to_owned(),
            route: "@screen.gateway".to_owned(),
            gloss: "pair or configure a centraid-gateway blind store".to_owned(),
        },
        GuideCard {
            id: "vault.restore".to_owned(),
            app: "settings".to_owned(),
            title: "Restore Vault".to_owned(),
            route: "@screen.restore".to_owned(),
            gloss: "restore vault from sealed backup recovery key".to_owned(),
        },
        GuideCard {
            id: "privacy.local_first".to_owned(),
            app: "settings".to_owned(),
            title: "Local-First Privacy".to_owned(),
            route: "@screen.privacy".to_owned(),
            gloss: "how on-device sovereign vault and privacy work".to_owned(),
        },
        GuideCard {
            id: "health.permissions".to_owned(),
            app: "health".to_owned(),
            title: "Health Permissions".to_owned(),
            route: "@screen.health.permissions".to_owned(),
            gloss: "manage Apple Health or Health Connect permissions".to_owned(),
        },
    ]
}
