//! French tarot for 3, 4 or 5 players (games/tarot.rs): the 78 cards, the
//! deal, the auction, the called king (5 players), the dog, the tricks and
//! the score, after the rules of the Fédération Française de Tarot. The
//! players the program holds are in `tarot_ai`, the table in `game_tarot`.
//!
//! Seats are numbered in playing order; seat 0 is the user. Points are
//! counted in halves (182 in all). Slams are scored but not announced.

#![forbid(unsafe_code)]

use crate::games::game_rand::GameRand;

/// 0 to 55: spades, hearts, clubs, diamonds, 14 cards each (1 to 10, Jack,
/// Knight, Queen, King); 56 to 76: trumps 1 to 21; 77: the Excuse
pub type Card = u8;

pub const DECK: usize = 78;
pub const MAX_PLAYERS: usize = 5;
/// The suit() of the trumps and of the Excuse
pub const TRUMP: u8 = 4;
pub const FOOL: u8 = 5;
/// The three oudlers: the trumps 1 and 21, the Excuse
pub const PETIT: Card = 56;
pub const TRUMP_21: Card = 76;
pub const EXCUSE: Card = 77;
pub const KING: u8 = 14;

pub fn suit(c: Card) -> u8 {
    match c {
        EXCUSE => FOOL,
        PETIT.. => TRUMP,
        _ => c / 14,
    }
}

/// 1 to 14 in a suit, 1 to 21 for the trumps, 0 for the Excuse
pub fn rank(c: Card) -> u8 {
    match suit(c) {
        FOOL => 0,
        TRUMP => c - PETIT + 1,
        _ => c % 14 + 1,
    }
}

pub fn card(suit: u8, rank: u8) -> Card {
    suit * 14 + rank - 1
}

pub fn is_oudler(c: Card) -> bool {
    matches!(c, PETIT | TRUMP_21 | EXCUSE)
}

/// The value of a card, in half points
pub fn half_points(c: Card) -> i32 {
    match (suit(c), rank(c)) {
        _ if is_oudler(c) => 9,
        (TRUMP, _) => 1,
        (_, r @ 11..) => (i32::from(r) - 10) * 2 + 1,
        _ => 1,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Contract {
    Small,
    Guard,
    GuardWithout,
    GuardAgainst,
}

impl Contract {
    pub const ALL: [Contract; 4] = [Contract::Small, Contract::Guard, Contract::GuardWithout, Contract::GuardAgainst];

    pub fn name(self) -> &'static str {
        match self {
            Contract::Small => "Small",
            Contract::Guard => "Guard",
            Contract::GuardWithout => "Guard Without",
            Contract::GuardAgainst => "Guard Against",
        }
    }

    fn factor(self) -> i32 {
        [1, 2, 4, 6][self as usize]
    }

    /// Whether the taker shows the dog and takes it in hand
    pub fn shows_dog(self) -> bool {
        self <= Contract::Guard
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Bidding,
    /// The taker calls a king (5 players)
    Calling,
    /// The taker, the dog in hand, sets as many cards aside
    Discarding,
    Playing,
    /// The trick is complete, on the table until collect()
    TrickEnd,
    /// Scored (or everybody passed: no outcome)
    Over,
}

#[derive(Clone, Debug)]
pub struct Trick {
    pub leader: usize,
    pub cards: Vec<Card>,
}

impl Trick {
    /// The cards with who played them
    pub fn played(&self, players: usize) -> impl Iterator<Item = (usize, Card)> + '_ {
        let leader = self.leader;
        self.cards.iter().enumerate().map(move |(i, &c)| ((leader + i) % players, c))
    }

    /// The suit to follow (None: no card yet but the Excuse)
    pub fn led(&self) -> Option<u8> {
        self.cards.iter().map(|&c| suit(c)).find(|&s| s != FOOL)
    }

    /// The winning card so far and its player
    pub fn best(&self, players: usize) -> Option<(usize, Card)> {
        self.played(players).filter(|&(_, c)| c != EXCUSE).reduce(|a, b| if beats(b.1, a.1) { b } else { a })
    }
}

/// Whether c, played later, takes over best
pub fn beats(c: Card, best: Card) -> bool {
    match (suit(c), suit(best)) {
        (FOOL, _) => false,
        (a, b) if a == b => c > best,
        (a, _) => a == TRUMP,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handful {
    pub seat: usize,
    /// 0 single, 1 double, 2 triple
    pub level: usize,
    pub cards: Vec<Card>,
}

/// The end of a deal; sides are true for the taker's
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// What the taker's side won, in half points, and what it had to
    pub made: i32,
    pub needed: i32,
    pub oudlers: usize,
    /// Who took the last trick with the trump 1 in it
    pub petit_last: Option<bool>,
    pub slam: Option<bool>,
    pub handful_bonus: i32,
    /// What each player wins or loses
    pub change: [i32; MAX_PLAYERS],
}

impl Outcome {
    pub fn won(&self) -> bool {
        self.made >= self.needed
    }
}

pub struct Tarot {
    pub players: usize,
    pub phase: Phase,
    pub dealer: usize,
    /// Who bids, calls, discards or plays
    pub turn: usize,
    pub hands: [Vec<Card>; MAX_PLAYERS],
    pub dog: Vec<Card>,
    /// The cards counted with the taker's tricks (with the defenders' for a
    /// Guard Against): the discard, or the dog left unseen
    pub aside: Vec<Card>,
    /// None: has not spoken; Some(None): passed
    pub bids: [Option<Option<Contract>>; MAX_PLAYERS],
    pub taker: usize,
    pub contract: Contract,
    pub called: Option<Card>,
    /// The holder of the called card, secret until it is played
    pub partner: Option<usize>,
    pub trick: Trick,
    pub tricks: Vec<Trick>,
    pub handfuls: Vec<Handful>,
    pub outcome: Option<Outcome>,
    pub scores: [i32; MAX_PLAYERS],
    rand: GameRand,
}

fn remove(cards: &mut Vec<Card>, c: Card) -> bool {
    let at = cards.iter().position(|&x| x == c);
    at.map(|i| cards.remove(i)).is_some()
}

/// A lone trump 1, without the Excuse: the deal is cancelled
pub fn lone_petit(hand: &[Card]) -> bool {
    hand.contains(&PETIT) && hand.iter().filter(|&&c| c >= PETIT).count() == 1
}

/// The cards of hand that may follow the trick
pub fn followers(hand: &[Card], trick: &Trick) -> Vec<Card> {
    let Some(led) = trick.led() else { return hand.to_vec() };
    let best_trump = trick.cards.iter().copied().filter(|&c| suit(c) == TRUMP).max();
    let of = |f: &dyn Fn(Card) -> bool| -> Vec<Card> { hand.iter().copied().filter(|&c| f(c)).collect() };
    let mut cards = if led == TRUMP { Vec::new() } else { of(&|c| suit(c) == led) };
    if cards.is_empty() {
        cards = of(&|c| suit(c) == TRUMP && best_trump.is_none_or(|b| c > b));
    }
    if cards.is_empty() {
        cards = of(&|c| suit(c) == TRUMP);
    }
    if cards.is_empty() {
        return hand.to_vec();
    }
    cards.extend(of(&|c| c == EXCUSE));
    cards
}

impl Tarot {
    /// A game of 3 to 5 players, its first cards dealt
    pub fn new(players: usize, seed: u32) -> Tarot {
        let players = players.clamp(3, MAX_PLAYERS);
        let mut rand = GameRand::new(seed);
        let mut t = Tarot {
            players,
            phase: Phase::Over,
            dealer: rand.rand() as usize % players,
            turn: 0,
            hands: Default::default(),
            dog: Vec::new(),
            aside: Vec::new(),
            bids: [None; MAX_PLAYERS],
            taker: 0,
            contract: Contract::Small,
            called: None,
            partner: None,
            trick: Trick { leader: 0, cards: Vec::new() },
            tricks: Vec::new(),
            handfuls: Vec::new(),
            outcome: None,
            scores: [0; MAX_PLAYERS],
            rand,
        };
        t.next_deal();
        t
    }

    pub fn next(&self, seat: usize) -> usize {
        (seat + 1) % self.players
    }

    pub fn dog_size(&self) -> usize {
        if self.players == 5 {
            3
        } else {
            6
        }
    }

    /// The next player deals
    pub fn next_deal(&mut self) {
        self.dealer = self.next(self.dealer);
        loop {
            let mut deck: Vec<Card> = (0..DECK as u8).collect();
            for i in (1..DECK).rev() {
                deck.swap(i, self.rand.rand() as usize % (i + 1));
            }
            if self.deal(&deck) {
                return;
            }
        }
    }

    /// Deal the deck: the dog, then each hand; false when it is cancelled by
    /// a lone trump 1
    pub fn deal(&mut self, deck: &[Card]) -> bool {
        let (dog, rest) = deck.split_at(self.dog_size());
        let each = rest.len() / self.players;
        self.hands = std::array::from_fn(|seat| {
            let mut hand: Vec<Card> = rest.iter().skip(seat * each).take(each).copied().collect();
            hand.sort_unstable();
            hand
        });
        self.dog = dog.to_vec();
        self.dog.sort_unstable();
        self.aside.clear();
        self.bids = [None; MAX_PLAYERS];
        self.called = None;
        self.partner = None;
        self.turn = self.next(self.dealer);
        self.trick = Trick { leader: self.turn, cards: Vec::new() };
        self.tricks.clear();
        self.handfuls.clear();
        self.outcome = None;
        self.phase = Phase::Bidding;
        !self.hands.iter().any(|h| lone_petit(h))
    }

    pub fn highest_bid(&self) -> Option<Contract> {
        self.bids.iter().flatten().flatten().copied().max()
    }

    /// The player in turn bids over the others, or passes (None)
    pub fn bid(&mut self, bid: Option<Contract>) -> bool {
        if self.phase != Phase::Bidding || (bid.is_some() && bid <= self.highest_bid()) {
            return false;
        }
        self.bids[self.turn] = Some(bid);
        if let Some(contract) = bid {
            self.taker = self.turn;
            self.contract = contract;
        }
        self.turn = self.next(self.turn);
        if bid == Some(Contract::GuardAgainst) || self.bids[self.turn].is_some() {
            if self.highest_bid().is_none() {
                self.phase = Phase::Over;
            } else if self.players == 5 {
                self.turn = self.taker;
                self.phase = Phase::Calling;
            } else {
                self.open_dog();
            }
        }
        true
    }

    /// The cards the taker may call: the kings, or the queens for who holds
    /// the four kings...
    pub fn callable(&self) -> Vec<Card> {
        let hand = &self.hands[self.taker];
        let row = |r: u8| -> Vec<Card> { (0..4).map(|s| card(s, r)).collect() };
        (11..=KING).rev().map(row).find(|cards| cards.iter().any(|c| !hand.contains(c))).unwrap_or_else(|| row(KING))
    }

    pub fn call(&mut self, c: Card) -> bool {
        if self.phase != Phase::Calling || !self.callable().contains(&c) {
            return false;
        }
        self.called = Some(c);
        self.partner = (0..self.players).find(|&s| s != self.taker && self.hands[s].contains(&c));
        self.open_dog();
        true
    }

    fn open_dog(&mut self) {
        if self.contract.shows_dog() {
            self.turn = self.taker;
            self.hands[self.taker].extend(&self.dog);
            self.hands[self.taker].sort_unstable();
            self.phase = Phase::Discarding;
        } else {
            self.aside = self.dog.clone();
            self.start_play();
        }
    }

    fn start_play(&mut self) {
        self.turn = self.next(self.dealer);
        self.trick = Trick { leader: self.turn, cards: Vec::new() };
        self.phase = Phase::Playing;
    }

    /// Whether c may join the cards chosen for the discard: no king, no
    /// oudler, and trumps only for want of other cards
    pub fn can_discard(&self, chosen: &[Card], c: Card) -> bool {
        let plain = |c: Card| suit(c) < TRUMP && rank(c) != KING;
        let hand = &self.hands[self.taker];
        if !hand.contains(&c) || chosen.contains(&c) || chosen.len() >= self.dog_size() {
            return false;
        }
        let trumps_allowed = self.dog_size().saturating_sub(hand.iter().filter(|&&c| plain(c)).count());
        plain(c)
            || (suit(c) == TRUMP && !is_oudler(c) && chosen.iter().filter(|&&c| !plain(c)).count() < trumps_allowed)
    }

    /// The taker sets the cards aside; the play starts
    pub fn discard(&mut self, cards: &[Card]) -> bool {
        let allowed = (0..cards.len()).all(|i| self.can_discard(&cards[..i], cards[i]));
        if self.phase != Phase::Discarding || cards.len() != self.dog_size() || !allowed {
            return false;
        }
        for &c in cards {
            remove(&mut self.hands[self.taker], c);
        }
        self.aside = cards.to_vec();
        self.start_play();
        true
    }

    /// The handful the player may show before playing a first card
    pub fn handful(&self, seat: usize) -> Option<Handful> {
        let started = !self.tricks.is_empty() || self.trick.played(self.players).any(|(s, _)| s == seat);
        if self.phase != Phase::Playing || started || self.handfuls.iter().any(|h| h.seat == seat) {
            return None;
        }
        let sizes = [[13, 15, 18], [10, 13, 15], [8, 10, 13]][self.players - 3];
        let trumps: Vec<Card> = self.hands[seat].iter().copied().filter(|&c| suit(c) == TRUMP).collect();
        let excuse = self.hands[seat].contains(&EXCUSE);
        let level = sizes.iter().rposition(|&n| trumps.len() + usize::from(excuse) >= n)?;
        // The Excuse only to complete it: showing it says there is no other trump
        let mut cards: Vec<Card> = trumps.iter().rev().take(sizes[level]).copied().collect();
        if cards.len() < sizes[level] {
            cards.push(EXCUSE);
        }
        Some(Handful { seat, level, cards })
    }

    pub fn show_handful(&mut self, seat: usize) -> bool {
        let handful = self.handful(seat);
        let shown = handful.is_some();
        self.handfuls.extend(handful);
        shown
    }

    /// The cards the player in turn may play
    pub fn legal(&self) -> Vec<Card> {
        let hand = &self.hands[self.turn];
        if self.trick.cards.is_empty() && self.tricks.is_empty() {
            // The first trick is not led in the suit of the called card, but
            // by that card
            if let Some(called) = self.called {
                let cards: Vec<Card> =
                    hand.iter().copied().filter(|&c| c == called || suit(c) != suit(called)).collect();
                if !cards.is_empty() {
                    return cards;
                }
            }
        }
        followers(hand, &self.trick)
    }

    pub fn play(&mut self, c: Card) -> bool {
        if self.phase != Phase::Playing || !self.legal().contains(&c) {
            return false;
        }
        remove(&mut self.hands[self.turn], c);
        self.trick.cards.push(c);
        self.turn = self.next(self.turn);
        if self.trick.cards.len() == self.players {
            self.phase = Phase::TrickEnd;
        }
        true
    }

    /// Take the complete trick away: the next one, or the score
    pub fn collect(&mut self) -> bool {
        if self.phase != Phase::TrickEnd {
            return false;
        }
        let winner = self.trick.best(self.players).map_or(self.trick.leader, |(seat, _)| seat);
        let next = Trick { leader: winner, cards: Vec::new() };
        self.tricks.push(std::mem::replace(&mut self.trick, next));
        self.turn = winner;
        if self.hands[winner].is_empty() {
            let outcome = self.count();
            for (score, change) in self.scores.iter_mut().zip(outcome.change) {
                *score += change;
            }
            self.outcome = Some(outcome);
            self.phase = Phase::Over;
        } else {
            self.phase = Phase::Playing;
        }
        true
    }

    /// Whether everybody knows who plays with the taker
    pub fn sides_known(&self) -> bool {
        let Some(called) = self.called else { return true };
        self.phase == Phase::Over
            || (self.contract.shows_dog() && self.dog.contains(&called))
            || self.tricks.iter().chain([&self.trick]).any(|t| t.cards.contains(&called))
    }

    pub fn taker_side(&self, seat: usize) -> bool {
        seat == self.taker || self.partner == Some(seat)
    }

    /// The score of the tricks played
    fn count(&self) -> Outcome {
        let n = self.tricks.len();
        let side_of = |t: &Trick| self.taker_side(t.best(self.players).map_or(t.leader, |(seat, _)| seat));
        let excuse_side =
            |t: &Trick| t.played(self.players).find(|&(_, c)| c == EXCUSE).map(|(seat, _)| self.taker_side(seat));
        let mut sides: Vec<bool> = self.tricks.iter().map(side_of).collect();
        // The Excuse takes the last trick for a side that won all the others
        let mut excuse_ends_slam = false;
        if let (Some(owner), Some((last, others))) = (self.tricks.last().and_then(excuse_side), sides.split_last_mut())
        {
            if others.iter().all(|&s| s == owner) {
                *last = owner;
                excuse_ends_slam = true;
            }
        }
        let aside_side = self.contract != Contract::GuardAgainst;
        let has_cards = |side: bool| side == aside_side || sides.contains(&side);

        let mut made = 0;
        let mut oudlers = 0;
        let mut give = |side: bool, c: Card| {
            if side {
                made += half_points(c);
                oudlers += usize::from(is_oudler(c));
            }
        };
        let mut owed = 0; // the card given for an Excuse kept, to the taker's side
        for &c in &self.aside {
            give(aside_side, c);
        }
        for (i, t) in self.tricks.iter().enumerate() {
            for &c in &t.cards {
                if c != EXCUSE {
                    give(sides[i], c);
                }
            }
            let Some(owner) = excuse_side(t) else { continue };
            if i + 1 == n {
                // Played last, it changes sides
                give(owner == excuse_ends_slam, EXCUSE);
            } else if owner != sides[i] && has_cards(owner) {
                give(owner, EXCUSE);
                owed += if owner { -1 } else { 1 };
            } else {
                give(sides[i], EXCUSE);
            }
        }
        made += owed;

        let slam = sides.first().copied().filter(|&s| sides.iter().all(|&x| x == s));
        let has_petit = |i: usize| self.tricks.get(i).is_some_and(|t| t.cards.contains(&PETIT));
        let petit_last = if has_petit(n - 1) || (excuse_ends_slam && n > 1 && has_petit(n - 2)) {
            sides.last().copied()
        } else {
            None
        };

        let needed = [56, 51, 41, 36][oudlers] * 2;
        let sign = if made >= needed { 1 } else { -1 };
        let side_sign = |side: bool| if side { 1 } else { -1 };
        let handful_bonus: i32 = self.handfuls.iter().map(|h| [20, 30, 40][h.level]).sum();
        // Half a point counts for a whole one, for who wins it
        let game = sign * (25 + ((made - needed).abs() + 1) / 2) + petit_last.map_or(0, |s| 10 * side_sign(s));
        let each = game * self.contract.factor() + sign * handful_bonus + slam.map_or(0, |s| 200 * side_sign(s));

        let mut change = [0; MAX_PLAYERS];
        for (seat, change) in change.iter_mut().enumerate().take(self.players) {
            if !self.taker_side(seat) {
                *change = -each;
            } else if self.partner == Some(seat) {
                *change = each;
            }
        }
        change[self.taker] = -change.iter().sum::<i32>();
        Outcome { made, needed, oudlers, petit_last, slam, handful_bonus, change }
    }
}
