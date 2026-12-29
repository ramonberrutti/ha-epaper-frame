"""Wi-Fi setup, with the real frame program and a simulated Wi-Fi."""

import asyncio
import re
import socket
import urllib.parse
import urllib.request

import pytest

from custom_components.epaper_frame.api import FrameClient, FrameError

HOME = "Home\tsecret-one"
NEW = "New <i>home</i>\tsecret-two"


class Wifi:
    """The networks nearby, and the page that a phone would open."""

    def __init__(self, folder):
        self.folder = folder
        folder.mkdir()
        with socket.socket() as free:
            free.bind(("127.0.0.1", 0))
            self.address = f"127.0.0.1:{free.getsockname()[1]}"
        self.url = f"http://{self.address}/"

    @property
    def saved(self):
        return (self.folder / "saved").read_text()

    def set(self, *air, saved=None):
        (self.folder / "air").write_text("".join(f"{line}\n" for line in air))
        if saved is not None:
            (self.folder / "saved").write_text(saved)

    async def open(self, path="", **form):
        def request():
            data = urllib.parse.urlencode(form).encode() if form else None
            with urllib.request.urlopen(self.url + path, data, timeout=5) as answer:
                return answer.read().decode()

        return await asyncio.to_thread(request)

    async def page(self, containing="<form"):
        """Wait for the page, which goes away while the frame tries a Wi-Fi."""
        for _ in range(200):
            try:
                if containing in (page := await self.open()):
                    return page
            except OSError:
                pass
            await asyncio.sleep(0.05)
        raise AssertionError("no page")

    async def closed(self):
        for _ in range(200):
            try:
                await self.open()
            except OSError:
                return
            await asyncio.sleep(0.05)
        raise AssertionError("the page is still open")


@pytest.fixture
def wifi(tmp_path):
    return Wifi(tmp_path / "wifi")


async def restart(frame, wifi, **settings):
    """Plug the frame in again, with short waits."""
    await frame.restart(
        wifi=wifi.folder,
        page=wifi.address,
        **{"wifi_wait": 0.3, "wifi_setup": 60, "quick_start": 0.1} | settings,
    )


async def appears(path):
    for _ in range(200):
        if path.exists():
            return path.read_text()
        await asyncio.sleep(0.05)
    raise AssertionError(f"no {path.name}")


async def paired_with_photo(hass, frame, example):
    client = await FrameClient.from_entry(hass, await frame.pair(hass))
    await client.info()
    for _ in range(100):
        if (await client.status()).state == "ready":
            break
        await asyncio.sleep(0.05)
    count = len(frame.drawn)
    await client.show(example)
    await frame.drawn_count(count + 1)
    return client


@pytest.fixture
def example(request):
    return (request.path.parent / "examples/test-pattern.epf").read_bytes()


async def test_working_wifi_changes_nothing(hass, frame, wifi, example):
    await paired_with_photo(hass, frame, example)
    drawn = len(frame.drawn)
    wifi.set(HOME, saved=HOME)
    await restart(frame, wifi)
    await asyncio.sleep(0.8)
    await frame.drawn_count(drawn)
    # Losing it later, or restarting only the program, changes nothing either.
    wifi.set(NEW)
    await asyncio.sleep(0.8)
    await frame.drawn_count(drawn)


async def test_slow_router(hass, frame, wifi, example):
    await paired_with_photo(hass, frame, example)
    drawn = len(frame.drawn)
    wifi.set(saved=HOME)
    await restart(frame, wifi, wifi_wait=3)
    await asyncio.sleep(1)
    wifi.set(HOME)
    await asyncio.sleep(3)
    await frame.drawn_count(drawn)


async def test_unused_setup_goes_back(hass, frame, wifi, example):
    client = await paired_with_photo(hass, frame, example)
    drawn = len(frame.drawn)
    wifi.set(NEW, saved=HOME)
    await restart(frame, wifi, wifi_setup=1.5)
    await appears(frame.screen / "wifi")
    with pytest.raises(FrameError):
        await client.show(example)
    await wifi.closed()
    await frame.drawn_count(drawn + 2)
    assert frame.drawn[-1] == example
    assert not (frame.screen / "wifi").exists()
    assert wifi.saved == HOME
    assert (await client.status()).state == "ready"


async def test_new_wifi_keeps_the_pairing(hass, frame, wifi, example):
    client = await paired_with_photo(hass, frame, example)
    wifi.set(NEW, "Cafe\t", saved=HOME)
    await restart(frame, wifi)
    network, password = (await appears(frame.screen / "wifi")).split("\n")
    assert re.fullmatch("FRAME-[0-9A-F]{4}", network)
    assert re.fullmatch("[0-9]{8}", password)

    page = await wifi.page()
    assert "New &lt;i&gt;home&lt;/i&gt;" in page
    assert "<i>" not in page
    # What phones ask to see whether they have internet leads to the page.
    assert "<form" in await wifi.open("generate_204")

    name = "=New <i>home</i>"
    assert "8 to 63" in await wifi.open(network=name, password="short")

    # A wrong password keeps the old Wi-Fi, and the page asks again.
    assert "Connecting" in await wifi.open(network=name, password="wrong-one")
    assert "t connect to New &lt;i&gt;" in await wifi.page("role=")
    assert wifi.saved == HOME

    assert "Connecting" in await wifi.open(network=name, password="secret-two")
    await wifi.closed()
    for _ in range(100):
        if frame.drawn[-1] == example:
            break
        await asyncio.sleep(0.05)
    assert frame.drawn[-1] == example
    assert wifi.saved == NEW
    await asyncio.sleep(0.2)
    assert (await client.status()).state == "ready"


async def test_new_frame_waits_for_a_wifi(hass, frame, wifi):
    """Without a saved Wi-Fi, setup starts at once and doesn't end."""
    wifi.set("Hidden\tsecret-three", saved="")
    await restart(frame, wifi, wifi_wait=60, wifi_setup=0.1)
    await appears(frame.screen / "wifi")
    await asyncio.sleep(1)
    await wifi.page()
    await wifi.open(network="", other="Hidden", password="secret-three")
    await wifi.closed()
    # Then it can be paired.
    await frame.pair(hass)


async def test_pairing_mode_follows_setup(hass, frame, wifi, example):
    client = await paired_with_photo(hass, frame, example)
    wifi.set(NEW, saved=HOME)
    for _ in range(4):
        await restart(frame, wifi, quick_start=60)
    await wifi.page()
    await wifi.open(network="=New <i>home</i>", password="secret-two")
    await wifi.closed()
    await frame.pair(hass)
    with pytest.raises(FrameError):
        await client.status()


async def test_pairing_mode_without_wifi(hass, frame, wifi, example):
    """The old pairing comes back if nobody uses the setup."""
    client = await paired_with_photo(hass, frame, example)
    wifi.set(NEW, saved=HOME)
    for _ in range(4):
        await restart(frame, wifi, quick_start=60)
    await restart(frame, wifi, quick_start=60, wifi_setup=1)
    await appears(frame.screen / "wifi")
    await wifi.closed()
    for _ in range(100):
        if frame.drawn[-1] == example:
            break
        await asyncio.sleep(0.05)
    await asyncio.sleep(0.2)
    assert (await client.status()).state == "ready"
