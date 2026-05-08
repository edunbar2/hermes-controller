use agent_controller::config::ControllerConfig;

#[test]
fn config_file_loads_db_path_and_api_bind() {
    std::env::remove_var("AGENT_CONTROLLER_DB");
    std::env::remove_var("AGENT_CONTROLLER_API_BIND");
    std::env::remove_var("AGENT_CONTROLLER_POLL_INTERVAL");
    std::env::remove_var("AGENT_CONTROLLER_HERMES_COMMAND");
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("agent-controller.toml");
    std::fs::write(
        &cfg_path,
        r#"
db_path = "state/controller.db"
api_bind = "127.0.0.1:9090"
poll_interval_seconds = 3
hermes_command = "/usr/local/bin/hermes"
"#,
    )
    .unwrap();

    let cfg = ControllerConfig::load(Some(&cfg_path)).unwrap();
    assert_eq!(cfg.api_bind, "127.0.0.1:9090");
    assert_eq!(cfg.poll_interval_seconds, 3);
    assert_eq!(cfg.hermes_command, "/usr/local/bin/hermes");
    assert_eq!(cfg.db_path, dir.path().join("state/controller.db"));
}
