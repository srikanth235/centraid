use super::*;

const SEED: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn ok() -> wire::SecretAnswer {
    wire::SecretAnswer {
        ok: true,
        ..Default::default()
    }
}

fn refused() -> wire::SecretAnswer {
    wire::SecretAnswer::default()
}

/// Run `ops` against the cache as a faithful shell would: every op took.
fn apply(secrets: &VaultSecrets, ops: &[wire::SecretOp]) {
    let answers = vec![ok(); ops.len()];
    secrets.absorb(ops, &answers);
}

fn listing(entries: &[(&str, &str)]) -> wire::SecretAnswer {
    wire::SecretAnswer {
        ok: true,
        entries: entries
            .iter()
            .map(|(key, value)| wire::SecretEntry {
                key: (*key).to_owned(),
                value: value.as_bytes().to_vec(),
            })
            .collect(),
        ..Default::default()
    }
}

fn words() -> Vec<String> {
    (0..WORDS).map(|_| "abandon".to_owned()).collect()
}

#[test]
fn nothing_is_known_until_the_shell_has_listed_both_stores() {
    let secrets = VaultSecrets::new();
    assert!(!secrets.loaded());
    assert_eq!(secrets.seed(), None);
    let ops = VaultSecrets::load_ops();
    secrets.absorb(&ops, &[listing(&[(LOCAL_SEED, SEED)]), listing(&[])]);
    assert!(secrets.loaded());
    assert_eq!(secrets.seed().as_deref(), Some(SEED));
}

#[test]
fn a_partial_load_preserves_the_last_known_values_and_needs_a_retry() {
    let secrets = VaultSecrets::new();
    let ops = VaultSecrets::load_ops();
    secrets.absorb(&ops, &[listing(&[]), refused()]);
    assert!(!secrets.loaded());
    secrets.absorb(&ops, &[refused(), listing(&[(SEED_KEY, SEED)])]);
    assert!(!secrets.loaded());
    assert_eq!(secrets.seed().as_deref(), Some(SEED));
    secrets.absorb(&ops, &[listing(&[]), listing(&[(SEED_KEY, SEED)])]);
    assert!(secrets.loaded());
    secrets.absorb(&ops, &[listing(&[]), refused()]);
    assert!(!secrets.loaded());
    assert_eq!(secrets.seed().as_deref(), Some(SEED));
    secrets.absorb(&ops, &[listing(&[]), listing(&[])]);
    assert!(secrets.loaded());
    assert_eq!(secrets.seed(), None);
}

#[test]
fn short_or_damaged_lists_do_not_erase_a_seed_or_authorize_minting() {
    let secrets = VaultSecrets::new();
    let ops = VaultSecrets::load_ops();
    let mut damaged = listing(&[(SEED_KEY, SEED)]);
    damaged.entries[0].value = vec![0xff];
    for answers in [
        vec![listing(&[])],
        vec![listing(&[]), damaged],
        vec![listing(&[]), listing(&[(SEED_KEY, "damaged")])],
    ] {
        secrets.absorb(&ops, &[listing(&[]), listing(&[(SEED_KEY, SEED)])]);
        secrets.absorb(&ops, &answers);
        assert!(!secrets.loaded());
        assert_eq!(secrets.seed().as_deref(), Some(SEED));
    }
}

#[test]
fn a_refused_load_leaves_it_unloaded() {
    let secrets = VaultSecrets::new();
    secrets.absorb(&VaultSecrets::load_ops(), &[refused(), refused()]);
    assert!(!secrets.loaded());
}

#[test]
fn the_synchronised_seed_wins_and_a_malformed_one_is_no_seed() {
    let secrets = VaultSecrets::new();
    secrets.absorb(
        &VaultSecrets::load_ops(),
        &[
            listing(&[(LOCAL_SEED, "short")]),
            listing(&[(SEED_KEY, SEED)]),
        ],
    );
    assert_eq!(secrets.seed().as_deref(), Some(SEED));
    assert!(secrets.seed_synced());
    let bad = VaultSecrets::new();
    bad.absorb(
        &VaultSecrets::load_ops(),
        &[listing(&[(LOCAL_SEED, "short")]), listing(&[])],
    );
    assert_eq!(bad.seed(), None, "present and malformed is no seed");
}

#[test]
fn a_seed_the_platform_synchronises_leaves_no_device_copy() {
    let secrets = VaultSecrets::new();
    let write = VaultSecrets::remember_seed(SEED, true);
    let first = write.first();
    let answers = vec![ok()];
    secrets.absorb(&first, &answers);
    assert!(write.synchronised(&answers));
    let second = write.second(&answers);
    apply(&secrets, &second);
    assert!(secrets.seed_synced());
    assert_eq!(secrets.device_get(LOCAL_SEED), None, "one seed and not two");
}

#[test]
fn a_platform_that_will_not_take_it_still_leaves_it_on_the_phone() {
    let secrets = VaultSecrets::new();
    let write = VaultSecrets::remember_seed(SEED, true);
    let answers = vec![refused()];
    secrets.absorb(&write.first(), &answers);
    assert!(!write.synchronised(&answers));
    apply(&secrets, &write.second(&answers));
    assert_eq!(secrets.seed().as_deref(), Some(SEED));
    assert!(!secrets.seed_synced());
}

#[test]
fn opting_out_keeps_the_seed_here_and_removes_the_synced_copy() {
    let secrets = VaultSecrets::new();
    secrets.absorb(
        &VaultSecrets::load_ops(),
        &[listing(&[]), listing(&[(SEED_KEY, SEED)])],
    );
    let write = VaultSecrets::remember_seed(SEED, false);
    let first = write.first();
    apply(&secrets, &first);
    assert!(write.second(&[ok(), ok()]).is_empty());
    assert!(!secrets.seed_synced());
    assert_eq!(secrets.seed().as_deref(), Some(SEED));
}

#[test]
fn an_empty_value_deletes() {
    let secrets = VaultSecrets::new();
    apply(&secrets, &[VaultSecrets::mark_words_saved()]);
    assert!(secrets.words_saved());
    apply(&secrets, &VaultSecrets::forget_seed());
    assert!(!secrets.words_saved());
    assert_eq!(secrets.seed(), None);
}

#[test]
fn the_words_are_kept_beside_the_seed_and_shown_again() {
    let secrets = VaultSecrets::new();
    apply(&secrets, &[VaultSecrets::remember_words(&words())]);
    assert_eq!(secrets.words(), Some(words()));
}

#[test]
#[should_panic(expected = "24 lowercase list words")]
fn words_that_are_not_24_list_words_are_a_caller_bug() {
    let _ = VaultSecrets::remember_words(&["abandon".to_owned()]);
}

#[test]
fn a_seed_is_settled_by_the_flag_or_by_any_recorded_index() {
    let secrets = VaultSecrets::new();
    assert!(!secrets.seed_settled());
    apply(&secrets, &[VaultSecrets::settle_seed()]);
    assert!(secrets.seed_settled());
    let by_index = VaultSecrets::new();
    apply(&by_index, &by_index.remember_vault_index("v1", 0));
    assert!(by_index.seed_settled());
}

#[test]
fn the_high_water_mark_is_never_lowered_by_forgetting_a_vault() {
    let secrets = VaultSecrets::new();
    assert_eq!(secrets.next_vault_index(), 0);
    apply(&secrets, &secrets.remember_vault_index("a", 0));
    apply(&secrets, &secrets.remember_vault_index("b", 3));
    assert_eq!(secrets.next_vault_index(), 4);
    apply(&secrets, &secrets.remember_vault_index("c", 1));
    assert_eq!(
        secrets.next_vault_index(),
        4,
        "a lower index does not lower the mark"
    );
    apply(&secrets, &[VaultSecrets::forget_vault_index("b")]);
    assert_eq!(secrets.vault_index("b"), None);
    assert_eq!(secrets.next_vault_index(), 4);
}

#[test]
fn a_vault_key_is_the_members_seed_at_its_index_or_its_entrys() {
    let secrets = VaultSecrets::new();
    assert_eq!(secrets.vault_key("a"), None, "no seed, no key");
    apply(&secrets, &VaultSecrets::remember_seed(SEED, false).first());
    assert_eq!(
        secrets.vault_key("a"),
        None,
        "no index, no key: never a guess at 0"
    );
    apply(&secrets, &secrets.remember_vault_index("a", 2));
    let key = secrets.vault_key("a").unwrap();
    assert_eq!(
        key,
        VaultKey {
            index: 2,
            own: None
        }
    );
    assert_eq!(secrets.seed_for(&key).as_deref(), Some(SEED));

    let id = VaultSecrets::fresh_entry_id();
    assert_eq!(id.len(), 16);
    let other = SEED.replace('0', "f");
    let write = secrets.keep_own_seed(&id, &other, "Work", false);
    assert!(write.first().is_empty());
    apply(&secrets, &write.second(&[]));
    apply(&secrets, &VaultSecrets::bind_own_vault("w", &id, 0));
    let own = secrets.vault_key("w").unwrap();
    assert_eq!(
        own,
        VaultKey {
            index: 0,
            own: Some(id.clone())
        }
    );
    assert_eq!(secrets.seed_for(&own).as_deref(), Some(other.as_str()));
    assert!(
        secrets.next_vault_index() == 3,
        "the entry's vault moved no mark"
    );
    assert_eq!(secrets.own_seed_of("w").as_deref(), Some(id.as_str()));
}

#[test]
fn an_entry_synchronised_lists_with_its_label_and_a_refusal_falls_back_to_the_phone() {
    let secrets = VaultSecrets::new();
    let id = VaultSecrets::fresh_entry_id();
    let write = secrets.keep_own_seed(&id, SEED, "Joint\tvault\n", true);
    let first = write.first();
    let both = vec![ok(), ok()];
    secrets.absorb(&first, &both);
    assert!(write.synchronised(&both));
    assert!(write.second(&both).is_empty());
    let listed = secrets.own_seeds();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].label, "Joint vault", "a label is one clean line");
    assert_eq!(
        format!("{:?}", listed[0]),
        format!("OwnSeed({id}, Joint vault, <redacted>)")
    );

    let fallback = VaultSecrets::new();
    let write = fallback.keep_own_seed(&id, SEED, "Joint", true);
    let answers = vec![ok(), refused()];
    fallback.absorb(&write.first(), &answers);
    assert!(!write.synchronised(&answers));
    apply(&fallback, &write.second(&answers));
    assert_eq!(fallback.own_seed(&id).as_deref(), Some(SEED));
    assert_eq!(fallback.own_seeds()[0].label, "Joint");
    assert_eq!(
        fallback.own_seed_matching(SEED).as_deref(),
        Some(id.as_str())
    );
}

#[test]
fn forgetting_an_entry_removes_every_trace() {
    let secrets = VaultSecrets::new();
    let id = VaultSecrets::fresh_entry_id();
    let write = secrets.keep_own_seed(&id, SEED, "Joint", true);
    let answers = vec![ok(), ok()];
    secrets.absorb(&write.first(), &answers);
    apply(&secrets, &[VaultSecrets::remember_own_words(&id, &words())]);
    apply(&secrets, &[secrets.add_pending_filing(&id, "Joint")]);
    assert_eq!(secrets.own_words(&id), Some(words()));
    assert_eq!(
        secrets.pending_filings(),
        vec![(id.clone(), "Joint".to_owned())]
    );
    apply(&secrets, &VaultSecrets::bind_own_vault("j", &id, 0));
    apply(&secrets, &secrets.forget_own_vault("j"));
    assert_eq!(secrets.own_seed(&id), None);
    assert!(secrets.own_seeds().is_empty());
    assert_eq!(secrets.own_words(&id), None);
    assert!(secrets.pending_filings().is_empty());
    assert_eq!(secrets.own_seed_of("j"), None);
}

#[test]
fn relabelling_changes_the_line_wherever_it_is_listed() {
    let secrets = VaultSecrets::new();
    let id = VaultSecrets::fresh_entry_id();
    let write = secrets.keep_own_seed(&id, SEED, "Old", true);
    secrets.absorb(&write.first(), &[ok(), ok()]);
    apply(&secrets, &secrets.label_own_seed(&id, " New "));
    assert_eq!(secrets.own_seeds()[0].label, "New");
}

#[test]
fn nothing_the_cache_holds_reaches_a_debug_line() {
    let secrets = VaultSecrets::new();
    apply(&secrets, &VaultSecrets::remember_seed(SEED, false).first());
    assert!(!format!("{secrets:?}").contains(SEED));
    assert!(!format!("{:?}", VaultSecrets::remember_seed(SEED, true)).contains(SEED));
}

#[test]
#[should_panic(expected = "128 lowercase hex characters")]
fn writing_a_malformed_seed_is_refused_at_the_call() {
    let _ = VaultSecrets::remember_seed("not a seed", true);
}

#[test]
fn a_saved_copy_is_a_claim_kept_apart_from_the_key() {
    let secrets = VaultSecrets::new();
    assert!(!secrets.words_saved());
    apply(&secrets, &[VaultSecrets::mark_words_saved()]);
    assert!(secrets.words_saved());
    // Forgetting the seed forgets the claim, and the words with it.
    apply(&secrets, &[VaultSecrets::remember_words(&words())]);
    apply(&secrets, &VaultSecrets::forget_seed());
    assert!(!secrets.words_saved());
    assert_eq!(secrets.words(), None);
    assert_eq!(secrets.seed(), None);
}

#[test]
fn a_vaults_own_key_waits_to_be_filed_until_it_is_filed_or_forgotten() {
    let secrets = VaultSecrets::new();
    assert!(secrets.pending_filings().is_empty());
    apply(
        &secrets,
        &[secrets.add_pending_filing("0123456789abcdef", "Family")],
    );
    apply(
        &secrets,
        &[secrets.add_pending_filing("fedcba9876543210", "Work")],
    );
    assert_eq!(secrets.pending_filings().len(), 2);
    // Filing two at once leaves neither standing, not the last one's list.
    apply(
        &secrets,
        &secrets
            .clear_pending_filings(&["0123456789abcdef".to_owned(), "fedcba9876543210".to_owned()]),
    );
    assert!(secrets.pending_filings().is_empty());
    apply(
        &secrets,
        &[secrets.add_pending_filing("0123456789abcdef", "Family")],
    );
    apply(&secrets, &secrets.clear_pending_filing("0123456789abcdef"));
    assert!(secrets.pending_filings().is_empty());
}

#[test]
fn the_launch_listing_loads_per_vault_keys() {
    let secrets = VaultSecrets::new();
    secrets.absorb(
        &VaultSecrets::load_ops(),
        &[
            listing(&[
                ("vault-index.v1", "2"),
                ("vault-own.v2", "abcdabcdabcdabcd"),
            ]),
            listing(&[]),
        ],
    );
    assert_eq!(secrets.vault_index("v1"), Some(2));
    assert_eq!(secrets.vault_index("v2"), None);
    assert_eq!(
        secrets.own_seed_of("v2").as_deref(),
        Some("abcdabcdabcdabcd")
    );
}

#[test]
fn a_gateway_token_is_written_to_the_device_store_handed_back_per_vault_and_deleted_with_its_gateway()
 {
    let secrets = VaultSecrets::new();
    let vault = "a1".repeat(32);
    let other = "c3".repeat(32);
    let (one, two) = ("b2".repeat(16), "d4".repeat(16));
    let minted = |vault: &str, gateway: &str| wire::GatewayToken {
        vault_id: vault.to_owned(),
        gateway_id: gateway.to_owned(),
        token: "7f".repeat(32),
    };
    let writes = secrets.token_writes(&[
        minted(&vault, &one),
        minted(&vault, &two),
        minted(&other, &one),
    ]);
    // THE PAIRING'S TOKEN IS WRITTEN under its documented key, to the device store and never the
    // synchronised one.
    assert_eq!(writes.len(), 3);
    assert!(
        writes
            .iter()
            .all(|op| op.store == wire::SecretStore::Device as i32
                && op.op == wire::secret_op::Op::Set as i32)
    );
    assert_eq!(writes[0].key, format!("gateway-token.{vault}.{one}"));
    // A RELAUNCH HANDS A CORE ITS OWN VAULT'S TOKENS and nobody else's, from what the shell listed.
    let relaunched = VaultSecrets::new();
    relaunched.absorb(
        &[device(wire::secret_op::Op::List, "", "")],
        &[listing(&[
            (&format!("gateway-token.{vault}.{one}"), &"7f".repeat(32)),
            (&format!("gateway-token.{other}.{one}"), &"7f".repeat(32)),
        ])],
    );
    let held = relaunched.tokens_for(&vault);
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].gateway_id, one);
    // FORGETTING A GATEWAY, AND A VAULT, DELETES THEM.
    let delete = secrets.token_delete(&vault, &one);
    assert_eq!(delete[0].op, wire::secret_op::Op::Delete as i32);
    assert_eq!(secrets.tokens_for(&vault).len(), 1);
    let gone = secrets.forget_vault_tokens(&vault);
    assert_eq!(gone.len(), 1);
    assert!(secrets.tokens_for(&vault).is_empty());
    assert_eq!(secrets.tokens_for(&other).len(), 1);
}

#[test]
fn a_core_is_told_of_a_token_saved_for_a_claim_only_where_another_is_in_use() {
    let secrets = VaultSecrets::new();
    let (vault, other) = ("a1".repeat(32), "c3".repeat(32));
    let (killed, finished, first) = ("b2".repeat(32), "d4".repeat(32), "e5".repeat(32));
    secrets.absorb(
        &[device(wire::secret_op::Op::List, "", "")],
        &[listing(&[
            (&format!("gateway-token.{vault}.{killed}"), "t1"),
            (&format!("gateway-pending.{vault}.{killed}"), "t2"),
            (&format!("gateway-token.{vault}.{finished}"), "t3"),
            (&format!("gateway-pending.{vault}.{finished}"), "t3"),
            (&format!("gateway-pending.{vault}.{first}"), "t4"),
            (&format!("gateway-token.{other}.{killed}"), "t5"),
            (&format!("gateway-pending.{other}.{killed}"), "t6"),
        ])],
    );
    let pending = secrets.pending_for(&vault);
    assert_eq!(pending.len(), 1);
    assert_eq!(
        (pending[0].gateway_id.as_str(), pending[0].token.as_str()),
        (killed.as_str(), "t2")
    );
    let used: Vec<_> = secrets
        .tokens_for(&vault)
        .into_iter()
        .map(|token| token.token)
        .collect();
    assert_eq!(used, ["t1", "t3", "t4"]);
}

#[test]
fn a_refused_token_write_is_rolled_back_and_a_refused_delete_puts_the_token_back() {
    let secrets = VaultSecrets::new();
    let vault = "a1".repeat(32);
    let gateway = "b2".repeat(16);
    let refused = wire::SecretAnswer {
        ok: false,
        ..Default::default()
    };
    let token = wire::GatewayToken {
        vault_id: vault.clone(),
        gateway_id: gateway.clone(),
        token: "7f".repeat(32),
    };
    // The cache takes the token ahead of the store; the store refuses it: it is not held.
    let writes = secrets.token_writes(std::slice::from_ref(&token));
    assert_eq!(secrets.tokens_for(&vault).len(), 1);
    secrets.absorb(&writes, std::slice::from_ref(&refused));
    assert!(
        secrets.tokens_for(&vault).is_empty(),
        "a refused write is rolled back"
    );
    // The store takes it; a refused delete keeps it, so a later forget retries.
    let writes = secrets.token_writes(std::slice::from_ref(&token));
    secrets.absorb(
        &writes,
        &[wire::SecretAnswer {
            ok: true,
            ..Default::default()
        }],
    );
    let delete = secrets.token_delete(&vault, &gateway);
    assert!(secrets.tokens_for(&vault).is_empty());
    secrets.absorb(&delete, std::slice::from_ref(&refused));
    assert_eq!(
        secrets.tokens_for(&vault).len(),
        1,
        "the store still holds it"
    );
    assert_eq!(
        secrets.forget_vault_tokens(&vault).len(),
        1,
        "and a forget retries"
    );
}

#[test]
fn tokens_outside_the_kept_vaults_are_deleted_by_prefix() {
    let secrets = VaultSecrets::new();
    let (mine, gone) = ("a1".repeat(32), "c3".repeat(32));
    let gateway = "b2".repeat(16);
    secrets.absorb(
        &[device(wire::secret_op::Op::List, "", "")],
        &[listing(&[
            (&format!("gateway-token.{mine}.{gateway}"), "t1"),
            (&format!("gateway-token.{gone}.{gateway}"), "t2"),
            (&format!("gateway-pending.{gone}.{gateway}"), "t3"),
            (&format!("gateway-pending.{mine}.{gateway}"), "t4"),
        ])],
    );
    let deletes = secrets.forget_tokens_outside(std::slice::from_ref(&mine));
    assert_eq!(deletes.len(), 2);
    assert_eq!(deletes[0].key, format!("gateway-pending.{gone}.{gateway}"));
    assert_eq!(deletes[1].key, format!("gateway-token.{gone}.{gateway}"));
    assert!(secrets.tokens_for(&gone).is_empty());
    secrets.absorb(&deletes, &[wire::SecretAnswer::default(), ok()]);
    assert_eq!(secrets.tokens_for(&gone)[0].token, "t3");
    let retry = secrets.forget_vault_tokens(&gone);
    assert!(retry.contains(&deletes[0]));
    assert!(secrets.tokens_for(&gone).is_empty());
    assert_eq!(secrets.tokens_for(&mine)[0].token, "t1");
    assert_eq!(secrets.forget_vault_tokens(&mine).len(), 2);
}

#[test]
fn granting_waits_for_device_store_readback_and_reuses_an_interrupted_attempt() {
    let store = VaultSecrets::default();
    let grant = wire::GatewayToken {
        vault_id: "11".repeat(32),
        gateway_id: "22".repeat(32),
        token: "33".repeat(32),
    };
    let mut pending = GrantStorage::new(vec![grant.clone()]);
    let GrantStep::Store(writes) = pending.answered(&store, &[ok(), ok()]) else {
        panic!("must write a new token");
    };
    assert_eq!(writes[0].store, wire::SecretStore::Device as i32);
    assert!(matches!(
        pending.answered(&store, &[ok()]),
        GrantStep::Store(_)
    ));
    let read = |token: &str| wire::SecretAnswer {
        ok: true,
        found: true,
        value: token.as_bytes().to_vec(),
        ..Default::default()
    };
    assert!(matches!(
        pending.answered(&store, &[read(&"44".repeat(32))]),
        GrantStep::Failed
    ));
    let mut retry = GrantStorage::new(vec![wire::GatewayToken {
        token: "55".repeat(32),
        ..grant.clone()
    }]);
    let GrantStep::Ready(saved) = retry.answered(&store, &[read(&grant.token), ok()]) else {
        panic!("the pending writer grant survived");
    };
    assert_eq!(saved, vec![grant]);
}

fn on_its_own(sync: bool) -> (VaultSecrets, String) {
    let secrets = VaultSecrets::new();
    let id = "0123456789abcdef".to_owned();
    let write = secrets.keep_own_seed(&id, SEED, "", sync);
    apply(&secrets, &write.first());
    apply(&secrets, &write.second(&[ok(), ok()]));
    apply(&secrets, &VaultSecrets::bind_own_vault("v", &id, 0));
    (secrets, id)
}

#[test]
fn what_is_said_of_the_key_is_said_of_the_vault_in_front() {
    let (secrets, id) = on_its_own(true);
    assert!(
        !secrets.key_held(),
        "no vault is in front, and no member's key"
    );
    secrets.note_front(Some("v"));
    assert!(secrets.key_held() && secrets.key_synced());
    assert!(secrets.needs_a_saved_copy() && !secrets.key_words_here());
    apply(&secrets, &[VaultSecrets::mark_words_saved()]);
    assert!(secrets.needs_a_saved_copy(), "that was another key");
    apply(&secrets, &[VaultSecrets::mark_saved_for(Some(&id))]);
    assert!(!secrets.needs_a_saved_copy());
    apply(&secrets, &secrets.forget_own_seed(&id));
    assert!(!secrets.saved_for(Some(&id)));
}

#[test]
fn moving_a_vaults_own_key_writes_it_before_the_other_copy_goes() {
    let (secrets, id) = on_its_own(true);
    secrets.note_front(Some("v"));
    let here = secrets.move_key(false).expect("a key");
    assert!(
        here.second(&[refused(), ok()]).is_empty(),
        "a phone that did not take it leaves the synchronised copy"
    );
    apply(&secrets, &here.first());
    apply(&secrets, &here.second(&[ok(), ok()]));
    assert!(secrets.key_held() && !secrets.key_synced());
    assert_eq!(secrets.synced_get(&format!("{OWN_SEED_PREFIX}{id}")), None);
    assert_eq!(secrets.own_seeds().len(), 1);

    let back = secrets.move_key(true).expect("a key");
    apply(&secrets, &back.first());
    apply(&secrets, &back.second(&[ok(), ok()]));
    assert!(secrets.key_synced());
    assert_eq!(
        secrets.device_get(&format!("{LOCAL_OWN_SEED_PREFIX}{id}")),
        None
    );
    assert_eq!(secrets.own_seeds().len(), 1);
}

#[test]
fn a_token_whose_delete_is_out_is_not_gone_yet() {
    let secrets = VaultSecrets::new();
    let (vault, gateway) = ("ab".repeat(32), "cd".repeat(32));
    apply(
        &secrets,
        &[wire::SecretOp {
            op: wire::secret_op::Op::Set as i32,
            store: wire::SecretStore::Device as i32,
            key: format!("gateway-token.{vault}.{gateway}"),
            value: b"token".to_vec(),
        }],
    );
    let deletes = secrets.forget_vault_tokens(&vault);
    assert!(deletes.iter().any(|op| !secrets.confirms_op(op)));
    apply(&secrets, &deletes);
    assert!(deletes.iter().all(|op| secrets.confirms_op(op)));
}
