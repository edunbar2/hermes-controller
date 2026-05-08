# Configuration

The controller is config-first as of `1.0.0-rc8`. This prevents service installs from depending on the current working directory or a relative `controller.db` path.

## Precedence

```text
built-in defaults < config file < environment variables < CLI flags
```

## Discovery

If `--config` is not provided, the controller checks:

1. `AGENT_CONTROLLER_CONFIG`
2. `./agent-controller.toml`
3. `./config/agent-controller.toml`
4. `/etc/agent-controller/config.toml`

## Example

See `config/agent-controller.example.toml`.

```toml
db_path = "/var/lib/agent-controller/controller.db"
api_bind = "127.0.0.1:18731"
poll_interval_seconds = 10
controller_id = "agent-controller-host"
log_level = "info"
hermes_command = "hermes"
default_project_root = "/srv/netops-share/projects"
run_root = "/var/lib/agent-controller/runs"
```

Relative paths in the config file are resolved relative to the config file location.

## Environment overrides

- `AGENT_CONTROLLER_CONFIG`
- `AGENT_CONTROLLER_DB`
- `AGENT_CONTROLLER_API_BIND`
- `AGENT_CONTROLLER_POLL_INTERVAL`
- `AGENT_CONTROLLER_ID`
- `AGENT_CONTROLLER_LOG_LEVEL`
- `AGENT_CONTROLLER_HERMES_COMMAND`
- `AGENT_CONTROLLER_PROJECT_ROOT`
- `AGENT_CONTROLLER_RUN_ROOT`

## CLI overrides

`--db` overrides `db_path`. `service --bind`, `serve-api --bind`, and `run --interval` override their matching config values.

## Production layout

Recommended layout:

```text
/opt/agent-controller/agent-controller
/opt/agent-controller/README.md
/etc/agent-controller/config.toml
/var/lib/agent-controller/controller.db
/var/lib/agent-controller/runs/
```

Install example:

```bash
sudo useradd --system --home /var/lib/agent-controller --shell /usr/sbin/nologin agent-controller
sudo mkdir -p /opt/agent-controller /etc/agent-controller /var/lib/agent-controller
sudo cp target/release/agent-controller /opt/agent-controller/agent-controller
sudo cp config/agent-controller.example.toml /etc/agent-controller/config.toml
sudo chown -R agent-controller:agent-controller /var/lib/agent-controller
```


## Port planning

The default API bind is `127.0.0.1:18731`. The recommended local project port block is `18700-18799`; see `docs/port_plan.md`.
