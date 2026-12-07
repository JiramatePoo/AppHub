//! Small JSON reader/writer for app set files (winget export format plus AppHub's extra key). No external crate:
//! app sets are small, and the parser rejects anything odd instead of guessing. Limits: depth 32, 4 MB input.

use std::fmt::Write;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    /// Keys in file order.
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(v) => v.iter().find(|(k, _)| k == key).map(|(_, x)| x),
            _ => None,
        }
    }
    pub fn str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn arr(&self) -> &[Json] {
        match self {
            Json::Arr(v) => v,
            _ => &[],
        }
    }
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
    depth: usize,
}

impl P<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> Result<(), String> {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at byte {}", c as char, self.i))
        }
    }
    fn value(&mut self) -> Result<Json, String> {
        self.ws();
        if self.depth > 32 {
            return Err("nested too deeply".into());
        }
        match self.s.get(self.i) {
            Some(b'{') => {
                self.i += 1;
                self.depth += 1;
                let mut v = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    self.depth -= 1;
                    return Ok(Json::Obj(v));
                }
                loop {
                    self.ws();
                    let k = self.string()?;
                    self.eat(b':')?;
                    let x = self.value()?;
                    v.push((k, x));
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            self.depth -= 1;
                            return Ok(Json::Obj(v));
                        }
                        _ => return Err(format!("expected ',' or '}}' at byte {}", self.i)),
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                self.depth += 1;
                let mut v = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b']') {
                    self.i += 1;
                    self.depth -= 1;
                    return Ok(Json::Arr(v));
                }
                loop {
                    v.push(self.value()?);
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            self.depth -= 1;
                            return Ok(Json::Arr(v));
                        }
                        _ => return Err(format!("expected ',' or ']' at byte {}", self.i)),
                    }
                }
            }
            Some(b'"') => Ok(Json::Str(self.string()?)),
            Some(b't') if self.s[self.i..].starts_with(b"true") => {
                self.i += 4;
                Ok(Json::Bool(true))
            }
            Some(b'f') if self.s[self.i..].starts_with(b"false") => {
                self.i += 5;
                Ok(Json::Bool(false))
            }
            Some(b'n') if self.s[self.i..].starts_with(b"null") => {
                self.i += 4;
                Ok(Json::Null)
            }
            Some(c) if *c == b'-' || c.is_ascii_digit() => {
                let st = self.i;
                while self.i < self.s.len() && matches!(self.s[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[st..self.i])
                    .ok()
                    .and_then(|t| t.parse().ok())
                    .map(Json::Num)
                    .ok_or("bad number".into())
            }
            _ => Err(format!("unexpected input at byte {}", self.i)),
        }
    }
    fn string(&mut self) -> Result<String, String> {
        self.ws();
        if self.s.get(self.i) != Some(&b'"') {
            return Err(format!("expected a string at byte {}", self.i));
        }
        self.i += 1;
        let mut out: Vec<u16> = Vec::new();
        let mut raw: Vec<u8> = Vec::new();
        let flush = |raw: &mut Vec<u8>, out: &mut Vec<u16>| -> Result<(), String> {
            let t = std::str::from_utf8(raw).map_err(|_| "invalid UTF-8".to_string())?;
            out.extend(t.encode_utf16());
            raw.clear();
            Ok(())
        };
        loop {
            let Some(&c) = self.s.get(self.i) else {
                return Err("unterminated string".into());
            };
            self.i += 1;
            match c {
                b'"' => {
                    flush(&mut raw, &mut out)?;
                    return String::from_utf16(&out).map_err(|_| "invalid surrogate".into());
                }
                b'\\' => {
                    flush(&mut raw, &mut out)?;
                    let e = *self.s.get(self.i).ok_or("bad escape")?;
                    self.i += 1;
                    match e {
                        b'"' => out.push(b'"' as u16),
                        b'\\' => out.push(b'\\' as u16),
                        b'/' => out.push(b'/' as u16),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'n' => out.push(10),
                        b'r' => out.push(13),
                        b't' => out.push(9),
                        b'u' => {
                            let h = self.s.get(self.i..self.i + 4).ok_or("bad \\u escape")?;
                            let v = u16::from_str_radix(std::str::from_utf8(h).map_err(|_| "bad \\u")?, 16)
                                .map_err(|_| "bad \\u")?;
                            out.push(v);
                            self.i += 4;
                        }
                        _ => return Err("bad escape".into()),
                    }
                }
                c if c < 0x20 => return Err("control character in string".into()),
                c => raw.push(c),
            }
        }
    }
}

/// Parses a document (a UTF-8 BOM is allowed; trailing content is an error).
pub fn parse(text: &str) -> Result<Json, String> {
    if text.len() > 4 << 20 {
        return Err("file too large".into());
    }
    let t = text.trim_start_matches('\u{FEFF}');
    let mut p = P {
        s: t.as_bytes(),
        i: 0,
        depth: 0,
    };
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(format!("unexpected content after the document at byte {}", p.i));
    }
    Ok(v)
}

fn esc(s: &str, o: &mut String) {
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(o, "\\u{:04x}", c as u32);
            }
            c => o.push(c),
        }
    }
    o.push('"');
}

fn write_val(v: &Json, o: &mut String, ind: usize) {
    let pad = |n: usize| "  ".repeat(n);
    match v {
        Json::Null => o.push_str("null"),
        Json::Bool(b) => o.push_str(if *b { "true" } else { "false" }),
        Json::Num(n) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                let _ = write!(o, "{}", *n as i64);
            } else {
                let _ = write!(o, "{n}");
            }
        }
        Json::Str(s) => esc(s, o),
        Json::Arr(a) if a.is_empty() => o.push_str("[]"),
        Json::Arr(a) => {
            o.push_str("[\n");
            for (i, x) in a.iter().enumerate() {
                o.push_str(&pad(ind + 1));
                write_val(x, o, ind + 1);
                o.push_str(if i + 1 < a.len() { ",\n" } else { "\n" });
            }
            o.push_str(&pad(ind));
            o.push(']');
        }
        Json::Obj(m) if m.is_empty() => o.push_str("{}"),
        Json::Obj(m) => {
            o.push_str("{\n");
            for (i, (k, x)) in m.iter().enumerate() {
                o.push_str(&pad(ind + 1));
                esc(k, o);
                o.push_str(": ");
                write_val(x, o, ind + 1);
                o.push_str(if i + 1 < m.len() { ",\n" } else { "\n" });
            }
            o.push_str(&pad(ind));
            o.push('}');
        }
    }
}

/// Pretty-printed JSON (2-space indent, keys in order).
pub fn render(v: &Json) -> String {
    let mut o = String::new();
    write_val(v, &mut o, 0);
    o.push('\n');
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPORT: &str = r#"{
  "$schema" : "https://aka.ms/winget-packages.schema.2.0.json",
  "CreationDate" : "2026-12-07T11:00:00.000-00:00",
  "Sources" : [
    {
      "Packages" : [ { "PackageIdentifier" : "jqlang.jq", "Version": "1.8.1" }, { "PackageIdentifier" : "Git.Git" } ],
      "SourceDetails" : { "Argument" : "https://cdn.winget.microsoft.com/cache", "Identifier" : "Microsoft.Winget.Source_8wekyb3d8bbwe", "Name" : "winget", "Type" : "Microsoft.PreIndexed.Package" }
    }
  ],
  "WinGetVersion" : "1.29.379"
}"#;

    #[test]
    fn reads_winget_export_and_round_trips() {
        let v = parse(EXPORT).unwrap();
        let pkgs = v.get("Sources").unwrap().arr()[0].get("Packages").unwrap().arr();
        assert_eq!(pkgs[0].get("PackageIdentifier").and_then(Json::str), Some("jqlang.jq"));
        assert_eq!(pkgs[1].get("Version"), None);
        assert_eq!(parse(&render(&v)).unwrap(), v);
    }

    #[test]
    fn strings_with_escapes_thai_and_surrogates() {
        let v = parse(r#"["a\"b\\c\n", "ไทย", "\ud83d\ude00", "\u0e01"]"#).unwrap();
        assert_eq!(v.arr()[0].str(), Some("a\"b\\c\n"));
        assert_eq!(v.arr()[1].str(), Some("ไทย"));
        assert_eq!(v.arr()[2].str(), Some("😀"));
        assert_eq!(v.arr()[3].str(), Some("ก"));
        assert_eq!(parse(&render(&v)).unwrap(), v);
    }

    #[test]
    fn rejects_bad_input() {
        for bad in [
            "",
            "{",
            "[1,]",
            "{\"a\" 1}",
            "\"\u{1}\"",
            "[1] x",
            "{\"a\":tru}",
            "\"\\ud800\"",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} accepted");
        }
        let deep = "[".repeat(40) + &"]".repeat(40);
        assert!(parse(&deep).is_err());
        assert!(parse("\u{FEFF}{}").is_ok(), "BOM allowed");
    }
}
