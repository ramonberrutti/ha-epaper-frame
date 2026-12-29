"""The whole integration in Home Assistant, with the real frame program."""

import asyncio
import io
import time
from ipaddress import ip_address
from unittest.mock import AsyncMock, MagicMock, patch

import pytest
from homeassistant.config_entries import (
    SOURCE_REAUTH,
    SOURCE_RECONFIGURE,
    SOURCE_USER,
    SOURCE_ZEROCONF,
)
from homeassistant.exceptions import HomeAssistantError
from homeassistant.helpers import device_registry as dr
from homeassistant.helpers import entity_registry as er
from homeassistant.helpers.service_info.zeroconf import ZeroconfServiceInfo
from PIL import Image
from pytest_homeassistant_custom_component.common import MockConfigEntry

from custom_components.epaper_frame.const import DOMAIN

from .simulator import wrong

COLOURS = {"red": (205, 36, 37), "blue": (30, 29, 174), "green": (29, 173, 35)}


@pytest.fixture(autouse=True)
def setup(enable_custom_integrations, mock_async_zeroconf):
    """Allow this integration, without real discovery."""


@pytest.fixture
def photos(hass, tmp_path):
    """The Media folder with one photo of each colour."""
    folder = tmp_path / "media"
    folder.mkdir()
    for name in COLOURS:
        add_photo(folder, name)
    hass.config.config_dir = str(tmp_path / "config")
    (tmp_path / "config/.storage").mkdir(parents=True)
    hass.config.media_dirs = {"local": str(folder)}
    hass.config.allowlist_external_dirs = {str(folder)}
    return folder


def add_photo(folder, name, colour=None):
    image = Image.new("RGB", (800, 480), colour or COLOURS[name.split("/")[-1]])
    image.save(folder / f"{name}.png")


def announcement(frame, info, pairing="1", port=None):
    return ZeroconfServiceInfo(
        ip_address=ip_address(frame.host),
        ip_addresses=[ip_address(frame.host)],
        port=port or frame.port,
        hostname="epaper-frame.local.",
        type="_epaper-frame._tcp.local.",
        name="x._epaper-frame._tcp.local.",
        properties={"id": info, "name": "Photo frame TEST", "pairing": pairing},
    )


def frame_id(frame):
    return (frame.state / "id").read_text()


async def discover(hass, frame, **options):
    return await hass.config_entries.flow.async_init(
        DOMAIN,
        context={"source": SOURCE_ZEROCONF},
        data=announcement(frame, frame_id(frame), **options),
    )


async def add(hass, frame) -> MockConfigEntry:
    """Pair through the config flow."""
    code = await frame.code()
    flow = await discover(hass, frame)
    done = await hass.config_entries.flow.async_configure(
        flow["flow_id"], {"code": f"{code[:3]} {code[3:]}"}
    )
    assert done["type"] == "create_entry", done
    await hass.async_block_till_done()
    return done["result"]


async def settle(hass, entry):
    """Poll as Home Assistant would, only faster, until nothing changes."""
    for _ in range(300):
        await asyncio.sleep(0.02)
        coordinator = entry.runtime_data
        await coordinator.async_refresh()
        await hass.async_block_till_done(wait_background_tasks=True)
        wanted = coordinator._saved.get("wanted")
        shown = coordinator.shown
        if not coordinator.last_update_success:
            continue
        if not coordinator.busy and wanted and shown and wanted["crc"] == shown["crc"]:
            return
    raise AssertionError(f"not settled: {coordinator.state} {coordinator.detail}")


def repair_flows(hass, entry):
    return list(entry.async_get_active_flows(hass, {SOURCE_REAUTH}))


def state(hass, entity):
    return hass.states.get(entity.format("photo_frame_test"))


async def show(hass, photo):
    await hass.services.async_call(
        DOMAIN,
        "show_photo",
        {"entity_id": "image.photo_frame_test_current_photo", "photo": photo},
        blocking=True,
    )


async def start(hass, frame, photos):
    """Pair, and show the first photo."""
    entry = await add(hass, frame)
    await show(hass, str(photos / "red.png"))
    await settle(hass, entry)
    # The code, the message that asks for a photo, and the photo. The photo
    # replaces the message if that is still waiting to be drawn.
    assert len(frame.drawn) in (2, 3)
    return entry


async def test_pair_and_first_photo(hass, frame, photos, hass_client):
    entry = await add(hass, frame)
    await frame.drawn_count(2)
    assert not (frame.screen / "code").exists()
    await entry.runtime_data.async_refresh()
    await hass.async_block_till_done()
    assert state(hass, "sensor.{}_status").state == "ready"
    assert state(hass, "sensor.{}_photo_info").state == "unknown"

    await show(hass, str(photos / "red.png"))
    await settle(hass, entry)
    await frame.drawn_count(3)
    assert state(hass, "sensor.{}_photo_info").state == "red"
    assert state(hass, "sensor.{}_status").state == "ready"
    assert state(hass, "sensor.{}_last_changed").state not in ("unknown", "unavailable")
    entities = er.async_entries_for_config_entry(er.async_get(hass), entry.entry_id)
    assert len(entities) == 4
    assert len(dr.async_get(hass).devices) == 1

    # The dashboard gets the same photo as the frame, but in full colour.
    picture = state(hass, "image.{}_current_photo").attributes["entity_picture"]
    response = await (await hass_client()).get(picture)
    assert response.status == 200
    image = Image.open(io.BytesIO(await response.read()))
    assert image.size == (800, 480)
    difference = [
        a - b for a, b in zip(image.getpixel((9, 9)), COLOURS["red"], strict=True)
    ]
    assert max(map(abs, difference)) < 5


async def test_ways_to_give_a_photo(hass, frame, photos):
    entry = await start(hass, frame, photos)
    (photos / "special").mkdir()
    add_photo(photos, "special/rain", COLOURS["blue"])
    rain = "media-source://media_source/local/special/rain.png"
    picked = {
        "media_content_id": "media-source://media_source/local/green.png",
        "media_content_type": "image/png",
        "metadata": {"title": "The garden", "children_media_class": None},
    }
    own = "media-source://image/image.photo_frame_test_current_photo"
    for photo, title, reference in (
        (rain, "rain", rain),
        (picked, "The garden", picked["media_content_id"]),
        (str(photos / "blue.png"), "blue", str(photos / "blue.png")),
        # Raw data from an image entity.
        (own, "Photo frame TEST Current photo", own),
    ):
        await show(hass, photo)
        await settle(hass, entry)
        info = state(hass, "sensor.{}_photo_info")
        assert (info.state, info.attributes["photo"]) == (title, reference)


async def test_photo_from_a_camera(hass, frame, photos):
    entry = await start(hass, frame, photos)
    with pytest.raises(HomeAssistantError):
        await show(hass, "media-source://camera/camera.door")
    hass.config.components.add("camera")
    hass.states.async_set("camera.door", "idle", {"friendly_name": "Front door"})
    module = MagicMock()
    module.async_get_image = AsyncMock(
        return_value=MagicMock(content=(photos / "blue.png").read_bytes())
    )
    with (
        patch.dict("sys.modules", {"homeassistant.components.camera": module}),
        patch("homeassistant.components.camera", module, create=True),
    ):
        await show(hass, "media-source://camera/camera.door")
    module.async_get_image.assert_awaited_once_with(hass, "camera.door")
    await settle(hass, entry)
    assert state(hass, "sensor.{}_photo_info").state == "Front door"


async def test_refused_photos_keep_the_old_one(hass, frame, photos, tmp_path):
    entry = await start(hass, frame, photos)
    drawn = len(frame.drawn)
    (tmp_path / "secret.png").write_bytes((photos / "blue.png").read_bytes())
    (photos / "link.png").symlink_to(tmp_path / "secret.png")
    (photos / "bad.jpg").write_bytes(b"not a photo")
    (photos / "huge.png").write_bytes(bytes(50_000_001))
    for photo, reason in (
        (str(tmp_path / "secret.png"), "path_not_allowed"),
        (str(photos / "../secret.png"), "path_not_allowed"),
        (str(photos / "link.png"), "path_not_allowed"),
        ("red.png", "path_not_allowed"),
        (str(photos / "missing.png"), "cannot_read"),
        (str(photos), "cannot_read"),
        (str(photos / "huge.png"), "too_large"),
        ("media-source://media_source/local/missing.png", "cannot_read"),
        ("media-source://media_source/local/../secret.png", None),
        ("media-source://image/image.missing", None),
        (str(photos / "bad.jpg"), None),
    ):
        with pytest.raises(HomeAssistantError) as error:
            await show(hass, photo)
        if reason:
            assert error.value.translation_key == reason, photo
    await settle(hass, entry)
    assert state(hass, "sensor.{}_photo_info").state == "red"
    assert state(hass, "sensor.{}_status").state == "ready"
    await frame.drawn_count(drawn)


async def test_newest_request_wins(hass, frame, photos):
    entry = await start(hass, frame, photos)
    drawn = len(frame.drawn)
    await frame.restart(seconds=0.5)
    await show(hass, str(photos / "blue.png"))
    assert state(hass, "sensor.{}_status").state == "updating"
    await show(hass, str(photos / "red.png"))
    await show(hass, str(photos / "green.png"))
    await settle(hass, entry)
    assert state(hass, "sensor.{}_photo_info").state == "green"
    await frame.drawn_count(drawn + 2)


async def test_the_same_photo_is_not_redrawn(hass, frame, photos):
    entry = await start(hass, frame, photos)
    drawn = len(frame.drawn)
    changed = state(hass, "sensor.{}_last_changed").state
    await show(hass, str(photos / "red.png"))
    await settle(hass, entry)
    assert state(hass, "sensor.{}_last_changed").state == changed
    await frame.drawn_count(drawn)


async def test_upgrade_from_photo_sources(hass, frame, photos):
    """Version 0.2 chose the photos itself, and saved other details."""
    entry = await start(hass, frame, photos)
    drawn = len(frame.drawn)
    coordinator = entry.runtime_data
    for key in ("wanted", "shown"):
        photo = coordinator._saved[key]
        del photo["photo"], photo["content"]
        photo |= {"source": "family", "name": "red.png", "author": None}
    coordinator._saved |= {"source": "family", "memories": {}}
    await coordinator._store.async_save(coordinator._saved)
    for file in coordinator._folder.glob("*.original"):
        file.unlink()
    assert await hass.config_entries.async_reload(entry.entry_id)
    hass.config_entries.async_update_entry(entry, options={"rotate_180": True})
    await settle(hass, entry)
    assert state(hass, "sensor.{}_photo_info").state == "red"
    await frame.drawn_count(drawn)
    await show(hass, str(photos / "blue.png"))
    await settle(hass, entry)
    assert state(hass, "sensor.{}_photo_info").state == "blue"


async def test_frame_away_and_back(hass, frame, photos):
    entry = await start(hass, frame, photos)
    drawn = len(frame.drawn)
    frame.unplug()
    await entry.runtime_data.async_refresh()
    await hass.async_block_till_done()
    assert state(hass, "sensor.{}_status").state == "unavailable"
    assert not repair_flows(hass, entry)
    frame.plug_in()
    await frame.answers()
    await settle(hass, entry)
    assert state(hass, "sensor.{}_status").state == "ready"
    await frame.drawn_count(drawn)


async def test_confirmation_while_preparing_the_next(hass, frame, photos):
    entry = await start(hass, frame, photos)
    coordinator = entry.runtime_data
    prepare = coordinator._prepare
    first = coordinator.shown["crc"]

    def slowly(*args):
        time.sleep(0.5)
        return prepare(*args)

    await show(hass, str(photos / "blue.png"))
    second = coordinator._saved["wanted"]["crc"]
    await asyncio.sleep(0.2)
    with patch.object(coordinator, "_prepare", slowly):
        change = hass.async_create_task(show(hass, str(photos / "green.png")))
        await asyncio.sleep(0.1)
        await coordinator._async_sync(await coordinator._client.status())
        assert coordinator.shown["crc"] == second != first
        await change
    assert coordinator.shown["crc"] == second


async def test_restart_keeps_the_photo(hass, frame, photos):
    entry = await start(hass, frame, photos)
    drawn = len(frame.drawn)
    before = state(hass, "sensor.{}_last_changed").state
    assert await hass.config_entries.async_reload(entry.entry_id)
    await settle(hass, entry)
    assert state(hass, "sensor.{}_last_changed").state == before
    await frame.drawn_count(drawn)


async def test_missed_picture_is_sent_later(hass, frame, photos):
    """The frame goes away just after Home Assistant chose a photo."""
    entry = await start(hass, frame, photos)
    drawn = len(frame.drawn)
    frame.unplug()
    await show(hass, str(photos / "blue.png"))
    await hass.async_block_till_done()
    frame.plug_in()
    await frame.answers()
    await settle(hass, entry)
    assert state(hass, "sensor.{}_photo_info").state == "blue"
    await frame.drawn_count(drawn + 1)


async def test_failed_drawing_is_tried_three_times(hass, frame, photos):
    entry = await start(hass, frame, photos)
    (frame.screen / "fail").touch()
    await show(hass, str(photos / "blue.png"))
    for _ in range(12):
        await asyncio.sleep(0.1)
        await entry.runtime_data.async_refresh()
    await hass.async_block_till_done()
    assert entry.runtime_data._attempts == 3
    status = state(hass, "sensor.{}_status")
    assert (status.state, status.attributes["detail"]) == (
        "problem",
        "simulated failure",
    )
    (frame.screen / "fail").unlink()
    await show(hass, str(photos / "blue.png"))
    await settle(hass, entry)
    assert state(hass, "sensor.{}_status").state == "ready"


async def test_options_redraw_the_photo(hass, frame, photos):
    add_photo(photos, "half", (0, 0, 0))
    image = Image.new("RGB", (800, 480), COLOURS["red"])
    image.paste(COLOURS["blue"], (0, 240, 800, 480))
    image.save(photos / "half.png")
    entry = await start(hass, frame, photos)
    await show(hass, str(photos / "half.png"))
    await settle(hass, entry)
    changed = state(hass, "sensor.{}_last_changed").state
    drawn = state(hass, "image.{}_current_photo").state
    upright = frame.drawn[-1]

    flow = await hass.config_entries.options.async_init(entry.entry_id)
    await hass.config_entries.options.async_configure(
        flow["flow_id"], {"saturation": 50, "rotate_180": True}
    )
    await hass.async_block_till_done()
    await settle(hass, entry)
    turned = frame.drawn[-1]
    assert turned[8:] == bytes(b >> 4 | (b & 15) << 4 for b in reversed(upright[8:]))
    assert state(hass, "sensor.{}_last_changed").state == changed
    assert state(hass, "image.{}_current_photo").state != drawn


async def test_removing_unpairs(hass, frame, photos, tmp_path):
    entry = await start(hass, frame, photos)
    await hass.config_entries.async_remove(entry.entry_id)
    await frame.code()
    assert not list((tmp_path / "config/.storage").glob("epaper_frame*"))
    await add(hass, frame)


async def test_adding_by_address(hass, frame, photos):
    code = await frame.code()
    flow = await hass.config_entries.flow.async_init(
        DOMAIN, context={"source": SOURCE_USER}
    )
    flow = await hass.config_entries.flow.async_configure(
        flow["flow_id"], {"host": frame.host, "port": 1}
    )
    assert flow["errors"] == {"base": "cannot_connect"}
    flow = await hass.config_entries.flow.async_configure(
        flow["flow_id"], {"host": frame.host, "port": frame.port}
    )
    assert flow["step_id"] == "pair"
    for bad in ("12345", "abcdef", wrong(code)):
        flow = await hass.config_entries.flow.async_configure(
            flow["flow_id"], {"code": bad}
        )
        assert flow["errors"] == {"base": "wrong_code"}
    done = await hass.config_entries.flow.async_configure(
        flow["flow_id"], {"code": code}
    )
    assert done["type"] == "create_entry"
    await hass.async_block_till_done()


async def test_discovery_of_a_frame_paired_elsewhere(hass, frame, photos):
    await frame.pair(hass)
    flow = await discover(hass, frame, pairing="0")
    assert (flow["type"], flow["reason"]) == ("abort", "not_pairing")
    flow = await hass.config_entries.flow.async_init(
        DOMAIN,
        context={"source": SOURCE_USER},
        data={"host": frame.host, "port": frame.port},
    )
    assert flow["errors"] == {"base": "not_pairing"}


async def test_new_address(hass, frame, photos):
    entry = await start(hass, frame, photos)
    frame.unplug()
    old, frame.port = frame.port, frame.port + 1
    frame.plug_in()
    await frame.answers()
    flow = await discover(hass, frame, pairing="0")
    assert flow["reason"] == "already_configured"
    await hass.async_block_till_done()
    assert entry.data["port"] == frame.port != old
    await settle(hass, entry)

    # By hand.
    flow = await hass.config_entries.flow.async_init(
        DOMAIN, context={"source": SOURCE_RECONFIGURE, "entry_id": entry.entry_id}
    )
    bad = await hass.config_entries.flow.async_configure(
        flow["flow_id"], {"host": frame.host, "port": 1}
    )
    assert bad["errors"] == {"base": "cannot_connect"}
    done = await hass.config_entries.flow.async_configure(
        flow["flow_id"], {"host": frame.host, "port": frame.port}
    )
    assert done["reason"] == "reconfigure_successful"
    await hass.async_block_till_done()


async def test_pairing_mode_asks_again_and_recovers(hass, frame, photos):
    entry = await start(hass, frame, photos)
    for _ in range(3):
        await frame.restart()
    await frame.restart(pairing_mode=1)
    code = await frame.code()
    await entry.runtime_data.async_refresh()
    await hass.async_block_till_done()
    assert len(repair_flows(hass, entry)) == 1
    assert state(hass, "sensor.{}_status").state == "unavailable"

    # Unused: everything comes back without anybody doing anything.
    await settle(hass, entry)
    assert not repair_flows(hass, entry)
    assert state(hass, "sensor.{}_status").state == "ready"

    # Used: the same frame is paired again.
    for _ in range(4):
        await frame.restart()
    await frame.restart(pairing_mode=60)
    assert await frame.code() != code
    await entry.runtime_data.async_refresh()
    await hass.async_block_till_done()
    [flow] = repair_flows(hass, entry)
    done = await hass.config_entries.flow.async_configure(
        flow["flow_id"], {"code": await frame.code()}
    )
    assert done["reason"] == "reauth_successful"
    await hass.async_block_till_done()
    await settle(hass, entry)
    assert state(hass, "sensor.{}_status").state == "ready"
