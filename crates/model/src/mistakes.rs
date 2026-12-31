//! Finds everything that is wrong with the form of a device file at once, for somebody who writes
//! their first one. What it says is `DeviceSpec::check`'s work.
use crate::device::{ButtonSpec, DpiRange, LedSpec, Match};
use crate::{DeviceSpec, Problems};
use serde::de::DeserializeOwned;
use toml::de::DeTable;
use toml::{Table, Value};

/// Every field there is, each with a line that is right as it stands.
const FILE: &str = r#"
schema = 1
id = "some-mouse"
name = "Some mouse"
status = "untested"
family = "hidpp"
report_rates_hz = [125, 500, 1000]
factory_button_map = [1, 2, 3]
match = { usb = ["1234:5678"] }
dpi = { min = 100, max = 25600, step = 50 }
buttons = [{ id = "left", label = "Left click", native = "left", at = [0.3, 0.2] }]
leds = [{ id = 0, at = [0.5, 0.5] }]
"#;
const MATCH: &str = r#"
usb = ["1234:5678"]
bluetooth = ["1234:5678"]
receiver = ["1234:5678"]
"#;
const DPI: &str = "min = 100\nmax = 25600\nstep = 50";
const BUTTON: &str = r#"
id = "back"
label = "Back"
where = "on the thumb side, the rear one of two"
native = "back"
linux_code = 277
factory = "dpi_up"
spy_bit = 3
at = [0.13, 0.5]
"#;
const LED: &str = "id = 0\nat = [0.5, 0.5]";

/// Without what a terminal obeys, and what turns the order of the letters around: the text can be from
/// a stranger.
pub fn printable(text: &str) -> String {
    let turns = |c| matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let mut plain = String::new();
    for c in text.chars() {
        match c.is_control() || turns(c) {
            true => plain.extend(c.escape_debug()),
            false => plain.push(c),
        }
    }
    plain
}

/// What a file says, for a message about it. It may be of any length.
pub(crate) fn quoted(text: impl ToString) -> String {
    const MOST: usize = 80;
    let text = text.to_string();
    match text.char_indices().nth(MOST) {
        Some((end, _)) => printable(&text[..end]) + "...",
        None => printable(&text),
    }
}

/// For a text that is no device file. Everything that is wrong with it, what `check` finds in the
/// rest of it included.
pub(crate) fn of(text: &str) -> Problems {
    let (_, errors) = DeTable::parse_recoverable(text);
    let table = match text.parse::<Table>() {
        Ok(table) if errors.is_empty() => table,
        _ => {
            let line = |e: &toml::de::Error| {
                let before = e.span().and_then(|at| text.get(..at.start));
                let number = before.unwrap_or_default().matches('\n').count() + 1;
                let what = e.message().replace('\n', "; ");
                format!("line {number}: {}", printable(&what))
            };
            // Looking for the line takes time, and there can be one for every letter.
            let first = errors.iter().take(Problems::MOST + 1);
            return Problems(first.map(line).collect()).cut();
        }
    };
    // First, so that a file for a newer Ratonera is not told that its new fields do not exist.
    if table.get("schema").is_some_and(|s| *s != Value::Integer(1)) {
        return Problems(vec!["schema must be 1".into()]);
    }
    let mut bad = vec![];
    let whole = read::<DeviceSpec>(table, FILE, "", &mut bad, |key, value, bad| match key {
        "match" => one::<Match>(value, MATCH, "[match]: ", bad),
        "dpi" => one::<DpiRange>(value, DPI, "[dpi]: ", bad),
        "buttons" => each::<ButtonSpec>(value, BUTTON, "button", bad),
        "leds" => each::<LedSpec>(value, LED, "LED", bad),
        _ => value,
    });
    match Value::Table(whole).try_into::<DeviceSpec>() {
        Ok(spec) => bad.extend(spec.check().err().map_or(vec![], |more| more.0)),
        Err(e) => bad.push(quoted(e.message())),
    }
    Problems(bad).cut()
}

/// What is right in it, with an example in place of what is missing and has to be there. `inside`
/// does the same for a part.
fn read<T: DeserializeOwned>(
    given: Table,
    examples: &str,
    place: &str,
    bad: &mut Vec<String>,
    mut inside: impl FnMut(&str, Value, &mut Vec<String>) -> Value,
) -> Table {
    let examples: Table = examples.parse().expect("a test reads them");
    let with = |key: &str, value: Option<Value>| {
        let mut all = examples.clone();
        match value {
            Some(value) => all.insert(key.into(), value),
            None => all.remove(key),
        };
        Value::Table(all).try_into::<T>()
    };
    let mut right = Table::new();
    let mut wrong = vec![];
    for (key, value) in given {
        let Some(example) = examples.get(&key) else {
            let known: Vec<_> = examples.keys().map(String::as_str).collect();
            let known = known.join(", ");
            bad.push(format!(
                "{place}there is no '{}'. There are: {known}",
                quoted(key)
            ));
            continue;
        };
        let value = inside(&key, value, bad);
        match with(&key, Some(value.clone())) {
            Ok(_) => drop(right.insert(key, value)),
            Err(e) => {
                let choice = e.message().split_once(", expected ");
                let choice = choice.filter(|_| e.message().starts_with("unknown variant"));
                let correct = match choice {
                    Some((_, known)) => format!("It can be {}", known.replace('`', "\"")),
                    None => format!("A correct line: {key} = {example}"),
                };
                let value = quoted(value);
                bad.push(format!("{place}{key} = {value} is not right. {correct}"));
                wrong.push(key);
            }
        }
    }
    for (key, example) in &examples {
        if right.contains_key(key) || with(key, None).is_ok() {
            continue;
        }
        if !wrong.contains(key) {
            bad.push(format!(
                "{place}'{key}' is missing. A correct line: {key} = {example}"
            ));
        }
        right.insert(key.clone(), example.clone());
    }
    right
}

/// Anything but a table is left for `read` to complain about.
fn one<T: DeserializeOwned>(
    value: Value,
    examples: &str,
    place: &str,
    bad: &mut Vec<String>,
) -> Value {
    match value {
        Value::Table(given) => read::<T>(given, examples, place, bad, |_, v, _| v).into(),
        other => other,
    }
}

fn each<T: DeserializeOwned>(
    value: Value,
    examples: &str,
    kind: &str,
    bad: &mut Vec<String>,
) -> Value {
    let Value::Array(all) = value else {
        return value;
    };
    let mut numbered = vec![];
    for (n, value) in all.into_iter().enumerate() {
        // Each takes time, and nobody hears of more.
        if bad.len() > Problems::MOST {
            break;
        }
        let id = value.get("id").cloned().filter(|id| !id.is_table());
        let place = match &id {
            Some(Value::String(id)) => format!("{kind} '{}': ", quoted(id)),
            Some(id) => format!("{kind} {}: ", quoted(id)),
            None => format!("{kind} number {}: ", n + 1),
        };
        const SOURCES: [&str; 3] = ["native", "linux_code", "factory"];
        let says = |value: &Value| SOURCES.iter().any(|key| value.get(key).is_some());
        let had_one = says(&value);
        let mut value = one::<T>(value, examples, &place, bad);
        // It has been told that this is wrong, and need not hear that it is missing too.
        if had_one
            && !says(&value)
            && let Some(table) = value.as_table_mut()
        {
            table.insert("native".into(), "scroll_left".into());
        }
        // Two that lack it must not seem to share the one of the example.
        if let (Some(table), Some(Value::String(_)), false) = (
            value.as_table_mut(),
            examples
                .parse::<Table>()
                .ok()
                .and_then(|e| e.get("id").cloned()),
            matches!(id, Some(Value::String(_))),
        ) {
            table.insert("id".into(), format!("number_{}", n + 1).into());
        }
        numbered.push(value);
    }
    Value::Array(numbered)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whoever adds a field to a device file adds a line here.
    #[test]
    fn the_examples_have_every_field() {
        fn has_all<T: DeserializeOwned>(examples: &str) {
            let mut table: Table = examples.parse().unwrap();
            assert!(Value::Table(table.clone()).try_into::<T>().is_ok());
            let keys: Vec<_> = table.keys().cloned().collect();
            table.insert("no_such_field".into(), 1.into());
            let known = Value::Table(table).try_into::<T>().err().unwrap();
            let (_, known) = known.message().split_once("expected ").unwrap();
            let known: Vec<_> = known.split('`').skip(1).step_by(2).collect();
            assert_eq!(known.len(), keys.len(), "{known:?}");
            assert!(known.iter().all(|k| keys.iter().any(|key| key == k)));
        }
        has_all::<DeviceSpec>(FILE);
        has_all::<Match>(MATCH);
        has_all::<DpiRange>(DPI);
        has_all::<ButtonSpec>(BUTTON);
        has_all::<LedSpec>(LED);
    }

    #[test]
    fn every_mistake_in_the_form_is_named_at_once() {
        let text = r#"
            schema = 1
            id = "some-mouse"
            nmae = "Some mouse"
            status = "tested"
            [match]
            usb = "1234:5678"
            [[buttons]]
            id = "left"
            label = "Left"
            native = "left"
            at = [0.1]
            [[buttons]]
            lable = "Right"
            linux_code = "273"
            at = [2.0, 0.1]
            [[leds]]
            id = "one"
            at = [0.1, 0.1]
        "#;
        let Problems(found) = DeviceSpec::parse(text).unwrap_err();
        for part in [
            "there is no 'nmae'. There are: ",
            "'name' is missing. A correct line: name = \"Some mouse\"",
            "status = \"tested\" is not right. It can be \"untested\" or \"verified\"",
            "[match]: usb = \"1234:5678\" is not right. A correct line: usb = [\"1234:5678\"]",
            "button 'left': at = [0.1] is not right.",
            "button number 2: 'id' is missing.",
            "button number 2: there is no 'lable'.",
            "button number 2: 'label' is missing.",
            "button number 2: linux_code = \"273\" is not right. A correct line: linux_code = 277",
            // Of what could be read.
            "button 'number_2': 'at' goes from 0 to 1",
            "LED 'one': id = \"one\" is not right.",
        ] {
            let is_named = found.iter().any(|f| f.starts_with(part));
            assert!(is_named, "{part}\n{found:#?}");
        }
        assert_eq!(found.len(), 12, "{found:#?}");
    }

    /// Whoever sends a file around must not command the terminal of whoever checks it.
    #[test]
    fn nothing_from_the_file_gets_out_as_it_is() {
        const EVIL: &str = r"\u001b]0;owned\u0007\u001b[2J\u202e\n";
        let long = "x".repeat(5000);
        for text in [EVIL, &long] {
            let file = format!(
                "\"{text}\" = 1\nname = 3\nschema = 1\nid = [\"{text}\"]\nstatus = \"{text}\"\n\
                 match = {{ usb = [\"{text}\"], \"{text}\" = 1 }}\n[[buttons]]\nid = \"{text}\"\n\
                 \"{text}\" = 1\n[[leds]]\nid = \"{text}\"\n"
            );
            // Right in its form.
            let checked = format!(
                "schema = 1\nid = \"{text}\"\nname = \"{text}\"\nstatus = \"untested\"\n\
                 match = {{ usb = [\"{text}\"] }}\n\
                 buttons = [{{ id = \"{text}\", label = \"{text}\", at = [0, 7] }}]\n"
            );
            let twice = format!("\"{text}\" = 1\n\"{text}\" = 1\n[\"{text}\"]\n");
            for (file, least) in [(file, 8), (checked, 5), (twice, 1)] {
                let Problems(found) = DeviceSpec::parse(&file).unwrap_err();
                assert!(found.len() >= least, "{found:?}");
                for problem in found {
                    let is_bad = |c: char| c.is_control() || c == '\u{202e}';
                    assert!(!problem.contains(is_bad), "{problem:?}");
                    assert!(problem.len() < 1000, "{}", problem.len());
                }
            }
        }
    }

    #[test]
    fn no_more_mistakes_than_somebody_reads() {
        let button = "[[buttons]]\nid = \"x\"\nlabel = \"\"\nat = [0, 7]\n";
        let checked = "schema = 1\nid = \"x\"\nname = \"X\"\nstatus = \"untested\"\n[match]\n";
        for (text, is_cut) in [
            ("=\n".repeat(6), false),
            ("=\n".repeat(1000), true),
            ("[[buttons]]\n".repeat(1000), true),
            (format!("{checked}{}", button.repeat(1000)), true),
        ] {
            let Problems(found) = DeviceSpec::parse(&text).unwrap_err();
            assert_eq!(found.len() == Problems::MOST + 1, is_cut, "{found:#?}");
            assert!(found[0].len() > 10);
        }
    }

    #[test]
    fn what_is_no_toml_at_all() {
        let Problems(found) = DeviceSpec::parse("schema = 1\nid = \nname = \"x\n").unwrap_err();
        assert!(found.iter().any(|f| f.starts_with("line 2: ")), "{found:?}");
        assert!(found.iter().any(|f| f.starts_with("line 3: ")), "{found:?}");
        for text in ["", "\u{0}", "buttons = 3", "[[match]]", "[buttons]\nid = 1"] {
            assert!(!DeviceSpec::parse(text).unwrap_err().0.is_empty(), "{text}");
        }
    }
}
