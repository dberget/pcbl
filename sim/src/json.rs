// SPDX-License-Identifier: Apache-2.0
//! Enough JSON to read board.net.json.
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    List(Vec<Json>),
    Map(BTreeMap<String, Json>),
}
impl Json {
    pub fn get(&self, key: &str) -> &Json {
        match self {
            Json::Map(m) => m.get(key).unwrap_or(&Json::Null),
            _ => &Json::Null,
        }
    }
    pub fn text(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn num(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }
    pub fn list(&self) -> &[Json] {
        match self {
            Json::List(v) => v,
            _ => &[],
        }
    }
}

pub fn parse(text: &str) -> Result<Json, String> {
    let mut p = Parser {
        s: text.as_bytes(),
        i: 0,
    };
    let v = p.value(0)?;
    p.space();
    if p.i < p.s.len() {
        return Err(format!("text after the JSON, at byte {}", p.i));
    }
    Ok(v)
}

pub fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o += "\\\"",
            '\\' => o += "\\\\",
            // So that no text can end a script element.
            '<' => o += "\\u003c",
            c if (c as u32) < 32 => o += &format!("\\u{:04x}", c as u32),
            c => o.push(c),
        }
    }
    o + "\""
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}
impl Parser<'_> {
    fn space(&mut self) {
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1
        }
    }
    fn need(&mut self, word: &str) -> Result<(), String> {
        if !self.s[self.i..].starts_with(word.as_bytes()) {
            return Err(format!("expected {word} at byte {}", self.i));
        }
        self.i += word.len();
        Ok(())
    }
    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > 64 {
            return Err("JSON is nested too deep".into());
        }
        self.space();
        match self.s.get(self.i) {
            Some(b'{') => {
                self.i += 1;
                let mut m = BTreeMap::new();
                loop {
                    self.space();
                    if self.s.get(self.i) == Some(&b'}') {
                        break;
                    }
                    let k = self.string()?;
                    self.space();
                    self.need(":")?;
                    m.insert(k, self.value(depth + 1)?);
                    self.space();
                    if self.s.get(self.i) != Some(&b',') {
                        break;
                    }
                    self.i += 1;
                }
                self.need("}")?;
                Ok(Json::Map(m))
            }
            Some(b'[') => {
                self.i += 1;
                let mut v = vec![];
                loop {
                    self.space();
                    if self.s.get(self.i) == Some(&b']') {
                        break;
                    }
                    v.push(self.value(depth + 1)?);
                    self.space();
                    if self.s.get(self.i) != Some(&b',') {
                        break;
                    }
                    self.i += 1;
                }
                self.need("]")?;
                Ok(Json::List(v))
            }
            Some(b'"') => Ok(Json::Str(self.string()?)),
            Some(b't') => self.need("true").map(|_| Json::Bool(true)),
            Some(b'f') => self.need("false").map(|_| Json::Bool(false)),
            Some(b'n') => self.need("null").map(|_| Json::Null),
            _ => {
                let start = self.i;
                while self
                    .s
                    .get(self.i)
                    .is_some_and(|c| c.is_ascii_digit() || b"+-.eE".contains(c))
                {
                    self.i += 1
                }
                std::str::from_utf8(&self.s[start..self.i])
                    .ok()
                    .and_then(|t| t.parse().ok())
                    .map(Json::Num)
                    .ok_or(format!("expected a value at byte {start}"))
            }
        }
    }
    fn string(&mut self) -> Result<String, String> {
        self.need("\"")?;
        let mut o = vec![];
        loop {
            let c = *self.s.get(self.i).ok_or("text without an end")?;
            self.i += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let e = *self.s.get(self.i).ok_or("text without an end")?;
                    self.i += 1;
                    match e {
                        b'n' => o.push(b'\n'),
                        b't' => o.push(b'\t'),
                        b'r' => o.push(b'\r'),
                        b'b' => o.push(8),
                        b'f' => o.push(12),
                        b'u' => {
                            let h = self.s.get(self.i..self.i + 4).ok_or("bad escape")?;
                            self.i += 4;
                            let n = std::str::from_utf8(h)
                                .ok()
                                .and_then(|h| u32::from_str_radix(h, 16).ok())
                                .ok_or("bad escape")?;
                            let c = char::from_u32(n).unwrap_or('\u{fffd}');
                            o.extend(c.to_string().bytes())
                        }
                        e => o.push(e),
                    }
                }
                c => o.push(c),
            }
        }
        String::from_utf8(o).map_err(|_| "text is not UTF-8".into())
    }
}
