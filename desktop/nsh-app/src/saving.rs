//! What a page says about a setting it sent to the server
//! (`anser_core::user_settings`): "Saving…" until the server answers, then
//! that it is saved, or why not, with Retry. Never "saved" before that.

use std::rc::Rc;

use anser_core::user_settings::{self, Status};
use nsh_core::prelude::*;

use crate::ui::{self, Btn};
use crate::zoom::px;

/// `said` (what the page did, "" for nothing to add) and where the write
/// stands. Without `said`, only a write on its way or in trouble is told.
pub fn says(said: Option<&str>, status: Option<&Status>) -> Option<String> {
    let trim = |why: &str| why.trim_end_matches('.').to_string();
    let tail = match status {
        Some(Status::Saving) => "Saving…".to_string(),
        Some(Status::Saved) if said.is_some() => "Saved to the server.".to_string(),
        Some(Status::NotSaved(why)) => format!("Not saved yet: {}.", trim(why)),
        Some(Status::Refused(why)) => format!("Not saved: {}.", trim(why)),
        _ => String::new(),
    };
    let line = [said.unwrap_or_default(), &tail].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
    (!line.is_empty()).then_some(line)
}

/// Bumps when a write is answered or retried: every line draws again.
fn answered() -> Signal<u32> {
    thread_local! {
        static ANSWERED: Signal<u32> = Owner::detached().run(|| signal(0));
    }
    ANSWERED.with(|s| *s)
}

/// A setting was just sent: the lines say so at once.
pub fn sent() {
    answered().update(|n| *n += 1);
}

/// The line for `key`; `retry` replaces sending the value again.
pub fn line(key: &'static str, said: Option<String>, retry: Option<Rc<dyn Fn()>>) -> AnyElement {
    let tick = answered();
    dynamic(move || {
        let _ = tick.get();
        let status = user_settings::status(key);
        if status == Some(Status::Saving) {
            ui::task(async move {
                let _ = user_settings::settled(key).await;
                tick.update(|n| *n += 1);
            });
        }
        let Some(words) = says(said.as_deref(), status.as_ref()) else { return vec![] };
        let failed = matches!(status, Some(Status::NotSaved(_) | Status::Refused(_)));
        let retry = retry.clone();
        vec![view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(ui::caption_wrap(words).when(failed, |t| t.text_color(ui::money_out())))
            .when(matches!(status, Some(Status::NotSaved(_))), |v| v.child(ui::button("Retry", None, Btn::Outline, move || {
                match &retry {
                    Some(f) => f(),
                    None => user_settings::retry(key),
                }
                tick.update(|n| *n += 1);
            })))
            .into_element()]
    })
    .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_saved_before_the_answer() {
        assert_eq!(says(Some("Added \u{201c}Rent\u{201d}."), Some(&Status::Saving)).unwrap(), "Added \u{201c}Rent\u{201d}. Saving…");
        assert_eq!(says(Some(""), Some(&Status::Saved)).unwrap(), "Saved to the server.");
        assert_eq!(says(None, Some(&Status::Saved)), None);
        assert_eq!(says(None, Some(&Status::NotSaved("offline.".into()))).unwrap(), "Not saved yet: offline.");
        assert_eq!(says(Some("3 budgets."), Some(&Status::Refused("too large".into()))).unwrap(), "3 budgets. Not saved: too large.");
        assert_eq!(says(None, None), None);
    }
}
