"""Official HTTPS metadata and payload checks. No automatic redirects, cookies or auth."""
import hashlib
import http.client
import json
import re
import ssl
from urllib.parse import urljoin, urlsplit

VERSION = "1.21.11"
META = "piston-meta.mojang.com"
DATA = "piston-data.mojang.com"
OBJECTS = "resources.download.minecraft.net"
MANIFEST = f"https://{META}/mc/game/version_manifest_v2.json"
MIB = 1024 * 1024


class ResourceError(Exception):
    def __init__(self, code, message):
        super().__init__(message)
        self.code = code


def require(condition, message, code="invalid_metadata"):
    if not condition:
        raise ResourceError(code, message)


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def json_object(data):
    value = json.loads(data)
    require(isinstance(value, dict), "需要 JSON 对象")
    return value


def digest(value):
    require(isinstance(value, str) and re.fullmatch("[0-9a-f]{40}", value), "非法 SHA-1")
    return value


def size(value, cap):
    require(type(value) is int and 0 < value <= cap, "非法资源大小")
    return value


def check_url(url, host):
    # Match the authority as written, including any userinfo/port. No parameters.
    require(host in (META, DATA, OBJECTS) and isinstance(url, str)
            and re.fullmatch(r"https://" + re.escape(host) + r"/[a-zA-Z0-9._/-]+", url)
            and all(p not in ("", ".", "..") for p in urlsplit(url).path.split("/")[1:]),
            "拒绝非指定官方 HTTPS 地址", "source_denied")


def request(url, limit):
    parts = urlsplit(url)
    conn = http.client.HTTPSConnection(parts.hostname, timeout=25, context=ssl.create_default_context())
    try:
        conn.request("GET", parts.path, headers={"User-Agent": "Tickstage-local-resources/1"})
        response = conn.getresponse()
        if response.status != 200:
            return response.status, response.getheader("Location"), b""
        length = response.getheader("Content-Length")
        if length is not None:
            require(length.isdigit() and int(length) <= limit, "响应长度超限", "integrity")
        data = response.read(limit + 1)
        require(length is None or int(length) == len(data), "响应截断", "integrity")
        return 200, None, data
    finally:
        conn.close()


def fetch(transport, url, host, limit, expected=None):
    """For version JSON only a hash is published. Root manifest trust is HTTPS."""
    for _ in range(4):
        check_url(url, host)
        status, location, body = transport(url, limit)
        if status in (301, 302, 303, 307, 308):
            require(location and re.fullmatch(r"[a-zA-Z0-9.:/_-]+", location),
                    "非法跳转", "source_denied")
            url = urljoin(url, location)
            continue
        if status in (401, 403, 407):
            raise ResourceError("authorization_required", "需通过获准的官方渠道取得访问权限")
        require(status == 200, f"官方来源响应 HTTP {status}", "network")
        require(0 < len(body) <= limit, "响应大小错误", "integrity")
        if expected:
            require(hashlib.sha1(body).hexdigest() == expected, "SHA-1 校验失败", "integrity")
        return body
    raise ResourceError("source_denied", "跳转次数超限")


def descriptor(entry, host, cap):
    require(isinstance(entry, dict), "非法下载记录")
    h = digest(entry.get("sha1"))
    url = entry.get("url")
    check_url(url, host)
    if host == DATA:
        require(url == f"https://{DATA}/v1/objects/{h}/client.jar", "客户端地址不匹配")
    else:
        index = entry.get("id")
        require(isinstance(index, str) and re.fullmatch("[0-9]{1,6}", index), "索引版本错误")
        require(url == f"https://{META}/v1/packages/{h}/{index}.json", "索引地址不匹配")
    return dict(sha1=h, size=size(entry.get("size"), cap), url=url)


def metadata(transport):
    manifest = fetch(transport, MANIFEST, META, 8 * MIB)
    releases = json_object(manifest).get("versions")
    require(isinstance(releases, list), "版本清单错误")
    rows = [r for r in releases if isinstance(r, dict) and r.get("id") == VERSION]
    require(len(rows) == 1 and rows[0].get("type") == "release", "未找到唯一目标正式版")
    entry = rows[0]
    h = digest(entry.get("sha1"))
    url = entry.get("url")
    check_url(url, META)
    require(url == f"https://{META}/v1/packages/{h}/{VERSION}.json", "版本地址不匹配")
    raw = fetch(transport, url, META, 4 * MIB, h)
    version = json_object(raw)
    require(version.get("id") == VERSION and version.get("type") == "release", "版本不匹配")
    downloads = version.get("downloads")
    require(isinstance(downloads, dict), "缺下载记录")
    client = descriptor(downloads.get("client"), DATA, 64 * MIB)
    index = version.get("assetIndex")
    assets = descriptor(index, META, 16 * MIB)
    assets.update(id=index["id"], totalSize=size(index.get("totalSize"), 4 * 1024 * MIB))
    return dict(version=VERSION, manifest=MANIFEST, manifestSha256=sha256(manifest),
                versionUrl=url, versionSha1=h, versionSha256=sha256(raw),
                client=client, assetIndex=assets)


def sound_object(objects, key):
    item = objects.get(key)
    require(isinstance(item, dict), f"索引缺少 {key}", "sound_missing")
    h = digest(item.get("hash"))
    return dict(sha1=h, size=size(item.get("size"), 32 * MIB),
                url=f"https://{OBJECTS}/{h[:2]}/{h}")


def download(transport, info, host):
    body = fetch(transport, info["url"], host, info["size"], info["sha1"])
    require(len(body) == info["size"], "下载大小与清单不符", "integrity")
    return body
