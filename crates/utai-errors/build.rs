#[path = "table_check.rs"]
mod table_check;

use std::env;
use std::fmt::Write;
use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.parent().unwrap().parent().unwrap();
    for input in [
        "protocol/schema/error-codes.tsv",
        "crates/utai-errors/codes.tsv",
        "locales/en/errors.ftl",
        "locales/ja/errors.ftl",
        "locales/zh/errors.ftl",
        "crates/utai-errors/table_check.rs",
    ] {
        println!("cargo:rerun-if-changed=../../{input}");
    }
    let codes = table_check::validate(root).unwrap_or_else(|errors| {
        panic!("Error catalogue validation failed:\n{}", errors.join("\n"));
    });
    let variants: Vec<String> = codes
        .iter()
        .map(|code| {
            code.name
                .split('_')
                .map(|part| format!("{}{}", &part[..1], part[1..].to_lowercase()))
                .collect()
        })
        .collect();
    let mut output = String::from(
        "// Generated from the error code tables.\n#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]\npub enum ErrorCode {\n",
    );
    for variant in &variants {
        writeln!(output, "    {variant},").unwrap();
    }
    output.push_str("}\nimpl ErrorCode {\n    pub const ALL: &'static [Self] = &[\n");
    for variant in &variants {
        writeln!(output, "        Self::{variant},").unwrap();
    }
    output.push_str("    ];\n");
    for (method, ty) in [
        ("as_str", "&'static str"),
        ("params", "&'static [&'static str]"),
        ("fluent_id", "&'static str"),
        ("is_protocol_layer", "bool"),
        ("is_candidate", "bool"),
    ] {
        writeln!(
            output,
            "    pub const fn {method}(self) -> {ty} {{\n        match self {{"
        )
        .unwrap();
        for (code, variant) in codes.iter().zip(&variants) {
            let value = match method {
                "as_str" => format!("{:?}", code.name),
                "params" => format!("&{:?}", code.params),
                "fluent_id" => format!("{:?}", code.fluent_id()),
                "is_protocol_layer" => code.protocol.to_string(),
                _ => code.candidate.to_string(),
            };
            writeln!(output, "            Self::{variant} => {value},").unwrap();
        }
        output.push_str("        }\n    }\n");
    }
    output.push_str("    pub fn from_code(code: &str) -> Option<Self> {\n        match code {\n");
    for (code, variant) in codes.iter().zip(&variants) {
        writeln!(
            output,
            "            {:?} => Some(Self::{variant}),",
            code.name
        )
        .unwrap();
    }
    output.push_str("            _ => None,\n        }\n    }\n}\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("codes.rs"),
        output,
    )
    .expect("cannot write generated error codes");
}
