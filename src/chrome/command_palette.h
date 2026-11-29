#ifndef COMMAND_PALETTE_H
#define COMMAND_PALETTE_H

/* The command palette (Ctrl+Shift+P, as in VS Code): an AppDialog listing
 * the commands of the application and of the current editor tab with their
 * keys, filtered as you type (fuzzy_match), the last ones run first; Enter
 * runs the one selected. */
#include "core/app_types.h"

void command_palette_show(AppData* app);

#endif /* COMMAND_PALETTE_H */
