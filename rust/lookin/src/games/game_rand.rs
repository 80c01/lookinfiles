//! The random numbers of the games (games/game_rand.rs): the sequence of
//! glibc's rand() and srand() (its default TYPE_3 generator, an additive
//! feedback over 34 words), so that the games draw what they drew when they
//! called the C library, without calling it. One state per thread, as the C
//! library has one per process, shared by every game, unseeded as srand(1).
//! The C never seeded it: every launch dealt the same cards. The application
//! now does at startup (game_rand_start()).

#![forbid(unsafe_code)]

use std::cell::RefCell;

/// The words the next draw reads: r[i - 31] and r[i - 3]
const DEG: usize = 31;
const SEP: usize = 3;

/// The generator: the last 34 words of the sequence, in a ring
pub struct GameRand {
    ring: [u32; DEG + SEP],
    next: usize,
}

impl GameRand {
    /// The generator of srand(seed)
    pub fn new(seed: u32) -> GameRand {
        let mut r = [0u32; DEG + SEP];
        // srand(0) is srand(1)
        r[0] = if seed == 0 { 1 } else { seed };
        for i in 1..DEG {
            // 16807 * r[i - 1] % 2147483647, without overflow (Schrage), on
            // the signed word, as glibc
            let prev = r[i - 1] as i32 as i64;
            let (hi, lo) = (prev / 127773, prev % 127773);
            let mut word = 16807 * lo - 2836 * hi;
            if word < 0 {
                word += 2147483647;
            }
            r[i] = word as u32;
        }
        for i in DEG..DEG + SEP {
            r[i] = r[i - DEG];
        }
        let mut g = GameRand { ring: r, next: 0 };
        // The first 310 words are dropped
        for _ in 0..310 {
            g.step();
        }
        g
    }

    /// The next word of the sequence
    fn step(&mut self) -> u32 {
        let n = DEG + SEP;
        let word = self.ring[(self.next + n - DEG) % n].wrapping_add(self.ring[(self.next + n - SEP) % n]);
        self.ring[self.next] = word;
        self.next = (self.next + 1) % n;
        word
    }

    /// rand(): 0 to 2147483647
    pub fn rand(&mut self) -> i32 {
        (self.step() >> 1) as i32
    }
}

thread_local! {
    static RAND: RefCell<GameRand> = RefCell::new(GameRand::new(1));
}

/// rand() of the games
pub fn game_rand() -> i32 {
    RAND.with(|r| r.borrow_mut().rand())
}

/// srand() of the games: the sequence restarted from seed
pub fn game_srand(seed: u32) {
    RAND.with(|r| *r.borrow_mut() = GameRand::new(seed));
}

/// Another sequence at each launch, for the application (the tests seed
/// their own)
pub fn game_rand_start() {
    game_srand(gtk4::glib::random_int());
}
