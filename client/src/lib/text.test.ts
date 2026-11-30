import { describe, expect, it } from 'vitest'
import { cleanOverviewText } from './text'

describe('cleanOverviewText', () => {
  it('移除 <p> 等 HTML 标签并保留正文', () => {
    expect(cleanOverviewText('<p>《好好生活》是一档生活实验真人秀节目。</p>')).toBe(
      '《好好生活》是一档生活实验真人秀节目。',
    )
  })

  it('解码大量 &nbsp; 并折叠连续空白与全角空格', () => {
    const raw =
      '<p>奋起反抗吧！&nbsp; &nbsp; &nbsp; &nbsp;   武神假面、蜘蛛假面。&nbsp;&nbsp;\u3000“假面”会赋予佩戴者力量。</p>'
    expect(cleanOverviewText(raw)).toBe(
      '奋起反抗吧！ 武神假面、蜘蛛假面。 “假面”会赋予佩戴者力量。',
    )
  })

  it('空值与纯空白返回空字符串', () => {
    expect(cleanOverviewText(null)).toBe('')
    expect(cleanOverviewText(undefined)).toBe('')
    expect(cleanOverviewText('<p>&nbsp;  </p>')).toBe('')
  })
})
