//! Messages on disk, in blocks, so a save writes what changed and not the whole
//! history.
//!
//! `history.json.enc` is the index: contacts, settings, every conversation's own
//! fields, and the names of the blocks holding its messages. The blocks sit in
//! `history.json.enc.d/`, one encrypted file per [`MESSAGES_PER_BLOCK`] messages
//! of one conversation. **A block is never modified**: a changed one is written
//! under a new name, then the index is replaced atomically, then the blocks it no
//! longer names are deleted. Whatever step a crash interrupts, the index on disk
//! names only blocks that are complete.

use anyhow::{anyhow, bail, Context, Result};
use chacha20poly1305::{
    aead::{AeadCore, AeadInPlace},
    ChaCha20Poly1305, KeyInit, Nonce, Tag,
};
use messenger_core::types::{Chat, Message};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Messages per block. A new message rewrites its conversation's last block, so
/// this bounds what one costs; a smaller block means more files.
pub(crate) const MESSAGES_PER_BLOCK: usize = 512;

/// A shorter last block stays in the index: a file each would cost more than it
/// saves, and a history with only short conversations keeps the single-file
/// format that older versions read.
pub(crate) const INLINE_MESSAGES: usize = 64;

const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

/// `nonce || ciphertext || tag` over `value` as compact JSON, encrypted in place
/// in one buffer (PERF-03).
pub(crate) fn seal(key: &[u8; 32], aad: &[u8], value: &impl Serialize) -> Result<Vec<u8>> {
    let mut out = vec![0u8; NONCE_LEN];
    serde_json::to_writer(&mut out, value)?;
    encrypt(key, aad, &mut out)?;
    Ok(out)
}

/// Encrypt `out[NONCE_LEN..]` in place, filling in the nonce and the tag.
fn encrypt(key: &[u8; 32], aad: &[u8], out: &mut Vec<u8>) -> Result<()> {
    let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
    out[..NONCE_LEN].copy_from_slice(&nonce);
    let tag = ChaCha20Poly1305::new(key.into())
        .encrypt_in_place_detached(&nonce, aad, &mut out[NONCE_LEN..])
        .map_err(|e| anyhow!("Encryption failed: {}", e))?;
    out.extend_from_slice(&tag);
    Ok(())
}

pub(crate) fn open(key: &[u8; 32], aad: &[u8], mut sealed: Vec<u8>) -> Result<Vec<u8>> {
    if sealed.len() < NONCE_LEN + TAG_LEN {
        bail!("Invalid encrypted history file: too short");
    }
    let tag = Tag::clone_from_slice(&sealed.split_off(sealed.len() - TAG_LEN));
    let nonce = Nonce::clone_from_slice(&sealed[..NONCE_LEN]);
    let mut plaintext = sealed.split_off(NONCE_LEN);
    ChaCha20Poly1305::new(key.into())
        .decrypt_in_place_detached(&nonce, aad, &mut plaintext, &tag)
        .map_err(|e| anyhow!("Decryption failed (wrong password?): {}", e))?;
    Ok(plaintext)
}

/// Identifies a block's exact content, in memory only. Taken over the serialized
/// messages, so a field added to `Message` can never be forgotten here; keyed, so
/// a cache filled under another key matches nothing.
fn digest_of(key: &[u8; 32], plaintext: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(key)
        .chain_update(plaintext)
        .finalize()
        .into()
}

/// Binds a block to its conversation and its name, so files swapped on disk are
/// refused rather than read as each other.
fn block_aad(chat: Uuid, file: Uuid) -> Vec<u8> {
    [
        b"p2pem-history-block".as_slice(),
        chat.as_bytes(),
        file.as_bytes(),
    ]
    .concat()
}

/// One block, as the index names it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct BlockRef {
    file: Uuid,
    messages: usize,
}

/// The blocks of one conversation, oldest first. Messages still in the index
/// come after them.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ChatBlocks {
    chat: Uuid,
    blocks: Vec<BlockRef>,
}

/// The folder holding the blocks of the history at `index`.
pub(crate) fn blocks_dir(index: &Path) -> PathBuf {
    let mut name = index.file_name().unwrap_or_default().to_os_string();
    name.push(".d");
    index.with_file_name(name)
}

/// What the last save or load left on disk: which block holds which content.
#[derive(Default)]
pub(crate) struct WrittenBlocks {
    dir: PathBuf,
    by_content: HashMap<(Uuid, [u8; 32]), Uuid>,
}

/// Files a save has written and no index names yet. Dropped before
/// [`Unnamed::keep`], it deletes them: a save retried every few seconds on a
/// failing disk must not fill it.
#[derive(Default)]
pub(crate) struct Unnamed(Vec<PathBuf>);

impl Unnamed {
    /// The index naming them is in place.
    pub(crate) fn keep(mut self) {
        self.0.clear();
    }
}

impl Drop for Unnamed {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// What [`write_blocks`] did: the chats with the messages that stay in the
/// index, the blocks holding the others, and the files to account for.
pub(crate) struct Split {
    pub(crate) chats: Vec<Chat>,
    pub(crate) blocks: Vec<ChatBlocks>,
    pub(crate) written: WrittenBlocks,
    pub(crate) unnamed: Unnamed,
}

/// Move the messages of `chats` into blocks beside `index`, writing only those
/// `written` does not already hold.
pub(crate) fn write_blocks(
    index: &Path,
    key: &[u8; 32],
    chats: &[Chat],
    written: &WrittenBlocks,
) -> Result<Split> {
    let dir = blocks_dir(index);
    let mut now = WrittenBlocks {
        dir: dir.clone(),
        by_content: HashMap::new(),
    };
    let mut unnamed = Unnamed::default();
    let mut slim = Vec::with_capacity(chats.len());
    let mut all = Vec::new();
    for chat in chats {
        let mut kept = chat.without_messages();
        let mut blocks = Vec::new();
        for messages in chat.messages.chunks(MESSAGES_PER_BLOCK) {
            if messages.len() < INLINE_MESSAGES {
                kept.messages = messages.to_vec();
                break;
            }
            let mut out = vec![0u8; NONCE_LEN];
            serde_json::to_writer(&mut out, messages)?;
            let content = (chat.id, digest_of(key, &out[NONCE_LEN..]));
            let on_disk = written
                .by_content
                .get(&content)
                .filter(|file| written.dir == dir && block_path(&dir, **file).is_file());
            let file = match on_disk {
                Some(file) => *file,
                None => {
                    create_private_dir(&dir)?;
                    let file = Uuid::new_v4();
                    encrypt(key, &block_aad(chat.id, file), &mut out)?;
                    crate::util::write_file_atomic(&block_path(&dir, file), &out)?;
                    unnamed.0.push(block_path(&dir, file));
                    file
                }
            };
            now.by_content.insert(content, file);
            blocks.push(BlockRef {
                file,
                messages: messages.len(),
            });
        }
        slim.push(kept);
        if !blocks.is_empty() {
            all.push(ChatBlocks {
                chat: chat.id,
                blocks,
            });
        }
    }
    Ok(Split {
        chats: slim,
        blocks: all,
        written: now,
        unnamed,
    })
}

/// Put the messages in blocks back in front of those the index held. A missing
/// or damaged block is an error for the whole load: showing the rest would let
/// the next save make the loss permanent.
pub(crate) fn read_blocks(
    index: &Path,
    key: &[u8; 32],
    chats: &mut [Chat],
    all: &[ChatBlocks],
) -> Result<WrittenBlocks> {
    let dir = blocks_dir(index);
    let mut written = WrittenBlocks {
        dir: dir.clone(),
        by_content: HashMap::new(),
    };
    let mut by_id: HashMap<Uuid, &mut Chat> = chats.iter_mut().map(|c| (c.id, c)).collect();
    for ChatBlocks { chat, blocks } in all {
        let target = by_id
            .get_mut(chat)
            .ok_or_else(|| anyhow!("the history names messages of an unknown conversation"))?;
        let mut messages: Vec<Message> = Vec::new();
        for block in blocks {
            let path = block_path(&dir, block.file);
            let plaintext = std::fs::read(&path)
                .map_err(anyhow::Error::from)
                .and_then(|sealed| open(key, &block_aad(*chat, block.file), sealed))
                .with_context(|| {
                    format!("part of the history is unreadable: {}", path.display())
                })?;
            let part: Vec<Message> = serde_json::from_slice(&plaintext)?;
            if part.len() != block.messages {
                bail!("part of the history is incomplete: {}", path.display());
            }
            written
                .by_content
                .insert((*chat, digest_of(key, &plaintext)), block.file);
            messages.extend(part);
        }
        messages.append(&mut target.messages);
        target.messages = messages;
    }
    Ok(written)
}

/// Delete the blocks (and unfinished temp files) that the index just written no
/// longer names. Deleted messages must not stay on disk; a failure is retried by
/// the next save.
pub(crate) fn sweep(written: &WrittenBlocks) {
    let Ok(entries) = std::fs::read_dir(&written.dir) else {
        return;
    };
    let used: HashSet<PathBuf> = written
        .by_content
        .values()
        .map(|file| block_path(&written.dir, *file))
        .collect();
    for path in entries.flatten().map(|e| e.path()) {
        if is_ours(&path) && !used.contains(&path) {
            if let Err(e) = std::fs::remove_file(&path) {
                tracing::warn!(path = %path.display(), error = %e, "could not delete an old history block");
            }
        }
    }
    if used.is_empty() {
        // Only succeeds when empty.
        let _ = std::fs::remove_dir(&written.dir);
    }
}

/// Whether the blocks of a history whose index is gone are still there.
pub(crate) fn has_blocks(index: &Path) -> bool {
    std::fs::read_dir(blocks_dir(index)).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| e.path().extension().is_some_and(|x| x == "enc"))
    })
}

/// Whether `all` names at least one block and `dir` holds every one it names.
pub(crate) fn all_in(dir: &Path, all: &[ChatBlocks]) -> bool {
    let mut files = all.iter().flat_map(|c| &c.blocks).peekable();
    files.peek().is_some() && files.all(|b| block_path(dir, b.file).is_file())
}

fn block_path(dir: &Path, file: Uuid) -> PathBuf {
    dir.join(format!("{file}.enc"))
}

/// A block, or the temp file `write_file_atomic` was filling when killed.
fn is_ours(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(std::ffi::OsStr::to_str) else {
        return false;
    };
    let block = |n: &str| {
        n.strip_suffix(".enc")
            .is_some_and(|id| Uuid::parse_str(id).is_ok())
    };
    block(name)
        || name
            .strip_prefix('.')
            .and_then(|n| n.strip_suffix(".tmp"))
            .and_then(|n| n.rsplit_once('.'))
            .is_some_and(|(n, _)| block(n))
}

fn create_private_dir(dir: &Path) -> Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    let created = !dir.is_dir();
    builder
        .create(dir)
        .with_context(|| format!("failed to create directory {}", dir.display()))?;
    // The index must not outlive the folder it names in a power cut.
    if cfg!(unix) && created {
        let parent = dir.parent().filter(|p| !p.as_os_str().is_empty());
        if let Ok(d) = std::fs::File::open(parent.unwrap_or(Path::new("."))) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::HistoryFile;
    use crate::types::{ChatKind, MessageContent, Transport};
    use crate::ChatManager;
    use std::collections::BTreeSet;

    static KEY: std::sync::LazyLock<[u8; 32]> =
        std::sync::LazyLock::new(|| ChaCha20Poly1305::generate_key(&mut OsRng).into());

    fn chat(messages: usize) -> Chat {
        let mut chat = Chat::new(Uuid::new_v4(), "Peer", ChatKind::Dm, Transport::Direct);
        chat.messages = (0..messages).map(message).collect();
        chat
    }

    fn message(i: usize) -> Message {
        Message {
            id: Uuid::new_v4(),
            from_me: i.is_multiple_of(2),
            content: MessageContent::Text {
                text: format!("message {i}"),
            },
            timestamp: chrono::Utc::now(),
            delivered: false,
            queued_for: None,
            awaiting_receipt: false,
            failed: false,
            sent_at: None,
        }
    }

    /// A manager holding `chats`, and where its history goes.
    fn manager(chats: Vec<Chat>) -> (tempfile::TempDir, PathBuf, ChatManager) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json.enc");
        let mut mgr = ChatManager::new(crate::types::Config::default());
        mgr.set_history_key(*KEY);
        mgr.chats = chats.into_iter().map(|c| (c.id, c)).collect();
        (dir, path, mgr)
    }

    fn files(index: &Path) -> BTreeSet<PathBuf> {
        std::fs::read_dir(blocks_dir(index))
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    }

    fn load(index: &Path) -> Result<HashMap<Uuid, Vec<Message>>> {
        Ok(HistoryFile::load_encrypted(index, &KEY)?
            .chats
            .into_iter()
            .map(|c| (c.id, c.messages))
            .collect())
    }

    fn same(index: &Path, mgr: &ChatManager) {
        let loaded = load(index).unwrap();
        assert_eq!(loaded.len(), mgr.chats.len());
        for (id, chat) in &mgr.chats {
            assert_eq!(
                serde_json::to_value(&loaded[id]).unwrap(),
                serde_json::to_value(&chat.messages).unwrap()
            );
        }
    }

    /// PERF: every save rewrote every message ever received (46 MB at 200,000).
    #[test]
    fn a_save_writes_only_the_blocks_that_changed() {
        let (long, other) = (chat(1300), chat(600));
        let id = long.id;
        let (_dir, path, mut mgr) = manager(vec![long, other, chat(3)]);
        mgr.save_history(&path).unwrap();
        same(&path, &mgr);
        // 512 + 512 + 276, and 512 + 88.
        let before = files(&path);
        assert_eq!(before.len(), 5);

        let messages = &mut mgr.chats.get_mut(&id).unwrap().messages;
        messages.push(message(1300));
        mgr.save_history(&path).unwrap();
        same(&path, &mgr);
        let after = files(&path);
        assert_eq!(after.len(), 5, "the replaced block is deleted");
        assert_eq!(before.intersection(&after).count(), 4, "one is rewritten");

        // A change to an old message is seen, whatever the field.
        mgr.chats.get_mut(&id).unwrap().messages[3].delivered = true;
        mgr.save_history(&path).unwrap();
        same(&path, &mgr);
        assert_eq!(after.intersection(&files(&path)).count(), 4);

        // So is what a restart loaded: nothing is written twice.
        let (_, _, mut next) = manager(vec![]);
        next.load_history_encrypted(&path, &KEY).unwrap();
        let loaded = files(&path);
        next.save_history(&path).unwrap();
        assert_eq!(files(&path), loaded);
        same(&path, &mgr);
    }

    #[test]
    fn deleting_a_conversation_deletes_its_messages_from_the_disk() {
        let (gone, kept) = (chat(700), chat(100));
        let id = gone.id;
        let (_dir, path, mut mgr) = manager(vec![gone, kept]);
        mgr.save_history(&path).unwrap();
        // What a killed save leaves goes too; a file that is not ours stays.
        let dir = blocks_dir(&path);
        let half = dir.join(format!(".{}.enc.{}.tmp", Uuid::new_v4(), Uuid::new_v4()));
        std::fs::write(&half, b"half").unwrap();
        std::fs::write(dir.join("notes.txt"), b"mine").unwrap();

        mgr.delete_chat(id);
        mgr.save_history(&path).unwrap();
        assert_eq!(files(&path).len(), 2);
        assert!(dir.join("notes.txt").exists() && !half.exists());
        same(&path, &mgr);
    }

    /// Going back to the previous version of the app stays possible for a
    /// history that needs no blocks, and an old file still opens.
    #[test]
    fn short_conversations_stay_in_the_single_file_format() {
        let (_dir, path, mgr) = manager(vec![chat(INLINE_MESSAGES - 1), chat(0)]);
        mgr.save_history(&path).unwrap();
        assert!(!blocks_dir(&path).exists());
        let plain = open(&KEY, b"", std::fs::read(&path).unwrap()).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&plain).unwrap();
        assert_eq!(json["version"], "1.1");
        assert!(json.get("blocks").is_none());
        same(&path, &mgr);
    }

    /// The upgrade: a 1.1 file with every message in it, saved once.
    #[test]
    fn a_single_file_history_moves_to_blocks_on_the_next_save() {
        let (_dir, path, mgr) = manager(vec![chat(900)]);
        let mut old = serde_json::to_value(mgr.history_snapshot().unwrap().0).unwrap();
        old["version"] = "1.1".into();
        std::fs::write(&path, seal(&KEY, b"", &old).unwrap()).unwrap();

        let (_, _, mut next) = manager(vec![]);
        next.load_history_auto(&path, &KEY).unwrap();
        same(&path, &mgr);
        next.save_history(&path).unwrap();
        assert_eq!(files(&path).len(), 2);
        same(&path, &mgr);
        let plain = open(&KEY, b"", std::fs::read(&path).unwrap()).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&plain).unwrap();
        assert_eq!(json["version"], "1.2", "an older app must refuse it");
    }

    /// Any damage to a block blocks saving, like a damaged history always has;
    /// setting it aside keeps the pair together and readable.
    #[test]
    fn a_damaged_block_is_never_saved_over_and_is_set_aside_whole() {
        type Damage = fn(&[PathBuf]);
        let damages: [Damage; 3] = [
            |f| std::fs::remove_file(&f[0]).unwrap(),
            |f| std::fs::write(&f[0], b"short").unwrap(),
            // Two real blocks, each under the other's name.
            |f| {
                let first = std::fs::read(&f[0]).unwrap();
                std::fs::copy(&f[1], &f[0]).unwrap();
                std::fs::write(&f[1], first).unwrap();
            },
        ];
        for damage in damages {
            let (dir, path, mgr) = manager(vec![chat(1024)]);
            mgr.save_history(&path).unwrap();
            damage(&files(&path).into_iter().collect::<Vec<_>>());
            let index = std::fs::read(&path).unwrap();
            let left = files(&path);

            let (_, _, mut next) = manager(vec![]);
            assert!(next.load_history_auto(&path, &KEY).is_err());
            assert!(next.history_load_error().is_some());
            assert!(next.save_history(&path).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), index);
            assert_eq!(files(&path), left);

            let aside = next.set_aside_unreadable_history(&path).unwrap().unwrap();
            assert_eq!(files(&aside).len(), left.len());
            next.save_history(&path).unwrap();
            assert!(load(&path).unwrap().is_empty());
            assert_eq!(files(&aside).len(), left.len());
            drop(dir);
        }
    }

    /// 1.18 cannot read blocks: it sets the index aside, leaves the folder, and
    /// writes its own index. Back here, the first save deleted every block.
    #[test]
    fn a_history_started_by_an_older_version_does_not_cost_the_previous_one() {
        let (dir, path, mgr) = manager(vec![chat(1300)]);
        mgr.save_history(&path).unwrap();
        let before = files(&path).len();
        let aside = dir
            .path()
            .join("history.json.enc.unreadable-20260101T000000Z");
        std::fs::rename(&path, &aside).unwrap();
        // An older, unrelated file set aside is not mistaken for its index.
        std::fs::write(
            dir.path()
                .join("history.json.enc.unreadable-20270101T000000Z"),
            b"damaged",
        )
        .unwrap();
        let (_, _, newer) = manager(vec![chat(3)]);
        let mut old = serde_json::to_value(newer.history_snapshot().unwrap().0).unwrap();
        old.as_object_mut().unwrap().remove("manages_blocks");
        std::fs::write(&path, seal(&KEY, b"", &old).unwrap()).unwrap();

        let (_, _, mut next) = manager(vec![]);
        next.load_history_auto(&path, &KEY).unwrap();
        assert!(next.toasts.iter().any(|t| t.message.contains("were kept")));
        next.save_history(&path).unwrap();
        same(&path, &newer);
        assert_eq!(files(&aside).len(), before);
        same(&aside, &mgr);
        // Once only: the folder is ours again.
        let (_, _, mut again) = manager(vec![]);
        again.load_history_auto(&path, &KEY).unwrap();
        assert!(again.toasts.is_empty());
    }

    /// An index from before `manages_blocks` that names blocks owns them.
    #[test]
    fn an_index_that_names_blocks_keeps_them() {
        let (_dir, path, mgr) = manager(vec![chat(700)]);
        mgr.save_history(&path).unwrap();
        let plain = open(&KEY, b"", std::fs::read(&path).unwrap()).unwrap();
        let mut json: serde_json::Value = serde_json::from_slice(&plain).unwrap();
        json.as_object_mut().unwrap().remove("manages_blocks");
        std::fs::write(&path, seal(&KEY, b"", &json).unwrap()).unwrap();
        let (_, _, mut next) = manager(vec![]);
        next.load_history_auto(&path, &KEY).unwrap();
        assert!(next.toasts.is_empty());
        same(&path, &mgr);
    }

    /// Snapshots are written off the manager's lock, in any order. An older one
    /// written last took back messages whose receipts had already gone out.
    #[test]
    fn an_older_snapshot_never_replaces_a_newer_one() {
        let c = chat(3);
        let id = c.id;
        let (_dir, path, mut mgr) = manager(vec![c]);
        let (older, key) = mgr.history_snapshot().unwrap();
        mgr.chats.get_mut(&id).unwrap().messages.push(message(3));
        let (newer, _) = mgr.history_snapshot().unwrap();
        newer.save_encrypted(&path, &key).unwrap();
        older.save_encrypted(&path, &key).unwrap();
        same(&path, &mgr);
    }

    /// Without its index the messages are still there: an empty start would
    /// delete them at the first save.
    #[test]
    fn a_missing_index_is_an_error_while_its_messages_remain() {
        let (_dir, path, mgr) = manager(vec![chat(200)]);
        mgr.save_history(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let (_, _, mut next) = manager(vec![]);
        assert!(next.load_history_auto(&path, &KEY).is_err());
        assert!(next.save_history(&path).is_err());
        assert_eq!(files(&path).len(), 1);
        next.set_aside_unreadable_history(&path).unwrap().unwrap();
        assert!(!next.load_history_auto(&path, &KEY).unwrap());
    }

    /// The index cannot be replaced: the old history stays whole, and the
    /// retries every few seconds do not pile files up.
    #[test]
    fn a_failed_save_leaves_the_old_history_and_no_extra_files() {
        let long = chat(600);
        let id = long.id;
        let (_dir, path, mut mgr) = manager(vec![long]);
        mgr.save_history(&path).unwrap();
        let before = files(&path);
        let index = std::fs::read(&path).unwrap();
        // A folder in its place makes the rename fail.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir_all(path.join("x")).unwrap();
        let messages = &mut mgr.chats.get_mut(&id).unwrap().messages;
        messages.push(message(600));
        for _ in 0..3 {
            assert!(mgr.save_history(&path).is_err());
        }
        assert_eq!(files(&path), before);
        std::fs::remove_dir_all(&path).unwrap();
        std::fs::write(&path, index).unwrap();
        assert_eq!(load(&path).unwrap()[&id].len(), 600);
        mgr.save_history(&path).unwrap();
        same(&path, &mgr);
    }

    #[test]
    fn deleting_all_data_deletes_the_blocks() {
        let (dir, path, mut mgr) = manager(vec![chat(200)]);
        mgr.save_history(&path).unwrap();
        mgr.history_load_error = Some("test".into());
        mgr.set_aside_unreadable_history(&path).unwrap();
        mgr.save_history(&path).unwrap();
        let data = dir.path().to_path_buf();
        mgr.delete_all_data(&data, &path, &data.join("identity.json"))
            .unwrap();
        assert!(!data.exists(), "nothing of ours is left in the folder");
    }
}
