//! Solitaire deals that can be won (games/solitaire_deal.rs), for the
//! Klondike of game_cards: one card drawn at a time, the stock turned over
//! without limit, no card back from the foundations. A solver looks for a
//! way to win, and a simple player who only makes the obvious moves plays
//! the deal many times: how often it wins is the level of the deal.
//!
//! As the stock is turned over without limit, each of its cards can be
//! reached at any time: the stock and the waste are one set of cards here.

#![forbid(unsafe_code)]

use crate::games::game_rand::GameRand;
use std::collections::HashSet;

/// The deck in the order it is dealt (the columns one after the other, then
/// the stock from its bottom), a card being suit * 13 + rank - 1 (suits as in
/// game_cards: spades, hearts, diamonds, clubs)
pub type Deck = [u8; 52];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Easy,
    Medium,
    Hard,
}

/// Where a moved card comes from
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// The stock or the waste: this card, drawn until it shows
    Stock(u8),
    /// The end of a column
    Column(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Move {
    Foundation(Source),
    /// The last `count` cards of a column (1 from the stock) to the column `to`
    Column {
        from: Source,
        count: usize,
        to: usize,
    },
}

/// States the solver looks at before it gives a deal up
const SOLVER_STATES: usize = 20_000;
/// Games the simple player plays to rate a deal
const PLAYS: u32 = 60;

fn suit(c: u8) -> usize {
    (c / 13) as usize
}

fn rank(c: u8) -> u8 {
    c % 13 + 1
}

fn red(c: u8) -> bool {
    matches!(suit(c), 1 | 2)
}

#[derive(Clone, Copy)]
struct Column {
    cards: [u8; 19], // 6 face down and a King to Ace run at most
    len: usize,
    down: usize, // face down
}

impl Column {
    fn cards(&self) -> &[u8] {
        &self.cards[..self.len]
    }

    fn accepts(&self, c: u8) -> bool {
        match self.cards().last() {
            None => rank(c) == 13,
            Some(&top) => red(top) != red(c) && rank(top) == rank(c) + 1,
        }
    }

    fn push(&mut self, c: u8) {
        self.cards[self.len] = c;
        self.len += 1;
    }

    fn drop_last(&mut self, count: usize) {
        self.len -= count;
        if self.len > 0 && self.down == self.len {
            self.down -= 1;
        }
    }
}

/// A game under way
#[derive(Clone, Copy)]
pub struct Table {
    columns: [Column; 7],
    foundations: [u8; 4], // the rank reached, by suit
    stock: u64,           // the cards of the stock and the waste, a bit each
}

impl Table {
    pub fn new(deck: &Deck) -> Table {
        let mut columns = [Column { cards: [0; 19], len: 0, down: 0 }; 7];
        let mut cards = deck.iter().copied();
        for (i, col) in columns.iter_mut().enumerate() {
            cards.by_ref().take(i + 1).for_each(|c| col.push(c));
            col.down = i;
        }
        Table { columns, foundations: [0; 4], stock: cards.fold(0, |set, c| set | (1 << c)) }
    }

    pub fn column_len(&self, i: usize) -> usize {
        self.columns[i].len
    }

    /// The rank reached, by suit
    pub fn foundations(&self) -> [u8; 4] {
        self.foundations
    }

    pub fn won(&self) -> bool {
        self.foundations == [13; 4]
    }

    fn stock_cards(&self) -> impl Iterator<Item = u8> + '_ {
        (0..52).filter(|c| self.stock & (1 << c) != 0)
    }

    fn goes_up(&self, c: u8) -> bool {
        self.foundations[suit(c)] + 1 == rank(c)
    }

    /// No card still needs c in a column: it can go up at no cost
    fn safe_up(&self, c: u8) -> bool {
        let others = if red(c) { [0, 3] } else { [1, 2] };
        self.goes_up(c) && others.iter().all(|&s| self.foundations[s] + 1 >= rank(c))
    }

    /// Play m; false (nothing done) when the rules do not allow it
    pub fn play(&mut self, m: Move) -> bool {
        let (from, count) = match m {
            Move::Foundation(from) => (from, 1),
            Move::Column { from, count, .. } => (from, count),
        };
        let mut moved = [0; 13];
        match from {
            Source::Stock(c) if count == 1 && c < 52 && self.stock & (1 << c) != 0 => moved[0] = c,
            Source::Column(i)
                if i < 7 && (1..=13).contains(&count) && count <= self.columns[i].len - self.columns[i].down =>
            {
                moved[..count].copy_from_slice(&self.columns[i].cards()[self.columns[i].len - count..]);
            }
            _ => return false,
        }
        match m {
            Move::Foundation(_) if self.goes_up(moved[0]) => self.foundations[suit(moved[0])] += 1,
            Move::Column { to, .. } if to < 7 && from != Source::Column(to) && self.columns[to].accepts(moved[0]) => {
                moved[..count].iter().for_each(|&c| self.columns[to].push(c));
            }
            _ => return false,
        }
        match from {
            Source::Stock(c) => self.stock &= !(1 << c),
            Source::Column(i) => self.columns[i].drop_last(count),
        }
        true
    }

    /// The cards that can go up to the foundations
    fn ups(&self) -> impl Iterator<Item = (Source, u8)> + '_ {
        let columns =
            self.columns.iter().enumerate().filter_map(|(i, c)| c.cards().last().map(|&c| (Source::Column(i), c)));
        columns.chain(self.stock_cards().map(|c| (Source::Stock(c), c))).filter(|&(_, c)| self.goes_up(c))
    }

    /// The columns c can be put on, a single one of the empty ones
    fn targets(&self, c: u8) -> impl Iterator<Item = usize> + '_ {
        let empty = self.columns.iter().position(|col| col.len == 0);
        (0..7).filter(move |&i| self.columns[i].accepts(c) && (self.columns[i].len > 0 || empty == Some(i)))
    }

    /// The moves of whole face-up runs that turn a card over or empty a column
    fn runs(&self) -> impl Iterator<Item = Move> + '_ {
        self.columns.iter().enumerate().filter(|(_, col)| col.len > 0).flat_map(move |(i, col)| {
            let head = col.cards[col.down];
            // A King at the bottom of its column has nowhere better to go
            let targets = (col.down > 0 || rank(head) != 13).then(|| self.targets(head));
            targets.into_iter().flatten().map(move |to| Move::Column {
                from: Source::Column(i),
                count: col.len - col.down,
                to,
            })
        })
    }

    fn stock_moves(&self) -> impl Iterator<Item = Move> + '_ {
        self.stock_cards()
            .flat_map(move |c| self.targets(c).map(move |to| Move::Column { from: Source::Stock(c), count: 1, to }))
    }

    /// The moves worth trying, the most promising last
    fn moves(&self) -> Vec<Move> {
        if let Some((from, _)) = self.ups().find(|&(_, c)| self.safe_up(c)) {
            return vec![Move::Foundation(from)];
        }
        let mut moves = Vec::new();
        // Part of a run, when the card under it can go up
        for (i, col) in self.columns.iter().enumerate() {
            for at in col.down + 1..col.len {
                if self.goes_up(col.cards[at - 1]) {
                    let part = |to| Move::Column { from: Source::Column(i), count: col.len - at, to };
                    moves.extend(self.targets(col.cards[at]).map(part));
                }
            }
        }
        moves.extend(self.stock_moves());
        moves.extend(self.ups().map(|(from, _)| Move::Foundation(from)));
        let mut runs: Vec<Move> = self.runs().collect();
        runs.sort_by_key(|m| match m {
            Move::Column { from: Source::Column(i), .. } => self.columns[*i].down,
            _ => 0,
        });
        moves.extend(runs);
        moves
    }

    /// The same for two tables that differ by the order of their columns
    fn key(&self) -> u64 {
        let mix = |h: u64, v: u64| (h ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29);
        let columns =
            self.columns.iter().map(|c| c.cards().iter().fold(mix(7, c.down as u64), |h, &c| mix(h, c as u64 + 1)));
        mix(columns.fold(0, u64::wrapping_add), self.stock)
    }
}

/// A way to win the deal, None when none was found (few of these have one)
pub fn solve(deck: &Deck) -> Option<Vec<Move>> {
    let table = Table::new(deck);
    let mut seen = HashSet::from([table.key()]);
    let mut path = Vec::new(); // the move played to reach each table of the stack but the first
    let mut stack = vec![(table, table.moves())];
    while let Some((table, moves)) = stack.last_mut() {
        if table.won() {
            return Some(path);
        }
        let Some(m) = moves.pop() else {
            stack.pop();
            path.pop();
            continue;
        };
        let mut next = *table;
        if !next.play(m) || !seen.insert(next.key()) {
            continue;
        }
        if seen.len() > SOLVER_STATES {
            return None;
        }
        path.push(m);
        stack.push((next, next.moves()));
    }
    None
}

/// The simple player: a card up when one can go, else a card turned over,
/// else a card of the stock put on a column, at random between equals
fn simple_play(deck: &Deck, rand: &mut GameRand) -> bool {
    let mut table = Table::new(deck);
    loop {
        let mut moves: Vec<Move> = table.ups().map(|(from, _)| Move::Foundation(from)).collect();
        if moves.is_empty() {
            moves.extend(
                table.runs().filter(
                    |m| matches!(m, Move::Column { from: Source::Column(i), .. } if table.columns[*i].down > 0),
                ),
            );
        }
        if moves.is_empty() {
            moves.extend(table.stock_moves());
        }
        if moves.is_empty() {
            return table.won();
        }
        table.play(moves[rand.rand() as usize % moves.len()]);
    }
}

/// How often the simple player wins the deal, in percent
pub fn simple_wins(deck: &Deck, rand: &mut GameRand) -> u32 {
    (0..PLAYS).filter(|_| simple_play(deck, rand)).count() as u32 * 100 / PLAYS
}

/// The level of a deal that can be won: the obvious moves nearly always win,
/// win at times, or never do. None between two levels, to keep them apart.
pub fn level_of(simple_wins: u32) -> Option<Level> {
    match simple_wins {
        85.. => Some(Level::Easy),
        10..=50 => Some(Level::Medium),
        0 => Some(Level::Hard),
        _ => None,
    }
}

impl GameRand {
    /// A deck shuffled
    pub fn shuffled(&mut self) -> Deck {
        let mut deck: Deck = std::array::from_fn(|i| i as u8);
        for i in (1..deck.len()).rev() {
            deck.swap(i, self.rand() as usize % (i + 1));
        }
        deck
    }
}

impl Level {
    /// A deal of this level that can be won, the same for the same seed (some
    /// 10 ms, rarely 100)
    pub fn find_deal(self, seed: u32) -> Deck {
        let mut rand = GameRand::new(seed);
        loop {
            let deck = rand.shuffled();
            // Rated first: quicker than the solver
            if level_of(simple_wins(&deck, &mut rand)) == Some(self) && solve(&deck).is_some() {
                return deck;
            }
        }
    }
}
