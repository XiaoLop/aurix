"""Runtime for AURIX Python command plugins."""
from types import MappingProxyType

_settings = MappingProxyType({})


def _configure(values):
    global _settings
    _settings = MappingProxyType({
        key: tuple(value) if isinstance(value, list) else value
        for key, value in values.items()
    })


def get_settings():
    """Read this worker's immutable plugin settings."""
    return _settings


def get_setting(key, default=None):
    return _settings.get(key, default)
