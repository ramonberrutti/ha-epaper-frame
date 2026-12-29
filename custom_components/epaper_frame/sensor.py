"""What the frame is doing, and facts about its photo."""

from datetime import datetime
from typing import Any

from homeassistant.components.sensor import SensorDeviceClass, SensorEntity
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
    """Add the sensors."""
    coordinator = entry.runtime_data
    async_add_entities(
        [
            Status(coordinator, "status"),
            PhotoInfo(coordinator, "photo_info"),
            LastChanged(coordinator, "last_changed"),
        ]
    )


class Status(FrameEntity, SensorEntity):
    """Ready, Updating or Problem."""

    _attr_device_class = SensorDeviceClass.ENUM
    _attr_options = ["ready", "updating", "problem"]

    @property
    def native_value(self) -> str:
        """The state."""
        return self.coordinator.state

    @property
    def extra_state_attributes(self) -> dict[str, Any]:
        """Why there is a problem, or which files were skipped."""
        return {"detail": self.coordinator.detail}


class PhotoInfo(FrameEntity, SensorEntity):
    """The photo's title, with its author and licence as attributes."""

    @property
    def native_value(self) -> str | None:
        """The title. Home Assistant doesn't accept longer states."""
        shown = self.coordinator.shown
        return shown["title"][:255] if shown else None

    @property
    def extra_state_attributes(self) -> dict[str, Any]:
        """Who made the photo."""
        shown = self.coordinator.shown or {}
        return {"author": shown.get("author"), "licence": shown.get("licence")}


class LastChanged(FrameEntity, SensorEntity):
    """When the photo last changed."""

    _attr_device_class = SensorDeviceClass.TIMESTAMP

    @property
    def native_value(self) -> datetime | None:
        """The time."""
        return self.coordinator.last_changed
