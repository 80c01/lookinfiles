//! Belote for 4 players, two against two (games/belote.rs): the 32 cards,
//! the deal around a card turned up, the two rounds of the auction, the
//! tricks, the belote and the score, up to 1000 points. The classic game:
//! no announcement but the belote, no "all trumps" nor "no trump". The
//! players the program holds are in `belote_ai`, the table in `game_belote`.
//!
//! Seats are numbered in playing order; seat 0 is the user, 2 the partner.
//! The sides are 0 (seats 0 and 2) and 1. Sets of cards are bits of a u32.

#![forbid(unsafe_code)]

use crate::games::game_rand::GameRand;

/// 0 to 31: spades, hearts, clubs, diamonds, 8 cards each (7, 8, 9, 10,
/// Jack, Queen, King, Ace)
pub type Card = u8;

pub const DECK: usize = 32;
pub const PLAYERS: usize = 4;
/// The ranks named by the rules
pub const NINE: u8 = 2;
pub const JACK: u8 = 4;
pub const QUEEN: u8 = 5;
pub const KING: u8 = 6;
pub const ACE: u8 = 7;
/// The trump suit while there is none
pub const NO_TRUMP: u8 = 4;
/// The points that end the game
pub const GOAL: i32 = 1000;
/// The bonus of the last trick, of the king and queen of trumps, and of a
/// side that wins every trick
pub const LAST_TRICK: i32 = 10;
pub const BELOTE: i32 = 20;
pub const CAPOT: i32 = 90;

pub fn suit(c: Card) -> u8 {
    c / 8
}

pub fn rank(c: Card) -> u8 {
    c % 8
}

pub fn card(suit: u8, rank: u8) -> Card {
    suit * 8 + rank
}

pub fn side(seat: usize) -> usize {
    seat % 2
}

pub fn next(seat: usize) -> usize {
    (seat + 1) % PLAYERS
}

pub fn points(c: Card, trump: u8) -> i32 {
    match rank(c) {
        NINE if suit(c) == trump => 14,
        JACK if suit(c) == trump => 20,
        r => [0, 0, 0, 10, 2, 3, 4, 11][r as usize],
    }
}

/// The order of the cards of a suit, any trump above the others
pub fn power(c: Card, trump: u8) -> u8 {
    if suit(c) == trump {
        8 + [0, 1, 6, 4, 7, 2, 3, 5][rank(c) as usize]
    } else {
        [0, 1, 2, 6, 3, 4, 5, 7][rank(c) as usize]
    }
}

/// Whether c, played later, takes over best
pub fn beats(c: Card, best: Card, trump: u8) -> bool {
    (suit(c) == suit(best) || suit(c) == trump) && power(c, trump) > power(best, trump)
}

// Sets of cards

pub fn bit(c: Card) -> u32 {
    1 << c
}

pub fn suit_set(suit: u8) -> u32 {
    if suit == NO_TRUMP {
        0
    } else {
        0xff << (suit * 8)
    }
}

pub fn set_of(cards: &[Card]) -> u32 {
    cards.iter().fold(0, |set, &c| set | bit(c))
}

/// The cards of a set, in order
pub fn cards_of(mut set: u32) -> impl Iterator<Item = Card> {
    std::iter::from_fn(move || {
        let c = set.trailing_zeros();
        set &= set.wrapping_sub(1);
        (c < u32::BITS).then_some(c as Card)
    })
}

/// The cards of hand that may be played on a trick started by led and held
/// by best: follow suit; else trump, unless the partner holds the trick; go
/// over the trumps played
pub fn followers(hand: u32, led: Card, best: Card, partner_holds: bool, trump: u8) -> u32 {
    let over_if_any = |set: u32| {
        let over = cards_of(set).filter(|&c| beats(c, best, trump)).fold(0, |s, c| s | bit(c));
        if over != 0 {
            over
        } else {
            set
        }
    };
    let same = hand & suit_set(suit(led));
    let trumps = hand & suit_set(trump);
    if same != 0 {
        if suit(led) == trump {
            over_if_any(same)
        } else {
            same
        }
    } else if trumps == 0 || partner_holds {
        hand
    } else {
        over_if_any(trumps)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The trump: the suit turned up, then any other one
    Bidding,
    Playing,
    /// The trick is complete, on the table until collect()
    TrickEnd,
    /// Scored (or everybody passed twice: no outcome)
    Over,
}

#[derive(Clone, Debug)]
pub struct Trick {
    pub leader: usize,
    pub cards: Vec<Card>,
}

impl Trick {
    /// The cards with who played them
    pub fn played(&self) -> impl Iterator<Item = (usize, Card)> + '_ {
        self.cards.iter().enumerate().map(|(i, &c)| ((self.leader + i) % PLAYERS, c))
    }

    /// The winning card so far and its player
    pub fn best(&self, trump: u8) -> Option<(usize, Card)> {
        self.played().reduce(|a, b| if beats(b.1, a.1, trump) { b } else { a })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Made,
    /// As many points on both sides: those of the taker wait for the winner
    /// of the next deal
    Tied,
    Failed,
}

/// The end of a deal, its points by side
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// Won in the tricks, the bonuses in it
    pub made: [i32; 2],
    pub verdict: Verdict,
    /// The side that won every trick
    pub capot: Option<usize>,
    /// Added to the scores
    pub change: [i32; 2],
    /// What waits for the winner of the next deal
    pub held: i32,
}

/// The score of a deal: the points and tricks won by each side, the last
/// trick counted, the side of the belote, and what the last deals left
pub fn settle(won: [i32; 2], tricks: [usize; 2], belote: Option<usize>, taker: usize, held: i32) -> Outcome {
    let capot = (0..2).find(|&s| tricks[1 - s] == 0);
    let bonus = |s: usize| if belote == Some(s) { BELOTE } else { 0 };
    let cards: [i32; 2] = std::array::from_fn(|s| won[s] + if capot == Some(s) { CAPOT } else { 0 });
    let made: [i32; 2] = std::array::from_fn(|s| cards[s] + bonus(s));
    let other = 1 - taker;
    let mut change = made;
    let mut left = 0;
    let verdict = match made[taker].cmp(&made[other]) {
        std::cmp::Ordering::Greater => {
            change[taker] += held;
            Verdict::Made
        }
        std::cmp::Ordering::Equal => {
            change[taker] = bonus(taker);
            left = held + cards[taker];
            Verdict::Tied
        }
        std::cmp::Ordering::Less => {
            // The belote stays with who had it
            change[taker] = bonus(taker);
            change[other] = cards[0] + cards[1] + bonus(other) + held;
            Verdict::Failed
        }
    };
    Outcome { made, verdict, capot, change, held: left }
}

pub struct Belote {
    pub phase: Phase,
    pub dealer: usize,
    /// Who bids or plays
    pub turn: usize,
    pub hands: [Vec<Card>; PLAYERS],
    /// The card turned up, taken by the taker
    pub turned: Card,
    /// The cards dealt after the auction
    stock: Vec<Card>,
    /// How many passed, 8 in the two rounds
    pub passes: usize,
    pub taker: usize,
    /// NO_TRUMP until somebody takes
    pub trump: u8,
    pub trick: Trick,
    pub tricks: Vec<Trick>,
    /// Who was dealt the king and queen of trumps, secret until one is played
    pub belote: Option<usize>,
    /// How many of these two were played: "belote", then "rebelote"
    pub belote_said: u8,
    pub outcome: Option<Outcome>,
    pub scores: [i32; 2],
    /// The points of a tied deal, for the winner of the next one
    pub held: i32,
    rand: GameRand,
}

impl Belote {
    /// A game, its first cards dealt
    pub fn new(seed: u32) -> Belote {
        let mut rand = GameRand::new(seed);
        let mut b = Belote {
            phase: Phase::Over,
            dealer: rand.rand() as usize % PLAYERS,
            turn: 0,
            hands: Default::default(),
            turned: 0,
            stock: Vec::new(),
            passes: 0,
            taker: 0,
            trump: NO_TRUMP,
            trick: Trick { leader: 0, cards: Vec::new() },
            tricks: Vec::new(),
            belote: None,
            belote_said: 0,
            outcome: None,
            scores: [0; 2],
            held: 0,
            rand,
        };
        b.next_deal();
        b
    }

    /// The next player deals; a new game when the last one is won
    pub fn next_deal(&mut self) {
        if self.winner().is_some() {
            self.scores = [0; 2];
            self.held = 0;
        }
        self.dealer = next(self.dealer);
        let mut deck: Vec<Card> = (0..DECK as u8).collect();
        for i in (1..DECK).rev() {
            deck.swap(i, self.rand.rand() as usize % (i + 1));
        }
        self.deal(&deck);
    }

    /// Deal the deck: 5 cards each from the dealer's next, one turned up,
    /// the others after the auction
    pub fn deal(&mut self, deck: &[Card]) {
        self.turn = next(self.dealer);
        self.hands = Default::default();
        for (i, five) in deck[..20].chunks(5).enumerate() {
            self.hands[(self.turn + i) % PLAYERS] = five.to_vec();
        }
        self.turned = deck[20];
        self.stock = deck[21..].to_vec();
        self.passes = 0;
        self.trump = NO_TRUMP;
        self.trick = Trick { leader: self.turn, cards: Vec::new() };
        self.tricks.clear();
        self.belote = None;
        self.belote_said = 0;
        self.outcome = None;
        self.phase = Phase::Bidding;
        self.sort_hands();
    }

    /// By suit, the trumps last
    fn sort_hands(&mut self) {
        let trump = self.trump;
        for hand in &mut self.hands {
            hand.sort_unstable_by_key(|&c| (suit(c) == trump, suit(c), power(c, trump)));
        }
    }

    /// The suits the player in turn may take
    pub fn takeable(&self) -> Vec<u8> {
        let up = suit(self.turned);
        if self.phase != Phase::Bidding {
            Vec::new()
        } else if self.passes < PLAYERS {
            vec![up]
        } else {
            (0..4).filter(|&s| s != up).collect()
        }
    }

    /// Whether seat passed in this round of the auction
    pub fn passed(&self, seat: usize) -> bool {
        let place = (seat + PLAYERS - next(self.dealer)) % PLAYERS;
        self.phase == Phase::Bidding && place < self.passes % PLAYERS
    }

    /// The player in turn takes with a trump suit, or passes (None)
    pub fn bid(&mut self, trump: Option<u8>) -> bool {
        if self.phase != Phase::Bidding || trump.is_some_and(|s| !self.takeable().contains(&s)) {
            return false;
        }
        let Some(trump) = trump else {
            self.passes += 1;
            self.turn = next(self.turn);
            if self.passes == 2 * PLAYERS {
                self.phase = Phase::Over;
            }
            return true;
        };
        self.trump = trump;
        self.taker = self.turn;
        self.hands[self.taker].push(self.turned);
        let first = next(self.dealer);
        for i in 0..PLAYERS {
            let hand = &mut self.hands[(first + i) % PLAYERS];
            let left = self.stock.len() - (8 - hand.len());
            hand.extend(self.stock.drain(left..));
        }
        self.sort_hands();
        let pair = bit(card(trump, KING)) | bit(card(trump, QUEEN));
        self.belote = self.hands.iter().position(|h| set_of(h) & pair == pair);
        self.turn = first;
        self.phase = Phase::Playing;
        true
    }

    /// The cards the player in turn may play
    pub fn legal(&self) -> u32 {
        let hand = set_of(&self.hands[self.turn]);
        match (self.trick.cards.first(), self.trick.best(self.trump)) {
            (Some(&led), Some((holder, best))) => {
                followers(hand, led, best, side(holder) == side(self.turn), self.trump)
            }
            _ => hand,
        }
    }

    pub fn play(&mut self, c: Card) -> bool {
        if self.phase != Phase::Playing || usize::from(c) >= DECK || self.legal() & bit(c) == 0 {
            return false;
        }
        self.hands[self.turn].retain(|&x| x != c);
        if self.belote == Some(self.turn) && suit(c) == self.trump && matches!(rank(c), KING | QUEEN) {
            self.belote_said += 1;
        }
        self.trick.cards.push(c);
        self.turn = next(self.turn);
        if self.trick.cards.len() == PLAYERS {
            self.phase = Phase::TrickEnd;
        }
        true
    }

    /// Take the complete trick away: the next one, or the score
    pub fn collect(&mut self) -> bool {
        if self.phase != Phase::TrickEnd {
            return false;
        }
        let winner = self.trick.best(self.trump).map_or(self.trick.leader, |(seat, _)| seat);
        self.tricks.push(std::mem::replace(&mut self.trick, Trick { leader: winner, cards: Vec::new() }));
        self.turn = winner;
        if !self.hands[winner].is_empty() {
            self.phase = Phase::Playing;
            return true;
        }
        let (mut won, tricks) = self.won();
        won[side(winner)] += LAST_TRICK;
        let outcome = settle(won, tricks, self.belote.map(side), side(self.taker), self.held);
        for (score, change) in self.scores.iter_mut().zip(outcome.change) {
            *score += change;
        }
        self.held = outcome.held;
        self.outcome = Some(outcome);
        self.phase = Phase::Over;
        true
    }

    /// The points of the cards and the number of tricks each side took
    pub fn won(&self) -> ([i32; 2], [usize; 2]) {
        let (mut won, mut tricks) = ([0; 2], [0; 2]);
        for t in &self.tricks {
            let s = side(t.best(self.trump).map_or(t.leader, |(seat, _)| seat));
            won[s] += t.cards.iter().map(|&c| points(c, self.trump)).sum::<i32>();
            tricks[s] += 1;
        }
        (won, tricks)
    }

    /// The side that won the game: the first at 1000 points, the higher one
    /// when both are there
    pub fn winner(&self) -> Option<usize> {
        let [a, b] = self.scores;
        (self.phase == Phase::Over && a.max(b) >= GOAL && a != b).then_some(usize::from(b > a))
    }
}
