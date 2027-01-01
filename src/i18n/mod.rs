//! Language of the interface. The English text written in the code is the key; `fr.rs`, `es.rs`… give its translation.
//! A key may start with a context, `[[item]] Pause`, when one English text has two meanings: it is never shown.
//! The language is set for each request by `web::account::identify`, and read at display time.
//! Outside a request (polling logs, start-up), it is English.
mod cs;
mod de;
mod es;
mod fi;
mod fr;
mod it;
mod nb;
mod nl;
mod pl;
mod sv;
mod uk;

use std::{collections::HashMap, fmt, future::Future, sync::LazyLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    Fr,
    En,
    Es,
    It,
    De,
    Cs,
    Pl,
    Uk,
    Nl,
    Sv,
    Nb,
    Fi,
}

impl Lang {
    /// Code, and name in the language itself, sorted by that name: the menu shows them in this order.
    pub const ALL: &[(Lang, &str, &str)] = &[
        (Lang::Cs, "cs", "Čeština"),
        (Lang::De, "de", "Deutsch"),
        (Lang::En, "en", "English"),
        (Lang::Es, "es", "Español"),
        (Lang::Fr, "fr", "Français"),
        (Lang::It, "it", "Italiano"),
        (Lang::Nl, "nl", "Nederlands"),
        (Lang::Nb, "nb", "Norsk bokmål"),
        (Lang::Pl, "pl", "Polski"),
        (Lang::Fi, "fi", "Suomi"),
        (Lang::Sv, "sv", "Svenska"),
        (Lang::Uk, "uk", "Українська"),
    ];

    /// How many forms a text that contains a number has.
    #[cfg(test)]
    fn forms(self) -> usize {
        if matches!(self, Lang::Cs | Lang::Pl | Lang::Uk) { 3 } else { 2 }
    }

    /// Which form to use for `n`, by the CLDR rules for whole numbers: singular then plural,
    /// and three forms for Czech (1, 2 to 4, other), Polish and Ukrainian (one, few, many).
    fn plural(self, n: u64) -> usize {
        let (units, tens) = (n % 10, n % 100);
        let few = (2..=4).contains(&units) && !(12..=14).contains(&tens);
        match self {
            Lang::Fr => usize::from(n > 1),
            Lang::Cs => match n {
                1 => 0,
                2..=4 => 1,
                _ => 2,
            },
            Lang::Pl if n == 1 => 0,
            Lang::Uk if units == 1 && tens != 11 => 0,
            Lang::Pl | Lang::Uk if few => 1,
            Lang::Pl | Lang::Uk => 2,
            _ => usize::from(n != 1),
        }
    }

    /// Norwegian is written "no" or "nn" by some browsers: Bokmål serves them.
    pub fn parse(code: &str) -> Option<Lang> {
        let code = if matches!(code, "no" | "nn") { "nb" } else { code };
        Self::ALL.iter().find(|(_, c, _)| *c == code).map(|(l, ..)| *l)
    }

    pub fn code(self) -> &'static str {
        Self::ALL.iter().find(|(l, ..)| *l == self).map_or("en", |(_, c, _)| c)
    }

    /// First available language from `Accept-Language`, by decreasing preference; otherwise English.
    pub fn detect(header: &str) -> Lang {
        let mut wanted: Vec<(f32, &str)> = header
            .split(',')
            .map(|part| {
                let mut fields = part.split(';').map(str::trim);
                let tag = fields.next().unwrap_or("");
                (fields.find_map(|f| f.strip_prefix("q=")?.parse().ok()).unwrap_or(1.0), tag)
            })
            .filter(|(q, _)| *q > 0.0)
            .collect();
        wanted.sort_by(|a, b| b.0.total_cmp(&a.0));
        wanted.iter().find_map(|(_, tag)| Lang::parse(&tag.split('-').next()?.to_ascii_lowercase())).unwrap_or(Lang::En)
    }
}

tokio::task_local! {
    /// Language, and true if the person chose it (otherwise it comes from the browser).
    static CURRENT: (Lang, bool);
}

pub async fn scope<F: Future>(lang: Lang, chosen: bool, f: F) -> F::Output {
    CURRENT.scope((lang, chosen), f).await
}

/// Outside a request, as in the logs: English.
pub fn lang() -> Lang {
    CURRENT.try_with(|c| c.0).ok().or_else(test_lang).unwrap_or(Lang::En)
}

#[cfg(test)]
thread_local! {
    static TEST_LANG: std::cell::Cell<Option<Lang>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn test_lang() -> Option<Lang> {
    TEST_LANG.get()
}

#[cfg(not(test))]
fn test_lang() -> Option<Lang> {
    None
}

/// Tests: French on this thread, until the guard is dropped (a `#[tokio::test]` runs on one thread).
#[cfg(test)]
pub fn french() -> impl Drop {
    struct Back;
    impl Drop for Back {
        fn drop(&mut self) {
            TEST_LANG.set(None);
        }
    }
    TEST_LANG.set(Some(Lang::Fr));
    Back
}

/// Choice to show in the settings: a language code, or `auto`.
pub fn choice() -> &'static str {
    CURRENT.try_with(|c| if c.1 { c.0.code() } else { "auto" }).unwrap_or("auto")
}

type Texts = &'static [(&'static str, &'static str)];
/// One table per language, but English. Adding a language: its file here, its line in `Lang`, and a test lists what is left.
const TABLES: [(Lang, Texts); 11] = [
    (Lang::Fr, fr::TEXTS),
    (Lang::Es, es::TEXTS),
    (Lang::It, it::TEXTS),
    (Lang::De, de::TEXTS),
    (Lang::Cs, cs::TEXTS),
    (Lang::Pl, pl::TEXTS),
    (Lang::Uk, uk::TEXTS),
    (Lang::Nl, nl::TEXTS),
    (Lang::Sv, sv::TEXTS),
    (Lang::Nb, nb::TEXTS),
    (Lang::Fi, fi::TEXTS),
];

static TRANSLATED: LazyLock<HashMap<(Lang, &str), &str>> = LazyLock::new(|| {
    TABLES.iter().flat_map(|(lang, texts)| texts.iter().map(|(key, text)| ((*lang, *key), *text))).collect()
});

/// The key without its context, if it has one.
fn english(key: &'static str) -> &'static str {
    key.strip_prefix("[[").and_then(|k| k.split_once("]] ")).map_or(key, |(_, text)| text)
}

/// Text in this language; in English if it were missing.
fn translate(lang: Lang, key: &'static str) -> &'static str {
    TRANSLATED.get(&(lang, key)).copied().unwrap_or_else(|| english(key))
}

/// Text translated at display time, with its values in place of `{0}`, `{1}`… Also serves as an error.
#[derive(Debug)]
pub struct Msg {
    key: &'static str,
    args: Vec<String>,
    /// Number that picks between the text's forms, separated by "|".
    count: Option<u64>,
}

impl Msg {
    pub fn new(key: &'static str, args: Vec<String>) -> Self {
        Msg { key, args, count: None }
    }

    pub fn counted(count: u64, key: &'static str, args: Vec<String>) -> Self {
        Msg { key, args, count: Some(count) }
    }
}

impl std::error::Error for Msg {}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut rest = translate(lang(), self.key);
        if let Some(n) = self.count {
            rest = rest.split('|').take(lang().plural(n) + 1).last().unwrap_or(rest);
        }
        // In a single pass: a value containing "{1}" is not replaced in turn.
        while let Some((before, after)) = rest.split_once('{') {
            let (n, tail) = after.split_once('}').unwrap_or((after, ""));
            f.write_str(before)?;
            f.write_str(n.parse().ok().and_then(|n: usize| self.args.get(n)).map_or("", String::as_str))?;
            rest = tail;
        }
        f.write_str(rest)
    }
}

/// Error or message translated later: `bail!(msg!("account “{0}” not found", name))`.
macro_rules! msg {
    ($key:literal $(, $arg:expr)* $(,)?) => {
        $crate::i18n::Msg::new($key, vec![$(($arg).to_string()),*])
    };
}
/// Text translated immediately into the request's language.
macro_rules! t {
    ($($x:tt)*) => { $crate::i18n::msg!($($x)*).to_string() };
}
/// Text that contains a number: `tn!(n, "{0} file|{0} files", n)`.
macro_rules! tn {
    ($count:expr, $key:literal $(, $arg:expr)* $(,)?) => {
        $crate::i18n::Msg::counted(u64::from($count), $key, vec![$(($arg).to_string()),*]).to_string()
    };
}
pub(crate) use {msg, t, tn};

/// What a page may say of an error: only the messages meant for it. The others (database, files, network library)
/// can hold a path or an address: they go to the log.
pub fn told(e: &anyhow::Error) -> String {
    if e.is::<Msg>() || e.is::<String>() || e.is::<&'static str>() {
        return format!("{e:#}");
    }
    tracing::error!("{e:#}");
    t!("Internal error")
}

#[cfg(test)]
mod tests {
    use super::*;
    use regex::Regex;

    #[test]
    fn only_messages_meant_for_the_page_are_told() {
        let hidden = anyhow::Error::from(std::io::Error::other("/data/oxydeck.db: disk I/O error"));
        assert_eq!(told(&hidden), "Internal error");
        assert_eq!(told(&msg!("Unknown action").into()), "Unknown action");
        assert_eq!(told(&anyhow::anyhow!("made {}", "here")), "made here");
        assert_eq!(told(&hidden.context(msg!("Unknown action"))), "Unknown action: /data/oxydeck.db: disk I/O error");
    }

    #[test]
    fn outside_a_request_the_text_is_english() {
        assert_eq!(lang(), Lang::En);
        assert_eq!(t!("Instance added"), "Instance added");
        assert_eq!(scope_fr(|| t!("Instance added")), "Instance ajoutée");
        assert_eq!(lang(), Lang::En);
    }

    fn scope_fr<T>(f: impl FnOnce() -> T) -> T {
        let _fr = french();
        f()
    }
    use std::{collections::BTreeSet, fs, path::Path};

    fn files(dir: &str, ext: &str) -> Vec<(String, String)> {
        let mut out = vec![];
        for e in fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join(dir)).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                let sub = format!("{dir}/{}", p.file_name().unwrap().to_str().unwrap());
                out.extend(files(&sub, ext));
            } else if p.extension().is_some_and(|x| x == ext) {
                out.push((
                    format!("{dir}/{}", p.file_name().unwrap().to_str().unwrap()),
                    fs::read_to_string(&p).unwrap(),
                ));
            }
        }
        out
    }

    /// Code without the tests or this module.
    fn sources() -> Vec<(String, String)> {
        files("src", "rs")
            .into_iter()
            .filter(|(f, _)| !f.starts_with("src/i18n") && !f.contains("/tests/"))
            .map(|(f, s)| (f, s.split("#[cfg(test)]\nmod tests").next().unwrap().to_string()))
            .collect()
    }

    #[test]
    fn every_text_is_translated() {
        let call = Regex::new(r#"\b(?:t|msg)!\(\s*"((?:[^"\\]|\\.)*)""#).unwrap();
        let counted = Regex::new(r#"\btn!\(\s*[^",]+,\s*"((?:[^"\\]|\\.)*)""#).unwrap();
        let (mut used, mut plurals) = (BTreeSet::new(), BTreeSet::new());
        for (_, text) in sources().into_iter().chain(files("templates", "html")) {
            used.extend(call.captures_iter(&text).map(|c| c[1].to_string()));
            plurals.extend(counted.captures_iter(&text).map(|c| c[1].to_string()));
        }
        assert!(
            !plurals.is_empty() && plurals.iter().all(|k| k.split('|').count() == 2),
            "singular and plural in English: {plurals:?}"
        );
        used.extend(plurals.iter().cloned());

        let hole = Regex::new(r"\{\d\}").unwrap();
        let holes = |s: &str| hole.find_iter(s).map(|m| m.as_str().to_string()).collect::<BTreeSet<_>>();
        for (lang, texts) in TABLES {
            let file = format!("{}.rs", lang.code());
            let known: BTreeSet<String> = texts.iter().map(|(k, _)| k.to_string()).collect();
            assert_eq!(known.len(), texts.len(), "duplicate key in {file}");
            let missing: Vec<_> = used.difference(&known).collect();
            let unused: Vec<_> = known.difference(&used).collect();
            assert!(
                missing.is_empty() && unused.is_empty(),
                "to translate in {file}: {missing:#?}\nno longer used: {unused:#?}"
            );
            for (k, v) in texts {
                let forms: Vec<&str> = if plurals.contains(*k) { v.split('|').collect() } else { vec![v] };
                assert!(!plurals.contains(*k) || forms.len() == lang.forms(), "plural forms, {file}: {k}");
                for form in forms {
                    assert!(!form.trim().is_empty() && form.trim() == form, "{file}: {k}");
                    assert_eq!(holes(k), holes(form), "different placeholders, {file}: {k}");
                }
            }
        }
        assert_eq!(TABLES.len() + 1, Lang::ALL.len(), "one table per language, but English");
    }

    /// A text of the site that changes without its translations would stay in English.
    #[test]
    fn the_site_still_has_the_texts_it_translates() {
        let read = |path: &str| std::fs::read_to_string(path).unwrap();
        let site = read("site/index.html") + &read("site/site.js");
        let site = site.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut lost = Vec::new();
        for file in std::fs::read_dir("site/lang").unwrap() {
            let path = file.unwrap().path();
            let table = std::fs::read_to_string(&path).unwrap();
            // One pair per line, the last one with its comma too.
            let pairs: std::collections::HashMap<String, String> = table
                .lines()
                .filter(|l| l.starts_with(" \""))
                .flat_map(|l| {
                    serde_json::from_str::<std::collections::HashMap<String, String>>(&format!(
                        "{{{}}}",
                        l.trim_end_matches(',')
                    ))
                    .unwrap()
                })
                .collect();
            assert!(pairs.len() > 50, "{path:?}");
            lost.extend(pairs.into_keys().filter(|en| !site.contains(en.as_str())).map(|en| format!("{path:?}: {en}")));
        }
        assert!(lost.is_empty(), "no longer in the site: {lost:#?}");
    }

    /// Scripts hold no translations: they read theirs from the page, in `data-*` attributes written with `t!`.
    #[test]
    fn scripts_read_their_texts_from_the_page() {
        let read = Regex::new(r"\btext\.text([A-Z]\w*)").unwrap();
        let base = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("templates/base.html")).unwrap();
        let block = Regex::new(r"\b(?:fr|en): \{").unwrap();
        let mut seen = 0;
        for (file, script) in files("assets", "js").into_iter().filter(|(f, _)| !f.contains("vendor")) {
            assert!(!block.is_match(&script), "{file}: translations in a script");
            for name in read.captures_iter(&script).map(|c| c[1].to_lowercase()) {
                assert!(
                    base.contains(&format!(r#"data-text-{name}="{{{{ t!("#)),
                    "{file}: data-text-{name} missing from base.html"
                );
                seen += 1;
            }
        }
        assert!(seen >= 5);
    }

    #[tokio::test]
    async fn numbers_choose_the_right_form() {
        for (lang, n, want) in [
            (Lang::Fr, 0, "0 téléchargement"),
            (Lang::Fr, 1, "1 téléchargement"),
            (Lang::Fr, 2, "2 téléchargements"),
            (Lang::En, 0, "0 downloads"),
            (Lang::En, 1, "1 download"),
            (Lang::Es, 2, "2 descargas"),
            (Lang::De, 1, "1 Download"),
            (Lang::De, 5, "5 Downloads"),
            (Lang::Pl, 22, "22 pobierania"),
            (Lang::Uk, 21, "21 завантаження"),
            (Lang::Fi, 0, "0 latausta"),
        ] {
            let text = async { tn!(n as u32, "{0} download|{0} downloads", n) };
            assert_eq!(scope(lang, true, text).await, want);
        }
        for (n, want) in [
            (0, "souborů odesláno"),
            (1, "soubor odeslán"),
            (2, "soubory odeslány"),
            (4, "soubory odeslány"),
            (5, "souborů odesláno"),
            (22, "souborů odesláno"),
        ] {
            let text = async { tn!(n as u32, "{0} file sent to {1}|{0} files sent to {1}", n, "SABnzbd") };
            assert_eq!(scope(Lang::Cs, true, text).await, format!("{n} {want} do SABnzbd"));
        }
    }

    /// Hard-coded text in a template, or an error that did not go through `msg!`.
    #[test]
    fn no_text_escapes_translation() {
        let mut found = vec![];
        let code = Regex::new(r"(?s)\{\{.*?\}\}|\{%.*?%\}|\{#.*?#\}|<!--.*?-->|<script.*?</script>").unwrap();
        let text = Regex::new(r">([^<>]*\p{L}[^<>]*)<").unwrap();
        let attr = Regex::new(r#"\b(?:placeholder|title|alt|aria-label)="([^"]*\p{L}[^"]*)""#).unwrap();
        let allowed = [
            "SABnzbd",
            "qBittorrent",
            "OpenID Connect",
            "https://sabnzbd.example.org",
            "https://sso.example.org",
            "oxydeck",
            "Oxydeck",
            "admin",
            "nas",
            "© 2026 L0rd.be",
            "Made with",
            "love",
            "GitHub",
        ];
        for (f, s) in files("templates", "html") {
            let s = format!(">{}<", code.replace_all(&s, ""));
            let hits = text.captures_iter(&s).chain(attr.captures_iter(&s)).map(|c| c[1].trim().to_string());
            found.extend(hits.filter(|h| !allowed.contains(&h.as_str())).map(|h| format!("{f}: {h}")));
        }
        let raw = Regex::new(r#"(?:bail!|anyhow!|\.context)\(\s*"([^"]*\p{L}{2}[^"]*)"|message: "([^"]+)"|Some\("([^"]+ [^"]+)"\.into\(\)\)"#).unwrap();
        for (f, s) in sources() {
            // Start-up and command-line messages: never shown in the interface.
            if !["src/config.rs", "src/main.rs"].contains(&f.as_str()) {
                found.extend(raw.captures_iter(&s).map(|c| format!("{f}: {}", &c[0])));
            }
        }
        assert!(found.is_empty(), "untranslated texts: {found:#?}");
    }

    /// Writing rules: no middle dot, no final period on a single sentence, no informal "you".
    #[test]
    fn texts_stay_short_and_neutral() {
        // These words also exist in other languages: each has its own.
        let you = |lang| {
            let words = match lang {
                Lang::Fr => "tu|te|toi|ton|ta|tes",
                Lang::En => return None,
                Lang::Es => "tú|tu|tus|te|ti|tuyo",
                Lang::It => "tu|tuo|tua|tuoi|tue|ti|te",
                Lang::De => "du|dich|dir|dein|deine|deinen|deiner",
                Lang::Cs => "ty|tě|ti|tvůj|tvoje|tvé",
                Lang::Pl => "ty|cię|ciebie|tobie|twój|twoja|twoje|twoich",
                Lang::Uk => "ти|тебе|тобі|твій|твоя|твоє|твої",
                Lang::Nl => "je|jij|jou|jouw",
                Lang::Sv => "du|dig|din|ditt|dina",
                Lang::Nb => "du|deg|din|ditt|dine",
                Lang::Fi => "sinä|sinun|sinua|sinulle",
            };
            Some(Regex::new(&format!(r"(?i)\b(?:{words})\b")).unwrap())
        };
        let several = Regex::new(r"[.?!] ").unwrap();
        let mut bad = vec![];
        let english: Vec<&str> = fr::TEXTS.iter().map(|(k, _)| english(k)).collect();
        let others = TABLES.iter().map(|(lang, texts)| (*lang, texts.iter().map(|(_, v)| *v).collect()));
        for (lang, texts) in std::iter::once((Lang::En, english)).chain(others) {
            let you = you(lang);
            for t in texts {
                bad.extend((t.ends_with('.') && !several.is_match(t)).then(|| format!("final period: {t}")));
                bad.extend(t.contains('·').then(|| format!("middle dot: {t}")));
                bad.extend(you.as_ref().is_some_and(|y| y.is_match(t)).then(|| format!("informal you: {t}")));
            }
        }
        for (f, s) in
            files("templates", "html").into_iter().chain(files("assets", "js")).filter(|(f, _)| !f.contains("vendor"))
        {
            bad.extend(
                ["·", "&middot;", "&#183;", "&#xb7;"]
                    .into_iter()
                    .filter(|dot| s.contains(dot))
                    .map(|dot| format!("{f}: {dot}")),
            );
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn plural_forms_follow_cldr() {
        let numbers = [0, 1, 2, 5, 11, 12, 21, 22, 25, 101, 112, 1000];
        for (lang, want) in [
            (Lang::En, [1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]),
            (Lang::Fr, [0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]),
            (Lang::Cs, [2, 0, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2]),
            (Lang::Pl, [2, 0, 1, 2, 2, 2, 2, 1, 2, 2, 2, 2]),
            (Lang::Uk, [2, 0, 1, 2, 2, 2, 0, 1, 2, 0, 2, 2]),
            (Lang::Nl, [1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]),
            (Lang::Sv, [1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]),
            (Lang::Nb, [1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]),
            (Lang::Fi, [1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]),
            (Lang::De, [1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]),
        ] {
            assert_eq!(numbers.map(|n| lang.plural(n)), want, "{lang:?}");
        }
    }

    #[test]
    fn browser_language_is_detected() {
        for (header, want) in [
            ("fr-BE,fr;q=0.9,en;q=0.8", Lang::Fr),
            ("en-GB,fr;q=0.5", Lang::En),
            ("pl-PL,pl;q=0.9,fr;q=0.4,en;q=0.2", Lang::Pl),
            ("pt, pl", Lang::Pl),
            ("fr;q=0, pt", Lang::En),
            ("uk-UA,ru;q=0.8", Lang::Uk),
            ("sv-FI, fi;q=0.8", Lang::Sv),
            ("fi-FI", Lang::Fi),
            ("nb-NO", Lang::Nb),
            ("no", Lang::Nb),
            ("nn-NO,en;q=0.5", Lang::Nb),
            ("fr-CA", Lang::Fr),
            ("FR", Lang::Fr),
            ("nl-BE, fr-CH;q=0.3", Lang::Nl),
            ("da, fr-CH;q=0.3", Lang::Fr),
            ("es-419,es;q=0.9", Lang::Es),
            ("it-CH", Lang::It),
            ("de-AT,en;q=0.8", Lang::De),
            ("cs-CZ,cs;q=0.9,en;q=0.8", Lang::Cs),
            ("sk;q=0.9, cs;q=0.5, de;q=0.7", Lang::De),
            ("en;q=0.4,fr-LU;q=0.9", Lang::Fr),
            ("*", Lang::En),
            (";;q=,,\u{e9}", Lang::En),
            ("", Lang::En),
        ] {
            assert_eq!(Lang::detect(header), want, "{header}");
        }
    }

    #[tokio::test]
    async fn errors_are_translated_when_shown() {
        let _fr = crate::i18n::french();
        let e = anyhow::Error::new(msg!("the account “{0}” already exists", "{0}"));
        assert_eq!(format!("{e:#}"), "le compte « {0} » existe déjà");
        scope(Lang::En, true, async { assert_eq!(format!("{e:#}"), "the account “{0}” already exists") }).await;
    }
}
