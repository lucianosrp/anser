//! The Categories tab: add, rename, reorder, set kind and flags, pick an
//! icon, merge, delete.

use std::rc::Rc;

use finance_core::categories::{self as cats, Category};
use nsh_base::{menu, theme};
use nsh_core::prelude::*;
use serde_json::json;

use super::{Cats, chooser, dropdown, field, icon_btn, picker_names, plural};
use crate::filterbar::{POPUP, check_item, menu_line};
use crate::store::Store;
use crate::ui::{self, Btn, ts};
use crate::zoom::px;

const FIXED: [(&str, &str, &str); 3] = [
    ("auto", "Fixed if steady", "Fixed if steady (6+ months, ±15%)"),
    ("always", "Fixed", "Always fixed"),
    ("never", "Never fixed", "Never fixed"),
];

const RECURRING: [(&str, &str); 3] = [
    ("strong", "Recurring by nature (a steady cadence is enough)"),
    ("neutral", "Recurring when cadence and amount are steady"),
    ("strict", "Everyday spending (only a near-perfect pattern recurs)"),
];

pub fn tab(s: &Rc<Store>, c: Cats, sync: Rc<dyn Fn()>) -> View {
    let add = {
        let sync = sync.clone();
        move || {
            let name = c.new_name.get_untracked().trim().to_string();
            if name.is_empty() || c.busy.get_untracked() {
                return;
            }
            c.new_name.set(String::new());
            c.send(format!("Added {name}"), cats::create_category(json!({"name": name})), sync.clone());
        }
    };
    let head = view().gap(px(ui::sp::GRID))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(field(c.new_name, "New category name", Some(240.0), add.clone()))
            .child(ui::button("Add category", Some("plus"), Btn::Primary, add)))
        .child(ui::caption_wrap("Kind decides what counts as spending; fixed, the Spending page's fixed costs; reimbursable money is never a budget suggestion. \
            Press an icon to change it, a name to rename it."));
    let s = s.clone();
    let list = dynamic(move || {
        let list = super::categories_now(&s, c);
        if list.is_empty() {
            return ui::card().gap(px(4.0)).child(ui::title("No categories table yet"))
                .child(ui::caption_wrap("An up-to-date server makes it when it starts. Sync after the server is updated.")).into_element();
        }
        let names = picker_names(&s, &list);
        let n = list.len();
        let order: Rc<Vec<String>> = Rc::new(list.iter().map(|c| c.name.clone()).collect());
        let rows = list.iter().enumerate().map(|(i, cat)| row(c, cat, i, n, &names, &order, &sync).into_element());
        ui::card().p(px(0.0)).gap(px(0.0)).children(rows).into_element()
    });
    view().gap(px(ui::sp::GRID)).child(head).child(list)
}

fn row(c: Cats, cat: &Category, i: usize, n: usize, names: &[String], order: &Rc<Vec<String>>, sync: &Rc<dyn Fn()>) -> View {
    let name = cat.name.clone();
    let other = name == cats::OTHER;
    let renaming = c.renaming.get().as_deref() == Some(name.as_str());
    let picking = c.icon_for.get().as_deref() == Some(name.as_str());

    let mover = |step: i32, icon: &str, tip: &str, ok: bool| {
        let (name, order, sync) = (name.clone(), order.clone(), sync.clone());
        icon_btn(icon, tip, ok, move || {
            if let Some(o) = super::moved_order(&order, &name, step) {
                c.send("Reordered".into(), cats::reorder(&o), sync.clone());
            }
        })
    };
    let movers = view().gap(px(0.0)).flex_shrink_0()
        .child(mover(-1, "chevron-up", "Move up", i > 0))
        .child(mover(1, "chevron-down", "Move down", i + 1 < n));

    let tile = {
        let name = name.clone();
        view().cursor(Cursor::Pointer).on_press(move |_: &PressEvent| {
            c.icon_for.update(|f| *f = if f.as_deref() == Some(name.as_str()) { None } else { Some(name.clone()) });
        }).child(crate::category::tile(&cat.name, 28.0)).tooltip(super::tip("Change the icon"))
    };

    let meta = {
        let mut m = format!("{} · {}", plural(cat.rows, "row"), plural(cat.rules, "rule"));
        if cat.reimbursable {
            m.push_str(" · reimbursable");
        }
        if cat.hidden {
            m.push_str(" · hidden");
        }
        m
    };
    let name_el = if renaming {
        let (old, sync) = (name.clone(), sync.clone());
        let finish = move || {
            c.renaming.set(None);
            let new = c.rename_to.get_untracked().trim().to_string();
            if !new.is_empty() && new != old {
                c.send(format!("Renamed {old} to {new}"), cats::patch_category(&old, json!({"name": new})), sync.clone());
            }
        };
        view().flex_1().min_w(px(0.0)).flex_row().items_center().gap(px(6.0))
            .child(field(c.rename_to, "Name", None, finish.clone()).min_w(px(120.0)))
            .child(ui::button("Rename", None, Btn::Primary, finish))
            .child(ui::button("Cancel", None, Btn::Ghost, move || c.renaming.set(None)))
    } else {
        let name2 = name.clone();
        let title = view().flex_row().items_center().gap(px(6.0))
            .child(text(cat.name.clone()).min_w(px(0.0)).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM).number_of_lines(1u32))
            .when(!other, |d| d.child(crate::icon::icon("pencil", 11.0).text_color(theme().muted_foreground)));
        view().flex_1().min_w(px(0.0)).child(if other {
            title
        } else {
            title.cursor(Cursor::Pointer).on_press(move |_: &PressEvent| {
                c.rename_to.set(name2.clone());
                c.renaming.set(Some(name2.clone()));
            })
        }).child(ui::caption(meta).tabular_nums())
    };

    // kind
    let kind = {
        let mut m = menu().popup_class(POPUP).trigger(dropdown(cats::kind_label(&cat.kind), true));
        for k in cats::KINDS {
            let (name, sync) = (name.clone(), sync.clone());
            m = m.child(check_item(cats::kind_label(k), cat.kind == k, move || c.patch(&name, json!({"kind": k}), &sync)));
        }
        m
    };
    // fixed
    let fixed = {
        let label = FIXED.iter().find(|f| f.0 == cat.fixed).map_or("Fixed if steady", |f| f.1);
        let mut m = menu().popup_class(POPUP).trigger(dropdown(label, false));
        for (v, _, long) in FIXED {
            let (name, sync) = (name.clone(), sync.clone());
            m = m.child(check_item(long, cat.fixed == v, move || c.patch(&name, json!({"fixed": v}), &sync)));
        }
        m
    };
    // more: the flags
    let more = {
        let (reimb, hidden) = (cat.reimbursable, cat.hidden);
        let (recurring, placeless, obligation) = (cats::recurring_hint(&cat.name), cats::placeless(&cat.name), cats::obligation(&cat.name));
        let flag = |label: &'static str, field: &'static str, on: bool| {
            let (name, sync) = (name.clone(), sync.clone());
            check_item(label, on, move || c.patch(&name, json!({ field: !on }), &sync))
        };
        let mut m = menu().popup_class(POPUP).trigger(view().w(px(26.0)).h(px(26.0)).rounded(ui::r(6.0)).items_center().justify_center()
            .cursor(Cursor::Pointer).hover(|s| s.bg(theme().accent))
            .child(crate::icon::icon("ellipsis", 14.0).text_color(theme().muted_foreground)))
            .child(flag("Reimbursable (money that comes back)", "reimbursable", reimb))
            .child(flag("Hidden from the pickers", "hidden", hidden))
            .child(flag("Paid from anywhere (places nobody on a trip)", "placeless", placeless))
            .child(flag("An obligation (never \"maybe forgotten\")", "obligation", obligation))
            .child(menu_line());
        for (r, l) in RECURRING {
            let (name, sync) = (name.clone(), sync.clone());
            m = m.child(check_item(l, recurring == r, move || c.patch(&name, json!({"recurring": r}), &sync)));
        }
        m
    };
    // merge and delete: a list of the other categories under the button
    let merge = {
        let choices: Vec<String> = names.iter().filter(|n| **n != name && n.as_str() != cats::OTHER).cloned().collect();
        let (from, sync) = (name.clone(), sync.clone());
        let btn = icon_btn("git-merge", "Merge into another category", !other, || {});
        let btn = if other { btn } else { btn.on_press(|_: &PressEvent| {}) };
        chooser(btn, choices, None, Rc::new(move |into| {
            c.send(format!("Merged {from} into {into}"), cats::merge(&from, &into), sync.clone());
        }))
    };
    let delete = {
        let choices: Vec<String> = names.iter().filter(|n| **n != name).cloned().collect();
        let (from, sync) = (name.clone(), sync.clone());
        let first = Some((cats::OTHER.to_string(), format!("{}: back to uncategorized (its rules go)", cats::OTHER)));
        let choices: Vec<String> = choices.into_iter().filter(|n| n != cats::OTHER).collect();
        chooser(icon_btn("trash", "Delete: its rows go to another category", !other, || {}), choices, first, Rc::new(move |into| {
            c.send(format!("Deleted {from}"), cats::delete_category(&from, &into), sync.clone());
        }))
    };

    let kind = view().flex_shrink_0().min_w(px(88.0)).flex_row().justify_end().child(kind);
    let fixed = view().flex_shrink_0().w(px(120.0)).child(fixed);
    let merge = if other { icon_btn("git-merge", "", false, || {}).into_element() } else { merge.into_element() };
    let delete = if other { icon_btn("trash", "", false, || {}).into_element() } else { delete.into_element() };
    let line = if crate::shell::compact() {
        // the phone layout: the name on a line of its own, the controls under it
        view().gap(px(4.0)).py(px(8.0)).px(px(12.0))
            .child(view().flex_row().items_center().gap(px(8.0)).child(tile).child(name_el))
            .child(view().flex_row().flex_wrap().items_center().gap(px(8.0)).child(kind).child(fixed).child(more).child(merge).child(delete).child(movers))
    } else {
        view().flex_row().items_center().gap(px(8.0)).py(px(6.0)).px(px(12.0))
            .child(movers).child(tile).child(name_el).child(kind).child(fixed).child(more).child(merge).child(delete)
    };

    let mut out = view().border_b_1().border_color(theme().border.opacity(0.6)).child(line);
    if picking {
        out = out.child(icon_picker(c, &cat.name, sync));
    }
    out
}

/// The icons a category can have, in a grid under its row.
fn icon_picker(c: Cats, name: &str, sync: &Rc<dyn Fn()>) -> View {
    let current = crate::category::picked(name);
    let tiles = crate::category::NAMED.iter().map(|icon| {
        let on = current.as_deref() == Some(*icon);
        let (name, sync) = (name.to_owned(), sync.clone());
        view().w(px(36.0)).h(px(36.0)).items_center().justify_center().rounded(ui::r(8.0)).cursor(Cursor::Pointer)
            .border_1().border_color(if on { theme().primary } else { theme().border })
            .bg(if on { theme().primary.opacity(0.14) } else { theme().primary.opacity(0.0) })
            .hover(|s| s.bg(theme().accent))
            .on_press(move |_: &PressEvent| {
                c.icon_for.set(None);
                c.patch(&name, json!({"icon": crate::category::pascal(icon)}), &sync);
            })
            .child(crate::icon::icon(icon, 17.0).text_color(if on { theme().primary } else { theme().foreground }))
    });
    let (reset_name, sync) = (name.to_owned(), sync.clone());
    view().gap(px(10.0)).px(px(12.0)).pb(px(12.0)).pt(px(4.0))
        .child(ui::caption(format!("An icon for {name}")))
        .child(view().flex_row().flex_wrap().gap(px(6.0)).children(tiles))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(ui::caption("From the name:"))
            .child(crate::icon::icon(crate::category::from_name(name), 16.0).text_color(theme().muted_foreground))
            .child(ui::button("Use the name's icon", None, Btn::Outline, move || {
                c.icon_for.set(None);
                c.patch(&reset_name, json!({"icon": null}), &sync);
            }))
            .child(ui::button("Cancel", None, Btn::Ghost, move || c.icon_for.set(None))))
}
