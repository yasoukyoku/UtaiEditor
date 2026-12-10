// The supported Fluent subset consists of column-zero messages, indented
// .attributes, indented continuation lines, # comments and $variables in braces.
// This parser deliberately reports unsupported syntax rather than ignoring it.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct Code {
    pub name: String,
    pub params: Vec<String>,
    pub protocol: bool,
    pub candidate: bool,
}

impl Code {
    pub fn fluent_id(&self) -> String {
        format!("error-{}", self.name.to_lowercase().replace('_', "-"))
    }
}

type Catalogue = BTreeMap<String, BTreeMap<String, BTreeSet<String>>>;

fn identifier(value: &str, upper: bool) -> bool {
    !value.is_empty()
        && value.as_bytes()[0].is_ascii_alphabetic()
        && value.split('_').all(|part| {
            !part.is_empty()
                && part.bytes().all(|c| {
                    if upper {
                        c.is_ascii_uppercase()
                    } else {
                        c.is_ascii_lowercase() || c.is_ascii_digit()
                    }
                })
        })
}

fn load(root: &Path, relative: &str, errors: &mut Vec<String>) -> String {
    match fs::read_to_string(root.join(relative)) {
        Ok(text) => text,
        Err(error) => {
            errors.push(format!("{relative}: cannot read input: {:?}", error.kind()));
            String::new()
        }
    }
}

fn variables(text: &str) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    let mut depth = 0;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => depth += 1,
            '}' => depth = (depth - 1).max(0),
            '$' if depth > 0 => {
                let mut name = String::new();
                while let Some(&next) = chars.peek() {
                    if next.is_ascii_alphanumeric() || next == '_' {
                        name.push(next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                if !name.is_empty() {
                    result.insert(name);
                }
            }
            _ => {}
        }
    }
    result
}

fn catalogue(text: &str, relative: &str, errors: &mut Vec<String>) -> Catalogue {
    let mut output: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut current = String::new();
    let mut attribute = String::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let location = format!("{relative}:{}", index + 1);
        let content;
        if !line.starts_with(char::is_whitespace) {
            let Some((id, value)) = line.split_once('=') else {
                errors.push(format!("{location}: FLUENT_SYNTAX expected message"));
                continue;
            };
            current = id.trim().to_string();
            attribute.clear();
            if output.insert(current.clone(), BTreeMap::new()).is_some() {
                errors.push(format!("{location}: FLUENT_DUPLICATE {current}"));
            }
            output
                .get_mut(&current)
                .unwrap()
                .insert(String::new(), String::new());
            content = value;
        } else if current.is_empty() {
            errors.push(format!("{location}: FLUENT_SYNTAX orphan continuation"));
            continue;
        } else if let Some(rest) = line.trim_start().strip_prefix('.') {
            let Some((name, value)) = rest.split_once('=') else {
                errors.push(format!("{location}: FLUENT_SYNTAX expected attribute"));
                continue;
            };
            attribute = name.trim().to_string();
            if output
                .get_mut(&current)
                .unwrap()
                .insert(attribute.clone(), String::new())
                .is_some()
            {
                errors.push(format!("{location}: FLUENT_DUPLICATE attribute"));
            }
            content = value;
        } else {
            content = line;
        }
        let value = output
            .get_mut(&current)
            .unwrap()
            .get_mut(&attribute)
            .unwrap();
        value.push('\n');
        value.push_str(content);
    }
    output
        .into_iter()
        .map(|(id, attributes)| {
            (
                id,
                attributes
                    .into_iter()
                    .map(|(key, value)| (key, variables(&value)))
                    .collect(),
            )
        })
        .collect()
}

pub fn validate(root: &Path) -> Result<Vec<Code>, Vec<String>> {
    let mut errors = Vec::new();
    let mut codes = Vec::new();
    let mut names = BTreeSet::new();
    for (relative, protocol) in [
        ("protocol/schema/error-codes.tsv", true),
        ("crates/utai-errors/codes.tsv", false),
    ] {
        let text = load(root, relative, &mut errors);
        let mut lines = text
            .lines()
            .enumerate()
            .filter(|(_, line)| !line.trim().is_empty() && !line.starts_with('#'));
        if lines.next().map(|(_, line)| line) != Some("code\tstatus\tparams\tsummary") {
            errors.push(format!(
                "{relative}:1: ERROR_HEADER missing or invalid header"
            ));
        }
        for (index, line) in lines {
            let location = format!("{relative}:{}", index + 1);
            let fields: Vec<_> = line.split('\t').collect();
            if fields.len() != 4 {
                errors.push(format!("{location}: ERROR_COLUMNS expected four columns"));
                continue;
            }
            if !identifier(fields[0], true) {
                errors.push(format!("{location}: ERROR_CODE invalid code"));
            }
            if !names.insert(fields[0].to_string()) {
                errors.push(format!("{location}: ERROR_DUPLICATE {}", fields[0]));
            }
            if !["candidate", "settled"].contains(&fields[1]) {
                errors.push(format!("{location}: ERROR_STATUS invalid status"));
            }
            let params: Vec<String> = if fields[2] == "-" {
                Vec::new()
            } else {
                fields[2].split(',').map(String::from).collect()
            };
            if params.iter().any(|p| !identifier(p, false)) {
                errors.push(format!("{location}: ERROR_PARAM invalid parameter"));
            }
            codes.push(Code {
                name: fields[0].to_string(),
                params,
                protocol,
                candidate: fields[1] == "candidate",
            });
        }
    }
    let mut previous: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for lang in ["en", "ja", "zh"] {
        let relative = format!("locales/{lang}/errors.ftl");
        let text = load(root, &relative, &mut errors);
        let messages = catalogue(&text, &relative, &mut errors);
        for code in &codes {
            let id = code.fluent_id();
            let Some(message) = messages.get(&id) else {
                errors.push(format!("{relative}:1: ERROR_TEXT missing {id}"));
                continue;
            };
            if !message.contains_key("action") {
                errors.push(format!("{relative}:1: ERROR_ACTION missing {id}.action"));
            }
            let used: BTreeSet<String> = message.values().flatten().cloned().collect();
            for var in &used {
                if !code.params.contains(var) {
                    errors.push(format!(
                        "{relative}:1: ERROR_VARIABLE undeclared {var} in {id}"
                    ));
                }
            }
            if let Some(before) = previous.get(&id) {
                if before != &used {
                    errors.push(format!("{relative}:1: ERROR_VARIABLE_PARITY {id}"));
                }
            } else {
                previous.insert(id, used);
            }
        }
        for id in messages.keys().filter(|id| id.starts_with("error-")) {
            if !codes.iter().any(|code| code.fluent_id() == *id) {
                errors.push(format!("{relative}:1: ERROR_UNKNOWN {id}"));
            }
        }
    }
    if errors.is_empty() {
        Ok(codes)
    } else {
        Err(errors)
    }
}
