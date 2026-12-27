//! The time in another city: «час у Токіо», «time in London», «New York time».
//! Anything else stays a search. Windows knows when each zone changes its clocks.
use super::{
    calculation::{About, Answer},
    search::{fold, retyped},
};
use crate::{
    native::clock::{self, Elsewhere},
    taskbar::calendar::Date,
};

/// The name in English and in Ukrainian, how the second one ends after «у», and
/// the zone of Windows.
type City = (&'static str, &'static str, &'static str, &'static str);

const CITIES: &[City] = &[
    ("Kyiv", "Київ", "Києві", "FLE"),
    ("London", "Лондон", "Лондоні", "GMT"),
    ("Dublin", "Дублін", "Дубліні", "GMT"),
    ("Lisbon", "Лісабон", "Лісабоні", "GMT"),
    ("Reykjavik", "Рейк’явік", "Рейк’явіку", "Greenwich"),
    ("Paris", "Париж", "Парижі", "Romance"),
    ("Madrid", "Мадрид", "Мадриді", "Romance"),
    ("Barcelona", "Барселона", "Барселоні", "Romance"),
    ("Brussels", "Брюссель", "Брюсселі", "Romance"),
    ("Copenhagen", "Копенгаген", "Копенгагені", "Romance"),
    ("Berlin", "Берлін", "Берліні", "W. Europe"),
    ("Munich", "Мюнхен", "Мюнхені", "W. Europe"),
    ("Hamburg", "Гамбург", "Гамбурзі", "W. Europe"),
    ("Amsterdam", "Амстердам", "Амстердамі", "W. Europe"),
    ("Zurich", "Цюрих", "Цюриху", "W. Europe"),
    ("Geneva", "Женева", "Женеві", "W. Europe"),
    ("Rome", "Рим", "Римі", "W. Europe"),
    ("Milan", "Мілан", "Мілані", "W. Europe"),
    ("Vienna", "Відень", "Відні", "W. Europe"),
    ("Stockholm", "Стокгольм", "Стокгольмі", "W. Europe"),
    ("Oslo", "Осло", "Осло", "W. Europe"),
    ("Prague", "Прага", "Празі", "Central Europe"),
    ("Bratislava", "Братислава", "Братиславі", "Central Europe"),
    ("Budapest", "Будапешт", "Будапешті", "Central Europe"),
    ("Belgrade", "Белград", "Белграді", "Central Europe"),
    ("Ljubljana", "Любляна", "Любляні", "Central Europe"),
    ("Warsaw", "Варшава", "Варшаві", "Central European"),
    ("Krakow", "Краків", "Кракові", "Central European"),
    ("Wroclaw", "Вроцлав", "Вроцлаві", "Central European"),
    ("Gdansk", "Гданськ", "Гданську", "Central European"),
    ("Zagreb", "Загреб", "Загребі", "Central European"),
    ("Athens", "Афіни", "Афінах", "GTB"),
    ("Bucharest", "Бухарест", "Бухаресті", "GTB"),
    ("Chisinau", "Кишинів", "Кишиневі", "E. Europe"),
    ("Helsinki", "Гельсінкі", "Гельсінкі", "FLE"),
    ("Riga", "Рига", "Ризі", "FLE"),
    ("Tallinn", "Таллінн", "Таллінні", "FLE"),
    ("Vilnius", "Вільнюс", "Вільнюсі", "FLE"),
    ("Sofia", "Софія", "Софії", "FLE"),
    ("Istanbul", "Стамбул", "Стамбулі", "Turkey"),
    ("Ankara", "Анкара", "Анкарі", "Turkey"),
    ("Cairo", "Каїр", "Каїрі", "Egypt"),
    ("Jerusalem", "Єрусалим", "Єрусалимі", "Israel"),
    ("Tel Aviv", "Тель-Авів", "Тель-Авіві", "Israel"),
    ("Nairobi", "Найробі", "Найробі", "E. Africa"),
    ("Cape Town", "Кейптаун", "Кейптауні", "South Africa"),
    ("Lagos", "Лагос", "Лагосі", "W. Central Africa"),
    ("Casablanca", "Касабланка", "Касабланці", "Morocco"),
    ("Dubai", "Дубай", "Дубаї", "Arabian"),
    ("Abu Dhabi", "Абу-Дабі", "Абу-Дабі", "Arabian"),
    ("Riyadh", "Ер-Ріяд", "Ер-Ріяді", "Arab"),
    ("Tehran", "Тегеран", "Тегерані", "Iran"),
    ("Tbilisi", "Тбілісі", "Тбілісі", "Georgian"),
    ("Yerevan", "Єреван", "Єревані", "Caucasus"),
    ("Baku", "Баку", "Баку", "Azerbaijan"),
    ("Astana", "Астана", "Астані", "Qyzylorda"),
    ("Tashkent", "Ташкент", "Ташкенті", "West Asia"),
    ("Karachi", "Карачі", "Карачі", "Pakistan"),
    ("Delhi", "Делі", "Делі", "India"),
    ("Mumbai", "Мумбаї", "Мумбаї", "India"),
    ("Kathmandu", "Катманду", "Катманду", "Nepal"),
    ("Dhaka", "Дакка", "Дацці", "Bangladesh"),
    ("Bangkok", "Бангкок", "Бангкоку", "SE Asia"),
    ("Hanoi", "Ханой", "Ханої", "SE Asia"),
    ("Jakarta", "Джакарта", "Джакарті", "SE Asia"),
    ("Beijing", "Пекін", "Пекіні", "China"),
    ("Shanghai", "Шанхай", "Шанхаї", "China"),
    ("Hong Kong", "Гонконг", "Гонконгу", "China"),
    ("Singapore", "Сінгапур", "Сінгапурі", "Singapore"),
    ("Kuala Lumpur", "Куала-Лумпур", "Куала-Лумпурі", "Singapore"),
    ("Manila", "Маніла", "Манілі", "Singapore"),
    ("Taipei", "Тайбей", "Тайбеї", "Taipei"),
    ("Seoul", "Сеул", "Сеулі", "Korea"),
    ("Tokyo", "Токіо", "Токіо", "Tokyo"),
    ("Osaka", "Осака", "Осаці", "Tokyo"),
    ("Kyoto", "Кіото", "Кіото", "Tokyo"),
    ("Perth", "Перт", "Перті", "W. Australia"),
    ("Brisbane", "Брисбен", "Брисбені", "E. Australia"),
    ("Sydney", "Сідней", "Сіднеї", "AUS Eastern"),
    ("Melbourne", "Мельбурн", "Мельбурні", "AUS Eastern"),
    ("Auckland", "Окленд", "Окленді", "New Zealand"),
    ("Honolulu", "Гонолулу", "Гонолулу", "Hawaiian"),
    ("Anchorage", "Анкоридж", "Анкориджі", "Alaskan"),
    ("Vancouver", "Ванкувер", "Ванкувері", "British Columbia"),
    ("Seattle", "Сіетл", "Сіетлі", "Pacific"),
    ("San Francisco", "Сан-Франциско", "Сан-Франциско", "Pacific"),
    ("Los Angeles", "Лос-Анджелес", "Лос-Анджелесі", "Pacific"),
    ("Las Vegas", "Лас-Вегас", "Лас-Вегасі", "Pacific"),
    ("Phoenix", "Фінікс", "Фініксі", "US Mountain"),
    ("Denver", "Денвер", "Денвері", "Mountain"),
    ("Chicago", "Чикаго", "Чикаго", "Central"),
    ("Dallas", "Даллас", "Далласі", "Central"),
    ("Houston", "Г’юстон", "Г’юстоні", "Central"),
    ("Austin", "Остін", "Остіні", "Central"),
    ("New York", "Нью-Йорк", "Нью-Йорку", "Eastern"),
    ("Washington", "Вашингтон", "Вашингтоні", "Eastern"),
    ("Boston", "Бостон", "Бостоні", "Eastern"),
    ("Miami", "Маямі", "Маямі", "Eastern"),
    ("Atlanta", "Атланта", "Атланті", "Eastern"),
    ("Toronto", "Торонто", "Торонто", "Eastern"),
    ("Montreal", "Монреаль", "Монреалі", "Eastern"),
    ("Havana", "Гавана", "Гавані", "Cuba"),
    ("Bogota", "Богота", "Боготі", "SA Pacific"),
    ("Lima", "Ліма", "Лімі", "SA Pacific"),
    ("Caracas", "Каракас", "Каракасі", "Venezuela"),
    ("Santiago", "Сантьяго", "Сантьяго", "Pacific SA"),
    ("Buenos Aires", "Буенос-Айрес", "Буенос-Айресі", "Argentina"),
    ("Sao Paulo", "Сан-Паулу", "Сан-Паулу", "E. South America"),
    (
        "Rio de Janeiro",
        "Ріо-де-Жанейро",
        "Ріо-де-Жанейро",
        "E. South America",
    ),
];

/// So many can stand below the calendar.
pub const MOST: usize = 3;

/// One of the cities, by its number in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place(u8);
const _: () = assert!(CITIES.len() <= u8::MAX as usize);

impl Place {
    /// By its name in English, which the file with the settings has.
    pub fn of(name: &str) -> Option<Self> {
        let n = CITIES.iter().position(|city| city.0 == name)?;
        Some(Self(n as u8))
    }

    fn city(self) -> &'static City {
        &CITIES[usize::from(self.0)]
    }

    pub fn name(self, uk: bool) -> &'static str {
        let (english, ukrainian, ..) = self.city();
        if uk { ukrainian } else { english }
    }

    /// The time there, and in words the day and how far the clocks are apart.
    pub fn now(self, uk: bool) -> Option<(String, String)> {
        let answer = found(self.city(), clock::elsewhere(self.city().3)?, uk);
        Some((answer.display, answer.detail))
    }

    /// The same in short: «+7 h · 22:15», «tomorrow, +7 h · 05:15».
    pub fn short(self, today: Date, uk: bool) -> Option<String> {
        Some(short(&clock::elsewhere(self.city().3)?, today, uk))
    }
}

fn short(there: &Elsewhere, today: Date, uk: bool) -> String {
    let day = match (today.until(there.day), uk) {
        (1.., true) => "завтра",
        (1.., false) => "tomorrow",
        (0, _) => "",
        (_, true) => "учора",
        (_, false) => "yesterday",
    };
    let (hours, minutes) = (there.ahead.abs() / 60, there.ahead.abs() % 60);
    let sign = if there.ahead < 0 { '−' } else { '+' };
    let unit = if uk { "год" } else { "h" };
    let far = match (hours, minutes) {
        (0, 0) => String::new(),
        (hours, 0) => format!("{sign}{hours} {unit}"),
        (hours, minutes) => format!("{sign}{hours}:{minutes:02} {unit}"),
    };
    let words = [day, &far].into_iter().filter(|word| !word.is_empty());
    let words = words.collect::<Vec<_>>().join(", ");
    match words.is_empty() {
        true => there.time.clone(),
        false => format!("{words} · {}", there.time),
    }
}

/// Those whose name begins with this in one of the languages, and then those
/// with another word that does. Also when it was typed in the other layout.
pub fn begin(text: &str) -> Vec<Place> {
    let search = |text: &str| {
        let text = plain(text).trim().to_owned();
        if text.is_empty() {
            return Vec::new();
        }
        let rank = |city: &City| {
            let names = [city.0, city.1].map(plain);
            if names.iter().any(|name| name.starts_with(&text)) {
                return Some(0);
            }
            let mut words = names.iter().flat_map(|name| name.split(' '));
            words.any(|word| word.starts_with(&text)).then_some(1)
        };
        let all = (0..).zip(CITIES);
        let mut all: Vec<_> = all.filter_map(|(n, c)| Some((rank(c)?, n))).collect();
        all.sort_unstable();
        all.into_iter().map(|(_, n)| Place(n)).collect::<Vec<_>>()
    };
    let all = search(text);
    match (all.is_empty(), retyped(text)) {
        (true, Some((other, _))) => search(&other),
        _ => all,
    }
}

/// Without what people leave out when they write a name.
fn plain(name: &str) -> String {
    let name = name.to_lowercase().replace('-', " ");
    name.replace(['’', '\'', 'ʼ'], "")
}

const BEFORE: &[&str] = &[
    "what time is it in ",
    "current time in ",
    "time in ",
    "time ",
    "котра зараз година в ",
    "котра зараз година у ",
    "котра година в ",
    "котра година у ",
    "година в ",
    "година у ",
    "час в ",
    "час у ",
    "час ",
];
const AFTER: &[&str] = &[" time", " час"];

/// What the text asks for, also when it was typed in the other layout.
pub fn answer(text: &str, uk: bool) -> Option<Answer> {
    let text = fold(text);
    let city = asked(&text).or_else(|| asked(&retyped(&text)?.0))?;
    Some(found(city, clock::elsewhere(city.3)?, uk))
}

fn asked(text: &str) -> Option<&'static City> {
    let text = text.trim_end_matches('?');
    let before = BEFORE.iter().find_map(|word| text.strip_prefix(word));
    let name = before.or_else(|| AFTER.iter().find_map(|word| text.strip_suffix(word)))?;
    let name = plain(name);
    let same = |city: &&City| {
        [city.0, city.1, city.2]
            .iter()
            .any(|one| plain(one) == name)
    };
    CITIES.iter().find(same)
}

fn found(city: &City, there: Elsewhere, uk: bool) -> Answer {
    let day = clock::day_name(there.day, uk);
    let (hours, minutes) = (there.ahead.abs() / 60, there.ahead.abs() % 60);
    let far = match (hours, minutes, uk) {
        (hours, 0, true) => format!("{hours} год"),
        (0, minutes, true) => format!("{minutes} хв"),
        (_, _, true) => format!("{hours} год {minutes} хв"),
        (hours, 0, false) => format!("{hours} h"),
        (0, minutes, false) => format!("{minutes} min"),
        (_, _, false) => format!("{hours} h {minutes} min"),
    };
    let far = match (there.ahead, uk) {
        (0, true) => "той самий час, що й тут".into(),
        (0, false) => "the same time as here".into(),
        (1.., true) => format!("на {far} більше, ніж тут"),
        (_, true) => format!("на {far} менше, ніж тут"),
        (1.., false) => format!("{far} ahead of here"),
        (_, false) => format!("{far} behind here"),
    };
    let vowel = city.2.starts_with(['А', 'Е', 'Є', 'І', 'О', 'У']);
    let title = match (uk, vowel) {
        (true, true) => format!("Час в {}", city.2),
        (true, false) => format!("Час у {}", city.2),
        (false, _) => format!("Time in {}", city.0),
    };
    Answer {
        number: there.time.clone(),
        with_unit: there.time.clone(),
        display: there.time,
        detail: format!("{day} · {far}"),
        about: About::Time(title),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_question_about_a_known_city_is_answered() {
        for (text, city) in [
            ("time in London", "London"),
            ("what time is it in new york?", "New York"),
            ("Tokyo time", "Tokyo"),
            ("час у токіо", "Tokyo"),
            ("час в Нью Йорку", "New York"),
            ("котра година в Празі", "Prague"),
            ("Київ час", "Kyiv"),
            ("час у рейк'явіку", "Reykjavik"),
        ] {
            assert_eq!(asked(&fold(text)).map(|c| c.0), Some(city), "{text}");
        }
        for text in [
            "time",
            "london",
            "time in",
            "real time",
            "time in lon",
            "час",
            "ранній час",
        ] {
            assert!(asked(text).is_none(), "{text}");
        }
        // «час у токіо» with the keys of the other layout.
        assert!(answer("xfc e njrsj", true).is_some());
    }

    #[test]
    fn a_beginning_finds_cities_in_both_languages_and_layouts() {
        let names = |text| {
            let found = begin(text).into_iter();
            found.map(|one| one.name(false)).collect::<Vec<_>>()
        };
        assert_eq!(names("tok"), ["Tokyo"]);
        assert_eq!(names(" ТОК "), ["Tokyo"]);
        assert_eq!(names("york"), ["New York"]);
        assert_eq!(names("рейк'я"), ["Reykjavik"]);
        // «лонд» with the keys of the other layout.
        assert_eq!(names("kjyl"), ["London"]);
        for nothing in ["", "  ", "-", "'", "xyz", "ondon"] {
            assert!(names(nothing).is_empty(), "{nothing}");
        }
        // The beginning of a name comes before that of another word.
        assert_eq!(names("de"), ["Delhi", "Denver", "Rio de Janeiro"]);
        assert_eq!(Place::of("Tokyo").map(|one| one.name(true)), Some("Токіо"));
        assert_eq!(Place::of("tokyo"), None);
    }

    #[test]
    fn a_row_says_in_short_how_far_the_time_is() {
        let today = Date::new(2026, 12, 27).unwrap();
        let there = |day, ahead| Elsewhere {
            day: Date::new(2026, 12, day).unwrap(),
            time: "05:15".into(),
            ahead,
        };
        assert_eq!(short(&there(27, 0), today, true), "05:15");
        assert_eq!(short(&there(27, 420), today, false), "+7 h · 05:15");
        assert_eq!(
            short(&there(28, 225), today, true),
            "завтра, +3:45 год · 05:15"
        );
        assert_eq!(
            short(&there(26, -600), today, false),
            "yesterday, −10 h · 05:15"
        );
        assert_eq!(short(&there(27, -30), today, false), "−0:30 h · 05:15");
    }

    #[test]
    fn every_city_has_a_zone_and_one_place_in_the_list() {
        let mut zones: Vec<_> = CITIES.iter().map(|c| c.3).collect();
        zones.sort_unstable();
        zones.dedup();
        for zone in zones {
            // An old Windows does not know the newest zones.
            let known = clock::elsewhere(zone).is_some();
            assert!(known || zone == "British Columbia", "{zone}");
        }
        for (n, city) in CITIES.iter().enumerate() {
            let twice = CITIES[..n].iter().any(|c| c.0 == city.0 || c.1 == city.1);
            assert!(!twice, "{}", city.0);
        }
    }

    #[test]
    fn the_answer_says_the_day_and_how_far_the_clocks_are_apart() {
        let there = |ahead| Elsewhere {
            day: Date::new(2026, 12, 28).unwrap(),
            time: "01:30".into(),
            ahead,
        };
        let city = |name| CITIES.iter().find(|c| c.0 == name).unwrap();
        let uk = found(city("Tokyo"), there(420), true);
        assert_eq!(uk.display, "01:30");
        assert_eq!(uk.detail, "Понеділок · на 7 год більше, ніж тут");
        assert_eq!(uk.about, About::Time("Час у Токіо".into()));
        let osaka = found(city("Osaka"), there(0), true);
        assert_eq!(osaka.about, About::Time("Час в Осаці".into()));
        let far = found(city("Kathmandu"), there(225), false);
        assert_eq!(far.detail, "Monday · 3 h 45 min ahead of here");
        let near = found(city("London"), there(-120), false);
        assert_eq!(near.detail, "Monday · 2 h behind here");
    }
}
