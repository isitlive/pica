use super::*;

const PACK_A: &str = r###"
id = "pack.nordic-ink"
name = "Nordic Ink"
version = "1.0.0"
description = "Clean dark editorial theme with snippet and PDF preset."
layer = 0
permissions = ["theme", "styles", "snippets", "templates", "export_presets"]

[theme]
base = "dark"
accent = "cyan"

[theme.styles.h1]
color = "#7FD8F5"
font_scale = 2.0

[[snippets]]
trigger = "adr"
title = "Architecture Decision"
body = "## Context\n\n## Decision\n\n## Consequences\n"

[[templates]]
id = "weekly-review"
title = "Weekly Review"
filename_pattern = "weekly-review.md"
body = "# Weekly Review\n\n- Highlights\n"

[[export_presets]]
id = "clean-pdf"
title = "Clean PDF"
format = "pdf"
theme = "minimal"
standalone = true
toc = false
"###;

#[test]
fn external_packs_default_disabled_and_hot_reload_under_1mb_when_enabled() {
    let cfg = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();

    let user_pack_dir = cfg.path().join("packs/nordic-ink");
    std::fs::create_dir_all(&user_pack_dir).unwrap();
    std::fs::write(user_pack_dir.join(PACK_MANIFEST_FILE), PACK_A).unwrap();

    let ws_pack_dir = ws.path().join(".pica-packs/nordic-ink");
    std::fs::create_dir_all(&ws_pack_dir).unwrap();
    std::fs::write(
        ws_pack_dir.join(PACK_MANIFEST_FILE),
        PACK_A.replace("version = \"1.0.0\"", "version = \"1.1.0\""),
    )
    .unwrap();

    let bad_dir = ws.path().join(".pica-packs/bad-pack");
    std::fs::create_dir_all(&bad_dir).unwrap();
    std::fs::write(
        bad_dir.join(PACK_MANIFEST_FILE),
        "id = \"pack.bad\"\nname = \"Bad\"\nversion = \"1.0.0\"\nlayer = 1\n",
    )
    .unwrap();

    let mut registry = PackRegistry::new();
    let report = registry.reload(Some(cfg.path()), Some(ws.path()), &PluginSettings::new());
    assert_eq!(report.loaded, 1);
    assert_eq!(report.rejected.len(), 1);
    assert_eq!(report.total_memory_bytes, 0);
    let pack = registry.pack("pack.nordic-ink").expect("discovered pack");
    assert_eq!(pack.version, "1.1.0", "workspace pack overrides user pack");
    assert_eq!(pack.source, PackSource::Workspace);
    assert!(!pack.enabled);
    assert_eq!(pack.memory_bytes, 0);

    assert!(registry.set_enabled("pack.nordic-ink", true).unwrap());
    let pack = registry.pack("pack.nordic-ink").expect("enabled pack");
    assert!(pack.enabled);
    assert!(pack.memory_bytes > 0 && pack.memory_bytes < 1024 * 1024);
    assert_eq!(pack.snippet_count, 1);
    assert_eq!(pack.template_count, 1);
    assert_eq!(pack.export_preset_count, 1);
    assert!(pack.manifest().is_some());

    assert!(registry.set_enabled("pack.nordic-ink", false).unwrap());
    assert_eq!(registry.total_memory_bytes(), 0);
    assert!(
        registry
            .pack("pack.nordic-ink")
            .unwrap()
            .manifest()
            .is_none()
    );
}

#[cfg(unix)]
#[test]
fn rejects_symlink_escaping_pack_root() {
    let cfg = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let escaped_file = outside.path().join("pica-pack.toml");
    std::fs::write(&escaped_file, PACK_A).unwrap();

    let pack_dir = cfg.path().join("packs/escaped");
    std::fs::create_dir_all(&pack_dir).unwrap();
    std::os::unix::fs::symlink(&escaped_file, pack_dir.join(PACK_MANIFEST_FILE)).unwrap();

    let mut registry = PackRegistry::new();
    let report = registry.reload(Some(cfg.path()), None, &PluginSettings::new());
    assert_eq!(report.loaded, 0);
    assert_eq!(report.rejected.len(), 1);
    assert!(report.rejected[0].reason.contains("escapes"));
}
