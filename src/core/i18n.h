#ifndef I18N_H
#define I18N_H

#include <glib.h>

/* Translations of the user-visible strings (gettext, catalogs in po/).
 *
 * Mark a string shown to the user with _("...") where it is used, N_("...")
 * in a static table (translate it with _() when shown), C_("context", "...")
 * when the same English word needs two translations, and ngettext() for
 * counts. Identifiers, config keys, file names and key names stay untranslated. */

#define GETTEXT_PACKAGE "lookinfiles"
#include <glib/gi18n.h>

/* i18n_init() and the catalog directory are Rust (core/i18n.rs). */

#endif
