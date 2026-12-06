//! A streaming scan of an IMDF GeoJSON `FeatureCollection`.
//!
//! The scan walks the bytes once and builds no document: for each feature it
//! reads the few properties a plan needs, keeps its geometry as a byte span,
//! and hands both to the caller, who parses the coordinates only of the
//! features it keeps. A 15 MB `unit.geojson` costs one pass over its bytes
//! plus the coordinates of one level.

use std::borrow::Cow;

/// Why a GeoJSON file could not be scanned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError {
    /// Byte offset of the problem.
    pub at: usize,
    pub reason: &'static str,
}

impl std::fmt::Display for JsonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at byte {}", self.reason, self.at)
    }
}

pub type Result<T> = std::result::Result<T, JsonError>;

/// Deepest nesting a value may have: GeoJSON needs five.
const MAX_DEPTH: usize = 64;

/// One feature as the scan meets it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FeatureRef<'a> {
    pub id: Option<Cow<'a, str>>,
    pub level_id: Option<Cow<'a, str>>,
    pub category: Option<Cow<'a, str>>,
    /// `properties.ordinal`, which footprints and levels carry.
    pub ordinal: Option<f64>,
    /// The `geometry` object's bytes, unparsed; `None` for `null` or none.
    pub geometry: Option<&'a [u8]>,
}

/// A parsed geometry: rings or lines of `[lon, lat]`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shape {
    pub kind: ShapeKind,
    pub points: Vec<[f64; 2]>,
    /// Start of each ring (or line) in `points`.
    pub parts: Vec<usize>,
    /// Start of each polygon in `parts`; empty for lines.
    pub polygons: Vec<usize>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ShapeKind {
    #[default]
    None,
    Polygons,
    Lines,
}

impl Shape {
    pub fn clear(&mut self) {
        self.kind = ShapeKind::None;
        self.points.clear();
        self.parts.clear();
        self.polygons.clear();
    }

    /// The points of part `k`.
    pub fn part(&self, k: usize) -> &[[f64; 2]] {
        let end = self.parts.get(k + 1).copied().unwrap_or(self.points.len());
        &self.points[self.parts[k]..end]
    }

    /// The parts of polygon `k`, as a range of part indices.
    pub fn polygon(&self, k: usize) -> std::ops::Range<usize> {
        self.polygons[k]..self.polygons.get(k + 1).copied().unwrap_or(self.parts.len())
    }
}

struct Cursor<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Cursor<'a> {
    fn fail<T>(&self, reason: &'static str) -> Result<T> {
        Err(JsonError { at: self.i, reason })
    }

    fn ws(&mut self) {
        while let Some(b' ' | b'\n' | b'\r' | b'\t') = self.s.get(self.i) {
            self.i += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, byte: u8) -> Result<()> {
        if self.peek() == Some(byte) {
            self.i += 1;
            Ok(())
        } else {
            self.fail("unexpected character")
        }
    }

    /// After a value in an object or array: true at another member, false at `close`.
    fn more(&mut self, close: u8) -> Result<bool> {
        match self.peek() {
            Some(b',') => {
                self.i += 1;
                Ok(true)
            }
            Some(b) if b == close => {
                self.i += 1;
                Ok(false)
            }
            _ => self.fail("expected , or a closing bracket"),
        }
    }

    /// Opens an object or array: false if it is empty (and closes it).
    fn open(&mut self, open: u8, close: u8) -> Result<bool> {
        self.eat(open)?;
        if self.peek() == Some(close) {
            self.i += 1;
            return Ok(false);
        }
        Ok(true)
    }

    /// The bytes between the quotes of a string, escapes left in.
    fn raw_string(&mut self) -> Result<&'a [u8]> {
        self.eat(b'"')?;
        let start = self.i;
        loop {
            match self.s.get(self.i) {
                Some(b'"') => {
                    self.i += 1;
                    return Ok(&self.s[start..self.i - 1]);
                }
                Some(b'\\') => self.i += 2,
                Some(_) => self.i += 1,
                None => return self.fail("unterminated string"),
            }
        }
    }

    fn string(&mut self) -> Result<Cow<'a, str>> {
        self.ws();
        let start = self.i;
        let raw = self.raw_string()?;
        if !raw.contains(&b'\\') {
            return std::str::from_utf8(raw).map(Cow::Borrowed).or_else(|_| self.fail("string is not UTF-8"));
        }
        serde_json::from_slice::<String>(&self.s[start..self.i]).map(Cow::Owned).or_else(|_| self.fail("bad string escape"))
    }

    /// A string, or `null` for `None`; any other value is skipped as `None`.
    fn optional_string(&mut self) -> Result<Option<Cow<'a, str>>> {
        match self.peek() {
            Some(b'"') => self.string().map(Some),
            _ => self.skip().map(|()| None),
        }
    }

    fn number(&mut self) -> Result<f64> {
        self.ws();
        let start = self.i;
        while let Some(b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') = self.s.get(self.i) {
            self.i += 1;
        }
        let text = std::str::from_utf8(&self.s[start..self.i]).unwrap_or("");
        match text.parse::<f64>() {
            Ok(v) => Ok(v),
            Err(_) => Err(JsonError { at: start, reason: "bad number" }),
        }
    }

    /// Skips one value of any kind.
    fn skip(&mut self) -> Result<()> {
        match self.peek() {
            Some(b'"') => self.raw_string().map(drop),
            Some(b'{' | b'[') => self.skip_nested(),
            Some(b't') => self.literal(b"true"),
            Some(b'f') => self.literal(b"false"),
            Some(b'n') => self.literal(b"null"),
            Some(b'-' | b'0'..=b'9') => self.number().map(drop),
            _ => self.fail("expected a value"),
        }
    }

    fn literal(&mut self, word: &[u8]) -> Result<()> {
        if self.s.get(self.i..self.i + word.len()) == Some(word) {
            self.i += word.len();
            Ok(())
        } else {
            self.fail("bad literal")
        }
    }

    /// Skips an object or array by counting brackets outside strings.
    fn skip_nested(&mut self) -> Result<()> {
        let mut depth = 0usize;
        let rest = &self.s[self.i..];
        let mut k = 0;
        while let Some(&b) = rest.get(k) {
            k += 1;
            match b {
                b'"' => loop {
                    // To the closing quote, past any escaped character.
                    match rest.get(k..).and_then(|tail| tail.iter().position(|&c| c == b'"' || c == b'\\')) {
                        Some(at) if rest[k + at] == b'"' => {
                            k += at + 1;
                            break;
                        }
                        Some(at) => k += at + 2,
                        None => {
                            self.i = self.s.len();
                            return self.fail("unterminated string");
                        }
                    }
                },
                b'{' | b'[' => {
                    depth += 1;
                    if depth > MAX_DEPTH {
                        self.i += k;
                        return self.fail("nested too deeply");
                    }
                }
                b'}' | b']' => {
                    depth -= 1;
                    if depth == 0 {
                        self.i += k;
                        return Ok(());
                    }
                }
                _ => {}
            }
        }
        self.i = self.s.len();
        self.fail("unterminated object or array")
    }

    /// Visits each member of an object: `member(cursor, key)` must consume its value.
    fn object(&mut self, mut member: impl FnMut(&mut Self, &'a [u8]) -> Result<()>) -> Result<()> {
        if !self.open(b'{', b'}')? {
            return Ok(());
        }
        loop {
            let key = self.raw_string()?;
            self.eat(b':')?;
            member(self, key)?;
            if !self.more(b'}')? {
                return Ok(());
            }
        }
    }

    /// Visits each element of an array: `element(cursor)` must consume it.
    fn array(&mut self, mut element: impl FnMut(&mut Self) -> Result<()>) -> Result<()> {
        if !self.open(b'[', b']')? {
            return Ok(());
        }
        loop {
            element(self)?;
            if !self.more(b']')? {
                return Ok(());
            }
        }
    }
}

/// Calls `each` for every feature of the `FeatureCollection` in `json`, in
/// file order, and stops at the first error `each` returns.
pub fn scan_features<'a, E: From<JsonError>>(json: &'a [u8], mut each: impl FnMut(FeatureRef<'a>) -> std::result::Result<(), E>) -> std::result::Result<(), E> {
    let mut c = Cursor { s: json, i: 0 };
    let mut failed = None;
    let scanned = c.object(|c, key| {
        if key != b"features" {
            return c.skip();
        }
        if c.peek() != Some(b'[') {
            return c.skip();
        }
        c.array(|c| {
            let feature = feature(c)?;
            each(feature).map_err(|e| {
                failed = Some(e);
                JsonError { at: c.i, reason: "stopped by the caller" }
            })
        })
    });
    if let Some(error) = failed {
        return Err(error);
    }
    scanned.map_err(E::from)
}

fn feature<'a>(c: &mut Cursor<'a>) -> Result<FeatureRef<'a>> {
    let mut out = FeatureRef::default();
    if c.peek() != Some(b'{') {
        c.skip()?;
        return Ok(out);
    }
    c.object(|c, key| match key {
        b"id" => {
            out.id = c.optional_string()?;
            Ok(())
        }
        b"geometry" => {
            c.ws();
            let start = c.i;
            if c.peek() == Some(b'{') {
                c.skip_nested()?;
                out.geometry = Some(&c.s[start..c.i]);
                Ok(())
            } else {
                c.skip()
            }
        }
        b"properties" if c.peek() == Some(b'{') => c.object(|c, key| match key {
            b"level_id" => {
                out.level_id = c.optional_string()?;
                Ok(())
            }
            b"category" => {
                out.category = c.optional_string()?;
                Ok(())
            }
            b"ordinal" if matches!(c.peek(), Some(b'-' | b'0'..=b'9')) => {
                out.ordinal = Some(c.number()?);
                Ok(())
            }
            _ => c.skip(),
        }),
        _ => c.skip(),
    })?;
    Ok(out)
}

/// Parses a geometry span from [`FeatureRef::geometry`] into `shape`.
/// Polygons and multi-polygons become [`ShapeKind::Polygons`], line strings
/// and multi-line strings [`ShapeKind::Lines`]; anything else (points) is
/// [`ShapeKind::None`]. Positions keep their first two numbers.
pub fn parse_geometry(span: &[u8], shape: &mut Shape) -> Result<()> {
    shape.clear();
    let mut c = Cursor { s: span, i: 0 };
    let (mut kind, mut coordinates) = (None, None);
    c.object(|c, key| match key {
        b"type" => {
            kind = c.optional_string()?;
            Ok(())
        }
        b"coordinates" => {
            c.ws();
            let start = c.i;
            c.skip()?;
            coordinates = Some(start);
            Ok(())
        }
        _ => c.skip(),
    })?;
    let (Some(kind), Some(start)) = (kind, coordinates) else { return Ok(()) };
    let mut c = Cursor { s: span, i: start };
    // The array depth of the coordinates: 1 a position list, 2 rings or lines, 3 polygons.
    let (polygons, depth) = match &*kind {
        "Polygon" => (true, 2),
        "MultiPolygon" => (true, 3),
        "LineString" => (false, 1),
        "MultiLineString" => (false, 2),
        _ => return Ok(()),
    };
    shape.kind = if polygons { ShapeKind::Polygons } else { ShapeKind::Lines };
    match depth {
        1 => {
            shape.parts.push(0);
            positions(&mut c, shape)
        }
        2 => {
            if polygons {
                shape.polygons.push(0);
            }
            parts(&mut c, shape)
        }
        _ => c.array(|c| {
            shape.polygons.push(shape.parts.len());
            parts(c, shape)
        }),
    }
}

fn parts(c: &mut Cursor<'_>, shape: &mut Shape) -> Result<()> {
    c.array(|c| {
        shape.parts.push(shape.points.len());
        positions(c, shape)
    })
}

fn positions(c: &mut Cursor<'_>, shape: &mut Shape) -> Result<()> {
    c.array(|c| {
        let mut xy = [f64::NAN; 2];
        let mut k = 0;
        c.array(|c| {
            let v = c.number()?;
            if let Some(slot) = xy.get_mut(k) {
                *slot = v;
            }
            k += 1;
            Ok(())
        })?;
        if k >= 2 && xy.iter().all(|v| v.is_finite()) {
            shape.points.push(xy);
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(json: &str) -> std::result::Result<Vec<FeatureRef<'_>>, JsonError> {
        let mut out = Vec::new();
        scan_features(json.as_bytes(), |f| {
            out.push(f);
            Ok::<(), JsonError>(())
        })?;
        Ok(out)
    }

    #[test]
    fn reads_the_properties_a_plan_needs_in_any_order() {
        let json = r#"{"type":"FeatureCollection","name":{"a":[1,{"b":"]"}]},"features":[
            {"type":"Feature","id":"u1","feature_type":"unit",
             "geometry":{"type":"Polygon","coordinates":[[[1,2],[3,4],[5,6.5e-1,7],[1,2]]]},
             "properties":{"category":"walkway","name":{"en":"A \"quoted\" }"},"level_id":"l-1","display_point":{"type":"Point","coordinates":[0,0]}}},
            {"properties":{"level_id":"l-2","category":null,"ordinal":-2},"geometry":null,"id":"u2"},
            {"id":"u3","properties":null}
        ]}"#;
        let features = scan(json).expect("scans");
        assert_eq!(features.len(), 3);
        assert_eq!((features[0].id.as_deref(), features[0].level_id.as_deref(), features[0].category.as_deref()), (Some("u1"), Some("l-1"), Some("walkway")));
        assert_eq!((features[1].level_id.as_deref(), features[1].category.as_deref(), features[1].ordinal), (Some("l-2"), None, Some(-2.0)));
        assert!(features[1].geometry.is_none() && features[2].geometry.is_none());
        let mut shape = Shape::default();
        parse_geometry(features[0].geometry.expect("geometry"), &mut shape).expect("parses");
        assert_eq!(shape.kind, ShapeKind::Polygons);
        assert_eq!(shape.points, vec![[1.0, 2.0], [3.0, 4.0], [5.0, 0.65], [1.0, 2.0]]);
        assert_eq!((shape.parts.as_slice(), shape.polygons.as_slice()), (&[0][..], &[0][..]));
    }

    #[test]
    fn parses_every_geometry_type_a_plan_draws() {
        let mut shape = Shape::default();
        parse_geometry(br#"{"coordinates":[[[[0,0],[1,0],[1,1]],[[0.2,0.2],[0.4,0.2],[0.2,0.4]]],[[[5,5],[6,5],[6,6]]]],"type":"MultiPolygon"}"#, &mut shape)
            .unwrap();
        assert_eq!((shape.kind, shape.parts.clone(), shape.polygons.clone()), (ShapeKind::Polygons, vec![0, 3, 6], vec![0, 2]));
        assert_eq!(shape.polygon(1), 2..3);
        assert_eq!(shape.part(1), &[[0.2, 0.2], [0.4, 0.2], [0.2, 0.4]]);
        parse_geometry(br#"{"type":"MultiLineString","coordinates":[[[0,0],[1,1]],[[2,2],[3,3],[4,4]]]}"#, &mut shape).unwrap();
        assert_eq!((shape.kind, shape.parts.clone(), shape.polygons.is_empty()), (ShapeKind::Lines, vec![0, 2], true));
        parse_geometry(br#"{"type":"LineString","coordinates":[[0,0],[1,1]]}"#, &mut shape).unwrap();
        assert_eq!((shape.kind, shape.points.len()), (ShapeKind::Lines, 2));
        parse_geometry(br#"{"type":"Point","coordinates":[0,0]}"#, &mut shape).unwrap();
        assert_eq!(shape.kind, ShapeKind::None);
    }

    #[test]
    fn malformed_input_is_an_error_not_a_panic() {
        for json in [
            "",
            "{",
            r#"{"features":[{"id":"x""#,
            r#"{"features":[{"geometry":{"type":"Polygon","coordinates":[[[1,2]"#,
            r#"{"features":"#,
            "[1,2]",
            r#"{"features":[{"id":1e}]}"#,
        ] {
            assert!(scan(json).is_err(), "{json}");
        }
        let deep = format!(r#"{{"features":[{{"properties":{{"x":{}{}}}}}]}}"#, "[".repeat(100), "]".repeat(100));
        assert!(scan(&deep).is_err());
        let mut shape = Shape::default();
        assert!(parse_geometry(br#"{"type":"Polygon","coordinates":[[[1,"x"]]]}"#, &mut shape).is_err());
    }

    #[test]
    fn an_error_from_the_caller_stops_the_scan() {
        let json = r#"{"features":[{"id":"a"},{"id":"b"},{"id":"c"}]}"#;
        let mut seen = 0;
        let result = scan_features(json.as_bytes(), |f| {
            seen += 1;
            if f.id.as_deref() == Some("b") {
                return Err(JsonError { at: 0, reason: "stop" });
            }
            Ok(())
        });
        assert_eq!(result.unwrap_err().reason, "stop");
        assert_eq!(seen, 2);
    }
}
