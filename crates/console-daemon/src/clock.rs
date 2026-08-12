//! Shared wall-clock helpers for persisted entities and RPC responses.

use console_proto::UtcTimestamp;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub(crate) fn utc_now() -> UtcTimestamp {
    let value = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .expect("the current UTC timestamp must be representable as RFC 3339");
    UtcTimestamp::new(value)
}
