//! The expressions of the Vim mode (Ctrl+R = in Insert mode): numbers,
//! strings, + - * / % . and a few functions

#![forbid(unsafe_code)]

use super::vim_error::VimError;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Text(String),
}

impl Value {
    pub fn text(&self) -> String {
        match self {
            Value::Int(n) => n.to_string(),
            Value::Float(f) => float_text(*f),
            Value::Text(s) => s.clone(),
        }
    }

    /// A text counts for the number it starts with
    fn number(&self) -> Value {
        let Value::Text(s) = self else { return self.clone() };
        let digits: String =
            s.char_indices().take_while(|&(i, c)| c.is_ascii_digit() || (i == 0 && c == '-')).map(|(_, c)| c).collect();
        Value::Int(digits.parse().unwrap_or(0))
    }

    fn float(&self) -> f64 {
        match self.number() {
            Value::Int(n) => n as f64,
            Value::Float(f) => f,
            Value::Text(_) => 0.0,
        }
    }

    fn int(&self) -> i64 {
        match self.number() {
            Value::Int(n) => n,
            Value::Float(f) => f as i64,
            Value::Text(_) => 0,
        }
    }
}

/// As Vim shows it: six decimals at most, always with a point (0.3, 2.0),
/// 1.5e10 for the large and the small ones
fn float_text(f: f64) -> String {
    let trimmed = |s: &str| {
        let s = s.trim_end_matches('0');
        if s.ends_with('.') {
            format!("{s}0")
        } else {
            s.to_string()
        }
    };
    if !f.is_finite() {
        return f.to_string().to_lowercase();
    }
    if f == 0.0 || (1e-3..1e7).contains(&f.abs()) {
        return trimmed(&format!("{f:.6}"));
    }
    let s = format!("{f:.6e}");
    let (mantissa, exponent) = s.split_once('e').unwrap_or((&s, "0"));
    format!("{}e{exponent}", trimmed(mantissa))
}

/// What only the editor knows: a register ("@a") or a function and its
/// arguments; None: unknown
pub type Lookup<'a> = &'a dyn Fn(&str, &[Value]) -> Option<Value>;

struct Parser<'a> {
    s: Vec<char>,
    p: usize,
    depth: usize,
    lookup: Lookup<'a>,
}

type Res = Result<Value, VimError>;

impl Parser<'_> {
    fn peek(&mut self) -> Option<char> {
        while self.s.get(self.p).is_some_and(|c| c.is_whitespace()) {
            self.p += 1;
        }
        self.s.get(self.p).copied()
    }

    fn take(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        self.p += usize::from(found);
        found
    }

    fn sum(&mut self) -> Res {
        self.depth += 1;
        if self.depth > 100 {
            return Err("E1169: Expression too recursive".into());
        }
        let mut a = self.product()?;
        while let Some(op @ ('+' | '-' | '.')) = self.peek() {
            self.p += 1;
            if op == '.' {
                self.p += usize::from(self.s.get(self.p) == Some(&'.')); // .. too
                a = Value::Text(a.text() + &self.product()?.text());
            } else {
                let b = self.product()?;
                a = arithmetic(op, &a, &b)?;
            }
        }
        self.depth -= 1;
        Ok(a)
    }

    fn product(&mut self) -> Res {
        let mut a = self.unary()?;
        while let Some(op @ ('*' | '/' | '%')) = self.peek() {
            self.p += 1;
            let b = self.unary()?;
            a = arithmetic(op, &a, &b)?;
        }
        Ok(a)
    }

    fn unary(&mut self) -> Res {
        let mut negative = false;
        while let Some(c @ ('-' | '+')) = self.peek() {
            self.p += 1;
            negative ^= c == '-';
        }
        let v = self.primary()?;
        if negative {
            return arithmetic('-', &Value::Int(0), &v);
        }
        Ok(v)
    }

    fn primary(&mut self) -> Res {
        match self.peek() {
            Some('(') => {
                self.p += 1;
                let v = self.sum()?;
                if !self.take(')') {
                    return Err("E110: Missing ')'".into());
                }
                Ok(v)
            }
            Some(c) if c.is_ascii_digit() => self.number(),
            Some(q @ ('\'' | '"')) => self.string(q),
            Some('@') => {
                self.p += 1;
                let name = self.s.get(self.p).copied().unwrap_or('"');
                self.p += 1;
                Ok((self.lookup)(&format!("@{name}"), &[]).unwrap_or(Value::Text(String::new())))
            }
            Some(c) if c.is_ascii_alphabetic() => self.function(),
            _ => Err(self.invalid()),
        }
    }

    fn invalid(&self) -> VimError {
        format!("E15: Invalid expression: {}", self.s.iter().collect::<String>()).into()
    }

    fn number(&mut self) -> Res {
        let from = self.p;
        let digits = |p: &mut Self, radix: u32| {
            while p.s.get(p.p).is_some_and(|c| c.is_digit(radix)) {
                p.p += 1;
            }
        };
        let too_big = |_| VimError::from("E1510: Value too large");
        if self.s[from] == '0' {
            let radix = match self.s.get(from + 1) {
                Some('x' | 'X') => 16,
                Some('b' | 'B') => 2,
                _ => 10,
            };
            if radix != 10 {
                self.p += 2;
                digits(self, radix);
                let t: String = self.s[from + 2..self.p].iter().collect();
                if t.is_empty() {
                    return Err(self.invalid());
                }
                return i64::from_str_radix(&t, radix).map(Value::Int).map_err(too_big);
            }
        }
        digits(self, 10);
        let float = self.s.get(self.p) == Some(&'.') && self.s.get(self.p + 1).is_some_and(char::is_ascii_digit);
        if float {
            self.p += 1;
            digits(self, 10);
        }
        let t: String = self.s[from..self.p].iter().collect();
        if float {
            return t.parse().map(Value::Float).map_err(|_| self.invalid());
        }
        t.parse().map(Value::Int).map_err(too_big)
    }

    /// '...' as it is ('' for a quote), "..." with \n, \t, \" and \\
    fn string(&mut self, quote: char) -> Res {
        let mut out = String::new();
        self.p += 1;
        loop {
            let c = *self.s.get(self.p).ok_or("E114: Missing quote")?;
            self.p += 1;
            if c == quote {
                if quote == '"' || self.s.get(self.p) != Some(&'\'') {
                    return Ok(Value::Text(out));
                }
                self.p += 1;
                out.push('\'');
            } else if c == '\\' && quote == '"' {
                let c = *self.s.get(self.p).ok_or("E114: Missing quote")?;
                self.p += 1;
                out.push(match c {
                    'n' => '\n',
                    't' => '\t',
                    c => c,
                });
            } else {
                out.push(c);
            }
        }
    }

    fn function(&mut self) -> Res {
        let from = self.p;
        while self.s.get(self.p).is_some_and(|c| c.is_ascii_alphanumeric()) {
            self.p += 1;
        }
        let name: String = self.s[from..self.p].iter().collect();
        if !self.take('(') {
            return Err(format!("E121: Undefined variable: {name}").into());
        }
        let mut args = Vec::new();
        while !self.take(')') {
            if !args.is_empty() && !self.take(',') {
                return Err(self.invalid());
            }
            args.push(self.sum()?);
        }
        let x = args.first().map_or(0.0, Value::float);
        let text = args.first().map(Value::text).unwrap_or_default();
        Ok(match (name.as_str(), args.as_slice()) {
            ("abs", [Value::Float(f)]) => Value::Float(f.abs()),
            ("abs", [v]) => Value::Int(v.int().wrapping_abs()),
            ("ceil", [_]) => Value::Float(x.ceil()),
            ("floor", [_]) => Value::Float(x.floor()),
            ("round", [_]) => Value::Float(x.round()),
            ("sqrt", [_]) => Value::Float(x.sqrt()),
            ("pow", [_, y]) => Value::Float(x.powf(y.float())),
            ("float2nr", [v]) => Value::Int(v.int()),
            ("strlen" | "len", [_]) => Value::Int(text.len() as i64),
            ("toupper", [_]) => Value::Text(text.to_uppercase()),
            ("tolower", [_]) => Value::Text(text.to_lowercase()),
            ("repeat", [_, n]) => {
                let n = n.int().max(0) as usize;
                if text.len().saturating_mul(n) > 1_000_000 {
                    return Err("E1510: Value too large".into());
                }
                Value::Text(text.repeat(n))
            }
            _ => (self.lookup)(&name, &args).ok_or(format!("E117: Unknown function: {name}"))?,
        })
    }
}

fn arithmetic(op: char, a: &Value, b: &Value) -> Res {
    let (a, b) = (a.number(), b.number());
    if let (Value::Int(x), Value::Int(y)) = (&a, &b) {
        if *y == 0 && matches!(op, '/' | '%') {
            return Err("E1154: Divide by zero".into());
        }
        return Ok(Value::Int(match op {
            '+' => x.wrapping_add(*y),
            '-' => x.wrapping_sub(*y),
            '*' => x.wrapping_mul(*y),
            '/' => x.wrapping_div(*y),
            _ => x.wrapping_rem(*y),
        }));
    }
    let (x, y) = (a.float(), b.float());
    Ok(Value::Float(match op {
        '+' => x + y,
        '-' => x - y,
        '*' => x * y,
        '/' => x / y,
        _ => return Err("E804: Cannot use '%' with Float".into()),
    }))
}

/// The value of an expression, or the error message
pub fn eval(text: &str, lookup: Lookup) -> Res {
    let mut p = Parser { s: text.chars().collect(), p: 0, depth: 0, lookup };
    let v = p.sum()?;
    if p.peek().is_some() {
        return Err(p.invalid());
    }
    Ok(v)
}
