//! The wizard's screen: the mark, one centred card per step, the progress.
//! On the phone layout (`shell::compact()`) the card takes the width and
//! scrolls, a progress bar sits above it, and the buttons stack full width in
//! a bar at the bottom of the window, under the thumb whatever the card holds.

use std::rc::Rc;

use anser_core::onboarding::{Group, Place, Protect, Step, Wizard};
use anser_core::signin::Signup;
use nsh_base::theme;
use nsh_core::element::input;
use nsh_core::prelude::*;

use super::{Wiz, android};
use crate::code_cells::code_cells;
use crate::ui::{self, Btn, ts};
use crate::zoom::px;
use crate::{icon, logo, shell};

/// The app's name, for the welcome card (one place to change).
const APP_NAME: &str = "Anser";
/// The card's width, at most, and its least height (the cards don't jump).
const CARD: f32 = 520.;
const CARD_MIN_H: f32 = 400.;
/// The welcome card's italic accent line (Noto Serif Italic, OFL, subset).
const ACCENT_FONT: &str = "Noto Serif";
const ACCENT_BYTES: &[u8] = include_bytes!("../../assets/fonts/NotoSerif-Italic-subset.ttf");

/// The wizard, over the whole window.
pub fn render(wiz: Wiz) -> View {
    let _ = nsh_core::element::register_font(ACCENT_BYTES);
    view().flex_1().w_full().h_full().relative()
        .child(dynamic(move || vec![screen(wiz).into_element()]))
}

/// Tall enough to press with a thumb on the phone layout.
fn touch() -> f32 {
    if shell::compact() { 46. } else { 36. }
}

// ---------------------------------------------------------------------------
// the screen
// ---------------------------------------------------------------------------

fn screen(wiz: Wiz) -> View {
    let t = theme();
    let compact = shell::compact();
    let _ = wiz.filled.get();
    let w = wiz.w.get();
    let welcome = w.step == Step::Welcome;
    // signing in is the way in: no leaving it
    let gate = w.step == Step::SignIn && !w.paired;
    let (n, of) = w.progress();
    // turned away from a set-up server: one card, no count
    let counted = !welcome && !(gate && wiz.close_when_set_up.get()) && of > 1;
    let (title, lede) = heading(wiz, &w);
    let note = wiz.note.get();
    let actions = actions(wiz, &w);

    let mark = view().flex_row().items_center().gap(px(8.0))
        .child(ui::dot(t.primary, 9.0))
        .child(text(APP_NAME).text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD));

    let card = if welcome {
        welcome_text(title, lede, compact)
    } else {
        let head = view().gap(px(8.0))
            .child(text(title).text_size(px(if compact { 22.0 } else { 26.0 })).font_weight(FontWeight::SEMIBOLD))
            .child(text(lede).text_size(px(ts::BODY + 1.0)).text_color(t.muted_foreground));
        view().w_full().max_w(px(CARD)).gap(px(20.0)).p(px(if compact { 18.0 } else { 40.0 }))
            .rounded(ui::r(14.0)).border_1().border_color(t.border).bg(t.card)
            .when(!compact, |d| d.min_h(px(CARD_MIN_H)))
            .child(head)
            .child(view().flex_1().child(body(wiz, &w)))
            .when_some(note.clone().filter(|_| !welcome), |d, (ok, s)| d.child(ui::caption_wrap(s).text_size(px(ts::BODY))
                .text_color(if ok { t.muted_foreground } else { ui::money_out() })))
            .when(!compact, |d| d.when_some(actions.clone(), |d, a| d.child(a)))
    };
    // the welcome's note (a failed demo) sits under its buttons
    let welcome_note = note.filter(|_| welcome).map(|(ok, s)| ui::caption_wrap(s).text_color(if ok { t.muted_foreground } else { ui::money_out() }).text_center());

    let leave = (wiz.closable.get() && !gate) || (wiz.cancel.get() && gate);
    // on the phone it sits in the progress header's row (the welcome has none: corner)
    let inline_x = compact && !welcome;
    let make_x = || view().when(!inline_x, |d| d.absolute().top(px(if compact { 8.0 } else { 16.0 })).right(px(if compact { 8.0 } else { 16.0 })))
        .w(px(touch())).h(px(touch())).flex_shrink_0().items_center().justify_center().rounded(ui::r(8.0)).cursor(Cursor::Pointer)
        .hover(|s| s.bg(t.accent))
        .on_press(move |_: &PressEvent| if gate { wiz.cancel_sign_in() } else { wiz.close() })
        .child(icon::icon("x", 18.0).text_color(t.muted_foreground))
        .tooltip(nsh_base::tooltip().px(px(8.0)).py(px(5.0)).rounded(ui::r(6.0)).bg(t.popover).border_1().border_color(t.border)
            .child(text(match (gate, wiz.closable.get_untracked()) {
                (true, true) => "Not now: back to your data",
                (true, false) => "Cancel adding this account",
                _ => "Leave setup",
            }).text_size(px(ts::CAPTION))));

    let progress = if compact {
        // a bar and "3 of 8": little height, always in view
        view().w_full().max_w(px(CARD)).gap(px(6.0))
            .child(view().flex_row().items_center().gap(px(8.0))
                .child(view().flex_1().child(mark))
                .when(counted, |d| d.child(ui::caption(format!("{n} of {of}"))))
                .when(leave && inline_x, |d| d.child(make_x())))
            .when(counted, |d| d.child(view().w_full().h(px(3.0)).rounded_full().bg(t.muted)
                .child(view().h_full().rounded_full().bg(t.primary).w(relative(n as f32 / of.max(1) as f32)))))
    } else {
        view().items_center().child(mark)
    };

    let dots = (!compact && counted).then(|| {
        let left = of.saturating_sub(n);
        view().items_center().gap(px(6.0))
            .child(view().flex_row().justify_center().children((1..=of).map(|i| view().h(px(14.0)).px(px(3.0)).justify_center()
                .child(view().h(px(4.0)).w(px(if i == n { 18.0 } else { 6.0 })).rounded_full()
                    .bg(if i == n { t.primary } else { t.muted_foreground.opacity(0.3) })))))
            .child(ui::caption(match left { 0 => "Last step".to_string(), 1 => "1 step left".into(), k => format!("{k} steps left") }))
    });

    let column = view().w_full().items_center().gap(px(if compact { 16.0 } else { 24.0 }))
        .px(px(if compact { 14.0 } else { 24.0 }))
        .pt(px(if compact { 12.0 } else { 40.0 })).pb(px(if compact { 16.0 } else { 40.0 }))
        .when(!welcome, |d| d.child(progress.clone()))
        .child(card)
        .when(welcome && !compact, |d| d.when_some(actions.clone(), |d, a| d.child(a)))
        .when_some(welcome_note.filter(|_| !compact), |d, n| d.child(n))
        .when_some(dots, |d, p| d.child(p));
    // vertically centred when it fits, scrolling when it doesn't
    let scrolled = scroll().flex_1().min_h(px(0.0)).child(view().w_full().min_h(relative(1.0)).when(!compact || welcome, |d| d.justify_center()).child(column));

    let shown = if compact {
        // the buttons under the scrolling card, full width
        let bar = view().w_full().gap(px(8.0)).px(px(14.0)).pt(px(10.0)).pb(px(14.0)).border_t_1().border_color(t.border).bg(t.background)
            .when_some(actions, |d, a| d.child(a));
        view().size_full().child(scrolled).child(bar)
    } else {
        view().size_full().child(scrolled)
    };
    let backdrop = dot_field(welcome && !compact);
    view().size_full().bg(t.background).text_color(t.foreground).relative()
        .child(backdrop)
        .child(shown)
        .when(leave && !inline_x, |d| d.child(make_x()))
}

/// The welcome card's text: the name, the accent line, the promise.
fn welcome_text(title: String, lede: String, compact: bool) -> View {
    let t = theme();
    view().w_full().max_w(px(CARD)).items_center().gap(px(14.0))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(view().w(px(22.0)).h(px(1.0)).bg(t.primary))
            .child(text("LOCAL-FIRST PERSONAL FINANCE").text_size(px(11.0)).font_family("monospace").text_color(t.primary)))
        .child(text(title).text_size(px(if compact { 44.0 } else { 56.0 })).font_weight(FontWeight::BOLD))
        // the editorial contrast of the brand: an italic serif line in the accent
        .child(text(lede).text_size(px(if compact { 24.0 } else { 30.0 })).font_family(ACCENT_FONT).italic().text_color(t.primary).text_center())
        .child(text("Every bank, broker and wallet, on a server you own. Private by default.").text_size(px(ts::BODY + 1.0))
            .text_color(t.muted_foreground).text_center())
}

/// A dotted cloth behind the cards, still. Clear in the middle on the
/// welcome, where the text floats on it; the cards cover it elsewhere.
fn dot_field(welcome: bool) -> View {
    let size = signal((0f32, 0f32));
    view().absolute().top(px(0.0)).left(px(0.0)).right(px(0.0)).bottom(px(0.0)).pointer_events(PointerEvents::None)
        .on_layout(move |b: &Bounds<Points>| {
            let s = (f32::from(b.size.width), f32::from(b.size.height));
            if size.get_untracked() != s {
                size.set(s);
            }
        })
        .child(canvas(move || {
            let (w, h) = size.get();
            let mut p = Painter::new();
            if w < 10. || h < 10. {
                return p;
            }
            let z = crate::zoom::get();
            let step = 22. * z;
            let mut col = ui::hsla(theme().muted_foreground);
            col.a *= if welcome { 0.35 } else { 0.18 };
            p = p.begin_path();
            let (cx, cy) = (w / 2., h / 2.);
            let (hw, hh) = (300. * z, 190. * z);
            let mut y = step / 2.;
            while y < h {
                let mut x = step / 2.;
                while x < w {
                    let (dx, dy) = ((x - cx) / hw, (y - cy) / hh);
                    if !(welcome && dx * dx + dy * dy < 1.) {
                        p = p.rect(Bounds::new(point(nsh_core::prelude::px(x - 1.), nsh_core::prelude::px(y - 1.)),
                            size_of(2., 2.)));
                    }
                    x += step;
                }
                y += step;
            }
            p.fill_color(col).fill()
        }).absolute().inset_0())
}

fn size_of(w: f32, h: f32) -> nsh_core::geometry::Size<Points> {
    size(nsh_core::prelude::px(w), nsh_core::prelude::px(h))
}

// ---------------------------------------------------------------------------
// the words
// ---------------------------------------------------------------------------

/// The card's title and its one sentence.
fn heading(wiz: Wiz, w: &Wizard) -> (String, String) {
    let s = |a: &str, b: &str| (a.to_string(), b.to_string());
    match w.step {
        Step::Welcome => s(APP_NAME, "Your money, all in one place."),
        Step::Where if android() => s("Where is your server?", "An Anser server keeps your data. Enter the address of the one you own: a home server or a VPS."),
        Step::Where => s("Where should your data live?", "An Anser server keeps it: on this computer, or on another one you own."),
        Step::SignIn if wiz.no_data.get().is_some() => s("Signed in", "Your account is made."),
        Step::SignIn if w.paired => s("Signed in", "This device can see the data on this server."),
        Step::SignIn => match wiz.have_code.get() {
            None => s("Sign in", "Do you have a pairing code from a device that's already signed in?"),
            Some(true) => s("Your code", "Eight letters and digits. It signs in by itself once complete."),
            Some(false) => match wiz.signup_mode() {
                Signup::First => s("Create your account", "You'll be the admin, and the data on this server is yours."),
                Signup::Open => s("Create your account", "Anyone who reaches this server can make one."),
                Signup::Invite => s("Create your account", "You need an invite from an admin (Settings, Admin, Invite someone)."),
            },
        },
        Step::You => s("What's your name?", "As your bank writes it, so transfers to yourself are recognised."),
        Step::Home => s("Where are you based?", "Amounts show in your base currency; trips start from home."),
        Step::Picture => s("Add a picture", "Optional: a photo, your Gravatar, or just your initials."),
        Step::Banks => s("Do you use a European bank?", "Anser can read it by itself, through a licensed read-only service."),
        Step::Money => s("Where is your money?", "Pick everything that applies. You can add more later."),
        Step::ApiSources => {
            let label = w.current_api().map(|c| c.label.clone()).unwrap_or_default();
            (format!("Connect {label}"), "Paste a read-only key. One that can trade or withdraw is refused.".into())
        }
        Step::FileSources => s("Do you have bank exports?", "Files saved from a bank, card or wallet: CSV, Excel or PDF."),
        Step::Protect => s("Protect this computer's copy", "This computer keeps a copy of your data. Encrypt it, in case the disk isn't."),
        Step::FirstSync => s("Fetch your data", "Anser gets each account's history. It can take a few minutes."),
        Step::Done if wiz.add_files.get() => s("You're all set", "Next, add your files. Anser finds which bank each one is from."),
        Step::Done => s("You're all set", "Pages appear as their data arrives; the Doctor shows how each source is doing."),
    }
}

/// The longer explanation behind the card's "Why?", where it has one.
fn why_text(wiz: Wiz, w: &Wizard) -> Option<&'static str> {
    Some(match w.step {
        Step::Where => "A small server fetches and keeps your data; this app is a window on it. It can run right here (this app includes it), or on a home server or VPS you own.",
        Step::SignIn if wiz.have_code.get() == Some(true) && !w.paired =>
            "A pairing code comes from Settings, Account, Pair another device on a device that's signed in (once, for 10 minutes), or it's the code this device got when it signed out.",
        Step::Protect if !android() => "This computer's disk may not be encrypted, so the copy is sealed. The key stays in the OS keyring, never next to the data. \
            Lost it? The copy is only a cache of the server: start over and the next sync fetches everything again.",
        Step::Protect => "The copy is sealed with a passphrase you type each time the app starts. \
            Lost it? The copy is only a cache of the server: start over and the next sync fetches everything again.",
        _ => return None,
    })
}

/// The primary button's label; None: the card has its own buttons.
fn primary_label(wiz: Wiz, w: &Wizard) -> Option<String> {
    let s = |l: &str| Some(l.to_string());
    match w.step {
        Step::Welcome => s("Get started"),
        Step::Where if !w.connected => s("Connect"),
        Step::SignIn if wiz.no_data.get().is_some() => None,
        Step::SignIn if !w.paired => match wiz.have_code.get() {
            None => None,
            Some(true) if wiz.submit.with(|s| s.pending()) => s("Signing in"),
            Some(true) => s("Sign in"),
            Some(false) => s("Create account"),
        },
        Step::ApiSources => s("Save and continue"),
        // its two choices are the ways on
        Step::FileSources => None,
        Step::Protect if !wiz.protected.get() && wiz.protect_on.get() && !wiz.sealed.get() => s("Encrypt and continue"),
        Step::FirstSync if !w.synced => s("Sync now"),
        Step::Done if wiz.add_files.get() => s("Add your files"),
        Step::Done => s("Open the dashboard"),
        _ => s("Continue"),
    }
}

// ---------------------------------------------------------------------------
// the pieces
// ---------------------------------------------------------------------------

/// A button of the wizard: full width and tall on the phone layout.
fn big(label: &str, kind: Btn, busy: bool, press: impl Fn() + 'static) -> View {
    let t = theme();
    let compact = shell::compact();
    let (fg, bg, border) = match kind {
        Btn::Primary => (t.primary_foreground, t.primary, t.primary),
        Btn::Outline => (t.foreground, t.background.opacity(0.0), t.border),
        Btn::Ghost => (t.muted_foreground, t.background.opacity(0.0), t.background.opacity(0.0)),
        Btn::Danger => (ui::money_out(), ui::money_out().opacity(0.08), ui::money_out().opacity(0.5)),
    };
    let b = view().flex_row().flex_shrink_0().items_center().justify_center().gap(px(6.0))
        .h(px(touch())).px(px(16.0)).rounded(ui::r(8.0)).border_1().border_color(border).bg(bg).cursor(Cursor::Pointer)
        .when(compact, |d| d.w_full())
        .on_press(move |_: &PressEvent| press());
    let b = if kind == Btn::Primary { b.hover(|s| s.opacity(0.9)) } else { b.hover(|s| s.bg(t.accent)) };
    b.opacity(if busy { 0.6 } else { 1.0 })
        .child(text(if busy && kind == Btn::Primary { format!("{label}…") } else { label.to_string() })
            .text_size(px(ts::BODY + if compact { 2.0 } else { 0.0 })).font_weight(FontWeight::MEDIUM).text_color(fg).number_of_lines(1u32))
}

/// A field: its label, then the input across the card.
fn field(label: &str, sig: Signal<String>, ph: &str, focus: bool, mask: bool, submit: impl Fn() + 'static) -> View {
    let t = theme();
    view().gap(px(5.0))
        .child(ui::caption(label.to_string()))
        .child(view().w_full().h(px(touch())).px(px(10.0)).justify_center().rounded(ui::r(8.0)).border_1().border_color(t.input)
            .child(input().w_full().text_size(px(ts::BODY + 1.0)).masked(mask)
                // a value that came later (the profile) must not sit over the hint
                .placeholder({ let ph = ph.to_string(); move || if sig.get().is_empty() { ph.clone() } else { String::new() } })
                .auto_focus(focus && !shell::compact())
                .value(move || sig.get())
                .on_change(move |v: &str| sig.set(v.to_owned()))
                .on_submit(move |_: &str| submit())))
}

/// A big choice: icon, label and a caption, outlined when picked.
fn choice(icon_name: &str, label: &str, sub: &str, on: bool, press: impl Fn() + 'static) -> View {
    let t = theme();
    view().flex_row().items_center().gap(px(12.0)).w_full().min_h(px(touch() + 10.0)).px(px(14.0)).py(px(9.0))
        .rounded(ui::r(10.0)).border_1().border_color(if on { t.primary } else { t.border })
        .bg(if on { t.primary.opacity(0.08) } else { t.background.opacity(0.0) })
        .cursor(Cursor::Pointer).hover(|s| s.bg(t.accent))
        .on_press(move |_: &PressEvent| press())
        .child(icon::icon(icon_name, 20.0).text_color(if on { t.primary } else { t.muted_foreground }))
        .child(view().flex_1().min_w(px(0.0)).gap(px(1.0))
            .child(text(label.to_string()).text_size(px(ts::BODY + 1.0)).font_weight(FontWeight::MEDIUM))
            .when(!sub.is_empty(), |d| d.child(ui::caption_wrap(sub.to_string()))))
}

/// A quiet toggle ("More options", "Why?"), then what it hides.
fn disclosure(label: &str, open: Signal<bool>, inner: impl IntoElement) -> View {
    let t = theme();
    let on = open.get();
    view().gap(px(10.0))
        .child(view().flex_row().child(view().flex_row().items_center().gap(px(4.0)).h(px(if shell::compact() { 40.0 } else { 28.0 })).pr(px(8.0))
            .cursor(Cursor::Pointer).on_press(move |_: &PressEvent| open.update(|o| *o = !*o))
            .child(icon::icon(if on { "chevron-down" } else { "chevron-right" }, 14.0).text_color(t.muted_foreground))
            .child(text(label.to_string()).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM).text_color(t.muted_foreground))))
        .when(on, |d| d.child(inner))
}

fn why_row(wiz: Wiz, w: &Wizard) -> Option<View> {
    why_text(wiz, w).map(|text| disclosure("Why?", wiz.why, ui::caption_wrap(text).text_size(px(ts::BODY))))
}

/// A switch with its label and what it does.
fn switch(on: bool, label: &str, sub: &str, disabled: bool, press: impl Fn() + 'static) -> View {
    let t = theme();
    let track = view().w(px(38.0)).h(px(22.0)).flex_shrink_0().rounded_full().relative().bg(if on { t.primary } else { t.muted_foreground.opacity(0.35) })
        .child(view().absolute().top(px(3.0)).left(px(if on { 19.0 } else { 3.0 })).w(px(16.0)).h(px(16.0)).rounded_full().bg(ui::hex_color("#ffffff")));
    view().gap(px(4.0))
        .child(view().flex_row().items_center().gap(px(10.0)).min_h(px(touch())).cursor(Cursor::Pointer).opacity(if disabled { 0.5 } else { 1.0 })
            .on_press(move |_: &PressEvent| if !disabled { press() })
            .child(track)
            .child(text(label.to_string()).text_size(px(ts::BODY + 1.0)).font_weight(FontWeight::MEDIUM)))
        .child(ui::caption_wrap(sub.to_string()))
}

fn dot_line(color: AdaptiveColor, s: String) -> View {
    view().flex_row().items_center().gap(px(8.0)).child(ui::dot(color, 8.0)).child(text(s).text_size(px(ts::BODY + 1.0)))
}

// ---------------------------------------------------------------------------
// the buttons
// ---------------------------------------------------------------------------

/// The card's buttons (primary, Skip, Back); None when it has none of its own.
fn actions(wiz: Wiz, w: &Wizard) -> Option<View> {
    if w.step == Step::Banks {
        // its buttons follow the guide, not the card
        return Some(view().child(dynamic(move || vec![bank_actions(wiz).into_element()])));
    }
    let compact = shell::compact();
    let busy = wiz.busy.get() || (w.step == Step::ApiSources && wiz.src.busy());
    let primary = primary_label(wiz, w).map(|l| big(&l, Btn::Primary, busy || wiz.submit.with(|s| s.pending()), move || wiz.primary()));
    if w.step == Step::Welcome {
        let demo = big("Just try it (made-up data)", Btn::Ghost, false, move || wiz.try_demo());
        return Some(if compact {
            view().gap(px(8.0)).children(primary).child(demo)
        } else {
            view().flex_row().gap(px(12.0)).justify_center().children(primary).child(demo)
        });
    }
    let skip = (w.step.skippable() && w.step != Step::FileSources && !(w.step == Step::FirstSync && w.synced))
        .then(|| big(if w.step == Step::ApiSources { "Skip this one" } else { "Skip" }, Btn::Ghost, false, move || wiz.skip()));
    let back = wiz.can_go_back().then(|| big("Back", Btn::Ghost, false, move || wiz.go_back()));
    if primary.is_none() && skip.is_none() && back.is_none() {
        return None;
    }
    Some(if compact {
        view().gap(px(8.0)).children(primary).children(skip).children(back)
    } else {
        view().flex_row().gap(px(8.0)).items_center().pt(px(8.0)).children(back).child(view().flex_1()).children(skip).children(primary)
    })
}

/// The European banks card's buttons: the stage's, Skip while nothing is
/// connected (the question has its own "Not now"), Back.
fn bank_actions(wiz: Wiz) -> View {
    let compact = shell::compact();
    let l = wiz.links;
    let busy = l.busy();
    let primary = l.primary_label(&wiz.bank_place()).map(|label| big(&label, Btn::Primary, busy, move || wiz.primary()));
    let skip = (!l.asking() && !l.connected()).then(|| big("Skip", Btn::Ghost, false, move || wiz.skip()));
    let back = wiz.can_go_back().then(|| big("Back", Btn::Ghost, false, move || wiz.go_back()));
    if compact {
        view().gap(px(8.0)).children(primary).children(skip).children(back)
    } else {
        view().flex_row().gap(px(8.0)).items_center().pt(px(8.0)).children(back).child(view().flex_1()).children(skip).children(primary)
    }
}

// ---------------------------------------------------------------------------
// the bodies
// ---------------------------------------------------------------------------

fn body(wiz: Wiz, w: &Wizard) -> View {
    let t = theme();
    let muted = |s: &str| ui::caption_wrap(s.to_string()).text_size(px(ts::BODY));
    match w.step {
        Step::Where => where_body(wiz, w),
        // the welcome draws itself
        Step::Welcome => view(),
        Step::SignIn => sign_in_body(wiz, w),
        Step::Protect => protect_body(wiz, w),
        Step::You => view().child(field("Name", wiz.name, "Your name", true, false, move || wiz.primary())),
        Step::Home => view().gap(px(14.0))
            .child(view().flex_row().gap(px(12.0))
                .child(view().flex_1().min_w(px(0.0)).child(field("Base currency", wiz.ccy, "USD", true, false, move || wiz.primary())))
                .child(view().flex_1().min_w(px(0.0)).child(field("Home country", wiz.country, "US", false, false, move || wiz.primary()))))
            .child(disclosure("More options", wiz.more, field("Home city", wiz.city, "Your city", false, false, move || wiz.primary()))),
        Step::Picture => view().child(crate::pages::account::avatar_editor(wiz.acct)),
        Step::Banks => view().child(crate::banklink::card(wiz.links, wiz.bank_place(), Rc::new(move || wiz.skip()))),
        Step::Money => money_body(wiz, w),
        Step::ApiSources => {
            let key = w.current_api().map(|c| c.key.clone()).unwrap_or_default();
            let form = crate::pages::sources::form_fields(wiz.src, &key, touch());
            view().gap(px(8.0))
                .child(form.unwrap_or_else(|| view().child(ui::caption("Loading the form…"))))
                .when_some(wiz.src.note_now(), |d, (ok, n)| d.child(ui::caption_wrap(n).text_size(px(ts::BODY))
                    .text_color(if ok { t.muted_foreground } else { ui::money_out() })))
        }
        Step::FileSources => files_body(wiz, w),
        Step::FirstSync if w.synced => view().child(muted("The server is fetching your accounts; the app syncs when it's done.")),
        Step::FirstSync => view(),
        Step::Done => done_body(wiz),
    }
}

/// Desktop: this machine's server, or one elsewhere. Android: only the address.
fn where_body(wiz: Wiz, w: &Wizard) -> View {
    let place = w.place;
    let pick = move |icon_name: &str, label: &str, sub: &str, p: Place| {
        choice(icon_name, label, sub, place == Some(p), move || {
            wiz.w.update(|w| {
                w.place = Some(p);
                w.connected = false;
            });
            wiz.note.set(None);
            wiz.url.set(if p == Place::Local { anser_core::cache::DEFAULT_SERVER.to_string() } else { String::new() });
        })
    };
    let address = view().gap(px(8.0))
        .child(field("Server address", wiz.url, "https://your-server.tailXXXX.ts.net", !android(), false, move || wiz.primary()))
        .when(place == Some(Place::Local), |d| d.child(ui::caption_wrap("The app starts it, and stops it when it quits.").text_size(px(ts::BODY))));
    if android() {
        // no server on this phone: only the address of one elsewhere
        return view().gap(px(14.0)).child(address).when_some(why_row(wiz, w), |d, y| d.child(y));
    }
    let address = match place {
        Some(Place::Remote) => Some(address),
        // this machine's address is the usual one: tucked away
        Some(Place::Local) => Some(disclosure("More options", wiz.more, address)),
        None => None,
    };
    view().gap(px(14.0))
        .child(view().gap(px(8.0))
            .child(pick("monitor", "This machine", "This app runs the server too", Place::Local))
            .child(pick("server", "Another machine", "A home server or VPS on your tailnet", Place::Remote)))
        .children(address)
        .when_some(why_row(wiz, w), |d, y| d.child(y))
}

fn demo_choice(wiz: Wiz) -> View {
    let t = theme();
    view().gap(px(8.0))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(view().flex_1().h(px(1.0)).bg(t.border))
            .child(ui::caption("or"))
            .child(view().flex_1().h(px(1.0)).bg(t.border)))
        .child(choice("compass", "Just try it", "Explore with made-up data. Nothing is sent anywhere.", false, move || wiz.try_demo()))
}

fn sign_in_body(wiz: Wiz, w: &Wizard) -> View {
    let muted = |s: &str| ui::caption_wrap(s.to_string()).text_size(px(ts::BODY));
    if let Some(n) = wiz.no_data.get() {
        return view().gap(px(12.0))
            .child(dot_line(ui::tok("warning"), "Signed in to your new account.".into()))
            .child(muted(&n))
            .child(muted("The data on this server stays its owner's. You can sign out from Settings, Account."));
    }
    if w.paired {
        let who = wiz.who.with(|w| w.as_ref().and_then(|w| w.user.as_ref()).map(|u| u.name.clone())).unwrap_or_default();
        return view().child(dot_line(ui::money_in(), if who.is_empty() { "Signed in.".to_string() } else { format!("Signed in as {who}.") }));
    }
    match wiz.have_code.get() {
        None => view().gap(px(8.0))
            .child(choice("key-round", "Yes, I have a code", "From Settings, Account, Pair another device on a signed-in device", false, move || {
                wiz.have_code.set(Some(true));
                wiz.note.set(None);
            }))
            .child(choice("user-plus", "No, create a new account", "", false, move || {
                wiz.have_code.set(Some(false));
                wiz.note.set(None);
            }))
            // a turned-away device has no welcome card before this one
            .when(!w.welcome, |d| d.child(demo_choice(wiz))),
        Some(true) => view().gap(px(12.0))
            .child(code_cells().label("Pairing code").cell(46.0)
                // on a phone the keyboard waits for a tap, or a refused code
                .auto_focus(!shell::compact() || wiz.note.with_untracked(|n| matches!(n, Some((false, _)))))
                .value(move || wiz.code.get())
                .on_change(move |v: &SharedString| wiz.typed_code(v))
                .on_submit(move || wiz.primary()))
            .child(view().flex_row().child(big_ghost("Paste", "copy", move || wiz.paste_code())))
            .when_some(why_row(wiz, w), |d, y| d.child(y)),
        Some(false) => {
            let mode = wiz.signup_mode();
            view().gap(px(14.0))
                .child(field("Your name", wiz.acct_name, "Your name", true, false, move || wiz.primary()))
                .when(mode == Signup::Invite, |d| d.child(view().gap(px(5.0))
                    .child(ui::caption("Invite code"))
                    .child(code_cells().label("Invite code").cell(38.0)
                        .value(move || wiz.invite.get())
                        .on_change(move |v: &SharedString| wiz.invite.set(v.to_string()))
                        .on_submit(move || wiz.primary()))))
                .when(mode != Signup::First, |d| d.child(muted("The new account gets data of its own on this server: nobody else sees it.")))
                .child(disclosure("More options", wiz.more, field("Email (optional, for your Gravatar)", wiz.acct_email, "you@example.com", false, false, move || wiz.primary())))
        }
    }
}

/// A quiet button with an icon (Paste).
fn big_ghost(label: &str, icon_name: &str, press: impl Fn() + 'static) -> View {
    let t = theme();
    view().flex_row().items_center().gap(px(6.0)).h(px(touch())).px(px(12.0)).rounded(ui::r(8.0)).border_1().border_color(t.border)
        .cursor(Cursor::Pointer).hover(|s| s.bg(t.accent)).on_press(move |_: &PressEvent| press())
        .child(icon::icon(icon_name, 14.0).text_color(t.muted_foreground))
        .child(text(label.to_string()).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM))
}

fn money_body(wiz: Wiz, w: &Wizard) -> View {
    let t = theme();
    if w.catalog.is_empty() {
        return match wiz.catalog_note.get() {
            Some(e) => view().gap(px(8.0))
                .child(ui::caption_wrap(format!("Couldn't load the list: {e}")).text_color(ui::money_out()))
                .child(view().flex_row().child(big_ghost("Try again", "rotate-cw", move || {
                    wiz.catalog_note.set(None);
                    ui::task(async move { wiz.load_catalog().await });
                }))),
            // the list is never asked for before signing in: say so
            None if anser_core::signin::needed() => view().child(ui::caption_wrap("Sign in first to see the list: go Back to the sign-in step.")),
            None => {
                // nothing asked for it yet (signed in after the wizard's first
                // load, say): ask now, once
                if !wiz.catalog_asked.get_untracked() {
                    wiz.catalog_asked.set(true);
                    ui::task(async move { wiz.load_catalog().await });
                }
                view().child(ui::caption_wrap("Loading the list…"))
            }
        };
    }
    // two to a row: the columns line up whatever the labels
    let win = window().width.0 / crate::zoom::get();
    let inner = if shell::compact() { win - 2. * 14. - 2. * 18. } else { CARD - 80. };
    let chip_w = ((inner - 12.) / 2.).floor().max(120.);
    let formats = wiz.files.get();
    let grid = |group: Group| {
        // without what a connected bank brings
        let chips: Vec<View> = w.offered().filter(|c| c.group == group).map(|c| {
            let key = c.key.clone();
            let on = w.chosen.contains(&c.key);
            let format = formats.iter().find(|f| f.key == c.key).map(|f| f.format.clone()).filter(|f| !f.is_empty());
            view().flex_row().items_center().gap(px(8.0)).w(px(chip_w)).min_h(px(if shell::compact() { 46.0 } else { 40.0 })).px(px(10.0)).py(px(4.0))
                .rounded(ui::r(8.0)).border_1().border_color(if on { t.primary } else { t.border })
                .bg(if on { t.primary.opacity(0.08) } else { t.background.opacity(0.0) })
                .cursor(Cursor::Pointer).hover(|s| s.bg(t.accent))
                .on_press(move |_: &PressEvent| wiz.w.update(|w| w.toggle(&key)))
                .child(logo::tile(logo::for_source(&c.key), 22.0))
                .child(view().flex_1().min_w(px(0.0))
                    .child(text(c.label.clone()).text_size(px(ts::BODY)).number_of_lines(1u32))
                    .when_some(format, |d, f| d.child(ui::caption(f))))
                .when(on, |d| d.child(icon::icon("check", 14.0).text_color(t.primary)))
        }).collect();
        (!chips.is_empty()).then(|| view().gap(px(8.0)).child(ui::eyebrow(group.title())).child(view().w_full().flex_row().flex_wrap().gap(px(8.0)).children(chips)))
    };
    // a group with nothing in it isn't shown
    view().gap(px(16.0)).children(Group::ALL.into_iter().filter_map(grid))
}

fn files_body(wiz: Wiz, w: &Wizard) -> View {
    let t = theme();
    let picked: Vec<String> = w.files_to_export().iter().map(|c| c.key.clone()).collect();
    let one = picked.len() == 1;
    let toggled = wiz.how_toggled.get();
    let shown: Vec<_> = wiz.files.get().into_iter().filter(|f| picked.contains(&f.key)).collect();
    let why = if w.linked.is_empty() {
        "Files may overlap: a payment that is in two of them counts once."
    } else {
        "Also for a bank you connected: its files can reach back further than it shows. A payment that is in both counts once."
    };
    let answer = move |yes: bool| {
        wiz.add_files.set(yes);
        wiz.skip();
    };
    view().gap(px(16.0))
        .child(ui::caption_wrap(why).text_size(px(ts::BODY)))
        .child(view().gap(px(8.0))
            .child(choice("arrow-up", "Yes, add them", "The Upload page opens once this setup is done", wiz.add_files.get(), move || answer(true)))
            .child(choice("arrow-right", "Not now", "You can add files any time on the Upload page", false, move || answer(false))))
        .when(!shown.is_empty(), |d| d.child(ui::eyebrow("How to get them")))
        .children(shown.into_iter().map(|f| {
            // one source: its steps are open; several: closed until asked for
            let open = one != toggled.contains(&f.key);
            let key = f.key.clone();
            let first = f.how.first().cloned().unwrap_or_default();
            view().flex_row().items_start().gap(px(12.0))
                .child(logo::tile(logo::for_source(&f.key), 24.0))
                .child(view().flex_1().min_w(px(0.0)).gap(px(5.0))
                    .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
                        .child(text(f.label.clone()).text_size(px(ts::BODY + 1.0)).font_weight(FontWeight::MEDIUM))
                        .when(!f.format.is_empty(), |d| d.child(ui::tag(f.format.clone()))))
                    .when(!open, |d| d.child(ui::caption_wrap(first.clone()).text_size(px(ts::BODY))))
                    .when(open, |d| d.child(view().gap(px(4.0)).children(f.how.iter().enumerate()
                            .map(|(i, s)| ui::caption_wrap(format!("{}. {s}", i + 1)).text_size(px(ts::BODY)).text_color(t.foreground))))
                        .when(!f.notes.is_empty(), |d| d.child(ui::caption_wrap(f.notes.clone()).text_size(px(ts::BODY)))))
                    .when(f.how.len() > 1 || !f.notes.is_empty(), |d| d.child(view().flex_row().child(
                        view().flex_row().items_center().gap(px(4.0)).h(px(if shell::compact() { 40.0 } else { 26.0 })).cursor(Cursor::Pointer)
                            .on_press(move |_: &PressEvent| wiz.how_toggled.update(|s| if !s.remove(&key) { s.insert(key.clone()); }))
                            .child(icon::icon(if open { "chevron-down" } else { "chevron-right" }, 13.0).text_color(t.muted_foreground))
                            .child(ui::caption(if open { "Fewer details" } else { "All the steps" }))))))
        }))
}

/// The Protect card (desktop and Android): the switch, on; "use a
/// passphrase instead"; the passphrase form when the keyring can't keep the
/// key (always, on Android); the admin's backup key.
fn protect_body(wiz: Wiz, w: &Wizard) -> View {
    let t = theme();
    if w.web {
        return view();
    }
    let plan = wiz.plan();
    let (on, busy) = (wiz.protect_on.get(), wiz.busy.get());
    let mut d = view().gap(px(18.0));
    if wiz.sealed.get() {
        d = d.child(dot_line(ui::money_in(), format!("Already encrypted: {}.", anser_core::replica::status().label())));
    } else {
        d = d.child(switch(on, "Encrypt this computer's copy",
            if android() { "You type a passphrase each time the app starts." } else { "The key stays in your OS keyring, never next to the data. Nothing to type at start." },
            busy, move || wiz.protect_on.update(|v| *v = !*v)));
        if on && plan == Protect::Keyring {
            d = d.child(view().flex_row().child(big_ghost("Use a passphrase instead", "key-round", move || wiz.passphrase.set(true))));
        }
        if plan == Protect::Passphrase {
            let warn = if wiz.keyring.get() == Some(false) && !android() {
                "There's no OS keyring here, so a passphrase keeps it on. You type it at every start; forget it and the copy is unreadable (it can always be synced again)."
            } else {
                "You type this passphrase at every start; forget it and the copy is unreadable (it can always be synced again)."
            };
            d = d.child(view().gap(px(10.0))
                .child(ui::caption_wrap(warn).text_size(px(ts::BODY)).text_color(ui::tok("warning")))
                .child(field("Passphrase", wiz.pass1, "Passphrase", !android(), true, move || wiz.primary()))
                .child(field("Once more", wiz.pass2, "Once more", false, true, move || wiz.primary()))
                // its own scope: typing redraws the hint, not the fields
                .child(dynamic(move || {
                    let (a, b) = (wiz.pass1.get(), wiz.pass2.get());
                    let hint = passphrase_hint(&a);
                    vec![ui::caption(if b.is_empty() || a == b { hint.to_string() } else { "the two differ".into() }).into_element()]
                })));
        }
        if !on {
            d = d.child(ui::caption_wrap("Left as plain files on this disk. You can turn it on later in Settings, Sync & storage.").text_size(px(ts::BODY)));
        }
    }
    if wiz.offer_key() {
        d = d.child(switch(wiz.seal_backups.get(), "Seal the server's nightly backups to this computer",
            "A key made here: only this computer opens them. Save a copy later in Settings, Sync & storage.", busy,
            move || wiz.seal_backups.update(|v| *v = !*v)));
    }
    let _ = t;
    d.when_some(why_row(wiz, w), |d, y| d.child(y))
}

/// The last card: the owner's note (the admin only), then the phone's QR.
fn done_body(wiz: Wiz) -> View {
    let t = theme();
    let owner = view().flex_row().items_start().gap(px(12.0)).px(px(14.0)).py(px(10.0)).rounded(ui::r(10.0)).border_1().border_color(t.border)
        .child(icon::icon("shield-check", 20.0).text_color(t.primary))
        .child(view().flex_1().min_w(px(0.0))
            .child(text("You're the admin of this server").text_size(px(ts::BODY + 1.0)).font_weight(FontWeight::MEDIUM))
            .child(ui::caption_wrap("You own this server: invite others, pair devices and manage accounts in Settings, Admin.")));
    view().gap(px(12.0)).when(wiz.admin(), |d| d.child(owner)).child(phone_body(wiz))
}

#[cfg(not(target_family = "wasm"))]
fn passphrase_hint(a: &str) -> &'static str {
    anser_core::backups::strength(a).1
}

/// (No passphrase card in the browser.)
#[cfg(target_family = "wasm")]
fn passphrase_hint(_a: &str) -> &'static str {
    ""
}

/// The phone's QR behind a small link (a server a phone can reach).
#[cfg(target_family = "wasm")]
fn phone_body(_wiz: Wiz) -> View {
    // (it is already on a phone's browser, or it isn't: no QR here)
    view()
}

#[cfg(not(target_family = "wasm"))]
fn phone_body(wiz: Wiz) -> View {
    let t = theme();
    if android() {
        return view();
    }
    let Some(url) = anser_core::doctor::phone_url(&anser_core::cache::server_url()) else { return view() };
    let open = wiz.qr.get();
    let qr = anser_core::qr::Qr::encode(&url).map(|q| ui::qr_view(Rc::new(q), 132.));
    view().gap(px(8.0))
        .child(view().flex_row().child(big_ghost("Open it on your phone", "smartphone", move || wiz.qr.update(|v| *v = !*v))))
        .when(open, |d| d.child(view().flex_row().flex_wrap().items_center().gap(px(12.0)).children(qr)
            .child(ui::caption_wrap(url).text_color(t.muted_foreground))))
}
