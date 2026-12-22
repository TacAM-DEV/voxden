//! The language of the window. The English texts stay in the code and are the keys of the
//! table in `german.rs`.

use std::{
    collections::HashMap,
    fmt::Display,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        LazyLock,
    },
};

use serde::{Deserialize, Serialize};

use crate::german;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    /// German if the operating system is, else English.
    #[default]
    System,
    English,
    German,
}

/// English until [`set`] is called, so also for what the setup runs.
static IS_GERMAN: AtomicBool = AtomicBool::new(false);

pub fn set(language: Language) {
    let german = match language {
        Language::System => is_system_german(),
        Language::English => false,
        Language::German => true,
    };
    IS_GERMAN.store(german, Relaxed);
}

#[cfg(windows)]
fn is_system_german() -> bool {
    use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
    const GERMAN: u16 = 0x07;
    // SAFETY: takes nothing and cannot fail.
    let id = unsafe { GetUserDefaultUILanguage() };
    // The rest is the country.
    id & 0x3FF == GERMAN
}

#[cfg(not(windows))]
fn is_system_german() -> bool {
    let set = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
    let language = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(set);
    language.is_some_and(|l| l == "de" || l.starts_with("de_"))
}

type Table = HashMap<&'static str, &'static str>;

static TEXTS: LazyLock<Table> = LazyLock::new(|| german::TEXTS.iter().copied().collect());
static KEYS: LazyLock<Table> = LazyLock::new(|| german::KEYS.iter().copied().collect());

static RIGHTS: LazyLock<Table> = LazyLock::new(|| german::RIGHTS.iter().copied().collect());

fn look_up<'a>(table: &Table, text: &'a str) -> &'a str {
    match IS_GERMAN.load(Relaxed) {
        true => table.get(text).copied().unwrap_or(text),
        false => text,
    }
}

/// The text in the language of the user.
pub fn tr(text: &str) -> &str {
    look_up(&TEXTS, text)
}

/// Marks the text of a constant, which goes through [`tr`] where it is shown.
pub const fn later(text: &'static str) -> &'static str {
    text
}

/// The name of a key of the keyboard.
pub fn key(text: &str) -> &str {
    look_up(&KEYS, text)
}

/// What a right does.
pub fn right(text: &str) -> &str {
    look_up(&RIGHTS, text)
}

/// Like `format!`, with one argument for each placeholder, also for those with a name.
pub fn tf(text: &str, args: &[&dyn Display]) -> String {
    fill(text, tr(text), args)
}

/// The same for the name of a key.
pub fn key_f(text: &str, args: &[&dyn Display]) -> String {
    fill(text, key(text), args)
}

/// Splits a text into what stands before its placeholders and them, and the rest.
fn placeholders(mut text: &str) -> (Vec<(&str, &str)>, &str) {
    let mut found = Vec::new();
    while let Some((before, (name, rest))) = text
        .split_once('{')
        .and_then(|(before, rest)| Some((before, rest.split_once('}')?)))
    {
        found.push((before, name));
        text = rest;
    }
    (found, text)
}

/// The arguments are in the order of `english`; those of `text` are found by their names.
fn fill(english: &str, text: &str, args: &[&dyn Display]) -> String {
    let mut names: Vec<Option<&str>> = Vec::new();
    names.extend(placeholders(english).0.iter().map(|(_, name)| Some(*name)));
    debug_assert_eq!(names.len(), args.len(), "{english}");
    let (parts, rest) = placeholders(text);
    let mut out = String::new();
    for (before, name) in parts {
        out += before;
        if let Some(i) = names.iter().position(|n| *n == Some(name)) {
            names[i] = None;
            out += &args[i].to_string();
        }
    }
    out + rest
}

/// A text that comes from a server or the network code, always in English there.
pub fn of_server(text: &str) -> String {
    match IS_GERMAN.load(Relaxed) {
        true => translate_whole(text).unwrap_or_else(|| text.into()),
        false => text.into(),
    }
}

fn translate_whole(text: &str) -> Option<String> {
    german::SERVER.iter().find_map(|(english, german)| {
        let values = values_in(english, text)?;
        let values: Vec<&dyn Display> = values.iter().map(|v| v as &dyn Display).collect();
        Some(fill(english, german, &values))
    })
}

/// What stands in `text` at the placeholders of `pattern`, `None` if it is another text.
fn values_in<'a>(pattern: &str, mut text: &'a str) -> Option<Vec<&'a str>> {
    let (parts, end) = placeholders(pattern);
    let Some(((first, _), others)) = parts.split_first() else {
        return (pattern == text).then(Vec::new);
    };
    text = text.strip_prefix(first)?;
    let mut values = Vec::new();
    for (between, _) in others {
        let (value, rest) = text.split_once(between)?;
        values.push(value);
        text = rest;
    }
    values.push(text.strip_suffix(end)?);
    Some(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::HashSet, path::Path};

    /// The string literals of a file without its tests, as the compiler sees them, with what
    /// stands before each.
    fn literals(code: &str) -> Vec<(String, String)> {
        let code = code.split("#[cfg(test)]\nmod ").next().unwrap();
        let chars: Vec<char> = code.chars().collect();
        let (mut found, mut i) = (Vec::new(), 0);
        while i < chars.len() {
            match chars[i] {
                '/' if chars.get(i + 1) == Some(&'/') => {
                    while i < chars.len() && chars[i] != '\n' {
                        i += 1;
                    }
                }
                '\'' if chars.get(i + 2) == Some(&'\'') => i += 3,
                '\'' if chars.get(i + 1) == Some(&'\\') => i += 4,
                '"' => {
                    let before = chars[i.saturating_sub(120)..i].iter().collect();
                    let mut text = String::new();
                    i += 1;
                    while chars[i] != '"' {
                        if chars[i] != '\\' {
                            text.push(chars[i]);
                            i += 1;
                            continue;
                        }
                        i += 2;
                        match chars[i - 1] {
                            'n' => text.push('\n'),
                            '\n' => {
                                while chars[i].is_whitespace() {
                                    i += 1;
                                }
                            }
                            other => text.push(other),
                        }
                    }
                    i += 1;
                    found.push((before, text));
                }
                _ => i += 1,
            }
        }
        found
    }

    fn sources(folder: &str) -> Vec<(String, String)> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
        let mut all = Vec::new();
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            if name.ends_with(".rs") && !["german.rs", "lang.rs"].contains(&name) {
                all.extend(literals(&std::fs::read_to_string(&path).unwrap()));
            }
        }
        all
    }

    fn names(text: &str) -> Vec<&str> {
        let mut names: Vec<_> = placeholders(text).0.iter().map(|(_, n)| *n).collect();
        names.sort();
        names
    }

    #[test]
    fn every_text_is_there_in_german() {
        let used = sources("src");
        let missing = |call: &str, table: &[(&str, &str)]| -> Vec<String> {
            let known: HashSet<&str> = table.iter().map(|(english, _)| *english).collect();
            let calls = used.iter().filter(|(before, _)| {
                let before = before.trim_end();
                let name = before.strip_suffix('(').and_then(|b| b.strip_suffix(call));
                name.is_some_and(|b| !b.ends_with(|c: char| c.is_alphanumeric() || c == '_'))
            });
            let missing = calls.filter(|(_, text)| !known.contains(text.as_str()));
            missing.map(|(_, text)| text.clone()).collect()
        };
        // `later` and `switch` are for constants, which are translated where they are shown.
        for call in ["tr", "tf", "later", "switch"] {
            assert_eq!(missing(call, german::TEXTS), [""; 0], "add them to TEXTS");
        }
        assert_eq!(missing("key_f", german::KEYS), [""; 0], "add them to KEYS");

        let mut of_server = sources("../server/src");
        for folder in ["../core/src", "../proto/src"] {
            of_server.extend(sources(folder));
        }
        for (table, used) in [
            (german::TEXTS, &used),
            (german::KEYS, &used),
            (german::SERVER, &of_server),
        ] {
            let mut seen = HashSet::new();
            for (english, german) in table {
                // Names of placeholders are only ours in what comes from a server.
                let same = |text: &str| values_in(english, text).is_some();
                let is_used = match std::ptr::eq(table, german::SERVER) {
                    true => used.iter().any(|(_, text)| same(text)),
                    false => used.iter().any(|(_, text)| text == english),
                };
                assert!(is_used, "no longer used: {english}");
                assert!(seen.insert(english), "twice: {english}");
                assert_eq!(names(english), names(german), "{english}");
            }
        }
    }

    #[test]
    fn every_right_is_there_in_german() {
        let known = voxden_proto::rights::KNOWN.iter().map(|(_, text)| *text);
        let german = german::RIGHTS.iter().map(|(english, _)| *english);
        assert_eq!(german.collect::<Vec<_>>(), known.collect::<Vec<_>>());
    }

    #[test]
    fn fills_in_what_belongs_there() {
        let args: [&dyn Display; 3] = [&"You were", &"Game", &"Ann"];
        let english = "{who} moved to \"{}\" by \"{by}\"";
        assert_eq!(
            fill(english, english, &args),
            "You were moved to \"Game\" by \"Ann\""
        );
        let other_order = "{who} von \"{by}\" nach \"{}\"";
        assert_eq!(
            fill(english, other_order, &args),
            "You were von \"Ann\" nach \"Game\""
        );
        assert_eq!(fill("{} of {}", "{} von {}", &[&1, &2]), "1 von 2");
        // What somebody wrote is never taken for a placeholder.
        assert_eq!(fill("{a} {b}", "{b} {a}", &[&"{b}", &"x"]), "x {b}");
    }

    #[test]
    fn knows_what_servers_say() {
        let german = |text| translate_whole(text).unwrap();
        assert_eq!(german("this channel is full"), "dieser Channel ist voll");
        assert_eq!(
            german("Ann kicked you: too loud"),
            "Ann hat dich gekickt: too loud"
        );
        assert_eq!(german("Ann banned you"), "Ann hat dich gebannt");
        assert_eq!(
            german("you can ban for 60 seconds at most"),
            "du kannst für höchstens 60 Sekunden bannen"
        );
        assert_eq!(translate_whole("something new"), None);
    }
}
