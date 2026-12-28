//! Model for the memo list window: flattens the group tree into rows and applies dragged
//! rows back to the core.

pub(crate) mod actions;

use ymemo_core::diag;
use std::collections::{HashMap, HashSet};

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::rc::Rc;
use ymemo_core::title::{derive_title, fence_tag};
use ymemo_core::{links, now_millis, vault::Vault, Memo};
use ymemo_i18n::t;

use crate::state::Ctx;
use crate::{FolderChoice, ListRow};

thread_local! {
    /// The tags in use, the most used first; see [`tags`].
    static TAGS: Rc<VecModel<SharedString>> = Rc::new(VecModel::default());
    /// What the right-click menu's "Move to" offers; see [`folder_choices`].
    static FOLDER_CHOICES: Rc<VecModel<FolderChoice>> = Rc::new(VecModel::default());
}

/// The model behind the list's "Move to", for the window to hold. [`refresh_list`] keeps
/// it current, so it follows renames and folders arriving from other devices.
pub(crate) fn folder_choices() -> ModelRc<FolderChoice> {
    FOLDER_CHOICES.with(|m| ModelRc::from(m.clone()))
}

/// The most tags the list shows: the rest are found by typing.
const TAGS_SHOWN: usize = 20;

/// The tags under the find box, for the window to hold. [`refresh_list`] keeps them current.
pub(crate) fn tags() -> ModelRc<SharedString> {
    TAGS.with(|m| ModelRc::from(m.clone()))
}

/// Empties them: they are the memos' own words, and the vault has been locked.
pub(crate) fn forget_tags() {
    TAGS.with(|m| m.set_vec(Vec::new()));
}

fn update_tags(memos: &[Memo]) {
    let next: Vec<SharedString> = links::all_tags(memos)
        .into_iter()
        .take(TAGS_SHOWN)
        .map(|(name, _)| crate::hangul::for_slint(&format!("#{name}")).into())
        .collect();
    TAGS.with(|m| {
        if m.iter().ne(next.iter().cloned()) {
            m.set_vec(next);
        }
    });
}

/// Every folder in tree order, after the top level. Rewritten only when it
/// changed: the list is refreshed on every keystroke in the find box, and replacing the model
/// under the open picker would scroll it back.
fn update_folder_choices(children: &HashMap<String, Vec<ymemo_core::Group>>) {
    fn walk(parent: &str, path: &str, depth: i32, children: &HashMap<String, Vec<ymemo_core::Group>>, out: &mut Vec<FolderChoice>) {
        let unnamed = t!("ui.list_group_untitled");
        for g in children.get(parent).map(Vec::as_slice).unwrap_or_default() {
            let path = format!("{path} {}", g.id);
            out.push(FolderChoice {
                id: SharedString::from(g.id.as_str()),
                name: SharedString::from(crate::hangul::for_slint(if g.name.is_empty() { &unnamed } else { &g.name })),
                color: SharedString::from(g.color.as_str()),
                depth,
                path: SharedString::from(&path),
            });
            walk(&g.id, &path, depth + 1, children, out);
        }
    }
    let mut next = vec![FolderChoice {
        id: SharedString::new(),
        name: SharedString::from(crate::hangul::for_slint(&t!("ui.list_menu_top_level"))),
        ..Default::default()
    }];
    walk("", "", 0, children, &mut next);
    FOLDER_CHOICES.with(|m| {
        if m.iter().ne(next.iter().cloned()) {
            m.set_vec(next);
        }
    });
}

/// Where a folder is among the choices, -1 for none.
pub(crate) fn folder_index(id: &str) -> i32 {
    FOLDER_CHOICES.with(|m| m.iter().position(|f| f.id == id).map_or(-1, |at| at as i32))
}

/// Empties the "Move to" choices: folder names are the vault's, and it has been locked.
pub(crate) fn forget_folder_choices() {
    FOLDER_CHOICES.with(|m| m.set_vec(Vec::new()));
}

/// Flattens the cached groups and memos into the list model.
///
/// Slint has no tree view, so the tree is walked depth-first into rows carrying a `depth`.
/// A collapsed group's contents produce no rows at all.
///
/// With a `query`, the tree is set aside and the rows are the matches, flat and undented:
/// what is being answered is "where is the memo that said X", and an answer buried three
/// folders deep, or hidden because one of them is collapsed, is not one. Folders match on
/// their name, memos on their title **and their body** — a memo's title is only its first
/// line, so title-only matching would miss most of what is written.
pub(crate) fn refresh_list(
    vault: &Vault,
    model: &VecModel<ListRow>,
    collapsed: &HashSet<String>,
    query: &str,
) {
    let (groups, memos) = match (vault.store().list_groups(), vault.store().list()) {
        (Ok(g), Ok(m)) => (g, m),
        (Err(e), _) | (_, Err(e)) => {
            diag!("could not read the list: {e}");
            return;
        }
    };

    // One query each for the whole list: which memos have a picture or a file on them.
    let read = |ids: anyhow::Result<HashSet<String>>| {
        ids.unwrap_or_else(|e| {
            diag!("could not read which memos have attachments: {e}");
            HashSet::new()
        })
    };
    let holding = Holding {
        photos: read(vault.store().memos_with_attachments()),
        files: read(vault.store().memos_with_files()),
    };
    update_tags(&memos);

    // The core lifts cyclic and orphaned groups to the top level.
    let children = ymemo_core::group_children(&groups);
    update_folder_choices(&children);

    let needle = one_line(query).to_lowercase();
    let tagged = links::tag_query(query).map(|name| links::with_tag(&memos, name)).unwrap_or_default();
    if !tagged.is_empty() {
        let row = |m: &&Memo| in_folder(with_snippet(holding.row(m, 0), m, &needle), &m.group_id, &groups);
        replace_rows(model, tagged.iter().map(row).collect());
        return;
    }
    if !needle.is_empty() {
        let mut rows: Vec<ListRow> = groups
            .iter()
            .filter(|g| holds(&g.name, &needle))
            .map(|g| in_folder(group_row(g, 0, false, 0), &g.parent_id, &groups))
            .collect();
        rows.extend(
            memos
                .iter()
                .filter(|m| holds(&m.title, &needle) || holds(&m.body, &needle))
                .map(|m| {
                    in_folder(with_snippet(holding.row(m, 0), m, &needle), &m.group_id, &groups)
                }),
        );
        replace_rows(model, rows);
        return;
    }

    let valid: HashSet<&str> = groups.iter().map(|g| g.id.as_str()).collect();

    let mut rows = Vec::new();
    push_group_rows("", 0, &children, &by_folder(&memos), collapsed, &holding, &mut rows);
    // Memos with no group, or whose group is gone, sit at the top level.
    for m in memos.iter().filter(|m| !valid.contains(m.group_id.as_str())) {
        rows.push(holding.row(m, 0));
    }
    replace_rows(model, rows);
}

/// Puts `rows` in the model and keeps the keyboard's row on the memo it was on: a merge that
/// put a row above it left the outline, and the Delete key, on its neighbour.
fn replace_rows(model: &VecModel<ListRow>, rows: Vec<ListRow>) {
    crate::state::APP.with(|a| {
        if let Some(app) = a.borrow().as_ref() {
            let was = app.list.get_selected();
            let now = selection_after(model, &rows, was);
            if now != was {
                app.list.set_selected(now);
            }
        }
    });
    update_in_place(model, rows);
}

/// Where the row at `selected` is in `rows`. Gone from it, the folder that was shut over it, or
/// else the nearest place left.
fn selection_after(model: &VecModel<ListRow>, rows: &[ListRow], selected: i32) -> i32 {
    let Some(old) = usize::try_from(selected).ok().and_then(|i| model.row_data(i)) else {
        return selected;
    };
    let at = |id: &str| rows.iter().position(|r| r.id == id);
    if let Some(i) = at(&old.id) {
        return i as i32;
    }
    // Several folders may stand between the two, all of them hidden now.
    let mut parent = old.parent;
    while let Some(was) = model.iter().find(|r| r.is_group && r.id == parent) {
        match at(&was.id) {
            Some(i) if was.expanded && !rows[i].expanded => return i as i32,
            Some(_) => break,
            None => parent = was.parent,
        }
    }
    selected.min(rows.len() as i32 - 1)
}

/// Rewrites only the rows that differ. `set_vec` throws every row's element away, and with
/// them the drag under way in one and the name being typed in another.
fn update_in_place(model: &VecModel<ListRow>, mut rows: Vec<ListRow>) {
    let tail = rows.split_off(rows.len().min(model.row_count()));
    while model.row_count() > rows.len() {
        model.remove(model.row_count() - 1);
    }
    for (i, row) in rows.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
    if !tail.is_empty() {
        model.extend(tail);
    }
}

/// The row with this id and where it is. Drags name their row by id: a folder opening or a
/// merge landing while one is under way moves the row, and its number is another memo's.
fn find_row(model: &VecModel<ListRow>, id: &str) -> Option<(i32, ListRow)> {
    model.iter().enumerate().find(|(_, r)| r.id == id).map(|(i, r)| (i as i32, r))
}

/// Sets the vault's name on the list window, in both the places it appears.
///
/// `vault-name` is the heading Slint draws and goes through [`crate::hangul::for_slint`];
/// `vault-title` is the desktop's own title bar, which Slint has nothing to do with and which
/// must carry the name as it is really spelled.
pub(crate) fn set_vault_name(list: &crate::ListWindow, name: &str) {
    list.set_vault_name(SharedString::from(crate::hangul::for_slint(name)));
    list.set_vault_title(SharedString::from(name));
}

/// Puts a failed write in front of the user, as well as in the log.
///
/// Every write returns a `Result`, and every caller here used to do the same thing with a
/// failed one — write a line to `ymemo.log` and carry on — which on a full disk or a vault
/// directory gone read-only made the app look like it had simply ignored the click, and made
/// a note typed into a sticky vanish on close with nothing said. The log is for a bug report;
/// this is for the person who is about to lose what they wrote.
pub(crate) fn report_write_failure(err: &anyhow::Error) {
    crate::state::APP.with(|a| {
        if let Some(app) = a.borrow().as_ref() {
            app.list
                .set_notice(crate::hangul::said(t!("msg.write_failed", error = err)));
        }
    });
}

/// Drops the find box's filter, on both sides: the query the model is rebuilt from and the
/// text in the box.
///
/// Called before anything new appears in the list. A memo or a folder made while a search is
/// on does not match it, so it is written, saved — and nowhere to be seen; the folder is
/// worse, since the rename it opens into has no row to draw on. Wanting a new note is the end
/// of the search that was running.
pub(crate) fn clear_search(ctx: &Ctx) {
    if ctx.query.borrow().is_empty() {
        return;
    }
    ctx.query.borrow_mut().clear();
    crate::state::APP.with(|a| {
        if let Some(app) = a.borrow().as_ref() {
            app.list.set_query(slint::SharedString::new());
        }
    });
}

/// Moves the row `id` into the group implied by row `dst`.
///
/// - Dropped on a group: into that group.
/// - Dropped on a memo: into that memo's group, i.e. beside it.
/// - Dropped past either end of the list: out to the top level.
pub(crate) fn move_row(ctx: &Ctx, id: &str, dst: i32) {
    let rows = &ctx.model;
    let Some((src, source)) = find_row(rows, id) else { return };
    if src == dst {
        return;
    }

    // Derive the new parent from the drop target; out of range means top level.
    let target_parent = {
        let Some(v) = ctx.vault_ref() else { return };
        match usize::try_from(dst).ok().and_then(|i| rows.row_data(i)) {
            Some(t) if t.is_group => t.id.to_string(),
            Some(t) => shown_in(&v, t.id.as_str()).unwrap_or_default(),
            None => String::new(), // dropped past the list
        }
    };
    move_to_folder(ctx, source.id.as_str(), source.is_group, &target_parent);
}

/// The folder a memo is drawn in, or `None` for a row that is not a memo. One whose folder is
/// gone, deleted on another device, is drawn at the top level.
fn shown_in(v: &Vault, id: &str) -> Option<String> {
    let folder = v.store().get(id).ok().flatten()?.group_id;
    let there = v.store().get_group(&folder).ok().flatten().is_some();
    Some(if there { folder } else { String::new() })
}

/// Puts a memo or a folder into `target_parent` ("" = the top level): the drop in
/// [`move_row`], and the right-click menu's "Move to". A folder is never put inside itself or
/// its own subtree, which would make the tree cyclic; that is refused silently, as a drop
/// that did not take.
pub(crate) fn move_to_folder(ctx: &Ctx, id: &str, is_group: bool, target_parent: &str) {
    let Some(mut guard) = ctx.vault_mut() else { return };
    let v = &mut *guard;
    let target_parent = target_parent.to_string();

    let res = if is_group {
        let id = id.to_string();
        // Never into itself or its own subtree; that would make the tree cyclic.
        let groups = match v.store().list_groups() {
            Ok(g) => g,
            Err(e) => {
                diag!("could not read the groups: {e}");
                return;
            }
        };
        if ymemo_core::is_descendant(&groups, &target_parent, &id) {
            return; // ignored, so the drop simply looks like it did not take
        }
        match v.store().get_group(&id) {
            Ok(Some(mut g)) if g.parent_id != target_parent => {
                g.parent_id = target_parent;
                g.updated_at = now_millis();
                v.upsert_group(&g)
            }
            _ => return,
        }
    } else {
        match v.store().get(id) {
            Ok(Some(mut m)) if m.group_id != target_parent => {
                m.group_id = target_parent;
                m.updated_at = now_millis();
                v.upsert(&m)
            }
            _ => return,
        }
    };
    if let Err(e) = res {
        diag!("move failed: {e}");
        report_write_failure(&e);
        return;
    }
    refresh_list(v, &ctx.model, &ctx.collapsed.borrow(), &ctx.query.borrow());
}

/// Drops a memo into a gap between two rows, which is how a folder gets arranged by hand.
///
/// The gap says both things at once — which folder the memo lands in, and where in it:
///
/// - The folder is the one that owns the row **above** the gap: that memo's folder, or the
///   folder whose own row it is (dropping right under an open folder puts the memo inside it,
///   at the top). Above the first row means the top level.
/// - The neighbours are the memos of that folder either side of the gap, skipping the one
///   being dragged — it is still in the list while it is being moved.
///
/// Folders never get here; `move_row` still handles those. What is being arranged is the
/// memos inside a folder, and a folder's own place comes from the tree it is in.
pub(crate) fn reorder_row(ctx: &Ctx, id: &str, gap: i32) {
    let rows = &ctx.model;
    let Some((src, source)) = find_row(rows, id) else { return };
    // The two gaps touching the memo are where it already is: not a move, and no write.
    if source.is_group || gap == src || gap == src + 1 {
        return;
    }

    let Some(mut guard) = ctx.vault_mut() else { return };
    let v = &mut *guard;
    let count = rows.row_count() as i32;
    let gap = gap.clamp(0, count);

    // Walk up from the gap for the first row that is not the one being dragged.
    let mut dest = String::new();
    for i in (0..gap).rev() {
        let Some(row) = rows.row_data(i as usize) else { continue };
        if row.id == source.id {
            continue;
        }
        dest = if row.is_group {
            if row.expanded {
                row.id.to_string() // just under an open folder: inside it
            } else {
                // A closed folder shows nothing of its contents, so a drop under it belongs
                // beside it rather than inside, where it would vanish.
                v.store().get_group(row.id.as_str()).ok().flatten().map(|g| g.parent_id).unwrap_or_default()
            }
        } else {
            shown_in(v, row.id.as_str()).unwrap_or_default()
        };
        break;
    }

    let neighbour = |v: &Vault, i: i32| -> Option<String> {
        let row = rows.row_data(i as usize)?;
        if row.is_group || row.id == source.id {
            return None;
        }
        (shown_in(v, row.id.as_str())? == dest).then(|| row.id.to_string())
    };
    let after = (0..gap).rev().find_map(|i| neighbour(v, i));
    let before = (gap..count).find_map(|i| neighbour(v, i));

    if let Err(e) = v.move_memo(source.id.as_str(), &dest, after.as_deref(), before.as_deref()) {
        diag!("could not rearrange the memo: {e}");
        report_write_failure(&e);
        return;
    }
    refresh_list(v, &ctx.model, &ctx.collapsed.borrow(), &ctx.query.borrow());
}

/// The memos of each folder, in the order they came.
fn by_folder(memos: &[Memo]) -> HashMap<&str, Vec<&Memo>> {
    let mut out: HashMap<&str, Vec<&Memo>> = HashMap::new();
    for m in memos {
        out.entry(m.group_id.as_str()).or_default().push(m);
    }
    out
}

/// Which memos have something on them besides writing.
#[derive(Default)]
pub(crate) struct Holding {
    photos: HashSet<String>,
    files: HashSet<String>,
}

impl Holding {
    fn row(&self, memo: &Memo, depth: i32) -> ListRow {
        let has_file = self.files.contains(&memo.id);
        ListRow { has_file, ..memo_row(memo, depth, self.photos.contains(&memo.id)) }
    }
}

/// Recursively emits the groups under `parent`: subgroups first, then that group's memos.
pub(crate) fn push_group_rows(
    parent: &str,
    depth: i32,
    children: &HashMap<String, Vec<ymemo_core::Group>>,
    memos: &HashMap<&str, Vec<&Memo>>,
    collapsed: &HashSet<String>,
    holding: &Holding,
    out: &mut Vec<ListRow>,
) {
    let Some(groups) = children.get(parent) else { return };
    for g in groups {
        let child_groups = children.get(&g.id).map_or(0, |v| v.len());
        let own = memos.get(g.id.as_str()).map(Vec::as_slice).unwrap_or_default();
        let is_collapsed = collapsed.contains(&g.id);
        out.push(group_row(g, depth, !is_collapsed, (child_groups + own.len()) as i32));
        if is_collapsed {
            continue;
        }
        push_group_rows(&g.id, depth + 1, children, memos, collapsed, holding, out);
        for m in own {
            out.push(holding.row(m, depth + 1));
        }
    }
}

/// Recolours a row from the list window. Folders and memos both carry a palette key, and
/// both are synced, so one entry point covers them.
pub(crate) fn set_row_color(ctx: &Ctx, id: &str, is_group: bool, color: &str) {
    let Some(mut guard) = ctx.vault_mut() else { return };
    let v = &mut *guard;

    let result = if is_group {
        match v.store().get_group(id) {
            Ok(Some(mut g)) => {
                g.color = color.to_string();
                g.updated_at = now_millis();
                v.upsert_group(&g)
            }
            Ok(None) => return,
            Err(e) => Err(e),
        }
    } else {
        match v.store().get(id) {
            Ok(Some(mut m)) => {
                m.color = color.to_string();
                m.updated_at = now_millis();
                v.upsert(&m)
            }
            Ok(None) => return,
            Err(e) => Err(e),
        }
    };
    if let Err(e) = result {
        diag!("could not change the colour: {e}");
        report_write_failure(&e);
        return;
    }
    if !is_group {
        // The note itself, when it is on the desk.
        if let Some(entry) = ctx.stickies.borrow().get(id) {
            entry.window.set_sticky_color(color.into());
        }
    }
    refresh_list(v, &ctx.model, &ctx.collapsed.borrow(), &ctx.query.borrow());
}

/// Redraws the list, and an open sticky, after a history restore put old values back.
///
/// The borrow is opened here rather than passed in: the caller has just finished writing
/// through its own, and reaching through `Ctx` while one is still live is what used to kill
/// the app (see `sync::start_merge_timer`).
pub(crate) fn refresh_after_restore(ctx: &Ctx, entity: ymemo_core::history::Entity, id: &str) {
    let Some(guard) = ctx.vault_ref() else { return };
    let v = &*guard;
    refresh_list(v, &ctx.model, &ctx.collapsed.borrow(), &ctx.query.borrow());

    if entity == ymemo_core::history::Entity::Memo {
        if let (Ok(Some(memo)), Some(entry)) = (v.store().get(id), ctx.stickies.borrow().get(id)) {
            crate::sticky::set_markdown(&entry.window, memo.markdown);
            crate::sticky::set_body_text(&entry.window, &crate::sticky::sticky_text(&memo));
            // A restored version is a different note; show it from its first line rather
            // than at whatever offset the previous one had been left at.
            entry.window.invoke_body_to_top();
            crate::sticky::set_title(&entry.window, &crate::sticky::display_title(&memo));
            entry.window.set_sticky_color(memo.color.into());
            entry.window.set_sticky_opacity(memo.opacity as f32);
            // Photos in the writing are measured from its text, which is another one now.
            crate::sticky::set_photo_models(&entry.window, crate::sticky::split_photo_rows(v, id));
            // The restore is the current text now, so nothing is waiting to be saved.
            entry.dirty.set(false);
            entry.window.window().request_redraw();
        }
    }
}

pub(crate) fn group_row(
    group: &ymemo_core::Group,
    depth: i32,
    expanded: bool,
    child_count: i32,
) -> ListRow {
    ListRow {
        id: SharedString::from(group.id.clone()),
        parent: SharedString::from(group.parent_id.clone()),
        title: SharedString::from(crate::hangul::for_slint(&group.name)),
        color: SharedString::from(group.color.clone()),
        depth,
        has_photo: false,
        has_file: false,
        is_group: true,
        expanded,
        child_count,
        folder: SharedString::new(),
        preview: SharedString::new(),
        when: SharedString::new(),
        snippet: Default::default(),
        has_snippet: false,
    }
}

/// One memo's row.
///
/// A memo written on the phone can have an empty title and a body full of writing: the phone
/// has a title field of its own and leaving it blank is the ordinary way to use it, while a
/// sticky has no such field and derives the title from the first line. Falling back to that
/// same first line here is what stops a phoneful of memos from arriving as a column of
/// "(untitled)". The stored title is left alone — this is only how the row reads.
pub(crate) fn memo_row(memo: &Memo, depth: i32, has_photo: bool) -> ListRow {
    let title = crate::sticky::display_title(memo);
    ListRow {
        id: SharedString::from(memo.id.clone()),
        parent: SharedString::from(memo.group_id.clone()),
        title: SharedString::from(crate::hangul::for_slint(&title)),
        color: SharedString::from(memo.color.clone()),
        depth,
        is_group: false,
        expanded: false,
        child_count: 0,
        has_photo,
        has_file: false,
        folder: SharedString::new(),
        preview: SharedString::from(crate::hangul::for_slint(&preview_of(memo))),
        when: SharedString::from(crate::hangul::for_slint(&relative_time(
            memo.updated_at,
            chrono::Local::now(),
        ))),
        snippet: Default::default(),
        has_snippet: false,
    }
}

/// A search hit's row, showing **where** in the body the words were found rather than how
/// the body begins — which said nothing about why the memo was on the list. Left as it was
/// when the match is only in the title, which the row already shows.
fn with_snippet(row: ListRow, memo: &Memo, needle: &str) -> ListRow {
    let title = crate::sticky::display_title(memo);
    // The title's own line again only where the match is too far along it to be in sight.
    let in_sight: String = title.chars().take(40).collect();
    let found = search_snippet(after_title(memo).0, needle)
        .or_else(|| (!holds(&in_sight, needle)).then(|| search_snippet(&memo.body, needle))?);
    let Some(markdown) = found else { return row };
    let markdown = crate::hangul::for_slint(&markdown);
    match slint::StyledText::from_markdown(&markdown) {
        Ok(snippet) => ListRow { snippet, has_snippet: true, ..row },
        Err(_) => row,
    }
}

/// The stretch of `text` around the first match of `needle` (already lower-cased), as
/// markdown with the match in bold: a few words before it, more after, on one line, with "…"
/// where it was cut. `None` when `text` does not contain it.
///
/// Compared a character at a time rather than by slicing the lower-cased copy, because
/// lower-casing can change a character's length in bytes and the two strings would no
/// longer line up.
pub(crate) fn search_snippet(text: &str, needle: &str) -> Option<String> {
    // Short: at the list's usual width a longer lead left no room for the match itself.
    const BEFORE: usize = 6;
    const AFTER: usize = 40;
    let want: Vec<char> = needle.chars().collect();
    if want.is_empty() {
        return None;
    }
    // Read only as far as the snippet goes: a long memo is mostly behind its first match.
    let mut source = searchable(text);
    let (mut chars, mut lower) = (Vec::new(), Vec::new());
    while !lower.ends_with(&want) {
        let c = source.next()?;
        chars.push(c);
        lower.push(c.to_lowercase().next().unwrap_or(c));
    }
    let end = chars.len();
    let at = end - want.len();
    chars.extend(source.take(AFTER + 1));
    // Start at a word, not in one: cut mid-word the snippet read "…ons ship on Friday".
    let from = at.saturating_sub(BEFORE);
    let from = match chars[from..at].iter().position(|c| c.is_whitespace()) {
        Some(space) if from > 0 => from + space + 1,
        _ => from,
    };
    let to = (end + AFTER).min(chars.len());
    let piece = |a: usize, b: usize| escape_markdown(&chars[a..b].iter().collect::<String>());
    Some(format!(
        "{}{}**{}**{}{}",
        if from > 0 { "…" } else { "" },
        piece(from, at).trim_start(),
        piece(at, end),
        piece(end, to),
        if to < chars.len() { "…" } else { "" },
    ))
}

/// A memo's writing as one line to quote from: fence lines left out (they are markup, and a
/// code memo's snippet ended in a stray "```"), and every run of spaces, indentation and line
/// breaks one space — an indented line otherwise opened a gap in front of the match.
fn searchable(text: &str) -> impl Iterator<Item = char> + '_ {
    let lines = text.lines().filter(|l| fence_tag(l).is_none());
    let words = lines.flat_map(str::split_whitespace).enumerate();
    words.flat_map(|(i, word)| (i > 0).then_some(' ').into_iter().chain(word.chars()))
}

/// `text` with every run of spaces and line breaks one space.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether `text` has `needle` in it, in any case; `needle` is lower-cased, and [`one_line`].
/// A space in it is any run of them: a snippet shows two lines as one, and what it shows is
/// what gets typed.
fn holds(text: &str, needle: &str) -> bool {
    holds_as_is(text, needle) || (needle.contains(' ') && holds_as_is(&one_line(text), needle))
}

/// [`holds`], spaces as they are. Lower-casing a copy of every memo for each key typed is only
/// for needles like "é", whose case is not one bit.
fn holds_as_is(text: &str, needle: &str) -> bool {
    // The dot is what "İ" leaves behind when it is lower-cased.
    if needle.chars().any(|c| !c.is_ascii() && (c.is_lowercase() || c.is_uppercase() || c == '\u{307}')) {
        return text.to_lowercase().contains(needle);
    }
    if !needle.contains(|c: char| c.is_ascii_alphabetic()) {
        return text.contains(needle);
    }
    let (text, needle) = (text.as_bytes(), needle.as_bytes());
    text.windows(needle.len())
        .any(|w| w[0].eq_ignore_ascii_case(&needle[0]) && w.eq_ignore_ascii_case(needle))
}

/// `text` with every character markdown would read as markup escaped, so a snippet is drawn
/// as written — a `*` in a shopping list is a star here too.
fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\`*_{}[]()<>#+-.!|~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The writing after the line a memo's title was taken from, or all of it when the title is
/// one of its own; and whether it starts inside a block of code, one that names a language.
fn after_title(memo: &Memo) -> (&str, Fence) {
    let mut rest = memo.body.as_str();
    let mut fence = None;
    while !rest.is_empty() {
        let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
        rest = after;
        let line = line.trim();
        if line.is_empty() || past_fence(line, &mut fence, memo.markdown) {
            continue;
        }
        let named = line.trim_start_matches('#').trim();
        let title = memo.title.trim();
        let taken = title.is_empty()
            || named == title
            || derive_title(&memo.body, memo.markdown).trim() == title;
        return if taken { (after, fence) } else { (&memo.body, None) };
    }
    (rest, fence)
}

/// The block a line is in: `Some(true)` for code, `Some(false)` for a bare fence, whose
/// writing is markdown.
type Fence = Option<bool>;

/// Whether `line` is a fence, having gone in or out of its block if so.
fn past_fence(line: &str, fence: &mut Fence, markdown: bool) -> bool {
    let Some(tag) = fence_tag(line) else { return false };
    *fence = if fence.is_some() { None } else { Some(markdown || !tag.is_empty()) };
    true
}

/// The writing after a memo's title, on one line: what tells two notes called "회의" apart.
/// Fence lines are skipped: they are markup, not writing. Code is quoted as it is.
fn preview_of(memo: &Memo) -> String {
    let mut out = String::new();
    let (rest, mut fence) = after_title(memo);
    for line in rest.lines() {
        let line = line.trim();
        if line.is_empty() || past_fence(line, &mut fence, memo.markdown) {
            continue;
        }
        // A rule, or what divides a table's header from it.
        if fence != Some(true) && line.len() > 2 && line.chars().all(|c| "|:- ".contains(c)) {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        if fence == Some(true) {
            out.push_str(line);
        } else {
            out.push_str(&plain_line(line));
        }
        if out.chars().count() >= 80 {
            break;
        }
    }
    out.chars().take(80).collect()
}

/// One line of a memo as a preview reads it: a heading's hashes, a list's bullet and the
/// emphasis marks are markup, and in a line of grey text beside the title they are noise.
fn plain_line(line: &str) -> String {
    let line = line.trim_start_matches('#').trim_start();
    let line = ["- ", "* ", "+ ", "> "]
        .iter()
        .find_map(|m| line.strip_prefix(m))
        .unwrap_or(line);
    let line = unwrap_links(line);
    let line = unwrap_double(&unwrap_double(&line, '*'), '_');
    let line = unwrap_double(&line, '~').replace('`', "");
    unwrap_emphasis(&unwrap_emphasis(&line, '*'), '_')
}

/// `[words](address)` as `words`: the address is not what a memo says.
fn unwrap_links(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(middle) = rest.find("](") {
        let open = rest[..middle].rfind('[').filter(|at| at + 1 < middle);
        let close = rest[middle + 2..].find(|c: char| "()".contains(c) || c.is_whitespace());
        let close = close.filter(|len| *len > 0 && rest[middle + 2 + len..].starts_with(')'));
        let (Some(open), Some(len)) = (open, close) else {
            out.push_str(&rest[..middle + 2]);
            rest = &rest[middle + 2..];
            continue;
        };
        out.push_str(&rest[..open]);
        out.push_str(&rest[open + 1..middle]);
        rest = &rest[middle + 2 + len + 1..];
    }
    out + rest
}

/// `**word**` as `word`: a pair around something, so `2**10` keeps its stars. Underscores are
/// read as a pair only at the ends of words. **Same rule as `_unwrapDouble` on the phone.**
fn unwrap_double(line: &str, mark: char) -> String {
    let chars: Vec<char> = line.chars().collect();
    let pair = |i: usize| chars.get(i) == Some(&mark) && chars.get(i + 1) == Some(&mark);
    let space = |i: usize| chars.get(i).is_none_or(|c| c.is_whitespace());
    let word = |c: Option<&char>| {
        mark == '_' && c.is_some_and(|c| c.is_alphanumeric() || *c == mark)
    };
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        if pair(i) && !space(i + 2) && !word(i.checked_sub(1).and_then(|p| chars.get(p))) {
            let close = (i + 3..chars.len())
                .find(|&at| pair(at) && !space(at - 1) && !word(chars.get(at + 2)));
            if let Some(close) = close {
                out.extend(&chars[i + 2..close]);
                i = close + 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// `*word*` as `word`, for one marker: the single-character emphasis the double-character
/// pass above leaves behind, so a preview read "*italic*" beside "bold". Only a pair that
/// wraps something — not after a letter, not before a space, nothing of its kind in between —
/// so `3*4*5` and `snake_case_name` keep their characters. **Same rule as `_unwrapEmphasis`
/// in the phone's `memo_title.dart`.**
fn unwrap_emphasis(line: &str, mark: char) -> String {
    if !line.contains(mark) {
        return line.to_string();
    }
    let chars: Vec<char> = line.chars().collect();
    let word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric() || *c == mark);
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        let opens = chars[i] == mark
            && !word(i.checked_sub(1).and_then(|p| chars.get(p)))
            && chars.get(i + 1).is_some_and(|c| !c.is_whitespace() && *c != mark);
        if opens {
            if let Some(len) = chars[i + 1..].iter().position(|c| *c == mark) {
                let close = i + 1 + len;
                if !chars[close - 1].is_whitespace() && !word(chars.get(close + 1)) {
                    out.extend(&chars[i + 1..close]);
                    i = close + 1;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// When a memo was last written, the way a person would say it: "방금", "5분 전", "3시간 전",
/// "어제", then the date — with the year only once it is not this one.
pub(crate) fn relative_time<Tz: chrono::TimeZone>(millis: i64, now: chrono::DateTime<Tz>) -> String {
    use chrono::Datelike;
    let tz = now.timezone();
    let Some(then) = tz.timestamp_millis_opt(millis).single() else {
        return String::new();
    };
    let secs = (now.timestamp_millis() - millis) / 1000;
    let days = now.date_naive().signed_duration_since(then.date_naive()).num_days();
    if secs < 60 {
        t!("msg.time_now")
    } else if secs < 3600 {
        t!("msg.time_minutes", n = secs / 60)
    } else if days == 0 {
        t!("msg.time_hours", n = secs / 3600)
    } else if days == 1 {
        t!("msg.time_yesterday")
    } else if then.year() == now.year() {
        t!("msg.time_date", month = then.month(), day = then.day())
    } else {
        t!("msg.time_date_year", year = then.year(), month = then.month(), day = then.day())
    }
}

/// Says which folder a row came out of; only a search asks for this.
///
/// The immediate parent, not the whole path: the row is narrow and shares it with the title,
/// and "which of my folders is this in" is answered by the one name.
fn in_folder(row: ListRow, parent_id: &str, groups: &[ymemo_core::Group]) -> ListRow {
    let Some(g) = groups.iter().find(|g| g.id == parent_id) else {
        return row; // top level, or a folder that is no longer there
    };
    let name = if g.name.is_empty() { t!("ui.list_group_untitled") } else { g.name.clone() };
    ListRow {
        folder: SharedString::from(crate::hangul::for_slint(&name)),
        ..row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(ids: &[&str]) -> Vec<ListRow> {
        ids.iter().map(|id| ListRow { id: (*id).into(), title: (*id).into(), ..Default::default() }).collect()
    }

    fn ids(model: &VecModel<ListRow>) -> Vec<String> {
        model.iter().map(|r| r.id.to_string()).collect()
    }

    #[test]
    fn the_model_follows_whatever_changed() {
        let model = VecModel::from(rows(&["a", "b", "c"]));
        for next in [&["a", "x", "y", "b", "c"][..], &["c"], &[], &["a", "b"], &["b", "a"]] {
            update_in_place(&model, rows(next));
            assert_eq!(ids(&model), next);
        }
    }

    /// A folder springs open above the memo being dragged: its number is another memo's now.
    #[test]
    fn a_dragged_row_and_the_selection_are_found_again_by_id() {
        let model = VecModel::from(rows(&["folder", "gamma", "beta", "alpha"]));
        let opened = rows(&["folder", "in one", "in two", "gamma", "beta", "alpha"]);
        assert_eq!(selection_after(&model, &opened, 3), 5);
        assert_eq!(selection_after(&model, &opened, -1), -1);
        // Gone: the row that took its place, or the last one.
        assert_eq!(selection_after(&model, &rows(&["folder", "gamma", "beta"]), 3), 2);
        assert_eq!(selection_after(&model, &[], 3), -1);

        // Inside a folder that is shut: the folder, not whatever moved up under the mark.
        let folder = |id: &str, parent: &str, expanded| ListRow {
            is_group: true,
            parent: parent.into(),
            expanded,
            ..rows(&[id]).remove(0)
        };
        let inside = ListRow { parent: "inner".into(), ..rows(&["memo"]).remove(0) };
        let other = rows(&["other"]).remove(0);
        let model_in = VecModel::from(vec![folder("outer", "", true), folder("inner", "outer", true), inside, other.clone()]);
        assert_eq!(selection_after(&model_in, &[folder("outer", "", false), other.clone()], 2), 0);
        assert_eq!(selection_after(&model_in, &[folder("outer", "", true), folder("inner", "outer", true), other], 2), 2);

        update_in_place(&model, opened);
        assert_eq!(find_row(&model, "alpha").unwrap().0, 5);
        assert!(find_row(&model, "deleted").is_none());
    }

    #[test]
    fn times_read_the_way_people_say_them() {
        use chrono::{TimeZone, Utc};
        let now = Utc.with_ymd_and_hms(2026, 9, 27, 15, 0, 0).unwrap();
        let ago = |secs: i64| now.timestamp_millis() - secs * 1000;
        assert_eq!(relative_time(ago(10), now), t!("msg.time_now"));
        assert_eq!(relative_time(ago(5 * 60), now), t!("msg.time_minutes", n = 5));
        assert_eq!(relative_time(ago(3 * 3600), now), t!("msg.time_hours", n = 3));
        assert_eq!(relative_time(ago(20 * 3600), now), t!("msg.time_yesterday"));
        let march = Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap().timestamp_millis();
        assert_eq!(relative_time(march, now), t!("msg.time_date", month = 3, day = 1));
        let old = Utc.with_ymd_and_hms(2024, 12, 31, 9, 0, 0).unwrap().timestamp_millis();
        assert_eq!(relative_time(old, now), t!("msg.time_date_year", year = 2024, month = 12, day = 31));
    }

    #[test]
    fn a_search_finds_words_in_any_case() {
        for (text, needle) in [
            ("금요일 배포", "배포"),
            ("Ship on FRIDAY", "friday"),
            ("금요일 API 배포", "api 배"),
            ("Un CAFÉ", "café"),
            ("3 * 4", "3 *"),
            ("İstanbul", "i\u{307}stanbul"),
        ] {
            assert!(holds(text, needle), "{text} / {needle}");
        }
        assert!(!holds("금요", "금요일"));
        assert!(!holds("Frida", "friday"));
        assert!(!holds("", "a"));
    }

    /// The row says its title already; quoting the title's line again hid the match behind it.
    #[test]
    fn a_result_quotes_what_follows_the_title() {
        let quoted = |title: &str, body: &str, needle: &str| {
            let memo = Memo::new(title, body);
            with_snippet(memo_row(&memo, 0, false), &memo, needle)
        };
        let row = quoted("", "분기 보고 초안\n숫자 확인 필요", "확인");
        assert!(row.has_snippet);
        assert_eq!(row.snippet, slint::StyledText::from_markdown("숫자 **확인** 필요").unwrap());
        // In the title alone, which the row shows as it is.
        assert!(!quoted("", "항공권 확인\n6월", "확인").has_snippet);
        // Past where a long first line was cut for the title, only the quote can show it.
        assert!(quoted("", &format!("{} 확인", "가".repeat(200)), "확인").has_snippet);
    }

    #[test]
    fn a_search_snippet_leaves_out_fences_and_indentation() {
        let body = "코드\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```";
        let got = search_snippet(body, "print").unwrap();
        assert!(!got.contains("\\`"), "{got}");
        assert!(got.contains("\\{ **print**"), "{got}");
    }

    #[test]
    fn a_search_snippet_is_the_match_in_its_words() {
        let body = "회의록\n결정 사항\n배포는 금요일에 합니다. fn main() { println!(\"hi\"); }";
        let got = search_snippet(body, "금요일").unwrap();
        assert!(got.contains("**금요일**"), "{got}");
        assert!(got.starts_with('…'), "cut before: {got}");
        // Markup in the body is escaped, not drawn.
        let got = search_snippet("a *b* hi", "hi").unwrap();
        assert!(got.contains("\\*b\\*"), "{got}");
        assert!(got.ends_with("**hi**"), "{got}");
        // Case does not matter, and no match is no snippet.
        assert!(search_snippet("Hello World", "world").unwrap().contains("**World**"));
        assert!(search_snippet("nothing here", "zzz").is_none());
        // It starts on a word, not halfway into one.
        assert_eq!(
            search_snippet("Decisions ship on Friday", "friday").unwrap(),
            "…on **Friday**"
        );
        // Every snippet parses as the markdown Slint reads.
        assert!(slint::StyledText::from_markdown(&search_snippet(body, "hi").unwrap()).is_ok());
    }

    #[test]
    fn the_preview_is_what_follows_the_title() {
        let memo = Memo::new("", "장보기\n- 우유\n\n```\n- 계란\n```");
        assert_eq!(preview_of(&memo), "우유 계란");
        let titled = Memo::new("회의", "결정 사항\n배포는 금요일");
        assert_eq!(preview_of(&titled), "결정 사항 배포는 금요일");
        // Beginning with the title's word does not make a line the title.
        let titled = Memo::new("회의", "회의실 예약하기\n2층");
        assert_eq!(preview_of(&titled), "회의실 예약하기 2층");
        // One the title was cut from is.
        let long = "가".repeat(60);
        let cut = Memo::new(derive_title(&long, false), format!("{long}\n다음"));
        assert_eq!(preview_of(&cut), "다음");
    }

    /// A single-mark pair that wraps a word goes, as `**` already did; one that is part of the
    /// writing stays. Same cases as the phone's `memo_title_test.dart`.
    #[test]
    fn single_emphasis_marks_leave_the_preview_but_arithmetic_stays() {
        assert_eq!(plain_line("**bold** and *italic*"), "bold and italic");
        assert_eq!(plain_line("_기울임_ 그리고 *강조*"), "기울임 그리고 강조");
        assert_eq!(plain_line("3*4*5 = 60"), "3*4*5 = 60");
        assert_eq!(plain_line("snake_case_name"), "snake_case_name");
        assert_eq!(plain_line("a * b * c"), "a * b * c");
        assert_eq!(plain_line("*unclosed"), "*unclosed");
        assert_eq!(plain_line("**굵게**는 __밑줄__"), "굵게는 밑줄");
        assert_eq!(plain_line("2**10 = 1024"), "2**10 = 1024");
        assert_eq!(plain_line("a__b__c"), "a__b__c");
        assert_eq!(plain_line("~~취소~~ [링크](https://a.b/c) 끝"), "취소 링크 끝");
        assert_eq!(plain_line("a[0](x y) [](b) f[1]("), "a[0](x y) [](b) f[1](");
    }

    /// Nothing in code is markup, the block the title came out of included.
    #[test]
    fn code_is_previewed_as_it_is_written() {
        let memo = Memo::new("", "```python\nclass A:\n    def __init__(self):\n    # `x`\n```\n**끝**");
        assert_eq!(preview_of(&memo), "def __init__(self): # `x` 끝");
    }

    /// The row cuts a long first line where it runs out of room, and says that it did.
    #[test]
    fn a_title_taken_from_the_writing_is_the_whole_line() {
        let long = "가".repeat(60);
        for title in [String::new(), derive_title(&long, false)] {
            let row = memo_row(&Memo::new(title, format!("{long}\n다음")), 0, false);
            assert_eq!(row.title.chars().count(), 60);
            assert_eq!(row.preview, "다음");
        }
    }

    use std::cell::{Cell, RefCell};
    use std::collections::{HashMap, HashSet};
    use std::rc::Rc;
    use std::time::Instant;
    use ymemo_core::{vault::Vault, Memo, Store};

    /// A `Ctx` around a real vault, with the row model the list window would be showing.
    ///
    /// No window is involved: everything the drop logic reads is the row model and the vault,
    /// so the part that cannot be driven by hand — which folder a gap belongs to, and which
    /// memos are its neighbours — is exactly the part this can check.
    fn ctx_with(titles: &[&str]) -> (Ctx, Vec<String>) {
        // A directory nothing else is using; the process id and a counter is enough here.
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ymemo-list-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut vault = Vault::create(&dir, b"pw", Store::open_in_memory().unwrap()).unwrap();
        let mut ids = Vec::new();
        for (i, title) in titles.iter().enumerate() {
            let mut m = Memo::new(*title, "");
            m.updated_at = 1_000 + i as i64;
            vault.upsert(&m).unwrap();
            ids.push(m.id);
        }
        let model = Rc::new(slint::VecModel::from(Vec::<ListRow>::new()));
        refresh_list(&vault, &model, &HashSet::new(), "");
        let ctx = Ctx {
            vault: Rc::new(RefCell::new(Some(vault))),
            model,
            stickies: Rc::new(RefCell::new(HashMap::new())),
            collapsed: Rc::new(RefCell::new(HashSet::new())),
            query: Rc::new(RefCell::new(String::new())),
            undo: Rc::new(RefCell::new(None)),
            undo_timer: Rc::new(slint::Timer::default()),
            syncthing: Rc::new(RefCell::new(None)),
            dir: Rc::new(dir),
            settings: Rc::new(RefCell::new(crate::settings::Settings::default())),
            last_activity: Rc::new(Cell::new(Instant::now())),
            has_tray: Rc::new(Cell::new(false)),
            quiet_start: Rc::new(Cell::new(false)),
        };
        (ctx, ids)
    }

    fn titles(ctx: &Ctx) -> Vec<String> {
        use slint::Model;
        ctx.model.iter().map(|r| r.title.to_string()).collect()
    }

    /// Dropping a memo in the gap above everything puts it first, and leaves the rest alone.
    #[test]
    fn a_memo_dropped_at_the_top_goes_first() {
        let (ctx, ids) = ctx_with(&["a", "b", "c", "d"]);
        assert_eq!(titles(&ctx), ["d", "c", "b", "a"]); // newest first, unarranged
        reorder_row(&ctx, &ids[0], 0); // drag "a" to the gap above "d"
        assert_eq!(titles(&ctx), ["a", "d", "c", "b"]);
    }

    /// And in the gap past the last row, last.
    #[test]
    fn a_memo_dropped_at_the_bottom_goes_last() {
        let (ctx, ids) = ctx_with(&["a", "b", "c", "d"]);
        reorder_row(&ctx, &ids[3], 4); // drag "d" past the end
        assert_eq!(titles(&ctx), ["c", "b", "a", "d"]);
    }

    /// The two gaps touching a memo are where it already is. A
    /// drop that changes nothing must write nothing.
    #[test]
    fn dropping_a_memo_back_where_it_was_changes_nothing() {
        let (ctx, ids) = ctx_with(&["a", "b", "c"]);
        let before = titles(&ctx);
        reorder_row(&ctx, &ids[1], 1);
        assert_eq!(titles(&ctx), before);
        reorder_row(&ctx, &ids[1], 2);
        assert_eq!(titles(&ctx), before);
    }

    /// An arrangement is not an edit, so it must not restamp the memo and float it to the top
    /// of every "most recently changed" list in the app.
    #[test]
    fn arranging_from_the_list_leaves_the_timestamp_alone() {
        let (ctx, ids) = ctx_with(&["a", "b", "c"]);
        reorder_row(&ctx, &ids[0], 0); // "a" to the top
        let guard = ctx.vault.borrow();
        let v = guard.as_ref().unwrap();
        assert_eq!(v.store().get(&ids[0]).unwrap().unwrap().updated_at, 1_000);
    }

    /// A memo whose folder was deleted on another device is drawn at the top level, so that is
    /// where a drop beside it lands.
    #[test]
    fn dropping_beside_a_memo_of_a_missing_folder_lands_at_the_top_level() {
        let (ctx, ids) = ctx_with(&["a", "b", "c", "d"]);
        {
            let mut guard = ctx.vault.borrow_mut();
            let v = guard.as_mut().unwrap();
            let mut orphan = v.store().get(&ids[1]).unwrap().unwrap();
            orphan.group_id = "gone".into();
            v.upsert(&orphan).unwrap();
            refresh_list(v, &ctx.model, &HashSet::new(), "");
        }
        assert_eq!(titles(&ctx), ["d", "c", "b", "a"]);
        reorder_row(&ctx, &ids[3], 3); // "d" between "b" and "a"
        assert_eq!(titles(&ctx), ["c", "b", "d", "a"]);
        let moved = ctx.vault_ref().unwrap().store().get(&ids[3]).unwrap().unwrap();
        assert_eq!(moved.group_id, "");
    }

    /// A search flattens the tree and matches the body, not only the title.
    #[test]
    fn searching_matches_bodies_and_ignores_collapsed_folders() {
        let (ctx, _) = ctx_with(&["alpha", "beta"]);
        {
            let mut guard = ctx.vault.borrow_mut();
            let v = guard.as_mut().unwrap();
            let folder = group("g", "recipes", "");
            v.upsert_group(&folder).unwrap();
            let mut hidden = Memo::new("cake", "flour and SUGAR");
            hidden.group_id = folder.id.clone();
            v.upsert(&hidden).unwrap();

            // The folder is shut, so without a query its memo produces no row at all.
            let collapsed = HashSet::from([folder.id.clone()]);
            refresh_list(v, &ctx.model, &collapsed, "");
            assert!(!titles(&ctx).contains(&"cake".to_string()));

            // Matched on a word that is only in the body, and in the other case.
            refresh_list(v, &ctx.model, &collapsed, "sugar");
            assert_eq!(titles(&ctx), vec!["cake".to_string()]);

            // Two spaces typed, or a line break between the words, are still a match.
            v.upsert(&Memo::new("shop", "bread\n  milk")).unwrap();
            refresh_list(v, &ctx.model, &collapsed, "flour  and sugar");
            assert_eq!(titles(&ctx), vec!["cake".to_string()]);
            refresh_list(v, &ctx.model, &collapsed, "Bread milk");
            assert_eq!(titles(&ctx), vec!["shop".to_string()]);
            assert!(slint::Model::row_data(&*ctx.model, 0).unwrap().has_snippet);

            // Folders match on their own name.
            refresh_list(v, &ctx.model, &collapsed, "recip");
            assert_eq!(titles(&ctx), vec!["recipes".to_string()]);

            // Nothing matching is an empty list, not the whole tree.
            refresh_list(v, &ctx.model, &collapsed, "zzz");
            assert!(titles(&ctx).is_empty());

            // And clearing it brings the tree back.
            refresh_list(v, &ctx.model, &collapsed, "  ");
            assert!(titles(&ctx).contains(&"alpha".to_string()));
        }
    }

    /// A search result says which folder it came out of, and a top-level one says nothing.
    ///
    /// The tree is set aside while searching, so the row's own indent cannot carry this: two
    /// memos called the same thing in two folders came back as the same row twice.
    #[test]
    fn a_search_result_says_which_folder_it_came_from() {
        use slint::Model;
        let (ctx, _) = ctx_with(&["loose note"]);
        let mut guard = ctx.vault.borrow_mut();
        let v = guard.as_mut().unwrap();
        let outer = group("outer", "Work", "");
        let inner = group("inner", "Q1", "outer");
        v.upsert_group(&outer).unwrap();
        v.upsert_group(&inner).unwrap();
        let mut note = Memo::new("note in Q1", "");
        note.group_id = inner.id.clone();
        v.upsert(&note).unwrap();

        refresh_list(v, &ctx.model, &HashSet::new(), "note");
        let folders: Vec<String> = ctx
            .model
            .iter()
            .map(|r| (r.title.to_string(), r.folder.to_string()))
            .filter(|(t, _)| t == "note in Q1" || t == "loose note")
            .map(|(_, f)| f)
            .collect();
        assert_eq!(folders, vec!["Q1".to_string(), String::new()]);

        // A folder that matches says where *it* lives.
        refresh_list(v, &ctx.model, &HashSet::new(), "q1");
        assert_eq!(ctx.model.row_data(0).unwrap().folder.to_string(), "Work");

        // Nothing carries it once the search is gone.
        refresh_list(v, &ctx.model, &HashSet::new(), "");
        assert!(ctx.model.iter().all(|r| r.folder.is_empty()));
    }

    /// Folders are dropped *on* rows, never between them; `move_row` owns that.
    #[test]
    fn a_folder_is_not_reordered_by_a_gap() {
        let (ctx, _) = ctx_with(&["a", "b"]);
        {
            let mut guard = ctx.vault.borrow_mut();
            let v = guard.as_mut().unwrap();
            v.upsert_group(&group("g", "folder", "")).unwrap();
            refresh_list(v, &ctx.model, &HashSet::new(), "");
        }
        let before = titles(&ctx);
        for gap in 0..=before.len() as i32 {
            reorder_row(&ctx, "g", gap);
            assert_eq!(titles(&ctx), before);
        }
    }

    fn group(id: &str, name: &str, parent: &str) -> ymemo_core::Group {
        ymemo_core::Group {
            id: id.into(),
            name: name.into(),
            parent_id: parent.into(),
            color: ymemo_core::DEFAULT_COLOR.into(),
            created_at: 0,
            updated_at: 0,
        }
    }

    fn memo_in(id: &str, group_id: &str) -> Memo {
        let mut m = Memo::new(id, "");
        m.id = id.into();
        m.group_id = group_id.into();
        m
    }

    /// The tree flattens depth-first and nested groups are indented.
    #[test]
    fn flattens_nested_groups_depth_first() {
        let groups = vec![group("outer", "Outer", ""), group("inner", "Inner", "outer")];
        let memos = vec![memo_in("m-in", "inner"), memo_in("m-out", "outer")];
        let children = ymemo_core::group_children(&groups);

        let mut rows = Vec::new();
        push_group_rows("", 0, &children, &by_folder(&memos), &HashSet::new(), &Holding::default(), &mut rows);

        let got: Vec<(&str, i32, bool)> = rows
            .iter()
            .map(|r| (r.id.as_str(), r.depth, r.is_group))
            .collect();
        // Group, then its subgroups recursively, then its own memos.
        assert_eq!(
            got,
            vec![
                ("outer", 0, true),
                ("inner", 1, true),
                ("m-in", 2, false),
                ("m-out", 1, false),
            ]
        );
        // The outer group counts one subgroup plus one memo.
        assert_eq!(rows[0].child_count, 2);
    }

    /// A collapsed group emits no rows for its contents.
    #[test]
    fn collapsed_group_hides_its_contents() {
        let groups = vec![group("outer", "Outer", ""), group("inner", "Inner", "outer")];
        let memos = vec![memo_in("m-out", "outer")];
        let children = ymemo_core::group_children(&groups);
        let collapsed = HashSet::from(["outer".to_string()]);

        let mut rows = Vec::new();
        push_group_rows("", 0, &children, &by_folder(&memos), &collapsed, &Holding::default(), &mut rows);

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id.as_str(), "outer");
        assert!(!rows[0].expanded);
        assert_eq!(rows[0].child_count, 2); // the count still shows while collapsed
    }
}
