"""Controller configuration constants.

This module extracts the root-path resolution that previously lived in
hermes_constants, so the controller repo is fully self-contained.
"""

from __future__ import annotations

import os
from pathlib import Path


def get_controller_root() -> Path:
    """Return the controller root directory.

    Respects the HERMES_CONTROLLER_ROOT env var; falls back to `~/.hermes`.
    """
    override = os.environ.get("HERMES_CONTROLLER_ROOT", "").strip()
    if override:
        return Path(override)
    return Path.home() / ".hermes"
