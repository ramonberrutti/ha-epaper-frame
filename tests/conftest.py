"""Shared by the tests that need Home Assistant."""

import subprocess
from pathlib import Path

import pytest

from .simulator import Frame


@pytest.fixture(scope="session")
def frame_program() -> None:
    """Build the frame program once."""
    folder = Path(__file__).parent.parent / "frame"
    subprocess.run(["cargo", "build", "--quiet"], cwd=folder, check=True)


@pytest.fixture
def frame(frame_program, socket_enabled, tmp_path):
    """A new frame, already plugged in."""
    frame = Frame(tmp_path / "frame")
    frame.plug_in()
    yield frame
    frame.unplug()
