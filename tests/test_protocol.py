"""Pairing, certificates and recovery, against the real frame program."""

import asyncio
import socket
import ssl
import threading
from dataclasses import replace

import pytest

from custom_components.epaper_frame.api import (
    FrameBusyError,
    FrameClient,
    FrameError,
    FrameRefusedError,
    PairingClient,
    WrongCodeError,
)
from custom_components.epaper_frame.const import CONF_CERTIFICATE, CONF_KEY
from custom_components.epaper_frame.pairing import CodeExchange, create_certificate
from custom_components.epaper_frame.picture import HEIGHT, WIDTH, encode

from .simulator import wrong

RED = encode(bytes([3]) * WIDTH * HEIGHT)
BLUE = encode(bytes([4]) * WIDTH * HEIGHT)


async def ready(client: FrameClient):
    """Wait until the frame has finished drawing."""
    for _ in range(200):
        status = await client.status()
        if status.state != "updating":
            return status
        await asyncio.sleep(0.02)
    raise AssertionError("still drawing")


async def pair(hass, frame) -> FrameClient:
    """Pair, and wait for the message that asks for a photo."""
    client = await FrameClient.from_entry(hass, await frame.pair(hass))
    await ready(client)
    return client


def crc(picture: bytes) -> str:
    return f"{int.from_bytes(picture[4:8], 'little'):08x}"


async def test_pair_and_draw(hass, frame):
    code = await frame.code()
    pairing = await PairingClient.connect(hass, frame.host, frame.port)
    assert pairing.info["paired"] is False
    assert (pairing.info["width"], pairing.info["height"]) == (WIDTH, HEIGHT)
    client = await FrameClient.from_entry(hass, await pairing.pair(code))
    assert (await client.info())["paired"] is True
    assert (await ready(client)).crc is None

    await client.show(RED)
    assert await ready(client) == replace(
        await client.status(), state="ready", crc=crc(RED), detail=None
    )
    assert frame.drawn[-1] == RED

    # The same picture isn't drawn again, also after a restart.
    await client.show(RED)
    await frame.drawn_count(3)
    await frame.restart()
    assert (await ready(client)).crc == crc(RED)
    await client.show(RED)
    await frame.drawn_count(3)


async def test_refuses_bad_pictures_and_requests(hass, frame):
    client = await pair(hass, frame)
    damaged = bytearray(RED)
    damaged[1000] ^= 1
    for picture in (bytes(damaged), RED[:-1], RED + b"\0", b""):
        with pytest.raises(FrameError) as error:
            await client.show(picture)
        assert type(error.value) is FrameError  # 400, not a refusal
    with pytest.raises(FrameRefusedError):
        await client.send_pairing("start", message=b"")
    await frame.drawn_count(2)


async def test_busy_while_drawing(hass, frame):
    client = await pair(hass, frame)
    await frame.restart(seconds=0.5)
    await ready(client)
    await client.show(RED)
    assert (await client.status()).state == "updating"
    with pytest.raises(FrameBusyError):
        await client.show(BLUE)
    await ready(client)
    await client.show(BLUE)
    assert (await ready(client)).crc == crc(BLUE)


async def test_failed_drawing_is_reported(hass, frame):
    client = await pair(hass, frame)
    (frame.screen / "fail").touch()
    await client.show(RED)
    status = await ready(client)
    assert (status.state, status.crc) == ("problem", None)
    assert status.detail == "simulated failure"
    (frame.screen / "fail").unlink()
    await client.show(RED)
    assert (await ready(client)).state == "ready"


async def test_five_wrong_codes_give_a_new_one(hass, frame):
    code = await frame.code()
    for _ in range(5):
        client = await PairingClient.connect(hass, frame.host, frame.port)
        with pytest.raises(WrongCodeError):
            await client.pair(wrong(code))
    new = await frame.code(other_than=code)
    client = await PairingClient.connect(hass, frame.host, frame.port)
    with pytest.raises(WrongCodeError):
        await client.pair(code)
    await client.pair(new)


async def test_right_code_after_a_wrong_one(hass, frame):
    code = await frame.code()
    client = await PairingClient.connect(hass, frame.host, frame.port)
    with pytest.raises(WrongCodeError):
        await client.pair(wrong(code))
    await client.pair(code)


async def test_swapped_certificates_are_refused(hass, frame):
    """Someone in the middle passes the messages on, with their own certificate."""
    code = await frame.code()
    client = await PairingClient.connect(hass, frame.host, frame.port)
    client._frame = create_certificate()[0]
    with pytest.raises(WrongCodeError):
        await client.pair(code)

    # The other direction: the proof covers a different certificate.
    client = await PairingClient.connect(hass, frame.host, frame.port)
    exchange = CodeExchange(code)
    answer = await client._client.send_pairing("start", message=exchange.message)
    exchange.finish(answer["message"])
    own, other = create_certificate()[0], create_certificate()[0]
    with pytest.raises(FrameRefusedError):
        await client._client.send_pairing(
            "finish", certificate=other, proof=exchange.proof(own, client._frame)
        )


async def test_one_attempt_at_a_time(hass, frame):
    await frame.restart(attempt=0.5)
    code = await frame.code()
    client = await PairingClient.connect(hass, frame.host, frame.port)
    await client._client.send_pairing("start", message=CodeExchange(code).message)
    with pytest.raises(FrameBusyError):
        await client.pair(code)
    await asyncio.sleep(0.6)
    await client.pair(code)


async def test_finish_needs_start(hass, frame):
    await frame.code()
    client = await PairingClient.connect(hass, frame.host, frame.port)
    with pytest.raises(FrameBusyError):
        await client._client.send_pairing("finish", certificate=b"", proof=b"")


async def test_unfinished_pairing_is_undone(hass, frame):
    """Home Assistant never got the frame's last answer."""
    await frame.restart(attempt=0.5)
    code = await frame.code()
    client = await PairingClient.connect(hass, frame.host, frame.port)
    exchange = CodeExchange(code)
    answer = await client._client.send_pairing("start", message=exchange.message)
    exchange.finish(answer["message"])
    own, _ = create_certificate()
    answer = await client._client.send_pairing(
        "finish", certificate=own, proof=exchange.proof(own, client._frame)
    )
    assert exchange.check(answer["proof"], own, client._frame)
    # Closed for everyone else meanwhile.
    with pytest.raises(FrameRefusedError):
        await PairingClient.connect(hass, frame.host, frame.port)
    await frame.code(other_than=code)
    await frame.pair(hass)


async def test_only_the_paired_home_assistant_gets_in(hass, frame):
    data = await frame.pair(hass)
    with pytest.raises(FrameRefusedError):  # no certificate
        await PairingClient.connect(hass, frame.host, frame.port)

    own, key = create_certificate()
    other = data | {CONF_CERTIFICATE: ssl.DER_cert_to_PEM_cert(own), CONF_KEY: key}
    client = await FrameClient.from_entry(hass, other)
    for request in (client.info(), client.status(), client.show(RED), client.unpair()):
        with pytest.raises(FrameRefusedError):
            await request
    await (await FrameClient.from_entry(hass, data)).status()


async def test_a_fake_frame_gets_nothing(hass, frame, tmp_path):
    data = await frame.pair(hass)
    frame.unplug()

    own, key = create_certificate()
    pem = tmp_path / "fake.pem"
    pem.write_text(ssl.DER_cert_to_PEM_cert(own) + key)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(pem)
    received = []

    def listen(server: socket.socket) -> None:
        plain, _ = server.accept()
        try:
            with context.wrap_socket(plain, server_side=True) as connection:
                received.append(connection.recv(1000))
        except OSError as err:
            received.append(err)

    client = await FrameClient.from_entry(hass, data)
    with socket.create_server((frame.host, frame.port)) as server:
        thread = threading.Thread(target=listen, args=(server,))
        thread.start()
        with pytest.raises(FrameRefusedError):
            await client.show(RED)
        await asyncio.to_thread(thread.join, 5)
    assert len(received) == 1
    assert not isinstance(received[0], bytes) or not received[0]


async def test_unreachable_is_not_refused(hass, frame):
    data = await frame.pair(hass)
    frame.unplug()
    client = await FrameClient.from_entry(hass, data)
    with pytest.raises(FrameError) as error:
        await client.status()
    assert type(error.value) is FrameError


async def test_unpairing_shows_a_code_and_changes_the_certificate(hass, frame):
    data = await frame.pair(hass)
    client = await FrameClient.from_entry(hass, data)
    await ready(client)
    await client.show(RED)
    await ready(client)
    await client.unpair()
    await frame.code()
    with pytest.raises(FrameRefusedError):
        await client.status()
    again = await frame.pair(hass)
    assert again["frame_certificate"] != data["frame_certificate"]


async def test_fifth_quick_start_opens_pairing_mode(hass, frame):
    old = await frame.pair(hass)
    client = await FrameClient.from_entry(hass, old)
    await ready(client)
    await client.show(RED)
    await ready(client)

    # The first start was the one that paired.
    for _ in range(3):
        await frame.restart()
        assert (await ready(client)).crc == crc(RED)
    await frame.drawn_count(3)
    await frame.restart(pairing_mode=1.5)
    code = await frame.code()
    with pytest.raises(FrameRefusedError):
        await client.status()

    # Nobody uses it, so the old pairing and photo come back.
    for _ in range(100):
        try:
            await ready(client)
            break
        except FrameRefusedError:
            await asyncio.sleep(0.05)
    assert (await ready(client)).crc == crc(RED)
    assert frame.drawn[-1] == RED

    # The count started again, and a new pairing replaces the old one.
    for _ in range(4):
        await frame.restart()
        await ready(client)
    await frame.restart(pairing_mode=60)
    assert await frame.code() != code
    new = await pair(hass, frame)
    # The last photo stays until the new Home Assistant sends one.
    assert (await ready(new)).crc == crc(RED)
    await new.show(BLUE)
    await ready(new)
    await frame.restart()
    await new.status()
    with pytest.raises(FrameRefusedError):
        await client.status()


async def test_a_long_start_resets_the_count(hass, frame):
    client = await pair(hass, frame)
    for _ in range(2):
        await frame.restart()
    await frame.restart(quick_start=0.2)  # the fourth
    await asyncio.sleep(1)
    for _ in range(4):
        await frame.restart(quick_start=60)
        await client.status()
    await frame.restart()
    with pytest.raises(FrameRefusedError):
        await client.status()


async def test_power_cut_while_drawing(hass, frame):
    client = await pair(hass, frame)
    await client.show(RED)
    await ready(client)
    await frame.restart(seconds=0.5)
    await client.show(BLUE)
    await asyncio.sleep(0.2)
    await frame.restart(seconds=0.05)  # unknown what the screen shows, so redraws
    assert (await ready(client)).crc == crc(RED)
    assert frame.drawn[-1] == RED


async def test_power_cut_after_pairing(hass, frame):
    """The code must not stay on the screen."""
    client = await pair(hass, frame)
    drawn = len(frame.drawn)
    await frame.restart()
    await ready(client)
    assert len(frame.drawn) == drawn + 1
    assert not (frame.screen / "code").exists()


async def test_a_slow_client_does_not_block_others(hass, frame):
    client = await pair(hass, frame)
    open_connections = [
        await asyncio.open_connection(frame.host, frame.port) for _ in range(5)
    ]
    await client.status()
    for _, writer in open_connections:
        writer.close()
