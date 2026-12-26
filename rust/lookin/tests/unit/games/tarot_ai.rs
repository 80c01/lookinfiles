//! tarot_ai: whole games played by the program at 3, 4 and 5, each deal
//! ended with every card counted; bids that grow with the hand and are
//! worth taking.

use crate::support::Suite;
use lookin::games::tarot::*;
use lookin::games::tarot_ai::*;

pub const SUITE: Suite = Suite {
    name: "tarot_ai",
    display: false,
    cases: &[("games", games), ("bids", bids), ("cards", cards)],
    ..Suite::BASE
};

fn games() {
    for players in 3..=5 {
        let mut t = Tarot::new(players, 5);
        let (mut taken, mut won) = (0, 0);
        let mut by = [[0; 2]; 4];
        for _ in 0..400 {
            while step(&mut t) {}
            assert_eq!(t.phase, Phase::Over);
            assert_eq!(t.scores.iter().sum::<i32>(), 0);
            if let Some(o) = &t.outcome {
                assert!(t.hands.iter().all(Vec::is_empty));
                assert!((0..=182).contains(&o.made), "{}", o.made);
                let mut cards: Vec<Card> =
                    t.tricks.iter().flat_map(|t| t.cards.clone()).chain(t.aside.clone()).collect();
                cards.sort_unstable();
                assert!(cards.iter().copied().eq(0..DECK as u8));
                taken += 1;
                won += usize::from(o.won());
                by[t.contract as usize][usize::from(o.won())] += 1;
            }
            t.next_deal();
        }
        println!("{players} players: {taken} deals taken, {won} won, [lost, won] by contract {by:?}");
        // Neither shy nor reckless
        assert!((200..400).contains(&taken), "{players} players: {taken} taken");
        assert!((taken * 45 / 100..taken * 85 / 100).contains(&won), "{players} players: {won} won of {taken}");
    }
}

fn bids() {
    let weak: Vec<Card> = (0..18).map(|i| card(i % 4, i / 4 + 1)).collect();
    assert_eq!(choose_bid(&weak, 4), None);
    let mut strong: Vec<Card> = (PETIT + 7..=EXCUSE).collect();
    strong.extend([PETIT, card(0, 14), card(0, 13)]);
    assert_eq!(strong.len(), 18);
    assert_eq!(choose_bid(&strong, 4), Some(Contract::GuardAgainst));
    assert!(strength(&strong) > strength(&weak));
}

/// The petit is saved on a trick that is won, the Excuse played before the
/// last trick
fn cards() {
    let mut t = Tarot::new(4, 1);
    t.phase = Phase::Playing;
    t.taker = 0;
    t.contract = Contract::Guard;
    t.dog.clear();
    t.hands = [vec![], vec![], vec![], vec![PETIT, PETIT + 9], vec![]];
    // Hearts led by the taker's opponent and won by them: I am last, void
    t.trick = Trick { leader: 0, cards: vec![card(1, 3), card(1, 14), card(1, 2)] };
    t.turn = 3;
    assert_eq!(choose_card(&t), PETIT);
    t.hands[3] = vec![card(0, 5), EXCUSE];
    t.trick = Trick { leader: 0, cards: vec![card(1, 14), card(1, 5), card(1, 2)] };
    assert_eq!(choose_card(&t), EXCUSE);
}
