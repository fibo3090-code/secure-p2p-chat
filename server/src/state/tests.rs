use super::*;
use messenger_core::party::{PartyResponse, MAX_HISTORY_BATCH, MAX_PARTY_PAYLOAD_BYTES};

/// Join as the community's Owner the way the operator does: with the one-time
/// owner claim token in place of the password. Being first no longer makes
/// anyone the owner (SRV-04).
fn join_owner(state: &mut PartyState, name: &str) -> Uuid {
    let token = state
        .owner_claim_token()
        .expect("the community has no owner yet")
        .to_string();
    let id = state.join(name, Some(&token), None).unwrap();
    assert_eq!(state.role_of(id), Role::Owner);
    id
}
fn octet() -> String {
    "application/octet-stream".to_string()
}

/// Post `data` as a file with a generic MIME type.
fn put_file(
    state: &mut PartyState,
    who: Uuid,
    channel: Uuid,
    name: impl Into<String>,
    data: impl Into<Vec<u8>>,
) -> Result<Envelope, String> {
    state.post_file(who, channel, name.into(), octet(), data.into())
}

fn put_file_dm(
    state: &mut PartyState,
    from: Uuid,
    to: Uuid,
    name: impl Into<String>,
    data: impl Into<Vec<u8>>,
) -> Result<Envelope, String> {
    state.post_file_dm(from, to, name.into(), octet(), data.into())
}

/// A disk-backed state in a fresh directory (keep the directory alive: the
/// state's files live in it).
fn disk_state() -> (tempfile::TempDir, PartyState) {
    let dir = tempfile::tempdir().unwrap();
    let state = PartyState::load("Srv", None, dir.path()).unwrap();
    (dir, state)
}

/// Start a chunked upload with a generic MIME type.
fn start(
    state: &mut PartyState,
    who: Uuid,
    name: impl Into<String>,
    size: u64,
    target: UploadTarget,
) -> Result<Uuid, String> {
    state.start_upload(who, name.into(), octet(), size, target)
}

/// Start a chunked upload of `data` and send it as one chunk, ready to finish.
fn spool(
    state: &mut PartyState,
    who: Uuid,
    name: impl Into<String>,
    data: &[u8],
    target: UploadTarget,
) -> Uuid {
    let upload = start(state, who, name, data.len() as u64, target).unwrap();
    state.upload_chunk(who, upload, data).unwrap();
    upload
}

/// [`spool`], then phase 1 and the (unlocked) staging write.
fn staged(
    state: &mut PartyState,
    who: Uuid,
    name: &str,
    data: &[u8],
    target: UploadTarget,
) -> StagedUpload {
    let upload = spool(state, who, name, data, target);
    let mut staged = state.begin_upload(who, upload).unwrap();
    staged.write_staging().unwrap();
    staged
}

/// Post `data` as a file and return its content hash.
fn put_file_hash(
    state: &mut PartyState,
    who: Uuid,
    channel: Uuid,
    name: &str,
    data: impl Into<Vec<u8>>,
) -> String {
    let env = put_file(state, who, channel, name, data).unwrap();
    file_payload(&env).hash.clone()
}

/// A new channel's id (no explicit members).
fn new_channel(state: &mut PartyState, who: Uuid, name: &str, kind: ChannelKind) -> Uuid {
    state
        .create_channel_of_kind(who, name, kind, vec![])
        .unwrap()
        .id
}

/// Create a public channel against `who`'s allowance, at `now`.
fn create_public_at(
    state: &mut PartyState,
    who: Uuid,
    name: &str,
    now: Instant,
) -> Result<ChannelInfo, String> {
    state.create_channel_of_kind_at(who, name, ChannelKind::Public, vec![], now)
}

/// The sequence numbers of a history page.
fn seqs(page: Vec<Envelope>) -> Vec<u64> {
    page.iter().map(|e| e.seq).collect()
}

/// Staging files left in a blob directory.
fn staging_leftovers(blobs: &Path) -> Vec<String> {
    std::fs::read_dir(blobs)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("staging_"))
        .collect()
}

/// Download `hash` chunk by chunk as `who`, as a client does, checking the
/// reported total and the chunk size on every chunk.
fn download_chunked(state: &PartyState, who: Uuid, hash: &str, total: usize) -> Vec<u8> {
    let mut got = Vec::new();
    loop {
        let (chunk, reported) = state
            .blob_chunk_for(who, hash, got.len() as u64)
            .expect("the member may read this file");
        assert_eq!(reported, total as u64, "reported size drifted");
        if chunk.is_empty() {
            return got;
        }
        assert!(
            chunk.len() <= PARTY_CHUNK_BYTES,
            "a chunk must not exceed the chunk size"
        );
        got.extend_from_slice(&chunk);
    }
}

#[test]
fn open_server_join_succeeds_and_lists_member() {
    let mut state = PartyState::new("Open", None);
    let id = state.join("alice", None, None).expect("join");
    assert!(state.is_member(id));
    let members = state.members();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].username, "alice");
    assert!(members[0].online);
}

/// The comparison must accept exactly the right password and nothing else —
/// including the cases the `Option` equality it replaced got right, so
/// switching to a constant-time compare changed only the timing.
#[test]
fn password_matches_covers_every_combination() {
    assert!(
        password_matches(None, None),
        "open server, no password given"
    );
    assert!(
        !password_matches(None, Some("anything")),
        "an open server must not accept a password as if it were configured"
    );
    assert!(
        !password_matches(Some("s3cret"), None),
        "a protected server must not accept a missing password"
    );
    assert!(password_matches(Some("s3cret"), Some("s3cret")));
    assert!(!password_matches(Some("s3cret"), Some("s3crey")));
    assert!(
        !password_matches(Some("s3cret"), Some("s3cre")),
        "a correct prefix is not a match"
    );
    assert!(
        !password_matches(Some("s3cret"), Some("s3cretx")),
        "a correct prefix plus extra is not a match"
    );
    assert!(password_matches(Some(""), Some("")));
}

#[test]
fn password_protected_join_enforced() {
    let mut state = PartyState::new("Locked", Some("s3cret".into()));
    assert_eq!(
        state.join("alice", None, None),
        Err(JoinError::WrongPassword)
    );
    assert_eq!(
        state.join("alice", Some("nope"), None),
        Err(JoinError::WrongPassword)
    );
    assert!(state.join("alice", Some("s3cret"), None).is_ok());
}

#[test]
fn duplicate_and_empty_usernames_rejected() {
    let mut state = PartyState::new("Open", None);
    state.join("alice", None, None).unwrap();
    assert_eq!(
        state.join("Alice", None, None),
        Err(JoinError::UsernameTaken),
        "username uniqueness is case-insensitive"
    );
    assert_eq!(state.join("   ", None, None), Err(JoinError::EmptyUsername));
}

#[test]
fn oversized_username_rejected_at_the_boundary() {
    let mut state = PartyState::new("Open", None);
    // Exactly at the cap is accepted (counted in Unicode scalar values, so the
    // trailing surrounding whitespace is trimmed first).
    let at_cap = "a".repeat(MAX_USERNAME_CHARS);
    assert!(
        state.join(&at_cap, None, None).is_ok(),
        "{MAX_USERNAME_CHARS} chars is allowed"
    );

    // One past the cap is rejected before the member is ever stored.
    let too_long = "b".repeat(MAX_USERNAME_CHARS + 1);
    assert_eq!(
        state.join(&too_long, None, None),
        Err(JoinError::UsernameTooLong)
    );
    assert_eq!(
        state.members().len(),
        1,
        "the oversized username is not registered"
    );
}

#[test]
fn oversized_channel_name_rejected() {
    let mut state = PartyState::new("Open", None);
    let at_cap = "c".repeat(MAX_CHANNEL_NAME_CHARS);
    assert!(state.create_channel(&at_cap).is_ok());

    let too_long = "d".repeat(MAX_CHANNEL_NAME_CHARS + 1);
    let err = state.create_channel(&too_long).unwrap_err();
    assert!(err.contains("too long"), "unexpected error: {err}");
}

#[test]
fn uploaded_file_names_are_sanitized_against_path_traversal() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let chan = state.default_channel();

    // A member-chosen name must never be able to escape a client's download
    // directory when later joined onto it.
    let env = put_file(
        &mut state,
        alice,
        chan,
        "..\\..\\Startup\\evil.exe",
        b"payload",
    )
    .unwrap();
    let f = file_payload(&env);
    assert!(
        !f.name.contains("..") && !f.name.contains('\\') && !f.name.contains('/'),
        "stored name must be traversal-safe, got {:?}",
        f.name
    );
}

#[test]
fn oversized_message_text_rejected_in_channels_and_dms() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let bob = state.join("bob", None, None).unwrap();
    let chan = state.default_channel();

    let too_long = "x".repeat(MAX_MESSAGE_TEXT_BYTES + 1);
    assert!(
        state.post_message(alice, chan, too_long.clone()).is_err(),
        "an oversized channel message must be rejected"
    );
    assert!(
        state.post_dm(alice, bob, too_long).is_err(),
        "an oversized DM must be rejected"
    );
    // Nothing oversized was persisted to the channel.
    assert!(state.history_since(alice, chan, 0).is_empty());

    // A message exactly at the cap is still accepted.
    let at_cap = "y".repeat(MAX_MESSAGE_TEXT_BYTES);
    assert!(state.post_message(alice, chan, at_cap).is_ok());
}

#[test]
fn reconnecting_with_same_fingerprint_reuses_the_member() {
    let mut state = PartyState::new("Open", None);
    let id1 = state.join("alice", None, Some("FP-alice".into())).unwrap();

    // Simulate a dropped connection.
    state.set_online(id1, false);

    // The same identity reconnects under the same username: it must reuse the
    // existing membership (same id, back online), not be locked out by its own
    // offline ghost entry as "username taken".
    let id2 = state
        .join("alice", None, Some("FP-alice".into()))
        .expect("returning member must be allowed to rejoin");
    assert_eq!(id1, id2, "a returning identity keeps its member id");
    assert_eq!(state.members().len(), 1, "no duplicate member is created");
    assert!(
        state.members().iter().find(|m| m.id == id1).unwrap().online,
        "the reused member is marked online again"
    );
}

#[test]
fn a_different_identity_cannot_take_an_existing_username() {
    let mut state = PartyState::new("Open", None);
    state.join("alice", None, Some("FP-alice".into())).unwrap();
    // A different fingerprint claiming the same username is still rejected
    // (prevents impersonation of an established member).
    assert_eq!(
        state.join("alice", None, Some("FP-mallory".into())),
        Err(JoinError::UsernameTaken)
    );
}

#[test]
fn posting_assigns_monotonic_per_channel_seq() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let chan = state.default_channel();

    let m1 = state.post_message(alice, chan, "first".into()).unwrap();
    let m2 = state.post_message(alice, chan, "second".into()).unwrap();
    assert_eq!(m1.seq, 1);
    assert_eq!(m2.seq, 2);
    assert_eq!(m2.sender, alice);
    assert_eq!(m2.payload, MessagePayload::Text("second".into()));
}

#[test]
fn history_since_supports_offline_catch_up() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let chan = state.default_channel();
    for i in 0..5 {
        state.post_message(alice, chan, format!("msg {i}")).unwrap();
    }

    // Whole channel.
    assert_eq!(state.history_since(alice, chan, 0).len(), 5);
    // A member who last saw seq=3 gets only 4 and 5.
    let missed = state.history_since(alice, chan, 3);
    assert_eq!(missed.len(), 2);
    assert_eq!(missed[0].seq, 4);
    assert_eq!(missed[1].seq, 5);
    // Caught up: nothing new.
    assert!(state.history_since(alice, chan, 5).is_empty());
    // Unknown channel.
    assert!(state.history_since(alice, Uuid::new_v4(), 0).is_empty());
}

#[test]
fn presence_can_be_toggled() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    state.set_online(alice, false);
    assert!(!state.members()[0].online);
    state.set_online(alice, true);
    assert!(state.members()[0].online);
}

/// QUAL-05: a message whose row could not be written was still appended in
/// memory and confirmed to the sender — and gone after the next restart, the
/// server-side twin of "Ok + a toast". Persisting comes first now: a failed
/// write refuses the post (which `dispatch` answers `ActionFailed`, so the
/// client takes the row back), leaves nothing in memory, and does not burn a
/// sequence number.
#[test]
fn a_message_the_database_refuses_is_not_confirmed() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = PartyState::load("Srv", None, dir.path()).unwrap();
    let channel = state.default_channel();
    let alice = state.join("alice", None, Some("FP-A".to_string())).unwrap();
    let bob = state.join("bob", None, Some("FP-B".to_string())).unwrap();
    // Every insert fails from here on, as on a full disk.
    state
        .db
        .as_ref()
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse_msg BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT, 'disk full'); END;
             CREATE TRIGGER refuse_dm BEFORE INSERT ON dm_messages BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
        )
        .unwrap();

    let err = state
        .post_message(alice, channel, "lost on restart".to_string())
        .unwrap_err();
    assert!(err.contains("could not store"), "{err}");
    assert!(
        state.history_since(alice, channel, 0).is_empty(),
        "kept in memory anyway"
    );
    assert!(state.post_dm(alice, bob, "lost too".to_string()).is_err());
    assert!(state
        .dm_history(messenger_core::party::dm_thread_id(alice, bob), 0)
        .is_empty());

    // The disk recovers: the next post is stored, numbered as the first.
    state
        .db
        .as_ref()
        .unwrap()
        .execute_batch("DROP TRIGGER refuse_msg; DROP TRIGGER refuse_dm;")
        .unwrap();
    let posted = state
        .post_message(alice, channel, "kept".to_string())
        .unwrap();
    assert_eq!(posted.seq, 1, "the refused post used up a sequence number");
    drop(state);
    let reloaded = PartyState::load("Srv", None, dir.path()).unwrap();
    assert_eq!(reloaded.history_since(alice, channel, 0).len(), 1);
}

#[test]
fn durable_state_persists_and_reloads() {
    let dir = tempfile::tempdir().unwrap();
    let channel;
    {
        let mut state = PartyState::load("Srv", None, dir.path()).unwrap();
        channel = state.default_channel();
        let alice = state
            .join("alice", None, Some("FINGERPRINT".into()))
            .unwrap();
        state
            .post_message(alice, channel, "persisted msg".into())
            .unwrap();
    } // dropped; everything was written through to the database on each mutation

    let reloaded = PartyState::load("Srv", None, dir.path()).unwrap();
    // Member directory survived; presence resets to offline after reload.
    let members = reloaded.members();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].username, "alice");
    assert!(!members[0].online, "presence must reset to offline on load");
    // Channel identity + history survived.
    assert_eq!(reloaded.default_channel(), channel);
    let member = reloaded.members()[0].id;
    let history = reloaded.history_since(member, channel, 0);
    assert_eq!(history.len(), 1);
    assert_eq!(
        history[0].payload,
        MessagePayload::Text("persisted msg".into())
    );
}

#[test]
fn load_without_existing_snapshot_starts_fresh() {
    let (_dir, state) = disk_state();
    assert!(state.members().is_empty());
    assert_eq!(state.channels().len(), 1); // default `general`
}

#[test]
fn direct_messages_share_one_order_independent_thread() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let bob = state.join("bob", None, None).unwrap();
    let thread = messenger_core::party::dm_thread_id(alice, bob);

    let m1 = state.post_dm(alice, bob, "hi bob".into()).unwrap();
    assert_eq!(m1.channel, thread);
    assert_eq!(m1.sender, alice);
    assert_eq!(m1.seq, 1);
    let m2 = state.post_dm(bob, alice, "hey alice".into()).unwrap();
    assert_eq!(m2.channel, thread);
    assert_eq!(m2.seq, 2);

    assert_eq!(state.dm_history(thread, 0).len(), 2);
    assert_eq!(state.dm_history(thread, 1).len(), 1);
    assert!(state.dm_history(Uuid::new_v4(), 0).is_empty());
}

#[test]
fn create_channel_adds_unique_named_channels() {
    let mut state = PartyState::new("Open", None);
    assert_eq!(state.channels().len(), 1); // general
    let info = state.create_channel("random").unwrap();
    assert_eq!(info.name, "random");
    assert_eq!(state.channels().len(), 2);
    // Duplicate (case-insensitive) and empty names are rejected.
    assert!(state.create_channel("Random").is_err());
    assert!(state.create_channel("   ").is_err());
    assert_eq!(state.channels().len(), 2);
}

#[test]
fn dm_history_persists_across_reload() {
    let dir = tempfile::tempdir().unwrap();
    let thread;
    {
        let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
        let alice = s.join("alice", None, None).unwrap();
        let bob = s.join("bob", None, None).unwrap();
        thread = messenger_core::party::dm_thread_id(alice, bob);
        s.post_dm(alice, bob, "secret".into()).unwrap();
    }
    let s = PartyState::load("Srv", None, dir.path()).unwrap();
    assert_eq!(s.dm_history(thread, 0).len(), 1);
}

/// A change the database could not keep must not be confirmed: a demotion or a
/// channel made private was answered "done", and the next restart gave the
/// access back. It is refused and undone, in memory too — whether a statement
/// fails or, as on most full disks, the commit does.
#[test]
fn a_change_the_database_refuses_is_undone_and_not_confirmed() {
    const STATEMENT: &str = "CREATE TRIGGER refuse BEFORE INSERT ON audit
         BEGIN SELECT RAISE(ABORT, 'disk full'); END;";
    // A deferred foreign key is only checked by COMMIT, so the transaction runs
    // to its end and fails there.
    const COMMIT: &str = "PRAGMA foreign_keys = ON;
         CREATE TABLE IF NOT EXISTS p (id INTEGER PRIMARY KEY);
         CREATE TABLE IF NOT EXISTS c (id INTEGER REFERENCES p DEFERRABLE INITIALLY DEFERRED);
         CREATE TRIGGER refuse AFTER INSERT ON audit BEGIN INSERT INTO c VALUES (1); END;";

    for failure in [STATEMENT, COMMIT] {
        let (dir, mut s) = disk_state();
        let owner = join_owner(&mut s, "owner");
        let bob = s.join("bob", None, Some("FP-B".into())).unwrap();
        let general = s.default_channel();
        let extra = s.create_channel("extra").unwrap().id;
        let file = s
            .post_file(
                bob,
                extra,
                "a.txt".into(),
                "text/plain".into(),
                b"payload".to_vec(),
            )
            .map(|env| match env.payload {
                MessagePayload::File(meta) => meta.hash,
                other => panic!("not a file: {other:?}"),
            })
            .unwrap();
        let role = s.role_of(bob);
        let sql = |s: &PartyState, sql: &str| s.db.as_ref().unwrap().execute_batch(sql).unwrap();
        sql(&s, failure);
        // Sharing is not audited, so its own rows have to fail.
        sql(
            &s,
            &failure
                .replace("refuse", "refuse_share")
                .replace("ON audit", "ON file_refs"),
        );

        let none = FilePermissions::none();
        let refused = [
            s.set_role(owner, bob, Role::Admin).unwrap_err(),
            s.create_channel_of_kind(owner, "new", ChannelKind::Public, vec![])
                .unwrap_err(),
            s.set_channel_access(owner, extra, ChannelKind::Private, vec![])
                .unwrap_err(),
            s.set_file_permissions(owner, &file, extra, None, none)
                .unwrap_err(),
            s.delete_file(owner, &file, extra).unwrap_err(),
            s.delete_channel(owner, extra).unwrap_err(),
            s.share_file(owner, &file, extra, UploadTarget::Channel(general))
                .unwrap_err(),
        ];
        for err in refused {
            assert!(err.contains("could not save this change"), "{err}");
        }

        let unchanged = |s: &PartyState| {
            assert_eq!(s.role_of(bob), role);
            let channels = s.channels_for(owner);
            assert_eq!(
                channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
                ["general", "extra"]
            );
            assert_eq!(channels[1].kind, ChannelKind::Public);
            assert_eq!(s.history_since(owner, extra, 0).len(), 1);
            assert!(s.history_since(owner, general, 0).is_empty());
            let files = s.files_for(bob);
            assert_eq!(files.len(), 1, "the share is gone");
            assert_eq!(s.blob_bytes(&file).as_deref(), Some(&b"payload"[..]));
        };
        unchanged(&s);
        assert!(
            s.members().iter().any(|m| m.id == bob && m.online),
            "undoing a change dropped who is online"
        );
        assert!(s.db.as_ref().unwrap().is_autocommit(), "left open");

        // The disk recovers: what is on it matches, and changes work again.
        sql(&s, "DROP TRIGGER refuse; DROP TRIGGER refuse_share;");
        s.set_role(owner, bob, Role::Admin).unwrap();
        s.set_role(owner, bob, role).unwrap();
        drop(s);
        let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
        unchanged(&s);
        s.delete_channel(owner, extra).unwrap();
        assert!(s.blob_bytes(&file).is_none(), "the bytes were stranded");
    }
}

/// A full disk again, for what [`a_change_the_database_refuses_is_undone_and_not_confirmed`]
/// does not reach: a member whose own row was never written, and an ownership
/// claim, whose token works only once.
#[test]
fn a_refused_change_leaves_nothing_to_an_unsaved_member_or_claimant() {
    let (_dir, mut s) = disk_state();
    let sql = |s: &PartyState, sql: &str| s.db.as_ref().unwrap().execute_batch(sql).unwrap();
    let full = "CREATE TRIGGER refuse BEFORE INSERT ON members
         BEGIN SELECT RAISE(ABORT, 'disk full'); END;";

    let token = s.owner_claim_token().unwrap().to_string();
    sql(&s, full);
    let claim = s.join("owner", Some(&token), Some("FP-O".into()));
    assert_eq!(claim, Err(JoinError::NotSaved));
    assert!(!s.has_owner());
    assert_eq!(s.owner_claim_token(), Some(token.as_str()), "token spent");
    sql(&s, "DROP TRIGGER refuse;");
    let owner = s.join("owner", Some(&token), Some("FP-O".into())).unwrap();
    assert_eq!(s.role_of(owner), Role::Owner);

    sql(&s, full);
    let bob = s.join("bob", None, Some("FP-B".into())).unwrap();
    s.set_role(owner, bob, Role::Admin).unwrap_err();
    assert_eq!(s.role_of(bob), Role::Member, "refused, yet in force");

    // The database cannot even be read back: nobody is served from memory
    // until it can.
    let general = s.default_channel();
    sql(&s, "ALTER TABLE channels RENAME TO gone;");
    s.set_role(owner, bob, Role::Admin).unwrap_err();
    assert_eq!(s.role_of(bob), Role::Member);
    assert!(!s.back_in_step());
    sql(&s, "ALTER TABLE gone RENAME TO channels;");
    assert!(s.back_in_step());
    assert_eq!(s.default_channel(), general);
    assert!(s.is_member(bob));
}

/// A blob whose bytes cannot be written must fail the upload outright, not be
/// recorded and broadcast as a file every download then calls "unknown".
#[test]
fn an_unwritable_blob_store_refuses_the_upload_instead_of_posting_a_dead_file() {
    let (dir, mut state) = disk_state();
    let alice = state.join("alice", None, None).unwrap();
    let channel = state.default_channel();

    // Replace the blob directory with a regular file, so writing any blob
    // path inside it fails at the filesystem level.
    let blob_dir = dir.path().join(BLOB_DIR);
    std::fs::remove_dir_all(&blob_dir).unwrap();
    std::fs::write(&blob_dir, b"not a directory").unwrap();

    let err = state
        .post_file(
            alice,
            channel,
            "report.pdf".to_string(),
            "application/pdf".to_string(),
            b"payload".to_vec(),
        )
        .expect_err("an upload whose bytes cannot be stored must fail");
    assert!(
        err.contains("could not store"),
        "expected a storage error, got: {err}"
    );

    // Nothing was recorded: no message in the channel, and no blob to serve.
    assert!(state.history_since(alice, channel, 0).is_empty());
    assert!(state.blob_bytes(&blob_hash(b"payload")).is_none());
}

#[test]
fn created_channels_and_their_order_persist_across_reload() {
    let dir = tempfile::tempdir().unwrap();
    let (general, random_id);
    {
        let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
        general = s.default_channel();
        let alice = s.join("alice", None, None).unwrap();
        random_id = s.create_channel("random").unwrap().id;
        s.post_message(alice, random_id, "in random".into())
            .unwrap();
    }
    let s = PartyState::load("Srv", None, dir.path()).unwrap();
    let channels = s.channels();
    assert_eq!(channels.len(), 2);
    // Order is preserved: general first, then the created channel.
    assert_eq!(s.default_channel(), general);
    assert_eq!(channels[0].id, general);
    assert_eq!(channels[1].id, random_id);
    // History of the created channel survived.
    let member = s.members()[0].id;
    let history = s.history_since(member, random_id, 0);
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].payload, MessagePayload::Text("in random".into()));
}

#[test]
fn legacy_json_snapshot_is_imported_once() {
    let dir = tempfile::tempdir().unwrap();

    // Hand-write a legacy snapshot in the old on-disk shape.
    let member_id = Uuid::new_v4();
    let channel_id = Uuid::new_v4();
    let snapshot = serde_json::json!({
        "members": [
            { "id": member_id, "username": "legacy_user", "fingerprint": "FP" }
        ],
        "channels": [
            {
                "id": channel_id,
                "name": "general",
                "kind": "Public",
                "messages": [
                    {
                        "tier": "Administered",
                        "sender": member_id,
                        "channel": channel_id,
                        "seq": 1,
                        "timestamp": 1700000000000u64,
                        "payload": { "Text": "hello from the past" }
                    }
                ]
            }
        ],
        "dm_threads": []
    });
    std::fs::write(
        dir.path().join("party_state.json"),
        serde_json::to_string(&snapshot).unwrap(),
    )
    .unwrap();

    // First load imports the snapshot into SQLite and renames the file.
    let state = PartyState::load("Srv", None, dir.path()).unwrap();
    assert_eq!(state.members().len(), 1);
    assert_eq!(state.members()[0].username, "legacy_user");
    assert_eq!(state.default_channel(), channel_id);
    let member = state.members()[0].id;
    let history = state.history_since(member, channel_id, 0);
    assert_eq!(history.len(), 1);
    assert_eq!(
        history[0].payload,
        MessagePayload::Text("hello from the past".into())
    );
    assert!(
        !dir.path().join("party_state.json").exists(),
        "legacy snapshot should be renamed after import"
    );
    assert!(dir.path().join("party_state.json.imported").exists());

    // A second load must not re-import (the database is now authoritative).
    drop(state);
    let reloaded = PartyState::load("Srv", None, dir.path()).unwrap();
    assert_eq!(reloaded.members().len(), 1);
    let member = reloaded.members()[0].id;
    assert_eq!(reloaded.history_since(member, channel_id, 0).len(), 1);
}

fn file_payload(env: &Envelope) -> &FileMeta {
    match &env.payload {
        MessagePayload::File(f) => f,
        other => panic!("expected a File payload, got {other:?}"),
    }
}

#[test]
fn post_file_stores_blob_and_posts_a_file_message() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let chan = state.default_channel();

    let env = put_file(&mut state, alice, chan, "hi.txt", b"hello").expect("post_file");
    assert_eq!(env.seq, 1);
    let meta = file_payload(&env);
    assert_eq!(meta.name, "hi.txt");
    assert_eq!(meta.size, 5);
    assert_eq!(meta.hash, blob_hash(b"hello"));

    // The bytes are retrievable by hash, and the message is in channel history.
    assert_eq!(state.blob_bytes(&meta.hash), Some(b"hello".to_vec()));
    assert_eq!(state.history_since(alice, chan, 0).len(), 1);
}

#[test]
fn identical_uploads_are_deduplicated_by_content() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let chan = state.default_channel();

    let a = put_file(&mut state, alice, chan, "a.bin", b"same").unwrap();
    let b = put_file(&mut state, alice, chan, "b.bin", b"same").unwrap();

    // Two messages, two names, but one shared content-addressed blob.
    assert_eq!(file_payload(&a).hash, file_payload(&b).hash);
    assert_eq!(state.blobs.len(), 1);
    assert_eq!(state.blobs[&file_payload(&a).hash].refcount, 2);
    assert_eq!(state.history_since(alice, chan, 0).len(), 2);
}

#[test]
fn oversized_and_empty_uploads_are_rejected() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let chan = state.default_channel();

    assert!(put_file(&mut state, alice, chan, "empty", Vec::new()).is_err());
    let too_big = vec![0u8; MAX_INLINE_FILE_BYTES + 1];
    assert!(put_file(&mut state, alice, chan, "big", too_big).is_err());
    // Nothing was stored.
    assert!(state.blobs.is_empty());
    assert!(state.history_since(alice, chan, 0).is_empty());
}

#[test]
fn post_file_rejects_non_members_and_unknown_channels() {
    let mut state = PartyState::new("Open", None);
    let stranger = Uuid::new_v4();
    let chan = state.default_channel();
    assert!(put_file(&mut state, stranger, chan, "x", b"x").is_err());

    let alice = state.join("alice", None, None).unwrap();
    assert!(put_file(&mut state, alice, Uuid::new_v4(), "x", b"x").is_err());
}

#[test]
fn file_dm_is_stored_in_the_thread() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let bob = state.join("bob", None, None).unwrap();
    let thread = messenger_core::party::dm_thread_id(alice, bob);

    let env = put_file_dm(&mut state, alice, bob, "secret.txt", b"psst").expect("post_file_dm");
    assert_eq!(env.channel, thread);
    assert_eq!(file_payload(&env).name, "secret.txt");
    assert_eq!(state.dm_history(thread, 0).len(), 1);
    assert_eq!(
        state.blob_bytes(&file_payload(&env).hash),
        Some(b"psst".to_vec())
    );
}

#[test]
fn a_new_blob_past_the_storage_ceiling_is_rejected() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let chan = state.default_channel();
    state.set_max_blob_bytes(8);

    // First upload fits under the 8-byte ceiling.
    put_file(&mut state, alice, chan, "a.bin", vec![1u8; 6])
        .expect("a blob under the ceiling is accepted");

    // A distinct second blob would push the total to 12 bytes: rejected,
    // stored nowhere, and no message is posted for it.
    let err = put_file(&mut state, alice, chan, "b.bin", vec![2u8; 6])
        .expect_err("a blob past the ceiling must be rejected");
    assert!(err.contains("storage"), "error should say why: {err}");
    assert_eq!(state.blobs.len(), 1, "the rejected blob must not be stored");
    assert_eq!(
        state.history_since(alice, chan, 0).len(),
        1,
        "no message is posted for a rejected upload"
    );

    // Re-uploading already-stored content adds no bytes, so deduplicated
    // uploads still succeed at the ceiling.
    put_file(&mut state, alice, chan, "a-again.bin", vec![1u8; 6])
        .expect("re-upload of stored content adds no bytes and stays allowed");
}

#[test]
fn download_is_denied_for_a_dm_file_a_member_cannot_see() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let bob = state.join("bob", None, None).unwrap();
    let mallory = state.join("mallory", None, None).unwrap();

    // Alice sends Bob a private file over a DM.
    let env = state
        .post_file_dm(
            alice,
            bob,
            "secret.pdf".into(),
            "application/pdf".into(),
            b"top secret".to_vec(),
        )
        .unwrap();
    let hash = file_payload(&env).hash.clone();

    // Both participants can download it...
    assert_eq!(
        state.blob_bytes_for(alice, &hash),
        Some(b"top secret".to_vec())
    );
    assert_eq!(
        state.blob_bytes_for(bob, &hash),
        Some(b"top secret".to_vec())
    );
    // ...but a third member cannot, even if they somehow learn the hash.
    assert_eq!(
        state.blob_bytes_for(mallory, &hash),
        None,
        "a non-participant must not be able to download a private DM file"
    );
}

#[test]
fn download_of_a_channel_file_is_allowed_for_any_member() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let bob = state.join("bob", None, None).unwrap();
    let chan = state.default_channel();

    let env = state
        .post_file(
            alice,
            chan,
            "pic.png".into(),
            "image/png".into(),
            b"pixels".to_vec(),
        )
        .unwrap();
    let hash = file_payload(&env).hash.clone();

    // A public-channel file is downloadable by any member, not just the poster.
    assert_eq!(state.blob_bytes_for(bob, &hash), Some(b"pixels".to_vec()));
    // An unknown hash is denied.
    assert_eq!(state.blob_bytes_for(bob, "deadbeef"), None);
}

#[test]
fn blobs_and_file_messages_persist_across_reload() {
    let dir = tempfile::tempdir().unwrap();
    let (chan, hash);
    {
        let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
        chan = s.default_channel();
        let alice = s.join("alice", None, None).unwrap();
        hash = put_file_hash(&mut s, alice, chan, "doc.txt", b"durable");
    }
    let s = PartyState::load("Srv", None, dir.path()).unwrap();
    // The blob bytes and the file message both survived.
    assert_eq!(s.blob_bytes(&hash), Some(b"durable".to_vec()));
    let member = s.members()[0].id;
    let history = s.history_since(member, chan, 0);
    assert_eq!(history.len(), 1);
    assert_eq!(file_payload(&history[0]).name, "doc.txt");
    assert_eq!(s.blobs[&hash].refcount, 1);
}

/// A disk-backed server must not hold every blob's bytes in memory: the
/// storage ceiling would double as a resident-memory ceiling.
#[test]
fn disk_backed_blobs_are_not_held_in_memory() {
    let (_dir, mut s) = disk_state();
    let alice = s.join("alice", None, None).unwrap();
    let chan = s.default_channel();
    let hash = put_file_hash(&mut s, alice, chan, "doc.txt", b"durable");

    assert!(
        s.blobs[&hash].data.is_none(),
        "a disk-backed blob must not keep its bytes resident"
    );
    // …and is still served correctly, read back from disk on demand.
    assert_eq!(s.blob_bytes(&hash), Some(b"durable".to_vec()));
}

/// `ChannelKind` was stored, shipped to clients, and enforced nowhere; then
/// it was made to fail closed, which left three of the four kinds unusable.
/// Each kind now has a real rule, and an ordinary member is held to it.
#[test]
fn non_public_channels_are_enforced_rather_than_decorative() {
    let mut state = PartyState::new("Open", None);
    // The first member is the owner, so join a second one to test the
    // ordinary-member path.
    let _owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let public = state.default_channel();

    for (kind, label) in [
        (ChannelKind::Private, "private"),
        (ChannelKind::Locked, "locked"),
        (ChannelKind::Announce, "announce"),
    ] {
        let channel = Channel::new(label, kind);
        let id = channel.id;
        state.channels.push(channel);
        assert!(
            state.post_message(bob, id, "hi".into()).is_err(),
            "{label}: an ordinary member must not be able to post"
        );
        assert!(
            put_file(&mut state, bob, id, "f", b"x").is_err(),
            "{label}: an ordinary member must not be able to upload"
        );
    }

    // A private channel they are not in is not readable, and says nothing
    // about whether it exists.
    let private = state
        .channels
        .iter()
        .find(|c| c.kind == ChannelKind::Private)
        .unwrap()
        .id;
    assert!(state.history_since(bob, private, 0).is_empty());
    assert!(
        !state.channels_for(bob).iter().any(|c| c.id == private),
        "a private channel must not even be listed to a non-member"
    );
    // The public channel is unaffected.
    assert!(state.post_message(bob, public, "hi".into()).is_ok());
    assert_eq!(state.history_since(bob, public, 0).len(), 1);
}

/// The kinds are restrictions on ordinary members, not on the people who
/// administer the server — otherwise nobody could post an announcement to an
/// announcement channel.
#[test]
fn admins_can_post_where_ordinary_members_cannot() {
    let mut state = PartyState::new("Open", None);
    let owner = join_owner(&mut state, "owner");
    assert_eq!(state.role_of(owner), Role::Owner);

    let announce = state
        .create_channel_of_kind(owner, "news", ChannelKind::Announce, vec![])
        .unwrap();
    assert!(state
        .post_message(owner, announce.id, "release day".into())
        .is_ok());

    let bob = state.join("bob", None, None).unwrap();
    assert_eq!(state.role_of(bob), Role::Member);
    assert!(state
        .post_message(bob, announce.id, "me too".into())
        .is_err());
    // But bob can still read it — that is the point of an announce channel.
    assert_eq!(state.history_since(bob, announce.id, 0).len(), 1);
}

/// A private channel is readable and postable by the members on its list.
#[test]
fn private_channel_membership_grants_access() {
    let mut state = PartyState::new("Open", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let carol = state.join("carol", None, None).unwrap();

    let private = state
        .create_channel_of_kind(owner, "secret", ChannelKind::Private, vec![bob])
        .unwrap();
    // The creator is always added, so they cannot lock themselves out.
    assert!(private.members.contains(&owner));
    assert!(private.members.contains(&bob));

    assert!(state
        .post_message(bob, private.id, "in the club".into())
        .is_ok());
    assert_eq!(state.history_since(bob, private.id, 0).len(), 1);

    // Carol is not on the list: she cannot post, read, or even see it.
    assert!(state
        .post_message(carol, private.id, "let me in".into())
        .is_err());
    assert!(state.history_since(carol, private.id, 0).is_empty());
    assert!(!state.channels_for(carol).iter().any(|c| c.id == private.id));
}

/// Only admins may create the restricted kinds: each of them is a way to
/// control what other members can see or say.
#[test]
fn ordinary_members_may_only_create_public_channels() {
    let mut state = PartyState::new("Open", None);
    let _owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();

    assert!(state
        .create_channel_of_kind(bob, "chat", ChannelKind::Public, vec![])
        .is_ok());
    for kind in [
        ChannelKind::Private,
        ChannelKind::Locked,
        ChannelKind::Announce,
    ] {
        assert!(
            state
                .create_channel_of_kind(bob, "nope", kind, vec![])
                .is_err(),
            "{kind:?} is administrative"
        );
    }
}

/// A file posted in a channel the member cannot read must not be reachable
/// by content hash either — the download endpoint is where access is
/// enforced, because blob storage is shared across the whole server.
#[test]
fn blobs_in_unreadable_channels_are_not_downloadable() {
    let mut state = PartyState::new("Open", None);
    // The first member owns the server, and an admin can read every channel,
    // so the member under test has to be an ordinary one.
    let _owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let chan = state.default_channel();
    let hash = put_file_hash(&mut state, bob, chan, "secret.txt", b"classified");
    assert!(state.blob_bytes_for(bob, &hash).is_some());

    // Flip the channel to Private with bob off the list: he can no longer
    // reach the file, even though he knows its hash and uploaded it.
    {
        let c = state.channel_mut(chan).unwrap();
        c.kind = ChannelKind::Private;
        c.members = Vec::new();
    }
    assert!(
        state.blob_bytes_for(bob, &hash).is_none(),
        "a file in an unreadable channel must not be downloadable by hash"
    );
}

/// SRV-04: the first identity through the door used to become the permanent,
/// undemotable Owner — so whoever reached the address before the operator did
/// owned the community. Being first now grants nothing; presenting the
/// one-time owner claim token does, once.
#[test]
fn being_first_grants_nothing_and_the_claim_token_grants_ownership_once() {
    // Generated, not written down: a credential literal in a test is still a
    // credential literal to a scanner.
    let pw = Uuid::new_v4().to_string();
    let mut state = PartyState::new("Srv", Some(pw.clone()));
    let token = state.owner_claim_token().expect("no owner yet").to_string();

    let squatter = state.join("squatter", Some(pw.as_str()), None).unwrap();
    assert_eq!(state.role_of(squatter), Role::Member, "first is not owner");
    assert!(!state.has_owner());

    // A wrong token is just a wrong password.
    assert_eq!(
        state.join(
            "guess",
            Some(Uuid::new_v4().simple().to_string().as_str()),
            None
        ),
        Err(JoinError::WrongPassword)
    );

    // The token stands in for the password, with surrounding whitespace from
    // a paste tolerated.
    let owner = state
        .join("owner", Some(&format!(" {token}\n")), None)
        .unwrap();
    let bob = state.join("bob", Some(pw.as_str()), None).unwrap();
    assert_eq!(state.role_of(owner), Role::Owner);
    assert_eq!(state.role_of(bob), Role::Member);
    assert_eq!(state.owner_claim_token(), None, "used up");
    assert_eq!(
        state.join("again", Some(&token), None),
        Err(JoinError::WrongPassword),
        "a spent token is not a password"
    );
    let log = state.audit_log(owner, 10).unwrap();
    assert!(log.iter().any(|e| e.action == "role.claim"));
    assert_eq!(
        state.role_of(Uuid::new_v4()),
        Role::Guest,
        "unknown ids fail closed"
    );
}

/// An admin must not be able to mint a peer admin or unseat the operator —
/// either would let them take the community from the person who runs it.
#[test]
fn role_changes_cannot_escalate_past_the_actor() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let carol = state.join("carol", None, None).unwrap();

    // The owner may appoint an admin.
    state.set_role(owner, bob, Role::Admin).unwrap();
    assert_eq!(state.role_of(bob), Role::Admin);

    // That admin may demote an ordinary member to guest…
    state.set_role(bob, carol, Role::Guest).unwrap();
    assert_eq!(state.role_of(carol), Role::Guest);
    // …but not appoint another admin, not take the owner's seat, and not
    // touch the owner.
    assert!(state.set_role(bob, carol, Role::Admin).is_err());
    assert!(state.set_role(bob, carol, Role::Owner).is_err());
    assert!(state.set_role(bob, owner, Role::Guest).is_err());
    assert_eq!(state.role_of(owner), Role::Owner);

    // An ordinary member may not change roles at all, including their own.
    assert!(state.set_role(carol, carol, Role::Admin).is_err());
    assert!(state.set_role(owner, owner, Role::Admin).is_err());
}

/// A guest is read-only everywhere, before any per-channel rule applies.
#[test]
fn a_guest_cannot_write_anywhere() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    state.set_role(owner, bob, Role::Guest).unwrap();
    let chan = state.default_channel();

    assert!(state.post_message(bob, chan, "hello".into()).is_err());
    assert!(put_file(&mut state, bob, chan, "f", b"x").is_err());
    assert!(state
        .create_channel_of_kind(bob, "mine", ChannelKind::Public, vec![])
        .is_err());
    // SRV-08: nor a DM — demotion is the only moderation there is, and a Guest
    // who could still DM everyone was not stopped by it.
    assert!(state.post_dm(bob, owner, "hi".to_string()).is_err());
    // Reading is still allowed.
    state.post_message(owner, chan, "welcome".into()).unwrap();
    assert_eq!(state.history_since(bob, chan, 0).len(), 1);
}

/// Reference counting only ever counted up: uploads incremented it and
/// nothing decremented it, so deleting was impossible and storage only grew.
#[test]
fn deleting_the_last_reference_reclaims_the_bytes() {
    let (dir, mut state) = disk_state();
    let owner = join_owner(&mut state, "owner");
    let a = state.default_channel();
    let b = new_channel(&mut state, owner, "second", ChannelKind::Public);

    // The same content shared twice is one blob with two references.
    let hash = put_file_hash(&mut state, owner, a, "d.txt", b"same");
    put_file(&mut state, owner, b, "d.txt", b"same").unwrap();
    assert_eq!(state.blobs[&hash].refcount, 2);
    assert_eq!(state.quota_for(owner).used, 4, "dedup: counted once");

    // Dropping one reference keeps the bytes for the other.
    state.delete_file(owner, &hash, a).unwrap();
    assert_eq!(state.blobs[&hash].refcount, 1);
    assert!(state.blob_bytes(&hash).is_some());

    // Dropping the last one reclaims them, on disk as well as in memory.
    state.delete_file(owner, &hash, b).unwrap();
    assert!(!state.blobs.contains_key(&hash));
    assert!(!dir.path().join(BLOB_DIR).join(&hash).exists());
    assert_eq!(state.quota_for(owner).used, 0);
}

/// Deleting is the uploader's right or an admin's, not everyone's.
#[test]
fn only_the_uploader_or_an_admin_may_delete_a_file() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let carol = state.join("carol", None, None).unwrap();
    let chan = state.default_channel();

    let hash = put_file_hash(&mut state, bob, chan, "b.txt", b"bobs");

    assert!(
        state.delete_file(carol, &hash, chan).is_err(),
        "a bystander"
    );
    assert!(state.delete_file(owner, &hash, chan).is_ok(), "an admin");

    // And the uploader can delete their own.
    let hash = put_file_hash(&mut state, bob, chan, "c.txt", b"more");
    assert!(state.delete_file(bob, &hash, chan).is_ok());
}

/// A deleted file stops being downloadable immediately, while the message
/// that referenced it stays in history — removing the envelope would
/// renumber the channel and desynchronise every client that had it.
#[test]
fn deleting_a_file_revokes_access_but_keeps_history_intact() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let chan = state.default_channel();
    state.post_message(owner, chan, "before".into()).unwrap();
    let env = put_file(&mut state, owner, chan, "x.txt", b"bytes").unwrap();
    state.post_message(owner, chan, "after".into()).unwrap();
    let hash = file_payload(&env).hash.clone();

    state.delete_file(owner, &hash, chan).unwrap();
    assert!(state.blob_bytes_for(owner, &hash).is_none());

    let history = state.history_since(owner, chan, 0);
    assert_eq!(history.len(), 3, "history keeps its shape");
    assert_eq!(seqs(history), vec![1, 2, 3], "and its sequence numbers");
}

/// The server-wide ceiling alone lets the first member to reach it deny the
/// feature to everyone else, so storage is budgeted per member as well.
#[test]
fn a_member_cannot_exceed_their_own_storage_allowance() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    state.set_max_member_blob_bytes(10);
    let chan = state.default_channel();

    assert!(put_file(&mut state, bob, chan, "a", b"12345678").is_ok());
    // Distinct content, so it is a new blob rather than a deduplicated
    // re-share, and it would take him past the ceiling.
    let err = put_file(&mut state, bob, chan, "b", b"abcdefgh")
        .expect_err("this would take bob past his allowance");
    assert!(err.contains("allowance"), "got: {err}");
    assert_eq!(state.quota_for(bob).used, 8);
    assert_eq!(state.quota_for(bob).limit, Some(10));

    // Admins are exempt: they are who clears space when it fills.
    assert!(put_file(&mut state, owner, chan, "c", b"abcdefghij!").is_ok());
    assert_eq!(state.quota_for(owner).limit, None);

    // Freeing a reference frees the allowance again.
    let hash = blob_hash(b"12345678");
    state.delete_file(bob, &hash, chan).unwrap();
    assert_eq!(state.quota_for(bob).used, 0);
    assert!(put_file(&mut state, bob, chan, "d", b"abcdefgh").is_ok());
}

/// The Drive listing shows a member their own files and the ones shared
/// where they can see them — and nothing else.
#[test]
fn the_file_listing_respects_who_may_see_what() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let public = state.default_channel();

    put_file(&mut state, bob, public, "shared.txt", b"pub").unwrap();
    // A DM between owner and bob.
    put_file_dm(&mut state, owner, bob, "dm.txt", b"dm").unwrap();
    // A private channel bob is not in.
    let secret = new_channel(&mut state, owner, "secret", ChannelKind::Private);
    put_file(&mut state, owner, secret, "hidden.txt", b"sec").unwrap();

    let listing = state.files_for(bob);
    let names: Vec<&str> = listing.iter().map(|f| f.name.as_str()).collect();
    assert!(names.contains(&"shared.txt"));
    assert!(names.contains(&"dm.txt"), "his own DM thread");
    assert!(
        !names.contains(&"hidden.txt"),
        "a private channel he is not in"
    );

    // He may delete only what he uploaded.
    let shared = listing.iter().find(|f| f.name == "shared.txt").unwrap();
    assert!(shared.can_delete);
    assert_eq!(shared.uploader_name, "bob");
    let dm = listing.iter().find(|f| f.name == "dm.txt").unwrap();
    assert!(!dm.can_delete, "the owner uploaded it");
    assert!(dm.is_dm);
}

/// Governance actions are recorded, and the log is admin-only: it says who
/// did what to whom, which is not an ordinary member's to enumerate.
#[test]
fn governance_actions_are_audited_and_the_log_is_admin_only() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();

    state.set_role(owner, bob, Role::Admin).unwrap();
    state
        .create_channel_of_kind(owner, "news", ChannelKind::Announce, vec![])
        .unwrap();

    let log = state.audit_log(owner, 50).unwrap();
    assert!(log.len() >= 2);
    // Newest first.
    assert_eq!(log[0].action, "channel.create");
    assert_eq!(log[1].action, "role.set");
    assert_eq!(log[1].actor_name, "owner");
    assert!(log[1].detail.contains("bob"));

    // Bob is an admin now, so he may read it too.
    assert!(state.audit_log(bob, 50).is_ok());
    state.set_role(owner, bob, Role::Member).unwrap();
    assert!(state.audit_log(bob, 50).is_err());
}

/// A community that predates roles reloads with nobody able to administer it.
/// It used to hand ownership to whichever member had the lowest id — a random
/// member, permanently (SRV-20). Now it waits for the operator: a claim token
/// is issued, and nobody is promoted until it is used.
#[test]
fn an_upgraded_server_with_no_admin_waits_for_the_operator_to_claim_it() {
    let dir = tempfile::tempdir().unwrap();
    let (alice, bob);
    {
        let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
        alice = s.join("alice", None, Some("fp-alice".into())).unwrap();
        bob = s.join("bob", None, None).unwrap();
        assert!(!s.members.values().any(|m| m.role.is_admin()));
    }

    let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
    assert!(!s.has_owner(), "nobody is promoted by accident");
    let token = s
        .owner_claim_token()
        .expect("a claim is issued")
        .to_string();
    // The operator is an existing member: claiming promotes them in place.
    assert_eq!(
        s.join("alice", Some(&token), Some("fp-alice".into())),
        Ok(alice)
    );
    assert_eq!(s.role_of(alice), Role::Owner);
    assert_eq!(s.role_of(bob), Role::Member);

    // It persists, and a restart issues no new token.
    let again = PartyState::load("Srv", None, dir.path()).unwrap();
    assert_eq!(again.role_of(alice), Role::Owner);
    assert_eq!(again.owner_claim_token(), None);
}

/// `--owner <fingerprint>`: the configured identity becomes the Owner when it
/// joins, no token is issued, and nobody else is promoted by joining first.
#[test]
fn a_configured_owner_fingerprint_owns_the_community() {
    let mut state = PartyState::new("Srv", None);
    state.set_owner_fingerprint(Some("  AB12CD  ".into()));
    assert_eq!(state.owner_claim_token(), None, "no claim is needed");
    let first = state.join("first", None, Some("ffff".into())).unwrap();
    assert_eq!(state.role_of(first), Role::Member);
    let op = state.join("op", None, Some("ab12cd".into())).unwrap();
    assert_eq!(state.role_of(op), Role::Owner, "matched canonically");
}

/// The operator's recovery path: configuring their fingerprint on a community
/// whose ownership went to someone else moves the seat to them and leaves the
/// previous owner an admin, which the new owner may then demote.
#[test]
fn configuring_an_owner_recovers_a_squatted_community() {
    let dir = tempfile::tempdir().unwrap();
    let (squatter, op);
    {
        let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
        squatter = join_owner(&mut s, "squatter");
        op = s.join("op", None, Some("0a0a".into())).unwrap();
        assert_eq!(s.role_of(op), Role::Member);
    }
    let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
    s.set_owner_fingerprint(Some("0A0A".into()));
    assert_eq!(s.role_of(op), Role::Owner);
    assert_eq!(s.role_of(squatter), Role::Admin, "exactly one owner");
    assert!(s.set_role(op, squatter, Role::Member).is_ok());
    let log = s.audit_log(op, 10).unwrap();
    assert!(log.iter().any(|e| e.action == "role.configured"));
    assert!(log.iter().any(|e| e.action == "role.owner_moved"));
}

/// The same content shared twice in one place is two shares, and both have
/// to survive a restart — otherwise the blob's reference count outlives the
/// references, and the last visible one cannot release it.
#[test]
fn repeated_shares_of_one_file_survive_a_reload_individually() {
    let dir = tempfile::tempdir().unwrap();
    let (owner, channel, hash);
    {
        let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
        owner = join_owner(&mut s, "owner");
        channel = s.default_channel();
        hash = put_file_hash(&mut s, owner, channel, "twice.txt", b"same bytes");
        put_file(&mut s, owner, channel, "twice.txt", b"same bytes").unwrap();
        assert_eq!(s.blobs[&hash].refcount, 2);
        assert_eq!(s.file_refs.len(), 2);
    }

    let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
    assert_eq!(s.file_refs.len(), 2, "both shares came back");
    assert_eq!(s.blobs[&hash].refcount, 2);

    // Releasing them one at a time reclaims the bytes exactly once.
    s.delete_file(owner, &hash, channel).unwrap();
    assert!(
        s.blob_bytes(&hash).is_some(),
        "one reference still holds it"
    );
    s.delete_file(owner, &hash, channel).unwrap();
    assert!(!s.blobs.contains_key(&hash));
    assert!(!dir.path().join(BLOB_DIR).join(&hash).exists());
}

/// Roles, channel kinds, private membership, file provenance and the audit
/// log all have to survive a restart, or the server forgets who runs it.
#[test]
fn governance_state_survives_a_reload() {
    let dir = tempfile::tempdir().unwrap();
    let (owner, bob, private_id, hash);
    {
        let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
        owner = join_owner(&mut s, "owner");
        bob = s.join("bob", None, None).unwrap();
        s.set_role(owner, bob, Role::Admin).unwrap();
        private_id = s
            .create_channel_of_kind(owner, "secret", ChannelKind::Private, vec![bob])
            .unwrap()
            .id;
        hash = put_file_hash(&mut s, owner, private_id, "p.txt", b"private bytes");
    }

    let s = PartyState::load("Srv", None, dir.path()).unwrap();
    assert_eq!(s.role_of(owner), Role::Owner);
    assert_eq!(s.role_of(bob), Role::Admin);
    let chan = s
        .channels()
        .into_iter()
        .find(|c| c.id == private_id)
        .unwrap();
    assert_eq!(chan.kind, ChannelKind::Private);
    assert!(chan.members.contains(&bob));
    assert!(chan.members.contains(&owner));
    // Provenance came back with it, so the Drive panel and quotas still work.
    let files = s.files_for(owner);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].uploader, owner);
    assert_eq!(files[0].location_name, "#secret");
    assert_eq!(s.quota_for(owner).used, 13);
    assert!(s.blob_bytes_for(bob, &hash).is_some());
    assert!(!s.audit_log(owner, 50).unwrap().is_empty());
}

/// Deleting a channel has to release the files shared in it, or their bytes
/// are stranded with nothing holding a count and nothing able to reach them.
#[test]
fn deleting_a_channel_reclaims_the_files_shared_in_it() {
    let (dir, mut state) = disk_state();
    let owner = join_owner(&mut state, "owner");
    let extra = new_channel(&mut state, owner, "temp", ChannelKind::Public);
    let hash = put_file_hash(&mut state, owner, extra, "t.txt", b"temp");

    state.delete_channel(owner, extra).unwrap();
    assert!(!state.blobs.contains_key(&hash));
    assert!(!dir.path().join(BLOB_DIR).join(&hash).exists());
    assert!(state.files_for(owner).is_empty());
    assert_eq!(state.quota_for(owner).used, 0);

    // The last channel cannot go: `default_channel` needs one to exist.
    let last = state.default_channel();
    assert!(state.delete_channel(owner, last).is_err());
}

/// A file too large to fit in one frame goes up in chunks and comes back
/// down the same way, and the result is indistinguishable from an inline
/// upload once it lands.
#[test]
fn a_chunked_upload_round_trips_and_posts_a_file_message() {
    let (_dir, mut state) = disk_state();
    let owner = join_owner(&mut state, "owner");
    let channel = state.default_channel();

    // Deliberately not a multiple of the chunk size, so the last chunk is
    // short — the case an off-by-one gets wrong.
    let payload: Vec<u8> = (0..(PARTY_CHUNK_BYTES * 2 + 77))
        .map(|i| (i % 251) as u8)
        .collect();

    let target = UploadTarget::Channel(channel);
    let upload = start(&mut state, owner, "big.bin", payload.len() as u64, target).unwrap();
    for chunk in payload.chunks(PARTY_CHUNK_BYTES) {
        state.upload_chunk(owner, upload, chunk).unwrap();
    }
    let (env, target) = state.finish_upload(owner, upload).unwrap();
    assert_eq!(target, UploadTarget::Channel(channel));
    let meta = file_payload(&env);
    assert_eq!(meta.size, payload.len() as u64);
    assert_eq!(meta.hash, blob_hash(&payload));

    // It is a normal file message in the channel, and a normal blob.
    assert_eq!(state.history_since(owner, channel, 0).len(), 1);
    assert_eq!(
        state.blob_bytes_for(owner, &meta.hash),
        Some(payload.clone())
    );

    // And it comes back down in order, in chunks, with the total attached.
    let got = download_chunked(&state, owner, &meta.hash, payload.len());
    assert_eq!(got, payload);
}

/// The declared size is the contract: a client that sends more than it said
/// it would is cut off rather than allowed to grow the server's memory.
#[test]
fn an_upload_that_exceeds_its_declared_size_is_dropped() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let channel = state.default_channel();
    let upload = spool(
        &mut state,
        owner,
        "x.bin",
        b"abcd",
        UploadTarget::Channel(channel),
    );
    assert!(state.upload_chunk(owner, upload, b"more").is_err());
    // The upload is gone, so finishing it fails too.
    assert!(state.finish_upload(owner, upload).is_err());
}

/// Everything checkable is checked before a byte moves — otherwise the
/// server spools a hundred megabytes and only then says no.
/// SRV-07: each chunked upload was checked against the member's allowance on
/// its own, while its bytes sit in RAM until it finishes — four 100 MiB
/// uploads each passed a 128 MiB allowance, and nothing bounded the total
/// across members. What a member already has in flight counts against them,
/// and the server bounds what all uploads together may hold.
#[test]
fn uploads_in_flight_count_against_the_allowance_and_a_server_budget() {
    let mut state = PartyState::new("Srv", None);
    let _owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let carol = state.join("carol", None, None).unwrap();
    let channel = state.default_channel();
    let octet = || "application/octet-stream".to_string();
    let start = |state: &mut PartyState, who, size| {
        state.start_upload(
            who,
            "f".into(),
            octet(),
            size,
            UploadTarget::Channel(channel),
        )
    };

    state.set_max_member_blob_bytes(150);
    start(&mut state, bob, 100).expect("the first fits");
    let err = start(&mut state, bob, 100).unwrap_err();
    assert!(
        err.contains("allowance"),
        "a second 100 passed a 150 allowance: {err}"
    );

    // Across members: the in-flight budget.
    state.set_max_member_blob_bytes(MAX_MEMBER_BLOB_BYTES);
    state.set_max_upload_spool_bytes(250);
    start(&mut state, carol, 100).expect("still room");
    let err = start(&mut state, carol, 100).unwrap_err();
    assert!(
        err.contains("busy"),
        "past the server's in-flight budget: {err}"
    );
}

#[test]
fn uploads_are_refused_up_front_on_size_quota_and_permission() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let target = UploadTarget::Channel(state.default_channel());

    // Past the server's hard ceiling.
    assert!(start(&mut state, bob, "huge", MAX_PARTY_FILE_BYTES + 1, target).is_err());
    // Empty.
    assert!(start(&mut state, bob, "e", 0, target).is_err());
    // Past the member's allowance.
    state.set_max_member_blob_bytes(1024);
    let err = start(&mut state, bob, "big", 4096, target).unwrap_err();
    assert!(err.contains("allowance"), "got: {err}");
    state.set_max_member_blob_bytes(MAX_MEMBER_BLOB_BYTES);
    // (Too many at once: `the_upload_cap_counts_what_the_server_is_holding`.)
    // A channel they may not post to.
    let locked = new_channel(&mut state, owner, "locked", ChannelKind::Locked);
    assert!(start(&mut state, bob, "l", 16, UploadTarget::Channel(locked)).is_err());
    // A guest cannot upload at all, DM included.
    state.set_role(owner, bob, Role::Guest).unwrap();
    assert!(start(&mut state, bob, "g", 16, UploadTarget::Dm(owner)).is_err());
}

/// One member's upload id must be useless to anyone else, and a disconnect
/// must not leave the spool pinned for the life of the process.
#[test]
fn uploads_are_owned_by_their_uploader_and_cleaned_up() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let channel = state.default_channel();
    let upload = start(&mut state, bob, "x", 8, UploadTarget::Channel(channel)).unwrap();

    // Someone else's id gets the same answer as a made-up one.
    assert!(state.upload_chunk(owner, upload, b"abcd").is_err());
    assert!(state.finish_upload(owner, upload).is_err());
    state.cancel_upload(owner, upload);
    assert!(
        state.upload_chunk(bob, upload, b"abcd").is_ok(),
        "still bob's"
    );

    // Bob's connection goes away.
    state.cancel_uploads_for(bob);
    assert!(state.upload_chunk(bob, upload, b"abcd").is_err());
}

/// An upload finished short must not leave its spool behind (each round used
/// to leak up to `MAX_PARTY_FILE_BYTES` while the concurrency cap read zero),
/// nor store a truncated file under a hash that claims to be the whole thing.
#[test]
fn an_upload_finished_short_does_not_leak_its_spool() {
    let mut state = PartyState::new("Srv", None);
    let _owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let channel = state.default_channel();

    for _ in 0..(MAX_CONCURRENT_UPLOADS * 3) {
        let upload = start(&mut state, bob, "x", 64, UploadTarget::Channel(channel))
            .expect("the cap must not be reached by abandoned uploads");
        state.upload_chunk(bob, upload, &[0u8; 32]).unwrap();

        let err = state.finish_upload(bob, upload).unwrap_err();
        assert!(err.contains("incomplete"), "got: {err}");

        assert_eq!(
            state.staged_upload_bytes(),
            0,
            "the spool survived a short finish"
        );
        assert_eq!(
            state.uploads_in_flight(bob),
            0,
            "the abandoned upload still counts against the cap"
        );
    }
}

/// The concurrency cap is enforced against the spools the server holds, not
/// against a number a caller passes in. Nothing a connection forgets can
/// buy a member more of them.
#[test]
fn the_upload_cap_counts_what_the_server_is_holding() {
    let mut state = PartyState::new("Srv", None);
    let bob = state.join("bob", None, None).unwrap();
    let target = UploadTarget::Channel(state.default_channel());

    let opened: Vec<Uuid> = (0..MAX_CONCURRENT_UPLOADS)
        .map(|i| start(&mut state, bob, format!("f{i}"), 16, target).expect("under the cap"))
        .collect();
    assert_eq!(state.uploads_in_flight(bob), MAX_CONCURRENT_UPLOADS);
    let err = start(&mut state, bob, "one-too-many", 16, target).unwrap_err();
    assert!(err.contains("in progress"), "got: {err}");

    // Cancelling one frees exactly one slot.
    state.cancel_upload(bob, opened[0]);
    assert_eq!(state.uploads_in_flight(bob), MAX_CONCURRENT_UPLOADS - 1);
    assert!(start(&mut state, bob, "now-there-is-room", 16, target).is_ok());
}

/// A chunked download reads one chunk, not the whole file — with the same
/// bytes, reported total and behaviour past the end.
#[test]
fn a_chunked_read_returns_the_same_bytes_from_disk_as_from_memory() {
    let (_dir, mut state) = disk_state();
    let owner = join_owner(&mut state, "owner");
    let channel = state.default_channel();

    // Two and a bit chunks, so offsets land mid-file and at the tail.
    let payload: Vec<u8> = (0..(PARTY_CHUNK_BYTES * 2 + 1234))
        .map(|i| (i % 251) as u8)
        .collect();
    let hash = put_file_hash(&mut state, owner, channel, "big.bin", payload.clone());

    let reassembled = download_chunked(&state, owner, &hash, payload.len());
    assert_eq!(reassembled, payload, "the file did not round-trip");

    // Past the end is an empty chunk and the real total, not an error.
    let (tail, total) = state
        .blob_chunk_for(owner, &hash, payload.len() as u64 + 99)
        .unwrap();
    assert!(tail.is_empty());
    assert_eq!(total, payload.len() as u64);

    // Access is still decided before any byte is read.
    let mallory = state.join("mallory", None, None).unwrap();
    state.set_role(owner, mallory, Role::Guest).unwrap();
    let private = new_channel(&mut state, owner, "private", ChannelKind::Private);
    let secret_hash = put_file_hash(&mut state, owner, private, "secret.bin", b"secret");
    assert!(
        state.blob_chunk_for(mallory, &secret_hash, 0).is_none(),
        "a chunked read must not bypass the access check"
    );
}

/// Peak disk is bounded by the storage ceiling: phase 1 reserves, so uploads
/// cannot all stage past it before phase 3 re-checks.
#[test]
fn staged_uploads_are_counted_against_the_storage_ceiling() {
    let (_dir, mut state) = disk_state();
    let _owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let target = UploadTarget::Channel(state.default_channel());
    // Room for two of these and no more.
    state.set_max_blob_bytes(200);
    state.set_max_member_blob_bytes(1_000_000);

    let mut staged = Vec::new();
    for i in 0..2 {
        let upload = spool(&mut state, bob, format!("f{i}"), &[b'x'; 100], target);
        staged.push(state.begin_upload(bob, upload).expect("within the ceiling"));
    }

    // Nothing is stored yet — every byte of that is a reservation — and the
    // third upload is refused *before* it is written, not after.
    assert_eq!(state.blobs.len(), 0, "nothing has been committed yet");
    let upload = spool(&mut state, bob, "third", &[b'z'; 100], target);
    let err = state
        .begin_upload(bob, upload)
        .expect_err("the ceiling is already spoken for");
    assert!(err.contains("storage is full"), "got: {err}");

    // Giving one back frees exactly its reservation. (A refused finish
    // consumes its spool — see `begin_upload` — so this needs a fresh one.)
    let first = staged.remove(0);
    state.discard_upload(first);
    let upload = spool(&mut state, bob, "fourth", &[b'w'; 100], target);
    assert!(
        state.begin_upload(bob, upload).is_ok(),
        "discarding a staged upload must release its claim"
    );
}

/// A deduplicated re-upload still succeeds at a full ceiling — on the
/// **chunked** path too (the hash accumulates as chunks arrive).
#[test]
fn a_deduplicated_chunked_reupload_succeeds_at_a_full_ceiling() {
    let (_dir, mut state) = disk_state();
    let _owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let target = UploadTarget::Channel(state.default_channel());
    let payload = [7u8; 200];

    let upload_it = |state: &mut PartyState, name: &str| -> Result<(), String> {
        let upload = start(state, bob, name, payload.len() as u64, target)?;
        for chunk in payload.chunks(64) {
            state.upload_chunk(bob, upload, chunk)?;
        }
        state.finish_upload(bob, upload).map(|_| ())
    };

    upload_it(&mut state, "first.bin").expect("room for the first");

    // The store is now exactly full.
    state.set_max_blob_bytes(payload.len() as u64);

    // Distinct content is refused, as it must be.
    let upload = spool(&mut state, bob, "other.bin", b"distinct", target);
    let err = state.finish_upload(bob, upload).unwrap_err();
    assert!(err.contains("storage is full"), "got: {err}");

    // The same content again adds no bytes, so it is still allowed.
    upload_it(&mut state, "same-again.bin")
        .expect("a chunked re-upload of stored content adds no bytes");
    assert_eq!(state.blobs.len(), 1, "dedupe stored a second copy");
}

/// A member whose connection dies between phase 1 and phase 3 must not
/// leave a claim on storage that nothing releases.
#[test]
fn a_disconnect_releases_a_staged_upload_s_claim() {
    let (_dir, mut state) = disk_state();
    let bob = state.join("bob", None, None).unwrap();
    let target = UploadTarget::Channel(state.default_channel());
    state.set_max_blob_bytes(150);

    let upload = spool(&mut state, bob, "f", &[b'x'; 100], target);
    let staged = state.begin_upload(bob, upload).unwrap();

    // The connection goes away with the upload mid-flight.
    state.cancel_uploads_for(bob);
    drop(staged);

    let upload = spool(&mut state, bob, "again", &[b'y'; 100], target);
    assert!(
        state.begin_upload(bob, upload).is_ok(),
        "the abandoned upload's claim was never released"
    );
}

/// One member's two devices are two connections, and closing one must not
/// cancel the other's uploads.
#[test]
fn closing_one_device_does_not_cancel_another_s_uploads() {
    let (_dir, mut state) = disk_state();
    let bob = state.join("bob", None, None).unwrap();
    let target = UploadTarget::Channel(state.default_channel());

    let start = |state: &mut PartyState, name: &str| {
        let upload = start(state, bob, name, 8, target).unwrap();
        state.upload_chunk(bob, upload, b"1234").unwrap();
        upload
    };

    let laptop = start(&mut state, "from-laptop.bin");
    let phone = start(&mut state, "from-phone.bin");
    assert_eq!(state.uploads_in_flight(bob), 2);

    // The laptop's connection goes away, carrying only its own id.
    state.cancel_connection_uploads(bob, &[laptop]);

    assert_eq!(
        state.uploads_in_flight(bob),
        1,
        "the phone's upload was cancelled"
    );
    assert!(
        state.upload_chunk(bob, laptop, b"5678").is_err(),
        "the laptop's upload should be gone"
    );
    assert!(
        state.upload_chunk(bob, phone, b"5678").is_ok(),
        "the phone's upload must still be usable"
    );
    // And it can still be completed: 4 + 4 is the 8 bytes it declared.
    assert!(state.finish_upload(bob, phone).is_ok());
}

/// A staged reservation belongs to the connection that made it, so a
/// disconnect releases that one and leaves another device's alone.
#[test]
fn a_disconnect_releases_only_its_own_reservation() {
    let (_dir, mut state) = disk_state();
    let bob = state.join("bob", None, None).unwrap();
    let target = UploadTarget::Channel(state.default_channel());
    state.set_max_blob_bytes(250);

    let stage_one = |state: &mut PartyState, fill: u8| {
        let upload = spool(state, bob, format!("f{fill}.bin"), &[fill; 100], target);
        (upload, state.begin_upload(bob, upload).unwrap())
    };

    let (laptop_id, laptop) = stage_one(&mut state, b'a');
    let (_phone_id, mut phone) = stage_one(&mut state, b'b');
    phone.write_staging().unwrap();

    // 200 of 250 reserved: a third 100-byte upload has no room.
    let upload = spool(&mut state, bob, "third.bin", &[b'c'; 100], target);
    assert!(state.begin_upload(bob, upload).is_err());

    // The laptop disconnects mid-stage. Its reservation goes; the phone's
    // does not.
    drop(laptop);
    state.cancel_connection_uploads(bob, &[laptop_id]);

    let upload = spool(&mut state, bob, "fourth.bin", &[b'd'; 100], target);
    assert!(
        state.begin_upload(bob, upload).is_ok(),
        "the laptop's reservation was not released"
    );

    // The phone's upload is untouched and still commits.
    assert!(state.commit_upload(phone).is_ok());
}

/// Two members uploading identical content must not be able to delete each
/// other's bytes (staging is per upload, never per content hash).
#[test]
fn identical_concurrent_uploads_do_not_delete_each_other() {
    let (_dir, mut state) = disk_state();
    // The first joiner is the Owner and cannot be demoted, so the two
    // uploaders are ordinary members joining after them.
    let owner = join_owner(&mut state, "owner");
    let alice = state.join("alice", None, None).unwrap();
    let bob = state.join("bob", None, None).unwrap();
    let target = UploadTarget::Channel(state.default_channel());
    let payload = b"a forwarded image".to_vec();

    // Both stage the same bytes, both written to disk, neither committed.
    let alice_staged = staged(&mut state, alice, "same.bin", &payload, target);
    let bob_staged = staged(&mut state, bob, "same.bin", &payload, target);

    // Alice's commit fails on the far side of the write — she was demoted
    // while her bytes were going down.
    state.set_role(owner, alice, Role::Guest).unwrap();
    assert!(
        state.commit_upload(alice_staged).is_err(),
        "a guest may not post"
    );

    // Bob's commit must still produce a file that downloads.
    let (env, _) = state.commit_upload(bob_staged).expect("bob may still post");
    let hash = file_payload(&env).hash.clone();
    assert_eq!(
        state.blob_bytes_for(bob, &hash),
        Some(payload),
        "the surviving upload's bytes were deleted by the failed one"
    );
}

/// The staging directory does not accumulate files.
#[test]
fn a_discarded_upload_leaves_no_file_behind() {
    let (dir, mut state) = disk_state();
    let bob = state.join("bob", None, None).unwrap();
    let target = UploadTarget::Channel(state.default_channel());

    for _ in 0..3 {
        let pending = staged(&mut state, bob, "f", b"12345678", target);
        state.discard_upload(pending);
    }

    let leftovers = staging_leftovers(&dir.path().join("blobs"));
    assert!(
        leftovers.is_empty(),
        "staging files left behind: {leftovers:?}"
    );
}

/// A crash leaves staging files nothing else will ever remove, so the next
/// start sweeps them.
#[test]
fn startup_sweeps_staging_files_a_crash_left_behind() {
    let dir = tempfile::tempdir().unwrap();
    {
        let _state = PartyState::load("Srv", None, dir.path()).unwrap();
    }
    let blobs = dir.path().join("blobs");
    std::fs::write(blobs.join("staging_orphan-one"), b"partial").unwrap();
    std::fs::write(blobs.join("staging_orphan-two"), b"partial").unwrap();
    // A real blob, which must survive: its name is a content hash and no
    // hash starts with the staging prefix.
    let keep = blobs.join("abc123");
    std::fs::write(&keep, b"real").unwrap();

    let _state = PartyState::load("Srv", None, dir.path()).unwrap();

    assert!(keep.exists(), "the sweep removed a real blob");
    let leftovers = staging_leftovers(&blobs);
    assert!(leftovers.is_empty(), "sweep missed: {leftovers:?}");
}

/// Permission is re-checked on the far side of the write, not only before it:
/// the uploader may be demoted, or the channel deleted, while the lock is free.
#[test]
fn permission_lost_during_the_write_refuses_the_commit() {
    let (dir, mut state) = disk_state();
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let carol = state.join("carol", None, None).unwrap();
    let channel = state.default_channel();

    // (a) The uploader is demoted to a read-only role mid-DM-upload.
    let pending = staged(
        &mut state,
        bob,
        "for-carol.bin",
        b"abcd",
        UploadTarget::Dm(carol),
    );
    state.set_role(owner, bob, Role::Guest).unwrap();

    let err = state
        .commit_upload(pending)
        .expect_err("a guest may not send a DM");
    assert!(err.contains("read-only"), "got: {err}");
    assert!(
        state
            .dm_history(messenger_core::party::dm_thread_id(bob, carol), 0)
            .is_empty(),
        "the message was appended despite the refusal"
    );

    // (b) The channel is deleted mid-upload.
    state.set_role(owner, bob, Role::Member).unwrap();
    let doomed = new_channel(&mut state, owner, "doomed", ChannelKind::Public);
    let pending = staged(
        &mut state,
        bob,
        "f.bin",
        b"efgh",
        UploadTarget::Channel(doomed),
    );
    state.delete_channel(owner, doomed).unwrap();

    assert!(
        state.commit_upload(pending).is_err(),
        "a deleted channel still accepted a file"
    );

    // And nothing of either attempt is left on disk.
    let leftovers = staging_leftovers(&dir.path().join("blobs"));
    assert!(
        leftovers.is_empty(),
        "staging files left behind: {leftovers:?}"
    );

    // A permitted upload still works, so this is not just refusing everything.
    let pending = staged(
        &mut state,
        bob,
        "ok.bin",
        b"ijkl",
        UploadTarget::Channel(channel),
    );
    assert!(state.commit_upload(pending).is_ok());
}

/// Someone else's failed `FinishUpload` must not discard your spool. The
/// "no such upload" answer is deliberately the same for a stranger's id and
/// a made-up one, and it must stay just as inert.
#[test]
fn a_strangers_finish_does_not_drop_your_upload() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let channel = state.default_channel();

    let upload = start(&mut state, bob, "x", 8, UploadTarget::Channel(channel)).unwrap();
    state.upload_chunk(bob, upload, b"abcd").unwrap();

    assert!(state.finish_upload(owner, upload).is_err());
    assert_eq!(state.uploads_in_flight(bob), 1, "bob's upload was dropped");
    assert!(state.upload_chunk(bob, upload, b"efgh").is_ok());
    assert!(state.finish_upload(bob, upload).is_ok());
}

/// The rights are separate on purpose: seeing that a file exists is not the
/// same as being able to fetch it.
#[test]
fn view_and_download_are_separate_rights() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let chan = state.default_channel();
    let hash = put_file_hash(&mut state, owner, chan, "d.txt", b"bytes");

    // The default: bob can see it and fetch it.
    assert_eq!(state.files_for(bob).len(), 1);
    assert!(state.blob_bytes_for(bob, &hash).is_some());

    // Downgrade to view-only, for everyone.
    state
        .set_file_permissions(
            owner,
            &hash,
            chan,
            None,
            FilePermissions {
                view: true,
                ..FilePermissions::none()
            },
        )
        .unwrap();
    assert_eq!(state.files_for(bob).len(), 1, "he can still see it");
    assert!(
        state.blob_bytes_for(bob, &hash).is_none(),
        "but not fetch it"
    );

    // Take view away too and it disappears from his listing entirely.
    state
        .set_file_permissions(owner, &hash, chan, None, FilePermissions::none())
        .unwrap();
    assert!(state.files_for(bob).is_empty());
    // The uploader is unaffected by the grant they handed out.
    assert!(state.blob_bytes_for(owner, &hash).is_some());
}

/// A per-member grant overrides the default for that member and nobody else.
#[test]
fn a_member_grant_overrides_the_default() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let carol = state.join("carol", None, None).unwrap();
    let chan = state.default_channel();
    let hash = put_file_hash(&mut state, owner, chan, "d.txt", b"bytes");

    state
        .set_file_permissions(owner, &hash, chan, None, FilePermissions::none())
        .unwrap();
    state
        .set_file_permissions(
            owner,
            &hash,
            chan,
            Some(bob),
            FilePermissions {
                delete: false,
                ..FilePermissions::all()
            },
        )
        .unwrap();

    assert!(
        state.blob_bytes_for(bob, &hash).is_some(),
        "bob was granted"
    );
    assert!(
        state.blob_bytes_for(carol, &hash).is_none(),
        "carol still has the default, which is nothing"
    );
}

/// You can only hand out rights you hold — otherwise a grant is a way to
/// mint authority rather than pass it on.
#[test]
fn a_grant_cannot_exceed_what_the_granter_holds() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let carol = state.join("carol", None, None).unwrap();
    let chan = state.default_channel();

    // Bob shares a file, so he is its uploader and holds everything.
    let hash = put_file_hash(&mut state, bob, chan, "b.txt", b"bobs");
    assert!(state
        .set_file_permissions(bob, &hash, chan, Some(carol), FilePermissions::all())
        .is_ok());

    // Carol holds everything now, but she is not the uploader and not an
    // admin, so she may not rewrite who else may do what.
    let err = state
        .set_file_permissions(carol, &hash, chan, Some(owner), FilePermissions::all())
        .unwrap_err();
    assert!(err.contains("only the member who shared"), "got: {err}");
}

/// Re-sharing spends a reference on content the server already holds, and
/// the new share starts at the default rather than inheriting the sharer's
/// authority over it.
#[test]
fn sharing_a_file_elsewhere_costs_a_reference_not_a_copy() {
    let (_dir, mut state) = disk_state();
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let first = state.default_channel();
    let second = new_channel(&mut state, owner, "second", ChannelKind::Public);

    let hash = put_file_hash(&mut state, owner, first, "d.txt", b"shared");

    // Bob has only the default grant, which does not include share.
    let err = state
        .share_file(bob, &hash, first, UploadTarget::Channel(second))
        .unwrap_err();
    assert!(err.contains("permission to share"), "got: {err}");

    // Granted, he can — and it is a reference, not a second upload.
    state
        .set_file_permissions(
            owner,
            &hash,
            first,
            Some(bob),
            FilePermissions {
                delete: false,
                ..FilePermissions::all()
            },
        )
        .unwrap();
    let shared = state
        .share_file(bob, &hash, first, UploadTarget::Channel(second))
        .unwrap();
    assert_eq!(file_payload(&shared).hash, hash);
    assert_eq!(state.blobs[&hash].refcount, 2, "one blob, two references");
    assert_eq!(
        state.blob_bytes(&hash),
        Some(b"shared".to_vec()),
        "the bytes were never moved again"
    );

    // The new share starts at the default: bob passed on the file, not his
    // own right to spread it further.
    let there = state
        .file_refs
        .iter()
        .find(|r| r.location == second)
        .unwrap();
    assert_eq!(there.default_perms, FilePermissions::default());
    assert_eq!(there.uploader, bob, "he is who put it there");

    // Sharing it into the same place twice is refused rather than
    // silently inflating the reference count.
    assert!(state
        .share_file(bob, &hash, first, UploadTarget::Channel(second))
        .is_err());

    // Deleting one reference leaves the other holding the bytes.
    state.delete_file(bob, &hash, second).unwrap();
    assert_eq!(state.blobs[&hash].refcount, 1);
    assert!(state.blob_bytes(&hash).is_some());
}

/// A guest is read-only everywhere, and that outranks any grant — otherwise
/// this would be the one place a guest could write.
#[test]
fn a_grant_cannot_give_a_guest_write_rights() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let chan = state.default_channel();
    let hash = put_file_hash(&mut state, owner, chan, "d.txt", b"bytes");

    state
        .set_file_permissions(owner, &hash, chan, Some(bob), FilePermissions::all())
        .unwrap();
    state.set_role(owner, bob, Role::Guest).unwrap();

    // He kept view and download, and lost the two that are writes.
    let listing = state.files_for(bob);
    assert_eq!(listing.len(), 1);
    assert!(listing[0].perms.view && listing[0].perms.download);
    assert!(!listing[0].perms.delete && !listing[0].perms.share);
    assert!(state.delete_file(bob, &hash, chan).is_err());
}

/// Permissions have to survive a restart, or a grant quietly evaporates.
#[test]
fn file_permissions_survive_a_reload() {
    let dir = tempfile::tempdir().unwrap();
    let (owner, bob, chan, hash);
    {
        let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
        owner = join_owner(&mut s, "owner");
        bob = s.join("bob", None, None).unwrap();
        chan = s.default_channel();
        hash = put_file_hash(&mut s, owner, chan, "d.txt", b"bytes");
        s.set_file_permissions(owner, &hash, chan, None, FilePermissions::none())
            .unwrap();
        s.set_file_permissions(
            owner,
            &hash,
            chan,
            Some(bob),
            FilePermissions {
                share: false,
                ..FilePermissions::all()
            },
        )
        .unwrap();
    }

    let s = PartyState::load("Srv", None, dir.path()).unwrap();
    let r = s.file_refs.iter().find(|r| r.hash == hash).unwrap();
    assert_eq!(r.default_perms, FilePermissions::none());
    assert!(r.grants.get(&bob).copied().unwrap().delete);
    assert!(s.blob_bytes_for(bob, &hash).is_some(), "his grant survived");
}

/// Incoherent grants are normalised rather than stored as written:
/// downloading what you cannot see, or sharing what you cannot download, is
/// not a thing to represent.
#[test]
fn grants_are_normalised() {
    let odd = FilePermissions {
        view: false,
        download: true,
        delete: false,
        share: true,
    }
    .normalized();
    assert!(odd.view, "downloading implies seeing");
    assert!(odd.download, "sharing implies downloading");

    assert!(FilePermissions::all().covers(FilePermissions::default()));
    assert!(!FilePermissions::default().covers(FilePermissions::all()));
    assert!(FilePermissions::none().covers(FilePermissions::none()));
}

/// A whole channel in one frame stopped fitting once history grew past
/// `MAX_PACKET_SIZE`, and the send failure dropped the connection. History
/// is paged instead.
#[test]
fn history_is_paged_so_a_reply_always_fits_in_one_frame() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let chan = state.default_channel();
    for i in 0..(MAX_HISTORY_BATCH + 25) {
        state.post_message(alice, chan, format!("m{i}")).unwrap();
    }

    let first = state.history_since(alice, chan, 0);
    assert_eq!(first.len(), MAX_HISTORY_BATCH, "the batch is capped");
    assert_eq!(first[0].seq, 1);

    // Paging with the last seq seen returns the remainder.
    let last_seq = first.last().unwrap().seq;
    let second = state.history_since(alice, chan, last_seq);
    assert_eq!(second.len(), 25);
    assert_eq!(second[0].seq, last_seq + 1);

    // And the page after the end is empty, which is how a client stops.
    let done = state.history_since(alice, chan, second.last().unwrap().seq);
    assert!(done.is_empty());
}

#[test]
fn dm_history_is_paged_too() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let bob = state.join("bob", None, None).unwrap();
    for i in 0..(MAX_HISTORY_BATCH + 5) {
        state.post_dm(alice, bob, format!("m{i}")).unwrap();
    }
    let thread = messenger_core::party::dm_thread_id(alice, bob);
    assert_eq!(state.dm_history(thread, 0).len(), MAX_HISTORY_BATCH);
    assert_eq!(state.dm_history(thread, MAX_HISTORY_BATCH as u64).len(), 5);
}

/// Channel creation is open to every member with no admin role, so the cap
/// is the only thing bounding server state.
#[test]
fn channel_creation_is_capped() {
    let mut state = PartyState::new("Open", None);
    // `general` already exists.
    for i in 1..MAX_CHANNELS {
        state
            .create_channel(&format!("chan{i}"))
            .unwrap_or_else(|e| panic!("channel {i} should be allowed: {e}"));
    }
    let err = state
        .create_channel("one-too-many")
        .expect_err("past the cap");
    assert!(err.contains("maximum"), "error should say why: {err}");
    assert_eq!(state.channels.len(), MAX_CHANNELS);
}

/// A per-member channel creation limit, so one member cannot walk the server
/// to [`MAX_CHANNELS`] in a burst.
#[test]
fn a_member_cannot_burst_create_channels() {
    let mut state = PartyState::new("Open", None);
    let _owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let now = Instant::now();

    for i in 0..MAX_CHANNELS_PER_MEMBER {
        create_public_at(&mut state, bob, &format!("bob{i}"), now)
            .unwrap_or_else(|e| panic!("channel {i} is within the allowance: {e}"));
    }
    let err = create_public_at(&mut state, bob, "one-more", now)
        .expect_err("past the per-member allowance");
    assert!(
        err.contains("wait a moment"),
        "the error should say it is temporary: {err}"
    );
    assert_eq!(
        state.channels.len(),
        1 + MAX_CHANNELS_PER_MEMBER,
        "general plus the allowed burst, and nothing more"
    );
}

/// The limit is per member, not per server: one member burning their
/// allowance must not stop everyone else from making a channel.
#[test]
fn the_channel_rate_limit_is_per_member() {
    let mut state = PartyState::new("Open", None);
    let _owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let carol = state.join("carol", None, None).unwrap();
    let now = Instant::now();

    for i in 0..MAX_CHANNELS_PER_MEMBER {
        create_public_at(&mut state, bob, &format!("bob{i}"), now).unwrap();
    }
    assert!(create_public_at(&mut state, bob, "bob-extra", now).is_err());
    assert!(
        create_public_at(&mut state, carol, "carol1", now).is_ok(),
        "an unrelated member must not be caught in someone else's limit"
    );
}

/// It is a rate limit, not a quota — the allowance comes back.
#[test]
fn the_channel_rate_limit_window_slides() {
    let mut state = PartyState::new("Open", None);
    let bob = state.join("bob", None, None).unwrap();
    let now = Instant::now();

    for i in 0..MAX_CHANNELS_PER_MEMBER {
        create_public_at(&mut state, bob, &format!("bob{i}"), now).unwrap();
    }
    assert!(create_public_at(&mut state, bob, "blocked", now).is_err());

    let later = now + CHANNEL_CREATE_WINDOW + Duration::from_secs(1);
    assert!(create_public_at(&mut state, bob, "later", later).is_ok());
}

/// A refused creation must not cost the member part of their allowance —
/// otherwise mistyping a duplicate name five times locks you out of making
/// the channel you were trying to make.
#[test]
fn a_rejected_channel_name_does_not_consume_the_allowance() {
    let mut state = PartyState::new("Open", None);
    let bob = state.join("bob", None, None).unwrap();
    let now = Instant::now();

    for _ in 0..20 {
        assert!(create_public_at(&mut state, bob, "general", now).is_err());
    }
    for i in 0..MAX_CHANNELS_PER_MEMBER {
        create_public_at(&mut state, bob, &format!("bob{i}"), now)
            .unwrap_or_else(|e| panic!("attempt {i} should still be allowed: {e}"));
    }
}

/// A non-member must not be able to read history by guessing a channel id.
#[test]
fn history_requires_membership() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let chan = state.default_channel();
    state.post_message(alice, chan, "hi".into()).unwrap();

    let stranger = Uuid::new_v4();
    assert!(state.history_since(stranger, chan, 0).is_empty());
}

/// Every write used to be its own rollback-journal commit with
/// `synchronous=FULL` — several fsyncs per post, all under the state lock.
#[test]
fn the_database_runs_in_wal_mode_with_normal_sync() {
    let (_dir, s) = disk_state();
    let conn = s.db.as_ref().unwrap();
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode.to_lowercase(), "wal");
    // 1 == NORMAL.
    let sync: i64 = conn
        .query_row("PRAGMA synchronous", [], |r| r.get(0))
        .unwrap();
    assert_eq!(sync, 1);
}

/// A mutation that writes several rows commits them together, and a helper
/// that opens its own transaction still works when called inside one.
#[test]
fn multi_row_mutations_commit_as_one_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let (alice, bob);
    {
        let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
        alice = s.join("alice", None, None).unwrap();
        bob = s.join("bob", None, None).unwrap();
        // A DM writes its thread row and its message; here it runs inside an
        // outer transaction, so the inner one must not try to nest.
        s.with_tx(|s| {
            s.post_dm(alice, bob, "inside".into()).unwrap();
            assert!(!s.db.as_ref().unwrap().is_autocommit());
        });
        assert!(s.db.as_ref().unwrap().is_autocommit(), "committed");
        s.post_dm(alice, bob, "outside".into()).unwrap();
    }
    let s = PartyState::load("Srv", None, dir.path()).unwrap();
    let thread = messenger_core::party::dm_thread_id(alice, bob);
    assert_eq!(s.dm_history(thread, 0).len(), 2);
}

/// SRV-01: a channel full of maximum-size messages must still page in frames
/// that fit (a count-only cap made such pages unsendable), and paging must
/// reach the end.
#[test]
fn a_channel_of_maximum_size_messages_still_pages_in_frames_that_fit() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let chan = state.default_channel();
    let total = MAX_HISTORY_BATCH + 50;
    for i in 0..total {
        let mut text = format!("{i:04}");
        text.push_str(&"x".repeat(MAX_MESSAGE_TEXT_BYTES - text.len()));
        state.post_message(alice, chan, text).unwrap();
    }

    let mut since = 0u64;
    let mut seen = Vec::new();
    let mut pages = 0;
    loop {
        let page = state.history_since(alice, chan, since);
        if page.is_empty() {
            break;
        }
        pages += 1;
        let frame = PartyResponse::History(page.clone()).to_bytes();
        assert!(
            frame.len() <= MAX_PARTY_PAYLOAD_BYTES,
            "page {pages} is {} bytes, over the frame limit",
            frame.len()
        );
        let more = messenger_core::party::history_page_may_continue(&page);
        since = page.last().unwrap().seq;
        seen.extend(page.into_iter().map(|e| e.seq));
        if !more {
            break;
        }
        assert!(pages < 100, "paging must terminate");
    }
    assert!(
        pages > 2,
        "the byte budget, not the count, split this channel"
    );
    assert_eq!(seen, (1..=total as u64).collect::<Vec<_>>());
}

/// The DM thread twin of the test above.
#[test]
fn dm_history_of_maximum_size_messages_fits_in_a_frame() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let bob = state.join("bob", None, None).unwrap();
    for _ in 0..MAX_HISTORY_BATCH {
        state
            .post_dm(alice, bob, "y".repeat(MAX_MESSAGE_TEXT_BYTES))
            .unwrap();
    }
    let thread = messenger_core::party::dm_thread_id(alice, bob);
    let page = state.dm_history(thread, 0);
    assert!(page.len() < MAX_HISTORY_BATCH);
    assert!(PartyResponse::History(page).to_bytes().len() <= MAX_PARTY_PAYLOAD_BYTES);
}

/// One upload whose MIME type sat just under 8 MiB produced a broadcast
/// *larger* than the request that created it, disconnecting every online
/// member, and poisoned every history page that held it. The name and type are
/// bounded on arrival, on both upload paths.
#[test]
fn file_names_and_mime_types_are_bounded_on_upload() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let chan = state.default_channel();
    let huge_mime = format!("text/{}", "a".repeat(1024 * 1024));
    let huge_name = "n".repeat(1024 * 1024);

    let env = state
        .post_file(
            alice,
            chan,
            huge_name.clone(),
            huge_mime.clone(),
            b"x".to_vec(),
        )
        .unwrap();
    let meta = file_payload(&env);
    assert_eq!(meta.mime, FALLBACK_MIME);
    assert!(meta.name.len() <= messenger_core::util::MAX_FILENAME_BYTES);
    assert!(encoded_len(&env) < 1024, "the message stays small");

    // The chunked path takes the same route.
    let upload = state
        .start_upload(alice, huge_name, huge_mime, 1, UploadTarget::Channel(chan))
        .unwrap();
    state.upload_chunk(alice, upload, b"y").unwrap();
    let (env, _) = state.finish_upload(alice, upload).unwrap();
    let meta = file_payload(&env);
    assert_eq!(meta.mime, FALLBACK_MIME);
    assert!(meta.name.len() <= messenger_core::util::MAX_FILENAME_BYTES);

    // And so is the listing built from them.
    for f in state.files_for(alice) {
        assert!(f.mime.len() <= MAX_MIME_BYTES);
    }
}

#[test]
fn mime_types_are_normalised_to_type_and_subtype() {
    assert_eq!(normalize_mime("image/png"), "image/png");
    assert_eq!(normalize_mime(" Text/Plain; charset=utf-8 "), "text/plain");
    assert_eq!(
        normalize_mime("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
    );
    for bad in [
        "",
        "png",
        "/png",
        "image/",
        "image/p ng",
        "a/b/c",
        "image/\u{202e}gnp",
    ] {
        assert_eq!(normalize_mime(bad), FALLBACK_MIME, "{bad:?}");
    }
    assert_eq!(
        normalize_mime(&format!("a/{}", "b".repeat(200))),
        FALLBACK_MIME
    );
}

/// Re-sharing is free, so the number of file references has no natural bound,
/// and `Files` is one frame. The listing keeps the newest that fit.
#[test]
fn the_file_listing_is_capped_to_fit_one_frame() {
    let mut state = PartyState::new("Open", None);
    let alice = state.join("alice", None, None).unwrap();
    let chan = state.default_channel();
    for i in 0..(MAX_FILE_LISTING + 5) {
        put_file(
            &mut state,
            alice,
            chan,
            format!("f{i}.txt"),
            format!("{i}").into_bytes(),
        )
        .unwrap();
    }
    let listing = state.files_for(alice);
    assert_eq!(listing.len(), MAX_FILE_LISTING);
    assert!(PartyResponse::Files(listing.clone()).to_bytes().len() <= MAX_PARTY_PAYLOAD_BYTES);

    // The rest is reachable page by page, with nothing repeated or skipped.
    let (first, next) = state.files_page(alice, 0);
    assert_eq!(first, listing);
    assert_eq!(next, Some(MAX_FILE_LISTING));
    let (rest, next) = state.files_page(alice, MAX_FILE_LISTING);
    assert_eq!(rest.len(), 5);
    assert_eq!(next, None);
    let mut names: Vec<String> = first.iter().chain(&rest).map(|f| f.name.clone()).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), MAX_FILE_LISTING + 5);
    assert_eq!(state.files_page(alice, 10_000), (Vec::new(), None));

    let mut items: Vec<String> = (0..10).map(|i| "z".repeat(100 + i)).collect();
    truncate_listing(&mut items, 100, 3 * 120);
    assert_eq!(items.len(), 3, "the byte budget trims too");
}

/// The directory is one frame, so membership has a ceiling. A returning
/// member is always let back in.
#[test]
fn membership_is_capped_but_returning_members_still_join() {
    let mut state = PartyState::new("Open", None);
    state.set_max_members(2);
    let a = state.join("a", None, Some("fp-a".into())).unwrap();
    state.join("b", None, Some("fp-b".into())).unwrap();
    assert_eq!(
        state.join("c", None, Some("fp-c".into())),
        Err(JoinError::ServerFull)
    );
    assert_eq!(state.join("a", None, Some("fp-a".into())), Ok(a));

    // The ceiling is a cap, not a knob: it cannot be raised past the frame.
    state.set_max_members(usize::MAX);
    assert_eq!(state.max_members, MAX_MEMBERS);
    let directory: Vec<MemberInfo> = (0..MAX_MEMBERS)
        .map(|_| MemberInfo {
            id: Uuid::new_v4(),
            username: "\u{1F600}".repeat(MAX_USERNAME_CHARS),
            online: true,
            role: Role::Member,
        })
        .collect();
    assert!(PartyResponse::Members(directory).to_bytes().len() <= MAX_PARTY_PAYLOAD_BYTES);
}

/// Every channel's private membership travels in the one `Channels` frame.
#[test]
fn a_private_channel_member_list_is_capped_and_deduplicated() {
    let mut state = PartyState::new("Open", None);
    let owner = join_owner(&mut state, "owner");
    let others: Vec<Uuid> = (0..MAX_PRIVATE_CHANNEL_MEMBERS)
        .map(|i| state.join(&format!("m{i}"), None, None).unwrap())
        .collect();
    // `owner` plus every other member is one too many.
    assert!(state
        .create_channel_of_kind(owner, "big", ChannelKind::Private, others.clone())
        .is_err());
    let dupes = vec![others[0], others[0], others[1], owner];
    let info = state
        .create_channel_of_kind(owner, "small", ChannelKind::Private, dupes)
        .unwrap();
    assert_eq!(info.members.len(), 3, "duplicates are dropped");
    assert!(state
        .set_channel_access(owner, info.id, ChannelKind::Private, others)
        .is_err());

    // The worst case the caps allow still fits in a frame.
    let channels: Vec<ChannelInfo> = (0..MAX_CHANNELS)
        .map(|_| ChannelInfo {
            id: Uuid::new_v4(),
            name: "\u{1F600}".repeat(MAX_CHANNEL_NAME_CHARS),
            kind: ChannelKind::Private,
            members: (0..MAX_PRIVATE_CHANNEL_MEMBERS)
                .map(|_| Uuid::new_v4())
                .collect(),
        })
        .collect();
    assert!(PartyResponse::Channels(channels).to_bytes().len() <= MAX_PARTY_PAYLOAD_BYTES);
}

/// A database written before names and types were bounded is repaired on
/// load, so a poisoned community can be joined again without hand-editing it.
#[test]
fn oversized_file_metadata_from_an_older_server_is_repaired_on_load() {
    let env = Envelope {
        tier: TrustTier::Administered,
        sender: Uuid::new_v4(),
        channel: Uuid::new_v4(),
        seq: 1,
        timestamp: 0,
        payload: MessagePayload::File(FileMeta {
            hash: "00".repeat(32),
            name: "n".repeat(100_000),
            size: 1,
            mime: format!("text/{}", "a".repeat(100_000)),
        }),
    };
    let repaired = repair_envelope(env);
    assert!(encoded_len(&repaired) < 1024);
}

/// Collect a thread's whole history by paging, as a client does.
fn page_all(mut fetch: impl FnMut(u64) -> Vec<Envelope>) -> Vec<u64> {
    let mut since = 0;
    let mut seqs = Vec::new();
    loop {
        let page = fetch(since);
        let Some(last) = page.last() else { break };
        since = last.seq;
        seqs.extend(page.iter().map(|e| e.seq));
    }
    seqs
}

/// SRV-06: every message ever posted used to stay in memory for the life of
/// the process and be deserialized at startup, so RSS and restart time grew
/// with the community's whole history. A disk-backed server keeps only each
/// thread's newest envelopes resident and pages older ones from SQLite.
#[test]
fn only_the_newest_history_stays_in_memory_and_older_pages_come_from_disk() {
    let dir = tempfile::tempdir().unwrap();
    let total = RESIDENT_HISTORY + 60;
    let (alice, bob, chan);
    {
        let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
        alice = s.join("alice", None, None).unwrap();
        bob = s.join("bob", None, None).unwrap();
        chan = s.default_channel();
        for i in 0..total {
            s.post_message(alice, chan, format!("c{i}")).unwrap();
            s.post_dm(alice, bob, format!("d{i}")).unwrap();
        }
        assert_eq!(
            s.channel(chan).unwrap().history.resident_len(),
            RESIDENT_HISTORY
        );
        let thread = messenger_core::party::dm_thread_id(alice, bob);
        assert_eq!(
            s.dm_threads[&thread].history.resident_len(),
            RESIDENT_HISTORY
        );

        // Paging from the start reaches back past what memory holds.
        let all: Vec<u64> = (1..=total as u64).collect();
        assert_eq!(page_all(|since| s.history_since(alice, chan, since)), all);
        assert_eq!(page_all(|since| s.dm_history(thread, since)), all);
    }

    // A restart loads only the tail, and numbering carries on from the
    // highest stored seq rather than from how many envelopes are resident.
    let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
    assert_eq!(
        s.channel(chan).unwrap().history.resident_len(),
        RESIDENT_HISTORY
    );
    let next = s.post_message(alice, chan, "after restart".into()).unwrap();
    assert_eq!(next.seq, total as u64 + 1);
    assert_eq!(
        page_all(|since| s.history_since(alice, chan, since)),
        (1..=total as u64 + 1).collect::<Vec<_>>()
    );
    // The page a client opens on ends at the last message.
    let newest = seqs(s.history_since(alice, chan, NEWEST_PAGE));
    let last = total as u64 + 1;
    assert_eq!(newest, (last - 199..=last).collect::<Vec<_>>());
    assert!(s
        .history_since(Uuid::new_v4(), chan, NEWEST_PAGE)
        .is_empty());

    // A page entirely inside the resident tail is served from memory.
    let recent = s.history_since(alice, chan, total as u64 - 3);
    assert_eq!(recent.len(), 4);
}

/// The resident cap is a cache bound, not a retention rule: a small cap still
/// serves every message, and access control still applies to disk pages.
#[test]
fn a_tiny_resident_cap_still_serves_everything_to_those_who_may_read_it() {
    let (_dir, mut s) = disk_state();
    s.set_resident_history(3);
    let alice = s.join("alice", None, None).unwrap();
    let chan = s.default_channel();
    for i in 0..20 {
        s.post_message(alice, chan, format!("m{i}")).unwrap();
    }
    assert_eq!(s.channel(chan).unwrap().history.resident_len(), 3);
    let texts: Vec<String> = s
        .history_since(alice, chan, 0)
        .into_iter()
        .map(|e| match e.payload {
            MessagePayload::Text(t) => t,
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(texts, (0..20).map(|i| format!("m{i}")).collect::<Vec<_>>());
    // A stranger still gets nothing, from memory or disk.
    assert!(s.history_since(Uuid::new_v4(), chan, 0).is_empty());
}

/// One damaged message row used to fail the whole load, so the server would
/// not start at all. It is skipped instead.
#[test]
fn an_undecodable_stored_message_is_skipped_rather_than_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let (alice, chan);
    {
        let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
        alice = s.join("alice", None, None).unwrap();
        chan = s.default_channel();
        s.post_message(alice, chan, "one".into()).unwrap();
        s.post_message(alice, chan, "two".into()).unwrap();
        s.db.as_ref()
            .unwrap()
            .execute(
                "UPDATE messages SET envelope = 'not json' WHERE seq = 1",
                [],
            )
            .unwrap();
    }
    let mut s = PartyState::load("Srv", None, dir.path()).expect("the server still starts");
    assert_eq!(seqs(s.history_since(alice, chan, 0)), vec![2]);
    assert_eq!(s.post_message(alice, chan, "three".into()).unwrap().seq, 3);
}

/// SRV-06: without a retention period everything was kept forever. With one,
/// old messages and file shares go — but each thread keeps its newest message,
/// so numbering continues across a restart instead of reusing seqs clients
/// already hold.
#[test]
fn retention_prunes_old_history_and_files_but_keeps_numbering() {
    let dir = tempfile::tempdir().unwrap();
    let channel;
    let alice;
    {
        let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
        alice = s.join("alice", None, None).unwrap();
        channel = s.default_channel();
        for text in ["one", "two", "three"] {
            s.post_message(alice, channel, text.to_string()).unwrap();
        }
        put_file(&mut s, alice, channel, "notes.txt", b"old notes").unwrap();
        assert_eq!(s.files_for(alice).len(), 1);

        // Nothing happens without a retention period.
        let later = messenger_core::util::current_timestamp_millis() + 3 * 86_400_000;
        assert_eq!(s.prune_expired(later), PruneReport::default());

        s.set_retention(Some(std::time::Duration::from_secs(86_400)));
        let report = s.prune_expired(later);
        // Three texts and the file message are old; the newest (the file
        // message) is kept so the next seq is still known.
        assert_eq!(report.messages, 3);
        assert_eq!(report.files, 1);
        assert!(s.files_for(alice).is_empty());
        assert_eq!(seqs(s.history_since(alice, channel, 0)), vec![4]);
    }
    let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
    assert_eq!(
        seqs(s.history_since(alice, channel, 0)),
        vec![4],
        "pruned rows stay pruned across a restart"
    );
    let next = s.post_message(alice, channel, "five".into()).unwrap();
    assert_eq!(next.seq, 5, "numbering continues, never reusing a seq");
}

/// Retention also applies to a server without a database (in-memory history).
#[test]
fn retention_prunes_in_memory_history_too() {
    let mut s = PartyState::new("Srv", None);
    let alice = s.join("alice", None, None).unwrap();
    let channel = s.default_channel();
    for text in ["a", "b"] {
        s.post_message(alice, channel, text.to_string()).unwrap();
    }
    s.set_retention(Some(std::time::Duration::from_secs(60)));
    let report = s.prune_expired(messenger_core::util::current_timestamp_millis() + 120_000);
    assert_eq!(report.messages, 1);
    assert_eq!(s.history_since(alice, channel, 0).len(), 1);
}

/// SRV-11: the data directory holds every message and DM in plaintext. It is
/// owner-only after a load — including one an older version created open.
#[cfg(unix)]
#[test]
fn the_data_directory_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("party-data");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _state = PartyState::load("Srv", None, &dir).unwrap();
    let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700, "data directory left {mode:o}");
}

/// #213 review: every load ran `set_permissions(data_dir, 0o700)?`, so a
/// data directory the server may write but does not own (a root-owned Docker
/// volume reached through group permissions) answered EPERM and the upgraded
/// server would not start. It is a warning now. `/proc/self` stands in for
/// such a directory: `chmod` on it fails even for root.
#[cfg(target_os = "linux")]
#[test]
fn a_data_directory_that_cannot_be_restricted_is_a_warning_not_a_refusal() {
    assert!(!restrict_data_dir(std::path::Path::new("/proc/self")));
    let dir = tempfile::tempdir().unwrap();
    assert!(restrict_data_dir(dir.path()));
}

/// Review of #213: with QUAL-05 a file message the database refuses is
/// refused — but the upload had already published the blob and recorded its
/// reference, and the commit's transaction commits even when it returns Err.
/// With a full disk the sender was told "try again", the retry was refused as
/// "that file is already shared there", and the bytes were never collected,
/// charging the member's quota for a file nobody holds. A refused file
/// message now leaves no reference and no bytes behind — in memory and in
/// the database — and the retry succeeds. Same for a share.
#[test]
fn a_file_message_the_database_refuses_leaves_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = PartyState::load("Srv", None, dir.path()).unwrap();
    let general = state.default_channel();
    let alice = state.join("alice", None, Some("FP-A".to_string())).unwrap();
    let bob = state.join("bob", None, Some("FP-B".to_string())).unwrap();
    state.set_write_rate_limit(None);
    let refuse = |state: &PartyState| {
        state
            .db
            .as_ref()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER refuse_msg BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT, 'disk full'); END;
                 CREATE TRIGGER refuse_dm BEFORE INSERT ON dm_messages BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
            )
            .unwrap();
    };
    let recover = |state: &PartyState| {
        state
            .db
            .as_ref()
            .unwrap()
            .execute_batch("DROP TRIGGER refuse_msg; DROP TRIGGER refuse_dm;")
            .unwrap();
    };
    let file_ref_rows = |state: &PartyState| -> i64 {
        state
            .db
            .as_ref()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM file_refs", [], |r| r.get(0))
            .unwrap()
    };
    let data = b"minutes of the meeting".to_vec();

    refuse(&state);
    for dm in [false, true] {
        let err = if dm {
            state.post_file_dm(
                alice,
                bob,
                "m.txt".into(),
                "text/plain".into(),
                data.clone(),
            )
        } else {
            state.post_file(
                alice,
                general,
                "m.txt".into(),
                "text/plain".into(),
                data.clone(),
            )
        }
        .unwrap_err();
        assert!(err.contains("could not store"), "{err}");
        assert_eq!(
            state.quota_for(alice).used,
            0,
            "the refused file is still charged"
        );
        assert_eq!(state.quota_for(alice).server_used, 0);
        assert!(
            state.files_for(alice).is_empty(),
            "a reference was left behind"
        );
        assert_eq!(
            file_ref_rows(&state),
            0,
            "a reference row was left in the database"
        );
        assert_eq!(
            std::fs::read_dir(dir.path().join("blobs"))
                .map(|d| d.count())
                .unwrap_or(0),
            0,
            "the refused file's bytes are still on disk"
        );
    }

    // The disk recovers: the retry is stored, once.
    recover(&state);
    let posted = state
        .post_file(
            alice,
            general,
            "m.txt".into(),
            "text/plain".into(),
            data.clone(),
        )
        .expect("the retry was refused");
    let hash = match posted.payload {
        MessagePayload::File(meta) => meta.hash,
        other => panic!("{other:?}"),
    };
    assert_eq!(state.files_for(alice).len(), 1);

    // A share into the DM thread, refused, then retried.
    refuse(&state);
    let target = UploadTarget::Dm(bob);
    assert!(state.share_file(alice, &hash, general, target).is_err());
    assert_eq!(
        state.files_for(alice).len(),
        1,
        "the refused share left a reference"
    );
    assert_eq!(file_ref_rows(&state), 1);
    recover(&state);
    state
        .share_file(alice, &hash, general, target)
        .expect("the retried share was refused as already shared");
    assert_eq!(state.files_for(alice).len(), 2);

    // Deleting both shares reclaims the bytes: the count was right.
    let thread = messenger_core::party::dm_thread_id(alice, bob);
    for location in [general, thread] {
        state.delete_file(alice, &hash, location).unwrap();
    }
    assert_eq!(
        state.quota_for(alice).server_used,
        0,
        "the refcount drifted"
    );
}

/// #213 review (open question 3): the in-flight budget counts *declared*
/// sizes and nothing expired an upload that went quiet, so members who each
/// offered a large upload and sent nothing blocked chunked uploads for
/// everyone, for ever. An upload that receives nothing for
/// `upload_idle_timeout` is dropped when the next one is offered; one that
/// keeps sending is kept; the quiet sender is told it is gone.
#[test]
fn an_upload_that_goes_quiet_stops_holding_the_budget() {
    let mut state = PartyState::new("Srv", None);
    let _owner = join_owner(&mut state, "owner");
    let quiet = state.join("quiet", None, None).unwrap();
    let busy = state.join("busy", None, None).unwrap();
    let late = state.join("late", None, None).unwrap();
    let channel = state.default_channel();
    let start = |state: &mut PartyState, who, size| {
        state.start_upload(
            who,
            "f".into(),
            "application/octet-stream".into(),
            size,
            UploadTarget::Channel(channel),
        )
    };
    state.set_max_upload_spool_bytes(200);
    state.set_upload_idle_timeout(std::time::Duration::from_millis(200));
    let silent = start(&mut state, quiet, 100).unwrap();
    let active = start(&mut state, busy, 100).unwrap();
    assert!(
        start(&mut state, late, 100).unwrap_err().contains("busy"),
        "the budget was not full to begin with"
    );

    // The active upload keeps sending; the silent one sends nothing.
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        state.upload_chunk(busy, active, b"x").unwrap();
    }
    start(&mut state, late, 100).expect("a quiet upload still held the budget");
    state
        .upload_chunk(busy, active, b"y")
        .expect("an upload that kept sending was dropped");
    assert_eq!(
        state.upload_chunk(quiet, silent, b"z").unwrap_err(),
        "no such upload"
    );
}

// ── Gaps found by mutation testing (state/blobs.rs) ─────────────────────────

/// Every size limit admits exactly its own size and refuses one byte more:
/// the per-member allowance (chunked and inline), the chunked file cap and the
/// inline cap.
#[test]
fn every_file_size_limit_admits_exactly_its_own_size() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, None).unwrap();
    let carol = state.join("carol", None, None).unwrap();
    let channel = state.default_channel();
    let target = UploadTarget::Channel(channel);

    state.set_max_member_blob_bytes(100);
    assert!(start(&mut state, bob, "fits", 100, target).is_ok());
    assert!(start(&mut state, carol, "over", 101, target).is_err());
    assert!(put_file(&mut state, carol, channel, "fits", vec![1u8; 100]).is_ok());
    assert!(put_file(&mut state, carol, channel, "over", vec![2u8]).is_err());

    // The owner has no allowance; the caps themselves remain.
    state.set_max_upload_spool_bytes(u64::MAX);
    assert!(start(&mut state, owner, "max", MAX_PARTY_FILE_BYTES, target).is_ok());
    assert!(start(&mut state, owner, "max+1", MAX_PARTY_FILE_BYTES + 1, target).is_err());
    assert!(put_file(
        &mut state,
        owner,
        channel,
        "inline",
        vec![3u8; MAX_INLINE_FILE_BYTES]
    )
    .is_ok());
}

/// An upload another member has in flight is *their* reservation: it does not
/// count against anyone else's allowance.
#[test]
fn another_member_s_upload_in_flight_costs_you_nothing() {
    let mut state = PartyState::new("Srv", None);
    let _owner = join_owner(&mut state, "owner");
    let alice = state.join("alice", None, None).unwrap();
    let bob = state.join("bob", None, None).unwrap();
    let channel = state.default_channel();
    state.set_max_member_blob_bytes(100);

    let _held = state
        .begin_inline_upload(
            alice,
            UploadTarget::Channel(channel),
            "a".into(),
            octet(),
            vec![1u8; 90],
        )
        .unwrap();
    assert!(
        put_file(&mut state, bob, channel, "b", vec![2u8; 100]).is_ok(),
        "alice's reservation was counted against bob"
    );
    assert!(
        put_file(&mut state, alice, channel, "c", vec![3u8; 20]).is_err(),
        "alice's own reservation must count against her"
    );
}

/// Sharing and setting permissions act on the share named by *both* its hash
/// and its location — never on another file in that place, or the same file
/// somewhere else.
#[test]
fn file_operations_act_on_the_share_named_not_a_neighbour() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let general = state.default_channel();
    let other = new_channel(&mut state, owner, "other", ChannelKind::Public);
    let here = put_file_hash(
        &mut state,
        owner,
        general,
        "here.txt",
        b"in general".to_vec(),
    );
    let there = put_file_hash(&mut state, owner, other, "there.txt", b"in other".to_vec());

    // `there` is not shared in #general — whichever channel it is offered to.
    let third = new_channel(&mut state, owner, "third", ChannelKind::Public);
    assert!(state
        .share_file(owner, &there, general, UploadTarget::Channel(third))
        .is_err());
    let shared = state
        .share_file(owner, &here, general, UploadTarget::Channel(other))
        .unwrap();
    assert_eq!(file_payload(&shared).hash, here);

    let locked = FilePermissions {
        view: true,
        download: false,
        delete: false,
        share: false,
    };
    assert!(state
        .set_file_permissions(owner, &there, general, None, locked)
        .is_err());
    let bob = state.join("bob", None, None).unwrap();
    let here_in_general = state
        .files_for(bob)
        .into_iter()
        .find(|f| f.hash == here && f.location == general)
        .unwrap();
    assert!(
        here_in_general.perms.download,
        "a neighbour's permissions changed"
    );
}

/// A file sent in a DM is listed under the other person's name.
#[test]
fn a_dm_file_is_listed_under_the_other_person() {
    let mut state = PartyState::new("Srv", None);
    let _owner = join_owner(&mut state, "owner");
    let alice = state.join("alice", None, None).unwrap();
    let bob = state.join("bob", None, None).unwrap();
    put_file_dm(&mut state, alice, bob, "note.txt", b"hi".to_vec()).unwrap();
    let entry = |viewer| {
        state
            .files_for(viewer)
            .into_iter()
            .find(|f| f.name == "note.txt")
            .unwrap()
    };
    assert!(entry(alice).is_dm);
    assert_eq!(entry(alice).location_name, "DM with bob");
    assert_eq!(entry(bob).location_name, "DM with alice");
}

/// A chunk asked for past the end of a file is empty, not a panic.
#[test]
fn a_chunk_past_the_end_of_a_file_is_empty() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let general = state.default_channel();
    let hash = put_file_hash(&mut state, owner, general, "f", vec![9u8; 10]);
    assert_eq!(
        state.blob_chunk_for(owner, &hash, 10),
        Some((Vec::new(), 10))
    );
    assert_eq!(
        state.blob_chunk_for(owner, &hash, 1000),
        Some((Vec::new(), 10))
    );
}

/// Expiry reports how many uploads it dropped, and a short finish says how
/// much is missing.
#[test]
fn idle_expiry_counts_what_it_dropped_and_a_short_finish_says_what_is_missing() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let target = UploadTarget::Channel(state.default_channel());
    let short = start(&mut state, owner, "short", 10, target).unwrap();
    state.upload_chunk(owner, short, &[0u8; 4]).unwrap();
    assert_eq!(state.staged_upload_bytes(), 4);
    let err = state.finish_upload(owner, short).unwrap_err();
    assert!(err.contains("6.00 B still missing"), "got: {err}");

    let a = start(&mut state, owner, "a", 5, target).unwrap();
    let b = start(&mut state, owner, "b", 5, target).unwrap();
    let c = start(&mut state, owner, "c", 5, target).unwrap();
    state.set_upload_idle_timeout(Duration::from_millis(300));
    std::thread::sleep(Duration::from_millis(400));
    // Only `c` has sent anything lately.
    state.upload_chunk(owner, c, b"x").unwrap();
    assert_eq!(state.expire_idle_uploads(), 2);
    assert_eq!(state.uploads_in_flight(owner), 1);
    assert!(state.upload_chunk(owner, a, b"x").is_err());
    assert!(state.upload_chunk(owner, b, b"x").is_err());
}

/// Disk reads work from a single-threaded runtime (the `#[tokio::test]`
/// default, and any embedder's): `block_in_place` panics there, so
/// `blocking_io` must only use it on a multi-threaded runtime.
#[tokio::test]
async fn disk_reads_work_on_a_single_threaded_runtime() {
    let (_dir, mut state) = disk_state();
    let owner = join_owner(&mut state, "owner");
    let general = state.default_channel();
    let hash = put_file_hash(&mut state, owner, general, "f", b"on disk".to_vec());
    assert_eq!(
        state.blob_bytes_for(owner, &hash).as_deref(),
        Some(&b"on disk"[..])
    );
    // The two paths that go through `blocking_io`: the raw read, and removing
    // the bytes when the last share goes.
    assert_eq!(state.blob_bytes(&hash).as_deref(), Some(&b"on disk"[..]));
    state.delete_file(owner, &hash, general).unwrap();
    assert_eq!(state.blob_bytes(&hash), None);
}

/// The Owner joined with the one-time token, so their app holds no password:
/// their proven key lets them back in. Nobody else's does — changing the
/// password is how an operator shuts members out — and the refusal does not
/// say whose key would have worked.
#[test]
fn only_the_current_owner_rejoins_without_the_password() {
    let pw = Uuid::new_v4().to_string();
    let mut state = PartyState::new("Srv", Some(pw.clone()));
    let token = state.owner_claim_token().expect("no owner yet").to_string();
    let key = |c: &str| Some(c.repeat(64));
    let owner = state.join("owner", Some(&token), key("a")).unwrap();
    let member = state.join("bob", Some(&pw), key("b")).unwrap();

    assert_eq!(state.join("owner", None, key("a")), Ok(owner));
    for stranger in [key("b"), key("c"), None] {
        assert_eq!(
            state.join("owner", None, stranger),
            Err(JoinError::WrongPassword)
        );
    }

    // Demoted: back to needing the password like everyone else.
    state.set_owner_fingerprint(key("b"));
    assert_eq!(state.join("bob", Some(&pw), key("b")), Ok(member));
    assert_eq!(state.role_of(owner), Role::Admin);
    assert_eq!(
        state.join("owner", None, key("a")),
        Err(JoinError::WrongPassword)
    );
}

/// Who is in a DM is known from the share itself, before and after a restart. It was
/// found by deriving a thread id per member for every file, under the state lock.
#[test]
fn dm_files_stay_with_their_two_members_across_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (alice, bob, carol);
    let check = |s: &PartyState, a: Uuid, b: Uuid, c: Uuid| {
        assert_eq!(s.files_for(a)[0].location_name, "DM with bob");
        assert_eq!(s.files_for(b)[0].location_name, "DM with alice");
        assert!(s.files_for(c).is_empty());
    };
    {
        let mut s = PartyState::load("Srv", None, dir.path()).unwrap();
        alice = s.join("alice", None, Some("a".repeat(64))).unwrap();
        bob = s.join("bob", None, Some("b".repeat(64))).unwrap();
        carol = s.join("carol", None, Some("c".repeat(64))).unwrap();
        s.post_file_dm(alice, bob, "f".into(), "a/b".into(), b"x".to_vec())
            .unwrap();
        check(&s, alice, bob, carol);
    }
    let s = PartyState::load("Srv", None, dir.path()).unwrap();
    check(&s, alice, bob, carol);
}

/// Listings are refused past their own budget, which does not eat into writes.
#[test]
fn listings_have_their_own_budget() {
    let mut s = PartyState::new("Srv", None);
    let member = s.join("alice", None, Some("a".repeat(64))).unwrap();
    let allowed = (0..1000)
        .take_while(|_| s.check_listing_rate(member).is_ok())
        .count();
    assert!((200..1000).contains(&allowed), "{allowed}");
    s.check_write_rate(member, 1).unwrap();
}

// ---------------------------------------------------------------- moderation

fn fp(c: char) -> Option<String> {
    Some(c.to_string().repeat(64))
}

fn text_of(env: &messenger_core::party::Envelope) -> &str {
    match &env.payload {
        MessagePayload::Text(t) => t,
        _ => "",
    }
}

/// A ban refuses the identity whatever name it picks, is answered before the
/// password is looked at, and survives a restart; lifting it lets them back in
/// as an ordinary member.
#[test]
fn a_ban_holds_across_a_restart_and_can_be_lifted() {
    let (dir, mut state) = disk_state();
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, fp('b')).unwrap();
    state.set_role(owner, bob, Role::Admin).unwrap();
    state.remove_member(owner, bob, true).unwrap();
    drop(state);

    let mut state = PartyState::load("Srv", Some("secret-pass".into()), dir.path()).unwrap();
    assert!(state.members().iter().all(|m| m.id != bob));
    assert!(matches!(
        state.join("robert", Some("wrong"), fp('b')),
        Err(JoinError::Banned)
    ));
    let banned = state.banned(owner).unwrap();
    assert_eq!(banned.len(), 1);
    assert_eq!((banned[0].id, banned[0].username.as_str()), (bob, "bob"));

    state.unban(owner, bob).unwrap();
    assert!(state.banned(owner).unwrap().is_empty());
    assert!(state.unban(owner, bob).is_err(), "nothing left to lift");
    let back = state.join("bob", Some("secret-pass"), fp('b')).unwrap();
    assert_eq!(back, bob, "the same identity keeps its history");
    assert_eq!(state.role_of(back), Role::Member, "but not its role");
}

/// Removing without a ban: they may return, without what they had.
#[test]
fn a_removed_member_returns_without_role_or_private_channels() {
    let (dir, mut state) = disk_state();
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, fp('b')).unwrap();
    let den = state
        .create_channel_of_kind(owner, "den", ChannelKind::Private, vec![bob])
        .unwrap();
    assert!(state.member_can_read_channel(bob, den.id));
    state.remove_member(owner, bob, false).unwrap();
    assert!(!state.member_can_read_channel(bob, den.id));
    assert!(state.banned(owner).unwrap().is_empty());
    drop(state);

    let mut state = PartyState::load("Srv", None, dir.path()).unwrap();
    assert_eq!(state.join("bob", None, fp('b')).unwrap(), bob);
    assert!(!state.member_can_read_channel(bob, den.id));
}

#[test]
fn nobody_removes_a_peer_a_superior_or_themselves() {
    let mut state = PartyState::new("Srv", None);
    let owner = join_owner(&mut state, "owner");
    let ada = state.join("ada", None, None).unwrap();
    let eve = state.join("eve", None, None).unwrap();
    let bob = state.join("bob", None, None).unwrap();
    state.set_role(owner, ada, Role::Admin).unwrap();
    state.set_role(owner, eve, Role::Admin).unwrap();
    for (actor, target) in [
        (ada, owner),
        (ada, eve),
        (ada, ada),
        (owner, owner),
        (bob, eve),
    ] {
        assert!(state.remove_member(actor, target, true).is_err());
    }
    assert_eq!(state.members().len(), 4);
    assert!(state.banned(bob).is_err(), "the ban list is for admins");
    state.remove_member(ada, bob, true).unwrap();
    assert!(state.unban(eve, bob).is_ok());
}

/// The operator's own setting is their way back in, so a ban cannot shut it.
#[test]
fn the_configured_owner_cannot_be_locked_out_by_a_ban() {
    let (dir, mut state) = disk_state();
    let squatter = join_owner(&mut state, "squatter");
    let op = state.join("op", None, fp('a')).unwrap();
    state.remove_member(squatter, op, true).unwrap();
    drop(state);
    let mut state = PartyState::load("Srv", None, dir.path()).unwrap();
    assert!(state.join("op", None, fp('a')).is_err());
    state.set_owner_fingerprint(fp('a'));
    let back = state.join("op", None, fp('a')).unwrap();
    assert_eq!(state.role_of(back), Role::Owner);
}

/// Who may delete what in a channel, and that the text is gone from memory,
/// from a page read back from the database, and from the files on disk.
#[test]
fn a_deleted_message_leaves_a_marker_in_its_place() {
    const SECRET: &str = "regrettable-words-3141592";
    let (dir, mut state) = disk_state();
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, fp('b')).unwrap();
    let eve = state.join("eve", None, fp('e')).unwrap();
    let general = state.channels()[0].id;
    let msg = state.post_message(bob, general, SECRET.into()).unwrap();
    let theirs = state.post_message(owner, general, "rules".into()).unwrap();
    // Push the message out of the resident tail: it must be found on disk.
    for i in 0..300 {
        state.post_message(eve, general, format!("m{i}")).unwrap();
    }

    assert!(state.delete_message(eve, general, msg.seq).is_err());
    assert!(state.delete_message(bob, general, theirs.seq).is_err());
    assert!(state.delete_message(owner, general, 0).is_err());
    assert!(state.delete_message(owner, general, 9_999).is_err());
    let audited = state.audit_log(owner, 500).unwrap().len();
    let (gone, dm) = state.delete_message(bob, general, msg.seq).unwrap();
    assert!(gone.is_deleted() && dm.is_none());
    assert_eq!((gone.seq, gone.sender), (msg.seq, bob));
    assert!(state.delete_message(bob, general, msg.seq).is_err());
    assert_eq!(
        state.audit_log(owner, 500).unwrap().len(),
        audited,
        "one's own deletions are not moderation"
    );
    // An admin over a lower role is, and is recorded without the content.
    let last = state.post_message(eve, general, SECRET.into()).unwrap();
    state.delete_message(owner, general, last.seq).unwrap();
    let log = state.audit_log(owner, 1).unwrap();
    assert_eq!(log[0].action, "message.delete");
    assert!(!log[0].detail.contains(SECRET));

    let page = state.history_since(owner, general, 0);
    assert!(page[0].is_deleted(), "{}", text_of(&page[0]));
    assert_eq!(text_of(&page[1]), "rules");
    drop(state);
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let bytes = std::fs::read(&path).unwrap();
            assert!(
                !bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()),
                "the text is still in {}",
                path.display()
            );
        }
    }
    let state = PartyState::load("Srv", None, dir.path()).unwrap();
    assert!(state.history_since(owner, general, 0)[0].is_deleted());
}

/// A DM is deleted by its author only: not by the other side, and no admin can
/// even learn it exists.
#[test]
fn a_direct_message_is_deleted_by_its_author_alone() {
    let (_dir, mut state) = disk_state();
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, fp('b')).unwrap();
    let eve = state.join("eve", None, fp('e')).unwrap();
    let env = state.post_dm(bob, eve, "psst".into()).unwrap();
    let as_admin = state.delete_message(owner, env.channel, env.seq);
    assert_eq!(as_admin.unwrap_err(), "that message no longer exists");
    assert!(state.delete_message(eve, env.channel, env.seq).is_err());
    let (gone, peer) = state.delete_message(bob, env.channel, env.seq).unwrap();
    assert!(gone.is_deleted());
    assert_eq!(peer, Some(eve));
}

/// Deleting the message that shared a file withdraws the file with it.
#[test]
fn deleting_a_file_message_withdraws_the_file() {
    let (_dir, mut state) = disk_state();
    let _owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, fp('b')).unwrap();
    let general = state.channels()[0].id;
    let env = state
        .post_file(
            bob,
            general,
            "a.txt".into(),
            "text/plain".into(),
            b"abc".to_vec(),
        )
        .unwrap();
    assert_eq!(state.files_for(bob).len(), 1);
    state.delete_message(bob, general, env.seq).unwrap();
    assert!(state.files_for(bob).is_empty());
    let MessagePayload::File(meta) = env.payload else {
        panic!("a file message")
    };
    assert!(state.blob_bytes(&meta.hash).is_none(), "bytes released");
}

/// A member cannot push real entries out of the log with their own files.
#[test]
fn a_members_own_files_do_not_fill_the_audit_log() {
    let (_dir, mut state) = disk_state();
    let owner = join_owner(&mut state, "owner");
    let bob = state.join("bob", None, fp('b')).unwrap();
    let general = state.channels()[0].id;
    let before = state.audit_log(owner, 500).unwrap().len();
    for i in 0..5u8 {
        let env = state
            .post_file(bob, general, "f".into(), "text/plain".into(), vec![i; 3])
            .unwrap();
        let MessagePayload::File(meta) = env.payload else {
            panic!("a file message")
        };
        state.delete_file(bob, &meta.hash, general).unwrap();
    }
    assert_eq!(state.audit_log(owner, 500).unwrap().len(), before);
}

/// The same for moderation: a ban or a deletion the database did not keep would
/// come back at the next restart, so it is refused and undone at once.
#[test]
fn moderation_the_database_refuses_is_undone_and_not_confirmed() {
    let (_dir, mut s) = disk_state();
    let owner = join_owner(&mut s, "owner");
    let bob = s.join("bob", None, fp('b')).unwrap();
    let eve = s.join("eve", None, fp('e')).unwrap();
    let general = s.default_channel();
    let msg = s.post_message(bob, general, "hello".into()).unwrap();
    s.remove_member(owner, eve, true).unwrap();
    let sql = |s: &PartyState, sql: &str| s.db.as_ref().unwrap().execute_batch(sql).unwrap();
    sql(
        &s,
        "CREATE TRIGGER refuse BEFORE INSERT ON audit
         BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
    );

    for err in [
        s.remove_member(owner, bob, true).unwrap_err(),
        s.unban(owner, eve).unwrap_err(),
        s.delete_message(owner, general, msg.seq).unwrap_err(),
    ] {
        assert!(err.contains("could not save this change"), "{err}");
    }
    assert!(s.members().iter().any(|m| m.id == bob && m.online));
    assert_eq!(s.banned(owner).unwrap().len(), 1);
    assert_eq!(text_of(&s.history_since(owner, general, 0)[0]), "hello");

    sql(&s, "DROP TRIGGER refuse;");
    s.remove_member(owner, bob, true).unwrap();
    assert_eq!(s.banned(owner).unwrap().len(), 2);
}
