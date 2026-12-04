/* Differential test: old C dunnet (c_*, git show <port>~1) vs the Rust port.
 * usage: run <games> <seed>. Each game replays the full walkthrough of
 * tests/test_dunnet.c with random detours: commands from a vocabulary that
 * reaches every branch (moves, objects, the endgame; at a console prompt
 * mostly the words of that console: the VAX shell, FTP, rlogin, the DOS
 * prompt), random verb + object + target phrases, random bytes, odd case
 * and spacing, NULL lines, probes of the room, skipped steps and resets; after each command the
 * response, prompt, password flag, game-over flag and score are compared. */
#include "games/dunnet.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

DunnetState* c_dunnet_new(void);
void c_dunnet_reset(DunnetState* d);
void c_dunnet_free(DunnetState* d);
gchar* c_dunnet_opening_text(DunnetState* d);
gchar* c_dunnet_command(DunnetState* d, const gchar* line);
const gchar* c_dunnet_prompt(const DunnetState* d);
gboolean c_dunnet_is_password_prompt(const DunnetState* d);
gboolean c_dunnet_is_over(const DunnetState* d);
gint c_dunnet_score(const DunnetState* d);
gint c_dunnet_max_score(void);

static const gchar* const WALK[] = {
    "get shovel", "dig", "get card", "e", "e", "ne", "get food", "sw", "se", "feed bear", "get key", "se",
    "get bracelet", "nw", "nw", "ne", "ne", "ne", "get lamp", "e", "examine bins", "w", "w", "put cpu in vax",
    "type", "toukmond", "robert", "ls", "uncompress paper.o.Z", "cat paper.o", "ftp gamma", "anonymous",
    "toukmond@pokey", "binary", "send lamp.o", "send bracelet.o", "quit", "rlogin gamma", "worms", "get all",
    "turn on lamp", "e", "n", "get preserver", "n", "swim", "get amethyst", "n", "get all", "s", "s", "s", "s",
    "s", "e", "get silver", "get floppy", "s", "get egg", "d", "get coins", "u", "s", "use nitro", "w", "n",
    "turn dial", "turn dial", "turn dial", "s", "e", "n", "e", "dial 458", "get ruby", "put floppy in pc", "type",
    "reset", "exit", "w", "w", "put bracelet in urinal", "put amethyst in urinal", "put diamond in urinal",
    "put silver in urinal", "put egg in urinal", "put coins in urinal", "put ruby in urinal", "flush", "e", "n",
    "n", "answer robert", "answer worms", "answer 2", "n", "get mona", "put mona in pedestal",
};

static const gchar* const VOCAB[] = {
    /* moves */
    "n", "s", "e", "w", "ne", "se", "nw", "sw", "u", "d", "in", "out", "north", "southwest", "up", "down",
    "enter", "exit", "leave", "go north", "walk  east", "go", "swim", "northish",
    /* looking */
    "look", "l", "look at cpu", "look in bin", "look tree", "examine", "examine vax", "examine pokey",
    "examine computer", "x pc", "read paper", "examine drive", "examine ibm", "examine cabinet", "x safe",
    "x locker", "examine dial", "look at palm", "x coconut", "x chute", "x urinal", "x mail", "x bear",
    "x lamp", "x nothing", "x wax", "i", "inv", "inventory", "score", "help", "?",
    /* objects */
    "get all", "take everything", "get bear", "get boulder", "pick up shovel", "get the chip.",
    "take lamp,key", "get xyzzy", "drop shovel", "drop food", "throw nitro", "drop mona", "drop lamp",
    "drop all", "put food in bear", "put cpu in slot", "put chip in pokey", "put card in cabinet",
    "insert floppy in drive", "place disk in ibm", "put floppy in computer", "put lamp in chute",
    "put shovel in bin", "put egg in case", "put food in pipe", "put gem in drain", "put mona in vault",
    "put weight on scale", "put ten on scale", "put xyzzy in vax", "feed bear", "give food",
    "eat food", "eat lamp", "eat air",
    /* actions */
    "dig", "dig here", "climb", "climb tree", "shake", "shake tree", "wave palm", "shake hands",
    "turn on lamp", "light lantern", "turn lamp on", "turn off lamp", "extinguish lamp", "turn lamp off",
    "type", "use computer", "use vax", "use pc", "turn dial", "set dial to 3", "blast", "ignite wall",
    "detonate", "use nitro", "use nitroglycerin", "dial 458", "dial 123", "unlock cabinet 458",
    "open cabinet", "458", "flush", "flush urinal", "answer robert", "answer worms", "answer two",
    "answer 2", "answer 3", "restart", "quit", "q", "xyzzy", "",
    /* the PC */
    "dir", "type notes.txt", "reset",
};

/* Words for the console behind each prompt */
static const gchar* const LOGIN[] = {"toukmond", " toukmond ", "Toukmond", "robert", "ROBERT", "guest", "", " "};
static const gchar* const SHELL[] = {
    "pwd", "whoami", "hostname", "uname", "uname -n", "id", "ps", "echo hello  world", "echo ", "cd", "cd /",
    "cd /usr", "cd /etc", "cd /bin", "cd ..", "cd  /tmp ", "cd /usr/toukmond", "ls", "ls -l", "ls /", "ls /usr",
    "ls /etc", "ls /bin", "ls  /nowhere", "ls ", "uncompress paper.o.Z", "gunzip paper.o", "uncompress dungeon.c",
    "compress paper.o", "compress ted.c", "cat dungeon.c", "more ted.c", "strings paper.o.Z", "cat paper.o",
    "cat /etc/passwd", "cat passwd", "cat /etc/hosts", "cat hosts", "cat lamp.o", "cat shovel.o", "cat missing",
    "rm dungeon.c", "rm ted.c", "rm paper.o", "rm paper.o.Z", "rm lamp.o", "rm shovel.o", "rm cpu.o",
    "rm nothing", "ftp", "ftp gamma", "ftp gamma", "ftp pokey", "rlogin", "rlogin gamma", "rlogin pokey",
    "ssh gamma", "telnet mars", "logout", "exit", "quit", "frob x y", "help", ""};
static const gchar* const FTP[] = {
    "anonymous", "ftp", "Toukmond", "bob", "ident", "binary", "type binary", "type i", "ascii", "type ascii",
    "type a", "send lamp.o", "put shovel.o", "send cpu.o", "send key.o", "send food.o", "send bracelet.o",
    "send paper.o", "put  paper.o ", "send nothing.o", "bye", "quit", "exit", "help", "?", "ls", ""};
static const gchar* const RLOGIN[] = {"worms", "WORMS ", "wrong", ""};
static const gchar* const DOS[] = {"dir", "ls", "type notes.txt", "cat notes", "type autoexec.bat", "reset",
                                   "reset.exe", "help", "exit", "quit", "format c:", ""};
/* Looks at the state of the room after a step */
static const gchar* const PROBES[] = {"look", "i", "score", "examine dial", "x vax", "x pc", "x cabinet",
                                      "x chute", "x bin", "x tree", "type"};

static const gchar* const VERBS[] = {"get", "take", "drop", "put", "examine", "x", "eat", "look at", "throw",
                                     "insert", "place", "send", "cat", "rm", "pick up", "feed", "answer"};
static const gchar* const NOUNS[] = {
    "shovel", "spade", "cpu", "card", "board", "chip", "boulder", "food", "meat", "bear", "key", "brass",
    "bracelet", "lamp", "lantern", "strange", "junk", "weight", "preserver", "life", "amethyst", "gem",
    "nitroglycerin", "nitro", "wax", "candle", "diamond", "silver", "bar", "floppy", "disk", "egg", "coins",
    "gold", "ruby", "mona", "lisa", "painting", "paper", "slip", "all", "lamp.o", "cpu.o", "nothing"};
static const gchar* const TARGETS[] = {"vax", "pokey", "computer", "cabinet", "slot", "pc", "drive", "ibm",
                                       "bear", "chute", "urinal", "pipe", "drain", "bin", "case", "pedestal",
                                       "vault", "scale", "tree", "floor"};

static gint failures;
static glong compared, commands, won;
static GRand* rnd;

#define PICK(a) (a)[g_rand_int_range(rnd, 0, G_N_ELEMENTS(a))]

static void same(const gchar* what, GString* log, const gchar* c, const gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 4) {
        gchar* esc = g_strescape(log->len > 800 ? log->str + log->len - 800 : log->str, NULL);
        printf("DIFF %s\n  commands (end): %s\n  C:    %.900s\n  Rust: %.900s\n", what, esc, c ? c : "(null)",
               r ? r : "(null)");
        g_free(esc);
    }
}

static void compare_state(GString* log, DunnetState* c, DunnetState* r) {
    same("prompt", log, c_dunnet_prompt(c), dunnet_prompt(r));
    gchar* cs = g_strdup_printf("pw=%d over=%d score=%d", c_dunnet_is_password_prompt(c), c_dunnet_is_over(c),
                                c_dunnet_score(c));
    gchar* rs = g_strdup_printf("pw=%d over=%d score=%d", dunnet_is_password_prompt(r), dunnet_is_over(r),
                                dunnet_score(r));
    same("flags", log, cs, rs);
    g_free(cs);
    g_free(rs);
}

/* Random case and spacing around and inside a command */
static gchar* mangle(const gchar* cmd) {
    GString* s = g_string_new(NULL);
    if (g_rand_int_range(rnd, 0, 6) == 0) g_string_append(s, g_rand_boolean(rnd) ? "  " : "\t ");
    for (const gchar* p = cmd; *p; p++) {
        gchar ch = *p;
        if (g_rand_int_range(rnd, 0, 12) == 0) ch = g_ascii_toupper(ch);
        g_string_append_c(s, ch);
        if (ch == ' ' && g_rand_int_range(rnd, 0, 10) == 0) g_string_append_c(s, ' ');
    }
    if (g_rand_int_range(rnd, 0, 6) == 0) g_string_append(s, g_rand_boolean(rnd) ? " \n" : "  ");
    return g_string_free(s, FALSE);
}

static gchar* random_command(DunnetState* c) {
    const gchar* prompt = c_dunnet_prompt(c);
    if (g_rand_int_range(rnd, 0, 5) != 0) {
        if (g_str_equal(prompt, "login: ")) return g_strdup(PICK(LOGIN));
        if (g_str_equal(prompt, "Password: ")) return g_strdup(g_rand_boolean(rnd) ? PICK(RLOGIN) : PICK(LOGIN));
        if (g_str_equal(prompt, "$ ")) return g_strdup(PICK(SHELL));
        if (g_str_has_prefix(prompt, "Name") || g_str_equal(prompt, "ftp> ")) return g_strdup(PICK(FTP));
        if (g_str_equal(prompt, "A>")) return g_strdup(PICK(DOS));
    }
    switch (g_rand_int_range(rnd, 0, 10)) {
        case 0:
        case 1:
            return g_strdup_printf("%s %s", PICK(VERBS), PICK(NOUNS));
        case 2:
            return g_strdup_printf("%s %s %s %s", PICK(VERBS), PICK(NOUNS), g_rand_boolean(rnd) ? "in" : "on",
                                   PICK(TARGETS));
        case 3: {
            /* Random bytes, including high ones */
            gchar buf[12];
            gint n = g_rand_int_range(rnd, 0, 11);
            for (gint i = 0; i < n; i++) buf[i] = (gchar)g_rand_int_range(rnd, 1, 256);
            buf[n] = '\0';
            return g_strdup(buf);
        }
        default:
            return g_strdup(PICK(VOCAB));
    }
}

static void run(GString* log, DunnetState* c, DunnetState* r, const gchar* cmd) {
    commands++;
    g_string_append_printf(log, "[%s]", cmd ? cmd : "(null)");
    gchar* co = c_dunnet_command(c, cmd);
    gchar* ro = dunnet_command(r, cmd);
    same("response", log, co, ro);
    g_free(co);
    g_free(ro);
    compare_state(log, c, r);
}

static void play(gint detour_pct) {
    DunnetState* c = c_dunnet_new();
    DunnetState* r = dunnet_new();
    GString* log = g_string_new(NULL);
    gchar* co = c_dunnet_opening_text(c);
    gchar* ro = dunnet_opening_text(r);
    same("opening", log, co, ro);
    g_free(co);
    g_free(ro);
    compare_state(log, c, r);
    for (guint i = 0; i < G_N_ELEMENTS(WALK); i++) {
        while (g_rand_int_range(rnd, 0, 100) < detour_pct) {
            gint kind = g_rand_int_range(rnd, 0, 60);
            if (kind == 0) {
                run(log, c, r, NULL);
            } else if (kind == 1) {
                g_string_append(log, "[reset]");
                c_dunnet_reset(c);
                dunnet_reset(r);
                compare_state(log, c, r);
            } else if (kind == 2) {
                gchar* oc = c_dunnet_opening_text(c);
                gchar* orr = dunnet_opening_text(r);
                same("opening text", log, oc, orr);
                g_free(oc);
                g_free(orr);
            } else {
                gchar* cmd = random_command(c);
                gchar* m = mangle(cmd);
                run(log, c, r, m);
                g_free(m);
                g_free(cmd);
            }
        }
        if (g_rand_int_range(rnd, 0, 8) == 0 && g_str_equal(c_dunnet_prompt(c), ">")) run(log, c, r, PICK(PROBES));
        if (g_rand_int_range(rnd, 0, 40) == 0) continue; /* skip a step */
        gchar* m = g_rand_int_range(rnd, 0, 4) == 0 ? mangle(WALK[i]) : g_strdup(WALK[i]);
        run(log, c, r, m);
        g_free(m);
    }
    if (c_dunnet_score(c) == c_dunnet_max_score()) won++;
    c_dunnet_free(c);
    dunnet_free(r);
    g_string_free(log, TRUE);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <games> <seed>\n", argv[0]);
        return 2;
    }
    gint games = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    GString* log = g_string_new("[NULL state]");
    DunnetState* none = NULL;
    same("max score", log, c_dunnet_max_score() == dunnet_max_score() ? "=" : "!=", "=");
    compare_state(log, none, none);
    gchar* cn = c_dunnet_command(none, "look");
    gchar* rn = dunnet_command(none, "look");
    same("null command", log, cn, rn);
    g_free(cn);
    g_free(rn);
    g_string_free(log, TRUE);
    for (gint g = 0; g < games; g++) {
        /* Some games stay close to the walkthrough to reach the endgame */
        play(g % 4 == 0 ? 2 : g_rand_int_range(rnd, 5, 70));
    }
    printf("%d differences (%ld comparisons, %ld commands, %d games, %ld won)\n", failures, compared, commands, games, won);
    g_rand_free(rnd);
    return failures > 0;
}
