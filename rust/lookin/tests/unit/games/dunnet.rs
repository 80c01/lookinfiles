//! dunnet: the opening and the first commands, the hazards and restart, a
//! full walkthrough to victory.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::games::dunnet::*;

pub const SUITE: Suite = Suite {
    name: "dunnet",
    display: false,
    cases: &[
        ("opening_and_dig_cpu", opening_and_dig_cpu),
        ("hazards_and_restart", hazards_and_restart),
        ("full_walkthrough_to_victory", full_walkthrough_to_victory),
    ],
    ..Suite::BASE
};

/// The output of a command
fn command(d: *mut DunnetState, cmd: &str) -> String {
    let c = cstr(cmd);
    // SAFETY: a live game, a C string; the output is handed over
    unsafe { owned(dunnet_command(d, c.as_ptr())) }.unwrap()
}

/// assert_cmd_contains()
fn contains(d: *mut DunnetState, cmd: &str, expected: &str) {
    let out = command(d, cmd);
    assert!(out.contains(expected), "Command '{cmd}' output:\n{out}\ndid not contain:\n{expected}");
}

fn prompt(d: *mut DunnetState) -> &'static str {
    // SAFETY: a live game; the prompt is static
    unsafe { borrowed(dunnet_prompt(d)) }.unwrap()
}

fn score(d: *mut DunnetState) -> i32 {
    // SAFETY: a live game
    unsafe { dunnet_score(d) }
}

fn is_over(d: *mut DunnetState) -> bool {
    // SAFETY: a live game
    unsafe { dunnet_is_over(d) != 0 }
}

fn is_password_prompt(d: *mut DunnetState) -> bool {
    // SAFETY: a live game
    unsafe { dunnet_is_password_prompt(d) != 0 }
}

fn free(d: *mut DunnetState) {
    // SAFETY: a game of dunnet_new(), not used after
    unsafe { dunnet_free(d) };
}

fn opening_and_dig_cpu() {
    let d = dunnet_new();
    // SAFETY: a live game; the text is handed over
    let open = unsafe { owned(dunnet_opening_text(d)) }.unwrap();
    assert!(open.contains("Dead end"));
    assert!(open.contains("There is a shovel here."));
    assert_eq!(prompt(d), ">");

    contains(d, "dig", "nothing with which to dig");
    contains(d, "get shovel", "Taken.");
    contains(d, "dig", "You think you found something.");
    contains(d, "look", "There is a CPU card here.");
    contains(d, "get cpu", "Taken.");
    contains(d, "examine cpu", "2 Megabytes of");
    contains(d, "i", "A computer board");

    free(d);
}

fn hazards_and_restart() {
    let d = dunnet_new();

    // Shaking a palm tree drops a fatal coconut
    contains(d, "climb tree", "two feet up the tree");
    contains(d, "shake tree", "coconut");
    assert!(is_over(d));

    // Restart brings the player back to Dead end
    contains(d, "restart", "Dead end");
    assert!(!is_over(d));

    // Walking past the bear without feeding it is fatal
    contains(d, "e", "E/W Dirt road");
    contains(d, "e", "Fork");
    contains(d, "se", "ferocious bear");
    contains(d, "se", "tearing your head off");
    assert!(is_over(d));

    free(d);
}

fn full_walkthrough_to_victory() {
    let d = dunnet_new();

    // 1. Forest & Old Building
    contains(d, "get shovel", "Taken.");
    contains(d, "dig", "found something");
    contains(d, "get card", "Taken.");
    contains(d, "e", "E/W Dirt road");
    contains(d, "e", "Fork");
    contains(d, "ne", "There is some food here.");
    contains(d, "get food", "Taken.");
    contains(d, "sw", "Fork");
    contains(d, "se", "ferocious bear");
    contains(d, "feed bear", "left something behind");
    contains(d, "get key", "Taken.");
    contains(d, "se", "emerald bracelet");
    contains(d, "get bracelet", "Taken.");
    contains(d, "nw", "SE/NW road");
    contains(d, "nw", "Fork");
    contains(d, "ne", "NE/SW road");
    contains(d, "ne", "End of road");
    contains(d, "ne", "Old Building hallway");
    contains(d, "get lamp", "Taken.");
    contains(d, "e", "Mailroom");
    contains(d, "examine bins", "Robert");
    contains(d, "w", "Old Building hallway");
    contains(d, "w", "Computer room");

    // 2. VAX 'pokey', UNIX shell, FTP & rlogin to gamma
    contains(d, "put cpu in vax", "springs to life");
    assert_eq!(score(d), 10);
    contains(d, "type", "UNIX System V");
    assert_eq!(prompt(d), "login: ");
    assert!(!is_password_prompt(d));

    command(d, "toukmond");
    assert_eq!(prompt(d), "Password: ");
    assert!(is_password_prompt(d));

    contains(d, "robert", "Welcome to Unix");
    assert_eq!(prompt(d), "$ ");

    contains(d, "ls", "paper.o.Z");
    contains(d, "ls", "lamp.o");
    contains(d, "ls", "bracelet.o");
    command(d, "uncompress paper.o.Z");
    contains(d, "cat paper.o", "worms");
    contains(d, "cat paper.o", "458");

    contains(d, "ftp gamma", "Connected to gamma");
    assert_eq!(prompt(d), "Name (gamma:toukmond): ");
    contains(d, "anonymous", "Guest login ok");
    assert!(is_password_prompt(d));
    contains(d, "toukmond@pokey", "access restrictions apply");
    assert_eq!(prompt(d), "ftp> ");
    contains(d, "binary", "Type set to I");
    contains(d, "send lamp.o", "Transfer complete");
    contains(d, "send bracelet.o", "Transfer complete");
    contains(d, "quit", "Goodbye");
    assert_eq!(prompt(d), "$ ");

    command(d, "rlogin gamma");
    assert!(is_password_prompt(d));
    contains(d, "worms", "Receiving room");
    assert_eq!(prompt(d), ">");

    // 3. Caves, Lake, Sauna & Maze
    contains(d, "get all", "Taken.");
    contains(d, "turn on lamp", "lamp is now on");
    contains(d, "e", "N/S-E/W junction");
    contains(d, "n", "Weight room");
    contains(d, "get preserver", "Taken.");
    contains(d, "n", "Lakefront");
    contains(d, "swim", "In lake");
    contains(d, "get amethyst", "Taken.");
    contains(d, "n", "Rocky ledge");
    contains(d, "get all", "Taken.");
    contains(d, "s", "In lake");
    contains(d, "s", "Lakefront");
    contains(d, "s", "Weight room");
    contains(d, "s", "N/S-E/W junction");

    // Explore Maze for silver bar, floppy disk and jeweled egg
    contains(d, "s", "Maze");
    contains(d, "e", "Maze");
    contains(d, "get silver", "Taken.");
    contains(d, "get floppy", "Taken.");
    contains(d, "s", "Maze");
    contains(d, "get egg", "Taken.");
    contains(d, "d", "Mud room");
    contains(d, "get coins", "Taken.");
    contains(d, "u", "Museum lobby");

    // Go south to Cracked cave wall, blast it, and visit Sauna to melt wax into diamond
    contains(d, "s", "Cracked cave wall");
    contains(d, "use nitro", "BOOOOM!");
    contains(d, "w", "Cave hallway");
    contains(d, "n", "Sauna");
    contains(d, "turn dial", "luke warm");
    contains(d, "turn dial", "comfortably hot");
    contains(d, "turn dial", "sparkling diamond");
    contains(d, "s", "Cave hallway");
    contains(d, "e", "Cracked cave wall");
    contains(d, "n", "Museum lobby");

    // 4. Computer Exhibit: unlock ruby (458) and run RESET.EXE on IBM PC
    contains(d, "e", "Computer exhibit");
    contains(d, "dial 458", "glittering ruby");
    contains(d, "get ruby", "Taken.");
    contains(d, "put floppy in pc", "drive A:");
    contains(d, "type", "IBM Personal Computer DOS");
    assert_eq!(prompt(d), "A>");
    contains(d, "reset", "Subway power grid online");
    contains(d, "exit", "step away from the PC");
    assert_eq!(prompt(d), ">");

    // 5. Score the 7 treasures in the Restroom
    contains(d, "w", "Museum lobby");
    contains(d, "w", "Restroom");
    contains(d, "put bracelet in urinal", "urinal");
    contains(d, "put amethyst in urinal", "urinal");
    contains(d, "put diamond in urinal", "urinal");
    contains(d, "put silver in urinal", "urinal");
    contains(d, "put egg in urinal", "urinal");
    contains(d, "put coins in urinal", "urinal");
    contains(d, "put ruby in urinal", "urinal");
    contains(d, "flush", "Whoooosh!");
    assert_eq!(score(d), 80);

    // 6. Subway Train & Endgame
    contains(d, "e", "Museum lobby");
    contains(d, "n", "Subway station");
    contains(d, "n", "Endgame hallway");
    contains(d, "answer robert", "Correct!");
    contains(d, "answer worms", "Correct!");
    contains(d, "answer 2", "Endgame Treasure Vault");
    assert_eq!(score(d), 90);

    contains(d, "n", "Endgame treasure room");
    contains(d, "get mona", "Taken.");
    contains(d, "put mona in pedestal", "Congratulations!");
    assert_eq!(score(d), dunnet_max_score());
    assert!(is_over(d));

    free(d);
}
