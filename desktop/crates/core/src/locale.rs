//! UI text for every language, as `shared/i18n.ts` has it. `locales.json` is written from `shared/locales/*.ts` by
//! `desktop/tools/locales.ts`, so the TypeScript files stay the one source until the Bun app goes.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::sync::LazyLock;

/// A language. To add one: add it to `shared/i18n.ts`, rerun the locales tool, and add it here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Locale {
    Th,
    En,
}

/// A value for a `{name}` in a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Param {
    Str(String),
    Num(serde_json::Number),
}

impl fmt::Display for Param {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Param::Str(s) => f.write_str(s),
            Param::Num(n) => n.fmt(f),
        }
    }
}

impl From<&str> for Param {
    fn from(s: &str) -> Self {
        Param::Str(s.to_owned())
    }
}

impl From<String> for Param {
    fn from(s: String) -> Self {
        Param::Str(s)
    }
}

impl From<u64> for Param {
    fn from(n: u64) -> Self {
        Param::Num(n.into())
    }
}

pub type Params = IndexMap<String, Param>;

#[derive(Deserialize)]
struct Pack {
    name: String,
    tag: String,
    messages: HashMap<String, String>,
}

static PACKS: LazyLock<HashMap<String, Pack>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../locales.json")).expect("locales.json is generated"));

impl Locale {
    /// Every language, in the order the page lists them.
    pub const ALL: [Locale; 2] = [Locale::Th, Locale::En];

    /// The code the page keeps in its preferences and sends in `x-fstack-locale`.
    pub fn id(self) -> &'static str {
        match self {
            Locale::Th => "th",
            Locale::En => "en",
        }
    }

    pub fn parse(id: &str) -> Option<Locale> {
        Self::ALL.into_iter().find(|l| l.id() == id)
    }

    fn pack(self) -> &'static Pack {
        &PACKS[self.id()]
    }

    /// The language's own name, for the picker.
    pub fn name(self) -> &'static str {
        &self.pack().name
    }

    /// BCP 47 tag for formatting dates and numbers.
    pub fn tag(self) -> &'static str {
        &self.pack().tag
    }

    /// Every key and its text in this language.
    pub fn messages(self) -> &'static HashMap<String, String> {
        &self.pack().messages
    }
}

/// The text for `key` in `locale`, else English, else the key itself; `{name}` takes its value from `params`.
pub fn translate(locale: Locale, key: &str, params: Option<&Params>) -> String {
    let text = locale
        .messages()
        .get(key)
        .or_else(|| Locale::En.messages().get(key))
        .map_or(key, String::as_str);
    params.map_or_else(|| text.to_owned(), |params| fill(text, params))
}

/// Replaces `{name}` ("name" is letters, digits and `_`) when `params` has it; any other brace stays as it is.
fn fill(text: &str, params: &Params) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let name_len = rest[1..]
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        let name = &rest[1..1 + name_len];
        match params.get(name) {
            Some(value) if name_len > 0 && rest[1 + name_len..].starts_with('}') => {
                out.push_str(&value.to_string());
                rest = &rest[name_len + 2..];
            }
            _ => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::fixtures;

    fn params(list: &[(&str, Param)]) -> Params {
        list.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect()
    }

    #[test]
    fn every_key_resolves_in_both_languages() {
        let (th, en) = (Locale::Th.messages(), Locale::En.messages());
        assert!(th.len() > 500, "{} keys", th.len());
        for key in th.keys().chain(en.keys()) {
            for locale in Locale::ALL {
                assert!(
                    locale.messages().contains_key(key),
                    "{key} is missing in {}",
                    locale.id()
                );
                assert_ne!(translate(locale, key, None), *key, "{key} in {}", locale.id());
            }
        }
    }

    #[test]
    fn the_languages_are_the_ones_the_page_lists() {
        assert_eq!(PACKS.len(), Locale::ALL.len());
        let found: Vec<_> = Locale::ALL.map(|l| (l.id(), l.name(), l.tag())).to_vec();
        assert_eq!(found, [("th", "ไทย", "th-TH"), ("en", "English", "en-US")]);
        assert_eq!(Locale::parse("en"), Some(Locale::En));
        assert_eq!(Locale::parse("fr"), None);
    }

    #[test]
    fn fills_params_and_keeps_what_it_cannot_fill() {
        let p = params(&[("name", "ann".into()), ("n", 3u64.into())]);
        assert_eq!(translate(Locale::En, "prov.editName", Some(&p)), "Edit ann");
        assert_eq!(
            translate(Locale::En, "prov.editName", Some(&Params::new())),
            "Edit {name}"
        );
        assert_eq!(fill("{{name}} {} {n", &p), "{ann} {} {n");
        assert_eq!(fill("{n}{n} {x_1}", &p), "33 {x_1}");
        assert_eq!(translate(Locale::En, "no.such.key", Some(&p)), "no.such.key");
        assert_eq!(translate(Locale::Th, "no.such.key", None), "no.such.key");
    }

    #[derive(Deserialize)]
    struct Case {
        locale: String,
        key: String,
        params: Option<Params>,
        text: String,
    }

    // fixtures/golden/translate.json is what `translate` in shared/i18n.ts gives for each of these.
    #[test]
    fn translates_as_the_typescript_does() {
        let file = std::fs::read(fixtures().join("golden/translate.json")).unwrap();
        let cases: Vec<Case> = serde_json::from_slice(&file).unwrap();
        assert!(cases.len() > 100);
        for c in cases {
            let locale = Locale::parse(&c.locale).unwrap();
            assert_eq!(
                translate(locale, &c.key, c.params.as_ref()),
                c.text,
                "{} {}",
                c.locale,
                c.key
            );
        }
    }
}
