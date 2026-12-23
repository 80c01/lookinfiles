//! solitaire_win: every card leaves its foundation, from the Kings down,
//! stays above the floor and goes out of the table; without animation the
//! foundations stay whole.

use crate::support::Suite;
use lookin::games::solitaire_win::{Place, WinShow};
use std::cell::RefCell;

pub const SUITE: Suite = Suite {
    name: "solitaire_win",
    display: false,
    cases: &[("cards_leave", cards_leave), ("still", still)],
    ..Suite::BASE
};

fn place() -> Place {
    let foundations = std::array::from_fn(|i| (440.0 + i as f64 * 85.0, 20.0));
    Place { width: 800.0, height: 600.0, card_width: 65.0, card_height: 90.0, foundations }
}

fn cards_leave() {
    let place = place();
    let mut win = WinShow::new(5, true);
    assert_eq!([0, 1, 2, 3].map(|i| win.left(i)), [13; 4]);
    let seen = RefCell::new(Vec::new());
    let mut now = 1_000_000;
    let mut frames = 0;
    while !win.done() {
        frames += 1;
        assert!(frames < 60 * 30, "over in 30 s");
        now += 16_667;
        win.advance(now, &place, 1, |_, c| {
            assert!(c.y <= 510.0 && c.x > -65.0 && c.x < 800.0);
            let mut seen = seen.borrow_mut();
            if !seen.contains(&(c.foundation, c.rank)) {
                seen.push((c.foundation, c.rank));
            }
        });
    }
    let want: Vec<(usize, i32)> = (0..52).map(|i| (i % 4, 13 - (i / 4) as i32)).collect();
    assert_eq!(*seen.borrow(), want);
    assert_eq!([0, 1, 2, 3].map(|i| win.left(i)), [0; 4]);
}

fn still() {
    let win = WinShow::new(5, false);
    assert!(win.done());
    assert_eq!([0, 1, 2, 3].map(|i| win.left(i)), [13; 4]);
}
