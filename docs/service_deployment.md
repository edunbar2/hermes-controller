# Service Deployment

`1.0.0-rc8` uses a config-first service model. The systemd unit points to `/etc/agent-controller/config.toml` instead of hard-coding `--db`, `--bind`, and `--interval` in the service file.

## Install binary and config

```bash
sudo useradd --system --home /var/lib/agent-controller --shell /usr/sbin/nologin agent-controller || true
sudo mkdir -p /opt/agent-controller /etc/agent-controller /var/lib/agent-controller
sudo cp target/release/agent-controller /opt/agent-controller/agent-controller
sudo cp config/agent-controller.example.toml /etc/agent-controller/config.toml
sudo chown -R agent-controller:agent-controller /var/lib/agent-controller
sudo nano /etc/agent-controller/config.toml
```

Make sure `db_path`, `default_project_root`, `run_root`, and `hermes_command` match the host. If Hermes is installed in a user-local cargo/bin path, use an absolute `hermes_command`.

## Install service

```bash
sudo cp deploy/agent-controller.service /etc/systemd/system/agent-controller.service
sudo systemctl daemon-reload
sudo systemctl enable --now agent-controller.service
journalctl -u agent-controller.service -f
```

## Manual service run

```bash
/opt/agent-controller/agent-controller --config /etc/agent-controller/config.toml service
```

## API-only unit

`deploy/agent-controller-api.service` starts only the dashboard/control API. Use it only if another process runs `agent-controller run`.
