//! Web build stand-in for backups.rs: archives are files on this computer.

use std::rc::Rc;

use nsh_core::prelude::*;

#[derive(Clone, Copy)]
pub struct Backups;

impl Backups {
    pub fn new() -> Self {
        Backups
    }
}

impl Default for Backups {
    fn default() -> Self {
        Self::new()
    }
}

pub fn render(_b: Backups, _admin: bool, _synced: Rc<dyn Fn()>) -> View {
    crate::ui::desktop_only("Backups", "Saving and restoring .finance archives, and the backup key, are in the desktop app.")
}
