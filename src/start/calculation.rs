//! Bounded expression grammar. No command interpreter and no binary floats.
mod units;

use super::settings::Language;
pub(super) use units::plural;

use num_bigint::BigInt;
use num_rational::BigRational as Number;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub display: String,
    pub number: String,
    pub with_unit: String,
    pub detail: String,
    pub about: About,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    Sum,
    /// A day or a number of days.
    Day,
    /// The time in another city, with the words above it.
    Time(String),
    Color([u8; 3]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issue {
    ZeroDivision,
    Incomplete,
    Decimal,
    Incompatible,
    Limit,
}
pub type Calculation = Result<Answer, Issue>;

fn ratio(n: i64, d: i64) -> Number {
    Number::new(n.into(), d.into())
}

pub fn evaluate(query: &str, language: Language) -> Option<Calculation> {
    let q = query.trim();
    if !q.starts_with(|c: char| c.is_ascii_digit() || "+-−(.,".contains(c)) {
        return None;
    }
    // The parts of a date are no numbers to count with.
    let mut tokens = q.split(|c: char| !c.is_ascii_digit() && c != '.');
    if tokens.any(|t| {
        matches!(
            *t.split('.').map(str::len).collect::<Vec<_>>(),
            [1 | 2, 1 | 2, 4]
        )
    }) {
        return None;
    }
    let sum = signs(q);
    let arithmetic = sum
        .chars()
        .all(|c| c.is_ascii_digit() || c.is_whitespace() || "+-−*/×÷().,%^".contains(c));
    if q.len() > 512 {
        return arithmetic.then_some(Err(Issue::Limit));
    }
    let uk = language == Language::Ukrainian;
    if !arithmetic {
        return units::convert(&mut Parser { rest: q, uk });
    }
    // A lone number (also with a sign or as a percentage) still searches the
    // app catalog.
    if !sum
        .trim_start_matches(['+', '-', '−'])
        .contains(['+', '-', '−', '*', '×', '/', '÷', '^', '(', ')'])
    {
        return None;
    }
    let mut parser = Parser { rest: &sum, uk };
    Some(parser.expression(0).and_then(|value| {
        if !parser.rest.trim().is_empty() {
            return Err(Issue::Incomplete);
        }
        answer(value, uk, None, String::new())
    }))
}

/// The same query with signs for words: «1920 x 1080» and «20% of 500».
fn signs(q: &str) -> String {
    let mut text = String::with_capacity(q.len());
    for word in q.to_lowercase().split_whitespace() {
        let share = matches!(word, "of" | "від") && text.ends_with('%');
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(if share { "×" } else { word });
    }
    if text.starts_with("0x") {
        return text;
    }
    let all: Vec<char> = text.chars().collect();
    let digit = |c: Option<&char>| c.is_some_and(char::is_ascii_digit);
    let times = |i: usize| {
        matches!(all[i], 'x' | 'х')
            && digit(all[..i].iter().rfind(|c| **c != ' '))
            && digit(all[i + 1..].iter().find(|c| **c != ' '))
    };
    (0..all.len())
        .map(|i| if times(i) { '×' } else { all[i] })
        .collect()
}

fn power(base: &Number, exponent: &Number) -> Result<Number, Issue> {
    // The size is known before the work, so a nested power cannot stop the typing.
    let size = base.numer().bits().max(base.denom().bits());
    let whole = (0..=64).find(|&n| *exponent == ratio(n, 1));
    let fits = whole.filter(|&n| size * n as u64 <= 4096);
    fits.map(|n| base.pow(n as i32)).ok_or(Issue::Limit)
}

struct Parser<'a> {
    rest: &'a str,
    uk: bool,
}

impl Parser<'_> {
    fn consume(&mut self, tokens: &str) -> bool {
        self.rest = self.rest.trim_start();
        let Some(c) = self.rest.chars().next().filter(|c| tokens.contains(*c)) else {
            return false;
        };
        self.rest = &self.rest[c.len_utf8()..];
        true
    }

    fn expression(&mut self, depth: u8) -> Result<Number, Issue> {
        let start = self.rest;
        let mut value = self.product(depth)?;
        let whole = !self.percentage(start);
        loop {
            let less = self.consume("-−");
            if !less && !self.consume("+") {
                return Ok(value);
            }
            let start = self.rest;
            let mut next = self.product(depth)?;
            // «500 + 20%» adds a part of the 500.
            if whole && self.percentage(start) {
                next *= &value;
            }
            if less { value -= next } else { value += next }
        }
    }

    /// Whether only «20%» was read since `start`.
    fn percentage(&self, start: &str) -> bool {
        let text = start[..start.len() - self.rest.len()].trim();
        let number = |c: char| c.is_ascii_digit() || matches!(c, '.' | ',' | ' ');
        text.strip_suffix('%')
            .is_some_and(|n| n.chars().all(number))
    }

    fn product(&mut self, depth: u8) -> Result<Number, Issue> {
        let mut value = self.factor(depth)?;
        loop {
            if self.consume("*×") {
                value *= self.factor(depth)?
            } else if self.consume("/÷") {
                let divisor = self.factor(depth)?;
                if divisor == Number::default() {
                    return Err(Issue::ZeroDivision);
                }
                value /= divisor;
            } else {
                return Ok(value);
            }
        }
    }

    fn factor(&mut self, depth: u8) -> Result<Number, Issue> {
        if depth >= 32 {
            return Err(Issue::Limit);
        }
        if self.consume("-−") {
            return Ok(-self.factor(depth + 1)?);
        }
        if self.consume("+") {
            return self.factor(depth + 1);
        }
        let mut value = if self.consume("(") {
            let n = self.expression(depth + 1)?;
            if !self.consume(")") {
                return Err(Issue::Incomplete);
            }
            n
        } else {
            self.number()?
        };
        if self.consume("^") {
            value = power(&value, &self.factor(depth + 1)?)?;
        }
        if self.consume("%") {
            value /= ratio(100, 1);
        }
        Ok(value)
    }

    fn number(&mut self) -> Result<Number, Issue> {
        let value = self.rest.trim_start();
        let n = value
            .bytes()
            .take_while(|c| c.is_ascii_digit() || matches!(c, b'.' | b','))
            .count();
        let token = &value[..n];
        self.rest = &value[n..];
        if (!self.uk && token.contains(',')) || token.matches(['.', ',']).count() > 1 {
            return Err(Issue::Decimal);
        }
        if token.is_empty() || token.ends_with(['.', ',']) {
            return Err(Issue::Incomplete);
        }
        let places = token
            .split_once(['.', ','])
            .map_or(0, |(_, frac)| frac.len());
        let digits = token
            .replace(['.', ','], "")
            .parse::<BigInt>()
            .map_err(|_| Issue::Incomplete)?;
        Ok(Number::new(digits, BigInt::from(10).pow(places as u32)))
    }
}

// Round only once, on display. Keep at most 12 decimal places and never silently
// turn a small nonzero result into a copyable zero.
fn answer(value: Number, uk: bool, unit: Option<&units::Unit>, detail: String) -> Calculation {
    const PLACES: usize = 12;
    let scaled = value * BigInt::from(10).pow(PLACES as u32);
    let approx = !scaled.is_integer();
    let mut rounded = scaled.round().to_integer();
    if approx && rounded == BigInt::default() {
        return Err(Issue::Limit);
    }
    if approx && unit.is_some() {
        // A measure without an end keeps six digits, and always its whole part.
        let extra = rounded.magnitude().to_string().len().saturating_sub(6);
        let step = BigInt::from(10).pow(extra.min(PLACES) as u32);
        rounded = (scaled / &step).round().to_integer() * step;
    }
    let digits = format!(
        "{rounded:0width$}",
        width = PLACES + 1 + usize::from(rounded.sign() == num_bigint::Sign::Minus)
    );
    let (whole, frac) = digits.split_at(digits.len() - PLACES);
    let decimal = if uk { ',' } else { '.' };
    let sep = if uk { '\u{202F}' } else { ',' };
    let mut display = if approx {
        String::from("≈ ")
    } else {
        String::new()
    };
    let (sign, integer) = whole.strip_prefix('-').map_or(("", whole), |s| ("-", s));
    if integer.len() > 30 {
        return Err(Issue::Limit);
    }
    display.push_str(sign);
    for (i, ch) in integer.chars().enumerate() {
        if i > 0 && (integer.len() - i).is_multiple_of(3) {
            display.push(sep)
        }
        display.push(ch);
    }
    let mut number = whole.to_owned();
    let frac = frac.trim_end_matches('0');
    if !frac.is_empty() {
        for s in [&mut number, &mut display] {
            s.push(decimal);
            s.push_str(frac)
        }
    }
    let mut with_unit = number.clone();
    if let Some(unit) = unit {
        let label = unit.label(&number);
        for s in [&mut display, &mut with_unit] {
            s.push(' ');
            s.push_str(label);
        }
    }
    Ok(Answer {
        display,
        number,
        with_unit,
        detail,
        about: About::Sum,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Language::{English as En, Ukrainian as Uk};
    fn calc(q: &str, l: Language) -> Answer {
        evaluate(q, l).expect(q).expect(q)
    }

    #[test]
    fn precedence_exact_decimals_and_rounding() {
        for (q, expected) in [
            ("2560 × 1440", "3,686,400"),
            ("2+3*4", "14"),
            ("(2+3)×4", "20"),
            ("-2 * (−3 + 1)", "4"),
            ("2/-2", "-1"),
            ("0.1+0.2", "0.3"),
            ("0.1-0.2", "-0.1"),
            ("1÷3", "≈ 0.333333333333"),
            ("1/3*3", "1"),
            (".75-.75", "0"),
            ("1-2-3", "-4"),
            ("16/4/2", "2"),
            ("1000*1000.5", "1,000,500"),
        ] {
            assert_eq!(calc(q, En).display, expected, "{q}")
        }
        assert_eq!(calc("0,1+0,2", Uk).number, "0,3");
        assert_eq!(calc("2.5*3", Uk).number, "7,5");
    }

    #[test]
    fn percent_power_and_a_typed_cross_are_sums_and_a_date_is_not() {
        for (q, expected) in [
            ("20% of 500", "100"),
            ("20 % Of 500 + 10", "110"),
            ("500 + 20%", "600"),
            ("500 - 20 %", "400"),
            ("2*50 + 10%", "110"),
            ("100 + 10*2%", "100.2"),
            ("10% + 10%", "0.2"),
            ("200*10%", "20"),
            ("1920x1080", "2,073,600"),
            ("3 X 4", "12"),
            ("2^10", "1,024"),
            ("-2^2", "-4"),
            ("2^3^2", "512"),
            ("(1+1)^64", "18,446,744,073,709,551,616"),
        ] {
            let answer = calc(q, En);
            assert_eq!(answer.display, expected, "{q}");
            assert_eq!(answer.detail, "", "the field already shows {q}");
        }
        assert_eq!(calc("20% від 500", Uk).number, "100");
        assert_eq!(calc("12,5% від 80", Uk).number, "10");
        assert_eq!(calc("7 х 8", Uk).number, "56");
        let nested = format!("{}9{}", "(".repeat(30), "^64)".repeat(30));
        for q in ["2^65", "2^-1", "2^0.5", nested.as_str()] {
            assert_eq!(evaluate(q, En), Some(Err(Issue::Limit)), "{q}");
        }
        for q in ["20% of", "2^", "5 + %"] {
            assert_eq!(evaluate(q, En), Some(Err(Issue::Incomplete)), "{q}");
        }
        for q in [
            "20%",
            "-5 %",
            "20% off",
            "4x",
            "0x80070005",
            "31.12.2026 - 24.12.2026",
            "1.2.2026+3",
        ] {
            assert_eq!(evaluate(q, En), None, "{q}");
        }
    }

    #[test]
    fn display_and_both_copy_actions_preserve_units() {
        let en = calc("2.5 GiB in MiB", En);
        assert_eq!(en.display, "2,560 MiB");
        assert_eq!(en.number, "2560");
        assert_eq!(en.with_unit, "2560 MiB");
        assert_eq!(en.detail, "1 GiB = 1,024 MiB");
        let uk = calc("2,5 ГіБ у МіБ", Uk);
        assert_eq!(uk.display, "2\u{202f}560 МіБ");
        assert_eq!(uk.with_unit, "2560 МіБ");
        assert_eq!(calc("1 GB in MB", En).number, "1000");
        assert_eq!(calc("1 GiB in MB", En).number, "1073.741824");
        assert_eq!(calc("8 b in B", En).number, "1");
        assert_eq!(calc("1099511627776 B in TiB", En).number, "1");
    }

    #[test]
    fn each_dimension_uses_explicit_conversion() {
        for (q, n) in [
            ("1 in in mm", "25.4"),
            ("0°C to °F", "32"),
            ("-40 °F in °C", "-40"),
            ("273.15 K in °C", "0"),
            ("1.5h to min", "90"),
            ("2.5 kg in g", "2500"),
            ("1 lb in oz", "16"),
            ("1 ft in in", "12"),
        ] {
            assert_eq!(calc(q, En).number, n, "{q}");
        }
        assert_eq!(calc("2 год у хв", Uk).with_unit, "120 хв");
    }

    #[test]
    fn units_have_names_plurals_and_no_long_tail() {
        for (q, shown) in [
            ("100 km to miles", "≈ 62.1371 mi"),
            ("1 Mile as KM", "1.609344 km"),
            ("5 feet in inches", "60 in"),
            ("100 c to f", "212 °F"),
            ("2 gb in mb", "2,000 MB"),
            ("8 b in B", "1 B"),
            ("3 pounds to Lb", "3 lb"),
            ("1 day in hours", "24 h"),
            ("1 mm to mi", "≈ 0.000000621371 mi"),
            // The whole part is never shortened.
            ("12345678 km in mi", "≈ 7,671,249 mi"),
            ("1 GiB in MB", "1,073.741824 MB"),
        ] {
            assert_eq!(calc(q, En).display, shown, "{q}");
        }
        for (q, copied) in [
            ("100 км в милі", "62,1371 милі"),
            ("100 Км до миль", "62,1371 милі"),
            ("5 миль у кілометрах", "8,04672 км"),
            ("2,5 милі в метри", "4023,36 м"),
            ("3 фути в дюймах", "36 дюймів"),
            ("22 дюйми в дюйми", "22 дюйми"),
            ("12 дюймів у фути", "1 фут"),
            ("11 фунтів у фунт", "11 фунтів"),
            ("2 кілограми в грамах", "2000 г"),
            ("90 хвилин у години", "1,5 год"),
            ("7 днів у добах", "7 діб"),
            ("20 С в f", "68 °F"),
            ("1 с в мс", "1000 мс"),
            ("8 Мб в кБ", "8000 кБ"),
        ] {
            assert_eq!(calc(q, Uk).with_unit, copied, "{q}");
        }
        let miles = calc("100 км в милі", Uk);
        assert_eq!(miles.display, format!("≈ {}", miles.with_unit));
        assert_eq!(miles.number, "62,1371");
        assert_eq!(miles.detail, "1 миля = 1,609344 км");
        // A megabit is not a megabyte, and a game is not a measure.
        for q in ["8 Mb in MB", "1 Gib in GB", "7 Days to Die", "3D Viewer"] {
            assert_eq!(evaluate(q, En), None, "{q}");
        }
    }

    #[test]
    fn never_offers_to_copy_incomplete_ambiguous_or_invalid_data() {
        for (q, issue) in [
            ("1/0", Issue::ZeroDivision),
            ("0/(2-2)", Issue::ZeroDivision),
            ("1+2*", Issue::Incomplete),
            ("(2+3", Issue::Incomplete),
            ("1 2+3", Issue::Incomplete),
            ("1 m in s", Issue::Incompatible),
            ("1,000+2", Issue::Decimal),
            ("1 + 0.0.2", Issue::Decimal),
        ] {
            assert_eq!(evaluate(q, En), Some(Err(issue)), "{q}");
        }
        for q in [
            "",
            "2017",
            "-9",
            "calc",
            "1 MB in GiB !",
            "2+3; cmd",
            "C:\\Users",
            "1+sin(1)",
            "3D Viewer",
            "2 na in xyz",
        ] {
            assert_eq!(evaluate(q, En), None, "{q}");
        }
        for q in [
            "(".repeat(45) + "1" + &")".repeat(45),
            "1+".repeat(512),
            "1/1".to_string() + &"0".repeat(16),
        ] {
            assert_eq!(evaluate(&q, En), Some(Err(Issue::Limit)));
        }
    }
}
