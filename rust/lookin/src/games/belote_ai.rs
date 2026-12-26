//! The players of `belote` that the program holds (games/belote_ai.rs). They
//! deal the cards they do not see at random, many times, as the play so far
//! allows, and finish each of these deals with simple habits: they play the
//! card, or take with the suit, that scores best on average. They use only
//! what a player at the table knows: the size of the other hands, not their
//! cards. A decision takes about a millisecond.

#![forbid(unsafe_code)]

use crate::games::belote::*;
use crate::games::game_rand::GameRand;

/// The deals imagined for a decision
const WORLDS: usize = 60;
/// What a suit must bring on average to take with it, in points (the best of
/// -20 to 60 over some 9000 deals against one another)
const TAKE_FROM: i32 = 5;

impl Belote {
    /// The player in turn acts, or the complete trick is taken away; false when
    /// the deal is over
    pub fn step(&mut self) -> bool {
        match self.phase {
            Phase::Bidding => self.bid(self.choose_bid()),
            Phase::Playing => self.play(self.choose_card()),
            Phase::TrickEnd => self.collect(),
            Phase::Over => false,
        }
    }
}

/// What a player knows of the cards not seen
struct View {
    unseen: Vec<Card>,
    /// How many of them each hand has
    room: [usize; PLAYERS],
    /// The cards each hand may have, from what it played
    may: [u32; PLAYERS],
}

impl View {
    /// In the play, for the player in turn
    fn of_play(b: &Belote) -> View {
        let me = b.turn;
        let mut may = [u32::MAX; PLAYERS];
        let mut played = 0;
        let pair = [card(b.trump, KING), card(b.trump, QUEEN)];
        for trick in b.tricks.iter().chain([&b.trick]) {
            let mut before: Option<(Card, usize, Card)> = None; // led, holder, best
            for (seat, c) in trick.played() {
                played |= bit(c);
                if let Some((led, holder, best)) = before {
                    // Not a card that would have forbidden this one
                    let partner = side(holder) == side(seat);
                    for x in 0..DECK as u8 {
                        if followers(bit(x) | bit(c), led, best, partner, b.trump) & bit(c) == 0 {
                            may[seat] &= !bit(x);
                        }
                    }
                    if beats(c, best, b.trump) {
                        before = Some((led, seat, c));
                    }
                } else {
                    before = Some((c, seat, c));
                }
                // The king or the queen of trumps without "belote"
                if pair.contains(&c) && b.belote_said == 0 {
                    may[seat] &= !set_of(&pair);
                }
            }
        }
        let unseen = !played & !set_of(&b.hands[me]);
        let mut holds = |seat: usize, c: Card| {
            for (s, may) in may.iter_mut().enumerate() {
                if s != seat {
                    *may &= !bit(c);
                }
            }
        };
        holds(b.taker, b.turned);
        if let Some(seat) = b.belote.filter(|_| b.belote_said > 0) {
            pair.iter().for_each(|&c| holds(seat, c));
        }
        let room = std::array::from_fn(|s| if s == me { 0 } else { b.hands[s].len() });
        View { unseen: cards_of(unseen).collect(), room, may }
    }

    /// In the auction, for the player in turn if they take
    fn of_bid(b: &Belote) -> View {
        let known = set_of(&b.hands[b.turn]) | bit(b.turned);
        let room = std::array::from_fn(|s| if s == b.turn { 2 } else { 8 });
        View { unseen: cards_of(!known).collect(), room, may: [u32::MAX; PLAYERS] }
    }

    /// The unseen cards dealt at random as far as they may be
    fn deal(&self, rand: &mut GameRand) -> [u32; PLAYERS] {
        for _ in 0..30 {
            if let Some(hands) = self.try_deal(rand, &self.may) {
                return hands;
            }
        }
        self.try_deal(rand, &[u32::MAX; PLAYERS]).unwrap_or_default()
    }

    fn try_deal(&self, rand: &mut GameRand, may: &[u32; PLAYERS]) -> Option<[u32; PLAYERS]> {
        let mut cards = self.unseen.clone();
        for i in (1..cards.len()).rev() {
            cards.swap(i, rand.rand() as usize % (i + 1));
        }
        // Those with the least choice first
        cards.sort_by_key(|&c| (0..PLAYERS).filter(|&s| self.room[s] > 0 && may[s] & bit(c) != 0).count());
        let mut hands = [0; PLAYERS];
        let mut room = self.room;
        for c in cards {
            let places = |s: usize| if may[s] & bit(c) != 0 { room[s] } else { 0 };
            let total: usize = (0..PLAYERS).map(places).sum();
            if total == 0 {
                return None;
            }
            let mut at = rand.rand() as usize % total;
            let seat = (0..PLAYERS).find(|&s| {
                let n = places(s);
                let here = at < n;
                at = at.saturating_sub(n);
                here
            })?;
            hands[seat] |= bit(c);
            room[seat] -= 1;
        }
        Some(hands)
    }
}

/// A deal with every hand known, played to its end
#[derive(Clone)]
struct World {
    hands: [u32; PLAYERS],
    trump: u8,
    taker: usize,
    turn: usize,
    belote: Option<usize>,
    held: i32,
    /// The trick: how many cards, the first, the best and its player
    n: usize,
    led: Card,
    best: Card,
    holder: usize,
    pile: i32,
    won: [i32; 2],
    tricks: [usize; 2],
}

fn belote_side(hands: &[u32; PLAYERS], trump: u8) -> Option<usize> {
    let pair = bit(card(trump, KING)) | bit(card(trump, QUEEN));
    hands.iter().position(|h| h & pair == pair).map(side)
}

impl World {
    /// The game as it is, but for the hands
    fn of_play(b: &Belote, hands: [u32; PLAYERS]) -> World {
        let belote = if b.belote_said > 0 { b.belote.map(side) } else { belote_side(&hands, b.trump) };
        let (won, tricks) = b.won();
        let (holder, best) = b.trick.best(b.trump).unwrap_or((b.turn, 0));
        World {
            hands,
            trump: b.trump,
            taker: b.taker,
            turn: b.turn,
            belote,
            held: b.held,
            n: b.trick.cards.len(),
            led: b.trick.cards.first().copied().unwrap_or(0),
            best,
            holder,
            pile: b.trick.cards.iter().map(|&c| points(c, b.trump)).sum(),
            won,
            tricks,
        }
    }

    /// The player in turn has taken with trump
    fn of_bid(b: &Belote, hands: [u32; PLAYERS], trump: u8) -> World {
        let turn = next(b.dealer);
        World {
            hands,
            trump,
            taker: b.turn,
            turn,
            belote: belote_side(&hands, trump),
            held: b.held,
            n: 0,
            led: 0,
            best: 0,
            holder: turn,
            pile: 0,
            won: [0; 2],
            tricks: [0; 2],
        }
    }

    fn play(&mut self, c: Card) {
        self.hands[self.turn] &= !bit(c);
        if self.n == 0 {
            self.led = c;
        }
        if self.n == 0 || beats(c, self.best, self.trump) {
            (self.best, self.holder) = (c, self.turn);
        }
        self.pile += points(c, self.trump);
        self.n += 1;
        self.turn = next(self.turn);
        if self.n == PLAYERS {
            let s = side(self.holder);
            self.won[s] += self.pile;
            self.tricks[s] += 1;
            self.turn = self.holder;
            (self.n, self.pile) = (0, 0);
            if self.hands[self.turn] == 0 {
                self.won[s] += LAST_TRICK;
            }
        }
    }

    /// The card a player of simple habits plays
    fn habit(&self) -> Card {
        let trump = self.trump;
        let hand = self.hands[self.turn];
        let partner_holds = self.n > 0 && side(self.holder) == side(self.turn);
        let legal = if self.n == 0 { hand } else { followers(hand, self.led, self.best, partner_holds, trump) };
        if legal.count_ones() == 1 {
            return legal.trailing_zeros() as Card;
        }
        let others = self.hands.iter().fold(0, |set, h| set | h) & !hand;
        let is_trump = |c: Card| suit(c) == trump;
        // No card of its suit left to beat it
        let master = |c: Card| !cards_of(others & suit_set(suit(c))).any(|x| beats(x, c, trump));
        let cheapest = || cards_of(legal).min_by_key(|&c| cost(c, trump)).unwrap_or(0);

        if self.n == 0 {
            let draws = side(self.taker) == side(self.turn) && others & suit_set(trump) != 0;
            let top = cards_of(legal & suit_set(trump)).find(|&c| draws && master(c));
            let plain = || cards_of(legal).filter(|&c| !is_trump(c) && master(c)).max_by_key(|&c| points(c, trump));
            return top.or_else(plain).unwrap_or_else(cheapest);
        }
        let last = self.n == PLAYERS - 1;
        // Points for the side, the trumps kept
        let gift = |c: Card| if is_trump(c) { -10 - i32::from(power(c, trump)) } else { points(c, trump) };
        if partner_holds && (last || master(self.best)) {
            return cards_of(legal).max_by_key(|&c| gift(c)).unwrap_or_else(cheapest);
        }
        let wins = |c: &Card| beats(*c, self.best, trump) && (last || master(*c));
        cards_of(legal).filter(wins).max_by_key(|&c| gift(c)).unwrap_or_else(cheapest)
    }

    /// Play to the end; what a side wins over the other
    fn finish(mut self, me: usize) -> i32 {
        while self.hands[self.turn] != 0 {
            self.play(self.habit());
        }
        let o = settle(self.won, self.tricks, self.belote, side(self.taker), self.held);
        o.change[me] - o.change[1 - me]
    }
}

/// How much it costs to give a card away
fn cost(c: Card, trump: u8) -> i32 {
    points(c, trump) * 4 + i32::from(power(c, trump)) + if suit(c) == trump { 12 } else { 0 }
}

impl Belote {
    /// The same draws for the same cards: a decision depends on nothing else
    fn rand_for(&self) -> GameRand {
        GameRand::new(set_of(&self.hands[self.turn]).wrapping_mul(31).wrapping_add(self.passes as u32))
    }

    /// The suit the player in turn takes with, or None
    pub fn choose_bid(&self) -> Option<u8> {
        let view = View::of_bid(self);
        let mut rand = self.rand_for();
        let mine = set_of(&self.hands[self.turn]) | bit(self.turned);
        let mut suits: Vec<(i32, u8)> = self.takeable().into_iter().map(|s| (0, s)).collect();
        for _ in 0..WORLDS {
            let mut hands = view.deal(&mut rand);
            hands[self.turn] |= mine;
            for (total, s) in &mut suits {
                *total += World::of_bid(self, hands, *s).finish(side(self.turn));
            }
        }
        suits.into_iter().max().filter(|&(total, _)| total >= TAKE_FROM * WORLDS as i32).map(|(_, s)| s)
    }

    /// The card the player in turn plays
    pub fn choose_card(&self) -> Card {
        let me = self.turn;
        let mut cards: Vec<(i32, Card)> = cards_of(self.legal()).map(|c| (0, c)).collect();
        if cards.len() > 1 {
            let view = View::of_play(self);
            let mut rand = self.rand_for();
            for _ in 0..WORLDS {
                let mut hands = view.deal(&mut rand);
                hands[me] = set_of(&self.hands[me]);
                let world = World::of_play(self, hands);
                for (total, c) in &mut cards {
                    let mut w = world.clone();
                    w.play(*c);
                    *total += w.finish(side(me));
                }
            }
        }
        cards.into_iter().max_by_key(|&(total, c)| (total, -cost(c, self.trump))).map_or(0, |(_, c)| c)
    }
}
