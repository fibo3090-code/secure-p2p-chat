//! TUI command language: every action is reachable as a `:`-prefixed command.
//! The command line and overlay shortcuts both produce `TuiCommand`s, which all
//! funnel through `TuiApp::execute_command`.

/// A parsed command ready for execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TuiCommand {
    // --- connections ---
    Host(Option<u16>),
    Connect {
        host: String,
        port: u16,
    },
    HostRelay {
        relay: String,
        token: Option<String>,
    },
    ConnectRelay {
        relay: String,
        token: String,
    },
    Disconnect,
    StopHost,
    /// Set (or clear, when `None`) the P2P connection password.
    ConnectionPassword(Option<String>),
    /// Lock (`true`) or unlock (`false`) the conversation against new connections.
    Lock(bool),

    // --- contacts ---
    Contacts,
    ContactAdd {
        name: String,
        address: String,
        fingerprint: Option<String>,
    },
    ContactConnect(String),
    ContactRemove(String),
    ContactRename {
        target: String,
        new_name: String,
    },

    // --- invites ---
    Invite(Option<String>),
    InviteRelay(String),
    Import(String),

    // --- files ---
    Send(String),
    Transfers,
    AcceptFile,
    DeclineFile,

    // --- identity ---
    Name(String),
    Backup(String),

    // --- chat management ---
    Rename(String),
    DeleteChat,
    ClearHistory,
    /// Move an unreadable history file aside and start a new, empty one.
    HistoryReset,
    /// Delete everything on this device (password-checked, then confirmed).
    Wipe {
        password: String,
    },

    // --- identity / security ---
    Identity,
    Verify(bool),
    Unlock(Option<String>),
    SetPassword(String),
    ChangePassword {
        current: String,
        new: String,
    },

    // --- party servers ---
    PartyConnect {
        address: String,
        username: String,
        password: Option<String>,
    },
    /// Accept the server identity shown by the last `:party-connect` and join;
    /// the credentials are only sent after this out-of-band check.
    PartyTrust,
    PartyPost(String),
    /// DM a member (by username or `#index`) on the current Party server.
    PartyDm {
        target: String,
        text: String,
    },
    PartyCreateChannel(String),
    PartySendFile(String),
    /// Download a shared file (by name or hash prefix) to the download dir.
    PartyDownload(String),
    PartyPane,
    /// Refresh the shared-file listing and storage usage.
    PartyFiles,
    /// Delete a shared file by name or hash.
    PartyDeleteFile(String),
    /// Change a member's role: `<username> <guest|member|admin>`.
    PartyRole {
        username: String,
        role: String,
    },
    /// Change a channel's access: `<#channel> <public|private|locked|announce> [members…]`.
    PartyChannelAccess {
        channel: String,
        kind: String,
        members: Vec<String>,
    },
    /// Delete a channel and its history.
    PartyDeleteChannel(String),
    /// Show the server's activity log (admins only).
    PartyAudit,
    PartyStatus,

    // --- settings ---
    Settings,
    Set {
        key: String,
        value: String,
    },

    // --- app ---
    Diagnostics,
    Logs,
    Help(Option<String>),
    Quit,
    ForceQuit,
}

/// (name, usage, description): renders `:help` and supplies usage errors.
pub const COMMANDS: &[(&str, &str, &str)] = &[
    ("host", ":host [port]", "Start listening for an incoming peer"),
    ("connect", ":connect <host[:port]>", "Connect to a hosting peer"),
    (
        "host-relay",
        ":host-relay <relay[:port]> [token]",
        "Host through a relay; copies an invite link",
    ),
    (
        "connect-relay",
        ":connect-relay <relay[:port]> <token>",
        "Connect to a peer through a relay",
    ),
    ("disconnect", ":disconnect", "Close the selected chat's connection (the chat and its history are kept)"),
    ("stop-host", ":stop-host", "Stop listening (tear down the host)"),
    (
        "connection-password",
        ":connection-password [password]",
        "Set/clear the P2P connection password (host requires it; client supplies it)",
    ),
    (
        "lock",
        ":lock <on|off>",
        "Lock the conversation against new connections (on) or unlock (off)",
    ),
    ("contacts", ":contacts", "Open the contacts list"),
    (
        "contact-add",
        ":contact-add <name> <host:port> [fingerprint]",
        "Save a new contact",
    ),
    (
        "contact-connect",
        ":contact-connect <name|#>",
        "Connect to a saved contact",
    ),
    ("contact-remove", ":contact-remove <name|#>", "Delete a saved contact"),
    (
        "contact-rename",
        ":contact-rename <name|#> <new name>",
        "Rename a saved contact",
    ),
    (
        "invite",
        ":invite [host:port]",
        "Generate a signed invite link (copied to clipboard)",
    ),
    (
        "invite-relay",
        ":invite-relay <relay[:port]>",
        "Host via relay and generate an invite link",
    ),
    ("import", ":import <invite-link>", "Import an invite link as a contact"),
    ("send", ":send <path>", "Send a file to the selected chat"),
    ("transfers", ":transfers", "Show active file transfers"),
    ("accept", ":accept", "Accept the incoming file offer"),
    ("decline", ":decline", "Decline the incoming file offer"),
    ("name", ":name <name>", "Change your display name"),
    ("backup", ":backup <path>", "Export an encrypted identity backup"),
    (
        "party-connect",
        ":party-connect <host[:port]> <username> [password]",
        "Join a Party server",
    ),
    (
        "party-trust",
        ":party-trust",
        "Accept the community server identity shown by :party-connect and join",
    ),
    (
        "party-post",
        ":party-post <message>",
        "Post a message to the current Party channel",
    ),
    (
        "party-dm",
        ":party-dm <username|#> <message>",
        "Direct-message a member on the current Party server",
    ),
    (
        "party-create-channel",
        ":party-create-channel <name>",
        "Create a channel on the current Party server",
    ),
    (
        "party-send-file",
        ":party-send-file <path>",
        "Share a file in the current Party channel",
    ),
    (
        "party-download",
        ":party-download <name|hash>",
        "Save a shared Party file to your download folder",
    ),
    ("party-status", ":party-status", "Show joined Party servers"),
    (
        "party",
        ":party",
        "Open the Communities pane (channels, members, files)",
    ),
    (
        "party-files",
        ":party-files",
        "Refresh the shared-file list and your storage usage",
    ),
    (
        "party-delete-file",
        ":party-delete-file <name|hash>",
        "Delete a file you shared (or any, as an admin)",
    ),
    (
        "party-role",
        ":party-role <username> <guest|member|admin>",
        "Change a member's role (admins only)",
    ),
    (
        "party-channel-access",
        ":party-channel-access <#channel> <public|private|locked|announce> [members…]",
        "Change who can read and post in a channel (admins only)",
    ),
    (
        "party-delete-channel",
        ":party-delete-channel <#channel>",
        "Delete a channel and its history (admins only)",
    ),
    (
        "party-audit",
        ":party-audit",
        "Show the community's activity log (admins only)",
    ),
    ("rename", ":rename <title>", "Rename the selected chat"),
    ("delete", ":delete", "Delete the selected chat and its history (asks first)"),
    ("clear-history", ":clear-history", "Erase all chats and contacts"),
    (
        "history-reset",
        ":history-reset",
        "Keep an unreadable history file aside and start a new one",
    ),
    (
        "wipe",
        ":wipe <password>",
        "Delete your identity, history and communities from this device, then quit",
    ),
    ("identity", ":identity", "Show your name, fingerprint and safety grid"),
    ("verify", ":verify <accept|reject>", "Answer a pending fingerprint check"),
    ("unlock", ":unlock [password]", "Unlock a password-protected identity"),
    ("set-password", ":set-password <password>", "Set a password on a new identity"),
    (
        "change-password",
        ":change-password <current> <new>",
        "Change your password (needs the current one)",
    ),
    ("settings", ":settings", "Open the settings panel"),
    (
        "set",
        ":set <key> <value>",
        "Change a setting (download-dir, notifications, typing, mdns, auto-accept, theme, auto-host, listen-port)",
    ),
    ("diagnostics", ":diagnostics", "Export a diagnostics bundle"),
    ("logs", ":logs", "Copy the event log to the clipboard"),
    ("help", ":help [command]", "Show this help"),
    ("quit", ":quit", "Save and exit (alias :q)"),
];

/// (alias, canonical name) for the non-canonical names the parser accepts.
pub const COMMAND_ALIASES: &[(&str, &str)] = &[
    ("party-channel", "party-create-channel"),
    ("diag", "diagnostics"),
    ("?", "help"),
    ("q", "quit"),
    ("quit!", "quit"),
    ("q!", "quit"),
];

pub fn command_help(name: &str) -> Option<(&'static str, &'static str, &'static str)> {
    let wanted = name.trim().trim_start_matches(':').to_ascii_lowercase();
    let canonical = COMMAND_ALIASES
        .iter()
        .find_map(|(alias, target)| (*alias == wanted).then_some(*target))
        .unwrap_or(wanted.as_str());
    COMMANDS
        .iter()
        .copied()
        .find(|(name, _, _)| *name == canonical)
}

pub fn parse_bool(value: &str) -> std::result::Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "1" | "enable" | "enabled" => Ok(true),
        "off" | "false" | "0" | "disable" | "disabled" => Ok(false),
        other => Err(format!("Expected on/off, got '{}'", other)),
    }
}

/// The arguments after a command word. Usage errors come from [`COMMANDS`],
/// so `:help` and a malformed command's error cannot disagree.
struct Args<'a> {
    cmd: &'a str,
    words: std::str::SplitWhitespace<'a>,
    /// Everything after the command word, spaces preserved (trimmed).
    rest: &'a str,
    /// Set once a free-text argument has taken the rest of the line, after
    /// which leftover words are that text, not extra arguments.
    took_rest: std::cell::Cell<bool>,
}

impl<'a> Args<'a> {
    fn usage(&self) -> String {
        match command_help(self.cmd) {
            Some((_, usage, _)) => format!("Usage: {usage}"),
            None => format!("Usage: :help {}", self.cmd),
        }
    }

    fn next(&mut self) -> Option<&'a str> {
        self.words.next()
    }

    /// The next word, or the command's usage as the error.
    fn word(&mut self) -> Result<&'a str, String> {
        self.words.next().ok_or_else(|| self.usage())
    }

    fn opt_string(&mut self) -> Option<String> {
        self.words.next().map(str::to_string)
    }

    /// The whole remainder of the line (it may contain spaces), required.
    fn text(&self) -> Result<String, String> {
        self.took_rest.set(true);
        non_empty(self.rest, || self.usage())
    }

    /// Everything after the first `n` words, spaces inside kept — for a
    /// secret, which may be a passphrase. Taking one word cut
    /// `correct horse battery staple` down to `correct` (TUI-11).
    fn rest_after(&self, n: usize) -> Option<String> {
        self.took_rest.set(true);
        let mut rest = self.rest;
        for _ in 0..n {
            rest = rest.trim_start();
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            rest = &rest[end..];
        }
        let rest = rest.trim();
        (!rest.is_empty()).then(|| rest.to_string())
    }

    /// The required remainder after `first` (already taken with
    /// [`Self::word`]), for `<target> <free text>` commands.
    fn text_after(&self, first: &str) -> Result<String, String> {
        self.took_rest.set(true);
        non_empty(self.rest[first.len()..].trim(), || self.usage())
    }
}

fn non_empty(s: &str, usage: impl FnOnce() -> String) -> Result<String, String> {
    if s.is_empty() {
        Err(usage())
    } else {
        Ok(s.to_string())
    }
}

/// What of `raw` may go into the command history: the line itself, or — for
/// a command that carries a secret — the line without it. Recalling a typed
/// password with ↑, or reading it off the screen later, was TUI-11.
pub fn history_entry(raw: &str) -> String {
    let line = raw.trim().trim_start_matches(':').trim();
    let mut words = line.split_whitespace();
    let cmd = words.next().unwrap_or_default();
    let keep = match cmd {
        "unlock" | "set-password" | "change-password" | "connection-password" => 0,
        "party-connect" => 2,
        _ => return raw.to_string(),
    };
    let kept: Vec<&str> = std::iter::once(cmd).chain(words.take(keep)).collect();
    format!(":{}", kept.join(" "))
}

/// Parse a raw command-line string (with or without the leading `:`).
pub fn parse_command(raw: &str) -> std::result::Result<TuiCommand, String> {
    use TuiCommand as C;

    let input = raw.trim().trim_start_matches(':').trim();
    if input.is_empty() {
        return Err("Empty command. Try :help".to_string());
    }
    let mut words = input.split_whitespace();
    let cmd = words.next().unwrap_or_default();
    let mut a = Args {
        cmd,
        words,
        rest: input[cmd.len()..].trim(),
        took_rest: std::cell::Cell::new(false),
    };

    let parsed = match cmd {
        "host" => C::Host(
            a.next()
                .map(|p| {
                    p.parse::<u16>()
                        .map_err(|_| "Invalid port. Example: :host 9000".to_string())
                })
                .transpose()?,
        ),
        "connect" => {
            let target = a.word()?;
            let (host, port) = crate::util::parse_host_port(target, Some(crate::PORT_DEFAULT))
                .map_err(|e| format!("{e} in '{target}'"))?;
            C::Connect { host, port }
        }
        "host-relay" => C::HostRelay {
            relay: a.word()?.to_string(),
            token: a.opt_string(),
        },
        "connect-relay" => C::ConnectRelay {
            relay: a.word()?.to_string(),
            token: a.word()?.to_string(),
        },
        "disconnect" => C::Disconnect,
        "stop-host" => C::StopHost,
        "connection-password" => C::ConnectionPassword(a.rest_after(0)),
        "lock" => C::Lock(parse_bool(a.word()?)?),

        "contacts" => C::Contacts,
        "contact-add" => C::ContactAdd {
            name: a.word()?.to_string(),
            address: a.word()?.to_string(),
            fingerprint: a.opt_string(),
        },
        "contact-connect" => C::ContactConnect(a.word()?.to_string()),
        "contact-remove" => C::ContactRemove(a.word()?.to_string()),
        "contact-rename" => {
            let target = a.word()?;
            C::ContactRename {
                target: target.to_string(),
                new_name: a.text_after(target)?,
            }
        }

        "invite" => C::Invite(a.opt_string()),
        "invite-relay" => C::InviteRelay(a.word()?.to_string()),
        "import" => C::Import(a.text()?),

        "send" => C::Send(a.text()?),
        "transfers" => C::Transfers,
        "accept" => C::AcceptFile,
        "decline" => C::DeclineFile,
        "name" => C::Name(a.text()?),
        "backup" => C::Backup(a.text()?),

        "party-connect" => C::PartyConnect {
            address: a.word()?.to_string(),
            username: a.word()?.to_string(),
            password: a.rest_after(2),
        },
        "party-trust" => C::PartyTrust,
        "party-post" => C::PartyPost(a.text()?),
        "party-dm" => {
            let target = a.word()?;
            C::PartyDm {
                target: target.to_string(),
                text: a.text_after(target)?,
            }
        }
        "party-create-channel" | "party-channel" => C::PartyCreateChannel(a.text()?),
        "party-send-file" => C::PartySendFile(a.text()?),
        "party-download" => C::PartyDownload(a.text()?),
        "party-status" => C::PartyStatus,
        "party" => C::PartyPane,
        "party-files" => C::PartyFiles,
        "party-audit" => C::PartyAudit,
        "party-delete-file" => C::PartyDeleteFile(a.text()?),
        "party-delete-channel" => {
            C::PartyDeleteChannel(a.text()?.trim_start_matches('#').to_string())
        }
        "party-role" => C::PartyRole {
            username: a.word()?.to_string(),
            role: a.word()?.to_ascii_lowercase(),
        },
        "party-channel-access" => C::PartyChannelAccess {
            channel: a.word()?.trim_start_matches('#').to_string(),
            kind: a.word()?.to_ascii_lowercase(),
            members: a.words.by_ref().map(str::to_string).collect(),
        },

        "rename" => C::Rename(a.text()?),
        "delete" => C::DeleteChat,
        "clear-history" => C::ClearHistory,
        "history-reset" => C::HistoryReset,
        "wipe" => C::Wipe {
            password: a.text()?,
        },

        "identity" => C::Identity,
        "verify" => match a.word()?.to_ascii_lowercase().as_str() {
            "accept" | "y" | "ok" => C::Verify(true),
            "reject" | "n" | "deny" => C::Verify(false),
            other => return Err(format!("Expected accept or reject, got '{}'", other)),
        },
        "unlock" => C::Unlock(a.rest_after(0)),
        "set-password" => C::SetPassword(a.rest_after(0).ok_or_else(|| a.usage())?),
        "change-password" => C::ChangePassword {
            current: a.word()?.to_string(),
            new: a.word()?.to_string(),
        },

        "settings" => C::Settings,
        "set" => {
            let key = a.word()?;
            C::Set {
                key: key.to_ascii_lowercase(),
                value: a.text_after(key)?,
            }
        }

        "diagnostics" | "diag" => C::Diagnostics,
        "logs" => C::Logs,
        "help" | "?" => C::Help(a.opt_string()),
        "quit" | "q" => C::Quit,
        "quit!" | "q!" => C::ForceQuit,
        _ => return Err(format!("Unknown command: {}. Try :help", cmd)),
    };
    // A word nothing consumed is a mistake to report, never to drop: with the
    // port written after a space, `:connect 10.0.0.5 9000` dialled 12345.
    if !a.took_rest.get() {
        if let Some(extra) = a.next() {
            return Err(format!("Unexpected '{extra}'. {}", a.usage()));
        }
    }
    Ok(parsed)
}

/// Valid keys for `:set`, exposed for validation and help.
pub fn settings_keys() -> &'static [&'static str] {
    &[
        "download-dir",
        "notifications",
        "notification-content",
        "typing",
        "auto-accept",
        "auto-host",
        "upnp",
        "listen-port",
    ]
}

pub use parse_bool as parse_setting_bool;

#[cfg(test)]
mod tests {
    /// DOC-09: the user guide's command reference had fallen 15 commands
    /// behind `COMMANDS` (and described `:disconnect` as deleting the chat).
    /// Every command the TUI accepts is documented, and nothing documented is
    /// missing from the TUI.
    #[test]
    fn the_user_guide_documents_every_command() {
        let guide = include_str!("../../../docs/USER_GUIDE.md");
        let documented: std::collections::BTreeSet<&str> = guide
            .lines()
            .filter_map(|l| l.strip_prefix("  :"))
            .filter_map(|l| l.split([' ', '!']).next())
            .filter(|c| !c.is_empty())
            .collect();
        let known: std::collections::BTreeSet<&str> =
            super::COMMANDS.iter().map(|(name, _, _)| *name).collect();
        let undocumented: Vec<_> = known.difference(&documented).collect();
        let unknown: Vec<_> = documented.difference(&known).collect();
        assert!(
            undocumented.is_empty(),
            "missing from docs/USER_GUIDE.md: {undocumented:?}"
        );
        assert!(
            unknown.is_empty(),
            "documented but not a command: {unknown:?}"
        );
    }

    use super::*;
    use TuiCommand as C;

    fn p(raw: &str) -> TuiCommand {
        parse_command(raw).unwrap()
    }

    fn err(raw: &str) -> bool {
        parse_command(raw).is_err()
    }

    /// TUI-11: a secret is the rest of the line (a passphrase has spaces), and
    /// the command history keeps the line without it.
    #[test]
    fn a_password_is_the_rest_of_the_line_and_never_reaches_history() {
        assert_eq!(
            parse_command(":set-password correct horse battery staple").unwrap(),
            TuiCommand::SetPassword("correct horse battery staple".into())
        );
        assert_eq!(
            parse_command(":unlock  two words ").unwrap(),
            TuiCommand::Unlock(Some("two words".into()))
        );
        assert_eq!(
            parse_command(":party-connect host:1 ada pass with spaces").unwrap(),
            TuiCommand::PartyConnect {
                address: "host:1".into(),
                username: "ada".into(),
                password: Some("pass with spaces".into())
            }
        );
        assert_eq!(parse_command(":unlock").unwrap(), TuiCommand::Unlock(None));
        assert!(parse_command(":set-password").is_err());

        for (typed, kept) in [
            (":unlock hunter2 hunter2", ":unlock"),
            (":set-password correct horse", ":set-password"),
            (":change-password old new", ":change-password"),
            (":connection-password s3cret", ":connection-password"),
            (
                ":party-connect host:1 ada s3cret",
                ":party-connect host:1 ada",
            ),
            (":connect 10.0.0.1:9000", ":connect 10.0.0.1:9000"),
        ] {
            assert_eq!(history_entry(typed), kept, "{typed}");
        }
    }

    /// A word the parser does not use must be an error, not dropped. With the
    /// port written after a space, `:connect 10.0.0.5 9000` dialled the
    /// default port 12345 and said nothing.
    #[test]
    fn a_word_left_over_is_an_error_not_ignored() {
        for line in [
            ":connect 10.0.0.5 9000",
            ":host 9000 extra",
            ":connect-relay relay.example:1 token extra",
            ":stop-host now",
            ":quit please",
        ] {
            let err = parse_command(line).expect_err(line);
            assert!(err.contains("Usage"), "{line}: {err}");
        }
        // Free-text arguments still take the rest of the line.
        assert!(parse_command(":set name Ada Lovelace").is_ok());
        assert_eq!(
            parse_command(":connect 10.0.0.5:9000").unwrap(),
            TuiCommand::Connect {
                host: "10.0.0.5".into(),
                port: 9000
            }
        );
    }

    #[test]
    fn parses_connection_commands() {
        assert_eq!(p(":host 7777"), C::Host(Some(7777)));
        assert_eq!(p(":host"), C::Host(None));
        assert_eq!(
            p(":connect 10.0.0.1"),
            C::Connect {
                host: "10.0.0.1".into(),
                port: crate::PORT_DEFAULT
            }
        );
        assert_eq!(
            p(":connect-relay relay:23456 tok"),
            C::ConnectRelay {
                relay: "relay:23456".into(),
                token: "tok".into()
            }
        );
    }

    #[test]
    fn parses_party_file_commands() {
        assert_eq!(
            p(":party-send-file C:\\pics\\cat photo.png"),
            C::PartySendFile("C:\\pics\\cat photo.png".into()),
            "the whole rest (spaces included) is the path"
        );
        assert!(err(":party-send-file"));
        assert_eq!(
            p(":party-download cat photo.png"),
            C::PartyDownload("cat photo.png".into())
        );
        assert!(err(":party-download"));
    }

    #[test]
    fn parses_connection_password_and_lock() {
        let pw = format!("pw-{}", uuid::Uuid::new_v4());
        assert_eq!(
            p(&format!(":connection-password {pw}")),
            C::ConnectionPassword(Some(pw))
        );
        assert_eq!(p(":connection-password"), C::ConnectionPassword(None));
        assert_eq!(p(":lock on"), C::Lock(true));
        assert_eq!(p(":lock off"), C::Lock(false));
        assert!(err(":lock"));
    }

    #[test]
    fn parses_party_commands() {
        let party_pw = format!("pw-{}", uuid::Uuid::new_v4());
        assert_eq!(
            p(&format!(":party-connect 10.0.0.5:9000 alice {party_pw}")),
            C::PartyConnect {
                address: "10.0.0.5:9000".into(),
                username: "alice".into(),
                password: Some(party_pw),
            }
        );
        assert_eq!(
            p(":party-connect 10.0.0.5 bob"),
            C::PartyConnect {
                address: "10.0.0.5".into(),
                username: "bob".into(),
                password: None,
            }
        );
        assert_eq!(
            p(":party-post hello everyone"),
            C::PartyPost("hello everyone".into())
        );
        assert_eq!(
            p(":party-dm alice hi there"),
            C::PartyDm {
                target: "alice".into(),
                text: "hi there".into()
            }
        );
        assert!(err(":party-dm alice"));
        for raw in [":party-create-channel random", ":party-channel random"] {
            assert_eq!(p(raw), C::PartyCreateChannel("random".into()));
        }
        assert!(err(":party-create-channel"));
        assert_eq!(p(":party-status"), C::PartyStatus);
        assert!(err(":party-connect 10.0.0.5"));
        assert!(err(":party-post"));
    }

    #[test]
    fn parses_contact_commands() {
        assert_eq!(
            p(":contact-add Alice 1.2.3.4:9000 ab12"),
            C::ContactAdd {
                name: "Alice".into(),
                address: "1.2.3.4:9000".into(),
                fingerprint: Some("ab12".into())
            }
        );
        assert_eq!(
            p(":contact-rename 2 New Name"),
            C::ContactRename {
                target: "2".into(),
                new_name: "New Name".into()
            }
        );
    }

    #[test]
    fn parses_set_and_verify() {
        assert_eq!(
            p(":set notifications off"),
            C::Set {
                key: "notifications".into(),
                value: "off".into()
            }
        );
        assert_eq!(p(":verify accept"), C::Verify(true));
        assert_eq!(p(":verify reject"), C::Verify(false));
        assert!(err(":verify maybe"));
    }

    #[test]
    fn import_and_send_preserve_remainder() {
        assert_eq!(
            p(":import chat-p2p://invite/v2/abc"),
            C::Import("chat-p2p://invite/v2/abc".into())
        );
        assert_eq!(
            p(":send C:/path with space/file.txt"),
            C::Send("C:/path with space/file.txt".into())
        );
    }

    #[test]
    fn rejects_unknown_and_empty() {
        assert!(err(":bogus"));
        assert!(err(":"));
        assert!(err(":rename"));
    }

    #[test]
    fn parses_quit_aliases() {
        assert_eq!(p(":q"), C::Quit);
        assert_eq!(p(":quit!"), C::ForceQuit);
    }

    #[test]
    fn parses_help_topics_and_command_aliases() {
        assert_eq!(p(":help connect"), C::Help(Some("connect".into())));
        assert_eq!(
            command_help("party-channel").unwrap().0,
            "party-create-channel"
        );
        assert_eq!(command_help(":q").unwrap().0, "quit");
        assert!(command_help("missing").is_none());
    }

    #[test]
    fn parses_ipv6_targets_without_losing_host_bits() {
        // The brackets are address syntax: a socket resolves "::1", not "[::1]".
        for (raw, port) in [
            (":connect ::1", crate::PORT_DEFAULT),
            (":connect [::1]:9000", 9000),
        ] {
            assert_eq!(
                p(raw),
                C::Connect {
                    host: "::1".into(),
                    port
                }
            );
        }
    }

    #[test]
    fn setting_bool_accepts_common_forms() {
        assert!(parse_setting_bool("on").unwrap());
        assert!(!parse_setting_bool("FALSE").unwrap());
        assert!(parse_setting_bool("maybe").is_err());
    }

    /// A malformed command answers with the same usage line `:help` shows.
    #[test]
    fn usage_errors_come_from_the_command_table() {
        for raw in [
            ":connect",
            ":contact-add bob",
            ":party-dm alice",
            ":set theme",
            ":party-channel",
            ":party-channel-access #ops",
        ] {
            let err = parse_command(raw).unwrap_err();
            let (_, usage, _) = command_help(raw.split_whitespace().next().unwrap()).unwrap();
            assert_eq!(err, format!("Usage: {usage}"), "for {raw}");
        }
    }

    #[test]
    fn parses_explicit_ports_help_and_channel_aliases() {
        assert_eq!(parse_command(":help").unwrap(), TuiCommand::Help(None));
        assert_eq!(
            parse_command(":connect 127.0.0.1:9001").unwrap(),
            TuiCommand::Connect {
                host: "127.0.0.1".into(),
                port: 9001,
            }
        );
        for alias in [":party-create-channel ops", ":party-channel ops"] {
            assert_eq!(
                parse_command(alias).unwrap(),
                TuiCommand::PartyCreateChannel("ops".into()),
                "{alias}"
            );
        }
    }

    /// A connect command is only ever built from something a socket can dial.
    #[test]
    fn a_connect_to_an_undialable_address_is_refused() {
        for line in [
            ":connect :abc",
            ":connect host:0",
            ":connect host:99999",
            ":connect []:80",
            ":connect http://example.com:80",
        ] {
            assert!(
                !matches!(parse_command(line), Ok(TuiCommand::Connect { .. })),
                "{line:?} produced a connect command"
            );
        }
    }

    /// Whatever is typed at the prompt, the parser answers with a command or
    /// an error — never a panic.
    #[test]
    fn edge_inputs_are_answered_not_crashed_on() {
        for line in [
            "",
            "::",
            ": ",
            ":connect :",
            ":connect [",
            ":host 99999",
            ":host -1",
            ":host abc",
            ":set notifications maybe",
            &format!(":rename {}", "😀".repeat(10_000)),
            &":".repeat(10_000),
            "\u{0}\u{1}\u{7f}",
        ] {
            let _ = parse_command(line);
        }
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(1000))]

        #[test]
        fn any_typed_line_parses_or_errors(line in ".{0,200}") {
            let _ = parse_command(&line);
            let _ = parse_command(&format!(":{line}"));
        }

        /// Random text rarely spells a command, so walk the real command words
        /// with arbitrary arguments rather than hoping to hit them.
        #[test]
        fn every_command_word_survives_any_arguments(
            idx in 0usize..64,
            args in "[ -~\u{00A0}-\u{FFFF}]{0,80}",
        ) {
            let words: Vec<&str> = COMMANDS.iter().map(|c| c.0).collect();
            let word = words[idx % words.len()];
            let _ = parse_command(&format!(":{word} {args}"));
        }
    }

    /// Every command word reaches its own command. (Most had no parse test at
    /// all, so deleting one — `:accept`, `:wipe`, `:change-password` — turned
    /// it into "Unknown command" with every test still green.)
    #[test]
    fn every_command_word_parses_to_its_command() {
        use TuiCommand as C;
        let s = |v: &str| v.to_string();
        let table: Vec<(&str, TuiCommand)> = vec![
            (":disconnect", C::Disconnect),
            (":contacts", C::Contacts),
            (":contact-connect Sam", C::ContactConnect(s("Sam"))),
            (":contact-remove Sam", C::ContactRemove(s("Sam"))),
            (":invite", C::Invite(None)),
            (
                ":invite 203.0.113.5:12345",
                C::Invite(Some(s("203.0.113.5:12345"))),
            ),
            (
                ":invite-relay relay.example:23456",
                C::InviteRelay(s("relay.example:23456")),
            ),
            (":transfers", C::Transfers),
            (":accept", C::AcceptFile),
            (":decline", C::DeclineFile),
            (":name Ada Lovelace", C::Name(s("Ada Lovelace"))),
            (
                ":backup /tmp/id backup.json",
                C::Backup(s("/tmp/id backup.json")),
            ),
            (":party-trust", C::PartyTrust),
            (":party", C::PartyPane),
            (":rename Mum and Dad", C::Rename(s("Mum and Dad"))),
            (":delete", C::DeleteChat),
            (":clear-history", C::ClearHistory),
            (":history-reset", C::HistoryReset),
            (
                ":wipe my pass phrase",
                C::Wipe {
                    password: s("my pass phrase"),
                },
            ),
            (":identity", C::Identity),
            (
                ":change-password old-one new-one",
                C::ChangePassword {
                    current: s("old-one"),
                    new: s("new-one"),
                },
            ),
            (":settings", C::Settings),
            (":diagnostics", C::Diagnostics),
            (":diag", C::Diagnostics),
            (":logs", C::Logs),
        ];
        for (line, expected) in table {
            assert_eq!(parse_command(line), Ok(expected), "{line}");
        }
    }
}
