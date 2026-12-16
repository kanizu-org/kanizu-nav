//! Compact streaming JSON pull-parser shared by `glb`, `circulation` and `props`.
//!
//! Reads directly from `&[u8]` without materializing a `serde_json::Value` tree
//! or monomorphizing per-struct `serde::Deserialize` visitors, keeping both peak
//! heap and binary size small.

use std::borrow::Cow;

pub(crate) struct JsonSlice<'a> {
    bytes: &'a [u8],
    pos: usize,
}

#[inline(never)]
pub(crate) fn mark(seen: &mut u32, bit: u32, field: &str) -> Result<(), String> {
    let mask = 1u32 << bit;
    if *seen & mask != 0 {
        return Err(format!("duplicate field `{field}`"));
    }
    *seen |= mask;
    Ok(())
}

fn hex_val(b: u8) -> Option<u16> {
    match b {
        b'0'..=b'9' => Some(u16::from(b - b'0')),
        b'a'..=b'f' => Some(u16::from(b - b'a' + 10)),
        b'A'..=b'F' => Some(u16::from(b - b'A' + 10)),
        _ => None,
    }
}

impl<'a> JsonSlice<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    pub(crate) fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    #[inline(never)]
    fn expect(&mut self, expected: u8) -> Result<(), String> {
        if self.peek() == Some(expected) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!("expected `{}`", expected as char))
        }
    }

    #[inline(never)]
    pub(crate) fn finish(&mut self) -> Result<(), String> {
        self.skip_ws();
        if self.pos == self.bytes.len() {
            Ok(())
        } else {
            Err("trailing characters".to_owned())
        }
    }

    #[inline(never)]
    pub(crate) fn eat_null(&mut self) -> bool {
        self.skip_ws();
        if self.bytes[self.pos..].starts_with(b"null") {
            self.pos += 4;
            true
        } else {
            false
        }
    }

    fn read_hex4(&mut self) -> Result<u16, String> {
        let s = self.bytes.get(self.pos..self.pos + 4).ok_or_else(|| "unexpected EOF in unicode escape".to_owned())?;
        let d0 = hex_val(s[0]).ok_or_else(|| "invalid unicode escape".to_owned())?;
        let d1 = hex_val(s[1]).ok_or_else(|| "invalid unicode escape".to_owned())?;
        let d2 = hex_val(s[2]).ok_or_else(|| "invalid unicode escape".to_owned())?;
        let d3 = hex_val(s[3]).ok_or_else(|| "invalid unicode escape".to_owned())?;
        self.pos += 4;
        Ok((d0 << 12) | (d1 << 8) | (d2 << 4) | d3)
    }

    #[inline(never)]
    pub(crate) fn read_str(&mut self) -> Result<Cow<'a, str>, String> {
        self.expect(b'"')?;
        let start = self.pos;
        let mut i = start;
        while let Some(&b) = self.bytes.get(i) {
            if b == b'"' {
                let s = std::str::from_utf8(&self.bytes[start..i]).map_err(|_| "invalid UTF-8 in string".to_owned())?;
                self.pos = i + 1;
                return Ok(Cow::Borrowed(s));
            }
            if b == b'\\' {
                let prefix = std::str::from_utf8(&self.bytes[start..i]).map_err(|_| "invalid UTF-8 in string".to_owned())?;
                let mut out = String::with_capacity(prefix.len() + 16);
                out.push_str(prefix);
                self.pos = i;
                let mut seg_start = i;
                loop {
                    let b = *self.bytes.get(self.pos).ok_or_else(|| "unterminated string".to_owned())?;
                    if b == b'"' {
                        let seg = std::str::from_utf8(&self.bytes[seg_start..self.pos]).map_err(|_| "invalid UTF-8 in string".to_owned())?;
                        out.push_str(seg);
                        self.pos += 1;
                        return Ok(Cow::Owned(out));
                    }
                    if b == b'\\' {
                        let seg = std::str::from_utf8(&self.bytes[seg_start..self.pos]).map_err(|_| "invalid UTF-8 in string".to_owned())?;
                        out.push_str(seg);
                        self.pos += 1;
                        let esc = *self.bytes.get(self.pos).ok_or_else(|| "unterminated escape".to_owned())?;
                        self.pos += 1;
                        let ch = match esc {
                            b'"' => '"',
                            b'\\' => '\\',
                            b'/' => '/',
                            b'b' => '\u{0008}',
                            b'f' => '\u{000C}',
                            b'n' => '\n',
                            b'r' => '\r',
                            b't' => '\t',
                            b'u' => {
                                let code = self.read_hex4()?;
                                if (0xD800..=0xDBFF).contains(&code) {
                                    if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                        return Err("unpaired unicode surrogate".to_owned());
                                    }
                                    self.pos += 2;
                                    let low = self.read_hex4()?;
                                    if !(0xDC00..=0xDFFF).contains(&low) {
                                        return Err("invalid unicode surrogate pair".to_owned());
                                    }
                                    let cp = 0x10000 + ((u32::from(code) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                                    char::from_u32(cp).ok_or_else(|| "invalid unicode scalar".to_owned())?
                                } else if (0xDC00..=0xDFFF).contains(&code) {
                                    return Err("lone low unicode surrogate".to_owned());
                                } else {
                                    char::from_u32(u32::from(code)).ok_or_else(|| "invalid unicode scalar".to_owned())?
                                }
                            }
                            _ => return Err("invalid string escape".to_owned()),
                        };
                        out.push(ch);
                        seg_start = self.pos;
                        continue;
                    }
                    if b < 0x20 {
                        return Err("unescaped control character in string".to_owned());
                    }
                    self.pos += 1;
                }
            }
            if b < 0x20 {
                return Err("unescaped control character in string".to_owned());
            }
            i += 1;
        }
        Err("unterminated string".to_owned())
    }

    #[inline(never)]
    pub(crate) fn read_string(&mut self) -> Result<String, String> {
        Ok(self.read_str()?.into_owned())
    }

    #[inline(never)]
    pub(crate) fn opt_string(&mut self) -> Result<Option<String>, String> {
        if self.eat_null() {
            Ok(None)
        } else {
            self.read_string().map(Some)
        }
    }

    #[inline(never)]
    fn read_num_str(&mut self) -> Result<(&'a str, bool), String> {
        self.skip_ws();
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        match self.bytes.get(self.pos).copied() {
            Some(b'0') => {
                self.pos += 1;
                if self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                    return Err("leading zero in number".to_owned());
                }
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                    self.pos += 1;
                }
            }
            _ => return Err("expected number".to_owned()),
        }
        let mut is_float = false;
        if self.bytes.get(self.pos) == Some(&b'.') {
            is_float = true;
            self.pos += 1;
            let frac_start = self.pos;
            while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
            if self.pos == frac_start {
                return Err("expected fractional digits".to_owned());
            }
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return Err("expected exponent digits".to_owned());
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| "invalid number".to_owned())?;
        Ok((s, is_float))
    }

    #[inline(never)]
    pub(crate) fn read_u64(&mut self) -> Result<u64, String> {
        let (s, is_float) = self.read_num_str()?;
        if is_float {
            return Err("expected integer".to_owned());
        }
        s.parse::<u64>().map_err(|_| "invalid u64".to_owned())
    }

    #[inline(never)]
    pub(crate) fn read_i64(&mut self) -> Result<i64, String> {
        let (s, is_float) = self.read_num_str()?;
        if is_float {
            return Err("expected integer".to_owned());
        }
        s.parse::<i64>().map_err(|_| "invalid i64".to_owned())
    }

    /// Reads an optional `i64` in loosely-typed metadata (`extras.kanizu.*`),
    /// skipping any non-integer JSON value without failing.
    #[inline(never)]
    pub(crate) fn try_read_i64(&mut self) -> Result<Option<i64>, String> {
        if matches!(self.peek(), Some(b'-' | b'0'..=b'9')) {
            let (s, is_float) = self.read_num_str()?;
            if !is_float {
                return Ok(s.parse::<i64>().ok().or_else(|| s.parse::<u64>().ok().and_then(|u| i64::try_from(u).ok())));
            }
            Ok(None)
        } else {
            self.skip_value()?;
            Ok(None)
        }
    }

    #[inline(never)]
    pub(crate) fn read_u32(&mut self) -> Result<u32, String> {
        u32::try_from(self.read_u64()?).map_err(|_| "u32 out of range".to_owned())
    }

    #[inline(never)]
    pub(crate) fn opt_u32(&mut self) -> Result<Option<u32>, String> {
        if self.eat_null() {
            Ok(None)
        } else {
            self.read_u32().map(Some)
        }
    }

    #[inline(never)]
    pub(crate) fn read_i32(&mut self) -> Result<i32, String> {
        i32::try_from(self.read_i64()?).map_err(|_| "i32 out of range".to_owned())
    }

    #[inline(never)]
    pub(crate) fn opt_i32(&mut self) -> Result<Option<i32>, String> {
        if self.eat_null() {
            Ok(None)
        } else {
            self.read_i32().map(Some)
        }
    }

    #[inline(never)]
    pub(crate) fn read_usize(&mut self) -> Result<usize, String> {
        usize::try_from(self.read_u64()?).map_err(|_| "usize out of range".to_owned())
    }

    #[inline(never)]
    pub(crate) fn opt_usize(&mut self) -> Result<Option<usize>, String> {
        if self.eat_null() {
            Ok(None)
        } else {
            self.read_usize().map(Some)
        }
    }

    #[inline(never)]
    pub(crate) fn read_f32(&mut self) -> Result<f32, String> {
        let (s, is_float) = self.read_num_str()?;
        if !is_float {
            if s.starts_with('-') {
                if let Ok(n) = s.parse::<i64>() {
                    return Ok(n as f32);
                }
            } else if let Ok(n) = s.parse::<u64>() {
                return Ok(n as f32);
            }
        }
        let v: f64 = s.parse().map_err(|_| "invalid float".to_owned())?;
        if !v.is_finite() {
            return Err("number out of range".to_owned());
        }
        Ok(v as f32)
    }

    #[inline(never)]
    pub(crate) fn read_bool(&mut self) -> Result<bool, String> {
        self.skip_ws();
        if self.bytes[self.pos..].starts_with(b"true") {
            self.pos += 4;
            Ok(true)
        } else if self.bytes[self.pos..].starts_with(b"false") {
            self.pos += 5;
            Ok(false)
        } else {
            Err("expected bool".to_owned())
        }
    }

    /// Skips any syntactically valid JSON value iteratively without allocating
    /// a `Value` tree or failing on out-of-range numbers or deep nesting.
    #[inline(never)]
    pub(crate) fn skip_value(&mut self) -> Result<(), String> {
        let mut stack: Vec<u8> = Vec::new();
        loop {
            match self.peek() {
                Some(b'{') => {
                    self.pos += 1;
                    if self.peek() == Some(b'}') {
                        self.pos += 1;
                    } else {
                        stack.push(b'}');
                        let _ = self.read_str()?;
                        self.expect(b':')?;
                        continue;
                    }
                }
                Some(b'[') => {
                    self.pos += 1;
                    if self.peek() == Some(b']') {
                        self.pos += 1;
                    } else {
                        stack.push(b']');
                        continue;
                    }
                }
                Some(b'"') => {
                    let _ = self.read_str()?;
                }
                Some(b't') if self.bytes[self.pos..].starts_with(b"true") => self.pos += 4,
                Some(b'f') if self.bytes[self.pos..].starts_with(b"false") => self.pos += 5,
                Some(b'n') if self.bytes[self.pos..].starts_with(b"null") => self.pos += 4,
                Some(b'-' | b'0'..=b'9') => {
                    let _ = self.read_num_str()?;
                }
                _ => return Err("unexpected JSON token".to_owned()),
            }
            while let Some(&close) = stack.last() {
                match self.peek() {
                    Some(b) if b == close => {
                        self.pos += 1;
                        stack.pop();
                    }
                    Some(b',') => {
                        self.pos += 1;
                        if close == b'}' {
                            let _ = self.read_str()?;
                            self.expect(b':')?;
                        }
                        break;
                    }
                    _ => return Err("expected JSON delimiter".to_owned()),
                }
            }
            if stack.is_empty() {
                return Ok(());
            }
        }
    }

    #[inline(never)]
    pub(crate) fn object(&mut self, f: &mut dyn FnMut(&str, &mut Self) -> Result<(), String>) -> Result<(), String> {
        self.expect(b'{')?;
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(());
        }
        loop {
            let key = self.read_str()?;
            self.expect(b':')?;
            f(&key, self)?;
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(());
                }
                _ => return Err("expected `,` or `}`".to_owned()),
            }
        }
    }

    #[inline(never)]
    pub(crate) fn array(&mut self, f: &mut dyn FnMut(&mut Self) -> Result<(), String>) -> Result<(), String> {
        self.expect(b'[')?;
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(());
        }
        loop {
            f(self)?;
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(());
                }
                _ => return Err("expected `,` or `]`".to_owned()),
            }
        }
    }

    #[inline(never)]
    pub(crate) fn read_f32_slice(&mut self, dst: &mut [f32], ctx: &str) -> Result<(), String> {
        let mut idx = 0usize;
        self.array(&mut |r| {
            let v = r.read_f32()?;
            if idx < dst.len() {
                dst[idx] = v;
            }
            idx += 1;
            Ok(())
        })?;
        if idx != dst.len() {
            return Err(format!("{ctx}: expected {} numbers", dst.len()));
        }
        Ok(())
    }

    pub(crate) fn read_f32_arr<const N: usize>(&mut self, ctx: &str) -> Result<[f32; N], String> {
        let mut out = [0.0f32; N];
        self.read_f32_slice(&mut out, ctx)?;
        Ok(out)
    }

    pub(crate) fn opt_f32_arr<const N: usize>(&mut self, ctx: &str) -> Result<Option<[f32; N]>, String> {
        if self.eat_null() {
            Ok(None)
        } else {
            self.read_f32_arr(ctx).map(Some)
        }
    }

    #[inline(never)]
    pub(crate) fn read_vec_f32_2(&mut self, ctx: &str) -> Result<Vec<[f32; 2]>, String> {
        let mut out = Vec::new();
        self.array(&mut |r| {
            let mut pt = [0.0f32; 2];
            r.read_f32_slice(&mut pt, ctx)?;
            out.push(pt);
            Ok(())
        })?;
        Ok(out)
    }

    #[inline(never)]
    pub(crate) fn opt_vec_f32_2(&mut self, ctx: &str) -> Result<Option<Vec<[f32; 2]>>, String> {
        if self.eat_null() {
            Ok(None)
        } else {
            self.read_vec_f32_2(ctx).map(Some)
        }
    }

    #[inline(never)]
    pub(crate) fn read_vec_usize(&mut self) -> Result<Vec<usize>, String> {
        let mut out = Vec::new();
        self.array(&mut |r| {
            out.push(r.read_usize()?);
            Ok(())
        })?;
        Ok(out)
    }

    #[inline(never)]
    pub(crate) fn read_vec_str(&mut self) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        self.array(&mut |r| {
            out.push(r.read_string()?);
            Ok(())
        })?;
        Ok(out)
    }
}
