#ifndef DEBUG_SESSION_H
#define DEBUG_SESSION_H

/* The debugger (docs/debugger.md): one debug session at a time, through a
 * Debug Adapter Protocol adapter (debug_launch, dap_client), and the
 * breakpoints of the files (in the mark column of the editor gutters, they
 * follow the edits). The Debug tab (debug_tab) shows the session.
 *
 * Keys, in editor tabs and in the Debug tab: F5 start (the program of the
 * tab's file, asked for a compiled language) or continue, Shift+F5 stop,
 * Ctrl+Shift+F5 restart, F6 pause, F9 toggle a breakpoint on the cursor's
 * line, F10 step over, F11 step into, Shift+F11 step out. */
#include "core/app_types.h"

/* Set the gutter's mark functions and the Debug tab's actions (once) */
void debug_init(AppData* app);
/* End the session, free the breakpoints (application exit) */
void debug_free(AppData* app);

/* The keys above; TRUE when taken */
gboolean debug_handle_key(AppData* app, EditorTab* tab, guint keyval, GdkModifierType state);

/* Start debugging the program of tab's file, or continue when paused */
void debug_start_or_continue(AppData* app, EditorTab* tab);
void debug_stop(AppData* app);
/* Toggle a breakpoint on the cursor's line of tab */
void debug_toggle_breakpoint(AppData* app, EditorTab* tab);
/* Whether a session runs */
gboolean debug_active(AppData* app);

#endif /* DEBUG_SESSION_H */
