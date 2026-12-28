//! M4: quarantine, restore and purge (SPEC M4, `docs/plans/m4-quarantine.md`).
//!
//! - `guard`: whether the app may change the disk at all (token, debug TestZone), and the
//!   user's quarantine folder (S4); later the one-app mutex.
//! - `fsops`: the handle-based operations that change the disk; each takes a
//!   `guard::DiskWrite`.
//! - `store`: the records (SQLite), manifests and reconcile.

pub mod fsops;
pub mod guard;
pub mod store;
