import struct
from pathlib import Path

from xl_tools_runtime.protocol import PluginError


def run(command_id, attachments, query, progress):
    if command_id != "dimensions":
        raise PluginError(f"未知的图片命令：{command_id}")
    try:
        with Path(attachments[0]["path"]).open("rb") as image:
            header = image.read(24)
    except OSError as error:
        raise PluginError("无法读取图片附件。请重新粘贴图片。") from error
    if len(header) != 24 or header[:16] != b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR":
        raise PluginError("图片附件不是有效的 PNG。请重新粘贴图片。")
    width, height = struct.unpack(">II", header[16:24])
    return f"{width} × {height} 像素"
