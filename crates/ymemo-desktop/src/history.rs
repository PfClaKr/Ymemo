//! History window: the past versions of one memo or folder, and putting one back.
//!
//! The revisions come from `ymemo_core::history`, which reads them out of the change logs.
//! They are read when the window opens and again after a restore, because a restore is itself
//! a new revision, and kept while it shows them.

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use ymemo_core::title::derive_title;
use ymemo_core::history::{changed_line, Entity, Revision, RevisionKind};
use ymemo_i18n::t;

use crate::state::{touch, Ctx};
use crate::window::present_dialog;
use crate::{HistoryWindow, ListWindow, RevisionRow};

/// What the open history window is showing, with the versions its rows stand for: a merge can
/// put others in between, and a row's index would then name another one. `None` once locked.
pub(crate) type Subject = Rc<RefCell<Option<(Entity, String, Vec<Revision>)>>>;

/// Connects the window's callbacks. `subject` is shared with the callers that open it.
pub(crate) fn wire(ctx: &Ctx, win: &HistoryWindow, subject: &Subject) {
    {
        let weak = win.as_weak();
        win.global::<crate::Links>().on_follow(move |to| {
            let weak = weak.clone();
            crate::sticky::links::follow(crate::sticky::links::target_of(&to), move |why| {
                if let Some(w) = weak.upgrade() {
                    w.set_status(crate::hangul::said(why));
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        win.on_selection_changed(move || {
            if let Some(w) = weak.upgrade() {
                show_preview(&w);
            }
        });
    }
    {
        // Closed for good, by the window manager too: the versions are the memo once for each
        // save, and stayed in memory until the vault was locked.
        let (weak, open) = (win.as_weak(), subject.clone());
        let shut = move || {
            if let Some(w) = weak.upgrade() {
                close(&w, &open);
            }
        };
        win.on_close_requested(shut.clone());
        crate::window::on_wm_close(win.window(), shut);
    }
    {
        let ctx = ctx.clone();
        let weak = win.as_weak();
        let subject = subject.clone();
        win.on_restore(move |index| {
            let Some(w) = weak.upgrade() else { return };
            let Some((entity, id, picked)) = subject.borrow().as_ref().map(|(entity, id, shown)| {
                (*entity, id.clone(), usize::try_from(index).ok().and_then(|i| shown.get(i).cloned()))
            }) else {
                return;
            };
            touch(&ctx);

            // What is still being typed becomes a version of its own, not something the
            // restore writes over.
            if entity == Entity::Memo {
                crate::sticky::save_pending(&ctx, &id);
            }
            let restored = {
                let Some(mut guard) = ctx.vault_mut() else { return };
                match &picked {
                    Some(rev) => guard.restore(entity, &id, rev),
                    None => Err(anyhow::anyhow!(t!("msg.history_gone"))),
                }
            };
            match restored {
                Ok(()) => w.set_status(crate::hangul::said(t!("msg.history_restored"))),
                Err(e) => {
                    w.set_status(crate::hangul::said(e));
                    return;
                }
            }
            // The restore is now the newest revision, and the list has to show it.
            //
            // The selection goes to the top — the version just written, which is what the memo
            // now says. Not left where it was: `selected` is an index into a list that has just
            // grown a row at the top, so it would sit on the revision *below* the one it was
            // pointing at, and a second press would put back a version nobody chose.
            refresh(&ctx, &w, &subject, entity, &id);
            w.set_selected(0);
            crate::list::refresh_after_restore(&ctx, entity, &id);
        });
    }
}

/// The list's history button: past versions of the memo or folder a row stands for.
pub(crate) fn wire_list(ctx: &Ctx, list: &ListWindow, win: &HistoryWindow, subject: &Subject) {
    let ctx = ctx.clone();
    let list_weak = list.as_weak();
    let win = win.as_weak();
    let subject = subject.clone();
    list.on_show_history(move |id, is_group| {
        touch(&ctx);
        let Some(w) = win.upgrade() else { return };
        let Some(list) = list_weak.upgrade() else { return };
        let entity = if is_group { Entity::Group } else { Entity::Memo };
        show(&ctx, &w, &subject, entity, &id, Some(list.window()));
    });
}

/// Opens the window on one memo or folder, over `from` — the list or the note it was asked
/// for from.
pub(crate) fn show(
    ctx: &Ctx,
    win: &HistoryWindow,
    subject: &Subject,
    entity: Entity,
    id: &str,
    from: Option<&slint::Window>,
) {
    *subject.borrow_mut() = Some((entity, id.to_string(), Vec::new()));
    win.set_status(SharedString::new());
    win.set_of_folder(entity == Entity::Group);
    // Opened on the newest version, so the pane beside the list shows something straight away
    // — it used to open on a sentence asking for a click. Up and down step from there.
    win.set_selected(0);
    refresh(ctx, win, subject, entity, id);
    present_dialog(win, (560.0, 480.0), from);
}

/// Closes the window and drops every version in it: they are the memo's text, and hidden is
/// not gone.
pub(crate) fn close(win: &HistoryWindow, subject: &Subject) {
    subject.borrow_mut().take();
    win.set_revisions(ModelRc::default());
    win.set_preview_blocks(ModelRc::default());
    win.set_subject(SharedString::new());
    let _ = win.hide();
    ymemo_core::give_back_memory();
}

/// Writes the open window's rows again, for a language that has just changed.
pub(crate) fn refresh_open(ctx: &Ctx) {
    crate::state::APP.with(|a| {
        let app = a.borrow();
        let Some(app) = app.as_ref().filter(|a| a.history.window().is_visible()) else { return };
        let open = app.history_subject.borrow().as_ref().map(|(entity, id, _)| (*entity, id.clone()));
        if let Some((entity, id)) = open {
            app.history.set_status(SharedString::new());
            refresh(ctx, &app.history, &app.history_subject, entity, &id);
        }
    });
}

/// Reloads the revisions and the heading.
fn refresh(ctx: &Ctx, win: &HistoryWindow, subject: &Subject, entity: Entity, id: &str) {
    // Mutable because reading a memo's past reads the document, and `AutoCommit` settles any
    // pending edit before it hands over its changes.
    let Some(mut guard) = ctx.vault_mut() else { return };
    let v = &mut *guard;

    // Named the way the list names the row, first line and all: a memo with no title of its
    // own was headed "(untitled)" over a page of its own writing.
    let name = match entity {
        Entity::Memo => v.store().get(id).ok().flatten().map(|m| crate::sticky::display_title(&m)),
        Entity::Group => v.store().get_group(id).ok().flatten().map(|g| g.name),
    };
    win.set_subject(SharedString::from(crate::hangul::for_slint(&match name {
        Some(n) if !n.trim().is_empty() => n,
        // Deleted, or never named: say so rather than showing an empty heading.
        _ => untitled(entity),
    })));

    let markdown = entity == Entity::Memo && v.store().get(id).ok().flatten().is_some_and(|m| m.markdown);
    win.set_markdown(markdown);
    let revisions = match v.history(entity, id) {
        Ok(r) => r,
        Err(e) => {
            win.set_status(crate::hangul::said(e));
            return;
        }
    };
    let device_id = v.device_id().to_string();
    // Newest first: the version you want back is nearly always a recent one.
    let newest = revisions.len().saturating_sub(1);
    let rows: Vec<RevisionRow> = revisions
        .iter()
        .enumerate()
        .rev()
        .map(|(i, r)| row(i, r, i.checked_sub(1).map(|b| &revisions[b]), entity, &device_id, i == newest, markdown))
        .collect();
    win.set_revisions(ModelRc::new(VecModel::from(rows)));
    *subject.borrow_mut() = Some((entity, id.to_string(), revisions));
    // The rows changed under the selection even when its index did not, which is the case
    // after every restore: same index, a new version in it.
    show_preview(win);
}

/// Draws the chosen version the way its note's read view would.
fn show_preview(win: &HistoryWindow) {
    let body = usize::try_from(win.get_selected())
        .ok()
        .and_then(|at| win.get_revisions().row_data(at))
        .map(|row| row.body.to_string())
        .unwrap_or_default();
    win.set_preview_blocks(ModelRc::new(VecModel::from(crate::markdown::blocks(&body, win.get_markdown()))));
}

/// One core revision as a display row. `current` is the newest one, which is what the memo
/// already holds: putting it back would change nothing and only add a row, so it is marked
/// rather than offered.
fn row(
    index: usize,
    rev: &Revision,
    before: Option<&Revision>,
    entity: Entity,
    this_device: &str,
    current: bool,
    markdown: bool,
) -> RevisionRow {
    let mut kind = match rev.kind {
        RevisionKind::Created => t!("ui.history_created"),
        RevisionKind::Edited => t!("ui.history_edited"),
        RevisionKind::Deleted => t!("ui.history_deleted"),
    };
    if current && rev.kind != RevisionKind::Deleted {
        kind = format!("{kind} · {}", t!("ui.history_current"));
    }
    // `created_at` only moves when a deleted memo is brought back: noise beside what the user
    // changed. So is every field there is, on the revision that made the memo.
    let mut changed: Vec<String> = rev
        .changed
        .iter()
        .filter(|f| *f != "created_at" && rev.kind != RevisionKind::Created)
        .filter(|f| *f != "body")
        .map(|f| field_label(f))
        .collect();
    // The writing last, with the line that changed: "내용" alone was on every row.
    if rev.kind == RevisionKind::Edited && rev.changed.iter().any(|f| f == "body") {
        let line = changed_line(before.map_or("", |b| b.field("body")), rev.field("body"));
        let label = field_label("body");
        changed.push(line.map_or(label.clone(), |line| format!("{label}: {line}")));
    }
    let (heading, body) = match entity {
        Entity::Memo => {
            let (title, body) = (rev.field("title"), rev.field("body"));
            let title = if title.trim().is_empty() { derive_title(body, markdown) } else { title.to_string() };
            (title, body.to_string())
        }
        Entity::Group => (rev.field("name").to_string(), String::new()),
    };
    let heading = if heading.trim().is_empty() { untitled(entity) } else { heading };
    RevisionRow {
        index: index as i32,
        when: SharedString::from(crate::hangul::for_slint(&revision_time(rev.at, chrono::Local::now()))),
        device: SharedString::from(crate::hangul::for_slint(&if rev.device == this_device {
            t!("ui.history_this_device")
        } else {
            t!("ui.history_other_device")
        })),
        kind: SharedString::from(crate::hangul::for_slint(&kind)),
        changed: SharedString::from(crate::hangul::for_slint(&changed.join(", "))),
        heading: SharedString::from(crate::hangul::for_slint(&heading)),
        // As it was written, not `for_slint`: this is the text a copy puts on the clipboard.
        body: SharedString::from(body),
        color: SharedString::from(rev.field("color")),
        restorable: !current && rev.kind != RevisionKind::Deleted,
    }
}

/// When a revision was made, as a person reads a list of them: "오늘 13:04", "어제 18:20",
/// "9월 27일 13:04", and the year only once it is not this one. The time always stays —
/// two revisions a minute apart are what this window is for telling apart.
pub(crate) fn revision_time<Tz: chrono::TimeZone>(millis: i64, now: chrono::DateTime<Tz>) -> String {
    use chrono::{Datelike, Timelike};
    let tz = now.timezone();
    let Some(t) = tz.timestamp_millis_opt(millis).single() else { return String::new() };
    let time = format!("{:02}:{:02}", t.hour(), t.minute());
    let days = now.date_naive().signed_duration_since(t.date_naive()).num_days();
    match days {
        0 => t!("msg.when_today", time = time),
        1 => t!("msg.when_yesterday", time = time),
        _ if t.year() == now.year() => t!("msg.when_date", month = t.month(), day = t.day(), time = time),
        _ => t!("msg.when_date_year", year = t.year(), month = t.month(), day = t.day(), time = time),
    }
}

/// What a memo or folder with no name at all is called, as the list calls it.
fn untitled(entity: Entity) -> String {
    match entity {
        Entity::Memo => t!("ui.list_memo_untitled"),
        Entity::Group => t!("ui.list_group_untitled"),
    }
}

/// A document field name in the user's language.
fn field_label(field: &str) -> String {
    match field {
        "title" => t!("ui.history_field_title"),
        "body" => t!("ui.history_field_body"),
        "name" => t!("ui.history_field_name"),
        "color" => t!("ui.history_field_color"),
        "opacity" => t!("ui.history_field_opacity"),
        "group_id" | "parent_id" => t!("ui.history_field_folder"),
        // created_at only moves on a restore of a resurrected memo; not worth a string.
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    /// What is copied out of an old version is pasted into notes and other apps.
    #[test]
    fn an_old_version_is_copied_as_it_was_written() {
        let rev = Revision {
            at: 0,
            device: String::new(),
            kind: RevisionKind::Edited,
            fields: [("body".to_string(), "감사 각".to_string())].into(),
            changed: Vec::new(),
        };
        assert_eq!(row(0, &rev, None, Entity::Memo, "", false, false).body, "감사 각");
    }

    /// Making a memo sets every field it has; only an edit says which ones moved.
    #[test]
    fn the_version_that_made_a_memo_lists_no_fields() {
        let changed = |kind| {
            let rev = Revision {
                at: 0,
                device: String::new(),
                kind,
                fields: [("body".to_string(), "a".to_string())].into(),
                changed: vec!["title".to_string(), "body".to_string()],
            };
            row(0, &rev, None, Entity::Memo, "", false, false).changed
        };
        assert_eq!(changed(RevisionKind::Created), "");
        assert_ne!(changed(RevisionKind::Edited), "");
    }

    #[test]
    fn revisions_read_by_day_and_keep_their_time() {
        let now = Utc.with_ymd_and_hms(2026, 9, 27, 15, 0, 0).unwrap();
        let at = |y, mo, d, h, mi| Utc.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap().timestamp_millis();
        assert_eq!(revision_time(at(2026, 9, 27, 13, 4), now), t!("msg.when_today", time = "13:04"));
        assert_eq!(revision_time(at(2026, 9, 26, 18, 20), now), t!("msg.when_yesterday", time = "18:20"));
        assert_eq!(
            revision_time(at(2026, 3, 1, 9, 5), now),
            t!("msg.when_date", month = 3, day = 1, time = "09:05")
        );
        assert_eq!(
            revision_time(at(2024, 12, 31, 23, 59), now),
            t!("msg.when_date_year", year = 2024, month = 12, day = 31, time = "23:59")
        );
    }
}
