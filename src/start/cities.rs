//! The time in another city: «час у Токіо», «time in London», «New York time».
//! Anything else stays a search. Windows knows when each zone changes its clocks.
use super::{
    calculation::{About, Answer},
    search::{fold, retyped},
};
use crate::native::clock::{self, Elsewhere};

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
    let plain = |name: &str| {
        let name = name.to_lowercase().replace('-', " ");
        name.replace(['’', '\'', 'ʼ'], "")
    };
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
    use crate::taskbar::calendar::Date;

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
