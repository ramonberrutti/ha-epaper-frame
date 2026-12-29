"""Runs the real frame program with a simulated screen."""

import asyncio
import os
import socket
import subprocess
from pathlib import Path

from homeassistant.core import HomeAssistant

from custom_components.epaper_frame.api import PairingClient

PROGRAM = Path(__file__).parent.parent / "frame/target/debug/epaper-frame"


class Frame:
    """One frame that can be plugged in and out."""

    def __init__(self, folder: Path) -> None:
        self.screen = folder / "screen"
        self.state = folder / "state"
        self.screen.mkdir(parents=True)
        self.host = "127.0.0.1"
        with socket.socket() as free:
            free.bind((self.host, 0))
            self.port = free.getsockname()[1]
        self.settings: dict[str, str] = {}
        self._process: subprocess.Popen | None = None

    def plug_in(self, **settings: object) -> None:
        """Settings: seconds, quick_start, pairing_mode, attempt, wifi, page,
        wifi_wait, wifi_setup.
        """
        self.settings |= {f"SIMULATE_{k.upper()}": str(v) for k, v in settings.items()}
        self._process = subprocess.Popen(
            [PROGRAM, "simulate", self.screen],
            env=os.environ
            | {
                "PORT": str(self.port),
                "STATE_DIRECTORY": str(self.state),
                "SIMULATE_SECONDS": "0.05",
                "SIMULATE_SILENT": "1",
            }
            | self.settings,
        )

    def unplug(self) -> None:
        if self._process:
            self._process.kill()
            self._process.wait()
            self._process = None

    async def restart(self, **settings: object) -> None:
        self.unplug()
        self.plug_in(**settings)
        await self.answers()

    async def answers(self) -> None:
        async def try_once() -> bool:
            try:
                _, writer = await asyncio.open_connection(self.host, self.port)
            except OSError:
                return False
            writer.close()
            return True

        for _ in range(200):
            if await try_once():
                return
            await asyncio.sleep(0.02)
        raise AssertionError("the frame doesn't answer")

    @property
    def drawn(self) -> list[bytes]:
        """Every picture drawn so far."""
        return [path.read_bytes() for path in sorted(self.screen.glob("*.epf"))]

    async def code(self, other_than: str | None = None) -> str:
        """Wait for a code on the screen."""
        for _ in range(300):
            try:
                code = (self.screen / "code").read_text()
            except FileNotFoundError:
                code = other_than
            if code != other_than:
                await asyncio.sleep(0.05)  # until the frame knows it is drawn
                return code
            await asyncio.sleep(0.02)
        raise AssertionError("no code on the screen")

    async def drawn_count(self, count: int) -> None:
        """Wait for this many pictures, and check that no more follow."""
        for _ in range(300):
            if len(self.drawn) >= count:
                break
            await asyncio.sleep(0.02)
        await asyncio.sleep(0.2)
        assert len(self.drawn) == count

    async def pair(self, hass: HomeAssistant) -> dict:
        """Pair without the config flow."""
        code = await self.code()
        client = await PairingClient.connect(hass, self.host, self.port)
        return await client.pair(code)


def wrong(code: str) -> str:
    """Six other digits."""
    return f"{(int(code) + 1) % 1_000_000:06}"
