//! Web build stand-in for downloads.rs: a browser tab has no Downloads
//! folder to look in, so there is nothing to suggest and no setting.

use std::path::PathBuf;
use std::rc::Rc;

use nsh_core::prelude::*;

#[derive(Clone, Copy)]
pub struct Dl;

impl Dl {
    pub fn new() -> Self {
        Dl
    }

    pub fn start(self) {}

    pub fn banner(self, _import: Rc<dyn Fn(Vec<PathBuf>)>, _review: Rc<dyn Fn(Vec<PathBuf>)>) -> impl IntoElement {
        view()
    }

    pub fn settings_card(self) -> impl IntoElement {
        crate::ui::desktop_only("Downloads", "Suggesting new bank exports from the Downloads folder is in the desktop app.")
    }
}

impl Default for Dl {
    fn default() -> Self {
        Self::new()
    }
}
