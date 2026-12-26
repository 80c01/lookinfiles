//! Dunnet's world (games/dunnet.rs): rooms, directions, objects and
//! their starting places.

#![forbid(unsafe_code)]

use std::ffi::c_int;

pub(super) const MAX_SCORE: c_int = 100;

// Rooms (DunRoomId)
pub(super) const DEAD_END: c_int = 0;
pub(super) const EW_DIRT_ROAD: c_int = 1;
pub(super) const FORK: c_int = 2;
pub(super) const NE_SW_ROAD: c_int = 3;
pub(super) const END_OF_ROAD: c_int = 4;
pub(super) const SE_NW_ROAD: c_int = 5;
pub(super) const HIDDEN_AREA: c_int = 6;
pub(super) const HIGH_CLIFF: c_int = 7;
pub(super) const BUILDING_HALLWAY: c_int = 8;
pub(super) const MAILROOM: c_int = 9;
pub(super) const COMPUTER_ROOM: c_int = 10;
pub(super) const RECEIVING_ROOM: c_int = 11;
pub(super) const NS_EW_TUNNEL: c_int = 12;
pub(super) const WEIGHT_ROOM: c_int = 13;
pub(super) const LAKEFRONT: c_int = 14;
pub(super) const IN_LAKE: c_int = 15;
pub(super) const NITRO_ROOM: c_int = 16;
pub(super) const SAUNA_ENTRANCE: c_int = 17;
pub(super) const SAUNA: c_int = 18;
pub(super) const CAVE_WALL: c_int = 19;
pub(super) const MAZE_1: c_int = 20;
pub(super) const MAZE_2: c_int = 21;
pub(super) const MAZE_3: c_int = 22;
pub(super) const MUD_ROOM: c_int = 23;
pub(super) const MUSEUM_LOBBY: c_int = 24;
pub(super) const RESTROOM: c_int = 25;
pub(super) const COMPUTER_MUSEUM: c_int = 26;
pub(super) const TRAIN_STATION: c_int = 27;
pub(super) const ENDGAME_HALL: c_int = 28;
pub(super) const ENDGAME_TREASURE: c_int = 29;
pub(super) const ROOM_COUNT: usize = 30;

// Directions (DunDir)
pub(super) const DIR_N: usize = 0;
pub(super) const DIR_S: usize = 1;
pub(super) const DIR_E: usize = 2;
pub(super) const DIR_W: usize = 3;
pub(super) const DIR_NE: usize = 4;
pub(super) const DIR_SE: usize = 5;
pub(super) const DIR_NW: usize = 6;
pub(super) const DIR_SW: usize = 7;
pub(super) const DIR_U: usize = 8;
pub(super) const DIR_D: usize = 9;
pub(super) const DIR_IN: usize = 10;
pub(super) const DIR_OUT: usize = 11;
pub(super) const DIR_COUNT: usize = 12;

// Objects (DunObjId)
pub(super) const OBJ_SHOVEL: usize = 0;
pub(super) const OBJ_CPU: usize = 1;
pub(super) const OBJ_FOOD: usize = 3;
pub(super) const OBJ_BEAR: usize = 4;
pub(super) const OBJ_KEY: usize = 5;
pub(super) const OBJ_LAMP: usize = 7;
pub(super) const OBJ_STRANGE: usize = 8;
pub(super) const OBJ_WEIGHT: usize = 9;
pub(super) const OBJ_PRESERVER: usize = 10;
pub(super) const OBJ_NITRO: usize = 12;
pub(super) const OBJ_WAX: usize = 13;
pub(super) const OBJ_DIAMOND: usize = 14;
pub(super) const OBJ_FLOPPY: usize = 16;
pub(super) const OBJ_RUBY: usize = 19;
pub(super) const OBJ_MONA_LISA: usize = 20;
pub(super) const OBJ_PAPER: usize = 21;
pub(super) const OBJ_COUNT: usize = 22;

pub(super) const LOC_INVENTORY: c_int = -1;
pub(super) const LOC_NOWHERE: c_int = -2;
pub(super) const LOC_URINAL: c_int = -3;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Dungeon,
    UnixLogin,
    UnixPass,
    UnixShell,
    FtpUser,
    FtpPass,
    FtpCmd,
    RloginPass,
    Dos,
}

pub(super) struct RoomDef {
    pub(super) title: &'static str,
    pub(super) desc: &'static str,
    pub(super) dark: bool,
    pub(super) exits: [c_int; DIR_COUNT],
}

pub(super) struct ObjDef {
    pub(super) id_word: &'static str,          // primary noun
    pub(super) alt_word: Option<&'static str>, // secondary noun
    pub(super) extra_word: Option<&'static str>,
    pub(super) room_desc: &'static str,
    pub(super) inv_desc: &'static str,
    pub(super) examine: &'static str,
    pub(super) unix_file: Option<&'static str>, // "shovel.o" in /usr/toukmond
    pub(super) initial_loc: c_int,
    pub(super) takeable: bool,
    pub(super) treasure: bool,
}

pub(super) const X: c_int = -1;

pub(super) const ROOMS: [RoomDef; ROOM_COUNT] = [
    // DUN_ROOM_DEAD_END
    RoomDef { title: "Dead end", desc: "You are at a dead end of a dirt road. The road goes to the east.\nIn the distance you can see that it will eventually fork off. The\ntrees here are very tall royal palms, and they are spaced equidistant\nfrom each other.", dark: false, exits: [X, X, EW_DIRT_ROAD, X, X, X, X, X, X, X, X, X] },
    // DUN_ROOM_EW_DIRT_ROAD
    RoomDef { title: "E/W Dirt road", desc: "You are on the continuation of a dirt road. There are more trees on\nboth sides of you. The road continues to the east and west.", dark: false, exits: [X, X, FORK, DEAD_END, X, X, X, X, X, X, X, X] },
    // DUN_ROOM_FORK
    RoomDef { title: "Fork", desc: "You are at a fork of two passages, one to the northeast, and one to the\nsoutheast. The ground here seems very soft. You can also go back west.", dark: false, exits: [X, X, X, EW_DIRT_ROAD, NE_SW_ROAD, SE_NW_ROAD, X, X, X, X, X, X] },
    // DUN_ROOM_NE_SW_ROAD
    RoomDef { title: "NE/SW road", desc: "You are on a northeast/southwest road.", dark: false, exits: [X, X, X, X, END_OF_ROAD, X, X, FORK, X, X, X, X] },
    // DUN_ROOM_END_OF_ROAD
    RoomDef { title: "End of road", desc: "You are at the end of the road. There is a building in front of you\nto the northeast, and the road leads back to the southwest.", dark: false, exits: [X, X, X, X, BUILDING_HALLWAY, X, X, NE_SW_ROAD, X, X, BUILDING_HALLWAY, X] },
    // DUN_ROOM_SE_NW_ROAD
    RoomDef { title: "SE/NW road", desc: "You are on a southeast/northwest road.", dark: false, exits: [X, X, X, X, X, HIDDEN_AREA, FORK, X, X, X, X, X] },
    // DUN_ROOM_HIDDEN_AREA
    RoomDef { title: "Hidden area", desc: "You are in a hidden area of the forest. There are some vines here\nthat seem to cover the ground to the southwest.", dark: false, exits: [X, X, X, X, X, X, SE_NW_ROAD, HIGH_CLIFF, X, X, X, X] },
    // DUN_ROOM_HIGH_CLIFF
    RoomDef { title: "High cliff", desc: "You are on top of a high cliff. Below you is a steep drop into a\ncanyon. The only way out is to the northeast.", dark: false, exits: [X, X, X, X, HIDDEN_AREA, X, X, X, X, X, X, X] },
    // DUN_ROOM_BUILDING_HALLWAY
    RoomDef { title: "Old Building hallway", desc: "You are in the hallway of an old building. There are rooms to the east\nand west, and a door leading out to the southwest.", dark: false, exits: [X, X, MAILROOM, COMPUTER_ROOM, X, X, X, END_OF_ROAD, X, X, X, END_OF_ROAD] },
    // DUN_ROOM_MAILROOM
    RoomDef { title: "Mailroom", desc: "You are in a mailroom. There are many bins where the mail is usually\nkept. The exit is to the west.", dark: false, exits: [X, X, X, BUILDING_HALLWAY, X, X, X, X, X, X, X, BUILDING_HALLWAY] },
    // DUN_ROOM_COMPUTER_ROOM
    RoomDef { title: "Computer room", desc: "You are in a computer room. It seems like most of the equipment has\nbeen removed. There is a VAX 11/780 in front of you, however, with\none of the cabinets wide open. A sign on the front of the machine\nsays: This VAX is named 'pokey'. To type on the console, use the\n'type' command. The exit is to the east.", dark: false, exits: [X, X, BUILDING_HALLWAY, X, X, X, X, X, X, X, X, BUILDING_HALLWAY] },
    // DUN_ROOM_RECEIVING_ROOM
    RoomDef { title: "Receiving room", desc: "You are in a round stone room with a door to the east. There is a\nsign on the wall that reads: 'receiving room'.", dark: false, exits: [X, X, NS_EW_TUNNEL, X, X, X, X, X, X, X, X, X] },
    // DUN_ROOM_NS_EW_TUNNEL
    RoomDef { title: "N/S-E/W junction", desc: "You are at the intersection of two passages, one going north/south, and\nthe other going east/west. There is a garbage chute here leading down.", dark: true, exits: [WEIGHT_ROOM, MAZE_1, SAUNA_ENTRANCE, RECEIVING_ROOM, X, X, X, X, X, MUD_ROOM, MUD_ROOM, X] },
    // DUN_ROOM_WEIGHT_ROOM
    RoomDef { title: "Weight room", desc: "You are in a room with a pressure scale in the center. A hallway leads\nback to the south, and a heavy stone door leads to the north.", dark: true, exits: [LAKEFRONT, NS_EW_TUNNEL, X, X, X, X, X, X, X, X, X, X] },
    // DUN_ROOM_LAKEFRONT
    RoomDef { title: "Lakefront", desc: "You are standing on the shore of a large underground lake. A passage\nleads south, and you can swim out into the lake to the north.", dark: true, exits: [IN_LAKE, WEIGHT_ROOM, X, X, X, X, X, X, X, X, IN_LAKE, X] },
    // DUN_ROOM_IN_LAKE
    RoomDef { title: "In lake", desc: "You are floating in the middle of the underground lake. The shore is\nto the south, and a rocky ledge is to the north.", dark: true, exits: [NITRO_ROOM, LAKEFRONT, X, X, X, X, X, X, X, X, X, LAKEFRONT] },
    // DUN_ROOM_NITRO_ROOM
    RoomDef { title: "Rocky ledge", desc: "You are on a narrow rocky ledge on the north side of the lake. You\ncan re-enter the water to the south.", dark: true, exits: [X, IN_LAKE, X, X, X, X, X, X, X, X, IN_LAKE, X] },
    // DUN_ROOM_SAUNA_ENTRANCE
    RoomDef { title: "Cave hallway", desc: "You are in a rocky cave hallway. To the north is a wooden door with\nsteam coming from underneath it. The passage continues east and west.", dark: true, exits: [SAUNA, X, CAVE_WALL, NS_EW_TUNNEL, X, X, X, X, X, X, SAUNA, X] },
    // DUN_ROOM_SAUNA
    RoomDef { title: "Sauna", desc: "You are in a cedar-lined sauna. There is a dial on the wall that\ncontrols the temperature. The exit is to the south.", dark: false, exits: [X, SAUNA_ENTRANCE, X, X, X, X, X, X, X, X, X, SAUNA_ENTRANCE] },
    // DUN_ROOM_CAVE_WALL
    RoomDef { title: "Cracked cave wall", desc: "You are at the east end of the cave passage. The north wall here has\na deep crack in the rock, as if a room lies behind it. A passage\nleads back west.", dark: true, exits: [X, X, X, SAUNA_ENTRANCE, X, X, X, X, X, X, X, X] },
    // DUN_ROOM_MAZE_1
    RoomDef { title: "Maze", desc: "You are in a maze of twisty little passages, all alike.", dark: true, exits: [NS_EW_TUNNEL, MAZE_1, MAZE_2, MAZE_1, X, X, X, X, X, X, X, X] },
    // DUN_ROOM_MAZE_2
    RoomDef { title: "Maze", desc: "You are in a little maze of twisty passages, all alike.", dark: true, exits: [MAZE_2, MAZE_3, MAZE_1, MAZE_1, X, X, X, X, X, X, X, X] },
    // DUN_ROOM_MAZE_3
    RoomDef { title: "Maze", desc: "You are in a twisty little maze of passages, all alike.", dark: true, exits: [MAZE_2, MAZE_1, MAZE_2, MAZE_1, X, X, X, X, MUSEUM_LOBBY, MUD_ROOM, X, X] },
    // DUN_ROOM_MUD_ROOM
    RoomDef { title: "Mud room", desc: "You are in a damp mud room at the bottom of the garbage chute. Stairs\nlead up to the northeast into a building lobby.", dark: true, exits: [X, X, X, X, MUSEUM_LOBBY, X, X, X, MUSEUM_LOBBY, X, X, MUSEUM_LOBBY] },
    // DUN_ROOM_MUSEUM_LOBBY
    RoomDef { title: "Museum lobby", desc: "You are in the lobby of the History of Technology Museum. Exhibits\nlie to the east, a restroom is to the west, a stairway leads down\nto the mud room, a passage leads south into the caves, and a subway\nstation entrance is to the north.", dark: false, exits: [TRAIN_STATION, CAVE_WALL, COMPUTER_MUSEUM, RESTROOM, X, X, X, MUD_ROOM, X, MUD_ROOM, X, X] },
    // DUN_ROOM_RESTROOM
    RoomDef { title: "Restroom", desc: "You are in the museum restroom. There is a urinal on the wall with\na large drain pipe, and a trophy bin beside it. The exit is to the east.", dark: false, exits: [X, X, MUSEUM_LOBBY, X, X, X, X, X, X, X, X, MUSEUM_LOBBY] },
    // DUN_ROOM_COMPUTER_MUSEUM
    RoomDef { title: "Computer exhibit", desc: "You are in the Vintage Computer Exhibit. On a desk sits a working\nIBM PC XT with a 5.25-inch floppy drive, and a locked steel cabinet\nwith a 3-digit combination dial. To use the PC, type 'type'.\nThe lobby is to the west.", dark: false, exits: [X, X, X, MUSEUM_LOBBY, X, X, X, X, X, X, X, MUSEUM_LOBBY] },
    // DUN_ROOM_TRAIN_STATION
    RoomDef { title: "Subway station", desc: "You are at the museum subway platform. A sleek automated subway train\nis waiting on the tracks to the north. The museum lobby is to the south.", dark: false, exits: [ENDGAME_HALL, MUSEUM_LOBBY, X, X, X, X, X, X, X, X, ENDGAME_HALL, MUSEUM_LOBBY] },
    // DUN_ROOM_ENDGAME_HALL
    RoomDef { title: "Endgame hallway", desc: "You are in the shimmering marble hallway of the Endgame. A grand\ntreasure vault lies to the north, guarded by a voice from above.\nTo answer a question, use 'answer <word>'.", dark: false, exits: [ENDGAME_TREASURE, TRAIN_STATION, X, X, X, X, X, X, X, X, ENDGAME_TREASURE, TRAIN_STATION] },
    // DUN_ROOM_ENDGAME_TREASURE
    RoomDef { title: "Endgame treasure room", desc: "You are in the Endgame Treasure Vault! In the center is a shimmering\npedestal for the Mona Lisa. The hallway is to the south.", dark: false, exits: [X, ENDGAME_HALL, X, X, X, X, X, X, X, X, X, ENDGAME_HALL] },
];
pub(super) const OBJECTS: [ObjDef; OBJ_COUNT] = [
    // DUN_OBJ_SHOVEL
    ObjDef { id_word: "shovel", alt_word: Some("spade"), extra_word: None, room_desc: "There is a shovel here.", inv_desc: "A shovel", examine: "It is a normal shovel with a price tag attached that says $19.99.", unix_file: Some("shovel.o"), initial_loc: DEAD_END as c_int, takeable: true, treasure: false },
    // DUN_OBJ_CPU
    ObjDef { id_word: "cpu", alt_word: Some("card"), extra_word: Some("board"), room_desc: "There is a CPU card here.", inv_desc: "A computer board", examine: "The CPU board has a VAX chip on it. It seems to have 2 Megabytes of\nRAM onboard.", unix_file: Some("cpu.o"), initial_loc: LOC_NOWHERE, takeable: true, treasure: false },
    // DUN_OBJ_BOULDER
    ObjDef { id_word: "boulder", alt_word: Some("rock"), extra_word: None, room_desc: "There is a large boulder here.", inv_desc: "A boulder", examine: "It is just a boulder. It cannot be moved.", unix_file: None, initial_loc: EW_DIRT_ROAD as c_int, takeable: false, treasure: false },
    // DUN_OBJ_FOOD
    ObjDef { id_word: "food", alt_word: Some("meat"), extra_word: Some("snack"), room_desc: "There is some food here.", inv_desc: "Some food", examine: "It looks like some kind of meat. It smells quite bad.", unix_file: Some("food.o"), initial_loc: NE_SW_ROAD as c_int, takeable: true, treasure: false },
    // DUN_OBJ_BEAR
    ObjDef { id_word: "bear", alt_word: Some("grizzly"), extra_word: None, room_desc: "There is a ferocious bear here!", inv_desc: "A bear", examine: "It is a large brown bear. It looks very hungry.", unix_file: None, initial_loc: SE_NW_ROAD as c_int, takeable: false, treasure: false },
    // DUN_OBJ_KEY
    ObjDef { id_word: "key", alt_word: Some("brass"), extra_word: None, room_desc: "There is a shiny brass key here.", inv_desc: "A brass key", examine: "It is a shiny brass key with teeth cut for an old building lock.", unix_file: Some("key.o"), initial_loc: LOC_NOWHERE, takeable: true, treasure: false },
    // DUN_OBJ_BRACELET
    ObjDef { id_word: "bracelet", alt_word: Some("emerald"), extra_word: None, room_desc: "There is an emerald bracelet here.", inv_desc: "An emerald bracelet", examine: "It is a beautiful bracelet studded with glowing green emeralds.", unix_file: Some("bracelet.o"), initial_loc: HIDDEN_AREA as c_int, takeable: true, treasure: true },
    // DUN_OBJ_LAMP
    ObjDef { id_word: "lamp", alt_word: Some("lantern"), extra_word: Some("light"), room_desc: "There is a shiny brass lamp nearby.", inv_desc: "A lamp", examine: "It is a battery-powered brass lamp.", unix_file: Some("lamp.o"), initial_loc: BUILDING_HALLWAY as c_int, takeable: true, treasure: false },
    // DUN_OBJ_STRANGE
    ObjDef { id_word: "strange", alt_word: Some("object"), extra_word: Some("junk"), room_desc: "There is a strange looking object here.", inv_desc: "A strange object", examine: "It looks like an object mangled by an ASCII-mode FTP transfer.", unix_file: None, initial_loc: LOC_NOWHERE, takeable: true, treasure: false },
    // DUN_OBJ_WEIGHT
    ObjDef { id_word: "weight", alt_word: Some("ten"), extra_word: None, room_desc: "There is a 10 pound weight here.", inv_desc: "A 10 pound weight", examine: "It is a heavy cast-iron 10 pound weight.", unix_file: Some("weight.o"), initial_loc: WEIGHT_ROOM as c_int, takeable: true, treasure: false },
    // DUN_OBJ_PRESERVER
    ObjDef { id_word: "preserver", alt_word: Some("life"), extra_word: Some("vest"), room_desc: "There is a life preserver here.", inv_desc: "A life preserver", examine: "It is an orange flotation ring that says S.S. Minnow.", unix_file: Some("preserver.o"), initial_loc: WEIGHT_ROOM as c_int, takeable: true, treasure: false },
    // DUN_OBJ_AMETHYST
    ObjDef { id_word: "amethyst", alt_word: Some("gem"), extra_word: None, room_desc: "There is an amethyst here.", inv_desc: "An amethyst", examine: "It is a deep purple amethyst crystal of museum quality.", unix_file: Some("amethyst.o"), initial_loc: IN_LAKE as c_int, takeable: true, treasure: true },
    // DUN_OBJ_NITRO
    ObjDef { id_word: "nitroglycerin", alt_word: Some("nitro"), extra_word: Some("canister"), room_desc: "There is a canister of nitroglycerin here.", inv_desc: "Some nitroglycerin", examine: "It is a shock-sensitive canister of liquid nitroglycerin.", unix_file: Some("nitro.o"), initial_loc: NITRO_ROOM as c_int, takeable: true, treasure: false },
    // DUN_OBJ_WAX
    ObjDef { id_word: "wax", alt_word: Some("statuette"), extra_word: Some("candle"), room_desc: "There is a wax statuette here.", inv_desc: "A wax statuette", examine: "It is a small statuette molded out of soft paraffin wax. Something\nhard glints inside it.", unix_file: Some("wax.o"), initial_loc: NITRO_ROOM as c_int, takeable: true, treasure: false },
    // DUN_OBJ_DIAMOND
    ObjDef { id_word: "diamond", alt_word: Some("jewel"), extra_word: None, room_desc: "There is a diamond here.", inv_desc: "A diamond", examine: "It is a flawless, brilliant-cut diamond.", unix_file: Some("diamond.o"), initial_loc: LOC_NOWHERE, takeable: true, treasure: true },
    // DUN_OBJ_SILVER
    ObjDef { id_word: "silver", alt_word: Some("bar"), extra_word: Some("platinum"), room_desc: "There is a silver bar here.", inv_desc: "A silver bar", examine: "It is a heavy bullion bar of pure gleaming silver.", unix_file: Some("silver.o"), initial_loc: MAZE_2 as c_int, takeable: true, treasure: true },
    // DUN_OBJ_FLOPPY
    ObjDef { id_word: "floppy", alt_word: Some("disk"), extra_word: Some("diskette"), room_desc: "There is a floppy disk here.", inv_desc: "A floppy disk", examine: "It is a 5.25-inch PC-DOS boot diskette labeled 'SUBWAY RESET'.", unix_file: Some("floppy.o"), initial_loc: MAZE_2 as c_int, takeable: true, treasure: false },
    // DUN_OBJ_EGG
    ObjDef { id_word: "egg", alt_word: Some("jeweled"), extra_word: None, room_desc: "There is a jeweled egg here.", inv_desc: "A jeweled egg", examine: "It is an ornate Faberge-style egg encrusted with gold filigree.", unix_file: Some("egg.o"), initial_loc: MAZE_3 as c_int, takeable: true, treasure: true },
    // DUN_OBJ_COINS
    ObjDef { id_word: "coins", alt_word: Some("gold"), extra_word: Some("coin"), room_desc: "There are some gold coins here.", inv_desc: "Some gold coins", examine: "They are rare doubloons minted in solid gold.", unix_file: Some("coins.o"), initial_loc: MUD_ROOM as c_int, takeable: true, treasure: true },
    // DUN_OBJ_RUBY
    ObjDef { id_word: "ruby", alt_word: Some("stone"), extra_word: None, room_desc: "There is a glittering ruby here.", inv_desc: "A ruby", examine: "It is a crimson pigeon-blood ruby.", unix_file: Some("ruby.o"), initial_loc: LOC_NOWHERE, takeable: true, treasure: true },
    // DUN_OBJ_MONA_LISA
    ObjDef { id_word: "mona", alt_word: Some("lisa"), extra_word: Some("painting"), room_desc: "The Mona Lisa is here.", inv_desc: "The Mona Lisa", examine: "Leonardo da Vinci's masterpiece, smiling enigmatically at you.", unix_file: Some("mona.o"), initial_loc: ENDGAME_TREASURE as c_int, takeable: true, treasure: true },
    // DUN_OBJ_PAPER
    ObjDef { id_word: "paper", alt_word: Some("slip"), extra_word: Some("note"), room_desc: "There is a slip of paper here.", inv_desc: "A slip of paper", examine: "The paper says: 'Remember, the password to rlogin to gamma is worms.\nAlso, the combination to the museum cabinet is 458.'", unix_file: None, initial_loc: LOC_NOWHERE, takeable: true, treasure: false },
];
pub(super) const ENDGAME_QUESTIONS: [&str; 3] = [
    "A booming voice asks:\n'What is the password on the VAX named pokey?'",
    "The voice speaks again:\n'What is the password to rlogin to gamma?'",
    "The voice asks one final question:\n'How many megabytes of RAM are on the VAX CPU board?'",
];
