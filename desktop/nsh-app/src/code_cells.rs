//! The box for a one-time code (pairing, jumping back in, an invite): NSH's
//! `otp_input`, eight cells in two groups of four, as codes are written
//! (ABCD-EFGH). Typing, Backspace, a paste with or without the dash and a
//! phone's own code suggestion are the component's. Added here:
//!
//! * a character no code has (0, O, 1, I, L) does not stay in its cell;
//! * Enter, which `otp_input` does not report, asks to send the code again
//!   (a whole code sends itself: `anser_core::signin::CodeSubmit`).

use anser_core::signin::{CODE_LEN, clean_code};
use nsh_base::{OtpInput, OtpInputApi, OtpInputValidationType, otp_input, theme};
use nsh_core::element::{KeyOptions, component_ref, on_key_with};
use nsh_core::keymap::When;
use nsh_core::prelude::*;

use crate::ui;
use crate::zoom::{class_px, px};

/// Between the cells of a group, and between the groups.
const GAPS: (f32, f32) = (6., 14.);

#[derive(Debug, Clone, PartialEq, Props)]
pub struct CodeCellsProps {
    /// the code, clean; the app keeps it and sets it in `on_change`
    pub value: Prop<SharedString>,
    /// what screen readers call it
    pub label: Prop<SharedString>,
    /// a cell's width at most (narrower when there is no room)
    pub cell: Prop<f32>,
    /// take the keyboard when it appears
    #[prop(default)]
    pub auto_focus: Prop<bool>,
}

#[derive(Debug, Clone, PartialEq, Event)]
pub enum CodeCellsEvent {
    /// The code changed: only a code's own characters, eight at most.
    #[args(value)]
    Change(SharedString),
    /// Enter
    Submit,
}

#[component]
pub fn CodeCells(props: CodeCellsProps, cx: Scope<CodeCellsEvent>) -> impl IntoElement {
    // what the cells show: the code, or for a moment what was just typed
    let shown = signal(props.value.get_untracked());
    effect(move || shown.set(props.value.get()));
    let focused = signal(false);
    let started = stored(false);
    let cells = component_ref::<OtpInput>();
    let cell = props.cell.get_untracked();
    let width = cell * CODE_LEN as f32 + GAPS.0 * (CODE_LEN - 2) as f32 + GAPS.1;
    let radius = if crate::theme::terminal() { 0. } else { 7. };

    let changed = move |v: &SharedString| {
        let code = clean_code(v);
        shown.set(v.clone());
        if code != v.as_str() {
            // shown first, then taken out: a value that never moved would
            // leave the character in the component's own copy
            ui::task(async move { shown.set(clean_code(&shown.get_untracked()).into()) });
        }
        if code != props.value.get_untracked().as_str() {
            cx.emit(CodeCellsEvent::Change(code.into()));
        }
    };

    view()
        .w(px(width))
        .max_w(relative(1.0))
        .on_layout(move |_: &Bounds<Points>| {
            if props.auto_focus.get_untracked() && !started.replace(true) {
                if let Some(api) = cells.api::<OtpInputApi>() {
                    api.focus();
                }
            }
        })
        .child(
            otp_input()
                .component_ref(&cells)
                .length(CODE_LEN as u32)
                .groups(2u32)
                .validation_type(OtpInputValidationType::Alphanumeric)
                .accessibility_label(move || Some(props.label.get()))
                .flex_row().gap(px(GAPS.1))
                .group_class(format!("flex-1 flex-row gap-{}", class_px(GAPS.0)))
                .cell_class(format!(
                    "flex-1 h-{} items-center justify-center rounded-{} border border-input bg-background focus:border-primary",
                    class_px(cell * 1.18), class_px(radius)
                ))
                .cell_style(move |s| s.text_size(px(cell * 0.5)).font_family("monospace").font_weight(FontWeight::SEMIBOLD).text_color(theme().foreground))
                .caret_class(format!("w-{} h-{} bg-primary", class_px(2.), class_px(cell * 0.5)))
                .value(move || Some(shown.get()))
                .on_change(changed)
                .on_focus(move || focused.set(true))
                .on_blur(move || focused.set(false)),
        )
        // bound only while the cells have the keyboard
        .child(dynamic(move || {
            if focused.get() {
                let keys = KeyOptions { when: When::Always, for_focus: true, ..Default::default() };
                on_key_with("enter", keys, move |_| cx.emit(CodeCellsEvent::Submit));
            }
            Vec::<AnyElement>::new()
        }))
}
