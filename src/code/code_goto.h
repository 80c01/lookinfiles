#ifndef CODE_GOTO_H
#define CODE_GOTO_H

/* Go to the implementations or the type definition of the identifier at
 * the cursor (docs/code-nav.md): textDocument/implementation and
 * textDocument/typeDefinition, language servers only. One answer is
 * jumped to (remembered in the history, like a definition); several
 * implementations are listed in the References tab. */
#include "core/app_types.h"
#include "code/code_nav.h"

/* The implementations (type_definition: the type's definition) of the
 * identifier at the cursor of tab. FALSE (and a message) when the tab is
 * not code; TRUE otherwise, with a message when there is no identifier or
 * no server to ask. */
gboolean code_goto_implementation(AppData* app, EditorTab* tab, gboolean type_definition,
                                  CodeNavMessageFunc message);

#endif /* CODE_GOTO_H */
