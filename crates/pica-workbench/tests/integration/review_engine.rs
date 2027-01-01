//! Integration tests for `pica_workbench::review_engine`.

use pica_workbench::tasks::TaskActor;
use pica_workbench::{AgentAttribution, AgentSourceKind};

#[test]
fn agent_attribution_normalizes_known_and_custom_clients() {
    let known = [
        ("claude-code", "claude-code", "Claude Code"),
        ("CLAUDECODE", "claude-code", "Claude Code"),
        ("codex", "codex", "Codex"),
        ("CODEX_SANDBOX", "codex", "Codex"),
        ("cursor", "cursor", "Cursor"),
        ("CURSOR_TRACE_ID", "cursor", "Cursor"),
        ("gemini-cli", "gemini-cli", "Gemini CLI"),
        ("GEMINI_CLI", "gemini-cli", "Gemini CLI"),
        ("opencode", "opencode", "OpenCode"),
        ("OPENCODE", "opencode", "OpenCode"),
        ("aider", "aider", "Aider"),
        ("AIDER_MODEL", "aider", "Aider"),
    ];
    for (raw, expected_id, expected_label) in known {
        let attr = AgentAttribution::from_client(raw);
        assert_eq!(
            (attr.id.as_str(), attr.display_name.as_str()),
            (expected_id, expected_label)
        );
        assert_eq!(attr.source_kind, AgentSourceKind::ExplicitClient);
        let actor: TaskActor = attr.clone().into();
        assert_eq!(actor, TaskActor::Agent(Some(expected_label.to_owned())));
        assert_eq!(attr.to_task_actor(), actor);
    }

    let custom = AgentAttribution::from_client("  My\tCustom\nBot  ");
    assert_eq!(
        (custom.id.as_str(), custom.display_name.as_str()),
        ("my-custom-bot", "My Custom Bot")
    );
    assert_eq!(custom.source_kind, AgentSourceKind::ExplicitClient);
    assert_eq!(
        custom.to_task_actor(),
        TaskActor::Agent(Some("My Custom Bot".to_owned()))
    );

    let from_env =
        AgentAttribution::resolve_with_env(None, |k| (k == "CLAUDECODE").then(|| "1".to_owned()))
            .expect("env");
    assert_eq!(
        (from_env.display_name.as_str(), from_env.source_kind),
        ("Claude Code", AgentSourceKind::Environment)
    );

    let from_explicit = AgentAttribution::resolve_with_env(Some("codex"), |_| Some("1".to_owned()))
        .expect("explicit");
    assert_eq!(
        (
            from_explicit.display_name.as_str(),
            from_explicit.source_kind
        ),
        ("Codex", AgentSourceKind::ExplicitClient)
    );
}
