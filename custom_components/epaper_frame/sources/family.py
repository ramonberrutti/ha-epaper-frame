"""Photos that the owner uploads to the `frame` folder in Media."""

import random
from collections.abc import Iterator
from pathlib import Path, PurePosixPath
from typing import Any

from . import Photo

PHOTO_TYPES = {".jpg", ".jpeg", ".png", ".webp"}
HEIC_TYPES = {".heic", ".heif"}


class FamilyPhotos:
    """Reads the folder directly, and never changes it."""

    key = "family"

    def __init__(self, folder: Path) -> None:
        """Use this folder, which may not exist yet."""
        self._folder = folder

    def candidates(self, memory: dict[str, Any]) -> Iterator[Photo]:
        """New photos first. No photo repeats until all have been shown.

        `known` lists the photos that aren't new, and `shown` those already
        shown in this round, oldest first.
        """
        names = self._names(PHOTO_TYPES)
        known = memory.setdefault("known", names)
        shown = [name for name in memory.get("shown", []) if name in names]

        new = [name for name in names if name not in known]
        waiting = [name for name in names if name in known and name not in shown]
        random.shuffle(new)
        random.shuffle(waiting)
        # A new round. The photo on the screen comes last.
        again = shown[:-1]
        random.shuffle(again)
        for name in [*new, *waiting, *again, *shown[-1:]]:
            if photo := self.find(name):
                yield photo

    def chosen(self, memory: dict[str, Any], photo: Photo, by_name: bool) -> None:
        """Remember the photo, and forget deleted ones."""
        if "/" in photo.name:
            return  # From a subfolder, so not part of the rotation.
        names = self._names(PHOTO_TYPES)
        shown = [name for name in memory.get("shown", []) if name in names]
        if photo.name in shown and not by_name:
            shown = []  # A new round has started.
        memory["shown"] = [name for name in shown if name != photo.name] + [photo.name]
        known = [name for name in memory.get("known", names) if name in names]
        memory["known"] = sorted({*known, photo.name})

    def find(self, name: str) -> Photo | None:
        """The named photo, only if it is inside the folder."""
        relative = PurePosixPath(name)
        if not name or relative.is_absolute() or ".." in relative.parts or "\0" in name:
            return None
        # Follows links, so that one can't lead outside the folder.
        folder = self._folder.resolve()
        path = (folder / relative).resolve()
        if not path.is_relative_to(folder) or not path.is_file():
            return None
        return Photo(self.key, str(relative), path, title=relative.stem)

    def notes(self) -> list[str]:
        """Say which files were left out."""
        heic = len(self._names(HEIC_TYPES))
        return [f"{heic} HEIC photos were skipped"] if heic else []

    def _names(self, types: set[str]) -> list[str]:
        """Files directly in the folder. Those in subfolders are never included."""
        try:
            return sorted(
                path.name
                for path in self._folder.iterdir()
                if path.suffix.lower() in types
                and not path.name.startswith(".")
                and path.is_file()
            )
        except OSError:
            return []
