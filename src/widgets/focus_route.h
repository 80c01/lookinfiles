#ifndef FOCUS_ROUTE_H
#define FOCUS_ROUTE_H

/* Where the keyboard focus is (explorer, preview, another notebook page,
 * editor tab), so that every key handler routes a key the same way; tab
 * switching that always lands the focus in the new page; the navigation keys
 * of the global mode in list pages (Git, References). */
#include "core/app_types.h"
#include "explorer/nav_keys.h"

typedef enum {
    FOCUS_AREA_NONE = 0, /* no focus, or another panel (terminal, help, bars) */
    FOCUS_AREA_EXPLORER, /* the explorer list */
    FOCUS_AREA_PREVIEW,  /* the Preview page */
    FOCUS_AREA_PAGE,     /* another page of the preview notebook (Git, References) */
    FOCUS_AREA_EDITOR    /* an editor tab (its view, command line, minibuffer...) */
} FocusArea;

typedef struct {
    FocusArea area;
    GtkWidget* focus;      /* the focused widget, or NULL */
    GtkNotebook* notebook; /* PREVIEW, PAGE, EDITOR: the notebook of the page */
    GtkWidget* page;       /* its page */
    EditorTab* tab;        /* EDITOR: the tab */
    gboolean nav_keys;     /* the focused widget takes the navigation keys of the
                            * global mode (explorer list, preview text, list pages) */
} FocusInfo;

/* A focused notebook (its tab bar) counts as its current page */
void focus_route_get(AppData* app, FocusInfo* info);

/* The editor tab shown in page, or NULL */
EditorTab* focus_route_page_tab(AppData* app, GtkWidget* page);

/* Focus the main widget of a notebook page: the editor view, the preview
 * text, the list of a list page */
void focus_route_focus_page(AppData* app, GtkWidget* page);

/* Next (step 1) / previous (-1) visible page of nb, wrapping around; with
 * focus, the focus goes into the new page. FALSE when there is no other page. */
gboolean focus_route_step_tab(AppData* app, GtkNotebook* nb, gint step, gboolean focus);

/* The widget takes the navigation keys of the global mode (FocusInfo.nav_keys) */
void focus_route_mark_nav(GtkWidget* widget);

/* The widget gets the focus when its page is focused, without taking the
 * navigation keys (a web page) */
void focus_route_mark_focus(GtkWidget* widget);

/* The focus moved (notify::focus-widget): drop the explorer / viewer prefix
 * key, and move the focus from a notebook's tab bar into its current page */
void focus_route_focus_changed(AppData* app);

/* Before closing page (an editor tab, a list page) that holds the focus: the
 * pane focused before it (new reference), else NULL */
GtkWidget* focus_route_return_target(AppData* app, GtkWidget* page);

/* After closing the page closed: focus target (from
 * focus_route_return_target(), released here), or when it is gone the most
 * recent pane still shown. A NULL target does nothing. */
void focus_route_return(AppData* app, GtkWidget* target, GtkWidget* closed);

/* While held (calls nest), focus changes are not recorded as panes to return
 * to: a tab moving between notebooks passes the focus through other pages */
void focus_route_hold_history(AppData* app, gboolean hold);

/* Show the Preview page in front and focus it; Escape there
 * (focus_route_preview_back()) gives the focus back to from, until the focus
 * leaves the Preview page */
void focus_route_preview_from(AppData* app, GtkWidget* from);

/* Escape in the Preview page: the focus back to the widget given to
 * focus_route_preview_from(). FALSE when there is none (or it is gone). */
gboolean focus_route_preview_back(AppData* app);

/* A panel or tab key typed in widget (a list page, a tagbar):
 * NAV_PANEL_NEXT / _PREV, NAV_TAB_CLOSE, NAV_TAB_NEXT / _PREV (the tabs of
 * the notebook holding widget); other actions do nothing */
void focus_route_panel_action(AppData* app, GtkWidget* widget, NavAction action);

/* The panel and tab keys of the global mode (gt / gT, Vim Ctrl+W w,
 * Notepad Ctrl+Tab...) in every page of notebook that is not an editor tab,
 * the preview or a terminal (FOCUS_AREA_PAGE), whatever has the focus there.
 * In the bubble phase: what the page handles itself (its lists with
 * focus_route_attach_list(), the text of its fields) comes first. Every
 * notebook of the preview and editor panels gets it: a new kind of page needs
 * no wiring for these keys. */
void focus_route_attach_notebook(AppData* app, GtkWidget* notebook);

/* Navigation keys of the global mode in a list page: next / previous row,
 * first / last, page down / up, center / top / bottom, panel and tab keys */
void focus_route_attach_list(AppData* app, GtkWidget* list, GtkSingleSelection* selection);

/* The search key of the global mode (Ctrl+F, /, C-s) in that list (a
 * GtkColumnView or GtkListView over a GtkSingleSelection) focuses entry (an
 * editable: its filter field); NULL: no field. In entry, Enter or Down go
 * back to the list (on its first row when none is selected), Escape (Emacs:
 * also C-g) empties it, then goes back to the list. When the list comes on
 * screen with the focus in its empty field (put there by GtkNotebook), the
 * focus goes to the list. */
void focus_route_list_search(AppData* app, GtkWidget* list, GtkWidget* entry);

#endif /* FOCUS_ROUTE_H */
