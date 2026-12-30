//! Memory that was asked for and is no longer used goes back to the system
//! when the program says so: only it knows with what allocator it was made.

use std::sync::OnceLock;

static HOW: OnceLock<fn()> = OnceLock::new();

/// How this program gives back what it does not use.
pub fn set_how(how: fn()) {
    let _ = HOW.set(how);
}

/// For after something large: it takes some milliseconds.
pub fn give_back() {
    if let Some(how) = HOW.get() {
        how();
    }
}
