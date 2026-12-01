// sums typed into the launcher

struct Sum {
    chars: Vec<char>,
    at: usize,
}

impl Sum {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn take(&mut self, any: &[char]) -> Option<char> {
        let c = self.peek().filter(|c| any.contains(c))?;
        self.at += 1;
        Some(c)
    }

    fn add(&mut self) -> Option<f64> {
        let mut v = self.times()?;
        while let Some(c) = self.take(&['+', '-']) {
            let b = self.times()?;
            v = if c == '+' { v + b } else { v - b };
        }
        Some(v)
    }

    fn times(&mut self) -> Option<f64> {
        let mut v = self.sign()?;
        while let Some(c) = self.take(&['*', 'x', '\u{d7}', '/', '\u{f7}']) {
            let b = self.sign()?;
            v = if matches!(c, '/' | '\u{f7}') { v / b } else { v * b };
        }
        Some(v)
    }

    fn sign(&mut self) -> Option<f64> {
        match self.take(&['+', '-']) {
            Some('-') => Some(-self.sign()?),
            Some(_) => self.sign(),
            None => self.power(),
        }
    }

    fn power(&mut self) -> Option<f64> {
        let v = self.value()?;
        match self.take(&['^']) {
            Some(_) => Some(v.powf(self.sign()?)),
            None => Some(v),
        }
    }

    fn value(&mut self) -> Option<f64> {
        let mut v = if self.take(&['(']).is_some() {
            let v = self.add()?;
            self.take(&[')'])?;
            v
        } else {
            let start = self.at;
            while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
                self.at += 1;
            }
            self.chars[start..self.at].iter().collect::<String>().parse().ok()?
        };
        while self.take(&['%']).is_some() {
            v /= 100.0;
        }
        Some(v)
    }
}

// None unless it's a whole sum with something to work out
pub fn answer(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace() && *c != ',').collect();
    let plain = chars.iter().collect::<String>().parse::<f64>().is_ok();
    // brackets and signs could go on forever
    if plain || chars.len() > 100 {
        return None;
    }
    let mut s = Sum { chars, at: 0 };
    let v = s.add()?;
    if s.at < s.chars.len() || !v.is_finite() {
        return None;
    }
    if v.abs() >= 1e15 || (v != 0.0 && v.abs() < 1e-9) {
        return Some(format!("{v:e}"));
    }
    let text = format!("{v:.10}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    Some(if text == "-0" { "0" } else { text }.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn works_out_sums() {
        for (sum, out) in [
            ("45*1.2", "54"),
            ("2+3*4", "14"),
            ("(2+3)*4", "20"),
            ("10/4", "2.5"),
            ("2^3^2", "512"),
            ("-3+5", "2"),
            ("200*15%", "30"),
            ("1,000 x 3", "3000"),
            ("0.1+0.2", "0.3"),
        ] {
            assert_eq!(answer(sum).as_deref(), Some(out), "{sum}");
        }
    }

    #[test]
    fn ignores_everything_else() {
        for text in
            ["", "7", "-7", "3.5", "7zip", "2+", "(2", "1/0", "firefox", "--", "x", "1.2.3*2"]
        {
            assert_eq!(answer(text), None, "{text}");
        }
    }
}
