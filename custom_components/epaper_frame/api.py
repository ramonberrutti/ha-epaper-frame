"""Talks to the frame over HTTPS."""

import asyncio
import ssl
import tempfile
from base64 import b64decode, b64encode
from collections.abc import Mapping
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import aiohttp
from yarl import URL

from homeassistant.const import CONF_HOST, CONF_PORT
from homeassistant.core import HomeAssistant
from homeassistant.helpers.aiohttp_client import async_get_clientsession

from .const import CONF_CERTIFICATE, CONF_FRAME_CERTIFICATE, CONF_KEY
from .pairing import CodeExchange, create_certificate

TIMEOUT = aiohttp.ClientTimeout(total=30, connect=10)


class FrameError(Exception):
    """The frame can't be reached, or gave a strange answer."""


class FrameRefusedError(FrameError):
    """One side doesn't accept the other, so they need to be paired again."""


class FrameBusyError(FrameError):
    """The frame can't do this right now."""


class WrongCodeError(FrameError):
    """The code isn't the one on the screen."""


@dataclass(frozen=True, slots=True)
class FrameStatus:
    """What the frame says about itself."""

    state: str
    """ready, updating or problem."""
    crc: str | None
    """The picture on the screen."""
    detail: str | None = None


def _ssl_context(
    frame_certificate: str | None = None,
    certificate: str | None = None,
    key: str | None = None,
) -> ssl.SSLContext:
    """Accept only the frame's certificate, or any if it isn't known yet.

    Reads and writes files, so it needs a background thread.
    """
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.minimum_version = ssl.TLSVersion.TLSv1_3
    # The certificate is what identifies the frame, not its address.
    context.check_hostname = False
    if frame_certificate is None:
        context.verify_mode = ssl.CERT_NONE
    else:
        context.load_verify_locations(cadata=frame_certificate)
    if certificate and key:
        # Python can only load these from files. The folder is private.
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder, "client.pem")
            path.write_text(certificate + key)
            context.load_cert_chain(path)
    return context


class FrameClient:
    """Sends requests to one frame."""

    def __init__(
        self, hass: HomeAssistant, host: str, port: int, context: ssl.SSLContext
    ) -> None:
        """Use `connect` or `from_entry` instead."""
        self._session = async_get_clientsession(hass, verify_ssl=False)
        self._url = URL.build(scheme="https", host=host, port=port)
        self._context = context

    @classmethod
    async def from_entry(
        cls, hass: HomeAssistant, data: Mapping[str, Any]
    ) -> "FrameClient":
        """Connect to a paired frame, using what was saved when pairing."""
        context = await hass.async_add_executor_job(
            _ssl_context,
            data[CONF_FRAME_CERTIFICATE],
            data[CONF_CERTIFICATE],
            data[CONF_KEY],
        )
        return cls(hass, data[CONF_HOST], data[CONF_PORT], context)

    async def info(self) -> dict[str, Any]:
        """Describe the frame."""
        info = await self._request("GET", "info")
        if not isinstance(info.get("id"), str) or not isinstance(info.get("name"), str):
            raise FrameError("not an e-paper frame")
        if info.get("api") != 1:
            raise FrameError("the frame needs a newer version of this integration")
        return info

    async def status(self) -> FrameStatus:
        """What is on the screen."""
        status = await self._request("GET", "status")
        try:
            return FrameStatus(status["state"], status["crc"], status.get("detail"))
        except KeyError as err:
            raise FrameError("the frame sent an invalid status") from err

    async def show(self, picture: bytes) -> None:
        """Send a picture file. The frame draws it after answering."""
        await self._request("PUT", "image", data=picture)

    async def unpair(self) -> None:
        """Make the frame forget Home Assistant."""
        await self._request("DELETE", "pair")

    async def send_pairing(self, step: str, **values: bytes) -> dict[str, bytes]:
        """Send one pairing message. Its values travel as base64."""
        body = {name: b64encode(value).decode() for name, value in values.items()}
        answer = await self._request("POST", f"pair/{step}", json=body)
        try:
            return {name: b64decode(value) for name, value in answer.items()}
        except (TypeError, ValueError) as err:
            raise FrameError("the frame sent an invalid pairing message") from err

    async def _request(self, method: str, path: str, **body: Any) -> dict[str, Any]:
        try:
            async with self._session.request(
                method,
                self._url / path,
                ssl=self._context,
                timeout=TIMEOUT,
                allow_redirects=False,
                **body,
            ) as response:
                answer = await response.json()
        except (
            aiohttp.ClientConnectorSSLError,
            aiohttp.ClientConnectorCertificateError,
        ) as err:
            raise FrameRefusedError("another device answered") from err
        except (aiohttp.ClientError, TimeoutError, OSError, ValueError) as err:
            # With TLS 1.3, a refusal arrives only after the request is sent.
            if isinstance(err, ssl.SSLError) or isinstance(err.__cause__, ssl.SSLError):
                raise FrameRefusedError("the frame refused Home Assistant") from err
            raise FrameError(
                f"cannot reach the frame: {err or type(err).__name__}"
            ) from err
        if not isinstance(answer, dict):
            raise FrameError("the frame sent an invalid answer")
        if response.status == 200:
            return answer
        message = str(answer.get("error"))
        if response.status == 403:
            raise FrameRefusedError(message)
        if response.status == 409:
            raise FrameBusyError(message)
        raise FrameError(message)


async def _read_certificate(host: str, port: int) -> bytes:
    """The certificate that the frame uses now, in DER form."""
    loop = asyncio.get_running_loop()
    context = await loop.run_in_executor(None, _ssl_context)
    try:
        async with asyncio.timeout(10):
            _, writer = await asyncio.open_connection(host, port, ssl=context)
    except (TimeoutError, OSError) as err:
        raise FrameError(f"cannot reach the frame: {err}") from err
    try:
        return writer.get_extra_info("ssl_object").getpeercert(binary_form=True)
    finally:
        writer.close()


class PairingClient:
    """A frame that isn't paired yet. It keeps to one certificate throughout."""

    def __init__(
        self,
        hass: HomeAssistant,
        host: str,
        port: int,
        frame: bytes,
        client: FrameClient,
    ) -> None:
        """Use `connect` instead."""
        self._hass = hass
        self._address = {CONF_HOST: host, CONF_PORT: port}
        self._frame = frame
        self._client = client
        self.info: dict[str, Any] = {}

    @classmethod
    async def connect(
        cls, hass: HomeAssistant, host: str, port: int
    ) -> "PairingClient":
        """Raises FrameRefusedError if the frame isn't open for pairing."""
        frame = await _read_certificate(host, port)
        context = await hass.async_add_executor_job(
            _ssl_context, ssl.DER_cert_to_PEM_cert(frame)
        )
        client = cls(hass, host, port, frame, FrameClient(hass, host, port, context))
        client.info = await client._client.info()
        return client

    async def pair(self, code: str) -> dict[str, Any]:
        """Pair, and return the data to save."""
        run = self._hass.async_add_executor_job
        exchange = await run(CodeExchange, code)
        answer = await self._client.send_pairing("start", message=exchange.message)
        try:
            await run(exchange.finish, answer.get("message", b""))
        except ValueError as err:
            raise FrameError(str(err)) from err

        own, key = await run(create_certificate)
        try:
            answer = await self._client.send_pairing(
                "finish", certificate=own, proof=exchange.proof(own, self._frame)
            )
        except FrameRefusedError as err:
            raise WrongCodeError("wrong code") from err
        if not exchange.check(answer.get("proof", b""), own, self._frame):
            raise FrameRefusedError("the frame couldn't prove that it knows the code")

        data = self._address | {
            CONF_FRAME_CERTIFICATE: ssl.DER_cert_to_PEM_cert(self._frame),
            CONF_CERTIFICATE: ssl.DER_cert_to_PEM_cert(own),
            CONF_KEY: key,
        }
        # The frame keeps the pairing only once the new certificate is used.
        client = await FrameClient.from_entry(self._hass, data)
        await client.status()
        return data
