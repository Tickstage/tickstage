class Diag:
    __slots__ = ("severity", "code", "pointer", "message")

    def __init__(self, severity, code, pointer, message):
        self.severity, self.code, self.pointer, self.message = severity, code, pointer, message

    def json(self):
        return {"severity": self.severity, "code": self.code, "pointer": self.pointer, "message": self.message}


class Fail(Exception):
    """早失败：携带诊断列表，CLI 转成 {ok:false} JSON 并退出 1。"""

    def __init__(self, diags):
        super().__init__("; ".join(f"{d.code}: {d.message}" for d in diags))
        self.diags = diags
