//! pdf_text: the text of a PDF page, searched and selected by the places of
//! its characters.

use crate::support::Suite;
use lookin::preview::pdf_text::{find_all, fold, PageText, Rect};

pub const SUITE: Suite = Suite {
    name: "pdf_text",
    display: false,
    cases: &[("searches", searches), ("places", places), ("areas", areas), ("uneven", uneven)],
    ..Suite::BASE
};

/// Lines of characters 10 wide and 12 high, a line every 20
fn page(text: &str) -> PageText {
    let (mut x, mut y) = (0.0, 0.0);
    let rects = text
        .chars()
        .map(|c| -> Rect {
            if c == '\n' {
                let r = [x, y, x, y + 12.0];
                (x, y) = (0.0, y + 20.0);
                return r;
            }
            x += 10.0;
            [x - 10.0, y, x, y + 12.0]
        })
        .collect();
    PageText::new(text, rects)
}

fn searches() {
    let p = page("Été en\nville, ÉTÉ");
    assert_eq!(find_all(&p.folded, &fold("été")), [0, 14]);
    assert_eq!(find_all(&p.folded, &fold("en ville")), [4]); // over the line break
    assert_eq!(find_all(&p.folded, &fold("hiver")), Vec::<usize>::new());
    assert_eq!(find_all(&p.folded, &fold("")), Vec::<usize>::new());
    assert_eq!(find_all(&fold("aaaa"), &fold("aa")), [0, 2]);
    assert_eq!(find_all(&fold("a"), &fold("aa")), Vec::<usize>::new());
}

fn places() {
    let p = page("one two_3\nend");
    assert_eq!(p.caret(12.0, 5.0), 1); // the left half of 'n'
    assert_eq!(p.caret(18.0, 5.0), 2); // its right half
    assert_eq!(p.caret(500.0, 5.0), 9); // right of the line: before its break
    assert_eq!(p.caret(-5.0, 25.0), 10);
    assert_eq!(p.caret(500.0, 500.0), 13);
    assert_eq!(p.word(55.0, 5.0), (4, 9));
    assert_eq!(p.word(35.0, 5.0), (3, 4)); // the space
    assert_eq!(p.word(5.0, 25.0), (10, 13));
    assert_eq!(p.line(55.0, 5.0), (0, 9));
    assert_eq!(p.line(5.0, 25.0), (10, 13));
    assert_eq!(p.text(4, 12), "two_3\nen");
    assert_eq!(p.text(11, usize::MAX), "nd");
    let empty = PageText::default();
    assert_eq!((empty.caret(1.0, 1.0), empty.word(1.0, 1.0), empty.line(1.0, 1.0)), (0, (0, 0), (0, 0)));
    assert_eq!(empty.text(3, 5), "");
}

fn areas() {
    let p = page("one two\nend");
    assert_eq!(p.areas(4, 7), [[40.0, 0.0, 70.0, 12.0]]);
    assert_eq!(p.areas(5, 10), [[50.0, 0.0, 70.0, 12.0], [0.0, 20.0, 20.0, 32.0]]);
    assert_eq!(p.areas(3, 3), Vec::<Rect>::new());
    assert_eq!(p.areas(9, usize::MAX), [[10.0, 20.0, 30.0, 32.0]]);
    // Two columns without a break between: apart
    let p = PageText::new("ab", vec![[0.0, 0.0, 10.0, 12.0], [200.0, 300.0, 210.0, 312.0]]);
    assert_eq!(p.areas(0, 2).len(), 2);
}

fn uneven() {
    // More characters than places, or the other way round
    let p = PageText::new("abc", vec![[0.0; 4]; 2]);
    assert_eq!((p.chars.len(), p.rects.len(), p.folded.len()), (2, 2, 2));
    let p = PageText::new("a", vec![[0.0; 4]; 5]);
    assert_eq!((p.chars.len(), p.rects.len()), (1, 1));
    // The text alone
    let p = PageText::new("abc", Vec::new());
    assert_eq!(p.folded.len(), 3);
    assert_eq!(p.areas(0, 3), Vec::<Rect>::new());
}
