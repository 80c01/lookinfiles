//! game_rand: the sequences of glibc's rand() after srand() (the values
//! printed by a C program on glibc), srand(0) as srand(1), the thread's
//! generator unseeded as srand(1) and restarted by game_srand().

use crate::support::Suite;
use lookin::games::game_rand::{game_rand, game_rand_start, game_srand, GameRand};

pub const SUITE: Suite = Suite {
    name: "game_rand",
    display: false,
    cases: &[("glibc_sequences", glibc_sequences), ("thread_generator", thread_generator), ("start", start)],
    ..Suite::BASE
};

/// The first five draws of seed, and the 100000th after them
fn check(seed: u32, first: [i32; 5], last: i32) {
    let mut g = GameRand::new(seed);
    let got: Vec<i32> = (0..5).map(|_| g.rand()).collect();
    assert_eq!(got, first, "seed {seed}");
    let mut x = 0;
    for _ in 0..100000 {
        x = g.rand();
    }
    assert_eq!(x, last, "seed {seed}");
}

fn glibc_sequences() {
    check(1, [1804289383, 846930886, 1681692777, 1714636915, 1957747793], 1560208263);
    check(0, [1804289383, 846930886, 1681692777, 1714636915, 1957747793], 1560208263);
    check(7, [1045618677, 1863967299, 1272579899, 461085871, 21961325], 985474889);
    check(11, [1989311423, 1130649494, 665249397, 1078488845, 1618703403], 1928807639);
    check(u32::MAX, [254925627, 1205188300, 366127624, 1401405153, 76053476], 812921909);
}

fn thread_generator() {
    // A thread of its own: unseeded, as srand(1)
    std::thread::spawn(|| {
        assert_eq!(game_rand(), 1804289383);
        assert_eq!(game_rand(), 846930886);
    })
    .join()
    .unwrap();
    game_srand(7);
    assert_eq!(game_rand(), 1045618677);
    assert_eq!(game_rand(), 1863967299);
    game_srand(7);
    assert_eq!(game_rand(), 1045618677);
}

/// Each launch has a sequence of its own: over 8 of them, not all the same
/// (one chance in 2^224)
fn start() {
    let draws = || {
        game_rand_start();
        [game_rand(), game_rand(), game_rand()]
    };
    let first = draws();
    assert!((1..8).any(|_| draws() != first));
}
