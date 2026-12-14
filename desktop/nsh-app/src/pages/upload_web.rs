//! Web build stand-in for the Upload page: it parses files on this computer
//! with the engine. (The browser's file picker and POST /api/preview, as the
//! GPUI web build does, are the way to give it back.)

use std::path::PathBuf;
use std::rc::Rc;

use nsh_core::prelude::*;

use crate::store::Store;

#[derive(Clone)]
pub struct Hooks {
    pub saved: Rc<dyn Fn()>,
    pub supported: Rc<dyn Fn()>,
}

#[derive(Clone, Copy)]
pub struct Up {
    pub over: Signal<bool>,
}

impl Up {
    pub fn new() -> Self {
        Up { over: signal(false) }
    }

    pub fn add(self, _paths: Vec<PathBuf>, _hooks: Hooks) {}

    pub fn add_held(self, _paths: Vec<PathBuf>, _hooks: Hooks) {}
}

impl Default for Up {
    fn default() -> Self {
        Self::new()
    }
}

pub mod model {
    use std::path::PathBuf;

    pub fn path_of_uri(_uri: &str) -> Option<PathBuf> {
        None
    }
}

pub fn render(_s: &Store, _up: Up, _hooks: Hooks) -> Vec<AnyElement> {
    vec![crate::ui::desktop_only("Upload", "Sending bank exports is in the desktop app for now: drop the files there, or use the web app's Upload.").into_element()]
}

pub fn drag_overlay(_over: Signal<bool>) -> View {
    view()
}
