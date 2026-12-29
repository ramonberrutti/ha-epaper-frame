"""Shows photos on an e-paper frame. See SPEC.md for the design."""

import logging

import probatio

from homeassistant.components.image import DOMAIN as IMAGE_DOMAIN
from homeassistant.const import Platform
from homeassistant.core import HomeAssistant
from homeassistant.helpers import config_validation as cv, service
from homeassistant.helpers.typing import ConfigType

from .api import FrameClient, FrameError
from .const import DOMAIN
from .coordinator import FrameConfigEntry, FrameCoordinator, async_forget
from .photo import PHOTO_SCHEMA

_LOGGER = logging.getLogger(__name__)

CONFIG_SCHEMA = cv.config_entry_only_config_schema(DOMAIN)
PLATFORMS = [Platform.IMAGE, Platform.SENSOR]


async def async_setup(hass: HomeAssistant, config: ConfigType) -> bool:
    """Add the show_photo action."""
    service.async_register_platform_entity_service(
        hass,
        DOMAIN,
        "show_photo",
        entity_domain=IMAGE_DOMAIN,
        schema={probatio.Required("photo"): PHOTO_SCHEMA},
        func="async_show_photo",
    )
    return True


async def async_setup_entry(hass: HomeAssistant, entry: FrameConfigEntry) -> bool:
    """Start looking after a paired frame."""
    client = await FrameClient.from_entry(hass, entry.data)
    coordinator = FrameCoordinator(hass, entry, client)
    await coordinator.async_config_entry_first_refresh()
    entry.runtime_data = coordinator
    await hass.config_entries.async_forward_entry_setups(entry, PLATFORMS)
    return True


async def async_unload_entry(hass: HomeAssistant, entry: FrameConfigEntry) -> bool:
    """Stop, but stay paired."""
    return await hass.config_entries.async_unload_platforms(entry, PLATFORMS)


async def async_remove_entry(hass: HomeAssistant, entry: FrameConfigEntry) -> None:
    """Unpair the frame, which then shows a new code."""
    try:
        await (await FrameClient.from_entry(hass, entry.data)).unpair()
    except FrameError as err:
        _LOGGER.warning(
            "%s could not be told that it was removed (%s). To pair it again, plug it"
            " in five times in a row, as described in the documentation",
            entry.title,
            err,
        )
    await async_forget(hass, entry)
