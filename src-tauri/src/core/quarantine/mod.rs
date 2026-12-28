//! M4: quarantine, restore and purge (SPEC M4, `docs/plans/m4-quarantine.md`).
//!
//! - `guard`: whether the app may change the disk at all (token, debug TestZone; later the
//!   quarantine root and the one-app mutex).
//! - `fsops`: the handle-based operations that change the disk; each takes a
//!   `guard::DiskWrite`.

pub mod fsops;
pub mod guard;
