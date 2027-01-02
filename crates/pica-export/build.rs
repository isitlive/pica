//! Reads the version pins shared with the export runtime installer without
//! any third-party build-dependencies.

use std::error::Error;

const MANIFEST: &str = "../../export-runtime/manifest.toml";

fn extract_component_version<'a>(manifest: &'a str, tool: &str) -> Option<&'a str> {
    let target_section = format!("[component.{tool}]");
    let mut in_section = false;
    for raw_line in manifest.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_section = line == target_section;
            continue;
        }
        if in_section
            && let Some((key, val)) = line.split_once('=')
            && key.trim() == "version"
        {
            let trimmed = val.trim();
            if let Some(version) = trimmed
                .strip_prefix('"')
                .and_then(|rest| rest.strip_suffix('"'))
                .filter(|v| !v.is_empty() && !v.contains(char::is_whitespace))
            {
                return Some(version);
            }
        }
    }
    None
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed={MANIFEST}");
    let manifest = std::fs::read_to_string(MANIFEST)?;
    for (tool, variable) in [
        ("pandoc", "PICA_PINNED_PANDOC_VERSION"),
        ("typst", "PICA_PINNED_TYPST_VERSION"),
    ] {
        let version = extract_component_version(&manifest, tool)
            .ok_or_else(|| format!("{MANIFEST}: expected a version at component.{tool}.version"))?;
        println!("cargo:rustc-env={variable}={version}");
    }
    Ok(())
}
