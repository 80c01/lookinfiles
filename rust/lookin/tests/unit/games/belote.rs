//! belote: the cards and their values, the deal, the two rounds of the
//! auction, the cards that may be played, the belote and the score (made,
//! failed, tied, every trick, end of the game).

use crate::support::Suite;
use lookin::games::belote::*;

pub const SUITE: Suite = Suite {
    name: "belote",
    display: false,
    cases: &[
        ("deck", deck),
        ("deals", deals),
        ("auction", auction),
        ("follow", follow),
        ("trick", trick),
        ("belote_said", belote_said),
        ("score", score),
        ("score_belote", score_belote),
        ("score_tie", score_tie),
        ("game_end", game_end),
    ],
    ..Suite::BASE
};

const S: u8 = 0;
const H: u8 = 1;
const C: u8 = 2;
const TEN: u8 = 3;
const SEVEN: u8 = 0;
const EIGHT: u8 = 1;

fn deck() {
    for trump in 0..4 {
        assert_eq!((0..DECK as u8).map(|c| points(c, trump)).sum::<i32>(), 152);
    }
    let order = |trump: u8| {
        let mut ranks: Vec<u8> = (0..8).collect();
        ranks.sort_by_key(|&r| power(card(H, r), trump));
        ranks
    };
    assert_eq!(order(S), [SEVEN, EIGHT, NINE, JACK, QUEEN, KING, TEN, ACE]);
    assert_eq!(order(H), [SEVEN, EIGHT, QUEEN, KING, TEN, ACE, NINE, JACK]);
    assert!(beats(card(H, SEVEN), card(S, ACE), H));
    assert!(!beats(card(S, ACE), card(H, SEVEN), H));
    assert!(!beats(card(C, ACE), card(S, SEVEN), H));
    assert_eq!(cards_of(set_of(&[3, 31, 0])).collect::<Vec<_>>(), [0, 3, 31]);
}

fn deals() {
    let mut b = Belote::new(3);
    for _ in 0..100 {
        assert!(b.hands.iter().all(|h| h.len() == 5));
        let first = b.turn;
        assert_eq!(first, next(b.dealer));
        assert!(b.bid(Some(suit(b.turned))));
        assert!(b.hands.iter().all(|h| h.len() == 8));
        assert!(b.hands[first].contains(&b.turned));
        assert_eq!(b.hands.iter().fold(0, |s, h| s | set_of(h)), u32::MAX);
        assert_eq!((b.turn, b.phase), (first, Phase::Playing));
        b.next_deal();
        assert_eq!(b.dealer, first);
    }
}

fn auction() {
    let mut b = Belote::new(1);
    let up = suit(b.turned);
    assert_eq!(b.takeable(), [up]);
    assert!(!b.bid(Some((up + 1) % 4)));
    let first = b.turn;
    assert!(b.bid(None));
    assert!(b.passed(first) && !b.passed(b.turn));
    for _ in 0..3 {
        assert!(b.bid(None));
    }
    // Second round: any other suit
    assert_eq!((b.turn, b.takeable().len()), (first, 3));
    assert!(!b.passed(first));
    assert!(!b.bid(Some(up)));
    assert!(b.bid(None));
    let taker = b.turn;
    assert!(b.bid(Some((up + 1) % 4)));
    assert_eq!((b.taker, b.trump, b.turn), (taker, (up + 1) % 4, first));
    assert!(b.hands[taker].contains(&b.turned));
    assert!(!b.bid(None));

    b.next_deal();
    for _ in 0..8 {
        assert_eq!(b.phase, Phase::Bidding);
        assert!(b.bid(None));
    }
    assert_eq!((b.phase, b.outcome, b.scores), (Phase::Over, None, [0, 0]));
}

fn follow() {
    let hand = set_of(&[card(S, SEVEN), card(S, ACE), card(H, SEVEN), card(H, JACK), card(C, TEN)]);
    let may = |hand: u32, led: Card, best: Card, partner: bool| followers(hand, led, best, partner, H);
    // The suit led, any card of it
    assert_eq!(may(hand, card(S, KING), card(S, KING), false), set_of(&[card(S, SEVEN), card(S, ACE)]));
    // Trumps led: over the best when possible, even the partner's
    assert_eq!(may(hand, card(H, NINE), card(H, NINE), true), bit(card(H, JACK)));
    assert_eq!(may(bit(card(H, SEVEN)) | bit(card(S, ACE)), card(H, NINE), card(H, NINE), false), bit(card(H, SEVEN)));
    // None of the suit: a trump, over the trumps played; free when the
    // partner holds the trick
    let short = hand & !suit_set(S);
    assert_eq!(may(short, card(S, KING), card(S, KING), false), set_of(&[card(H, SEVEN), card(H, JACK)]));
    assert_eq!(may(short, card(S, KING), card(H, NINE), false), bit(card(H, JACK)));
    assert_eq!(may(short, card(S, KING), card(S, KING), true), short);
    // Only lower trumps: one of them all the same
    let low = set_of(&[card(H, SEVEN), card(C, TEN)]);
    assert_eq!(may(low, card(S, KING), card(H, NINE), false), bit(card(H, SEVEN)));
    // Nothing to follow with
    assert_eq!(may(bit(card(C, TEN)), card(S, KING), card(S, KING), false), bit(card(C, TEN)));
}

/// A game in its play: spades, hearts, clubs and diamonds held by a seat
/// each, hearts as trumps
fn four_suits(leader: usize) -> Belote {
    let mut b = Belote::new(1);
    b.phase = Phase::Playing;
    b.trump = H;
    b.hands = std::array::from_fn(|s| (0..8).map(|r| card(s as u8, r)).collect());
    b.belote = Some(1);
    b.belote_said = 0;
    b.taker = 1;
    b.turn = leader;
    b.trick = Trick { leader, cards: Vec::new() };
    b
}

fn trick() {
    let mut b = four_suits(0);
    assert!(!b.play(card(H, ACE))); // not theirs
    assert!(!b.play(200));
    assert!(b.play(card(S, ACE)));
    assert!(!b.collect());
    assert!(b.play(card(H, SEVEN)));
    assert!(b.play(card(C, SEVEN)));
    assert!(b.play(card(3, SEVEN)));
    assert_eq!(b.phase, Phase::TrickEnd);
    assert!(!b.play(card(S, SEVEN)));
    assert!(b.collect());
    assert_eq!((b.turn, b.phase), (1, Phase::Playing));
    assert_eq!(b.won(), ([0, 11], [0, 1]));
}

fn belote_said() {
    let mut b = four_suits(1);
    let mut said = Vec::new();
    while b.phase != Phase::Over {
        if b.phase == Phase::TrickEnd {
            b.collect();
            continue;
        }
        let c = cards_of(b.legal()).last().unwrap();
        assert!(b.play(c));
        if b.turn == 2 {
            said.push(b.belote_said);
        }
    }
    // Ace, then king and queen
    assert_eq!(said, [0, 1, 2, 2, 2, 2, 2, 2]);
    let o = b.outcome.unwrap();
    assert_eq!((o.capot, o.made, o.verdict), (Some(1), [0, 272], Verdict::Made));
    assert_eq!(b.scores, [0, 272]);
}

fn score() {
    let o = settle([82, 80], [4, 4], None, 0, 0);
    assert_eq!((o.verdict, o.change, o.capot, o.held), (Verdict::Made, [82, 80], None, 0));
    let o = settle([82, 80], [4, 4], None, 1, 0);
    assert_eq!((o.verdict, o.change), (Verdict::Failed, [162, 0]));
    // Every trick
    let o = settle([162, 0], [8, 0], None, 0, 0);
    assert_eq!((o.verdict, o.change, o.capot), (Verdict::Made, [252, 0], Some(0)));
    let o = settle([162, 0], [8, 0], None, 1, 0);
    assert_eq!((o.verdict, o.change), (Verdict::Failed, [252, 0]));
}

fn score_belote() {
    // It helps its side to make the deal, or to make the other one fail
    assert_eq!(settle([72, 90], [4, 4], Some(0), 0, 0).change, [92, 90]);
    assert_eq!(settle([85, 77], [4, 4], Some(1), 0, 0).change, [0, 182]);
    // And stays with its side
    assert_eq!(settle([60, 102], [4, 4], Some(0), 0, 0).change, [20, 162]);
    assert_eq!(settle([0, 162], [0, 8], Some(0), 0, 0).change, [20, 252]);
}

fn score_tie() {
    let o = settle([81, 81], [4, 4], None, 0, 0);
    assert_eq!((o.verdict, o.change, o.held), (Verdict::Tied, [0, 81], 81));
    let o = settle([71, 91], [4, 4], Some(0), 0, 81);
    assert_eq!((o.verdict, o.change, o.held), (Verdict::Tied, [20, 91], 152));
    // For the winner of the next deal, whoever took
    assert_eq!(settle([100, 62], [4, 4], None, 0, 81).change, [181, 62]);
    let o = settle([62, 100], [4, 4], None, 0, 81);
    assert_eq!((o.change, o.held), ([0, 243], 0));
}

fn game_end() {
    let mut b = Belote::new(1);
    b.scores = [1010, 400];
    assert_eq!(b.winner(), None); // the deal goes on
    b.phase = Phase::Over;
    assert_eq!(b.winner(), Some(0));
    b.scores = [1010, 1020];
    assert_eq!(b.winner(), Some(1));
    b.scores = [1010, 1010];
    assert_eq!(b.winner(), None);
    b.scores = [990, 999];
    assert_eq!(b.winner(), None);
    b.next_deal();
    assert_eq!(b.scores, [990, 999]);
    b.phase = Phase::Over;
    b.scores = [990, 1000];
    b.held = 81;
    b.next_deal();
    assert_eq!((b.scores, b.held), ([0, 0], 0));
}
