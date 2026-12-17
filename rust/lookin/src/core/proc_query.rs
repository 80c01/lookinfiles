//! The filter of the process list (src/core/proc_query.h)

use crate::glib::{self, cstr, Gboolean};
use std::ffi::{c_char, c_int, c_uint};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Field {
    Cpu,
    Mem,
    Threads,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Op {
    Gt,
    Ge,
    Lt,
    Le,
}

#[derive(Clone, Copy, Debug)]
struct Condition {
    field: Field,
    op: Op,
    value: f64, // percent, bytes or threads
}

/// ProcQuery (opaque to C)
pub struct ProcQuery {
    words: Vec<Vec<u8>>, // casefolded
    conds: Vec<Condition>,
}

/// ProcQueryRow
#[repr(C)]
pub struct ProcQueryRow {
    pub name: *const c_char,
    pub user: *const c_char,
    pub pid: c_int,
    pub cpu: f64,
    pub rss: u64,
    pub threads: c_uint,
}

const FIELDS: [(&[u8], Field); 3] = [(b"cpu", Field::Cpu), (b"mem", Field::Mem), (b"threads", Field::Threads)];

/// Multiplier of a memory unit (the rest of the token, casefolded), 0 when
/// unknown: K, M, G, T, then an optional B or o; no unit at all is MB
fn mem_unit(unit: &[u8]) -> f64 {
    if unit.is_empty() {
        return 1e6;
    }
    let mult = match unit[0] {
        b'k' => 1e3,
        b'm' => 1e6,
        b'g' => 1e9,
        b't' => 1e12,
        _ => 1.0,
    };
    let mut rest = if mult != 1.0 { &unit[1..] } else { unit };
    if matches!(rest.first(), Some(b'b' | b'o')) {
        rest = &rest[1..];
    }
    if rest.is_empty() {
        mult
    } else {
        0.0
    }
}

enum Token {
    Word,
    Condition(Condition),
    /// A condition being typed: left out
    Partial,
}

fn parse_condition(token: &[u8]) -> Token {
    let Some((field, p)) = FIELDS.iter().find_map(|&(name, field)| {
        token.strip_prefix(name).filter(|rest| matches!(rest.first(), Some(b'<' | b'>'))).map(|rest| (field, rest))
    }) else {
        return Token::Word;
    };
    let greater = p[0] == b'>';
    let mut p = &p[1..];
    let equal = p.first() == Some(&b'=');
    if equal {
        p = &p[1..];
    }
    let op = match (greater, equal) {
        (true, true) => Op::Ge,
        (true, false) => Op::Gt,
        (false, true) => Op::Le,
        (false, false) => Op::Lt,
    };
    // The number: digits, one decimal point or comma
    let mut num = Vec::new();
    let mut point = false;
    for &c in p {
        let c = if c == b',' { b'.' } else { c };
        if c == b'.' && !point {
            point = true;
        } else if !c.is_ascii_digit() {
            break;
        }
        num.push(c);
    }
    let rest = &p[num.len()..];
    if !num.iter().any(u8::is_ascii_digit) {
        return Token::Partial;
    }
    let mut value = glib::ascii_strtod(&num).0;
    match field {
        Field::Cpu => {
            let rest = rest.strip_prefix(b"%").unwrap_or(rest);
            if !rest.is_empty() {
                return Token::Partial;
            }
        }
        Field::Mem => {
            let mult = mem_unit(rest);
            if mult == 0.0 {
                return Token::Partial;
            }
            value *= mult;
        }
        Field::Threads => {
            if !rest.is_empty() {
                return Token::Partial;
            }
        }
    }
    Token::Condition(Condition { field, op, value })
}

pub fn parse(text: &[u8]) -> Option<ProcQuery> {
    let folded = glib::casefold(text);
    let mut q = ProcQuery { words: Vec::new(), conds: Vec::new() };
    for t in folded.split(|c| b" \t\n".contains(c)).filter(|t| !t.is_empty()) {
        match parse_condition(t) {
            Token::Word => q.words.push(t.to_vec()),
            Token::Condition(c) => q.conds.push(c),
            Token::Partial => {}
        }
    }
    (!q.words.is_empty() || !q.conds.is_empty()).then_some(q)
}

impl ProcQuery {
    fn match_words(&self, row: &ProcQueryRow) -> bool {
        if self.words.is_empty() {
            return true;
        }
        // SAFETY: the row's strings are NULL or C strings
        let (name, user) = unsafe { (cstr(row.name).unwrap_or_default(), cstr(row.user).unwrap_or_default()) };
        let text = [name, b" ", user, b" ", row.pid.to_string().as_bytes()].concat();
        let folded = glib::casefold(&text);
        self.words.iter().all(|w| folded.windows(w.len()).any(|x| x == w.as_slice()))
    }

    fn match_values(&self, row: &ProcQueryRow) -> bool {
        self.conds.iter().all(|c| {
            let v = match c.field {
                Field::Cpu => row.cpu,
                Field::Mem => row.rss as f64,
                Field::Threads => row.threads as f64,
            };
            match c.op {
                Op::Gt => v > c.value,
                Op::Ge => v >= c.value,
                Op::Lt => v < c.value,
                Op::Le => v <= c.value,
            }
        })
    }
}

/// # Safety
/// `text` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn proc_query_parse(text: *const c_char) -> *mut ProcQuery {
    cstr(text).and_then(parse).map_or(std::ptr::null_mut(), |q| Box::into_raw(Box::new(q)))
}

/// # Safety
/// `q` is NULL or from proc_query_parse().
#[no_mangle]
pub unsafe extern "C" fn proc_query_free(q: *mut ProcQuery) {
    if !q.is_null() {
        drop(Box::from_raw(q));
    }
}

/// # Safety
/// `q` is NULL or a query.
#[no_mangle]
pub unsafe extern "C" fn proc_query_has_conditions(q: *const ProcQuery) -> Gboolean {
    q.as_ref().is_some_and(|q| !q.conds.is_empty()) as Gboolean
}

/// # Safety
/// `q` is NULL or a query; `row` is valid.
#[no_mangle]
pub unsafe extern "C" fn proc_query_match_words(q: *const ProcQuery, row: *const ProcQueryRow) -> Gboolean {
    q.as_ref().map_or(true, |q| q.match_words(&*row)) as Gboolean
}

/// # Safety
/// `q` is NULL or a query; `row` is valid.
#[no_mangle]
pub unsafe extern "C" fn proc_query_match_values(q: *const ProcQuery, row: *const ProcQueryRow) -> Gboolean {
    q.as_ref().map_or(true, |q| q.match_values(&*row)) as Gboolean
}
