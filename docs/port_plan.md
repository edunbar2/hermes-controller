# Local Port Plan

The controller defaults to `127.0.0.1:18731` instead of `8080` to avoid common conflicts with development servers, proxies, web UIs, and appliance dashboards.

## Reserved local project range

Use `18700-18799` as the local NetOps/agent tooling port block. Keep these services bound to `127.0.0.1` unless they are protected by a reverse proxy, TLS, firewall rules, and authentication.

Suggested allocation:

| Range | Use |
|---|---|
| `18700-18709` | Reserved / shared utilities |
| `18710-18719` | NetOps Labs app/API/dashboard |
| `18720-18729` | Hermes or profile-management helpers |
| `18730-18739` | Agent Controller services |
| `18731` | Agent Controller API and command plane default |
| `18732` | Future Agent Controller metrics endpoint |
| `18733` | Future Agent Controller webhook/event ingress |
| `18740-18749` | Dashboards and local admin UIs |
| `18750-18769` | Lab/service simulators |
| `18770-18789` | Experimental services |
| `18790-18799` | Temporary/debug services |

## Configuration

Set the controller bind address in `agent-controller.toml`:

```toml
api_bind = "127.0.0.1:18731"
```

Override it temporarily with:

```bash
agent-controller --config /etc/agent-controller/config.toml service --bind 127.0.0.1:18731
```

## Collision checks

Before assigning a new local service port:

```bash
ss -ltnp | grep ':187'
```

Or check the controller default specifically:

```bash
ss -ltnp | grep ':18731'
```
