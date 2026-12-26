//! Dunnet text adventure (Ron Schnell, 1992) for the Emacs *dungeon* buffer
//! (games/dunnet.rs): rooms, objects, the VAX's Unix shell, FTP and
//! rlogin, the museum PC's DOS prompt and the endgame.

#![forbid(unsafe_code)]

#[path = "dunnet_consoles.rs"]
mod consoles;
#[path = "dunnet_world.rs"]
mod world;

use consoles::*;
use world::*;

pub struct DunnetState {
    room: i32,
    mode: Mode,
    obj_loc: [i32; OBJ_COUNT],
    visited: [bool; ROOM_COUNT],
    treasure_scored: [bool; OBJ_COUNT],
    score: i32,
    moves: i32,
    dug_cpu: bool,
    vax_running: bool,
    lamp_lit: bool,
    paper_uncompressed: bool,
    dungeon_c_exists: bool,
    ted_c_exists: bool,
    paper_exists: bool,
    ftp_binary: bool,
    ftp_anonymous: bool,
    sauna_level: i32,
    wall_blasted: bool,
    cabinet_open: bool,
    floppy_in_pc: bool,
    train_powered: bool,
    endgame_step: usize, // 0..2 = riddles, 3 = solved
    dead: bool,
    won: bool,
    quit: bool,
    unix_user: Option<Vec<u8>>,
    unix_cwd: Vec<u8>,
}

impl DunnetState {
    fn new() -> DunnetState {
        DunnetState {
            room: DEAD_END,
            mode: Mode::Dungeon,
            obj_loc: std::array::from_fn(|i| OBJECTS[i].initial_loc),
            visited: [false; ROOM_COUNT],
            treasure_scored: [false; OBJ_COUNT],
            score: 0,
            moves: 0,
            dug_cpu: false,
            vax_running: false,
            lamp_lit: false,
            paper_uncompressed: false,
            dungeon_c_exists: true,
            ted_c_exists: true,
            paper_exists: true,
            ftp_binary: false,
            ftp_anonymous: false,
            sauna_level: 0,
            wall_blasted: false,
            cabinet_open: false,
            floppy_in_pc: false,
            train_powered: false,
            endgame_step: 0,
            dead: false,
            won: false,
            quit: false,
            unix_user: None,
            unix_cwd: b"/usr/toukmond".to_vec(),
        }
    }

    fn loc(&self, obj: usize) -> i32 {
        self.obj_loc[obj]
    }

    fn carried(&self, obj: usize) -> bool {
        self.obj_loc[obj] == LOC_INVENTORY
    }

    /// Carried or in the room
    fn at_hand(&self, obj: usize) -> bool {
        self.carried(obj) || self.obj_loc[obj] == self.room
    }
}

// ---- Text helpers ----

/// g_strstrip()
fn strip(s: &[u8]) -> &[u8] {
    // g_ascii_isspace(): not \v
    let space = |c: &u8| matches!(c, b' ' | b'\t' | b'\n' | 0x0c | b'\r');
    let start = s.iter().position(|c| !space(c)).unwrap_or(s.len());
    let end = s.iter().rposition(|c| !space(c)).map_or(start, |i| i + 1);
    &s[start..end.max(start)]
}

/// g_strstrip(g_ascii_strdown())
fn lower(s: &[u8]) -> Vec<u8> {
    strip(&s.to_ascii_lowercase()).to_vec()
}

/// strstr() != NULL
fn has(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

/// The text after the first space (strchr(s, ' ') + 1)
fn after_space(s: &[u8]) -> &[u8] {
    s.iter().position(|&c| c == b' ').map_or(&s[s.len()..], |i| &s[i + 1..])
}

fn text(s: &str) -> Vec<u8> {
    s.as_bytes().to_vec()
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

impl DunnetState {
    fn room_is_lit(&self, r: i32) -> bool {
        !ROOMS[r as usize].dark || (self.lamp_lit && (self.carried(OBJ_LAMP) || self.loc(OBJ_LAMP) == r))
    }

    fn append_room_description(&mut self, out: &mut Vec<u8>, full: bool) {
        if !self.room_is_lit(self.room) {
            out.extend_from_slice(b"It is pitch dark. You are likely to be eaten by a grue.");
            return;
        }
        let r = &ROOMS[self.room as usize];
        out.extend_from_slice(r.title.as_bytes());
        if full || !self.visited[self.room as usize] {
            out.push(b'\n');
            out.extend_from_slice(r.desc.as_bytes());
            if self.room == COMPUTER_ROOM {
                out.extend_from_slice(if self.vax_running {
                    b"\nThe lights on the VAX are flashing."
                } else {
                    b"\nThe lights on the VAX are off."
                });
            } else if self.room == CAVE_WALL && self.wall_blasted {
                out.extend_from_slice(b"\nA blasted opening in the north wall leads into a museum lobby.");
            }
        }
        self.visited[self.room as usize] = true;
        for (i, obj) in OBJECTS.iter().enumerate() {
            if self.obj_loc[i] == self.room {
                out.push(b'\n');
                out.extend_from_slice(obj.room_desc.as_bytes());
            }
        }
        if self.room == ENDGAME_HALL && self.endgame_step < 3 {
            out.push(b'\n');
            out.extend_from_slice(ENDGAME_QUESTIONS[self.endgame_step].as_bytes());
        }
    }

    fn describe(&mut self, prefix: &[u8], full: bool) -> Vec<u8> {
        let mut out = prefix.to_vec();
        self.append_room_description(&mut out, full);
        out
    }

    fn die_with(&mut self, msg: &str) -> Vec<u8> {
        self.dead = true;
        self.mode = Mode::Dungeon;
        format!("{msg}\nYou are dead.\nYou have scored {} out of a possible {MAX_SCORE} points.", self.score)
            .into_bytes()
    }
}

fn find_object_by_word(word: &[u8]) -> Option<usize> {
    if word.is_empty() {
        return None;
    }
    let is = |w: Option<&str>| w.is_some_and(|w| w.as_bytes() == word);
    OBJECTS
        .iter()
        .position(|o| is(Some(o.id_word)) || is(o.alt_word) || is(o.extra_word))
        .or_else(|| (word == b"chip").then_some(OBJ_CPU))
}

fn find_object_in_text(text: &[u8]) -> Option<usize> {
    text.split(|c| matches!(c, b' ' | b'\t' | b',' | b'.')).find_map(find_object_by_word)
}

fn parse_direction(cmd: &[u8]) -> Option<usize> {
    const DIRS: [(&str, usize); 25] = [
        ("n", DIR_N),
        ("north", DIR_N),
        ("s", DIR_S),
        ("south", DIR_S),
        ("e", DIR_E),
        ("east", DIR_E),
        ("w", DIR_W),
        ("west", DIR_W),
        ("ne", DIR_NE),
        ("northeast", DIR_NE),
        ("se", DIR_SE),
        ("southeast", DIR_SE),
        ("nw", DIR_NW),
        ("northwest", DIR_NW),
        ("sw", DIR_SW),
        ("southwest", DIR_SW),
        ("u", DIR_U),
        ("up", DIR_U),
        ("d", DIR_D),
        ("down", DIR_D),
        ("in", DIR_IN),
        ("enter", DIR_IN),
        ("out", DIR_OUT),
        ("exit", DIR_OUT),
        ("leave", DIR_OUT),
    ];
    let mut p = cmd.strip_prefix(b"go ").or_else(|| cmd.strip_prefix(b"walk ")).unwrap_or(cmd);
    while p.first() == Some(&b' ') {
        p = &p[1..];
    }
    DIRS.iter().find(|(name, _)| name.as_bytes() == p).map(|&(_, dir)| dir)
}

const GRUE: &str = "You trip over a grue and fall into a pit and break every bone in your\nbody.";

impl DunnetState {
    fn handle_move(&mut self, dir: usize) -> Vec<u8> {
        // Moving inside a pitch-dark room without returning to a lit room kills the player
        let was_dark = !self.room_is_lit(self.room);
        if self.room == HIGH_CLIFF && dir == DIR_D {
            return self.die_with("You jump off the cliff and plunge into the canyon below.");
        }
        if self.room == SE_NW_ROAD && dir == DIR_SE && self.loc(OBJ_BEAR) == SE_NW_ROAD {
            return self.die_with("The bear is very annoyed that you would be so presumptuous as to try\nand walk right by it. He tells you so by tearing your head off.");
        }
        if self.room == END_OF_ROAD && (dir == DIR_NE || dir == DIR_IN) && !self.carried(OBJ_KEY) {
            return text("You don't have a key that can open this door.");
        }
        if self.room == WEIGHT_ROOM && dir == DIR_N && self.loc(OBJ_WEIGHT) != WEIGHT_ROOM {
            return text(
                "The north door is closed. A sign by the scale says:\n'Place 10 lb weight here to open door.'",
            );
        }
        if self.room == LAKEFRONT && (dir == DIR_N || dir == DIR_IN) && !self.carried(OBJ_PRESERVER) {
            return self.die_with("You dive in the water, and at first notice it is quite cold. You then\nstart to get used to it as you realize that you never learned how to\nswim.",
        );
        }
        if self.room == CAVE_WALL && dir == DIR_N {
            if !self.wall_blasted {
                return text("You can't go that way.");
            }
            self.room = MUSEUM_LOBBY;
            return self.describe(b"", false);
        }
        if self.room == TRAIN_STATION && (dir == DIR_N || dir == DIR_IN) {
            if !self.train_powered {
                return text(
                    "The train doors are locked. A sign says:\n'Power offline - reset from Computer Exhibit PC.'",
                );
            }
            self.room = ENDGAME_HALL;
            return self.describe(
                b"You board the train. The doors close and it whisks you away to the\nEndgame Hall!\n\n",
                false,
            );
        }
        if self.room == ENDGAME_HALL && (dir == DIR_N || dir == DIR_IN) && self.endgame_step < 3 {
            return text("An invisible force field blocks the way! You must answer the voice's\nquestions first (use 'answer <word>').");
        }
        let next = ROOMS[self.room as usize].exits[dir];
        if next < 0 {
            if was_dark {
                return self.die_with(GRUE);
            }
            return text("You can't go that way.");
        }
        if was_dark && !self.room_is_lit(next) {
            return self.die_with(GRUE);
        }
        let chute: &[u8] = if self.room == NS_EW_TUNNEL && (dir == DIR_D || dir == DIR_IN) {
            b"You slide down the chute and land in a pile of mud!\n\n"
        } else {
            b""
        };
        self.room = next;
        self.describe(chute, false)
    }

    fn score_treasure(&mut self, obj: usize) {
        if OBJECTS[obj].treasure && !self.treasure_scored[obj] {
            self.treasure_scored[obj] = true;
            self.score += 10;
        }
    }
}

// ---- Dungeon mode parser ----

impl DunnetState {
    fn handle_examine(&mut self, target: &[u8]) -> Vec<u8> {
        if target.is_empty() {
            return self.describe(b"", true);
        }
        if !self.room_is_lit(self.room) {
            return text("It is too dark to see anything.");
        }
        let any = |words: &[&str]| words.iter().any(|w| has(target, w));
        let room = self.room;
        if any(&["bin", "mail"]) {
            if room == MAILROOM {
                return text(concat!(
                    "There are bins labeled with the names of all the users here. The only\n",
                    "bin with anything in it is labeled 'toukmond', and it has a slip of\n",
                    "paper in it. The slip of paper says: \"Don't forget to type your first\n",
                    "name as your password, Robert.\""
                ));
            }
            if room == RESTROOM {
                return text("It is a trophy collection bin beside the urinal.");
            }
        }
        if (any(&["vax", "pokey"]) || (has(target, "computer") && room == COMPUTER_ROOM)) && room == COMPUTER_ROOM {
            return text(if self.vax_running {
                "The VAX 11/780 is running smoothly. Its console waits for you to 'type'."
            } else {
                "The VAX 11/780 has an open cabinet with an empty slot for a CPU board."
            });
        }
        if any(&["pc", "ibm", "drive"]) && room == COMPUTER_MUSEUM {
            return text(if self.floppy_in_pc {
                "The IBM PC XT has a boot floppy in drive A:. Use 'type' to use it."
            } else {
                "The IBM PC XT has an empty 5.25-inch floppy drive."
            });
        }
        if any(&["cabinet", "safe", "locker"]) && room == COMPUTER_MUSEUM {
            return text(if self.cabinet_open {
                "The steel cabinet is open."
            } else {
                "The steel cabinet is locked with a 3-digit combination dial (try 'dial <number>')."
            });
        }
        if has(target, "dial") && room == SAUNA {
            const LEVELS: [&str; 4] = [
                "The dial is set to 0 (normal room temperature).",
                "The dial is set to 1 (luke warm).",
                "The dial is set to 2 (comfortably hot).",
                "The dial is set to 3 (refreshingly hot).",
            ];
            return text(LEVELS[self.sauna_level.clamp(0, 3) as usize]);
        }
        if any(&["tree", "palm", "coconut"]) && (room == DEAD_END || room == EW_DIRT_ROAD) {
            return text("They are tall royal palm trees with heavy coconuts high in the branches.");
        }
        if has(target, "chute") && room == NS_EW_TUNNEL {
            return text(
            "It is a steep metal chute leading down into darkness. You can put items\nin the chute or slide down it.",
        );
        }
        if has(target, "urinal") && room == RESTROOM {
            return text("It is a porcelain urinal with a wide drain. Putting treasures in it and\ntyping 'flush' sends them to the score vault!");
        }
        match find_object_in_text(target) {
            Some(obj) if self.at_hand(obj) => text(OBJECTS[obj].examine),
            _ => text("I see nothing special about that."),
        }
    }

    fn handle_take(&mut self, target: &[u8]) -> Vec<u8> {
        if !self.room_is_lit(self.room) {
            return text("It is too dark to see anything.");
        }
        if target == b"all" || target == b"everything" {
            let mut res = Vec::new();
            for i in 0..OBJ_COUNT {
                if self.obj_loc[i] == self.room && OBJECTS[i].takeable {
                    self.obj_loc[i] = LOC_INVENTORY;
                    if !res.is_empty() {
                        res.push(b'\n');
                    }
                    res.extend_from_slice(format!("{}: Taken.", OBJECTS[i].inv_desc).as_bytes());
                }
            }
            return if res.is_empty() { text("There is nothing here to take.") } else { res };
        }
        let Some(obj) = find_object_in_text(target) else {
            return text("I don't see that here.");
        };
        if self.carried(obj) {
            return text("You already have it.");
        }
        if self.obj_loc[obj] != self.room {
            return text("I don't see that here.");
        }
        if !OBJECTS[obj].takeable {
            if obj == OBJ_BEAR {
                return self.die_with("The bear is not in the mood to be picked up. He mauls you.");
            }
            return text("You cannot take that.");
        }
        self.obj_loc[obj] = LOC_INVENTORY;
        text("Taken.")
    }

    fn feed_bear(&mut self) -> Vec<u8> {
        if self.room != SE_NW_ROAD || self.loc(OBJ_BEAR) != SE_NW_ROAD {
            return text("There is no bear here.");
        }
        if !self.carried(OBJ_FOOD) && self.loc(OBJ_FOOD) != SE_NW_ROAD {
            return text("You have nothing to feed the bear with.");
        }
        self.obj_loc[OBJ_FOOD] = LOC_NOWHERE;
        self.obj_loc[OBJ_BEAR] = LOC_NOWHERE;
        self.obj_loc[OBJ_KEY] = SE_NW_ROAD;
        text("The bear takes the food and runs away with it. He left something behind.")
    }

    fn handle_put(&mut self, args: &[u8]) -> Vec<u8> {
        let any = |words: &[&str]| words.iter().any(|w| has(args, w));
        let found = find_object_in_text(args);
        if found == Some(OBJ_CPU) && any(&["vax", "pokey", "computer", "cabinet", "slot"]) {
            if self.room != COMPUTER_ROOM {
                return text("There is no VAX computer here.");
            }
            if !self.at_hand(OBJ_CPU) {
                return text("You don't have the CPU board.");
            }
            self.obj_loc[OBJ_CPU] = LOC_NOWHERE;
            if !self.vax_running {
                self.vax_running = true;
                self.score += 10;
            }
            return text("As you put the CPU board in the computer, it immediately springs to life.\nThe lights start flashing, and the fans seem to startup.");
        }
        if found == Some(OBJ_FLOPPY) && any(&["pc", "drive", "computer", "ibm"]) {
            if self.room != COMPUTER_MUSEUM {
                return text("There is no PC floppy drive here.");
            }
            if !self.at_hand(OBJ_FLOPPY) {
                return text("You don't have the floppy disk.");
            }
            self.obj_loc[OBJ_FLOPPY] = LOC_NOWHERE;
            self.floppy_in_pc = true;
            return text("You insert the floppy disk into drive A: of the IBM PC.");
        }
        if found == Some(OBJ_FOOD) && has(args, "bear") {
            return self.feed_bear();
        }
        if let Some(obj) = found.filter(|&o| self.at_hand(o)) {
            if self.room == NS_EW_TUNNEL && has(args, "chute") {
                self.obj_loc[obj] = MUD_ROOM;
                return text("You hear it slide down the chute and off into the distance.");
            }
            if self.room == RESTROOM && any(&["urinal", "pipe", "drain", "bin", "case"]) {
                if any(&["bin", "case"]) {
                    self.obj_loc[obj] = LOC_NOWHERE;
                    if OBJECTS[obj].treasure {
                        self.score_treasure(obj);
                        return format!(
                            "You place {} in the trophy bin. Your score is now {}!",
                            OBJECTS[obj].inv_desc, self.score
                        )
                        .into_bytes();
                    }
                    return text("You place it in the bin.");
                }
                self.obj_loc[obj] = LOC_URINAL;
                return text("You put it into the urinal.");
            }
            if self.room == ENDGAME_TREASURE && obj == OBJ_MONA_LISA && any(&["pedestal", "vault"]) {
                self.obj_loc[OBJ_MONA_LISA] = LOC_NOWHERE;
                self.score_treasure(OBJ_MONA_LISA);
                self.won = true;
                return format!(
                "You place the Mona Lisa onto the shimmering pedestal!\nCongratulations! You have solved Dunnet and won the game!\nYou have scored {} out of a possible {MAX_SCORE} points in {} moves.",
                self.score, self.moves
            )
            .into_bytes();
            }
            if self.room == WEIGHT_ROOM && obj == OBJ_WEIGHT && has(args, "scale") {
                self.obj_loc[OBJ_WEIGHT] = WEIGHT_ROOM;
                return text("You place the 10 pound weight on the scale. The north door grinds open.");
            }
        }
        text("I don't know how to put that there.")
    }
}

const BLAST_WALL: &str = "BOOOOM! The nitroglycerin explodes, blasting a passage through the north wall!";

impl DunnetState {
    fn handle_drop(&mut self, target: &[u8]) -> Vec<u8> {
        let Some(obj) = find_object_in_text(target).filter(|&o| self.carried(o)) else {
            return text("You aren't carrying that.");
        };
        if obj == OBJ_FOOD && self.room == SE_NW_ROAD && self.loc(OBJ_BEAR) == SE_NW_ROAD {
            return self.feed_bear();
        }
        if obj == OBJ_NITRO && self.room == CAVE_WALL {
            self.obj_loc[OBJ_NITRO] = LOC_NOWHERE;
            self.wall_blasted = true;
            return text(BLAST_WALL);
        }
        if obj == OBJ_MONA_LISA && self.room == ENDGAME_TREASURE {
            return self.handle_put(b"mona in pedestal");
        }
        self.obj_loc[obj] = self.room;
        text("Done.")
    }

    fn inventory(&self) -> Vec<u8> {
        let mut inv = text("You currently have:");
        let mut any = false;
        for i in (0..OBJ_COUNT).filter(|&i| self.carried(i)) {
            inv.push(b'\n');
            inv.extend_from_slice(OBJECTS[i].inv_desc.as_bytes());
            any = true;
        }
        if !any {
            inv.extend_from_slice(b"\nNothing.");
        }
        inv
    }

    fn turn_dial(&mut self) -> Vec<u8> {
        if self.room != SAUNA {
            return text("There is no dial here.");
        }
        self.sauna_level += 1;
        match self.sauna_level {
            1 => text("The temperature is now luke warm."),
            2 => text("It is now comfortably hot in here."),
            3 => {
                if self.carried(OBJ_NITRO) || self.loc(OBJ_NITRO) == SAUNA {
                    return self.die_with("The intense heat detonates the nitroglycerin! BOOOOM!");
                }
                if self.carried(OBJ_WAX) || self.loc(OBJ_WAX) == SAUNA {
                    self.obj_loc[OBJ_DIAMOND] = self.obj_loc[OBJ_WAX];
                    self.obj_loc[OBJ_WAX] = LOC_NOWHERE;
                    return text(
                        "It is refreshingly hot in here.\nThe wax statuette melts away, leaving a sparkling diamond!",
                    );
                }
                text("It is refreshingly hot in here.")
            }
            _ => self.die_with("It is now way too hot in here. You drop dead from heat exhaustion."),
        }
    }

    fn answer(&mut self, ans: &[u8]) -> Vec<u8> {
        if self.room != ENDGAME_HALL {
            return text("No one is asking you a question here.");
        }
        if self.endgame_step >= 3 {
            return text("You have already answered all the questions. The vault to the north is open.");
        }
        let correct = match self.endgame_step {
            0 => ans == b"robert",
            1 => ans == b"worms",
            _ => ans == b"2" || ans == b"two",
        };
        if !correct {
            return text("The voice booms: 'Incorrect! Think back on your journey.'");
        }
        self.endgame_step += 1;
        if self.endgame_step < 3 {
            return format!("Correct!\n{}", ENDGAME_QUESTIONS[self.endgame_step]).into_bytes();
        }
        self.score += 10;
        text("Correct! The force field vanishes, opening the way north into the\nEndgame Treasure Vault!")
    }

    fn flush(&mut self) -> Vec<u8> {
        if self.room != RESTROOM {
            return text("There is nothing to flush here.");
        }
        let mut scored_any = false;
        for i in 0..OBJ_COUNT {
            if self.obj_loc[i] == LOC_URINAL {
                self.obj_loc[i] = LOC_NOWHERE;
                if OBJECTS[i].treasure {
                    self.score_treasure(i);
                    scored_any = true;
                }
            }
        }
        if scored_any {
            return format!(
                "Whoooosh! You hear treasures swoosh down the drain!\nYour score is now {} out of {MAX_SCORE}!",
                self.score
            )
            .into_bytes();
        }
        text("Whoooosh!")
    }

    fn use_console(&mut self) -> Vec<u8> {
        if self.room == COMPUTER_ROOM {
            if !self.vax_running {
                return text("You type on the keyboard, but your characters do not even echo.");
            }
            self.mode = Mode::UnixLogin;
            return text("\nUNIX System V Release 2.0 (pokey)\n");
        }
        if self.room == COMPUTER_MUSEUM {
            if !self.floppy_in_pc {
                return text("Non-System disk or disk error.\nInsert system floppy disk into drive A: first.");
            }
            self.mode = Mode::Dos;
            return text("IBM Personal Computer DOS Version 2.10");
        }
        text("There is nothing here on which you can type.")
    }

    fn set_lamp(&mut self, on: bool) -> Vec<u8> {
        if !self.at_hand(OBJ_LAMP) {
            return text("You don't have a lamp.");
        }
        self.lamp_lit = on;
        text(if on { "The lamp is now on." } else { "The lamp is now off." })
    }

    fn blast(&mut self) -> Vec<u8> {
        if !self.at_hand(OBJ_NITRO) {
            return text("You have no explosives.");
        }
        if self.room == CAVE_WALL {
            self.obj_loc[OBJ_NITRO] = LOC_NOWHERE;
            self.wall_blasted = true;
            return text(BLAST_WALL);
        }
        self.die_with("BOOOOM! You blow yourself to smithereens!")
    }

    fn unlock(&mut self, has_code: bool) -> Vec<u8> {
        if self.room != COMPUTER_MUSEUM {
            return text("There is nothing to unlock here.");
        }
        if self.cabinet_open {
            return text("The cabinet is already open.");
        }
        if !has_code {
            return text("The cabinet is locked with a 3-digit combination (use 'dial <code>').");
        }
        self.cabinet_open = true;
        self.obj_loc[OBJ_RUBY] = COMPUTER_MUSEUM;
        text("Click! The steel cabinet swings open, revealing a glittering ruby!")
    }

    fn dig(&mut self) -> Vec<u8> {
        if !self.carried(OBJ_SHOVEL) {
            return text("You have nothing with which to dig.");
        }
        if self.room == DEAD_END && !self.dug_cpu {
            self.dug_cpu = true;
            self.obj_loc[OBJ_CPU] = DEAD_END;
            return text("You think you found something.");
        }
        text("Digging here reveals nothing.")
    }
}

const HELP: &str = concat!(
    "Welcome to Dunnet (Emacs Dungeon Adventure)!\n",
    "Useful commands:\n",
    "  Directions : n, s, e, w, ne, se, nw, sw, u, d, in, out\n",
    "  Inspection : look (l), examine <obj>, inventory (i), score\n",
    "  Items      : get <obj>, get all, drop <obj>, put <obj> in <target>\n",
    "  Actions    : dig, feed bear, turn on lamp, type, swim, turn dial,\n",
    "               dial <code>, flush, answer <word>, restart, quit"
);

impl DunnetState {
    fn dungeon_command(&mut self, line: &[u8]) -> Vec<u8> {
        let lower = lower(line);
        let l = &lower[..];
        let starts = |prefixes: &[&str]| prefixes.iter().any(|p| l.starts_with(p.as_bytes()));
        match l {
            b"" => return Vec::new(),
            b"restart" => {
                *self = DunnetState::new();
                return self.describe(b"", true);
            }
            b"score" => {
                return format!(
                    "You have scored {} out of a possible {MAX_SCORE} points in {} moves.",
                    self.score, self.moves
                )
                .into_bytes()
            }
            b"quit" | b"q" => {
                self.quit = true;
                return format!(
                    "You have scored {} out of a possible {MAX_SCORE} points.\nType 'restart' to play again.",
                    self.score
                )
                .into_bytes();
            }
            _ => {}
        }
        if self.dead || self.won || self.quit {
            return text("The game is over. Type 'restart' to start a new game.");
        }
        self.moves += 1;

        if let Some(dir) = parse_direction(l) {
            return self.handle_move(dir);
        }
        if l == b"look" || l == b"l" {
            return self.describe(b"", true);
        }
        if starts(&["look at ", "look in "]) {
            return self.handle_examine(strip(&l[8..]));
        }
        if starts(&["look ", "examine ", "read ", "x "]) {
            return self.handle_examine(strip(after_space(l)));
        }
        if l == b"i" || l == b"inv" || l == b"inventory" {
            return self.inventory();
        }
        if l.starts_with(b"pick up ") {
            return self.handle_take(strip(&l[8..]));
        }
        if starts(&["get ", "take "]) {
            return self.handle_take(strip(after_space(l)));
        }
        if starts(&["put ", "insert ", "place "]) {
            return self.handle_put(strip(after_space(l)));
        }
        if starts(&["drop ", "throw "]) {
            return self.handle_drop(strip(after_space(l)));
        }
        if l == b"dig" || l.starts_with(b"dig ") {
            return self.dig();
        }
        if l.starts_with(b"climb") {
            if self.room == DEAD_END || self.room == EW_DIRT_ROAD {
                return text("You manage to get about two feet up the tree and fall back down. You\nnotice that the tree is very unsteady.");
            }
            return text("There is nothing here to climb.");
        }
        if starts(&["shake", "wave"]) {
            if has(l, "tree")
                || has(l, "palm")
                || (l == b"shake" && (self.room == DEAD_END || self.room == EW_DIRT_ROAD))
            {
                return self.die_with("You begin to shake a tree, and notice a coconut begin to fall from the air.\nAs you try to get your hand up to block it, you feel the impact as it lands\non your head.",
            );
            }
            return text("Shaking that accomplishes nothing.");
        }
        if starts(&["feed ", "give "]) {
            return self.feed_bear();
        }
        if let Some(rest) = l.strip_prefix(b"eat ") {
            return match find_object_in_text(rest).filter(|&o| self.carried(o)) {
                None => text("You don't have that."),
                Some(OBJ_FOOD) => {
                    self.obj_loc[OBJ_FOOD] = LOC_NOWHERE;
                    text("That tasted horrible.")
                }
                Some(_) => self.die_with("You forcefully shove it down your throat, and start choking."),
            };
        }
        match l {
            b"turn on lamp" | b"turn on lantern" | b"light lamp" | b"light lantern" | b"turn lamp on" => {
                return self.set_lamp(true)
            }
            b"turn off lamp" | b"turn off lantern" | b"extinguish lamp" | b"turn lamp off" => {
                return self.set_lamp(false)
            }
            b"type" | b"use computer" | b"use vax" | b"use pc" => return self.use_console(),
            b"swim" => {
                if self.room == LAKEFRONT || self.room == IN_LAKE {
                    return self.handle_move(DIR_N);
                }
                return text("There is no water here to swim in.");
            }
            _ => {}
        }
        if starts(&["turn dial", "set dial"]) {
            return self.turn_dial();
        }
        if starts(&["blast", "ignite", "detonate"]) || l == b"use nitro" || l == b"use nitroglycerin" {
            return self.blast();
        }
        if starts(&["dial ", "unlock ", "open cabinet"]) || l == b"458" {
            return self.unlock(has(l, "458"));
        }
        if l == b"flush" || l == b"flush urinal" {
            return self.flush();
        }
        if let Some(rest) = l.strip_prefix(b"answer ") {
            return self.answer(strip(rest));
        }
        if l == b"help" || l == b"?" {
            return text(HELP);
        }
        text("I don't understand that.")
    }

    /// The answer to a line typed
    pub fn command(&mut self, line: &[u8]) -> Vec<u8> {
        match self.mode {
            Mode::UnixLogin => handle_unix_login(self, line),
            Mode::UnixPass => handle_unix_pass(self, line),
            Mode::UnixShell => handle_unix_shell(self, line),
            Mode::FtpUser => handle_ftp_user(self, line),
            Mode::FtpPass => handle_ftp_pass(self),
            Mode::FtpCmd => handle_ftp_cmd(self, line),
            Mode::RloginPass => handle_rlogin_pass(self, line),
            Mode::Dos => handle_dos(self, line),
            Mode::Dungeon => self.dungeon_command(line),
        }
    }
}

// ---- The game, for the *dungeon* buffer ----

impl Default for DunnetState {
    fn default() -> Self {
        DunnetState::new()
    }
}

impl DunnetState {
    /// A new game
    pub fn reset(&mut self) {
        *self = DunnetState::new();
    }

    /// The text shown when the game starts: the first room
    pub fn opening_text(&mut self) -> Vec<u8> {
        self.describe(b"", true)
    }

    /// The prompt of the current mode
    pub fn prompt(&self) -> &'static str {
        match self.mode {
            Mode::UnixLogin => "login: ",
            Mode::UnixPass | Mode::FtpPass | Mode::RloginPass => "Password: ",
            Mode::UnixShell => "$ ",
            Mode::FtpUser => "Name (gamma:toukmond): ",
            Mode::FtpCmd => "ftp> ",
            Mode::Dos => "A>",
            Mode::Dungeon => ">",
        }
    }

    /// The prompt asks for a password (the line typed is hidden)
    pub fn is_password_prompt(&self) -> bool {
        matches!(self.mode, Mode::UnixPass | Mode::FtpPass | Mode::RloginPass)
    }

    /// Dead, won or quit
    pub fn is_over(&self) -> bool {
        self.dead || self.won || self.quit
    }

    pub fn score(&self) -> i32 {
        self.score
    }

    pub fn max_score() -> i32 {
        MAX_SCORE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(d: &mut DunnetState, cmds: &[&str]) -> Vec<u8> {
        cmds.iter().map(|c| d.command(c.as_bytes())).last().unwrap_or_default()
    }

    #[test]
    fn parses_directions_and_objects() {
        assert_eq!(parse_direction(b"go  north"), Some(DIR_N));
        assert_eq!(parse_direction(b"walk sw"), Some(DIR_SW));
        assert_eq!(parse_direction(b"northish"), None);
        assert_eq!(find_object_in_text(b"the,chip."), Some(OBJ_CPU));
        assert_eq!(find_object_in_text(b"a  lantern"), Some(OBJ_LAMP));
        assert_eq!(find_object_in_text(b"nothing"), None);
        assert_eq!(strip(b" \t a b \n"), b"a b");
        assert_eq!(strip(b"   "), b"");
    }

    #[test]
    fn opening_moves_and_death() {
        let mut d = DunnetState::new();
        assert!(d.describe(b"", true).starts_with(b"Dead end\nYou are at a dead end"));
        assert_eq!(play(&mut d, &["get shovel", "e", "e"]), b"Fork\nYou are at a fork of two passages, one to the northeast, and one to the\nsoutheast. The ground here seems very soft. You can also go back west.");
        assert_eq!(play(&mut d, &["w", "w", "dig"]), b"You think you found something.");
        assert_eq!(play(&mut d, &["inventory"]), b"You currently have:\nA shovel");
        assert!(play(&mut d, &["shake"]).ends_with(b"You have scored 0 out of a possible 100 points."));
        assert!(d.dead);
        assert_eq!(play(&mut d, &["look"]), b"The game is over. Type 'restart' to start a new game.");
        play(&mut d, &["restart"]);
        assert!(!d.dead && d.moves == 0);
    }

    #[test]
    fn unix_shell() {
        let mut d = DunnetState::new();
        d.vax_running = true;
        d.room = COMPUTER_ROOM;
        play(&mut d, &["type", " toukmond ", "ROBERT"]);
        assert!(d.mode == Mode::UnixShell);
        assert_eq!(play(&mut d, &["ls"]), b"dungeon.c\nted.c\npaper.o.Z");
        assert_eq!(play(&mut d, &["cd .."]), b"");
        assert_eq!(play(&mut d, &["pwd"]), b"/usr");
        assert_eq!(play(&mut d, &["cd nowhere"]), b"nowhere: bad directory");
        assert_eq!(play(&mut d, &["frob x"]), b"rsh: frob: not found");
        assert_eq!(play(&mut d, &["uncompress  paper.o.Z", "ls /usr/toukmond"]), b"dungeon.c\nted.c\npaper.o");
    }
}
