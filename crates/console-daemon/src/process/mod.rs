//! Managed process-tree lifecycle.

mod containment;
mod manager;
mod spawn;

pub(crate) use manager::{ProcessManager, ProcessManagerError};
