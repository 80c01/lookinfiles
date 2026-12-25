//! Unit tests of web_view (rust/lookin/src/preview/web_view.rs), on the
//! stand-in module of the web_engine tests (tests/web_engine_fake.c): what
//! the engine is asked and answers, each of its callbacks handed to the
//! receiver, a new window related to its opener, and nothing more once the
//! receiver is gone, while another still gets its own. Built without
//! WebKit: no engine. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::Suite;
use lookin::preview::web_view::web_view_available;

#[cfg(have_webkit)]
const CASES: &[(&str, fn())] = &[("calls", fake::calls), ("events", fake::events), ("gone", fake::gone)];
#[cfg(not(have_webkit))]
const CASES: &[(&str, fn())] = &[("none", none)];

pub const SUITE: Suite = Suite { name: "web_view", display: true, cases: CASES, ..Suite::BASE };

#[cfg(not(have_webkit))]
fn none() {
    if !no_display() {
        assert!(!web_view_available());
    }
}

#[cfg(have_webkit)]
mod fake {
    use super::*;
    use gtk4::prelude::*;
    use lookin::preview::web_view::{WebView, WebViewEvents, WEB_ENGINE_LOADING, WEB_ENGINE_PROGRESS, WEB_ENGINE_TITLE,
                                    WEB_ENGINE_URI};
    use std::cell::RefCell;
    use std::ffi::c_uint;
    use std::rc::{Rc, Weak};

    /// A receiver writing down what it is told
    #[derive(Default)]
    struct Log {
        told: RefCell<Vec<String>>,
        /// the view made for a new window, and its receiver
        window: RefCell<Option<(WebView, Rc<Log>)>>,
    }

    impl Log {
        fn push(&self, s: String) {
            self.told.borrow_mut().push(s);
        }

        fn take(&self) -> Vec<String> {
            std::mem::take(&mut self.told.borrow_mut())
        }
    }

    impl WebViewEvents for Log {
        fn changed(&self, what: c_uint) {
            self.push(format!("changed {what}"));
        }
        fn create(&self, opener: &WebView) -> Option<WebView> {
            self.push(format!("create from {}", name(opener)));
            let (view, log) = view(Some(opener));
            self.window.replace(Some((view.clone(), log)));
            Some(view)
        }
        fn ready_to_show(&self) {
            self.push("ready".to_string());
        }
        fn close(&self) {
            self.push("close".to_string());
        }
        fn external(&self, uri: &[u8], not_shown: bool) {
            self.push(format!("external {} {not_shown}", String::from_utf8_lossy(uri)));
        }
        fn notice(&self, message: &[u8]) {
            self.push(format!("notice {}", String::from_utf8_lossy(message)));
        }
    }

    fn view(related: Option<&WebView>) -> (WebView, Rc<Log>) {
        let log = Rc::new(Log::default());
        let events: Weak<Log> = Rc::downgrade(&log);
        (WebView::new(related, events), log)
    }

    /// The stand-in is a label with its name
    fn name(view: &WebView) -> String {
        view.widget().downcast_ref::<gtk4::Label>().expect("the stand-in's label").text().to_string()
    }

    fn start() -> bool {
        crate::support::setenv("LOOKINFILES_MODULEDIR", concat!(env!("LOOKIN_C_LIB_DIR"), "/tests/fake-webkit/ok"));
        !no_display()
    }

    pub fn calls() {
        if !start() {
            return;
        }
        assert!(web_view_available());
        let (v, log) = view(None);
        assert_eq!(log.take(), [format!("notice {}", name(&v))]); // told while it is made
        assert_eq!((v.uri(), v.title()), (None, None));
        assert!(!v.is_loading() && !v.can_go_back() && !v.can_go_forward());
        // One load: loading, a quarter done, forward only
        v.load(c"https://example.org/a");
        assert_eq!(v.uri().as_deref(), Some(&b"https://example.org/a"[..]));
        assert_eq!(v.title(), Some(name(&v).into_bytes()));
        assert_eq!(v.progress(), 0.25);
        assert!(v.is_loading() && !v.can_go_back() && v.can_go_forward());
        v.load(c"file:///tmp/b.html");
        assert_eq!(v.title().as_deref(), Some(&b""[..]));
        assert!(!v.is_loading() && v.can_go_back() && !v.can_go_forward());
        let all = WEB_ENGINE_TITLE | WEB_ENGINE_URI | WEB_ENGINE_LOADING | WEB_ENGINE_PROGRESS;
        assert_eq!(log.take(), [format!("changed {all}"), format!("changed {all}")]);
        for call in [WebView::reload, WebView::stop, WebView::go_back, WebView::go_forward] {
            call(&v);
            assert_eq!(log.take(), [format!("changed {WEB_ENGINE_LOADING}")]);
        }
    }

    pub fn events() {
        if !start() {
            return;
        }
        let (v, log) = view(None);
        log.take();
        for uri in [c"fake:ready", c"fake:close", c"fake:external", c"fake:file"] {
            v.load(uri);
        }
        assert_eq!(log.take(), ["ready", "close", "external fake:external false", "external fake:file true"]);
        // A new window: its own view and receiver
        v.load(c"fake:create");
        assert_eq!(log.take(), [format!("create from {}", name(&v))]);
        let (w, wlog) = log.window.take().expect("a new view");
        assert!(name(&w) != name(&v));
        wlog.take();
        w.load(c"fake:close");
        assert_eq!(wlog.take(), ["close"]);
        assert!(log.take().is_empty());
    }

    pub fn gone() {
        if !start() {
            return;
        }
        let (v, log) = view(None);
        let (w, wlog) = view(None);
        wlog.take();
        drop(log);
        for uri in [c"fake:ready", c"fake:close", c"fake:external", c"fake:create", c"https://example.org/"] {
            v.load(uri);
        }
        // Another receiver made since does not get them
        let (_x, xlog) = view(None);
        xlog.take();
        v.load(c"fake:close");
        assert!(xlog.take().is_empty() && wlog.take().is_empty());
        w.load(c"fake:ready");
        assert_eq!(wlog.take(), ["ready"]);
    }
}
