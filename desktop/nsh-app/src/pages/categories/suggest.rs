//! The Categorize Other tab: the uncategorized rows clustered by merchant,
//! the biggest first, each with the rule the server proposes.

use std::rc::Rc;

use finance_core::categories::{self as cats, RuleDraft, Suggestion};
use nsh_base::{menu, theme};
use nsh_core::prelude::*;

use super::{Cats, chooser, direction_label, dropdown, error_line, field, picker_names, plural, starter_offer};
use crate::filterbar::{POPUP, check_item};
use crate::store::Store;
use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;
use crate::{category, fmt};

pub fn tab(s: &Rc<Store>, c: Cats, sync: Rc<dyn Fn()>) -> View {
    let s = s.clone();
    let refresh = dynamic(move || {
        let loading = c.loading.get();
        view().flex_row().justify_end().child(ui::button(if loading { "Loading…" } else { "Refresh" }, Some("rotate-cw"), Btn::Ghost, move || {
            if !c.loading.get_untracked() {
                c.load_suggestions();
            }
        }))
    });
    let body = dynamic(move || match c.suggestions.get() {
        None => ui::caption(if c.loading.get() { "Clustering the uncategorized rows…" } else { "Nothing loaded yet." }).into_element(),
        Some(Err(e)) => error_line(e).into_element(),
        Some(Ok(sg)) => {
            let names = picker_names(&s, &super::categories_now(&s, c));
            let cards = sg.clusters.iter().map(|g| card(c, g, &names, &sync).into_element());
            view().gap(px(sp::GRID))
                .children(starter_offer(c, sg.enabled_rules.max(0) as usize, sync.clone(), None))
                .child(ui::caption_wrap(format!("{} uncategorized rows, {} in all. The biggest merchants first (spend × rows); accept makes one of your rules.",
                    fmt::count(sg.other_rows as f64), fmt::signed_money(sg.other_hkd))))
                .children(sg.clusters.is_empty().then(|| ui::card().items_center().gap(px(4.0))
                    .child(crate::icon::icon("check", 20.0).text_color(ui::money_in()))
                    .child(ui::title("Nothing left in Other"))
                    .child(ui::caption("Every row has a category."))))
                .children(cards)
                .into_element()
        }
    });
    view().gap(px(sp::GRID)).child(refresh).child(body)
}

fn accept(c: Cats, g: &Suggestion, category: String, sync: &Rc<dyn Fn()>) {
    let d = RuleDraft {
        pattern: g.pattern.clone(), direction: g.direction.clone(), category: category.clone(),
        priority: Some(g.priority), note: Some("from Categorize Other".into()), ..Default::default()
    };
    c.send(format!("\u{201c}{}\u{201d} → {category}", g.pattern), cats::create_rule(&d), sync.clone());
}

fn card(c: Cats, g: &Suggestion, names: &[String], sync: &Rc<dyn Fn()>) -> View {
    let guess = g.proposal.as_ref().map(|p| p.category.as_str());
    let proposal = match &g.proposal {
        Some(p) => {
            let (g2, cat, sync) = (g.clone(), p.category.clone(), sync.clone());
            view().flex_row().flex_wrap().items_center().gap(px(8.0))
                .child(ui::button(&p.category, Some("check"), Btn::Primary, move || {
                    if !c.busy.get_untracked() {
                        accept(c, &g2, cat.clone(), &sync);
                    }
                }))
                .child(ui::caption_wrap(format!("{} · {}", p.reason, p.confidence)))
        }
        None => view().child(ui::caption("No guess: pick a category, or edit the rule.")),
    };
    let pick = {
        let (g2, sync) = (g.clone(), sync.clone());
        let choices: Vec<String> = names.iter().filter(|n| n.as_str() != cats::OTHER).cloned().collect();
        chooser(dropdown("Pick…", true).h(px(30.0)), choices, None, Rc::new(move |n| accept(c, &g2, n, &sync)))
    };
    let editing = c.draft_of.get().as_deref() == Some(g.key.as_str());
    let edit_btn = {
        let g2 = g.clone();
        ui::button(if editing { "Close editor" } else { "Edit rule…" }, Some("pencil"), Btn::Ghost, move || {
            if c.draft_of.get_untracked().as_deref() == Some(g2.key.as_str()) {
                c.draft_of.set(None);
                return;
            }
            c.d_pattern.set(g2.pattern.clone());
            c.d_priority.set(g2.priority.to_string());
            c.d_category.set(g2.proposal.as_ref().map(|p| p.category.clone()));
            c.d_direction.set(g2.direction.clone());
            c.previewed.set(None);
            c.draft_of.set(Some(g2.key.clone()));
        })
    };
    let matches = format!("\u{201c}{}\u{201d}{} matches {}", g.pattern, match g.direction.as_deref() {
        Some("in") => ", money in,",
        Some("out") => ", money out,",
        _ => "",
    }, plural(g.matches as i64, "row"));
    let mut out = ui::card().gap(px(8.0))
        .child(view().flex_row().items_center().gap(px(12.0))
            .child(category::tile(guess.unwrap_or(cats::OTHER), 30.0))
            .child(view().flex_1().min_w(px(0.0))
                .child(ui::title(g.label.clone()).number_of_lines(1u32))
                .child(ui::caption(format!("{} · {} to {} · {matches}", plural(g.count as i64, "row"), g.first, g.last))))
            .child(text(fmt::signed_money(g.total_hkd)).text_size(px(ts::TITLE)).tabular_nums().text_color(ui::signed_color(g.total_hkd))))
        .child(ui::caption(g.samples.join("  ·  ")))
        .child(view().flex_row().flex_wrap().items_center().justify_between().gap(px(8.0))
            .child(proposal)
            .child(view().flex_row().items_center().gap(px(8.0)).child(pick).child(edit_btn)));
    if editing {
        out = out.child(editor(c, g, names, sync));
    }
    out
}

/// The rule's form under a suggestion, and a preview of what it would move.
fn editor(c: Cats, g: &Suggestion, names: &[String], sync: &Rc<dyn Fn()>) -> View {
    let draft = move || -> Option<RuleDraft> {
        let category = c.d_category.get_untracked()?;
        let pattern = c.d_pattern.get_untracked();
        if pattern.trim().is_empty() {
            c.note.set(Some((false, "the pattern can't be empty".into())));
            return None;
        }
        let priority = c.d_priority.get_untracked().trim().parse::<i64>().ok().filter(|p| (0..=1000).contains(p));
        Some(RuleDraft { pattern, direction: c.d_direction.get_untracked(), category, priority, note: Some("from Categorize Other".into()), ..Default::default() })
    };
    let preview = move || {
        let Some(d) = draft() else {
            c.note.set(Some((false, "pick a category for the rule first".into())));
            return;
        };
        let fut = cats::preview(&d);
        ui::task(async move {
            let r = super::reply_json(fut.await).and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()));
            c.previewed.set(Some(r));
        });
    };
    let create = {
        let sync = sync.clone();
        move || {
            if let Some(d) = draft() {
                c.draft_of.set(None);
                c.send(format!("\u{201c}{}\u{201d} → {}", d.pattern, d.category), cats::create_rule(&d), sync.clone());
            }
        }
    };
    let cat_btn = chooser(dropdown(&c.d_category.get().unwrap_or_else(|| "Pick a category…".into()), true).h(px(28.0)),
        names.iter().filter(|n| n.as_str() != cats::OTHER).cloned().collect(), None, Rc::new(move |n| c.d_category.set(Some(n))));
    let dir_btn = {
        let mut m = menu().popup_class(POPUP).trigger(dropdown(direction_label(c.d_direction.get().as_deref()), true).h(px(28.0)));
        for (l, d) in [("Money in", Some("in")), ("Money out", Some("out")), ("Both", None)] {
            m = m.child(check_item(l, c.d_direction.get().as_deref() == d, move || c.d_direction.set(d.map(String::from))));
        }
        m
    };
    let result = dynamic(move || {
        c.previewed.get().map(|r| match r {
            Err(e) => error_line(e),
            Ok(p) => {
                let mut v = view().gap(px(3.0)).child(ui::caption_wrap(format!(
                    "Matches {} ({}); {} would move to {}. {} kept by hand, {} decided by an earlier rule.{}",
                    plural(p.matches as i64, "row"), fmt::signed_money(p.total_hkd), p.would_change, p.category,
                    p.pinned, p.shadowed, if p.category_exists { "" } else { " The category is new." })));
                for r in p.sample.iter().take(5) {
                    v = v.child(view().flex_row().gap(px(8.0))
                        .child(ui::caption(r.date.clone()).w(px(78.0)).flex_shrink_0())
                        .child(ui::caption(r.description.clone()).flex_1().min_w(px(0.0)))
                        .child(ui::caption(format!("{} → {}", r.category, if r.wins { r.category_after.as_str() } else { "no change" })).flex_shrink_0()));
                }
                v
            }
        })
    });
    view().gap(px(8.0)).pt(px(8.0)).border_t_1().border_color(theme().border)
        .child(ui::caption(format!("The rule for {}: rows whose description contains the pattern, lowest priority first.", g.label)))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(field(c.d_pattern, "pattern", None, preview))
            .child(view().w(px(190.0)).flex_shrink_0().child(cat_btn))
            .child(view().flex_shrink_0().child(dir_btn))
            .child(field(c.d_priority, "50", Some(60.0), preview)))
        .child(view().flex_row().gap(px(8.0))
            .child(ui::button("Preview", Some("search"), Btn::Outline, preview))
            .child(ui::button("Create rule", Some("check"), Btn::Primary, create)))
        .child(result)
}
