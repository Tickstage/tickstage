"""Tickstage 本机个人资源缓存。预览只调用 Cache().run("resolve", sounds)。"""
from .cache import Cache
from .official import ResourceError

__all__ = ["Cache", "ResourceError"]
