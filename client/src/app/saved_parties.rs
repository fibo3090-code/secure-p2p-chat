//! Saved communities and their pinned server fingerprints (`parties.json`).
//!
//! Shared by both shells: the desktop app and the terminal client pin a
//! community's fingerprint on its first successful join and require it on every
//! join after, so a server that swapped its key is refused before any
//! credential is sent. (The terminal client kept none, so every join was a
//! first contact — audit TUI-17.)

use serde::{Deserialize, Serialize};
use std::path::Path;

/// A community this client has joined, persisted so it survives restarts: the
/// app rejoins it at unlock, and the pinned server fingerprint turns the first
/// join's TOFU into a real trust anchor — a different identity at the same
/// address is refused.
///
/// The file itself is plaintext; the one secret in it, the community password,
/// is sealed (`password`, see [`seal_party_password`]) under a key derived
/// from the history key, which only an unlocked identity can derive. It is bound to the address and
/// the pinned fingerprint, so it opens only for the server it was typed for.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SavedParty {
    pub address: String,
    pub username: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub fingerprint: String,
    /// The sealed community password (`v2:` + `base64(nonce || ciphertext ||
    /// tag)`; without the prefix, the 1.18.0 sealing, still read),
    /// absent for an open community or one whose password was refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

/// Associated data for a sealed password: a ciphertext copied onto another
/// entry (another address, or the same address pinned to another key) fails
/// to open instead of being sent to that server.
fn password_aad(address: &str, fingerprint: &str) -> Vec<u8> {
    format!(
        "p2pem party password v1\n{}\n{}",
        address.to_ascii_lowercase(),
        fingerprint
    )
    .into_bytes()
}

/// Prefix of a password sealed under the derived key ([`password_key`]).
/// Entries without it were sealed directly under the history key (1.18.0).
const SEALED_V2: &str = "v2:";

/// The key community passwords are sealed under: derived from the history
/// key by HKDF-SHA256 with its own label, so the key that encrypts the
/// message history is never used directly for anything else. (1.18.0 sealed
/// under the history key itself; associated data kept the two apart, but
/// one key per purpose does not depend on that.)
fn password_key(history_key: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    hkdf::Hkdf::<sha2::Sha256>::new(None, history_key)
        .expand(b"p2pem saved community password key v1", &mut out)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    out
}

/// Seal a community password for `address` pinned to `fingerprint`, under a
/// key derived from `key` (the history key).
pub fn seal_party_password(
    key: &[u8; 32],
    address: &str,
    fingerprint: &str,
    password: &str,
) -> Option<String> {
    use base64::Engine as _;
    use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
    use chacha20poly1305::ChaCha20Poly1305;
    let derived = zeroize::Zeroizing::new(password_key(key));
    let cipher = ChaCha20Poly1305::new((&*derived).into());
    let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
    let aad = password_aad(address, fingerprint);
    let sealed = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: password.as_bytes(),
                aad: &aad,
            },
        )
        .ok()?;
    let mut out = nonce.to_vec();
    out.extend_from_slice(&sealed);
    Some(format!(
        "{SEALED_V2}{}",
        base64::engine::general_purpose::STANDARD.encode(out)
    ))
}

/// Open the password sealed on `entry`, if any. `None` when there is none or
/// it does not open (another identity's file, or an entry edited by hand).
pub fn open_party_password(key: &[u8; 32], entry: &SavedParty) -> Option<String> {
    open_party_password_versioned(key, entry).map(|(password, _)| password)
}

/// [`open_party_password`], also saying whether the entry was sealed the
/// 1.18.0 way (directly under the history key) and should be sealed again.
pub fn open_party_password_versioned(key: &[u8; 32], entry: &SavedParty) -> Option<(String, bool)> {
    use base64::Engine as _;
    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    use chacha20poly1305::ChaCha20Poly1305;
    let stored = entry.password.as_deref()?;
    let (encoded, legacy) = match stored.strip_prefix(SEALED_V2) {
        Some(rest) => (rest, false),
        None => (stored, true),
    };
    let raw = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    if raw.len() < 12 {
        return None;
    }
    let (nonce, sealed) = raw.split_at(12);
    let nonce = chacha20poly1305::Nonce::from(*<&[u8; 12]>::try_from(nonce).ok()?);
    let aad = password_aad(&entry.address, &entry.fingerprint);
    let derived = zeroize::Zeroizing::new(password_key(key));
    let opening_key: &[u8; 32] = if legacy { key } else { &derived };
    let plain = ChaCha20Poly1305::new(opening_key.into())
        .decrypt(
            &nonce,
            Payload {
                msg: sealed,
                aad: &aad,
            },
        )
        .ok()?;
    Some((String::from_utf8(plain).ok()?, legacy))
}

/// Replace (or, with `None`, remove) the sealed password of the entry for
/// `address`. Nothing happens when there is no such entry: a password is only
/// ever kept beside its pin.
pub fn set_saved_party_password(
    path: &Path,
    address: &str,
    sealed: Option<String>,
) -> Result<(), String> {
    let mut list = load_saved_parties(path)?;
    let Some(entry) = list
        .iter_mut()
        .find(|p| p.address.eq_ignore_ascii_case(address))
    else {
        return Ok(());
    };
    if entry.password == sealed {
        return Ok(());
    }
    entry.password = sealed;
    save_saved_parties(path, &list)
}

/// Load the saved-communities list.
///
/// A missing file is an empty list — that is a first run. An *unreadable* one is
/// an error, deliberately. This file holds the pinned fingerprint of every
/// community the user has joined, and that pin is the only thing standing
/// between them and a server that swapped its key. Swallowing a parse failure
/// silently discarded every pin and turned the next join back into an
/// unverified first contact, which is exactly the situation the pin exists to
/// prevent — a corrupt file must stop the join, not quietly downgrade it.
pub fn load_saved_parties(path: &Path) -> Result<Vec<SavedParty>, String> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(format!(
                "Could not read your saved communities ({}): {e}. \
                 Not joining, because the fingerprints that protect those \
                 connections are stored there.",
                path.display()
            ))
        }
    };
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(&raw).map_err(|e| {
        format!(
            "Your saved communities file ({}) is damaged: {e}. \
             It holds the fingerprints that protect those connections, so \
             joining is refused until it is repaired or removed.",
            path.display()
        )
    })
}

/// Save the saved-communities list.
///
/// Written through `write_file_atomic` — temp file, fsync, rename, 0600 from
/// creation — for the same reason `identity.json` is: a half-written file after
/// a crash is indistinguishable from a file with no pins in it.
///
/// A failure is the caller's to report: a pin that was not written is a
/// community joined unverified, or left and back again, at the next launch.
pub fn save_saved_parties(path: &Path, list: &[SavedParty]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(list).map_err(|e| save_error(&e))?;
    messenger_core::util::write_file_atomic(path, json.as_bytes()).map_err(|e| save_error(&e))
}

fn save_error(e: &dyn std::fmt::Display) -> String {
    format!("Could not save your communities: {e}")
}

/// Insert or update the entry for `address` (matched case-insensitively).
///
/// A load failure aborts the write: rewriting the file from an empty list would
/// destroy every other community's pin.
pub fn upsert_saved_party(path: &Path, entry: SavedParty) -> Result<(), String> {
    let mut list = load_saved_parties(path)?;
    match list
        .iter_mut()
        .find(|p| p.address.eq_ignore_ascii_case(&entry.address))
    {
        Some(existing) => {
            existing.username = entry.username;
            if !entry.name.is_empty() {
                existing.name = entry.name;
            }
            if !entry.fingerprint.is_empty() {
                if existing.fingerprint != entry.fingerprint {
                    // Sealed for the old pin, it would not open anyway.
                    existing.password = None;
                }
                existing.fingerprint = entry.fingerprint;
            }
            if entry.password.is_some() {
                existing.password = entry.password;
            }
        }
        None => list.push(entry),
    }
    save_saved_parties(path, &list)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pinned against an independent implementation (Python `hmac`, RFC 5869
    /// with an empty salt): a changed label or salt must fail here, not pass
    /// a same-in-same-out check.
    #[test]
    fn the_password_key_is_hkdf_of_the_history_key_with_its_own_label() {
        let history: [u8; 32] = std::array::from_fn(|i| i as u8);
        let expected = "a3c4666f2ab69b2ec518228fd6207597f0c6767bce7d2fda80f919addabe28da";
        let got: String = password_key(&history)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(got, expected);
    }

    #[test]
    fn a_password_is_sealed_under_the_derived_key_and_a_1_18_one_still_opens() {
        use base64::Engine as _;
        use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
        use chacha20poly1305::ChaCha20Poly1305;
        // Random, not a literal: a hard-coded key in a unit test is what
        // CodeQL's hard-coded-credential query reports, and this module is not
        // under a `tests/` path the scanner skips.
        let key: [u8; 32] = ChaCha20Poly1305::generate_key(&mut OsRng).into();
        let secret = format!("pw-{}", uuid::Uuid::new_v4());
        let old_secret = format!("old-{}", uuid::Uuid::new_v4());
        let mut entry = party("club.example:12346", "alice", "PIN");
        entry.password = seal_party_password(&key, &entry.address, &entry.fingerprint, &secret);
        assert!(entry.password.as_deref().unwrap().starts_with("v2:"));
        assert_eq!(
            open_party_password_versioned(&key, &entry),
            Some((secret.clone(), false))
        );

        // Sealed the 1.18.0 way: directly under the history key, no prefix.
        let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
        let aad = password_aad(&entry.address, &entry.fingerprint);
        let sealed = ChaCha20Poly1305::new((&key).into())
            .encrypt(
                &nonce,
                Payload {
                    msg: old_secret.as_bytes(),
                    aad: &aad,
                },
            )
            .unwrap();
        let mut raw = nonce.to_vec();
        raw.extend_from_slice(&sealed);
        entry.password = Some(base64::engine::general_purpose::STANDARD.encode(raw));
        assert_eq!(
            open_party_password_versioned(&key, &entry),
            Some((old_secret.clone(), true)),
            "a 1.18.0 entry opens, and says it wants resealing"
        );

        // A v2 blob is not opened with the history key itself.
        let v2 = seal_party_password(&key, &entry.address, &entry.fingerprint, &secret).unwrap();
        entry.password = Some(v2.trim_start_matches("v2:").to_string());
        assert_eq!(open_party_password(&key, &entry), None);
    }

    fn party(address: &str, username: &str, fingerprint: &str) -> SavedParty {
        SavedParty {
            address: address.to_string(),
            username: username.to_string(),
            name: String::new(),
            fingerprint: fingerprint.to_string(),
            password: None,
        }
    }

    /// A first run has no file, and an empty one is the same: no communities.
    #[test]
    fn a_missing_or_empty_file_is_an_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("parties.json");
        assert!(load_saved_parties(&path).unwrap().is_empty());
        std::fs::write(&path, " \n").unwrap();
        assert!(load_saved_parties(&path).unwrap().is_empty());
    }

    /// The file holds every community's pin. A damaged or unreadable one
    /// stops the join — and, above all, is never rewritten from an empty list,
    /// which would destroy the pins of every other community.
    #[test]
    fn a_damaged_file_is_an_error_and_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("parties.json");
        let damaged = br#"[{"address":"a.example:9000","username":"me","fingerprint":"AB"#;
        std::fs::write(&path, damaged).unwrap();
        let err = load_saved_parties(&path).unwrap_err();
        assert!(err.contains("damaged"), "{err}");

        assert!(upsert_saved_party(&path, party("b.example:9000", "me", "CD")).is_err());
        assert_eq!(
            std::fs::read(&path).unwrap(),
            damaged,
            "a failed load was followed by a rewrite that dropped the pins"
        );

        // Unreadable (a directory where the file should be) is refused too.
        let blocked = dir.path().join("blocked");
        std::fs::create_dir(&blocked).unwrap();
        let err = load_saved_parties(&blocked).unwrap_err();
        assert!(err.contains("Could not read"), "{err}");
    }

    /// Rejoining updates the entry for that address — matched without regard
    /// to case — and an update that carries no fingerprint or name keeps the
    /// ones on file: a pin is never cleared by a later, emptier write. Other
    /// communities are untouched.
    #[test]
    fn upserting_updates_one_entry_and_never_clears_a_pin() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("parties.json");
        upsert_saved_party(
            &path,
            SavedParty {
                name: "Club".into(),
                ..party("Chat.Example:9000", "alice", "PIN-ONE")
            },
        )
        .unwrap();
        upsert_saved_party(&path, party("other.example:9000", "alice", "PIN-TWO")).unwrap();
        upsert_saved_party(&path, party("chat.example:9000", "alice2", "")).unwrap();

        let list = load_saved_parties(&path).unwrap();
        assert_eq!(
            list.len(),
            2,
            "the case-insensitive match added a duplicate"
        );
        let club = list
            .iter()
            .find(|p| p.fingerprint == "PIN-ONE")
            .expect("pin cleared");
        assert_eq!(club.username, "alice2");
        assert_eq!(club.name, "Club");
        assert!(list.iter().any(|p| p.fingerprint == "PIN-TWO"));

        // Owner-only, like identity.json.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    /// Random per run, so no key or password in these tests is a constant.
    fn test_key() -> [u8; 32] {
        rand::random()
    }

    fn test_secret() -> String {
        format!("secret-{:016x}", rand::random::<u64>())
    }

    /// A sealed password opens with the same key for the same entry, and for
    /// nothing else: not another identity's key, not another address, not the
    /// same address pinned to another server key.
    #[test]
    fn a_sealed_password_opens_only_for_its_own_server() {
        let key = test_key();
        let secret = test_secret();
        let mut entry = party("chat.example:12346", "alice", "PIN-ONE");
        entry.password = seal_party_password(&key, &entry.address, &entry.fingerprint, &secret);
        let sealed = entry.password.clone().unwrap();
        assert!(!sealed.contains(&secret), "never written in clear");
        assert_eq!(open_party_password(&key, &entry), Some(secret.clone()));
        // Case of the address does not matter, as everywhere else in this file.
        let mut upper = entry.clone();
        upper.address = "CHAT.example:12346".into();
        assert_eq!(open_party_password(&key, &upper), Some(secret));

        assert_eq!(
            open_party_password(&test_key(), &entry),
            None,
            "another key"
        );
        let mut moved = entry.clone();
        moved.address = "evil.example:12346".into();
        assert_eq!(open_party_password(&key, &moved), None, "another address");
        let mut repinned = entry.clone();
        repinned.fingerprint = "PIN-TWO".into();
        assert_eq!(open_party_password(&key, &repinned), None, "another pin");
        let mut garbage = entry;
        garbage.password = Some("not base64!".into());
        assert_eq!(open_party_password(&key, &garbage), None);
    }

    /// The password is set and cleared beside its entry; rejoining keeps it,
    /// and a changed pin drops it (sealed for the old key, it could not open).
    #[test]
    fn the_stored_password_follows_its_entry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("parties.json");
        let key = test_key();
        let secret = test_secret();
        upsert_saved_party(&path, party("chat.example:12346", "alice", "PIN-ONE")).unwrap();
        set_saved_party_password(&path, "nowhere:1", Some("x".into())).unwrap();
        let sealed = seal_party_password(&key, "chat.example:12346", "PIN-ONE", &secret);
        set_saved_party_password(&path, "Chat.Example:12346", sealed.clone()).unwrap();
        let list = load_saved_parties(&path).unwrap();
        assert_eq!(list.len(), 1, "no entry is created for an unknown address");
        assert_eq!(list[0].password, sealed);
        assert!(!std::fs::read_to_string(&path).unwrap().contains(&secret));

        // A later join records the entry again (with no password): kept.
        upsert_saved_party(&path, party("chat.example:12346", "alice", "PIN-ONE")).unwrap();
        assert_eq!(load_saved_parties(&path).unwrap()[0].password, sealed);

        upsert_saved_party(&path, party("chat.example:12346", "alice", "PIN-TWO")).unwrap();
        assert_eq!(load_saved_parties(&path).unwrap()[0].password, None);

        set_saved_party_password(&path, "chat.example:12346", sealed).unwrap();
        set_saved_party_password(&path, "chat.example:12346", None).unwrap();
        assert_eq!(load_saved_parties(&path).unwrap()[0].password, None);
    }

    /// Files written before passwords were kept still load.
    #[test]
    fn an_old_file_without_passwords_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("parties.json");
        std::fs::write(
            &path,
            r#"[{"address":"a:1","username":"u","name":"n","fingerprint":"f"}]"#,
        )
        .unwrap();
        let list = load_saved_parties(&path).unwrap();
        assert_eq!(list[0].password, None);
        save_saved_parties(&path, &list).unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("password"));
    }
}
