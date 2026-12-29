"""Sends photos to the frame and follows what it shows."""

import asyncio
import logging
import shutil
from dataclasses import replace
from datetime import datetime, timedelta
from io import BytesIO
from pathlib import Path
from typing import Any
from zlib import crc32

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
)
from .photo import Photo
from .picture import PhotoError, convert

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

        # Saved. `wanted` is the photo that should be on the frame, and `shown`
        # the one that the frame has confirmed.
        self._saved: dict[str, Any] = {}
        self._attempts = 0
        self._changing = asyncio.Lock()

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
    def busy(self) -> bool:
        """Whether a photo is being prepared or drawn."""
        return self._changing.locked() or self.data.state == "updating"

    @property
    def state(self) -> str:
        """ready, updating or problem."""
        return "updating" if self.busy else self.data.state

    @property
    def detail(self) -> str | None:
        """An explanation for people."""
        return self.data.detail

    async def async_jpeg(self) -> bytes | None:
        """The photo that is on the frame now."""
        if not self.shown:
            return None
        path = self._folder / f"{self.shown['crc']}.jpg"
        return await self.hass.async_add_executor_job(_read, path)

    # Showing a photo.

    async def async_show(self, photo: Photo) -> None:
        """Convert a photo and send it. The newest request wins."""
        async with self._changing:
            self.async_update_listeners()
            try:
                wanted = await self.hass.async_add_executor_job(self._prepare, photo)
                self._saved["wanted"] = wanted
                self._attempts = 0
                await self._store.async_save(self._saved)
            except PhotoError as err:
                raise HomeAssistantError(f"{photo.title}: {err}") from err
            finally:
                self.hass.loop.call_soon(self.async_update_listeners)
        await self.async_refresh()

    def _prepare(self, photo: Photo) -> dict[str, Any]:
        """Convert the photo and save it. Runs in a background thread."""
        options = self._options
        picture = convert(
            BytesIO(photo.content),
            saturation=options[CONF_SATURATION] / 100,
            rotate_180=options[CONF_ROTATE_180],
        )
        jpeg = BytesIO()
        picture.photo.save(jpeg, "JPEG", quality=90)
        # The first bytes hold the CRC. See "The picture format" in SPEC.md.
        crc = f"{int.from_bytes(picture.data[4:8], 'little'):08x}"
        self._folder.mkdir(exist_ok=True)
        self._write(f"{crc}.epf", picture.data)
        self._write(f"{crc}.jpg", jpeg.getvalue())
        # Kept to convert it again if the options change.
        self._write(f"{crc}.original", photo.content)
        return {
            "crc": crc,
            "photo": photo.reference,
            "content": f"{crc32(photo.content):08x}",
            "title": photo.title,
            "options": options,
        }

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
            self._apply_options()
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
            del self._saved["wanted"]  # Lost, so leave the frame as it is.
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
        if old and all(old.get(key) == value for key, value in wanted.items()):
            return
        now = dt_util.utcnow().isoformat()
        same = old and old.get("content") == wanted.get("content")
        self._saved["shown"] = wanted | {
            "drawn": now,
            "changed": old["changed"] if same else now,
        }
        await self._store.async_save(self._saved)
        # A photo that is being prepared isn't in `wanted` yet.
        if not self._changing.locked():
            async with self._changing:
                keep = {wanted["crc"], self._saved.get("wanted", wanted)["crc"]}
                await self.hass.async_add_executor_job(self._clean_up, keep)

    def _clean_up(self, keep: set[str]) -> None:
        for path in self._folder.iterdir():
            if path.stem not in keep:
                path.unlink(missing_ok=True)

    def _apply_options(self) -> None:
        """Convert the photo again if the options have changed."""
        wanted = self._saved.get("wanted")
        if wanted and wanted["options"] != self._options:
            self.config_entry.async_create_background_task(
                self.hass, self._async_convert_again(wanted), "convert photo again"
            )

    async def _async_convert_again(self, wanted: dict[str, Any]) -> None:
        content = await self.hass.async_add_executor_job(
            _read, self._folder / f"{wanted['crc']}.original"
        )
        if content is None or self._saved.get("wanted") is not wanted:
            return
        try:
            await self.async_show(Photo(wanted["photo"], wanted["title"], content))
        except HomeAssistantError as err:
            _LOGGER.warning("Cannot apply the new options: %s", err)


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
