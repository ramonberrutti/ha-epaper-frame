"""Chooses photos, sends them to the frame and follows what it shows."""

import asyncio
import logging
import shutil
from collections.abc import Iterable
from copy import deepcopy
from dataclasses import replace
from datetime import datetime, timedelta
from io import BytesIO
from pathlib import Path
from typing import Any

from homeassistant.config_entries import SOURCE_REAUTH, ConfigEntry
from homeassistant.core import HomeAssistant
from homeassistant.exceptions import HomeAssistantError
from homeassistant.helpers.storage import STORAGE_DIR, Store
from homeassistant.helpers.update_coordinator import DataUpdateCoordinator, UpdateFailed
from homeassistant.util import dt as dt_util
from homeassistant.util.file import write_utf8_file_atomic

from .api import FrameBusyError, FrameClient, FrameError, FrameRefusedError, FrameStatus
from .const import (
    CONF_ROTATE_180,
    CONF_SATURATION,
    DEFAULT_SATURATION,
    DOMAIN,
    SOURCE_SURPRISE,
)
from .picture import PhotoError, convert
from .sources import Photo
from .sources.family import FamilyPhotos

_LOGGER = logging.getLogger(__name__)

IDLE = timedelta(minutes=1)
DRAWING = timedelta(seconds=3)
# How often to send a picture that the frame fails to draw.
MAX_ATTEMPTS = 3
STORAGE_VERSION = 1

type FrameConfigEntry = ConfigEntry[FrameCoordinator]


class FrameCoordinator(DataUpdateCoordinator[FrameStatus]):
    """Looks after one frame."""

    config_entry: FrameConfigEntry

    def __init__(
        self, hass: HomeAssistant, entry: FrameConfigEntry, client: FrameClient
    ) -> None:
        """Prepare, without contacting the frame yet."""
        super().__init__(
            hass, _LOGGER, config_entry=entry, name=entry.title, update_interval=IDLE
        )
        self._client = client
        self._store: Store[dict[str, Any]] = _store(hass, entry)
        self._folder = _folder(hass, entry)
        media = hass.config.media_dirs
        media_folder = media.get("local") or next(
            iter(media.values()), hass.config.path("media")
        )
        self.sources = {
            source.key: source
            for source in (FamilyPhotos(Path(media_folder, "frame")),)
        }

        # Saved. `wanted` is the photo that should be on the frame, and `shown`
        # the one that the frame has confirmed.
        self._saved: dict[str, Any] = {}
        self._attempts = 0
        self._changing = asyncio.Lock()
        self._again = False
        self._problem: str | None = None
        self._notes: list[str] = []

    # What the entities show.

    @property
    def shown(self) -> dict[str, Any] | None:
        """The photo that is on the frame now."""
        return self._saved.get("shown")

    @property
    def last_changed(self) -> datetime | None:
        """When a different photo last appeared."""
        return dt_util.parse_datetime(self.shown["changed"]) if self.shown else None

    @property
    def last_drawn(self) -> datetime | None:
        """Like last_changed, but also counts the same photo in new colours."""
        return dt_util.parse_datetime(self.shown["drawn"]) if self.shown else None

    @property
    def source(self) -> str:
        """The chosen source."""
        source = self._saved.get("source")
        return source if source in self.sources else SOURCE_SURPRISE

    @property
    def busy(self) -> bool:
        """Whether a photo is being prepared or drawn."""
        return self._changing.locked() or self.data.state == "updating"

    @property
    def state(self) -> str:
        """ready, updating or problem."""
        if self.busy:
            return "updating"
        return "problem" if self._problem else self.data.state

    @property
    def detail(self) -> str | None:
        """An explanation for people."""
        return self._problem or self.data.detail or ". ".join(self._notes) or None

    async def async_jpeg(self) -> bytes | None:
        """The photo that is on the frame now."""
        if not self.shown:
            return None
        path = self._folder / f"{self.shown['crc']}.jpg"
        return await self.hass.async_add_executor_job(_read, path)

    # What people can ask for.

    async def async_set_source(self, source: str) -> None:
        """Use this source from the next change on."""
        self._saved["source"] = source
        await self._store.async_save(self._saved)
        self.async_update_listeners()

    async def async_next(self) -> None:
        """Show another photo. Extra requests while drawing count as one."""
        if self.busy:
            self._again = True
            return
        await self._async_change()

    async def async_show(self, name: str) -> None:
        """Show the named photo from the photo folder, until the next change."""
        photo = await self.hass.async_add_executor_job(
            self.sources[FamilyPhotos.key].find, name
        )
        if photo is None:
            raise HomeAssistantError(
                translation_domain=DOMAIN,
                translation_key="no_such_photo",
                translation_placeholders={"photo": name},
            )
        self._again = False
        await self._async_change(photo)

    # Choosing.

    async def _async_change(self, photo: Photo | None = None) -> None:
        """Prepare a photo and send it."""
        async with self._changing:
            self.async_update_listeners()
            try:
                await self._async_prepare(photo)
                self._problem = None
            except PhotoError as err:
                self._problem = str(err)
                raise HomeAssistantError(str(err)) from err
            finally:
                self.hass.loop.call_soon(self.async_update_listeners)
        await self.async_refresh()

    async def _async_prepare(self, photo: Photo | None) -> None:
        # The thread gets a copy, because the rest can change meanwhile.
        memories = deepcopy(self._saved.get("memories", {}))
        wanted = await self.hass.async_add_executor_job(self._prepare, memories, photo)
        self._saved |= {"memories": memories, "wanted": wanted}
        self._attempts = 0
        await self._store.async_save(self._saved)

    def _prepare(self, memories: dict[str, Any], asked: Photo | None) -> dict[str, Any]:
        """Convert the first usable photo. Runs in a background thread."""
        candidates = [asked] if asked else self._candidates(memories)
        problems = []
        options = self._options
        for photo in candidates:
            try:
                with photo.path.open("rb") as file:
                    picture = convert(
                        file,
                        saturation=options[CONF_SATURATION] / 100,
                        rotate_180=options[CONF_ROTATE_180],
                    )
            except (OSError, PhotoError) as err:
                problems.append(f"{photo.name}: {err}")
                continue
            break
        else:
            reason = ". ".join(problems + self._source_notes()) or "The folder is empty"
            raise PhotoError(f"No photo to show. {reason}")

        jpeg = BytesIO()
        picture.photo.save(jpeg, "JPEG", quality=90)
        # The first bytes hold the CRC. See "The picture format" in SPEC.md.
        crc = f"{int.from_bytes(picture.data[4:8], 'little'):08x}"
        self._folder.mkdir(exist_ok=True)
        self._write(f"{crc}.epf", picture.data)
        self._write(f"{crc}.jpg", jpeg.getvalue())

        self.sources[photo.source].chosen(
            memories.setdefault(photo.source, {}), photo, asked is not None
        )
        self._notes = problems + self._source_notes()
        return {
            "crc": crc,
            "source": photo.source,
            "name": photo.name,
            "title": photo.title,
            "author": photo.author,
            "licence": photo.licence,
            "options": options,
        }

    def _candidates(self, memories: dict[str, Any]) -> Iterable[Photo]:
        keys = [self.source] if self.source in self.sources else list(self.sources)
        for key in keys:
            yield from self.sources[key].candidates(memories.setdefault(key, {}))

    def _source_notes(self) -> list[str]:
        return [note for source in self.sources.values() for note in source.notes()]

    def _write(self, name: str, content: bytes) -> None:
        write_utf8_file_atomic(str(self._folder / name), content, True, "wb")

    @property
    def _options(self) -> dict[str, Any]:
        options = self.config_entry.options
        return {
            CONF_SATURATION: options.get(CONF_SATURATION, DEFAULT_SATURATION),
            CONF_ROTATE_180: options.get(CONF_ROTATE_180, False),
        }

    # Following the frame.

    async def _async_setup(self) -> None:
        self._saved = await self._store.async_load() or {}

    async def _async_update_data(self) -> FrameStatus:
        try:
            status = await self._async_sync(await self._client.status())
        except FrameRefusedError as err:
            # Keep trying, because the old pairing can come back by itself.
            self.config_entry.async_start_reauth(self.hass)
            self._attempts = 0
            raise UpdateFailed(str(err)) from err
        except FrameError as err:
            self._attempts = 0
            raise UpdateFailed(str(err)) from err
        for flow in self.config_entry.async_get_active_flows(
            self.hass, {SOURCE_REAUTH}
        ):
            self.hass.config_entries.flow.async_abort(flow["flow_id"])

        drawing = status.state == "updating"
        self.update_interval = DRAWING if drawing else IDLE
        if not drawing and not self._changing.locked():
            self._catch_up()
        return status

    async def _async_sync(self, status: FrameStatus) -> FrameStatus:
        """Compare the frame with the wanted photo, and send that if needed."""
        wanted = self._saved.get("wanted")
        if status.state == "updating" or not wanted:
            return status
        if status.crc == wanted["crc"]:
            self._attempts = 0
            await self._async_confirm(wanted)
            return status
        if self._attempts >= MAX_ATTEMPTS:
            detail = status.detail or "the photo doesn't appear"
            return replace(status, state="problem", detail=detail)
        picture = await self.hass.async_add_executor_job(
            _read, self._folder / f"{wanted['crc']}.epf"
        )
        if picture is None:
            del self._saved["wanted"]  # Lost, so choose another one.
            return status
        try:
            await self._client.show(picture)
            self._attempts += 1
        except FrameBusyError:
            pass
        return replace(status, state="updating", detail=None)

    async def _async_confirm(self, wanted: dict[str, Any]) -> None:
        """The photo is on the screen, so Home Assistant may show it."""
        old = self.shown
        if old and all(old[key] == value for key, value in wanted.items()):
            return
        now = dt_util.utcnow().isoformat()
        same = old and (old["source"], old["name"]) == (
            wanted["source"],
            wanted["name"],
        )
        self._saved["shown"] = wanted | {
            "drawn": now,
            "changed": old["changed"] if same else now,
        }
        await self._store.async_save(self._saved)
        # One that is being prepared isn't in `wanted` yet.
        if not self._changing.locked():
            await self.hass.async_add_executor_job(self._clean_up, wanted["crc"])

    def _clean_up(self, keep: str) -> None:
        for path in self._folder.iterdir():
            if path.stem != keep:
                path.unlink(missing_ok=True)

    def _catch_up(self) -> None:
        """Do what had to wait until the frame was ready."""
        wanted = self._saved.get("wanted")
        if self._again or not wanted:
            self._again = False
            work = self._async_try_change()
        elif wanted["options"] != self._options:
            photo = self.sources[wanted["source"]].find(wanted["name"])
            if photo is None:
                return
            work = self._async_try_change(photo)
        else:
            return
        self.config_entry.async_create_background_task(self.hass, work, "change photo")

    async def _async_try_change(self, photo: Photo | None = None) -> None:
        try:
            await self._async_change(photo)
        except HomeAssistantError as err:
            _LOGGER.debug("Cannot change the photo: %s", err)


def _store(hass: HomeAssistant, entry: ConfigEntry) -> Store[dict[str, Any]]:
    return Store(hass, STORAGE_VERSION, f"{DOMAIN}.{entry.entry_id}")


def _folder(hass: HomeAssistant, entry: ConfigEntry) -> Path:
    return Path(hass.config.path(STORAGE_DIR, f"{DOMAIN}.{entry.entry_id}.photos"))


def _read(path: Path) -> bytes | None:
    try:
        return path.read_bytes()
    except OSError:
        return None


async def async_forget(hass: HomeAssistant, entry: ConfigEntry) -> None:
    """Delete everything saved for a frame."""
    await _store(hass, entry).async_remove()
    await hass.async_add_executor_job(shutil.rmtree, _folder(hass, entry), True)
