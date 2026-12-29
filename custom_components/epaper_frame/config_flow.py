"""Finding and pairing a frame."""

import logging
from collections.abc import Mapping
from typing import Any

import probatio

from homeassistant.config_entries import (
    SOURCE_REAUTH,
    ConfigEntry,
    ConfigFlow,
    ConfigFlowResult,
    OptionsFlow,
    OptionsFlowWithReload,
)
from homeassistant.const import CONF_CODE, CONF_HOST, CONF_MODEL, CONF_PORT
from homeassistant.core import callback
from homeassistant.helpers import config_validation as cv, selector
from homeassistant.helpers.service_info.zeroconf import ZeroconfServiceInfo

from .api import (
    FrameBusyError,
    FrameClient,
    FrameError,
    FrameRefusedError,
    PairingClient,
    WrongCodeError,
)
from .const import (
    CONF_ROTATE_180,
    CONF_SATURATION,
    DEFAULT_PORT,
    DEFAULT_SATURATION,
    DOMAIN,
)

_LOGGER = logging.getLogger(__name__)

CODE_SCHEMA = probatio.Schema({probatio.Required(CONF_CODE): cv.string})
OPTIONS_SCHEMA = probatio.Schema(
    {
        probatio.Required(
            CONF_SATURATION, default=DEFAULT_SATURATION
        ): selector.NumberSelector(
            selector.NumberSelectorConfig(
                min=0, max=100, step=1, unit_of_measurement="%"
            )
        ),
        probatio.Required(CONF_ROTATE_180, default=False): selector.BooleanSelector(),
    }
)


def _address_schema(
    host: str | None = None, port: int = DEFAULT_PORT
) -> probatio.Schema:
    host_field = (
        probatio.Required(CONF_HOST, default=host)
        if host
        else probatio.Required(CONF_HOST)
    )
    return probatio.Schema(
        {host_field: cv.string, probatio.Required(CONF_PORT, default=port): cv.port}
    )


class FrameConfigFlow(ConfigFlow, domain=DOMAIN):
    """Pairs a frame that was discovered, or whose address was typed."""

    VERSION = 1

    _host: str
    _port: int
    _name: str

    @staticmethod
    @callback
    def async_get_options_flow(config_entry: ConfigEntry) -> OptionsFlow:
        """Settings for preparing photos."""
        return FrameOptionsFlow()

    async def async_step_zeroconf(
        self, discovery_info: ZeroconfServiceInfo
    ) -> ConfigFlowResult:
        """A frame announced itself."""
        frame_id = discovery_info.properties.get("id")
        if not frame_id or discovery_info.port is None:
            return self.async_abort(reason="cannot_connect")
        self._host, self._port = discovery_info.host, discovery_info.port
        await self.async_set_unique_id(frame_id)
        self._abort_if_unique_id_configured(
            updates={CONF_HOST: self._host, CONF_PORT: self._port}
        )
        if discovery_info.properties.get("pairing") != "1":
            return self.async_abort(reason="not_pairing")
        self._name = discovery_info.properties.get("name") or "Photo frame"
        return await self.async_step_pair()

    async def async_step_user(
        self, user_input: dict[str, Any] | None = None
    ) -> ConfigFlowResult:
        """Ask for the address."""
        errors = {}
        if user_input is not None:
            self._host = user_input[CONF_HOST].strip()
            self._port = user_input[CONF_PORT]
            try:
                frame = await PairingClient.connect(self.hass, self._host, self._port)
            except FrameError as err:
                errors["base"] = _error(err)
            else:
                # Discovery may have found the same frame.
                await self.async_set_unique_id(
                    frame.info["id"], raise_on_progress=False
                )
                self._abort_if_unique_id_configured()
                self._name = frame.info["name"]
                return await self.async_step_pair()
        return self.async_show_form(
            step_id="user",
            data_schema=self.add_suggested_values_to_schema(
                _address_schema(), user_input
            ),
            errors=errors,
        )

    async def async_step_pair(
        self, user_input: dict[str, Any] | None = None
    ) -> ConfigFlowResult:
        """Ask for the code on the screen."""
        errors = {}
        if user_input is not None:
            code = "".join(user_input[CONF_CODE].split())
            try:
                if len(code) != 6 or not (code.isascii() and code.isdigit()):
                    raise WrongCodeError("not six digits")
                frame = await PairingClient.connect(self.hass, self._host, self._port)
                if frame.info["id"] != self.unique_id:
                    return self.async_abort(reason="wrong_frame")
                data = await frame.pair(code)
            except FrameError as err:
                _LOGGER.debug("Pairing failed: %s", err)
                errors["base"] = _error(err)
            else:
                data[CONF_MODEL] = str(frame.info.get("model"))
                if self.source == SOURCE_REAUTH:
                    return self.async_update_reload_and_abort(
                        self._get_reauth_entry(), data=data
                    )
                self._abort_if_unique_id_configured()
                return self.async_create_entry(title=self._name, data=data)

        placeholders = {"name": self._name}
        self.context["title_placeholders"] = placeholders
        return self.async_show_form(
            step_id="pair",
            data_schema=CODE_SCHEMA,
            description_placeholders=placeholders,
            errors=errors,
        )

    async def async_step_reauth(
        self, entry_data: Mapping[str, Any]
    ) -> ConfigFlowResult:
        """The frame no longer accepts Home Assistant."""
        self._name = self._get_reauth_entry().title
        return await self.async_step_reauth_confirm()

    async def async_step_reauth_confirm(
        self, user_input: dict[str, Any] | None = None
    ) -> ConfigFlowResult:
        """Pair again, at the address that discovery knows now."""
        entry = self._get_reauth_entry()
        self._host, self._port = entry.data[CONF_HOST], entry.data[CONF_PORT]
        return await self.async_step_pair(user_input)

    async def async_step_reconfigure(
        self, user_input: dict[str, Any] | None = None
    ) -> ConfigFlowResult:
        """Change the address by hand, for networks where discovery doesn't work."""
        entry = self._get_reconfigure_entry()
        errors = {}
        if user_input is not None:
            data = {**entry.data, **user_input}
            try:
                info = await (await FrameClient.from_entry(self.hass, data)).info()
            except FrameError as err:
                errors["base"] = _error(err)
            else:
                if info["id"] != entry.unique_id:
                    return self.async_abort(reason="wrong_frame")
                return self.async_update_reload_and_abort(entry, data=data)
        return self.async_show_form(
            step_id="reconfigure",
            data_schema=_address_schema(entry.data[CONF_HOST], entry.data[CONF_PORT]),
            errors=errors,
        )


def _error(err: FrameError) -> str:
    match err:
        case WrongCodeError():
            return "wrong_code"
        case FrameRefusedError():
            return "not_pairing"
        case FrameBusyError():
            return "busy"
    return "cannot_connect"


class FrameOptionsFlow(OptionsFlowWithReload):
    """Settings for preparing photos."""

    async def async_step_init(
        self, user_input: dict[str, Any] | None = None
    ) -> ConfigFlowResult:
        """Show the settings. The current photo is redrawn after a change."""
        if user_input is not None:
            return self.async_create_entry(data=user_input)
        return self.async_show_form(
            step_id="init",
            data_schema=self.add_suggested_values_to_schema(
                OPTIONS_SCHEMA, self.config_entry.options
            ),
        )
