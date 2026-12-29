"""Where photos come from. Each source is a separate module.

A source is a class with a `key`, and these methods, which run in a background
thread:

- `candidates(memory)` yields photos in the order to try them. `memory` is the
  source's own dictionary, saved between restarts.
- `chosen(memory, photo, by_name)` notes that a photo is going to be shown.
- `find(name)` returns the photo with that name, or None.
- `notes()` returns anything the owner should know, such as skipped files.
"""

from dataclasses import dataclass
from pathlib import Path


@dataclass(frozen=True, slots=True)
class Photo:
    """One photo that could be shown."""

    source: str
    name: str
    """Identifies the photo within its source."""
    path: Path
    title: str
    author: str | None = None
    licence: str | None = None
