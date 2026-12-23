//! A page of the PDF preview (preview/pdf_page.rs): the paintable put in the
//! preview's text view for each page. It has the size of the page from the
//! start and is a blank sheet until its picture comes (pdf_pages.rs renders
//! the pages near what is shown, and drops the others); the matches of the
//! search and the selected text are painted over it.

#![forbid(unsafe_code)]

use crate::preview::pdf_text::Rect;
use crate::theme::palette::{self, PAL_ACCENT, PAL_EDITOR_MATCH, PAL_EDITOR_MATCH_CURRENT};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene};
use std::cell::{Cell, RefCell};

/// What is painted over a page, in PDF points
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub matches: Vec<Rect>,
    /// The match the search is at
    pub current: Vec<Rect>,
    pub selected: Vec<Rect>,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct LookinPdfPage {
        pub width: Cell<i32>,
        pub height: Cell<i32>,
        pub scale: Cell<f64>,
        pub texture: RefCell<Option<gdk::Texture>>,
        pub marks: RefCell<Marks>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LookinPdfPage {
        const NAME: &'static str = "LookinPdfPage";
        type Type = super::PdfPage;
        type ParentType = glib::Object;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for LookinPdfPage {}

    impl PaintableImpl for LookinPdfPage {
        fn intrinsic_width(&self) -> i32 {
            self.width.get()
        }

        fn intrinsic_height(&self) -> i32 {
            self.height.get()
        }

        /// Its size stays, its contents do not
        fn flags(&self) -> gdk::PaintableFlags {
            gdk::PaintableFlags::SIZE
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            let Some(snapshot) = snapshot.downcast_ref::<gtk4::Snapshot>() else { return };
            let bounds = graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
            match self.texture.borrow().as_ref() {
                Some(texture) => snapshot.append_texture(texture, &bounds),
                None => snapshot.append_color(&gdk::RGBA::WHITE, &bounds),
            }
            let marks = self.marks.borrow();
            let scale = self.scale.get() as f32;
            let paint = |areas: &[Rect], role: usize, alpha: f32| {
                let (r, g, b) = palette::rgb(role);
                let color = gdk::RGBA::new(r as f32, g as f32, b as f32, alpha);
                for a in areas {
                    let area = graphene::Rect::new(a[0] * scale, a[1] * scale, (a[2] - a[0]) * scale,
                                                   (a[3] - a[1]) * scale);
                    snapshot.append_color(&color, &area);
                }
            };
            paint(&marks.matches, PAL_EDITOR_MATCH, 0.35);
            paint(&marks.current, PAL_EDITOR_MATCH_CURRENT, 0.5);
            paint(&marks.selected, PAL_ACCENT, 0.35);
        }
    }
}

glib::wrapper! {
    pub struct PdfPage(ObjectSubclass<imp::LookinPdfPage>) @implements gdk::Paintable;
}

impl PdfPage {
    /// A blank page of width x height points, scale pixels each
    pub fn new(width: f64, height: f64, scale: f64) -> PdfPage {
        let page: PdfPage = glib::Object::new();
        let imp = page.imp();
        imp.width.set(1.max((width * scale) as i32));
        imp.height.set(1.max((height * scale) as i32));
        imp.scale.set(scale);
        page
    }

    /// Pixels per PDF point
    pub fn scale(&self) -> f64 {
        self.imp().scale.get()
    }

    /// The bytes its picture takes
    pub fn bytes(&self) -> usize {
        self.imp().width.get() as usize * self.imp().height.get() as usize * 4
    }

    /// Its picture, None while it is a blank sheet
    pub fn texture(&self) -> Option<gdk::Texture> {
        self.imp().texture.borrow().clone()
    }

    pub fn set_texture(&self, texture: Option<gdk::Texture>) {
        let old = self.imp().texture.replace(texture);
        if old.is_some() || self.imp().texture.borrow().is_some() {
            self.invalidate_contents();
        }
    }

    /// What is painted over it
    pub fn marks(&self) -> Marks {
        self.imp().marks.borrow().clone()
    }

    pub fn set_marks(&self, marks: Marks) {
        if *self.imp().marks.borrow() != marks {
            self.imp().marks.replace(marks);
            self.invalidate_contents();
        }
    }
}
