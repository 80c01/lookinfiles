/* Differential test of canvas_keys (tools/rust_difftest.sh
 * src/canvas/canvas_keys.c, EXTRA_LDFLAGS of CANVAS_PAGE_SIDE_WRAPS), on
 * the frame of gtk_side.h and canvas_page_side.h.
 *
 * Each round: a note of random blocks opened in a Canvas tab; the key
 * controller canvas_view_open() put on the page root (the Rust one) taken
 * off and the side's canvas_keys_attach() called. The first four steps of a
 * round follow a tour of keys, each on what it acts on (a block alone
 * selected, with another or only focused, a line with a point active, a
 * text box or a table cell typed in, made if the page has none, the page;
 * the clipboard holding what the key wants, the pointer over the page for a
 * picture), four a round in turn. Then random steps: the focus put on the
 * page, a block (selected), a text box or a table cell being typed in (the
 * cursor somewhere; text boxes and tables mostly; more often), the zoom
 * button, or nowhere; a few blocks selected too, a point of a selected line
 * made active; the clipboard holding blocks, a picture, text, a picture and
 * text, or nothing (before Ctrl+V at times blocks or a picture alone in a
 * text, a picture and text on a block); the page with no note now and then;
 * then a key pressed (emitted on the controller): a third of the time any
 * key (letters of the tools and of the shortcuts, Delete, BackSpace,
 * Return, Escape, Tab, the arrows, brackets, Space, +, -, 0, random others)
 * with random modifiers, a third a shortcut with Ctrl and maybe Shift or
 * Alt, a third a key of what has the focus (those of a block) with no
 * modifier or one, typing two thirds a key of the text or the cell; then
 * released (the same key, Space or A). Compared after each step (the main
 * loop run: pastes read): the key's result, canvas_keys_zoom_step() of the
 * key, the key controller's phase, the page (its blocks, selection, focus,
 * tool, flags; a save put off done first), the zoom, the viewport's cursor,
 * the text cursor of the focused text, the buttons on the page shown and
 * pressed (the format bar's styles), every message logged; once a round
 * zoom_step() of a list of keys and states.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_clip.h"
#include "canvas/canvas_keys.h"
#include "canvas/canvas_viewport.h"
#include "canvas_page_side.h"

void c_canvas_keys_attach(CanvasPage* p, GtkWidget* root);
gint c_canvas_keys_zoom_step(guint keyval, GdkModifierType state);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const guint KEYS[] = {
    GDK_KEY_v, GDK_KEY_V, GDK_KEY_k, GDK_KEY_K, GDK_KEY_g, GDK_KEY_G, GDK_KEY_bracketright, GDK_KEY_braceright,
    GDK_KEY_bracketleft, GDK_KEY_braceleft, GDK_KEY_a, GDK_KEY_A, GDK_KEY_c, GDK_KEY_C, GDK_KEY_x, GDK_KEY_X,
    GDK_KEY_d, GDK_KEY_D, GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_z, GDK_KEY_Z, GDK_KEY_y, GDK_KEY_Y,
    GDK_KEY_equal, GDK_KEY_plus, GDK_KEY_KP_Add, GDK_KEY_minus, GDK_KEY_KP_Subtract, GDK_KEY_0, GDK_KEY_KP_0,
    GDK_KEY_space, GDK_KEY_Escape, GDK_KEY_Tab, GDK_KEY_ISO_Left_Tab, GDK_KEY_Delete, GDK_KEY_KP_Delete,
    GDK_KEY_BackSpace, GDK_KEY_Left, GDK_KEY_Right, GDK_KEY_Up, GDK_KEY_Down, GDK_KEY_r, GDK_KEY_e, GDK_KEY_t,
    GDK_KEY_p, GDK_KEY_l, GDK_KEY_o, GDK_KEY_s, GDK_KEY_1, GDK_KEY_b, GDK_KEY_i, GDK_KEY_u, GDK_KEY_q, GDK_KEY_F5,
    GDK_KEY_Home, GDK_KEY_End,
};

static GdkModifierType random_state(void) {
    static const GdkModifierType MODS[] = {GDK_CONTROL_MASK, GDK_SHIFT_MASK, GDK_ALT_MASK};
    GdkModifierType st = 0;
    gint k = gtk_side_pick(10);
    if (k < 3) return 0;
    if (k < 6) return GDK_CONTROL_MASK;
    if (k == 6) return GDK_CONTROL_MASK | GDK_SHIFT_MASK;
    for (guint i = 0; i < G_N_ELEMENTS(MODS); i++) {
        if (gtk_side_pick(2) == 0) st |= MODS[i];
    }
    if (gtk_side_pick(6) == 0) st |= GDK_SUPER_MASK;
    return st;
}

static GtkEventController* key_controller(GtkWidget* root) {
    GListModel* list = gtk_widget_observe_controllers(root);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list) && found == NULL; i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) found = GTK_EVENT_CONTROLLER(c);
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

/* The GtkText widgets under w (the cells of a table) */
static void find_texts(GtkWidget* w, GtkWidget** out, gint* n) {
    if (GTK_IS_TEXT(w) && *n < 64) out[(*n)++] = w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) find_texts(c, out, n);
}

static void set_focus(PageSide* w, GString* s) {
    CanvasPage* p = w->page;
    CanvasItem* items[64];
    gint n = page_side_items(w, items, 64);
    gint k = gtk_side_pick(10);
    if (k <= 1 || n == 0) {
        g_string_append(s, "focus page");
        canvas_page_selection_clear(p);
        gtk_widget_grab_focus(p->surface);
        if (n > 0 && gtk_side_pick(3) == 0) {
            canvas_page_select_toggle(p, items[gtk_side_pick(n)]);
            gtk_widget_grab_focus(p->surface);
        }
    } else if (k <= 4) {
        gint j = gtk_side_pick(n);
        g_string_append_printf(s, "focus block %d", j);
        canvas_item_select(items[j]);
        for (gint m = gtk_side_pick(3); m > 0; m--) canvas_page_select_toggle(p, items[gtk_side_pick(n)]);
        canvas_item_select(items[j]);
        /* Toggled off above mostly: selected again */
        if (gtk_side_pick(4) != 0 && !canvas_page_is_selected(p, items[j])) canvas_page_select_toggle(p, items[j]);
        CanvasItem* it = items[j];
        if (it->points != NULL && it->points->len > 0 && gtk_side_pick(2) == 0) {
            it->active_point = gtk_side_pick((gint)it->points->len + 1) - 1;
            g_string_append_printf(s, " point %d", it->active_point);
        }
    } else if (k <= 7) {
        /* A text box or a table mostly: those typed in */
        gint typed[64], nt = 0;
        for (gint i = 0; i < n; i++) {
            if (items[i]->kind == CANVAS_BLOCK_TEXT || items[i]->kind == CANVAS_BLOCK_TABLE) typed[nt++] = i;
        }
        gint j = nt > 0 && gtk_side_pick(4) != 0 ? typed[gtk_side_pick(nt)] : gtk_side_pick(n);
        g_string_append_printf(s, "edit block %d", j);
        canvas_item_edit(items[j]);
        if (items[j]->kind == CANVAS_BLOCK_TABLE) {
            /* A cell typed in (edit only selects a table) */
            GtkWidget* cells[64];
            gint nc = 0;
            find_texts(items[j]->frame, cells, &nc);
            if (nc > 0) {
                gint c = gtk_side_pick(nc);
                g_string_append_printf(s, " cell %d", c);
                gtk_widget_grab_focus(cells[c]);
            }
        }
        GtkWidget* f = gtk_root_get_focus(GTK_ROOT(w->win));
        if (f != NULL && GTK_IS_TEXT_VIEW(f)) {
            GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(f));
            GtkTextIter at;
            gtk_text_buffer_get_iter_at_offset(b, &at, gtk_side_pick(gtk_text_buffer_get_char_count(b) + 1));
            gtk_text_buffer_place_cursor(b, &at);
        }
    } else if (k == 8) {
        g_string_append(s, "focus zoom button");
        gtk_widget_grab_focus(p->zoom_button);
    } else {
        g_string_append(s, "focus none");
        gtk_root_set_focus(GTK_ROOT(w->win), NULL);
    }
}

/* A random block copied (the selection cleared after) */
static void copy_blocks(PageSide* w) {
    CanvasPage* p = w->page;
    CanvasItem* items[64];
    gint n = page_side_items(w, items, 64);
    if (n > 0) {
        canvas_page_selection_clear(p);
        canvas_item_select(items[gtk_side_pick(n)]);
        canvas_clip_copy(p, FALSE);
        canvas_page_selection_clear(p);
        canvas_page_deselect(p);
    }
}

/* A random picture in the clipboard, with text or not */
static void picture_clipboard(GdkClipboard* clip, gboolean with_text) {
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 4 + gtk_side_pick(30), 4 + gtk_side_pick(30));
    gdk_pixbuf_fill(pb, 0x884422ff);
    GdkTexture* t = gdk_texture_new_for_pixbuf(pb);
    if (with_text) {
        GdkContentProvider* both[2] = {gdk_content_provider_new_typed(GDK_TYPE_TEXTURE, t),
                                       gdk_content_provider_new_typed(G_TYPE_STRING, "and text")};
        GdkContentProvider* u = gdk_content_provider_new_union(both, 2);
        gdk_clipboard_set_content(clip, u);
        g_object_unref(u);
    } else {
        gdk_clipboard_set_texture(clip, t);
    }
    g_object_unref(t);
    g_object_unref(pb);
}

static void set_clipboard(PageSide* w, GString* s) {
    GdkClipboard* clip = gtk_widget_get_clipboard(w->win);
    gint k = gtk_side_pick(8);
    if (k >= 5) return; /* as it was */
    g_string_append_printf(s, " clipboard %d", k);
    if (k == 0) {
        copy_blocks(w);
    } else if (k <= 2) {
        picture_clipboard(clip, k == 2);
    } else if (k == 3) {
        gdk_clipboard_set_text(clip, "typed");
    } else {
        gdk_clipboard_set_content(clip, NULL);
    }
}

/* The buttons under w: shown, pressed (the format bar's styles among
 * them) */
static void toggles(GtkWidget* w, GString* s) {
    if (GTK_IS_BUTTON(w)) {
        g_string_append_printf(s, "%d%d", gtk_widget_get_visible(w),
                               (gtk_widget_get_state_flags(w) & GTK_STATE_FLAG_CHECKED) != 0);
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) toggles(c, s);
}

static void extra_state(PageSide* w, GString* s) {
    GtkEventController* keys = key_controller(w->page->root);
    g_string_append_printf(s, "phase %d\n", keys != NULL ? (gint)gtk_event_controller_get_propagation_phase(keys) : -1);
    g_string_append(s, "toggles ");
    toggles(w->page->root, s);
    g_string_append_c(s, '\n');
    CanvasPage* p = w->page;
    GtkWidget* vw = canvas_viewport_get_widget(p->viewport);
    GdkCursor* cur = gtk_widget_get_cursor(vw);
    GdkCursor* scur = gtk_widget_get_cursor(p->surface);
    g_string_append_printf(s, "scale %.4f cursor %s/%s\n", canvas_viewport_get_scale(p->viewport),
                           cur != NULL ? gdk_cursor_get_name(cur) : "-", scur != NULL ? gdk_cursor_get_name(scur) : "-");
    GtkWidget* f = gtk_root_get_focus(GTK_ROOT(w->win));
    if (f != NULL && GTK_IS_TEXT_VIEW(f)) {
        GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(f));
        GtkTextIter a, e;
        gtk_text_buffer_get_selection_bounds(b, &a, &e);
        g_string_append_printf(s, "text cursor %d-%d\n", gtk_text_iter_get_offset(&a), gtk_text_iter_get_offset(&e));
    } else if (f != NULL && GTK_IS_TEXT(f)) {
        g_string_append_printf(s, "entry %s at %d\n", gtk_editable_get_text(GTK_EDITABLE(f)),
                               gtk_editable_get_position(GTK_EDITABLE(f)));
    }
    for (GtkWidget* c = gtk_widget_get_first_child(p->surface); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        CanvasItem* it = canvas_item_of(c);
        if (it != NULL) g_string_append_printf(s, " [%d pending %u point %d]", it->id, it->pending, it->active_point);
    }
    g_string_append_c(s, '\n');
}

/* The key pressed and its modifiers: a third of the time any key with
 * random modifiers, a third a shortcut with Ctrl and maybe Shift or Alt,
 * a third a key of what has the focus (a block's) with no modifier or one;
 * typing in a text or a cell, two thirds a key of the text */
static guint pick_key(PageSide* w, GString* s, GdkModifierType* st) {
    static const guint SHORTCUTS[] = {GDK_KEY_k, GDK_KEY_K, GDK_KEY_g, GDK_KEY_G, GDK_KEY_bracketright,
                                      GDK_KEY_braceright, GDK_KEY_bracketleft, GDK_KEY_braceleft, GDK_KEY_a,
                                      GDK_KEY_c, GDK_KEY_x, GDK_KEY_d, GDK_KEY_v, GDK_KEY_Return, GDK_KEY_KP_Enter,
                                      GDK_KEY_z, GDK_KEY_Z, GDK_KEY_y, GDK_KEY_Y, GDK_KEY_equal, GDK_KEY_minus,
                                      GDK_KEY_0};
    static const GdkModifierType SSTATES[] = {GDK_CONTROL_MASK, GDK_CONTROL_MASK,
                                              GDK_CONTROL_MASK | GDK_SHIFT_MASK, GDK_CONTROL_MASK | GDK_ALT_MASK,
                                              GDK_CONTROL_MASK | GDK_SHIFT_MASK | GDK_ALT_MASK};
    static const guint FOCUSED[] = {GDK_KEY_Left, GDK_KEY_Right, GDK_KEY_Up, GDK_KEY_Down, GDK_KEY_Delete,
                                    GDK_KEY_KP_Delete, GDK_KEY_BackSpace, GDK_KEY_Return, GDK_KEY_KP_Enter,
                                    GDK_KEY_Escape, GDK_KEY_Tab, GDK_KEY_ISO_Left_Tab, GDK_KEY_b, GDK_KEY_i,
                                    GDK_KEY_u, GDK_KEY_v, GDK_KEY_a, GDK_KEY_c, GDK_KEY_x, GDK_KEY_d, GDK_KEY_space};
    static const GdkModifierType FSTATES[] = {0, 0, GDK_SHIFT_MASK, GDK_SHIFT_MASK, GDK_CONTROL_MASK, GDK_ALT_MASK,
                                              GDK_CONTROL_MASK | GDK_ALT_MASK};
    static const guint TYPED[] = {GDK_KEY_Escape, GDK_KEY_Escape, GDK_KEY_Tab, GDK_KEY_Tab, GDK_KEY_ISO_Left_Tab,
                                  GDK_KEY_b, GDK_KEY_i, GDK_KEY_u, GDK_KEY_e, GDK_KEY_a, GDK_KEY_z, GDK_KEY_z,
                                  GDK_KEY_y, GDK_KEY_v, GDK_KEY_v, GDK_KEY_v};
    static const GdkModifierType TSTATES[] = {0, GDK_SHIFT_MASK, GDK_CONTROL_MASK, GDK_CONTROL_MASK,
                                              GDK_CONTROL_MASK, GDK_ALT_MASK, GDK_CONTROL_MASK | GDK_SHIFT_MASK};
    GtkWidget* fw = gtk_root_get_focus(GTK_ROOT(w->win));
    gboolean typing = fw != NULL && (GTK_IS_TEXT_VIEW(fw) || GTK_IS_TEXT(fw));
    gint k = gtk_side_pick(3);
    if (typing && k == 1) k = 2;
    if (k == 0) {
        *st = random_state();
        return gtk_side_pick(12) == 0 ? (guint)(GDK_KEY_space + gtk_side_pick(95)) : KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
    }
    if (k == 1) {
        *st = SSTATES[gtk_side_pick(G_N_ELEMENTS(SSTATES))];
        return SHORTCUTS[gtk_side_pick(G_N_ELEMENTS(SHORTCUTS))];
    }
    GdkClipboard* clip = gtk_widget_get_clipboard(w->win);
    guint keyval;
    if (typing) {
        keyval = TYPED[gtk_side_pick(G_N_ELEMENTS(TYPED))];
        *st = TSTATES[gtk_side_pick(G_N_ELEMENTS(TSTATES))];
        if (keyval == GDK_KEY_Tab || keyval == GDK_KEY_ISO_Left_Tab || keyval == GDK_KEY_Escape) {
            static const GdkModifierType TAB[] = {0, GDK_SHIFT_MASK, GDK_ALT_MASK, GDK_CONTROL_MASK};
            *st = TAB[gtk_side_pick(G_N_ELEMENTS(TAB))];
        }
        if (keyval == GDK_KEY_v && gtk_side_pick(2) == 0) {
            /* Blocks, or a picture alone */
            gboolean blocks = gtk_side_pick(2) == 0;
            g_string_append(s, blocks ? " blocks copied" : " a picture alone");
            if (blocks) {
                copy_blocks(w);
            } else {
                picture_clipboard(clip, FALSE);
            }
            gtk_widget_grab_focus(fw);
            gtk_side_wait(w->win, 20);
        }
    } else {
        keyval = FOCUSED[gtk_side_pick(G_N_ELEMENTS(FOCUSED))];
        *st = FSTATES[gtk_side_pick(G_N_ELEMENTS(FSTATES))];
        if (keyval == GDK_KEY_v && gtk_side_pick(2) == 0) {
            g_string_append(s, " a picture and text");
            *st = GDK_CONTROL_MASK;
            picture_clipboard(clip, TRUE);
            gtk_side_wait(w->win, 20);
        }
    }
    return keyval;
}

/* The tour: keys on what they act on, four a round in turn (focus: 'P'
 * the page, 'B' a block alone selected, 'G' a block and another one
 * selected, 'U' a block focused and nothing selected, 'L' a line selected
 * with a point active, 'T' a text box typed in, 'C' a table cell typed in;
 * clipboard: 'b' blocks, 'p' a picture alone, 'q' a picture and text, '-'
 * as it is) */
typedef struct {
    gchar focus;
    gchar clip;
    guint keyval;
    GdkModifierType state;
} TourStep;

#define C_ GDK_CONTROL_MASK
#define S_ GDK_SHIFT_MASK
#define A_ GDK_ALT_MASK
static const TourStep TOUR[] = {
    {'B', '-', GDK_KEY_Left, 0},
    {'B', '-', GDK_KEY_Right, S_},
    {'B', '-', GDK_KEY_Up, 0},
    {'B', '-', GDK_KEY_Down, S_},
    {'B', '-', GDK_KEY_Left, S_},
    {'B', '-', GDK_KEY_Right, 0},
    {'B', '-', GDK_KEY_Up, S_},
    {'B', '-', GDK_KEY_Down, 0},
    {'U', '-', GDK_KEY_x, C_},
    {'U', '-', GDK_KEY_c, C_},
    {'B', '-', GDK_KEY_Up, A_},
    {'B', '-', GDK_KEY_Delete, 0},
    {'B', '-', GDK_KEY_KP_Delete, 0},
    {'B', '-', GDK_KEY_BackSpace, 0},
    {'L', '-', GDK_KEY_Delete, 0},
    {'L', '-', GDK_KEY_BackSpace, 0},
    {'B', '-', GDK_KEY_Return, 0},
    {'B', '-', GDK_KEY_KP_Enter, 0},
    {'B', '-', GDK_KEY_Escape, 0},
    {'B', '-', GDK_KEY_Tab, 0},
    {'B', '-', GDK_KEY_ISO_Left_Tab, S_},
    {'B', '-', GDK_KEY_space, 0},
    {'B', '-', GDK_KEY_o, 0},
    {'B', '-', GDK_KEY_c, C_},
    {'B', '-', GDK_KEY_x, C_},
    {'B', '-', GDK_KEY_d, C_},
    {'B', 'q', GDK_KEY_v, C_},
    {'B', 'b', GDK_KEY_v, C_},
    {'G', '-', GDK_KEY_g, C_},
    {'G', '-', GDK_KEY_G, C_ | S_},
    {'B', '-', GDK_KEY_g, C_ | A_},
    {'B', '-', GDK_KEY_K, C_ | S_},
    {'B', '-', GDK_KEY_k, C_},
    {'B', '-', GDK_KEY_bracketright, C_},
    {'B', '-', GDK_KEY_braceright, C_ | S_},
    {'B', '-', GDK_KEY_bracketleft, C_},
    {'B', '-', GDK_KEY_braceleft, C_ | S_},
    {'B', '-', GDK_KEY_a, C_ | A_},
    {'B', '-', GDK_KEY_d, C_ | A_},
    {'T', '-', GDK_KEY_Escape, 0},
    {'T', '-', GDK_KEY_Escape, C_},
    {'T', '-', GDK_KEY_Escape, A_},
    {'T', '-', GDK_KEY_Tab, 0},
    {'T', '-', GDK_KEY_Tab, A_},
    {'T', '-', GDK_KEY_Tab, C_},
    {'T', '-', GDK_KEY_ISO_Left_Tab, S_},
    {'T', '-', GDK_KEY_b, C_},
    {'T', '-', GDK_KEY_i, C_},
    {'T', '-', GDK_KEY_z, C_},
    {'T', '-', GDK_KEY_a, C_},
    {'T', '-', GDK_KEY_r, 0},
    {'T', 'b', GDK_KEY_v, C_},
    {'T', 'p', GDK_KEY_v, C_},
    {'T', 'q', GDK_KEY_v, C_},
    {'C', '-', GDK_KEY_z, C_},
    {'C', '-', GDK_KEY_Escape, 0},
    {'C', '-', GDK_KEY_Escape, S_},
    {'C', 'b', GDK_KEY_v, C_},
    {'P', '-', GDK_KEY_a, C_},
    {'P', '-', GDK_KEY_a, C_ | A_},
    {'P', '-', GDK_KEY_Return, C_},
    {'P', '-', GDK_KEY_KP_Enter, C_},
    {'P', '-', GDK_KEY_z, C_},
    {'P', '-', GDK_KEY_Z, C_ | S_},
    {'P', '-', GDK_KEY_y, C_},
    {'P', '-', GDK_KEY_Y, C_ | S_},
    {'P', '-', GDK_KEY_K, C_ | S_},
    {'P', '-', GDK_KEY_space, 0},
    {'P', '-', GDK_KEY_space, S_},
    {'P', '-', GDK_KEY_r, 0},
    {'P', '-', GDK_KEY_Escape, 0},
    {'P', 'p', GDK_KEY_v, C_},
    {'P', 'b', GDK_KEY_v, C_},
};
#undef C_
#undef S_
#undef A_

/* The focus and the clipboard of a step of the tour; the key in *keyval,
 * *st */
static void tour_step(PageSide* w, GString* s, guint idx, guint* keyval, GdkModifierType* st) {
    const TourStep* t = &TOUR[idx % G_N_ELEMENTS(TOUR)];
    CanvasPage* p = w->page;
    CanvasItem* items[64];
    gint n = page_side_items(w, items, 64);
    GdkClipboard* clip = gtk_widget_get_clipboard(w->win);
    g_string_append_printf(s, "tour %u %c %c", idx % (guint)G_N_ELEMENTS(TOUR), t->focus, t->clip);
    /* A picture pasted at the pointer when it is over the page */
    if (t->clip == 'p' || t->clip == 'q') {
        p->pointer_in = TRUE;
        p->pointer_x = 10 + gtk_side_pick(300);
        p->pointer_y = 10 + gtk_side_pick(300);
    }
    if (t->clip == 'b') copy_blocks(w);
    else if (t->clip == 'p' || t->clip == 'q') picture_clipboard(clip, t->clip == 'q');
    /* The blocks of the kind wanted, unlocked */
    CanvasItem* fit[64];
    gint nf = 0;
    for (gint i = 0; i < n; i++) {
        CanvasItem* it = items[i];
        gboolean ok = !it->locked;
        if (t->focus == 'L') ok = ok && it->points != NULL && it->points->len > 2;
        if (t->focus == 'T') ok = it->kind == CANVAS_BLOCK_TEXT;
        if (t->focus == 'C') ok = it->kind == CANVAS_BLOCK_TABLE;
        if (ok) fit[nf++] = it;
    }
    /* None: one made */
    if (nf == 0 && t->focus == 'T') fit[nf++] = canvas_page_new_text_box(p, 40, 40, "made");
    if (nf == 0 && t->focus == 'C') fit[nf++] = canvas_page_new_table(p, 40, 40, 2, 2);
    if (nf > 0 && fit[0] == NULL) nf = 0;
    canvas_page_selection_clear(p);
    gtk_widget_grab_focus(p->surface);
    if (t->focus != 'P' && nf > 0) {
        CanvasItem* it = fit[gtk_side_pick(nf)];
        g_string_append_printf(s, " block %d", it->id);
        canvas_item_select(it);
        if (!canvas_page_is_selected(p, it)) canvas_page_select_toggle(p, it);
        if (t->focus == 'L') it->active_point = 1 + gtk_side_pick((gint)it->points->len - 2);
        if (t->focus == 'T') canvas_item_edit(it);
        if (t->focus == 'U') canvas_page_selection_clear(p);
        if (t->focus == 'G' && n > 1) {
            CanvasItem* other = items[gtk_side_pick(n)];
            if (other == it) other = items[0] != it ? items[0] : items[1];
            canvas_page_select_toggle(p, other);
            canvas_item_select(it);
        }
        if (t->focus == 'C') {
            GtkWidget* cells[64];
            gint nc = 0;
            find_texts(it->frame, cells, &nc);
            if (nc > 0) gtk_widget_grab_focus(cells[gtk_side_pick(nc)]);
        }
    } else if (t->focus == 'P' && n > 0 && gtk_side_pick(2) == 0) {
        canvas_page_select_toggle(p, items[gtk_side_pick(n)]);
        gtk_widget_grab_focus(p->surface);
    }
    gtk_side_wait(w->win, 20);
    *keyval = t->keyval;
    *st = t->state;
}

static void run(guint rounds) {
    GString* s = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        if (round == 0) {
            /* zoom_step of every key and a few states */
            static const GdkModifierType STATES[] = {0,
                                                     GDK_CONTROL_MASK,
                                                     GDK_CONTROL_MASK | GDK_SHIFT_MASK,
                                                     GDK_CONTROL_MASK | GDK_ALT_MASK,
                                                     GDK_ALT_MASK,
                                                     GDK_SHIFT_MASK,
                                                     GDK_CONTROL_MASK | GDK_SUPER_MASK};
            for (guint i = 0; i < G_N_ELEMENTS(KEYS); i++) {
                for (guint j = 0; j < G_N_ELEMENTS(STATES); j++) {
                    g_string_append_printf(s, " %d", CALL(canvas_keys_zoom_step)(KEYS[i], STATES[j]));
                }
            }
            page_side_record("zoom steps", s->str);
            g_string_truncate(s, 0);
        }
        PageSide w;
        page_side_open(&w, round, 1 + gtk_side_pick(7));
        if (w.page == NULL) {
            page_side_record("open", "no page");
            page_side_close(&w);
            continue;
        }
        page_side_remove_controllers(w.page->root, page_side_n_controllers(w.page->root) - 1, 1);
        CALL(canvas_keys_attach)(w.page, w.page->root);
        GtkEventController* keys = key_controller(w.page->root);
        gint steps = 6 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            CanvasPage* p = w.page;
            gboolean touring = i < 4;
            if (!touring) {
                set_focus(&w, s);
                set_clipboard(&w, s);
            }
            if (gtk_side_pick(4) == 0) {
                p->pointer_in = TRUE;
                p->pointer_x = gtk_side_pick(500);
                p->pointer_y = gtk_side_pick(400);
            } else {
                p->pointer_in = FALSE;
            }
            gchar* saved_dir = NULL;
            if (gtk_side_pick(16) == 0) {
                saved_dir = p->dir;
                p->dir = NULL;
                g_string_append(s, " (no note)");
            }
            gtk_side_wait(w.win, 20);
            GdkModifierType st = 0;
            guint keyval;
            if (touring) tour_step(&w, s, round * 4 + (guint)i, &keyval, &st);
            else keyval = pick_key(&w, s, &st);
            gboolean ret = FALSE;
            g_signal_emit_by_name(keys, "key-pressed", keyval, 0, st, &ret);
            g_string_append_printf(s, "\nkey %s state %#x -> %d zoom step %d\n", gdk_keyval_name(keyval), st, ret,
                                   CALL(canvas_keys_zoom_step)(keyval, st));
            if (gtk_side_pick(3) != 0) {
                guint rel = gtk_side_pick(3) == 0 ? keyval : gtk_side_pick(2) == 0 ? GDK_KEY_a : GDK_KEY_space;
                g_signal_emit_by_name(keys, "key-released", rel, 0, st);
                g_string_append_printf(s, "released %s\n", gdk_keyval_name(rel));
            }
            if (saved_dir != NULL) p->dir = saved_dir;
            gtk_side_wait(w.win, 60);
            /* The save the page put off (C on both sides) done now, not
             * when its timer happens to fire */
            if (p->save_source != 0) canvas_page_save_now(p);
            page_side_state(&w, s);
            extra_state(&w, s);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            page_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        page_side_close(&w);
    }
    g_string_free(s, TRUE);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_keys", run);
}
