//! Web build stand-in for unlock.rs: the browser keeps no encrypted copy.

use std::path::PathBuf;
use std::rc::Rc;

use nsh_core::prelude::*;

#[derive(Clone, Copy)]
pub struct Lock;

impl Lock {
    pub fn new() -> Self {
        Lock
    }
}

impl Default for Lock {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn extra_files() -> Vec<PathBuf> {
    Vec::new()
}

pub fn render(_lock: Lock, _opened: Rc<dyn Fn()>, _resync: Rc<dyn Fn()>) -> View {
    view()
}
