//! Agent configuration integration.
use winc_config::Config;

#[test]
fn project_override_requires_explicit_approval() {
    let (user, errors) = Config::parse(
        r#"{"ai":{"model":"keep"},"agent":{"defaultProfile":"local","profiles":{"local":{"command":"portable"}}}}"#,
    );
    assert!(errors.is_empty(), "{errors:?}");
    let (project, errors) = Config::parse_at(
        "config.json".as_ref(),
        r#"{"agent":{"profiles":{"local":{"command":"project","args":["one two"],"env":{"MODE":"test"}}}}}"#,
        true,
    );
    assert!(errors.is_empty(), "{errors:?}");
    let project = project.unwrap();
    assert_eq!(user.agent_profile(None, false).unwrap().command, "portable");
    assert_eq!(
        user.agent_command(Some(&project), false).unwrap_err(),
        winc_config::AgentProfileError::ProjectApprovalRequired
    );
    let selected = user.agent_profile(Some(&project), true).unwrap();
    assert_eq!(selected.command, "project");
    assert_eq!(selected.args, ["one two"]);
    assert_eq!(selected.env["MODE"], "test");
    assert_eq!(user.ai_model.as_deref(), Some("keep"));
    assert_eq!(Config::parse(&project.to_json()).0, project);
}

#[test]
fn empty_window_offers_an_example_without_a_command() {
    assert_eq!(
        Config::default().agent_command(None, false).unwrap_err(),
        winc_config::AgentProfileError::Missing
    );
    let (example, errors) = Config::parse(Config::AGENT_EXAMPLE);
    assert!(errors.is_empty());
    assert_eq!(
        example.agent_command(None, false).unwrap().get_program(),
        "example-agent"
    );
}
