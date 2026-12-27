//! Scale to a single base within each dimension. Temperature uses Celsius as
//! its base and an offset *before* scaling, so conversions remain reversible.
use super::{Calculation, Issue, Number, Parser, answer, ratio};

#[derive(Copy, Clone, Eq, PartialEq)]
enum Dimension {
    Length,
    Mass,
    Time,
    Temperature,
    Data,
}

pub(super) struct Unit {
    dimension: Dimension,
    /// A symbol, or a Ukrainian word after 1, 2, 5 and a fraction.
    label: &'static str,
    scale: Number,
    offset: Number,
}

impl Unit {
    pub(super) fn label(&self, number: &str) -> &'static str {
        plural(self.label, number)
    }
}

/// The form of a Ukrainian word after 1, 2, 5 and a fraction, or the only one.
pub fn plural(forms: &'static str, number: &str) -> &'static str {
    let digits = number.as_bytes();
    let teen = digits.len() > 1 && digits[digits.len() - 2] == b'1';
    let form = match digits.last() {
        _ if number.contains([',', '.']) => 3,
        Some(b'1') if !teen => 0,
        Some(b'2'..=b'4') if !teen => 1,
        _ => 2,
    };
    forms.split(' ').nth(form).unwrap_or(forms)
}

/// The words for a unit. A star stands for the regular endings.
const WORDS: &[(&str, &str)] = &[
    ("mm", "millimeter* millimetre* міліметр*"),
    ("cm", "centimeter* centimetre* сантиметр*"),
    ("m", "meter* metre* метр*"),
    ("km", "kilometer* kilometre* кілометр*"),
    ("in", "inch inches дюйм*"),
    ("ft", "foot feet фут*"),
    ("yd", "yard* ярд*"),
    ("mi", "mile* миля милю милі миль милях"),
    ("mg", "milligram* міліграм*"),
    ("g", "gram* грам*"),
    ("kg", "kilogram* кілограм*"),
    ("t", "tonne* тонна тонну тонни тонн тоннах"),
    ("lb", "lbs pound* фунт*"),
    ("oz", "ounce* унція унцію унції унцій унціях"),
    (
        "ms",
        "millisecond* мілісекунда мілісекунду мілісекунди мілісекунд мілісекундах",
    ),
    (
        "s",
        "sec secs second* сек секунда секунду секунди секунд секундах",
    ),
    (
        "min",
        "mins minute* хвилина хвилину хвилини хвилин хвилинах",
    ),
    ("h", "hr hrs hour* година годину години годин годинах"),
    ("d", "day* доба добу доби діб добах день дня дні днів днях"),
    ("°c", "celsius цельсія"),
    ("°f", "fahrenheit фаренгейта"),
    ("k", "kelvin* кельвін*"),
    ("bit", "bits біт*"),
    ("byte", "bytes байт*"),
    ("kb", "kilobyte* кілобайт*"),
    ("mb", "megabyte* мегабайт*"),
    ("gb", "gigabyte* гігабайт*"),
    ("tb", "terabyte* терабайт*"),
];

fn known(symbol: &str) -> Option<&'static str> {
    let same = |word: &str| match word.strip_suffix('*') {
        Some(stem) => symbol
            .strip_prefix(stem)
            .is_some_and(|end| matches!(end, "" | "s" | "а" | "и" | "ів" | "ах")),
        None => word == symbol,
    };
    let mut rows = WORDS.iter();
    rows.find(|row| row.1.split(' ').any(same)).map(|row| row.0)
}

fn lookup(symbol: &str, uk: bool) -> Option<Unit> {
    use Dimension::*;
    let folded = symbol.to_lowercase();
    // The case matters only here: b is a bit, B a byte and Mb a megabit, which
    // is not on the list. С on the Ukrainian keys is a degree, с a second.
    let symbol = match symbol {
        "b" => "bit",
        "B" | "Б" => "byte",
        "С" => "°c",
        _ if symbol.starts_with(['K', 'M', 'G', 'T']) && symbol.ends_with('b') => return None,
        _ => known(&folded).unwrap_or(&folded),
    };
    let (dimension, en, ua, n, d) = match symbol {
        "mm" | "мм" => (Length, "mm", "мм", 1, 1000),
        "cm" | "см" => (Length, "cm", "см", 1, 100),
        "m" | "м" => (Length, "m", "м", 1, 1),
        "km" | "км" => (Length, "km", "км", 1000, 1),
        "in" => (Length, "in", "дюйм дюйми дюймів дюйма", 254, 10000),
        "ft" => (Length, "ft", "фут фути футів фута", 3048, 10000),
        "yd" => (Length, "yd", "ярд ярди ярдів ярда", 9144, 10000),
        "mi" => (Length, "mi", "миля милі миль милі", 1609344, 1000),
        "mg" | "мг" => (Mass, "mg", "мг", 1, 1000),
        "g" | "г" => (Mass, "g", "г", 1, 1),
        "kg" | "кг" => (Mass, "kg", "кг", 1000, 1),
        "t" | "т" => (Mass, "t", "т", 1000000, 1),
        "lb" => (Mass, "lb", "фунт фунти фунтів фунта", 45359237, 100000),
        "oz" => (Mass, "oz", "унція унції унцій унції", 45359237, 1600000),
        "ms" | "мс" => (Time, "ms", "мс", 1, 1000),
        "s" | "с" => (Time, "s", "с", 1, 1),
        "min" | "хв" => (Time, "min", "хв", 60, 1),
        "h" | "год" => (Time, "h", "год", 3600, 1),
        "d" => (Time, "d", "доба доби діб доби", 86400, 1),
        "°c" | "c" | "°с" => (Temperature, "°C", "°C", 1, 1),
        "°f" | "f" => (Temperature, "°F", "°F", 5, 9),
        "k" | "к" => (Temperature, "K", "K", 1, 1),
        "bit" => (Data, "bit", "біт біти бітів біта", 1, 8),
        "byte" => (Data, "B", "Б", 1, 1),
        "kb" | "кб" => (Data, "kB", "кБ", 1000, 1),
        "mb" | "мб" => (Data, "MB", "МБ", 1000_i64.pow(2), 1),
        "gb" | "гб" => (Data, "GB", "ГБ", 1000_i64.pow(3), 1),
        "tb" | "тб" => (Data, "TB", "ТБ", 1000_i64.pow(4), 1),
        "kib" | "кіб" => (Data, "KiB", "КіБ", 1024, 1),
        "mib" | "міб" => (Data, "MiB", "МіБ", 1024_i64.pow(2), 1),
        "gib" | "гіб" => (Data, "GiB", "ГіБ", 1024_i64.pow(3), 1),
        "tib" | "тіб" => (Data, "TiB", "ТіБ", 1024_i64.pow(4), 1),
        _ => return None,
    };
    Some(Unit {
        dimension,
        label: if uk { ua } else { en },
        scale: ratio(n, d),
        offset: match en {
            "°F" => ratio(-32, 1),
            "K" => ratio(-27315, 100),
            _ => Number::default(),
        },
    })
}

pub(super) fn convert(parser: &mut Parser) -> Option<Calculation> {
    let negative = parser.consume("-−");
    if !negative {
        parser.consume("+");
    }
    let value = parser.number();
    let mut tokens = parser.rest.split_whitespace();
    let from = lookup(tokens.next()?, parser.uk)?;
    if !matches!(
        tokens.next()?.to_lowercase().as_str(),
        "in" | "to" | "as" | "у" | "в" | "до" | "→" | "="
    ) {
        return None;
    }
    let to = lookup(tokens.next()?, parser.uk)?;
    if tokens.next().is_some() {
        return None;
    }
    Some(value.and_then(|value| {
        if from.dimension != to.dimension {
            return Err(Issue::Incompatible);
        }
        let value = if negative { -value } else { value };
        let factor = &from.scale / &to.scale;
        let result = (value + &from.offset) * &factor - &to.offset;
        let detail = if from.dimension == Dimension::Temperature {
            format!("{} → {}", from.label, to.label)
        } else {
            let (factor, base, result) = if factor < ratio(1, 1) {
                (factor.recip(), &to, &from)
            } else {
                (factor, &from, &to)
            };
            let relation = answer(factor, parser.uk, Some(result), String::new())?;
            format!("1 {} = {}", base.label("1"), relation.display)
        };
        answer(result, parser.uk, Some(&to), detail)
    }))
}
