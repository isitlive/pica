//! Compiles `locales/ui.yml` into a static `match` lookup table at build time,
//! eliminating the `rust-i18n` proc-macro / runtime dependency graph.

use std::collections::BTreeMap;
use std::env;
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use yaml_rust2::{Yaml, YamlLoader};

fn scalar_to_string(value: &Yaml) -> Option<String> {
    match value {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Integer(i) => Some(i.to_string()),
        Yaml::Real(r) => Some(r.clone()),
        Yaml::Boolean(b) => Some(b.to_string()),
        _ => None,
    }
}

fn collect_entries(
    node: &Yaml,
    prefix: &mut Vec<String>,
    en: &mut BTreeMap<String, String>,
    zh_cn: &mut BTreeMap<String, String>,
) {
    let Yaml::Hash(map) = node else {
        return;
    };
    for (k, v) in map {
        let Some(key) = scalar_to_string(k) else {
            continue;
        };
        if prefix.is_empty() && key == "_version" {
            continue;
        }
        if !prefix.is_empty()
            && matches!(key.as_str(), "en" | "zh-CN")
            && let Some(text) = scalar_to_string(v)
        {
            let full_key = prefix.join(".");
            match key.as_str() {
                "en" => {
                    en.insert(full_key, text);
                }
                "zh-CN" => {
                    zh_cn.insert(full_key, text);
                }
                _ => {}
            }
            continue;
        }
        if matches!(v, Yaml::Hash(_)) {
            prefix.push(key);
            collect_entries(v, prefix, en, zh_cn);
            prefix.pop();
        }
    }
}

fn write_table(out: &mut String, fn_name: &str, map: &BTreeMap<String, String>) {
    let _ = writeln!(out, "fn {fn_name}(key: &str) -> Option<&'static str> {{");
    out.push_str("    match key {\n");
    for (k, v) in map {
        let _ = writeln!(out, "        {k:?} => Some({v:?}),");
    }
    out.push_str("        _ => None,\n    }\n}\n\n");
}

fn write_keys(out: &mut String, const_name: &str, map: &BTreeMap<String, String>) {
    let _ = writeln!(out, "const {const_name}: &[&str] = &[");
    for k in map.keys() {
        let _ = writeln!(out, "    {k:?},");
    }
    out.push_str("];\n\n");
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=locales");
    println!("cargo:rerun-if-changed=locales/ui.yml");
    println!("cargo:rerun-if-changed=build.rs");

    let source = fs::read_to_string("locales/ui.yml")?;
    let docs = YamlLoader::load_from_str(&source)?;
    let mut en = BTreeMap::new();
    let mut zh_cn = BTreeMap::new();
    let mut prefix = Vec::new();
    if let Some(root) = docs.first() {
        collect_entries(root, &mut prefix, &mut en, &mut zh_cn);
    }

    let mut out = String::with_capacity(source.len() + 4096);
    write_table(&mut out, "lookup_en", &en);
    write_table(&mut out, "lookup_zh_cn", &zh_cn);
    write_keys(&mut out, "EN_KEYS", &en);
    write_keys(&mut out, "ZH_CN_KEYS", &zh_cn);
    out.push_str(
        "pub(super) fn lookup(locale: &str, key: &str) -> Option<&'static str> {\n\
         \x20   match locale {\n\
         \x20       \"en\" => lookup_en(key),\n\
         \x20       \"zh-CN\" => lookup_zh_cn(key),\n\
         \x20       _ => None,\n\
         \x20   }\n\
         }\n\n\
         pub(super) fn locale_keys(locale: &str) -> &'static [&'static str] {\n\
         \x20   match locale {\n\
         \x20       \"en\" => EN_KEYS,\n\
         \x20       \"zh-CN\" => ZH_CN_KEYS,\n\
         \x20       _ => &[],\n\
         \x20   }\n\
         }\n",
    );

    let dest = PathBuf::from(env::var("OUT_DIR")?).join("i18n_generated.rs");
    fs::write(dest, out)?;
    Ok(())
}
