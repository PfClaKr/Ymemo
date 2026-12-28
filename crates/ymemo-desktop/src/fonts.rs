//! The system's fixed-width font, for code blocks and the recovery code.

use slint::fontique_012::{fontique::GenericFamily, shared_collection};
use slint::SharedString;

use crate::Palette;

/// Hands a window the fixed-width font by its real name. Slint's `font-family` knows no
/// "monospace", and drew code in the app's own face with nothing lined up.
pub(crate) fn use_mono(palette: Palette) {
    thread_local!(static MONO: Option<SharedString> = mono_family());
    MONO.with(|name| name.iter().for_each(|name| palette.set_mono(name.clone())));
}

fn mono_family() -> Option<SharedString> {
    let mut fonts = shared_collection();
    let family = fonts.generic_families(GenericFamily::Monospace).next()?;
    fonts.family_name(family).map(SharedString::from)
}
