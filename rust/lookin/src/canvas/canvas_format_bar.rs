//! Text format bar of the Canvas page (canvas/canvas_format_bar.rs): one
//! row floating just above the text box being edited or selected (below it
//! when there is no room), over the page overlay. Paragraph style, bold /
//! italic / underline / strikethrough, more styles, text colour, centred
//! lines, lists, checkbox, indent.

#![forbid(unsafe_code)]

use crate::canvas::canvas_float::{canvas_float_add_separator, canvas_float_button, CanvasFloat};
use crate::canvas::canvas_doc::{CANVAS_STYLE_ACCENT, CANVAS_STYLE_BOLD, CANVAS_STYLE_CODE, CANVAS_STYLE_DANGER,
                                CANVAS_STYLE_HIGHLIGHT, CANVAS_STYLE_ITALIC, CANVAS_STYLE_LARGE, CANVAS_STYLE_MONO,
                                CANVAS_STYLE_MUTED, CANVAS_STYLE_SERIF, CANVAS_STYLE_SMALL, CANVAS_STYLE_STRIKE,
                                CANVAS_STYLE_SUCCESS, CANVAS_STYLE_UNDERLINE, CANVAS_STYLE_WARNING};
use crate::canvas::canvas_text::{CANVAS_PRESET_BODY, CANVAS_PRESET_H1, CANVAS_PRESET_H2, CANVAS_PRESET_QUOTE};
use crate::gettext::{tr, N_};
use crate::gtk_glue::adopt;
use crate::theme::icons::icon_image;
use crate::theme::theme::theme_add_css_str;
use gtk4 as gtk;
use gtk4::prelude::*;
use std::cell::Cell;
use std::ffi::{c_int, c_uint, CStr, CString};
use std::rc::Rc;


/// Text colours: style flags, and the palette role showing them
const TEXT_COLORS: [(c_uint, &CStr, &CStr); 5] = [
    (CANVAS_STYLE_MUTED, c"fg_subtle", N_(c"Grey Text")),
    (CANVAS_STYLE_ACCENT, c"accent", N_(c"Accent Text")),
    (CANVAS_STYLE_DANGER, c"error", N_(c"Red Text")),
    (CANVAS_STYLE_SUCCESS, c"success", N_(c"Green Text")),
    (CANVAS_STYLE_WARNING, c"warning", N_(c"Yellow Text")),
];

/// What the buttons call: a style flag toggled, a paragraph preset, a list
/// prefix, an indent step, the checkbox, centred lines
pub struct CanvasFormatBarCallbacks {
    pub on_style: Box<dyn Fn(c_uint)>,
    pub on_preset: Box<dyn Fn(c_int)>,
    pub on_list: Box<dyn Fn(&str)>,
    pub on_indent: Box<dyn Fn(c_int)>,
    pub on_checkbox: Box<dyn Fn()>,
    pub on_center: Box<dyn Fn()>,
}

impl Default for CanvasFormatBarCallbacks {
    /// Callbacks doing nothing
    fn default() -> Self {
        CanvasFormatBarCallbacks { on_style: Box::new(|_| {}), on_preset: Box::new(|_| {}), on_list: Box::new(|_| {}),
                                   on_indent: Box::new(|_| {}), on_checkbox: Box::new(|| {}),
                                   on_center: Box::new(|| {}) }
    }
}

/// The callbacks, shared by the buttons
type Cbs = Rc<CanvasFormatBarCallbacks>;

pub struct CanvasFormatBar {
    bx: gtk::Box,
    floating: CanvasFloat,
    style_buttons: Vec<(gtk::Widget, c_uint)>, // the buttons toggling one style flag
    center_button: Option<gtk::Widget>,
}

/// The type of the bar of older code
pub type CanvasFormatBarImpl = CanvasFormatBar;

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    let mut css = String::from(".canvas-fmt-swatch { min-width: 14px; min-height: 14px; border-radius: 50%; }");
    for (_, color, _) in TEXT_COLORS {
        let c = color.to_str().unwrap_or_default();
        css.push_str(&format!(".canvas-fmt-c-{c} {{ background-color: @{c}; }}"));
    }
    theme_add_css_str(&CString::new(css).unwrap_or_default());
}

fn gettext(msgid: &CStr) -> String {
    tr(&msgid.to_string_lossy()).to_string_lossy().into_owned()
}

// --- Buttons ---------------------------------------------------------------

fn popdown(item: &gtk::Widget) {
    if let Some(pop) = item.ancestor(gtk::Popover::static_type()).and_downcast::<gtk::Popover>() {
        pop.popdown();
    }
}

fn swatch_new(color: &CStr) -> gtk::Widget {
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("canvas-fmt-swatch");
    dot.add_css_class(&format!("canvas-fmt-c-{}", color.to_str().unwrap_or_default()));
    dot.set_halign(gtk::Align::Center);
    dot.set_valign(gtk::Align::Center);
    dot.upcast()
}

/// Menu button; its popover box is filled by the caller
fn menu_button(child: &gtk::Widget, tip: &CStr, o: gtk::Orientation) -> (gtk::MenuButton, gtk::Box) {
    let mb = gtk::MenuButton::new();
    mb.set_child(Some(child));
    mb.set_has_frame(false);
    mb.add_css_class("canvas-fmt");
    mb.set_focus_on_click(false);
    mb.set_tooltip_text(Some(&gettext(tip)));
    let pop = gtk::Popover::new();
    let pop_box = gtk::Box::new(o, 2);
    pop.set_child(Some(&pop_box));
    mb.set_popover(Some(&pop));
    (mb, pop_box)
}

fn pop_item(pop_box: &gtk::Box, label: &CStr, on_clicked: impl Fn() + 'static) -> gtk::Button {
    let item = gtk::Button::with_label(&gettext(label));
    item.set_has_frame(false);
    item.add_css_class("canvas-pop-item");
    if let Some(l) = item.child().and_downcast::<gtk::Label>() {
        l.set_xalign(0.0);
    }
    item.connect_clicked(move |b| {
        popdown(b.upcast_ref());
        on_clicked();
    });
    pop_box.append(&item);
    item
}

impl CanvasFormatBar {
    fn build(&mut self, c: Cbs) {
        let row = self.bx.clone();
        let (presets, pop_box) = menu_button(&icon_image(c"format-text-rich"),
                                             N_(c"Paragraph Style (Ctrl+Alt+1, 2, 0, Q)"), gtk::Orientation::Vertical);
        let preset_items: [(&CStr, c_int); 4] = [
            (N_(c"Heading 1"), CANVAS_PRESET_H1),
            (N_(c"Heading 2"), CANVAS_PRESET_H2),
            (N_(c"Body Text"), CANVAS_PRESET_BODY),
            (N_(c"Quote"), CANVAS_PRESET_QUOTE),
        ];
        for (name, preset) in preset_items {
            let c = c.clone();
            pop_item(&pop_box, name, move || {
                (c.on_preset)(preset);
            });
        }
        row.append(&presets);
        canvas_float_add_separator(&row);
        let styles: [(&CStr, &CStr, c_uint); 4] = [
            (c"format-text-bold", N_(c"Bold (Ctrl+B)"), CANVAS_STYLE_BOLD),
            (c"format-text-italic", N_(c"Italic (Ctrl+I)"), CANVAS_STYLE_ITALIC),
            (c"format-text-underline", N_(c"Underline (Ctrl+U)"), CANVAS_STYLE_UNDERLINE),
            (c"format-text-strikethrough", N_(c"Strikethrough (Ctrl+Shift+S)"), CANVAS_STYLE_STRIKE),
        ];
        for (icon, tip, flag) in styles {
            let c = c.clone();
            let b = canvas_float_button(&icon_image(icon), tip, move |_| (c.on_style)(flag));
            self.style_buttons.push((b.clone().upcast(), flag));
            row.append(&b);
        }

        let (colors, pop_box) = menu_button(&swatch_new(c"accent"), N_(c"Text Color"), gtk::Orientation::Horizontal);
        for (flag, color, tip) in TEXT_COLORS {
            let c = c.clone();
            let sw = canvas_float_button(&swatch_new(color), tip, move |b| {
                popdown(b.upcast_ref());
                (c.on_style)(flag);
            });
            pop_box.append(&sw);
        }
        row.append(&colors);

        let (more, pop_box) = menu_button(&icon_image(c"view-more"), N_(c"More Styles"), gtk::Orientation::Vertical);
        let more_items: [(&CStr, c_uint); 6] = [
            (N_(c"Highlight (Ctrl+H)"), CANVAS_STYLE_HIGHLIGHT),
            (N_(c"Code (Ctrl+E)"), CANVAS_STYLE_CODE),
            (N_(c"Serif Font"), CANVAS_STYLE_SERIF),
            (N_(c"Monospace Font"), CANVAS_STYLE_MONO),
            (N_(c"Small Size"), CANVAS_STYLE_SMALL),
            (N_(c"Large Size"), CANVAS_STYLE_LARGE),
        ];
        for (name, flag) in more_items {
            let c = c.clone();
            pop_item(&pop_box, name, move || (c.on_style)(flag));
        }
        row.append(&more);
        canvas_float_add_separator(&row);

        let c2 = c.clone();
        let center = canvas_float_button(&icon_image(c"format-justify-center"), N_(c"Center Text"), move |_| {
            (c2.on_center)();
        });
        row.append(&center);
        self.center_button = Some(center.upcast());
        canvas_float_add_separator(&row);

        let lists: [(&CStr, &CStr, &'static str); 2] = [
            (c"view-list-bullet", N_(c"Bullet List"), "- "),
            (c"view-list-ordered", N_(c"Numbered List"), "1. "),
        ];
        for (icon, tip, prefix) in lists {
            let c = c.clone();
            row.append(&canvas_float_button(&icon_image(icon), tip, move |_| {
                (c.on_list)(prefix);
            }));
        }
        let c2 = c.clone();
        row.append(&canvas_float_button(&icon_image(c"object-select"), N_(c"Task Checkbox (Ctrl+Space)"), move |_| {
            (c2.on_checkbox)();
        }));
        let indents: [(&CStr, &CStr, c_int); 2] = [
            (c"format-indent-less", N_(c"Decrease Indent"), -1),
            (c"format-indent-more", N_(c"Increase Indent"), 1),
        ];
        for (icon, tip, step) in indents {
            let c = c.clone();
            row.append(&canvas_float_button(&icon_image(icon), tip, move |_| {
                (c.on_indent)(step);
            }));
        }
    }

    /// A bar calling cbs
    pub fn new(cbs: CanvasFormatBarCallbacks) -> CanvasFormatBar {
        adopt();
        ensure_css();
        let c: Cbs = Rc::new(cbs);
        let bx = gtk::Box::new(gtk::Orientation::Horizontal, 1);
        let floating = CanvasFloat::new(&bx);
        let mut bar = CanvasFormatBar { bx, floating, style_buttons: Vec::new(), center_button: None };
        bar.build(c);
        bar
    }

    /// The bar, to add as an overlay of the GtkOverlay over the page
    pub fn widget(&self) -> &gtk::Widget {
        self.bx.upcast_ref()
    }

    /// Show the bar next to target (a block frame on the page); it follows
    /// the block while it moves, the view scrolls or zooms. None hides it.
    pub fn show_for(&self, target: Option<&gtk::Widget>) {
        self.floating.show_for(target);
    }

    /// Show the style buttons whose flag is in styles as pressed
    pub fn set_styles(&self, styles: c_uint) {
        for (b, flag) in &self.style_buttons {
            set_pressed(b, styles & flag != 0);
        }
    }

    /// Show the Center Text button as pressed when the text box is centred
    pub fn set_centered(&self, centered: bool) {
        if let Some(b) = &self.center_button {
            set_pressed(b, centered);
        }
    }
}

/// A button shown pressed (on) or not
fn set_pressed(b: &gtk::Widget, on: bool) {
    if on {
        b.set_state_flags(gtk::StateFlags::CHECKED, false);
    } else {
        b.unset_state_flags(gtk::StateFlags::CHECKED);
    }
    b.update_state(&[gtk::accessible::State::Pressed(if on {
        gtk::AccessibleTristate::True
    } else {
        gtk::AccessibleTristate::False
    })]);
}
