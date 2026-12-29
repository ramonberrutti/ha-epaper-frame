"""Where the next photo comes from."""

from homeassistant.components.select import SelectEntity
from homeassistant.core import HomeAssistant
from homeassistant.helpers.entity_platform import AddConfigEntryEntitiesCallback

from .const import SOURCE_SURPRISE
from .coordinator import FrameConfigEntry, FrameCoordinator
from .entity import FrameEntity

PARALLEL_UPDATES = 0


async def async_setup_entry(
    hass: HomeAssistant,
    entry: FrameConfigEntry,
    async_add_entities: AddConfigEntryEntitiesCallback,
) -> None:
    """Add the select."""
    async_add_entities([Source(entry.runtime_data)])


class Source(FrameEntity, SelectEntity):
    """The photo source."""

    def __init__(self, coordinator: FrameCoordinator) -> None:
        """Offer every source."""
        super().__init__(coordinator, "source")
        self._attr_options = [SOURCE_SURPRISE, *coordinator.sources]

    @property
    def current_option(self) -> str:
        """The chosen source."""
        return self.coordinator.source

    async def async_select_option(self, option: str) -> None:
        """Use another source from the next change on."""
        await self.coordinator.async_set_source(option)
