//! Translations of the user-visible strings of the ported modules
//! (src/core/i18n.h): `tr("...")` is the `_("...")` of C. `make pot` reads
//! the Rust files as C with the keyword tr: keep the string literal on the
//! line of tr( and write it as a plain "..." literal.

use std::ffi::{c_char, CString};

/// GETTEXT_PACKAGE
const DOMAIN: &std::ffi::CStr = c"lookinfiles";

extern "C" {
    fn g_dgettext(domain: *const c_char, msgid: *const c_char) -> *const c_char;
    fn g_dpgettext2(domain: *const c_char, context: *const c_char, msgid: *const c_char) -> *const c_char;
    fn g_dngettext(
        domain: *const c_char,
        msgid: *const c_char,
        msgid_plural: *const c_char,
        n: std::ffi::c_ulong,
    ) -> *const c_char;
}

/// The translation of msgid (msgid itself when there is none)
pub fn tr(msgid: &str) -> CString {
    let id = CString::new(msgid).unwrap_or_default();
    // SAFETY: C strings; the result is msgid or a string of the catalog,
    // copied before id goes
    unsafe { std::ffi::CStr::from_ptr(g_dgettext(DOMAIN.as_ptr(), id.as_ptr())).to_owned() }
}

/// The translation of a msgid known at run time, when the catalog has one
/// (gettext gave another string than msgid itself)
pub fn tr_found(msgid: &[u8]) -> Option<CString> {
    let id = CString::new(msgid).ok()?;
    // SAFETY: C strings; the result is id itself or a string of the
    // catalog, copied before id goes
    unsafe {
        let t = g_dgettext(DOMAIN.as_ptr(), id.as_ptr());
        (t != id.as_ptr()).then(|| std::ffi::CStr::from_ptr(t).to_owned())
    }
}

/// `_("...")` of C for a function that returns the translation as a
/// `const gchar*` the caller does not free: msgid is kept once for the
/// program, so the result (msgid or a string of the catalog) stays valid
fn tr_static(msgid: &'static str) -> *const c_char {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static IDS: Mutex<Option<HashMap<&'static str, CString>>> = Mutex::new(None);
    let mut ids = IDS.lock().unwrap_or_else(|e| e.into_inner());
    let id =
        ids.get_or_insert_with(HashMap::new).entry(msgid).or_insert_with(|| CString::new(msgid).unwrap_or_default());
    // SAFETY: C strings; id lives as long as the program
    unsafe { g_dgettext(DOMAIN.as_ptr(), id.as_ptr()) }
}

/// tr_static() as a C string (`make pot` reads the keyword tr_static_cstr)
pub fn tr_static_cstr(msgid: &'static str) -> &'static std::ffi::CStr {
    // SAFETY: tr_static() gives a C string that lives as long as the program
    unsafe { std::ffi::CStr::from_ptr(tr_static(msgid)) }
}

/// `C_("context", "...")` of C for a function that returns the translation
/// as a `const gchar*`, as tr_static() (`make pot` reads the keyword
/// ctr_static:1c,2)
fn ctr_static(context: &'static str, msgid: &'static str) -> *const c_char {
    use std::collections::HashMap;
    use std::sync::Mutex;
    type Ids = HashMap<(&'static str, &'static str), (CString, CString)>;
    static IDS: Mutex<Option<Ids>> = Mutex::new(None);
    let mut ids = IDS.lock().unwrap_or_else(|e| e.into_inner());
    let (ctx, id) = ids
        .get_or_insert_with(HashMap::new)
        .entry((context, msgid))
        .or_insert_with(|| (CString::new(context).unwrap_or_default(), CString::new(msgid).unwrap_or_default()));
    // SAFETY: C strings; they live as long as the program
    unsafe { g_dpgettext2(DOMAIN.as_ptr(), ctx.as_ptr(), id.as_ptr()) }
}

/// ctr_static() as a C string (`make pot` reads the keyword
/// ctr_static_cstr:1c,2)
pub fn ctr_static_cstr(context: &'static str, msgid: &'static str) -> &'static std::ffi::CStr {
    // SAFETY: ctr_static() gives a C string that lives as long as the program
    unsafe { std::ffi::CStr::from_ptr(ctr_static(context, msgid)) }
}

/// `C_("context", "...")` of C: the translation of msgid in a context
/// (`make pot` reads the keyword ctr:1c,2)
pub fn ctr(context: &str, msgid: &str) -> CString {
    let (ctx, id) = (CString::new(context).unwrap_or_default(), CString::new(msgid).unwrap_or_default());
    // SAFETY: C strings; the result is msgid or a string of the catalog,
    // copied before id goes
    unsafe { std::ffi::CStr::from_ptr(g_dpgettext2(DOMAIN.as_ptr(), ctx.as_ptr(), id.as_ptr())).to_owned() }
}

/// `ngettext("...", "...", n)` of C: the form of msgid for the count n
/// (`make pot` reads the keyword ntr:1,2)
pub fn ntr(msgid: &str, msgid_plural: &str, n: u64) -> CString {
    let (id, plural) = (CString::new(msgid).unwrap_or_default(), CString::new(msgid_plural).unwrap_or_default());
    // SAFETY: C strings; the result is one of them or a string of the
    // catalog, copied before they go
    unsafe {
        std::ffi::CStr::from_ptr(g_dngettext(DOMAIN.as_ptr(), id.as_ptr(), plural.as_ptr(), n as std::ffi::c_ulong))
            .to_owned()
    }
}

/// `NC_("context", "...")` of C: marks msgid for translation in context
/// without translating it (the caller translates it with its context)
pub const fn nc(_context: &str, msgid: &'static std::ffi::CStr) -> &'static std::ffi::CStr {
    msgid
}

/// `N_("...")` of C: marks msgid for translation without translating it
/// (`make pot` reads the keyword N_; write `N_(c"...")`)
#[allow(non_snake_case)]
pub const fn N_(msgid: &'static std::ffi::CStr) -> &'static std::ffi::CStr {
    msgid
}
