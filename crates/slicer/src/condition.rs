//! A small evaluator for `compatible_printers_condition` /
//! `compatible_prints_condition` expressions (the boolean subset of Slic3r's
//! PlaceholderParser that profiles use).
//!
//! Supported: numbers, `"strings"`, option references (`nozzle_diameter[0]`,
//! `printer_model`), `== != < > <= >=`, `=~ /regex/` and `!~ /regex/` (regex
//! subset: literals, `.`, `.*`, `.+`, `^`, `$`), `and or not && || !`,
//! parentheses, `true`/`false`. A vector option without an index compares its
//! first element.

use crate::config::Config;

/// Error while evaluating an expression.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("condition error: {0}")]
pub struct ConditionError(pub String);

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Regex(String),
    Op(&'static str),
    LParen,
    RParen,
    LBrack,
    RBrack,
}

fn lex(s: &str) -> Result<Vec<Tok>, ConditionError> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let st = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.' || c[i] == 'e' || c[i] == 'E') {
                i += 1;
            }
            let t: String = c[st..i].iter().collect();
            out.push(Tok::Num(t.parse().map_err(|_| ConditionError(format!("bad number {t}")))?));
            continue;
        }
        if ch.is_alphabetic() || ch == '_' {
            let st = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            let t: String = c[st..i].iter().collect();
            match t.as_str() {
                "and" => out.push(Tok::Op("&&")),
                "or" => out.push(Tok::Op("||")),
                "not" => out.push(Tok::Op("!")),
                _ => out.push(Tok::Ident(t)),
            }
            continue;
        }
        if ch == '"' {
            i += 1;
            let mut t = String::new();
            while i < c.len() && c[i] != '"' {
                if c[i] == '\\' && i + 1 < c.len() {
                    i += 1;
                }
                t.push(c[i]);
                i += 1;
            }
            i += 1;
            out.push(Tok::Str(t));
            continue;
        }
        let two: String = c[i..(i + 2).min(c.len())].iter().collect();
        let op2 = ["==", "!=", "<=", ">=", "&&", "||", "=~", "!~", "<>"].iter().find(|o| **o == two);
        if let Some(op) = op2 {
            i += 2;
            let op: &'static str = if *op == "<>" { "!=" } else { op };
            out.push(Tok::Op(op));
            if op == "=~" || op == "!~" {
                while i < c.len() && c[i].is_whitespace() {
                    i += 1;
                }
                if c.get(i) != Some(&'/') {
                    return Err(ConditionError("expected /regex/".into()));
                }
                i += 1;
                let mut t = String::new();
                while i < c.len() && c[i] != '/' {
                    if c[i] == '\\' && i + 1 < c.len() {
                        t.push(c[i]);
                        i += 1;
                    }
                    t.push(c[i]);
                    i += 1;
                }
                i += 1;
                out.push(Tok::Regex(t));
            }
            continue;
        }
        match ch {
            '(' => out.push(Tok::LParen),
            ')' => out.push(Tok::RParen),
            '[' => out.push(Tok::LBrack),
            ']' => out.push(Tok::RBrack),
            '<' => out.push(Tok::Op("<")),
            '>' => out.push(Tok::Op(">")),
            '!' => out.push(Tok::Op("!")),
            '=' => out.push(Tok::Op("==")),
            _ => return Err(ConditionError(format!("unexpected '{ch}'"))),
        }
        i += 1;
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq)]
enum Val {
    Num(f64),
    Str(String),
    Bool(bool),
}

impl Val {
    fn truthy(&self) -> bool {
        match self {
            Val::Bool(b) => *b,
            Val::Num(n) => *n != 0.0,
            Val::Str(s) => !s.is_empty(),
        }
    }
    fn as_str(&self) -> String {
        match self {
            Val::Str(s) => s.clone(),
            Val::Num(n) => crate::options::format_float(*n),
            Val::Bool(b) => if *b { "1" } else { "0" }.into(),
        }
    }
}

struct Parser<'a> {
    toks: Vec<Tok>,
    pos: usize,
    configs: &'a [&'a Config],
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        self.pos += 1;
        t
    }
    fn or(&mut self) -> Result<Val, ConditionError> {
        let mut v = self.and()?;
        while self.peek() == Some(&Tok::Op("||")) {
            self.pos += 1;
            let r = self.and()?;
            v = Val::Bool(v.truthy() || r.truthy());
        }
        Ok(v)
    }
    fn and(&mut self) -> Result<Val, ConditionError> {
        let mut v = self.unary()?;
        while self.peek() == Some(&Tok::Op("&&")) {
            self.pos += 1;
            let r = self.unary()?;
            v = Val::Bool(v.truthy() && r.truthy());
        }
        Ok(v)
    }
    fn unary(&mut self) -> Result<Val, ConditionError> {
        if self.peek() == Some(&Tok::Op("!")) {
            self.pos += 1;
            let v = self.unary()?;
            return Ok(Val::Bool(!v.truthy()));
        }
        self.cmp()
    }
    fn cmp(&mut self) -> Result<Val, ConditionError> {
        let l = self.atom()?;
        let op = match self.peek() {
            Some(Tok::Op(op)) if ["==", "!=", "<", ">", "<=", ">=", "=~", "!~"].contains(op) => *op,
            _ => return Ok(l),
        };
        self.pos += 1;
        if op == "=~" || op == "!~" {
            let re = match self.next() {
                Some(Tok::Regex(r)) => r,
                _ => return Err(ConditionError("expected regex".into())),
            };
            let m = regex_match(&re, &l.as_str());
            return Ok(Val::Bool(if op == "=~" { m } else { !m }));
        }
        let r = self.atom()?;
        let ord = match (&l, &r) {
            (Val::Str(a), Val::Str(b)) => a.partial_cmp(b),
            _ => {
                let a = to_num(&l);
                let b = to_num(&r);
                match (a, b) {
                    (Some(a), Some(b)) => {
                        if op == "==" || op == "!=" {
                            // Slic3r compares floats with a small epsilon.
                            let eq = (a - b).abs() < 1e-6;
                            return Ok(Val::Bool(if op == "==" { eq } else { !eq }));
                        }
                        a.partial_cmp(&b)
                    }
                    _ => l.as_str().partial_cmp(&r.as_str()),
                }
            }
        };
        let ord = ord.ok_or_else(|| ConditionError("incomparable".into()))?;
        use std::cmp::Ordering::*;
        Ok(Val::Bool(match op {
            "==" => ord == Equal,
            "!=" => ord != Equal,
            "<" => ord == Less,
            ">" => ord == Greater,
            "<=" => ord != Greater,
            ">=" => ord != Less,
            _ => unreachable!(),
        }))
    }
    fn atom(&mut self) -> Result<Val, ConditionError> {
        match self.next() {
            Some(Tok::Num(n)) => Ok(Val::Num(n)),
            Some(Tok::Str(s)) => Ok(Val::Str(s)),
            Some(Tok::LParen) => {
                let v = self.or()?;
                if self.next() != Some(Tok::RParen) {
                    return Err(ConditionError("expected )".into()));
                }
                Ok(v)
            }
            Some(Tok::Ident(id)) => {
                if id == "true" {
                    return Ok(Val::Bool(true));
                }
                if id == "false" {
                    return Ok(Val::Bool(false));
                }
                let mut idx = 0usize;
                if self.peek() == Some(&Tok::LBrack) {
                    self.pos += 1;
                    let v = self.or()?;
                    idx = to_num(&v).unwrap_or(0.0) as usize;
                    if self.next() != Some(Tok::RBrack) {
                        return Err(ConditionError("expected ]".into()));
                    }
                }
                let raw = self
                    .configs
                    .iter()
                    .find_map(|c| c.get(&id).map(|v| v.at(idx).unwrap_or("").to_string()))
                    .ok_or_else(|| ConditionError(format!("unknown variable {id}")))?;
                Ok(match raw.trim().trim_end_matches('%').parse::<f64>() {
                    Ok(n) if !raw.trim().is_empty() => Val::Num(n),
                    _ => Val::Str(raw),
                })
            }
            t => Err(ConditionError(format!("unexpected token {t:?}"))),
        }
    }
}

fn to_num(v: &Val) -> Option<f64> {
    match v {
        Val::Num(n) => Some(*n),
        Val::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Val::Str(s) => s.parse().ok(),
    }
}

/// Minimal regex matcher (unanchored search) supporting literals, `.`, `*`, `+`,
/// `?` after a single atom, `^`, `$`, and `\` escapes.
fn regex_match(re: &str, text: &str) -> bool {
    #[derive(Clone, Copy, Debug)]
    enum Atom {
        Any,
        Ch(char),
    }
    let mut items: Vec<(Atom, char)> = Vec::new(); // (atom, quantifier: ' ', '*', '+', '?')
    let rc: Vec<char> = re.chars().collect();
    let (mut start_anchor, mut end_anchor) = (false, false);
    let mut i = 0;
    while i < rc.len() {
        let a = match rc[i] {
            '^' if i == 0 => {
                start_anchor = true;
                i += 1;
                continue;
            }
            '$' if i == rc.len() - 1 => {
                end_anchor = true;
                i += 1;
                continue;
            }
            '.' => Atom::Any,
            '\\' if i + 1 < rc.len() => {
                i += 1;
                Atom::Ch(rc[i])
            }
            c => Atom::Ch(c),
        };
        i += 1;
        let q = match rc.get(i) {
            Some(&q @ ('*' | '+' | '?')) => {
                i += 1;
                q
            }
            _ => ' ',
        };
        items.push((a, q));
    }
    let t: Vec<char> = text.chars().collect();
    fn m(items: &[(Atom, char)], t: &[char], end_anchor: bool) -> bool {
        let Some(&(a, q)) = items.first() else {
            return !end_anchor || t.is_empty();
        };
        let ok = |c: char| match a {
            Atom::Any => true,
            Atom::Ch(x) => x == c,
        };
        match q {
            ' ' => !t.is_empty() && ok(t[0]) && m(&items[1..], &t[1..], end_anchor),
            '?' => m(&items[1..], t, end_anchor) || (!t.is_empty() && ok(t[0]) && m(&items[1..], &t[1..], end_anchor)),
            _ => {
                let min = if q == '+' { 1 } else { 0 };
                let mut n = 0;
                while n < t.len() && ok(t[n]) {
                    n += 1;
                }
                (min..=n).rev().any(|k| m(&items[1..], &t[k..], end_anchor))
            }
        }
    }
    if start_anchor {
        m(&items, &t, end_anchor)
    } else {
        (0..=t.len()).any(|s| m(&items, &t[s..], end_anchor))
    }
}

/// Evaluate a boolean expression against configs (first config that has a
/// key wins). An empty expression is `true`.
pub fn evaluate(expr: &str, configs: &[&Config]) -> Result<bool, ConditionError> {
    if expr.trim().is_empty() {
        return Ok(true);
    }
    let toks = lex(expr)?;
    let mut p = Parser { toks, pos: 0, configs };
    let v = p.or()?;
    if p.pos < p.toks.len() {
        return Err(ConditionError("trailing tokens".into()));
    }
    Ok(v.truthy())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn basics() {
        let mut c = Config::new();
        c.set("nozzle_diameter", vec!["0.4"]);
        c.set("printer_notes", "PRINTER_VENDOR_PRUSA3D PRINTER_MODEL_MK3");
        c.set("printer_model", "Bambu Lab A1");
        let e = |s| evaluate(s, &[&c]).unwrap();
        assert!(e(""));
        assert!(e("nozzle_diameter[0]==0.4"));
        assert!(!e("nozzle_diameter[0] == 0.6"));
        assert!(e("printer_notes=~/.*PRINTER_VENDOR_PRUSA3D.*/ and nozzle_diameter[0]==0.4"));
        assert!(e("printer_notes!~/.*MINI.*/"));
        assert!(e("printer_model == \"Bambu Lab A1\" && !(nozzle_diameter[0] > 0.5)"));
        assert!(e("printer_notes=~/^PRINTER/"));
        assert!(!e("printer_notes=~/MK3$X/"));
        assert!(evaluate("unknown_key == 1", &[&c]).is_err());
    }
}
