"""python3 -B -m local.resources status | plan | prepare | resolve"""
import argparse
import http.client
import json
import sys
import zipfile
import zlib

from .cache import Cache
from .official import VERSION, ResourceError


class Parser(argparse.ArgumentParser):
    def error(self, message):
        raise ResourceError("usage", "参数错误，请查看 --help")


def main(argv=None):
    parser = Parser(description="Tickstage 个人本地资源，默认离线，不可分发。", allow_abbrev=False)
    parser.add_argument("action", choices=["status", "plan", "prepare", "resolve"])
    parser.add_argument("--version", default=VERSION, choices=[VERSION])
    parser.add_argument("--sound", action="append", default=[], help="按需准备的声音事件，可重复")
    parser.add_argument("--online", action="store_true", help="仅允许 plan/prepare 联网")
    parser.add_argument("--authorized", action="store_true", help="用户确认有权通过官方渠道获取，仅供本人本机使用")
    parser.add_argument("--expect-visual", help="仅用于视觉 prepare，锁定已确认的客户端 SHA-1:待下载字节数")
    response = dict(schema=1, version=VERSION, localOnly=True)
    try:
        args = parser.parse_args(argv)
        if args.expect_visual is not None and (args.action != "prepare" or args.sound):
            parser.error("--expect-visual")
        result = Cache().run(args.action, args.sound, online=args.online,
                             authorized=args.authorized, expect_visual=args.expect_visual)
        response.update(ok=True, **result)
    except ResourceError as exc:
        response.update(ok=False, code=exc.code, message=str(exc))
    except (zipfile.BadZipFile, zipfile.LargeZipFile, zlib.error, NotImplementedError,
            ValueError, RecursionError, KeyError, EOFError):
        response.update(ok=False, code="invalid_data", message="清单或压缩数据无效")
    except (OSError, http.client.HTTPException):
        response.update(ok=False, code="io", message="本机缓存或官方网络不可用")
    print(json.dumps(response, ensure_ascii=False, sort_keys=True))
    return 0 if response["ok"] else 2 if response["code"] == "usage" else 1


if __name__ == "__main__":
    sys.exit(main())
