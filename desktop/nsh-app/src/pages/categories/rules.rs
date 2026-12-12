//! The Rules tab: the rules in effective order, edited in place, and a Test
//! that says which rule wins a description and why.

use std::rc::Rc;

use finance_core::categories::{self as cats, Rule};
use nsh_base::{menu, theme};
use nsh_core::prelude::*;
use serde_json::{Value, json};

use super::{Cats, RULES_SHOWN, chooser, direction_label, dropdown, error_line, field, icon_btn, picker_names, starter_offer, switch};
use crate::filterbar::{POPUP, check_item};
use crate::store::Store;
use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;
use crate::{category, fmt};

// column widths
const W_RANK: f32 = 28.0;
const W_ORIGIN: f32 = 64.0;
const W_ON: f32 = 34.0;
const W_PRIO: f32 = 44.0;
const W_CAT: f32 = 150.0;
const W_DIR: f32 = 54.0;
const W_SHARE: f32 = 56.0;
const W_ROWS: f32 = 46.0;
const W_ACT: f32 = 56.0;

fn cell(w: f32) -> View {
    view().w(px(w)).flex_shrink_0().min_w(px(0.0)).overflow_hidden()
}

pub fn tab(s: &Rc<Store>, c: Cats, sync: Rc<dyn Fn()>) -> View {
    let s = s.clone();
    let controls = {
        let sync = sync.clone();
        let s = s.clone();
        dynamic(move || {
            let rules = super::rules_now(&s, c);
            let enabled = rules.iter().filter(|r| r.enabled).count();
            let mut out: Vec<AnyElement> = Vec::new();
            if rules.is_empty() && super::categories_now(&s, c).is_empty() {
                out.push(ui::card().gap(px(4.0)).child(ui::title("No managed rules yet"))
                    .child(ui::caption_wrap("An up-to-date server adds the rule columns when it starts. Sync after the server is updated.")).into_element());
                return out;
            }
            out.extend(starter_offer(c, enabled, sync.clone(), Some(super::Tab::Suggest)));
            out
        })
    };
    let tester = test_card(c);
    let filter = view().gap(px(4.0))
        .child(view().max_w(px(360.0)).child(field(c.filter, "Filter rules: pattern or category", None, || {})))
        .child(dynamic({
            let s = s.clone();
            move || {
                let rules = super::rules_now(&s, c);
                let enabled = rules.iter().filter(|r| r.enabled).count();
                let users = rules.iter().filter(|r| r.origin != "seed").count();
                ui::caption_wrap(format!("{} rules · {} on · {} yours. First match wins: a row you set by hand, then your rules, then the starter rules, \
                    each by priority (lower first).", fmt::count(rules.len() as f64), fmt::count(enabled as f64), fmt::count(users as f64)))
            }
        }))
        .child(dynamic(move || c.load_error.get().map(error_line)));
    let list = dynamic(move || {
        let rules = super::rules_now(&s, c);
        let q = c.filter.get();
        let shown = super::filter_rules(&rules, &q);
        let total = shown.len();
        let cap = if c.show_all.get() || !q.trim().is_empty() { total } else { total.min(RULES_SHOWN) };
        let editing = c.editing.get();
        let names = picker_names(&s, &super::categories_now(&s, c));
        let header = view().flex_row().items_center().gap(px(4.0)).py(px(6.0)).px(px(12.0)).border_b_1().border_color(theme().border)
            .child(cell(W_RANK).child(ui::eyebrow("#")))
            .child(cell(W_ORIGIN).child(ui::eyebrow("Origin")))
            .child(cell(W_ON).child(ui::eyebrow("On")))
            .child(cell(W_PRIO).child(ui::eyebrow("Prio")))
            .child(view().flex_1().min_w(px(80.0)).child(ui::eyebrow("Contains")))
            .child(cell(W_CAT).child(ui::eyebrow("Category")))
            .child(cell(W_DIR).child(ui::eyebrow("Dir")))
            .child(cell(W_SHARE).child(ui::eyebrow("Share")))
            .child(cell(W_ROWS).child(ui::eyebrow("Rows")))
            .child(view().w(px(W_ACT)).flex_shrink_0());
        let mut card = ui::card().p(px(0.0)).gap(px(0.0)).child(header);
        if shown.is_empty() {
            card = card.child(ui::caption(if rules.is_empty() { "No rules yet." } else { "No rule matches the filter." }).p(px(12.0)));
        }
        for r in shown.iter().take(cap) {
            let line = if editing == Some(r.id) { edit_row(c, r, &names, &sync) } else { row(c, r, &sync) };
            card = card.child(line);
        }
        let mut out = view().gap(px(8.0)).child(card);
        if cap < total {
            out = out.child(view().flex_row().justify_center()
                .child(ui::button(&format!("Show all {}", fmt::count(total as f64)), None, Btn::Outline, move || c.show_all.set(true))));
        } else if total > 0 && !q.trim().is_empty() {
            out = out.child(ui::caption(format!("{} of {} rules", fmt::count(total as f64), fmt::count(rules.len() as f64))));
        }
        out
    });
    view().gap(px(sp::GRID)).child(controls).child(tester).child(filter).child(list)
}

fn origin_chip(origin: &str) -> View {
    match origin {
        "seed" => ui::chip("starter", theme().muted_foreground),
        "suggested" => ui::chip("suggested", theme().primary),
        _ => ui::chip("yours", ui::money_in()),
    }
}

fn row(c: Cats, r: &Rule, sync: &Rc<dyn Fn()>) -> View {
    let id = r.id;
    let (on, sync1, sync2) = (r.enabled, sync.clone(), sync.clone());
    let toggle = switch(on, move || {
        c.send(format!("Rule #{id} {}", if on { "off" } else { "on" }), cats::patch_rule(id, json!({"enabled": !on})), sync1.clone());
    });
    let r2 = r.clone();
    view().flex_row().items_center().gap(px(4.0)).py(px(5.0)).px(px(12.0)).border_b_1().border_color(theme().border.opacity(0.6))
        .opacity(if r.enabled { 1.0 } else { 0.55 })
        .child(cell(W_RANK).child(ui::caption(r.rank.map_or("–".to_string(), |k| (k + 1).to_string())).tabular_nums()))
        .child(cell(W_ORIGIN).child(origin_chip(&r.origin)))
        .child(cell(W_ON).child(toggle))
        .child(cell(W_PRIO).child(text(r.priority.to_string()).text_size(px(ts::CAPTION)).tabular_nums()))
        .child(view().flex_1().min_w(px(80.0)).child(text(format!("\u{201c}{}\u{201d}", r.pattern)).text_size(px(ts::CAPTION)).number_of_lines(1u32)))
        .child(cell(W_CAT).child(category::label(&r.category)))
        .child(cell(W_DIR).child(ui::caption(direction_label(r.direction.as_deref()))))
        .child(cell(W_SHARE).child(ui::caption(r.share.map(|s| format!("{:.1}%", s * 100.)).unwrap_or_default())))
        .child(cell(W_ROWS).child(ui::caption(if r.hits > 0 { fmt::count(r.hits as f64) } else { String::new() }).tabular_nums().text_right()))
        .child(view().flex_row().w(px(W_ACT)).flex_shrink_0().justify_end()
            .child(icon_btn("pencil", "Edit this rule", true, move || start_edit(c, &r2)))
            .child(icon_btn("trash", "Delete this rule", true, move || {
                c.send(format!("Rule #{id} deleted"), cats::delete_rule(id), sync2.clone());
            })))
}

fn start_edit(c: Cats, r: &Rule) {
    c.e_priority.set(r.priority.to_string());
    c.e_pattern.set(r.pattern.clone());
    c.e_share.set(r.share.map(|s| format!("{}", (s * 1000.).round() / 10.)).unwrap_or_default());
    c.e_category.set(Some(r.category.clone()));
    c.e_direction.set(r.direction.clone());
    c.editing.set(Some(r.id));
}

fn save_edit(c: Cats, rules: &[Rule], sync: &Rc<dyn Fn()>) {
    let Some(id) = c.editing.get_untracked() else { return };
    let Some(r) = rules.iter().find(|r| r.id == id) else { return };
    match super::rule_changes(r, &c.e_priority.get_untracked(), &c.e_pattern.get_untracked(), &c.e_share.get_untracked(),
        c.e_category.get_untracked().as_deref(), c.e_direction.get_untracked().as_deref()) {
        // the form stays open, with what to fix
        Err(e) => c.note.set(Some((false, e))),
        Ok(f) => {
            c.editing.set(None);
            if !f.is_empty() {
                c.send(format!("Rule #{id} saved"), cats::patch_rule(id, Value::Object(f)), sync.clone());
            }
        }
    }
}

fn edit_row(c: Cats, r: &Rule, names: &[String], sync: &Rc<dyn Fn()>) -> View {
    let rules = Rc::new(vec![r.clone()]);
    let save = {
        let (rules, sync) = (rules.clone(), sync.clone());
        move || save_edit(c, &rules, &sync)
    };
    let cat_btn = chooser(dropdown(&c.e_category.get().unwrap_or_default(), true).w_full(), names.to_vec(), None,
        Rc::new(move |n| c.e_category.set(Some(n))));
    let dir_btn = {
        let mut m = menu().popup_class(POPUP).trigger(dropdown(direction_label(c.e_direction.get().as_deref()), true));
        for (l, d) in [("Money in", Some("in")), ("Money out", Some("out")), ("Both", None)] {
            m = m.child(check_item(l, c.e_direction.get().as_deref() == d, move || c.e_direction.set(d.map(String::from))));
        }
        m
    };
    view().flex_row().items_center().gap(px(4.0)).py(px(5.0)).px(px(12.0)).border_b_1().border_color(theme().border.opacity(0.6))
        .bg(theme().accent.opacity(0.4))
        .child(cell(W_RANK).child(ui::caption(r.rank.map_or("–".to_string(), |k| (k + 1).to_string())).tabular_nums()))
        .child(cell(W_ORIGIN).child(origin_chip(&r.origin)))
        .child(cell(W_ON))
        .child(field(c.e_priority, "50", Some(W_PRIO), save.clone()))
        .child(view().flex_1().min_w(px(80.0)).child(field(c.e_pattern, "pattern", None, save.clone()).min_w(px(80.0))))
        .child(view().w(px(W_CAT)).flex_shrink_0().child(cat_btn))
        .child(view().w(px(W_DIR + 8.0)).flex_shrink_0().child(dir_btn))
        .child(field(c.e_share, "all", Some(W_SHARE), save.clone()))
        .child(view().flex_row().gap(px(4.0)).flex_shrink_0()
            .child(ui::button("Save", None, Btn::Primary, save))
            .child(ui::button("Cancel", None, Btn::Ghost, move || c.editing.set(None))))
}

fn test_card(c: Cats) -> View {
    let run = move || {
        let desc = c.t_desc.get_untracked();
        if desc.trim().is_empty() {
            return;
        }
        if crate::store::demo() {
            c.tested.set(Some(Err("The demo household has no server to test against.".into())));
            return;
        }
        let amount = c.t_amount.get_untracked().trim().replace(',', "").parse::<f64>().unwrap_or(-1.);
        let fut = cats::test_rule(&desc, amount);
        spawn(async move {
            let r = super::reply_json(fut.await).and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()));
            c.tested.set(Some(r));
        });
    };
    let result = dynamic(move || {
        c.tested.get().map(|r| match r {
            Err(e) => error_line(e),
            Ok(tr) => {
                let quote = |p: &str| format!("\u{201c}{p}\u{201d}");
                view().gap(px(4.0))
                    .child(view().flex_row().items_center().gap(px(8.0))
                        .child(view().flex_row().items_center().gap(px(6.0))
                            .child(crate::icon::icon(&category::icon(&tr.category), 14.0))
                            .child(text(tr.category.clone()).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM)))
                        .children(tr.winner.as_ref().map(|w| ui::caption(format!("rule #{} {}", w.id, quote(&w.pattern))))))
                    .child(ui::caption_wrap(tr.why.clone()))
                    .children((!tr.also.is_empty()).then(|| ui::caption_wrap(format!("Also matching, later: {}",
                        tr.also.iter().take(6).map(|a| format!("{} → {}", quote(&a.pattern), a.category)).collect::<Vec<_>>().join(", ")))))
                    .children((!tr.disabled.is_empty()).then(|| ui::caption_wrap(format!("Switched off but matching: {}",
                        tr.disabled.iter().map(|a| quote(&a.pattern)).collect::<Vec<_>>().join(", ")))))
            }
        })
    });
    ui::card().gap(px(8.0))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(ui::title("Test"))
            .child(ui::caption("which rule wins a transaction, and why")))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(field(c.t_desc, "A description, e.g. SUSHIRO MOS HK", None, run))
            .child(field(c.t_amount, "-120", Some(110.0), run))
            .child(ui::button("Test", Some("search"), Btn::Outline, run)))
        .child(result)
}
