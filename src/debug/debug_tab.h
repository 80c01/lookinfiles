#ifndef DEBUG_TAB_H
#define DEBUG_TAB_H

/* The Debug tab of the preview notebook (docs/debugger.md): the state of
 * the session and its buttons (continue, pause, steps, restart, stop), the
 * call stack, the variables of the selected frame (a tree whose children
 * are read when unfolded) and the console (the program's output, the
 * adapter's messages, and an expression evaluated on Enter). What the
 * buttons do is given by the session (debug_tab_set_actions()). */
#include "core/app_types.h"

typedef enum {
    DEBUG_ACT_CONTINUE,
    DEBUG_ACT_PAUSE,
    DEBUG_ACT_STEP_OVER,
    DEBUG_ACT_STEP_INTO,
    DEBUG_ACT_STEP_OUT,
    DEBUG_ACT_RESTART,
    DEBUG_ACT_STOP
} DebugAction;

typedef struct {
    void (*act)(AppData* app, DebugAction action);
    /* A frame of the call stack chosen (its index) */
    void (*select_frame)(AppData* app, guint index);
    /* Read the children of reference into store (DebugVar items) */
    void (*fetch)(AppData* app, gint64 reference, GListStore* store);
    /* Evaluate an expression typed in the console */
    void (*evaluate)(AppData* app, const gchar* expression);
} DebugTabActions;

void debug_tab_set_actions(const DebugTabActions* actions);

/* A variable (or a scope) of the tree */
#define DEBUG_TYPE_VAR (debug_var_get_type())
G_DECLARE_FINAL_TYPE(DebugVar, debug_var, DEBUG, VAR, GObject)
DebugVar* debug_var_new(const gchar* name, const gchar* value, const gchar* type, gint64 reference);
/* A scope unfolded when shown (not the expensive ones, such as registers) */
void debug_var_set_unfold(DebugVar* var, gboolean unfold);

typedef enum {
    DEBUG_STATE_IDLE,     /* no session */
    DEBUG_STATE_STARTING,
    DEBUG_STATE_RUNNING,
    DEBUG_STATE_STOPPED
} DebugState;

typedef enum {
    DEBUG_OUT_PROGRAM,  /* the program's output */
    DEBUG_OUT_ERROR,    /* its errors, the adapter's errors */
    DEBUG_OUT_INFO,     /* the session's own messages */
    DEBUG_OUT_RESULT    /* an evaluation */
} DebugOutKind;

/* Show the tab (made when missing), in front when front */
void debug_tab_show(AppData* app, gboolean front);
/* The state, and the text after it ("main.c:12, breakpoint") */
void debug_tab_set_state(AppData* app, DebugState state, const gchar* text);
/* Empty the console, the frames and the variables (a new session) */
void debug_tab_clear(AppData* app);
void debug_tab_append(AppData* app, const gchar* text, DebugOutKind kind);
/* The call stack ("name  file:line" each; NULL: none), selected */
void debug_tab_set_frames(AppData* app, const gchar* const* frames, guint selected);
/* The scopes of the selected frame (DebugVar items, taken; NULL: none) */
void debug_tab_set_scopes(AppData* app, GListStore* scopes);
/* Whether the tab holds the keyboard focus */
gboolean debug_tab_has_focus(AppData* app);
/* Close the tab (Ctrl+W or its cross) */
void debug_tab_close(AppData* app);
/* Close the tab when it is the one shown (Ctrl+W); FALSE otherwise */
gboolean debug_tab_close_shown(AppData* app);

#endif /* DEBUG_TAB_H */
