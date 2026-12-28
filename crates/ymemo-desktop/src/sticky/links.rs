//! Following what a note links to, and finishing a `[[` as it is typed.

use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use ymemo_core::diag;
use ymemo_core::links::{being_linked, find_memo, link_at, suggest, web, Target};
use ymemo_i18n::t;

use crate::hangul::{for_slint, from_slint, said};
use crate::markdown::{MEMO_LINK, TAG_LINK};
use crate::state::{touch, Ctx, APP};
use crate::{Links, StickyWindow};

/// How many memos are offered for a `[[`: the note is small, and more typing narrows it.
const OFFERED: usize = 4;

/// Wires a sticky's links and its suggestions.
pub(super) fn wire(ctx: &Ctx, window: &StickyWindow, id: &str) {
    {
        let weak = window.as_weak();
        window.global::<Links>().on_follow(move |to| {
            if let Some(w) = weak.upgrade() {
                follow(target_of(&to), move |why| note(&w, why));
            }
        });
    }
    {
        let (ctx, id, weak) = (ctx.clone(), id.to_string(), window.as_weak());
        window.on_caret_moved(move || {
            let Some(w) = weak.upgrade() else { return };
            let text = w.get_memo_text();
            let typed = being_linked(&text, w.get_caret_byte().max(0) as usize);
            let offered = typed.map_or_else(Vec::new, |(_, typed)| offers(&ctx, &id, typed));
            let shown = w.get_suggestions();
            if shown.iter().ne(offered.iter().cloned()) {
                w.set_suggestions(ModelRc::new(VecModel::from(offered)));
            }
        });
    }
    let (ctx, weak) = (ctx.clone(), window.as_weak());
    window.on_suggestion_picked(move |at| {
        touch(&ctx);
        let Some(w) = weak.upgrade() else { return };
        let Some(name) = w.get_suggestions().row_data(at.max(0) as usize) else { return };
        let (text, caret) = (w.get_memo_text(), w.get_caret_byte().max(0) as usize);
        let Some((from, _)) = being_linked(&text, caret) else { return };
        let written = format!("{}[[{}]]", &text[..from], from_slint(&name));
        let end = written.len() as i32;
        let whole = SharedString::from(written + &text[caret..]);
        w.set_memo_text(whole.clone());
        w.invoke_select_body(end, end);
        w.set_suggestions(ModelRc::default());
        w.invoke_edited(whole);
    });
}

fn offers(ctx: &Ctx, id: &str, typed: &str) -> Vec<SharedString> {
    let memos = ctx.vault_ref().and_then(|v| v.store().list().ok()).unwrap_or_default();
    suggest(&memos, typed, id, OFFERED).iter().map(|name| for_slint(name).into()).collect()
}

/// A Ctrl+click in the writing itself: follows the link the click just put the caret in.
pub(super) fn follow_at_caret(window: &StickyWindow) {
    let weak = window.as_weak();
    // The click is still on its way to the field.
    slint::Timer::single_shot(Duration::ZERO, move || {
        let Some(w) = weak.upgrade() else { return };
        let caret = w.get_caret_byte();
        if !w.get_body_has_focus() || caret != w.get_anchor_byte() {
            return; // selecting
        }
        let to = link_at(&w.get_memo_text(), w.get_markdown(), caret.max(0) as usize);
        follow(to, move |why| note(&w, why));
    });
}

/// What a link drawn by `markdown.rs` leads to.
pub(crate) fn target_of(to: &str) -> Option<Target> {
    let to = from_slint(to);
    if let Some(name) = to.strip_prefix(MEMO_LINK) {
        return Some(Target::Memo(name.to_string()));
    }
    if let Some(name) = to.strip_prefix(TAG_LINK) {
        return Some(Target::Tag(name.to_string()));
    }
    web(&to).map(Target::Web)
}

/// Goes where a link leads; `say` is told when that is nowhere.
pub(crate) fn follow(to: Option<Target>, say: impl FnOnce(String) + 'static) {
    let Some(to) = to else { return };
    // On the next turn: this is called from inside the window that was clicked.
    slint::Timer::single_shot(Duration::ZERO, move || {
        APP.with(|a| {
            let app = a.borrow();
            let Some(app) = app.as_ref() else { return };
            let ctx = &app.ctx;
            touch(ctx);
            match to {
                Target::Web(url) => {
                    if let Err(e) = crate::update::open_url(&url) {
                        diag!("could not open a link: {e}");
                        say(t!("msg.link_not_opened"));
                    }
                }
                Target::Tag(name) => crate::list::actions::show_tag(ctx, &app.list, &name),
                Target::Memo(name) => {
                    // A memo may have just been given the name in its own window.
                    super::save_all_pending(ctx);
                    let memos = ctx.vault_ref().and_then(|v| v.store().list().ok()).unwrap_or_default();
                    let Some(memo) = find_memo(&memos, &name) else {
                        return say(t!("msg.memo_link_missing", name = name));
                    };
                    if let Err(e) = super::open_sticky(ctx, memo, false) {
                        diag!("could not open the linked memo: {e}");
                    }
                }
            }
        });
    });
}

/// Says something on a note for a few seconds.
fn note(window: &StickyWindow, why: String) {
    let why = said(why);
    window.set_notice(why.clone());
    let weak = window.as_weak();
    slint::Timer::single_shot(Duration::from_secs(5), move || {
        // Unless something else has been said since.
        if let Some(w) = weak.upgrade().filter(|w| w.get_notice() == why) {
            w.set_notice(SharedString::new());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link is drawn with the syllables Slint gets wrong taken apart, and followed whole.
    #[test]
    fn a_drawn_link_leads_where_it_says() {
        assert_eq!(target_of(&for_slint("memo:감사 인사")), Some(Target::Memo("감사 인사".into())));
        assert_eq!(target_of("tag:회의"), Some(Target::Tag("회의".into())));
        assert_eq!(target_of("https://a.com"), Some(Target::Web("https://a.com".into())));
        assert_eq!(target_of("file:///etc/passwd"), None);
    }
}
