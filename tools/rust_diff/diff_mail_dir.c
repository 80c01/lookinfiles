/* Differential test of mail_dir (tools/rust_difftest.sh src/mail/mail_dir.c):
 * the old C (c_*) and the Rust preview the same random mail folders.
 *
 * Each round writes a folder: Maildir (cur/ and new/, names with ":2,",
 * ";2," or "!2," flags in any order or none, starting with a time, a huge
 * number or a letter; hidden files, sub-folders, links to files and
 * dangling ones, unreadable files; Maildir++ ".Sub" folders and a ".file"
 * that is not one), MH (numbered files and others, .mh_sequences with
 * unseen ranges, open ranges, letters, CR and vertical tabs, a dangling
 * link instead), a folder with cur/ only, or nothing. Messages: From,
 * Subject, Date readable, unreadable or missing, CRLF headers, a NUL byte,
 * a header block over 64 KiB, empty files; modification times random or
 * equal. Compared: mail_dir_kind() and mail_dir_preview() (the whole
 * PreviewDoc) for max_messages 0 to 30, cancelled after 0 to 9 checks
 * (g_cancellable_is_cancelled replaced with -Wl,--wrap) or not; NULL path.
 *
 * usage: run <rounds> <seed> <work dir>, with
 * EXTRA_LDFLAGS="-Wl,--wrap=g_cancellable_is_cancelled" */
#include "mail/mail_dir.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <utime.h>

MailDirKind c_mail_dir_kind(const gchar* path);
PreviewDoc* c_mail_dir_preview(const gchar* path, const gchar* name, guint max_messages, GCancellable* cancellable);

static GRand* rnd;
static gint failures;
static glong checks;
static gint cancel_after = -1;
static gint cancel_calls;

static gint pick(gint n) {
    return n <= 1 ? 0 : g_rand_int_range(rnd, 0, n);
}

gboolean __real_g_cancellable_is_cancelled(GCancellable* cancellable);
gboolean __wrap_g_cancellable_is_cancelled(GCancellable* cancellable);
gboolean __wrap_g_cancellable_is_cancelled(GCancellable* cancellable) {
    if (cancel_after < 0) return __real_g_cancellable_is_cancelled(cancellable);
    return cancel_calls++ >= cancel_after;
}

static void same(const gchar* what, gint round, gchar* c, gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0 && failures++ < 10) {
        fprintf(stderr, "DIFF %s (round %d)\n--- C:\n%.3000s\n--- Rust:\n%.3000s\n", what, round, c ? c : "(NULL)",
                r ? r : "(NULL)");
    }
    g_free(c);
    g_free(r);
}

static gchar* dump_doc(PreviewDoc* d) {
    if (d == NULL) return NULL;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "format %d mono %d wrap %d label %d\n", d->format, d->monospace, d->wrap, d->label_width);
    g_string_append_len(s, d->text->str, (gssize)d->text->len);
    for (guint i = 0; i < d->spans->len; i++) {
        PreviewSpan* sp = &g_array_index(d->spans, PreviewSpan, i);
        g_string_append_printf(s, " [%d-%d %d %s]", sp->start, sp->end, sp->style, sp->arg ? sp->arg : "-");
    }
    preview_doc_free(d);
    return g_string_free(s, FALSE);
}

static void sh(const gchar* script) {
    gchar* argv[] = { "sh", "-c", (gchar*)script, NULL };
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL, NULL,
                 NULL, NULL, NULL, NULL, NULL);
}

static gint64 base_time;

/* A random message file at path */
static void write_message(const gchar* path) {
    GString* s = g_string_new(NULL);
    const gchar* nl = pick(4) == 0 ? "\r\n" : "\n";
    switch (pick(12)) {
    case 0: break; /* empty */
    case 1: g_string_append(s, "no headers at all, just text"); break;
    default:
        if (pick(4) != 0) g_string_append_printf(s, "From: %s%s", pick(2) ? "Ann <a@x>" : "=?utf-8?q?J=C3=B6?= <j@x>", nl);
        if (pick(4) != 0) {
            static const gchar* const SUBJ[] = { "Hello", "", "R\xc3\xa9union | tab\there", "=?utf-8?b?w6k=?=",
                                                 "a very long subject that goes past the forty columns of a table cell" };
            g_string_append_printf(s, "Subject: %s%s", SUBJ[pick(G_N_ELEMENTS(SUBJ))], nl);
        }
        if (pick(3) != 0) {
            static const gchar* const DATES[] = { "Tue, 3 Mar 2026 10:00:00 +0200", "Wed, 4 Mar 2026 10:00:00 +0200",
                                                  "garbage", "Thu, 1 Jan 1970 00:00:00 +0000",
                                                  "Mon, 2 Mar 2026 10:00:00 +0200" };
            g_string_append_printf(s, "Date: %s%s", DATES[pick(G_N_ELEMENTS(DATES))], nl);
        }
        if (pick(20) == 0) g_string_append_c(s, '\0');
        if (pick(25) == 0) {
            g_string_append(s, "X-Big: ");
            for (gint i = 0; i < 70000; i++) g_string_append_c(s, 'y');
            g_string_append(s, nl);
            g_string_append(s, "Subject: after the limit\n");
        }
        g_string_append(s, nl);
        g_string_append_printf(s, "Body%sFrom: not a header%s", nl, nl);
    }
    g_file_set_contents(path, s->str, (gssize)s->len, NULL);
    g_string_free(s, TRUE);
    struct utimbuf t;
    t.actime = t.modtime = (time_t)(base_time + (pick(3) == 0 ? 0 : pick(100000) - 500));
    utime(path, &t);
}

static const gchar* const FLAGS[] = { "", "S", "RS", "FS", "F", "R", "SRF", "T", "s" };

static void maildir_files(const gchar* dir, gint n) {
    for (gint i = 0; i < n; i++) {
        gchar* name;
        switch (pick(10)) {
        case 0: name = g_strdup_printf("msg%d.host", i); break;
        case 1: name = g_strdup_printf("99999999999999999999%d.x:2,%s", i, FLAGS[pick(G_N_ELEMENTS(FLAGS))]); break;
        case 2: name = g_strdup_printf("%d.x;2,%s", 1700000000 + pick(1000), FLAGS[pick(G_N_ELEMENTS(FLAGS))]); break;
        case 3: name = g_strdup_printf("%d.x!2,%s", 1700000000 + pick(1000), FLAGS[pick(G_N_ELEMENTS(FLAGS))]); break;
        case 4: name = g_strdup_printf("0.x%d:2,S", i); break;
        default:
            name = g_strdup_printf("%d.M%dP%d.host:2,%s", 1700000000 + pick(5) * 1000, i, pick(100),
                                   FLAGS[pick(G_N_ELEMENTS(FLAGS))]);
        }
        gchar* path = g_build_filename(dir, name, NULL);
        write_message(path);
        if (pick(20) == 0) g_chmod(path, 0);
        g_free(path);
        g_free(name);
    }
    gchar* odd = NULL;
    switch (pick(6)) {
    case 0: odd = g_strdup_printf("mkdir -p '%s/subdir'", dir); break;
    case 1: odd = g_strdup_printf("echo x > '%s/.hidden'", dir); break;
    case 2: odd = g_strdup_printf("ln -s nowhere '%s/1700000000.dangling:2,S'", dir); break;
    case 3: odd = g_strdup_printf("cd '%s' && f=$(ls | head -1) && [ -n \"$f\" ] && ln -s \"$f\" 1800000000.link", dir); break;
    default: break;
    }
    if (odd != NULL) sh(odd);
    g_free(odd);
}

static void make_folder(const gchar* root) {
    gchar* clean = g_strdup_printf("chmod -R u+rwx '%s' 2>/dev/null; rm -rf '%s'; mkdir -p '%s'", root, root, root);
    sh(clean);
    g_free(clean);
    gint kind = pick(7);
    if (kind <= 3) { /* Maildir */
        gchar* cur = g_build_filename(root, "cur", NULL);
        gchar* nw = g_build_filename(root, "new", NULL);
        g_mkdir(cur, 0755);
        g_mkdir(nw, 0755);
        maildir_files(cur, pick(40));
        maildir_files(nw, pick(8));
        static const gchar* const SUBS[] = { ".Sent", ".Archive.2026", ".Drafts", ".b", ".A" };
        for (gint i = pick(4); i > 0; i--) {
            gchar* sub = g_build_filename(root, SUBS[pick(G_N_ELEMENTS(SUBS))], NULL);
            g_mkdir(sub, 0755);
            g_free(sub);
        }
        if (pick(4) == 0) {
            gchar* f = g_build_filename(root, ".notafolder", NULL);
            g_file_set_contents(f, "x", 1, NULL);
            g_free(f);
        }
        g_free(cur);
        g_free(nw);
    } else if (kind <= 5) { /* MH */
        gint n = pick(40);
        for (gint i = 0; i < n; i++) {
            gchar* name = pick(10) == 0 ? g_strdup_printf("%da", i) : g_strdup_printf("%d", 1 + pick(60));
            gchar* path = g_build_filename(root, name, NULL);
            write_message(path);
            g_free(path);
            g_free(name);
        }
        gchar* seq = g_build_filename(root, ".mh_sequences", NULL);
        if (pick(8) == 0) {
            gchar* cmd = g_strdup_printf("ln -s nowhere '%s'", seq);
            sh(cmd);
            g_free(cmd);
        } else {
            static const gchar* const LINES[] = { "unseen: 1-3 7", "unseen:\t5 9-12", "unseen: 20-", "unseen: -4",
                                                  "unseen: x 2", "unseen: 30-40\r", "unseen:\v8", "cur: 4",
                                                  "unseen:", "Unseen: 1-60", "unseen: 50-45", "unseen:  60" };
            GString* s = g_string_new(NULL);
            for (gint i = pick(4); i > 0; i--) g_string_append_printf(s, "%s\n", LINES[pick(G_N_ELEMENTS(LINES))]);
            g_file_set_contents(seq, s->str, (gssize)s->len, NULL);
            g_string_free(s, TRUE);
        }
        g_free(seq);
    } else if (pick(2)) { /* cur/ only */
        gchar* cur = g_build_filename(root, "cur", NULL);
        g_mkdir(cur, 0755);
        maildir_files(cur, 3);
        g_free(cur);
    }
}

int main(int argc, char** argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: %s <rounds> <seed> <work dir>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    g_setenv("TZ", "Europe/Paris", TRUE);
    gchar* work = g_canonicalize_filename(argv[3], NULL);
    g_mkdir_with_parents(work, 0755);
    gchar* root = g_build_filename(work, "box", NULL);
    base_time = 1772500000;
    gint kinds[3] = { 0 };
    for (gint round = 0; round < rounds; round++) {
        make_folder(root);
        MailDirKind kc = c_mail_dir_kind(root);
        kinds[kc]++;
        same("kind", round, g_strdup_printf("%d", kc), g_strdup_printf("%d", mail_dir_kind(root)));
        for (gint k = 0; k < 3; k++) {
            guint max = (guint)pick(31);
            gint cancel = pick(4) == 0 ? pick(10) : -1;
            const gchar* name = pick(2) ? "Inbox" : "b\xc3\xb6x <x>";
            cancel_after = cancel;
            cancel_calls = 0;
            gchar* c = dump_doc(c_mail_dir_preview(root, name, max, NULL));
            cancel_calls = 0;
            gchar* r = dump_doc(mail_dir_preview(root, name, max, NULL));
            cancel_after = -1;
            same("preview", round, c, r);
        }
    }
    same("kind NULL", 0, g_strdup_printf("%d", c_mail_dir_kind(NULL)), g_strdup_printf("%d", mail_dir_kind(NULL)));
    same("preview NULL", 0, dump_doc(c_mail_dir_preview(NULL, "x", 5, NULL)), dump_doc(mail_dir_preview(NULL, "x", 5, NULL)));
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) printf("none %d, maildir %d, mh %d\n", kinds[0], kinds[1], kinds[2]);
    gchar* clean = g_strdup_printf("chmod -R u+rwx '%s' 2>/dev/null; rm -rf '%s'", root, root);
    sh(clean);
    g_free(clean);
    return failures == 0 ? 0 : 1;
}
