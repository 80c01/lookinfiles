//! tarot: the cards and their values, the auction, the called king, the dog,
//! the cards that may be played, the handfuls and the score (contracts,
//! Excuse, trump 1 in the last trick, slam, partner).

use crate::support::Suite;
use lookin::games::tarot::*;

pub const SUITE: Suite = Suite {
    name: "tarot",
    display: false,
    cases: &[
        ("deck", deck),
        ("deals", deals),
        ("auction", auction),
        ("call", call),
        ("dog", dog),
        ("follow", follow),
        ("handful", handful),
        ("score", score),
        ("score_excuse", score_excuse),
        ("score_petit_and_slam", score_petit_and_slam),
        ("score_five", score_five),
    ],
    ..Suite::BASE
};

fn trump(n: u8) -> Card {
    PETIT + n - 1
}

fn deck() {
    assert_eq!((0..DECK as u8).map(half_points).sum::<i32>(), 182);
    assert_eq!((0..DECK as u8).filter(|&c| suit(c) == TRUMP).count(), 21);
    assert_eq!((suit(EXCUSE), rank(EXCUSE)), (FOOL, 0));
    assert_eq!((rank(PETIT), rank(TRUMP_21)), (1, 21));
    assert_eq!([14, 13, 12, 11, 10].map(|r| half_points(card(3, r))), [9, 7, 5, 3, 1]);
    assert_eq!((suit(card(3, 14)), rank(card(3, 14))), (3, 14));
    assert_eq!(half_points(trump(20)), 1);
}

fn deals() {
    for (players, each, dog) in [(3, 24, 6), (4, 18, 6), (5, 15, 3)] {
        let mut t = Tarot::new(players, 3);
        for _ in 0..200 {
            assert!(t.hands[..players].iter().all(|h| h.len() == each && !lone_petit(h)));
            assert_eq!(t.dog.len(), dog);
            let mut all: Vec<Card> = t.hands.iter().flatten().chain(&t.dog).copied().collect();
            all.sort_unstable();
            assert!(all.iter().copied().eq(0..DECK as u8));
            let dealer = t.dealer;
            t.next_deal();
            assert_eq!(t.dealer, (dealer + 1) % players);
        }
    }
    assert!(lone_petit(&[1, 2, PETIT]));
    assert!(!lone_petit(&[1, PETIT, EXCUSE]));
    assert!(!lone_petit(&[1, PETIT, trump(9)]));
}

fn auction() {
    let mut t = Tarot::new(4, 1);
    let first = t.turn;
    assert_eq!(first, (t.dealer + 1) % 4);
    assert!(t.bid(Some(Contract::Small)));
    assert!(!t.bid(Some(Contract::Small)));
    assert!(t.bid(None));
    assert!(t.bid(Some(Contract::Guard)));
    assert_eq!(t.phase, Phase::Bidding);
    assert!(t.bid(None));
    assert_eq!((t.phase, t.taker, t.contract), (Phase::Discarding, (first + 2) % 4, Contract::Guard));
    assert_eq!(t.hands[t.taker].len(), 24);

    // Everybody passes
    t.next_deal();
    for _ in 0..4 {
        assert!(t.bid(None));
    }
    assert_eq!((t.phase, t.outcome.is_none()), (Phase::Over, true));

    // Nothing goes over a Guard Against; the dog stays unseen
    t.next_deal();
    assert!(t.bid(Some(Contract::GuardAgainst)));
    assert_eq!((t.phase, t.turn), (Phase::Playing, (t.dealer + 1) % 4));
    assert_eq!(t.aside, t.dog);
}

fn call() {
    let mut t = Tarot::new(5, 1);
    // Seat s holds the king of suit s - 1; seat 0 none
    t.hands = std::array::from_fn(|s| if s == 0 { vec![1, 2] } else { vec![card(s as u8 - 1, 14), 3] });
    t.turn = 0;
    t.bids = [None, Some(None), Some(None), Some(None), Some(None)];
    assert!(t.bid(Some(Contract::GuardWithout)));
    assert_eq!(t.phase, Phase::Calling);
    assert!(!t.call(card(0, 13)));
    t.hands[0] = (0..4).map(|s| card(s, 14)).collect();
    assert_eq!(t.callable(), (0..4).map(|s| card(s, 13)).collect::<Vec<_>>());
    t.hands[0] = vec![1, 2];
    assert!(t.call(card(2, 14)));
    assert_eq!((t.phase, t.partner), (Phase::Playing, Some(3)));
    assert!(!t.sides_known());
    // The suit called is not led in the first trick, but by the king
    t.turn = 3;
    t.trick.leader = 3;
    t.hands[3] = vec![5, card(2, 4), card(2, 14)];
    assert_eq!(t.legal(), [5, card(2, 14)]);
    assert!(t.play(card(2, 14)));
    assert!(t.sides_known());
}

fn dog() {
    let mut t = Tarot::new(4, 1);
    t.phase = Phase::Discarding;
    t.taker = 0;
    t.turn = 0;
    let mut hand = vec![card(0, 1), card(0, 2), card(0, 3), card(1, 13), card(1, 12), card(0, 14), PETIT, EXCUSE];
    hand.extend((2..=17).map(trump));
    t.hands[0] = hand;
    let five = [card(0, 1), card(0, 2), card(0, 3), card(1, 13), card(1, 12)];
    assert!(!t.can_discard(&[], card(0, 14)));
    assert!(!t.can_discard(&[], PETIT));
    assert!(!t.can_discard(&[], EXCUSE));
    // Five plain cards for six: one trump may go
    assert!(t.can_discard(&[], trump(5)));
    assert!(!t.can_discard(&[trump(5)], trump(6)));
    assert!(!t.discard(&five));
    let mut six = five.to_vec();
    six.push(trump(5));
    assert!(t.discard(&six));
    assert_eq!((t.hands[0].len(), t.phase), (18, Phase::Playing));
    // Enough plain cards: no trump
    t.phase = Phase::Discarding;
    t.hands[0] = (0..10).chain([trump(5)]).collect();
    assert!(!t.can_discard(&[], trump(5)));
}

fn follow() {
    let hand = [card(0, 3), card(0, 9), trump(4), trump(12), EXCUSE];
    let on = |cards: &[Card]| followers(&hand, &Trick { leader: 0, cards: cards.to_vec() });
    assert_eq!(on(&[]), hand);
    assert_eq!(on(&[card(0, 5)]), [card(0, 3), card(0, 9), EXCUSE]);
    assert_eq!(on(&[card(1, 5)]), [trump(4), trump(12), EXCUSE]);
    assert_eq!(on(&[card(1, 5), trump(7)]), [trump(12), EXCUSE]); // over
    assert_eq!(on(&[trump(20)]), [trump(4), trump(12), EXCUSE]); // cannot go over
    assert_eq!(on(&[EXCUSE, card(0, 1)]), [card(0, 3), card(0, 9), EXCUSE]); // the second card leads
    assert_eq!(on(&[EXCUSE]), hand);
    let no_trump = [card(0, 3), card(2, 9)];
    assert_eq!(followers(&no_trump, &Trick { leader: 0, cards: vec![card(1, 5)] }), no_trump);

    let best = |cards: &[Card]| Trick { leader: 2, cards: cards.to_vec() }.best(4);
    assert_eq!(best(&[card(0, 5), card(1, 14), card(0, 9), EXCUSE]), Some((0, card(0, 9))));
    assert_eq!(best(&[card(0, 14), trump(1), trump(3), EXCUSE]), Some((0, trump(3))));
    assert_eq!(best(&[EXCUSE]), None);
}

fn handful() {
    let mut t = Tarot::new(4, 1);
    t.phase = Phase::Playing;
    t.turn = 0;
    t.hands[0] = (1..=9).map(trump).collect();
    assert!(t.handful(0).is_none());
    t.hands[0].push(EXCUSE);
    let h = t.handful(0).unwrap();
    assert_eq!((h.level, h.cards.len(), h.cards.contains(&EXCUSE)), (0, 10, true));
    t.hands[0] = (1..=13).map(trump).chain([EXCUSE]).collect();
    let h = t.handful(0).unwrap();
    assert_eq!((h.level, h.cards.contains(&EXCUSE)), (1, false));
    assert!(t.show_handful(0));
    assert!(!t.show_handful(0));
    // Not once a card is played
    t.handfuls.clear();
    t.trick = Trick { leader: 0, cards: vec![] };
    assert!(t.play(trump(1)));
    assert!(t.handful(0).is_none());
}

/// The score of a deal whose tricks are given: (leader, cards), the last one
/// played for real; seat 0 takes
fn scored(
    players: usize,
    contract: Contract,
    aside: &[Card],
    tricks: &[(usize, &[Card])],
    more: impl FnOnce(&mut Tarot),
) -> Outcome {
    let mut t = Tarot::new(players, 1);
    t.hands = Default::default();
    t.taker = 0;
    t.contract = contract;
    t.aside = aside.to_vec();
    t.tricks = tricks.iter().map(|&(leader, cards)| Trick { leader, cards: cards.to_vec() }).collect();
    t.trick = t.tricks.pop().unwrap();
    t.phase = Phase::TrickEnd;
    more(&mut t);
    assert!(t.collect());
    assert_eq!(t.phase, Phase::Over);
    assert_eq!(t.scores.iter().sum::<i32>(), 0);
    t.outcome.unwrap()
}

fn score() {
    // 21, four kings, three queens: 9 + 36 + 21 + 12 low cards = 78 halves
    let taker: &[(usize, &[Card])] = &[
        (0, &[trump(21), card(0, 14), card(1, 14), card(2, 14)]),
        (0, &[card(3, 14), card(3, 13), card(3, 1), card(3, 2)]),
        (0, &[trump(20), card(0, 13), card(1, 13), card(0, 1)]),
        (0, &[trump(3), trump(2), card(0, 2), card(1, 1)]),
        (1, &[trump(19), trump(4), trump(5), trump(6)]),
    ];
    let aside = [card(2, 1), card(2, 2), card(2, 3), card(2, 4)];
    let o = scored(4, Contract::Small, &aside, taker, |_| {});
    assert_eq!((o.made, o.needed, o.oudlers, o.won()), (78, 102, 1, false));
    // 12 points short: 25 + 12 to each defender
    assert_eq!(o.change, [-111, 37, 37, 37, 0]);
    let o = scored(4, Contract::Guard, &aside, taker, |_| {});
    assert_eq!(o.change, [-222, 74, 74, 74, 0]);
    // The discard of a Guard Against is the defenders'
    let o = scored(4, Contract::GuardAgainst, &aside, taker, |_| {});
    assert_eq!((o.made, o.change[1]), (74, (25 + 14) * 6));
    // Half a point short is one; a handful goes to the winners of the deal
    let o = scored(3, Contract::Small, &aside[..3], taker, |t| {
        t.players = 4;
        t.handfuls = vec![Handful { seat: 0, level: 1, cards: vec![] }];
    });
    assert_eq!((o.made, o.handful_bonus, o.change[1]), (77, 30, 25 + 13 + 30));
}

fn score_excuse() {
    let low = |s: u8| [card(s, 1), card(s, 2), card(s, 3)];
    let [a, b, c] = low(1);
    let end: (usize, &[Card]) = (1, &[card(2, 9), card(2, 1), card(2, 2), card(2, 3)]);
    // Kept by the taker for a low card, in a trick of the defenders
    let o = scored(4, Contract::Small, &[4], &[(0, &[EXCUSE, a, b, c]), end], |_| {});
    assert_eq!((o.made, o.oudlers), (1 + 9 - 1, 1));
    // Kept by a defender, in a trick of the taker
    let o = scored(4, Contract::Small, &[4], &[(0, &[c, EXCUSE, a, b]), end], |_| {});
    assert_eq!((o.made, o.oudlers), (1 + 3 + 1, 0));
    // Lost in the last trick
    let o = scored(4, Contract::Small, &[4], &[(0, &[c, card(3, 1), a, b]), end, (0, &[EXCUSE, a, b, c])], |_| {});
    assert_eq!((o.made, o.oudlers), (1 + 4, 0));
    let o = scored(4, Contract::Small, &[4], &[(0, &[9, 1, 2, 3]), end, (0, &[c, EXCUSE, a, b])], |_| {});
    assert_eq!((o.made, o.oudlers), (1 + 4 + 3 + 9, 1));
}

fn score_petit_and_slam() {
    let first: (usize, &[Card]) = (1, &[card(2, 9), card(2, 1), card(2, 2), card(2, 3)]);
    // The trump 1 in the last trick, for the taker
    let o = scored(4, Contract::Guard, &[], &[first, (0, &[PETIT, 1, 2, 3])], |_| {});
    assert_eq!((o.petit_last, o.slam, o.made), (Some(true), None, 12));
    assert_eq!(o.change[1], (25 + (102 - 12) / 2 - 10) * 2);
    // Taken by the defenders
    let o = scored(4, Contract::Guard, &[4], &[(0, &[9, 1, 2, 3]), (0, &[PETIT, trump(2), 5, 6])], |_| {});
    assert_eq!((o.petit_last, o.slam), (Some(false), None));
    // Every trick, the Excuse last: it takes it, the trump 1 counts before
    let o = scored(
        4,
        Contract::Small,
        &[4],
        &[(0, &[9, 1, 2, 3]), (0, &[PETIT, 5, 6, 7]), (0, &[EXCUSE, 10, 11, 12])],
        |_| {},
    );
    assert_eq!((o.petit_last, o.slam, o.oudlers), (Some(true), Some(true), 2));
    // Every trick to the defenders
    let o = scored(4, Contract::Small, &[4], &[first], |_| {});
    assert_eq!((o.slam, o.made), (Some(false), 1));
    assert_eq!(o.change[1], 25 + 56 + 200); // 55.5 short
}

fn score_five() {
    let tricks: &[(usize, &[Card])] =
        &[(3, &[card(0, 14), card(0, 1), card(0, 2), card(0, 3), card(0, 4)]), (1, &[card(1, 9), 1, 2, 3, 4])];
    let o = scored(5, Contract::Small, &[20], tricks, |t| t.partner = Some(3));
    assert_eq!(o.made, 9 + 4 + 1);
    let each = 25 + 49;
    assert_eq!(o.change, [-2 * each, each, each, -each, each]);
    // Alone against four
    let o = scored(5, Contract::Small, &[20], tricks, |_| {});
    let each = 25 + 56 + 200;
    assert_eq!(o.change, [-4 * each, each, each, each, each]);
}
