from pathlib import Path

from xl_tools_runtime.protocol import PluginError


def run(command_id, attachments, query, progress):
    if command_id != "extract-text":
        raise PluginError(f"未知的 PDF 命令：{command_id}")
    try:
        from pypdf import PdfReader
        from pypdf.errors import PyPdfError
    except ModuleNotFoundError as error:
        raise PluginError("缺少 PDF 依赖。开发版请运行 uv sync --locked --extra pdf-tools，安装版请重新安装 XL Tools。") from error

    path = Path(attachments[0]["path"])
    progress("正在读取 PDF…")
    try:
        with path.open("rb") as stream:
            pdf = PdfReader(stream)
            if pdf.is_encrypted:
                raise PluginError("此 PDF 已加密。请先解密后再提取文字。")
            total = len(pdf.pages)
            pages = []
            for number, page in enumerate(pdf.pages, start=1):
                text = (page.extract_text() or "").strip()
                if text:
                    pages.append(text)
                if number == total or number % max(1, total // 50) == 0:
                    progress(f"已处理 {number} / {total} 页")
    except FileNotFoundError as error:
        raise PluginError("找不到 PDF 文件。请重新拖入文件。") from error
    except PermissionError as error:
        raise PluginError("无法读取 PDF 文件。请检查文件权限。") from error
    except (OSError, PyPdfError, ValueError) as error:
        raise PluginError("无法解析 PDF。文件可能已损坏。") from error

    if not pages:
        raise PluginError("此 PDF 没有可提取的文字。如果是扫描件，需要先进行 OCR。")
    return "\n\n".join(pages)
