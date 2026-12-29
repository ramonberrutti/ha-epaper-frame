"""The photo that is on the frame now."""

from datetime import datetime
from typing import Any

from homeassistant.components.image import ImageEntity
from homeassistant.core import HomeAssistant
from homeassistant.helpers.entity_platform import AddConfigEntryEntitiesCallback

from .coordinator import FrameConfigEntry, FrameCoordinator
from .entity import FrameEntity
from .photo import async_load

PARALLEL_UPDATES = 0


async def async_setup_entry(
    hass: HomeAssistant,
    entry: FrameConfigEntry,
    async_add_entities: AddConfigEntryEntitiesCallback,
) -> None:
    """Add the image."""
    async_add_entities([CurrentPhoto(entry.runtime_data)])


class CurrentPhoto(FrameEntity, ImageEntity):
    """Changes only after the frame confirms a photo."""

    _attr_content_type = "image/jpeg"

    def __init__(self, coordinator: FrameCoordinator) -> None:
        """Set up both parents."""
        FrameEntity.__init__(self, coordinator, "current_photo")
        ImageEntity.__init__(self, coordinator.hass)

    @property
    def image_last_updated(self) -> datetime | None:
        """Tells the dashboard when to load the photo again."""
        return self.coordinator.last_drawn

    async def async_image(self) -> bytes | None:
        """The photo as a JPEG."""
        return await self.coordinator.async_jpeg()

    async def async_show_photo(self, photo: str | dict[str, Any]) -> None:
        """Handle the show_photo action."""
        await self.coordinator.async_show(await async_load(self.hass, photo))
