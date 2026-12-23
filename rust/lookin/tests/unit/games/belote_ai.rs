//! belote_ai: whole deals played by the program, every card counted; bids
//! neither shy nor reckless; better than a player of random cards; the hands
//! of the others not looked at.

use crate::support::Suite;
use lookin::games::belote::*;
use lookin::games::belote_ai::*;

pub const SUITE: Suite = Suite {
    name: "belote_ai",
    display: false,
    cases: &[("deals", deals), ("bids", bids), ("stronger", stronger), ("fair", fair), ("cards", cards)],
    ..Suite::BASE
};

const DEALS: usize = 60;

fn deals() {
    let mut b = Belote::new(5);
    let (mut taken, mut made) = (0, 0);
    for _ in 0..DEALS {
        while step(&mut b) {}
        assert_eq!(b.phase, Phase::Over);
        if let Some(o) = b.outcome {
            assert_eq!(b.tricks.iter().fold(0, |s, t| s | set_of(&t.cards)), u32::MAX);
            let bonus = if b.belote.is_some() { BELOTE } else { 0 } + if o.capot.is_some() { CAPOT } else { 0 };
            assert_eq!(o.made[0] + o.made[1], 162 + bonus);
            taken += 1;
            made += usize::from(o.verdict == Verdict::Made);
        }
        b.next_deal();
    }
    println!("{taken} deals taken of {DEALS}, {made} made");
    assert!(taken >= DEALS * 6 / 10, "{taken} taken");
    assert!((taken * 55 / 100..=taken * 92 / 100).contains(&made), "{made} made of {taken}");
}

fn bids() {
    let mut b = Belote::new(1);
    b.turned = card(1, NINE);
    let me = b.turn;
    b.hands[me] = vec![card(1, JACK), card(1, ACE), card(1, KING), card(0, ACE), card(2, ACE)];
    assert_eq!(choose_bid(&b), Some(1));
    b.turned = card(1, 0);
    b.hands[me] = vec![card(0, 0), card(0, 1), card(2, 0), card(2, 1), card(3, 0)];
    assert_eq!(choose_bid(&b), None);
    // The best of the other suits in the second round
    b.passes = 4;
    b.hands[me] = vec![card(2, JACK), card(2, NINE), card(2, ACE), card(0, ACE), card(3, 0)];
    assert_eq!(choose_bid(&b), Some(2));
}

/// The program against players of the first card allowed
fn stronger() {
    let mut b = Belote::new(9);
    let mut total = [0; 2];
    for _ in 0..DEALS {
        while b.phase != Phase::Over {
            if b.phase == Phase::Playing && side(b.turn) == 1 {
                let c = cards_of(b.legal()).next().unwrap();
                assert!(b.play(c));
            } else {
                assert!(step(&mut b));
            }
        }
        let change = b.outcome.map_or([0; 2], |o| o.change);
        total[0] += change[0];
        total[1] += change[1];
        b.next_deal();
    }
    println!("program {}, others {}", total[0], total[1]);
    assert!(total[0] > total[1] * 3 / 2, "{total:?}");
}

/// The same choice when the others exchange cards that nobody saw
fn fair() {
    let mut b = Belote::new(4);
    for _ in 0..10 {
        while b.phase != Phase::Over {
            if b.phase == Phase::Playing && b.belote_said == 0 {
                let chosen = choose_card(&b);
                let (hands, belote) = (b.hands.clone(), b.belote);
                let (x, y) = (next(b.turn), next(next(b.turn)));
                let n = b.hands[x].len().min(b.hands[y].len());
                for i in 0..n {
                    let (p, q) = (b.hands[x][i], b.hands[y][i]);
                    (b.hands[x][i], b.hands[y][i]) = (q, p);
                }
                b.belote = None;
                assert_eq!(choose_card(&b), chosen);
                (b.hands, b.belote) = (hands, belote);
            }
            step(&mut b);
        }
        b.next_deal();
    }
}

/// Last to play: points given to the partner, kept from the others
fn cards() {
    let mut b = Belote::new(1);
    b.phase = Phase::Playing;
    b.trump = 1;
    b.taker = 0;
    b.turned = card(1, JACK);
    b.belote = None;
    b.turn = 3;
    let (ten, seven) = (card(0, 3), card(0, 0));
    b.hands = [vec![card(1, JACK)], vec![card(2, 1)], vec![card(3, 1)], vec![ten, seven]];
    b.trick = Trick { leader: 0, cards: vec![card(0, 1), card(0, ACE), card(0, NINE)] };
    assert_eq!(choose_card(&b), ten);
    b.trick = Trick { leader: 0, cards: vec![card(0, ACE), card(0, 1), card(0, NINE)] };
    assert_eq!(choose_card(&b), seven);
}
