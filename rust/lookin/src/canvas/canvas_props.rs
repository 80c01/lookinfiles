//! Properties panel of the Canvas page (canvas/canvas_props.rs),
//! floating on the right of the page: the shape style while a drawing tool
//! is chosen or a shape is selected, and the actions on the selected
//! blocks (align, distribute, drawing order, group, lock, crop) while
//! blocks are selected and not edited; hidden otherwise.

#![forbid(unsafe_code)]

use crate::canvas::canvas_doc::{
    CANVAS_BLOCK_SHAPE, CANVAS_FILL_NONE, CANVAS_FILL_SKETCH, CANVAS_FILL_SOLID, CANVAS_SHAPE_RECT,
};
use crate::canvas::canvas_geometry::{
    CANVAS_ALIGN_BOTTOM, CANVAS_ALIGN_CENTER_H, CANVAS_ALIGN_LEFT, CANVAS_ALIGN_MIDDLE_V, CANVAS_ALIGN_RIGHT,
    CANVAS_ALIGN_TOP, CANVAS_DISTRIBUTE_H, CANVAS_DISTRIBUTE_V,
};
use crate::canvas::canvas_rough_draw::{canvas_rough_draw_shape, RoughShape};
use crate::gettext::{ctr, nc, tr, N_};
use crate::gtk_glue::adopt;
use crate::theme::icons::icon_image;
use crate::theme::palette::{palette_rgb, PAL_FG};
use crate::theme::theme::theme_add_css_str;
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::Cell;
use std::ffi::{c_int, c_uint, CStr, CString};
use std::rc::{Rc, Weak};

const PREVIEW_W: c_int = 30;
const PREVIEW_H: c_int = 22;

/// Stroke colours: palette roles
const COLORS: [(&str, &CStr); 7] = [
    ("fg", N_(c"Default")),
    ("fg_subtle", N_(c"Grey")),
    ("accent", N_(c"Accent")),
    ("error", N_(c"Red")),
    ("success", N_(c"Green")),
    ("warning", N_(c"Yellow")),
    ("icon_purple", N_(c"Purple")),
];

const FILLS: [(c_int, &CStr); 3] = [
    (CANVAS_FILL_NONE, N_(c"No Fill")),
    (CANVAS_FILL_SKETCH, N_(c"Hatched Fill")),
    (CANVAS_FILL_SOLID, N_(c"Solid Fill")),
];

const WIDTHS: [(c_int, &CStr); 3] =
    [(1, nc("stroke width", c"Thin")), (2, nc("stroke width", c"Bold")), (4, nc("stroke width", c"Extra Bold"))];

/// Align and distribute buttons: icon (lookin-<icon>), tooltip
const ALIGNS: [(c_int, &CStr, &CStr); 6] = [
    (CANVAS_ALIGN_LEFT, c"canvas-align-left", N_(c"Align Left")),
    (CANVAS_ALIGN_CENTER_H, c"canvas-align-center-h", N_(c"Align Centers")),
    (CANVAS_ALIGN_RIGHT, c"canvas-align-right", N_(c"Align Right")),
    (CANVAS_ALIGN_TOP, c"canvas-align-top", N_(c"Align Top")),
    (CANVAS_ALIGN_MIDDLE_V, c"canvas-align-middle-v", N_(c"Align Middles")),
    (CANVAS_ALIGN_BOTTOM, c"canvas-align-bottom", N_(c"Align Bottom")),
];

const DISTRIBUTES: [(c_int, &CStr, &CStr); 2] = [
    (CANVAS_DISTRIBUTE_H, c"canvas-distribute-h", N_(c"Distribute Horizontally")),
    (CANVAS_DISTRIBUTE_V, c"canvas-distribute-v", N_(c"Distribute Vertically")),
];

/// Drawing order buttons: 2 front, 1 forward, -1 backward, -2 back
const ORDERS: [(c_int, &CStr, &CStr); 4] = [
    (2, c"canvas-bring-front", N_(c"Bring to Front (Ctrl+Shift+])")),
    (1, c"canvas-bring-forward", N_(c"Bring Forward (Ctrl+])")),
    (-1, c"canvas-send-backward", N_(c"Send Backward (Ctrl+[)")),
    (-2, c"canvas-send-back", N_(c"Send to Back (Ctrl+Shift+[)")),
];

/// The style of the shapes drawn next, or of a shape
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasShapeStyle {
    pub stroke_color: &'static str, // palette role name
    pub fill: c_int,
    pub stroke_width: c_int,
    pub rough: bool,
}

impl Default for CanvasShapeStyle {
    /// The default shape style
    fn default() -> Self {
        CanvasShapeStyle { stroke_color: "fg", fill: CANVAS_FILL_NONE, stroke_width: 2, rough: true }
    }
}

/// What the panel's choices and buttons call
pub struct CanvasPropsCallbacks {
    pub on_shape_style: Box<dyn Fn(&CanvasShapeStyle)>,
    pub on_align: Box<dyn Fn(c_int)>,
    pub on_order: Box<dyn Fn(c_int)>,
    pub on_lock: Box<dyn Fn()>,
    pub on_group: Box<dyn Fn(bool)>,
    pub on_crop: Box<dyn Fn()>,
}

impl Default for CanvasPropsCallbacks {
    /// Callbacks doing nothing
    fn default() -> Self {
        CanvasPropsCallbacks {
            on_shape_style: Box::new(|_| {}),
            on_align: Box::new(|_| {}),
            on_order: Box::new(|_| {}),
            on_lock: Box::new(|| {}),
            on_group: Box::new(|_| {}),
            on_crop: Box::new(|| {}),
        }
    }
}

/// What the selection section shows
#[derive(Clone, Copy, Default, Debug)]
pub struct CanvasPropsSelection {
    pub selected: c_uint,
    pub movable: c_uint,
    pub locked: bool,
    pub groupable: bool,
    pub grouped: bool,
    pub picture: bool,
}

struct State {
    bx: gtk::Box,
    shape_box: gtk::Box,
    selection_box: gtk::Box,
    align_box: gtk::Box,
    lock: gtk::Button,
    group: gtk::Button,
    ungroup: gtk::Button,
    crop: gtk::Button,
    distributes: Vec<gtk::Button>,
    fill_row: gtk::Box,
    colors: Vec<gtk::ToggleButton>,
    fills: Vec<gtk::ToggleButton>,
    widths: Vec<gtk::ToggleButton>,
    styles: Vec<gtk::ToggleButton>, // hand-drawn, clean
    style: Cell<CanvasShapeStyle>,
    updating: Cell<bool>, // showing a style: no callback
    cbs: CanvasPropsCallbacks,
}

/// The properties panel of a page
pub struct CanvasProps(Rc<State>);

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    let mut css = String::from(
        ".canvas-props { background-color: @bg_raised; border: 1px solid @border; border-radius: 10px; padding: 8px 10px 10px 10px; box-shadow: 0 2px 8px @shadow; }.canvas-props-title { color: @fg_subtle; font-size: @size_small; margin-top: 6px; }.canvas-prop { min-width: 28px; min-height: 26px; padding: 2px; border-radius: 6px; background: none; border: none; box-shadow: none; color: @fg; }.canvas-prop:hover { background-color: @bg_hover; }.canvas-prop:disabled { opacity: 0.4; }.canvas-prop:checked { background-color: @bg_selected; box-shadow: inset 0 0 0 1px @accent; }.canvas-swatch { min-width: 16px; min-height: 16px; border-radius: 50%; }",
    );
    for (n, _) in COLORS {
        css.push_str(&format!(".canvas-c-{n} {{ background-color: @{n}; }}"));
    }
    theme_add_css_str(&CString::new(css).unwrap_or_default());
}

fn gettext(msgid: &CStr) -> String {
    tr(&msgid.to_string_lossy()).to_string_lossy().into_owned()
}

/// The stroke colour name of the panel matching name, or "fg": colours of
/// older notes ("danger", "muted") map to the panel's
pub fn canvas_props_color_name(name: &str) -> &'static str {
    match name {
        "danger" => "error",
        "muted" => "fg_subtle",
        _ => COLORS.iter().map(|(c, _)| *c).find(|c| *c == name).unwrap_or("fg"),
    }
}

// --- Previews of the fill, width and style choices ------------------------

#[derive(Clone, Copy)]
enum Preview {
    Fill(c_int),
    Width(c_int),
    Style(bool),
}

fn preview_new(kind: Preview) -> gtk::Widget {
    let area = gtk::DrawingArea::new();
    area.set_size_request(PREVIEW_W, PREVIEW_H);
    area.set_draw_func(move |_, cr, width, height| {
        if let Preview::Width(w) = kind {
            let (r, g, b) = palette_rgb(PAL_FG as c_int);
            cr.set_source_rgb(r, g, b);
            cr.set_line_width(w as f64);
            cr.set_line_cap(gtk::cairo::LineCap::Round);
            cr.move_to(6.0, height as f64 / 2.0);
            cr.line_to((width - 6) as f64, height as f64 / 2.0);
            let _ = cr.stroke();
            return;
        }
        let b = RoughShape {
            kind: CANVAS_BLOCK_SHAPE,
            shape_type: CANVAS_SHAPE_RECT,
            stroke_color: b"fg",
            stroke_width: 1,
            fill_style: if let Preview::Fill(f) = kind { f } else { CANVAS_FILL_NONE },
            rough: matches!(kind, Preview::Style(true)),
            points: &[],
        };
        canvas_rough_draw_shape(cr, &b, width, height);
    });
    area.upcast()
}

// --- Building the panel ------------------------------------------------------

#[derive(Clone, Copy)]
enum Choice {
    Color(usize),
    Fill(usize),
    Width(usize),
    Style(usize),
}

fn on_choice_toggled(st: &State, choice: Choice) {
    let mut style = st.style.get();
    match choice {
        Choice::Color(i) => style.stroke_color = COLORS[i].0,
        Choice::Fill(i) => style.fill = FILLS[i].0,
        Choice::Width(i) => style.stroke_width = WIDTHS[i].0,
        Choice::Style(i) => style.rough = i == 0,
    }
    st.style.set(style);
    (st.cbs.on_shape_style)(&style);
}

fn choice_new(child: &gtk::Widget, tip: &str, group: Option<&gtk::ToggleButton>) -> gtk::ToggleButton {
    let b = gtk::ToggleButton::new();
    b.set_child(Some(child));
    b.add_css_class("canvas-prop");
    b.set_focus_on_click(false);
    b.set_focusable(false);
    b.set_tooltip_text(Some(tip));
    if let Some(group) = group {
        b.set_group(Some(group));
    }
    b
}

fn swatch_new(color: &str) -> gtk::Widget {
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("canvas-swatch");
    dot.add_css_class(&format!("canvas-c-{color}"));
    dot.set_halign(gtk::Align::Center);
    dot.set_valign(gtk::Align::Center);
    dot.upcast()
}

fn section_title(text: &CStr) -> gtk::Label {
    let l = gtk::Label::new(Some(&gettext(text)));
    l.add_css_class("canvas-props-title");
    l.set_xalign(0.0);
    l
}

fn row_new() -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, 2)
}

/// A group of choices in a row of box_
fn choices(box_: &gtk::Box, items: impl Iterator<Item = (gtk::Widget, String)>) -> Vec<gtk::ToggleButton> {
    let row = row_new();
    let mut out: Vec<gtk::ToggleButton> = Vec::new();
    for (child, tip) in items {
        let b = choice_new(&child, &tip, out.first());
        row.append(&b);
        out.push(b);
    }
    box_.append(&row);
    out
}

/// Icon button (lookin-<icon>)
fn action_button(icon: &CStr, tip: &CStr) -> gtk::Button {
    let b = gtk::Button::new();
    b.set_child(Some(&icon_image(icon)));
    b.add_css_class("canvas-prop");
    b.set_focus_on_click(false);
    b.set_focusable(false);
    b.set_tooltip_text(Some(&gettext(tip)));
    b
}

/// Runs f on the panel while it lives
fn with(weak: &Weak<State>, f: impl FnOnce(&State)) {
    if let Some(st) = weak.upgrade() {
        f(&st);
    }
}

impl CanvasProps {
    /// A panel calling cbs
    pub fn new(cbs: CanvasPropsCallbacks) -> CanvasProps {
        adopt();
        ensure_css();
        let bx = gtk::Box::new(gtk::Orientation::Vertical, 0);
        bx.add_css_class("canvas-props");
        bx.set_halign(gtk::Align::End);
        bx.set_valign(gtk::Align::Start);

        // Shape section
        let shape_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
        shape_box.append(&section_title(N_(c"Stroke")));
        let colors = choices(&shape_box, COLORS.iter().map(|(name, tip)| (swatch_new(name), gettext(tip))));
        let fill_row = gtk::Box::new(gtk::Orientation::Vertical, 2);
        fill_row.append(&section_title(N_(c"Fill")));
        let fills = choices(&fill_row, FILLS.iter().map(|(f, tip)| (preview_new(Preview::Fill(*f)), gettext(tip))));
        shape_box.append(&fill_row);
        shape_box.append(&section_title(N_(c"Stroke Width")));
        let widths = choices(
            &shape_box,
            WIDTHS.iter().map(|(w, tip)| {
                (
                    preview_new(Preview::Width(*w)),
                    ctr("stroke width", &tip.to_string_lossy()).to_string_lossy().into_owned(),
                )
            }),
        );
        shape_box.append(&section_title(N_(c"Style")));
        let styles = choices(
            &shape_box,
            [(preview_new(Preview::Style(true)), tr("Hand-Drawn")), (preview_new(Preview::Style(false)), tr("Clean"))]
                .into_iter()
                .map(|(w, t)| (w, t.to_string_lossy().into_owned())),
        );
        bx.append(&shape_box);

        // Selection section: align, layers, lock, group, crop
        let selection_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let align_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
        align_box.append(&section_title(N_(c"Align")));
        let mut aligns = Vec::new();
        // Horizontal ones, then vertical ones
        for chunk in ALIGNS.chunks(3) {
            let row = row_new();
            for (op, icon, tip) in chunk {
                let b = action_button(icon, tip);
                row.append(&b);
                aligns.push((b, *op));
            }
            align_box.append(&row);
        }
        align_box.append(&section_title(N_(c"Distribute")));
        let row = row_new();
        let mut distributes = Vec::new();
        for (op, icon, tip) in DISTRIBUTES {
            let b = action_button(icon, tip);
            row.append(&b);
            aligns.push((b.clone(), op));
            distributes.push(b);
        }
        align_box.append(&row);
        align_box.set_visible(false);
        selection_box.append(&align_box);

        selection_box.append(&section_title(N_(c"Layers")));
        let row = row_new();
        let mut orders = Vec::new();
        for (where_, icon, tip) in ORDERS {
            let b = action_button(icon, tip);
            row.append(&b);
            orders.push((b, where_));
        }
        selection_box.append(&row);

        selection_box.append(&section_title(N_(c"Actions")));
        let row = row_new();
        let lock = action_button(c"canvas-lock", N_(c"Lock (Ctrl+Shift+K)"));
        let group = action_button(c"canvas-group", N_(c"Group (Ctrl+G)"));
        let ungroup = action_button(c"canvas-ungroup", N_(c"Ungroup (Ctrl+Shift+G)"));
        let crop = action_button(c"canvas-crop", N_(c"Crop Picture"));
        for b in [&lock, &group, &ungroup, &crop] {
            row.append(b);
        }
        selection_box.append(&row);
        selection_box.set_visible(false);
        bx.append(&selection_box);
        bx.set_visible(false);

        let st = Rc::new(State {
            bx,
            shape_box,
            selection_box,
            align_box,
            lock,
            group,
            ungroup,
            crop,
            distributes,
            fill_row,
            colors,
            fills,
            widths,
            styles,
            style: Cell::new(CanvasShapeStyle::default()),
            updating: Cell::new(false),
            cbs,
        });
        let weak = Rc::downgrade(&st);
        let lists = [
            (&st.colors, Choice::Color as fn(usize) -> Choice),
            (&st.fills, Choice::Fill),
            (&st.widths, Choice::Width),
            (&st.styles, Choice::Style),
        ];
        for (list, make) in lists {
            for (i, b) in list.iter().enumerate() {
                b.connect_toggled(glib::clone!(
                    #[strong]
                    weak,
                    move |b| with(&weak, |st| {
                        if b.is_active() && !st.updating.get() {
                            on_choice_toggled(st, make(i));
                        }
                    })
                ));
            }
        }
        for (b, op) in aligns {
            b.connect_clicked(glib::clone!(
                #[strong]
                weak,
                move |_| with(&weak, |st| (st.cbs.on_align)(op))
            ));
        }
        for (b, where_) in orders {
            b.connect_clicked(glib::clone!(
                #[strong]
                weak,
                move |_| with(&weak, |st| (st.cbs.on_order)(where_))
            ));
        }
        st.lock.connect_clicked(glib::clone!(
            #[strong]
            weak,
            move |_| with(&weak, |st| (st.cbs.on_lock)())
        ));
        st.group.connect_clicked(glib::clone!(
            #[strong]
            weak,
            move |_| with(&weak, |st| (st.cbs.on_group)(true))
        ));
        st.ungroup.connect_clicked(glib::clone!(
            #[strong]
            weak,
            move |_| with(&weak, |st| (st.cbs.on_group)(false))
        ));
        st.crop.connect_clicked(move |_| with(&weak, |st| (st.cbs.on_crop)()));
        CanvasProps(st)
    }

    /// The panel, to add over the page
    pub fn widget(&self) -> gtk::Widget {
        self.0.bx.clone().upcast()
    }

    /// The panel shows while one of its sections does
    fn update_visible(&self) {
        let st = &self.0;
        st.bx.set_visible(st.shape_box.get_visible() || st.selection_box.get_visible());
    }

    /// Show the shape section with style selected; with_fill: the fill row
    /// (closed shapes)
    pub fn show_shape(&self, style: &CanvasShapeStyle, with_fill: bool) {
        let st = &self.0;
        st.updating.set(true);
        let mut shown = *style;
        shown.stroke_color = canvas_props_color_name(style.stroke_color);
        st.style.set(shown);
        for (i, (name, _)) in COLORS.iter().enumerate() {
            if *name == shown.stroke_color {
                st.colors[i].set_active(true);
            }
        }
        for (i, (fill, _)) in FILLS.iter().enumerate() {
            if *fill == style.fill {
                st.fills[i].set_active(true);
            }
        }
        // The nearest width (notes may hold others)
        let sw = style.stroke_width;
        let mut best = 0;
        for i in 1..WIDTHS.len() {
            if (WIDTHS[i].0 - sw).abs() < (WIDTHS[best].0 - sw).abs() {
                best = i;
            }
        }
        st.widths[best].set_active(true);
        st.styles[if style.rough { 0 } else { 1 }].set_active(true);
        st.updating.set(false);

        st.fill_row.set_visible(with_fill);
        st.shape_box.set_visible(true);
        self.update_visible();
    }

    /// Hide the shape section
    pub fn hide_shape(&self) {
        self.0.shape_box.set_visible(false);
        self.update_visible();
    }

    /// The selection section for sel (None or nothing selected: hidden)
    pub fn show_selection(&self, sel: Option<&CanvasPropsSelection>) {
        let st = &self.0;
        let sel = sel.filter(|s| s.selected > 0);
        if let Some(sel) = sel {
            for d in &st.distributes {
                d.set_sensitive(sel.movable >= 3);
            }
            st.align_box.set_visible(sel.movable >= 2);
            st.lock.set_child(Some(&icon_image(if sel.locked { c"canvas-unlock" } else { c"canvas-lock" })));
            let tip = if sel.locked { tr("Unlock (Ctrl+Shift+K)") } else { tr("Lock (Ctrl+Shift+K)") };
            st.lock.set_tooltip_text(Some(&tip.to_string_lossy()));
            st.group.set_visible(sel.groupable);
            st.ungroup.set_visible(sel.grouped);
            st.crop.set_visible(sel.picture);
        }
        st.selection_box.set_visible(sel.is_some());
        self.update_visible();
    }
}
