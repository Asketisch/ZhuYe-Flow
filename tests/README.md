# ZhuYe-Flow 测试说明

本仓库复用 `ZhuYe-Family` 统一测试调度契约（`tests/runner.py` + `tests/test_registry.py`）。

## 常用门禁命令

```bash
python3 tests/runner.py list
python3 tests/runner.py run --suite pr
python3 tests/runner.py run --suite smoke
```

所有日常测试默认在 `ZHUYE_MODEL=mock` 下离线运行，不消耗任何外部模型额度。
