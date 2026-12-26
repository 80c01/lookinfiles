//! The players of `tarot` that the program holds (games/tarot_ai.rs): they
//! bid on the strength of their hand, and play the card with the best
//! expected points, from what a player at the table knows: their own hand,
//! the cards played, the suits the others ran out of, the dog once shown.

#![forbid(unsafe_code)]

use crate::games::tarot::*;

impl Tarot {
    /// The player in turn acts, or the complete trick is taken away; false when
    /// the deal is over
    pub fn step(&mut self) -> bool {
        match self.phase {
            Phase::Bidding => {
                let wanted = choose_bid(&self.hands[self.turn], self.players);
                let bid = wanted.filter(|&b| self.highest_bid().is_none_or(|h| b > h));
                self.bid(bid)
            }
            Phase::Calling => self.call(self.choose_call()),
            Phase::Discarding => self.discard(&self.choose_discard()),
            Phase::Playing => {
                self.show_handful(self.turn);
                self.play(self.choose_card())
            }
            Phase::TrickEnd => self.collect(),
            Phase::Over => false,
        }
    }
}

fn count(hand: &[Card], s: u8) -> usize {
    hand.iter().filter(|&&c| suit(c) == s).count()
}

/// The strength of a hand to take with: oudlers, trumps, honours, long and
/// short suits
pub fn strength(hand: &[Card]) -> i32 {
    let trumps = count(hand, TRUMP);
    let mut n = 0;
    for &c in hand {
        n += match c {
            TRUMP_21 => 10,
            EXCUSE => 8,
            PETIT => [0, 5, 7, 8][trumps.saturating_sub(4).min(3)],
            _ if suit(c) == TRUMP && rank(c) >= 16 => 2,
            _ => 0,
        };
    }
    n += 2 * trumps as i32;
    for s in 0..TRUMP {
        let has = |r| hand.contains(&card(s, r));
        n += match (has(KING), has(KING - 1)) {
            (true, true) => 10,
            (true, false) => 6,
            (false, true) => 3,
            _ => 0,
        };
        n += 2 * i32::from(has(12)) + i32::from(has(11));
        n += match count(hand, s) {
            0 => 5,
            1 => 3,
            5 => 3,
            6.. => 5,
            _ => 0,
        };
    }
    n
}

pub fn choose_bid(hand: &[Card], players: usize) -> Option<Contract> {
    let limits = [[52, 59, 76, 90], [42, 49, 65, 78], [34, 41, 56, 70]][players - 3];
    let n = strength(hand);
    Contract::ALL.into_iter().zip(limits).filter(|&(_, limit)| n >= limit).map(|(c, _)| c).next_back()
}

impl Tarot {
    /// A king not held, in the suit where it helps most
    fn choose_call(&self) -> Card {
        let hand = &self.hands[self.taker];
        let worth = |c: Card| {
            let s = suit(c);
            let points: i32 = hand.iter().filter(|&&x| suit(x) == s).map(|&x| half_points(x) - 1).sum();
            (!hand.contains(&c), points * 2 + count(hand, s) as i32)
        };
        let cards = self.callable();
        cards.iter().copied().max_by_key(|&c| worth(c)).unwrap_or(card(0, KING))
    }

    /// Short suits without their king go first, with their honours in danger
    fn choose_discard(&self) -> Vec<Card> {
        let mut hand = self.hands[self.taker].clone();
        let mut chosen = Vec::new();
        while chosen.len() < self.dog_size() {
            let worth = |c: Card| {
                let s = suit(c);
                if s == TRUMP {
                    return -100 - i32::from(rank(c));
                }
                let len = count(&hand, s) as i32;
                let king = hand.contains(&card(s, KING));
                let called = self.called.is_some_and(|k| suit(k) == s);
                if king || called {
                    2 * half_points(c) * i32::from(rank(c) != KING - 1) - 3 * len
                } else {
                    3 * half_points(c) + 24 / len
                }
            };
            let Some(best) = hand.iter().copied().filter(|&c| self.can_discard(&chosen, c)).max_by_key(|&c| worth(c))
            else {
                break;
            };
            hand.retain(|&c| c != best);
            chosen.push(best);
        }
        chosen
    }
}

/// What a player knows of the others
struct View<'a> {
    t: &'a Tarot,
    me: usize,
    /// Neither played nor seen by me
    unseen: Vec<Card>,
    /// The suits (and trumps) each player ran out of
    void: [[bool; 5]; MAX_PLAYERS],
}

impl View<'_> {
    fn new(t: &Tarot) -> View<'_> {
        let me = t.turn;
        let mut void = [[false; 5]; MAX_PLAYERS];
        let mut played = Vec::new();
        for trick in t.tricks.iter().chain([&t.trick]) {
            let Some(led) = trick.led() else { continue };
            for (seat, c) in trick.played(t.players) {
                played.push(c);
                if c != EXCUSE && suit(c) != led {
                    void[seat][led as usize] = true;
                    void[seat][TRUMP as usize] |= suit(c) != TRUMP;
                }
            }
        }
        let mine =
            |c: &Card| t.hands[me].contains(c) || (me == t.taker && t.contract.shows_dog() && t.aside.contains(c));
        let unseen = (0..DECK as u8).filter(|c| !mine(c) && !played.contains(c)).collect();
        View { t, me, unseen, void }
    }

    /// Whether seat plays with me, as far as I know
    fn ally(&self, seat: usize) -> bool {
        let t = self.t;
        if seat == self.me {
            true
        } else if t.sides_known() || t.taker_side(self.me) && self.me != t.taker {
            t.taker_side(seat) == t.taker_side(self.me)
        } else {
            // The taker trusts nobody yet, the defenders one another
            self.me != t.taker && seat != t.taker
        }
    }

    /// The chance that seat has one of n unseen cards
    fn has_one(&self, n: usize) -> f64 {
        1.0 - (1.0 - 1.0 / (self.t.players - 1) as f64).powi(n as i32)
    }

    /// The chance that seat, still to play, takes over best
    fn takes_over(&self, seat: usize, best: Card, led: u8) -> f64 {
        let unseen = |f: &dyn Fn(Card) -> bool| self.unseen.iter().filter(|&&c| f(c)).count();
        let trumps = if self.void[seat][TRUMP as usize] {
            0.0
        } else {
            self.has_one(unseen(&|c| suit(c) == TRUMP && (suit(best) != TRUMP || c > best)))
        };
        if led == TRUMP {
            return trumps;
        }
        let follows = if self.void[seat][led as usize] { 0.0 } else { self.has_one(unseen(&|c| suit(c) == led)) };
        let over = if suit(best) == TRUMP || self.void[seat][led as usize] {
            0.0
        } else {
            self.has_one(unseen(&|c| suit(c) == led && c > best))
        };
        over + (1.0 - follows) * trumps
    }

    /// The expected gain of playing c, in half points
    fn worth(&self, c: Card) -> f64 {
        let t = self.t;
        let mut trick = t.trick.clone();
        trick.cards.push(c);
        let left = t.players - trick.cards.len();
        let points: i32 = t.trick.cards.iter().map(|&c| half_points(c)).sum();
        let tricks_left = t.hands[self.me].len();
        let last = tricks_left == 1;

        // The chance that my side wins the trick
        let mut p = match trick.best(t.players) {
            None => 0.3,
            Some((holder, best)) => {
                let led = trick.led().unwrap_or(TRUMP);
                let mut p = if self.ally(holder) { 1.0 } else { 0.0 };
                for i in 1..=left {
                    let seat = (self.me + i) % t.players;
                    let over = self.takes_over(seat, best, led);
                    // An ally does not always spend a card on it
                    p = if self.ally(seat) { p + (1.0 - p) * over * 0.6 } else { p * (1.0 - over) };
                }
                p
            }
        };
        p = p * 2.0 - 1.0;
        let trick_worth = p * (f64::from(points) + left as f64 * 2.0);

        if c == EXCUSE {
            // Safe but in the last trick; it saves a card worth more
            let keep = if last {
                9.0
            } else if tricks_left == 2 {
                -9.0
            } else {
                2.5
            };
            return trick_worth - keep;
        }
        let mut worth = trick_worth + p * f64::from(half_points(c));
        if suit(c) == TRUMP {
            worth -= 0.5 + f64::from(rank(c)) * 0.1;
            if c == PETIT {
                worth += if last { p * 20.0 } else { p * 6.0 - 1.0 };
            }
        } else if rank(c) >= 11 && p < 0.0 {
            // It may win a trick later
            worth -= f64::from(rank(c) - 10) * 0.5;
        }
        if t.trick.cards.is_empty() {
            worth += self.lead_bonus(c);
        }
        worth
    }

    /// The taker's side draws the trumps, the defenders open their long suits
    fn lead_bonus(&self, c: Card) -> f64 {
        let t = self.t;
        let hand = &t.hands[self.me];
        let unseen_trumps = count(&self.unseen, TRUMP);
        let long = count(hand, suit(c)) as f64;
        match (suit(c) == TRUMP, t.taker_side(self.me)) {
            (true, true) if unseen_trumps == 0 => -4.0,
            (true, true) => {
                let share = unseen_trumps as f64 / (t.players - 1) as f64;
                (long - share).clamp(-4.0, 4.0) * 1.5
            }
            (true, false) => -5.0,
            (false, true) => 0.0,
            (false, false) => long * 0.4 + if self.void[t.taker][suit(c) as usize] { 1.5 } else { 0.0 },
        }
    }
}

impl Tarot {
    /// The card the player in turn plays
    pub fn choose_card(&self) -> Card {
        let view = View::new(self);
        let legal = self.legal();
        legal.iter().copied().max_by(|&a, &b| view.worth(a).total_cmp(&view.worth(b))).unwrap_or(EXCUSE)
    }
}
