//! Download-queue automation: import finished downloads the *arr could not
//! import when predatarr can show they beat the current file, and remove
//! stale downloads (docs/specs/queue-automation.md).

pub mod claims;
pub mod classify;
pub mod engine;
pub mod grab_gate;
pub mod verify;
