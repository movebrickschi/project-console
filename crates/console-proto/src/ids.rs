//! Stable identifiers used across the wire protocol.

use std::fmt;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

macro_rules! string_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(
            Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, TS,
        )]
        pub struct $name(pub String);

        impl $name {
            /// Creates an identifier from its wire representation.
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            /// Returns the identifier as a string slice.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                self.as_str()
            }
        }
    };
}

string_id!(
    /// Unique project identifier.
    ProjectId
);
string_id!(
    /// Unique command definition identifier.
    CommandId
);
string_id!(
    /// Unique process run identifier.
    RunId
);
string_id!(
    /// Unique authenticated client session identifier.
    SessionId
);
string_id!(
    /// Unique event subscription identifier.
    SubscriptionId
);
string_id!(
    /// Unique SSH host identifier.
    HostId
);
string_id!(
    /// Unique interactive SSH session identifier.
    SshSessionId
);
string_id!(
    /// Unique remote process watch identifier.
    ProcessWatchId
);
string_id!(
    /// Unique alert notification channel identifier.
    NotifyChannelId
);
string_id!(
    /// Unique local shell (PTY) session identifier.
    ShellSessionId
);
string_id!(
    /// Unique SFTP file-manager session identifier.
    SftpSessionId
);
string_id!(
    /// Unique SFTP file transfer identifier.
    SftpTransferId
);
string_id!(
    /// UTC RFC 3339 timestamp.
    UtcTimestamp
);
