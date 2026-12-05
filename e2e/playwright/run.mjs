// Kiểm thử Playwright qua connectOverCDP trên hồ sơ headless của bf server, cả trực tiếp lẫn qua proxy CDP.
import { chromium } from 'playwright-core'
import http from 'node:http'
import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'

const API = process.env.BF_API ?? 'http://127.0.0.1:47800'
const TOKEN = process.env.BF_TOKEN
if (!TOKEN) throw new Error('Thiếu BF_TOKEN')
const H = { authorization: `Bearer ${TOKEN}`, 'content-type': 'application/json' }
// Giới hạn có sẵn của connectOverCDP, chấp nhận FAIL nhưng vẫn in ra để ghi vào hướng dẫn.
const KNOWN_LIMITS = new Set(process.env.BF_KNOWN_LIMITS?.split(',').filter(Boolean) ?? [])

async function api(method, p, body) {
  const r = await fetch(API + p, { method, headers: H, body: body ? JSON.stringify(body) : undefined })
  const j = await r.json().catch(() => null)
  if (!r.ok) throw new Error(`${method} ${p}: ${r.status} ${JSON.stringify(j)}`)
  return j
}

// Trang thử cục bộ: form upload, link download, trang thứ hai.
const site = http.createServer((req, res) => {
  if (req.url === '/') {
    res.setHeader('content-type', 'text/html; charset=utf-8')
    res.end(`<!doctype html><title>bf-e2e</title>
<input id="t"><button id="b" onclick="document.getElementById('o').textContent=document.getElementById('t').value">ok</button>
<p id="o"></p><input type="file" id="f" onchange="document.getElementById('fn').textContent=this.files[0].name+':'+this.files[0].size">
<p id="fn"></p><a id="d" href="/file.txt" download>tải</a><a id="n" href="/two" target="_blank">mở tab</a>`)
  } else if (req.url === '/file.txt') {
    res.setHeader('content-type', 'text/plain'); res.setHeader('content-disposition', 'attachment; filename="file.txt"'); res.end('noi-dung-tai-ve')
  } else if (req.url === '/two') {
    res.setHeader('content-type', 'text/html; charset=utf-8'); res.end('<title>two</title>tab hai')
  } else if (req.url === '/api') {
    res.setHeader('content-type', 'application/json'); res.end('{"that":true}')
  } else { res.statusCode = 404; res.end() }
})
await new Promise((r) => site.listen(0, '127.0.0.1', r))
const SITE = `http://127.0.0.1:${site.address().port}`

const EXPECT_TZ = 'Asia/Ho_Chi_Minh'
const EXPECT_LANG = 'vi-VN'
// ICU/CLDR có thể trả tên đồng nghĩa của múi giờ.
const TZ_ALIASES = { 'Asia/Ho_Chi_Minh': ['Asia/Ho_Chi_Minh', 'Asia/Saigon'] }
const CHECK_TIMEOUT = 30000

const results = []
async function check(route, name, fn) {
  let timer
  try {
    await Promise.race([fn(), new Promise((_, rej) => { timer = setTimeout(() => rej(new Error(`quá ${CHECK_TIMEOUT} ms`)), CHECK_TIMEOUT) })])
    results.push({ route, name, ok: true })
  } catch (e) { results.push({ route, name, ok: false, error: String(e?.message ?? e).slice(0, 400) }) }
  finally { clearTimeout(timer) }
}
const assert = (c, m) => { if (!c) throw new Error(m) }
const tmp = (route, name) => path.join(os.tmpdir(), `bf-e2e-${process.pid}-${route}-${name}`)

async function suite(route, connect) {
  let browser
  try {
    browser = await connect()
    const ctx = browser.contexts()[0]
    assert(ctx, 'không có context mặc định')
    ctx.setDefaultTimeout(15000)
    await ctx.clearCookies()
    const page = ctx.pages()[0] ?? (await ctx.newPage())
    const home = async () => { await page.goto(SITE + '/') }
    await check(route, 'goto + title', async () => { await home(); assert((await page.title()) === 'bf-e2e', 'title') })
    await check(route, 'type + click', async () => { await home(); await page.fill('#t', 'xin chào'); await page.click('#b'); assert((await page.textContent('#o')) === 'xin chào', 'text') })
    await check(route, 'evaluate + UA không Headless', async () => { const ua = await page.evaluate(() => navigator.userAgent); assert(!/Headless/i.test(ua), ua) })
    await check(route, 'screenshot', async () => { const b = await page.screenshot({ fullPage: true }); assert(b.length > 1000, 'nhỏ') })
    await check(route, 'pdf', async () => { const b = await page.pdf(); assert(b.subarray(0, 4).toString() === '%PDF', 'pdf') })
    await check(route, 'cookies đọc/ghi', async () => {
      const name = `bf_${route}`
      await ctx.addCookies([{ name, value: '1', url: SITE }])
      assert((await ctx.cookies(SITE)).some((c) => c.name === name), 'ctx.cookies không thấy cookie')
      await home()
      const dc = await page.evaluate(() => document.cookie)
      assert(dc.includes(`${name}=1`), `document.cookie không có cookie: "${dc}"`)
    })
    await check(route, 'route chặn/sửa request', async () => {
      await home()
      await page.route('**/api', (r) => r.fulfill({ contentType: 'application/json', body: '{"gia":true}' }))
      try {
        const v = await page.evaluate(async (u) => (await fetch(u)).json(), SITE + '/api')
        assert(v.gia === true, JSON.stringify(v))
      } finally { await page.unroute('**/api').catch(() => {}) }
    })
    await check(route, 'tab mới (popup)', async () => {
      await home()
      const [p2] = await Promise.all([ctx.waitForEvent('page'), page.click('#n')])
      await p2.waitForLoadState(); assert((await p2.title()) === 'two', 'tab'); await p2.close()
    })
    await check(route, 'newPage', async () => { const p3 = await ctx.newPage(); await p3.goto(SITE + '/two'); await p3.close() })
    await check(route, 'upload setInputFiles (đường dẫn)', async () => {
      await home()
      const f = tmp(route, 'up.txt'); await fs.writeFile(f, 'abc')
      try {
        try { await page.setInputFiles('#f', f) }
        catch (e) { throw new Error(`trình duyệt không đọc được ${f} (tệp nằm ở máy chạy script, dịch vụ chạy user bf với PrivateTmp/ProtectSystem; sandbox hoặc hệ tệp từ xa?): ${e.message}`) }
        const got = await page.textContent('#fn')
        assert(got === `${path.basename(f)}:3`, `trang nhận "${got}", mong ${path.basename(f)}:3 (tệp ${f})`)
      } finally { await fs.rm(f, { force: true }) }
    })
    await check(route, 'upload setInputFiles (buffer)', async () => {
      await home()
      await page.setInputFiles('#f', { name: 'buf.txt', mimeType: 'text/plain', buffer: Buffer.from('abcd') })
      assert((await page.textContent('#fn')) === 'buf.txt:4', await page.textContent('#fn'))
    })
    await check(route, 'download saveAs', async () => {
      await home()
      const [d] = await Promise.all([page.waitForEvent('download'), page.click('#d')])
      const out = tmp(route, 'dl.txt')
      try {
        try { await d.saveAs(out) }
        catch (e) { throw new Error(`saveAs không lấy được tệp tải về của trình duyệt (thư mục tải của Playwright nằm phía dịch vụ, ghi sang ${out} phía script; sandbox hoặc hệ tệp từ xa?): ${e.message}`) }
        assert((await fs.readFile(out, 'utf8')) === 'noi-dung-tai-ve', `nội dung tệp ${out} sai`)
      } finally { await fs.rm(out, { force: true }) }
    })
    await check(route, 'download qua fetch (cách thay thế)', async () => {
      await home()
      const href = await page.getAttribute('#d', 'href')
      const abs = new URL(href, SITE).href
      const bytes = await page.evaluate(async (u) => Array.from(new Uint8Array(await (await fetch(u)).arrayBuffer())), abs)
      const text = Buffer.from(bytes).toString('utf8')
      assert(text === 'noi-dung-tai-ve', `nội dung "${text}"`)
    })
    await check(route, 'timezone/ngôn ngữ của hồ sơ', async () => {
      const v = await page.evaluate(() => ({ tz: Intl.DateTimeFormat().resolvedOptions().timeZone, lang: navigator.language }))
      assert((TZ_ALIASES[EXPECT_TZ] ?? [EXPECT_TZ]).includes(v.tz) && v.lang === EXPECT_LANG, JSON.stringify(v))
    })
  } catch (e) {
    results.push({ route, name: 'kết nối/khởi tạo', ok: false, error: String(e?.message ?? e).slice(0, 400) })
  } finally {
    // connectOverCDP: close chỉ ngắt kết nối, không tắt hồ sơ
    if (browser) await Promise.race([browser.close().catch(() => {}), new Promise((r) => setTimeout(r, 5000))])
  }
}

let profile
try {
  profile = await api('POST', '/v1/profiles', { name: 'e2e-playwright', timezone: EXPECT_TZ, lang: EXPECT_LANG, acceptLang: 'vi-VN,vi,en-US,en' })
  const run = await api('POST', `/v1/profiles/${profile.id}/start`, { headless: true })
  await suite('direct', () => chromium.connectOverCDP(run.cdpUrl))
  const proxyUrl = `${API.replace(/^http/, 'ws')}/v1/profiles/${encodeURIComponent(profile.id)}/cdp`
  await suite('proxy', () => chromium.connectOverCDP(proxyUrl, { headers: { Authorization: `Bearer ${TOKEN}` } }))
} catch (e) {
  results.push({ route: 'setup', name: 'tạo/khởi động hồ sơ', ok: false, error: String(e?.message ?? e).slice(0, 400) })
} finally {
  if (profile) {
    await api('POST', `/v1/profiles/${profile.id}/stop`).catch(() => {})
    await api('DELETE', `/v1/profiles/${profile.id}`).catch(() => {})
  }
  site.close()
  site.closeAllConnections()
}

let bad = 0
for (const r of results) {
  const tag = r.ok ? 'PASS' : KNOWN_LIMITS.has(`${r.route}:${r.name}`) ? 'GIỚI HẠN' : 'FAIL'
  if (tag === 'FAIL') bad++
  console.log(`${tag.padEnd(9)} ${r.route.padEnd(7)} ${r.name}${r.error ? ' — ' + r.error : ''}`)
}
process.exit(bad ? 1 : 0)
