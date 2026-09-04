/**
 * 在线编辑器的字节 ↔ 文本转换。
 *
 * 只接受合法 UTF-8：`TextDecoder` 默认会把非法字节静默换成 U+FFFD，编辑后
 * 写回就把 GBK 之类的文件改成了乱码，所以这里用 `fatal` 模式，解不出来
 * 就拒绝进入编辑器。BOM 单独记录并在保存时原样写回。
 */

const UTF8_BOM = 0xfeff;

export interface DecodedText {
  text: string;
  bom: boolean;
}

/** 严格按 UTF-8 解码；不是合法 UTF-8 返回 `null`。 */
export function decodeUtf8Text(bytes: Uint8Array): DecodedText | null {
  let text: string;
  try {
    text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
  } catch {
    return null;
  }
  if (text.charCodeAt(0) === UTF8_BOM) {
    return { text: text.slice(1), bom: true };
  }
  return { text, bom: false };
}

/** 按 UTF-8 编码，`bom` 为 true 时补回文件头的 BOM。 */
export function encodeUtf8Text(text: string, bom: boolean): Uint8Array {
  return new TextEncoder().encode(bom ? `\uFEFF${text}` : text);
}
