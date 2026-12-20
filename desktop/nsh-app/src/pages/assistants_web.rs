//! Web build stand-in for assistants.rs: connecting a local assistant to the
//! server's MCP endpoint is set up from the desktop app.

use nsh_core::prelude::*;

#[derive(Clone, Copy)]
pub struct Mcp;

impl Mcp {
    pub fn new() -> Self {
        Mcp
    }

    pub fn forget(self) {}
}

impl Default for Mcp {
    fn default() -> Self {
        Self::new()
    }
}

pub fn render(_m: Mcp) -> View {
    crate::ui::desktop_only("Assistants", "Connecting an assistant (its MCP key and config) is in the desktop app.")
}
