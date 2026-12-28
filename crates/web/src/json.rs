//! Minimal JSON writer (no serde: keeps the wasm small).

use std::fmt::Write;

pub struct Json {
    s: String,
    /// A value was written at this level, so the next one needs a comma.
    comma: bool,
}

impl Json {
    pub fn obj() -> Self {
        Self { s: "{".into(), comma: false }
    }

    fn sep(&mut self) {
        if self.comma {
            self.s.push(',');
        }
        self.comma = true;
    }

    fn quote(&mut self, v: &str) {
        self.s.push('"');
        for c in v.chars() {
            match c {
                '"' => self.s.push_str("\\\""),
                '\\' => self.s.push_str("\\\\"),
                c if (c as u32) < 0x20 => {
                    let _ = write!(self.s, "\\u{:04x}", c as u32);
                }
                c => self.s.push(c),
            }
        }
        self.s.push('"');
    }

    pub fn key(&mut self, k: &str) {
        self.sep();
        self.quote(k);
        self.s.push(':');
        self.comma = false;
    }

    /// A pre-built value (array element or member value after [`Json::key`]).
    pub fn raw(&mut self, v: &str) {
        self.sep();
        self.s.push_str(v);
    }

    pub fn open(&mut self, c: char) {
        self.sep();
        self.s.push(c);
        self.comma = false;
    }

    pub fn close_in(&mut self, c: char) {
        self.s.push(c);
        self.comma = true;
    }

    pub fn str(&mut self, k: &str, v: &str) {
        self.key(k);
        self.sep();
        self.quote(v);
    }

    pub fn strs<S: AsRef<str>>(&mut self, k: &str, v: impl Iterator<Item = S>) {
        self.key(k);
        self.open('[');
        for x in v {
            self.sep();
            self.quote(x.as_ref());
        }
        self.close_in(']');
    }

    pub fn bool(&mut self, k: &str, v: bool) {
        self.key(k);
        self.raw(if v { "true" } else { "false" });
    }

    pub fn opt_bool(&mut self, k: &str, v: Option<bool>) {
        match v {
            Some(b) => self.bool(k, b),
            None => self.null(k),
        }
    }

    pub fn null(&mut self, k: &str) {
        self.key(k);
        self.raw("null");
    }

    pub fn int(&mut self, k: &str, v: i64) {
        self.key(k);
        self.raw(&v.to_string());
    }

    pub fn num(&mut self, k: &str, v: f32) {
        self.key(k);
        self.raw(&v.to_string());
    }

    pub fn close(mut self) -> String {
        self.s.push('}');
        self.s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes() {
        let mut j = Json::obj();
        j.str("a", "x\"y\n");
        j.strs("b", ["1", "2"].iter());
        j.key("c");
        j.open('[');
        let mut o = Json::obj();
        o.num("v", -1.5);
        j.raw(&o.close());
        j.raw("2");
        j.close_in(']');
        j.opt_bool("d", None);
        assert_eq!(j.close(), r#"{"a":"x\"y\u000a","b":["1","2"],"c":[{"v":-1.5},2],"d":null}"#);
    }
}
