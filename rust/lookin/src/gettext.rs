//! Translations of the user-visible strings (src/core/i18n.h): `tr("...")`
//! is the `_("...")` of C. `make pot` reads the Rust files as C with the
//! keyword tr: keep the string literal on the line of tr( and write it as a
//! plain "..." literal.

use gtk4::glib;

/// GETTEXT_PACKAGE
const DOMAIN: Option<&str> = Some("lookinfiles");

/// The translation of msgid (msgid itself when there is none)
pub fn tr(msgid: &str) -> String {
    glib::dgettext(DOMAIN, msgid).into()
}

/// The translation of a msgid known at run time, when the catalog has
/// another text than msgid itself
pub fn tr_found(msgid: &str) -> Option<String> {
    let t = tr(msgid);
    (t != msgid).then_some(t)
}

/// text kept once for the program: msgid when it is the same
fn kept(msgid: &'static str, text: glib::GString) -> &'static str {
    use std::collections::HashSet;
    use std::sync::Mutex;
    static TEXTS: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    if text == msgid {
        return msgid;
    }
    let mut texts = TEXTS.lock().unwrap_or_else(|e| e.into_inner());
    let texts = texts.get_or_insert_with(HashSet::new);
    if let Some(known) = texts.get(text.as_str()) {
        return known;
    }
    let text: &'static str = String::from(text).leak();
    texts.insert(text);
    text
}

/// `_("...")` of C for a function that returns the translation as a string
/// of the program, never freed (`make pot` reads the keyword tr_static)
pub fn tr_static(msgid: &'static str) -> &'static str {
    kept(msgid, glib::dgettext(DOMAIN, msgid))
}

/// `C_("context", "...")` of C for a function that returns the translation
/// as tr_static() does (`make pot` reads the keyword ctr_static:1c,2)
pub fn ctr_static(context: &'static str, msgid: &'static str) -> &'static str {
    kept(msgid, glib::dpgettext2(DOMAIN, context, msgid))
}

/// `C_("context", "...")` of C: the translation of msgid in a context
/// (`make pot` reads the keyword ctr:1c,2)
pub fn ctr(context: &str, msgid: &str) -> String {
    glib::dpgettext2(DOMAIN, context, msgid).into()
}

/// `ngettext("...", "...", n)` of C: the form of msgid for the count n
/// (`make pot` reads the keyword ntr:1,2)
pub fn ntr(msgid: &str, msgid_plural: &str, n: u64) -> String {
    glib::dngettext(DOMAIN, msgid, msgid_plural, n as std::ffi::c_ulong).into()
}

/// `NC_("context", "...")` of C: marks msgid for translation in context
/// without translating it (the caller translates it with its context)
pub const fn nc(_context: &str, msgid: &'static str) -> &'static str {
    msgid
}

/// `N_("...")` of C: marks msgid for translation without translating it
/// (`make pot` reads the keyword N_)
#[allow(non_snake_case)]
pub const fn N_(msgid: &'static str) -> &'static str {
    msgid
}
