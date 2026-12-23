//! solitaire_deal: the deals of each level can be won (the solver's moves
//! played by the rules), are of their level and the same for the same seed;
//! moves against the rules refused.

use crate::support::Suite;
use lookin::games::game_rand::GameRand;
use lookin::games::solitaire_deal::*;

pub const SUITE: Suite = Suite {
    name: "solitaire_deal",
    display: false,
    cases: &[("levels", levels), ("rules", rules), ("not_winnable", not_winnable)],
    ..Suite::BASE
};

fn levels() {
    for level in [Level::Easy, Level::Medium, Level::Hard] {
        for seed in 1..=15 {
            let deck = find_deal(level, seed);
            let mut sorted = deck;
            sorted.sort_unstable();
            assert!(sorted.iter().enumerate().all(|(i, &c)| i == c as usize), "a whole deck");
            let mut table = Table::new(&deck);
            for m in solve(&deck).expect("a way to win") {
                assert!(table.play(m), "{level:?} {seed}: {m:?}");
            }
            assert!(table.won());
            // Rated again with other games: about the same
            let wins = simple_wins(&deck, &mut GameRand::new(99));
            let range = match level {
                Level::Easy => 65..=100,
                Level::Medium => 1..=70,
                Level::Hard => 0..=15,
            };
            assert!(range.contains(&wins), "{level:?} {seed}: {wins} %");
        }
        assert_eq!(find_deal(level, 4), find_deal(level, 4));
    }
    assert_ne!(find_deal(Level::Easy, 4), find_deal(Level::Easy, 5));
}

/// The deck in order: the columns end with A, 3, 6 and 10 of spades, 2 and 8
/// of hearts, 2 of diamonds
fn rules() {
    let deck: Deck = std::array::from_fn(|i| i as u8);
    let mut t = Table::new(&deck);
    assert_eq!((0..7).map(|i| t.column_len(i)).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6, 7]);
    let col = Source::Column;
    assert!(!t.play(Move::Foundation(col(1)))); // 3 of spades: no Ace yet
    assert!(!t.play(Move::Foundation(Source::Stock(0)))); // not in the stock
    assert!(!t.play(Move::Foundation(col(7))));
    assert!(!t.play(Move::Column { from: col(0), count: 1, to: 0 }));
    assert!(!t.play(Move::Column { from: col(4), count: 2, to: 1 })); // one is face down
    assert!(!t.play(Move::Column { from: col(4), count: 0, to: 1 }));
    assert!(t.play(Move::Column { from: col(4), count: 1, to: 1 })); // 2 of hearts on 3 of spades
    assert!(t.play(Move::Column { from: col(0), count: 1, to: 1 })); // Ace of spades on it
    assert_eq!((t.column_len(0), t.column_len(1), t.column_len(4)), (0, 4, 4));
    assert!(!t.play(Move::Column { from: col(3), count: 1, to: 0 })); // no King
    assert!(t.play(Move::Column { from: Source::Stock(38), count: 1, to: 0 })); // King of diamonds
    assert!(!t.play(Move::Column { from: Source::Stock(38), count: 1, to: 0 })); // gone
    assert!(t.play(Move::Foundation(col(1))));
    assert_eq!(t.foundations(), [1, 0, 0, 0]);
    assert!(!t.won());
}

/// Some deals are given up, most are not (about a quarter)
fn not_winnable() {
    let mut rand = GameRand::new(1);
    let lost = (0..60).map(|_| shuffled(&mut rand)).filter(|d| solve(d).is_none()).count();
    assert!((3..=30).contains(&lost), "{lost}");
}
