//! What the preview shows (preview/preview_state.rs): the file, its
//! detected kind, raw or rendered view, zoom and page. Read by any module;
//! written by the viewer and the few places that change what is shown
//! (explorer, editor, workspaces). Freed at exit.

#![forbid(unsafe_code)]

use crate::core::app_types::Preview;
use crate::core::file_types::FileKind;
use std::cell::RefCell;
use std::rc::Rc;

/// Private to this file (in the application's Ext)
struct PreviewState {
    path: Option<Vec<u8>>,
    name: Option<Vec<u8>>,
    kind: FileKind,
    content_type: Option<Vec<u8>>,
    encoding: Option<&'static str>,
    raw: bool,
    zoom: f64,
    slides: bool,
    page: u32,
    pages: u32,
    from_editor: bool,
}

impl Default for PreviewState {
    fn default() -> Self {
        PreviewState {
            path: None,
            name: None,
            kind: FileKind::Text,
            content_type: None,
            encoding: None,
            raw: false,
            zoom: 1.0,
            slides: false,
            page: 0,
            pages: 0,
            from_editor: false,
        }
    }
}

type State = Rc<RefCell<PreviewState>>;

impl Preview {
    /// The state of app, made on first use
    fn state_get(&self) -> State {
        self.ext.get_or_init()
    }

    /// The state of app, None when it has none yet
    fn state_of(&self) -> Option<State> {
        self.ext.get()
    }

    /// f on the state of app, None when it has none yet
    fn with_state<R>(&self, f: impl FnOnce(&PreviewState) -> R) -> Option<R> {
        self.state_of().map(|s| f(&s.borrow()))
    }

    /// true if app has a preview state (made on first change, until
    /// Preview::state_free())
    pub fn state_made(&self) -> bool {
        self.state_of().is_some()
    }
}

fn gbool(b: bool) -> bool {
    b
}

impl Preview {
    /// The file shown in the preview, None for a folder, a summary or nothing
    pub fn path(&self) -> Option<Vec<u8>> {
        self.with_state(|s| s.path.clone()).flatten()
    }

    /// Whether path is the file shown in the preview
    pub fn is_path(&self, path: &[u8]) -> bool {
        self.with_state(|s| s.path.as_deref() == Some(path)).unwrap_or(false)
    }

    /// Show path (named name) in the preview; None path: no file
    pub fn set_file(&self, path: Option<&[u8]>, name: Option<&[u8]>) {
        let s = self.state_get();
        let mut s = s.borrow_mut();
        s.path = path.map(<[u8]>::to_vec);
        s.name = name.filter(|_| path.is_some()).map(<[u8]>::to_vec);
        s.from_editor = false;
    }

    /// The name of the file shown in the preview
    pub fn name(&self) -> Option<Vec<u8>> {
        self.with_state(|s| s.name.clone()).flatten()
    }

    /// The shown file was put there by an editor tab, not by the explorer's
    /// selection: set after Preview::set_file(), which clears it
    pub fn from_editor(&self) -> bool {
        gbool(self.with_state(|s| s.from_editor).unwrap_or(false))
    }

    pub fn set_from_editor(&self) {
        self.state_get().borrow_mut().from_editor = true;
    }

    /// Kind of the shown file, detected from its content (from its name until read)
    pub fn kind(&self) -> FileKind {
        self.with_state(|s| s.kind).unwrap_or(FileKind::Text)
    }

    /// GIO content type of the shown text, None until read
    pub fn content_type(&self) -> Option<Vec<u8>> {
        self.with_state(|s| s.content_type.clone()).flatten()
    }

    /// Text encoding of the shown file, None if not text
    pub fn encoding(&self) -> Option<&'static str> {
        self.with_state(|s| s.encoding).flatten()
    }

    /// Set the three above; true when one of them changed
    pub fn set_detected(&self, kind: FileKind, encoding: Option<&'static str>, content_type: Option<&[u8]>) -> bool {
        let s = self.state_get();
        let mut s = s.borrow_mut();
        if s.kind == kind && s.encoding == encoding && s.content_type.as_deref() == content_type {
            return false;
        }
        s.content_type = content_type.map(<[u8]>::to_vec);
        s.kind = kind;
        s.encoding = encoding;
        true
    }

    /// false = rendered preview (default), true = raw text
    pub fn raw(&self) -> bool {
        gbool(self.with_state(|s| s.raw).unwrap_or(false))
    }

    pub fn set_raw(&self, raw: bool) {
        self.state_get().borrow_mut().raw = raw;
    }

    /// Image, PDF and slide zoom, relative to the fitted size (1.0 by default)
    pub fn zoom(&self) -> f64 {
        self.with_state(|s| s.zoom).unwrap_or(1.0)
    }

    pub fn set_zoom(&self, zoom: f64) {
        self.state_get().borrow_mut().zoom = zoom;
    }

    /// true when the preview shows the slides of a presentation (zoomable)
    pub fn slides(&self) -> bool {
        gbool(self.with_state(|s| s.slides).unwrap_or(false))
    }

    pub fn set_slides(&self, slides: bool) {
        self.state_get().borrow_mut().slides = slides;
    }

    /// Paged previews (mailbox messages): the page shown and the number of pages
    /// after the first view (0: not paged); page is clamped to pages
    pub fn page(&self) -> u32 {
        self.with_state(|s| s.page).unwrap_or(0)
    }

    pub fn pages(&self) -> u32 {
        self.with_state(|s| s.pages).unwrap_or(0)
    }

    pub fn set_page(&self, page: u32, pages: u32) {
        let s = self.state_get();
        let mut s = s.borrow_mut();
        s.pages = pages;
        s.page = page.min(pages);
    }

    pub fn state_free(&self) {
        drop(self.ext.take::<RefCell<PreviewState>>());
    }
}
