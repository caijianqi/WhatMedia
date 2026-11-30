/**
 * 清洗影片简介中的残余 HTML 标签、常见实体编码与连续空白字符。
 * 兼容 MacCMS 采集源常见的 `<p>`、`<br>`、`&nbsp;`、全角空格等脏数据。
 */
export function cleanOverviewText(raw?: string | null): string {
  if (!raw) return ''
  return raw
    // 先把换行/段落标签替换为空格，避免相邻句子粘连
    .replace(/<\s*(br|\/p|\/div|\/li)\s*\/?>/gi, ' ')
    // 移除其余 HTML 标签
    .replace(/<[^>]+>/g, '')
    // 解码常见 HTML 实体
    .replace(/&nbsp;/gi, ' ')
    .replace(/&amp;/gi, '&')
    .replace(/&lt;/gi, '<')
    .replace(/&gt;/gi, '>')
    .replace(/&quot;/gi, '"')
    .replace(/&#0*39;|&apos;/gi, "'")
    .replace(/&mdash;/gi, '—')
    .replace(/&hellip;/gi, '…')
    .replace(/&#x([0-9a-f]+);/gi, (_, hex: string) => String.fromCodePoint(parseInt(hex, 16)))
    .replace(/&#(\d+);/g, (_, dec: string) => String.fromCodePoint(parseInt(dec, 10)))
    // 折叠普通空白、不换行空格(\u00a0)与全角空格(\u3000)
    .replace(/[\s\u00a0\u3000]+/g, ' ')
    .trim()
}
