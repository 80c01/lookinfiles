#ifndef DEBUG_CONFIG_VIEW_H
#define DEBUG_CONFIG_VIEW_H

/* The Configuration section of the Debug tab (docs/debugger.md): the debug
 * configuration (debug_config) of the project of the current editor tab,
 * shown and changed in place: program or script, Python module,
 * arguments, folder, environment, Python, stop at entry, build first,
 * just my code (the fields of the file's kind only). A change is kept at
 * once (the next F5 takes it) and written to debug.ini shortly after. */
#include "core/app_types.h"
#include "debug/debug_config.h"

/* The store the sections show (the session's; NULL at exit) */
void debug_config_view_set_store(DebugConfigStore* store);

/* A section, folded */
GtkWidget* debug_config_view_new(AppData* app);

/* Show the configuration of the current editor tab's project again (the
 * section also does it when it is shown or unfolded) */
void debug_config_view_refresh(GtkWidget* view);

#endif /* DEBUG_CONFIG_VIEW_H */
