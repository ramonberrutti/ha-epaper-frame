"""Reads the photo that somebody asked for."""

from dataclasses import dataclass
from pathlib import Path
from typing import Any

import probatio

from homeassistant.components import image, media_source
from homeassistant.core import HomeAssistant
from homeassistant.exceptions import HomeAssistantError
from homeassistant.helpers import config_validation as cv

from .const import DOMAIN

MAX_BYTES = 50_000_000

# What the media picker returns, or the same reference or a path as text.
PHOTO_SCHEMA = probatio.Any(
    cv.string,
    probatio.Schema(
        {probatio.Required("media_content_id"): cv.string},
        extra=probatio.ALLOW_EXTRA,
    ),
)


@dataclass(frozen=True, slots=True)
class Photo:
    """A photo that hasn't been converted yet."""

    reference: str
    title: str
    content: bytes


async def async_load(hass: HomeAssistant, asked: str | dict[str, Any]) -> Photo:
    """Read a photo from an image or camera entity, a media source or a file."""
    metadata: Any = None
    if isinstance(asked, dict):
        metadata = asked.get("metadata")
        asked = asked["media_content_id"]
    title = metadata.get("title") if isinstance(metadata, dict) else None

    for domain in ("image", "camera"):
        prefix = f"{media_source.URI_SCHEME}{domain}/"
        if asked.startswith(prefix):
            entity_id = asked.removeprefix(prefix)
            content = await _async_from_entity(hass, domain, entity_id)
            state = hass.states.get(entity_id)
            return Photo(asked, title or (state.name if state else entity_id), content)

    if media_source.is_media_source_id(asked):
        media = await media_source.async_resolve_media(hass, asked, None)
        if media.path is None:
            raise _error("not_a_file", asked)
        path = media.path
    else:
        path = Path(asked)
        # Home Assistant's own rule: its media folders, `www`, and any others
        # that the owner has listed in allowlist_external_dirs.
        if not path.is_absolute() or not await hass.async_add_executor_job(
            hass.config.is_allowed_path, asked
        ):
            raise _error("path_not_allowed", asked)
    try:
        content = await hass.async_add_executor_job(_read, path)
    except (OSError, ValueError) as err:
        raise _error("cannot_read", asked) from err
    if len(content) > MAX_BYTES:
        raise _error("too_large", asked)
    return Photo(asked, title or path.stem, content)


async def _async_from_entity(hass: HomeAssistant, domain: str, entity_id: str) -> bytes:
    if domain == "image":
        return (await image.async_get_image(hass, entity_id)).content
    if domain not in hass.config.components:
        raise _error("cannot_read", entity_id)
    # Only here, because few people who have a frame need the camera integration.
    from homeassistant.components import camera  # noqa: PLC0415

    return (await camera.async_get_image(hass, entity_id)).content


def _read(path: Path) -> bytes:
    with path.open("rb") as file:
        return file.read(MAX_BYTES + 1)


def _error(key: str, photo: str) -> HomeAssistantError:
    return HomeAssistantError(
        translation_domain=DOMAIN,
        translation_key=key,
        translation_placeholders={"photo": photo},
    )
