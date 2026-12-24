//! Moderation (audit SRV-08): removing and banning members, and deleting one
//! message.
//!
//! A removed member moves from `members` to `removed`, so every rule that asks
//! "is this a member?" already refuses them, while the log can still name them
//! and a ban has a fingerprint to match. A ban stops that identity; on an open
//! server nothing stops the person coming back with a new one.

use super::*;
use messenger_core::party::DELETED_MESSAGE_TEXT;

/// Someone who was removed from the server.
pub(super) struct RemovedMember {
    pub(super) member: Member,
    /// Refused at `join`; otherwise they may join again.
    pub(super) banned: bool,
}

impl PartyState {
    /// Remove `target` on `actor`'s authority, and with `ban` refuse their
    /// identity from now on. They lose their role and every private channel;
    /// their messages and files stay. The caller closes their connections.
    pub fn remove_member(
        &mut self,
        actor: Uuid,
        target: Uuid,
        ban: bool,
    ) -> Result<String, String> {
        let online = self.members.get(&target).is_some_and(|m| m.online);
        let result = self.with_tx_or_undo(|s| s.remove_member_in_tx(actor, target, ban));
        if result.is_err() {
            // An undone removal reloads them from the database, as offline.
            self.set_online(target, online);
        }
        result
    }

    fn remove_member_in_tx(
        &mut self,
        actor: Uuid,
        target: Uuid,
        ban: bool,
    ) -> Result<String, String> {
        let actor_role = self.role_of(actor);
        if !actor_role.is_admin() {
            return Err("only admins may remove members".to_string());
        }
        if actor == target {
            return Err("you cannot remove yourself".to_string());
        }
        let Some(current) = self.members.get(&target).map(|m| m.role) else {
            return Err("unknown member".to_string());
        };
        if current >= actor_role {
            return Err("you cannot remove someone at or above your own role".to_string());
        }
        let mut member = self.members.remove(&target).expect("checked above");
        member.online = false;
        member.role = Role::Member;
        let name = member.username.clone();
        self.persist_removed(&member, ban);
        self.removed.insert(
            target,
            RemovedMember {
                member,
                banned: ban,
            },
        );
        self.cancel_uploads_for(target);
        // Coming back must not restore access to private channels.
        for position in 0..self.channels.len() {
            let channel = &mut self.channels[position];
            if channel.members.contains(&target) {
                channel.members.retain(|m| *m != target);
                self.persist_channel(&self.channels[position], position);
            }
        }
        let (action, detail) = if ban {
            ("member.ban", format!("banned {name}"))
        } else {
            ("member.remove", format!("removed {name}"))
        };
        self.record_audit(actor, action, &detail);
        Ok(detail)
    }

    /// Lift a ban: that identity may join again, as an ordinary new member.
    pub fn unban(&mut self, actor: Uuid, target: Uuid) -> Result<String, String> {
        if !self.role_of(actor).is_admin() {
            return Err("only admins may lift a ban".to_string());
        }
        self.with_tx_or_undo(|s| {
            let Some(entry) = s.removed.get_mut(&target).filter(|r| r.banned) else {
                return Err("that member is not banned".to_string());
            };
            entry.banned = false;
            let detail = format!("lifted the ban on {}", entry.member.username);
            s.persist_removed(&s.removed[&target].member, false);
            s.record_audit(actor, "member.unban", &detail);
            Ok(detail)
        })
    }

    /// Everyone currently banned, by name (admins only).
    pub fn banned(&self, actor: Uuid) -> Result<Vec<MemberInfo>, String> {
        if !self.role_of(actor).is_admin() {
            return Err("only admins may see who is banned".to_string());
        }
        let mut list: Vec<MemberInfo> = self
            .removed
            .values()
            .filter(|r| r.banned)
            .map(|r| r.member.info())
            .collect();
        list.sort_by(|a, b| a.username.cmp(&b.username));
        list.truncate(MAX_MEMBERS);
        Ok(list)
    }

    /// Whether `fingerprint` is refused. The operator's configured owner never
    /// is: that setting is their way back in.
    pub(super) fn is_banned(&self, fingerprint: Option<&str>) -> bool {
        fingerprint.is_some()
            && fingerprint != self.owner_fingerprint.as_deref()
            && self
                .removed
                .values()
                .any(|r| r.banned && r.member.fingerprint.as_deref() == fingerprint)
    }

    /// Delete the message `seq` of `thread`: its author may, and so may an
    /// admin in a channel, unless the author's role is at or above their own.
    /// DMs only by their author, since no admin sees them.
    ///
    /// The envelope keeps its place with [`DELETED_MESSAGE_TEXT`] for content:
    /// clients merge history on `seq`, so a gap or renumbering would confuse
    /// them. Returns it with the DM's other side, for delivery.
    pub fn delete_message(
        &mut self,
        actor: Uuid,
        thread: Uuid,
        seq: u64,
    ) -> Result<(Envelope, Option<Uuid>), String> {
        self.with_tx_or_undo(|s| s.delete_message_in_tx(actor, thread, seq))
    }

    fn delete_message_in_tx(
        &mut self,
        actor: Uuid,
        thread: Uuid,
        seq: u64,
    ) -> Result<(Envelope, Option<Uuid>), String> {
        // One answer for "no such message" and "not yours to see".
        let unknown = || "that message no longer exists".to_string();
        let is_channel = self.channel(thread).is_some();
        let dm_peer = if is_channel {
            if !self.member_can_read_channel(actor, thread) {
                return Err(unknown());
            }
            None
        } else {
            let peer = self
                .members
                .keys()
                .chain(self.removed.keys())
                .copied()
                .find(|m| messenger_core::party::dm_thread_id(actor, *m) == thread);
            Some(peer.ok_or_else(unknown)?)
        };
        let mut env = self
            .find_message(thread, is_channel, seq)
            .ok_or_else(unknown)?;
        let actor_role = self.role_of(actor);
        let moderates =
            is_channel && actor_role.is_admin() && self.role_of(env.sender) < actor_role;
        if env.sender != actor && !moderates {
            return Err("you may not delete this message".to_string());
        }
        if env.is_deleted() {
            return Err("that message is already deleted".to_string());
        }

        let old = std::mem::replace(
            &mut env.payload,
            MessagePayload::Text(DELETED_MESSAGE_TEXT.to_string()),
        );
        // Written first: a deletion that did not reach the disk would come
        // back at the next restart.
        if is_channel {
            self.persist_message(&env)?;
        } else {
            self.persist_dm(thread, &env)?;
        }
        let history = match self.channels.iter_mut().find(|c| c.id == thread) {
            Some(c) => Some(&mut c.history),
            None => self.dm_threads.get_mut(&thread).map(|t| &mut t.history),
        };
        if let Some(history) = history {
            history.replace(&env);
        }
        // The file it shared goes with it.
        if let MessagePayload::File(meta) = old {
            let shared = self.file_refs.iter().position(|r| {
                r.hash == meta.hash && r.location == thread && r.uploader == env.sender
            });
            if let Some(index) = shared {
                self.drop_file_ref(index);
            }
        }
        if env.sender != actor {
            let place = self.channel(thread).map_or("", |c| c.name.as_str());
            let detail = format!(
                "deleted a message from {} in #{place}",
                self.username_of(env.sender)
            );
            self.record_audit(actor, "message.delete", &detail);
        }
        Ok((env, dm_peer))
    }

    /// One stored envelope, from memory or the database.
    fn find_message(&self, thread: Uuid, is_channel: bool, seq: u64) -> Option<Envelope> {
        let since = seq.checked_sub(1)?;
        let (table, history) = if is_channel {
            (ThreadTable::Channel(thread), &self.channel(thread)?.history)
        } else {
            (
                ThreadTable::Dm(thread),
                &self.dm_threads.get(&thread)?.history,
            )
        };
        let resident = history.after(since).next().cloned();
        let found = match &self.db {
            Some(conn) if !history.covers(since) => {
                load_page(conn, table, since).ok()?.into_iter().next()
            }
            _ => resident,
        };
        found.filter(|e| e.seq == seq)
    }
}
