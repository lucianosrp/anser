//! Web build stand-in for doctor.rs: the checks probe the tailnet, the GPU,
//! the replica and local files, none of which a browser tab can reach.

use std::rc::Rc;

use nsh_core::prelude::*;

#[derive(Clone, Copy)]
pub struct Doc;

impl Doc {
    pub fn new() -> Self {
        Doc
    }

    pub fn run(self) {}

    pub fn stale(self) {}

    pub fn synced(self) {}
}

impl Default for Doc {
    fn default() -> Self {
        Self::new()
    }
}

/// What the page's buttons reach outside it.
pub struct Links {
    pub sync: Rc<dyn Fn()>,
    pub upload: Rc<dyn Fn()>,
    pub account: Rc<dyn Fn()>,
}

pub fn render(_doc: Doc, _links: Links) -> Vec<AnyElement> {
    vec![crate::ui::desktop_only("Doctor", "Tailnet, replica, GPU and install checks need the machine itself; a browser tab can't see them. The desktop app runs them.").into_element()]
}
