"""The automation in the README."""

from pathlib import Path

import yaml
from homeassistant.setup import async_setup_component

from .test_integration import photos, settle, setup, start, state  # noqa: F401


async def test_random_photo(hass, frame, photos):  # noqa: F811
    text = (Path(__file__).parent.parent / "README.md").read_text()
    blocks = [part.split("```")[0] for part in text.split("```yaml\n")[1:]]
    [block] = [block for block in blocks if "file_list" in block]
    block = block.replace("1a2b", "test")
    [sensor] = [yaml.safe_load(b) for b in blocks if "platform: folder" in b]
    sensor["sensor"][0] |= {"folder": str(photos), "filter": "*.png"}

    assert await async_setup_component(hass, "sensor", sensor)
    await hass.async_block_till_done()
    entry = await start(hass, frame, photos)
    name = f"sensor.{photos.name}"
    block = block.replace("sensor.frame'", f"{name}'")
    automation = yaml.safe_load(block) | {"id": "random"}
    assert await async_setup_component(hass, "automation", {"automation": automation})
    await hass.async_block_till_done()
    before = state(hass, "sensor.{}_photo_info").state
    for _ in range(4):
        await hass.services.async_call(
            "automation",
            "trigger",
            {"entity_id": "automation.photo_frame_random_photo"},
            blocking=True,
        )
        await settle(hass, entry)
        after = state(hass, "sensor.{}_photo_info").state
        assert after != before
        before = after
    await hass.services.async_call(
        "automation",
        "turn_off",
        {"entity_id": "automation.photo_frame_random_photo"},
        blocking=True,
    )
