#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Ru,
    En,
}

impl Lang {
    pub fn detect() -> Self {
        let loc = sys_locale::get_locale()
            .unwrap_or_else(|| "en".to_owned())
            .to_lowercase();
        if loc.starts_with("ru") || loc.starts_with("be") || loc.starts_with("uk") {
            Self::Ru
        } else {
            Self::En
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Ru => "RU",
            Self::En => "EN",
        }
    }

    pub fn t<'a>(self, ru: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::Ru => ru,
            Self::En => en,
        }
    }
}
