"""The Next photo button."""

from homeassistant.components.button import ButtonEntity
from homeassistant.core import HomeAssistant
from homeassistant.helpers.entity_platform import AddConfigEntryEntitiesCallback

from .coordinator import FrameConfigEntry
from .entity import FrameEntity

PARALLEL_UPDATES = 0


async def async_setup_entry(
    hass: HomeAssistant,
    entry: FrameConfigEntry,
    async_add_entities: AddConfigEntryEntitiesCallback,
) -> None:
    """Add the button."""
    async_add_entities([NextPhoto(entry.runtime_data, "next_photo")])


class NextPhoto(FrameEntity, ButtonEntity):
    """Changes the photo now."""

    async def async_press(self) -> None:
        """Show another photo."""
        await self.coordinator.async_next()
