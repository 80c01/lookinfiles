/* The Emacs M-x commands of code navigation (see editor_mx.h) */
#include "editor/editor_mx.h"
#include "code/code_actions.h"
#include "code/code_goto.h"
#include "code/code_problems.h"
#include "code/code_rename.h"
#include "editor/editor_modes.h"
#include "editor/editor_tagbar.h"

static const gchar* const CODE_COMMANDS[] = {
    "imenu-list", "imenu-list-smart-toggle", "flymake-show-buffer-diagnostics", "lsp-rename",
    "lsp-format-buffer", "lsp-format-region", "lsp-execute-code-action", "lsp-find-implementation",
    "lsp-find-type-definition", NULL,
};

gboolean editor_mx_is_code(const gchar* cmd) {
    return cmd != NULL && g_strv_contains(CODE_COMMANDS, cmd);
}

void editor_mx_run_code(EditorTab* tab, const gchar* cmd) {
    if (tab == NULL || cmd == NULL) return;
    AppData* app = tab->app;
    if (g_str_has_prefix(cmd, "imenu-list")) {
        editor_tagbar_toggle(app, tab, editor_mode_message); /* the tagbar */
    } else if (g_str_has_prefix(cmd, "flymake-")) {
        code_problems_show(app, tab);
    } else if (g_str_equal(cmd, "lsp-rename")) {
        code_rename_start(app, tab, editor_mode_message);
    } else if (g_str_has_prefix(cmd, "lsp-format-")) {
        code_actions_format(app, tab, g_str_equal(cmd, "lsp-format-buffer"), editor_mode_message);
    } else if (g_str_equal(cmd, "lsp-execute-code-action")) {
        code_actions_show(app, tab, editor_mode_message);
    } else if (g_str_has_prefix(cmd, "lsp-find-")) {
        code_goto_implementation(app, tab, g_str_equal(cmd, "lsp-find-type-definition"), editor_mode_message);
    }
}
