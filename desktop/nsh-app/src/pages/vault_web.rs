//! Web build stand-in for vault.rs: the browser keeps no copy on disk, so
//! there is nothing to encrypt or unlock.

use std::rc::Rc;

use nsh_core::prelude::*;

#[derive(Clone, Copy)]
pub struct Vault;

impl Vault {
    pub fn new() -> Self {
        Vault
    }
}

impl Default for Vault {
    fn default() -> Self {
        Self::new()
    }
}

pub fn card(_v: Vault, _resync: Rc<dyn Fn()>) -> View {
    crate::ui::desktop_only("This computer's copy", "The browser keeps no copy on disk, so there is nothing to encrypt here. The desktop app has this.")
}
